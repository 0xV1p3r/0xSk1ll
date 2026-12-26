//! Full-text search of the Library: the text files of every Skill, Import,
//! Rule and Unmanaged skill.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Harness, Repo, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub q: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    /// The items whose files match, one entry each.
    pub items: Vec<ItemMatches>,
    /// The search stopped at its limit before it read everything.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMatches {
    /// What [`crate::content::ContentQuery::item`] takes: `skill:<name>`,
    /// `rule:<name>` or `unmanaged:<name>`.
    pub item: String,
    /// The first matches, in file order, `SKILL.md` first.
    pub matches: Vec<FileMatch>,
    /// How many further lines match.
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMatch {
    /// Relative to the item, as [`crate::content::FileQuery::path`] takes it.
    pub path: String,
    /// 1-based; `None` where the path itself matches.
    pub line: Option<usize>,
    /// The line, shortened around the match.
    pub text: String,
    /// Unmanaged skills: a Harness that has the variant the file is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
}

pub fn search(_repo: &Repo, _harnesses: &BTreeMap<String, Harness>, _query: &SearchQuery) -> Result<SearchResults> {
    Err(crate::Error::Invalid("not implemented".into()))
}
