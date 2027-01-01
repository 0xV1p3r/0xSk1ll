//! A Machine's own marks on the Library: favorites, pins and saved searches
//! ([ADR 0020]). They say how one user looks at the repo on one Machine, so
//! they are in a file of the engine's beside the Assignment, never in git.
//!
//! Favorites and pins go by Item ID, so a rename keeps them. An Item ID no
//! item has is inert and kept: restoring the deleted item brings its marks
//! back. Changes come as changes ([`EditLibrary`]), not as whole lists, so
//! two windows don't undo each other.
//!
//! [`placement`] is the one place that decides what the Library says about
//! where an item is on this Machine.
//!
//! [ADR 0020]: ../../../docs/adr/0020-library-marks-are-machine-local.md

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::content::ContentType;
use crate::{Error, ItemId, ItemRef, Result};

const VERSION: u64 = 1;
/// The longest name of a saved search, and the longest text in one.
const MAX_NAME: usize = 60;
const MAX_TEXT: usize = 1000;
const MAX_SEARCHES: usize = 200;
/// How many items may be marked: far more than a repo has.
const MAX_MARKS: usize = 10_000;
/// The longest time [`LibraryFilters::changed_days`] goes back.
pub const MAX_DAYS: u32 = 36_500;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub favorites: BTreeSet<ItemId>,
    /// In the order the Library shows them, before all else.
    pub pins: Vec<ItemId>,
    /// By name.
    pub searches: Vec<SavedSearch>,
}

/// A search of the Library under a name no other has, in any case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSearch {
    pub name: String,
    /// The words to look for; may be empty.
    #[serde(default)]
    pub search: String,
    #[serde(default)]
    pub filters: LibraryFilters,
}

/// What of the Library to show: an item passes all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LibraryFilters {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<ContentType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// On in this Harness of this Machine, or found there if Unmanaged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// In the collection with this ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection: Option<ItemId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<LibraryPlacement>,
    /// Changed in the last so many days.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_days: Option<u32>,
    #[serde(skip_serializing_if = "is_false")]
    pub favorite: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// It has findings of any severity.
    #[serde(skip_serializing_if = "is_false")]
    pub findings: bool,
    /// It has findings that are errors, such as a required item that is missing.
    #[serde(skip_serializing_if = "is_false")]
    pub broken: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// Where an item of the repo is on this Machine, as far as is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryPlacement {
    /// On in no Harness of this Machine.
    Unassigned,
    /// On in a Harness that doesn't have it, which a successful sync found.
    Unplaced,
    /// On, and nothing says whether it is there.
    Unknown,
    /// In every Harness it is on in.
    Placed,
}

/// What this Machine's report says about one item.
#[derive(Debug, Clone, Copy, Default)]
pub struct Reported<'a> {
    /// The last sync failed, so the report is of one before it.
    pub stale: bool,
    /// The report lists every item of the repo.
    pub complete: bool,
    /// The Harnesses that have it; `None`: the report doesn't say.
    pub placed_in: Option<&'a [String]>,
}

/// The placement of an item that is on in the Harnesses `on`. What isn't
/// known never counts as absent.
pub fn placement(on: &[String], reported: Reported<'_>) -> LibraryPlacement {
    let Reported { stale, complete, placed_in } = reported;
    match placed_in {
        _ if on.is_empty() => LibraryPlacement::Unassigned,
        Some(placed) if !stale && complete => match on.iter().all(|harness| placed.contains(harness)) {
            true => LibraryPlacement::Placed,
            false => LibraryPlacement::Unplaced,
        },
        _ => LibraryPlacement::Unknown,
    }
}

/// Changes to the marks. An item of both lists gets the mark.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditLibrary {
    #[serde(default)]
    pub favorite: Vec<ItemId>,
    #[serde(default)]
    pub unfavorite: Vec<ItemId>,
    /// Pinned after those that are; one that is pinned stays where it is.
    #[serde(default)]
    pub pin: Vec<ItemId>,
    #[serde(default)]
    pub unpin: Vec<ItemId>,
    #[serde(default)]
    pub move_pin: Option<MovePin>,
}

/// Puts a pinned item before another one, or last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovePin {
    pub id: ItemId,
    #[serde(default)]
    pub before: Option<ItemId>,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u64,
    #[serde(flatten)]
    library: serde_json::Value,
}

impl Library {
    /// From the file's bytes; `Err` says why it can't be used.
    pub fn parse(bytes: &[u8]) -> std::result::Result<Self, String> {
        let file: File = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if file.version != VERSION {
            return Err("another version of sk1ll wrote it".into());
        }
        let library: Self = serde_json::from_value(file.library).map_err(|e| e.to_string())?;
        library.checked().map_err(|e| e.to_string())
    }

    /// The file's bytes.
    pub fn encode(&self) -> Vec<u8> {
        let library = serde_json::to_value(self).expect("serializing the Library's marks");
        let mut bytes =
            serde_json::to_vec_pretty(&File { version: VERSION, library }).expect("serializing the Library's marks");
        bytes.push(b'\n');
        bytes
    }

    /// This, if it is as the engine would have made it, each pin once.
    pub(crate) fn checked(mut self) -> Result<Self> {
        let mut seen = BTreeSet::new();
        self.pins.retain(|id| seen.insert(id.clone()));
        self.within_limits()?;
        for search in std::mem::take(&mut self.searches) {
            self.save_search(search, false)?;
        }
        Ok(self)
    }

    fn within_limits(&self) -> Result<()> {
        if self.favorites.len() > MAX_MARKS || self.pins.len() > MAX_MARKS {
            return Err(Error::Invalid(format!("at most {MAX_MARKS} items can be favorites, and as many pinned")));
        }
        Ok(())
    }

    /// This with `edit` made.
    pub fn edited(&self, edit: &EditLibrary) -> Result<Self> {
        let mut out = self.clone();
        out.favorites.retain(|id| !edit.unfavorite.contains(id));
        out.favorites.extend(edit.favorite.iter().cloned());
        out.pins.retain(|id| !edit.unpin.contains(id) || edit.pin.contains(id));
        for id in &edit.pin {
            if !out.pins.contains(id) {
                out.pins.push(id.clone());
            }
        }
        if let Some(MovePin { id, before }) = &edit.move_pin {
            let pinned = |id: &ItemId| out.pins.iter().position(|pin| pin == id);
            let unknown = || Error::Invalid("that item isn't pinned any more".into());
            let from = pinned(id).ok_or_else(unknown)?;
            before.as_ref().map(|before| pinned(before).ok_or_else(unknown)).transpose()?;
            if before.as_ref() != Some(id) {
                let pin = out.pins.remove(from);
                let to = before.as_ref().and_then(|before| out.pins.iter().position(|pin| pin == before));
                out.pins.insert(to.unwrap_or(out.pins.len()), pin);
            }
        }
        out.within_limits()?;
        Ok(out)
    }

    pub fn search(&self, name: &str) -> Option<&SavedSearch> {
        let folded = name.trim().to_lowercase();
        self.searches.iter().find(|s| s.name.to_lowercase() == folded)
    }

    /// Keeps `search` under its name. If the name is taken, only `replace`
    /// makes it this one's ([`Error::Changed`]).
    pub fn save_search(&mut self, mut search: SavedSearch, replace: bool) -> Result<()> {
        search.name = search.name.trim().into();
        search.search = search.search.trim().into();
        check_text("name", &search.name, MAX_NAME)?;
        if search.name.is_empty() {
            return Err(Error::Invalid("a saved search needs a name".into()));
        }
        check_text("search text", &search.search, MAX_TEXT)?;
        for text in [&search.filters.tag, &search.filters.harness].into_iter().flatten() {
            check_text("filter", text, MAX_TEXT)?;
        }
        if search.filters.changed_days.is_some_and(|days| days == 0 || days > MAX_DAYS) {
            return Err(Error::Invalid(format!("a time to look back is 1 to {MAX_DAYS} days")));
        }
        if let Some(taken) = self.search(&search.name).map(|s| s.name.clone()) {
            if !replace {
                return Err(Error::Changed(format!("there is a saved search named `{taken}` already")));
            }
            self.searches.retain(|s| s.name != taken);
        }
        if self.searches.len() >= MAX_SEARCHES {
            return Err(Error::Invalid(format!("at most {MAX_SEARCHES} searches can be saved; delete one first")));
        }
        self.searches.push(search);
        self.searches.sort_by_cached_key(|s| (s.name.to_lowercase(), s.name.clone()));
        Ok(())
    }

    /// Deletes the saved search called `name`; whether there was one.
    pub fn delete_search(&mut self, name: &str) -> bool {
        let found = self.search(name).map(|s| s.name.clone());
        self.searches.retain(|s| Some(&s.name) != found.as_ref());
        found.is_some()
    }

    /// Every Item ID with a mark.
    pub fn marked(&self) -> impl Iterator<Item = &ItemId> {
        self.favorites.iter().chain(&self.pins)
    }

    /// This with everything of `other` added, and what that changes.
    /// Nothing is taken away: a pin of both stays where it is, and a saved
    /// search of both becomes the other's. `items` are the repo's, `names`
    /// what `other` calls its items.
    pub fn restored(
        &self,
        other: &Self,
        items: &[(ItemRef, Option<ItemId>)],
        names: &BTreeMap<ItemId, String>,
    ) -> Result<(Self, LibraryRestore)> {
        let mark = |id: &ItemId| RestoredMark {
            item: items.iter().find(|(_, here)| here.as_ref() == Some(id)).map(|(item, _)| item.clone()),
            name: names.get(id).cloned(),
            id: id.clone(),
        };
        let mut change = LibraryRestore {
            favorites: other.favorites.difference(&self.favorites).map(mark).collect(),
            pins: other.pins.iter().filter(|id| !self.pins.contains(id)).map(mark).collect(),
            ..LibraryRestore::default()
        };
        let edit = EditLibrary {
            favorite: other.favorites.iter().cloned().collect(),
            pin: other.pins.clone(),
            ..EditLibrary::default()
        };
        let mut next = self.edited(&edit)?;
        for search in &other.searches {
            match self.search(&search.name) {
                Some(here) if here == search => continue,
                Some(_) => change.replaced.push(search.name.clone()),
                None => change.searches.push(search.name.clone()),
            }
            next.save_search(search.clone(), true)?;
        }
        Ok((next, change))
    }
}

/// What restoring another Library's marks adds to this Machine's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryRestore {
    pub favorites: Vec<RestoredMark>,
    /// In their order, after those this Machine has.
    pub pins: Vec<RestoredMark>,
    /// Names of saved searches that are new here.
    pub searches: Vec<String>,
    /// Names of saved searches that are here with other words or filters.
    pub replaced: Vec<String>,
}

impl LibraryRestore {
    pub fn changes(&self) -> bool {
        !(self.favorites.is_empty() && self.pins.is_empty() && self.searches.is_empty() && self.replaced.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoredMark {
    pub id: ItemId,
    /// `None`: this repo doesn't have it; the mark is kept until it does.
    pub item: Option<ItemRef>,
    /// What the file calls it.
    pub name: Option<String>,
}

fn check_text(what: &str, text: &str, max: usize) -> Result<()> {
    if text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(Error::Invalid(format!(
            "a saved search's {what} has at most {max} characters, and no control characters"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> ItemId {
        ItemId::from_text(text).unwrap()
    }

    #[test]
    fn what_is_not_known_never_counts_as_absent() {
        use LibraryPlacement::{Placed, Unassigned, Unknown, Unplaced};
        let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        // On in, placed in, the report lists every item, the last sync failed.
        for (on, placed, complete, stale, expected) in [
            (&["claude", "codex"][..], Some(&["claude", "codex"][..]), true, false, Placed),
            (&["claude"], Some(&["claude", "codex"]), true, false, Placed),
            (&["claude", "codex"], Some(&["claude"]), true, false, Unplaced),
            (&["claude"], Some(&[]), true, false, Unplaced),
            (&["claude"], None, true, false, Unknown),
            (&["claude"], Some(&[]), false, false, Unknown),
            (&["claude"], None, false, false, Unknown),
            // A report from before the sync that failed, whatever it says.
            (&["claude"], Some(&[]), true, true, Unknown),
            (&["claude"], Some(&["claude"]), true, true, Unknown),
            // The Assignment alone says so.
            (&[], Some(&[]), true, false, Unassigned),
            (&[], Some(&["claude"]), true, true, Unassigned),
            (&[], None, false, true, Unassigned),
        ] {
            let placed_in = placed.map(names);
            let reported = Reported { stale, complete, placed_in: placed_in.as_deref() };
            assert_eq!(placement(&names(on), reported), expected, "{on:?} {placed:?} {complete} {stale}");
        }
    }

    #[test]
    fn a_change_leaves_everything_it_does_not_name() {
        let pins = |library: &Library| library.pins.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
        let [a, b, c] = ["a", "b", "c"].map(id);
        let edit = EditLibrary { favorite: vec![a.clone()], pin: vec![a.clone(), b.clone()], ..Default::default() };
        let library = Library::default().edited(&edit).unwrap();
        let library = library.edited(&EditLibrary { pin: vec![c.clone(), a.clone()], ..Default::default() }).unwrap();
        assert_eq!(pins(&library), "a b c");
        assert!(library.favorites.contains(&a));
        for (moved, before, expected) in
            [(&c, Some(&a), "c a b"), (&a, None, "b c a"), (&a, Some(&c), "b a c"), (&b, Some(&b), "a b c")]
        {
            let move_pin = Some(MovePin { id: moved.clone(), before: before.cloned() });
            let moved = library.edited(&EditLibrary { move_pin, ..Default::default() }).unwrap();
            assert_eq!(pins(&moved), expected);
        }
        let edit = EditLibrary { unpin: vec![b.clone()], unfavorite: vec![b.clone()], ..Default::default() };
        let library = library.edited(&edit).unwrap();
        assert_eq!(pins(&library), "a c");
        assert!(library.favorites.contains(&a));
        let move_pin = Some(MovePin { id: b, before: None });
        assert!(library.edited(&EditLibrary { move_pin, ..Default::default() }).is_err());
        assert_eq!(Library::parse(&library.encode()).unwrap(), library);
    }

    #[test]
    fn a_saved_search_has_a_name_of_its_own() {
        let search =
            |name: &str, text: &str| SavedSearch { name: name.into(), search: text.into(), ..Default::default() };
        let mut library = Library::default();
        library.save_search(search(" Docs ", "pdf"), false).unwrap();
        assert!(matches!(library.save_search(search("docs", "x"), false), Err(Error::Changed(_))));
        library.save_search(search("docs", "word"), true).unwrap();
        assert_eq!(library.searches, [search("docs", "word")]);
        for bad in [search(" ", ""), search("a\nb", ""), search(&"x".repeat(MAX_NAME + 1), ""), search("a", "\u{7}")] {
            assert!(library.save_search(bad, true).is_err());
        }
        assert!(library.delete_search("DOCS"));
        assert!(!library.delete_search("docs"));
    }
}
