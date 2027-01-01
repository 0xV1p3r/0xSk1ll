//! `sk1ll-daemon` keeps this Machine's harnesses matching the draft and
//! assignment. The CLI and GUI use its local API ([`client`]).
//!
//! - The machine lock ([`MachineLock`]) is held for the daemon's whole life,
//!   taken before it reads any of the Machine's state; core's engine lock on
//!   the repo too.
//! - File watches and periodic reconciliation apply local changes.
//! - Commits are local. Linked Machines get them directly, over SSH or a
//!   port the user opened ([`peers`]); push and pull use the repo's Git remote, if it has one,
//!   as a backup, with the user's own Git credentials.
//! - Conflicts are reported, never overwritten without an explicit action.

mod activity;
mod api;
pub mod auth;
pub mod client;
mod config;
mod daemon;
mod error;
mod lifecycle;
pub mod local;
pub mod local_api;
mod machine_lock;
mod notifications;
mod peers;
pub mod service;
pub mod state;
mod store;
mod watch;

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail};
pub use config::{Config, locate_repo, parse_duration};
use daemon::Daemon;
pub use machine_lock::MachineLock;
pub use peers::serve as serve_peer;

static PREPARED: AtomicBool = AtomicBool::new(false);

/// Sets up the process environment for a daemon: git must never prompt, never
/// writes the index for a command that only reads (the local API's readers
/// run beside the engine, see [`auth::git_read_only_env`]).
///
/// # Safety
///
/// Changes the process environment, so it must run before any other thread
/// exists (in `main`, before the async runtime starts).
pub unsafe fn prepare_process(cfg: &Config) -> anyhow::Result<()> {
    // SAFETY: the caller guarantees no other thread runs.
    unsafe { std::env::set_var("GIT_TERMINAL_PROMPT", "0") };
    for (k, v) in auth::git_read_only_env() {
        // SAFETY: as above.
        unsafe { std::env::set_var(k, v) };
    }
    // Core's recovery area and import cache follow the configuration too.
    sk1ll_core::paths::use_dirs(sk1ll_core::paths::Dirs { state: cfg.state_dir.clone(), cache: cfg.cache_dir.clone() });
    PREPARED.store(true, Ordering::SeqCst);
    Ok(())
}

/// How long a starting daemon waits for a command's engine to end.
const MACHINE_LOCK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// Runs until Ctrl-C / SIGTERM.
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
    let listener = api::bind(&d.cfg.socket).await?;
    tracing::info!("sk1ll daemon {}: local API on {}", sk1ll_core::VERSION, d.cfg.socket.display());
    let socket = d.cfg.socket.clone();
    let peer_socket = d.cfg.peer_socket();
    let peer_listener = api::bind(&peer_socket).await?;
    let note = d.cfg.socket_note_path();
    if let Err(e) = state::write_private(&note, std::os::unix::ffi::OsStrExt::as_bytes(socket.as_os_str())) {
        // Only commands with another environment miss it.
        tracing::warn!("noting where the daemon listens: {e:#}");
    }
    if let Err(e) = d.blocking(|d, eng| d.lock_repo(eng)).await {
        let _ = std::fs::remove_file(&socket);
        bail!("{e}; not starting");
    }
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
    tokio::spawn(daemon::back_up_automatically(d.clone()));
    tokio::spawn(peers::link::listen(d.clone(), peer_listener));
    tokio::spawn(peers::direct::listen(d.clone()));
    tokio::spawn(peers::link::dial_all(d.clone()));
    let notifications = tokio::spawn(notifications::run(d.clone()));
    let served = tokio::select! {
        r = axum::serve(listener, api::router(d)) => r.context("serving the local API"),
        () = shutdown() => Ok(()),
    };
    notifications.abort();
    let _ = std::fs::remove_file(&socket);
    let _ = std::fs::remove_file(&peer_socket);
    let _ = std::fs::remove_file(&note);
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
