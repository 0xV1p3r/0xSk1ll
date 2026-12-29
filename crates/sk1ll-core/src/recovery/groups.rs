//! Recovery entries by the [`Operation`](super::Operation) that set them
//! aside, filtered, with what they take on disk.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::usage::{Measured, Usage};
use super::{Entry, Reason, store};
use crate::{Error, ItemId, ItemRef, Repo, Result};

/// Which entries [`groups`] lists: those every given condition holds for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    /// Groups set aside at this time (Unix seconds) or later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// Groups set aside at this time or earlier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// An Item ID, `kind:name` or a bare name: entries of that item under
    /// any name it had (as far as they recorded its Item ID), and entries
    /// under that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// Only entries that need the user's decision ([`super::State::needs_user`]).
    #[serde(default)]
    pub needs_user: bool,
}

/// What one operation set aside.
#[derive(Debug, Clone)]
pub struct Group {
    /// The operation's id, or the entry's own for one that recorded none.
    pub id: String,
    pub reason: Reason,
    /// When its first entry was set aside, Unix seconds.
    pub at: u64,
    pub harnesses: BTreeSet<String>,
    pub items: BTreeSet<ItemRef>,
    /// Its entries the filter lets through, oldest first, each with its size
    /// if that was asked for.
    pub entries: Vec<(Entry, Option<Usage>)>,
    /// How many more entries it has.
    pub hidden: usize,
    pub usage: Option<Usage>,
}

/// The groups a [`Filter`] lets through, newest first.
#[derive(Debug, Clone, Default)]
pub struct Groups {
    pub groups: Vec<Group>,
    /// Entries in all of Recovery, whatever the filter.
    pub total: usize,
    /// Entries whose `entry.json` can't be read (another version's, say):
    /// they are kept, but nothing more can be said of them.
    pub unreadable: usize,
    /// What the listed entries take, if asked for.
    pub usage: Option<Usage>,
    /// What all of Recovery takes, if asked for.
    pub total_usage: Option<Usage>,
}

/// Groups `entries` (from [`super::entries`]) of the skills repo at
/// `repo_root`. `sizes`: also measure them, one `lstat` per file.
pub fn groups(repo_root: &Path, entries: Vec<Entry>, filter: &Filter, sizes: bool) -> Result<Groups> {
    let wanted = filter.item.as_deref().map(|item| Wanted::of(repo_root, item, &entries)).transpose()?;
    let passes = |entry: &Entry| {
        (!filter.needs_user || entry.state.needs_user()) && wanted.as_ref().is_none_or(|wanted| wanted.matches(entry))
    };
    let unreadable = store::unreadable()?;
    let mut out = Groups { total: entries.len(), unreadable, ..Groups::default() };
    let mut by_id: BTreeMap<String, Vec<(Entry, Option<Measured>)>> = BTreeMap::new();
    for entry in entries {
        let size = sizes.then(|| Measured::entry(&entry.path));
        by_id.entry(entry.group().to_owned()).or_default().push((entry, size));
    }
    let (mut listed, mut all) = (Measured::default(), Measured::default());
    all.unknown(unreadable);
    for (id, members) in by_id {
        for (_, size) in &members {
            size.iter().for_each(|size| all.add(size));
        }
        let at = members.iter().map(|(entry, _)| entry.displaced_at).min().unwrap_or_default();
        let reason = members[0].0.reason;
        if filter.reason.is_some_and(|wanted| wanted != reason)
            || filter.since.is_some_and(|since| at < since)
            || filter.until.is_some_and(|until| at > until)
        {
            continue;
        }
        let count = members.len();
        let shown: Vec<_> = members.into_iter().filter(|(entry, _)| passes(entry)).collect();
        if shown.is_empty() {
            continue;
        }
        let mut measured = Measured::default();
        for (_, size) in &shown {
            size.iter().for_each(|size| measured.add(size));
        }
        listed.add(&measured);
        out.groups.push(Group {
            id,
            reason,
            at,
            harnesses: shown.iter().map(|(entry, _)| entry.harness.clone()).collect(),
            items: shown.iter().map(|(entry, _)| entry.item.clone()).collect(),
            hidden: count - shown.len(),
            entries: shown.into_iter().map(|(entry, size)| (entry, size.map(|size| size.usage()))).collect(),
            usage: sizes.then(|| measured.usage()),
        });
    }
    out.groups.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
    out.usage = sizes.then(|| listed.usage());
    out.total_usage = sizes.then(|| all.usage());
    Ok(out)
}

/// The item a [`Filter`] names: its Item IDs, and every name it goes by.
struct Wanted {
    ids: BTreeSet<ItemId>,
    names: BTreeSet<ItemRef>,
    /// The names asked for: an entry under one matches whatever its Item ID.
    asked: BTreeSet<ItemRef>,
}

impl Wanted {
    fn of(repo_root: &Path, text: &str, entries: &[Entry]) -> Result<Self> {
        let text = text.trim();
        // The item's names now, and in the last commit: a rename in the Draft
        // is one item with two.
        let mut known: Vec<(ItemRef, ItemId)> = crate::item_id::working_inventory(repo_root)
            .items
            .into_iter()
            .filter_map(|(item, id)| Some((item, id?)))
            .collect();
        if let Ok(claims) = Repo::open_git_only(repo_root).and_then(|repo| repo.baseline_claims()) {
            known.extend(claims.into_iter().filter_map(|(path, id)| Some((crate::item_id::item_for_path(&path), id?))));
        }
        let recorded = || entries.iter().filter_map(|e| Some((e.item.clone(), e.item_id.clone()?)));
        let is_id = |(_, id): &(ItemRef, ItemId)| id.to_string() == text;
        let mut ids: BTreeSet<ItemId> =
            known.iter().cloned().chain(recorded()).filter(is_id).map(|(_, id)| id).collect();
        let mut asked = BTreeSet::new();
        if ids.is_empty() {
            asked = match text.contains(':') || text == "manifest" {
                true => [text.parse()?].into(),
                false if text.is_empty() => return Err(Error::Invalid("name the item to filter by".into())),
                false => [ItemRef::Skill(text.into()), ItemRef::Rule(text.into())].into(),
            };
            let named = |found: &(ItemRef, ItemId)| asked.contains(&found.0);
            ids = known.iter().filter(|found| named(found)).map(|(_, id)| id.clone()).collect();
            // No item has the name any more: whichever had it.
            if ids.is_empty() {
                ids = recorded().filter(named).map(|(_, id)| id).collect();
            }
        }
        let names = known.into_iter().chain(recorded()).filter(|(_, id)| ids.contains(id)).map(|(item, _)| item);
        Ok(Self { names: names.collect(), ids, asked })
    }

    fn matches(&self, entry: &Entry) -> bool {
        self.asked.contains(&entry.item)
            || match &entry.item_id {
                Some(id) => self.ids.contains(id),
                // The repo's own files record no Item ID.
                None => self.names.contains(&entry.item),
            }
    }
}
