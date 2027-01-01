//! Collections: named groups of Skills, Imports and Rules, kept in
//! `collections.toml` at the root of the skills repo ([ADR 0018]):
//!
//! ```toml
//! [collections.01JX4M0V6Q8Z2N5T7R9W3Y1K4P]
//! name = "Rust development"
//! description = "What every Rust project needs"
//! items = ["01JX4M0V6Q8Z2N5T7R9W3Y1K4Q"]
//! ```
//!
//! A collection has an ID of its own, and holds its items by Item ID, so
//! neither a rename of it nor of an item changes what it holds or where it
//! is on. An Item ID that no item has is inert and kept: restoring the
//! deleted item makes it a member again.
//!
//! The repo says what is in a collection; which Harness it is on in is
//! machine-local, in the Assignment
//! ([`HarnessAssignment::collections`]). What an item gets from both is
//! decided in one place, [`Collections::resolve`].
//!
//! [ADR 0018]: ../../../docs/adr/0018-collections-are-shared-their-activation-is-not.md
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::config_file::{Staged, existing_mode, read_text};
use crate::{Assignment, Error, HarnessAssignment, ItemId, ItemRef, Repo, Result, ToggleKind};

pub const COLLECTIONS_FILE: &str = "collections.toml";

const HEADER: &str = "# Collections of the Skills, Imports and Rules in this repo, by Item ID.\n\n";
const MAX_NAME: usize = 60;
const MAX_DESCRIPTION: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    pub id: ItemId,
    pub name: String,
    pub description: Option<String>,
    /// Its members, whether or not the repo has them now.
    pub items: BTreeSet<ItemId>,
}

/// Every collection of a repo, by ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Collections(BTreeMap<ItemId, Collection>);

/// What decides whether an item is on in a Harness, the strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decided {
    /// The item's own toggle.
    Toggle,
    /// The collections it is in that are set there: on if any of them is on.
    Collection,
    /// The Harness's default.
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved {
    pub enabled: bool,
    pub by: Decided,
}

/// A new collection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateCollection {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub items: Vec<ItemRef>,
}

/// Changes, not the whole list, so two clients editing one collection don't
/// undo each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditCollection {
    pub id: ItemId,
    /// `None`: it stays.
    #[serde(default)]
    pub name: Option<String>,
    /// `None`: it stays; empty: it has none.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub add: Vec<ItemRef>,
    #[serde(default)]
    pub remove: Vec<ItemRef>,
    /// Members no item has any more, which have no name to remove them by.
    #[serde(default)]
    pub remove_ids: Vec<ItemId>,
}

impl EditCollection {
    pub fn new(id: ItemId) -> Self {
        Self { id, name: None, description: None, add: Vec::new(), remove: Vec::new(), remove_ids: Vec::new() }
    }
}

/// A collection's setting in one Harness that differs between two Assignments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionChange {
    pub id: ItemId,
    /// The name it has in the repo now. `None`: the repo has no such collection.
    pub name: Option<String>,
    /// On or off; `None`: it decided nothing in the Harness.
    pub before: Option<bool>,
    pub after: Option<bool>,
}

/// The one of `all`, each with its ID and name, that `wanted` means: an ID, or
/// a name in any case if only one has it. Two can share a name after a merge,
/// and then only an ID will do.
pub fn find<'a, T>(all: impl IntoIterator<Item = (&'a ItemId, &'a str, T)>, wanted: &str) -> Result<T> {
    let wanted = wanted.trim();
    let folded = wanted.to_lowercase();
    let mut named = Vec::new();
    for (id, name, value) in all {
        if id.to_string() == wanted {
            return Ok(value);
        }
        if name.trim().to_lowercase() == folded {
            named.push((id, name, value));
        }
    }
    match named.len() {
        0 => Err(Error::Invalid(format!("no collection `{wanted}`"))),
        1 => Ok(named.remove(0).2),
        n => {
            let all: Vec<String> = named.iter().map(|(id, name, _)| format!("{id} ({name})")).collect();
            Err(Error::Invalid(format!(
                "{n} collections are named `{wanted}`; say which by its ID: {}",
                all.join(", ")
            )))
        }
    }
}

/// The repo's items with their IDs ([`Repo::item_ids`]).
pub type Inventory = [(ItemRef, Option<ItemId>)];

impl Collections {
    /// Every collection of the repo at `root`. A missing file has none.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(COLLECTIONS_FILE);
        match read_text(&path, false)? {
            Some(text) => parse(&text, &path),
            None => Ok(Self::default()),
        }
    }

    /// The collections `assignment` needs to be resolved. If it sets none, a
    /// file that doesn't parse is no obstacle. If it does, it is one: taking
    /// the file for empty would take the members out of the Harnesses.
    pub fn for_assignment(root: &Path, assignment: &Assignment) -> Result<Self> {
        match assignment.harnesses.values().any(|h| !h.collections.is_empty()) {
            true => Self::load(root),
            false => Ok(Self::default()),
        }
    }

    pub fn get(&self, id: &ItemId) -> Option<&Collection> {
        self.0.get(id)
    }

    /// The collections whose setting differs between two entries of one Harness.
    pub fn changes(&self, before: &HarnessAssignment, after: &HarnessAssignment) -> Vec<CollectionChange> {
        let set: BTreeSet<_> = before.collections.keys().chain(after.collections.keys()).collect();
        set.into_iter()
            .map(|id| CollectionChange {
                id: id.clone(),
                name: self.get(id).map(|c| c.name.clone()),
                before: before.collections.get(id).copied(),
                after: after.collections.get(id).copied(),
            })
            .filter(|c| c.before != c.after)
            .collect()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Collection> {
        self.0.values()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The collections that hold `item`.
    pub fn of<'a>(&'a self, item: &'a ItemId) -> impl Iterator<Item = &'a Collection> {
        self.iter().filter(move |c| c.items.contains(item))
    }

    /// The collections of `item` that are set in `harness`, each with
    /// whether it is on there; those that are on first.
    pub fn set_in<'a>(&'a self, harness: &HarnessAssignment, item: &'a ItemId) -> Vec<(&'a Collection, bool)> {
        let mut set: Vec<_> = self.of(item).filter_map(|c| Some((c, *harness.collections.get(&c.id)?))).collect();
        set.sort_by_key(|(_, on)| !on);
        set
    }

    /// Whether an item is on in `harness`, and what decides it:
    ///
    /// 1. its own toggle;
    /// 2. the collections it is in that are set there: on if any is on, off
    ///    if all of them are off;
    /// 3. the Harness's default for its kind.
    ///
    /// An item without an Item ID yet follows the default.
    pub fn resolve(&self, harness: &HarnessAssignment, rule: bool, item: Option<&ItemId>) -> Resolved {
        let (kind, default) = match rule {
            true => (ToggleKind::Rule, harness.new_rules_default),
            false => (ToggleKind::Skill, harness.new_skills_default),
        };
        if let Some(enabled) = harness.value(kind, item) {
            return Resolved { enabled, by: Decided::Toggle };
        }
        let set = item.filter(|_| !harness.collections.is_empty()).map(|id| self.set_in(harness, id));
        match set.as_deref().and_then(|set| set.first()) {
            Some((_, on)) => Resolved { enabled: *on, by: Decided::Collection },
            None => Resolved { enabled: default, by: Decided::Default },
        }
    }

    /// These with `collection` added or replaced, to see what that would do.
    pub fn with(&self, collection: Collection) -> Self {
        let mut all = self.clone();
        all.0.insert(collection.id.clone(), collection);
        all
    }

    /// These without one, to see what that would do.
    pub fn without(&self, id: &ItemId) -> Self {
        let mut all = self.clone();
        all.0.remove(id);
        all
    }

    /// What `edit` makes of its collection. Writes nothing.
    pub fn edited(&self, items: &Inventory, edit: &EditCollection) -> Result<Collection> {
        let mut collection = self.0.get(&edit.id).cloned().ok_or_else(|| unknown(&edit.id))?;
        if let Some(name) = &edit.name {
            collection.name = self.free_name(name, Some(&edit.id))?;
        }
        if let Some(text) = &edit.description {
            collection.description = description(text)?;
        }
        // An item of both lists is added.
        for item in &edit.remove {
            collection.items.remove(&item_id(items, item)?);
        }
        for id in &edit.remove_ids {
            collection.items.remove(id);
        }
        for item in &edit.add {
            collection.items.insert(item_id(items, item)?);
        }
        Ok(collection)
    }

    /// `name` as it is stored, if no other collection has it in any case.
    fn free_name(&self, name: &str, own: Option<&ItemId>) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(Error::Invalid(format!(
                "invalid collection name {name:?}: use 1 to {MAX_NAME} characters, without control characters"
            )));
        }
        let folded = name.to_lowercase();
        if let Some(other) = self.iter().find(|c| Some(&c.id) != own && c.name.to_lowercase() == folded) {
            return Err(Error::Invalid(format!("there is a collection named `{}` already", other.name)));
        }
        Ok(name.to_string())
    }
}

fn unknown(id: &ItemId) -> Error {
    Error::Invalid(format!("no collection with the ID `{id}`"))
}

fn description(text: &str) -> Result<Option<String>> {
    let text = text.trim();
    if text.chars().count() > MAX_DESCRIPTION || text.chars().any(|c| c.is_control() && c != '\n') {
        return Err(Error::Invalid(format!(
            "a collection's description has at most {MAX_DESCRIPTION} characters, and no control characters"
        )));
    }
    Ok((!text.is_empty()).then(|| text.to_string()))
}

/// The Item ID of an item a client named.
pub(crate) fn item_id(items: &Inventory, item: &ItemRef) -> Result<ItemId> {
    let found = items.iter().find(|(found, _)| found == item);
    let (_, id) = found.ok_or_else(|| Error::Invalid(format!("no Skill or Rule `{item}` in the repo")))?;
    id.clone().ok_or_else(|| {
        Error::Invalid(format!(
            "`{item}` has no Item ID yet; a sync gives one to every Skill, Rule and Import in sk1ll.toml"
        ))
    })
}

fn parse(text: &str, path: &Path) -> Result<Collections> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        #[serde(default)]
        collections: BTreeMap<String, Written>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Written {
        name: String,
        description: Option<String>,
        #[serde(default)]
        items: Vec<String>,
    }
    let invalid = |message: String| Error::Parse { path: path.into(), message };
    let id = |text: &str| ItemId::from_text(text).ok_or_else(|| invalid(format!("invalid ID {text:?}")));
    let file: File = toml::from_str(text).map_err(|e| invalid(e.to_string()))?;
    let mut found = BTreeMap::new();
    for (key, Written { name, description, items }) in file.collections {
        let collection = Collection {
            id: id(&key)?,
            name,
            description,
            items: items.iter().map(|item| id(item)).collect::<Result<_>>()?,
        };
        if found.insert(collection.id.clone(), collection).is_some() {
            return Err(invalid(format!("the collection {:?} is there twice", key.trim())));
        }
    }
    Ok(Collections(found))
}

/// Adds a collection as a Draft change, while the caller holds the
/// EngineLock. Its items need Item IDs.
pub fn create(repo: &Repo, new: &CreateCollection) -> Result<Collection> {
    let items = repo.item_ids()?;
    write(repo, |all| {
        let collection = Collection {
            id: ItemId::generate(),
            name: all.free_name(&new.name, None)?,
            description: new.description.as_deref().map_or(Ok(None), description)?,
            items: new.items.iter().map(|item| item_id(&items, item)).collect::<Result<_>>()?,
        };
        Ok((collection.id.clone(), Some(collection)))
    })?
    .ok_or_else(|| Error::Invalid("the collection was not written".into()))
}

/// Changes one collection, as [`create`] adds one.
pub fn edit(repo: &Repo, edit: &EditCollection) -> Result<Collection> {
    let items = repo.item_ids()?;
    write(repo, |all| Ok((edit.id.clone(), Some(all.edited(&items, edit)?))))?.ok_or_else(|| unknown(&edit.id))
}

/// Deletes a collection, and none of its items. Where it is on stays in the
/// Assignment, inert, as the toggles of a deleted item do.
pub fn delete(repo: &Repo, id: &ItemId) -> Result<()> {
    write(repo, |all| all.get(id).map(|_| (id.clone(), None)).ok_or_else(|| unknown(id))).map(drop)
}

/// Replaces one entry of the file. One that doesn't parse is left alone, and
/// so are its comments and the other entries.
fn write(
    repo: &Repo,
    change: impl FnOnce(&Collections) -> Result<(ItemId, Option<Collection>)>,
) -> Result<Option<Collection>> {
    repo.require_no_pending_pull()?;
    let path = repo.root().join(COLLECTIONS_FILE);
    let original = read_text(&path, false)?;
    let text = original.as_deref().unwrap_or(HEADER);
    let all = parse(text, &path)?;
    let (id, collection) = change(&all)?;
    if all.get(&id) == collection.as_ref() {
        return Ok(collection);
    }
    let updated = with_entry(text, &path, &id, collection.as_ref())?;
    let staged = Staged::write(&path, updated.as_bytes(), existing_mode(&path))?;
    if read_text(&path, false)? != original {
        return Err(Error::Changed(format!("{COLLECTIONS_FILE} changed while it was edited; try again")));
    }
    staged.replace()?;
    Ok(collection)
}

fn with_entry(text: &str, path: &Path, id: &ItemId, collection: Option<&Collection>) -> Result<String> {
    let invalid = |message: String| Error::Parse { path: path.into(), message };
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| invalid(e.to_string()))?;
    // Without a collection, the comments are what ends the document, and a
    // new one would go above them.
    let head = match doc.is_empty() {
        true => doc.trailing().as_str().unwrap_or_default().to_string(),
        false => String::new(),
    };
    if !head.is_empty() {
        doc.set_trailing("");
    }
    let table = doc
        .entry("collections")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_like_mut()
        .ok_or_else(|| invalid("`collections` must be a table".into()))?;
    // The file may spell the ID with the spaces an ID is trimmed of.
    let key = table.iter().map(|(key, _)| key.to_string()).find(|key| ItemId::from_text(key).as_ref() == Some(id));
    let key = key.unwrap_or_else(|| id.to_string());
    let Some(Collection { id: _, name, description, items }) = collection else {
        table.remove(&key);
        let rest = doc.to_string();
        // What heads the file is no comment of the first collection, though
        // it goes with it: everything up to the last blank line before it.
        let comments: usize =
            text.split_inclusive('\n').take_while(|l| l.trim().is_empty() || l.starts_with('#')).map(str::len).sum();
        let head = text[..comments].rfind("\n\n").map_or("", |end| &text[..end + 2]);
        return Ok(if rest.starts_with(head) { rest } else { format!("{head}{}", rest.trim_start_matches('\n')) });
    };
    if !table.contains_key(&key) {
        table.insert(&key, Item::Table(Table::new()));
    }
    let entry = table
        .get_mut(&key)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| invalid(format!("the collection {key:?} must be a table")))?;
    entry.insert("name", value(name));
    match description {
        Some(text) => drop(entry.insert("description", value(text))),
        None => drop(entry.remove("description")),
    }
    // One per line, so that two Machines' additions read well in a merge.
    let mut list = Array::new();
    for item in items {
        let mut item = toml_edit::Value::from(item.to_string());
        item.decor_mut().set_prefix("\n  ");
        list.push_formatted(item);
    }
    if !items.is_empty() {
        list.set_trailing("\n");
        list.set_trailing_comma(true);
    }
    entry.insert("items", value(list));
    Ok(format!("{head}{}", doc.to_string().trim_start_matches(|c| c == '\n' && !head.is_empty())))
}
