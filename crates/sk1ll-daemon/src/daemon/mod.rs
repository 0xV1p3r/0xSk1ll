//! The daemon's shared state and its operations on the repo and harnesses.
//!
//! Every operation that changes the repo, the harnesses or the daemon's state
//! runs on a blocking thread with the engine mutex held ([`Daemon::blocking`]),
//! so they never interleave. Across processes, an engine holds the
//! [`MachineLock`] for its whole life, taken before it reads any of the
//! Machine's state, so no two engines ever change one Machine; and core's
//! [`EngineLock`] on the repo it manages. An engine that holds no machine lock
//! ([`Access::ReadOnly`], a CLI preview) changes nothing at all.
//!
//! No network I/O happens with the engine mutex held. An operation that
//! talks to a remote runs in steps: it checks and takes what it will send
//! under the mutex, releases it for the network (git's fetch and push
//! through [`Daemon::network`]), then takes it again to apply the result,
//! re-checking what the result depends on: a pull moves onto whatever was
//! fetched last, and a repo that was replaced meanwhile has nothing applied
//! to it. What every such step checks first is one token, the [`World`] it
//! started in: still the same repo.
//!
//! Everything that brings the harnesses and the report in line with the repo
//! is one reconcile over fingerprinted Inputs ([`reconcile`]): it plans and
//! applies only when an Input changed since the last one that succeeded.
//!
//! Nothing that only reads takes the engine mutex, so the GUI keeps
//! answering while a long engine operation (a sync of many skills) runs:
//!
//! - The Draft, the inventory, the conflicts and the recovery area come from
//!   the [`Snapshot`] the last reconcile published ([`Daemon::snapshot`]),
//!   the applied Assignment from [`Daemon::applied`]: both are immutable
//!   values swapped whole, so a reader never waits and never sees half of an
//!   update. The local API first brings the Snapshot up to date when the
//!   engine is free ([`Daemon::caught_up`]), so a read right after an edit
//!   sees it; while an engine operation runs, it answers from the last one.
//! - What a request asks about in particular (a diff, a file, the skills
//!   browser, a preview) is read from the repo as it is ([`Daemon::reading`]),
//!   with the repo root, which is fixed for the process ([`Daemon::ident`]).
//!   Such a reader never writes: not the repo, not a harness, not git's index
//!   (the process environment turns off git's opportunistic index refresh,
//!   see [`crate::prepare_process`]), and it does not finish an interrupted
//!   import ([`Daemon::recover_imports`] needs the engine mutex and the
//!   [`EngineLock`]); until the next reconcile has put such an import back,
//!   it shows the repo with that import missing. It may see the repo in the
//!   middle of a concurrent operation (a pull moving the working tree): what
//!   it returns is then momentarily stale and the event that follows the
//!   operation makes the client ask again, and a read that failed while an
//!   operation was running is retried before it is reported as a failure.
//!
//! What the outside sees ([`StatusView`]) lives in a `watch` channel, which the
//! local API and its event stream read from. Its lifecycle fields are derived from the
//! [`Lifecycle`] whenever it is published ([`Daemon::publish`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, RwLock, TryLockError};

use anyhow::Context;
use sk1ll_core::{Assignment, EngineLock, HarnessChoice, MachineConfig, Repo};
use sk1ll_proto::{AssignmentSnapshot, MachineReport};
use tokio::sync::{Notify, broadcast, watch};

use crate::activity::ActivityLog;
use crate::error::{Error, Result};
use crate::lifecycle::{Lifecycle, Standing};
use crate::local_api::{AssignmentOrigin, Event, StatusView};
use crate::peers::Peers;
use crate::state::{self, PullRecord, RepoIdentity};
use crate::store::AssignmentStore;
use crate::store::library::LibraryFile;
use crate::watch::WatchRoot;
use crate::{Config, MachineLock};

mod activity;
mod adopt;
mod assignment;
mod assignment_history;
mod collections;
mod content;
mod explain;
mod harness_rename;
mod harnesses;
mod history;
mod import;
mod incoming;
mod library;
mod peers;
mod placement;
mod portable;
mod pull;
mod read;
mod reconcile;
mod recovery;
mod relations;
mod snapshot;
mod views;

pub(crate) use pull::{back_up_automatically, now};
pub(crate) use reconcile::{RACY_WINDOW, run as reconcile_loop};
pub(crate) use snapshot::Snapshot;
use {placement::*, reconcile::*, views::*};

/// Name a `block` instructions conflict goes by (one block per harness).
const BLOCK_NAME: &str = "instructions";

/// What an operation that releases the engine mutex for the network checks
/// again once it holds it again ([`Daemon::world`], [`Daemon::same_world`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct World {
    repo: Option<RepoIdentity>,
}

/// What an engine may change, and how long it holds the [`MachineLock`].
pub(crate) enum Access {
    /// The daemon: holds the lock for its life and works in the background.
    Daemon(MachineLock),
    /// A command's engine in the CLI ([`crate::local`]): holds the lock for
    /// the command and runs nothing in the background.
    OnDemand(MachineLock),
    /// A command that only reads (a preview): holds no lock and changes
    /// nothing, not even what a reconcile would bring in line. Every engine
    /// operation is refused; readers answer from the files as they are.
    ReadOnly,
}

pub(crate) struct Daemon {
    pub(crate) cfg: Config,
    pub(crate) machine_id: String,
    /// The skills repo: fixed for the life of the process.
    repo: PathBuf,
    pub(crate) store: AssignmentStore,
    /// The marks on the Library ([`library`]).
    library: LibraryFile,
    /// The Machines linked to this one.
    pub(crate) peers: Peers,
    /// What happened on this Machine ([`Daemon::record`]).
    activity: ActivityLog,
    /// The harnesses as `machine.toml` last had them, to record what changes
    /// ([`Daemon::note_harnesses`]). Locked briefly, after any of the others.
    harnesses_seen: Mutex<Vec<HarnessChoice>>,
    /// Held for the engine's life; `None` for a read-only one, which may
    /// change nothing (see [`Access`]).
    machine_lock: Option<MachineLock>,
    engine: Mutex<Engine>,
    /// What the daemon is doing. Never held across network I/O; the lock
    /// order is the engine mutex, then this, then the view.
    lifecycle: Mutex<Lifecycle>,
    /// What the last reconcile failed at, to take back from the status once
    /// one is clean. Locked briefly, after any of the others.
    sync_error: Mutex<Option<String>>,
    /// One git network operation on the repo at a time (fetch, push):
    /// they run without the engine mutex, and git refuses concurrent ref
    /// updates.
    net: Arc<tokio::sync::Mutex<()>>,
    /// One exchange with a linked Machine at a time, apart from `net`: a
    /// backup that hangs never holds up a peer.
    peer_net: Arc<tokio::sync::Mutex<()>>,
    /// One change to `machine.toml`'s harnesses at a time. A take-out holds
    /// it from its preview check to the change, across its Assignment write.
    pub(crate) harness_changes: tokio::sync::Mutex<()>,
    /// The applied assignment. Replaced only with the engine mutex held
    /// ([`Daemon::install_assignment`]); read by anyone, readers without the
    /// engine mutex included.
    applied: RwLock<Arc<AssignmentSnapshot>>,
    /// The readers' view of the last reconcile (see [`snapshot`]).
    snapshot: watch::Sender<Arc<Snapshot>>,
    view: watch::Sender<StatusView>,
    events: broadcast::Sender<Event>,
    pub(crate) roots: watch::Sender<Vec<WatchRoot>>,
    /// Wakes the background reconcile ([`reconcile::run`]).
    wakeups: Notify,
    /// The hashes of trees planning found unchanged (see [`HashCache`]).
    hashes: sk1ll_core::hash::HashCache,
    /// The Draft changed since a stopped pull was last tried again (see
    /// [`Daemon::retry_stopped_pull`]).
    draft_moved: AtomicBool,
}

/// Mutable state, only touched with the engine mutex held.
pub(crate) struct Engine {
    /// Core's engine lock on the repo, held from startup (or from init).
    lock: Option<EngineLock>,
    /// The Inputs last reconciled successfully (see [`reconcile`]); `None`
    /// when the last reconcile failed, reported errors, or none ran yet, so
    /// the next one runs whatever the Inputs.
    reconciled: Option<reconcile::Inputs>,
    /// When the last full reconcile began (see [`Config::full_reconcile_every`]);
    /// `None` until one succeeds, so the first one after startup is full.
    full_at: Option<std::time::Instant>,
    /// How long an Input must have been left alone to be recorded
    /// ([`reconcile::RACY_WINDOW`], or the window set by an integration test).
    racy: std::time::Duration,
}

impl Daemon {
    /// The daemon for `cfg`'s Machine. It takes the machine lock before it
    /// reads anything of the Machine, waiting up to `patience` for a
    /// command's engine to end, so it starts from what that engine saved,
    /// never from what it read before.
    pub(crate) async fn start(cfg: Config, patience: std::time::Duration) -> anyhow::Result<Arc<Self>> {
        use anyhow::Context;
        let machine = MachineLock::wait(&cfg, patience).await.context("not starting")?;
        Self::for_machine(cfg, Access::Daemon(machine), reconcile::RACY_WINDOW)
    }

    /// The engine for `cfg`'s Machine. The caller took the machine lock
    /// `access` carries before it read anything of the Machine. `racy`: how
    /// long an Input must have been left alone to be recorded
    /// ([`reconcile::RACY_WINDOW`], unless a test says otherwise).
    pub(crate) fn for_machine(cfg: Config, access: Access, racy: std::time::Duration) -> anyhow::Result<Arc<Self>> {
        let machine_lock = match access {
            Access::Daemon(lock) | Access::OnDemand(lock) => Some(lock),
            Access::ReadOnly => None,
        };
        let machine = MachineConfig::load(&cfg.machine_config)?;
        let (machine_id, harnesses_seen) = (machine.id.clone(), Mutex::new(machine.choices()));
        let activity = ActivityLog::new(cfg.activity_path(), now());
        let repo = crate::locate_repo(cfg.repo.as_deref(), false)?;
        let record = state::load_record(&cfg.state, &repo).unwrap_or_else(|e| {
            tracing::warn!("{e:#}; starting without a remembered Baseline");
            PullRecord::default()
        });
        let lifecycle = Lifecycle::new(record, Standing::read(&repo, &cfg.machine_config));
        let peers = Peers::load(&cfg, machine_lock.is_some())?;
        // An Assignment file where sk1ll 0.3.0 kept it moves before anything
        // reads it. A read-only engine moves nothing: its store reads it there.
        let mut old_assignment = cfg.old_assignment_path();
        if machine_lock.is_some()
            && let Some(old) = old_assignment.take()
            && let Err(e) = Assignment::move_from(&old, &cfg.assignment)
        {
            return Err(anyhow::Error::new(e).context(format!(
                "can't move the Assignment from {} to {}; fix or remove the old file",
                old.display(),
                cfg.assignment.display()
            )));
        }
        let store = AssignmentStore::new(&cfg, old_assignment);
        // Only an engine that holds the machine lock records what it loads,
        // and only what changed (see `AssignmentStore::settle`).
        let recorded = state::load_snapshot(&cfg.assignment_revision_path()).ok().flatten();
        let snapshot = if machine_lock.is_some() { store.settle()? } else { store.load()? };
        let mut view = StatusView {
            machine_id: machine_id.clone(),
            backup: None,
            divergences: Vec::new(),
            stopped: None,
            review_harnesses: sk1ll_core::git::plumbing::needs_harness_review(&repo).unwrap_or(false),
            repo_ready: repo.join(".git").exists(),
            repo: repo.clone(),
            headline: sk1ll_proto::MachineStatus::InSync,
            last_error: None,
            assignment_revision: snapshot.revision,
            version: sk1ll_core::VERSION.to_string(),
            // Read here too, for an engine that never reconciles (a preview).
            keep_report: Repo::open_git_only(&repo).and_then(|repo| repo.peek_keep_report()).unwrap_or_default(),
            draft_commit_complete: false,
            // Before the first reconcile (a read-only engine never runs
            // one), behind is judged against the Baseline the repo is on.
            report: MachineReport {
                baseline: sk1ll_core::git::plumbing::baseline(&repo).ok().flatten(),
                ..MachineReport::default()
            },
        };
        lifecycle.apply(&mut view);
        let d = Arc::new(Self {
            library: LibraryFile::new(cfg.library_path()),
            cfg,
            machine_id,
            repo,
            store,
            peers,
            activity,
            harnesses_seen,
            machine_lock,
            applied: RwLock::new(Arc::new(snapshot)),
            snapshot: watch::channel(Snapshot::initial()).0,
            lifecycle: Mutex::new(lifecycle),
            sync_error: Mutex::default(),
            net: Arc::default(),
            peer_net: Arc::default(),
            harness_changes: tokio::sync::Mutex::new(()),
            engine: Mutex::new(Engine { lock: None, reconciled: None, full_at: None, racy }),
            view: watch::channel(view).0,
            events: broadcast::channel(256).0,
            roots: watch::channel(Vec::new()).0,
            wakeups: Notify::new(),
            hashes: sk1ll_core::hash::HashCache::with_racy_window(racy),
            draft_moved: AtomicBool::new(false),
        });
        if let Some(recorded) = recorded {
            d.record_assignment(&recorded, &d.applied(), &AssignmentOrigin::HandEdit);
        }
        Ok(d)
    }

    pub(crate) fn init(&self, eng: &mut Engine) -> Result<()> {
        self.require_no_repo()?;
        let root = self.repo_root();
        std::fs::create_dir_all(root).context("creating repo directory")?;
        self.adopt_presets()?;
        Repo::init_committed(root)?;
        self.lock_repo(eng)?;
        self.reconcile(eng).map(drop)
    }

    /// Fails unless a repo can be made or cloned here: nothing that exists
    /// is ever replaced.
    pub(crate) fn require_no_repo(&self) -> Result<()> {
        let root = self.repo_root();
        if root.join(".git").exists() {
            return Err(Error::Conflict("this Machine has a skills repo already".into()));
        }
        if let Ok(meta) = root.symlink_metadata()
            && (!meta.is_dir() || std::fs::read_dir(root).context("reading repo directory")?.next().is_some())
        {
            return Err(Error::Conflict(format!(
                "{} is not an empty directory; choose an empty repo directory",
                root.display()
            )));
        }
        Ok(())
    }

    /// First-run setup ends here: takes up the opt-in presets it kept on.
    pub(crate) fn adopt_presets(&self) -> Result<()> {
        for warning in MachineConfig::adopt_detected_presets(&self.cfg.machine_config, self.repo_root())? {
            tracing::warn!("{warning}");
        }
        Ok(())
    }

    /// Runs `f` with the engine on a blocking thread. The engine mutex is
    /// released as soon as `f` returns, whether it succeeded or not.
    pub(crate) async fn blocking<T, F>(self: &Arc<Self>, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Daemon, &mut Engine) -> Result<T> + Send + 'static,
    {
        self.require_writer()?;
        let d = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut engine = lock(&d.engine);
            f(&d, &mut engine)
        })
        .await
        .map_err(|e| Error::Internal(anyhow::anyhow!("daemon task failed: {e}")))?
    }

    /// Runs the read-only `f` on a blocking thread without the engine mutex
    /// (see the module docs for what a reader may do). If `f` fails while an
    /// engine operation is running, the repo may just have been in between
    /// two states: `f` is tried again a moment later, twice at most, so a
    /// long operation delays a real error only briefly.
    pub(crate) async fn reading<T, F>(self: &Arc<Self>, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: Fn(&Daemon) -> Result<T> + Send + 'static,
    {
        const RETRIES: usize = 2;
        const PAUSE: std::time::Duration = std::time::Duration::from_millis(100);
        let d = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut tries = 0;
            loop {
                match f(&d) {
                    Err(e) if tries < RETRIES && d.engine_busy() => {
                        tracing::debug!("retrying a read that failed during an engine operation: {e}");
                        tries += 1;
                        std::thread::sleep(PAUSE);
                    }
                    result => return result,
                }
            }
        })
        .await
        .map_err(|e| Error::Internal(anyhow::anyhow!("daemon read task failed: {e}")))?
    }

    /// Runs `f`, a git network operation on the repo (fetch, push), on
    /// a blocking thread without the engine mutex, one at a time: `f` itself
    /// holds the lock, so a caller that stops waiting doesn't let the next
    /// one in while git still runs.
    async fn network<T, F>(self: &Arc<Self>, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Daemon) -> Result<T> + Send + 'static,
    {
        self.serialized(self.net.clone(), f).await
    }

    /// [`Daemon::network`] for what a linked Machine sent, which touches
    /// that Machine's ref only.
    pub(crate) async fn exchange<T, F>(self: &Arc<Self>, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Daemon) -> Result<T> + Send + 'static,
    {
        self.serialized(self.peer_net.clone(), f).await
    }

    async fn serialized<T, F>(self: &Arc<Self>, net: Arc<tokio::sync::Mutex<()>>, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Daemon) -> Result<T> + Send + 'static,
    {
        let net = net.lock_owned().await;
        let d = self.clone();
        tokio::task::spawn_blocking(move || {
            let _net = net;
            f(&d)
        })
        .await
        .map_err(|e| Error::Internal(anyhow::anyhow!("daemon network task failed: {e}")))?
    }

    /// Fails for a read-only engine ([`Access::ReadOnly`]): it holds no
    /// machine lock, so it may change nothing.
    pub(crate) fn require_writer(&self) -> Result<()> {
        if self.machine_lock.is_none() {
            return Err(Error::Conflict(
                "this command only reads, so its engine changes nothing; run a command that changes it".into(),
            ));
        }
        Ok(())
    }

    /// Whether an engine operation is running right now.
    fn engine_busy(&self) -> bool {
        matches!(self.engine.try_lock(), Err(TryLockError::WouldBlock))
    }

    /// What the last reconcile published for readers. Never waits.
    pub(crate) fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.borrow().clone()
    }

    /// The Snapshot, brought up to date first if the engine is free, so a
    /// read right after an edit sees it: the reconcile skips at once if no
    /// Input changed. A reader never waits for an engine operation: while
    /// one runs, it gets the Snapshot of the last reconcile. Only when none
    /// was ever published (an engine in a CLI process whose repo another
    /// process is changing) is the reconcile's failure the answer. A
    /// read-only engine never reconciles: it only has what it published.
    pub(crate) async fn caught_up(self: &Arc<Self>) -> Result<Arc<Snapshot>> {
        if let Err(e) = self.require_writer() {
            let snapshot = self.snapshot();
            return if snapshot.generation == 0 { Err(e) } else { Ok(snapshot) };
        }
        let d = self.clone();
        let failed = tokio::task::spawn_blocking(move || {
            let mut eng = match d.engine.try_lock() {
                Ok(eng) => eng,
                Err(TryLockError::Poisoned(e)) => e.into_inner(),
                Err(TryLockError::WouldBlock) => return None,
            };
            d.reconcile(&mut eng).err()
        })
        .await
        .ok()
        .flatten();
        // A stopped pull worth trying again is the background's to try.
        if self.draft_moved.load(std::sync::atomic::Ordering::SeqCst) {
            self.wake();
        }
        let snapshot = self.snapshot();
        match failed {
            Some(e) if snapshot.generation == 0 => Err(e),
            Some(e) => {
                tracing::debug!("reading the last Snapshot: {e}");
                Ok(snapshot)
            }
            None => Ok(snapshot),
        }
    }

    /// The Snapshot as of now, for a caller about to act on what it lists
    /// (`?fresh=true`): waits for a running engine operation, then
    /// reconciles. Unlike [`Daemon::caught_up`], it may wait.
    pub(crate) async fn fresh(self: &Arc<Self>) -> Result<Arc<Snapshot>> {
        self.blocking(|d, eng| d.reconcile(eng).map(drop)).await?;
        Ok(self.snapshot())
    }

    /// The applied assignment.
    pub(crate) fn applied(&self) -> Arc<AssignmentSnapshot> {
        self.applied.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The repo, for readers: the same path as the engine's, which never
    /// changes while the process runs.
    pub(crate) fn repo_root(&self) -> &Path {
        &self.repo
    }

    pub(crate) fn view(&self) -> StatusView {
        self.view.borrow().clone()
    }

    pub(crate) fn subscribe_view(&self) -> watch::Receiver<StatusView> {
        self.view.subscribe()
    }

    pub(crate) fn subscribe_events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub(crate) fn event(&self, e: Event) {
        let _ = self.events.send(e);
    }

    pub(crate) fn require_repo(&self) -> Result<()> {
        if !reconcile::repo_present(self.repo_root()) {
            return Err(Self::no_repo());
        }
        Ok(())
    }

    /// Why a daemon without its repo answers nothing about it.
    pub(super) fn no_repo() -> Error {
        Error::Conflict("this machine has no skills repo yet; set this machine up with `sk1ll setup`".into())
    }

    /// The current lifecycle.
    pub(crate) fn lifecycle(&self) -> Lifecycle {
        lock(&self.lifecycle).clone()
    }

    /// Changes the lifecycle (`t`) and the rest of the view (`f`) as one
    /// publication, deriving the view's lifecycle fields and headline, and
    /// emits events for what changed. A change to what the state file keeps
    /// is saved first; the error says if that failed (the change stands).
    fn publish<T>(
        &self,
        t: impl FnOnce(&mut Lifecycle) -> T,
        f: impl FnOnce(&mut StatusView),
    ) -> (T, anyhow::Result<()>) {
        let mut lc = lock(&self.lifecycle);
        let before = lc.clone();
        let out = t(&mut lc);
        let saved = if *lc != before { state::save_record(&self.cfg.state, &self.repo, lc.record()) } else { Ok(()) };
        let mut draft_changed = false;
        let changed = self.view.send_if_modified(|v| {
            let old = v.clone();
            f(v);
            lc.apply(v);
            draft_changed = old.report.drafts != v.report.drafts;
            *v != old
        });
        drop(lc);
        if changed {
            self.event(Event::Status);
        }
        if draft_changed {
            self.draft_moved.store(true, std::sync::atomic::Ordering::SeqCst);
            self.event(Event::Draft);
        }
        (out, saved)
    }

    /// A lifecycle transition whose state file failure only shows in the
    /// status: the daemon goes on from what it knows.
    fn note<T>(&self, t: impl FnOnce(&mut Lifecycle) -> T) -> T {
        let (out, saved) = self.publish(t, |_| {});
        if let Err(e) = saved {
            self.set_error(format!("saving the Daemon state: {e:#}"));
        }
        out
    }

    /// Changes the view, recomputing the headline; emits events for changes.
    pub(crate) fn update(&self, f: impl FnOnce(&mut StatusView)) {
        let ((), saved) = self.publish(|_| (), f);
        debug_assert!(saved.is_ok());
    }

    pub(crate) fn set_error(&self, e: impl ToString) {
        let e = crate::auth::redact(&e.to_string());
        tracing::warn!("{e}");
        self.update(|v| v.last_error = Some(e));
    }

    /// An error of a reconcile, which the next clean one takes back.
    pub(crate) fn set_sync_error(&self, e: impl ToString) {
        *lock(&self.sync_error) = Some(crate::auth::redact(&e.to_string()));
        self.set_error(e);
    }

    // -----------------------------------------------------------------------
    // Engine operations (blocking, with the engine mutex held)

    /// The world an operation that releases the engine mutex starts in,
    /// taken with the mutex held: which repo.
    pub(crate) fn world(&self) -> Result<World> {
        self.require_repo()?;
        Ok(World { repo: RepoIdentity::of(&self.repo) })
    }

    /// With the engine mutex held again: whether the repo is still the one
    /// it was when `world` was taken, so nothing meant for one that was
    /// replaced meanwhile is applied to the next.
    pub(crate) fn same_world(&self, world: &World) -> Result<()> {
        if self.world()? != *world {
            return Err(Error::Conflict("the skills repo was replaced meanwhile; nothing was applied".into()));
        }
        Ok(())
    }

    /// Takes the engine lock on the repo if it exists and isn't held yet. Held
    /// by someone else means another sk1ll process is changing it.
    pub(crate) fn lock_repo(&self, eng: &mut Engine) -> Result<()> {
        self.require_writer()?;
        let root = self.repo_root();
        if eng.lock.is_some() || !root.join(".git").exists() {
            return Ok(());
        }
        match EngineLock::try_acquire(root)? {
            Some(l) => {
                tracing::debug!("holding {}", l.path().display());
                eng.lock = Some(l);
                Ok(())
            }
            None => Err(Error::Conflict(format!(
                "another sk1ll process (a second Daemon, or a CLI command working directly) is changing {}",
                root.display()
            ))),
        }
    }

    /// At startup: brings the harnesses in line.
    pub(crate) async fn startup(self: &Arc<Self>) -> Result<()> {
        self.blocking(|d, eng| {
            d.lock_repo(eng)?;
            d.forget_strangers()?;
            d.reconcile(eng).map(drop)
        })
        .await?;
        self.advance().await;
        Ok(())
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
