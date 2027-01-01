//! Relations of the repo's items, and what a change would do to them. All
//! but [`Daemon::edit_relations`] only read.
use super::*;
use std::sync::Arc;

use sk1ll_core::explain::Subject;
use sk1ll_core::relations::{self, Place, Relations, Scene};
use sk1ll_core::{Collection, Collections, ItemId, ItemRef, Repo};

use crate::error::{Error, Result};
use crate::local_api::{
    EditRelations, HarnessImpact, Impact, ItemRelations, NewlyUnmet, PlannedChange, RelatedImport, RelatedImports,
    RelatedImportsRequest, RelationsView, RenameItemRequest,
};
use crate::store::{apply_in_memory, needs_collections, unknown_harness};

impl Daemon {
    pub(crate) fn relations(&self) -> Result<RelationsView> {
        self.require_repo()?;
        let repo = Repo::open(self.repo_root())?;
        let (scene, problem) = self.scene(&repo)?;
        Ok(scene.view(&relations::references(&repo, &repo.skills()?, &scene.rules)?, problem))
    }

    pub(crate) fn item_relations(&self, input: &str) -> Result<ItemRelations> {
        self.require_repo()?;
        let repo = Repo::open(self.repo_root())?;
        let found = Subject::find(self.repo_root(), input)?;
        match found.map(|subject| self.relations_of(&repo, &subject.item)).transpose()?.flatten() {
            Some(relations) => Ok(relations),
            None => Err(super::explain::unknown_item(Some(&repo), &self.preview_config()?.0, input)),
        }
    }

    fn relations_of(&self, repo: &Repo, item: &ItemRef) -> Result<Option<ItemRelations>> {
        let (scene, problem) = self.scene(repo)?;
        Ok(scene.item(item, &relations::references(repo, &repo.skills()?, &scene.rules)?, problem))
    }

    pub(crate) fn edit_relations(&self, eng: &mut Engine, req: &EditRelations) -> Result<ItemRelations> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let repo = Repo::open(self.repo_root())?;
        // They go by Item ID, so a hand-made item gets its ID first.
        repo.assign_missing_ids()?;
        relations::edit(&repo, req)?;
        self.reconcile(eng)?;
        let edited = self.relations_of(&repo, &req.item)?;
        edited.ok_or_else(|| Error::NotFound(format!("no skill or rule `{}` in the skills repo", req.item)))
    }

    /// Before a rename: relations that only name the item follow it. Those
    /// that can't be read or written are no reason not to rename.
    pub(super) fn keep_relations(&self, repo: &Repo, req: &RenameItemRequest) {
        let item = match req.kind.as_str() {
            "skill" => ItemRef::Skill(req.name.clone()),
            _ => ItemRef::Rule(req.name.clone()),
        };
        if let Err(e) = relations::keep_for_rename(repo, &item) {
            tracing::warn!("keeping the relations of {item} through its rename: {e}");
        }
    }

    /// This Machine as the next sync would have it, and why it isn't known
    /// in full.
    fn scene(&self, repo: &Repo) -> Result<(Scene, Option<String>)> {
        let (config, assignment) = self.preview_config()?;
        let mut problems = Vec::new();
        let collections = or_default(Collections::load(repo.root()), &mut problems);
        let relations = or_default(Relations::load(repo.root()), &mut problems);
        let scene = Scene {
            items: repo.item_ids()?,
            rules: repo.rules()?,
            relations,
            collections,
            assignment,
            places: config.harnesses().iter().map(|(name, harness)| Place::of(name, harness)).collect(),
        };
        Ok((scene, joined(problems)))
    }

    /// A linked Machine as it last reported itself.
    fn linked_scene(&self, repo: &Repo, machine: &str) -> Result<(Option<Scene>, Option<String>)> {
        let link = self.find_peer(machine)?;
        let Some(state) = link.state else {
            return Ok((None, Some(format!("`{}` hasn't reported what it has yet", link.name))));
        };
        let (report, assignment) = (state.report, state.assignment.assignment);
        let mut problems = Vec::new();
        if !report.inventory_complete {
            let why = report.inventory_error.map(|e| format!(": {e}")).unwrap_or_default();
            problems.push(format!("`{}` couldn't list all of its items{why}", link.name));
        }
        if report.collections.is_none() && assignment.harnesses.values().any(|h| !h.collections.is_empty()) {
            problems.push(format!("`{}` didn't report its collections, which its Assignment uses", link.name));
        }
        let relations = or_default(Relations::load(repo.root()), &mut problems);
        let reported = report.collections.unwrap_or_default().into_iter();
        let collections = reported.fold(Collections::default(), |all, c| {
            all.with(Collection { id: c.id, name: c.name, description: None, items: c.items.into_iter().collect() })
        });
        let scene = Scene {
            items: report.items.into_iter().map(|item| (item.item, Some(item.id))).collect(),
            // It doesn't report a Rule's `harnesses:`, nor what a Harness
            // can take: the Rule here is most likely the same.
            rules: repo.rules()?,
            relations,
            collections,
            assignment,
            places: report
                .harnesses
                .into_iter()
                .map(|h| Place { name: h.name, kind: h.kind, skills: true, rules: true })
                .collect(),
        };
        Ok((Some(scene), joined(problems)))
    }

    /// What `change` would turn on and off, and which requirements that are
    /// met now it would leave unmet. Writes nothing.
    pub(crate) fn impact(&self, change: &PlannedChange) -> Result<Impact> {
        self.require_repo()?;
        let repo = Repo::open(self.repo_root())?;
        let machine = match change {
            PlannedChange::Assignment { machine, .. } => machine.as_deref().filter(|id| *id != self.machine_id),
            _ => None,
        };
        let (scene, mut problem) = match machine {
            Some(machine) => self.linked_scene(&repo, machine)?,
            None => {
                let (scene, problem) = self.scene(&repo)?;
                (Some(scene), problem)
            }
        };
        let Some(mut before) = scene else { return Ok(Impact { problem, ..Impact::default() }) };
        // The write gives each item an Item ID first, so one without is
        // told apart here too.
        if !repo.pull_pending()? {
            for (item, id) in before.items.iter_mut().filter(|(_, id)| id.is_none()) {
                *id = ItemId::from_text(&format!("unassigned {item}"));
            }
        }
        let mut after = before.clone();
        let mut required_by = Vec::new();
        let is_place = |name: &str| before.places.iter().any(|place| place.name == name);
        match change {
            PlannedChange::Assignment { changes, .. } => {
                let needed = needs_collections(&before.assignment, changes);
                if machine.is_none() && needed {
                    // The write would fail as well.
                    Collections::load(repo.root())?;
                }
                let collections = before.collections.clone();
                let sets = changes
                    .changes
                    .iter()
                    .filter_map(|c| c.item_id.as_ref().filter(|_| c.kind == sk1ll_core::ToggleKind::Collection));
                if let Some(id) = sets.into_iter().find(|id| machine.is_some() && collections.get(id).is_none()) {
                    let unknown = format!("the other Machine reported no collection with the ID `{id}`");
                    problem = joined(problem.into_iter().chain([unknown]).collect());
                }
                apply_in_memory(&mut after.assignment, changes, &before.items, collections, is_place)?;
            }
            PlannedChange::Harness { harness, enabled } => {
                if !is_place(harness) {
                    return Err(unknown_harness(harness));
                }
                after.assignment.set_harness(harness, *enabled);
            }
            PlannedChange::DeleteItem { item } => {
                let at = before.items.iter().position(|(found, _)| found == item);
                let at = at.ok_or_else(|| Error::NotFound(format!("no skill or rule `{item}` in the skills repo")))?;
                after.items.remove(at);
                // Without the personal skill, the Import of its name is used.
                let shadowed = repo
                    .skills()?
                    .into_iter()
                    .any(|skill| skill.shadows_import && matches!(item, ItemRef::Skill(name) if *name == skill.name));
                if shadowed {
                    let id = repo.manifest.import.get(item.name()).and_then(|import| import.id.clone());
                    after.items.push((item.clone(), id));
                } else {
                    required_by = before.graph().required_by(item);
                }
            }
            PlannedChange::EditCollection { edit } => {
                let edited = Collections::load(repo.root())?.edited(&before.items, edit)?;
                after.collections = before.collections.with(edited);
            }
            PlannedChange::DeleteCollection { id } => {
                if Collections::load(repo.root())?.get(id).is_none() {
                    return Err(Error::NotFound(format!("no collection with the ID `{id}`")));
                }
                after.collections = before.collections.without(id);
            }
        }
        let mut harnesses = Vec::new();
        for place in &before.places {
            let (was, is) = (before.on(place), after.on(place));
            let unmet = before.newly_unmet(&after, place).into_iter().map(|(item, unmet)| NewlyUnmet { item, unmet });
            let impact = HarnessImpact {
                harness: place.name.clone(),
                on: is.difference(&was).cloned().collect(),
                off: was.difference(&is).cloned().collect(),
                unmet: unmet.collect(),
            };
            if !(impact.on.is_empty() && impact.off.is_empty() && impact.unmet.is_empty()) {
                harnesses.push(impact);
            }
        }
        Ok(Impact { harnesses, required_by, problem })
    }

    /// What the skills to import mention, from the commit that was fetched
    /// to resolve them.
    pub(crate) async fn related_imports(self: &Arc<Self>, req: RelatedImportsRequest) -> Result<RelatedImports> {
        let (root, items) = self
            .reading(|d| {
                let root = d.import_root()?;
                let items = Repo::open(&root)?.item_ids()?;
                Ok((root, items.into_iter().map(|(item, _)| item).collect::<Vec<_>>()))
            })
            .await?;
        super::import::unlocked(move || {
            let found = relations::related(&root, &req.source, &req.commit, &req.paths, &items)?;
            let installed = |name: &str| items.iter().find(|i| matches!(i, ItemRef::Skill(n) if n == name)).cloned();
            let related = found.into_iter().map(|r| RelatedImport {
                installed: installed(&r.name),
                name: r.name,
                path: r.path,
                description: r.description,
                mentioned_by: r.mentioned_by,
                evidence: r.evidence,
            });
            Ok(RelatedImports { related: related.collect() })
        })
        .await
    }
}

fn or_default<T: Default>(read: sk1ll_core::Result<T>, problems: &mut Vec<String>) -> T {
    read.unwrap_or_else(|e| {
        problems.push(crate::auth::redact(&e.to_string()));
        T::default()
    })
}

fn joined(problems: Vec<String>) -> Option<String> {
    (!problems.is_empty()).then(|| problems.join("; "))
}
