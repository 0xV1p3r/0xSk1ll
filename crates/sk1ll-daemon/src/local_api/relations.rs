//! What items need of each other, and what a change would do to that
//! (`/relations`, `/impact`, `/imports/related`).

use serde::{Deserialize, Serialize};

pub use sk1ll_core::relations::{
    CollectionName, DeletionImpact, EditRelations, Evidence, HarnessRequirements, Incoming, ItemRelations, LinkKind,
    Outgoing, RelationKind, RelationSummary, RelationsView, SetRelation, Unmet, UnmetWhy,
};

use super::{AssignmentChanges, ItemRef};
use sk1ll_core::ItemId;
use sk1ll_core::collections::EditCollection;

/// A change to look at before it is made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum PlannedChange {
    /// `PUT /assignment`, or, with `machine`, a linked Machine's, as last
    /// heard of.
    Assignment {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        machine: Option<String>,
        changes: AssignmentChanges,
    },
    /// One Harness all on or all off.
    Harness {
        harness: String,
        enabled: bool,
    },
    /// Deletes an item, or removes an Import.
    DeleteItem {
        item: ItemRef,
    },
    EditCollection {
        edit: EditCollection,
    },
    DeleteCollection {
        id: ItemId,
    },
}

/// A requirement that is met now and wouldn't be.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NewlyUnmet {
    /// On in the Harness after the change.
    pub item: ItemRef,
    #[serde(flatten)]
    pub unmet: Unmet,
}

/// What a change would do in one Harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessImpact {
    pub harness: String,
    /// Items it turns on and off, whatever decides that now.
    pub on: Vec<ItemRef>,
    pub off: Vec<ItemRef>,
    pub unmet: Vec<NewlyUnmet>,
}

/// `POST /impact`; changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Impact {
    /// Only those it changes something in.
    pub harnesses: Vec<HarnessImpact>,
    /// For a deletion: the items that require it, on or not.
    pub required_by: Vec<ItemRef>,
    /// Why it isn't known in full.
    pub problem: Option<String>,
}

/// `POST /imports/related`: what skills about to be imported need or
/// mention. Reads the fetched source; adds nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedImportsRequest {
    /// As a resolve answered: [`ResolvedSource::source`](super::ResolvedSource::source),
    /// `git_ref` and `commit`.
    pub source: String,
    pub git_ref: String,
    pub commit: String,
    /// The [`SkillCandidate::path`](super::SkillCandidate::path)s to import.
    pub paths: Vec<String>,
}

/// A skill that the ones to import mention, themselves or through another.
/// Only a suggestion: nothing is imported that the user didn't choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedImport {
    pub name: String,
    /// Where the same source has it; `None`: it doesn't.
    pub path: Option<String>,
    pub description: Option<String>,
    /// The repo has an item of this name already.
    pub installed: Option<ItemRef>,
    /// The names of the skills that mention it.
    pub mentioned_by: Vec<String>,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedImports {
    /// Those the source has come first.
    pub related: Vec<RelatedImport>,
}

/// `GET /relations/item`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationsQuery {
    /// A name, `skill:<name>` or `rule:<name>`.
    pub item: String,
}
