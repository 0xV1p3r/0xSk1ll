//! This Machine's marks on the Library, and when its items last changed
//! (`/library`).

use serde::{Deserialize, Serialize};

use sk1ll_core::ItemId;
pub use sk1ll_core::history::{ChangedSource, ItemChanged};
pub use sk1ll_core::library::{
    EditLibrary, LibraryFilters, LibraryPlacement, LibraryRestore, MovePin, RestoredMark, SavedSearch,
};

/// `GET /library`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryView {
    #[serde(flatten)]
    pub marks: LibraryMarks,
    /// One for each Skill, Import and Rule.
    pub changed: Vec<ItemChanged>,
    /// Why the history can't be read: `changed` is empty then.
    pub changed_problem: Option<String>,
    /// Why the last sync failed. Where the status's report says items are is
    /// out of date then.
    pub sync_error: Option<String>,
}

/// The marks, and the answer to each change of them. An Item ID no item has
/// is kept: restoring the item brings its marks back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryMarks {
    pub favorites: Vec<ItemId>,
    /// In the order the Library shows them.
    pub pins: Vec<ItemId>,
    /// By name.
    pub searches: Vec<SavedSearch>,
    /// Why the file can't be read. There are no marks then, and the next
    /// change keeps the file under another name.
    pub problem: Option<String>,
}

/// `POST /library/searches`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSearch {
    pub search: SavedSearch,
    /// Also if the name is taken, which is 409 otherwise.
    #[serde(default)]
    pub replace: bool,
}

/// `POST /library/searches/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSearch {
    pub name: String,
}
