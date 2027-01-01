//! This Machine's Assignment over time (`/assignment/history`).

use serde::{Deserialize, Serialize};

use super::{ItemRef, MachineName, PlacementView, Url};
use sk1ll_core::ItemId;
use sk1ll_core::assignment::ToggleKind;
pub use sk1ll_core::collections::CollectionChange;

/// What changed this Machine's Assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum AssignmentOrigin {
    /// This Machine's user, through the app or a command.
    Local,
    /// An edit of the Assignment file.
    HandEdit,
    /// The user of a linked Machine that may manage this one.
    Peer { machine: MachineName },
    /// One recorded change taken back.
    Undo { revision: u64 },
    /// An earlier revision or a named snapshot, restored.
    Restore,
    /// A Machine configuration file.
    MachineConfig,
}

/// An [`AssignmentOrigin`] without its details, to filter by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentOriginKind {
    Local,
    HandEdit,
    Peer,
    Undo,
    Restore,
    MachineConfig,
    /// The change was made, but what made it was not recorded.
    Unknown,
}

impl AssignmentOriginKind {
    pub fn of(origin: Option<&AssignmentOrigin>) -> Self {
        match origin {
            Some(AssignmentOrigin::Local) => Self::Local,
            Some(AssignmentOrigin::HandEdit) => Self::HandEdit,
            Some(AssignmentOrigin::Peer { .. }) => Self::Peer,
            Some(AssignmentOrigin::Undo { .. }) => Self::Undo,
            Some(AssignmentOrigin::Restore) => Self::Restore,
            Some(AssignmentOrigin::MachineConfig) => Self::MachineConfig,
            None => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::HandEdit => "hand_edit",
            Self::Peer => "peer",
            Self::Undo => "undo",
            Self::Restore => "restore",
            Self::MachineConfig => "machine_config",
            Self::Unknown => "unknown",
        }
    }
}

/// `GET /assignment/history`: a page of recorded changes, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentHistoryQuery {
    /// Only changes older than this revision: the last one of the page before.
    #[serde(default)]
    pub before: Option<u64>,
    /// 50 unless said otherwise, 200 at most.
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub origin: Option<AssignmentOriginKind>,
    /// Changes of this Harness, under its earlier names too.
    #[serde(default)]
    pub harness: Option<String>,
    /// Changes of this item, and of the collections it is in now:
    /// `skill:<name>`, `rule:<name>` or an Item ID. Or those of one
    /// collection: `collection:<name>` or its ID.
    #[serde(default)]
    pub item: Option<String>,
}

/// A Harness that got another name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessRenamed {
    pub from: String,
    pub to: String,
}

/// An item by its ID, with the name it has now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignedItem {
    pub id: ItemId,
    /// `None`: no item in the repo has this ID now.
    pub item: Option<ItemRef>,
}

/// A collection by its ID, with the name it has now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedCollection {
    pub id: ItemId,
    /// `None`: the repo has no such collection now.
    pub name: Option<String>,
}

/// One recorded change of this Machine's Assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentChangeView {
    /// The revision it made.
    pub revision: u64,
    /// The revision it was made from. `None`: the history starts here. More
    /// than one lower if the revisions between were not recorded.
    pub previous: Option<u64>,
    /// Unix seconds, when sk1ll recorded it.
    pub at: i64,
    /// `None`: not recorded, as when sk1ll stopped right after the change.
    pub origin: Option<AssignmentOrigin>,
    /// It renamed a Harness and changed nothing else.
    pub renamed: Option<HarnessRenamed>,
    /// The Harnesses it changed, as they were called then.
    pub harnesses: Vec<String>,
    /// The first few items it changed a toggle of.
    pub items: Vec<AssignedItem>,
    /// The first few collections it turned on or off, or cleared.
    pub collections: Vec<ChangedCollection>,
    /// How many toggles, collection settings and defaults it changed.
    pub values: usize,
    /// The Assignment before and after it can be rebuilt.
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentHistory {
    pub changes: Vec<AssignmentChangeView>,
    /// Older ones match too.
    pub more: bool,
    /// The Assignment's revision now.
    pub revision: u64,
    /// Why the recorded history can't be shown.
    pub problem: Option<String>,
}

/// One Assignment to compare: this Machine's at some point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum AssignmentPoint {
    Now,
    /// As that revision left it.
    Revision {
        revision: u64,
    },
    /// A named snapshot.
    Snapshot {
        name: String,
    },
}

/// `POST /assignment/history/compare`; changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareAssignmentsRequest {
    pub from: AssignmentPoint,
    pub to: AssignmentPoint,
}

/// A default that differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultChange {
    pub before: bool,
    pub after: bool,
}

/// An item whose toggle, or whether it is on, differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemToggleChange {
    #[serde(flatten)]
    pub item: AssignedItem,
    /// `skill` or `rule`.
    pub kind: ToggleKind,
    /// The explicit toggle; `None`: it follows the collections it is in that
    /// are set there, or the Harness default.
    pub before: Option<bool>,
    pub after: Option<bool>,
    /// Whether it is on. What a collection holds is not recorded, so one that
    /// follows a collection is as if it had always held what it holds now.
    pub on_before: bool,
    pub on_after: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessComparison {
    pub harness: String,
    /// sk1ll syncs into it now.
    pub here: bool,
    /// Whether it has an entry of its own; without one it follows
    /// [`AssignmentComparison::new_harnesses_default`].
    pub own_before: bool,
    pub own_after: bool,
    /// `None`: the same in both.
    pub new_skills_default: Option<DefaultChange>,
    pub new_rules_default: Option<DefaultChange>,
    #[serde(default)]
    pub collections: Vec<CollectionChange>,
    /// Those that only follow a collection are as the collections are now:
    /// what one held then is not recorded.
    pub items: Vec<ItemToggleChange>,
}

/// What differs between two Assignments of this Machine. A Harness renamed
/// between the two goes by its later name in both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentComparison {
    /// The revisions compared.
    pub from: u64,
    pub to: u64,
    /// The renames made between them, oldest first.
    pub renamed: Vec<HarnessRenamed>,
    /// What a Harness without an entry has; `None`: the same in both.
    pub new_harnesses_default: Option<DefaultChange>,
    /// Only those that differ.
    pub harnesses: Vec<HarnessComparison>,
}

/// `GET /assignment/history/{revision}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentChangeDetails {
    pub change: AssignmentChangeView,
    /// `None` for the start of the history, or if a side can't be rebuilt.
    pub comparison: Option<AssignmentComparison>,
}

/// An Assignment the user kept under a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedAssignment {
    pub name: String,
    /// Unix seconds, when it was saved.
    pub at: i64,
    /// The revision it was taken from.
    pub revision: u64,
}

/// `POST /assignment/snapshots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveNamedAssignment {
    pub name: String,
    pub from: AssignmentPoint,
}

/// `POST /assignment/snapshots/rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameNamedAssignment {
    pub name: String,
    pub to: String,
}

/// `POST /assignment/snapshots/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteNamedAssignment {
    pub name: String,
}

/// What a restore brings back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum RestoreTarget {
    /// What one recorded change replaced, on top of the present Assignment.
    Undo { revision: u64 },
    /// The whole Assignment, as that revision left it.
    Revision { revision: u64 },
    /// The whole Assignment of a named snapshot.
    Snapshot { name: String },
}

/// One item's toggle, or one collection's setting, in one Harness.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AssignmentToggle {
    pub harness: String,
    pub kind: ToggleKind,
    pub id: ItemId,
}

/// `POST /assignment/restore/preview` and `POST /assignment/restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreAssignmentRequest {
    pub target: RestoreTarget,
    /// For an undo: toggles changed again since that go back too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<AssignmentToggle>,
    /// The preview's, which a restore needs: 409 if the Assignment or what
    /// would become of it changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// A toggle the undone change set that has another value by now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedSince {
    pub harness: String,
    pub kind: ToggleKind,
    #[serde(flatten)]
    pub item: AssignedItem,
    /// For a collection, its name now. Its ID is in `id`, and `item` is `null`.
    pub collection: Option<String>,
    /// What the undone change replaced; `None`: no toggle, or a collection
    /// that decided nothing.
    pub before: Option<bool>,
    pub now: Option<bool>,
    /// The request includes it, so it goes back too.
    pub included: bool,
}

/// What a restore would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentRestorePreview {
    pub fingerprint: String,
    /// From now to the result. Nothing in it: there is nothing to restore.
    pub changes: AssignmentComparison,
    pub changed_since: Vec<ChangedSince>,
    /// Harnesses it changes that sk1ll doesn't sync into now: they were
    /// removed or are off.
    pub missing_harnesses: Vec<String>,
    /// Harnesses with an entry now and none in what is restored: they
    /// follow its default for new Harnesses again.
    pub new_harnesses: Vec<String>,
    /// What the sync would place and remove because of it; `None` if that
    /// can't be planned now.
    pub placements: Option<Vec<PlacementView>>,
}

impl Url for &AssignmentHistoryQuery {
    fn url(&self, route: &str) -> String {
        let (before, limit) = (self.before.map(|n| n.to_string()), self.limit.map(|n| n.to_string()));
        super::query(
            route,
            &[
                ("before", before.as_deref()),
                ("limit", limit.as_deref()),
                ("origin", self.origin.map(AssignmentOriginKind::as_str)),
                ("harness", self.harness.as_deref()),
                ("item", self.item.as_deref()),
            ],
        )
    }
}
