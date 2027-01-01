//! This Machine's Assignment ([`AssignmentStore`]): a machine-local file
//! ([ADR 0004]). A write has no network step: it is checked, saved and
//! applied in one step under the engine mutex ([`AssignmentStore::write`]),
//! so nothing can take its revision meanwhile.
//!
//! Loading and reading change nothing: a pending Harness rename is finished
//! only under the engine mutex and the machine lock
//! ([`AssignmentStore::finish_interrupted_rename`]), never by a reader.
//!
//! What was just loaded is never written back unless something changed, and
//! every save is a compare-and-swap against the exact bytes of the file and
//! its revision record it was derived from ([`AssignmentStore::swap`]): a
//! hand edit that lands after the load fails the save instead of being
//! replaced by what was loaded before it.
//!
//! Every new revision is recorded in the [`history`] once it is saved, which
//! can only fail the record, never the save ([ADR 0014]).
//!
//! [ADR 0004]: ../../../docs/adr/0004-assignment-is-machine-local.md
//! [ADR 0014]: ../../../docs/adr/0014-the-assignment-has-a-history.md

use std::path::{Path, PathBuf};

use sk1ll_core::assignment::{ExistingItems, Toggle};
use sk1ll_core::collections::Inventory;
use sk1ll_core::harness_rename::{RenameIntent, RenameRequest};
use sk1ll_core::{Assignment, Collections, ItemRef, MachineConfig, Repo, ToggleKind};
use sk1ll_proto::{AssignmentChanges, AssignmentSnapshot, AssignmentUpdate};

use crate::Config;
use crate::daemon::{Daemon, Engine};
use crate::error::{Error, Result};
use crate::local_api::AssignmentOrigin;
use crate::state;

pub(crate) mod history;
pub(crate) mod library;

use history::{History, Log, Step};

/// A change to this Machine's Assignment.
#[derive(Debug, Clone)]
pub(crate) enum AssignmentWrite {
    /// Toggles and defaults.
    Changes(AssignmentChanges),
    /// Both defaults and every toggle of one harness.
    Harness { harness: String, enabled: bool },
    /// The whole Assignment, made from revision `expected`.
    Replace { assignment: Assignment, expected: u64 },
}

/// The machine-local Assignment file, which the daemon and hand edits
/// change. Its revision, kept next to the state file, grows with every
/// change the daemon sees.
pub(crate) struct AssignmentStore {
    file: PathBuf,
    /// For a read-only engine: where sk1ll 0.3.0 kept the file, read while
    /// no engine has moved it yet ([`Assignment::move_from`]).
    old_file: Option<PathBuf>,
    revisions: PathBuf,
    machine_config: PathBuf,
    /// sk1ll's state directory, where a pending Harness rename is kept.
    state_dir: PathBuf,
    pub(crate) history: History,
}

/// How often a write starts over because the file was edited
/// by hand while it was being made.
const WRITE_ATTEMPTS: usize = 3;

/// What a snapshot is derived from, read once: the exact bytes
/// of the Assignment file and of its revision record, and what they hold.
pub(crate) struct Observed {
    file: Option<Vec<u8>>,
    record: Option<Vec<u8>>,
    assignment: Assignment,
    recorded: Option<AssignmentSnapshot>,
}

impl Observed {
    /// The snapshot the file is: at the recorded revision, or at the one
    /// after it if the file changed since (a hand edit). `floor`, the
    /// applied snapshot, keeps revisions from going back if the record does.
    fn snapshot(&self, floor: Option<&AssignmentSnapshot>) -> AssignmentSnapshot {
        let revision = self.previous(floor).map_or(1, |p| p.revision + u64::from(p.assignment != self.assignment));
        AssignmentSnapshot { revision, assignment: self.assignment.clone() }
    }

    /// The last revision known before the file was read.
    fn previous<'a>(&'a self, floor: Option<&'a AssignmentSnapshot>) -> Option<&'a AssignmentSnapshot> {
        match (self.recorded.as_ref(), floor) {
            (Some(recorded), Some(floor)) if floor.revision > recorded.revision => Some(floor),
            (Some(recorded), _) => Some(recorded),
            (None, floor) => floor,
        }
    }

    /// Whether `snap` is what the record holds already.
    fn records(&self, snap: &AssignmentSnapshot) -> bool {
        self.recorded.as_ref() == Some(snap)
    }
}

impl AssignmentStore {
    /// The store for `cfg`. `old_file`: see [`AssignmentStore::old_file`].
    pub(crate) fn new(cfg: &Config, old_file: Option<PathBuf>) -> Self {
        Self {
            file: cfg.assignment.clone(),
            old_file,
            revisions: cfg.assignment_revision_path(),
            machine_config: cfg.machine_config.clone(),
            state_dir: cfg.state_dir.clone(),
            history: History::new(cfg.assignment_history_path()),
        }
    }

    /// The snapshot to start from, read without writing anything.
    pub(crate) fn load(&self) -> anyhow::Result<AssignmentSnapshot> {
        Ok(self.observe()?.snapshot(self.history.last().as_ref()))
    }

    /// [`load`](AssignmentStore::load), for an engine that holds the machine
    /// lock, as it starts: a hand edit made while no engine ran becomes a
    /// revision of its own, and nothing is written if there was none. The
    /// history starts here if there is none, and gets what a stop kept from
    /// it; its last revision keeps the count going if the record is gone.
    pub(crate) fn settle(&self) -> anyhow::Result<AssignmentSnapshot> {
        let last = self.history.last();
        let history = self.history.lock();
        let (observed, snap, _) = self.settle_file(last.as_ref())?;
        // The refresh that finishes a pending rename records it as one.
        if matches!(RenameIntent::load(&self.state_dir, &self.machine_config), Ok(None)) {
            history.record(observed.previous(last.as_ref()), &[Step::external(&snap, None)]);
        }
        Ok(snap)
    }

    /// What a hand edit of the file changed, as the snapshot that follows
    /// `applied`. `None`: nothing did. Writes nothing, so readers may call it.
    pub(crate) fn reload(&self, applied: &AssignmentSnapshot) -> Result<Option<AssignmentSnapshot>> {
        let observed = self.observe()?;
        if applied.assignment == observed.assignment {
            return Ok(None);
        }
        Ok(Some(observed.snapshot(Some(applied))))
    }

    /// Under the engine mutex and the machine lock: finishes a Harness
    /// rename that stopped between its writes, and answers which.
    pub(crate) fn finish_interrupted_rename(&self) -> Result<Option<RenameRequest>> {
        let Some(intent) = RenameIntent::load(&self.state_dir, &self.machine_config)? else { return Ok(None) };
        intent.apply(&self.machine_config, &self.file)?;
        Ok(Some(intent.request))
    }

    /// The history up to the Assignment as it is now, a hand edit not
    /// applied yet included. A reader: what the file lacks is added in
    /// memory only.
    pub(crate) fn recorded_changes(&self) -> Result<Log> {
        let history = self.history.lock();
        let mut log = history.read();
        let observed = self.observe()?;
        let last = log.last();
        let previous = observed.previous(last.as_ref());
        let renamed = RenameIntent::load(&self.state_dir, &self.machine_config)
            .ok()
            .flatten()
            .filter(|_| previous.is_some_and(|p| p.assignment != observed.assignment))
            .map(|intent| intent.request);
        log.record(previous, &[Step::external(&observed.snapshot(last.as_ref()), renamed.as_ref())]);
        Ok(log)
    }

    /// The file whose edits change the Assignment: an Input of the
    /// reconcile, and watched.
    pub(crate) fn file(&self) -> &Path {
        &self.file
    }

    /// The Assignment as it is now: the applied snapshot, or a hand edit not
    /// applied yet as the revision after it.
    pub(crate) fn get(&self, d: &Daemon) -> Result<AssignmentSnapshot> {
        let applied = d.applied();
        Ok(self.reload(&applied)?.unwrap_or_else(|| applied.as_ref().clone()))
    }

    /// Reads the file and its revision record.
    pub(crate) fn observe(&self) -> Result<Observed> {
        let record = state::read_snapshot(&self.revisions)?;
        let recorded = state::parse_snapshot(&self.revisions, record.as_deref())?;
        let (mut file, mut assignment) = Assignment::observe(&self.file)?;
        if file.is_none()
            && let Some(old) = &self.old_file
        {
            (file, assignment) = Assignment::observe(old)?;
            if file.is_none() {
                // Perhaps moved between the two looks.
                (file, assignment) = Assignment::observe(&self.file)?;
            }
        }
        Ok(Observed { file, record, assignment, recorded })
    }

    /// Under the machine lock: the snapshot the file is, recorded as such
    /// unless it is already (a hand edit becomes the revision after
    /// `applied`), by a compare-and-swap; a hand edit that lands meanwhile is
    /// read again, never replaced. Writes nothing when nothing changed.
    /// `renamed`: the Harness rename that made the change, if one did.
    pub(crate) fn settle_after(
        &self,
        applied: &AssignmentSnapshot,
        renamed: Option<&RenameRequest>,
    ) -> Result<AssignmentSnapshot> {
        let history = self.history.lock();
        let (observed, snap, new) = self.settle_file(Some(applied))?;
        if new || renamed.is_some() {
            history.record(observed.previous(Some(applied)), &[Step::external(&snap, renamed)]);
        }
        Ok(snap)
    }

    /// The snapshot the file is, what it was read from, and whether its
    /// revision is new.
    fn settle_file(&self, applied: Option<&AssignmentSnapshot>) -> Result<(Observed, AssignmentSnapshot, bool)> {
        for _ in 0..WRITE_ATTEMPTS {
            let observed = self.observe()?;
            let snap = observed.snapshot(applied);
            let recorded = observed.records(&snap);
            if recorded || self.swap(&observed, &snap)? {
                return Ok((observed, snap, !recorded));
            }
            tracing::info!("the Assignment file changed while its revision was recorded; reading it again");
        }
        Err(Error::Conflict("the Assignment file kept changing while its revision was recorded; try again".into()))
    }

    /// Makes `write` to the file, under the engine mutex and the machine
    /// lock, in one step: what it is made from (the applied revision, with a
    /// hand edit taken up first), the next revision, saving both and
    /// applying them to the harnesses. The save is a compare-and-swap: if
    /// the file or its revision is no longer what the write was made from
    /// (a hand edit landed meanwhile), nothing is written and the write is
    /// made again from the new revision, so it is never lost and never
    /// overwrites the edit.
    pub(crate) fn write(
        &self,
        d: &Daemon,
        eng: &mut Engine,
        write: &AssignmentWrite,
        origin: &AssignmentOrigin,
    ) -> Result<AssignmentUpdate> {
        self.write_with(d, eng, origin, |base, assignment| match write {
            AssignmentWrite::Changes(changes) => {
                check_expected(changes, base, &d.machine_id)?;
                apply_changes(assignment, changes, d)
            }
            AssignmentWrite::Harness { harness, enabled } => {
                known_harness(d, harness)?;
                assignment.set_harness(harness, *enabled);
                Ok(())
            }
            AssignmentWrite::Replace { assignment: next, expected } => {
                check_revision(*expected, base, &d.machine_id)?;
                *assignment = next.clone();
                Ok(())
            }
        })
    }

    /// Gives `to` what `from` has (see [`Assignment::copy_harness`]), as
    /// [`Self::write`] makes a write. `to` need not be in `machine.toml`
    /// yet: a Harness being added is seeded before it is.
    pub(crate) fn copy_harness(&self, d: &Daemon, eng: &mut Engine, from: &str, to: &str) -> Result<AssignmentUpdate> {
        self.write_with(d, eng, &AssignmentOrigin::Local, |_, assignment| {
            assignment.copy_harness(from, to);
            Ok(())
        })
    }

    fn write_with(
        &self,
        d: &Daemon,
        eng: &mut Engine,
        origin: &AssignmentOrigin,
        edit: impl Fn(&AssignmentSnapshot, &mut Assignment) -> Result<()>,
    ) -> Result<AssignmentUpdate> {
        d.require_repo()?;
        d.lock_repo(eng)?;
        let mut renamed = None;
        for _ in 0..WRITE_ATTEMPTS {
            renamed = self.finish_interrupted_rename()?.or(renamed);
            // Made from the file as it is now, a hand edit included.
            let observed = self.observe()?;
            let applied = d.applied();
            let base = observed.snapshot(Some(&applied));
            let mut assignment = base.assignment.clone();
            edit(&base, &mut assignment)?;
            let history = self.history.lock();
            let taken_up = Step::external(&base, renamed.as_ref());
            if assignment == base.assignment {
                // Nothing to write but a hand edit's revision, if there was one.
                let recorded = observed.records(&base);
                if !recorded && !self.swap(&observed, &base)? {
                    continue;
                }
                if !recorded || renamed.is_some() {
                    history.record(observed.previous(Some(&applied)), &[taken_up]);
                }
                drop(history);
                d.record_assignment(&applied, &base, &AssignmentOrigin::HandEdit);
                let newer = (*applied != base).then(|| base.clone());
                let errors = d.install_assignment(eng, newer);
                return Ok(AssignmentUpdate { revision: base.revision, assignment, errors });
            }
            let snap = AssignmentSnapshot { revision: base.revision + 1, assignment };
            if !self.swap(&observed, &snap)? {
                tracing::info!("the Assignment file changed while a write was made from it; making it again");
                continue;
            }
            let (revision, assignment) = (snap.revision, snap.assignment.clone());
            tracing::debug!("Assignment revision {revision}, by {origin:?}");
            history.record(observed.previous(Some(&applied)), &[taken_up, Step::write(&snap, origin)]);
            drop(history);
            d.record_assignment(&applied, &base, &AssignmentOrigin::HandEdit);
            d.record_assignment(&base, &snap, origin);
            let errors = d.install_assignment(eng, Some(snap));
            return Ok(AssignmentUpdate { revision, assignment, errors });
        }
        Err(Error::Conflict("the Assignment file kept changing while this write was made; try again".into()))
    }

    /// Saves `next` if the file and its revision record still hold exactly
    /// the bytes `base` read: `false`, with nothing written, if not. Only
    /// what changed is written: the file if `next` changes the Assignment,
    /// the record if it isn't `next` already. The file is replaced
    /// atomically, its record after it, so a stop in between leaves a file
    /// that is newer than its record, which the next load counts as one more.
    pub(crate) fn swap(&self, base: &Observed, next: &AssignmentSnapshot) -> Result<bool> {
        // A hand edit landing after `base` was read.
        sk1ll_core::failpoint!(DaemonStoreBeforeSwap, &self.file);
        if state::read_snapshot(&self.revisions)? != base.record {
            return Ok(false);
        }
        if next.assignment != base.assignment {
            if !next.assignment.swap(&self.file, base.file.as_deref())? {
                return Ok(false);
            }
        } else if Assignment::observe(&self.file)?.0 != base.file {
            return Ok(false);
        }
        sk1ll_core::failpoint!(DaemonStoreBeforeRecord, &self.file);
        if !base.records(next) {
            state::save_snapshot(&self.revisions, next)?;
        }
        Ok(true)
    }
}

fn known_harness(d: &Daemon, harness: &str) -> Result<()> {
    if !MachineConfig::load(&d.cfg.machine_config)?.harnesses().contains_key(harness) {
        return Err(unknown_harness(harness));
    }
    Ok(())
}

pub(crate) fn unknown_harness(harness: &str) -> Error {
    Error::BadRequest(format!("unknown Harness `{harness}`"))
}

/// A write made from a stale view is refused.
fn check_expected(changes: &AssignmentChanges, applied: &AssignmentSnapshot, machine: &str) -> Result<()> {
    let Some(expected) = &changes.expected else { return Ok(()) };
    check_revision(expected.revision, applied, machine)
}

fn check_revision(expected: u64, applied: &AssignmentSnapshot, machine: &str) -> Result<()> {
    if applied.revision != expected {
        return Err(Error::Conflict(format!(
            "the Assignment of `{machine}` changed since revision {expected} (now {}); reload it",
            applied.revision
        )));
    }
    Ok(())
}

/// Applies `changes`, replaced Harnesses first and then each toggle
/// ([`Assignment::apply`]): changing a
/// default first records every item's current value by Item ID, so each
/// item needs one.
fn apply_changes(assignment: &mut Assignment, changes: &AssignmentChanges, d: &Daemon) -> Result<()> {
    let root = d.repo_root();
    let mut repo = Repo::open(root)?;
    // A pending pull's tree is partial: no Item IDs are written into it.
    if !repo.pull_pending()? && repo.assign_missing_ids()? > 0 {
        repo = Repo::open(root)?;
    }
    let collections = match needs_collections(assignment, changes) {
        true => Collections::load(root)?,
        false => Collections::default(),
    };
    let harnesses = MachineConfig::load(&d.cfg.machine_config)?.harnesses();
    apply_in_memory(assignment, changes, &repo.item_ids()?, collections, |h| harnesses.contains_key(h))
}

/// Whether making `changes` needs `collections.toml`. An unreadable one
/// refuses a write only where it matters: turning a collection on or off, and
/// a default that items may follow instead of a collection. A setting can
/// always be cleared.
pub(crate) fn needs_collections(assignment: &Assignment, changes: &AssignmentChanges) -> bool {
    let uses = |h: &sk1ll_core::HarnessAssignment| !h.collections.is_empty();
    let used = assignment.harnesses.values().chain(changes.replace.values()).any(uses);
    changes.changes.iter().any(|c| match c.kind {
        ToggleKind::Collection => c.enabled.is_some(),
        kind => !kind.has_item() && used,
    })
}

/// What a write makes of `assignment`, and a preview of one: nothing is
/// read or written here.
pub(crate) fn apply_in_memory(
    assignment: &mut Assignment,
    changes: &AssignmentChanges,
    items: &Inventory,
    collections: Collections,
    known: impl Fn(&str) -> bool,
) -> Result<()> {
    let ids = |rule: bool| {
        let of_kind = items.iter().filter(move |(item, _)| matches!(item, ItemRef::Rule(_)) == rule);
        of_kind.filter_map(|(_, id)| id.clone())
    };
    let unassigned = items.iter().any(|(_, id)| id.is_none());
    let existing = ExistingItems::new(ids(false), ids(true)).with_collections(collections);
    let known_harness = |harness: &str| known(harness).then_some(()).ok_or_else(|| unknown_harness(harness));
    let invalid =
        || Error::BadRequest("item and collection toggles need an ID; defaults need enabled and take no item".into());
    for (harness, replacement) in &changes.replace {
        known_harness(harness)?;
        assignment.harnesses.insert(harness.clone(), replacement.clone());
    }
    for change in &changes.changes {
        known_harness(&change.harness)?;
        let toggle = Toggle {
            harness: &change.harness,
            kind: change.kind,
            item_id: change.item_id.as_ref(),
            value: change.enabled,
        };
        if toggle.validate().is_err() || (!change.kind.has_item() && change.name.is_some()) {
            return Err(invalid());
        }
        if unassigned && !change.kind.has_item() {
            return Err(Error::Conflict(
                "an item has no Item ID yet (a pull is pending); change the defaults once it has finished".into(),
            ));
        }
        assignment.apply(toggle, &existing).map_err(|_| invalid())?;
    }
    Ok(())
}
