//! Requirements as a graph, and what they come to in each Harness.
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use super::file::find;
use super::{
    CollectionName, DeletionImpact, HarnessRequirements, Incoming, ItemRelations, LinkKind, Outgoing, References,
    RelationKind, RelationSummary, Relations, RelationsView, Unmet, UnmetWhy,
};
use crate::collections::Inventory;
use crate::{Assignment, Collections, Harness, ItemId, ItemRef, Rule};

/// One end of a requirement.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Needed {
    item: ItemRef,
    /// Its index in the inventory; `None`: the repo lacks it.
    at: Option<usize>,
}

/// What requires what, among the items of an inventory.
#[derive(Debug, Clone)]
pub struct Graph {
    items: Vec<ItemRef>,
    requires: Vec<Vec<Needed>>,
}

impl Graph {
    pub fn new(items: &Inventory, relations: &Relations) -> Self {
        let index: HashMap<&ItemRef, usize> = items.iter().enumerate().map(|(at, (item, _))| (item, at)).collect();
        let needed = |at: usize, id: &Option<ItemId>| {
            let targets = id.as_ref().map(|id| relations.of(id)).unwrap_or_default();
            let needed =
                targets.iter().filter(|target| target.kind == RelationKind::Requires).map(|target| {
                    match find(items, target) {
                        Some((item, _)) => Needed { item: item.clone(), at: index.get(item).copied() },
                        None => Needed { item: target.item.clone(), at: None },
                    }
                });
            // Sorted, so that answers don't depend on the file's order. A
            // target that took this item's name is no requirement of itself.
            needed.filter(|needed| needed.at != Some(at)).collect::<BTreeSet<_>>().into_iter().collect()
        };
        let requires = items.iter().enumerate().map(|(at, (_, id))| needed(at, id)).collect();
        Self { items: items.iter().map(|(item, _)| item.clone()).collect(), requires }
    }

    /// Everything `start` needs, itself or through others, each with the
    /// items on a shortest way to it, nearest first.
    fn needs(&self, start: usize) -> Vec<(&Needed, Vec<ItemRef>)> {
        let mut seen: BTreeMap<&ItemRef, Option<usize>> = BTreeMap::from([(&self.items[start], None)]);
        let mut queue = VecDeque::from([start]);
        let mut found = Vec::new();
        while let Some(from) = queue.pop_front() {
            for needed in &self.requires[from] {
                if seen.contains_key(&needed.item) {
                    continue;
                }
                seen.insert(&needed.item, Some(from));
                let mut via = Vec::new();
                let mut step = from;
                while step != start {
                    via.push(self.items[step].clone());
                    step = seen[&self.items[step]].unwrap_or(start);
                }
                via.reverse();
                found.push((needed, via));
                queue.extend(needed.at);
            }
        }
        found
    }

    /// The items that require `target`, themselves or through others.
    pub fn required_by(&self, target: &ItemRef) -> Vec<ItemRef> {
        let mut found = BTreeSet::new();
        let mut queue = vec![target];
        while let Some(target) = queue.pop() {
            for (item, needs) in self.items.iter().zip(&self.requires) {
                if needs.iter().any(|needed| needed.item == *target) && found.insert(item) {
                    queue.push(item);
                }
            }
        }
        found.remove(target);
        found.into_iter().cloned().collect()
    }

    /// Requirements that go in a circle: for each that is part of one, a
    /// shortest. Each once, starting with its first item by name.
    pub fn cycles(&self) -> Vec<Vec<ItemRef>> {
        let mut cycles = BTreeSet::new();
        for from in 0..self.items.len() {
            for to in self.requires[from].iter().filter_map(|needed| needed.at) {
                let back = self.needs(to).into_iter().find(|(needed, _)| needed.at == Some(from));
                if let Some((_, via)) = back {
                    let mut cycle = vec![self.items[from].clone(), self.items[to].clone()];
                    cycle.extend(via);
                    let first = (0..cycle.len()).min_by_key(|at| &cycle[*at]).unwrap_or(0);
                    cycle.rotate_left(first);
                    cycles.insert(cycle);
                }
            }
        }
        cycles.into_iter().collect()
    }
}

/// A Harness, as far as it matters to what it can take.
#[derive(Debug, Clone)]
pub struct Place {
    pub name: String,
    pub kind: Option<String>,
    pub skills: bool,
    pub rules: bool,
}

impl Place {
    pub fn of(name: &str, harness: &Harness) -> Self {
        Self {
            name: name.into(),
            kind: harness.kind.clone(),
            skills: harness.skills_dir().is_some(),
            rules: harness.instructions_file().is_some(),
        }
    }
}

/// Everything that decides which item is on where, and what it needs: now,
/// or as a change would have it.
#[derive(Debug, Clone)]
pub struct Scene {
    pub items: Vec<(ItemRef, Option<ItemId>)>,
    /// For their `harnesses:`; one that isn't here goes everywhere.
    pub rules: Vec<Rule>,
    pub relations: Relations,
    pub collections: Collections,
    pub assignment: Assignment,
    pub places: Vec<Place>,
}

impl Scene {
    pub fn graph(&self) -> Graph {
        Graph::new(&self.items, &self.relations)
    }

    /// Whether the item can go to the Harness at all.
    fn takes(&self, place: &Place, (item, id): &(ItemRef, Option<ItemId>)) -> bool {
        match item {
            ItemRef::Rule(name) => {
                let by_id = self.rules.iter().find(|rule| id.is_some() && rule.id == *id);
                let rule = by_id.or_else(|| self.rules.iter().find(|rule| rule.name == *name));
                place.rules && rule.is_none_or(|rule| rule.applies_to(&place.name, place.kind.as_deref()))
            }
            _ => place.skills,
        }
    }

    fn enabled(&self, place: &Place, (item, id): &(ItemRef, Option<ItemId>)) -> bool {
        let harness = self.assignment.harness(&place.name);
        self.collections.resolve(harness, matches!(item, ItemRef::Rule(_)), id.as_ref()).enabled
    }

    /// The items a Harness gets.
    pub fn on(&self, place: &Place) -> BTreeSet<ItemRef> {
        let on = self.items.iter().filter(|item| self.takes(place, item) && self.enabled(place, item));
        on.map(|(item, _)| item.clone()).collect()
    }

    /// What the item at `at` needs and a Harness doesn't get, whether or not
    /// the item itself is on there.
    fn unmet_at(&self, graph: &Graph, place: &Place, at: usize) -> Vec<Unmet> {
        let unmet = graph.needs(at).into_iter().filter_map(|(needed, via)| {
            let why = match needed.at.map(|at| &self.items[at]) {
                None => UnmetWhy::Missing,
                Some(item) if !self.takes(place, item) => UnmetWhy::NotApplicable,
                Some(item) if !self.enabled(place, item) => UnmetWhy::Off,
                Some(_) => return None,
            };
            Some(Unmet { needs: needed.item.clone(), why, via })
        });
        unmet.collect()
    }

    /// [`Self::unmet_at`] of every item that is on in a Harness, without
    /// those that lack nothing.
    pub fn unmet(&self, graph: &Graph, place: &Place) -> BTreeMap<ItemRef, Vec<Unmet>> {
        let on = self.on(place);
        let items = self.items.iter().enumerate().filter(|(_, (item, _))| on.contains(item));
        items
            .map(|(at, (item, _))| (item.clone(), self.unmet_at(graph, place, at)))
            .filter(|(_, unmet)| !unmet.is_empty())
            .collect()
    }

    /// The requirements that are met in a Harness here and aren't in
    /// `after`, of the items on there then.
    pub fn newly_unmet(&self, after: &Scene, place: &Place) -> Vec<(ItemRef, Unmet)> {
        let (graph, mut lost) = (self.graph(), Vec::new());
        for (item, unmet) in after.unmet(&after.graph(), place) {
            let at = self.items.iter().position(|(found, _)| *found == item);
            let before = at.map(|at| self.unmet_at(&graph, place, at)).unwrap_or_default();
            let new = unmet.into_iter().filter(|u| !before.iter().any(|b| b.needs == u.needs));
            lost.extend(new.map(|unmet| (item.clone(), unmet)));
        }
        lost
    }

    fn collections_of(&self, id: Option<&ItemId>) -> Vec<CollectionName> {
        let of = id.into_iter().flat_map(|id| self.collections.of(id));
        let mut names: Vec<_> = of.map(|c| CollectionName { id: c.id.clone(), name: c.name.clone() }).collect();
        names.sort_by_cached_key(|c| (c.name.to_lowercase(), c.id.clone()));
        names
    }

    /// What an item declares, then what its text only refers to.
    fn outgoing(&self, item: &ItemRef, id: Option<&ItemId>, references: &References) -> Vec<Outgoing> {
        let mut links: Vec<Outgoing> = Vec::new();
        for target in id.map(|id| self.relations.of(id)).unwrap_or_default() {
            let now = find(&self.items, target);
            let name = now.map_or(&target.item, |(item, _)| item);
            let link = Outgoing {
                kind: match target.kind {
                    RelationKind::Requires => LinkKind::Requires,
                    RelationKind::Recommends => LinkKind::Recommends,
                },
                target: name.clone(),
                id: now.map_or_else(|| target.id.clone(), |(_, id)| id.clone()),
                present: now.is_some(),
                source: target.source.clone().filter(|_| now.is_none()),
                evidence: references.between(item, name).to_vec(),
            };
            // Two that came to mean one item are one link, the stronger.
            match links.iter_mut().find(|other| other.target == link.target) {
                Some(other) if link.kind < other.kind => *other = link,
                Some(_) => {}
                None if link.target != *item => links.push(link),
                None => {}
            }
        }
        for (target, evidence) in references.of(item) {
            if links.iter().any(|link| link.target == *target) {
                continue;
            }
            let now = self.items.iter().find(|(item, _)| item == target);
            links.push(Outgoing {
                kind: LinkKind::Refers,
                target: target.clone(),
                id: now.and_then(|(_, id)| id.clone()),
                present: now.is_some(),
                source: None,
                evidence: evidence.to_vec(),
            });
        }
        links.sort_by(|a, b| (a.kind, &a.target).cmp(&(b.kind, &b.target)));
        links
    }

    /// Everything about one item; `None` if the repo lacks it.
    pub fn item(&self, item: &ItemRef, references: &References, problem: Option<String>) -> Option<ItemRelations> {
        let at = self.items.iter().position(|(found, _)| found == item)?;
        let id = self.items[at].1.clone();
        let graph = self.graph();
        let mut incoming = Vec::new();
        for (other, other_id) in self.items.iter().filter(|(other, _)| other != item) {
            let links = self.outgoing(other, other_id.as_ref(), references);
            if let Some(link) = links.into_iter().find(|link| link.target == *item) {
                incoming.push(Incoming {
                    kind: link.kind,
                    item: other.clone(),
                    id: other_id.clone(),
                    evidence: link.evidence,
                });
            }
        }
        incoming.sort_by(|a, b| (a.kind, &a.item).cmp(&(b.kind, &b.item)));
        let by = |kind| incoming.iter().filter(|i| i.kind == kind).map(|i| i.item.clone()).collect();
        let harnesses: Vec<HarnessRequirements> = self
            .places
            .iter()
            .filter(|place| self.takes(place, &self.items[at]))
            .map(|place| HarnessRequirements {
                harness: place.name.clone(),
                enabled: self.enabled(place, &self.items[at]),
                unmet: self.unmet_at(&graph, place, at),
            })
            .collect();
        let collections = self.collections_of(id.as_ref());
        let mut cycles: Vec<_> = graph.cycles().into_iter().filter(|cycle| cycle.contains(item)).collect();
        for cycle in &mut cycles {
            let start = cycle.iter().position(|other| other == item).unwrap_or(0);
            cycle.rotate_left(start);
        }
        Some(ItemRelations {
            item: item.clone(),
            outgoing: self.outgoing(item, id.as_ref(), references),
            cycles,
            deletion: DeletionImpact {
                required_by: graph.required_by(item),
                recommended_by: by(LinkKind::Recommends),
                referred_by: by(LinkKind::Refers),
                harnesses: harnesses.iter().filter(|h| h.enabled).map(|h| h.harness.clone()).collect(),
                collections: collections.clone(),
            },
            id,
            incoming,
            collections,
            harnesses,
            problem,
        })
    }

    /// Every item in brief.
    pub fn view(&self, references: &References, problem: Option<String>) -> RelationsView {
        let graph = self.graph();
        let unmet: Vec<_> = self.places.iter().map(|place| (&place.name, self.unmet(&graph, place))).collect();
        let summary = |(at, (item, id)): (usize, &(ItemRef, Option<ItemId>))| {
            let requires = &graph.requires[at];
            let links = self.outgoing(item, id.as_ref(), references);
            RelationSummary {
                item: item.clone(),
                id: id.clone(),
                requires: requires.iter().map(|needed| needed.item.clone()).collect(),
                missing: requires.iter().filter(|n| n.at.is_none()).map(|needed| needed.item.clone()).collect(),
                unmet_in: unmet.iter().filter(|(_, by)| by.contains_key(item)).map(|(h, _)| (*h).clone()).collect(),
                suggestions: links.iter().filter(|link| link.kind == LinkKind::Refers).count(),
            }
        };
        let mut items: Vec<_> = self.items.iter().enumerate().map(summary).collect();
        items.sort_by(|a, b| a.item.cmp(&b.item));
        RelationsView { items, cycles: graph.cycles(), problem }
    }
}
