//! The recorded changes of this Machine's Assignment: compared, undone and
//! restored. The file they are in is the store's ([`crate::store::history`]).
//!
//! Readers take no engine mutex and write nothing. A Harness renamed between
//! two compared Assignments goes by its later name in both, and an earlier
//! Assignment is restored under the names of now.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use sk1ll_core::ItemId;
use sk1ll_core::assignment::{HarnessAssignment, ToggleKind};
use sk1ll_core::collections::{self, Collections};
use sk1ll_core::sync::{self, PlanOptions};
use sk1ll_proto::AssignmentUpdate;

use crate::local_api::{
    AssignedItem, AssignmentChangeDetails, AssignmentChangeView, AssignmentComparison, AssignmentHistory,
    AssignmentHistoryQuery, AssignmentOrigin, AssignmentOriginKind, AssignmentPoint, AssignmentRestorePreview,
    AssignmentToggle, ChangedCollection, ChangedSince, CompareAssignmentsRequest, DefaultChange, HarnessComparison,
    ItemRef, ItemToggleChange, NamedAssignment, PlacementView, RenameNamedAssignment, RestoreAssignmentRequest,
    RestoreTarget, SaveNamedAssignment,
};
use crate::store::AssignmentWrite;
use crate::store::history::{Change, Log, Past};

const PAGE: usize = 50;
const MAX_PAGE: usize = 200;
/// How many items, and collections, a change names in the list.
const NAMED_ITEMS: usize = 3;

/// The repo's items by ID, and its collections.
#[derive(Default)]
struct Names {
    items: BTreeMap<ItemId, ItemRef>,
    collections: Collections,
}

/// What a restore makes of the Assignment, before it is described.
struct Restored {
    now: Past,
    result: Assignment,
    changed_since: Vec<ChangedSince>,
    /// The restored Assignment; `None` for an undo.
    whole: bool,
    fingerprint: String,
}

impl Daemon {
    pub(crate) fn assignment_history(&self, query: &AssignmentHistoryQuery) -> Result<AssignmentHistory> {
        let log = self.store.recorded_changes()?;
        let names = self.item_names();
        let item = query.item.as_deref().map(|item| subject(item, &names)).transpose()?;
        let limit = query.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE);
        let mut changes = Vec::new();
        let mut more = false;
        for change in log.changes() {
            if query.before.is_some_and(|before| change.revision >= before)
                || query.origin.is_some_and(|origin| origin != AssignmentOriginKind::of(change.origin.as_ref()))
            {
                continue;
            }
            let comparison = compared(&log, change);
            if let Some(harness) = &query.harness {
                let current = |name: &String| log.current_name(name, change.revision).as_ref() == Some(harness);
                let renamed = change.renamed.as_ref().is_some_and(|r| current(&r.to));
                if !renamed && !comparison.as_ref().is_some_and(|c| c.harnesses.iter().any(|h| current(&h.harness))) {
                    continue;
                }
            }
            if let Some(ids) = &item {
                let harnesses = || comparison.iter().flat_map(|c| &c.harnesses);
                if !harnesses().flat_map(|h| &h.items).any(|i| ids.contains(&i.item.id))
                    && !harnesses().flat_map(|h| &h.collections).any(|c| ids.contains(&c.id))
                {
                    continue;
                }
            }
            if changes.len() == limit {
                more = true;
                break;
            }
            changes.push(change_view(change, comparison.as_ref(), &names));
        }
        Ok(AssignmentHistory { changes, more, revision: log.now()?.revision, problem: log.problem })
    }

    pub(crate) fn assignment_change(&self, revision: u64) -> Result<AssignmentChangeDetails> {
        let log = self.store.recorded_changes()?;
        let change = log.change(revision)?;
        let names = self.item_names();
        let view = change_view(change, compared(&log, change).as_ref(), &names);
        let (Some(before), Some(after)) = log.sides(change) else {
            return Ok(AssignmentChangeDetails { change: view, comparison: None });
        };
        let comparison = Some(self.comparison(&log, before, after, &names)?);
        Ok(AssignmentChangeDetails { change: view, comparison })
    }

    pub(crate) fn compare_assignments(&self, req: &CompareAssignmentsRequest) -> Result<AssignmentComparison> {
        let log = self.store.recorded_changes()?;
        self.comparison(&log, point(&log, &req.from)?, point(&log, &req.to)?, &self.item_names())
    }

    pub(crate) fn named_assignments(&self) -> Result<Vec<NamedAssignment>> {
        Ok(self.store.recorded_changes()?.snapshots())
    }

    pub(crate) fn save_named_assignment(&self, req: &SaveNamedAssignment) -> Result<Vec<NamedAssignment>> {
        self.edit_snapshots(|log| log.save_snapshot(&req.name, point(log, &req.from)?))
    }

    pub(crate) fn rename_named_assignment(&self, req: &RenameNamedAssignment) -> Result<Vec<NamedAssignment>> {
        self.edit_snapshots(|log| log.rename_snapshot(&req.name, &req.to))
    }

    pub(crate) fn delete_named_assignment(&self, name: &str) -> Result<Vec<NamedAssignment>> {
        self.edit_snapshots(|log| log.delete_snapshot(name))
    }

    /// Under the engine mutex: changes the named snapshots.
    fn edit_snapshots(&self, edit: impl FnOnce(&mut Log) -> Result<()>) -> Result<Vec<NamedAssignment>> {
        // A hand edit is a revision of its own before it is saved under a name.
        self.refresh_assignment()?;
        let mut log = self.store.recorded_changes()?;
        edit(&mut log)?;
        self.store.history.lock().save(&log)?;
        self.event(Event::Assignment { revision: self.applied().revision });
        Ok(log.snapshots())
    }

    /// A reader: what [`Daemon::restore_assignment`] would do.
    pub(crate) fn preview_assignment_restore(
        &self,
        req: &RestoreAssignmentRequest,
    ) -> Result<AssignmentRestorePreview> {
        let log = self.store.recorded_changes()?;
        let names = self.item_names();
        let mut restored = restored(&log, req)?;
        for since in &mut restored.changed_since {
            match since.kind {
                ToggleKind::Collection => {
                    since.collection = names.collections.get(&since.item.id).map(|c| c.name.clone());
                }
                _ => since.item.item = names.items.get(&since.item.id).cloned(),
            }
        }
        let Restored { now, result, changed_since, whole, fingerprint } = restored;
        let after = Past { assignment: result.clone(), ..now.clone() };
        let changes = self.comparison(&log, now.clone(), after, &names)?;
        let active = self.active_harnesses()?;
        let new = |name: &&String| {
            whole && now.assignment.harnesses.contains_key(*name) && !result.harnesses.contains_key(*name)
        };
        Ok(AssignmentRestorePreview {
            fingerprint,
            missing_harnesses: changes.harnesses.iter().filter(|h| !h.here).map(|h| h.harness.clone()).collect(),
            new_harnesses: active.iter().filter(new).cloned().collect(),
            changes,
            changed_since,
            placements: self
                .restore_placements(&now.assignment, &result)
                .inspect_err(|e| tracing::debug!("no placements in the preview: {e}"))
                .ok(),
        })
    }

    /// Under the engine mutex: makes a previewed undo or restore, as one
    /// revision, if it would still do what the preview said.
    pub(crate) fn restore_assignment(
        &self,
        eng: &mut Engine,
        req: &RestoreAssignmentRequest,
    ) -> Result<AssignmentUpdate> {
        let expected = req
            .fingerprint
            .as_deref()
            .ok_or_else(|| Error::BadRequest("a restore needs its preview's fingerprint".into()))?;
        self.require_repo()?;
        self.lock_repo(eng)?;
        self.refresh_assignment()?;
        let restored = restored(&self.store.recorded_changes()?, req)?;
        if restored.fingerprint != expected {
            return Err(Error::Conflict("the Assignment changed since the preview; preview again".into()));
        }
        let origin = match req.target {
            RestoreTarget::Undo { revision } => AssignmentOrigin::Undo { revision },
            RestoreTarget::Revision { .. } | RestoreTarget::Snapshot { .. } => AssignmentOrigin::Restore,
        };
        let expected = restored.now.revision;
        let write = AssignmentWrite::Replace { assignment: restored.result, expected };
        self.store.write(self, eng, &write, &origin)
    }

    /// What a sync with `result` does that one with `now` doesn't.
    fn restore_placements(&self, now: &Assignment, result: &Assignment) -> Result<Vec<PlacementView>> {
        if now == result {
            return Ok(Vec::new());
        }
        let repo = Repo::open(self.repo_root())?;
        Self::require_sync_ready(&repo)?;
        let harnesses = self.preview_config()?.0.harnesses();
        let plan = |assignment| -> Result<Vec<PlacementView>> {
            let actions = sync::plan_cached(&repo, &harnesses, assignment, PlanOptions::default(), &self.hashes)?;
            Ok(actions.iter().map(placement_view).collect())
        };
        let before = plan(now)?;
        Ok(plan(result)?.into_iter().filter(|placement| !before.contains(placement)).collect())
    }

    /// The items of the repo by ID, and its collections; none if they can't
    /// be read, which leaves them unnamed.
    fn item_names(&self) -> Names {
        let items = Repo::open(self.repo_root()).and_then(|repo| repo.item_ids()).unwrap_or_else(|e| {
            tracing::debug!("the Assignment history names no items: {e}");
            Vec::new()
        });
        Names {
            items: items.into_iter().filter_map(|(item, id)| Some((id?, item))).collect(),
            collections: Collections::load(self.repo_root()).unwrap_or_default(),
        }
    }

    fn active_harnesses(&self) -> Result<BTreeSet<String>> {
        Ok(self.preview_config()?.0.harnesses().into_keys().collect())
    }

    /// What differs from `before` to `after`, items named and those that
    /// only follow a changed default included.
    fn comparison(&self, log: &Log, before: Past, after: Past, names: &Names) -> Result<AssignmentComparison> {
        let named_at = before.named_at.max(after.named_at);
        let renamed = log.renames(before.named_at.min(after.named_at), named_at).cloned().collect();
        let (before, after) = (log.renamed_to(before, named_at), log.renamed_to(after, named_at));
        // The compared names may be older than those of now.
        let active = self.active_harnesses()?;
        let here = |name: &str| log.current_name(name, named_at).is_some_and(|name| active.contains(&name));
        let same = active.iter().filter(|name| log.current_name(name, named_at).as_ref() == Some(name)).cloned();
        let mut comparison = compare(&before, &after, &same.collect(), names);
        for harness in &mut comparison.harnesses {
            harness.here = here(&harness.harness);
        }
        Ok(AssignmentComparison { renamed, ..comparison })
    }
}

fn point(log: &Log, point: &AssignmentPoint) -> Result<Past> {
    match point {
        AssignmentPoint::Now => log.now(),
        AssignmentPoint::Revision { revision } => log.revision(*revision),
        AssignmentPoint::Snapshot { name } => log.snapshot(name),
    }
}

/// The IDs a query's `item` means: an item's and those of the collections it
/// is in now, which may have turned it on or off, or a collection's own.
fn subject(item: &str, names: &Names) -> Result<BTreeSet<ItemId>> {
    let unknown = || {
        Error::BadRequest(format!("no item `{item}`; give `skill:<name>`, `rule:<name>`, `collection:<name>` or an ID"))
    };
    if let Some(name) = item.strip_prefix("collection:") {
        let all = names.collections.iter().map(|c| (&c.id, c.name.as_str(), c.id.clone()));
        return Ok(BTreeSet::from([collections::find(all, name)?]));
    }
    let id = match names.items.iter().find(|(_, named)| named.to_string() == item) {
        Some((id, _)) => id.clone(),
        None if item.starts_with("skill:") || item.starts_with("rule:") => return Err(unknown()),
        None => item.parse().map_err(|_| unknown())?,
    };
    Ok(names.collections.of(&id).map(|c| c.id.clone()).chain([id.clone()]).collect())
}

/// What `change` changed, by its entries alone.
fn compared(log: &Log, change: &Change) -> Option<AssignmentComparison> {
    let (Some(before), Some(after)) = log.sides(change) else { return None };
    let before = log.renamed_to(before, after.named_at);
    Some(compare(&before, &after, &BTreeSet::new(), &Names::default()))
}

fn change_view(change: &Change, comparison: Option<&AssignmentComparison>, names: &Names) -> AssignmentChangeView {
    let harnesses = comparison.map_or(&[][..], |c| &c.harnesses);
    let mut items = Vec::<AssignedItem>::new();
    for toggle in harnesses.iter().flat_map(|h| &h.items).filter(|i| i.before != i.after) {
        if items.len() < NAMED_ITEMS && !items.iter().any(|i| i.id == toggle.item.id) {
            items.push(named(&toggle.item.id, names));
        }
    }
    let mut collections = Vec::<ChangedCollection>::new();
    for change in harnesses.iter().flat_map(|h| &h.collections) {
        if collections.len() < NAMED_ITEMS && !collections.iter().any(|c| c.id == change.id) {
            let name = names.collections.get(&change.id).map(|c| c.name.clone());
            collections.push(ChangedCollection { id: change.id.clone(), name });
        }
    }
    let values = |h: &HarnessComparison| {
        usize::from(h.new_skills_default.is_some())
            + usize::from(h.new_rules_default.is_some())
            + h.collections.len()
            + h.items.iter().filter(|i| i.before != i.after).count()
    };
    let new_harnesses = comparison.is_some_and(|c| c.new_harnesses_default.is_some());
    AssignmentChangeView {
        revision: change.revision,
        previous: change.previous,
        at: change.at,
        origin: change.origin.clone(),
        renamed: change.renamed.clone(),
        harnesses: harnesses.iter().map(|h| h.harness.clone()).collect(),
        items,
        collections,
        values: harnesses.iter().map(values).sum::<usize>() + usize::from(new_harnesses),
        complete: change.previous.is_none() || comparison.is_some(),
    }
}

fn named(id: &ItemId, names: &Names) -> AssignedItem {
    AssignedItem { id: id.clone(), item: names.items.get(id).cloned() }
}

fn default_change(before: bool, after: bool) -> Option<DefaultChange> {
    (before != after).then_some(DefaultChange { before, after })
}

/// Compares every Harness either has an entry for, and the `active` ones:
/// without an entry they follow the default for new Harnesses. An item in
/// `names` without a toggle in either is listed if a collection or a default
/// turns it on or off. What a collection holds is not in an Assignment, so
/// both sides are compared with what it holds now.
fn compare(before: &Past, after: &Past, active: &BTreeSet<String>, names: &Names) -> AssignmentComparison {
    let (from, to) = (before.revision, after.revision);
    let (before, after) = (&before.assignment, &after.assignment);
    let harnesses: BTreeSet<_> = before.harnesses.keys().chain(after.harnesses.keys()).chain(active).collect();
    let compared = harnesses.into_iter().filter_map(|name| {
        let (b, a) = (before.harness(name), after.harness(name));
        let mut ids: BTreeSet<(ToggleKind, &ItemId)> = BTreeSet::new();
        for set in [b, a] {
            ids.extend(set.skills.keys().map(|id| (ToggleKind::Skill, id)));
            ids.extend(set.rules.keys().map(|id| (ToggleKind::Rule, id)));
        }
        ids.extend(names.items.iter().filter_map(|(id, item)| match item {
            ItemRef::Skill(_) => Some((ToggleKind::Skill, id)),
            ItemRef::Rule(_) => Some((ToggleKind::Rule, id)),
            _ => None,
        }));
        let on = |set: &HarnessAssignment, kind, id| match kind {
            ToggleKind::Skill => set.skill_enabled(Some(id), &names.collections),
            _ => set.rule_enabled(Some(id), &names.collections),
        };
        let items: Vec<_> = ids
            .into_iter()
            .map(|(kind, id)| ItemToggleChange {
                item: named(id, names),
                kind,
                before: b.value(kind, Some(id)),
                after: a.value(kind, Some(id)),
                on_before: on(b, kind, id),
                on_after: on(a, kind, id),
            })
            .filter(|i| i.before != i.after || i.on_before != i.on_after)
            .collect();
        let (own_before, own_after) = (before.harnesses.contains_key(name), after.harnesses.contains_key(name));
        let comparison = HarnessComparison {
            harness: name.clone(),
            here: false,
            own_before,
            own_after,
            new_skills_default: default_change(b.new_skills_default, a.new_skills_default),
            new_rules_default: default_change(b.new_rules_default, a.new_rules_default),
            collections: names.collections.changes(b, a),
            items,
        };
        (b != a || own_before != own_after || !comparison.items.is_empty()).then_some(comparison)
    });
    AssignmentComparison {
        from,
        to,
        renamed: Vec::new(),
        new_harnesses_default: default_change(before.new_harnesses_default, after.new_harnesses_default),
        harnesses: compared.collect(),
    }
}

/// The Assignment `req` makes of the present one.
fn restored(log: &Log, req: &RestoreAssignmentRequest) -> Result<Restored> {
    let now = log.now()?;
    let mut changed_since = Vec::new();
    let (result, whole) = match &req.target {
        RestoreTarget::Undo { revision } => {
            let change = log.change(*revision)?;
            if let Some(renamed) = &change.renamed {
                return Err(Error::BadRequest(format!(
                    "revision {revision} renamed Harness `{0}` to `{1}`, in machine.toml too; rename it back with \
                     `sk1ll harnesses rename {1} {0}`",
                    renamed.from, renamed.to
                )));
            }
            if change.previous.is_none() {
                return Err(Error::BadRequest(format!(
                    "the history starts at revision {revision}, so there is nothing before it to go back to"
                )));
            }
            let (Some(before), Some(after)) = log.sides(change) else {
                return Err(Error::Conflict(format!("the change that made revision {revision} could not be read")));
            };
            let (before, after) = (log.renamed_to(before, now.named_at), log.renamed_to(after, now.named_at));
            let include = req.include.iter().collect();
            let result = undo(&before.assignment, &after.assignment, &now.assignment, &include, &mut changed_since);
            (result, false)
        }
        RestoreTarget::Revision { revision } => {
            (log.renamed_to(log.revision(*revision)?, now.named_at).assignment, true)
        }
        RestoreTarget::Snapshot { name } => (log.renamed_to(log.snapshot(name)?, now.named_at).assignment, true),
    };
    let made_from = serde_json::to_string(&(now.revision, &now.assignment, &result, &req.target))
        .map_err(|e| Error::Internal(e.into()))?;
    let fingerprint = sk1ll_core::hash::hash_str(&made_from);
    Ok(Restored { now, result, changed_since, whole, fingerprint })
}

/// Takes the change from `before` to `after` back in `now`. A Harness that
/// is still as the change left it goes back whole, its entry included, so
/// undoing the last change restores exactly what was there. In any other,
/// each value the change set goes back if it still has that value; one that
/// was changed again is `changed_since`, and goes back only if in `include`.
fn undo(
    before: &Assignment,
    after: &Assignment,
    now: &Assignment,
    include: &BTreeSet<&AssignmentToggle>,
    changed_since: &mut Vec<ChangedSince>,
) -> Assignment {
    let mut result = now.clone();
    // A default has two values, so one that no longer has the change's is back already.
    if before.new_harnesses_default != after.new_harnesses_default {
        result.new_harnesses_default = before.new_harnesses_default;
    }
    let names: BTreeSet<_> = before.harnesses.keys().chain(after.harnesses.keys()).collect();
    for name in names {
        let (was, made, is) = (before.harnesses.get(name), after.harnesses.get(name), now.harnesses.get(name));
        if was == made || is == was {
            continue;
        }
        if is == made {
            match was {
                Some(was) => drop(result.harnesses.insert(name.clone(), was.clone())),
                None => drop(result.harnesses.remove(name)),
            }
            continue;
        }
        let (was_set, made_set, is_set) = (before.harness(name), after.harness(name), now.harness(name));
        let mut set = is_set.clone();
        if was_set.new_skills_default != made_set.new_skills_default {
            set.new_skills_default = was_set.new_skills_default;
        }
        if was_set.new_rules_default != made_set.new_rules_default {
            set.new_rules_default = was_set.new_rules_default;
        }
        for (kind, was, made, is) in [
            (ToggleKind::Skill, &was_set.skills, &made_set.skills, &mut set.skills),
            (ToggleKind::Rule, &was_set.rules, &made_set.rules, &mut set.rules),
            (ToggleKind::Collection, &was_set.collections, &made_set.collections, &mut set.collections),
        ] {
            let ids: BTreeSet<_> = was.keys().chain(made.keys()).collect();
            for id in ids {
                let (old, new, current) = (was.get(id).copied(), made.get(id).copied(), is.get(id).copied());
                if old == new || current == old {
                    continue;
                }
                if current != new {
                    let toggle = AssignmentToggle { harness: name.clone(), kind, id: id.clone() };
                    let included = include.contains(&toggle);
                    changed_since.push(ChangedSince {
                        harness: name.clone(),
                        kind,
                        item: AssignedItem { id: id.clone(), item: None },
                        collection: None,
                        before: old,
                        now: current,
                        included,
                    });
                    if !included {
                        continue;
                    }
                }
                match old {
                    Some(on) => is.insert(id.clone(), on),
                    None => is.remove(id),
                };
            }
        }
        if is.is_none() && set == *is_set {
            continue;
        }
        // The change gave it its entry, which nothing needs any more.
        if was.is_none() && set == HarnessAssignment::uniform(result.new_harnesses_default) {
            result.harnesses.remove(name);
        } else {
            result.harnesses.insert(name.clone(), set);
        }
    }
    result
}
