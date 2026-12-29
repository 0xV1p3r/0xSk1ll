//! An item's history, and restoring a revision into the Draft (ADR 0017).

use super::*;
use std::sync::Arc;

use sk1ll_core::recovery::{Operation, Reason};
use sk1ll_core::{Repo, history};

use crate::activity::NewActivity;
use crate::error::{Error, Result};
use crate::local_api::{
    ActivityAction, CompareQuery, Comparison, DeletedItem, HistoryQuery, ItemHistory, RestorePreview, RestoreRevision,
    RestoreRevisionRequest, RestoredRevision,
};

impl Daemon {
    fn history_repo(&self) -> Result<Repo> {
        self.require_repo()?;
        Ok(Repo::open_git_only(self.repo_root())?)
    }

    pub(crate) fn item_history(&self, q: &HistoryQuery) -> Result<ItemHistory> {
        let limit = q.limit.unwrap_or(history::PAGE);
        Ok(history::item_history(&self.history_repo()?, &q.item, q.after.as_deref(), limit)?)
    }

    pub(crate) fn deleted_items(&self) -> Result<Vec<DeletedItem>> {
        Ok(history::deleted_items(&self.history_repo()?)?)
    }

    pub(crate) fn compare_revisions(&self, q: &CompareQuery) -> Result<Comparison> {
        Ok(history::compare(&self.history_repo()?, &q.item, &q.from, q.to.as_deref())?)
    }

    pub(crate) fn preview_restore_revision(&self, revision: &RestoreRevision) -> Result<RestorePreview> {
        Ok(history::preview_restore(&self.history_repo()?, revision)?)
    }

    /// Restores a revision into the Draft and reconciles, so what the
    /// Assignment says of the item applies again.
    pub(crate) async fn restore_revision(self: &Arc<Self>, req: RestoreRevisionRequest) -> Result<RestoredRevision> {
        let restored = self.blocking(move |d, eng| d.restore_revision_locally(eng, &req)).await?;
        self.retry_stopped_pull().await;
        Ok(restored)
    }

    fn restore_revision_locally(&self, eng: &mut Engine, req: &RestoreRevisionRequest) -> Result<RestoredRevision> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let root = self.repo_root();
        let lock = eng.lock.as_ref().ok_or_else(|| Error::Conflict(format!("{} is not locked", root.display())))?;
        let repo = Repo::open_git_only(root)?;
        repo.require_no_pending_pull()?;
        self.finish_item_restore(&repo, lock)?;
        let restored = {
            let _op = Operation::begin(Reason::ItemRestore);
            history::restore_revision(&repo, lock, &req.revision, &req.fingerprint, req.replace_draft)?
        };
        self.record_item_restore(&restored);
        self.reconcile(eng)?;
        Ok(restored)
    }

    /// Finishes an item restore that stopped half-way, if there is one.
    pub(crate) fn finish_item_restore(&self, repo: &Repo, lock: &sk1ll_core::EngineLock) -> sk1ll_core::Result<()> {
        if let Some(restored) = history::finish_restore(repo, lock)? {
            tracing::info!("finished an interrupted item restore; left alone: {:?}", restored.left);
            self.record_item_restore(&restored);
        }
        Ok(())
    }

    fn record_item_restore(&self, restored: &RestoredRevision) {
        let activity = NewActivity::new(ActivityAction::ItemRestored);
        self.record(activity.item(restored.item.clone(), restored.id.clone()).commit(&restored.commit));
    }
}
