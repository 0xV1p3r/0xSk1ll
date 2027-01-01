//! The local API: HTTP + JSON on a Unix domain socket (mode 0600) in a
//! directory that must be ours and mode 0700; connections from other users
//! are dropped. [`crate::local_api::endpoints`] declares each endpoint, and
//! [`router`] serves each declaration.

use std::convert::Infallible;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, bail};
use axum::extract::Request;
use axum::extract::{Path as UrlPath, Query, State};
use axum::handler::Handler;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::sse::{self, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodFilter, MethodRouter};
use axum::{Json, Router};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast::error::RecvError;

use crate::daemon::Daemon;
use crate::error::{Error, Result};
use crate::local_api::endpoints as ep;
use crate::local_api::{
    API_HEADER, API_VERSION, AddImportRequest, AssignmentOrigin, AssignmentSnapshot, AssignmentUpdate, CommitMessage,
    CommitRequest, CommitResponse, ConflictTarget, ConflictView, DiffView, DiscardRecoveredRequest,
    DiscardRecoveredResult, DraftEntry, Endpoint, Event, Fresh, HarnessApplied, HarnessChangeRequest, HarnessChoice,
    HarnessPreview, HarnessSettings, HarnessView, ImportName, ImportUpdated, ImportsUpdated, InstructionPreview,
    ItemQuery, ItemView, ItemsQuery, PeersView, PullKeepRequest, PullKeepResult, PullResult, PushResult,
    RemoveImportRequest, ResolveImportRequest, ResolvedSource, RestoreRequest, RestoreResponse, ReviewedImportUpdate,
    SetHarnessEnabled, StatusView, SyncPreviewQuery, SyncRequest, SyncResult, UpdateImportQuery, UpdateImportsRequest,
};

use crate::store::AssignmentWrite;

mod activity;
mod assignment_history;
mod collections;
mod history;
mod library;
mod portable;
mod recovery;
mod relations;

type St = State<Arc<Daemon>>;

pub(crate) fn router(d: Arc<Daemon>) -> Router {
    Router::new()
        .at(ep::Status, status)
        .at(ep::Init, init)
        .at(ep::Clone, clone_repo)
        .at(ep::ChangeBackup, change_backup)
        .at(ep::CheckBackup, check_backup)
        .at(ep::Divergence, divergence)
        .at(ep::ResolveDivergence, resolve_divergence)
        .at(ep::ConfirmHarnesses, confirm_harnesses)
        .at(ep::Peers, peers)
        .at(ep::ProbePeer, probe_peer)
        .at(ep::TrustHost, trust_host)
        .at(ep::SetUpKey, set_up_key)
        .at(ep::AddPeer, add_peer)
        .at(ep::AnswerPeer, answer_peer)
        .at(ep::RemovePeer, remove_peer)
        .at(ep::SetPeerDestinations, set_peer_destinations)
        .at(ep::ListenForPeers, listen_for_peers)
        .at(ep::Tailnet, tailnet)
        .at(ep::LetPeerManage, let_peer_manage)
        .at(ep::SetPeerAssignment, set_peer_assignment)
        .at(ep::CopyAssignment, copy_assignment)
        .at(ep::Items, items)
        .at(ep::Repo, repo_content)
        .at(ep::Editable, editable)
        .at(ep::Skills, skills)
        .at(ep::SkillTree, skill_tree)
        .at(ep::SkillFile, skill_file)
        .at(ep::SearchSkills, search_skills)
        .at(ep::Lint, lint)
        .at(ep::Explain, explain)
        .at(ep::EditTags, edit_tags)
        .at(ep::EditTagsOfMany, collections::edit_tags_of_many)
        .at(ep::Collections, collections::collections)
        .at(ep::CreateCollection, collections::create)
        .at(ep::EditCollection, collections::edit)
        .at(ep::DeleteCollection, collections::delete)
        .at(ep::Relations, relations::relations)
        .at(ep::ItemRelations, relations::item)
        .at(ep::EditRelations, relations::edit)
        .at(ep::Impact, relations::impact)
        .at(ep::RelatedImports, relations::related)
        .at_with(
            ep::WriteSkillFile,
            handle(ep::WriteSkillFile, write_skill_file).layer(axum::extract::DefaultBodyLimit::max(7 * 1024 * 1024)),
        )
        .at(ep::AdoptUnmanaged, adopt_unmanaged)
        .at(ep::Draft, draft)
        .at(ep::Diff, diff)
        .at(ep::Commit, commit)
        .at(ep::CommitMessage, commit_message)
        .at(ep::Restore, restore)
        .at(ep::Pull, pull)
        .at(ep::PullKeep, pull_keep)
        .at(ep::Conflicts, conflicts)
        .at(ep::Recovered, recovered)
        .at(ep::AdoptDisplaced, adopt_displaced)
        .at(ep::DiscardDisplaced, discard_displaced)
        .at(ep::DiscardRecovered, discard_recovered)
        .at(ep::DismissKeepNotes, dismiss_keep_notes)
        .at(ep::Adopt, adopt)
        .at(ep::Overwrite, overwrite)
        .at(ep::Harnesses, harnesses)
        .at(ep::NotificationsEnabled, notifications_enabled)
        .at(ep::SetNotifications, set_notifications)
        .at(ep::HarnessSettings, harness_settings)
        .at(ep::MachineConfigPath, machine_config_path)
        .at(ep::PreviewHarness, preview_harness)
        .at(ep::ApplyHarness, apply_harness)
        .at(ep::TakeOutHarness, take_out_harness)
        .at(ep::SetupHarnesses, setup_harnesses)
        .at(ep::SetSetupHarness, set_setup_harness)
        .at(ep::AdoptCandidates, adopt_candidates)
        .at(ep::HarnessCandidates, harness_candidates)
        .at(ep::SuggestInstance, suggest_instance)
        .at(ep::Imports, imports)
        .at(ep::CheckImports, check_imports)
        .at(ep::CreateItem, create_item)
        .at(ep::RepairIds, repair_ids)
        .at(ep::DeleteItem, delete_item)
        .at(ep::RenameItem, rename_item)
        .at(ep::ConflictDiff, conflict_diff)
        .at(ep::UpdateImport, update_import)
        .at(ep::UpdateReviewedImport, update_reviewed_import)
        .at(ep::ImportChanges, import_changes)
        .at(ep::ResolveImport, resolve_import)
        .at(ep::AddImport, add_import)
        .at(ep::UpdateImports, update_imports)
        .at(ep::RemoveImport, remove_import)
        .at(ep::Fork, fork)
        .at(ep::RenderInstructions, render_instructions)
        .at(ep::PreviewSync, preview_sync)
        .at(ep::SyncNow, sync)
        .at(ep::Push, push)
        .at(ep::Assignment, assignment)
        .at(ep::SetAssignment, set_assignment)
        .at(ep::SetHarnessAssignment, set_harness_assignment)
        .at(ep::RenameHarness, rename_harness)
        .at(ep::CopyHarnessAssignment, copy_harness_assignment)
        .at(ep::Events, events)
        .at(ep::ItemHistory, history::history)
        .at(ep::DeletedItems, history::deleted)
        .at(ep::CompareRevisions, history::compare)
        .at(ep::PreviewRestoreRevision, history::preview)
        .at(ep::RestoreRevision, history::restore)
        .at(ep::Library, library::library)
        .at(ep::EditLibrary, library::edit)
        .at(ep::SaveSearch, library::save_search)
        .at(ep::DeleteSearch, library::delete_search)
        .at(ep::Activity, activity::activity)
        .at(ep::AssignmentHistory, assignment_history::history)
        .at(ep::AssignmentChange, assignment_history::change)
        .at(ep::CompareAssignments, assignment_history::compare)
        .at(ep::NamedAssignments, assignment_history::snapshots)
        .at(ep::SaveNamedAssignment, assignment_history::save_snapshot)
        .at(ep::RenameNamedAssignment, assignment_history::rename_snapshot)
        .at(ep::DeleteNamedAssignment, assignment_history::delete_snapshot)
        .at(ep::PreviewAssignmentRestore, assignment_history::preview_restore)
        .at(ep::RestoreAssignment, assignment_history::restore)
        .at(ep::ExportConfig, portable::export)
        .at_with(
            ep::PreviewRestoreConfig,
            handle(ep::PreviewRestoreConfig, portable::preview)
                .layer(axum::extract::DefaultBodyLimit::max(portable::MAX_BODY)),
        )
        .at_with(
            ep::RestoreConfig,
            handle(ep::RestoreConfig, portable::restore)
                .layer(axum::extract::DefaultBodyLimit::max(portable::MAX_BODY)),
        )
        .at(ep::Recovery, recovery::groups)
        .at(ep::PreviewRecoveryRestore, recovery::preview_restore)
        .at(ep::RestoreRecovered, recovery::restore)
        .at(ep::PreviewRecoveryDiscard, recovery::preview_discard)
        .at(ep::DiscardReviewed, recovery::discard)
        .at(ep::ExportRecovered, recovery::export)
        .layer(middleware::from_fn_with_state(d.clone(), require_repo))
        .layer(middleware::from_fn(check_api_version))
        .layer(middleware::from_fn(run_to_the_end))
        .with_state(d)
}

/// `handler` for the method `E` declares.
fn handle<E: Endpoint, H: Handler<T, Arc<Daemon>>, T: 'static>(_: E, handler: H) -> MethodRouter<Arc<Daemon>> {
    let filter = MethodFilter::try_from(E::METHOD).expect("a local API method is a standard one");
    axum::routing::on(filter, handler)
}

/// Registers handlers at the routes their endpoints declare.
trait Serve: Sized {
    /// `handler` serves `endpoint`.
    fn at<E: Endpoint + Copy, H: Handler<T, Arc<Daemon>>, T: 'static>(self, endpoint: E, handler: H) -> Self {
        self.at_with(endpoint, handle(endpoint, handler))
    }

    /// `method_router`, made by [`handle`] for `E`, serves `E`.
    fn at_with<E: Endpoint>(self, endpoint: E, method_router: MethodRouter<Arc<Daemon>>) -> Self;
}

impl Serve for Router<Arc<Daemon>> {
    fn at_with<E: Endpoint>(self, _: E, method_router: MethodRouter<Arc<Daemon>>) -> Self {
        // A second method on a route joins the first; the same one twice panics.
        self.route(E::ROUTE, method_router)
    }
}

/// Runs the request in a task of its own: hyper drops a handler's future
/// when its client disconnects, which would stop an operation between two of
/// its steps. The response, an event stream too, still ends with its client.
async fn run_to_the_end(request: Request, next: Next) -> Response {
    match tokio::spawn(next.run(request)).await {
        Ok(response) => response,
        Err(e) => Error::Internal(anyhow::anyhow!("the request failed: {e}")).into_response(),
    }
}

/// Refuses a client built for another local API version, typically a newer
/// `sk1ll` or GUI talking to a daemon started before the upgrade.
async fn check_api_version(request: Request, next: Next) -> Response {
    let theirs = request.headers().get(API_HEADER).map(|v| v.to_str().unwrap_or("?").trim().to_string());
    match theirs {
        Some(v) if v != API_VERSION.to_string() => {
            let error = format!(
                "the running Daemon (sk1ll {}) speaks local API version {API_VERSION}, this client speaks {v}; \
                 restart the Daemon so it runs the installed sk1ll (systemctl --user restart sk1ll-daemon)",
                sk1ll_core::VERSION
            );
            (StatusCode::UPGRADE_REQUIRED, Json(sk1ll_proto::ErrorBody { error })).into_response()
        }
        _ => next.run(request).await,
    }
}

/// Repo-dependent endpoints fail consistently while there is no repo.
async fn require_repo(State(d): St, request: Request, next: Next) -> Result<Response> {
    let path = request.uri().path();
    let repo_free = [
        ep::Status::ROUTE,
        ep::Events::ROUTE,
        ep::Init::ROUTE,
        ep::Clone::ROUTE,
        ep::Peers::ROUTE,
        ep::Tailnet::ROUTE,
        ep::Harnesses::ROUTE,
        ep::HarnessCandidates::ROUTE,
        ep::SuggestInstance::ROUTE,
        ep::MachineConfigPath::ROUTE,
        ep::Assignment::ROUTE,
        ep::Activity::ROUTE,
    ];
    if !repo_free.contains(&path) && !path.starts_with("/setup/") && !path.starts_with("/peers/") {
        d.require_repo()?;
    }
    Ok(next.run(request).await)
}

async fn init(State(d): St) -> Result<StatusCode> {
    d.blocking(|d, eng| d.init(eng)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clone_repo(State(d): St, Json(req): Json<crate::local_api::CloneRequest>) -> Result<StatusCode> {
    d.clone_repo(req).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn confirm_harnesses(State(d): St) -> Result<StatusCode> {
    let _harnesses = d.harness_changes.lock().await;
    d.blocking(|d, eng| d.confirm_harnesses(eng)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_backup(
    State(d): St,
    Json(change): Json<crate::local_api::BackupChange>,
) -> Result<Json<Option<crate::local_api::BackupView>>> {
    Ok(Json(d.change_backup(change).await?))
}

async fn check_backup(State(d): St) -> Result<Json<Option<crate::local_api::BackupView>>> {
    Ok(Json(d.check_backup().await?))
}

async fn divergence(
    State(d): St,
    Query(q): Query<crate::local_api::DivergenceQuery>,
) -> Result<Json<crate::local_api::MergePreview>> {
    Ok(Json(d.reading(move |d| d.divergence(&q.source)).await?))
}

async fn resolve_divergence(
    State(d): St,
    Json(req): Json<crate::local_api::ResolveRequest>,
) -> Result<Json<PullResult>> {
    Ok(Json(d.resolve_divergence(req).await?))
}

async fn peers(State(d): St) -> Result<Json<PeersView>> {
    Ok(Json(d.reading(|d| d.peers_view()).await?))
}

async fn probe_peer(
    State(d): St,
    Json(req): Json<crate::local_api::ProbePeerRequest>,
) -> Result<Json<crate::local_api::PeerCheck>> {
    Ok(Json(d.probe_peer(req.destination.trim(), req.machine.as_deref()).await?))
}

async fn trust_host(
    State(d): St,
    Json(req): Json<crate::local_api::TrustHostRequest>,
) -> Result<Json<crate::local_api::PeerCheck>> {
    Ok(Json(d.trust_host(req.destination.trim(), &req.fingerprint, req.machine.as_deref()).await?))
}

async fn set_up_key(
    State(d): St,
    Json(req): Json<crate::local_api::SetUpKeyRequest>,
) -> Result<Json<crate::local_api::KeySetup>> {
    Ok(Json(d.set_up_key(req).await?))
}

async fn add_peer(State(d): St, Json(req): Json<crate::local_api::AddPeerRequest>) -> Result<Json<PeersView>> {
    Ok(Json(d.add_peer(req).await?))
}

async fn answer_peer(
    State(d): St,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<crate::local_api::AnswerPeerRequest>,
) -> Result<Json<PeersView>> {
    Ok(Json(d.answer_peer(&id, &req.request, req.accept).await?))
}

async fn remove_peer(State(d): St, UrlPath(id): UrlPath<String>) -> Result<Json<PeersView>> {
    Ok(Json(d.remove_peer(&id).await?))
}

async fn set_peer_destinations(
    State(d): St,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<crate::local_api::SetPeerDestinations>,
) -> Result<Json<PeersView>> {
    Ok(Json(d.set_peer_destinations(&id, req.destinations).await?))
}

async fn listen_for_peers(State(d): St, Json(req): Json<crate::local_api::ListenForPeers>) -> Result<Json<PeersView>> {
    Ok(Json(d.listen_for_peers(req.address.as_deref()).await?))
}

async fn tailnet(State(d): St) -> Json<crate::local_api::TailnetView> {
    Json(d.tailnet().await)
}

async fn let_peer_manage(
    State(d): St,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<crate::local_api::LetPeerManage>,
) -> Result<Json<PeersView>> {
    Ok(Json(d.let_peer_manage(&id, req.allow).await?))
}

async fn set_peer_assignment(
    State(d): St,
    UrlPath(id): UrlPath<String>,
    Json(changes): Json<crate::local_api::AssignmentChanges>,
) -> Result<Json<AssignmentUpdate>> {
    Ok(Json(d.set_peer_assignment(&id, changes).await?))
}

async fn copy_assignment(
    State(d): St,
    Json(req): Json<crate::local_api::CopyAssignmentRequest>,
) -> Result<Json<AssignmentUpdate>> {
    Ok(Json(d.copy_assignment(req).await?))
}

/// Binds the socket with mode 0600 in a 0700 directory of ours: an existing
/// directory that isn't is refused, so nobody else can reach (or swap) the
/// socket before its own mode is set. A stale socket is replaced; a live one
/// means another daemon is running. Anything else at the path is left alone
/// and refused.
pub(crate) async fn bind(path: &Path) -> anyhow::Result<PeerChecked> {
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
    if !fits_sun_path(path) {
        bail!(
            "the socket path {} is too long for a Unix socket here; set SK1LL_DAEMON_SOCKET to a shorter one",
            path.display()
        );
    }
    let dir = path.parent().context("socket path has no parent")?;
    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("creating {}", dir.display()))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("chmod {}", dir.display()))?;
    }
    check_private_dir(dir)?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_socket() => bail!(
            "{} exists and is not a socket; move it away, or set SK1LL_DAEMON_SOCKET to another path",
            path.display()
        ),
        Ok(_) => {
            if UnixStream::connect(path).await.is_ok() {
                bail!("another Daemon is already listening on {}", path.display());
            }
            std::fs::remove_file(path).with_context(|| format!("removing stale {}", path.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    }
    let listener = UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("chmod {}", path.display()))?;
    Ok(PeerChecked(listener))
}

/// `sockaddr_un.sun_path` holds the path and its NUL: 108 bytes on Linux.
fn fits_sun_path(path: &Path) -> bool {
    // SAFETY: sockaddr_un is plain data, for which all zeroes is valid.
    let addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    path.as_os_str().len() < addr.sun_path.len()
}

/// `dir` is a real directory (not a symlink) owned by us with mode 0700.
fn check_private_dir(dir: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(dir).with_context(|| format!("reading {}", dir.display()))?;
    if !meta.is_dir() {
        bail!("{} must be a directory, not a symlink or file", dir.display());
    }
    if meta.uid() != euid() {
        bail!("refusing to use {}: it is owned by uid {}, not by us ({})", dir.display(), meta.uid(), euid());
    }
    if meta.mode() & 0o777 != 0o700 {
        let mode = meta.mode() & 0o777;
        bail!("refusing to use {}: its mode is {mode:o}, it must be 700 (chmod 700 it)", dir.display());
    }
    Ok(())
}

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The API listener: drops connections whose peer is another user.
pub(crate) struct PeerChecked(UnixListener);

impl axum::serve::Listener for PeerChecked {
    type Io = UnixStream;
    type Addr = tokio::net::unix::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (stream, addr) = axum::serve::Listener::accept(&mut self.0).await;
            match stream.peer_cred() {
                Ok(cred) if cred.uid() == euid() => return (stream, addr),
                Ok(cred) => tracing::warn!("refused a local API connection from uid {}", cred.uid()),
                Err(e) => tracing::warn!("refused a local API connection: no peer credentials ({e})"),
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

// Handlers that only read never wait for the engine mutex, so they answer
// while a reconcile, a pull or a push runs: the Draft, the inventory, the
// conflicts and the recovery area come from the published Snapshot (brought
// up to date first when the engine is free, see `Daemon::caught_up`), and
// the rest is read from the repo as it is, through `Daemon::reading`.
//
// What the CLI's previews ask for (`status`, `list`, `render`, `sync
// --dry-run`, `diff`, `edit`, `harnesses`: `/repo`, `/skills`, `/sync`,
// `/harnesses...`, `/draft/diff`, `/items/editable`) only reads, through
// `Daemon::reading`, and never reconciles, here as in a read-only engine: a
// preview changes nothing, not even what a reconcile would bring in line.

async fn status(State(d): St) -> Json<StatusView> {
    Json(d.view())
}

/// The Snapshot a read answers from: with [`Fresh`], one that waits for a
/// running engine operation and reconciles first (see `Daemon::fresh`),
/// else the last one (see `Daemon::caught_up`).
async fn snapshot(q: Fresh, d: &Arc<Daemon>) -> Result<Arc<crate::daemon::Snapshot>> {
    // A read-only engine never reconciles: it plans in memory instead.
    if d.require_writer().is_err() {
        return Ok(Arc::new(d.reading(|d| d.preview_snapshot()).await?));
    }
    if q.fresh { d.fresh().await } else { d.caught_up().await }
}

async fn items(State(d): St, Query(q): Query<Fresh>) -> Result<Json<Vec<ItemView>>> {
    Ok(Json(snapshot(q, &d).await?.items()?))
}

/// Read from the working tree as it is: a preview (`sk1ll status`, `list`),
/// so it never reconciles, and an item still without its Item ID shows
/// without one. `?fresh=true` (see [`Fresh`]), for a caller about to
/// act on it (`sk1ll assign`): it waits for the engine and reconciles
/// first, so new items have their Item IDs.
async fn repo_content(State(d): St, Query(q): Query<Fresh>) -> Result<Json<crate::local_api::RepoContent>> {
    if q.fresh {
        d.fresh().await?;
    }
    Ok(Json(d.reading(|d| d.repo_content()).await?))
}

async fn editable(State(d): St, Query(q): Query<ItemQuery>) -> Result<Json<PathBuf>> {
    Ok(Json(d.reading(move |d| d.editable(&q.item)).await?))
}

async fn draft(State(d): St, Query(q): Query<Fresh>) -> Result<Json<Vec<DraftEntry>>> {
    Ok(Json(snapshot(q, &d).await?.draft()?))
}

async fn skills(State(d): St) -> Result<Json<Vec<sk1ll_core::content::ContentEntry>>> {
    Ok(Json(d.reading(|d| d.skills()).await?))
}

async fn skill_tree(
    State(d): St,
    Query(q): Query<sk1ll_core::content::ContentQuery>,
) -> Result<Json<Vec<sk1ll_core::content::FileEntry>>> {
    Ok(Json(d.reading(move |d| d.skill_tree(&q)).await?))
}

async fn skill_file(
    State(d): St,
    Query(q): Query<sk1ll_core::content::FileQuery>,
) -> Result<Json<sk1ll_core::content::FileContent>> {
    Ok(Json(d.reading(move |d| d.skill_file(&q)).await?))
}

async fn search_skills(
    State(d): St,
    Query(q): Query<crate::local_api::SearchQuery>,
) -> Result<Json<crate::local_api::SearchResults>> {
    Ok(Json(d.reading(move |d| d.search_skills(&q)).await?))
}

async fn lint(State(d): St) -> Result<Json<crate::local_api::LintReport>> {
    Ok(Json(d.reading(|d| d.lint()).await?))
}

async fn explain(
    State(d): St,
    Query(q): Query<crate::local_api::ExplainQuery>,
) -> Result<Json<crate::local_api::Explanation>> {
    Ok(Json(d.reading(move |d| d.explain(&q)).await?))
}

async fn edit_tags(
    State(d): St,
    Json(req): Json<crate::local_api::EditTags>,
) -> Result<Json<crate::local_api::ItemTags>> {
    Ok(Json(d.blocking(move |d, eng| d.edit_tags(eng, &req)).await?))
}

async fn write_skill_file(State(d): St, Json(req): Json<crate::local_api::WriteFileRequest>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.write_skill_file(eng, &req)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn diff(State(d): St, Query(q): Query<ItemQuery>) -> Result<Json<DiffView>> {
    Ok(Json(d.reading(move |d| d.diff(&q.item)).await?))
}

async fn commit_message(State(d): St, Query(q): Query<ItemsQuery>) -> Result<Json<CommitMessage>> {
    let items: Vec<String> = q.items.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
    Ok(Json(d.reading(move |d| d.commit_message(&items)).await?))
}

async fn commit(State(d): St, Json(req): Json<CommitRequest>) -> Result<Json<CommitResponse>> {
    Ok(Json(d.commit(req).await?))
}

async fn repair_ids(State(d): St) -> Result<Json<usize>> {
    Ok(Json(d.blocking(move |d, eng| d.repair_ids(eng)).await?))
}

async fn restore(State(d): St, Json(req): Json<RestoreRequest>) -> Result<Json<RestoreResponse>> {
    Ok(Json(d.restore(req).await?))
}

async fn pull(State(d): St) -> Result<Json<PullResult>> {
    Ok(Json(d.pull().await?))
}

async fn pull_keep(State(d): St, Json(req): Json<PullKeepRequest>) -> Result<Json<PullKeepResult>> {
    Ok(Json(d.pull_keep(req).await?))
}

async fn recovered(State(d): St, Query(q): Query<Fresh>) -> Result<Json<Vec<ConflictView>>> {
    Ok(Json(snapshot(q, &d).await?.recovered()?))
}

async fn conflicts(State(d): St, Query(q): Query<Fresh>) -> Result<Json<Vec<ConflictView>>> {
    Ok(Json(snapshot(q, &d).await?.conflicts()?))
}

async fn adopt_displaced(State(d): St, UrlPath(id): UrlPath<String>) -> Result<Json<PathBuf>> {
    let target = d.blocking(move |d, eng| d.resolve_displaced(eng, &id, true)).await?;
    Ok(Json(target.expect("a successful Adopt has a target")))
}

async fn discard_displaced(State(d): St, UrlPath(id): UrlPath<String>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.resolve_displaced(eng, &id, false)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn discard_recovered(
    State(d): St,
    Json(req): Json<DiscardRecoveredRequest>,
) -> Result<Json<DiscardRecoveredResult>> {
    Ok(Json(d.blocking(move |d, eng| d.discard_recovered(eng, &req.ids)).await?))
}

async fn dismiss_keep_notes(State(d): St) -> Result<Json<usize>> {
    Ok(Json(d.blocking(|d, eng| d.dismiss_keep_notes(eng)).await?))
}

async fn adopt(State(d): St, Json(t): Json<ConflictTarget>) -> Result<StatusCode> {
    d.adopt(t).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn adopt_unmanaged(State(d): St, Json(t): Json<ConflictTarget>) -> Result<StatusCode> {
    if t.kind != crate::local_api::ConflictKind::Skill {
        return Err(Error::BadRequest("only unmanaged skills can be adopted here".into()));
    }
    adopt(State(d), Json(t)).await
}

async fn overwrite(State(d): St, Json(t): Json<ConflictTarget>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.overwrite(eng, t)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn harnesses(State(d): St) -> Result<Json<Vec<HarnessView>>> {
    Ok(Json(d.reading(|d| d.harnesses()).await?))
}

async fn setup_harnesses(State(d): St) -> Result<Json<Vec<HarnessChoice>>> {
    Ok(Json(d.reading(|d| d.setup_harnesses()).await?))
}

async fn set_setup_harness(
    State(d): St,
    UrlPath(name): UrlPath<String>,
    Json(req): Json<SetHarnessEnabled>,
) -> Result<Json<Vec<HarnessChoice>>> {
    let _harnesses = d.harness_changes.lock().await;
    Ok(Json(d.blocking(move |d, eng| d.set_setup_harness(eng, &name, req.enabled)).await?))
}

async fn adopt_candidates(
    State(d): St,
    Json(req): Json<crate::local_api::AdoptCandidatesRequest>,
) -> Result<Json<Vec<crate::local_api::AdoptedCandidate>>> {
    let _harnesses = d.harness_changes.lock().await;
    Ok(Json(d.blocking(move |d, eng| d.adopt_candidates(eng, req)).await?))
}

async fn harness_candidates(
    State(d): St,
    Json(req): Json<crate::local_api::HarnessCandidatesRequest>,
) -> Result<Json<Vec<sk1ll_core::HarnessCandidate>>> {
    Ok(Json(d.reading(move |d| d.harness_candidates(&req.vars)).await?))
}

async fn suggest_instance(
    State(d): St,
    Json(req): Json<crate::local_api::InstanceRequest>,
) -> Result<Json<sk1ll_core::InstanceSuggestion>> {
    Ok(Json(d.reading(move |d| d.suggest_instance(&req)).await?))
}

async fn notifications_enabled(State(d): St) -> Result<Json<bool>> {
    Ok(Json(
        d.reading(|d| Ok(sk1ll_core::machine::MachineConfig::load(&d.cfg.machine_config)?.notifications.enabled))
            .await?,
    ))
}

async fn set_notifications(State(d): St, Json(enabled): Json<bool>) -> Result<Json<bool>> {
    let _harnesses = d.harness_changes.lock().await;
    d.blocking(move |d, _| Ok(sk1ll_core::machine::MachineConfig::set_notifications(&d.cfg.machine_config, enabled)?))
        .await?;
    Ok(Json(enabled))
}

async fn machine_config_path(State(d): St) -> Result<Json<std::path::PathBuf>> {
    Ok(Json(std::path::absolute(&d.cfg.machine_config).map_err(|error| Error::Internal(error.into()))?))
}

async fn harness_settings(State(d): St) -> Result<Json<HarnessSettings>> {
    Ok(Json(d.reading(|d| d.harness_settings()).await?))
}

async fn preview_harness(State(d): St, Json(req): Json<HarnessChangeRequest>) -> Result<Json<HarnessPreview>> {
    Ok(Json(d.reading(move |d| d.preview_harness(&req.change, req.copy_assignment_from.as_deref())).await?))
}

async fn apply_harness(State(d): St, Json(req): Json<HarnessChangeRequest>) -> Result<Json<HarnessApplied>> {
    Ok(Json(d.apply_harness_serialized(req).await?))
}

async fn take_out_harness(
    State(d): St,
    Json(req): Json<HarnessChangeRequest>,
) -> Result<Json<crate::local_api::HarnessTakenOut>> {
    Ok(Json(d.take_out_harness(req).await?))
}

async fn update_reviewed_import(
    State(d): St,
    UrlPath(name): UrlPath<String>,
    Json(body): Json<ReviewedImportUpdate>,
) -> Result<Json<ImportUpdated>> {
    Ok(Json(d.update_import(name, body.force, Some(body.expected)).await?))
}

async fn update_import(
    State(d): St,
    UrlPath(name): UrlPath<String>,
    Query(q): Query<UpdateImportQuery>,
) -> Result<Json<ImportUpdated>> {
    Ok(Json(d.update_import(name, q.force, None).await?))
}

async fn import_changes(
    State(d): St,
    UrlPath(name): UrlPath<String>,
    Query(q): Query<crate::local_api::ImportChangesQuery>,
) -> Result<Json<crate::local_api::ImportChanges>> {
    Ok(Json(d.import_changes(name, q.upstream).await?))
}

async fn resolve_import(State(d): St, Json(req): Json<ResolveImportRequest>) -> Result<Json<ResolvedSource>> {
    Ok(Json(d.resolve_import(req).await?))
}

async fn add_import(State(d): St, Json(req): Json<AddImportRequest>) -> Result<Json<ImportUpdated>> {
    Ok(Json(d.add_import(req).await?))
}

async fn update_imports(State(d): St, Json(req): Json<UpdateImportsRequest>) -> Result<Json<ImportsUpdated>> {
    Ok(Json(d.update_imports(req).await?))
}

async fn remove_import(State(d): St, Json(req): Json<RemoveImportRequest>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.remove_import(eng, &req.name, req.force)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn fork(State(d): St, Json(req): Json<ImportName>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.fork(eng, &req.name)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn sync(State(d): St, Json(req): Json<SyncRequest>) -> Result<impl IntoResponse> {
    if req.dry_run {
        return Ok((StatusCode::OK, Json(d.reading(move |d| d.preview_sync(req.force)).await?)));
    }
    let result = d.blocking(move |d, eng| d.sync(eng, req.force, req.fingerprint.as_deref())).await?;
    let status = if result.fingerprint.is_some() { StatusCode::CONFLICT } else { StatusCode::OK };
    Ok((status, Json(result)))
}

async fn preview_sync(State(d): St, Query(query): Query<SyncPreviewQuery>) -> Result<Json<SyncResult>> {
    Ok(Json(d.reading(move |d| d.preview_sync(query.force)).await?))
}

async fn render_instructions(State(d): St, UrlPath(name): UrlPath<String>) -> Result<Json<Vec<InstructionPreview>>> {
    Ok(Json(d.reading(move |d| d.render_instructions(&name)).await?))
}

async fn push(State(d): St) -> Result<Json<PushResult>> {
    Ok(Json(d.push().await?))
}

async fn assignment(State(d): St) -> Result<Json<AssignmentSnapshot>> {
    Ok(Json(d.reading(|d| d.store.get(d)).await?))
}

async fn set_assignment(
    State(d): St,
    Json(changes): Json<sk1ll_proto::AssignmentChanges>,
) -> Result<Json<AssignmentUpdate>> {
    Ok(Json(d.write_assignment(AssignmentWrite::Changes(changes), AssignmentOrigin::Local).await?))
}

async fn set_harness_assignment(
    State(d): St,
    UrlPath(harness): UrlPath<String>,
    Json(body): Json<sk1ll_proto::SetHarnessAssignment>,
) -> Result<Json<AssignmentUpdate>> {
    let write = AssignmentWrite::Harness { harness, enabled: body.enabled };
    Ok(Json(d.write_assignment(write, AssignmentOrigin::Local).await?))
}

async fn copy_harness_assignment(
    State(d): St,
    Json(copy): Json<crate::local_api::HarnessCopyRequest>,
) -> Result<Json<AssignmentUpdate>> {
    d.reading({
        let copy = copy.clone();
        move |d| {
            d.require_repo()?;
            d.known_harness(&copy.from)?;
            d.known_harness(&copy.to)
        }
    })
    .await?;
    Ok(Json(d.copy_harness_assignment(&copy.from, &copy.to).await?))
}

async fn rename_harness(
    State(d): St,
    Json(rename): Json<crate::local_api::HarnessRenameRequest>,
) -> Result<Json<crate::local_api::HarnessRenameResult>> {
    Ok(Json(d.rename_harness(rename).await?))
}

async fn events(State(d): St) -> impl IntoResponse {
    let rx = d.subscribe_events();
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let event = match rx.recv().await {
            Ok(e) => e,
            // Missed some: a status hint makes the client re-fetch.
            Err(RecvError::Lagged(_)) => Event::Status,
            Err(RecvError::Closed) => return None,
        };
        let sse = sse::Event::default().event(event.name()).json_data(&event).expect("serializing plain data");
        Some((Ok::<_, Infallible>(sse), rx))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn create_item(State(d): St, Json(req): Json<crate::local_api::CreateItemRequest>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.create_item(eng, req)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_item(State(d): St, Json(req): Json<crate::local_api::DeleteItemRequest>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.delete_item(eng, req)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn rename_item(
    State(d): St,
    Json(req): Json<crate::local_api::RenameItemRequest>,
) -> Result<Json<crate::local_api::RenameItemResponse>> {
    Ok(Json(d.blocking(move |d, eng| d.rename_item(eng, req)).await?))
}

/// A conflict is named by what a client listed, or by what it just did in a
/// harness: one missing from the last Snapshot (an engine operation was
/// running, so the read could not catch up) is looked up in a fresh one
/// before it counts as gone.
async fn conflict_diff(State(d): St, Json(req): Json<crate::local_api::ConflictDiffRequest>) -> Result<Json<DiffView>> {
    let mut snapshot = d.caught_up().await?;
    if let crate::local_api::ConflictDiffRequest::Target(target) = &req
        && !matches!(snapshot.conflict(target), Ok(Some(_)))
    {
        snapshot = d.fresh().await?;
    }
    Ok(Json(d.reading(move |d| d.conflict_diff(&req, &snapshot)).await?))
}

async fn imports(State(d): St) -> Result<Json<crate::local_api::ImportsView>> {
    Ok(Json(d.local_imports(false).await?))
}

async fn check_imports(State(d): St) -> Result<Json<crate::local_api::ImportsView>> {
    Ok(Json(d.local_imports(true).await?))
}
