//! What happened on this Machine (`/activity`).

use serde::{Deserialize, Serialize};

use super::{ItemRef, MachineName, Url, query};
use sk1ll_core::ItemId;

/// What an [`ActivityEntry`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityAction {
    /// A commit made here, a merge included.
    CommitCreated,
    /// Commits from the backup or a linked Machine, applied here.
    CommitsReceived,
    AssignmentChanged,
    /// An undone change, or a restored revision or snapshot.
    AssignmentRestored,
    ImportAdded,
    ImportUpdated,
    ImportRemoved,
    ImportForked,
    HarnessAdded,
    HarnessChanged,
    HarnessEnabled,
    HarnessDisabled,
    HarnessRemoved,
    HarnessRenamed,
    BackupSucceeded,
    BackupFailed,
    LinkAdded,
    LinkRemoved,
    /// Content set aside in Recovery that stays until the user decides.
    RecoveryKept,
    RecoveryAdopted,
    RecoveryDiscarded,
    RecoveryExported,
    /// An earlier revision of an item, restored into the Draft.
    ItemRestored,
    ConfigExported,
    ConfigRestored,
}

impl ActivityAction {
    pub const ALL: [Self; 25] = [
        Self::CommitCreated,
        Self::CommitsReceived,
        Self::AssignmentChanged,
        Self::AssignmentRestored,
        Self::ImportAdded,
        Self::ImportUpdated,
        Self::ImportRemoved,
        Self::ImportForked,
        Self::HarnessAdded,
        Self::HarnessChanged,
        Self::HarnessEnabled,
        Self::HarnessDisabled,
        Self::HarnessRemoved,
        Self::HarnessRenamed,
        Self::BackupSucceeded,
        Self::BackupFailed,
        Self::LinkAdded,
        Self::LinkRemoved,
        Self::RecoveryKept,
        Self::RecoveryAdopted,
        Self::RecoveryDiscarded,
        Self::RecoveryExported,
        Self::ItemRestored,
        Self::ConfigExported,
        Self::ConfigRestored,
    ];

    /// Its name in the API and in commands: `commit_created`.
    pub fn name(self) -> &'static str {
        match self {
            Self::CommitCreated => "commit_created",
            Self::CommitsReceived => "commits_received",
            Self::AssignmentChanged => "assignment_changed",
            Self::AssignmentRestored => "assignment_restored",
            Self::ImportAdded => "import_added",
            Self::ImportUpdated => "import_updated",
            Self::ImportRemoved => "import_removed",
            Self::ImportForked => "import_forked",
            Self::HarnessAdded => "harness_added",
            Self::HarnessChanged => "harness_changed",
            Self::HarnessEnabled => "harness_enabled",
            Self::HarnessDisabled => "harness_disabled",
            Self::HarnessRemoved => "harness_removed",
            Self::HarnessRenamed => "harness_renamed",
            Self::BackupSucceeded => "backup_succeeded",
            Self::BackupFailed => "backup_failed",
            Self::LinkAdded => "link_added",
            Self::LinkRemoved => "link_removed",
            Self::RecoveryKept => "recovery_kept",
            Self::RecoveryAdopted => "recovery_adopted",
            Self::RecoveryDiscarded => "recovery_discarded",
            Self::RecoveryExported => "recovery_exported",
            Self::ItemRestored => "item_restored",
            Self::ConfigExported => "config_exported",
            Self::ConfigRestored => "config_restored",
        }
    }
}

/// Why something failed. Never the message: it can hold a URL, a path or
/// what a remote printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityFailure {
    /// It could not be reached, or refused the login.
    Unreachable,
    /// It refused the commits for good.
    Refused,
    /// Its history has commits this Machine lacks.
    OutOfStep,
    /// It holds another repo.
    Unrelated,
    Other,
}

/// An item an entry is about, as it was called then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityItem {
    pub item: ItemRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<ItemId>,
}

/// One thing that happened. It names items, Harnesses and Machines, and holds
/// no content, commit message, path, URL or error text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    /// Grows with every entry.
    pub id: u64,
    /// Unix seconds.
    pub at: i64,
    pub action: ActivityAction,
    /// The linked Machine it came from or is about; `None`: this one alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineName>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<ActivityItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harnesses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The Assignment's revision after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// How many commits, toggles or entries it covers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ActivityFailure>,
}

/// Which entries `GET /activity` returns: those every given filter lets
/// through, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityQuery {
    /// The identity of a linked Machine, or of this one for what it did alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// An Item ID, or an item (`skill:pdf`, or `pdf` for a Skill or Rule):
    /// then what is called that now, and what was recorded under that name
    /// without an Item ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// Any of these; all if empty. Separated by commas in a request.
    #[serde(default, with = "actions", skip_serializing_if = "Vec::is_empty")]
    pub action: Vec<ActivityAction>,
    /// Unix seconds: not before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
    /// Unix seconds: before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// The cursor: [`ActivityPage::next`] of the page before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<u64>,
    /// How many entries at most; 50 if not given, and never more than 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

impl Url for &ActivityQuery {
    fn url(&self, route: &str) -> String {
        let action = self.action.iter().map(|action| action.name()).collect::<Vec<_>>().join(",");
        let (from, to) = (self.from.map(|n| n.to_string()), self.to.map(|n| n.to_string()));
        let (before, limit) = (self.before.map(|n| n.to_string()), self.limit.map(|n| n.to_string()));
        query(
            route,
            &[
                ("machine", self.machine.as_deref()),
                ("item", self.item.as_deref()),
                ("action", (!action.is_empty()).then_some(&*action)),
                ("from", from.as_deref()),
                ("to", to.as_deref()),
                ("before", before.as_deref()),
                ("limit", limit.as_deref()),
            ],
        )
    }
}

/// `GET /activity`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityPage {
    /// Newest first.
    pub entries: Vec<ActivityEntry>,
    /// The cursor of the next page; `None`: there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
    /// This Machine, whose log it is.
    pub machine: MachineName,
    /// The linked Machines in the whole log, by their latest name.
    pub machines: Vec<MachineName>,
    /// The actions in the whole log.
    pub actions: Vec<ActivityAction>,
}

/// A list of actions as one query value.
mod actions {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    use super::ActivityAction;

    pub(super) fn serialize<S: Serializer>(actions: &[ActivityAction], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&actions.iter().map(|action| action.name()).collect::<Vec<_>>().join(","))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ActivityAction>, D::Error> {
        let names = String::deserialize(d)?;
        let known = |name: &str| ActivityAction::ALL.into_iter().find(|action| action.name() == name);
        let unknown = |name: &str| D::Error::custom(format!("unknown action `{name}`"));
        names.split(',').filter(|name| !name.is_empty()).map(|name| known(name).ok_or_else(|| unknown(name))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::ActivityAction;

    #[test]
    fn an_action_has_one_name_everywhere() {
        for action in ActivityAction::ALL {
            assert_eq!(serde_json::to_value(action).unwrap(), action.name());
        }
    }
}
