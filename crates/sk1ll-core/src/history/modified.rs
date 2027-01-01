//! When each item last changed, for all items at once: a fixed number of git
//! processes, whatever the number of items and commits. The history's part
//! is kept per `HEAD` ([`Index`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Index, Key, Working};
use crate::{ItemId, ItemRef, Repo, Result};

/// Where the time of an item's last change comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangedSource {
    /// It has Draft changes: the newest of their files. Deleted files have
    /// no time, so a deletion has none.
    Draft,
    /// The last commit that changed it.
    Commit,
    /// No commit has it, and the Draft doesn't list it.
    Unknown,
}

/// When an item last changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemChanged {
    pub item: ItemRef,
    pub id: Option<ItemId>,
    pub source: ChangedSource,
    /// Unix seconds; `None`: it isn't known.
    pub at: Option<i64>,
}

/// When each Skill, Import and Rule last changed: those in the working tree,
/// and those the Draft deletes.
pub fn last_changes(repo: &Repo) -> Result<Vec<ItemChanged>> {
    let index = Index::at_head(repo)?;
    let draft: BTreeMap<ItemRef, Vec<PathBuf>> = repo
        .draft()?
        .into_iter()
        .filter(|d| matches!(d.item, ItemRef::Skill(_) | ItemRef::Rule(_)))
        .map(|d| (d.item, d.paths))
        .collect();
    let changed = |item: &ItemRef, id: Option<&ItemId>, commit: Option<i64>| {
        let (source, at) = match (draft.get(item), commit) {
            (Some(paths), _) => (ChangedSource::Draft, newest(repo.root(), paths)),
            (None, Some(at)) => (ChangedSource::Commit, Some(at)),
            (None, None) => (ChangedSource::Unknown, None),
        };
        ItemChanged { item: item.clone(), id: id.cloned(), source, at }
    };
    let mut out = BTreeMap::new();
    for (place, id) in &Working::read(repo).items {
        let key = id.clone().map(Key::Id).or_else(|| index.head_key(place)).unwrap_or_else(|| Key::Path(place.clone()));
        let item = place.item();
        let row = changed(&item, id.as_ref(), index.last_change(&key, place));
        out.insert(item, row);
    }
    for item in draft.keys() {
        out.entry(item.clone()).or_insert_with(|| changed(item, None, None));
    }
    Ok(out.into_values().collect())
}

/// The newest time of the files at `paths`, if any is left.
fn newest(root: &Path, paths: &[PathBuf]) -> Option<i64> {
    let time = |path: &PathBuf| {
        let modified = std::fs::symlink_metadata(root.join(path)).ok()?.modified().ok()?;
        i64::try_from(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs()).ok()
    };
    paths.iter().filter_map(time).max()
}
