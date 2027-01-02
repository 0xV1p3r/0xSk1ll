use super::*;
use std::sync::Arc;

use sk1ll_core::draft::Keep;
use sk1ll_core::{ItemRef, Repo, default_commit_message, machine_author};

use crate::error::{Error, Result};
use crate::local_api::{
    BackupChange, BackupState, BackupView, CloneRequest, CommitRequest, CommitResponse, PullKeepRequest,
    PullKeepResult, PullResult, PushResult, Source,
};
use crate::state::{PullState, PushRefusal};
use sk1ll_core::git::plumbing;

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

impl Daemon {
    /// Fetches the backup's tip, moves onto it (draft carried along) and
    /// reconciles. The fetch runs without the engine mutex; moving onto what
    /// was fetched and the reconcile hold it, and move onto whatever was
    /// fetched last, whoever fetched it.
    pub(crate) async fn pull(self: &Arc<Self>) -> Result<PullResult> {
        self.pull_keeping(None).await.map(|(result, _)| result)
    }

    /// `POST /pull/keep`: [`Daemon::pull`], keeping the Draft's version of
    /// the clashing items named (see [`Repo::apply_keeping`]).
    pub(crate) async fn pull_keep(self: &Arc<Self>, req: PullKeepRequest) -> Result<PullKeepResult> {
        let keep = match (req.all, req.items.is_empty()) {
            (true, true) => Keep::All,
            (false, false) => {
                let root = self.repo_root().to_path_buf();
                let draft = self.blocking(move |_, _| Ok(Repo::open_git_only(&root)?.draft()?)).await?;
                Keep::Items(req.items.iter().map(|i| ItemRef::resolve(i, &draft)).collect::<Result<_, _>>()?)
            }
            (true, false) => return Err(Error::BadRequest("pass either items or all, not both".into())),
            (false, true) => return Err(Error::BadRequest("name the clashing items to keep, or pass all".into())),
        };
        let (pull, kept) = self.pull_keeping(Some(keep)).await?;
        Ok(PullKeepResult { pull, kept })
    }

    /// An update from a linked Machine that stopped this one is already
    /// here, and takes no network: the backup may be out of reach.
    async fn pull_keeping(self: &Arc<Self>, keep: Option<Keep>) -> Result<(PullResult, Vec<ItemRef>)> {
        let (world, stopped) = self
            .blocking(move |d, eng| {
                d.lock_repo(eng)?;
                let world = d.world()?;
                let stopped = match d.lifecycle().pull().clone() {
                    PullState::Blocked { source, baseline, .. } | PullState::Pending { source, baseline, .. }
                        if source != Some(Source::Backup) && !baseline.is_empty() =>
                    {
                        Some((source, baseline))
                    }
                    _ => {
                        d.require_origin()?;
                        None
                    }
                };
                Ok((world, stopped))
            })
            .await?;
        let fetched = match stopped {
            Some(_) => Ok(()),
            None => self.fetch_backup().await,
        };
        self.blocking(move |d, eng| {
            let result = fetched.and_then(|()| {
                d.same_world(&world)?;
                let root = d.repo_root();
                let target = match stopped {
                    Some((source, commit)) => Some((source, commit)),
                    // An error if it has other branches only.
                    None => Repo::open_git_only(root)?.remote_tip()?.map(|tip| (Some(Source::Backup), tip)),
                };
                match target {
                    Some((source, commit)) => d.apply_tip(eng, source, &commit, keep.as_ref()),
                    None => Ok((PullResult::UpToDate, Vec::new())),
                }
            });
            d.reconcile(eng)?;
            match &result {
                // What the last reconcile failed at isn't solved by a pull.
                Ok((PullResult::Blocked { .. }, _)) => {}
                Ok(_) => {
                    let sync_error = lock(&d.sync_error).clone();
                    d.update(|v| v.last_error = sync_error);
                }
                Err(e) => d.set_error(format!("pull: {e}")),
            }
            result
        })
        .await
    }

    /// Without the engine mutex: fetches from the backup, and records what
    /// of this Machine's it has. Moves neither the working tree, `HEAD` nor
    /// the index.
    async fn fetch_backup(self: &Arc<Self>) -> Result<()> {
        self.network(|d| {
            let root = d.repo_root();
            match Repo::open_git_only(root)?.fetch() {
                Ok(()) => {
                    let has = plumbing::backed_up(root)?;
                    d.note(|lc| lc.confirm_backup(has, now()));
                    Ok(())
                }
                Err(e) => {
                    d.note(|lc| lc.set_backup_error(Some(crate::auth::redact(&e.to_string()))));
                    Err(e.into())
                }
            }
        })
        .await
    }

    /// Whether the repo can fetch and push at all.
    fn require_origin(&self) -> Result<()> {
        if !plumbing::has_origin(self.repo_root())? {
            return Err(Error::Conflict("this repo has no Git backup; name one with `sk1ll backup set <url>`".into()));
        }
        Ok(())
    }

    /// Pushes the commits the backup doesn't have. What to push is checked
    /// under the engine mutex and pushed without it: exactly that commit, so
    /// one made meanwhile waits for the next push. The backup only ever
    /// fast-forwards. If it has commits this Machine lacks, they are fetched
    /// for the user to look at, and nothing here is rewritten.
    pub(super) async fn push_pending(self: &Arc<Self>) -> Result<bool> {
        let commit = self
            .blocking(|d, _| {
                d.require_repo()?;
                let root = d.repo_root();
                if !plumbing::has_unpushed(root)? {
                    return Ok(None);
                }
                Ok(Repo::open_git_only(root)?.prepare_push()?)
            })
            .await?;
        let Some(commit) = commit else { return Ok(false) };
        let sent = commit.clone();
        let pushed = self
            .network(move |d| Ok(Repo::open_git_only(d.repo_root()).and_then(|repo| repo.push_commit(&sent))))
            .await?;
        match pushed {
            Ok(()) => {
                tracing::info!("pushed");
                self.note(|lc| {
                    lc.confirm_backup(Some(commit), now());
                    lc.set_push_refused(None);
                });
                Ok(true)
            }
            // Its check of a new Baseline said no: trying again won't help.
            Err(e) if is_refused_push(&e) => {
                let reason = refusal_reason(&e);
                tracing::warn!("the backup refused {commit}: {reason}");
                self.note(|lc| lc.set_push_refused(Some(PushRefusal { commit, reason: reason.clone() })));
                Err(Error::Conflict(format!(
                    "the backup refused the push for good: {reason}. Pushing again won't help: fix what it names and \
                     commit the fix"
                )))
            }
            Err(e) if is_rejected_push(&e) => {
                self.fetch_backup().await?;
                let state = self.reading(|d| Ok(d.standing().backup.map(|backup| backup.state))).await?;
                Err(Error::Conflict(match state {
                    Some(BackupState::Ahead) => "nothing was pushed: the backup has newer commits; take them with \
                                                 `sk1ll pull`"
                        .into(),
                    Some(BackupState::Unrelated) => "nothing was pushed: the backup holds another repo; name an empty \
                                                     one with `sk1ll backup set <url>`"
                        .into(),
                    Some(BackupState::Diverged) => "nothing was pushed: the backup has commits this Machine lacks, \
                                                    and so does this Machine; merge them with `sk1ll resolve \
                                                    backup`"
                        .into(),
                    _ => format!("the backup rejected the push: {}", crate::auth::redact(&e.to_string())),
                }))
            }
            Err(e) => {
                self.note(|lc| lc.set_backup_error(Some(crate::auth::redact(&e.to_string()))));
                Err(e.into())
            }
        }
    }

    /// `POST /push`: pushes commits now.
    pub(crate) async fn push(self: &Arc<Self>) -> Result<PushResult> {
        self.push_as(false).await
    }

    async fn push_as(self: &Arc<Self>, automatic: bool) -> Result<PushResult> {
        self.blocking(|d, eng| {
            d.require_repo()?;
            d.lock_repo(eng)?;
            // A pending pull's tree is partial: nothing of it is pushed (core refuses it too).
            Repo::open_git_only(d.repo_root())?.require_no_pending_pull()?;
            d.require_origin()
        })
        .await?;
        let before = plumbing::remote_head(self.repo_root()).ok().flatten();
        let result = self.push_pending().await;
        let result = self
            .blocking(move |d, eng| {
                d.record_backup(automatic, before.as_deref(), &result);
                d.reconcile(eng)?;
                Ok(result)
            })
            .await?;
        match result {
            Ok(pushed) => Ok(PushResult { pushed }),
            Err(Error::Internal(e)) => {
                Err(Error::Unavailable(format!("push: {}", crate::auth::redact(&format!("{e:#}")))))
            }
            Err(e) => Err(e),
        }
    }

    /// `POST /clone`: takes the repo from a Git remote. Nothing goes into a
    /// Harness until the user confirmed them ([`Daemon::confirm_harnesses`]).
    pub(crate) async fn clone_repo(self: &Arc<Self>, req: CloneRequest) -> Result<()> {
        let url = req.url.trim();
        let source = sk1ll_core::source::without_cwd(url).ok_or_else(|| {
            Error::BadRequest(format!(
                "`{}` is neither a URL nor a full path; for a repo on this Machine, give its path from / or ~/, such as \
                 ~/skills.git",
                crate::auth::redact(url)
            ))
        })?;
        self.blocking(|d, _| d.require_no_repo()).await?;
        self.network(move |d| Ok(plumbing::clone(d.repo_root(), &source, true)?)).await?;
        self.blocking(|d, eng| {
            let root = d.repo_root();
            let has = plumbing::backed_up(root)?;
            d.note(|lc| {
                lc.forget_backup();
                lc.confirm_backup(has, now());
            });
            d.lock_repo(eng)?;
            if let Some(tip) = plumbing::rev(root, "HEAD")? {
                d.record_incoming(Some(&Source::Backup), None, &tip);
            }
            // An empty remote: a new repo, set up like one of `init`'s.
            if !plumbing::needs_harness_review(root)? {
                d.adopt_presets()?;
            }
            d.reconcile(eng).map(drop)
        })
        .await
    }

    /// `POST /harnesses/confirm`: what is in the repo may go into the
    /// Harnesses that are on.
    pub(crate) fn confirm_harnesses(&self, eng: &mut Engine) -> Result<()> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        if plumbing::needs_harness_review(self.repo_root())? {
            self.adopt_presets()?;
            plumbing::set_harness_review(self.repo_root(), false)?;
        }
        self.reconcile(eng).map(drop)
    }

    /// `POST /backup`.
    pub(crate) async fn change_backup(self: &Arc<Self>, change: BackupChange) -> Result<Option<BackupView>> {
        match change {
            BackupChange::Automatic { .. } | BackupChange::OnCommit => {
                let _harnesses = self.harness_changes.lock().await;
                self.blocking(move |d, eng| {
                    if let BackupChange::Automatic { enabled } = change {
                        MachineConfig::set_automatic_backup(&d.cfg.machine_config, enabled)?;
                    } else {
                        MachineConfig::set_backup_on_commit(&d.cfg.machine_config)?;
                    }
                    d.reconcile(eng).map(drop)
                })
                .await?;
            }
            BackupChange::Set { url } => {
                let url = url.trim().to_string();
                if url.is_empty() {
                    return Err(Error::BadRequest("name the Git remote to back up to".into()));
                }
                self.set_remote(Some(url)).await?;
                // To say at once whether it is empty, ours or another's; one
                // out of reach is still the backup.
                let _ = self.check_backup().await;
            }
            BackupChange::Remove => self.set_remote(None).await?,
        }
        Ok(self.view().backup)
    }

    async fn set_remote(self: &Arc<Self>, url: Option<String>) -> Result<()> {
        self.blocking(|d, eng| {
            d.require_repo()?;
            d.lock_repo(eng)
        })
        .await?;
        // One git operation on the remote at a time.
        self.network(move |d| {
            plumbing::set_remote(d.repo_root(), url.as_deref())?;
            d.note(|lc| lc.forget_backup());
            Ok(())
        })
        .await?;
        self.blocking(|d, eng| d.reconcile(eng).map(drop)).await
    }

    /// `POST /backup/check`: fetches for inspection, and applies nothing.
    pub(crate) async fn check_backup(self: &Arc<Self>) -> Result<Option<BackupView>> {
        self.blocking(|d, eng| {
            d.require_repo()?;
            d.lock_repo(eng)?;
            d.require_origin()
        })
        .await?;
        let fetched = self.fetch_backup().await;
        self.blocking(|d, eng| d.reconcile(eng)).await?;
        match fetched {
            Ok(()) => Ok(self.view().backup),
            Err(Error::Internal(e)) => {
                Err(Error::Unavailable(format!("reaching the backup: {}", crate::auth::redact(&format!("{e:#}")))))
            }
            Err(e) => Err(e),
        }
    }

    /// Commits into local history.
    pub(crate) async fn commit(self: &Arc<Self>, req: CommitRequest) -> Result<CommitResponse> {
        let response = self
            .blocking(move |d, eng| {
                let response = d.commit_locally(eng, req)?;
                d.reconcile(eng)?;
                Ok(response)
            })
            .await?;
        self.retry_stopped_pull().await;
        Ok(response)
    }

    pub(super) fn commit_locally(&self, eng: &mut Engine, req: CommitRequest) -> Result<CommitResponse> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let repo = Repo::open_git_only(self.repo_root())?;
        let draft = repo.draft()?;
        let items = super::content::check_draft_review(&repo, &draft, req.reviewed.as_deref(), &req.items, false)?;
        if items.is_empty() {
            return Err(Error::BadRequest("name the Draft items to commit".into()));
        }
        let id = self.machine_id.clone();
        let message =
            req.message.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| default_commit_message(&items, &id));
        let author = match req.author {
            Some(a) => Some(a),
            None if !repo.has_git_identity()? => Some(machine_author(&id)),
            None => None,
        };
        let reviewed: Vec<_> =
            req.reviewed.into_iter().flatten().map(|entry| (entry.item, entry.fingerprint)).collect();
        let sha = repo.commit_reviewed(&items, &message, author.as_deref(), &reviewed)?;
        self.note(|lc| lc.mark_draft_commit_complete());
        self.record_commit(&sha, &items);
        tracing::info!("committed {} as {sha}", items.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "));
        Ok(CommitResponse { sha, items, message })
    }
}

fn automatic_push(backup: &BackupView) -> bool {
    backup.automatic && !backup.authorization_required && backup.state == BackupState::Pending
}

/// Pushes commits on their own while automatic backup is on: once per new
/// `HEAD`, and after a failure that may pass (out of reach, timed out) a few
/// more times, further and further apart. A push the backup rejected waits
/// for the user, and a commit never does.
pub(crate) async fn back_up_automatically(d: Arc<Daemon>) {
    const ATTEMPTS: u32 = 8;
    let mut view = d.subscribe_view();
    let mut tried: (Option<String>, Option<String>, u32) = (None, None, 0);
    loop {
        let (head, url, wanted) = {
            let v = view.borrow_and_update();
            let backup = v.backup.as_ref().filter(|b| automatic_push(b));
            (v.report.baseline.clone(), backup.map(|b| b.url.clone()), backup.is_some())
        };
        if (&tried.0, &tried.1) != (&head, &url) {
            tried = (head, url, 0);
        }
        if !wanted || tried.2 >= ATTEMPTS {
            if view.changed().await.is_err() {
                return;
            }
            continue;
        }
        if tried.2 > 0 {
            let wait = d.cfg.backup_retry * 3u32.pow(tried.2 - 1).min(720);
            let changed = tokio::time::timeout(wait, async {
                let before = (tried.0.clone(), tried.1.clone());
                while view.changed().await.is_ok() {
                    let v = view.borrow_and_update();
                    let url = v.backup.as_ref().filter(|b| automatic_push(b)).map(|b| b.url.clone());
                    if (v.report.baseline.clone(), url) != before {
                        return;
                    }
                }
            });
            if changed.await.is_ok() {
                continue;
            }
        }
        match d.push_as(true).await {
            Ok(_) => {}
            Err(Error::Conflict(e)) => {
                tracing::warn!("automatic backup: {e}");
                d.note(|lc| lc.set_backup_error(Some(e)));
                tried.2 = ATTEMPTS;
                continue;
            }
            Err(e) if d.view().backup.is_some_and(|b| b.authorization_required) => {
                tracing::info!("automatic backup paused for authorization: {e}");
            }
            Err(e) => tracing::info!("automatic backup: {e}; trying again later"),
        }
        tried.2 += 1;
    }
}

/// Whether a push failed because the remote has commits we don't, as opposed
/// to it being unreachable or refusing it.
pub(super) fn is_rejected_push(e: &sk1ll_core::Error) -> bool {
    let text = e.to_string();
    ["[rejected]", "non-fast-forward", "fetch first", "failed to push some refs"].iter().any(|m| text.contains(m))
        && !text.contains("unable to access")
        && !is_refused_push(e)
}

/// Whether the remote refused the push itself (its pre-receive check, or a
/// limit): for good, until the commit changes. Losing a race for the branch
/// to another push is reported as `[remote rejected]` too, but is over once
/// that one is pulled.
pub(super) fn is_refused_push(e: &sk1ll_core::Error) -> bool {
    let text = e.to_string();
    (text.contains("[remote rejected]") || text.contains("pre-receive hook declined"))
        && !["incorrect old value", "cannot lock ref", "failed to update ref"].iter().any(|race| text.contains(race))
}

/// What the remote said about a refused push: its `remote:` lines.
fn refusal_reason(e: &sk1ll_core::Error) -> String {
    let text = match e {
        sk1ll_core::Error::Git { stderr, .. } => stderr.clone(),
        e => e.to_string(),
    };
    let said: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("remote:"))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if said.is_empty() { text.trim().to_string() } else { said.join("\n") }
}
