//! The server: a self-hosted server that hosts the fleet's canonical bare repo
//! (git smart HTTP under `/git/`), holds each machine's assignment and its
//! log, collects status from daemons over WebSockets, and nudges them to pull
//! after every push (ADR 0001, ADR 0002).

mod api;
mod assign;
pub mod config;
mod db;
mod error;
mod git;

pub use git::check_push;
mod imports;
mod ws;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Context;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use sk1ll_proto::{
    AssignmentSnapshot, ErrorBody, ImportsView, ItemId, ItemRef, PROTOCOL_HEADER, PROTOCOL_VERSION, Scope,
    ServerMessage,
};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

pub use config::Config;
use error::{ApiError, Result};

/// Shared server state.
pub struct Server {
    config: Config,
    /// The baseline branch (`refs/heads/<name>`), decided once at startup.
    branch: String,
    /// Only ever locked on a blocking thread, through [`Server::db`].
    db: Arc<Mutex<Connection>>,
    /// Live daemon sessions by machine id; a newer one replaces (and cancels)
    /// an older. Locked briefly, never across an `.await` or the DB lock.
    conns: Mutex<HashMap<String, ws::Handle>>,
    next_conn: AtomicU64,
    /// Last baseline the server read.
    baseline: Mutex<Baseline>,
    /// Held across a whole push: receive-pack and the pass after it.
    push_lock: Arc<tokio::sync::Mutex<()>>,
    /// Stops the pushes each machine has running or in line, for its removal.
    push_stops: Mutex<HashMap<String, CancellationToken>>,
    /// Reject pushes until restart if a backend may still be writing refs.
    push_degraded: AtomicBool,
    imports: Mutex<ImportsView>,
    imports_due: Notify,
    /// Failed join attempts still allowed; see [`Server::take_join_attempt`].
    join_budget: Mutex<JoinBudget>,
}

/// A token bucket of join attempts: each attempt takes one, a successful
/// join gives it back, and one comes back every `join_failure_every`.
struct JoinBudget {
    left: f64,
    at: tokio::time::Instant,
}

/// HEAD as last read, and the last commit whose items were listed. They
/// differ while listing HEAD fails.
#[derive(Default)]
struct Baseline {
    head: Option<String>,
    inventory: Option<Inventory>,
    head_stale: bool,
}

/// A commit and the skills and rules in its tree, with their Item IDs.
#[derive(Clone)]
struct Inventory {
    commit: String,
    items: Arc<Vec<(ItemRef, ItemId)>>,
}

/// Who made an authenticated request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// The bootstrap token (`SK1LL_SERVER_ADMIN_TOKEN`); manages the whole fleet.
    Admin,
    /// A joined machine, with the scope of the join code it joined with and
    /// the hash of the token it authenticated with.
    Machine { id: String, scope: Scope, token_hash: String },
}

impl Caller {
    /// Name recorded as a log entry's author.
    pub fn author(&self) -> &str {
        match self {
            Self::Admin => "admin",
            Self::Machine { id, .. } => id,
        }
    }

    /// The caller as the database has it now, for a write to recheck inside
    /// its transaction: a request authenticated before its machine was
    /// removed (or removed and joined again with another scope) must not act
    /// on the old token or scope. 401 once the token is gone.
    pub fn current(&self, conn: &Connection) -> Result<Self> {
        match self {
            Self::Admin => Ok(Self::Admin),
            Self::Machine { id, token_hash, .. } => match db::machine_for_token(conn, token_hash)? {
                Some((current, scope)) if current == *id => {
                    Ok(Self::Machine { id: current, scope, token_hash: token_hash.clone() })
                }
                _ => Err(ApiError::Unauthorized),
            },
        }
    }

    /// Refuses (403) unless the caller manages the whole fleet. `what` says
    /// what was refused, e.g. "create join codes".
    pub fn require_fleet(&self, what: &str) -> Result<()> {
        match self {
            Self::Machine { id, scope: Scope::SelfOnly, .. } => Err(ApiError::Forbidden(format!(
                "machine `{id}` joined with a self-only join code and may not {what}; \
                 ask a machine with fleet scope or the server's admin"
            ))),
            _ => Ok(()),
        }
    }

    /// Refuses (403) unless the caller may change `machine`: its assignment,
    /// undoing log entries for it, or removing it. Checked before the
    /// machine is looked up, so a refusal doesn't depend on whether it exists.
    pub fn require_machine(&self, machine: &str) -> Result<()> {
        match self {
            Self::Machine { id, scope: Scope::SelfOnly, .. } if id != machine => Err(ApiError::Forbidden(format!(
                "machine `{id}` joined with a self-only join code and may only manage itself, not `{machine}`"
            ))),
            _ => Ok(()),
        }
    }
}

impl Server {
    /// Creates the data dir, bare repo and database as needed.
    pub async fn open(config: Config) -> anyhow::Result<Arc<Self>> {
        let (data_dir, repo, db_path) = (config.data_dir.clone(), config.repo_dir(), config.db_path());
        let push_check = config.push_check.clone();
        let (conn, branch, fleet_machine) = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&data_dir).with_context(|| format!("creating {}", data_dir.display()))?;
            git::init_bare(&repo)?;
            git::init_baseline(&repo)?;
            let branch = git::configure_pushes(&repo, push_check.as_deref())?;
            let conn = db::open(&db_path)?;
            let fleet_machine = db::machines(&conn)?.iter().any(|m| m.scope == Scope::Fleet);
            anyhow::Ok((conn, branch, fleet_machine))
        })
        .await??;
        let baseline = match git::head(&config.repo_dir(), &branch).await? {
            git::Head::Commit(commit) => Baseline { head: Some(commit), ..Baseline::default() },
            git::Head::Unborn => Baseline::default(),
        };
        if config.admin_token.is_none() {
            tracing::warn!("SK1LL_SERVER_ADMIN_TOKEN is not set: only joined machines can create join codes");
        } else if fleet_machine {
            tracing::warn!(
                "SK1LL_SERVER_ADMIN_TOKEN is set, but a machine with fleet scope has joined and can do what it does; \
                 unset it and restart"
            );
        }
        if config.import_checks && config.import_hosts.is_none() {
            tracing::warn!(
                "import checks may contact any host a pushed manifest names, including ones on the server's network; \
                 set SK1LL_SERVER_IMPORT_HOSTS or SK1LL_SERVER_IMPORT_CHECKS=off"
            );
        }
        Ok(Arc::new(Self {
            branch,
            db: Arc::new(Mutex::new(conn)),
            conns: Mutex::default(),
            next_conn: AtomicU64::new(1),
            baseline: Mutex::new(baseline),
            push_lock: Arc::default(),
            push_stops: Mutex::default(),
            push_degraded: AtomicBool::new(false),
            imports: Mutex::default(),
            imports_due: Notify::new(),
            join_budget: Mutex::new(JoinBudget {
                left: f64::from(config.join_failures_burst),
                at: tokio::time::Instant::now(),
            }),
            config,
        }))
    }

    pub fn router(self: &Arc<Self>) -> Router {
        Router::new()
            .nest("/api", api::routes().layer(middleware::from_fn(check_protocol)))
            .route("/git/{*path}", any(git::http))
            .route("/healthz", get(healthz))
            .layer(middleware::from_fn(announce_protocol))
            .with_state(self.clone())
    }

    /// Runs `f` on the database on a blocking thread, so neither SQLite nor
    /// waiting for the connection ever stalls an async worker.
    async fn db<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let db = self.db.clone();
        blocking(move || f(&mut lock(&db))).await
    }

    /// HEAD as last read; `None` while the repo is empty.
    fn head(&self) -> Option<String> {
        lock(&self.baseline).head.clone()
    }

    /// Reads the baseline branch from the repo, never from the cache.
    async fn read_head(&self) -> anyhow::Result<git::Head> {
        git::head(&self.config.repo_dir(), &self.branch).await
    }

    /// The items of the last baseline listed, with their Item IDs; empty
    /// while the repo is. Lags HEAD while listing it fails, which naming log
    /// entries and materializing defaults can live with.
    fn baseline_items(&self) -> Arc<Vec<(ItemRef, ItemId)>> {
        lock(&self.baseline).inventory.as_ref().map(|i| i.items.clone()).unwrap_or_default()
    }

    /// The items of the baseline as it is now: HEAD is read again, and its
    /// items listed unless they are cached. For finding orphans, which must
    /// not take an item a push just added for gone.
    async fn live_items(&self) -> Result<Arc<Vec<(ItemRef, ItemId)>>> {
        let unavailable = |e: anyhow::Error| {
            tracing::error!("reading the baseline: {e:#}");
            ApiError::Unavailable("the server can't read the baseline right now; try again later".into())
        };
        match self.read_head().await.map_err(unavailable)? {
            git::Head::Commit(commit) => self.inventory(&commit).await.map_err(unavailable),
            git::Head::Unborn => Ok(Arc::default()),
        }
    }

    /// The items at `commit`, from the cache when it holds that commit, else
    /// listed (and cached).
    async fn inventory(&self, commit: &str) -> anyhow::Result<Arc<Vec<(ItemRef, ItemId)>>> {
        if let Some(i) = lock(&self.baseline).inventory.as_ref().filter(|i| i.commit == commit) {
            return Ok(i.items.clone());
        }
        let inventory = git::item_ids_at(&self.config.repo_dir(), commit).await?;
        // The pre-receive hook refuses a baseline without them (see
        // `git::check_push`), so every item has an Item ID of its own.
        if let Some(problems) = inventory.id_problems() {
            anyhow::bail!("baseline {commit} is unusable: {problems}");
        }
        let items: Arc<Vec<_>> = Arc::new(
            inventory.items.into_iter().map(|(item, id)| (item, id.expect("id_problems found none missing"))).collect(),
        );
        let mut baseline = lock(&self.baseline);
        if baseline.head.as_deref() == Some(commit) {
            baseline.inventory = Some(Inventory { commit: commit.to_string(), items: items.clone() });
        }
        Ok(items)
    }

    /// Takes one join attempt from the budget, or refuses while failed
    /// attempts have used it up. Give it back with [`Server::refund_join_attempt`]
    /// unless the attempt failed on its code.
    fn take_join_attempt(&self) -> Result<()> {
        let mut budget = lock(&self.join_budget);
        let now = tokio::time::Instant::now();
        let every = self.config.join_failure_every.as_secs_f64();
        let refilled = now.saturating_duration_since(budget.at).as_secs_f64() / every;
        budget.left = (budget.left + refilled).min(f64::from(self.config.join_failures_burst));
        budget.at = now;
        if budget.left < 1.0 {
            let wait = ((1.0 - budget.left) * every).ceil();
            return Err(ApiError::TooManyRequests(format!(
                "too many failed join attempts; try again in {wait} seconds"
            )));
        }
        budget.left -= 1.0;
        Ok(())
    }

    fn refund_join_attempt(&self) {
        let mut budget = lock(&self.join_budget);
        budget.left = (budget.left + 1.0).min(f64::from(self.config.join_failures_burst));
    }

    pub async fn authenticate(&self, token: &str) -> Result<Caller> {
        if token.is_empty() {
            return Err(ApiError::Unauthorized);
        }
        if let Some(admin) = &self.config.admin_token
            && Sha256::digest(admin.as_bytes()) == Sha256::digest(token.as_bytes())
        {
            return Ok(Caller::Admin);
        }
        let token_hash = hash(token);
        let hash = token_hash.clone();
        self.db(move |conn| db::machine_for_token(conn, &hash))
            .await?
            .map(|(id, scope)| Caller::Machine { id, scope, token_hash })
            .ok_or(ApiError::Unauthorized)
    }

    /// Registers a daemon session, cancelling the one it replaces. Only
    /// called under the DB lock, after checking the session's token, so it
    /// is ordered with [`Server::remove_machine`].
    fn connect(&self, machine: &str, handle: ws::Handle) {
        let old = lock(&self.conns).insert(machine.to_string(), handle);
        if let Some(old) = old {
            tracing::info!("{machine}: a newer connection replaces session {}", old.id);
            old.cancel();
        }
    }

    fn disconnect(&self, machine: &str, conn: u64) {
        let mut conns = lock(&self.conns);
        if conns.get(machine).is_some_and(|c| c.id == conn) {
            conns.remove(machine);
        }
    }

    /// Whether session `conn` is still the machine's registered one.
    fn is_current(&self, machine: &str, conn: u64) -> bool {
        lock(&self.conns).get(machine).is_some_and(|c| c.id == conn)
    }

    fn is_connected(&self, machine: &str) -> bool {
        lock(&self.conns).contains_key(machine)
    }

    /// Removes and cancels the machine's session if it authenticated with
    /// `token_hash`, so revoking a removed token never ends the session of a
    /// machine that joined again under the same id. The session is told
    /// `Revoked` if its socket isn't stalled.
    fn revoke(&self, machine: &str, token_hash: &str) {
        let mut conns = lock(&self.conns);
        if conns.get(machine).is_some_and(|h| h.token_hash == token_hash)
            && let Some(h) = conns.remove(machine)
        {
            h.revoke();
        }
    }

    fn broadcast(&self, msg: &ServerMessage) {
        for (machine, c) in lock(&self.conns).iter() {
            c.send(machine, msg.clone());
        }
    }

    /// Hands the machine's session `snapshot` unless it already has a newer one.
    fn publish_assignment(&self, machine: &str, snapshot: AssignmentSnapshot) {
        if let Some(c) = lock(&self.conns).get(machine) {
            c.publish(snapshot);
        }
    }

    /// Removes `machine` (logged) and revokes its session. Holds the push
    /// lock, so a push either rechecks its token after the removal and is
    /// refused, or finishes before the machine goes. The machine's own pushes
    /// are stopped, so a slow one can't hold up its removal. The
    /// session is revoked under the DB lock that sessions register under, and
    /// only if it holds the removed token.
    /// The guard moves onto the database work's thread before that waits
    /// for the database, so dropping this future (a caller that disconnects)
    /// can't let a push in before the removal commits.
    async fn remove_machine(self: &Arc<Self>, caller: Caller, machine: String) -> Result<()> {
        {
            let (caller, machine) = (caller.clone(), machine.clone());
            self.db(move |conn| caller.current(conn)?.require_machine(&machine)).await?;
        }
        // In line first: a push the machine starts from here on waits behind
        // the removal, and those it started before are stopped.
        let (push, ()) = tokio::join!(biased; self.lock_push(), async {
            if let Some(stop) = lock(&self.push_stops).remove(&machine) {
                stop.cancel();
            }
        });
        let (server, author, now) = (self.clone(), caller.author().to_string(), now());
        blocking(move || {
            let _push = push;
            sk1ll_core::failpoint!(ServerRemovalEntered, &server.config.repo_dir());
            let conn = &mut lock(&server.db);
            caller.current(conn)?.require_machine(&machine)?;
            let token_hash = db::token_hash(conn, &machine)?;
            assign::remove_machine(conn, &machine, &author, now)?;
            if let Some(token_hash) = token_hash {
                server.revoke(&machine, &token_hash);
            }
            Ok(())
        })
        .await
    }

    /// A push moves HEAD and nudges the machines. Inventory is read on
    /// demand by operations that need it.
    async fn after_push(self: &Arc<Self>) {
        if self.refresh_head().await.is_ok() {
            return;
        }
        {
            let mut baseline = lock(&self.baseline);
            if baseline.head_stale {
                return;
            }
            baseline.head_stale = true;
        }
        let server = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let Some(server) = server.upgrade() else { break };
                let _push = server.push_lock.lock().await;
                if !lock(&server.baseline).head_stale || server.refresh_head().await.is_ok() {
                    break;
                }
            }
        });
    }

    async fn refresh_head(&self) -> anyhow::Result<()> {
        let new = match self.read_head().await {
            Ok(git::Head::Commit(commit)) => Some(commit),
            Ok(git::Head::Unborn) => None,
            Err(error) => {
                tracing::error!("reading HEAD after push: {error:#}");
                return Err(error);
            }
        };
        {
            let mut baseline = lock(&self.baseline);
            baseline.head_stale = false;
            if baseline.head == new {
                return Ok(());
            }
            baseline.head = new.clone();
        }
        if let Some(baseline) = new {
            tracing::info!("baseline is now {baseline}");
            self.broadcast(&ServerMessage::Nudge { baseline });
        }
        self.imports_due.notify_one();
        Ok(())
    }

    /// Waits for the push lock, in line behind earlier waiters.
    async fn lock_push(&self) -> tokio::sync::OwnedMutexGuard<()> {
        let acquire = self.push_lock.clone().lock_owned();
        // Tests order requests on the lock by when each joins the line,
        // which is after the first poll that finds it held.
        #[cfg(feature = "failpoints")]
        let acquire = async {
            let mut acquire = std::pin::pin!(acquire);
            if let std::task::Poll::Ready(guard) = futures_util::poll!(acquire.as_mut()) {
                return guard;
            }
            sk1ll_core::failpoint!(ServerPushLockQueued, &self.config.repo_dir());
            acquire.await
        };
        acquire.await
    }

    /// Cancelled once `caller`'s machine is being removed.
    fn push_stop(&self, caller: &Caller) -> CancellationToken {
        match caller {
            Caller::Admin => CancellationToken::new(),
            Caller::Machine { id, .. } => lock(&self.push_stops).entry(id.clone()).or_default().clone(),
        }
    }

    async fn inventory_lock(&self) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        let push = self.lock_push().await;
        if self.push_degraded.load(Ordering::SeqCst) {
            return Err(ApiError::Unavailable("git push state is degraded; restart the Server".into()));
        }
        Ok(push)
    }
}

/// Runs `f` on a blocking thread.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("database task failed: {e}")))?
}

/// Refuses an `/api` request from a peer that speaks another protocol version
/// (426, with the reason). Requests without the header are let through.
async fn check_protocol(request: Request, next: Next) -> Response {
    let theirs = request.headers().get(PROTOCOL_HEADER).map(|v| v.to_str().unwrap_or("?").trim().to_string());
    match theirs {
        Some(v) if v != PROTOCOL_VERSION.to_string() => {
            let error = sk1ll_proto::protocol_mismatch(&v);
            tracing::warn!("{error}");
            (StatusCode::UPGRADE_REQUIRED, axum::Json(ErrorBody { error })).into_response()
        }
        _ => next.run(request).await,
    }
}

/// Tags every response with the server's protocol and release versions.
async fn announce_protocol(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(PROTOCOL_HEADER, HeaderValue::from(PROTOCOL_VERSION));
    headers.insert(sk1ll_proto::VERSION_HEADER, HeaderValue::from_static(env!("CARGO_PKG_VERSION")));
    response
}

async fn healthz(State(server): State<Arc<Server>>) -> Response {
    let degraded = server.push_degraded.load(Ordering::SeqCst);
    let status = if degraded { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::OK };
    (
        status,
        axum::Json(serde_json::json!({
            "status": if degraded { "degraded" } else { "ok" },
            "push_degraded": degraded,
            "version": sk1ll_core::VERSION,
            "protocol": PROTOCOL_VERSION,
        })),
    )
        .into_response()
}

/// Binds `config.bind` and serves until Ctrl-C / SIGTERM.
pub async fn run(config: Config) -> anyhow::Result<()> {
    let listener = TcpListener::bind(config.bind).await.with_context(|| format!("binding {}", config.bind))?;
    serve(config, listener).await
}

/// Serves on `listener` (tests pass an ephemeral one).
pub async fn serve(config: Config, listener: TcpListener) -> anyhow::Result<()> {
    let server = Server::open(config).await?;
    tokio::spawn(imports::poll(server.clone()));
    tracing::info!("sk1ll-server {} listening on {}", sk1ll_core::VERSION, listener.local_addr()?);
    axum::serve(listener, server.router()).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn hash(secret: &str) -> String {
    hex(&Sha256::digest(secret.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("OS random source");
    buf
}

/// Machine ids, harness and item names: 1-128 of `[A-Za-z0-9._-]`, not starting with `.`.
fn check_name(what: &str, s: &str) -> Result<()> {
    let ok = !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok { Ok(()) } else { Err(ApiError::BadRequest(format!("invalid {what} `{s}`"))) }
}
