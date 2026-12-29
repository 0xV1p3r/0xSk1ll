//! Recovered content, by the operation that set it aside (`/recovery`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sk1ll_core::recovery::{ExportedEntry, Filter, Listed, Reason, Usage};
use sk1ll_core::{ItemId, ItemRef};

use super::{ConflictView, Url, query};

/// `GET /recovery`: the entries every given condition holds for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryQuery {
    /// Groups set aside at this time (Unix seconds) or later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// Groups set aside at this time or earlier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// An Item ID, `kind:name` or a bare name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// Only what needs the user's decision.
    #[serde(default)]
    pub needs_user: bool,
    /// Also what each entry takes on disk.
    #[serde(default)]
    pub sizes: bool,
    /// See [`super::Fresh`].
    #[serde(default)]
    pub fresh: bool,
}

impl RecoveryQuery {
    pub fn filter(&self) -> Filter {
        Filter {
            since: self.since,
            until: self.until,
            item: self.item.clone(),
            reason: self.reason,
            needs_user: self.needs_user,
        }
    }
}

impl Url for &RecoveryQuery {
    fn url(&self, route: &str) -> String {
        let number = |n: Option<u64>| n.map(|n| n.to_string());
        let (since, until) = (number(self.since), number(self.until));
        let reason = self.reason.and_then(|reason| serde_json::to_value(reason).ok());
        let on = |flag: bool| flag.then_some("true");
        query(
            route,
            &[
                ("since", since.as_deref()),
                ("until", until.as_deref()),
                ("item", self.item.as_deref()),
                ("reason", reason.as_ref().and_then(|reason| reason.as_str())),
                ("needs_user", on(self.needs_user)),
                ("sizes", on(self.sizes)),
                ("fresh", on(self.fresh)),
            ],
        )
    }
}

/// One recovered entry of a [`RecoveryGroup`]: as `GET /conflicts/displaced`
/// lists it, and more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveredEntry {
    #[serde(flatten)]
    pub view: ConflictView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// What one operation set aside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryGroup {
    /// The operation's id; the entry's own where none was recorded.
    pub id: String,
    pub reason: Reason,
    /// When its first entry was set aside, Unix seconds.
    pub at: u64,
    pub harnesses: Vec<String>,
    pub items: Vec<ItemRef>,
    /// Its entries the query lets through, oldest first.
    pub entries: Vec<RecoveredEntry>,
    /// How many more entries it has.
    #[serde(default)]
    pub hidden: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// `GET /recovery`, newest group first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryGroups {
    pub groups: Vec<RecoveryGroup>,
    /// Entries in all of Recovery, whatever the query.
    pub total: usize,
    /// Entries that are kept but can't be read (another version's, say).
    #[serde(default)]
    pub unreadable: usize,
    /// What the listed entries take; with `sizes` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// What all of Recovery takes; with `sizes` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_usage: Option<Usage>,
}

/// Which entries: those named, all of the groups named, or every one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySelection {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(default)]
    pub all: bool,
}

/// `POST /recovery/restore`: the entries as previewed. 409 if anything the
/// preview was made from changed since.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreRecovered {
    pub ids: Vec<String>,
    /// The preview's.
    pub fingerprint: String,
}

/// `POST /recovery/discard`: exactly these, each only while it holds what
/// it did in the preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardReviewed {
    pub entries: Vec<Listed>,
    /// Also those that may hold a change that exists nowhere else.
    #[serde(default)]
    pub only_copies: bool,
}

/// `POST /recovery/export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRecovered {
    #[serde(default)]
    pub select: RecoverySelection,
    /// The directory to create, absolute.
    pub dest: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryExport {
    pub dest: PathBuf,
    pub entries: Vec<ExportedEntry>,
}
