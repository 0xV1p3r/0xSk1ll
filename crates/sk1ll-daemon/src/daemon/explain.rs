use super::*;

use sk1ll_core::collections::Collections;
use sk1ll_core::explain::{Issue, Machine, Pull, Subject, Target, Unsent};
use sk1ll_core::git::plumbing;
use sk1ll_core::sync::{self, unmanaged};
use sk1ll_core::{Change, PlanOptions, recovery};

use crate::error::{Error, Result};
use crate::local_api::{ExplainQuery, Explanation};
use crate::state::PullState;

impl Daemon {
    /// Why an item is, or isn't, in the Harnesses, from the files as they
    /// are. A reader: no engine mutex, and nothing is written.
    pub(crate) fn explain(&self, q: &ExplainQuery) -> Result<Explanation> {
        self.require_repo()?;
        let root = self.repo_root();
        let (config, assignment) = self.preview_config()?;
        let repo = Repo::open(root);
        let Some(subject) = Subject::find(root, &q.item)? else {
            return Err(unknown_item(repo.ok().as_ref(), &config, &q.item));
        };
        let targets = Target::of(&config, q.harness.as_deref()).map_err(|e| Error::NotFound(e.to_string()))?;

        let lifecycle = self.lifecycle();
        let pull_pending = Repo::open_git_only(root)?.pull_pending()?;
        // What keeps sync from planning anything on this Machine.
        let blocker = match (&repo, lifecycle.pull()) {
            (_, PullState::Pending { items, .. }) if pull_pending => Some(Issue::pull_pending(items)),
            _ if pull_pending => Some(Issue::pull_pending(&[])),
            (Err(e), _) => Some(Issue::cannot_plan(e)),
            _ if plumbing::needs_harness_review(root)? => Some(Issue::review_harnesses()),
            _ => None,
        };
        let plan = |name: &str, harness: &sk1ll_core::Harness| match (&blocker, &repo) {
            (Some(issue), _) => Err((issue.clone(), String::new())),
            (None, Err(e)) => Err((Issue::cannot_plan(e), e.to_string())),
            (None, Ok(repo)) => {
                let one = [(name.to_string(), harness.clone())].into();
                sync::plan_cached(repo, &one, &assignment, PlanOptions::default(), &self.hashes)
                    .map_err(|e| (Issue::cannot_plan(&e), e.to_string()))
            }
        };
        // Sync plans every Harness before it changes one, so each is planned
        // here as well: one that can't be holds up the others.
        let plans: std::collections::BTreeMap<_, _> = config
            .harnesses()
            .into_iter()
            .map(|(name, harness)| {
                let plan = plan(&name, &harness);
                (name, plan)
            })
            .collect();
        let stopped = plans.iter().find_map(|(name, plan)| match plan {
            Err((_, why)) if blocker.is_none() => Some((name.clone(), why.clone())),
            _ => None,
        });

        let standing = self.standing();
        let pull = match lifecycle.pull() {
            PullState::Blocked { items, .. } => Pull::Blocked(items.clone()),
            _ if !standing.diverged.is_empty() => {
                Pull::Diverged(standing.diverged.iter().map(|d| d.name.clone()).collect())
            }
            _ if standing.newer => Pull::Behind,
            _ => Pull::UpToDate,
        };
        // Alone, there is no one to be ahead of.
        let shared = standing.backup.is_some() || !self.peers.links().is_empty();
        let unsent = if shared { self.unsent(&lifecycle, &subject, standing.backup.is_some())? } else { None };
        let machine = Machine {
            assignment: &assignment,
            // If it can't be read, no plan can be made either, which says so.
            collections: Collections::for_assignment(root, &assignment).unwrap_or_default(),
            repo: repo.as_ref().ok(),
            pull: &pull,
            stopped,
            sync_error: lock(&self.sync_error).clone(),
            recovered: recovery::entries(root)?,
            unsent: unsent.as_ref(),
        };
        let harnesses = targets
            .iter()
            .map(|target| {
                if target.off.is_none() {
                    let plan = plans.get(&target.name).map(|plan| plan.as_deref().map_err(|(issue, _)| issue));
                    let plan = plan.unwrap_or_else(|| blocker.as_ref().map_or(Ok(&[]), Err));
                    return subject.explain(target, plan, &machine);
                }
                let left = Repo::open_git_only(root)
                    .and_then(|repo| sync::placed(&repo, &target.name, &target.harness))
                    .map_err(|e| Issue::cannot_plan(&e));
                subject.explain(target, left.as_deref(), &machine)
            })
            .collect();
        Ok(Explanation { item: subject.item.clone(), id: subject.id.clone(), harnesses })
    }

    /// What of the item is only on this Machine: not committed, or not in
    /// the backup.
    fn unsent(&self, lifecycle: &Lifecycle, subject: &Subject, backup: bool) -> Result<Option<Unsent>> {
        let root = self.repo_root();
        let draft = Repo::open_git_only(root)?.draft()?;
        if let Some(entry) = draft.iter().find(|entry| entry.item == subject.item) {
            return Ok((entry.change != Change::Deleted).then_some(Unsent::Draft(entry.change)));
        }
        Ok(backup
            .then(|| plumbing::unpushed_items(root))
            .transpose()?
            .unwrap_or_default()
            .contains(&subject.item)
            .then(|| Unsent::Unpushed { refused: lifecycle.push_refused().map(|refusal| refusal.reason.clone()) }))
    }
}

pub(super) fn unknown_item(repo: Option<&Repo>, config: &MachineConfig, input: &str) -> Error {
    let name = input.strip_prefix("skill:").unwrap_or(input);
    let found = repo.and_then(|repo| unmanaged::discover(repo, &config.harnesses()).ok()).unwrap_or_default();
    let location = found
        .iter()
        .find(|skill| skill.name == name)
        .and_then(|skill| skill.variants.iter().flat_map(|variant| &variant.locations).next());
    Error::NotFound(match location {
        Some(location) => format!(
            "`{name}` is an unmanaged skill in `{}`, not in the skills repo; adopt it there with `sk1ll adopt {} {}`",
            location.harness,
            sk1ll_core::draft::shell_quote(&location.harness),
            sk1ll_core::draft::shell_quote(name)
        ),
        None => format!("no skill or rule `{input}` in the skills repo; `sk1ll list` lists them"),
    })
}
