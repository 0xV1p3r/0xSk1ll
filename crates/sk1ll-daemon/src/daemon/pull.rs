use super::*;
use std::sync::Arc;

use sk1ll_core::draft::Keep;
use sk1ll_core::{ItemRef, PullOutcome, Repo, default_commit_message, machine_author};

use crate::error::{Error, Result};
use crate::local_api::{CommitRequest, CommitResponse, Event, PullKeepRequest, PullKeepResult, PullResult, PushResult};
use crate::state::{PullState, PushRefusal};
use sk1ll_core::git::plumbing;

impl Daemon {
    /// After a Draft change, which may have cleared what stopped the last
    /// pull: a Blocked Machine pulls again, once per change of the Draft.
    pub(super) async fn retry_stopped_pull(self: &Arc<Self>) {
        if self.draft_moved.swap(false, std::sync::atomic::Ordering::SeqCst)
            && self.lifecycle().pull_stopped()
            && self.remote.reachable(self)
        {
            let _ = self.pull().await;
        }
    }

    /// Fetches the server's baseline and moves onto it (draft carried along),
    /// pushes queued commits, and reconciles. The fetch (or the first clone)
    /// and the push run without the engine mutex; moving onto what was
    /// fetched and the reconcile hold it. Each step under the mutex checks
    /// again that the daemon still manages the repo, and moves onto whatever
    /// was fetched last, whoever fetched it. A pull that moved nothing
    /// changed no Input, so its reconcile has nothing to do.
    pub(crate) async fn pull(self: &Arc<Self>) -> Result<PullResult> {
        self.pull_keeping(None).await.map(|(result, _)| result)
    }

    /// `POST /pull/keep`: [`Daemon::pull`], keeping the Draft's version of
    /// the clashing items named (see [`Repo::pull_keeping`]).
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

    async fn pull_keeping(self: &Arc<Self>, keep: Option<Keep>) -> Result<(PullResult, Vec<ItemRef>)> {
        self.blocking(move |d, eng| {
            d.ensure_managed()?;
            d.lock_repo(eng)?;
            d.remote.check(d.repo_root())
        })
        .await?;
        let result = match self.network(|d| d.fetch_baseline()).await {
            Ok(()) => self.pull_fetched_keeping(keep).await,
            Err(e) => Err(e),
        };
        let result = match result {
            Ok((r, kept)) if self.remote.pushes_commits() && !matches!(r, PullResult::Blocked { .. }) => {
                // What the server refused for good waits for a new commit or
                // an explicit push.
                match self.blocking(|d, _| d.head_refused()).await {
                    Ok(true) => Ok((r, kept)),
                    Ok(false) => self.push_pending().await.map(|_| (r, kept)),
                    Err(e) => Err(e),
                }
            }
            result => result,
        };
        self.blocking(move |d, eng| {
            if d.idle() {
                return result;
            }
            d.reconcile(eng)?;
            match &result {
                Ok((r, _)) => {
                    if let PullResult::Updated { to, .. } = r {
                        tracing::info!("baseline is now {to}");
                    }
                    // What the last reconcile failed at isn't solved by a pull.
                    if !matches!(r, PullResult::Blocked { .. }) {
                        let sync_error = lock(&d.sync_error).clone();
                        d.update(|v| v.last_error = sync_error);
                    }
                }
                Err(e) => d.set_error(format!("pull: {e}")),
            }
            result
        })
        .await
    }

    /// Without the engine mutex: fetches the Baseline from the remote
    /// ([`crate::remote::Remote::fetch`]).
    pub(super) fn fetch_baseline(&self) -> Result<()> {
        self.remote.fetch(self.repo_root())
    }

    /// The local half of a pull ([`Daemon::pull_inner`]) under the engine
    /// mutex.
    async fn pull_fetched(self: &Arc<Self>) -> Result<PullResult> {
        self.pull_fetched_keeping(None).await.map(|(result, _)| result)
    }

    async fn pull_fetched_keeping(self: &Arc<Self>, keep: Option<Keep>) -> Result<(PullResult, Vec<ItemRef>)> {
        self.blocking(move |d, eng| {
            d.ensure_managed()?;
            d.lock_repo(eng)?;
            d.pull_inner(eng, keep.as_ref())
        })
        .await
    }

    /// The local half of a pull: moves onto the baseline fetched last. A
    /// Baseline that writes a file through a filter driver, which the skills
    /// repo doesn't support, leaves the Machine Blocked on it, and the error
    /// says why.
    ///
    /// With `keep`, it keeps the Draft's version of those clashing items
    /// and returns the ones it kept. A plain pull finishes a keep that
    /// stopped half-way, once no pull is pending.
    fn pull_inner(&self, eng: &mut Engine, keep: Option<&Keep>) -> Result<(PullResult, Vec<ItemRef>)> {
        let mut kept = Vec::new();

        let root = self.repo_root().to_path_buf();
        let repo = Repo::open_git_only(&root)?;
        let first = if repo.pull_pending()? {
            None
        } else {
            match plumbing::rev(&root, "HEAD")? {
                None => Some(plumbing::adopt_first_baseline(&root)?),
                Some(_) => plumbing::adopt_first_baseline_over_init(&root)?,
            }
        };
        let (result, pull) = if let Some(first) = first {
            match first {
                plumbing::FirstBaseline::Adopted(to) => (PullResult::Updated { from: None, to }, PullState::Clear),
                plumbing::FirstBaseline::Empty => (PullResult::UpToDate, PullState::Clear),
                plumbing::FirstBaseline::Blocked { baseline, items } => (
                    PullResult::Blocked {
                        baseline: baseline.clone(),
                        items: items.clone(),
                        pending: false,
                        uncommitted: Vec::new(),
                    },
                    PullState::Blocked { baseline, items },
                ),
            }
        } else {
            let head = plumbing::rev(&root, "HEAD")?;
            let lock = eng.lock.as_ref().ok_or_else(|| Error::Conflict(format!("{} is not locked", root.display())))?;
            let pulled = match keep {
                Some(keep) => repo.pull_keeping(lock, keep).map(|pulled| {
                    kept = pulled.kept;
                    pulled.outcome
                }),
                None => repo.pull_fetched(lock),
            };
            let pulled = match pulled {
                // An interrupted keep becomes its saved report, read with the status.
                Ok(outcome) if keep.is_none() && !repo.pull_pending()? => {
                    repo.finish_keeping(lock)?;
                    Ok(outcome)
                }
                pulled => pulled,
            };
            match pulled {
                Ok(PullOutcome::UpToDate) => (PullResult::UpToDate, PullState::Clear),
                Ok(PullOutcome::Updated { from, to }) => {
                    (PullResult::Updated { from: Some(from), to }, PullState::Clear)
                }
                Ok(PullOutcome::Blocked { baseline, items, uncommitted }) => {
                    tracing::warn!("blocked: baseline {baseline} clashes with the draft");
                    let pending = repo.pull_pending()?;
                    let pull = if pending {
                        PullState::Pending { baseline: baseline.clone(), items: items.clone() }
                    } else {
                        PullState::Blocked { baseline: baseline.clone(), items: items.clone() }
                    };
                    (PullResult::Blocked { baseline, items, pending, uncommitted }, pull)
                }
                // The pull went through; a save made to a file it replaced
                // is in the recovery area, which the report lists as a conflict.
                Err(e @ sk1ll_core::Error::Displaced { .. }) if !repo.pull_pending()? => {
                    tracing::warn!("{e}");
                    let result = match plumbing::rev(&root, "HEAD")? {
                        Some(to) if Some(&to) != head.as_ref() => PullResult::Updated { from: head, to },
                        _ => PullResult::UpToDate,
                    };
                    (result, PullState::Clear)
                }
                Err(sk1ll_core::Error::FilterDriver { baseline, paths, items }) => {
                    let e = sk1ll_core::Error::FilterDriver { baseline: baseline.clone(), paths, items: items.clone() };
                    tracing::warn!("blocked: {e}");
                    let pull = PullState::Blocked { baseline, items };
                    let remote = plumbing::remote_head(&root)?;
                    self.note(|lc| {
                        lc.set_pull(pull);
                        lc.set_server_baseline(remote);
                    });
                    return Err(Error::Conflict(format!("can't pull: {e}")));
                }
                Err(e) => return Err(e.into()),
            }
        };
        let remote = plumbing::remote_head(&root)?;
        self.note(|lc| {
            lc.set_pull(pull);
            if remote.is_some() {
                lc.set_server_baseline(remote);
            }
        });
        Ok((result, kept))
    }

    /// Pushes committed commits the server doesn't have. What to push is
    /// checked under the engine mutex and pushed without it: exactly that
    /// commit, so one made meanwhile waits for the next push. A push the
    /// server rejected as not fast-forward is retried once after pulling its
    /// baseline; any other failure (unreachable, timed out) is returned right
    /// away.
    pub(super) async fn push_pending(self: &Arc<Self>) -> Result<bool> {
        let mut retried = false;
        loop {
            let commit = self
                .blocking(|d, _| {
                    d.ensure_managed()?;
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
                .network(move |d| {
                    let root = d.repo_root();
                    d.remote.check_push(root)?;
                    let pushed = Repo::open_git_only(root).and_then(|repo| repo.push_commit(&sent));
                    if pushed.is_ok() {
                        let remote = plumbing::remote_head(root)?;
                        d.note(|lc| {
                            lc.set_server_baseline(remote);
                            lc.set_push_refused(None);
                            if d.remote.pushes_commits() {
                                lc.mark_draft_commit_complete();
                            }
                        });
                    }
                    Ok(pushed)
                })
                .await?;
            match pushed {
                Ok(()) => {
                    tracing::info!("pushed to the server");
                    return Ok(true);
                }
                // Its check of a new Baseline said no: trying again won't help.
                Err(e) if is_refused_push(&e) => {
                    let reason = refusal_reason(&e);
                    tracing::warn!("the server refused {commit}: {reason}");
                    self.note(|lc| lc.set_push_refused(Some(PushRefusal { commit, reason: reason.clone() })));
                    return Err(Error::Conflict(format!(
                        "the server refused the push for good: {reason}. Pushing again won't help: fix what it \
                         names and commit the fix"
                    )));
                }
                Err(first) if !retried && is_rejected_push(&first) => {
                    tracing::info!("push rejected ({first}); pulling first");
                    retried = true;
                    self.network(|d| d.fetch_baseline()).await?;
                    let pulled = self.pull_fetched().await?;
                    if let PullResult::Blocked { items, .. } = pulled {
                        return Err(Error::Conflict(format!("can't push: {}", crate::local_api::blocked_hint(&items))));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// `POST /push`: pushes committed commits now.
    pub(crate) async fn push(self: &Arc<Self>) -> Result<PushResult> {
        self.blocking(|d, eng| {
            d.ensure_managed()?;
            d.lock_repo(eng)?;
            // A pending pull's tree is partial: nothing of it is pushed (core refuses it too).
            Repo::open_git_only(d.repo_root())?.require_no_pending_pull()?;
            d.remote.check(d.repo_root())
        })
        .await?;
        let result = self.push_pending().await;
        self.blocking(|d, eng| d.reconcile(eng)).await?;
        match result {
            Ok(pushed) => Ok(PushResult { pushed }),
            Err(Error::Internal(e)) => {
                Err(Error::Unavailable(format!("push: {}", crate::auth::redact(&format!("{e:#}")))))
            }
            Err(e) => Err(e),
        }
    }

    /// On (re)connecting: push what's queued and pull.
    pub(crate) async fn on_connected(self: &Arc<Self>) -> Result<()> {
        if self.idle() {
            return Ok(());
        }
        self.pull().await.map(drop)
    }

    /// Commits under the engine mutex; where the remote takes commits as
    /// they are made (the server), it then pushes, and the state is
    /// reconciled once the push is done.
    pub(crate) async fn commit(self: &Arc<Self>, req: CommitRequest) -> Result<CommitResponse> {
        let mut response = self.blocking(move |d, eng| d.commit_locally(eng, req)).await?;
        if self.remote.pushes_commits() {
            if self.remote.reachable(self) {
                match self.push_pending().await {
                    Ok(_) => response.pushed = true,
                    Err(e) => {
                        let (sha, items) = (response.sha.clone(), response.items.clone());
                        (response.push_refused, response.uncommitted) =
                            self.blocking(move |d, _| d.after_failed_push(&sha, &items)).await.unwrap_or_default();
                        response.push_error = Some(crate::auth::redact(&e.to_string()));
                    }
                }
            } else {
                response.push_error = Some("offline: queued until the server is reachable".to_string());
            }
        }
        let push_error = response.push_error.clone();
        self.blocking(move |d, eng| {
            d.reconcile(eng)?;
            if let Some(e) = &push_error {
                d.set_error(format!("push: {e}"));
            }
            Ok(())
        })
        .await?;
        self.retry_stopped_pull().await;
        Ok(response)
    }

    /// Whether the server refused the commit `sha` of `items` for good, and
    /// whether the pull before the push turned it back into Draft changes.
    /// That pull may also have rebased it, which only changes its id.
    fn after_failed_push(&self, sha: &str, items: &[ItemRef]) -> Result<(bool, bool)> {
        let root = self.repo_root();
        let moved = !plumbing::is_ancestor(root, sha, "HEAD")?;
        let uncommitted = moved && Repo::open_git_only(root)?.draft()?.iter().any(|d| items.contains(&d.item));
        Ok((self.head_refused()? && !uncommitted, uncommitted))
    }

    /// Whether the server refused to take the current `HEAD` for good.
    fn head_refused(&self) -> Result<bool> {
        let lifecycle = self.lifecycle();
        let Some(refused) = lifecycle.push_refused() else { return Ok(false) };
        Ok(plumbing::rev(self.repo_root(), "HEAD")?.as_ref() == Some(&refused.commit))
    }

    pub(super) fn commit_locally(&self, eng: &mut Engine, req: CommitRequest) -> Result<CommitResponse> {
        self.ensure_managed()?;
        self.lock_repo(eng)?;
        let repo = Repo::open_git_only(self.repo_root())?;
        let draft = repo.draft()?;
        let items = super::content::check_draft_review(&repo, &draft, req.reviewed.as_deref(), &req.items, false)?;
        if items.is_empty() {
            return Err(Error::BadRequest("name the draft items to commit".into()));
        }
        let id = self.ident.machine_id().to_string();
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
        if self.is_standalone() {
            self.note(|lc| lc.mark_draft_commit_complete());
        }
        tracing::info!("committed {} as {sha}", items.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "));
        Ok(CommitResponse {
            sha,
            items,
            message,
            pushed: false,
            push_error: None,
            push_refused: false,
            uncommitted: false,
        })
    }

    /// The server's baseline is now `baseline`: pull unless already on it. A
    /// nudge for the baseline the machine is on (the server sends one on every
    /// connect) changes no Input, so its reconcile has nothing to do.
    pub(crate) async fn nudge(self: &Arc<Self>, baseline: String) -> Result<()> {
        let pull = self
            .blocking(move |d, eng| {
                if d.idle() {
                    return Ok(false);
                }
                d.note(|lc| lc.set_server_baseline(Some(baseline.clone())));
                d.event(Event::Fleet);
                let current = plumbing::baseline(d.repo_root()).unwrap_or(None);
                if current.as_deref() != Some(baseline.as_str()) || d.lifecycle().pull_stopped() {
                    return Ok(true);
                }
                d.reconcile(eng)?;
                Ok(false)
            })
            .await?;
        if pull {
            self.pull().await?;
        }
        Ok(())
    }
}

/// Whether a push failed because the server has commits we don't (worth a pull
/// and one retry), as opposed to the server being unreachable or refusing it.
pub(super) fn is_rejected_push(e: &sk1ll_core::Error) -> bool {
    let text = e.to_string();
    ["[rejected]", "non-fast-forward", "fetch first", "failed to push some refs"].iter().any(|m| text.contains(m))
        && !text.contains("unable to access")
        && !is_refused_push(e)
}

/// Whether the server refused the push itself (its pre-receive check, or a
/// limit): for good, until the commit changes. Losing a race for the branch
/// to another push is reported as `[remote rejected]` too, but is over once
/// that one is pulled.
pub(super) fn is_refused_push(e: &sk1ll_core::Error) -> bool {
    let text = e.to_string();
    (text.contains("[remote rejected]") || text.contains("pre-receive hook declined"))
        && !["incorrect old value", "cannot lock ref", "failed to update ref"].iter().any(|race| text.contains(race))
}

/// What the server said about a refused push: its `remote:` lines.
fn refusal_reason(e: &sk1ll_core::Error) -> String {
    let text = match e {
        sk1ll_core::Error::Git { stderr, .. } => stderr.clone(),
        e => e.to_string(),
    };
    let said: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("remote:"))
        .map(|line| line.trim())
        .map(|line| line.strip_prefix("sk1ll-server: ").unwrap_or(line))
        .filter(|line| !line.is_empty())
        .collect();
    if said.is_empty() { text.trim().to_string() } else { said.join("\n") }
}
