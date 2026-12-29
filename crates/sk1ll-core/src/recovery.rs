//! Recovery: where sync and pull put content they replace or remove,
//! instead of deleting or overwriting it, and what the user does with it.
//!
//! Every entry sync replaces or removes in a harness (a copied skill or
//! skill link, a rule file, a block instructions file) is first moved,
//! or for files hard-linked, into an entry of its own, next to the
//! fingerprint sync expected it to have. The entry is always on the
//! destination's own filesystem, in the directory that holds it:
//! `<holder>/.sk1ll-tmp/displaced/<timestamp>-<harness>-<name>/`, where
//! the holder is the skills dir for a skill, and the directory of the
//! file for a rule or a block instructions file (of its target, if it is
//! a symlink). So setting content aside is one rename or link, never a
//! copy, and the entry *is* the displaced original: a writer that holds it
//! open writes into the entry, however late.
//!
//! No harness reads it: the `.sk1ll-tmp` directory is hidden (Codex skips
//! those) and has no `SKILL.md` of its own, and skills sit two levels
//! below it, where harnesses only look one level down a skills dir. A
//! rules directory's harness may load every `.md` file below it, so no
//! entry holds one there: a rule entry's file is `content` (no
//! extension), next to `entry.json`. A `.gitignore` keeps the area out of
//! any git repo the holder is in (dotfiles).
//!
//! Pull keeps what it replaces in the skills repo's working tree the same
//! way, as [`Kind::Draft`] entries ([`Source::Pull`]) whose holder is the
//! repo's git directory. One that holds just the committed version of a
//! path the pull replaced or removed is pruned as a routine copy is, once
//! the pull is finished. Every other one (someone's version, which a
//! Restore or a keep set aside, or a save during the swap) stays until
//! adopted or discarded.
//!
//! The state directory ([`root`]) holds an index of where each entry is,
//! so [`entries`] finds them all; [`crate::sync::recover`] lists again any
//! entry of a harness the index lost. Entries older versions kept in the
//! state directory itself are still listed, adopted, discarded and pruned.
//!
//! A rename or a final check can't stop a writer that edits the old
//! content right after the check, or one that holds it open, so nothing
//! set aside is deleted on the spot:
//!
//! - Once the swap is done the entry is checked again. If it still
//!   matches, it is only kept for [`GRACE`] (so writers with open files
//!   are done with it) and then pruned (see [`prune`]).
//! - If it differs, someone wrote to it during the swap. The swap stands,
//!   the operation reports [`Error::Displaced`], and the entry stays
//!   (never pruned) as [`State::Changed`], until it is adopted ([`adopt`])
//!   or discarded ([`discard`]). A later write that makes an entry differ
//!   keeps it the same way, since pruning checks again.
//! - If a swap is called off but the content can't go back (something
//!   new is at the destination), it stays in its entry, marked changed.
//!
//! The grace period runs from when the displacement was completed, and
//! no entry goes before it is over, whatever all entries take. Pruning
//! never deletes recursively: see [`crate::hash::remove_payload`].

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::sync::AdoptTarget;
use crate::{Error, IoExt, ItemId, ItemRef, Repo, Result};

mod adopt;
mod aside;
mod export;
mod groups;
mod operation;
mod provenance;
mod select;
mod store;
mod usage;

use adopt::Resolver;
pub(crate) use aside::{Aside, Keep, SetAside, forget_emptied, rescue};
pub use export::{Exported, ExportedEntry, MANIFEST, export, harness_dirs};
pub use groups::{Filter, Group, Groups, groups};
pub(crate) use operation::{Mark, lenient as lenient_mark};
pub use operation::{Operation, Reason};
pub(crate) use provenance::{Provenance, RepoIdentity};
pub use select::{
    Destination, DiscardPlan, DiscardStep, Discarded, Listed, RestorePlan, RestoreStep, Restored, discard_plan,
    discard_reviewed, restore, restore_plan,
};
pub(crate) use store::{Record, find, get, make_dirs as make_private_dirs, records, reindex, settle};
pub use store::{area, root, stamp};
pub use usage::Usage;

/// How long an unchanged entry is kept before [`prune`] removes it.
pub const GRACE: Duration = Duration::from_secs(10 * 60);

/// The harness [`Kind::Draft`] entries are recorded under.
pub(crate) const PULL: &str = "pull";

/// What kind of content an entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A copied skill directory or a skill link.
    Skill,
    /// One file of a rules directory.
    Rule,
    /// A whole block instructions file (the target's content, if it is linked).
    Instructions,
    /// A file or symlink in the skills repo's working tree that pull
    /// replaced or removed (see [`crate::Repo::pull`]), or that a Restore
    /// kept. Its entry is in the repo's git directory.
    Draft,
}

/// What set the content aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// A sync or an Adopt, from a harness (or, for Adopt, from the repo
    /// item it replaced): the entry's `harness` names where.
    Harness,
    /// A pull, a Restore, or Recover Adopt of such an entry, from the skills
    /// repo's working tree.
    Pull,
}

/// What an entry's content is to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Just what was set aside, a copy of something that is elsewhere too:
    /// a routine copy is pruned on its own after [`GRACE`].
    Unchanged,
    /// It holds a change no other copy may have (a save during the swap, a
    /// Draft edit Adopt replaced, the version a pull is Blocked on that a
    /// Restore kept): never pruned, and it needs the user, who adopts or
    /// discards it.
    Changed,
    /// The edit the user chose to overwrite (a forced sync, a Restore), just
    /// as it was: kept until adopted or discarded, but it needs no one, so it
    /// is no Conflict. A write to it since makes it [`State::Changed`].
    Overwritten,
}

impl State {
    /// Whether the entry needs the user's decision: a Conflict of the Machine.
    pub fn needs_user(self) -> bool {
        self == Self::Changed
    }
}

/// One recovery entry, classified for the skills repo it is listed for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The entry's directory name; sorts by time.
    pub id: String,
    /// The harness it was set aside from (`pull` for [`Source::Pull`],
    /// `repo` for the repo item an Adopt replaced).
    pub harness: String,
    pub source: Source,
    pub kind: Kind,
    /// The item it is about.
    pub item: ItemRef,
    /// Identity of the item when it was placed.
    pub item_id: Option<ItemId>,
    /// Where the content was set aside from.
    #[serde(with = "provenance::stored_path")]
    pub dest: PathBuf,
    /// The content itself (a file, directory or symlink).
    #[serde(with = "provenance::stored_path")]
    pub path: PathBuf,
    /// Unix seconds.
    pub displaced_at: u64,
    /// The [`Operation`] that set it aside; none for an entry of a version
    /// that didn't record it.
    pub operation: Option<String>,
    pub reason: Reason,
    pub state: State,
    /// It differs from what was expected to be set aside, or is kept as
    /// such: never pruned. See [`State`] for what that means to the user.
    pub changed: bool,
    /// It is the edit the user chose to overwrite, unchanged since.
    pub overwritten: bool,
    /// Where [`adopt`] puts the content, if it can tell (`None` for a skill
    /// link, which holds no content of its own, content of another repo,
    /// and content whose item it can't find). Adopt still checks that the
    /// item's Item ID leads to it through every commit since its placement.
    #[serde(with = "provenance::stored_path::optional")]
    pub target: Option<PathBuf>,
}

impl Entry {
    /// The group it is in ([`groups`]): its operation, else itself alone.
    pub fn group(&self) -> &str {
        self.operation.as_deref().unwrap_or(&self.id)
    }

    /// Whether [`adopt`] can tell where the content goes.
    pub fn adoptable(&self) -> bool {
        self.target.is_some()
    }

    fn classify(record: Record, repo_root: &Path, resolver: Option<&Resolver>) -> Self {
        let item = item_of(&record, repo_root);
        let target = resolver.and_then(|resolver| resolver.adoptable(&record)).map(|target| target.path);
        let state = record.state();
        let Record {
            id,
            harness,
            kind,
            item_id,
            dest,
            path,
            displaced_at,
            changed,
            overwritten,
            operation,
            reason,
            ..
        } = record;
        let source = if kind == Kind::Draft { Source::Pull } else { Source::Harness };
        Self {
            id,
            harness,
            source,
            kind,
            item,
            item_id,
            dest,
            path,
            displaced_at,
            operation,
            reason,
            state,
            changed,
            overwritten,
            target,
        }
    }
}

/// The item a recovery entry is about. `repo_root`: the skills repo, which
/// a pull's entries are from.
fn item_of(record: &Record, repo_root: &Path) -> ItemRef {
    let name = record.dest.file_name().unwrap_or_default().to_string_lossy();
    match record.kind {
        Kind::Skill => ItemRef::Skill(name.into_owned()),
        Kind::Rule => ItemRef::Rule(name.strip_suffix(".md").unwrap_or(&name).to_string()),
        Kind::Instructions => ItemRef::Other(record.dest.display().to_string()),
        Kind::Draft => {
            let root = repo_root.canonicalize().unwrap_or_else(|_| repo_root.to_path_buf());
            match record.dest.strip_prefix(&root) {
                Ok(path) => ItemRef::for_path(path),
                Err(_) => ItemRef::Other(record.dest.display().to_string()),
            }
        }
    }
}

/// Every entry, oldest first, classified for the skills repo at
/// `repo_root`: only an entry of that repo can be adopted, and only while
/// the repo can be opened.
pub fn entries(repo_root: &Path) -> Result<Vec<Entry>> {
    let records = records()?;
    let repo = Repo::open_git_only(repo_root).ok();
    let resolver = repo.as_ref().map(Resolver::new);
    Ok(records.into_iter().map(|record| Entry::classify(record, repo_root, resolver.as_ref())).collect())
}

/// The entry `id`, classified as [`entries`] does.
pub fn entry(repo_root: &Path, id: &str) -> Result<Entry> {
    let record = get(id)?;
    let repo = Repo::open_git_only(repo_root).ok();
    let resolver = repo.as_ref().map(Resolver::new);
    Ok(Entry::classify(record, repo_root, resolver.as_ref()))
}

/// What an entry's content compares with (see [`diff`]).
pub enum Diff {
    /// Its content against what is at `target` now (a pull's entry: its
    /// path in the working tree, which Adopt puts it back at), or against
    /// nothing: where Adopt can't tell where it goes, or nothing is there.
    Text { item: ItemRef, target: Option<PathBuf>, diff: String },
    /// Against the repo item Adopt puts it into, which the caller renders
    /// as it renders the Draft side of a Harness conflict.
    Item { entry: Box<Entry>, target: Box<AdoptTarget> },
}

/// The diff of the entry `id` against where Adopt would put it.
pub fn diff(repo: &Repo, id: &str) -> Result<Diff> {
    let record = get(id)?;
    let resolver = Resolver::new(repo);
    // Where Adopt can't place it: what it holds, against nothing.
    let target = match resolver.adoptable(&record) {
        Some(_) => resolver.resolve(&record, true).ok(),
        None => None,
    };
    let entry = Entry::classify(record, repo.root(), Some(&resolver));
    match target {
        None => text_diff(entry, None),
        Some(target) if entry.kind == Kind::Draft => text_diff(entry, Some(target.path)),
        Some(target) => Ok(Diff::Item { entry: Box::new(entry), target: Box::new(target) }),
    }
}

fn text_diff(entry: Entry, target: Option<PathBuf>) -> Result<Diff> {
    let temp = tempfile::tempdir().at(std::env::temp_dir())?;
    let dir = entry.path.symlink_metadata().is_ok_and(|meta| meta.is_dir());
    let left = match dir {
        // A skill directory, without what a copy leaves out (`.git`).
        true => {
            let copy = temp.path().join("Harness");
            crate::sync::copy_skill_for_diff(&entry.path, &copy, crate::Origin::Personal)?;
            copy
        }
        false => entry.path.clone(),
    };
    let right = match &target {
        Some(target) if target.symlink_metadata().is_ok() => target.clone(),
        _ => {
            let empty = temp.path().join("Draft");
            match dir {
                true => std::fs::create_dir(&empty),
                false => std::fs::write(&empty, ""),
            }
            .at(&empty)?;
            empty
        }
    };
    let output = crate::git::plumbing::diff_no_index(&left, &right).at(&left)?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(Error::Invalid(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    Ok(Diff::Text { item: entry.item, target, diff: String::from_utf8_lossy(&output.stdout).into_owned() })
}

/// Takes an entry's content back, then deletes the entry:
///
/// - A copied skill becomes the repo's version of that skill, and a rule
///   file its rule (as [`crate::sync::adopt`] does for a conflict): a draft
///   change, which the next sync brings to the harness.
/// - A block instructions file goes back into the harness (one block
///   mixes several rules, so it can't go into the repo), with the
///   current managed block in place of its own unless its own was edited
///   by hand; the next plan then shows that as a conflict. The file it
///   replaces is set aside in turn. Refused while the current managed
///   block is edited by hand: that conflict has to be resolved first, or
///   the block would lose the marker that makes it one.
/// - A file pull set aside from the repo's working tree goes back to its
///   path as a Draft change, only over a path without Draft changes.
///
/// Refused for an entry of another repo, and when the Item ID it was
/// placed with no longer leads to the item it came from. The entry goes
/// only if it holds nothing but what was taken back: a skill's `.git`
/// (which copies leave out), extended attributes (which no copy takes), or
/// a write since, keeps it, as changed. Returns where the content went.
pub fn adopt(repo: &Repo, id: &str, lock: &crate::EngineLock) -> Result<PathBuf> {
    let _operation = Operation::begin(Reason::Adopt);
    adopt::adopt(repo, id, lock)
}

/// Deletes an entry of `repo` and its content for good, whatever it
/// holds: the one recursive deletion, on the user's explicit request.
/// Refused for an entry of another repo, and for a pull's entry while
/// that pull is pending.
pub fn discard(repo: &Repo, id: &str) -> Result<()> {
    adopt::discard(&Resolver::new(repo), id)
}

/// [`discard`]s each of `ids`, carrying on past one it refuses: returns
/// those, with why. One that is gone already (pruned since it was listed)
/// is done.
pub fn discard_each(repo: &Repo, ids: &[String]) -> Vec<(String, Error)> {
    let resolver = Resolver::new(repo);
    let discard = |id: &String| match find(id) {
        Ok(None) => None,
        Ok(Some(_)) => adopt::discard(&resolver, id).err(),
        Err(e) => Some(e),
    };
    ids.iter().filter_map(|id| discard(id).map(|e| (id.clone(), e))).collect()
}

/// Removes the entries that still match what was expected and were set
/// aside at least [`GRACE`] before `now`, and the remains of entries that
/// were never completed. Changed entries are never pruned, nor is any
/// entry before its grace period is over, however much they all take:
/// a writer with a file still open may be writing to it. Returns the
/// ids removed.
///
/// Pruning is housekeeping: whoever runs it (each new displacement, a
/// pull, the daemon's background reconcile) carries on when it fails, and
/// at most reports it; the next prune tries again.
pub fn prune(now: SystemTime) -> Result<Vec<String>> {
    use store::{CONTENT, INDEX, META};
    let root = root()?;
    let now = store::secs(now);
    let old = |since: u64| now.saturating_sub(since) >= GRACE.as_secs();
    let modified = |path: &Path| std::fs::symlink_metadata(path).and_then(|m| m.modified()).ok().map(store::secs);
    let mut pruned = Vec::new();
    for id in store::ids(&root)? {
        let pointer = root.join(INDEX).join(&id);
        let dir = store::locate(&root, &id);
        let loaded = dir.as_deref().map(store::load).transpose()?.flatten();
        match (dir, loaded) {
            (Some(dir), Some((meta, path))) => {
                // Age first: what can't go yet is not read.
                if store::protected(&id, &meta, &dir) || !old(meta.displaced_at) || store::differs(&meta, &path)? {
                    continue;
                }
                crate::failpoint!(BeforePrune, &path);
                let Some((meta, path)) = store::load(&dir)? else { continue };
                if store::protected(&id, &meta, &dir)
                    || store::differs(&meta, &path)?
                    || !store::retire(&root, &id, &dir, &meta)?
                {
                    continue;
                }
                pruned.push(id);
            }
            // Begun but never filled (killed meanwhile), or not ours.
            (dir, None) => {
                // A record an older or newer engine wrote may not load.
                // Never prune it as an abandoned stage if it has content.
                if dir.as_ref().is_some_and(|dir| dir.join(CONTENT).symlink_metadata().is_ok()) {
                    continue;
                }
                // A writer may have reserved the recovery directory
                // and be about to move the incumbent into it.
                if dir.as_ref().is_some_and(|dir| dir.join(META).exists()) {
                    continue;
                }
                let since = dir.as_deref().and_then(modified).or_else(|| modified(&pointer));
                if since.is_some_and(old) {
                    let released = match dir {
                        Some(dir) => store::release(&root, &id, &dir)?,
                        None => store::remove_if_there(&pointer).map(|()| true)?,
                    };
                    if released {
                        pruned.push(id);
                    }
                }
            }
            (None, Some(_)) => unreachable!(),
        }
    }
    Ok(pruned)
}

/// Whether something set aside at `since` is past its grace period at
/// `now`: the one rule for how long a copy of what sk1ll replaced is kept
/// (recovery entries, and the ownership index's own earlier versions).
pub(crate) fn past_grace(since: SystemTime, now: SystemTime) -> bool {
    now.duration_since(since).is_ok_and(|age| age >= GRACE)
}

/// What sync compares content by: a skill as sync observes it, a file by
/// the hash of its text, a pull's file or symlink by
/// [`leaf_fingerprint`].
pub(crate) fn fingerprint(kind: Kind, path: &Path) -> Result<Option<String>> {
    use std::fs;
    match kind {
        Kind::Skill => crate::sync::skill_state(path),
        Kind::Rule => crate::sync::rule_state(path),
        Kind::Instructions => Ok(crate::config_file::read_regular(path, false)?
            .map(|bytes| crate::hash::hash_str(&String::from_utf8_lossy(&bytes)))),
        Kind::Draft => match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).at(path),
            Ok(m) if m.file_type().is_symlink() => {
                Ok(Some(leaf_fingerprint(None, &crate::git::path_bytes(&fs::read_link(path).at(path)?))))
            }
            Ok(m) if m.is_file() => {
                #[cfg(unix)]
                let mode = std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o7777;
                #[cfg(not(unix))]
                let mode = 0;
                Ok(crate::config_file::read_regular(path, false)?.map(|bytes| leaf_fingerprint(Some(mode), &bytes)))
            }
            Ok(_) => Ok(Some("not a file".into())),
        },
    }
}

/// What a [`Kind::Draft`] entry is compared by: whether it is a symlink,
/// and its exact bytes (a symlink's target).
pub(crate) fn leaf_fingerprint(mode: Option<u32>, bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let kind = mode.map_or_else(|| "link".into(), |mode| format!("file:{mode:o}"));
    format!("{kind}:{}", crate::hash::hex(&Sha256::digest(bytes)))
}

/// Whether `a` and `b` are the same file (device and inode).
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        false
    }
}
