//! What goes into the activity log ([`crate::activity`]), and reading it.
//! Everything recorded here is about something that has happened already.

use super::*;

use std::collections::{BTreeMap, BTreeSet};

use sk1ll_core::git::plumbing;
use sk1ll_core::item_id::working_inventory;
use sk1ll_core::{HarnessChoice, ItemId, ItemRef, recovery};

use crate::activity::NewActivity;
use crate::local_api::{
    ActivityAction, ActivityEntry, ActivityFailure, ActivityItem, ActivityPage, ActivityQuery, AssignmentOrigin,
    BackupState, MachineName, Source,
};
use crate::peers::{Link, Stage};

/// How many entries a page has, and may have.
const PAGE: usize = 50;
const MAX_PAGE: usize = 500;

impl Daemon {
    /// Records what just happened, once it has. Never fails what it is about:
    /// a log that can't be written is only warned about.
    pub(crate) fn record(&self, activity: NewActivity) {
        self.record_with(activity, Vec::new());
    }

    fn record_with(&self, activity: NewActivity, recovery: Vec<String>) {
        if self.machine_lock.is_none() {
            return;
        }
        if let Err(e) = self.activity.append(activity, recovery, now()) {
            tracing::warn!("the activity log misses an entry: {e:#}");
        }
    }

    /// The Item IDs of what is in the repo now, and before it of what the
    /// last reconcile saw: for an item that is gone since.
    fn known_ids(&self) -> BTreeMap<ItemRef, ItemId> {
        let before = self.view.borrow().report.items.iter().map(|item| (item.item.clone(), item.id.clone())).collect();
        let now = working_inventory(self.repo_root()).items;
        let mut ids: BTreeMap<ItemRef, ItemId> = before;
        ids.extend(now.into_iter().filter_map(|(item, id)| Some((item, id?))));
        ids
    }

    /// `items` with their Item IDs.
    pub(super) fn identified(&self, items: impl IntoIterator<Item = ItemRef>) -> Vec<ActivityItem> {
        let ids = self.known_ids();
        items.into_iter().map(|item| ActivityItem { id: ids.get(&item).cloned(), item }).collect()
    }

    // -----------------------------------------------------------------------
    // Commits

    /// A Commit of `items` made here.
    pub(super) fn record_commit(&self, commit: &str, items: &[ItemRef]) {
        let items = self.identified(items.iter().cloned());
        self.record(NewActivity { items, ..NewActivity::new(ActivityAction::CommitCreated).commit(commit) });
    }

    /// `HEAD` moved from `from` to `to`, which came from `source`, or is a
    /// merge made here (`None`). Before the reconcile that follows, so that
    /// what `to` deletes still has its Item ID.
    pub(crate) fn record_incoming(&self, source: Option<&Source>, from: Option<&str>, to: &str) {
        let root = self.repo_root();
        let new = match source {
            None => NewActivity::new(ActivityAction::CommitCreated),
            Some(source) => {
                let machine = match source {
                    Source::Backup => None,
                    Source::Peer(id) => Some(MachineName { id: id.clone(), name: self.source_name(source) }),
                };
                let received = NewActivity::new(ActivityAction::CommitsReceived).machine(machine);
                // None if a pull had moved `HEAD` already when it stopped.
                match commits(root, from, to) {
                    None | Some(0) => received,
                    Some(count) => received.count(count),
                }
            }
        };
        let paths = match from {
            Some(from) => plumbing::run(root, &["diff", "--name-only", "--no-renames", "-z", from, to, "--"]),
            None => plumbing::run(root, &["ls-tree", "-r", "--name-only", "-z", to]),
        };
        let paths = paths.unwrap_or_else(|e| {
            tracing::debug!("listing what {to} changed: {e}");
            String::new()
        });
        let items: BTreeSet<ItemRef> =
            paths.split('\0').filter(|path| !path.is_empty()).map(|path| ItemRef::for_path(Path::new(path))).collect();
        self.record(NewActivity { items: self.identified(items), ..new.commit(to) });
    }

    // -----------------------------------------------------------------------
    // Assignment

    /// The Assignment went from `before` to `after`: nothing if it is the
    /// same. Items that only got the toggle a changed default had meant for
    /// them all along are not named.
    pub(crate) fn record_assignment(
        &self,
        before: &AssignmentSnapshot,
        after: &AssignmentSnapshot,
        origin: &AssignmentOrigin,
    ) {
        if before.assignment == after.assignment {
            return;
        }
        let (action, machine) = match origin {
            AssignmentOrigin::Local | AssignmentOrigin::HandEdit => (ActivityAction::AssignmentChanged, None),
            AssignmentOrigin::Peer { machine } => (ActivityAction::AssignmentChanged, Some(machine.clone())),
            AssignmentOrigin::Undo { .. } | AssignmentOrigin::Restore | AssignmentOrigin::MachineConfig => {
                (ActivityAction::AssignmentRestored, None)
            }
        };
        let known = working_inventory(self.repo_root()).items;
        let collections = sk1ll_core::Collections::load(self.repo_root()).unwrap_or_default();
        let (before, after_all) = (&before.assignment, &after.assignment);
        let mut new = NewActivity::new(action).machine(machine).revision(after.revision);
        let mut count = 0;
        let mut items = BTreeSet::new();
        for harness in before.harnesses.keys().chain(after_all.harnesses.keys()).collect::<BTreeSet<_>>() {
            let (old, now) = (before.harness(harness), after_all.harness(harness));
            if old == now {
                continue;
            }
            new = new.harness(harness);
            let defaults = (old.new_skills_default, old.new_rules_default);
            count += usize::from(defaults.0 != now.new_skills_default);
            count += usize::from(defaults.1 != now.new_rules_default);
            let set: BTreeSet<_> = old.collections.keys().chain(now.collections.keys()).collect();
            count += set.into_iter().filter(|id| old.collections.get(*id) != now.collections.get(*id)).count();
            for (item, id) in &known {
                let Some(id) = id else { continue };
                let changed = match item {
                    ItemRef::Skill(_) if defaults.0 == now.new_skills_default => {
                        old.skills.get(id) != now.skills.get(id)
                    }
                    ItemRef::Skill(_) => {
                        old.skill_enabled(Some(id), &collections) != now.skill_enabled(Some(id), &collections)
                    }
                    ItemRef::Rule(_) if defaults.1 == now.new_rules_default => old.rules.get(id) != now.rules.get(id),
                    ItemRef::Rule(_) => {
                        old.rule_enabled(Some(id), &collections) != now.rule_enabled(Some(id), &collections)
                    }
                    ItemRef::Manifest | ItemRef::Other(_) => false,
                };
                if changed {
                    count += 1;
                    items.insert((item, id));
                }
            }
        }
        new.items =
            items.into_iter().map(|(item, id)| ActivityItem { item: item.clone(), id: Some(id.clone()) }).collect();
        self.record(if count > 0 { new.count(count) } else { new });
    }

    // -----------------------------------------------------------------------
    // Harnesses

    /// Records what changed in `machine.toml` since the last look, whoever
    /// changed it: an operation here, or the user by hand.
    pub(crate) fn note_harnesses(&self) {
        match MachineConfig::load(&self.cfg.machine_config) {
            Ok(config) => self.note_harness_choices(config.choices()),
            Err(e) => tracing::debug!("not looking for Harness changes: {e}"),
        }
    }

    pub(super) fn note_harness_choices(&self, now: Vec<HarnessChoice>) {
        let before = std::mem::replace(&mut *lock(&self.harnesses_seen), now.clone());
        for (action, harnesses) in harness_changes(&before, &now) {
            self.record(NewActivity { harnesses, ..NewActivity::new(action) });
        }
    }

    /// Takes `choices` for what `machine.toml` last had, recording nothing: for
    /// Harnesses an operation turns off only while it runs.
    pub(super) fn assume_harness_choices(&self, choices: Vec<HarnessChoice>) {
        *lock(&self.harnesses_seen) = choices;
    }

    /// A Harness was renamed, and the Assignment with it, to `revision` if
    /// that is a new one.
    pub(super) fn record_harness_rename(&self, from: &str, to: &str, revision: Option<u64>) {
        if let Ok(config) = MachineConfig::load(&self.cfg.machine_config) {
            *lock(&self.harnesses_seen) = config.choices();
        }
        let named = |action| NewActivity::new(action).harness(from).harness(to);
        self.record(named(ActivityAction::HarnessRenamed));
        if let Some(revision) = revision {
            self.record(named(ActivityAction::AssignmentChanged).revision(revision));
        }
    }

    // -----------------------------------------------------------------------
    // Backup and links

    /// A push to the backup, which had `before`, ended. The automatic backup
    /// tries again and again, so its failure is recorded when it begins or
    /// becomes another one. A push that had nothing to do is only worth a
    /// word if the last one failed.
    pub(super) fn record_backup(&self, automatic: bool, before: Option<&str>, result: &Result<bool>) {
        let last = self.activity.last_backup().unwrap_or_default();
        match result {
            Ok(pushed) => {
                if !pushed && !matches!(last, Some(Some(_))) {
                    return;
                }
                let mut new = NewActivity::new(ActivityAction::BackupSucceeded);
                let root = self.repo_root();
                if let (true, Ok(Some(tip))) = (*pushed, plumbing::remote_head(root)) {
                    if let Some(count) = commits(root, before, &tip) {
                        new = new.count(count);
                    }
                    new = new.commit(tip);
                }
                self.record(new);
            }
            Err(e) => {
                let failure = self.backup_failure(e);
                if !automatic || last != Some(Some(failure)) {
                    self.record(NewActivity::new(ActivityAction::BackupFailed).failure(failure));
                }
            }
        }
    }

    fn backup_failure(&self, error: &Error) -> ActivityFailure {
        let refused = self.lifecycle().push_refused().is_some();
        match error {
            Error::Conflict(_) if refused => ActivityFailure::Refused,
            Error::Conflict(_) => match self.standing().backup.map(|backup| backup.state) {
                Some(BackupState::Ahead | BackupState::Diverged) => ActivityFailure::OutOfStep,
                Some(BackupState::Unrelated) => ActivityFailure::Unrelated,
                _ => ActivityFailure::Other,
            },
            Error::Unavailable(_) => ActivityFailure::Unreachable,
            // Git said no without a word sk1ll knows: out of reach, as far as anyone can tell.
            Error::Internal(_) if self.view().backup.is_some_and(|backup| backup.error.is_some()) => {
                ActivityFailure::Unreachable
            }
            _ => ActivityFailure::Other,
        }
    }

    /// The link's stage becomes `stage`, as the other Machine says.
    pub(crate) fn settle_link(&self, link: &Link, name: &str, stage: Stage) -> anyhow::Result<()> {
        let action = match (self.peers.settle(&link.id, &link.key, stage)?, stage) {
            (Some(Stage::Asked), Stage::Linked) => ActivityAction::LinkAdded,
            (Some(Stage::Linked), Stage::Removed) => ActivityAction::LinkRemoved,
            _ => return Ok(()),
        };
        self.record_link(action, &link.id, name);
        Ok(())
    }

    pub(super) fn record_link(&self, action: ActivityAction, id: &str, name: &str) {
        self.record(NewActivity::new(action).machine(Some(MachineName { id: id.into(), name: name.into() })));
    }

    // -----------------------------------------------------------------------
    // Recovery

    /// Records the recovery entries that stay until the user decides, once.
    pub(super) fn note_recovery(&self, entries: &[recovery::Entry]) {
        let kept: Vec<_> = entries.iter().filter(|entry| entry.changed || entry.overwritten).collect();
        if kept.is_empty() {
            return;
        }
        // An id has the name of the file it is about.
        let digests: Vec<String> = kept.iter().map(|entry| sk1ll_core::hash::hash_str(&entry.id)).collect();
        let seen: Vec<_> = digests.iter().zip(&kept).map(|(id, entry)| (&**id, entry.displaced_at as i64)).collect();
        let new = match self.activity.unrecorded(&seen) {
            Ok(new) if new.is_empty() => return,
            Ok(new) => new,
            Err(e) => return tracing::debug!("not looking for new recovery entries: {e:#}"),
        };
        let kept = digests.iter().zip(kept).filter(|(id, _)| new.contains(*id)).map(|(_, entry)| entry);
        let activity = self.recovered(ActivityAction::RecoveryKept, kept);
        self.record_with(activity, new.into_iter().collect());
    }

    /// An entry about `entries` of the recovery area.
    pub(super) fn recovered<'a>(
        &self,
        action: ActivityAction,
        entries: impl IntoIterator<Item = &'a recovery::Entry>,
    ) -> NewActivity {
        let mut new = NewActivity::new(action);
        let ids = self.known_ids();
        let mut count = 0;
        for entry in entries {
            count += 1;
            // One from the repo doesn't say.
            let id = entry.item_id.clone().or_else(|| ids.get(&entry.item).cloned());
            new = new.item(entry.item.clone(), id);
            // `repo`, for the repo item an Adopt replaced, is no Harness.
            if entry.source == recovery::Source::Harness && entry.harness != "repo" {
                new = new.harness(&entry.harness);
            }
        }
        new.count(count)
    }

    // -----------------------------------------------------------------------
    // Reading

    /// `GET /activity`. A reader: no engine mutex, no repo.
    pub(crate) fn activity(&self, query: &ActivityQuery) -> Result<ActivityPage> {
        let all = self.activity.entries()?;
        let machine = MachineName { id: self.peers.id().to_string(), name: self.machine_id.clone() };
        let wanted = query.item.as_deref().map(|item| self.wanted_item(item, &all)).transpose()?;
        let of_machine = |entry: &ActivityEntry| match (&query.machine, &entry.machine) {
            (None, _) => true,
            (Some(id), None) => *id == machine.id,
            (Some(id), Some(other)) => *id == other.id,
        };
        let limit = query.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE);
        let mut found = all.iter().rev().filter(|entry| {
            query.before.is_none_or(|before| entry.id < before)
                && of_machine(entry)
                && (query.action.is_empty() || query.action.contains(&entry.action))
                && query.from.is_none_or(|from| entry.at >= from)
                && query.to.is_none_or(|to| entry.at < to)
                && wanted.as_ref().is_none_or(|wanted| entry.items.iter().any(|item| wanted.is(item)))
        });
        let entries: Vec<ActivityEntry> = found.by_ref().take(limit).cloned().collect();
        let next = found.next().and_then(|_| entries.last()).map(|last| last.id);
        // The latest name of each counts.
        let names: BTreeMap<_, _> = all.iter().filter_map(|e| e.machine.as_ref()).map(|m| (&m.id, m)).collect();
        let mut machines: Vec<_> = names.into_values().cloned().collect();
        machines.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        let actions = all.iter().map(|entry| entry.action).collect::<BTreeSet<_>>().into_iter().collect();
        Ok(ActivityPage { entries, next, machine, machines, actions })
    }

    /// What `text`, an Item ID, an item or the bare name of one, stands for in
    /// the log. A name that nothing has any more is followed through the
    /// entries that had it.
    fn wanted_item(&self, text: &str, all: &[ActivityEntry]) -> Result<WantedItem> {
        let names: Vec<ItemRef> = match text.parse() {
            Ok(item) => vec![item],
            Err(e) if text.is_empty() || text.contains(':') => return Err(e.into()),
            Err(_) => vec![ItemRef::Skill(text.into()), ItemRef::Rule(text.into())],
        };
        let mut ids: BTreeSet<ItemId> = BTreeSet::new();
        if !text.contains(':') {
            ids.extend(ItemId::from_text(text));
        }
        let inventory = working_inventory(self.repo_root()).items;
        for name in &names {
            match inventory.iter().find(|(known, _)| known == name) {
                Some((_, id)) => ids.extend(id.clone()),
                None => {
                    let named = all.iter().flat_map(|entry| &entry.items).filter(|known| known.item == *name);
                    ids.extend(named.filter_map(|known| known.id.clone()));
                }
            }
        }
        Ok(WantedItem { ids, names })
    }
}

struct WantedItem {
    ids: BTreeSet<ItemId>,
    names: Vec<ItemRef>,
}

impl WantedItem {
    fn is(&self, item: &ActivityItem) -> bool {
        match &item.id {
            Some(id) => self.ids.contains(id),
            None => self.names.contains(&item.item),
        }
    }
}

/// How many commits `to` has that `from` hasn't.
fn commits(root: &Path, from: Option<&str>, to: &str) -> Option<usize> {
    let range = from.map_or_else(|| to.to_string(), |from| format!("{from}..{to}"));
    plumbing::run(root, &["rev-list", "--count", &range, "--"]).ok()?.parse().ok()
}

/// What `machine.toml` changed, by Harness. A preset it says nothing about,
/// before or after, only came or went with its tool.
fn harness_changes(before: &[HarnessChoice], now: &[HarnessChoice]) -> Vec<(ActivityAction, Vec<String>)> {
    let named = |all: &[HarnessChoice], name: &str| all.iter().find(|choice| choice.name == name).cloned();
    let gone: Vec<_> = before.iter().filter(|choice| named(now, &choice.name).is_none()).collect();
    let new: Vec<_> = now.iter().filter(|choice| named(before, &choice.name).is_none()).collect();
    // A rename an earlier engine began and this one finished, or one made by hand.
    if let ([old], [new]) = (&gone[..], &new[..])
        && old.harness == new.harness
    {
        return vec![(ActivityAction::HarnessRenamed, vec![old.name.clone(), new.name.clone()])];
    }
    let mut changes: Vec<_> =
        gone.into_iter().map(|choice| (ActivityAction::HarnessRemoved, vec![choice.name.clone()])).collect();
    for choice in now {
        let action = match named(before, &choice.name) {
            None => ActivityAction::HarnessAdded,
            Some(old) if !old.configured && !choice.configured => continue,
            Some(old) if old.enabled != choice.enabled && choice.enabled => ActivityAction::HarnessEnabled,
            Some(old) if old.enabled != choice.enabled => ActivityAction::HarnessDisabled,
            Some(old) if old.harness != choice.harness => ActivityAction::HarnessChanged,
            Some(_) => continue,
        };
        changes.push((action, vec![choice.name.clone()]));
    }
    changes
}
