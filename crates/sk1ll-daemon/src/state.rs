//! The daemon's persisted state besides the Assignment file: what a restart
//! must not forget about the Baseline ([`PullRecord`]), and the Assignment's
//! revision. Every file is private (mode 0600, in a 0700 directory).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use sk1ll_proto::{AssignmentSnapshot, ItemRef};

use crate::local_api::{Confirmed, Source};

/// Where the Machine stands against the incoming tip: what the last pull
/// (or reconcile) found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PullState {
    /// On the Baseline, or not knowingly behind it.
    #[default]
    Clear,
    /// `baseline` clashes with these Draft items, so the Machine stays on its
    /// old Baseline (Blocked). Pinned to where it came from: a restart
    /// tries this very commit again.
    Blocked {
        #[serde(default)]
        source: Option<Source>,
        baseline: String,
        items: Vec<ItemRef>,
    },
    /// A pull stopped half-way and has yet to finish, so the working tree is
    /// partial. `source`: `None` for a merge made here. `baseline`: the commit its journal moves onto (empty
    /// if the journal could not be read); a restart decides from it, not
    /// from whatever was fetched since, whether the pull finished. `items`:
    /// the Draft items in its way, if that is what stopped it.
    Pending {
        #[serde(default)]
        source: Option<Source>,
        baseline: String,
        items: Vec<ItemRef>,
    },
}

/// What the daemon remembers about the Baseline and first Draft commit across restarts.
///
/// Only a hint: a field that can't be read (written by another version, say)
/// is dropped with a warning rather than keep the daemon from starting. The
/// reconcile at startup derives where the Machine stands from the pull's
/// journal and `HEAD` (see `Daemon::pull_after_reconcile`), and the next
/// pull finds a block again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRecord {
    #[serde(default, deserialize_with = "or_default")]
    pub pull: PullState,
    /// What the Git backup had when it was last reached.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<Confirmed>,
    /// The backup refused to take `commit` for good, until `HEAD` moves on.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Option::is_none")]
    pub push_refused: Option<PushRefusal>,
    /// Stop unattended attempts even across restarts and new commits.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "std::ops::Not::not")]
    pub backup_authorization_required: bool,
    /// This Machine has committed a Draft.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "std::ops::Not::not")]
    pub draft_commit_complete: bool,
}

/// A push the remote refused for good (see [`PullRecord::push_refused`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRefusal {
    /// The commit it refused.
    pub commit: String,
    /// What it said.
    pub reason: String,
}

/// `T`, or its default (with a warning) for a value that isn't one.
fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_else(|e| {
        tracing::warn!(
            "dropping an unreadable part of the remembered pull state ({e}); the journal and HEAD decide it instead"
        );
        T::default()
    }))
}

/// Which repo a [`PullRecord`] is about: its canonical path and
/// git directory, and the git directory's inode, so a record never follows
/// another repo to the same path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoIdentity {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub dev: u64,
    pub ino: u64,
}

impl RepoIdentity {
    /// `None` while `root` is no git repo (yet).
    pub fn of(root: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        let root = root.canonicalize().ok()?;
        let git_dir = sk1ll_core::git::plumbing::absolute_git_dir(&root)?;
        let meta = fs::metadata(&git_dir).ok()?;
        Some(Self { root, git_dir, dev: meta.dev(), ino: meta.ino() })
    }
}

#[derive(Serialize, Deserialize)]
struct StoredRecord {
    #[serde(default)]
    repo: Option<RepoIdentity>,
    #[serde(flatten)]
    record: PullRecord,
}

/// The [`PullRecord`] for the repo at `root`; the default
/// if there is none, or if it is about another repo (or none).
pub fn load_record(path: &Path, root: &Path) -> anyhow::Result<PullRecord> {
    let stored: StoredRecord = match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(PullRecord::default()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let here = RepoIdentity::of(root);
    if stored.repo.is_none() || stored.repo != here {
        if stored.record != PullRecord::default() {
            tracing::info!("{} is about another repo; starting without a remembered Baseline", path.display());
        }
        return Ok(PullRecord::default());
    }
    Ok(stored.record)
}

pub fn save_record(path: &Path, root: &Path, record: &PullRecord) -> anyhow::Result<()> {
    let stored = StoredRecord { repo: RepoIdentity::of(root), record: record.clone() };
    let body = serde_json::to_string_pretty(&stored)?;
    write_private(path, format!("{body}\n").as_bytes())
}

/// The Assignment and its revision as last recorded. `Ok(None)` if there is
/// no record yet; an unreadable one is an error.
pub fn load_snapshot(path: &Path) -> anyhow::Result<Option<AssignmentSnapshot>> {
    parse_snapshot(path, read_snapshot(path)?.as_deref())
}

/// The stored snapshot's exact bytes, `None` if there is none: what a
/// compare-and-swap of it compares against.
pub(crate) fn read_snapshot(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        // A symlink to nowhere is a broken snapshot, not a missing one.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && fs::symlink_metadata(path).is_ok() => {
            Err(e).with_context(|| format!("reading {}: a symlink to a missing file", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// [`load_snapshot`] of `bytes` read from `path`.
pub(crate) fn parse_snapshot(path: &Path, bytes: Option<&[u8]>) -> anyhow::Result<Option<AssignmentSnapshot>> {
    let Some(bytes) = bytes else { return Ok(None) };
    Ok(Some(serde_json::from_slice(bytes).with_context(|| format!("parsing {}", path.display()))?))
}

/// Writes the snapshot (revision and assignment in one file) atomically.
pub fn save_snapshot(path: &Path, snap: &AssignmentSnapshot) -> anyhow::Result<()> {
    let body = serde_json::to_string_pretty(snap)?;
    write_private(path, format!("{body}\n").as_bytes())
}

/// Writes `path` atomically with mode 0600, creating its directory (0700).
pub(crate) fn write_private(path: &Path, body: &[u8]) -> anyhow::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = path.parent().context("state path has no parent")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("creating {}", dir.display()))?;
    sk1ll_core::config_file::replace_private(path, body)?;
    Ok(())
}
