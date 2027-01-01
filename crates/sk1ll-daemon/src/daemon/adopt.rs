use super::*;
use std::path::PathBuf;
use std::sync::Arc;

use sk1ll_core::recovery;
use sk1ll_core::sync::{self, Action, ActionKind};
use sk1ll_core::{ItemRef, MachineConfig, Repo};
use sk1ll_proto::AssignmentUpdate;

use crate::error::{Error, Result};
use crate::local_api::{
    ActivityAction, AssignmentOrigin, ConflictKind, ConflictTarget, DiscardRecoveredResult, Event, Undiscarded,
};
use crate::store::AssignmentWrite;

impl Daemon {
    pub(crate) fn resolve_displaced(&self, eng: &mut Engine, id: &str, adopt: bool) -> Result<Option<PathBuf>> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let entry = recovery::entry(self.repo_root(), id).ok();
        let result = if adopt {
            let root = self.repo_root();
            let lock = eng.lock.as_ref().ok_or_else(|| Error::Conflict(format!("{} is not locked", root.display())))?;
            recovery::adopt(&Repo::open_git_only(root)?, id, lock).map(Some)
        } else {
            recovery::discard(&Repo::open_git_only(self.repo_root())?, id).map(|()| None)
        };
        if result.is_ok() {
            let action = if adopt { ActivityAction::RecoveryAdopted } else { ActivityAction::RecoveryDiscarded };
            self.record(self.recovered(action, &entry));
        }
        self.reconcile(eng)?;
        self.event(Event::Status);
        if adopt {
            self.event(Event::Draft);
        }
        Ok(result?)
    }

    /// `POST /conflicts/displaced/discard`: deletes the entries `ids` for
    /// good, on the user's word, and says which of them it had to leave.
    pub(crate) fn discard_recovered(&self, eng: &mut Engine, ids: &[String]) -> Result<DiscardRecoveredResult> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let entries = recovery::entries(self.repo_root())?;
        let left = recovery::discard_each(&Repo::open_git_only(self.repo_root())?, ids);
        let gone = |id: &String| ids.contains(id) && !left.iter().any(|(left, _)| left == id);
        let gone: Vec<_> = entries.iter().filter(|entry| gone(&entry.id)).collect();
        if !gone.is_empty() {
            self.record(self.recovered(ActivityAction::RecoveryDiscarded, gone));
        }
        self.reconcile(eng)?;
        self.event(Event::Status);
        let left = left.into_iter().map(|(id, e)| Undiscarded { id, error: e.to_string() }).collect();
        Ok(DiscardRecoveredResult { left })
    }

    /// `POST /keep-report/dismiss-notes`: drops the notes of the keep
    /// report (no recovery id to act on), on the user's word; returns how
    /// many. Versions in recovery stay until adopted or discarded.
    pub(crate) fn dismiss_keep_notes(&self, eng: &mut Engine) -> Result<usize> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let dismissed = Repo::open_git_only(self.repo_root())?.dismiss_keep_notes()?;
        self.reconcile(eng)?;
        self.event(Event::Status);
        Ok(dismissed)
    }

    pub(super) fn find_conflict<'a>(actions: &'a [Action], t: &ConflictTarget) -> Result<&'a Action> {
        actions
            .iter()
            .find(|a| a.kind == ActionKind::Conflict && matches_target(a, t))
            .ok_or_else(|| Error::NotFound(format!("no conflict for `{}` in `{}`", t.name, t.harness)))
    }

    /// Takes the harness's content into the draft. Adopting an unmanaged
    /// skill also enables it where it was found: the Assignment is written
    /// between publishing the skill and removing the copies it came from, all
    /// in one engine operation.
    pub(crate) async fn adopt(self: &Arc<Self>, t: ConflictTarget) -> Result<()> {
        if t.kind == ConflictKind::Instructions {
            return Err(Error::BadRequest("move edits to an instructions block into the repo's rules by hand".into()));
        }
        self.blocking(move |d, eng| {
            let Some(pending) = d.adopt_locally(eng, t)? else { return Ok(()) };
            let written =
                d.store.write(d, eng, &AssignmentWrite::Changes(pending.changes.clone()), &AssignmentOrigin::Local);
            d.finish_adoption(eng, pending, written)
        })
        .await?;
        self.retry_stopped_pull().await;
        Ok(())
    }

    /// Adopts a conflict (`None`), or publishes an unmanaged skill into the
    /// draft and returns the Assignment write that enables it.
    pub(super) fn adopt_locally(&self, eng: &mut Engine, t: ConflictTarget) -> Result<Option<PendingAdoption>> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let repo = Repo::open(self.repo_root())?;
        let harnesses = MachineConfig::load(&self.cfg.machine_config)?.harnesses();
        let (unmanaged, adopted) = Self::unmanaged_adoption(&repo, &harnesses, &t)?;
        if !unmanaged && adopted.is_none() {
            let (repo, actions) = self.plan(false)?;
            sync::adopt(&repo, Self::find_conflict(&actions, &t)?)?;
            tracing::info!("adopted {} from {} into the draft", t.name, t.harness);
            self.reconcile(eng)?;
            return Ok(None);
        }
        // A pending pull's tree is partial: nothing is published into it.
        repo.require_no_pending_pull()?;
        let adoption = match adopted {
            Some(adoption) => adoption,
            None => sync::unmanaged::select(&repo, &harnesses, &t.harness, &t.name)?,
        };
        sync::unmanaged::publish(&repo, &adoption)?;
        // Its toggles are keyed by Item ID: one published before (by
        // hand, or by an interrupted Adopt) may still lack it.
        if !repo.pull_pending()? {
            repo.assign_missing_ids()?;
        }
        let id = Self::adopted_id(&repo, &adoption)?
            .ok_or_else(|| Error::Conflict(format!("Adopt did not give skill:{} an Item ID", adoption.name)))?;
        let changes = sk1ll_proto::AssignmentChanges {
            changes: adoption
                .locations
                .iter()
                .map(|location| sk1ll_proto::ToggleChange {
                    harness: location.harness.clone(),
                    kind: sk1ll_proto::ToggleKind::Skill,
                    item_id: Some(id.clone()),
                    name: Some(adoption.name.clone()),
                    enabled: Some(true),
                })
                .collect(),
            ..Default::default()
        };
        // Publish the draft before enabling it. On a lost reply it stays
        // available to retry with the same ID. Original copies stay until
        // the Assignment has been confirmed.
        self.reconcile(eng)?;
        Ok(Some(PendingAdoption { adoption, id, changes }))
    }

    /// Whether `t` is an unmanaged skill, and else the adoption of one that
    /// an interrupted Adopt published already.
    fn unmanaged_adoption(
        repo: &Repo,
        harnesses: &std::collections::BTreeMap<String, sk1ll_core::Harness>,
        t: &ConflictTarget,
    ) -> Result<(bool, Option<sync::unmanaged::Adoption>)> {
        if t.kind != ConflictKind::Skill {
            return Ok((false, None));
        }
        let unmanaged = sync::unmanaged::discover(repo, harnesses)?
            .iter()
            .any(|s| s.name == t.name && s.variants.iter().any(|v| v.locations.iter().any(|l| l.harness == t.harness)));
        let adopted = if unmanaged { None } else { sync::unmanaged::adopted(repo, harnesses, &t.harness, &t.name)? };
        Ok((unmanaged, adopted))
    }

    /// The Item ID of an adopted skill as the repo has it now.
    pub(super) fn adopted_id(repo: &Repo, adoption: &sync::unmanaged::Adoption) -> Result<Option<sk1ll_core::ItemId>> {
        let item = ItemRef::Skill(adoption.name.clone());
        repo.item_ids()?
            .into_iter()
            .find_map(|(name, id)| (name == item).then_some(id))
            .ok_or_else(|| Error::NotFound(format!("Adopt did not create {item}")))
    }

    /// After the Assignment write: removes the copies an enabled adoption
    /// came from. If the write failed, or the published skill no longer has
    /// the Item ID that was enabled, the skill stays in the Draft and the
    /// copies stay where they are: adopt it again.
    fn finish_adoption(
        &self,
        eng: &mut Engine,
        pending: PendingAdoption,
        written: Result<AssignmentUpdate>,
    ) -> Result<()> {
        let PendingAdoption { mut adoption, id, .. } = pending;
        let repo = Repo::open(self.repo_root())?;
        if let Err(error) = written {
            self.reconcile(eng)?;
            self.event(Event::Draft);
            return Err(error);
        }
        if Self::adopted_id(&repo, &adoption).ok().flatten().as_ref() != Some(&id) {
            self.reconcile(eng)?;
            return Err(Error::Conflict(format!(
                "skill:{} changed while its Assignment was being written; its copies in the Harnesses are kept, \
                 adopt it again",
                adoption.name
            )));
        }
        let harnesses = MachineConfig::load(&self.cfg.machine_config)?.harnesses();
        let snapshot = self.applied();
        let collections = sk1ll_core::Collections::for_assignment(self.repo_root(), &snapshot.assignment)?;
        adoption.locations.retain(|l| snapshot.assignment.skill_enabled(&l.harness, Some(&id), &collections));
        sync::unmanaged::complete(&repo, &harnesses, &adoption)?;
        self.reconcile(eng)?;
        self.event(Event::Draft);
        Ok(())
    }

    /// Replaces the harness's content with what the draft says: a forced plan,
    /// applied for this one item only.
    pub(crate) fn overwrite(&self, eng: &mut Engine, t: ConflictTarget) -> Result<()> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let (_, actions) = self.plan(false)?;
        let conflict = Self::find_conflict(&actions, &t)?;
        let (repo, forced) = self.plan(true)?;
        let fixes: Vec<&Action> =
            forced.iter().filter(|a| a.kind != ActionKind::Conflict && matches_target(a, &t)).collect();
        if fixes.is_empty() {
            let why = conflict.reason.as_deref().unwrap_or("not managed by sk1ll");
            return Err(Error::Conflict(format!(
                "`{}` in `{}` can't be overwritten ({why}); sk1ll never replaces content it doesn't manage",
                t.name, t.harness
            )));
        }
        {
            let _operation = recovery::Operation::begin(recovery::Reason::ForcedSync);
            for a in fixes {
                sync::apply(&repo, a)?;
            }
        }
        tracing::info!("overwrote {} in {}", t.name, t.harness);
        self.reconcile(eng).map(drop)
    }
}

/// An unmanaged skill published into the draft, waiting for the Assignment
/// write that enables it (see [`Daemon::adopt`]).
pub(super) struct PendingAdoption {
    pub(super) adoption: sync::unmanaged::Adoption,
    pub(super) id: sk1ll_core::ItemId,
    pub(super) changes: sk1ll_proto::AssignmentChanges,
}
