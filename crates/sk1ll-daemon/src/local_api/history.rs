//! An item's history, deleted items, and restoring a revision (ADR 0017).

use serde::{Deserialize, Serialize};

use super::{Url, query};
pub use sk1ll_core::history::{
    Blocker, BlockerKind, CommitMachine, Comparison, DeletedItem, ItemHistory, MachineSource, MatchedBy,
    RestorePreview, RestoreRevision, RestoredRevision, Revision, RevisionChange,
};

/// `GET /history`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryQuery {
    /// An Item ID, `skill:<name>`, `rule:<name>`, a bare name, or the `key`
    /// of an [`ItemHistory`] or [`DeletedItem`].
    pub item: String,
    /// The page that follows this commit (the last page's `next`).
    #[serde(default)]
    pub after: Option<String>,
    /// How many revisions (default 50, at most 200).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `GET /history/compare`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompareQuery {
    /// As [`HistoryQuery::item`].
    pub item: String,
    pub from: String,
    /// `None`: the Draft.
    #[serde(default)]
    pub to: Option<String>,
}

/// `POST /history/restore`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreRevisionRequest {
    #[serde(flatten)]
    pub revision: RestoreRevision,
    /// The [`RestorePreview`]'s: 409 if anything it was made from changed.
    pub fingerprint: String,
    /// The item's Draft changes may be replaced. What no commit has goes to
    /// Recovery. 409 if it has any and this is `false`.
    #[serde(default)]
    pub replace_draft: bool,
}

impl Url for &HistoryQuery {
    fn url(&self, route: &str) -> String {
        let limit = self.limit.map(|limit| limit.to_string());
        query(route, &[("item", Some(&self.item)), ("after", self.after.as_deref()), ("limit", limit.as_deref())])
    }
}

impl Url for &CompareQuery {
    fn url(&self, route: &str) -> String {
        query(route, &[("item", Some(&self.item)), ("from", Some(&self.from)), ("to", self.to.as_deref())])
    }
}

impl Url for &RestoreRevision {
    fn url(&self, route: &str) -> String {
        query(route, &[("item", Some(&self.item)), ("commit", Some(&self.commit)), ("as", self.name.as_deref())])
    }
}
