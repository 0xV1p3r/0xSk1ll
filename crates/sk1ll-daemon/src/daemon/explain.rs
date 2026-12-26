use super::*;

use sk1ll_core::explain::{AssignmentState, Issue, Machine, Pull, Subject, Target, Unsent};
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
        let assignment = match assignment {
            Ok(assignment) => Some(assignment),
            Err(Error::Conflict(_)) if self.applied().is_none() => None,
            Err(e) => return Err(e),
        };
        let repo = Repo::open(root);
        let Some(subject) = Subject::find(root, &q.item)? else {
            return Err(unknown_item(repo.ok().as_ref(), &config, &q.item));
        };
        let targets = Target::of(&config, q.harness.as_deref()).map_err(|e| Error::NotFound(e.to_string()))?;

        let lifecycle = self.lifecycle();
        let managed = lifecycle.managed();
        let pull_pending = Repo::open_git_only(root)?.pull_pending()?;
        // What keeps sync from planning anything on this Machine.
        let blocker = match (&managed, &repo, lifecycle.pull()) {
            (Err(why), ..) => Some(Issue::unmanaged_machine(why, lifecycle.revoked())),
            (_, _, PullState::Pending { items, .. }) if pull_pending => Some(Issue::pull_pending(items)),
            _ if pull_pending => Some(Issue::pull_pending(&[])),
            (_, Err(e), _) => Some(Issue::cannot_plan(e)),
            _ if assignment.is_none() => Some(Issue::awaiting_assignment()),
            _ => None,
        };
        let plan = |name: &str, harness: &sk1ll_core::Harness| match (&blocker, &repo, &assignment) {
            (None, Ok(repo), Some(assignment)) => {
                let one = [(name.to_string(), harness.clone())].into();
                sync::plan_cached(repo, &one, assignment, PlanOptions::default(), &self.hashes)
                    .map_err(|e| (Issue::cannot_plan(&e), e.to_string()))
            }
            _ => Err((blocker.clone().unwrap_or_else(Issue::awaiting_assignment), String::new())),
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

        // On a Machine that is not managed nothing else matters.
        let is_managed = managed.is_ok();
        let (pull, unsent) = match is_managed && !self.is_standalone() {
            true => (self.pull_standing(&lifecycle)?, self.unsent(&lifecycle, &subject)?),
            false => (Pull::UpToDate, None),
        };
        let machine = Machine {
            assignment: assignment.as_ref(),
            repo: repo.as_ref().ok(),
            pull: &pull,
            stopped,
            sync_error: lock(&self.sync_error).clone(),
            recovered: if is_managed { recovery::entries(root)? } else { Vec::new() },
            unsent: unsent.as_ref(),
        };
        let harnesses = targets
            .iter()
            .map(|target| {
                if target.off.is_none() || !is_managed {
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
        Ok(Explanation {
            item: subject.item.clone(),
            id: subject.id.clone(),
            assignment: match &assignment {
                None => AssignmentState::Awaiting,
                Some(_) if self.is_standalone() || lifecycle.connected() => AssignmentState::Current,
                Some(_) => AssignmentState::Stale,
            },
            harnesses,
        })
    }

    fn pull_standing(&self, lifecycle: &Lifecycle) -> Result<Pull> {
        if let PullState::Blocked { items, .. } = lifecycle.pull() {
            return Ok(Pull::Blocked(items.clone()));
        }
        let (_, record) = lifecycle.persisted();
        let behind =
            record.server_baseline.is_some() && record.server_baseline != plumbing::baseline(self.repo_root())?;
        Ok(if behind { Pull::Behind } else { Pull::UpToDate })
    }

    /// What of the item the other Machines of the Fleet don't have.
    fn unsent(&self, lifecycle: &Lifecycle, subject: &Subject) -> Result<Option<Unsent>> {
        let root = self.repo_root();
        let draft = Repo::open_git_only(root)?.draft()?;
        if let Some(entry) = draft.iter().find(|entry| entry.item == subject.item) {
            return Ok((entry.change != Change::Deleted).then_some(Unsent::Draft(entry.change)));
        }
        Ok(plumbing::unpushed_items(root)?
            .contains(&subject.item)
            .then(|| Unsent::Unpushed { refused: lifecycle.push_refused().map(|refusal| refusal.reason.clone()) }))
    }
}

fn unknown_item(repo: Option<&Repo>, config: &MachineConfig, input: &str) -> Error {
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
