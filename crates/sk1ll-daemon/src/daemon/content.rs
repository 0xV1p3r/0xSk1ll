use super::*;
use std::collections::BTreeSet;
use std::sync::Arc;

use sk1ll_core::{ItemRef, Repo};

use crate::error::{Error, Result};
use crate::local_api::{RestoreRequest, RestoreResponse, ReviewedDraftItem};

/// Validate the reviewed version under the engine mutex, before any write.
/// A whole-Draft confirmation also covers its membership.
pub(super) fn check_draft_review(
    repo: &Repo,
    draft: &[sk1ll_core::draft::DraftItem],
    reviewed: Option<&[ReviewedDraftItem]>,
    requested: &[String],
    all: bool,
) -> Result<Vec<ItemRef>> {
    let Some(reviewed) = reviewed else {
        return requested.iter().map(|name| Ok(ItemRef::resolve(name, draft)?)).collect();
    };
    let expected: BTreeSet<_> = reviewed.iter().map(|entry| &entry.item).collect();
    let mut changed = BTreeSet::new();
    for entry in reviewed {
        let current = draft.iter().find(|draft| draft.item == entry.item);
        if match current {
            Some(item) => sk1ll_core::hash::draft_fingerprint(repo.root(), item)? != entry.fingerprint,
            None => true,
        } {
            changed.insert(&entry.item);
        }
    }
    if all {
        changed.extend(draft.iter().map(|entry| &entry.item).filter(|item| !expected.contains(item)));
    }
    if !changed.is_empty() {
        let items: Vec<_> = changed.into_iter().map(ToString::to_string).collect();
        return Err(Error::Conflict(format!("Draft changed since review: {}", items.join(", "))));
    }
    let selected =
        requested.iter().map(|name| ItemRef::resolve(name, draft)).collect::<sk1ll_core::Result<Vec<_>>>()?;
    if !all && selected.iter().collect::<BTreeSet<_>>() != expected {
        return Err(Error::BadRequest("the reviewed items must match the selected Draft items".into()));
    }
    Ok(selected)
}

impl Daemon {
    /// Gives each item whose Item ID is a duplicate a new one, then reconciles.
    pub(crate) fn repair_ids(&self, eng: &mut Engine) -> Result<usize> {
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        let count = Repo::open(self.repo_root())?.repair_ids()?;
        self.reconcile(eng)?;
        Ok(count)
    }

    /// Restores draft items and reconciles.
    pub(crate) async fn restore(self: &Arc<Self>, req: RestoreRequest) -> Result<RestoreResponse> {
        let response = self.blocking(move |d, eng| d.restore_locally(eng, req)).await?;
        self.retry_stopped_pull().await;
        Ok(response)
    }

    pub(super) fn restore_locally(&self, eng: &mut Engine, req: RestoreRequest) -> Result<RestoreResponse> {
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        let repo = Repo::open_git_only(self.repo_root())?;
        let draft = repo.draft()?;
        let before: BTreeSet<ItemRef> = draft.iter().map(|d| d.item.clone()).collect();
        // What a pull is Blocked on needs the user: to adopt once it is done.
        let blocked: BTreeSet<ItemRef> = match self.lifecycle().pull() {
            crate::state::PullState::Blocked { items, .. } | crate::state::PullState::Pending { items, .. } => {
                items.iter().cloned().collect()
            }
            crate::state::PullState::Clear => BTreeSet::new(),
        };
        let restored = match (req.all, req.items.is_empty()) {
            (true, true) => {
                check_draft_review(&repo, &draft, req.reviewed.as_deref(), &[], true)?;
                repo.restore_all_keeping(&blocked)?
            }
            (false, false) => {
                let items = check_draft_review(&repo, &draft, req.reviewed.as_deref(), &req.items, false)?;
                repo.restore_keeping(&items, &blocked)?
            }
            (true, false) => {
                return Err(Error::BadRequest("pass either items or all, not both".into()));
            }
            (false, true) => {
                return Err(Error::BadRequest("name the draft items to restore, or pass all".into()));
            }
        };
        let after: BTreeSet<ItemRef> = repo.draft()?.into_iter().map(|d| d.item).collect();
        let discarded: Vec<ItemRef> = before.difference(&after).cloned().collect();
        self.reconcile(eng)?;
        Ok(RestoreResponse { discarded, kept: restored.kept, overwritten: restored.overwritten })
    }

    pub(crate) fn write_skill_file(&self, eng: &mut Engine, req: &crate::local_api::WriteFileRequest) -> Result<()> {
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        if !sk1ll_core::content::write_file(&Repo::open(self.repo_root())?, req)? {
            return Err(Error::Conflict("File changed on disk".into()));
        }
        self.reconcile(eng).map(drop)
    }

    pub(crate) fn edit_tags(
        &self,
        eng: &mut Engine,
        req: &crate::local_api::EditTags,
    ) -> Result<crate::local_api::ItemTags> {
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        let repo = Repo::open(self.repo_root())?;
        // Tags go by Item ID, so a hand-made item gets its ID first.
        repo.assign_missing_ids()?;
        let tags = sk1ll_core::tags::edit(&repo, req)?;
        self.reconcile(eng)?;
        Ok(tags)
    }

    pub(crate) fn create_item(&self, eng: &mut Engine, req: crate::local_api::CreateItemRequest) -> Result<()> {
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        let repo = Repo::open(self.repo_root())?;
        match (&req.bundled, req.kind.as_str()) {
            (Some(bundled), "skill") => repo.add_bundled(bundled, &req.name)?,
            (Some(_), _) => return Err(Error::BadRequest("only skills are bundled".into())),
            (None, _) => repo.create_item(&req.kind, &req.name, req.description.as_deref().unwrap_or(""))?,
        }
        self.reconcile(eng)?;
        Ok(())
    }
    /// Restore brings the same Item ID and its toggles back.
    pub(crate) fn delete_item(&self, eng: &mut Engine, req: crate::local_api::DeleteItemRequest) -> Result<()> {
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        let deleted = Repo::open(self.repo_root())?.delete_item(&req.kind, &req.name);
        self.reconcile(eng)?;
        Ok(deleted?)
    }
    pub(crate) fn rename_item(
        &self,
        eng: &mut Engine,
        req: crate::local_api::RenameItemRequest,
    ) -> Result<crate::local_api::RenameItemResponse> {
        use sk1ll_core::repo::RenameError;
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        let repo = Repo::open(self.repo_root())?;
        // A hand-made item gets its Item ID first, so the rename keeps it.
        repo.assign_missing_ids()?;
        repo.check_rename(&req.kind, &req.name, &req.to)?;
        let item = if req.kind == "skill" { ItemRef::Skill(req.to.clone()) } else { ItemRef::Rule(req.to.clone()) };
        match repo.rename_item(&req.kind, &req.name, &req.to) {
            Ok(()) => {
                if let Err(e) = self.reconcile(eng) {
                    self.set_sync_error(format!("reconciling after renaming {} to {item}: {e}", req.name));
                }
                Ok(crate::local_api::RenameItemResponse { item })
            }
            Err(RenameError::Moved(e)) => {
                let _ = self.reconcile(eng);
                Err(Error::Internal(anyhow::anyhow!(
                    "`{}` was renamed to `{}`, but updating its metadata failed: {e}",
                    req.name,
                    req.to
                )))
            }
            Err(e @ RenameError::Stranded { .. }) => {
                self.set_error(e.to_string());
                Err(Error::Conflict(e.to_string()))
            }
            Err(RenameError::NotMoved(e)) => Err(e.into()),
        }
    }
}
