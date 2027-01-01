//! Where the Machine stands against the Baseline, as one value
//! ([`Lifecycle`]): Blocked, a pull pending, a refused push, and how the
//! histories elsewhere compare ([`Standing`]). Every change is
//! a transition method here; the matching [`StatusView`] fields are only ever
//! derived from it ([`Lifecycle::apply`]).
//!
//! The daemon keeps it behind a mutex of its own, never held across network
//! I/O. It is saved to the state file on every change (see [`PullRecord`]),
//! so a restart starts from the remembered block.

use sk1ll_proto::{ItemRef, headline};

use crate::local_api::{BackupState, BackupView, Confirmed, Divergence, StatusView, StoppedUpdate};
use crate::state::{PullRecord, PullState, PushRefusal};

/// How the histories elsewhere compare with `HEAD`, as the last reconcile
/// read it from the refs. Never saved: ancestry says it again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Standing {
    pub(crate) backup: Option<BackupStanding>,
    /// Some tip contains `HEAD` and more.
    pub(crate) newer: bool,
    pub(crate) diverged: Vec<Divergence>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackupStanding {
    pub(crate) url: String,
    pub(crate) automatic: bool,
    pub(crate) on_commit: bool,
    pub(crate) state: BackupState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lifecycle {
    record: PullRecord,
    standing: Standing,
    /// What the last contact with the backup failed at.
    backup_error: Option<String>,
}

impl Lifecycle {
    pub(crate) fn new(record: PullRecord, standing: Standing) -> Self {
        Self { record, standing, backup_error: None }
    }

    // -------------------------------------------------------------------
    // Transitions

    pub(crate) fn set_pull(&mut self, pull: PullState) {
        self.record.pull = pull;
    }

    /// The remote refused a push for good (`Some`), or that no longer
    /// stands (`None`: a push went through, or `HEAD` moved on).
    pub(crate) fn set_push_refused(&mut self, refusal: Option<PushRefusal>) {
        self.record.push_refused = refusal;
    }

    pub(crate) fn set_standing(&mut self, standing: Standing) {
        self.standing = standing;
    }

    /// The backup was reached and has `commit` (`None`: nothing of ours).
    pub(crate) fn confirm_backup(&mut self, commit: Option<String>, at: i64) {
        self.record.confirmed = commit.map(|commit| Confirmed { commit, at });
        self.backup_error = None;
        self.record.backup_authorization_required = false;
    }

    pub(crate) fn set_backup_error(&mut self, error: Option<String>) {
        if let Some(message) = &error {
            let lower = message.to_ascii_lowercase();
            self.record.backup_authorization_required |= [
                "permission denied (",
                "agent refused operation",
                "signing failed",
                "authentication failed",
                "authentication required",
                "invalid username or password",
                "invalid username or token",
                "http basic: access denied",
                "too many authentication failures",
                "could not read username",
                "could not read password",
                "terminal prompts disabled",
                "returned error: 401",
                "returned error: 403",
            ]
            .iter()
            .any(|needle| lower.contains(needle));
        }
        self.backup_error = error;
    }

    pub(crate) fn forget_peer(&mut self, id: &str) {
        let stopped = matches!(&self.record.pull,
            PullState::Blocked { source: Some(crate::local_api::Source::Peer(peer)), .. } if peer == id);
        if stopped {
            self.record.pull = PullState::Clear;
        }
    }

    /// The backup is another one now, or none.
    pub(crate) fn forget_backup(&mut self) {
        self.confirm_backup(None, 0);
        self.record.push_refused = None;
        if matches!(&self.record.pull, PullState::Blocked { source: Some(crate::local_api::Source::Backup), .. }) {
            self.record.pull = PullState::Clear;
        }
    }

    pub(crate) fn mark_draft_commit_complete(&mut self) {
        self.record.draft_commit_complete = true;
    }

    // -------------------------------------------------------------------
    // Queries

    pub(crate) fn pull(&self) -> &PullState {
        &self.record.pull
    }

    pub(crate) fn push_refused(&self) -> Option<&PushRefusal> {
        self.record.push_refused.as_ref()
    }

    /// The last pull stopped short of the tip it was moving onto (Blocked, or
    /// half-way): worth trying again once the Draft changes.
    pub(crate) fn pull_stopped(&self) -> bool {
        self.record.pull != PullState::Clear
    }

    /// What the state file keeps.
    pub(crate) fn record(&self) -> &PullRecord {
        &self.record
    }

    /// Derives the view's lifecycle fields, and the headline, which follows
    /// from them and the rest of the report.
    pub(crate) fn apply(&self, v: &mut StatusView) {
        v.draft_commit_complete = self.record.draft_commit_complete;
        let r = &mut v.report;
        let (blocked, pending): (Option<&Vec<ItemRef>>, Option<&Vec<ItemRef>>) = match &self.record.pull {
            PullState::Clear => (None, None),
            PullState::Blocked { items, .. } => (Some(items), None),
            PullState::Pending { items, .. } => (None, Some(items)),
        };
        r.blocked = blocked.is_some();
        r.clashes = blocked.cloned().unwrap_or_default();
        r.pull_pending = pending.cloned();
        r.push_refused = self.record.push_refused.as_ref().map(|refusal| refusal.reason.clone());
        r.behind = pending.is_some() || blocked.is_some() || self.standing.newer;
        r.diverged = !self.standing.diverged.is_empty();
        v.divergences = self.standing.diverged.clone();
        v.stopped = match &self.record.pull {
            PullState::Clear => None,
            PullState::Blocked { source, baseline, .. } | PullState::Pending { source, baseline, .. } => {
                Some(StoppedUpdate { source: source.clone(), commit: baseline.clone() })
            }
        };
        v.backup = self.standing.backup.as_ref().map(|backup| BackupView {
            url: backup.url.clone(),
            automatic: backup.automatic,
            on_commit: backup.on_commit,
            authorization_required: self.record.backup_authorization_required,
            state: if self.record.push_refused.is_some() { BackupState::Refused } else { backup.state },
            confirmed: self.record.confirmed.clone(),
            error: self.backup_error.clone(),
        });
        v.headline = headline(&v.report);
    }
}
