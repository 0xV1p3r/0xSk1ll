//! `relations.toml`: what the user declared.
//!
//! ```toml
//! [relations.01JX4M0V6Q8Z2N5T7R9W3Y1K4P]
//! requires = [
//!   { item = "skill:grilling", id = "01JX4M0V6Q8Z2N5T7R9W3Y1K4Q" },
//!   { item = "skill:handoff", source = "github:owner/repo" },
//! ]
//! recommends = [
//!   { item = "rule:style", id = "01JX4M0V6Q8Z2N5T7R9W3Y1K4R" },
//! ]
//! ```
use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value};

use super::{EditRelations, RELATIONS_FILE, RelationKind, SetRelation};
use crate::collections::Inventory;
use crate::config_file::{Staged, existing_mode, read_text};
use crate::{Error, ItemId, ItemRef, Repo, Result};

const HEADER: &str = "# What the Skills, Imports and Rules in this repo require and recommend, by Item ID.\n\n";
const MAX_SOURCE: usize = 500;
/// The keys of an entry, the stronger kind first.
const KINDS: [(RelationKind, &str); 2] =
    [(RelationKind::Requires, "requires"), (RelationKind::Recommends, "recommends")];

/// What an item requires or recommends, as the file has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub kind: RelationKind,
    /// What it was called when it was declared.
    pub item: ItemRef,
    /// `None`: the repo didn't have it then.
    pub id: Option<ItemId>,
    /// Where it can be had from, for one the repo lacked.
    pub source: Option<String>,
}

/// Everything declared in a repo, by the Item ID of what declares it. An
/// entry whose ID no item has is inert and kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Relations(BTreeMap<ItemId, Vec<Target>>);

impl Relations {
    /// A missing file declares nothing.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(RELATIONS_FILE);
        match read_text(&path, false)? {
            Some(text) => parse(&text, &path),
            None => Ok(Self::default()),
        }
    }

    pub fn of(&self, id: &ItemId) -> &[Target] {
        self.0.get(id).map_or(&[], Vec::as_slice)
    }

    /// Every entry, also those of an ID no item has.
    pub fn iter(&self) -> impl Iterator<Item = (&ItemId, &[Target])> {
        self.0.iter().map(|(id, targets)| (id, targets.as_slice()))
    }
}

/// The item a declared target is now: the one with its Item ID, whatever it
/// is called, else the one of its name. An item that was deleted and added
/// again has another ID, and is what the others mean by that name.
pub(super) fn find<'a>(items: &'a Inventory, target: &Target) -> Option<&'a (ItemRef, Option<ItemId>)> {
    let same_id = |(_, id): &&(ItemRef, Option<ItemId>)| target.id.is_some() && *id == target.id;
    items.iter().find(same_id).or_else(|| items.iter().find(|(item, _)| *item == target.item))
}

/// What items require and the repo lacks: the item, what it needs, and where
/// that can be had from.
pub(crate) fn missing(items: &Inventory, relations: &Relations) -> Vec<(ItemRef, ItemRef, Option<String>)> {
    let mut missing = Vec::new();
    for (item, id) in items {
        for target in id.as_ref().map(|id| relations.of(id)).unwrap_or_default() {
            if target.kind == RelationKind::Requires && find(items, target).is_none() {
                missing.push((item.clone(), target.item.clone(), target.source.clone()));
            }
        }
    }
    missing
}

fn parse(text: &str, path: &Path) -> Result<Relations> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        #[serde(default)]
        relations: BTreeMap<String, Entry>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Entry {
        #[serde(default)]
        requires: Vec<Written>,
        #[serde(default)]
        recommends: Vec<Written>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Written {
        item: ItemRef,
        id: Option<String>,
        source: Option<String>,
    }
    let invalid = |message: String| Error::Parse { path: path.into(), message };
    let id = |text: &str| ItemId::from_text(text).ok_or_else(|| invalid(format!("invalid Item ID {text:?}")));
    let file: File = toml::from_str(text).map_err(|e| invalid(e.to_string()))?;
    let mut found = BTreeMap::new();
    for (key, entry) in file.relations {
        let mut targets: Vec<Target> = Vec::new();
        let written = entry.requires.into_iter().map(|w| (RelationKind::Requires, w));
        for (kind, w) in written.chain(entry.recommends.into_iter().map(|w| (RelationKind::Recommends, w))) {
            if !matches!(w.item, ItemRef::Skill(_) | ItemRef::Rule(_)) {
                return Err(invalid(format!("`{}` is no Skill or Rule", w.item)));
            }
            let target = Target { kind, item: w.item, id: w.id.as_deref().map(id).transpose()?, source: w.source };
            // A merge of two Machines' edits can name one twice: the first, and so the stronger, counts.
            if !targets.iter().any(|t| t.item == target.item && t.id == target.id) {
                targets.push(target);
            }
        }
        if found.insert(id(&key)?, targets).is_some() {
            return Err(invalid(format!("the Item ID {:?} is there twice", key.trim())));
        }
    }
    Ok(Relations(found))
}

/// Changes what an item declares, as a Draft change, while the caller holds
/// the EngineLock. The item needs an Item ID.
pub fn edit(repo: &Repo, edit: &EditRelations) -> Result<()> {
    let items = repo.item_ids()?;
    let item = &edit.item;
    let found = items.iter().find(|(found, _)| found == item);
    let (_, id) = found.ok_or_else(|| Error::Invalid(format!("no Skill or Rule `{item}` in the repo")))?;
    let id = id.as_ref().ok_or_else(|| {
        Error::Invalid(format!(
            "`{item}` has no Item ID yet; a sync gives one to every Skill, Rule and Import in sk1ll.toml"
        ))
    })?;
    write(repo, |all| {
        let mut targets = all.of(id).to_vec();
        let same = |target: &Target, named: &ItemRef| match find(&items, target) {
            Some((now, _)) => now == named,
            None => target.item == *named,
        };
        // One in both lists is set.
        targets.retain(|target| !edit.remove.iter().any(|named| same(target, named)));
        for set in &edit.set {
            let mut new = declared(&items, set)?;
            if new.item == *item {
                return Err(Error::Invalid(format!("`{item}` can't require or recommend itself")));
            }
            let at = targets.iter().position(|target| same(target, &new.item)).unwrap_or(targets.len());
            if let Some(before) = targets.get(at)
                && new.id.is_none()
            {
                // It keeps where to get it, and an ID that a restore brings back.
                new.source = new.source.or_else(|| before.source.clone());
                new.id = before.id.clone();
            }
            targets.retain(|target| !same(target, &new.item));
            targets.insert(at, new);
        }
        Ok(BTreeMap::from([(id.clone(), targets)]))
    })
}

/// Before `item` gets another name: gives the targets that only name it its
/// Item ID, so that the relations stay with it.
pub fn keep_for_rename(repo: &Repo, item: &ItemRef) -> Result<()> {
    let id = repo.item_ids()?.into_iter().find(|(found, _)| found == item).and_then(|(_, id)| id);
    let Some(id) = id else { return Ok(()) };
    let by_name = |target: &Target| target.id.is_none() && target.item == *item;
    if !Relations::load(repo.root())?.0.values().flatten().any(by_name) {
        return Ok(());
    }
    write(repo, |all| {
        let mut changed = BTreeMap::new();
        for (owner, targets) in all.0.iter().filter(|(_, targets)| targets.iter().any(by_name)) {
            let mut targets = targets.clone();
            for target in targets.iter_mut().filter(|target| by_name(target)) {
                (target.id, target.source) = (Some(id.clone()), None);
            }
            changed.insert(owner.clone(), targets);
        }
        Ok(changed)
    })
}

/// A target as it is written: by Item ID if the repo has it.
fn declared(items: &Inventory, set: &SetRelation) -> Result<Target> {
    let SetRelation { target, kind, source } = set;
    if !matches!(target, ItemRef::Skill(_) | ItemRef::Rule(_)) {
        return Err(Error::Invalid(format!("`{target}` is no Skill or Rule")));
    }
    if let Some((item, id)) = items.iter().find(|(item, _)| item == target) {
        return Ok(Target { kind: *kind, item: item.clone(), id: id.clone(), source: None });
    }
    crate::imports::validate_name(target.name())?;
    let source = source.as_deref().map(str::trim).filter(|source| !source.is_empty());
    if let Some(source) = source {
        crate::source::parse_link(source)?;
        if source.chars().count() > MAX_SOURCE {
            return Err(Error::Invalid(format!("a source has at most {MAX_SOURCE} characters")));
        }
    }
    Ok(Target { kind: *kind, item: target.clone(), id: None, source: source.map(Into::into) })
}

/// Replaces the entries `change` answers. A file that doesn't parse is left
/// alone, and so are its comments and the other entries.
fn write(repo: &Repo, change: impl FnOnce(&Relations) -> Result<BTreeMap<ItemId, Vec<Target>>>) -> Result<()> {
    repo.require_no_pending_pull()?;
    let path = repo.root().join(RELATIONS_FILE);
    let original = read_text(&path, false)?;
    let mut text = original.clone().unwrap_or_else(|| HEADER.into());
    let all = parse(&text, &path)?;
    let mut changed = false;
    for (id, targets) in change(&all)? {
        if all.of(&id) != targets {
            text = with_entry(&text, &path, &id, &targets)?;
            changed = true;
        }
    }
    if !changed {
        return Ok(());
    }
    let staged = Staged::write(&path, text.as_bytes(), existing_mode(&path))?;
    if read_text(&path, false)? != original {
        return Err(Error::Changed(format!("{RELATIONS_FILE} changed while it was edited; try again")));
    }
    staged.replace()
}

fn with_entry(text: &str, path: &Path, id: &ItemId, targets: &[Target]) -> Result<String> {
    let invalid = |message: String| Error::Parse { path: path.into(), message };
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| invalid(e.to_string()))?;
    // Without an entry, the comments are what ends the document, and a new
    // one would go above them.
    let head = match doc.is_empty() {
        true => doc.trailing().as_str().unwrap_or_default().to_string(),
        false => String::new(),
    };
    if !head.is_empty() {
        doc.set_trailing("");
    }
    let table = doc
        .entry("relations")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_like_mut()
        .ok_or_else(|| invalid("`relations` must be a table".into()))?;
    // The file may spell the ID with the spaces an Item ID is trimmed of.
    let key = table.iter().map(|(key, _)| key.to_string()).find(|key| ItemId::from_text(key).as_ref() == Some(id));
    let key = key.unwrap_or_else(|| id.to_string());
    if targets.is_empty() {
        table.remove(&key);
        let rest = doc.to_string();
        // What heads the file is no comment of the first entry, though it
        // goes with it: everything up to the last blank line before it.
        let comments: usize =
            text.split_inclusive('\n').take_while(|l| l.trim().is_empty() || l.starts_with('#')).map(str::len).sum();
        let head = text[..comments].rfind("\n\n").map_or("", |end| &text[..end + 2]);
        return Ok(if rest.starts_with(head) { rest } else { format!("{head}{}", rest.trim_start_matches('\n')) });
    }
    if !table.contains_key(&key) {
        table.insert(&key, Item::Table(Table::new()));
    }
    let entry = table
        .get_mut(&key)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| invalid(format!("the entry {key:?} must be a table")))?;
    for (kind, key) in KINDS {
        let wanted: Vec<&Target> = targets.iter().filter(|target| target.kind == kind).collect();
        if wanted.is_empty() {
            entry.remove(key);
            continue;
        }
        let before = entry.get(key).and_then(Item::as_array).cloned().unwrap_or_default();
        // One per line, so that two Machines' additions read well in a
        // merge. What stays keeps its line and the comments above it.
        let mut list = Array::new();
        for target in wanted {
            let kept = before.iter().find(|value| is(value, target)).cloned();
            list.push_formatted(kept.unwrap_or_else(|| {
                let mut value = Value::from(inline(target));
                value.decor_mut().set_prefix("\n  ");
                value
            }));
        }
        let trailing = before.trailing().as_str().filter(|text| text.contains('\n')).unwrap_or("\n").to_string();
        list.set_trailing(trailing);
        list.set_trailing_comma(true);
        entry.insert(key, toml_edit::value(list));
    }
    Ok(format!("{head}{}", doc.to_string().trim_start_matches(|c| c == '\n' && !head.is_empty())))
}

fn inline(target: &Target) -> InlineTable {
    let mut table = InlineTable::new();
    table.insert("item", target.item.to_string().into());
    if let Some(id) = &target.id {
        table.insert("id", id.to_string().into());
    }
    if let Some(source) = &target.source {
        table.insert("source", source.into());
    }
    table
}

/// Whether the file's `value` says exactly `target`.
fn is(value: &Value, target: &Target) -> bool {
    let Some(table) = value.as_inline_table() else { return false };
    let text = |key: &str| table.get(key).and_then(Value::as_str);
    text("item") == Some(target.item.to_string().as_str())
        && text("id").and_then(ItemId::from_text) == target.id
        && text("source") == target.source.as_deref()
}
