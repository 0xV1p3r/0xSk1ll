use super::*;
use std::sync::Arc;

use sk1ll_core::harness_rename::RenameIntent;
use sk1ll_proto::{AssignmentSnapshot, AssignmentUpdate};

use crate::error::{Error, Result};
use crate::local_api::{AssignmentOrigin, Event};
use crate::store::AssignmentWrite;

impl Daemon {
    /// Under the engine mutex (and so the machine lock): finishes a Harness
    /// rename that stopped between its writes, then applies a hand edit of
    /// the Assignment file, as a new revision readers see. It writes only
    /// that revision's record, by a compare-and-swap against the bytes it
    /// read, never the file it read it from (see
    /// [`AssignmentStore::settle_after`]). Harnesses follow with the next
    /// reconcile.
    pub(crate) fn refresh_assignment(&self) -> Result<()> {
        self.require_writer()?;
        let renamed = self.store.finish_interrupted_rename()?;
        let applied = self.applied();
        let snap = self.store.settle_after(&applied, renamed.as_ref())?;
        if *applied != snap {
            self.record_assignment(&applied, &snap, &AssignmentOrigin::HandEdit);
            self.publish_assignment(snap);
        }
        Ok(())
    }

    /// Makes `snap` the applied Assignment and tells readers.
    fn publish_assignment(&self, snap: AssignmentSnapshot) {
        let revision = snap.revision;
        *self.applied.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(snap);
        self.update(|v| v.assignment_revision = revision);
        self.event(Event::Assignment { revision });
    }

    /// Writes the Assignment ([`crate::store`]): made, saved and applied in
    /// one step under the engine mutex.
    pub(crate) async fn write_assignment(
        self: &Arc<Self>,
        write: AssignmentWrite,
        origin: AssignmentOrigin,
    ) -> Result<AssignmentUpdate> {
        self.blocking(move |d, eng| d.store.write(d, eng, &write, &origin)).await
    }

    /// Gives this Machine's Harness `to` the Assignment of its Harness
    /// `from`: both defaults and every explicit toggle, replacing what `to`
    /// had. `to` need not be in `machine.toml` yet, so a Harness being added
    /// is seeded before its first sync.
    pub(crate) async fn copy_harness_assignment(self: &Arc<Self>, from: &str, to: &str) -> Result<AssignmentUpdate> {
        if from == to {
            return Err(Error::BadRequest(format!("`{to}` can't copy its own Assignment")));
        }
        sk1ll_core::machine::check_name(to)?;
        let (from, to) = (from.to_string(), to.to_string());
        self.blocking(move |d, eng| d.store.copy_harness(d, eng, &from, &to)).await
    }

    /// The Assignment as readers see it: the applied one, or one edited by
    /// hand since, which the next reconcile applies. Writes nothing.
    pub(super) fn current_assignment(&self) -> Result<sk1ll_core::Assignment> {
        Ok(self.store.get(self)?.assignment)
    }

    /// What a preview plans with: the machine config and the Assignment as
    /// the next reconcile would have them. A Harness rename that stopped
    /// between its writes is finished in memory only, as that reconcile will
    /// finish it on disk. Writes nothing.
    pub(super) fn preview_config(&self) -> Result<(MachineConfig, sk1ll_core::Assignment)> {
        let config = &self.cfg.machine_config;
        if let Some(intent) = RenameIntent::load(&self.cfg.state_dir, config)? {
            return Ok((intent.renamed_config(config)?, intent.renamed_assignment(self.store.file())?));
        }
        Ok((MachineConfig::load(config)?, self.current_assignment()?))
    }

    /// [`Self::preview_config`]'s harnesses, and the Assignment.
    pub(super) fn preview_inputs(
        &self,
    ) -> Result<(std::collections::BTreeMap<String, sk1ll_core::Harness>, sk1ll_core::Assignment)> {
        let (config, assignment) = self.preview_config()?;
        Ok((config.harnesses(), assignment))
    }

    /// Under the engine mutex: makes `snap`, already saved, the applied
    /// Assignment (`None`: the applied one stays) and brings the harnesses in
    /// line with it. Returns what failed to place.
    pub(crate) fn install_assignment(&self, eng: &mut Engine, snap: Option<AssignmentSnapshot>) -> Vec<String> {
        if let Some(snap) = snap {
            tracing::info!("applied assignment revision {}", snap.revision);
            self.publish_assignment(snap);
        }
        let errors = self.reconcile(eng).unwrap_or_else(|e| {
            let message = crate::auth::redact(&format!("applying the saved Assignment: {e}"));
            self.set_sync_error(message.clone());
            vec![message]
        });
        errors.into_iter().map(|error| crate::auth::redact(&error)).collect()
    }
}
