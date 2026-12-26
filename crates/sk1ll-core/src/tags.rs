//! User-managed tags of Skills, Imports and Rules, kept in `tags.toml` at
//! the root of the skills repo.
use serde::{Deserialize, Serialize};

use crate::{ItemRef, Repo, Result};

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

/// Edits an item's tags as a Draft change, while the caller holds the EngineLock.
pub fn edit(_repo: &Repo, _edit: &EditTags) -> Result<ItemTags> {
    Err(crate::Error::Invalid("not implemented".into()))
}
