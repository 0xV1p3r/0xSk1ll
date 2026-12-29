//! Recovered content by operation: what it takes, and groups restored, discarded or exported.

use std::collections::{BTreeMap, BTreeSet};

use sk1ll_core::recovery::{self, DiscardPlan, Discarded, Entry, RestorePlan, Restored};
use sk1ll_core::{MachineConfig, Repo};

use super::*;
use crate::error::{Error, Result};
use crate::local_api::{
    ActivityAction, DiscardReviewed, Event, ExportRecovered, RecoveredEntry, RecoveryExport, RecoveryGroup,
    RecoveryGroups, RecoveryQuery, RecoverySelection, RestoreRecovered,
};

impl Daemon {
    /// A reader: no engine mutex.
    pub(crate) fn recovery_groups(&self, entries: Vec<Entry>, q: &RecoveryQuery) -> Result<RecoveryGroups> {
        let found = recovery::groups(self.repo_root(), entries, &q.filter(), q.sizes)?;
        let entry = |(entry, usage): (Entry, _)| RecoveredEntry {
            item_id: entry.item_id.clone(),
            view: views::recovered_view(entry),
            usage,
        };
        let group = |group: recovery::Group| RecoveryGroup {
            id: group.id,
            reason: group.reason,
            at: group.at,
            harnesses: group.harnesses.into_iter().collect(),
            items: group.items.into_iter().collect(),
            entries: group.entries.into_iter().map(entry).collect(),
            hidden: group.hidden,
            usage: group.usage,
        };
        Ok(RecoveryGroups {
            groups: found.groups.into_iter().map(group).collect(),
            total: found.total,
            unreadable: found.unreadable,
            usage: found.usage,
            total_usage: found.total_usage,
        })
    }

    /// The ids `select` names, oldest first. A group is all of its entries,
    /// whatever a listing left out.
    fn selected(&self, select: &RecoverySelection) -> Result<Vec<String>> {
        if select.groups.is_empty() && !select.all {
            return Ok(select.ids.clone());
        }
        let mut missing: BTreeSet<&str> = select.groups.iter().map(String::as_str).collect();
        let mut ids = select.ids.clone();
        for entry in recovery::entries(self.repo_root())? {
            let named = select.groups.iter().any(|group| group == entry.group());
            missing.remove(entry.group());
            if (named || select.all) && !ids.contains(&entry.id) {
                ids.push(entry.id);
            }
        }
        match missing.first() {
            Some(group) => Err(Error::NotFound(format!("no group `{group}` in recovery"))),
            None => Ok(ids),
        }
    }

    /// A reader: no engine mutex.
    pub(crate) fn preview_recovery_restore(&self, select: &RecoverySelection) -> Result<RestorePlan> {
        let repo = Repo::open_git_only(self.repo_root())?;
        Ok(recovery::restore_plan(&repo, &self.selected(select)?)?)
    }

    /// A reader: no engine mutex.
    pub(crate) fn preview_recovery_discard(&self, select: &RecoverySelection) -> Result<DiscardPlan> {
        let repo = Repo::open_git_only(self.repo_root())?;
        Ok(recovery::discard_plan(&repo, &self.selected(select)?)?)
    }

    pub(crate) fn restore_recovered(&self, eng: &mut Engine, req: &RestoreRecovered) -> Result<Vec<Restored>> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let root = self.repo_root();
        let known = self.known_entries()?;
        let lock = eng.lock.as_ref().ok_or_else(|| Error::Conflict(format!("{} is not locked", root.display())))?;
        let restored = recovery::restore(&Repo::open_git_only(root)?, &req.ids, &req.fingerprint, lock)?;
        let done = restored.iter().filter(|entry| entry.target.is_some()).map(|entry| entry.id.as_str());
        self.record_recovery(ActivityAction::RecoveryAdopted, &known, done);
        self.reconcile(eng)?;
        self.event(Event::Status);
        self.event(Event::Draft);
        Ok(restored)
    }

    pub(crate) fn discard_reviewed(&self, eng: &mut Engine, req: &DiscardReviewed) -> Result<Vec<Discarded>> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let known = self.known_entries()?;
        let repo = Repo::open_git_only(self.repo_root())?;
        let discarded = recovery::discard_reviewed(&repo, &req.entries, req.only_copies);
        let done = discarded.iter().filter(|entry| entry.error.is_none()).map(|entry| entry.id.as_str());
        self.record_recovery(ActivityAction::RecoveryDiscarded, &known, done);
        self.reconcile(eng)?;
        self.event(Event::Status);
        Ok(discarded)
    }

    /// Under the engine mutex, so no prune takes an entry half-way.
    pub(crate) fn export_recovered(&self, eng: &mut Engine, req: &ExportRecovered) -> Result<RecoveryExport> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let ids = self.selected(&req.select)?;
        let known = self.known_entries()?;
        let machine = MachineConfig::load(&self.cfg.machine_config)?;
        let mut outside = Vec::new();
        for choice in machine.choices() {
            outside.extend(recovery::harness_dirs(&choice.harness));
        }
        // Wherever `machine.toml` is, its directory is sk1ll's if it is named so.
        outside.extend(self.cfg.machine_config.parent().filter(|dir| dir.ends_with("sk1ll")).map(Into::into));
        let exported = recovery::export(self.repo_root(), &outside, &ids, &req.dest)?;
        self.record_recovery(ActivityAction::RecoveryExported, &known, ids.iter().map(String::as_str));
        Ok(RecoveryExport { dest: req.dest.clone(), entries: exported.entries })
    }

    /// Every entry by id, as it is before the operation.
    fn known_entries(&self) -> Result<BTreeMap<String, Entry>> {
        Ok(recovery::entries(self.repo_root())?.into_iter().map(|entry| (entry.id.clone(), entry)).collect())
    }

    /// Records `action` on the entries `ids` as one, if there are any.
    fn record_recovery<'a>(
        &self,
        action: ActivityAction,
        known: &BTreeMap<String, Entry>,
        ids: impl Iterator<Item = &'a str>,
    ) {
        let entries: BTreeMap<&str, &Entry> = ids.filter_map(|id| Some((id, known.get(id)?))).collect();
        if entries.is_empty() {
            return;
        }
        self.record(self.recovered(action, entries.into_values()));
    }
}
