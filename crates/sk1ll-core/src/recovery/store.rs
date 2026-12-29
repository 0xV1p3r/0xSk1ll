//! The recovery area on disk: each entry's directory (its `entry.json`
//! and `content`), the index in the state directory that says where each
//! entry is, and the bookkeeping every operation shares: finding an entry,
//! keeping one, releasing what is left of one once its content is gone.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::operation::{self, Mark};
use super::provenance::{Provenance, stored_path};
use super::{Kind, Reason, State, fingerprint};
use crate::hash::{Stamp, hash_payload};
use crate::sync::{TMP_DIR, read_dir_names};
use crate::{Error, IoExt, ItemId, Result};

pub(super) const META: &str = "entry.json";
pub(super) const CONTENT: &str = "content";
pub(super) const VERSION: u32 = 3;
/// The recovery area's directory within [`TMP_DIR`].
pub(super) const AREA: &str = "displaced";
/// Where in [`root`] the index is: one file per entry, holding its directory.
pub(super) const INDEX: &str = ".index";

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Meta {
    pub(super) version: u32,
    pub(super) harness: String,
    pub(super) kind: Kind,
    #[serde(with = "stored_path")]
    pub(super) dest: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) item_id: Option<ItemId>,
    pub(super) provenance: Option<Provenance>,
    /// The fingerprint sync expected the content to have; empty if it
    /// expected none (so any content is someone else's).
    pub(super) expected: String,
    /// Unix seconds.
    pub(super) displaced_at: u64,
    /// Sync couldn't put the content back where it came from: it is
    /// kept, as changed, whatever its fingerprint.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) kept: bool,
    #[serde(default)]
    pub(super) active: bool,
    #[serde(default)]
    pub(super) payload: Option<String>,
    /// A [`Kind::Draft`] entry for a path a pull replaced or removed
    /// while it held exactly what checking out the old commit writes. Once the
    /// displacement completed intact, `payload` is what it held, and it
    /// is pruned as a routine copy is, once the pull is finished.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) committed: bool,
    /// The process an Adopt of this entry runs in: never pruned while
    /// it runs. A mark a crashed Adopt left counts for nothing once that
    /// process is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) held_by: Option<u32>,
    /// A hand edit the user chose to overwrite (see [`super::State::Overwritten`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) overwritten: bool,
    /// The [`super::Operation`] that set it aside. Older versions neither
    /// write nor read it.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "operation::lenient")]
    pub(super) operation: Option<Mark>,
}

impl Meta {
    /// Why the content was set aside: as recorded, else what the entry of an
    /// older version states for certain.
    fn reason(&self) -> Reason {
        if let Some(mark) = &self.operation {
            return mark.reason;
        }
        let in_repo = || self.provenance.as_ref().is_some_and(|from| self.dest.starts_with(&from.repo.root));
        match self.kind {
            Kind::Draft if self.committed => Reason::Pull,
            Kind::Draft if self.overwritten => Reason::Restore,
            Kind::Draft => Reason::Unknown,
            _ if self.harness == crate::sync::REPO_HOLDER && in_repo() => Reason::Adopt,
            _ if self.overwritten => Reason::ForcedSync,
            _ => Reason::Unknown,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct IndexPath(#[serde(with = "stored_path")] PathBuf);

/// One entry as it is stored, before it is classified for a repo (see
/// [`super::Entry`]).
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub(crate) id: String,
    pub(crate) harness: String,
    pub(crate) kind: Kind,
    pub(crate) item_id: Option<ItemId>,
    pub(super) provenance: Option<Provenance>,
    pub(crate) dest: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) displaced_at: u64,
    pub(crate) changed: bool,
    pub(crate) overwritten: bool,
    /// The operation it belongs to, if it recorded one.
    pub(super) operation: Option<String>,
    pub(super) reason: Reason,
}

impl Record {
    pub(super) fn state(&self) -> State {
        match (self.overwritten, self.changed) {
            (true, _) => State::Overwritten,
            (false, true) => State::Changed,
            (false, false) => State::Unchanged,
        }
    }
}

/// `displaced` in sk1ll's state directory ([`crate::paths::state_dir`],
/// `$XDG_STATE_HOME/sk1ll` by default): the index of all entries, sync's
/// placement records, and entries older versions kept here.
pub fn root() -> Result<PathBuf> {
    Ok(crate::paths::state_dir()?.join("displaced"))
}

/// Where the entries of content set aside from the directory `holder` are.
pub fn area(holder: &Path) -> PathBuf {
    holder.join(TMP_DIR).join(AREA)
}

/// A cheap fingerprint of what the listing reads, from `lstat` and the small
/// index files: the state directory (the index, placement records, older
/// entries kept there) and the whole payload of every entry the index
/// places elsewhere (beside a skills directory, an instructions file or a
/// repo's git directory).
pub fn stamp() -> Result<Stamp> {
    let root = root()?;
    let mut parts = vec![(String::new(), Stamp::of(&root, None, false)?)];
    for id in ids(&root)? {
        if let Some(dir) = indexed(&root, &id) {
            parts.push((id, Stamp::of(&dir, None, false)?));
        }
    }
    Ok(Stamp::combine("recovery", parts))
}

/// Every entry, oldest first.
pub(crate) fn records() -> Result<Vec<Record>> {
    let root = root()?;
    let mut entries = Vec::new();
    for id in ids(&root)? {
        if let Some(dir) = locate(&root, &id)
            && let Some((meta, path)) = load(&dir)?
        {
            entries.push(record(id, meta, path)?);
        }
    }
    Ok(entries)
}

/// How many entries hold content but can't be read, so that [`records`]
/// leaves them out.
pub(super) fn unreadable() -> Result<usize> {
    let root = root()?;
    let lost = |id: &String| {
        let Some(dir) = locate(&root, id) else { return false };
        let there =
            |name| !matches!(fs::symlink_metadata(dir.join(name)), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        there(CONTENT) && read_meta(&dir).is_none()
    };
    Ok(ids(&root)?.iter().filter(|id| lost(id)).count())
}

pub(crate) fn get(id: &str) -> Result<Record> {
    find(id)?.ok_or_else(|| Error::Invalid(format!("no recovered copy `{id}`")))
}

/// [`get`], with `None` only for an entry confirmed gone (adopted or
/// discarded): no index record and no legacy directory, no directory
/// where the record points, or no content in it. Anything that can't
/// be read (the record, the directory, the content, the metadata) is
/// an error, so a caller never takes an unreadable entry for a gone one.
pub(crate) fn find(id: &str) -> Result<Option<Record>> {
    let root = root()?;
    let Some(dir) = locate_checked(&root, id)? else { return Ok(None) };
    let content = dir.join(CONTENT);
    match fs::symlink_metadata(&content) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).at(&content),
        Ok(_) => {}
    }
    let meta_path = dir.join(META);
    let text = fs::read_to_string(&meta_path).at(&meta_path)?;
    let meta: Meta =
        serde_json::from_str(&text).map_err(|e| Error::Parse { path: meta_path.clone(), message: e.to_string() })?;
    if meta.version != VERSION {
        return Err(Error::Invalid(format!("recovery entry `{id}` is of another version of sk1ll")));
    }
    record(id.to_string(), meta, content).map(Some)
}

/// [`locate`] for [`find`]: `None` only where the entry is confirmed
/// gone; a record or directory that can't be read is an error.
fn locate_checked(root: &Path, id: &str) -> Result<Option<PathBuf>> {
    if !valid_id(id) {
        return Ok(None);
    }
    let record = root.join(INDEX).join(id);
    let text = match fs::read_to_string(&record) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let legacy = root.join(id);
            return match fs::symlink_metadata(&legacy) {
                Ok(m) if m.is_dir() => Ok(Some(legacy)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Ok(_) => Err(Error::Invalid(format!("{} is not a recovery entry", legacy.display()))),
                Err(e) => Err(e).at(&legacy),
            };
        }
        Err(e) => return Err(e).at(&record),
    };
    let IndexPath(dir) =
        serde_json::from_str(&text).map_err(|e| Error::Parse { path: record.clone(), message: e.to_string() })?;
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).at(&dir),
        Ok(_) => {}
    }
    indexed(root, id).map(Some).ok_or_else(|| {
        Error::Invalid(format!("the recovery index record {} is not a recovery entry", record.display()))
    })
}

/// Lists in the index every entry in `holder`'s area it lacks (the state
/// directory was lost or moved, say).
pub(crate) fn reindex(holder: &Path) -> Result<()> {
    let tmp = holder.join(TMP_DIR);
    let area = area(holder);
    for dir in [&tmp, &area] {
        match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).at(dir),
            Ok(_) => return Err(Error::Invalid(format!("{} is not a plain recovery directory", dir.display()))),
        }
    }
    let names = read_dir_names(&area)?;
    if names.is_empty() {
        return Ok(());
    }
    let root = root()?;
    let area = std::path::absolute(&area).at(&area)?;
    for id in names {
        let dir = area.join(&id);
        if valid_id(&id) && locate(&root, &id).is_none() && load(&dir)?.is_some() {
            make_dirs(&root.join(INDEX))?;
            claim(&root, &id, &dir)?;
        }
    }
    Ok(())
}

/// Every id the index or the state directory itself has.
pub(super) fn ids(root: &Path) -> Result<BTreeSet<String>> {
    let mut ids: BTreeSet<_> = read_dir_names(root)?.into_iter().filter(|id| valid_id(id)).collect();
    ids.extend(read_dir_names(&root.join(INDEX))?.into_iter().filter(|id| valid_id(id)));
    Ok(ids)
}

/// An entry's directory: where the index says, else in the state directory itself.
pub(super) fn locate(root: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    if let Some(dir) = indexed(root, id) {
        return Some(dir);
    }
    let legacy = root.join(id);
    legacy.is_dir().then_some(legacy)
}

/// The directory the index records for `id`, if it is one an entry can
/// be in: nothing else is ever read from or deleted through the index.
fn indexed(root: &Path, id: &str) -> Option<PathBuf> {
    let text = fs::read_to_string(root.join(INDEX).join(id)).ok()?;
    let IndexPath(dir) = serde_json::from_str(&text).ok()?;
    let area = dir.parent()?;
    let ok = dir.is_absolute()
        && dir.file_name()? == id
        && area.file_name()? == AREA
        && area.parent()?.file_name()? == TMP_DIR;
    if ok
        && [Some(&*dir), Some(area), area.parent()]
            .into_iter()
            .flatten()
            .all(|ancestor| ancestor.symlink_metadata().is_ok_and(|m| m.is_dir()))
    {
        Some(dir)
    } else {
        None
    }
}

/// Records `dir` as `id`'s entry in the index, unless `id` is taken
/// (`false`).
pub(super) fn claim(root: &Path, id: &str, dir: &Path) -> Result<bool> {
    use std::io::Write;
    let path = root.join(INDEX).join(id);
    let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e).at(&path),
    };
    let body = serde_json::to_string(&IndexPath(dir.to_path_buf())).map_err(|e| Error::Invalid(e.to_string()))?;
    if let Err(e) = file.write_all(body.as_bytes()).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&path);
        return Err(e).at(&path);
    }
    crate::config_file::sync_dir(&path)?;
    Ok(true)
}

/// Prunes an unchanged entry: its content goes only file by file, each
/// while it still matches the fingerprint recorded for it (see
/// [`crate::hash::remove_payload`]). Whatever stays keeps the entry,
/// marked changed: `false`.
pub(super) fn retire(root: &Path, id: &str, dir: &Path, meta: &Meta) -> Result<bool> {
    let Some(payload) = &meta.payload else { return Ok(false) };
    if crate::hash::remove_payload(&dir.join(CONTENT), payload)? {
        return release(root, id, dir);
    }
    keep_entry(dir)?;
    Ok(false)
}

/// Deletes what is left of the entry `id` at `dir` once its content is
/// gone, and its index record, and the area once it is empty. Never
/// recursive: an entry still holding content, or anything else, stays
/// (`false`).
pub(super) fn release(root: &Path, id: &str, dir: &Path) -> Result<bool> {
    if dir.join(CONTENT).symlink_metadata().is_ok() {
        return Ok(false);
    }
    remove_if_there(&dir.join(META))?;
    match fs::remove_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) if matches!(e.kind(), std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::AlreadyExists) => {
            return Ok(false);
        }
        Err(e) => return Err(e).at(dir),
    }
    remove_if_there(&root.join(INDEX).join(id))?;
    // Never the state directory itself (older versions' entries).
    let named = |p: Option<&Path>, name: &str| p.and_then(Path::file_name) == Some(name.as_ref());
    let in_area = |a: &&Path| named(Some(a), AREA) && named(a.parent(), TMP_DIR);
    if let Some(area) = dir.parent().filter(in_area) {
        tidy(area);
    }
    Ok(true)
}

/// Marks the entry at `dir` in use by the process `pid` (`None`: by
/// none): never pruned while that process runs (see [`Meta::held_by`]).
pub(super) fn hold(dir: &Path, pid: Option<u32>) -> Result<()> {
    let mut meta =
        read_meta(dir).ok_or_else(|| Error::Invalid(format!("cannot read recovery entry at {}", dir.display())))?;
    meta.held_by = pid;
    save_meta(dir, &meta)
}

/// Whether the process `pid` runs; `true` where that can't be told.
fn running(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else { return true };
        // SAFETY: signal 0 only checks that the process exists.
        let sent = unsafe { libc::kill(pid, 0) } == 0;
        sent || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// Marks the entry at `dir` kept: changed, never pruned.
pub(super) fn keep_entry(dir: &Path) -> Result<()> {
    let path = dir.join(META);
    let text = fs::read_to_string(&path).at(&path)?;
    let parsed = serde_json::from_str::<Meta>(&text);
    let mut meta = parsed.map_err(|e| Error::Parse { path, message: e.to_string() })?;
    meta.kept = true;
    meta.active = false;
    save_meta(dir, &meta)
}

/// Removes an area left with no entries, and the scratch directory around it if that is empty too.
fn tidy(area: &Path) {
    if read_dir_names(area).is_ok_and(|names| names.iter().all(|n| n == ".gitignore")) {
        let _ = fs::remove_file(area.join(".gitignore"));
        if fs::remove_dir(area).is_ok()
            && let Some(tmp) = area.parent()
        {
            let _ = fs::remove_dir(tmp);
        }
    }
}

pub(super) fn remove_if_there(path: &Path) -> Result<()> {
    crate::sync::remove_if_there(path)
}

/// Creates `dir` and its missing parents, private to the user.
pub(crate) fn make_dirs(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir).at(dir)
}

pub(super) fn now() -> u64 {
    secs(SystemTime::now())
}

pub(super) fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains(['/', '\\'])
}

/// An entry's metadata, if it is one this version reads.
pub(super) fn read_meta(dir: &Path) -> Option<Meta> {
    let text = crate::instructions::read_optional(&dir.join(META)).ok().flatten()?;
    serde_json::from_str::<Meta>(&text).ok().filter(|meta| meta.version == VERSION)
}

/// An entry's metadata and content path; `None` unless both are there.
pub(super) fn load(dir: &Path) -> Result<Option<(Meta, PathBuf)>> {
    let path = dir.join(CONTENT);
    Ok(read_meta(dir).filter(|_| fs::symlink_metadata(&path).is_ok()).map(|meta| (meta, path)))
}

fn record(id: String, meta: Meta, path: PathBuf) -> Result<Record> {
    let changed = differs(&meta, &path)?;
    let overwritten = meta.overwritten
        && !meta.expected.is_empty()
        && fingerprint(meta.kind, &path).ok().flatten().as_deref() == Some(meta.expected.as_str());
    let reason = meta.reason();
    let Meta { harness, kind, item_id, provenance, dest, displaced_at, operation, .. } = meta;
    let operation = operation.map(|mark| mark.id);
    Ok(Record {
        id,
        harness,
        kind,
        item_id,
        provenance,
        dest,
        path,
        displaced_at,
        changed,
        overwritten,
        operation,
        reason,
    })
}

pub(super) fn differs(meta: &Meta, path: &Path) -> Result<bool> {
    if meta.kept
        || meta.expected.is_empty()
        || fingerprint(meta.kind, path).ok().flatten().as_deref() != Some(&meta.expected)
    {
        return Ok(true);
    }
    // Backups without a baseline are separately protected from pruning.
    Ok(meta.payload.as_ref().is_some_and(|expected| hash_payload(path).ok().as_ref() != Some(expected)))
}

/// Whether the entry `id` at `dir` must stay whatever its age and content.
pub(super) fn protected(id: &str, meta: &Meta, dir: &Path) -> bool {
    if meta.held_by.is_some_and(running) || meta.active || meta.payload.is_none() || meta.dest.parent().is_none() {
        return true;
    }
    // A Draft entry holds someone's version, except a committed one a
    // pull replaced: that one waits only for its pull to be finished,
    // whose resume reads it; an item restore's too. The holder is the
    // repo's git directory.
    if meta.kind == Kind::Draft {
        return !meta.committed
            || dir.ancestors().nth(3).is_none_or(|git_dir| {
                crate::draft::item::journal_exists(git_dir)
                    || crate::draft::pull_journal_exists(git_dir).unwrap_or(true)
            });
    }
    let holder = meta.dest.parent().unwrap();
    if meta.kind == Kind::Instructions {
        return false;
    }
    crate::sync::intent_holds_recovery(holder, id)
}

/// Completes the entry `id` of what was set aside from `dest`: no longer
/// in progress, its grace period running from now; `keep`: kept, changed,
/// whatever it holds. Run by the displacement itself, or by the ownership
/// index once the intent that owns the entry settles.
pub(crate) fn settle(id: &str, dest: &Path, keep: bool) -> Result<()> {
    let root = root()?;
    let Some(dir) = locate(&root, id) else { return Ok(()) };
    let Some((mut meta, path)) = load(&dir)? else { return Ok(()) };
    if meta.dest != dest {
        return Err(crate::sync::changed_since_plan(dest));
    }
    // The grace period runs from here, when the displacement completed,
    // not from when the entry was reserved (a pull may wait in between).
    if meta.active {
        meta.displaced_at = now();
    }
    meta.active = false;
    meta.kept |= keep;
    save_meta(&dir, &meta)?;
    sync_recovery(&path, dest)
}

pub(super) fn save_meta(dir: &Path, meta: &Meta) -> Result<()> {
    let body = serde_json::to_vec_pretty(meta).map_err(|e| Error::Invalid(e.to_string()))?;
    crate::config_file::replace_private(&dir.join(META), &body)
}

pub(super) fn sync_recovery(path: &Path, dest: &Path) -> Result<()> {
    for at in path.ancestors().take(3) {
        crate::config_file::sync_dir(at)?;
    }
    // The directory the content left can be gone since (pull prunes the
    // directories it empties): then there is nothing to make durable there.
    match crate::config_file::sync_dir(dest) {
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
