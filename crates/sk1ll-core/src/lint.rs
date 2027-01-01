//! Checks the skills repo's Skills, Imports and Rules for problems a
//! Harness, or sk1ll itself, would trip over. Only reads.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{ItemRef, Result};

#[cfg(unix)]
mod check;
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) mod markdown;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// A stable kebab-case name of the check, such as `broken-link`.
    pub code: String,
    pub severity: Severity,
    /// The check guesses (a path mentioned in prose may not be one), so the
    /// finding may be no problem at all.
    pub uncertain: bool,
    /// `None`: it is about the repo (`sk1ll.toml`), not one item.
    pub item: Option<ItemRef>,
    /// Repo-relative.
    pub path: String,
    /// 1-based.
    pub line: Option<usize>,
    pub message: String,
    /// What to do about it.
    pub action: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintReport {
    /// Errors first, then by item, path and line.
    pub findings: Vec<Finding>,
    /// How many items were checked.
    pub checked: usize,
}

/// Lints the repo at `root`, which may be too damaged for [`crate::Repo::open`].
/// A problem with one item is a finding, never an error, so it doesn't hide
/// what is wrong with the others.
pub fn lint(root: &Path) -> Result<LintReport> {
    #[cfg(unix)]
    return check::lint(root);
    #[cfg(not(unix))]
    {
        let _ = root;
        Err(crate::Error::Invalid("linting is unavailable on this platform".into()))
    }
}
