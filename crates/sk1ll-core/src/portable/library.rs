//! The `[library]` part of the document: favorites, pins and saved searches.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use toml_edit::{Array, ArrayOfTables, InlineTable, Item, Table, Value, value};

use super::check_text;
use crate::library::{Library, LibraryFilters, SavedSearch};
use crate::{Error, ItemId, Result};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Written {
    #[serde(default)]
    favorites: Vec<Mark>,
    #[serde(default)]
    pins: Vec<Mark>,
    #[serde(default)]
    searches: Vec<SavedSearch>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    /// For the reader only.
    name: Option<String>,
    id: String,
}

impl Written {
    pub(super) fn read(self, names: &mut BTreeMap<ItemId, String>) -> Result<Library> {
        let mut ids = |marks: Vec<Mark>| -> Result<Vec<ItemId>> {
            marks
                .into_iter()
                .map(|Mark { name, id }| {
                    check_text("Item ID", &id)?;
                    let id = ItemId::from_text(&id)
                        .filter(|parsed| parsed.to_string() == id)
                        .ok_or_else(|| Error::Invalid(format!("invalid Item ID `{id}` in the Library's marks")))?;
                    if let Some(name) = name {
                        check_text("item name", &name)?;
                        names.insert(id.clone(), name);
                    }
                    Ok(id)
                })
                .collect()
        };
        let favorites: BTreeSet<ItemId> = ids(self.favorites)?.into_iter().collect();
        let pins = ids(self.pins)?;
        for search in &self.searches {
            let filters = [&search.filters.tag, &search.filters.harness];
            for text in [&search.name, &search.search].into_iter().chain(filters.into_iter().flatten()) {
                check_text("saved search", text)?;
            }
        }
        Library { favorites, pins, searches: self.searches }.checked()
    }
}

pub(super) fn table(library: &Library, names: &BTreeMap<ItemId, String>) -> Table {
    let Library { favorites, pins, searches } = library;
    let mut table = Table::new();
    table["favorites"] = value(marks(favorites, names));
    table["pins"] = value(marks(pins, names));
    let mut written = ArrayOfTables::new();
    for SavedSearch { name, search, filters } in searches {
        let mut table = Table::new();
        table["name"] = value(name);
        if !search.is_empty() {
            table["search"] = value(search);
        }
        let filters = inline(filters);
        if !filters.is_empty() {
            table["filters"] = value(filters);
        }
        written.push(table);
    }
    if !written.is_empty() {
        table["searches"] = Item::ArrayOfTables(written);
    }
    table
}

/// One mark per line.
fn marks<'a>(ids: impl IntoIterator<Item = &'a ItemId>, names: &BTreeMap<ItemId, String>) -> Array {
    let mut out = Array::new();
    for id in ids {
        let mut mark = InlineTable::new();
        if let Some(name) = names.get(id) {
            mark.insert("name", name.into());
        }
        mark.insert("id", id.to_string().into());
        let mut mark = Value::from(mark);
        mark.decor_mut().set_prefix("\n  ");
        out.push_formatted(mark);
    }
    if !out.is_empty() {
        out.set_trailing("\n");
        out.set_trailing_comma(true);
    }
    out
}

/// The filters that are set, each under its name in the local API.
fn inline(filters: &LibraryFilters) -> InlineTable {
    let json = serde_json::to_value(filters).expect("serializing filters");
    let mut out = InlineTable::new();
    for (key, set) in json.as_object().into_iter().flatten() {
        let set: Value = match set {
            serde_json::Value::Bool(on) => (*on).into(),
            serde_json::Value::Number(number) => number.as_i64().unwrap_or_default().into(),
            other => other.as_str().unwrap_or_default().into(),
        };
        out.insert(key, set);
    }
    out
}
