//! An item's history in Git, by Item ID, and restoring a revision of it into
//! the Draft (ADR 0017).
//!
//! History is read, never written: what a commit says is all there is, and
//! sk1ll adds nothing to a commit so that this could say more. An item is
//! its Item ID ([`crate::item_id`]), so its history runs through renames,
//! merges and a fork (which keeps the Import's Item ID), and an item made
//! again under an old name is another item. Commits older than the item's ID
//! are followed by path, only while no other item can claim them
//! ([`MatchedBy::Path`]).
//!
//! [`modified`] says when each item last changed. [`index`] reads all of `HEAD`'s history at once with a fixed number of
//! git processes and is kept per `HEAD`; [`restore`] shows, then makes, the
//! Draft change that brings a revision back.

use std::collections::BTreeMap;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::content::ContentType;
use crate::item_id::ItemId;
use crate::skill::{ID_FILE, IMPORTED_DIR, PERSONAL_DIR};
use crate::{Error, IoExt, ItemRef, Repo, Result};

mod index;
mod modified;
mod restore;

pub use modified::{ChangedSource, ItemChanged, last_changes};
pub use restore::{
    Blocker, BlockerKind, RestorePreview, RestoreRevision, RestoredRevision, finish_restore, preview_restore,
    restore_revision,
};

use index::{Index, Key, Place};

/// How many revisions a page has unless asked otherwise, and at most.
pub const PAGE: usize = 50;
pub const MAX_PAGE: usize = 200;

/// The largest file a comparison shows.
const MAX_SHOWN: u64 = crate::content::MAX_FILE_BYTES;

/// What a commit did to an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionChange {
    Added,
    Modified,
    Renamed,
    Deleted,
}

/// How a commit is known to be the item's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    /// It has the item's Item ID.
    Id,
    /// It is older than the item's ID, and has the item at the same path.
    Path,
}

/// What names the Machine a commit was made on. A commit that says neither
/// has no known Machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineSource {
    /// The author is the identity sk1ll commits with on a Machine without a
    /// Git identity ([`crate::machine_author`]).
    Author,
    /// The message is the one sk1ll writes by default
    /// ([`crate::default_commit_message`]), for just the items it changed.
    Message,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitMachine {
    pub name: String,
    pub source: MachineSource,
}

/// One commit that changed an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub commit: String,
    /// When it was committed, in Unix seconds.
    pub at: i64,
    pub subject: String,
    pub author: String,
    pub email: String,
    pub machine: Option<CommitMachine>,
    pub change: RevisionChange,
    /// The name it had then (for a deletion, until then).
    pub item: ItemRef,
    #[serde(rename = "type")]
    pub kind: ContentType,
    /// Renamed: the name it had before.
    pub previous: Option<ItemRef>,
    pub matched_by: MatchedBy,
    /// A merge that gave the item content neither side had.
    pub merge: bool,
}

/// A page of an item's history, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemHistory {
    /// What names the item in further requests: its Item ID, or for one
    /// that never had any, `path:` and where it was.
    pub key: String,
    pub id: Option<ItemId>,
    /// Its name now, or the last one it had.
    pub item: ItemRef,
    #[serde(rename = "type")]
    pub kind: ContentType,
    /// It is in the working tree.
    pub exists: bool,
    /// It has Draft changes: the Draft can be compared with any revision.
    pub draft: bool,
    pub total: usize,
    pub revisions: Vec<Revision>,
    /// The commit to give as `after` for the next page; `None`: that's all.
    pub next: Option<String>,
    /// Older commits have an item at the same path without an Item ID, which
    /// more than one item continues: they are left out.
    pub ambiguous: bool,
}

/// An item that is in history and not in the working tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedItem {
    /// See [`ItemHistory::key`].
    pub key: String,
    pub id: Option<ItemId>,
    /// The last name it had.
    pub item: ItemRef,
    #[serde(rename = "type")]
    pub kind: ContentType,
    /// Only the Draft deletes it: the last commit still has it.
    pub in_draft: bool,
    /// The commit that deleted it; `None` for one only the Draft deletes.
    pub deleted: Option<Revision>,
    /// The last commit that had it.
    pub last_commit: String,
}

/// Two versions of an item, compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    /// Its name in each version; `None` where it doesn't exist.
    pub before: Option<ItemRef>,
    pub after: Option<ItemRef>,
    /// Unified, with paths inside the item.
    pub diff: String,
    /// Changed files that are too large to show.
    pub too_large: Vec<String>,
}

/// The history of `item`: a [`key`](ItemHistory::key), an Item ID,
/// `skill:<name>`, `rule:<name>` or a bare name. `after`: the page that
/// follows that commit.
pub fn item_history(repo: &Repo, item: &str, after: Option<&str>, limit: usize) -> Result<ItemHistory> {
    let index = Index::at_head(repo)?;
    let working = Working::read(repo);
    let key = working.resolve(&index, item)?;
    let lineage = index.lineage(&key, working.place_of(&key));
    let current = working.place_of(&key);
    let last = current.or_else(|| lineage.events.first().map(|e| &e.place)).ok_or_else(|| no_history(item))?;
    let from = match after {
        None => 0,
        Some(after) => {
            let at = lineage.events.iter().position(|e| index.commit(e.commit).id == after);
            at.ok_or_else(|| Error::Changed("this history changed since you looked. Look again".into()))? + 1
        }
    };
    let limit = limit.clamp(1, MAX_PAGE);
    let page = &lineage.events[from.min(lineage.events.len())..];
    let more = page.len() > limit;
    let revisions: Vec<Revision> = page.iter().take(limit).map(|e| index.revision(e)).collect();
    let draft = current.is_some_and(|place| {
        repo.draft().is_ok_and(|draft| {
            draft
                .iter()
                .any(|d| d.item == place.item() || (place.kind == ContentType::Import && d.item == ItemRef::Manifest))
        })
    });
    Ok(ItemHistory {
        key: key.to_string(),
        id: key.id().cloned(),
        item: last.item(),
        kind: last.kind,
        exists: current.is_some(),
        draft,
        total: lineage.events.len(),
        next: more.then(|| revisions.last().map(|r| r.commit.clone())).flatten(),
        revisions,
        ambiguous: lineage.ambiguous,
    })
}

/// Every item in history that isn't in the working tree: first those only
/// the Draft deletes, then the last deleted first.
pub fn deleted_items(repo: &Repo) -> Result<Vec<DeletedItem>> {
    let index = Index::at_head(repo)?;
    let working = Working::read(repo);
    let mut items: Vec<DeletedItem> = index
        .keys()
        .into_iter()
        .filter(|key| !working.has(&index, key))
        .filter_map(|key| {
            let lineage = index.lineage(&key, None);
            let newest = lineage.events.first()?;
            let deleted = newest.change == RevisionChange::Deleted;
            let at_head = index.head_place(&key);
            let place = at_head.unwrap_or(&newest.place);
            let last = match (deleted && at_head.is_none(), at_head) {
                (true, _) => newest.parent?,
                (false, Some(_)) => index.head()?,
                (false, None) => newest.commit,
            };
            Some(DeletedItem {
                key: key.to_string(),
                id: key.id().cloned(),
                item: place.item(),
                kind: place.kind,
                in_draft: at_head.is_some(),
                deleted: (deleted && at_head.is_none()).then(|| index.revision(newest)),
                last_commit: index.commit(last).id.clone(),
            })
        })
        .collect();
    items.sort_by(|a, b| {
        let when = |item: &DeletedItem| (item.in_draft, item.deleted.as_ref().map_or(0, |r| r.at));
        when(b).cmp(&when(a)).then_with(|| a.item.cmp(&b.item))
    });
    Ok(items)
}

/// What changed in `item` from the commit `from` to the commit `to`, or to
/// the Draft (`None`), wherever it was in each.
pub fn compare(repo: &Repo, item: &str, from: &str, to: Option<&str>) -> Result<Comparison> {
    let index = Index::at_head(repo)?;
    let working = Working::read(repo);
    let key = working.resolve(&index, item)?;
    let lineage = index.lineage(&key, working.place_of(&key));
    crate::draft::item::read(repo, |reader| {
        let side = |commit: &str| -> Result<Version> {
            let at = index.find(commit)?;
            match index.place_in(repo, &key, &lineage, at)? {
                Some(place) => Version::committed(repo, reader, &index.commit(at).id, place),
                // The revision that deleted it.
                None if lineage.events.iter().any(|e| e.commit == at) => Ok(Version::default()),
                None => Err(Error::Invalid(format!("commit {} doesn't have this item", short(commit)))),
            }
        };
        let before = side(from)?;
        let after = match to {
            Some(to) => side(to)?,
            None => match working.place_of(&key) {
                Some(place) => Version::working(repo, reader, place.clone())?,
                None => Version::default(),
            },
        };
        let name = |v: &Version| v.place.as_ref().map(Place::item);
        let (diff, too_large) = diff(reader, &before, &after)?;
        Ok(Comparison { before: name(&before), after: name(&after), diff, too_large })
    })
}

fn no_history(item: &str) -> Error {
    Error::Invalid(format!("no commit has `{item}` (see `sk1ll list`, or `sk1ll history --deleted`)"))
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// The items in the working tree, by where they are.
struct Working {
    items: Vec<(Place, Option<ItemId>)>,
}

impl Working {
    fn read(repo: &Repo) -> Self {
        let inventory = crate::item_id::working_inventory(repo.root());
        let place = |item: &ItemRef, claim: Option<&String>| {
            let import = claim.is_some_and(|claim| claim.starts_with(crate::manifest::MANIFEST_FILE));
            Place::new(item, import)
        };
        let listed = inventory.items.iter().map(|(item, id)| (place(item, inventory.claims.get(item)), id.clone()));
        let unlisted = inventory.unlisted.iter().map(|(item, id, c)| (place(item, Some(c)), Some(id.clone())));
        Self { items: listed.chain(unlisted).filter_map(|(place, id)| Some((place?, id))).collect() }
    }

    fn place_of(&self, key: &Key) -> Option<&Place> {
        let found = self.items.iter().find(|(place, id)| match key {
            Key::Id(key) => id.as_ref() == Some(key),
            Key::Path(path) => id.is_none() && place == path,
        });
        found.map(|(place, _)| place)
    }

    /// Whether the item is here; one whose Item ID can't be read, or that
    /// has none yet, counts for whatever the last commit has at its place.
    fn has(&self, index: &Index, key: &Key) -> bool {
        let at_head = index.head_place(key);
        self.place_of(key).is_some()
            || self.items.iter().any(|(place, id)| match key {
                Key::Id(_) => id.is_none() && Some(place) == at_head,
                // It was given its Item ID since the last commit.
                Key::Path(_) => Some(place) == at_head,
            })
    }

    fn resolve(&self, index: &Index, input: &str) -> Result<Key> {
        if let Some(path) = input.strip_prefix("path:") {
            let place = Place::parse(path).map(Key::Path);
            return place.ok_or_else(|| Error::Invalid(format!("invalid item `{input}`")));
        }
        if let Some(id) = ItemId::from_text(input) {
            let key = Key::Id(id);
            if index.has(&key) || self.has(index, &key) {
                return Ok(key);
            }
        }
        let named = |place: &Place| match input.split_once(':') {
            Some(_) => place.item().to_string() == input,
            None => place.item().name() == input,
        };
        let here: Vec<&(Place, Option<ItemId>)> = self.items.iter().filter(|(place, _)| named(place)).collect();
        match here.as_slice() {
            [(place, id)] => {
                return Ok(match id {
                    Some(id) => Key::Id(id.clone()),
                    None => index.head_key(place).unwrap_or_else(|| Key::Path(place.clone())),
                });
            }
            [] => {}
            _ => {
                return Err(Error::Invalid(format!(
                    "`{input}` is more than one item; say `skill:{input}` or `rule:{input}`"
                )));
            }
        }
        // Not in the working tree: a deleted item, by the last name it had.
        let gone: Vec<Key> = index.keys().into_iter().filter(|key| !self.has(index, key)).collect();
        let matches: Vec<&Key> = gone.iter().filter(|key| index.last_place(key).is_some_and(named)).collect();
        match matches.as_slice() {
            [key] => Ok((*key).clone()),
            [] => Err(no_history(input)),
            keys => Err(Error::Invalid(format!(
                "`{input}` names {} deleted items. Give one of these instead: {}",
                keys.len(),
                keys.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
            ))),
        }
    }
}

/// One version of an item: its files by their path in it (a Rule's one file
/// is `<name>.md`), and an Import's entries in `sk1ll.toml` and `sk1ll.lock`.
#[derive(Default)]
struct Version {
    place: Option<Place>,
    files: BTreeMap<PathBuf, File>,
    entry: Option<ImportEntry>,
}

enum File {
    /// In a commit, by its path in the repo.
    Committed(PathBuf, crate::draft::item::Blob),
    Here(crate::draft::item::Leaf),
}

/// An Import's own part of the two files Imports share.
#[derive(Debug, Clone, Default)]
struct ImportEntry {
    manifest: Option<toml_edit::Item>,
    lock: Option<crate::LockEntry>,
}

impl ImportEntry {
    /// From the bytes of `sk1ll.toml` and `sk1ll.lock`.
    fn parse(name: &str, manifest: Option<&[u8]>, lock: Option<&[u8]>) -> Result<Self> {
        let parsed = manifest.map(parse_manifest).transpose()?;
        let lock = lock.map(|bytes| crate::Lockfile::parse(bytes, Path::new(crate::lock::LOCK_FILE))).transpose()?;
        let manifest = parsed.as_ref().and_then(|doc| doc.get("import")?.get(name).cloned());
        Ok(Self { manifest, lock: lock.and_then(|mut lock| lock.skills.remove(name)) })
    }

    /// The two entries as text, for a diff.
    fn text(&self, name: &str) -> [(&'static str, Option<String>); 2] {
        let manifest = self.manifest.as_ref().map(|item| {
            let rows = item.as_table_like().into_iter().flat_map(|t| t.iter());
            let rows = rows.map(|(key, value)| format!("{key} = {}\n", value.to_string().trim()));
            format!("[import.{name}]\n{}", rows.collect::<String>())
        });
        let lock = self.lock.as_ref().and_then(|entry| toml::to_string(entry).ok());
        [
            ("sk1ll.toml (this Import)", manifest),
            ("sk1ll.lock (this Import)", lock.map(|text| format!("[skills.{name}]\n{text}"))),
        ]
    }

    fn values(&self) -> BTreeMap<String, String> {
        let rows = self.manifest.as_ref().and_then(|item| item.as_table_like()).into_iter().flat_map(|t| t.iter());
        rows.map(|(key, value)| {
            let text = value.as_str().map_or_else(|| value.to_string().trim().to_string(), str::to_string);
            (key.to_string(), text)
        })
        .collect()
    }

    /// Whether `other` has all this says, but for an Item ID sk1ll gave it.
    fn within(&self, other: &Self) -> bool {
        let values = other.values();
        self.values().iter().all(|(key, value)| key == "id" || values.get(key) == Some(value))
            && (self.lock.is_none() || self.lock == other.lock)
    }

    /// Whether both entries say the same, whatever their formatting.
    fn same(&self, other: &Self) -> bool {
        self.manifest.is_some() == other.manifest.is_some()
            && self.values() == other.values()
            && self.lock == other.lock
    }
}

fn parse_manifest(bytes: &[u8]) -> Result<toml_edit::DocumentMut> {
    let error = |message| Error::Parse { path: crate::manifest::MANIFEST_FILE.into(), message };
    let text = std::str::from_utf8(bytes).map_err(|e| error(e.to_string()))?;
    text.parse().map_err(|e: toml_edit::TomlError| error(e.to_string()))
}

impl Version {
    fn committed(repo: &Repo, reader: &crate::draft::item::Reader, commit: &str, place: Place) -> Result<Self> {
        let root = place.path();
        let files = reader
            .blobs(commit, &[&root])?
            .into_iter()
            .map(|(path, blob)| (place.inside(&path), File::Committed(path, blob)))
            .collect();
        let entry = match place.kind {
            ContentType::Import => {
                let [manifest, lock] = index::import_files(repo, commit)?;
                Some(ImportEntry::parse(&place.name, manifest.as_deref(), lock.as_deref())?)
            }
            _ => None,
        };
        Ok(Self { place: Some(place), files, entry })
    }

    /// The version in the working tree: the files Git knows or would add.
    fn working(repo: &Repo, reader: &crate::draft::item::Reader, place: Place) -> Result<Self> {
        let mut paths = reader.known(&place.path())?;
        // Part of the skill even where an ignore rule hides it.
        if place.kind == ContentType::Personal {
            paths.insert(place.path().join(ID_FILE));
        }
        let mut files = BTreeMap::new();
        for path in paths {
            if let crate::draft::item::Found::Leaf(leaf) = reader.found(&path)? {
                files.insert(place.inside(&path), File::Here(leaf));
            }
        }
        let entry = match place.kind {
            ContentType::Import => Some(working_entry(repo, &place.name)?),
            _ => None,
        };
        Ok(Self { place: Some(place), files, entry })
    }
}

fn read_here(repo: &Repo, name: &str) -> Result<Option<Vec<u8>>> {
    let path = repo.root().join(name);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).at(&path),
    }
}

fn working_entry(repo: &Repo, name: &str) -> Result<ImportEntry> {
    let manifest = read_here(repo, crate::manifest::MANIFEST_FILE)?;
    let lock = read_here(repo, crate::lock::LOCK_FILE)?;
    ImportEntry::parse(name, manifest.as_deref(), lock.as_deref())
}

/// The unified diff of two versions, and the changed files left out of it
/// for their size. Item IDs are left out, as [`Repo::diff`] does.
fn diff(reader: &crate::draft::item::Reader, before: &Version, after: &Version) -> Result<(String, Vec<String>)> {
    let paths: std::collections::BTreeSet<&PathBuf> = before.files.keys().chain(after.files.keys()).collect();
    let shown = |version: &Version, path: &Path| {
        !(path == Path::new(ID_FILE) && version.place.as_ref().is_some_and(|p| p.kind == ContentType::Personal))
    };
    let mut too_large = Vec::new();
    let mut sides = [BTreeMap::new(), BTreeMap::new()];
    let mut load: [Vec<(PathBuf, &crate::draft::item::Blob)>; 2] = [Vec::new(), Vec::new()];
    let mut loading: [Vec<PathBuf>; 2] = [Vec::new(), Vec::new()];
    for path in paths {
        let versions = [(before, before.files.get(path)), (after, after.files.get(path))];
        // Two sides of a rename share a blob: nothing to read.
        if let [(_, Some(File::Committed(_, a))), (_, Some(File::Committed(_, b)))] = versions
            && a == b
        {
            continue;
        }
        let size = |file: Option<&File>| match file {
            Some(File::Committed(_, blob)) if !blob.is_submodule() => blob.size,
            Some(File::Here(leaf)) => leaf.bytes().len() as u64,
            _ => 0,
        };
        if versions.iter().any(|(_, file)| size(*file) > MAX_SHOWN) {
            if versions.iter().any(|(v, _)| shown(v, path)) {
                too_large.push(crate::draft::display_path(path));
            }
            continue;
        }
        for (i, (version, file)) in versions.into_iter().enumerate() {
            match file {
                Some(_) if !shown(version, path) => {}
                Some(File::Here(leaf)) => {
                    sides[i].insert(path.clone(), leaf.clone());
                }
                Some(File::Committed(at, blob)) if !blob.is_submodule() => {
                    load[i].push((at.clone(), blob));
                    loading[i].push(path.clone());
                }
                _ => {}
            }
        }
    }
    for i in 0..2 {
        let leaves = reader.checkout(&load[i])?;
        sides[i].extend(std::mem::take(&mut loading[i]).into_iter().zip(leaves));
    }
    let entries = [before, after].map(|v| {
        let name = v.place.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        v.entry.as_ref().map(|entry| entry.text(&name))
    });
    for (side, entry) in sides.iter_mut().zip(entries) {
        for (name, text) in entry.into_iter().flatten() {
            if let Some(text) = text {
                let leaf = crate::draft::item::Leaf::File { bytes: text.into_bytes(), executable: false };
                side.insert(name.into(), leaf);
            }
        }
    }
    too_large.sort();
    Ok((render(&sides[0], &sides[1])?, too_large))
}

/// `git diff --no-index` of two sets of files, written to a private scratch
/// directory for it and removed again.
fn render(
    before: &BTreeMap<PathBuf, crate::draft::item::Leaf>,
    after: &BTreeMap<PathBuf, crate::draft::item::Leaf>,
) -> Result<String> {
    use crate::draft::item::Leaf;
    let scratch = tempfile::tempdir().at(std::env::temp_dir())?;
    for (side, files) in [("a", before), ("b", after)] {
        let root = scratch.path().join(side);
        std::fs::create_dir(&root).at(&root)?;
        for (path, leaf) in files {
            // Unchanged files aren't worth writing.
            if before.get(path) == after.get(path) {
                continue;
            }
            let dest = root.join(path);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).at(parent)?;
            }
            match leaf {
                Leaf::File { bytes, executable } => {
                    std::fs::write(&dest, bytes).at(&dest)?;
                    #[cfg(unix)]
                    if *executable {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).at(&dest)?;
                    }
                    #[cfg(not(unix))]
                    let _ = executable;
                }
                #[cfg(unix)]
                Leaf::Link(target) => {
                    use std::os::unix::ffi::OsStrExt;
                    std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), &dest).at(&dest)?;
                }
                #[cfg(not(unix))]
                Leaf::Link(target) => std::fs::write(&dest, target).at(&dest)?,
            }
        }
    }
    let args = ["-c", "core.fileMode=true", "diff", "--no-index", "--no-color", "--no-ext-diff", "--no-textconv"];
    let git = crate::git::Git::new(scratch.path()).args(args).args(["--no-renames", "--no-prefix", "--", "a", "b"]);
    let out = git.output()?;
    if !matches!(out.status.code(), Some(0 | 1)) {
        return Err(Error::Git {
            args: "diff --no-index".into(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Reads one answer of `git cat-file --batch`; `None` for a missing object.
pub(crate) fn batch_object(reader: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let malformed = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid git cat-file batch response");
    let mut header = Vec::new();
    reader.read_until(b'\n', &mut header)?;
    let header = String::from_utf8_lossy(&header);
    if header.trim_end().ends_with(" missing") {
        return Ok(None);
    }
    let size: u64 = header.trim_end().rsplit(' ').next().and_then(|s| s.parse().ok()).ok_or_else(malformed)?;
    let mut bytes = Vec::new();
    reader.by_ref().take(size).read_to_end(&mut bytes)?;
    let mut newline = [0];
    reader.read_exact(&mut newline)?;
    if bytes.len() as u64 != size || newline != *b"\n" {
        return Err(malformed());
    }
    Ok(Some(bytes))
}

impl Place {
    /// Where its files are, relative to the skills repo.
    fn path(&self) -> PathBuf {
        match self.kind {
            ContentType::Rule => Path::new(crate::instructions::INSTRUCTIONS_DIR).join(format!("{}.md", self.name)),
            ContentType::Import => Path::new(IMPORTED_DIR).join(&self.name),
            _ => Path::new(PERSONAL_DIR).join(&self.name),
        }
    }

    /// `path` as a path in the item. A Rule is one file, whatever its name:
    /// so a rename is no difference.
    fn inside(&self, path: &Path) -> PathBuf {
        match self.kind {
            ContentType::Rule => "RULE.md".into(),
            _ => path.strip_prefix(self.path()).unwrap_or(path).to_path_buf(),
        }
    }
}
