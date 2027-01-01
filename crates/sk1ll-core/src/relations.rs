//! What the repo's Skills, Imports and Rules need of each other
//! ([ADR 0019]).
//!
//! A **requirement** and a **recommendation** are what the user declared, by
//! Item ID, in `relations.toml` at the root of the skills repo. A
//! **reference** is only what an item's text seems to say: it is a
//! suggestion, and never counts as a requirement until the user makes it one.
//! Nothing is written into an item, as an Import's files stay as vendored.
//!
//! [ADR 0019]: ../../../docs/adr/0019-requirements-are-declared-references-are-suggested.md
mod file;
mod graph;
mod infer;
mod related;

#[cfg(unix)]
pub(crate) use file::missing;
pub use file::{Relations, Target, edit, keep_for_rename};
pub use graph::{Graph, Place, Scene};
pub use infer::{References, references};
pub use related::{Related, related};

use serde::{Deserialize, Serialize};

use crate::{ItemId, ItemRef};

pub const RELATIONS_FILE: &str = "relations.toml";

/// What a user can declare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    /// It doesn't work without the other.
    Requires,
    /// It works better with the other. Never a problem if that is missing.
    Recommends,
}

/// How one item points at another, the strongest first. A target has one
/// link only: a reference to a required item is that requirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Requires,
    Recommends,
    /// Found in its text, and not confirmed by anyone.
    Refers,
}

/// Where an item's text names another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    /// Relative to the Skill's folder; a Rule's file name.
    pub path: String,
    /// 1-based.
    pub line: usize,
    /// The line, shortened.
    pub text: String,
}

/// What an item needs or mentions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outgoing {
    pub kind: LinkKind,
    /// As it is called now, or as it was when declared if it is gone.
    pub target: ItemRef,
    pub id: Option<ItemId>,
    /// The repo has it.
    pub present: bool,
    /// Where the user said it can be had from, for one the repo lacks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Also of a declared one, if the text names it.
    pub evidence: Vec<Evidence>,
}

/// An item that needs or mentions this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incoming {
    pub kind: LinkKind,
    pub item: ItemRef,
    pub id: Option<ItemId>,
    pub evidence: Vec<Evidence>,
}

/// Why a requirement isn't met in a Harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmetWhy {
    /// The repo doesn't have it.
    Missing,
    /// It is off there.
    Off,
    /// It can't go there: a Rule's `harnesses:`, or no place for its kind.
    NotApplicable,
}

/// Something an item needs, itself or through what it requires, that a
/// Harness doesn't get.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Unmet {
    pub needs: ItemRef,
    pub why: UnmetWhy,
    /// The items between the two, in order; empty if it is required directly.
    pub via: Vec<ItemRef>,
}

/// An item's requirements in one Harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessRequirements {
    pub harness: String,
    /// The item itself is on there. If not, `unmet` is what turning it on
    /// would lack.
    pub enabled: bool,
    pub unmet: Vec<Unmet>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CollectionName {
    pub id: ItemId,
    pub name: String,
}

/// What deleting an item would do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletionImpact {
    /// Items that require it, itself or through others.
    pub required_by: Vec<ItemRef>,
    pub recommended_by: Vec<ItemRef>,
    pub referred_by: Vec<ItemRef>,
    /// Harnesses of this Machine it is on in.
    pub harnesses: Vec<String>,
    /// Collections it would be an absent member of.
    pub collections: Vec<CollectionName>,
}

/// Everything about one item's relations, on this Machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRelations {
    pub item: ItemRef,
    pub id: Option<ItemId>,
    /// Requirements, recommendations, then references.
    pub outgoing: Vec<Outgoing>,
    pub incoming: Vec<Incoming>,
    pub collections: Vec<CollectionName>,
    /// Requirements that lead back to it, each as the items in order,
    /// starting with this one.
    pub cycles: Vec<Vec<ItemRef>>,
    pub harnesses: Vec<HarnessRequirements>,
    pub deletion: DeletionImpact,
    /// Why what was declared, or the collections, can't be read.
    pub problem: Option<String>,
}

/// One item of [`RelationsView`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationSummary {
    pub item: ItemRef,
    pub id: Option<ItemId>,
    pub requires: Vec<ItemRef>,
    /// Those of them the repo lacks.
    pub missing: Vec<ItemRef>,
    /// Harnesses it is on in where something it needs isn't.
    pub unmet_in: Vec<String>,
    /// References nobody has confirmed.
    pub suggestions: usize,
}

/// The relations of the whole repo, in brief.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationsView {
    pub items: Vec<RelationSummary>,
    /// Requirements that go in a circle, each as its items in order.
    pub cycles: Vec<Vec<ItemRef>>,
    pub problem: Option<String>,
}

/// Declares one relation, or changes its kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetRelation {
    /// May name an item the repo doesn't have yet.
    pub target: ItemRef,
    pub kind: RelationKind,
    /// For one the repo lacks: a link to import it from. Shown, never fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Changes what an item declares; a Draft change of `relations.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditRelations {
    pub item: ItemRef,
    #[serde(default)]
    pub set: Vec<SetRelation>,
    #[serde(default)]
    pub remove: Vec<ItemRef>,
}
