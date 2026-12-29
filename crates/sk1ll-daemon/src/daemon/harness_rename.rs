use super::*;
use std::sync::Arc;

use sk1ll_core::harness_rename::RenameIntent;
use sk1ll_proto::AssignmentUpdate;

use crate::error::Result;
use crate::local_api::{HarnessRenameRequest, HarnessRenameResult};

impl Daemon {
    /// Renames a Harness with its Assignment, in one step under the engine
    /// mutex: a durable intent ties the two files' writes together. A rename
    /// that stopped half-way is finished first (by the refresh), so a new one
    /// starts from what it left.
    pub(crate) async fn rename_harness(self: &Arc<Self>, request: HarnessRenameRequest) -> Result<HarnessRenameResult> {
        let _harnesses = self.harness_changes.lock().await;
        self.blocking(move |d, eng| {
            d.require_repo()?;
            d.lock_repo(eng)?;
            d.refresh_assignment()?;
            let base = d.applied();
            let config = &d.cfg.machine_config;
            let (from, to) = (request.from.clone(), request.to.clone());
            let intent = RenameIntent::prepare(&d.cfg.state_dir, config, d.repo_root(), request, &base.assignment)?;
            intent.apply(config, d.store.file())?;
            // The revision after `base`, recorded by a compare-and-swap
            // against the file as the rename left it.
            let snap = d.store.settle_after(&base, Some(&intent.request))?;
            d.record_harness_rename(&from, &to, (snap.revision > base.revision).then_some(snap.revision));
            let (revision, assignment) = (snap.revision, snap.assignment.clone());
            let errors = d.install_assignment(eng, (revision > base.revision).then_some(snap));
            let update = AssignmentUpdate { revision, assignment, errors };
            Ok(HarnessRenameResult { update, routed_rules: intent.routed_rules })
        })
        .await
    }
}
