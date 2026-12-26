//! Why an item is, or isn't, in a Harness of this Machine: its Assignment,
//! whether it applies there, where it is placed and what is in the way.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{ItemId, ItemRef, LinkMode};

/// Which Assignment the explanation goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentState {
    /// This Machine's own, or the Server's with the connection up.
    Current,
    /// The last one the Server sent; it may have changed since.
    Stale,
    /// None yet: the Harnesses are left alone until the Server sends one.
    Awaiting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Explanation {
    pub item: ItemRef,
    /// `None`: it has none yet and follows the defaults.
    pub id: Option<ItemId>,
    pub assignment: AssignmentState,
    pub harnesses: Vec<HarnessExplanation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessExplanation {
    pub harness: String,
    pub setting: Setting,
    /// Why the item can't go to this Harness whatever its Assignment says (a
    /// Rule's `harnesses:`, no skills directory, a disabled Harness).
    /// `None`: it applies.
    pub not_applicable: Option<String>,
    pub placement: Placement,
    /// What is wrong or still to happen, most important first.
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub source: SettingSource,
    /// `None` with [`SettingSource::Unknown`].
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    /// A toggle set for this item in this Harness.
    Explicit,
    /// The Harness's default for new Skills or Rules.
    HarnessDefault,
    /// The Harness has no Assignment of its own: what a new Harness gets.
    NewHarnessDefault,
    /// No Assignment to read.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub state: PlacementState,
    /// Where it is, or would go.
    pub dest: Option<PathBuf>,
    /// Skills only: how it is placed.
    pub mode: Option<LinkMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementState {
    /// In place and up to date, checked now.
    Placed,
    /// The next sync creates or updates it.
    Pending,
    /// The next sync takes it out.
    PendingRemoval,
    /// Something sk1ll won't overwrite is in the way.
    Conflict,
    /// Not there, as it should be.
    NotPlaced,
    /// It could not be checked.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub message: String,
    /// What to do about it, in words any client can show.
    pub action: Option<String>,
    /// The CLI command that does it.
    pub command: Option<String>,
}
