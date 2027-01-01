//! Types the daemon, its clients and other Machines exchange: Assignment
//! changes and a Machine's report of itself. Only serde types and pure
//! functions live here, no I/O or async runtime.
//!
//! Timestamps are Unix seconds (UTC).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use sk1ll_core::ItemId;
pub use sk1ll_core::assignment::{Assignment, HarnessAssignment, ToggleKind};

// ---------------------------------------------------------------------------
// Items

/// A skill, rule, the manifest or another repo path, as core names it in
/// drafts. On the wire it is a string: `skill:pdf`, `rule:10-git`,
/// `manifest` or `other:<path>`; it never carries content.
pub use sk1ll_core::draft::ItemRef;

/// A Machine's Assignment at one revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentSnapshot {
    /// Grows with every change of this Machine's Assignment.
    pub revision: u64,
    #[serde(flatten)]
    pub assignment: Assignment,
}

/// What a daemon reports about its Machine. Names and ids only, never content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineReport {
    /// Commit the machine's harnesses are built from; `None` before the first pull.
    #[serde(default)]
    pub baseline: Option<String>,
    /// Items with uncommitted changes in the machine's repo.
    #[serde(default)]
    pub drafts: Vec<ItemRef>,
    /// Items in commits the machine's Git backup doesn't have.
    #[serde(default)]
    pub unpushed: Vec<ItemRef>,
    /// The skills and rules in the machine's working tree, including
    /// items in drafts or unpushed commits.
    #[serde(default)]
    pub items: Vec<ReportedItem>,
    /// The collections of its working tree, which its Assignment may have on
    /// or off. `None`: a sk1ll that knows none, or they can't be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collections: Option<Vec<ReportedCollection>>,
    #[serde(default)]
    pub inventory_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory_error: Option<String>,
    #[serde(default)]
    pub conflicts: Vec<ConflictRef>,
    /// Harnesses present on the machine.
    #[serde(default)]
    pub harnesses: Vec<ReportedHarness>,
    /// A newer baseline clashes with the draft, so the machine stays on its old one.
    #[serde(default)]
    pub blocked: bool,
    /// Draft items that clash with the newer baseline (when `blocked`).
    #[serde(default)]
    pub clashes: Vec<ItemRef>,
    /// A journal is still active. The entries are the items blocking it, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_pending: Option<Vec<ItemRef>>,
    /// The daemon knows of a newer tip it hasn't applied yet.
    #[serde(default)]
    pub behind: bool,
    /// Another history went apart from this Machine's: someone has to
    /// integrate them.
    #[serde(default)]
    pub diverged: bool,
    /// The Git backup refused this Machine's commits for good: why. Pushing again won't help.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push_refused: Option<String>,
}

/// A harness on a machine: its name and its kind, the preset it is or is
/// an instance of (`claude` for a second Claude Code config directory);
/// `None` for a custom harness.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReportedHarness {
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
}

/// A collection of the working tree: what it is called and holds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReportedCollection {
    pub id: ItemId,
    pub name: String,
    pub items: Vec<ItemId>,
}

/// One skill or rule in the working tree.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReportedItem {
    /// Harnesses where the last successful sync matched or placed this item.
    /// Missing when sync could not establish the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed_in: Option<Vec<String>>,
    pub item: ItemRef,
    pub id: ItemId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictRef {
    pub item: ItemRef,
    pub harness: String,
}

// ---------------------------------------------------------------------------
// Status

/// A machine's headline status, ordered from most to least severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineStatus {
    Blocked,
    Diverged,
    Conflict,
    Behind,
    Drafting,
    InSync,
}

/// The most severe status that applies.
pub fn headline(r: &MachineReport) -> MachineStatus {
    if r.blocked || r.pull_pending.is_some() {
        MachineStatus::Blocked
    } else if r.diverged {
        MachineStatus::Diverged
    } else if !r.conflicts.is_empty() {
        MachineStatus::Conflict
    } else if r.behind {
        MachineStatus::Behind
    } else if !r.drafts.is_empty() {
        MachineStatus::Drafting
    } else {
        MachineStatus::InSync
    }
}

// ---------------------------------------------------------------------------
// Assignment changes

/// One change in `PUT /assignment`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToggleChange {
    pub harness: String,
    pub kind: ToggleKind,
    /// The item an item toggle is for, or the collection. Any id is accepted: one no item has
    /// is inert until such an item appears.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    /// The item's name, for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `null` removes an item's explicit toggle, so it follows its
    /// collections or the default again, or a collection's setting; defaults always need a value.
    pub enabled: Option<bool>,
}

/// `PUT /assignment` body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentChanges {
    pub changes: Vec<ToggleChange>,
    /// Harnesses whose whole Assignment, defaults and toggles, is replaced
    /// before `changes`: a copy, or its undo. No existing item keeps an
    /// earlier default, as it does when `changes` sets one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replace: BTreeMap<String, HarnessAssignment>,
    /// Apply only to this state of the assignment, checked in the same
    /// step; otherwise the write fails with HTTP 409 and changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<Expected>,
}

/// `POST /assignment/harness/{harness}` body: set both
/// defaults and every explicit toggle of the harness, so that every item,
/// pulled or not, has that value there.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SetHarnessAssignment {
    pub enabled: bool,
}

/// A precondition of [`AssignmentChanges`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    /// The assignment's current revision.
    pub revision: u64,
}

/// What an Assignment write made of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentUpdate {
    pub assignment: Assignment,
    /// The assignment's revision after the change (see [`AssignmentSnapshot`]).
    pub revision: u64,
    /// Errors applying this update to local placements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

// ---------------------------------------------------------------------------
// Imports

/// An import whose upstream ref now points at a different commit than locked.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ImportUpdate {
    pub name: String,
    pub source: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    pub locked: String,
    pub upstream: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportError {
    pub name: String,
    pub message: String,
}

/// Body of every non-2xx API response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
}
