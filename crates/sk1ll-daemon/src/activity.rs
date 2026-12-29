//! This Machine's activity log: what happened here, by whom and to what. It
//! is this Machine's alone: no linked Machine and no commit gets it
//! ([ADR 0013]).
//!
//! It is one private file next to the state file, a JSON object per line,
//! which an engine that holds the machine lock appends to. Nothing depends
//! on it: a line that can't be read is passed over, and a write that fails is
//! only warned about. It isn't synced to disk either, so a power cut can
//! cost the last entries.
//!
//! [ADR 0013]: ../../../docs/adr/0013-activity-is-a-machine-local-log.md

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use sk1ll_core::ItemId;

use crate::local_api::{ActivityAction, ActivityEntry, ActivityFailure, ActivityItem, ItemRef, MachineName};

/// An [`ActivityEntry`](crate::local_api::ActivityEntry) to record.
#[derive(Debug, Clone)]
pub(crate) struct NewActivity {
    pub(crate) action: ActivityAction,
    pub(crate) machine: Option<MachineName>,
    pub(crate) items: Vec<ActivityItem>,
    pub(crate) harnesses: Vec<String>,
    pub(crate) commit: Option<String>,
    pub(crate) revision: Option<u64>,
    pub(crate) count: Option<u64>,
    pub(crate) failure: Option<ActivityFailure>,
}

impl NewActivity {
    pub(crate) fn new(action: ActivityAction) -> Self {
        Self {
            action,
            machine: None,
            items: Vec::new(),
            harnesses: Vec::new(),
            commit: None,
            revision: None,
            count: None,
            failure: None,
        }
    }

    pub(crate) fn machine(mut self, machine: Option<MachineName>) -> Self {
        self.machine = machine;
        self
    }

    pub(crate) fn item(mut self, item: ItemRef, id: Option<ItemId>) -> Self {
        self.items.push(ActivityItem { item, id });
        self
    }

    pub(crate) fn harness(mut self, harness: impl Into<String>) -> Self {
        self.harnesses.push(harness.into());
        self
    }

    pub(crate) fn commit(mut self, commit: impl Into<String>) -> Self {
        self.commit = Some(commit.into());
        self
    }

    pub(crate) fn revision(mut self, revision: u64) -> Self {
        self.revision = Some(revision);
        self
    }

    pub(crate) fn count(mut self, count: usize) -> Self {
        self.count = Some(count as u64);
        self
    }

    pub(crate) fn failure(mut self, failure: ActivityFailure) -> Self {
        self.failure = Some(failure);
        self
    }
}

/// How many entries are kept.
const MAX_ENTRIES: usize = 5000;

/// How many more there may be before the oldest are dropped, so that the file
/// isn't written anew for every entry.
const SLACK: usize = 500;

const DAY: i64 = 24 * 60 * 60;

/// How long an entry is kept.
const MAX_AGE: i64 = 365 * DAY;

/// How many items one entry names. A first pull can bring thousands.
const MAX_ITEMS: usize = 500;

/// What stands for a repo path that is no Skill or Rule. The path itself can
/// say more than a name does, and one of a Harness is absolute.
const FILE: &str = "file";

/// An entry as stored.
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(flatten)]
    entry: ActivityEntry,
    /// The recovery entries it is about, so that each is recorded once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recovery: Vec<String>,
}

/// What every version's line has.
#[derive(Deserialize)]
struct Head {
    id: u64,
    at: i64,
}

struct Line<'a> {
    text: &'a str,
    head: Head,
    /// `None` for an entry of a newer version. It stays in the file.
    stored: Option<Stored>,
}

/// The lines of a log. One that stopped half-way, or is damaged, is no line.
fn lines(text: &str) -> impl Iterator<Item = Line<'_>> {
    text.lines().filter_map(|text| {
        let head = serde_json::from_str(text).ok()?;
        Some(Line { text, head, stored: serde_json::from_str(text).ok() })
    })
}

/// What the file holds, as far as appending to it needs to know.
struct Tail {
    next: u64,
    lines: usize,
    oldest: Option<i64>,
    /// The last line has no end: a write stopped half-way.
    torn: bool,
    /// How the last recorded backup went: `Some(None)` is a success.
    backup: Option<Option<ActivityFailure>>,
    recovery: BTreeSet<String>,
}

impl Tail {
    fn of(text: &str) -> Self {
        let mut tail = Self {
            next: 1,
            lines: 0,
            oldest: None,
            torn: !text.is_empty() && !text.ends_with('\n'),
            backup: None,
            recovery: BTreeSet::new(),
        };
        for line in lines(text) {
            tail.add(&line.head, line.stored.as_ref());
        }
        tail
    }

    fn add(&mut self, head: &Head, stored: Option<&Stored>) {
        self.next = self.next.max(head.id.saturating_add(1));
        self.lines += 1;
        self.oldest = Some(self.oldest.map_or(head.at, |oldest| oldest.min(head.at)));
        let Some(stored) = stored else { return };
        match stored.entry.action {
            ActivityAction::BackupSucceeded => self.backup = Some(None),
            ActivityAction::BackupFailed => {
                self.backup = Some(Some(stored.entry.failure.unwrap_or(ActivityFailure::Other)));
            }
            _ => {}
        }
        self.recovery.extend(stored.recovery.iter().cloned());
    }
}

/// The log file. Its mutex is taken after every other one, and only for
/// reading and writing the file.
pub(crate) struct ActivityLog {
    path: PathBuf,
    max_entries: usize,
    slack: usize,
    /// When this process began to record.
    since: i64,
    /// `None` until the file was read, and after a write that failed.
    tail: Mutex<Option<Tail>>,
}

impl ActivityLog {
    pub(crate) fn new(path: PathBuf, now: i64) -> Self {
        Self { path, max_entries: MAX_ENTRIES, slack: SLACK, since: now, tail: Mutex::default() }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Tail>> {
        self.tail.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every entry this version knows, oldest first.
    pub(crate) fn entries(&self) -> anyhow::Result<Vec<ActivityEntry>> {
        let _tail = self.lock();
        let text = read(&self.path)?;
        Ok(lines(&text).filter_map(|line| line.stored).map(|stored| stored.entry).collect())
    }

    /// How the last recorded backup went: `Some(None)` is a success, `None`
    /// that there is none.
    pub(crate) fn last_backup(&self) -> anyhow::Result<Option<Option<ActivityFailure>>> {
        self.with_tail(|tail| tail.backup)
    }

    /// Those of the recovery entries `(id, displaced_at)` that no entry is
    /// about yet. One from before the log began isn't news.
    pub(crate) fn unrecorded(&self, entries: &[(&str, i64)]) -> anyhow::Result<BTreeSet<String>> {
        self.with_tail(|tail| {
            let since = tail.oldest.map_or(self.since, |oldest| oldest.min(self.since));
            let new = entries.iter().filter(|(id, at)| *at >= since && !tail.recovery.contains(*id));
            new.map(|(id, _)| id.to_string()).collect()
        })
    }

    fn with_tail<T>(&self, f: impl FnOnce(&Tail) -> T) -> anyhow::Result<T> {
        let mut tail = self.lock();
        if tail.is_none() {
            *tail = Some(Tail::of(&read(&self.path)?));
        }
        Ok(f(tail.as_ref().expect("just read")))
    }

    /// Appends `activity`, about the recovery entries `recovery`. Only for an
    /// engine that holds the machine lock.
    pub(crate) fn append(&self, activity: NewActivity, recovery: Vec<String>, now: i64) -> anyhow::Result<()> {
        let mut guard = self.lock();
        // Taken out: if this fails, the file is read again for the next one.
        let mut tail = match guard.take() {
            Some(tail) => tail,
            None => Tail::of(&read(&self.path)?),
        };
        let stored = Stored { entry: entry(tail.next, now, activity), recovery };
        let mut line = serde_json::to_string(&stored)?;
        line.push('\n');
        if tail.torn {
            line.insert(0, '\n');
        }
        match std::fs::OpenOptions::new().append(true).open(&self.path) {
            Ok(mut file) => {
                file.write_all(line.as_bytes()).with_context(|| format!("writing {}", self.path.display()))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                crate::state::write_private(&self.path, line.as_bytes())?;
            }
            Err(e) => return Err(e).with_context(|| format!("opening {}", self.path.display())),
        }
        tail.torn = false;
        tail.add(&Head { id: stored.entry.id, at: now }, Some(&stored));
        let too_old = tail.oldest.is_some_and(|oldest| oldest < now - MAX_AGE - DAY);
        if tail.lines > self.max_entries + self.slack || too_old {
            tail = self.compact(now)?;
        }
        *guard = Some(tail);
        Ok(())
    }

    /// Drops what is over the limits. The newest entry always stays, so that
    /// the ids go on from it.
    fn compact(&self, now: i64) -> anyhow::Result<Tail> {
        let text = read(&self.path)?;
        let all: Vec<_> = lines(&text).collect();
        let first = all.len().saturating_sub(self.max_entries);
        let last = all.len().saturating_sub(1);
        let mut kept = String::new();
        for (n, line) in all.iter().enumerate() {
            if n == last || (n >= first && line.head.at >= now - MAX_AGE) {
                kept.push_str(line.text);
                kept.push('\n');
            }
        }
        crate::state::write_private(&self.path, kept.as_bytes())?;
        Ok(Tail::of(&kept))
    }
}

/// The text of the log at `path`; bytes that are no text only cost their line.
fn read(path: &Path) -> anyhow::Result<String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// `new` as it is stored, reduced to what an entry may hold: whoever records
/// something needn't think of it.
fn entry(id: u64, at: i64, new: NewActivity) -> ActivityEntry {
    let NewActivity { action, machine, items, mut harnesses, commit, revision, count, failure } = new;
    let mut seen = BTreeSet::new();
    let items = items
        .into_iter()
        .map(|ActivityItem { item, id }| match item {
            ItemRef::Other(_) => ActivityItem { item: ItemRef::Other(FILE.into()), id: None },
            item => ActivityItem { item, id },
        })
        .filter(|item| seen.insert((item.item.clone(), item.id.clone())))
        .take(MAX_ITEMS)
        .collect();
    let mut named = BTreeSet::new();
    harnesses.retain(|harness| named.insert(harness.clone()));
    let commit = commit.filter(|commit| sk1ll_core::git::exchange::is_commit_id(commit));
    ActivityEntry { id, at, action, machine, items, harnesses, commit, revision, count, failure }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(dir: &tempfile::TempDir) -> ActivityLog {
        ActivityLog::new(dir.path().join("state/activity.jsonl"), 1000)
    }

    fn add(log: &ActivityLog, now: i64) {
        log.append(NewActivity::new(ActivityAction::CommitCreated), Vec::new(), now).unwrap();
    }

    fn ids(log: &ActivityLog) -> Vec<u64> {
        log.entries().unwrap().iter().map(|entry| entry.id).collect()
    }

    fn text(log: &ActivityLog) -> String {
        std::fs::read_to_string(&log.path).unwrap()
    }

    #[test]
    fn a_new_log_is_private_and_its_ids_go_on_after_a_restart() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        assert!(ids(&log(&dir)).is_empty());
        for _ in 0..2 {
            add(&log(&dir), 1000);
        }
        let log = log(&dir);
        assert_eq!(ids(&log), [1, 2]);
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&log.path), mode(log.path.parent().unwrap())), (0o600, 0o700));
    }

    /// Whatever the file holds, the entries that can be read are, and a new
    /// one gets an id of its own.
    #[test]
    fn damaged_and_newer_lines_cost_only_themselves() {
        let good = r#"{"id":4,"at":1000,"action":"import_added","items":[{"item":"skill:pdf"}]}"#;
        let newer = r#"{"id":9,"at":1000,"action":"teleported","where":"mars"}"#;
        for (what, before, read, next) in [
            ("a torn last line", format!("{good}\n{}", &good[..30]), vec![4], 5),
            ("a last line without its end", good.to_string(), vec![4], 5),
            ("an action of a newer version", format!("{newer}\n{good}\n"), vec![4], 10),
            ("no JSON, no object, no id", format!("what?\n[1]\n{{}}\n\n{good}\n"), vec![4], 5),
            ("nothing that can be read", "\0\0\0".to_string(), vec![], 1),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let log = log(&dir);
            crate::state::write_private(&log.path, before.as_bytes()).unwrap();
            assert_eq!(ids(&log), read, "{what}");
            add(&log, 1000);
            assert_eq!(ids(&log), [read, vec![next]].concat(), "{what}");
            assert!(text(&log).starts_with(&before), "{what}");
        }
        let dir = tempfile::tempdir().unwrap();
        let log = log(&dir);
        crate::state::write_private(&log.path, &[&b"\xff\xfe\n"[..], good.as_bytes(), b"\n"].concat()).unwrap();
        assert_eq!(ids(&log), [4]);
    }

    /// A file that can't be read is left alone, and is used once it can be.
    #[test]
    fn an_unreadable_log_only_fails_the_entry() {
        let dir = tempfile::tempdir().unwrap();
        let log = log(&dir);
        std::fs::create_dir_all(&log.path).unwrap();
        assert!(log.append(NewActivity::new(ActivityAction::CommitCreated), Vec::new(), 1000).is_err());
        assert!(log.entries().is_err());
        std::fs::remove_dir(&log.path).unwrap();
        add(&log, 1000);
        assert_eq!(ids(&log), [1]);
    }

    #[test]
    fn the_oldest_entries_go_by_count_and_by_age() {
        let dir = tempfile::tempdir().unwrap();
        let log = ActivityLog { max_entries: 3, slack: 2, ..log(&dir) };
        let newer = r#"{"id":1,"at":1000,"action":"teleported"}"#;
        crate::state::write_private(&log.path, format!("{newer}\ntorn\n").as_bytes()).unwrap();
        for _ in 0..4 {
            add(&log, 1000);
        }
        assert_eq!(ids(&log), [2, 3, 4, 5]);
        assert!(text(&log).starts_with(newer));
        add(&log, 1000);
        assert_eq!(ids(&log), [4, 5, 6]);
        add(&log, 1000 + MAX_AGE + 2 * DAY);
        assert_eq!(ids(&log), [7]);
        // Even an only entry that is too old by now keeps its id from being used again.
        let later = 1000 + 3 * MAX_AGE;
        assert_eq!(log.compact(later).unwrap().next, 8);
        add(&ActivityLog::new(log.path.clone(), later), later);
        assert_eq!(ids(&log), [8]);
    }

    #[test]
    fn an_entry_holds_names_and_no_paths() {
        let secret = "/home/me/s3cret/AGENTS.md";
        let new = NewActivity::new(ActivityAction::RecoveryKept)
            .item(ItemRef::Other(secret.into()), None)
            .item(ItemRef::Other("notes/s3cret.txt".into()), None)
            .item(ItemRef::Skill("pdf".into()), None)
            .item(ItemRef::Skill("pdf".into()), None)
            .harness("claude")
            .harness("claude")
            .commit("https://me:s3cret@example.com");
        let entry = entry(1, 1000, new);
        let items: Vec<_> = entry.items.iter().map(|item| item.item.to_string()).collect();
        assert_eq!(items, ["other:file", "skill:pdf"]);
        assert_eq!((entry.harnesses, entry.commit), (vec!["claude".to_string()], None));
        let many = (0..MAX_ITEMS + 9).fold(NewActivity::new(ActivityAction::CommitsReceived), |new, n| {
            new.item(ItemRef::Skill(format!("s{n}")), None)
        });
        assert_eq!(super::entry(1, 1000, many).items.len(), MAX_ITEMS);
    }

    #[test]
    fn recovery_entries_are_news_once() {
        let dir = tempfile::tempdir().unwrap();
        let log = log(&dir);
        let (old, a, b) = (("old", 999), ("a", 1000), ("b", 1001));
        assert_eq!(log.unrecorded(&[old, a]).unwrap(), BTreeSet::from(["a".into()]));
        log.append(NewActivity::new(ActivityAction::RecoveryKept), vec!["a".into()], 1000).unwrap();
        // Set aside while no engine ran, or before one that was stopped recorded it.
        let restarted = ActivityLog::new(log.path.clone(), 5000);
        assert_eq!(restarted.unrecorded(&[old, a, b]).unwrap(), BTreeSet::from(["b".into()]));
        assert!(!text(&log).is_empty());
    }
}
