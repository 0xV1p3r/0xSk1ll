//! The reconcile loop. Desired state is a function of the Inputs: the repo
//! (working tree, `HEAD` and refs, a pull's journal), `machine.toml` and a
//! pending Harness rename, the applied Assignment, the pull state the
//! lifecycle remembers, each Harness's placements (see
//! [`sync::harness_fingerprint`]) and the recovery area. [`Inputs::gather`]
//! fingerprints them from `lstat` alone, without reading a file or running
//! git, and [`Daemon::reconcile`] plans and applies only when that
//! fingerprint differs from the one it last reconciled successfully.
//!
//! Every trigger goes through it: file events and the periodic tick wake the
//! background task ([`Daemon::wake`], [`run`]); API mutations call it under
//! the engine mutex they hold, so their reply reflects the reconciled state.
//! A reconcile that failed, reported errors, or saw an input change within
//! the racy window (see [`HashCache`]) records no fingerprint, so the next
//! wake reconciles again. The first reconcile after startup, and then one at
//! most every [`Config::full_reconcile_every`], is full: it plans whatever
//! the fingerprint says and empties the hash cache first, bounding how long a
//! change metadata cannot show goes unnoticed.

use super::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use sk1ll_core::draft::Relation;
use sk1ll_core::harness_rename::RenameIntent;
use sk1ll_core::hash::{HashCache, Stamp};
use sk1ll_core::recovery;
use sk1ll_core::sync::{self, ActionKind, PlanOptions};
use sk1ll_core::{ItemRef, MachineConfig, PullOutcome, Repo};
use sk1ll_proto::{ConflictRef, MachineReport};

use crate::error::{Error, Result};
use crate::local_api::{ConflictView, PlacementView, Source};
use crate::state::PullState;
use crate::watch::WatchRoot;
use sk1ll_core::git::plumbing;

/// How long an input must have been left alone before its stamp proves it
/// unchanged ([`Engine::racy`]).
pub(crate) const RACY_WINDOW: std::time::Duration = HashCache::RACY_WINDOW;

/// What a reconcile reads, each part as a cheap fingerprint: equal Inputs
/// plan and apply the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Inputs {
    /// The working tree, without `.git` and imports being staged.
    repo: String,
    /// `HEAD`, the refs, the index, the config and a pull's journal.
    git: String,
    /// `machine.toml` and a pending Harness rename's intent.
    machine: String,
    /// The applied Assignment's revision, and its file.
    assignment: (u64, String),
    pull: PullState,
    harnesses: Vec<(String, String)>,
    displaced: String,
}

impl Inputs {
    /// The Inputs as they are now, and those among them changed within the
    /// racy window: only Inputs without any may be recorded.
    pub(super) fn gather(d: &Daemon, window: std::time::Duration) -> sk1ll_core::Result<(Self, Vec<String>)> {
        let at = SystemTime::now();
        let mut racy = Vec::new();
        let mut settled = |what: &dyn std::fmt::Display, stamp: Stamp| -> String {
            if !stamp.settled(at, window) {
                racy.push(what.to_string());
            }
            stamp.digest().to_string()
        };
        let root = d.repo_root();
        let config = &d.cfg.machine_config;
        let intent = RenameIntent::path(&d.cfg.state_dir, config)?;
        let file = d.store.file();
        let assignment = settled(&file.display(), Stamp::through(file, None)?);
        let inputs = Self {
            repo: settled(&root.display(), working_tree(root)?),
            git: settled(&"git", git_dirs(root)?),
            machine: format!(
                "{}\n{}",
                settled(&config.display(), Stamp::through(config, None)?),
                settled(&intent.display(), Stamp::through(&intent, None)?)
            ),
            assignment: (d.applied().revision, assignment),
            pull: d.lifecycle().pull().clone(),
            harnesses: MachineConfig::load(config)?
                .harnesses()
                .iter()
                .map(|(name, harness)| {
                    Ok((name.clone(), settled(&format_args!("harness {name}"), sync::harness_fingerprint(harness)?)))
                })
                .collect::<sk1ll_core::Result<_>>()?,
            displaced: settled(&"recovery area", recovery::stamp()?),
        };
        Ok((inputs, racy))
    }

    /// Which of them differ from `before`, for the log.
    fn changed_since(&self, before: &Self) -> Vec<&'static str> {
        let mut changed = Vec::new();
        let mut check = |differs: bool, name| {
            if differs {
                changed.push(name);
            }
        };
        check(self.repo != before.repo, "working tree");
        check(self.git != before.git, "git");
        check(self.machine != before.machine, "machine config");
        check(self.assignment != before.assignment, "assignment");
        check(self.pull != before.pull, "pull state");
        check(self.harnesses != before.harnesses, "harnesses");
        check(self.displaced != before.displaced, "recovery area");
        changed
    }
}

/// The directories of the working tree whose entries sk1ll stages imports
/// and renames in (see [`sk1ll_core::source::STAGE_PREFIX`]).
const STAGING_DIRS: [&str; 3] =
    [sk1ll_core::skill::PERSONAL_DIR, sk1ll_core::skill::IMPORTED_DIR, sk1ll_core::instructions::INSTRUCTIONS_DIR];

/// The working tree: everything but `.git`, and imports and renames being
/// staged. Only the staging directories sk1ll itself creates, where it
/// creates them, are left out: a skill's own file of that name is content.
fn working_tree(root: &Path) -> sk1ll_core::Result<Stamp> {
    fn top(depth: usize, name: &std::ffi::OsStr) -> bool {
        depth == 1 && (name == ".git" || STAGING_DIRS.iter().any(|dir| name == *dir))
    }
    fn staging(depth: usize, name: &std::ffi::OsStr) -> bool {
        depth == 1 && name.to_string_lossy().starts_with(sk1ll_core::source::STAGE_PREFIX)
    }
    let mut parts = vec![(String::new(), Stamp::of(root, Some(top), false)?)];
    for dir in STAGING_DIRS {
        parts.push((dir.to_string(), Stamp::through(&root.join(dir), Some(staging))?));
    }
    Ok(Stamp::combine("working tree", parts))
}

/// `.git`, and when it is a pointer file (a linked worktree, a
/// `--separate-git-dir`) the git directory it names and that one's common
/// directory: `HEAD`, the refs, the index, the config and a pull's journal
/// live there, not in the pointer.
pub(super) fn git_dirs(root: &Path) -> sk1ll_core::Result<Stamp> {
    /// The common directory's other worktrees are not this repo's.
    fn common_bookkeeping(depth: usize, name: &std::ffi::OsStr) -> bool {
        git_bookkeeping(depth, name) || (depth == 1 && name == "worktrees")
    }
    let dot = root.join(".git");
    let mut parts = vec![(String::new(), Stamp::through(&dot, Some(git_bookkeeping))?)];
    if let Some(git_dir) = pointed_git_dir(&dot) {
        parts.push((git_dir.display().to_string(), Stamp::through(&git_dir, Some(git_bookkeeping))?));
        if let Ok(common) = std::fs::read_to_string(git_dir.join("commondir")) {
            let common = git_dir.join(common.trim_end_matches(['\n', '\r']));
            parts.push((common.display().to_string(), Stamp::through(&common, Some(common_bookkeeping))?));
        }
    }
    Ok(Stamp::combine("git", parts))
}

/// Whether the repo at `root` is there: `.git` exists and, when it is a
/// pointer file, names a git directory that exists (one moved or removed
/// leaves a repo as missing as removing `.git`).
pub(super) fn repo_present(root: &Path) -> bool {
    let dot = root.join(".git");
    match pointed_git_dir(&dot) {
        Some(git_dir) => git_dir.join("HEAD").exists(),
        None => dot.exists(),
    }
}

/// The git directory a `.git` pointer file names (`gitdir: <path>`, relative
/// to the file's directory unless absolute); `None` for a real directory.
fn pointed_git_dir(dot: &Path) -> Option<PathBuf> {
    if !std::fs::symlink_metadata(dot).ok()?.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(dot).ok()?;
    let path = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    Some(dot.parent()?.join(path))
}

/// What git writes for itself: objects, logs, fetch results, lock files.
fn git_bookkeeping(depth: usize, name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.ends_with(".lock")
        || (depth == 1 && matches!(&*name, "objects" | "logs" | "lfs" | "FETCH_HEAD" | "ORIG_HEAD" | "COMMIT_EDITMSG"))
}

impl Daemon {
    /// Wakes the background reconcile ([`run`]): something may have changed.
    pub(crate) fn wake(&self) {
        self.wakeups.notify_one();
    }

    /// Reconciles unless no Input changed since the last successful
    /// reconcile: finishes a stopped pull, recovers, writes missing Item IDs,
    /// plans and applies the sync, then publishes the report. Conflicts are
    /// reported, never applied. Returns what the sync failed to place (also published as the
    /// last error).
    pub(crate) fn reconcile(&self, eng: &mut Engine) -> Result<Vec<String>> {
        self.reconcile_with(eng, None).map(|outcome| outcome.errors)
    }

    /// [`Daemon::reconcile`]; a `reviewed` plan is applied instead of a new
    /// one, always, and leaves the rest to the next reconcile.
    pub(super) fn reconcile_with(&self, eng: &mut Engine, reviewed: Option<ReviewedSync>) -> Result<ReconcileOutcome> {
        // An edit of the Assignment file is a new revision, an Input.
        self.refresh_assignment()?;
        let gathered = Inputs::gather(self, eng.racy);
        let started = std::time::Instant::now();
        let full = eng.full_at.is_none_or(|at| started.duration_since(at) >= self.cfg.full_reconcile_every);
        let why = match (&gathered, &eng.reconciled) {
            _ if reviewed.is_some() => "a reviewed sync".to_string(),
            _ if full => "a full reconcile, whatever the inputs".to_string(),
            (Err(e), _) => format!("the inputs could not be read ({e})"),
            (Ok(_), None) => "no reconcile succeeded since the last change".to_string(),
            (Ok((now, _)), Some(before)) if now == before => {
                tracing::trace!("nothing changed since the last reconcile");
                return Ok(ReconcileOutcome::default());
            }
            (Ok((now, _)), Some(before)) => format!("changed: {}", now.changed_since(before).join(", ")),
        };
        tracing::debug!("reconciling: {why}");
        eng.reconciled = None;
        let reviewed_plan = reviewed.is_some();
        if full && !reviewed_plan {
            // Metadata can't see everything (a write through a shared
            // mapping, a directory's extended attributes): read every tree.
            self.hashes.clear();
        }
        let outcome = self.apply_inputs(eng, reviewed);
        self.hashes.sweep();
        let outcome = outcome?;
        if full && !reviewed_plan {
            eng.full_at = Some(started);
        }
        match gathered {
            Ok((inputs, racy)) if racy.is_empty() && !reviewed_plan && outcome.errors.is_empty() => {
                eng.reconciled = Some(inputs);
            }
            Ok((_, racy)) if !racy.is_empty() => {
                tracing::debug!("changed within the racy window, so reconciled again next time: {racy:?}");
            }
            _ => {}
        }
        Ok(outcome)
    }

    /// Plans and applies, in the order the Item ID and pull guards need.
    fn apply_inputs(&self, eng: &mut Engine, reviewed: Option<ReviewedSync>) -> Result<ReconcileOutcome> {
        let root = self.repo_root().to_path_buf();
        if !repo_present(&root) {
            // Moved or removed: what readers had of it is gone with it.
            self.publish_without_repo(&Self::no_repo());
            self.roots
                .send_replace(vec![WatchRoot::new(root, true), WatchRoot::new(self.store.file().to_path_buf(), false)]);
            return Ok(ReconcileOutcome::default());
        }
        let repo = match Repo::open_git_only(&root) {
            Ok(repo) => repo,
            Err(e) => {
                let error = Error::from(e);
                self.publish_without_repo(&error);
                return Err(error);
            }
        };
        self.lock_repo(eng)?;
        let machine = MachineConfig::load(&self.cfg.machine_config)?;
        let harnesses = machine.harnesses();
        self.note_harness_choices(machine.choices());
        let lock = eng.lock.as_ref().ok_or_else(|| Error::Conflict(format!("{} is not locked", root.display())))?;
        let mut outcome = ReconcileOutcome::default();
        let stopped = repo.pending_pull_baseline().ok().flatten();
        let head = if stopped.is_some() { plumbing::rev(&root, "HEAD")? } else { None };
        let finish = repo.finish_pull(lock);
        let pending = repo.pull_pending()?;
        let finished = match finish {
            Ok(None) => None,
            Ok(Some(PullOutcome::Blocked { baseline, items })) if !pending => {
                Some(PullState::Blocked { source: self.source_of(&baseline), baseline, items })
            }
            Ok(Some(PullOutcome::Blocked { baseline, items })) => {
                Some(PullState::Pending { source: self.source_of(&baseline), baseline, items })
            }
            Ok(Some(_)) | Err(sk1ll_core::Error::Displaced { .. }) if !pending => {
                tracing::info!("finished a pull that had stopped half-way");
                if let Some(to) = &stopped {
                    self.record_incoming(self.source_of(to).as_ref(), head.as_deref().or(Some(to)), to);
                }
                Some(PullState::Clear)
            }
            Err(e) => {
                outcome.errors.push(format!("pull: {e}"));
                None
            }
            Ok(Some(_)) => None,
        };
        let journal =
            if pending { Some(repo.pending_pull_baseline().ok().flatten().unwrap_or_default()) } else { None };
        let pull = self.pull_after_reconcile(&root, finished, journal);
        // An item restore that stopped half-way is finished before anything
        // reads the item: part of one is no version of it, so until that
        // works nothing here changes the repo or goes into a Harness.
        let mut whole = true;
        if !pending {
            match self.finish_item_restore(&repo, lock) {
                Ok(()) => {}
                Err(e) => {
                    outcome.errors.push(format!("item restore: {e}"));
                    whole = false;
                }
            }
        }
        // A "keep mine" that stopped half-way becomes its saved report;
        // nothing of it is adopted. The report is read on every reconcile.
        if !pending && let Err(e) = repo.finish_keeping(lock) {
            outcome.errors.push(format!("keep: {e}"));
        }
        let keep_report = match repo.keep_report() {
            Ok(report) => Some(report),
            Err(e) => {
                outcome.errors.push(format!("keep report: {e}"));
                None
            }
        };
        // What this run replaces in the Harnesses is one group in recovery.
        let _operation = recovery::Operation::begin(recovery::Reason::Sync);
        // Sync waits for every item to have an Item ID; the report doesn't.
        let mut ids_ready = whole;
        if !pending && whole && reviewed.is_none() {
            sync::recover(Some(lock), &harnesses)?;
            Self::recover_imports(&root)?;
            // After the pull is finished: a pending pull's tree is partial, and
            // writing into it could block the paths it still has to update.
            // Before sync, so placements carry the IDs.
            if let Err(e) = Repo::open(&root).and_then(|repo| repo.assign_missing_ids()) {
                outcome.errors.push(format!("Item IDs: {e}"));
                ids_ready = false;
            }
        }
        // Content that came from elsewhere goes nowhere until the user said
        // which Harnesses take it.
        let review = plumbing::needs_harness_review(&root)?;
        let is_reviewed = reviewed.is_some();
        let mut placements = None;
        let mut conflicts: Vec<ConflictRef> = Vec::new();
        let mut conflict_views: snapshot::Part<Vec<ConflictView>> = Ok(Vec::new());
        let snapshot = self.applied();
        if !pending && ids_ready && !review {
            let opts = PlanOptions::default();
            let planned = reviewed.map(Ok).unwrap_or_else(|| {
                Repo::open(&root).and_then(|repo| {
                    let sync::Plan { actions, targets } =
                        sync::plan_with_targets(&repo, &harnesses, &snapshot.assignment, opts, Some(&self.hashes))?;
                    Ok((repo, actions.into_iter().map(|action| (action, None)).collect(), targets))
                })
            });
            match planned {
                Ok((repo, actions, targets)) => {
                    let mut complete = true;
                    for (action, digest) in &actions {
                        if action.kind == ActionKind::Conflict {
                            continue;
                        }
                        match sync::apply_reviewed(&repo, action, digest.as_deref()) {
                            Ok(()) if is_reviewed => outcome.completed.push(placement_view(action)),
                            Ok(()) => {}
                            Err(sk1ll_core::Error::Displaced { .. }) => complete = false,
                            Err(sk1ll_core::Error::Changed(_)) if digest.is_some() => {
                                outcome.changed = Some(placement_view(action));
                                break;
                            }
                            Err(e) => {
                                complete = false;
                                outcome.errors.push(format!("sync {}: {e}", action.dest.display()));
                            }
                        }
                    }

                    let remaining = if outcome.changed.is_some() {
                        sync::plan_cached(&repo, &harnesses, &snapshot.assignment, opts, &self.hashes)?
                    } else {
                        if complete {
                            placements = Some(targets);
                        }
                        actions.into_iter().map(|(action, _)| action).collect()
                    };
                    let forced = if remaining.iter().any(|a| a.kind == ActionKind::Conflict) {
                        let opts = PlanOptions { force: true };
                        sync::plan_cached(&repo, &harnesses, &snapshot.assignment, opts, &self.hashes).ok()
                    } else {
                        None
                    };
                    for action in remaining.iter().filter(|a| a.kind == ActionKind::Conflict) {
                        if let Ok(views) = &mut conflict_views {
                            let overwritable = forced.as_deref().map(|forced| overwritable(forced, action));
                            views.push(ConflictView { overwritable, ..conflict_view(action) });
                        }
                        for item in conflict_items(action) {
                            let conflict = ConflictRef { item, harness: action.harness.clone() };
                            if !conflicts.contains(&conflict) {
                                conflicts.push(conflict);
                            }
                        }
                    }
                }
                Err(e) => {
                    outcome.errors.push(format!("sync: {e}"));
                    conflict_views = Err(e.into());
                }
            }
        }

        // A conflict prevents placement. A copy in recovery does not.
        if let Some(targets) = &mut placements {
            for conflict in &conflicts {
                if let Some((_, tools)) = targets.get_mut(&conflict.item) {
                    tools.retain(|name| *name != conflict.harness);
                }
            }
        }

        // A changed recovery entry needs the user too: the report (the
        // Machine's Conflict status) counts it, while
        // the Snapshot lists it with the rest of the recovery area only.
        let recovered = recovery::entries(&root)?;
        self.note_recovery(&recovered);
        // An edit the user chose to overwrite is kept, but needs no one.
        for entry in recovered.iter().filter(|entry| entry.state.needs_user()) {
            let c = ConflictRef { item: entry.item.clone(), harness: entry.harness.clone() };
            if !conflicts.contains(&c) {
                conflicts.push(c);
            }
        }
        let draft = self.draft()?;
        let drafts = draft.iter().map(|entry| entry.item.clone()).collect();
        let mut report = repo_report(&root, reported_harnesses(&harnesses), drafts)?;
        if pending {
            // The partial checkout is not a Draft. Keep the last complete
            // inventory while the journal is active; `repo_report` already
            // marks it incomplete.
            let previous = self.view.borrow().report.clone();
            report.drafts = previous.drafts;
            report.items = previous.items;
        }
        if report.inventory_complete
            && let Some(mut targets) = placements
        {
            for entry in &mut report.items {
                entry.placed_in = targets.remove(&entry.item).and_then(|(id, tools)| (id == entry.id).then_some(tools));
            }
        }
        report.conflicts = conflicts;
        let standing = self.standing();
        // Readers see the new state before the events that send them to it.
        let generation = self.snapshot().generation + 1;
        self.snapshot.send_replace(Arc::new(Snapshot {
            generation,
            draft: Ok(draft),
            items: Daemon::items(&root),
            conflicts: conflict_views,
            recovered: Ok(recovered),
        }));
        // A refused push stands until `HEAD` moves on.
        let head = plumbing::rev(&root, "HEAD").ok().flatten();
        // The lifecycle derives the report's Blocked, pending and behind.
        let ((), saved) = self.publish(
            |lc| {
                lc.set_pull(pull);
                lc.set_standing(standing);
                if lc.push_refused().is_some_and(|refused| Some(&refused.commit) != head.as_ref()) {
                    lc.set_push_refused(None);
                }
            },
            |v| {
                if let Some(report) = keep_report {
                    v.keep_report = report;
                }
                v.repo_ready = true;
                v.review_harnesses = review;
                v.report = report;
                let error = outcome.errors.first().map(|e| crate::auth::redact(e));
                let solved = std::mem::replace(&mut *super::lock(&self.sync_error), error.clone());
                // A clean reconcile takes back only what an earlier one said:
                // a pull's or the connection's error is still true.
                if error.is_some() || (solved.is_some() && v.last_error == solved) {
                    v.last_error = error;
                }
            },
        );
        if let Err(e) = saved {
            outcome.errors.push(format!("saving the Daemon state: {e:#}"));
            self.update(|v| v.last_error = Some(format!("saving the Daemon state: {e:#}")));
        }
        for e in &outcome.errors {
            tracing::warn!("{}", crate::auth::redact(e));
        }

        let mut roots = vec![WatchRoot::new(root.canonicalize().unwrap_or(root), true)];
        roots.push(WatchRoot::new(self.store.file().to_path_buf(), false));
        if let Some(dir) = self.cfg.machine_config.parent() {
            roots.push(WatchRoot::new(dir.to_path_buf(), false));
        }
        for h in harnesses.values() {
            roots.extend(h.skills_dir().map(|p| WatchRoot::new(p, true)));
            roots.extend(h.instructions_file().map(|p| WatchRoot::new(p, true)));
        }
        roots.sort();
        roots.dedup();
        self.roots.send_if_modified(|r| {
            let changed = *r != roots;
            *r = roots;
            changed
        });
        Ok(outcome)
    }

    /// Publishes a Snapshot whose every part is `error`, and an empty
    /// report: the repo is missing or can't be opened, so nothing of the one
    /// that was there may still be answered.
    fn publish_without_repo(&self, error: &Error) {
        let generation = self.snapshot().generation + 1;
        self.snapshot.send_replace(Snapshot::without_repo(generation, error));
        *lock(&self.sync_error) = None;
        self.note(|lc| lc.set_standing(Standing::default()));
        self.update(|v| {
            v.repo_ready = false;
            v.review_harnesses = false;
            v.last_error = None;
            v.report = MachineReport::default();
        });
    }

    /// Where a reconcile leaves the pull: what finishing a stopped pull
    /// (`finished`) found, else what was known, checked against the repo.
    /// `journal`: the Baseline of the pull whose journal is there, if one is
    /// (it decides whether a pull is pending). A remembered block whose
    /// Baseline `HEAD` has reached since (a pull while the daemon was
    /// stopped) is over. So is a remembered pending pull whose journal is
    /// gone and whose own Baseline `HEAD` contains: it finished, and the
    /// process stopped before it could record that. A block whose commit no
    /// longer contains `HEAD` (a commit was made since) is over too: the
    /// histories went apart, which ancestry says.
    pub(super) fn pull_after_reconcile(
        &self,
        root: &Path,
        finished: Option<PullState>,
        journal: Option<String>,
    ) -> PullState {
        if let Some(pull) = finished {
            return pull;
        }
        let over = |baseline: &str| match plumbing::rev(root, "HEAD") {
            // The first Baseline clashes with files even before any commit.
            Ok(None) => false,
            // A lone init commit gives way to the backup's first Baseline.
            _ => !Repo::open_git_only(root)
                .and_then(|repo| repo.relation(baseline))
                .is_ok_and(|relation| matches!(relation, Relation::Newer | Relation::Unrelated)),
        };
        match (self.lifecycle().pull().clone(), journal) {
            (PullState::Pending { source, baseline, items }, Some(journal)) if baseline == journal => {
                PullState::Pending { source, baseline, items }
            }
            (_, Some(baseline)) => {
                PullState::Pending { source: self.source_of(&baseline), baseline, items: Vec::new() }
            }
            (PullState::Pending { source, baseline, items }, None) => {
                if items.is_empty() || over(&baseline) {
                    PullState::Clear
                } else {
                    PullState::Blocked { source, baseline, items }
                }
            }
            (PullState::Blocked { baseline, .. }, None) if over(&baseline) => PullState::Clear,
            (pull, None) => pull,
        }
    }

    /// The source whose tip holds `commit`: `None` for a merge made here.
    fn source_of(&self, commit: &str) -> Option<Source> {
        let root = self.repo_root();
        let holds = |tip: &str| plumbing::is_ancestor(root, commit, tip).unwrap_or(false);
        let peers = sk1ll_core::git::exchange::peer_tips(root).unwrap_or_default();
        if let Some((id, _)) = peers.into_iter().find(|(_, tip)| holds(tip)) {
            return Some(Source::Peer(id));
        }
        plumbing::remote_head(root).ok().flatten().filter(|tip| holds(tip)).map(|_| Source::Backup)
    }

    /// A background reconcile, after file changes or the periodic tick: and
    /// if the Draft changed, a stopped pull is tried again.
    async fn reconcile_in_background(self: &Arc<Self>) -> Result<()> {
        self.blocking(|d, eng| {
            // Housekeeping, as everywhere: a failed prune never stops the
            // reconcile, and the next one tries again.
            if let Err(e) = recovery::prune(std::time::SystemTime::now()) {
                tracing::warn!("pruning the recovery area: {e}");
            }
            d.reconcile(eng).map(drop)
        })
        .await?;
        self.retry_stopped_pull().await;
        Ok(())
    }
}

/// Reconciles whenever woken ([`Daemon::wake`]); wakes while one runs make
/// one more.
pub(crate) async fn run(d: Arc<Daemon>) {
    loop {
        d.wakeups.notified().await;
        if let Err(e) = d.reconcile_in_background().await {
            d.set_sync_error(format!("sync after file change: {e}"));
        }
    }
}

/// The harnesses a Machine reports: names and kinds.
fn reported_harnesses(harnesses: &BTreeMap<String, sk1ll_core::Harness>) -> Vec<sk1ll_proto::ReportedHarness> {
    harnesses
        .iter()
        .map(|(name, h)| sk1ll_proto::ReportedHarness { name: name.clone(), kind: h.kind.clone() })
        .collect()
}

/// The working tree's items, by Item ID. Incomplete while metadata is
/// unreadable, a pull is pending (the tree is partial), an item has no
/// Item ID yet (a reconcile writes one; none is ever derived), or two items
/// share one (until `repair-ids`). A report with only those and `harnesses`
/// filled in.
fn repo_inventory(root: &Path, harnesses: Vec<sk1ll_proto::ReportedHarness>) -> MachineReport {
    let inventory = sk1ll_core::item_id::working_inventory(root);
    let mut errors = inventory.errors;
    match Repo::open_git_only(root).and_then(|repo| repo.pull_pending()) {
        Ok(false) => {}
        Ok(true) => errors.insert(0, "a pull is pending, so the working tree is partial".into()),
        Err(e) => errors.insert(0, e.to_string()),
    }
    let mut items = Vec::new();
    let mut unassigned = Vec::new();
    for (item, id) in inventory.items {
        match id {
            Some(id) => items.push(sk1ll_proto::ReportedItem { placed_in: None, item, id }),
            None => unassigned.push(item.to_string()),
        }
    }
    if !unassigned.is_empty() {
        errors.push(format!("no Item ID yet: {}", unassigned.join(", ")));
    }
    let mut seen = BTreeMap::new();
    for reported in &items {
        if let Some(first) = seen.insert(&reported.id, &reported.item) {
            errors.push(format!("{first} and {} share the Item ID {}", reported.item, reported.id));
        }
    }
    let inventory_error = errors.first().map(|error| crate::auth::redact(error));
    let collections = sk1ll_core::Collections::load(root).ok().map(|all| {
        let reported = |c: &sk1ll_core::Collection| sk1ll_proto::ReportedCollection {
            id: c.id.clone(),
            name: c.name.clone(),
            items: c.items.iter().cloned().collect(),
        };
        all.iter().map(reported).collect()
    });
    MachineReport {
        items,
        collections,
        inventory_complete: inventory_error.is_none(),
        inventory_error,
        harnesses,
        ..Default::default()
    }
}

pub(super) fn repo_report(
    root: &Path,
    harnesses: Vec<sk1ll_proto::ReportedHarness>,
    drafts: Vec<ItemRef>,
) -> Result<MachineReport> {
    Ok(MachineReport {
        baseline: plumbing::baseline(root)?,
        drafts,
        unpushed: plumbing::unpushed_items(root)?,
        ..repo_inventory(root, harnesses)
    })
}

#[derive(Default)]
pub(super) struct ReconcileOutcome {
    pub(super) errors: Vec<String>,
    pub(super) completed: Vec<PlacementView>,
    pub(super) changed: Option<PlacementView>,
}
