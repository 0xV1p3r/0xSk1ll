//! The recorded changes of this Machine's Assignment and its named
//! snapshots ([`History`]): one private file beside the state file
//! ([ADR 0014]).
//!
//! A change is recorded once the Assignment and its revision are saved.
//! Failing to record it fails nothing: the next one finds that the history
//! ends at an earlier revision than its own starts from, and records what
//! lies between as a change of unknown origin ([`Log::record`]). Each change
//! holds the Assignment before and after it, so none is ever derived from a
//! neighbour that may be missing.
//!
//! An Assignment is stored as one content-addressed part per Harness, so a
//! toggle adds only the Harness it changed. A part that isn't what its
//! address says is unreadable, never wrong. An unreadable file, or one with
//! unreadable entries, is set aside before the next write, not overwritten.
//!
//! [ADR 0014]: ../../../../docs/adr/0014-the-assignment-has-a-history.md

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sk1ll_core::harness_rename::RenameRequest;
use sk1ll_core::{Assignment, HarnessAssignment};
use sk1ll_proto::AssignmentSnapshot;

use crate::daemon::now;
use crate::error::{Error, Result};
use crate::local_api::{AssignmentOrigin, HarnessRenamed, NamedAssignment};
use crate::state;

const VERSION: u64 = 1;
/// How many changes are kept.
const MAX_CHANGES: usize = 500;
/// How large the file may get before older changes go.
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_SNAPSHOTS: usize = 50;
/// What the named snapshots alone may take, so there is room for changes.
const MAX_SNAPSHOT_BYTES: usize = MAX_BYTES / 2;
const MAX_NAME: usize = 80;
/// Nothing sk1ll wrote is larger.
const MAX_READ: u64 = 16 * MAX_BYTES as u64;
/// What JavaScript, and so the GUI, counts exactly.
const MAX_REVISION: u64 = 1 << 53;

/// An Assignment, its Harnesses by the address of their part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    new_harnesses_default: bool,
    harnesses: BTreeMap<String, String>,
}

/// One recorded change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Change {
    pub(crate) revision: u64,
    pub(crate) at: i64,
    /// The revision it was made from; `None` for the start of the history.
    pub(crate) previous: Option<u64>,
    before: Option<Stored>,
    after: Stored,
    pub(crate) origin: Option<AssignmentOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) renamed: Option<HarnessRenamed>,
}

/// A Harness rename. An Assignment of revision `after` or an earlier one
/// has the Harness under its old name. Kept apart from the changes: a
/// rename of a Harness without an entry makes no revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Rename {
    after: u64,
    #[serde(flatten)]
    names: HarnessRenamed,
}

/// A named snapshot. It outlives the renames the history forgets, so each
/// rename is made in it at once: its Harnesses go by their names of now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Named {
    #[serde(flatten)]
    view: NamedAssignment,
    assignment: Stored,
}

/// Something that made the Assignment what `snap` holds.
pub(crate) struct Step<'a> {
    snap: &'a AssignmentSnapshot,
    cause: Cause<'a>,
}

enum Cause<'a> {
    Write(&'a AssignmentOrigin),
    /// Found in the file.
    External,
    Rename(&'a RenameRequest),
}

impl<'a> Step<'a> {
    pub(crate) fn write(snap: &'a AssignmentSnapshot, origin: &'a AssignmentOrigin) -> Self {
        Self { snap, cause: Cause::Write(origin) }
    }

    /// The file as it was found: left so by `renamed`, or else by hand if it
    /// isn't what was known before.
    pub(crate) fn external(snap: &'a AssignmentSnapshot, renamed: Option<&'a RenameRequest>) -> Self {
        Self { snap, cause: renamed.map_or(Cause::External, Cause::Rename) }
    }
}

/// An Assignment as it was at `revision`. Its Harnesses are named as they
/// were at the revision `named_at`, or as they are now if that is after the
/// last one.
#[derive(Debug, Clone)]
pub(crate) struct Past {
    pub(crate) revision: u64,
    pub(crate) named_at: u64,
    pub(crate) assignment: Assignment,
}

/// The history as read, or as a write makes it.
#[derive(Debug, Default)]
pub(crate) struct Log {
    /// Oldest first, by rising revision.
    changes: Vec<Change>,
    renames: Vec<Rename>,
    snapshots: Vec<Named>,
    parts: BTreeMap<String, HarnessAssignment>,
    /// What of the file could not be read.
    pub(crate) problem: Option<String>,
}

fn address(part: &HarnessAssignment) -> String {
    let json = serde_json::to_string(part).expect("serializing an Assignment");
    sk1ll_core::hash::hash_str(&json).trim_start_matches("sha256:").chars().take(24).collect()
}

/// Makes the rename in an Assignment from before it.
fn rename(assignment: &mut Assignment, names: &HarnessRenamed) {
    assignment.rename_harness(&names.from, &names.to);
}

impl Log {
    fn parse(bytes: &[u8]) -> std::result::Result<Self, String> {
        let mut file: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if file["version"] != VERSION {
            return Err("another version of sk1ll wrote it".into());
        }
        let mut unreadable = 0;
        let mut list = |key: &str| match file.get_mut(key).map(Value::take) {
            Some(Value::Array(values)) => values,
            _ => {
                unreadable += 1;
                Vec::new()
            }
        };
        let [changes, renames, snapshots] = ["changes", "renames", "snapshots"].map(&mut list);
        fn each<T: serde::de::DeserializeOwned>(values: Vec<Value>, unreadable: &mut usize) -> Vec<T> {
            let count = values.len();
            let read: Vec<T> = values.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
            *unreadable += count - read.len();
            read
        }
        let mut log = Self {
            changes: each(changes, &mut unreadable),
            renames: each(renames, &mut unreadable),
            snapshots: each(snapshots, &mut unreadable),
            ..Self::default()
        };
        match file.get_mut("harnesses").map(Value::take) {
            Some(Value::Object(parts)) => {
                for (key, value) in parts {
                    match serde_json::from_value::<HarnessAssignment>(value) {
                        Ok(part) if address(&part) == key => drop(log.parts.insert(key, part)),
                        _ => unreadable += 1,
                    }
                }
            }
            _ => unreadable += 1,
        }
        let mut last = 0;
        log.changes.retain(|c| {
            let fits = c.revision > last
                && c.revision < MAX_REVISION
                && c.previous.is_none_or(|p| p >= last && p < c.revision)
                && c.previous.is_some() == c.before.is_some();
            if fits {
                last = c.revision;
            } else {
                unreadable += 1;
            }
            fits
        });
        log.fill_gaps();
        if unreadable > 0 {
            log.problem = Some(format!("some of the Assignment history could not be read ({unreadable} in all)"));
        }
        Ok(log)
    }

    /// What lay between two changes when one between them is gone: a change
    /// of unknown origin, from what the one left to what the other found.
    fn fill_gaps(&mut self) {
        let changes = std::mem::take(&mut self.changes);
        for change in changes {
            if let (Some(last), Some(previous), Some(before)) = (self.changes.last(), change.previous, &change.before)
                && previous > last.revision
            {
                let gap = Change {
                    revision: previous,
                    at: change.at,
                    previous: Some(last.revision),
                    before: Some(last.after.clone()),
                    after: before.clone(),
                    origin: None,
                    renamed: None,
                };
                self.changes.push(gap);
            }
            self.changes.push(change);
        }
    }

    fn store(&mut self, assignment: &Assignment) -> Stored {
        let harnesses = assignment
            .harnesses
            .iter()
            .map(|(name, part)| {
                let key = address(part);
                self.parts.entry(key.clone()).or_insert_with(|| part.clone());
                (name.clone(), key)
            })
            .collect();
        Stored { new_harnesses_default: assignment.new_harnesses_default, harnesses }
    }

    /// `None`: a part of it is unreadable.
    fn rebuild(&self, stored: &Stored) -> Option<Assignment> {
        let harnesses = stored.harnesses.iter().map(|(name, key)| Some((name.clone(), self.parts.get(key)?.clone())));
        Some(Assignment {
            harnesses: harnesses.collect::<Option<_>>()?,
            new_harnesses_default: stored.new_harnesses_default,
        })
    }

    /// The Assignment the last change left.
    pub(crate) fn last(&self) -> Option<AssignmentSnapshot> {
        let last = self.changes.last()?;
        Some(AssignmentSnapshot { revision: last.revision, assignment: self.rebuild(&last.after)? })
    }

    /// Records `steps`, made one after the other from `previous`, the last
    /// revision known before them. A revision that is in already is left.
    pub(crate) fn record(&mut self, previous: Option<&AssignmentSnapshot>, steps: &[Step<'_>]) {
        // A rename whose revision was recorded without its history is no gap.
        let renamed = steps.first().is_some_and(|step| {
            matches!(step.cause, Cause::Rename(_)) && previous.is_some_and(|p| p.revision == step.snap.revision)
        });
        let mut before = previous;
        if let Some(previous) = previous.filter(|_| !renamed || self.changes.is_empty()) {
            self.push(None, previous, None, None);
        }
        for Step { snap, cause } in steps {
            let from = before.filter(|p| p.revision < snap.revision);
            let names = match cause {
                Cause::Rename(request) => Some(HarnessRenamed { from: request.from.clone(), to: request.to.clone() }),
                _ => None,
            };
            let origin = match cause {
                Cause::Write(origin) => Some((*origin).clone()),
                Cause::External => from.map(|_| AssignmentOrigin::HandEdit),
                Cause::Rename(_) => Some(AssignmentOrigin::Local),
            };
            let after = self.push(from, snap, origin, names.clone()).unwrap_or(snap.revision);
            if let Some(names) = names {
                self.renamed(Rename { after, names });
            }
            before = Some(snap);
        }
    }

    /// Adds the change to `snap`, from `before` or else from where the
    /// history ends, unless that is there already. Answers the revision it
    /// was made from.
    fn push(
        &mut self,
        before: Option<&AssignmentSnapshot>,
        snap: &AssignmentSnapshot,
        origin: Option<AssignmentOrigin>,
        renamed: Option<HarnessRenamed>,
    ) -> Option<u64> {
        let last = self.changes.last().map(|last| (last.revision, last.after.clone()));
        if last.as_ref().is_some_and(|(revision, _)| *revision >= snap.revision) {
            return None;
        }
        let from = match before {
            Some(before) => Some((before.revision, self.store(&before.assignment))),
            None => last,
        };
        let after = self.store(&snap.assignment);
        let origin = origin.filter(|_| from.is_some());
        let (previous, before) = from.unzip();
        self.changes.push(Change { revision: snap.revision, at: now(), previous, before, after, origin, renamed });
        previous
    }

    fn renamed(&mut self, rename_made: Rename) {
        for i in 0..self.snapshots.len() {
            if let Some(mut assignment) = self.rebuild(&self.snapshots[i].assignment) {
                rename(&mut assignment, &rename_made.names);
                self.snapshots[i].assignment = self.store(&assignment);
            }
        }
        self.renames.push(rename_made);
    }

    /// Newest first.
    pub(crate) fn changes(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().rev()
    }

    pub(crate) fn change(&self, revision: u64) -> Result<&Change> {
        self.changes.iter().find(|c| c.revision == revision).ok_or_else(|| {
            Error::NotFound(format!("the Assignment history has no change that made revision {revision}"))
        })
    }

    /// The Assignment before and after `change`; `None` for a side that is
    /// not known.
    pub(crate) fn sides(&self, change: &Change) -> (Option<Past>, Option<Past>) {
        let past =
            |revision, stored: &Stored| Some(Past { revision, named_at: revision, assignment: self.rebuild(stored)? });
        let before = change.previous.zip(change.before.as_ref());
        (before.and_then(|(revision, stored)| past(revision, stored)), past(change.revision, &change.after))
    }

    pub(crate) fn revision(&self, revision: u64) -> Result<Past> {
        for change in &self.changes {
            for (at, stored) in
                [(change.previous, change.before.as_ref()), (Some(change.revision), Some(&change.after))]
            {
                if at == Some(revision)
                    && let Some(assignment) = stored.and_then(|stored| self.rebuild(stored))
                {
                    return Ok(Past { revision, named_at: revision, assignment });
                }
            }
        }
        Err(Error::NotFound(format!("the Assignment history doesn't have revision {revision}")))
    }

    /// The end of the history.
    pub(crate) fn now(&self) -> Result<Past> {
        let last = self.last().ok_or_else(|| Error::Internal(anyhow::anyhow!("the Assignment history is empty")))?;
        Ok(Past { revision: last.revision, named_at: self.end(), assignment: last.assignment })
    }

    /// After the last revision, and so after every rename.
    pub(crate) fn end(&self) -> u64 {
        self.changes.last().map_or(0, |c| c.revision) + 1
    }

    pub(crate) fn snapshot(&self, name: &str) -> Result<Past> {
        let named = &self.snapshots[self.position(name)?];
        let assignment = self
            .rebuild(&named.assignment)
            .ok_or_else(|| Error::Conflict(format!("the Assignment snapshot `{name}` could not be read")))?;
        Ok(Past { revision: named.view.revision, named_at: self.end(), assignment })
    }

    /// The renames made between the revisions `from` and `to`.
    pub(crate) fn renames(&self, from: u64, to: u64) -> impl Iterator<Item = &HarnessRenamed> {
        self.renames.iter().filter(move |r| r.after >= from && r.after < to).map(|r| &r.names)
    }

    /// `past` with its Harnesses named as they were at revision `at`.
    pub(crate) fn renamed_to(&self, mut past: Past, at: u64) -> Past {
        for names in self.renames(past.named_at, at) {
            rename(&mut past.assignment, names);
        }
        past.named_at = past.named_at.max(at);
        past
    }

    /// What the Harness called `name` at `revision` is called now; `None`
    /// if a rename gave its name to another.
    pub(crate) fn current_name(&self, name: &str, revision: u64) -> Option<String> {
        self.renames.iter().filter(|r| r.after >= revision).try_fold(name.to_string(), |name, r| {
            if name == r.names.from { Some(r.names.to.clone()) } else { (name != r.names.to).then_some(name) }
        })
    }

    /// Newest first.
    pub(crate) fn snapshots(&self) -> Vec<NamedAssignment> {
        self.snapshots.iter().rev().map(|s| s.view.clone()).collect()
    }

    fn position(&self, name: &str) -> Result<usize> {
        self.snapshots
            .iter()
            .position(|s| s.view.name == name.trim())
            .ok_or_else(|| Error::NotFound(format!("no Assignment snapshot is called `{}`", name.trim())))
    }

    /// `name` trimmed, if a snapshot can have it.
    fn free_name(&self, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(Error::BadRequest(format!(
                "an Assignment snapshot's name has 1 to {MAX_NAME} characters and no control characters"
            )));
        }
        if self.position(name).is_ok() {
            return Err(Error::Conflict(format!("an Assignment snapshot is called `{name}` already")));
        }
        Ok(name.to_string())
    }

    pub(crate) fn save_snapshot(&mut self, name: &str, past: Past) -> Result<()> {
        let name = self.free_name(name)?;
        if self.snapshots.len() >= MAX_SNAPSHOTS {
            return Err(Error::Conflict(format!(
                "there are {MAX_SNAPSHOTS} Assignment snapshots, which is the most; delete one first"
            )));
        }
        let past = self.renamed_to(past, self.end());
        let assignment = self.store(&past.assignment);
        self.snapshots.push(Named { view: NamedAssignment { name, at: now(), revision: past.revision }, assignment });
        if self.encode(&[]).len() > MAX_SNAPSHOT_BYTES {
            return Err(Error::Conflict("the Assignment snapshots take too much space; delete one first".into()));
        }
        Ok(())
    }

    pub(crate) fn rename_snapshot(&mut self, name: &str, to: &str) -> Result<()> {
        let at = self.position(name)?;
        if self.snapshots[at].view.name != to.trim() {
            self.snapshots[at].view.name = self.free_name(to)?;
        }
        Ok(())
    }

    pub(crate) fn delete_snapshot(&mut self, name: &str) -> Result<()> {
        let at = self.position(name)?;
        self.snapshots.remove(at);
        Ok(())
    }

    /// The file with `changes`, and only the renames and parts they and the
    /// snapshots need.
    fn encode(&self, changes: &[Change]) -> Vec<u8> {
        let stored = changes.iter().flat_map(|c| c.before.iter().chain([&c.after]));
        let used: BTreeSet<&String> =
            stored.chain(self.snapshots.iter().map(|s| &s.assignment)).flat_map(|s| s.harnesses.values()).collect();
        let harnesses: BTreeMap<_, _> = self.parts.iter().filter(|(key, _)| used.contains(key)).collect();
        let oldest = changes.first().map_or(u64::MAX, |c| c.previous.unwrap_or(c.revision));
        let extra = self.renames.len().saturating_sub(MAX_CHANGES);
        let renames: Vec<_> = self.renames.iter().skip(extra).filter(|r| r.after >= oldest).collect();
        let file = serde_json::json!({
            "version": VERSION,
            "changes": changes,
            "renames": renames,
            "snapshots": self.snapshots,
            "harnesses": harnesses,
        });
        format!("{file}\n").into_bytes()
    }

    /// The file, without the oldest changes if there are too many or they
    /// take too much space. The last one always stays.
    fn pruned(&self) -> Vec<u8> {
        let mut from = self.changes.len().saturating_sub(MAX_CHANGES);
        // A change goes with the renames it needs, of which `encode` keeps as many.
        let kept = |from: usize| self.renames.iter().filter(|r| r.after >= self.changes[from].revision).count();
        while from + 1 < self.changes.len() && kept(from) > MAX_CHANGES {
            from += 1;
        }
        loop {
            let bytes = self.encode(&self.changes[from..]);
            let left = self.changes.len() - from;
            if bytes.len() <= MAX_BYTES || left <= 1 {
                return bytes;
            }
            from += left.div_ceil(10).min(left - 1);
        }
    }
}

/// The history's file.
pub(crate) struct History {
    path: PathBuf,
    /// Held from the Assignment's save to its record, so a reader never
    /// takes a change that is being recorded for a gap.
    lock: Mutex<()>,
}

pub(crate) struct Locked<'a> {
    path: &'a Path,
    _lock: MutexGuard<'a, ()>,
}

impl History {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, lock: Mutex::default() }
    }

    pub(crate) fn lock(&self) -> Locked<'_> {
        Locked { path: &self.path, _lock: self.lock.lock().unwrap_or_else(|e| e.into_inner()) }
    }

    /// The Assignment as last recorded.
    pub(crate) fn last(&self) -> Option<AssignmentSnapshot> {
        self.lock().read().last()
    }
}

impl Locked<'_> {
    /// The log: an empty one, saying why, if there is no reading it.
    pub(crate) fn read(&self) -> Log {
        self.load().unwrap_or_else(|e| Log { problem: Some(format!("{e:#}")), ..Log::default() })
    }

    fn load(&self) -> anyhow::Result<Log> {
        use anyhow::Context;
        let what = || format!("the Assignment history at {} can't be read", self.path.display());
        match std::fs::metadata(self.path) {
            Ok(meta) if meta.is_file() && meta.len() <= MAX_READ => {}
            Ok(_) => return Err(anyhow::anyhow!("it is no file sk1ll wrote")).with_context(what),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Log::default()),
            Err(e) => return Err(e).with_context(what),
        }
        let bytes = std::fs::read(self.path).with_context(what)?;
        Log::parse(&bytes).map_err(anyhow::Error::msg).with_context(what)
    }

    /// Saves `log`. A file with something unreadable is kept beside it.
    pub(crate) fn save(&self, log: &Log) -> anyhow::Result<()> {
        if let Some(e) = sk1ll_core::failpoint_error!(DaemonStoreBeforeHistory, self.path) {
            return Err(e.into());
        }
        if let Some(problem) = &log.problem {
            let aside = self.path.with_extension("json.unreadable");
            std::fs::rename(self.path, &aside)?;
            tracing::warn!("{problem}; kept as {}", aside.display());
        }
        state::write_private(self.path, &log.pruned())
    }

    /// [`Log::record`], saved. The Assignment is saved already, so a failure
    /// is only warned about; the next record notes the gap.
    pub(crate) fn record(&self, previous: Option<&AssignmentSnapshot>, steps: &[Step<'_>]) {
        let mut log = self.read();
        let before = (log.changes.len(), log.renames.len());
        log.record(previous, steps);
        if before == (log.changes.len(), log.renames.len()) {
            return;
        }
        if let Err(e) = self.save(&log) {
            tracing::warn!("could not record the Assignment's change: {e:#}");
        }
    }
}
