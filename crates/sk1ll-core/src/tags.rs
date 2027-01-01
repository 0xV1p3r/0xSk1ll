//! User-managed tags of Skills, Imports and Rules, kept in `tags.toml` at
//! the root of the skills repo:
//!
//! ```toml
//! [tags]
//! 01JX4M0V6Q8Z2N5T7R9W3Y1K4P = ["docs", "writing"]
//! ```
//!
//! Keyed by Item ID, so tags follow an item through a rename, a fork and an
//! Import's updates, and nothing is written into the item itself (an
//! Import's files stay as vendored). An entry whose Item ID no item has is
//! inert and kept: restoring the deleted item brings its tags back.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::config_file::{Staged, existing_mode, read_text};
use crate::{Error, ItemId, ItemRef, Repo, Result};

pub const TAGS_FILE: &str = "tags.toml";

/// Adds and removes tags of one item. Changes, not the whole list, so two
/// clients editing one item don't undo each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditTags {
    /// `skill:<name>` (a personal Skill or an Import) or `rule:<name>`.
    pub item: ItemRef,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

/// An item's tags, sorted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemTags {
    pub item: ItemRef,
    pub tags: Vec<String>,
}

const HEADER: &str = "# Tags of the Skills, Imports and Rules in this repo, by Item ID.\n\n";
const MAX_CHARS: usize = 40;
const MAX_PER_ITEM: usize = 20;

/// A tag as it is stored: trimmed and lowercase.
pub fn normalize(tag: &str) -> Result<String> {
    let name = tag.trim().to_lowercase();
    if name.is_empty() || name.chars().count() > MAX_CHARS || name.contains(',') || name.chars().any(char::is_control) {
        return Err(Error::Invalid(format!(
            "invalid tag {tag:?}: use 1 to {MAX_CHARS} characters, without commas or control characters"
        )));
    }
    Ok(name)
}

/// Every item's tags, sorted. A missing file has none.
pub fn load(root: &Path) -> Result<BTreeMap<ItemId, Vec<String>>> {
    let path = root.join(TAGS_FILE);
    let Some(text) = read_text(&path, false)? else { return Ok(BTreeMap::new()) };
    parse(&text, &path)
}

fn parse(text: &str, path: &Path) -> Result<BTreeMap<ItemId, Vec<String>>> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        #[serde(default)]
        tags: BTreeMap<String, Vec<String>>,
    }
    let invalid = |message: String| Error::Parse { path: path.into(), message };
    let file: File = toml::from_str(text).map_err(|e| invalid(e.to_string()))?;
    let mut found = BTreeMap::new();
    for (key, tags) in file.tags {
        let id = ItemId::from_text(&key).ok_or_else(|| invalid(format!("invalid Item ID {key:?}")))?;
        let tags = tags.iter().map(|tag| normalize(tag)).collect::<Result<BTreeSet<_>>>();
        let tags = tags.map_err(|e| invalid(e.to_string()))?.into_iter().collect();
        // An ID is trimmed, so two keys can spell the same one.
        if found.insert(id, tags).is_some() {
            return Err(invalid(format!("the Item ID {:?} is there twice", key.trim())));
        }
    }
    Ok(found)
}

/// Edits an item's tags, as [`edit_many`] does several items'.
pub fn edit(repo: &Repo, edit: &EditTags) -> Result<ItemTags> {
    let items = std::slice::from_ref(&edit.item);
    let mut edited = edit_many(repo, items, &edit.add, &edit.remove)?;
    edited.pop().ok_or_else(|| Error::Invalid("no item was given".into()))
}

/// Adds and removes the same tags of each item, as one Draft change, while
/// the caller holds the EngineLock: all of them or, on an error, none. The
/// items need Item IDs. A file that doesn't parse is left alone, and so are
/// its comments and the other items' entries.
pub fn edit_many(repo: &Repo, items: &[ItemRef], add: &[String], remove: &[String]) -> Result<Vec<ItemTags>> {
    repo.require_no_pending_pull()?;
    let add = add.iter().map(|tag| normalize(tag)).collect::<Result<Vec<_>>>()?;
    // What is removed may be a spelling `normalize` refuses: it isn't there.
    let remove: Vec<String> = remove.iter().map(|tag| tag.trim().to_lowercase()).collect();
    let inventory = repo.item_ids()?;
    let path = repo.root().join(TAGS_FILE);
    let original = read_text(&path, false)?;
    let mut text = original.clone().unwrap_or_else(|| HEADER.to_string());
    let mut all = parse(&text, &path)?;

    let mut changed = false;
    let mut edited = Vec::new();
    for item in items {
        let id = crate::collections::item_id(&inventory, item)?;
        let before = all.remove(&id).unwrap_or_default();
        let mut tags: BTreeSet<String> = before.iter().filter(|tag| !remove.contains(tag)).cloned().collect();
        tags.extend(add.iter().cloned());
        if tags.len() > MAX_PER_ITEM && tags.len() > before.len() {
            return Err(Error::Invalid(format!(
                "an item can have at most {MAX_PER_ITEM} tags; `{item}` would have {}",
                tags.len()
            )));
        }
        let tags: Vec<String> = tags.into_iter().collect();
        if tags != before {
            text = with_tags(&text, &path, &id, &tags)?;
            changed = true;
        }
        all.insert(id, tags.clone());
        edited.push(ItemTags { item: item.clone(), tags });
    }
    if changed {
        let staged = Staged::write(&path, text.as_bytes(), existing_mode(&path))?;
        if read_text(&path, false)? != original {
            return Err(Error::Changed(format!("{TAGS_FILE} changed while it was edited; try again")));
        }
        staged.replace()?;
    }
    Ok(edited)
}

fn with_tags(text: &str, path: &Path, id: &ItemId, tags: &[String]) -> Result<String> {
    let invalid = |message: String| Error::Parse { path: path.into(), message };
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| invalid(e.to_string()))?;
    let table = doc
        .entry("tags")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| invalid("`tags` must be a table".into()))?;
    // The file may spell the ID with the spaces an Item ID is trimmed of.
    let key = table.iter().map(|(key, _)| key.to_string()).find(|key| ItemId::from_text(key).as_ref() == Some(id));
    let key = key.unwrap_or_else(|| id.to_string());
    if tags.is_empty() {
        table.remove(&key);
    } else {
        table.insert(&key, value(tags.iter().collect::<Array>()));
    }
    Ok(doc.to_string())
}
