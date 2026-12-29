//! Bringing a revision back into the Draft: the item keeps its Item ID, so
//! its Assignment toggles and its tags apply again. A preview works
//! everything out and writes nothing; the restore works it out again,
//! refuses if anything differs, and then writes ([`crate::draft::item`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::index::{Index, Key, Place};
use super::{File, ImportEntry, Version, Working, short, working_entry};
use crate::content::ContentType;
use crate::draft::display_path;
use crate::draft::item::{self, About, Done, Found, Leaf, Reader, Staging, Step};
use crate::item_id::ItemId;
use crate::lock::LOCK_FILE;
use crate::manifest::MANIFEST_FILE;
use crate::skill::ID_FILE;
use crate::{EngineLock, Error, ItemRef, Lockfile, Manifest, Repo, Result};

/// Which revision to bring back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreRevision {
    /// What [`super::item_history`] takes.
    pub item: String,
    pub commit: String,
    /// The name a deleted item gets, instead of the last one it had.
    #[serde(default, rename = "as")]
    pub name: Option<String>,
}

/// What keeps a revision from being restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerKind {
    /// A pull stopped half-way.
    PullPending,
    /// Another item, or other files, have the name. A deleted item can come
    /// back under another one.
    NameTaken,
    /// Files that aren't the item's are in the way.
    InTheWay,
    /// The item's staged version is neither the last commit's nor the file's.
    Staged,
    /// The revision holds what a skills repo doesn't support, or not enough
    /// to make an item.
    Unsupported,
    /// The item is just like that already.
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocker {
    pub kind: BlockerKind,
    pub message: String,
}

/// What restoring a revision would do. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePreview {
    /// The item afterwards: its current name, or for a deleted one the name
    /// it gets.
    pub item: ItemRef,
    #[serde(rename = "type")]
    pub kind: ContentType,
    pub id: Option<ItemId>,
    pub commit: String,
    /// The name it had in that commit.
    pub was: ItemRef,
    /// The item isn't in the working tree now.
    pub deleted: bool,
    /// Its files the Draft gets, changes and loses, as paths in the item (a
    /// Rule is one file).
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    /// The Import's entry in `sk1ll.toml` or `sk1ll.lock` changes.
    pub import_entry: bool,
    /// From the item now to the item afterwards.
    pub diff: String,
    pub too_large: Vec<String>,
    /// The item has Draft changes this replaces: it needs `replace_draft`,
    /// and what no commit has goes to Recovery.
    pub replaces_draft: bool,
    /// While there are any, the restore is refused.
    pub blockers: Vec<Blocker>,
    /// Stands for everything above, and the files it was made from.
    pub fingerprint: String,
}

/// A revision that is in the Draft again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoredRevision {
    pub item: ItemRef,
    pub id: Option<ItemId>,
    pub commit: String,
    /// The recovery entries with what was in the Draft before.
    pub recovered: Vec<String>,
    /// Files left as they are, because someone wrote to them meanwhile.
    pub left: Vec<String>,
}

struct Plan {
    preview: RestorePreview,
    steps: Vec<Step>,
    /// The item's paths whose index entries go back to `HEAD`'s, and what
    /// is staged at each now.
    index: Staging,
}

/// What restoring `request` would do.
pub fn preview_restore(repo: &Repo, request: &RestoreRevision) -> Result<RestorePreview> {
    Ok(plan(repo, request)?.preview)
}

/// Restores `request` as previewed: `fingerprint` is that preview's.
/// `replace_draft` allows it to replace Draft changes of the item.
pub fn restore_revision(
    repo: &Repo,
    _lock: &EngineLock,
    request: &RestoreRevision,
    fingerprint: &str,
    replace_draft: bool,
) -> Result<RestoredRevision> {
    repo.require_no_pending_pull()?;
    item::finish(repo)?;
    let Plan { preview, steps, index } = plan(repo, request)?;
    if preview.fingerprint != fingerprint {
        return Err(Error::Changed(format!(
            "`{}` changed since you looked. Nothing was restored. Look again",
            preview.item
        )));
    }
    if !preview.blockers.is_empty() {
        let why: Vec<&str> = preview.blockers.iter().map(|b| b.message.as_str()).collect();
        return Err(Error::Invalid(why.join(". ")));
    }
    if preview.replaces_draft && !replace_draft {
        return Err(Error::Changed(format!(
            "`{}` has Draft changes. Commit them first, or say that this may replace them. They would be kept in \
             Recovery",
            preview.item
        )));
    }
    let about = About { item: preview.item, id: preview.id, commit: preview.commit };
    let done = item::write(repo, about.clone(), &steps, &index)?;
    Ok(restored(about, done))
}

fn restored(about: About, done: Done) -> RestoredRevision {
    RestoredRevision {
        item: about.item,
        id: about.id,
        commit: about.commit,
        recovered: done.recovered,
        left: done.changed.iter().map(|path| display_path(path)).collect(),
    }
}

/// Finishes a restore that stopped half-way, and says which; `None` if
/// there was none. While this fails, the item may be part one version and
/// part another.
pub fn finish_restore(repo: &Repo, _lock: &EngineLock) -> Result<Option<RestoredRevision>> {
    Ok(item::finish(repo)?.map(|(about, done)| restored(about, done)))
}

fn plan(repo: &Repo, request: &RestoreRevision) -> Result<Plan> {
    let index = Index::at_head(repo)?;
    let working = Working::read(repo);
    let key = working.resolve(&index, &request.item)?;
    let current = working.place_of(&key).cloned();
    let lineage = index.lineage(&key, current.as_ref());
    let at = index.find(&request.commit)?;
    let commit = index.commit(at).id.clone();
    let Some(was) = index.place_in(repo, &key, &lineage, at)? else {
        return Err(Error::Invalid(format!("commit {} doesn't have this item. Pick an earlier one", short(&commit))));
    };
    let target = match (&current, &request.name) {
        (Some(place), None) => place.clone(),
        (Some(place), Some(name)) if *name == place.name => place.clone(),
        (Some(place), Some(_)) => {
            return Err(Error::Invalid(format!(
                "`{}` still exists, so it keeps its name. Only a deleted item can get another",
                place.item()
            )));
        }
        (None, name) => {
            let last = index.last_place(&key).map(|place| place.name.clone());
            let name = name.clone().or(last).unwrap_or_else(|| was.name.clone());
            crate::imports::validate_name(&name)?;
            Place { kind: was.kind, name }
        }
    };
    let id = key.id().cloned();
    // What is left at the last commit's place of an item that isn't one any
    // more (its `SKILL.md` is gone, say) is still its Draft.
    let remains = index
        .head_place(&key)
        .filter(|place| **place == target && !working.items.iter().any(|(at, id)| *at == target && id.is_some()));
    let here = current.clone().or_else(|| remains.cloned());
    item::read(repo, |reader| {
        let mut builder = Builder { repo, reader, target: &target, id: id.as_ref(), blockers: Vec::new() };
        if repo.pull_pending()? {
            builder.block(BlockerKind::PullPending, Error::PullPending.to_string());
        }
        if current.is_none() {
            builder.name_taken(&working, here.as_ref())?;
        }
        let revision = Version::committed(repo, reader, &commit, was.clone())?;
        let after = builder.adapt(&revision)?;
        let before = match &here {
            Some(place) => Version::working(repo, reader, place.clone())?,
            None => Version::default(),
        };
        let replaces_draft = match &here {
            Some(place) => builder.dirty(&index, &key, place, &before, current.is_some())?,
            None => false,
        };
        let committed = match (index.head(), target.kind) {
            (Some(at), ContentType::Import) => {
                let [manifest, lock] = super::index::import_files(repo, &index.commit(at).id)?;
                ImportEntry::parse(&target.name, manifest.as_deref(), lock.as_deref()).ok()
            }
            _ => None,
        };
        let (steps, paths) = builder.steps(&before, &after, &committed.unwrap_or_default())?;
        let (diff, too_large) = super::diff(reader, &before, &after)?;
        let entry = |v: &Version| v.entry.clone().unwrap_or_default();
        let import_entry = target.kind == ContentType::Import && !entry(&before).same(&entry(&after));
        if steps.is_empty() && builder.blockers.is_empty() {
            builder.block(
                BlockerKind::Unchanged,
                format!("`{}` is like commit {} already", target.item(), short(&commit)),
            );
        }
        let named = |matches: &dyn Fn(&Step) -> bool| -> Vec<String> {
            let steps = steps.iter().filter(|step| !step.metadata && matches(step));
            let name = |step: &Step| match target.kind {
                ContentType::Rule => format!("{}.md", target.name),
                _ => display_path(&target.inside(&step.path)),
            };
            steps.map(name).collect()
        };
        let there = |step: &Step| matches!(step.old, Found::Leaf(_));
        let mut preview = RestorePreview {
            item: target.item(),
            kind: target.kind,
            id: id.clone(),
            commit: commit.clone(),
            was: was.item(),
            deleted: current.is_none(),
            added: named(&|step| step.new.is_some() && !there(step)),
            changed: named(&|step| step.new.is_some() && there(step)),
            removed: named(&|step| step.new.is_none()),
            import_entry,
            diff,
            too_large,
            replaces_draft,
            blockers: builder.blockers,
            fingerprint: String::new(),
        };
        preview.fingerprint = fingerprint(&preview, &steps);
        Ok(Plan { preview, steps, index: paths })
    })
}

/// Of the preview and every path's content before and after.
fn fingerprint(preview: &RestorePreview, steps: &[Step]) -> String {
    let leaf = |leaf: &Leaf| {
        let kind = match leaf {
            Leaf::File { executable: false, .. } => "file",
            Leaf::File { executable: true, .. } => "executable",
            Leaf::Link(_) => "link",
        };
        format!("{kind} {}", crate::hash::hash_bytes(leaf.bytes()))
    };
    let mut text = serde_json::to_string(preview).expect("a preview is plain data");
    for step in steps {
        let old = match &step.old {
            Found::Leaf(old) => leaf(old),
            other => format!("{other:?}"),
        };
        let new = step.new.as_ref().map(leaf);
        text.push_str(&format!("\n{:?} {old} {new:?}", step.path));
    }
    crate::hash::hash_str(&text)
}

struct Builder<'a> {
    repo: &'a Repo,
    reader: &'a Reader<'a>,
    /// Where the item is afterwards.
    target: &'a Place,
    id: Option<&'a ItemId>,
    blockers: Vec<Blocker>,
}

impl Builder<'_> {
    fn block(&mut self, kind: BlockerKind, message: impl Into<String>) {
        self.blockers.push(Blocker { kind, message: message.into() });
    }

    /// A deleted item needs a free name.
    fn name_taken(&mut self, working: &Working, own: Option<&Place>) -> Result<()> {
        let item = self.target.item();
        let import = Place { kind: ContentType::Import, name: self.target.name.clone() }.path();
        let personal = Place { kind: ContentType::Personal, name: self.target.name.clone() }.path();
        let paths = match self.target.kind {
            ContentType::Rule => vec![self.target.path()],
            _ => vec![personal, import],
        };
        let used = |path: &PathBuf| match std::fs::read_dir(self.repo.root().join(path)) {
            Ok(mut entries) => entries.next().is_some(),
            Err(_) => self.repo.root().join(path).symlink_metadata().is_ok(),
        };
        let own = |path: &PathBuf| own.is_some_and(|own| own.path() == *path);
        let taken = working.items.iter().any(|(place, _)| place.item() == item && !own(&place.path()))
            || paths.iter().any(|path| !own(path) && used(path));
        if taken {
            self.block(BlockerKind::NameTaken, format!("The name `{}` is taken. Give it another", self.target.name));
        }
        Ok(())
    }

    /// The files `version` gives the item at its target: with its Item ID,
    /// and its name where the file says one.
    fn adapt(&mut self, version: &Version) -> Result<Version> {
        let was = version.place.clone().unwrap_or_else(|| self.target.clone());
        if self.target.kind == ContentType::Import && was.kind != ContentType::Import {
            self.block(
                BlockerKind::Unsupported,
                format!("`{}` is an Import now, and it wasn't one in that commit", self.target.item()),
            );
            return Ok(Version { place: Some(self.target.clone()), ..Version::default() });
        }
        let mut blobs = Vec::new();
        for (path, file) in &version.files {
            let File::Committed(at, blob) = file else { continue };
            if blob.is_submodule() {
                self.block(BlockerKind::Unsupported, format!("{} is a submodule in that commit", display_path(at)));
            } else {
                blobs.push((path, self.target_path(path), blob));
            }
        }
        // Read as the paths they go to: that is where attributes apply.
        let at: Vec<PathBuf> = blobs.iter().map(|(_, at, _)| at.clone()).collect();
        for path in self.reader.filtered(&at)? {
            self.block(
                BlockerKind::Unsupported,
                format!("{} goes through a Git filter driver, which a skills repo doesn't support", path.display()),
            );
        }
        let wanted: Vec<_> = blobs.iter().map(|(_, at, blob)| (at.clone(), *blob)).collect();
        let leaves = self.reader.checkout(&wanted)?;
        let mut files: BTreeMap<PathBuf, Leaf> =
            blobs.into_iter().map(|(path, _, _)| path.clone()).zip(leaves).collect();
        let main: &Path = if self.target.kind == ContentType::Rule { "RULE.md" } else { "SKILL.md" }.as_ref();
        if !files.contains_key(main) {
            self.block(BlockerKind::Unsupported, "That commit has no files of the item, only its entry");
        }
        // An Import's files are upstream's: its lock entry vouches for them.
        if self.target.kind != ContentType::Import
            && let Some(Leaf::File { bytes, .. }) = files.get_mut(main)
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            let mut text = text.to_string();
            if was.name != self.target.name
                && let Some(renamed) = crate::repo::rename_frontmatter(&text, &was.name, &self.target.name)
            {
                text = renamed;
            }
            if self.target.kind == ContentType::Rule
                && let Some(id) = self.id
                && !matches!(crate::instructions::explicit_id(&text, main), Ok(Some(has)) if has == *id)
            {
                text = crate::instructions::with_id(&text, main, id)?;
            }
            *bytes = text.into_bytes();
        }
        if let (ContentType::Personal, Some(id)) = (self.target.kind, self.id) {
            let has = files.get(Path::new(ID_FILE)).and_then(|leaf| std::str::from_utf8(leaf.bytes()).ok());
            if has.and_then(ItemId::from_text).as_ref() != Some(id) {
                let bytes = format!("{id}\n").into_bytes();
                files.insert(ID_FILE.into(), Leaf::File { bytes, executable: false });
            }
        }
        let mut entry = version.entry.clone().filter(|_| self.target.kind == ContentType::Import);
        if let (Some(entry), Some(id)) = (&mut entry, self.id) {
            match entry.manifest.as_mut().and_then(|item| item.as_table_like_mut()) {
                Some(table) => {
                    if table.get("id").and_then(|v| v.as_str()) != Some(&id.to_string()) {
                        table.insert("id", toml_edit::value(id.to_string()));
                    }
                }
                None => self.block(
                    BlockerKind::Unsupported,
                    format!("{MANIFEST_FILE} has no entry for this Import in that commit"),
                ),
            }
        }
        let files = files.into_iter().map(|(path, leaf)| (path, File::Here(leaf))).collect();
        Ok(Version { place: Some(self.target.clone()), files, entry })
    }

    /// Whether the working tree's item, `here`, is other than the last
    /// commit's; moved or renamed alone doesn't count. `whole`: files it
    /// lacks count too, unless the whole item is deleted.
    fn dirty(&mut self, index: &Index, key: &Key, place: &Place, here: &Version, whole: bool) -> Result<bool> {
        let committed = index.head_place(key);
        let committed = committed.or_else(|| index.head_place(&Key::Path(place.clone())));
        let Some(committed) = committed.cloned() else { return Ok(true) };
        let head = index.head().map(|at| index.commit(at).id.clone()).unwrap_or_default();
        let blockers = self.blockers.len();
        let version = Version::committed(self.repo, self.reader, &head, committed)?;
        let version = self.adapt(&version)?;
        // What the last commit is like is no obstacle to an older one.
        self.blockers.truncate(blockers);
        let same_files = (!whole || here.files.len() == version.files.len())
            && here.files.iter().all(|(path, file)| {
                matches!((file, version.files.get(path)), (File::Here(a), Some(File::Here(b))) if a == b)
            });
        let same_entry = match (&here.entry, &version.entry) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        } || !whole;
        Ok(!(same_files && same_entry))
    }

    fn target_path(&self, inside: &Path) -> PathBuf {
        match self.target.kind {
            ContentType::Rule => self.target.path(),
            _ => self.target.path().join(inside),
        }
    }

    /// The changes that take the item from `before` to `after`, and its
    /// paths in the index. `committed`: the last commit's entry of an Import.
    fn steps(&mut self, before: &Version, after: &Version, committed: &ImportEntry) -> Result<(Vec<Step>, Staging)> {
        let mut steps = Vec::new();
        let mut paths = BTreeSet::new();
        for path in before.files.keys().filter(|path| !after.files.contains_key(*path)) {
            let at = self.target_path(path);
            steps.push(Step {
                old: self.reader.found(&at)?,
                path: at.clone(),
                new: None,
                metadata: false,
                routine: false,
            });
            paths.insert(at);
        }
        let removed = paths.clone();
        for (path, file) in &after.files {
            let File::Here(leaf) = file else { continue };
            let at = self.target_path(path);
            let old = self.reader.found(&at)?;
            self.obstructed(&at, &old, &removed);
            if old != Found::Leaf(leaf.clone()) {
                // An ignored file: neither the diff nor the Draft shows it.
                // Under a taken name it is the other item's.
                let taken = self.blockers.iter().any(|b| b.kind == BlockerKind::NameTaken);
                if !taken && matches!(old, Found::Leaf(_)) && !before.files.contains_key(path) {
                    self.in_the_way(&at);
                }
                let new = Some(leaf.clone());
                steps.push(Step { path: at.clone(), old, new, metadata: false, routine: false });
            }
            paths.insert(at);
        }
        let (apart, staging) = self.reader.staged_apart(&paths)?;
        for path in apart {
            self.block(
                BlockerKind::Staged,
                format!(
                    "{} has a staged version that differs from the file, and only one could be kept. Unstage it first",
                    display_path(&path)
                ),
            );
        }
        if self.target.kind == ContentType::Import && self.blockers.is_empty() {
            let entry = after.entry.clone().unwrap_or_default();
            let here = working_entry(self.repo, &self.target.name)?;
            if !here.same(&entry) {
                steps.extend(self.metadata(&entry, here.within(committed))?);
            }
        }
        Ok((steps, staging))
    }

    /// Blocks where something that isn't the item's stays in the way of
    /// `path`: ignored files, a link in place of a directory.
    fn obstructed(&mut self, path: &Path, old: &Found, removed: &BTreeSet<PathBuf>) {
        let root = self.repo.root();
        let not_a_directory = |at: &&Path| root.join(at).symlink_metadata().is_ok_and(|m| !m.is_dir());
        let above = path.ancestors().skip(1).filter(|at| !at.as_os_str().is_empty()).find(not_a_directory);
        let below = (*old == Found::Directory).then(|| {
            walkdir::WalkDir::new(root.join(path)).into_iter().flatten().find_map(|entry| {
                let rel = entry.path().strip_prefix(root).ok()?.to_path_buf();
                (!entry.file_type().is_dir() && !removed.contains(&rel)).then_some(rel)
            })
        });
        let other = (*old == Found::Other).then(|| path.to_path_buf());
        let above = above.filter(|at| !removed.contains(*at)).map(Path::to_path_buf);
        if let Some(found) = above.or(below.flatten()).or(other) {
            self.in_the_way(&found);
        }
    }

    fn in_the_way(&mut self, path: &Path) {
        let message = format!("{} is in the way. Move it first", display_path(path));
        if !self.blockers.iter().any(|b| b.message == message) {
            self.block(BlockerKind::InTheWay, message);
        }
    }

    /// `sk1ll.toml` and `sk1ll.lock` with this Import's entries replaced by
    /// `entry`, and everything else in them as it is. `routine`: the last
    /// commit has the entries they replace.
    fn metadata(&self, entry: &ImportEntry, routine: bool) -> Result<Vec<Step>> {
        let name = &self.target.name;
        let mut steps = Vec::new();
        let mut step = |file: &str, change: &dyn Fn(&[u8]) -> Result<Vec<u8>>| -> Result<()> {
            let old = self.reader.found(file.as_ref())?;
            let (bytes, executable): (&[u8], bool) = match &old {
                Found::Leaf(Leaf::File { bytes, executable }) => (bytes, *executable),
                Found::Missing => (b"", false),
                _ => return Err(Error::Invalid(format!("{file} is not a regular file"))),
            };
            let new = Leaf::File { bytes: change(bytes)?, executable };
            if old != Found::Leaf(new.clone()) {
                steps.push(Step { path: file.into(), old, new: Some(new), metadata: true, routine });
            }
            Ok(())
        };
        step(MANIFEST_FILE, &|bytes| {
            let mut doc = super::parse_manifest(bytes)?;
            let imports = doc.entry("import").or_insert_with(|| {
                let mut table = toml_edit::Table::new();
                table.set_implicit(true);
                toml_edit::Item::Table(table)
            });
            let imports = imports
                .as_table_like_mut()
                .ok_or_else(|| Error::Invalid(format!("`import` in {MANIFEST_FILE} must be a table")))?;
            let rows = entry.manifest.as_ref().and_then(|item| item.as_table_like());
            let rows: Vec<_> =
                rows.into_iter().flat_map(|t| t.iter()).map(|(k, v)| (k.to_string(), v.clone())).collect();
            if let Some(table) = imports.get_mut(name).and_then(|item| item.as_table_like_mut()) {
                // In place, so the file keeps its order and comments.
                let stale: Vec<String> = table.iter().map(|(key, _)| key.to_string()).collect();
                for key in stale.iter().filter(|key| !rows.iter().any(|(k, _)| k == *key)) {
                    table.remove(key);
                }
                for (key, value) in rows {
                    let same = table.get(&key).is_some_and(|v| v.to_string().trim() == value.to_string().trim());
                    if !same {
                        table.insert(&key, value);
                    }
                }
            } else {
                let mut table = toml_edit::Table::new();
                for (key, value) in rows {
                    table.insert(&key, value);
                }
                imports.insert(name, toml_edit::Item::Table(table));
            }
            let text = doc.to_string();
            Manifest::parse(text.as_bytes(), Path::new(MANIFEST_FILE))?;
            Ok(text.into_bytes())
        })?;
        step(LOCK_FILE, &|bytes| {
            let mut lock = Lockfile::parse(bytes, Path::new(LOCK_FILE))?;
            if lock.skills.get(name) == entry.lock.as_ref() {
                return Ok(bytes.to_vec());
            }
            match &entry.lock {
                Some(entry) => lock.skills.insert(name.clone(), entry.clone()),
                None => lock.skills.remove(name),
            };
            lock.text(Path::new(LOCK_FILE)).map(String::into_bytes)
        })?;
        Ok(steps)
    }
}
