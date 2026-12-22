//! A small async client of the daemon's local API ([`crate::local_api`]).
//! The CLI and the GUI use it to talk to the daemon over its Unix domain
//! socket (HTTP/1.1 + JSON), or the CLI to an engine in its own process when
//! no daemon runs ([`crate::local`]), with the same requests.
//!
//! [`Client::call`] sends any declared endpoint; the named methods are the
//! endpoints many callers use, and those with a step of their own on the
//! client side.

use std::path::{Path, PathBuf};

use axum::body::Body;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde::de::DeserializeOwned;
use tokio::net::UnixStream;

use crate::local_api::endpoints as ep;
use crate::local_api::*;

/// The server's error, its response text, or the HTTP status.
fn failure_message(status: StatusCode, bytes: &[u8]) -> String {
    let message = serde_json::from_slice::<ErrorBody>(bytes)
        .map(|e| e.error)
        .unwrap_or_else(|_| String::from_utf8_lossy(bytes).trim().to_string());
    if message.is_empty() { status.to_string() } else { message }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct ClientError {
    /// HTTP status, `None` if the daemon couldn't be reached.
    pub status: Option<u16>,
    pub message: String,
    /// The socket doesn't exist or nothing listens on it: no daemon runs.
    pub not_running: bool,
}

impl ClientError {
    fn transport(e: impl std::fmt::Display) -> Self {
        Self { status: None, message: e.to_string(), not_running: false }
    }

    /// No HTTP response: the daemon isn't running, or talking to it failed.
    pub fn is_unreachable(&self) -> bool {
        self.status.is_none()
    }

    /// Certainly no daemon is running: its socket is missing or the
    /// connection was refused. Any other failure may hide a running daemon.
    pub fn is_not_running(&self) -> bool {
        self.not_running
    }
}

pub type Result<T> = std::result::Result<T, ClientError>;

/// Talks to a daemon's local API: over its socket, one connection per
/// request, or to an engine in this process ([`crate::local`]).
#[derive(Clone)]
pub struct Client {
    transport: Transport,
}

#[derive(Clone)]
enum Transport {
    Socket(PathBuf),
    /// The local API of an engine in this process, called directly.
    InProcess(axum::Router),
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.transport {
            Transport::Socket(socket) => f.debug_tuple("Client").field(socket).finish(),
            Transport::InProcess(_) => f.write_str("Client(in process)"),
        }
    }
}

impl Client {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self { transport: Transport::Socket(socket.into()) }
    }

    /// A client of the engine whose local API `router` serves, in this process.
    pub(crate) fn in_process(router: axum::Router) -> Self {
        Self { transport: Transport::InProcess(router) }
    }

    /// A client for the default socket (see [`crate::Config::default_socket`]).
    pub fn default_socket() -> anyhow::Result<Self> {
        Ok(Self::new(crate::Config::default_socket()?))
    }

    /// The daemon's socket; empty for an engine in this process.
    pub fn socket(&self) -> &Path {
        match &self.transport {
            Transport::Socket(socket) => socket,
            Transport::InProcess(_) => Path::new(""),
        }
    }

    async fn send(&self, method: Method, path: &str, body: Option<Vec<u8>>) -> Result<hyper::Response<Body>> {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(hyper::header::HOST, "localhost")
            .header(API_HEADER, API_VERSION);
        if body.is_some() {
            req = req.header(hyper::header::CONTENT_TYPE, "application/json");
        }
        let req = req.body(Full::new(Bytes::from(body.unwrap_or_default()))).map_err(ClientError::transport)?;
        let socket = match &self.transport {
            Transport::InProcess(router) => {
                use tower::ServiceExt;
                let response = router.clone().oneshot(req.map(Body::new)).await;
                return Ok(response.unwrap_or_else(|never| match never {}));
            }
            Transport::Socket(socket) => socket,
        };
        let stream = UnixStream::connect(socket).await.map_err(|e| {
            let not_running = matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused);
            let message = format!("cannot reach the daemon at {}: {e}", socket.display());
            ClientError { status: None, message, not_running }
        })?;
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(ClientError::transport)?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let response = sender.send_request(req).await.map_err(ClientError::transport)?;
        Ok(response.map(Body::new))
    }

    /// Sends `E`'s request: the body on POST and PUT only.
    async fn request<E: Endpoint>(&self, path: E::Path<'_>, req: &E::Req) -> Result<(String, hyper::Response<Body>)> {
        let path = E::path(path);
        let body = (E::METHOD != Method::GET && E::METHOD != Method::DELETE)
            .then(|| serde_json::to_vec(req).expect("serializing plain data"));
        let response = self.send(E::METHOD, &path, body).await?;
        Ok((path, response))
    }

    /// Sends the endpoint `E` with what its URL carries (`()` for nothing)
    /// and its body (`&()` for none), and reads its response.
    pub async fn call<E: Endpoint>(&self, path: E::Path<'_>, req: &E::Req) -> Result<E::Resp>
    where
        E::Resp: DeserializeOwned + 'static,
    {
        let (path, response) = self.request::<E>(path, req).await?;
        let status = response.status();
        let bytes = response.into_body().collect().await.map_err(ClientError::transport)?.to_bytes();
        if !status.is_success() {
            let message = failure_message(status, &bytes);
            return Err(ClientError { status: Some(status.as_u16()), message, not_running: false });
        }
        // An endpoint that answers nothing ignores whatever body comes with
        // a success, as a 204 has none.
        let bytes: &[u8] = if bytes.is_empty() || std::any::TypeId::of::<E::Resp>() == std::any::TypeId::of::<()>() {
            b"null"
        } else {
            &bytes
        };
        serde_json::from_slice(bytes).map_err(|e| ClientError::transport(format!("bad response to {path}: {e}")))
    }

    /// The status, and the body of a response that isn't a success, of
    /// `method` on `path`: for tests that a route is served.
    #[cfg(feature = "failpoints")]
    pub async fn probe(&self, method: Method, path: &str) -> Result<(u16, Bytes)> {
        let response = self.send(method, path, None).await?;
        let status = response.status();
        if status.is_success() {
            return Ok((status.as_u16(), Bytes::new()));
        }
        Ok((status.as_u16(), response.into_body().collect().await.map_err(ClientError::transport)?.to_bytes()))
    }

    pub async fn take_out_harness(&self, req: &HarnessChangeRequest) -> Result<HarnessTakenOut> {
        reviewed(req)?;
        self.call::<ep::TakeOutHarness>((), req).await
    }

    pub async fn apply_harness(&self, req: &HarnessChangeRequest) -> Result<HarnessApplied> {
        reviewed(req)?;
        self.call::<ep::ApplyHarness>((), req).await
    }

    /// Updates import `name`: to the upstream commit `expected` the user
    /// reviewed, else to whatever upstream has now.
    pub async fn update_reviewed_import(
        &self,
        name: &str,
        force: bool,
        expected: Option<&str>,
    ) -> Result<ImportUpdated> {
        match expected {
            Some(sha) => {
                let body = ReviewedImportUpdate { expected: sha.into(), force };
                self.call::<ep::UpdateReviewedImport>(name, &body).await
            }
            None => self.call::<ep::UpdateImport>((name, UpdateImportQuery { force }), &()).await,
        }
    }

    pub async fn update_imports(&self, req: &UpdateImportsRequest) -> Result<ImportsUpdated> {
        if let Some(expected) = req.expected.as_deref() {
            let name =
                req.name.as_deref().ok_or_else(|| ClientError::transport("a reviewed update needs an import name"))?;
            return self
                .update_reviewed_import(name, req.force, Some(expected))
                .await
                .map(|updated| ImportsUpdated { updated: vec![updated], failed: Vec::new() });
        }
        self.call::<ep::UpdateImports>((), req).await
    }

    /// A dry run asks `GET /sync`: an older daemon ignores unknown POST
    /// fields and would apply the sync.
    pub async fn sync(&self, req: &SyncRequest) -> Result<SyncResult> {
        if req.dry_run {
            return self.call::<ep::PreviewSync>(SyncPreviewQuery { force: req.force }, &()).await;
        }
        self.call::<ep::SyncNow>((), req).await
    }

    /// Returns a fresh preview if the daemon refused the reviewed plan.
    pub async fn apply_sync_preview(&self, fingerprint: String) -> Result<SyncResult> {
        let req = SyncRequest { fingerprint: Some(fingerprint), ..Default::default() };
        let (_, response) = self.request::<ep::SyncNow>((), &req).await?;
        let status = response.status();
        let bytes = response.into_body().collect().await.map_err(ClientError::transport)?.to_bytes();
        if (status.is_success() || status == StatusCode::CONFLICT)
            && let Ok(result) = serde_json::from_slice(&bytes)
        {
            return Ok(result);
        }
        Err(ClientError { status: Some(status.as_u16()), message: failure_message(status, &bytes), not_running: false })
    }

    /// Subscribes to `GET /events`.
    pub async fn events(&self) -> Result<EventStream> {
        let (_, resp) = self.request::<ep::Events>((), &()).await?;
        if resp.status() != StatusCode::OK {
            let status = Some(resp.status().as_u16());
            return Err(ClientError { status, message: "cannot subscribe".into(), not_running: false });
        }
        Ok(EventStream { body: resp.into_body(), buf: String::new() })
    }
}

/// The endpoints many callers send: each is [`Client::call`] of the one named.
impl Client {
    pub async fn status(&self) -> Result<StatusView> {
        self.call::<ep::Status>((), &()).await
    }

    pub async fn init(&self) -> Result<()> {
        self.call::<ep::Init>((), &()).await
    }

    pub async fn items(&self) -> Result<Vec<ItemView>> {
        self.call::<ep::Items>(Fresh::default(), &()).await
    }

    /// [`Client::items`] as of now: waits for a running engine operation.
    pub async fn items_fresh(&self) -> Result<Vec<ItemView>> {
        self.call::<ep::Items>(Fresh { fresh: true }, &()).await
    }

    /// `fresh`: as of now, with missing Item IDs written.
    pub async fn repo(&self, fresh: bool) -> Result<RepoContent> {
        self.call::<ep::Repo>(Fresh { fresh }, &()).await
    }

    /// The Draft from the daemon's last Snapshot: never waits, so it may
    /// lag behind an edit made a moment ago while an engine operation runs.
    pub async fn draft(&self) -> Result<Vec<DraftEntry>> {
        self.call::<ep::Draft>(Fresh::default(), &()).await
    }

    /// The Draft as of now, for acting on what it lists: waits for a running
    /// engine operation and reconciles first.
    pub async fn draft_fresh(&self) -> Result<Vec<DraftEntry>> {
        self.call::<ep::Draft>(Fresh { fresh: true }, &()).await
    }

    pub async fn conflicts(&self) -> Result<Vec<ConflictView>> {
        self.call::<ep::Conflicts>(Fresh::default(), &()).await
    }

    pub async fn recovered(&self) -> Result<Vec<ConflictView>> {
        self.call::<ep::Recovered>(Fresh::default(), &()).await
    }

    pub async fn pull(&self) -> Result<PullResult> {
        self.call::<ep::Pull>((), &()).await
    }

    pub async fn push(&self) -> Result<PushResult> {
        self.call::<ep::Push>((), &()).await
    }

    /// Joins again through the running daemon, which then restarts itself.
    pub async fn join(&self, req: &JoinApiRequest) -> Result<crate::Joined> {
        self.call::<ep::Join>((), req).await
    }

    pub async fn harnesses(&self) -> Result<Vec<HarnessView>> {
        self.call::<ep::Harnesses>((), &()).await
    }

    pub async fn preview_harness(&self, req: &HarnessChangeRequest) -> Result<HarnessPreview> {
        self.call::<ep::PreviewHarness>((), req).await
    }

    /// First-run setup: adds the candidates the variables point at that
    /// the request selects, each with what became of it.
    pub async fn adopt_candidates(&self, req: &AdoptCandidatesRequest) -> Result<Vec<AdoptedCandidate>> {
        self.call::<ep::AdoptCandidates>((), req).await
    }

    pub async fn skill_file(&self, query: &FileQuery) -> Result<FileContent> {
        self.call::<ep::SkillFile>(query, &()).await
    }

    /// The Server's current assignment and revision, read together.
    pub async fn assignment(&self, machine: &str) -> Result<AssignmentSnapshot> {
        self.call::<ep::Assignment>(machine, &()).await
    }

    pub async fn set_assignment(&self, machine: &str, changes: &AssignmentChanges) -> Result<AssignmentUpdate> {
        self.call::<ep::SetAssignment>(machine, changes).await
    }

    pub async fn set_harness_assignment(&self, harness: &str, enabled: bool) -> Result<AssignmentUpdate> {
        self.call::<ep::SetHarnessAssignment>(harness, &SetHarnessAssignment { enabled }).await
    }
}

/// A harness change is made only as a preview reviewed it.
fn reviewed(req: &HarnessChangeRequest) -> Result<()> {
    if req.fingerprint.as_deref().is_none_or(str::is_empty) {
        return Err(ClientError::transport("a reviewed preview is required"));
    }
    Ok(())
}

/// Server-sent events from `GET /events`.
pub struct EventStream {
    body: Body,
    buf: String,
}

impl EventStream {
    /// The next event; `None` when the daemon closed the stream.
    pub async fn next(&mut self) -> Option<Result<Event>> {
        loop {
            if let Some(end) = self.buf.find("\n\n") {
                let block: String = self.buf.drain(..end + 2).collect();
                let data: Vec<&str> = block.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim).collect();
                if data.is_empty() {
                    continue; // keep-alive comment
                }
                return Some(serde_json::from_str(&data.join("\n")).map_err(ClientError::transport));
            }
            match self.body.frame().await? {
                Ok(frame) => {
                    if let Some(data) = frame.data_ref() {
                        self.buf.push_str(&String::from_utf8_lossy(data).replace("\r\n", "\n"));
                    }
                }
                Err(e) => return Some(Err(ClientError::transport(e))),
            }
        }
    }
}
