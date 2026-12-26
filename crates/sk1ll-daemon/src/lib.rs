//! `sk1ll-daemon` keeps local harnesses matching the draft and assignment.
//! The CLI and GUI use its local API ([`client`]). Without `daemon.json`, it
//! runs standalone against the same repo and machine-local assignment as the
//! direct CLI. Joined machines use the fleet's repo and assignment snapshots.
//!
//! - The machine lock ([`MachineLock`]) is held for the daemon's whole life,
//!   taken before it reads any of the Machine's state; core's engine lock on
//!   the repo too while it manages one.
//! - File watches and periodic reconciliation apply local changes in both modes.
//! - Standalone commits stay local; explicit push/pull use the repo's origin.
//! - Joined commits push immediately or queue while offline. Assignment arrives
//!   as revisioned snapshots, and writes follow the status on the same session.
//! - Conflicts are reported, never overwritten without an explicit action.
//! - Fleet credentials live in daemon.json; git gets them through the process
//!   environment ([`auth`]). Standalone never opens a server session.

mod api;
pub mod auth;
pub mod client;
mod config;
mod daemon;
mod error;
pub mod join;
mod lifecycle;
pub mod local;
pub mod local_api;
mod machine_lock;
mod notifications;
mod remote;
mod server;
pub mod service;
pub mod state;
mod store;
mod watch;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail};
pub use config::{Config, locate_repo, parse_duration};
use daemon::Daemon;
pub use join::{JoinOptions, Joined, join, join_or_rejoin};
pub use machine_lock::MachineLock;
pub use state::DaemonState;

static PREPARED: AtomicBool = AtomicBool::new(false);

/// The registration ([`DaemonState::registration_key`]) whose credentials
/// [`prepare_process`] gave git, and the one this process replaced itself for
/// ([`RESTARTED_FOR`]).
static CREDENTIALS: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));

/// Tells a process started by [`replace_process`] which registration it was
/// started for, so that it never replaces itself for the same one again.
const RESTARTED_FOR: &str = "SK1LL_DAEMON_RESTARTED_FOR";

/// Sets up the process environment for a daemon: git must never prompt, never
/// writes the index for a command that only reads (the local API's readers
/// run beside the engine, see [`auth::git_read_only_env`]), and authenticates to the server with this machine's credentials (see [`auth`]).
///
/// # Safety
///
/// Changes the process environment, so it must run before any other thread
/// exists (in `main`, before the async runtime starts).
pub unsafe fn prepare_process(cfg: &Config) -> anyhow::Result<()> {
    // SAFETY: the caller guarantees no other thread runs.
    unsafe { std::env::set_var("GIT_TERMINAL_PROMPT", "0") };
    // Before the credentials: each merge reads what is already set.
    for (k, v) in auth::git_read_only_env() {
        // SAFETY: as above.
        unsafe { std::env::set_var(k, v) };
    }
    let restarted_for = std::env::var(RESTARTED_FOR).ok();
    // SAFETY: as above.
    unsafe { std::env::remove_var(RESTARTED_FOR) };
    let state = DaemonState::load(&cfg.state)?;
    *daemon::lock(&CREDENTIALS) = (state.as_ref().map(DaemonState::registration_key), restarted_for);
    if let Some(state) = state {
        for (k, v) in auth::git_credentials_env(&state) {
            // SAFETY: as above.
            unsafe { std::env::set_var(k, v) };
        }
    }
    // Core's recovery area and import cache follow the configuration too.
    sk1ll_core::paths::use_dirs(sk1ll_core::paths::Dirs { state: cfg.state_dir.clone(), cache: cfg.cache_dir.clone() });
    PREPARED.store(true, Ordering::SeqCst);
    Ok(())
}

/// Replaces this process with a fresh copy of itself (same PID, same
/// arguments), for `registration` if that is why. Returns only if it fails.
fn replace_process(registration: Option<&str>) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    match std::env::current_exe() {
        Ok(exe) => std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .envs(registration.map(|key| (RESTARTED_FOR, key)))
            .exec(),
        Err(e) => e,
    }
}

/// A join that ended while the daemon waited for the machine lock stored
/// another registration than [`prepare_process`] read: git's credentials are
/// the old one's (or none), and only a new process can get others. Replaces
/// this one then, before it has bound its socket or changed the repo.
fn check_credentials(d: &Daemon) -> anyhow::Result<()> {
    let Ok(state) = d.ident.joined() else { return Ok(()) };
    let loaded = state.registration_key();
    let (prepared, restarted_for) = daemon::lock(&CREDENTIALS).clone();
    if prepared.as_ref() == Some(&loaded) {
        return Ok(());
    }
    if restarted_for.as_ref() == Some(&loaded) {
        bail!("{} still changes while the daemon starts; not starting", d.cfg.state.display());
    }
    tracing::info!("this Machine joined while the daemon was starting; restarting to use the new credentials");
    Err(replace_process(Some(&loaded))).context("restarting to use the new credentials")
}

/// `setup` goes on with an engine after a join of its own: that one knows
/// about the new registration (and its steps need no git credentials).
fn joined_here(state: &DaemonState) {
    daemon::lock(&CREDENTIALS).0 = Some(state.registration_key());
}

/// As [`check_credentials`], for a command's engine: a command can't start
/// over by itself, so it stops before it has done anything.
fn check_command_credentials(state: Option<&DaemonState>) -> anyhow::Result<()> {
    let loaded = state.map(DaemonState::registration_key);
    if loaded.is_some() && loaded != daemon::lock(&CREDENTIALS).0 {
        bail!("this Machine joined a fleet while the command was starting; run the command again");
    }
    Ok(())
}

/// How long a starting daemon waits for a command's engine to end.
const MACHINE_LOCK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// Runs until Ctrl-C / SIGTERM, standalone when daemon.json is absent.
/// Takes the machine lock before it reads anything of the Machine, waiting
/// a while for a command's engine to end; fails if another process still
/// holds it, or holds the repo's engine lock.
///
/// [`prepare_process`] must have been called first.
pub async fn run(cfg: Config) -> anyhow::Result<()> {
    if !PREPARED.load(Ordering::SeqCst) {
        bail!("sk1ll_daemon::prepare_process must run before sk1ll_daemon::run");
    }
    sk1ll_core::git::require_git(sk1ll_core::git::MIN_VERSION)?;
    let d = Daemon::start(cfg, MACHINE_LOCK_PATIENCE).await?;
    check_credentials(&d)?;
    let listener = api::bind(&d.cfg.socket).await?;
    tracing::info!("sk1ll daemon {}: local API on {}", sk1ll_core::VERSION, d.cfg.socket.display());
    let socket = d.cfg.socket.clone();
    if let Err(e) = d.blocking(|d, eng| d.lock_repo(eng)).await {
        let _ = std::fs::remove_file(&socket);
        bail!("{e}; not starting");
    }
    if d.is_revoked() {
        tracing::warn!("this machine was removed from the fleet; not managing it (join again to resume)");
    } else {
        match d.startup().await {
            Err(error::Error::Conflict(e)) if e.contains("another sk1ll process") => {
                let _ = std::fs::remove_file(&socket);
                bail!("{e}; not starting");
            }
            Err(e) => d.set_error(format!("startup: {e}")),
            Ok(()) => {}
        }
        tokio::spawn(daemon::reconcile_loop(d.clone()));
        tokio::spawn(watch::run(d.clone()));
        d.remote.run(&d);
    }
    let notifications = tokio::spawn(notifications::run(d.clone()));
    let served = tokio::select! {
        r = axum::serve(listener, api::router(d)) => r.context("serving the local API"),
        () = shutdown() => Ok(()),
    };
    notifications.abort();
    let _ = std::fs::remove_file(&socket);
    served
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    tokio::select! { () = ctrl_c => {}, () = term => {} }
    tracing::info!("shutting down");
}

/// Sets up logging (`RUST_LOG`, default `info`) for a daemon process.
pub fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
}
