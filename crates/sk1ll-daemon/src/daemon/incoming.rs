//! What other histories hold that this Machine doesn't, and moving onto it.
//! A [`Source`] (the Git backup, or a linked Machine) has a tip, behind a
//! ref of its own; where that stands follows from ancestry alone
//! ([`Standing`]), so nothing about it is stored. The one thing remembered
//! is the update that stopped the Machine ([`PullState`]), pinned to its
//! source and commit.
//!
//! A tip that contains `HEAD` is applied by [`Daemon::apply_tip`], the only
//! way anything incoming reaches the working tree. One that went apart is
//! left until the user integrates it ([`Daemon::divergence`],
//! [`Daemon::resolve_divergence`]).

use super::*;

use sk1ll_core::draft::{Keep, MergePreview, Relation};
use sk1ll_core::git::{exchange, plumbing};
use sk1ll_core::{ItemRef, PullOutcome};

use crate::lifecycle::{BackupStanding, Standing};
use crate::local_api::{BackupState, Divergence, PullResult, ResolveRequest, Source};
use crate::state::PullState;

impl Standing {
    /// Reads where every source's tip stands against `HEAD`.
    pub(crate) fn read(root: &Path, config: &Path) -> Self {
        let mut standing = Self::default();
        let Ok(repo) = Repo::open_git_only(root) else { return standing };
        let relation = |tip: &str| match repo.relation(tip) {
            Ok(relation) => Some(relation),
            Err(e) => {
                tracing::debug!("comparing {tip}: {e}");
                None
            }
        };
        if let Ok(Some(url)) = plumbing::remote_url(root) {
            let tip = plumbing::remote_head(root).ok().flatten();
            let state = match tip.as_deref().and_then(relation) {
                None | Some(Relation::Contained) => BackupState::Pending,
                Some(Relation::Same) => BackupState::Current,
                Some(Relation::Newer) => BackupState::Ahead,
                Some(Relation::Diverged { .. }) => BackupState::Diverged,
                Some(Relation::Unrelated) => BackupState::Unrelated,
            };
            match (state, tip) {
                (BackupState::Ahead, _) => standing.newer = true,
                (BackupState::Diverged, Some(commit)) => {
                    standing.diverged.push(Divergence { source: Source::Backup, name: "Git backup".into(), commit });
                }
                _ => {}
            }
            let policy = MachineConfig::load(config).map(|config| config.backup).unwrap_or_default();
            standing.backup = Some(BackupStanding {
                url,
                automatic: policy.automatic && !policy.on_commit,
                on_commit: policy.on_commit,
                state,
            });
        }
        for (id, commit) in exchange::peer_tips(root).unwrap_or_default() {
            match relation(&commit) {
                Some(Relation::Newer) => standing.newer = true,
                Some(Relation::Diverged { .. }) => {
                    let source = Source::Peer(id.clone());
                    standing.diverged.push(Divergence { source, name: id, commit });
                }
                _ => {}
            }
        }
        standing
    }
}

impl Daemon {
    /// Where every source stands, with the linked Machines' names.
    pub(super) fn standing(&self) -> Standing {
        let mut standing = Standing::read(self.repo_root(), &self.cfg.machine_config);
        for divergence in &mut standing.diverged {
            divergence.name = self.source_name(&divergence.source);
        }
        standing
    }

    pub(crate) fn source_name(&self, source: &Source) -> String {
        match source {
            Source::Backup => "Git backup".into(),
            Source::Peer(id) => self.peers.name(id).unwrap_or_else(|| id.clone()),
        }
    }

    /// After a Draft change, which may have cleared what stopped the last
    /// update: tries again, once per change of the Draft.
    pub(super) async fn retry_stopped_pull(self: &Arc<Self>) {
        if self.draft_moved.swap(false, std::sync::atomic::Ordering::SeqCst) && self.lifecycle().pull_stopped() {
            self.advance().await;
        }
    }

    /// Moves onto what is here already and only waits to be applied: the
    /// update that stopped this Machine, then any newer tip a linked Machine
    /// sent. No network. The backup's tip waits for an explicit Pull.
    pub(crate) async fn advance(self: &Arc<Self>) {
        let result = self
            .blocking(|d, eng| {
                if d.require_repo().is_err() {
                    return Ok(());
                }
                d.lock_repo(eng)?;
                let advanced = d.advance_locally(eng);
                d.reconcile(eng)?;
                advanced
            })
            .await;
        if let Err(e) = result {
            self.set_error(format!("applying an update: {e}"));
        }
    }

    fn advance_locally(&self, eng: &mut Engine) -> Result<()> {
        let root = self.repo_root().to_path_buf();
        let repo = Repo::open_git_only(&root)?;
        // Why the last tip tried can't be used at all, unless one that
        // includes it can.
        let mut unusable = None;
        // The commit it stops at, if it does.
        let mut stops_at = |eng: &mut Engine, source, tip: &str| {
            let applied = self.apply_tip(eng, source, tip, None);
            let stopped = matches!(self.lifecycle().pull(), PullState::Blocked { baseline, .. } if baseline == tip);
            match applied {
                Ok((PullResult::Blocked { baseline, .. }, _)) => {
                    unusable = None;
                    Ok(Some(baseline))
                }
                Ok(_) => {
                    unusable = None;
                    Ok(None)
                }
                Err(e) if stopped => {
                    unusable = Some(e);
                    Ok(Some(tip.to_string()))
                }
                Err(e) => Err(e),
            }
        };
        let last = self.lifecycle().pull().clone();
        let mut pinned = match last {
            PullState::Pending { source, baseline, .. } => stops_at(eng, source, &baseline)?,
            PullState::Blocked { source, baseline, .. }
                if repo.relation(&baseline).is_ok_and(|r| r == Relation::Newer) =>
            {
                stops_at(eng, source, &baseline)?
            }
            _ => None,
        };
        if plumbing::rev(&root, "HEAD")?.is_none() {
            return unusable.map_or(Ok(()), Err);
        }
        for (id, tip) in exchange::peer_tips(&root)? {
            // Its link was removed, and what it sent is about to be.
            if self.peers.link(&id).is_none() {
                continue;
            }
            // Stopped at one update, only one that includes it takes its place.
            let supersedes =
                |pinned: &String| *pinned != tip && plumbing::is_ancestor(&root, pinned, &tip).unwrap_or(false);
            if pinned.as_ref().is_some_and(|pinned| !supersedes(pinned)) || repo.relation(&tip)? != Relation::Newer {
                continue;
            }
            pinned = stops_at(eng, Some(Source::Peer(id)), &tip)?;
        }
        unusable.map_or(Ok(()), Err)
    }

    /// Moves onto `incoming`, whose objects are here, and records where that
    /// left the Machine. A commit that writes a file through a filter driver,
    /// which the skills repo doesn't support, leaves the Machine Blocked on
    /// it, and the error says why. An update that stopped half-way is
    /// finished first.
    ///
    /// With `keep`, it keeps the Draft's version of those clashing items and
    /// returns the ones it kept. Without, it finishes a keep that stopped
    /// half-way, once no pull is pending.
    pub(super) fn apply_tip(
        &self,
        eng: &mut Engine,
        source: Option<Source>,
        incoming: &str,
        keep: Option<&Keep>,
    ) -> Result<(PullResult, Vec<ItemRef>)> {
        let root = self.repo_root().to_path_buf();
        let repo = Repo::open_git_only(&root)?;
        if source == Some(Source::Backup) && !repo.pull_pending()? {
            let first = match plumbing::rev(&root, "HEAD")? {
                None => Some(plumbing::adopt_first_baseline(&root, incoming)?),
                Some(_) => plumbing::adopt_first_baseline_over_init(&root, incoming)?,
            };
            if let Some(first) = first {
                let (result, pull) = match first {
                    plumbing::FirstBaseline::Adopted(to) => (PullResult::Updated { from: None, to }, PullState::Clear),
                    plumbing::FirstBaseline::Blocked { baseline, items } => (
                        PullResult::Blocked { baseline: baseline.clone(), items: items.clone(), pending: false },
                        PullState::Blocked { source, baseline, items },
                    ),
                };
                if let PullResult::Updated { to, .. } = &result {
                    self.record_incoming(Some(&Source::Backup), None, to);
                }
                self.note(|lc| lc.set_pull(pull));
                return Ok((result, Vec::new()));
            }
        }
        let head = plumbing::rev(&root, "HEAD")?;
        let by = source.clone();
        let lock = eng.lock.as_ref().ok_or_else(|| Error::Conflict(format!("{} is not locked", root.display())))?;
        let mut kept = Vec::new();
        let outcome = match keep {
            Some(keep) => repo.apply_keeping(lock, incoming, keep).map(|pulled| {
                kept = pulled.kept;
                pulled.outcome
            }),
            None => repo.apply_incoming(lock, incoming),
        };
        if outcome.is_ok() && keep.is_none() && !repo.pull_pending()? {
            // An interrupted keep becomes its saved report, read with the status.
            repo.finish_keeping(lock)?;
        }
        let (result, pull) = match outcome {
            Ok(PullOutcome::UpToDate) => (PullResult::UpToDate, PullState::Clear),
            Ok(PullOutcome::Updated { from, to }) => (PullResult::Updated { from: Some(from), to }, PullState::Clear),
            Ok(PullOutcome::Diverged { incoming }) => (PullResult::Diverged { incoming }, PullState::Clear),
            Ok(PullOutcome::Blocked { baseline, items }) => {
                tracing::warn!("blocked: {baseline} clashes with the draft");
                let pending = repo.pull_pending()?;
                let (b, i) = (baseline.clone(), items.clone());
                let pull = match pending {
                    true => PullState::Pending { source, baseline: b, items: i },
                    false => PullState::Blocked { source, baseline: b, items: i },
                };
                (PullResult::Blocked { baseline, items, pending }, pull)
            }
            // It went through; a save made to a file it replaced is in the
            // recovery area, which the report lists as a conflict.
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
                self.note(|lc| lc.set_pull(PullState::Blocked { source, baseline, items }));
                return Err(Error::Conflict(format!("can't pull: {e}")));
            }
            Err(e) => return Err(e.into()),
        };
        if let PullResult::Updated { from, to } = &result {
            tracing::info!("baseline is now {to}");
            self.record_incoming(by.as_ref(), from.as_deref(), to);
        }
        self.note(|lc| lc.set_pull(pull));
        Ok((result, kept))
    }

    /// A preview of integrating the history of `source`, which went apart
    /// from this Machine's. A reader: no engine mutex; it writes only objects.
    pub(crate) fn divergence(&self, source: &Source) -> Result<MergePreview> {
        self.require_repo()?;
        let root = self.repo_root();
        let tip = match source {
            Source::Backup => plumbing::remote_head(root)?,
            Source::Peer(id) => exchange::peer_tip(root, id)?,
        };
        let tip = tip.ok_or_else(|| Error::NotFound(format!("nothing is known of {}", self.source_name(source))))?;
        Ok(Repo::open_git_only(root)?.preview_merge(&tip)?)
    }

    /// Integrates the two histories as the user settled the preview: a merge
    /// commit every Machine then fast-forwards to.
    pub(crate) async fn resolve_divergence(self: &Arc<Self>, req: ResolveRequest) -> Result<PullResult> {
        self.blocking(move |d, eng| {
            d.require_repo()?;
            d.lock_repo(eng)?;
            let root = d.repo_root();
            let now = exchange::peer_tips(root)?.into_iter().map(|(_, tip)| tip).chain(plumbing::remote_head(root)?);
            if !now.into_iter().any(|tip| tip == req.theirs) {
                return Err(Error::Conflict("the other side has moved on since the preview; look at it again".into()));
            }
            let repo = Repo::open_git_only(root)?;
            let message = req.message.filter(|m| !m.trim().is_empty());
            let message = message.unwrap_or_else(|| format!("merge changes on {}", d.machine_id));
            let author = if repo.has_git_identity()? { None } else { Some(sk1ll_core::machine_author(&d.machine_id)) };
            let lock = eng.lock.as_ref().ok_or_else(|| Error::Conflict("the repo is not locked".into()))?;
            let merged = repo.confirm_merge(lock, &req.ours, &req.theirs, &req.settled, &message, author.as_deref());
            let pending = repo.pull_pending()?;
            if let Some(to) = plumbing::rev(root, "HEAD")?.filter(|to| !pending && *to != req.ours) {
                d.record_incoming(None, Some(&req.ours), &to);
            }
            d.reconcile(eng)?;
            Ok(match merged {
                Ok(PullOutcome::Updated { from, to }) => PullResult::Updated { from: Some(from), to },
                Ok(PullOutcome::Blocked { baseline, items }) => PullResult::Blocked { baseline, items, pending },
                Ok(PullOutcome::UpToDate | PullOutcome::Diverged { .. }) => PullResult::UpToDate,
                // The merge went through (see `apply_tip`).
                Err(sk1ll_core::Error::Displaced { .. }) if !pending => {
                    let to = plumbing::rev(d.repo_root(), "HEAD")?.unwrap_or_default();
                    PullResult::Updated { from: Some(req.ours), to }
                }
                Err(e) => return Err(e.into()),
            })
        })
        .await
    }
}
