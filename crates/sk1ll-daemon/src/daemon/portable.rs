//! This Machine's configuration, exported to a file and restored from one
//! (ADR 0015). [`sk1ll_core::portable`] decides what is in the file and what
//! restoring it changes; this makes the changes, in an order that places
//! nothing unwanted wherever it stops:
//!
//! 1. `machine.toml` as it is goes into a copy beside the state file.
//! 2. Each Harness that is on now and would be synced with its new Assignment
//!    in its old place is turned off ([`Plan::paused`]).
//! 3. The Assignment is written, which syncs the Harnesses still on.
//! 4. `machine.toml` is written as restored, and synced.
//!
//! The Library's marks, which place nothing, go last.
//!
//! If 3 fails, 2 is taken back. Stopped after 2 or 3, some Harnesses are off
//! and the copy stays under its pending name, so the next preview says so.
//! Restoring the file again finishes it: its result doesn't depend on what
//! was off.

use super::*;

use std::path::{Path, PathBuf};

use sk1ll_core::config_file::Snapshot;
use sk1ll_core::git::plumbing;
use sk1ll_core::harness_rename::RenameIntent;
use sk1ll_core::portable::{AppPreferences, Document, HarnessEffect, Plan, Request, plan};

use crate::activity::NewActivity;
use crate::error::{Error, Result};
use crate::local_api::{
    ActivityAction, AssignmentOrigin, Event, ExportedConfig, LibraryRestore, RestoreConfigPreview,
    RestoreConfigRequest, RestoreParts, RestoredConfig,
};
use crate::store::AssignmentWrite;
use crate::store::library::Marks;

impl Daemon {
    /// The configuration as readers see it. It takes the engine only to
    /// record that it was exported.
    pub(crate) fn export_config(&self, app: Option<AppPreferences>) -> Result<ExportedConfig> {
        self.no_pending_rename()?;
        let config = MachineConfig::load(&self.cfg.machine_config)?;
        let items = Repo::open(self.repo_root())?.item_ids()?;
        // Unreadable, they go without their names; the IDs are what counts.
        let collections = sk1ll_core::Collections::load(self.repo_root()).unwrap_or_default();
        let marks = self.library.read();
        let mut document = Document::of(&config, &self.current_assignment()?, &items, &collections, app);
        if marks.problem.is_none() {
            document = document.with_library(marks.library, &items);
        }
        let mut exported = document.export()?;
        exported.warnings.extend(
            marks.problem.map(|problem| format!("favorites, pins and saved searches are left out, because {problem}")),
        );
        self.record(NewActivity::new(ActivityAction::ConfigExported));
        Ok(ExportedConfig { text: exported.text, warnings: exported.warnings })
    }

    /// A reader: what restoring `request` would do. Writes nothing.
    pub(crate) fn preview_restore_config(&self, request: &Request) -> Result<RestoreConfigPreview> {
        let (plan, _, library) = self.plan_restore(request)?;
        let mut warnings = plan.warnings;
        if plumbing::needs_harness_review(self.repo_root())? {
            warnings.push(
                "nothing goes into the Harnesses yet: this repo came from elsewhere, and you still have to confirm \
                 which Harnesses take its content"
                    .into(),
            );
        }
        let pending = self.cfg.pending_config_copy();
        let unfinished = pending.symlink_metadata().is_ok();
        if unfinished {
            warnings.push(format!(
                "an earlier restore stopped half-way and may have left Harnesses off. Restoring the same file again \
                 finishes it; machine.toml as it was before is in {}",
                pending.display()
            ));
        }
        Ok(RestoreConfigPreview {
            fingerprint: plan.fingerprint,
            path: self.cfg.machine_config.clone(),
            contents: RestoreParts {
                harnesses: !plan.document.harnesses.is_empty(),
                assignment: plan.document.assignment.is_some(),
                notifications: plan.document.notifications.is_some(),
                library: plan.document.library.is_some(),
            },
            harnesses: plan.harnesses,
            kept: plan.kept,
            not_detected: plan.not_detected,
            paths: plan.paths,
            assignment: plan.assignment,
            notifications: plan.notifications,
            library,
            app: plan.document.app,
            placed: plan.placed.iter().map(placement_view).collect(),
            sync: plan.sync.iter().map(placement_view).collect(),
            problems: plan.problems,
            warnings,
            unfinished,
        })
    }

    /// The plan, the Assignment revision it was made from, and what it adds
    /// to the Library's marks. The fingerprint covers the revision, the
    /// marks, the repo and the review besides what the plan itself reads.
    fn plan_restore(&self, request: &Request) -> Result<(Plan, u64, Option<LibraryRestore>)> {
        self.no_pending_rename()?;
        let root = self.repo_root();
        let current = self.store.get(self)?;
        let review = plumbing::needs_harness_review(root)?;
        let repo = Repo::open(root)?;
        let marks = request.parts.library.then(|| self.library.read());
        let seen = marks.as_ref().map(|marks| (&marks.library, &marks.problem));
        let context = format!("{:?} {} {review} {seen:?}", RepoIdentity::of(root), current.revision);
        let mut plan = plan(&repo, &self.cfg.machine_config, &current.assignment, request, &context)?;
        let mut library = None;
        if let (Some(Marks { library: here, problem }), Some(wanted)) = (marks, &plan.document.library) {
            plan.warnings.extend(problem);
            library = Some(here.restored(wanted, &repo.item_ids()?, &plan.document.names)?.1);
        }
        Ok((plan, current.revision, library))
    }

    /// A rename that stopped between its writes has the Harness under either
    /// name; the next reconcile finishes it.
    fn no_pending_rename(&self) -> Result<()> {
        match RenameIntent::load(&self.cfg.state_dir, &self.cfg.machine_config)? {
            Some(intent) => Err(Error::Conflict(format!(
                "finish the pending Harness rename from `{}` to `{}` first",
                intent.request.from, intent.request.to
            ))),
            None => Ok(()),
        }
    }

    /// Restores what was previewed. The caller holds
    /// [`Daemon::harness_changes`]. Fails with nothing applied, or saying
    /// what couldn't be taken back; once the Assignment is written, what
    /// stopped is in the result. During the review of a repo from
    /// elsewhere it changes the configuration, and nothing is placed until
    /// the user ends the review.
    pub(crate) fn restore_config(&self, eng: &mut Engine, req: &RestoreConfigRequest) -> Result<RestoredConfig> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let expected =
            req.fingerprint.as_deref().ok_or_else(|| Error::BadRequest("preview the restore first".into()))?;
        let (plan, revision, library) = self.plan_restore(&req.request)?;
        if plan.fingerprint != expected {
            return Err(Error::Conflict(
                "this Machine's configuration changed since the preview; preview again".into(),
            ));
        }
        if let Some(why) = plan.blocked() {
            return Err(Error::BadRequest(why));
        }
        let config = &self.cfg.machine_config;
        let rewrites = plan.before != plan.after;
        let pending = self.cfg.pending_config_copy();
        // One left by a restore that stopped half-way is the older, whole one: it stays.
        let copied = rewrites && pending.symlink_metadata().is_err();
        if copied {
            crate::state::write_private(&pending, plan.before.as_bytes())?;
        }
        let drop_copy = || {
            if copied {
                let _ = std::fs::remove_file(&pending);
            }
        };
        let choices = MachineConfig::from_snapshot(&plan.snapshot)?.choices();
        let mut now = &plan.before;
        let mut errors = Vec::new();
        let mut done = NewActivity::new(ActivityAction::ConfigRestored);
        if let Some(next) = &plan.next {
            if let Some(paused) = &plan.paused {
                replace(config, now, paused).inspect_err(|_| drop_copy())?;
                now = paused;
                // Off only until the restore is done, so not worth an entry.
                if let Ok(paused) = MachineConfig::load(config) {
                    self.assume_harness_choices(paused.choices());
                }
            }
            let write = AssignmentWrite::Replace { assignment: next.clone(), expected: revision };
            let written = self.store.write(self, eng, &write, &AssignmentOrigin::MachineConfig);
            // The next look compares with what was there before the restore.
            self.assume_harness_choices(choices);
            match written {
                Ok(update) => {
                    done = done.revision(update.revision);
                    errors = update.errors;
                }
                // Its revision wasn't recorded, but the file is the new one:
                // with the old machine.toml, it would place items where
                // neither configuration has them.
                Err(e) if sk1ll_core::Assignment::load(&self.cfg.assignment).is_ok_and(|now| now == *next) => {
                    self.event(Event::Status);
                    return Ok(RestoredConfig {
                        complete: false,
                        paused: plan.paused_names,
                        previous: rewrites.then_some(pending),
                        errors: vec![format!("the Assignment is restored, but the restore stopped there: {e}")],
                    });
                }
                Err(e) => {
                    let (restored, e) = self.take_back_pause(eng, &plan, &pending, e);
                    if restored {
                        drop_copy();
                    }
                    return Err(e);
                }
            }
        }
        if rewrites && let Err(e) = replace(config, now, &plan.after) {
            let Some(_) = &plan.next else {
                drop_copy();
                return Err(e);
            };
            errors.insert(0, format!("the Assignment is restored, but machine.toml is not: {e}"));
            self.event(Event::Status);
            return Ok(RestoredConfig { complete: false, paused: plan.paused_names, previous: Some(pending), errors });
        }
        // Also one a stopped restore left when nothing was left to write.
        let previous = pending.symlink_metadata().is_ok().then(|| self.keep_copy(&pending));
        match self.reconcile(eng) {
            Ok(failed) => errors.extend(failed.into_iter().filter(|e| !errors.contains(e)).collect::<Vec<_>>()),
            Err(e) => errors.push(format!("sync: {e}")),
        }
        if let Some(wanted) = plan.document.library.as_ref().filter(|_| library.is_some_and(|l| l.changes())) {
            let restored = self.change_library(|here| Ok(here.restored(wanted, &[], &plan.document.names)?.0));
            errors.extend(restored.err().map(|e| format!("favorites, pins and saved searches are not restored: {e}")));
        }
        self.event(Event::Status);
        for harness in plan.harnesses.iter().filter(|h| h.effect != HarnessEffect::Unchanged) {
            done = done.harness(&harness.name);
        }
        self.record(done);
        Ok(RestoredConfig { complete: true, paused: Vec::new(), previous, errors })
    }

    /// The Assignment couldn't be written: `machine.toml` goes back to what
    /// it was, unless it was edited meanwhile. Whether it did, and `e` saying so.
    fn take_back_pause(&self, eng: &mut Engine, plan: &Plan, pending: &Path, e: Error) -> (bool, Error) {
        let back = match &plan.paused {
            Some(paused) => replace(&self.cfg.machine_config, paused, &plan.before),
            None => Ok(()),
        };
        if let Err(back) = back {
            let off = plan.paused_names.join(", ");
            let e = e.reworded(|why| {
                format!(
                    "the Assignment was not restored: {why}. {off} stays off, because machine.toml could not be put \
                     back either: {back}. As it was before, it is in {}",
                    pending.display()
                )
            });
            return (false, e);
        }
        if plan.paused.is_some()
            && let Err(e) = self.reconcile(eng)
        {
            tracing::warn!("syncing after a restore was taken back: {e}");
        }
        (true, e.reworded(|why| format!("nothing was restored: {why}")))
    }

    /// The restore is done: its copy of `machine.toml` replaces the one of
    /// the restore before.
    fn keep_copy(&self, pending: &Path) -> PathBuf {
        let kept = self.cfg.config_copy();
        match std::fs::rename(pending, &kept) {
            Ok(()) => kept,
            Err(e) => {
                tracing::warn!("renaming {}: {e}", pending.display());
                pending.to_path_buf()
            }
        }
    }
}

/// Writes `next` over `machine.toml` if it still holds `current`.
fn replace(config: &Path, current: &str, next: &str) -> Result<()> {
    let snapshot = Snapshot::take(config)?;
    if snapshot.text()? != current {
        return Err(sk1ll_core::Error::Changed("machine.toml was edited meanwhile".into()).into());
    }
    if current != next {
        snapshot.replace(next)?;
    }
    Ok(())
}
