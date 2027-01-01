//! Collections of the skills repo (`/collections`).

use serde::{Deserialize, Serialize};

use super::{AssignedItem, ItemRef};
use sk1ll_core::ItemId;
pub use sk1ll_core::collections::{CreateCollection, EditCollection};

/// A collection with its members named, and the answer to creating or editing
/// one. Where it is on is in the Assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionView {
    pub id: ItemId,
    pub name: String,
    pub description: Option<String>,
    /// By name; those no item has now come last, with `item: null`.
    pub items: Vec<AssignedItem>,
}

/// `GET /collections`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionsView {
    /// By name.
    pub collections: Vec<CollectionView>,
    /// Why `collections.toml` can't be read. None are shown then, and if the
    /// Assignment has any set, sync waits until it can be.
    pub problem: Option<String>,
}

/// `POST /collections/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteCollection {
    pub id: ItemId,
}

/// `POST /items/tags/bulk`: the same tags added to, and removed from, each
/// item, all or nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditTagsOfMany {
    pub items: Vec<ItemRef>,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}
