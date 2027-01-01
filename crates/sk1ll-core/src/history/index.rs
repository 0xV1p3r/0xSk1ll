//! Every item's revisions in `HEAD`'s history, read in one go: one `git
//! log` with the paths each commit changed, then, in one `git cat-file`
//! each, which of those items were there (in the commit and its parents) and
//! what Item ID they had. So reading thousands of commits takes a handful of
//! git processes. The result depends on `HEAD` alone and is kept for it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::{CommitMachine, MachineSource, MatchedBy, Revision, RevisionChange};
use crate::content::ContentType;
use crate::git::{RepoGit, path_from_bytes};
use crate::instructions::INSTRUCTIONS_DIR;
use crate::item_id::ItemId;
use crate::lock::LOCK_FILE;
use crate::manifest::MANIFEST_FILE;
use crate::skill::{ID_FILE, IMPORTED_DIR, PERSONAL_DIR};
use crate::{Error, ItemRef, Repo, Result};

/// How many repos' (or `HEAD`s') indexes are kept.
const CAPACITY: usize = 4;

/// Metadata larger than this is not read for an Item ID.
const MAX_METADATA: u64 = 4 * crate::content::MAX_FILE_BYTES;

/// Where an item is: what kind it is, and its name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Place {
    pub(super) kind: ContentType,
    pub(super) name: String,
}

impl Place {
    pub(super) fn new(item: &ItemRef, import: bool) -> Option<Self> {
        let kind = match item {
            ItemRef::Skill(_) if import => ContentType::Import,
            ItemRef::Skill(_) => ContentType::Personal,
            ItemRef::Rule(_) => ContentType::Rule,
            _ => return None,
        };
        Some(Self { kind, name: item.name().into() })
    }

    /// The item a changed path belongs to.
    fn of(path: &Path) -> Option<Self> {
        let item = ItemRef::for_path(path);
        let safe = !item.name().contains('\n') && !crate::source::is_staging_path(Path::new(item.name()));
        Self::new(&item, path.starts_with(IMPORTED_DIR)).filter(|_| safe)
    }

    /// The inverse of its [`Display`](fmt::Display).
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (dir, name) = text.split_once('/')?;
        let kind = match dir {
            PERSONAL_DIR => ContentType::Personal,
            IMPORTED_DIR => ContentType::Import,
            INSTRUCTIONS_DIR => ContentType::Rule,
            _ => return None,
        };
        (!name.is_empty() && !name.contains('/')).then(|| Self { kind, name: name.into() })
    }

    pub(super) fn item(&self) -> ItemRef {
        match self.kind {
            ContentType::Rule => ItemRef::Rule(self.name.clone()),
            _ => ItemRef::Skill(self.name.clone()),
        }
    }

    /// The file that makes it an item, relative to the skills repo.
    fn main_file(&self) -> String {
        match self.kind {
            ContentType::Rule => format!("{INSTRUCTIONS_DIR}/{}.md", self.name),
            ContentType::Import => format!("{IMPORTED_DIR}/{}/SKILL.md", self.name),
            _ => format!("{PERSONAL_DIR}/{}/SKILL.md", self.name),
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dir = match self.kind {
            ContentType::Rule => INSTRUCTIONS_DIR,
            ContentType::Import => IMPORTED_DIR,
            _ => PERSONAL_DIR,
        };
        write!(f, "{dir}/{}", self.name)
    }
}

/// What makes an item the same one across commits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Key {
    Id(ItemId),
    /// One that never had an Item ID: only its place tells it apart.
    Path(Place),
}

impl Key {
    pub(super) fn id(&self) -> Option<&ItemId> {
        match self {
            Self::Id(id) => Some(id),
            Self::Path(_) => None,
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => id.fmt(f),
            Self::Path(place) => write!(f, "path:{place}"),
        }
    }
}

pub(super) struct Commit {
    pub(super) id: String,
    parents: Vec<String>,
    at: i64,
    subject: String,
    author: String,
    email: String,
    machine: Option<CommitMachine>,
}

/// One commit's change to one item. Commits are named by their place in
/// [`Index::commits`], newest first.
#[derive(Debug, Clone)]
pub(super) struct Event {
    pub(super) commit: usize,
    pub(super) change: RevisionChange,
    /// Where it was after the commit, or before one that deleted it.
    pub(super) place: Place,
    previous: Option<Place>,
    matched_by: MatchedBy,
    merge: bool,
    /// Deleted: the parent that had it.
    pub(super) parent: Option<usize>,
}

/// An item's revisions, newest first.
pub(super) struct Lineage {
    pub(super) events: Vec<Event>,
    pub(super) ambiguous: bool,
}

/// An Item ID given to an item that was there without one.
struct Link {
    place: Place,
    commit: usize,
    /// The revisions without an ID it continues, once built.
    older: Vec<Event>,
    ambiguous: bool,
}

pub(super) struct Index {
    commits: Vec<Commit>,
    by_id: HashMap<String, usize>,
    ids: BTreeMap<ItemId, Vec<Event>>,
    /// Revisions of items without an Item ID, by place.
    unnamed: BTreeMap<Place, Vec<Event>>,
    links: BTreeMap<ItemId, Vec<Link>>,
    /// The items in `HEAD`.
    head: BTreeMap<Place, Option<ItemId>>,
}

/// What is known of an item's ID at a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Id {
    /// It isn't there.
    Absent,
    None,
    Some(ItemId),
    /// It is there; its metadata can't be read.
    Unreadable,
}

/// A manifest's or lockfile's entries by Import, as far as they matter here:
/// each one's Item ID and its text, to compare.
type Entries = BTreeMap<String, (Option<ItemId>, String)>;

/// A blob, read for what it says about items.
#[derive(Debug, Clone)]
enum Meta {
    Id(Id),
    /// `None`: it can't be parsed.
    Entries(Option<Arc<Entries>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Reads {
    Sidecar,
    Rule,
    Entries,
}

/// What one commit changed, against one parent.
type Section = BTreeSet<PathBuf>;

/// An index with the repo and the `HEAD` it is for.
type Cached = (PathBuf, Option<String>, Arc<Index>);

impl Index {
    /// The index of `HEAD`'s history; empty before the first commit.
    pub(super) fn at_head(repo: &Repo) -> Result<Arc<Self>> {
        static CACHE: Mutex<VecDeque<Cached>> = Mutex::new(VecDeque::new());
        let git = open(repo)?;
        let head = git.git().args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).output()?;
        let head = head.status.success().then(|| String::from_utf8_lossy(&head.stdout).trim().to_string());
        let root = repo.root();
        let hit = |cache: &mut VecDeque<Cached>| {
            let at = cache.iter().position(|(r, h, _)| r == root && *h == head)?;
            let hit = cache.remove(at)?;
            let index = hit.2.clone();
            cache.push_front(hit);
            Some(index)
        };
        if let Some(index) = hit(&mut CACHE.lock().unwrap()) {
            return Ok(index);
        }
        let index = Arc::new(match &head {
            Some(head) => Self::build(&git, head)?,
            None => Self::empty(),
        });
        let mut cache = CACHE.lock().unwrap();
        cache.push_front((root.into(), head, index.clone()));
        cache.truncate(CAPACITY);
        Ok(index)
    }

    fn empty() -> Self {
        Self {
            commits: Vec::new(),
            by_id: HashMap::new(),
            ids: BTreeMap::new(),
            unnamed: BTreeMap::new(),
            links: BTreeMap::new(),
            head: BTreeMap::new(),
        }
    }

    fn build(git: &RepoGit, head: &str) -> Result<Self> {
        let (commits, sections) = read_log(git, head)?;
        let mut index = Self::empty();
        index.by_id = commits.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
        index.commits = commits;
        let head_places = places_in(git, head)?;
        let states = States::read(git, &index.commits, &sections, head, &head_places)?;
        for place in head_places.iter().cloned().chain(states.imports(head)) {
            let id = match states.id(head, &place) {
                Id::Absent => continue,
                Id::Some(id) => Some(id),
                Id::None | Id::Unreadable => None,
            };
            index.head.insert(place, id);
        }
        index.walk(&sections, &states);
        index.settle();
        Ok(index)
    }

    pub(super) fn commit(&self, at: usize) -> &Commit {
        &self.commits[at]
    }

    /// `HEAD`'s place in the commits.
    pub(super) fn head(&self) -> Option<usize> {
        (!self.commits.is_empty()).then_some(0)
    }

    pub(super) fn has(&self, key: &Key) -> bool {
        match key {
            Key::Id(id) => self.ids.contains_key(id),
            Key::Path(place) => self.unnamed.contains_key(place),
        }
    }

    pub(super) fn head_place(&self, key: &Key) -> Option<&Place> {
        let found = self.head.iter().find(|(place, id)| match key {
            Key::Id(key) => id.as_ref() == Some(key),
            Key::Path(path) => id.is_none() && *place == path,
        });
        found.map(|(place, _)| place)
    }

    /// What `HEAD` has at `place`.
    pub(super) fn head_key(&self, place: &Place) -> Option<Key> {
        let id = self.head.get(place)?;
        Some(id.clone().map_or_else(|| Key::Path(place.clone()), Key::Id))
    }

    /// Every item: those with an ID, and those that ended without one.
    pub(super) fn keys(&self) -> Vec<Key> {
        let continued: HashSet<(&Place, usize)> =
            self.links.values().flatten().flat_map(|link| link.older.iter().map(|e| (&e.place, e.commit))).collect();
        let unnamed = self.unnamed.iter().filter(|(place, events)| {
            self.head.get(*place).is_some_and(Option::is_none)
                || events
                    .first()
                    .is_some_and(|e| e.change == RevisionChange::Deleted && !continued.contains(&(*place, e.commit)))
        });
        self.ids.keys().cloned().map(Key::Id).chain(unnamed.map(|(place, _)| Key::Path(place.clone()))).collect()
    }

    pub(super) fn last_place<'a>(&'a self, key: &'a Key) -> Option<&'a Place> {
        self.head_place(key).or_else(|| match key {
            Key::Id(id) => self.ids.get(id)?.first().map(|e| &e.place),
            Key::Path(place) => Some(place),
        })
    }

    /// The commit a full or shortened id names.
    pub(super) fn find(&self, commit: &str) -> Result<usize> {
        if commit == "HEAD"
            && let Some(head) = self.head()
        {
            return Ok(head);
        }
        if let Some(at) = self.by_id.get(commit) {
            return Ok(*at);
        }
        let valid = commit.len() >= 4 && commit.bytes().all(|b| b.is_ascii_hexdigit());
        let wanted = commit.to_ascii_lowercase();
        let mut found = self.commits.iter().enumerate().filter(|(_, c)| valid && c.id.starts_with(&wanted));
        match (found.next(), found.next()) {
            (Some((at, _)), None) => Ok(at),
            (Some(_), Some(_)) => Err(Error::Invalid(format!("`{commit}` is short for more than one commit"))),
            _ => Err(Error::Invalid(format!("`{commit}` is no commit in this repo's history"))),
        }
    }

    /// An item's revisions. `here`: where the working tree has it, for one
    /// whose Item ID no commit has yet.
    pub(super) fn lineage(&self, key: &Key, here: Option<&Place>) -> Lineage {
        let (mut events, mut ambiguous) = (Vec::new(), false);
        match key {
            Key::Id(id) => {
                events.extend(self.ids.get(id).into_iter().flatten().cloned());
                for link in self.links.get(id).into_iter().flatten() {
                    ambiguous |= link.ambiguous;
                    events.extend(link.older.iter().cloned());
                }
                if events.is_empty()
                    && let Some(place) = here
                    && self.head.get(place).is_some_and(Option::is_none)
                {
                    events = self.older(place, None);
                }
            }
            Key::Path(place) => events = self.older(place, None),
        }
        events.sort_by_key(|e| e.commit);
        events.dedup_by_key(|e| e.commit);
        Lineage { events, ambiguous }
    }

    /// When the newest commit of [`lineage`](Self::lineage) was made.
    pub(super) fn last_change(&self, key: &Key, here: &Place) -> Option<i64> {
        let named = match key {
            Key::Id(id) => {
                let older = self.links.get(id).into_iter().flatten().filter_map(|link| link.older.first());
                self.ids.get(id).and_then(|events| events.first()).into_iter().chain(older).map(|e| e.commit).min()
            }
            Key::Path(_) => None,
        };
        let unnamed = || {
            let events = self.unnamed.get(here).filter(|_| self.head.get(here).is_some_and(Option::is_none))?;
            events.first().map(|e| e.commit)
        };
        named.or_else(unnamed).map(|at| self.commits[at].at)
    }

    /// Where the item is in the commit `at`; `None` if it isn't there.
    pub(super) fn place_in(&self, repo: &Repo, key: &Key, lineage: &Lineage, at: usize) -> Result<Option<Place>> {
        if let Some(event) = lineage.events.iter().find(|e| e.commit == at) {
            return Ok((event.change != RevisionChange::Deleted).then(|| event.place.clone()));
        }
        let git = open(repo)?;
        let commit = &self.commits[at];
        let places = places_in(&git, &commit.id)?;
        let states = States::read(&git, &[], &[], &commit.id, &places)?;
        let mut there = places.iter().cloned().chain(states.imports(&commit.id));
        Ok(there.find(|place| match (states.id(&commit.id, place), key) {
            (Id::Some(id), Key::Id(key)) => id == *key,
            // Only what the lineage follows by path: the newest of its
            // revisions this commit contains has to be at this place.
            (Id::None, _) => {
                let ancestors = self.ancestors(at);
                let newest = lineage.events.iter().find(|e| ancestors.contains(&e.commit));
                newest.is_some_and(|e| {
                    e.matched_by == MatchedBy::Path && e.change != RevisionChange::Deleted && e.place == *place
                })
            }
            _ => false,
        }))
    }

    pub(super) fn revision(&self, event: &Event) -> Revision {
        let commit = &self.commits[event.commit];
        Revision {
            commit: commit.id.clone(),
            at: commit.at,
            subject: commit.subject.clone(),
            author: commit.author.clone(),
            email: commit.email.clone(),
            machine: commit.machine.clone(),
            change: event.change,
            item: event.place.item(),
            kind: event.place.kind,
            previous: event.previous.as_ref().map(Place::item),
            matched_by: event.matched_by,
            merge: event.merge,
        }
    }

    fn parent(&self, commit: usize, n: usize) -> Option<usize> {
        self.by_id.get(self.commits[commit].parents.get(n)?).copied()
    }

    /// `at` and every commit it contains.
    fn ancestors(&self, at: usize) -> HashSet<usize> {
        let mut seen = HashSet::from([at]);
        let mut next = vec![at];
        while let Some(at) = next.pop() {
            for parent in self.commits[at].parents.iter().filter_map(|p| self.by_id.get(p)) {
                if seen.insert(*parent) {
                    next.push(*parent);
                }
            }
        }
        seen
    }

    /// The revisions without an ID of the item at `place`, back to where it
    /// was added: those the commit `within` contains, or all.
    fn older(&self, place: &Place, within: Option<usize>) -> Vec<Event> {
        let within = within.map(|at| self.ancestors(at));
        let mut events = Vec::new();
        for event in self.unnamed.get(place).into_iter().flatten() {
            if within.as_ref().is_some_and(|within| !within.contains(&event.commit)) {
                continue;
            }
            if event.change == RevisionChange::Deleted && !events.is_empty() {
                break;
            }
            events.push(event.clone());
            if event.change == RevisionChange::Added {
                break;
            }
        }
        events
    }

    /// Goes through the commits, oldest first, and records each one's
    /// change to each item.
    fn walk(&mut self, sections: &[Vec<Section>], states: &States) {
        // Second holders of an Item ID (a copy that kept it): their own
        // changes are not the item's.
        let mut copies: HashSet<(ItemId, Place)> = HashSet::new();
        let mut holders: HashMap<ItemId, BTreeSet<Place>> = HashMap::new();
        for at in (0..self.commits.len()).rev() {
            let parents = self.commits[at].parents.clone();
            let merge = parents.len() > 1;
            let commit = self.commits[at].id.clone();
            let touched = States::touched(&sections[at]);
            if touched.is_empty() {
                continue;
            }
            // A merge is a revision only of an item that is like none of its
            // parents: git lists one section for each it differs from.
            let whole = !merge || sections[at].len() == parents.len();
            let sides: Vec<Option<&str>> =
                if parents.is_empty() { vec![None] } else { parents.iter().map(|p| Some(p.as_str())).collect() };
            let mut found: Vec<BTreeMap<Key, Event>> = Vec::new();
            for (n, parent) in sides.iter().enumerate() {
                let parent_at = parent.and_then(|_| self.parent(at, n));
                let places = states.differing(&commit, *parent, &touched);
                let mut changes = Changes { at, merge, parent: parent_at, events: BTreeMap::new(), links: Vec::new() };
                changes.compare(states, &commit, *parent, &places, &mut copies, &holders);
                for (id, place) in std::mem::take(&mut changes.links) {
                    let links = self.links.entry(id).or_default();
                    if !links.iter().any(|link| link.commit == at) {
                        links.push(Link { place, commit: at, older: Vec::new(), ambiguous: false });
                    }
                }
                found.push(changes.events);
            }
            for key in found.iter().flat_map(BTreeMap::keys).cloned().collect::<BTreeSet<_>>() {
                let events: Vec<&Event> = found.iter().filter_map(|side| side.get(&key)).collect();
                let everywhere = whole && events.len() == found.len();
                // Unlike a merge that keeps one side's version, one that
                // drops the item says something no other commit does, unless
                // a commit on the other side deleted it.
                let dropped = events.iter().find(|e| e.change == RevisionChange::Deleted);
                let event = match (everywhere, dropped) {
                    (true, _) => events.iter().find(|e| e.change != RevisionChange::Added).unwrap_or(&events[0]),
                    (false, Some(dropped)) if self.newest(&key).is_none_or(|e| e.change != RevisionChange::Deleted) => {
                        dropped
                    }
                    _ => continue,
                };
                let event = (*event).clone();
                if let Key::Id(id) = &key {
                    let held = holders.entry(id.clone()).or_default();
                    held.retain(|place| copies.contains(&(id.clone(), place.clone())));
                    if event.change != RevisionChange::Deleted {
                        held.insert(event.place.clone());
                    }
                }
                self.events_mut(key).push(event);
            }
            for (id, place) in &copies {
                holders.entry(id.clone()).or_default().insert(place.clone());
            }
        }
    }

    fn events_mut(&mut self, key: Key) -> &mut Vec<Event> {
        match key {
            Key::Id(id) => self.ids.entry(id).or_default(),
            Key::Path(place) => self.unnamed.entry(place).or_default(),
        }
    }

    /// The newest event so far, while walking (oldest first).
    fn newest(&self, key: &Key) -> Option<&Event> {
        match key {
            Key::Id(id) => self.ids.get(id)?.last(),
            Key::Path(place) => self.unnamed.get(place)?.last(),
        }
    }

    /// Turns the events newest first, and joins what came before an Item ID
    /// to it, where just one item continues it.
    fn settle(&mut self) {
        for events in self.ids.values_mut().chain(self.unnamed.values_mut()) {
            events.reverse();
        }
        let mut links = std::mem::take(&mut self.links);
        let mut claimed: HashMap<(Place, usize), BTreeSet<ItemId>> = HashMap::new();
        for (id, links) in &mut links {
            for link in links {
                link.older = self.older(&link.place, Some(link.commit));
                for event in &link.older {
                    claimed.entry((event.place.clone(), event.commit)).or_default().insert(id.clone());
                }
            }
        }
        for link in links.values_mut().flatten() {
            let shared = |e: &Event| claimed.get(&(e.place.clone(), e.commit)).is_some_and(|ids| ids.len() > 1);
            if link.older.iter().any(shared) {
                link.ambiguous = true;
                link.older.clear();
            }
        }
        self.links = links;
    }
}

/// One commit's changes against one parent.
struct Changes {
    at: usize,
    merge: bool,
    parent: Option<usize>,
    events: BTreeMap<Key, Event>,
    links: Vec<(ItemId, Place)>,
}

impl Changes {
    fn add(&mut self, key: Key, change: RevisionChange, place: Place, previous: Option<Place>) {
        let matched_by = if matches!(key, Key::Id(_)) { MatchedBy::Id } else { MatchedBy::Path };
        let parent = self.parent.filter(|_| change == RevisionChange::Deleted);
        let event = Event { commit: self.at, change, place, previous, matched_by, merge: self.merge, parent };
        self.events.insert(key, event);
    }

    fn compare(
        &mut self,
        states: &States,
        commit: &str,
        parent: Option<&str>,
        places: &BTreeSet<Place>,
        copies: &mut HashSet<(ItemId, Place)>,
        holders: &HashMap<ItemId, BTreeSet<Place>>,
    ) {
        use RevisionChange::{Added, Deleted, Modified, Renamed};
        let mut before: BTreeMap<ItemId, BTreeSet<Place>> = BTreeMap::new();
        let mut after: BTreeMap<ItemId, BTreeSet<Place>> = BTreeMap::new();
        for place in places {
            let mut old = parent.map_or(Id::Absent, |parent| states.id(parent, place));
            let mut new = states.id(commit, place);
            // Unreadable metadata for a while doesn't make it another item.
            match (&old, &new) {
                (Id::Some(id), Id::Unreadable) => new = Id::Some(id.clone()),
                (Id::Unreadable, Id::Some(id)) => old = Id::Some(id.clone()),
                _ => {}
            }
            let key = Key::Path(place.clone());
            match (&old, &new) {
                (Id::None, Id::None) => self.add(key, Modified, place.clone(), None),
                (Id::Absent | Id::Some(_), Id::None) => self.add(key, Added, place.clone(), None),
                (Id::None, Id::Absent) => self.add(key, Deleted, place.clone(), None),
                (Id::None, Id::Some(id)) => {
                    self.links.push((id.clone(), place.clone()));
                    self.add(Key::Id(id.clone()), Modified, place.clone(), None);
                    continue;
                }
                _ => {}
            }
            if let Id::Some(id) = old {
                before.entry(id).or_default().insert(place.clone());
            }
            if let Id::Some(id) = new {
                after.entry(id).or_default().insert(place.clone());
            }
        }
        for id in before.keys().chain(after.keys()).cloned().collect::<BTreeSet<_>>() {
            let empty = BTreeSet::new();
            let (old, new) = (before.get(&id).unwrap_or(&empty), after.get(&id).unwrap_or(&empty));
            let key = Key::Id(id.clone());
            let copy = |place: &Place| copies.contains(&(id.clone(), place.clone()));
            let stays = old.intersection(new).find(|place| !copy(place)).cloned();
            let gone = old.difference(new).find(|place| !copy(place)).cloned();
            let mut came: Vec<Place> = new.difference(old).cloned().collect();
            for place in old.difference(new) {
                copies.remove(&(id.clone(), place.clone()));
            }
            if let Some(place) = stays {
                self.add(key, Modified, place, None);
            } else if let Some(from) = gone {
                // To a new place, or a copy that kept the ID lives on.
                let left = copies.iter().find(|(copied, _)| *copied == id).map(|(_, place)| place.clone());
                match if came.is_empty() { left } else { Some(came.remove(0)) } {
                    Some(to) => {
                        copies.remove(&(id.clone(), to.clone()));
                        let change = if to.name == from.name { Modified } else { Renamed };
                        self.add(key, change, to, (change == Renamed).then_some(from));
                    }
                    None => self.add(key, Deleted, from, None),
                }
            } else if !came.is_empty() {
                let elsewhere = holders.get(&id).is_some_and(|held| held.iter().any(|place| !came.contains(place)));
                if !elsewhere {
                    self.add(key, Added, came.remove(0), None);
                }
            }
            copies.extend(came.into_iter().map(|place| (id.clone(), place)));
        }
    }
}

/// Which items were there, and with what ID, in every commit and parent the
/// index asks about.
struct States {
    /// `<commit>:<path>` to its blob.
    blobs: HashMap<String, String>,
    metas: HashMap<(String, Reads), Meta>,
}

impl States {
    fn read(
        git: &RepoGit,
        commits: &[Commit],
        sections: &[Vec<Section>],
        head: &str,
        head_places: &BTreeSet<Place>,
    ) -> Result<Self> {
        let mut specs: HashMap<String, Option<Reads>> = HashMap::new();
        let mut ask = |commit: &str, place: &Place| {
            let main = place.main_file();
            let rule = (place.kind == ContentType::Rule).then_some(Reads::Rule);
            specs.insert(spec(commit, &main), rule);
            if place.kind == ContentType::Personal {
                let sidecar = format!("{PERSONAL_DIR}/{}/{ID_FILE}", place.name);
                specs.insert(spec(commit, &sidecar), Some(Reads::Sidecar));
            }
        };
        let mut shared: BTreeSet<&str> = BTreeSet::from([head]);
        for place in head_places {
            ask(head, place);
        }
        for (commit, sections) in commits.iter().zip(sections) {
            let paths = || sections.iter().flatten();
            let imports = |p: &PathBuf| p.starts_with(IMPORTED_DIR) || is_shared(p);
            let places: BTreeSet<Place> = paths().filter_map(|p| Place::of(p)).collect();
            let revs = || std::iter::once(&commit.id).chain(&commit.parents);
            if paths().any(imports) {
                shared.extend(revs().map(String::as_str));
            }
            for rev in revs() {
                places.iter().for_each(|place| ask(rev, place));
            }
        }
        for commit in shared {
            for file in [MANIFEST_FILE, LOCK_FILE] {
                specs.insert(spec(commit, file), Some(Reads::Entries));
            }
        }
        let specs: Vec<(String, Option<Reads>)> = specs.into_iter().collect();
        let found = check(git, specs.iter().map(|(spec, _)| spec.as_str()))?;
        let mut blobs = HashMap::new();
        let mut metas = HashMap::new();
        let mut jobs = HashSet::new();
        for ((spec, reads), object) in specs.into_iter().zip(found) {
            let Some((oid, size)) = object else { continue };
            if let Some(reads) = reads {
                if size > MAX_METADATA && reads != Reads::Entries {
                    metas.insert((oid.clone(), reads), Meta::Id(Id::Unreadable));
                } else {
                    jobs.insert((oid.clone(), reads));
                }
            }
            blobs.insert(spec, oid);
        }
        let jobs: Vec<(String, Reads)> = jobs.into_iter().collect();
        metas.extend(read_metas(git, jobs)?);
        Ok(Self { blobs, metas })
    }

    fn meta(&self, commit: &str, path: &str, reads: Reads) -> Option<&Meta> {
        self.metas.get(&(self.blobs.get(&spec(commit, path))?.clone(), reads))
    }

    /// The entries of the manifest or lockfile; `None`: unreadable.
    fn entries(&self, commit: &str, file: &str) -> Option<Arc<Entries>> {
        match self.meta(commit, file, Reads::Entries) {
            Some(Meta::Entries(entries)) => entries.clone(),
            _ => Some(Arc::default()),
        }
    }

    /// The Imports the manifest at `commit` lists.
    fn imports(&self, commit: &str) -> Vec<Place> {
        let entries = self.entries(commit, MANIFEST_FILE).unwrap_or_default();
        entries.keys().map(|name| Place { kind: ContentType::Import, name: name.clone() }).collect()
    }

    fn id(&self, commit: &str, place: &Place) -> Id {
        let there = self.blobs.contains_key(&spec(commit, &place.main_file()));
        let meta = |path: &str, reads| match self.meta(commit, path, reads) {
            Some(Meta::Id(id)) => id.clone(),
            _ => Id::None,
        };
        match place.kind {
            ContentType::Import => match self.entries(commit, MANIFEST_FILE) {
                Some(entries) => match entries.get(&place.name) {
                    Some((id, _)) => id.clone().map_or(Id::None, Id::Some),
                    None if there => Id::None,
                    None => Id::Absent,
                },
                None if there => Id::Unreadable,
                None => Id::Absent,
            },
            _ if !there => Id::Absent,
            ContentType::Rule => meta(&place.main_file(), Reads::Rule),
            _ => meta(&format!("{PERSONAL_DIR}/{}/{ID_FILE}", place.name), Reads::Sidecar),
        }
    }

    /// The items `commit` touched, going by the paths git lists for it.
    fn touched(sections: &[Section]) -> Vec<Touched> {
        sections
            .iter()
            .map(|section| Touched {
                places: section.iter().filter_map(|path| Place::of(path)).collect(),
                shared: section.iter().any(|path| is_shared(path)),
            })
            .filter(|touched| touched.shared || !touched.places.is_empty())
            .collect()
    }

    /// The items that may differ between `commit` and `parent`.
    fn differing(&self, commit: &str, parent: Option<&str>, touched: &[Touched]) -> BTreeSet<Place> {
        let mut places: BTreeSet<Place> = touched.iter().flat_map(|t| t.places.iter().cloned()).collect();
        if touched.iter().any(|t| t.shared) {
            for file in [MANIFEST_FILE, LOCK_FILE] {
                let old = parent.map_or_else(|| Some(Arc::default()), |parent| self.entries(parent, file));
                // One of them can't be read: that says nothing about any item.
                let (Some(old), Some(new)) = (old, self.entries(commit, file)) else { continue };
                let names = old.keys().chain(new.keys()).filter(|name| old.get(*name) != new.get(*name));
                places.extend(names.map(|name| Place { kind: ContentType::Import, name: name.clone() }));
            }
        }
        places
    }
}

struct Touched {
    places: BTreeSet<Place>,
    /// `sk1ll.toml` or `sk1ll.lock`.
    shared: bool,
}

fn is_shared(path: &Path) -> bool {
    path == Path::new(MANIFEST_FILE) || path == Path::new(LOCK_FILE)
}

fn open(repo: &Repo) -> Result<RepoGit> {
    RepoGit::with_env(repo.root(), &[("GIT_OPTIONAL_LOCKS".into(), "0".into())])
}

/// `sk1ll.toml` and `sk1ll.lock` as `commit` has them.
pub(super) fn import_files(repo: &Repo, commit: &str) -> Result<[Option<Vec<u8>>; 2]> {
    let input = format!("{}\n{}\n", spec(commit, MANIFEST_FILE), spec(commit, LOCK_FILE));
    let git = open(repo)?;
    let read = git.git().args(["cat-file", "--batch"]).stdin(input.into_bytes()).run_stream(|pipe| {
        let mut reader = BufReader::new(pipe);
        Ok([super::batch_object(&mut reader)?, super::batch_object(&mut reader)?])
    })?;
    Ok(read)
}

/// `path` (relative to the skills repo) in `commit`, as git spells it.
fn spec(commit: &str, path: &str) -> String {
    format!("{commit}:./{path}")
}

/// The items with files in `commit`.
fn places_in(git: &RepoGit, commit: &str) -> Result<BTreeSet<Place>> {
    let dirs = [PERSONAL_DIR, IMPORTED_DIR, INSTRUCTIONS_DIR];
    let out = git.git().literal().args(["ls-tree", "-r", "-z", "--name-only", commit, "--"]).args(dirs).run()?;
    Ok(crate::git::split_paths(&out).filter_map(|path| Place::of(&path)).collect())
}

/// Every commit of `head`'s history, newest first (never a parent before
/// its child), with the paths each changed against each parent it differs
/// from.
fn read_log(git: &RepoGit, head: &str) -> Result<(Vec<Commit>, Vec<Vec<Section>>)> {
    let format = "--format=%x01%H%x1f%P%x1f%ct%x1f%an%x1f%ae%x1f%s%x1f%b";
    let log = git.git().args(["-c", "log.showRoot=true", "log", "--date-order", "-z", "--raw", "--no-abbrev"]);
    let log = log.args(["--no-renames", "--relative", "--no-show-signature", "--diff-merges=separate"]);
    let log = log.args(["--no-notes", "--no-color", "--no-ext-diff", "--encoding=UTF-8", format, head, "--"]);
    log.run_stream(|pipe| {
        let malformed = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid git log output");
        let mut reader = BufReader::new(pipe);
        let mut token = Vec::new();
        let (mut commits, mut sections): (Vec<Commit>, Vec<Vec<Section>>) = (Vec::new(), Vec::new());
        let mut plain: Vec<bool> = Vec::new();
        while {
            token.clear();
            reader.read_until(0, &mut token)? > 0
        } {
            let text = token.strip_suffix(b"\0").unwrap_or(&token);
            let text = text.strip_prefix(b"\n").unwrap_or(text);
            if let Some(header) = text.strip_prefix(b"\x01") {
                let header = String::from_utf8_lossy(header);
                let fields: Vec<&str> = header.splitn(7, '\x1f').collect();
                let [id, parents, at, author, email, subject, body] = fields.as_slice() else {
                    return Err(malformed());
                };
                // A merge is listed once for each parent it differs from.
                if commits.last().is_none_or(|last: &Commit| last.id != *id) {
                    plain.push(body.trim().is_empty());
                    commits.push(Commit {
                        id: (*id).into(),
                        parents: parents.split_whitespace().map(Into::into).collect(),
                        at: at.parse().map_err(|_| malformed())?,
                        subject: (*subject).into(),
                        author: (*author).into(),
                        email: (*email).into(),
                        machine: None,
                    });
                    sections.push(Vec::new());
                }
                sections.last_mut().ok_or_else(malformed)?.push(Section::new());
            } else if text.starts_with(b":") {
                let mut path = Vec::new();
                reader.read_until(0, &mut path)?;
                let path = path_from_bytes(path.strip_suffix(b"\0").unwrap_or(&path));
                let section = sections.last_mut().and_then(|s| s.last_mut());
                section.ok_or_else(malformed)?.insert(path);
            } else if !text.is_empty() {
                return Err(malformed());
            }
        }
        for ((commit, sections), plain) in commits.iter_mut().zip(&mut sections).zip(plain) {
            sections.retain(|section| !section.is_empty());
            commit.machine = machine(commit, sections, plain);
        }
        Ok((commits, sections))
    })
}

/// The Machine a commit names, going only by what sk1ll itself writes: its
/// own identity as the author, or its default message for exactly the items
/// the commit changed. `plain`: the message is its subject alone.
fn machine(commit: &Commit, sections: &[Section], plain: bool) -> Option<CommitMachine> {
    if !commit.author.is_empty()
        && crate::machine_author(&commit.author) == format!("{} <{}>", commit.author, commit.email)
    {
        return Some(CommitMachine { name: commit.author.clone(), source: MachineSource::Author });
    }
    let (true, [section]) = (plain && commit.parents.len() < 2, sections) else { return None };
    let changed: BTreeSet<ItemRef> = section.iter().map(|path| ItemRef::for_path(path)).collect();
    let changed: BTreeSet<&str> = changed.iter().map(ItemRef::name).collect();
    let rest = commit.subject.strip_prefix("commit ")?;
    // A Machine's name, or an item's, may hold ` from ` itself.
    rest.match_indices(" from ").find_map(|(at, separator)| {
        let (names, name) = (&rest[..at], &rest[at + separator.len()..]);
        let names: BTreeSet<&str> = names.split(", ").collect();
        (names == changed && !name.trim().is_empty())
            .then(|| CommitMachine { name: name.into(), source: MachineSource::Message })
    })
}

/// The blob each of `specs` names, and its size; `None`: there is none.
fn check<'a>(git: &RepoGit, specs: impl Iterator<Item = &'a str>) -> Result<Vec<Option<(String, u64)>>> {
    let mut input = Vec::new();
    for spec in specs {
        input.extend_from_slice(spec.as_bytes());
        input.push(b'\n');
    }
    if input.is_empty() {
        return Ok(Vec::new());
    }
    git.git().args(["cat-file", "--batch-check"]).stdin(input).run_stream(|pipe| {
        let mut found = Vec::new();
        for line in BufReader::new(pipe).split(b'\n') {
            let line = String::from_utf8_lossy(&line?).into_owned();
            let fields: Vec<&str> = line.split(' ').collect();
            found.push(match fields.as_slice() {
                [oid, "blob", size] => size.parse().ok().map(|size| (oid.to_string(), size)),
                _ => None,
            });
        }
        Ok(found)
    })
}

/// Reads and parses each blob of `jobs`, one at a time.
fn read_metas(git: &RepoGit, jobs: Vec<(String, Reads)>) -> Result<HashMap<(String, Reads), Meta>> {
    if jobs.is_empty() {
        return Ok(HashMap::new());
    }
    let input = jobs.iter().flat_map(|(oid, _)| [oid.as_bytes(), b"\n"]).flatten().copied().collect();
    git.git().args(["cat-file", "--batch"]).stdin(input).run_stream(move |pipe| {
        let mut reader = BufReader::new(pipe);
        let mut metas = HashMap::new();
        for job in jobs {
            let bytes = super::batch_object(&mut reader)?.unwrap_or_default();
            let text = std::str::from_utf8(&bytes).ok();
            let meta = match job.1 {
                Reads::Sidecar => Meta::Id(text.and_then(ItemId::from_text).map_or(Id::Unreadable, Id::Some)),
                Reads::Rule => Meta::Id(match text.map(|t| crate::instructions::explicit_id(t, Path::new("rule"))) {
                    Some(Ok(Some(id))) => Id::Some(id),
                    Some(Ok(None)) => Id::None,
                    _ => Id::Unreadable,
                }),
                Reads::Entries => Meta::Entries(text.and_then(entries).map(Arc::new)),
            };
            metas.insert(job, meta);
        }
        Ok(metas)
    })
}

/// The entries of a manifest (`[import.<name>]`) or lockfile
/// (`[skills.<name>]`), whatever else older versions kept in there.
fn entries(text: &str) -> Option<Entries> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let entries = table.get("import").or_else(|| table.get("skills")).and_then(toml::Value::as_table);
    let entries = entries.into_iter().flatten().filter(|(name, _)| crate::imports::validate_name(name).is_ok());
    Some(
        entries
            .map(|(name, entry)| {
                let id = entry.get("id").and_then(toml::Value::as_str).and_then(ItemId::from_text);
                (name.clone(), (id, entry.to_string()))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(author: &str, email: &str, subject: &str) -> Commit {
        Commit {
            id: "1".into(),
            parents: vec!["2".into()],
            at: 0,
            subject: subject.into(),
            author: author.into(),
            email: email.into(),
            machine: None,
        }
    }

    #[test]
    fn a_machine_is_named_only_by_what_sk1ll_itself_writes() {
        let section = Section::from(["personal/pdf/SKILL.md".into(), "personal/pdf/a".into(), "sk1ll.toml".into()]);
        let name = |c: &Commit, plain| machine(c, std::slice::from_ref(&section), plain).map(|m| (m.name, m.source));
        let source = |name: &str, source| Some((name.to_string(), source));
        for (author, email, subject, plain, expected) in [
            ("my laptop", "sk1ll@my-laptop", "x", true, source("my laptop", MachineSource::Author)),
            ("my laptop", "sk1ll@other", "x", true, None),
            (
                "me",
                "me@example.com",
                "commit pdf, manifest from laptop",
                true,
                source("laptop", MachineSource::Message),
            ),
            (
                "me",
                "me@example.com",
                "commit manifest, pdf from a from b",
                true,
                source("a from b", MachineSource::Message),
            ),
            // Someone's own words, a body, or items the commit didn't change.
            ("me", "me@example.com", "commit pdf from laptop", true, None),
            ("me", "me@example.com", "commit pdf, manifest from laptop", false, None),
            ("me", "me@example.com", "commit notes from laptop", true, None),
            ("me", "me@example.com", "update pdf, manifest from laptop", true, None),
        ] {
            assert_eq!(name(&commit(author, email, subject), plain), expected, "{author} {subject}");
        }
    }
}
