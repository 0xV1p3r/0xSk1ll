//! Copies of recovery entries in a directory the user chose, to look
//! through, pass on or keep: complete, or not there at all.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::{Kind, Reason, State, item_of, store};
use crate::config_file::{self, Entry as Opened};
use crate::hash::Stamp;
use crate::{Error, IoExt, ItemId, ItemRef, Result};

/// The file in an export that says what is in it.
pub const MANIFEST: &str = "manifest.json";

/// The version of [`MANIFEST`]'s format.
const VERSION: u32 = 1;

/// One exported entry, as [`MANIFEST`] describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedEntry {
    pub id: String,
    pub item: ItemRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    pub kind: Kind,
    pub harness: String,
    pub reason: Reason,
    /// The operation that set it aside, where that was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    /// When it was set aside, Unix seconds.
    pub displaced_at: u64,
    pub state: State,
    /// Where it was, from the home directory (`~/…`) where it is in there.
    pub original_path: String,
    /// Its copy, from the export's directory.
    pub path: String,
    /// What isn't in the copy, from the export's directory: sockets, pipes
    /// and devices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
}

/// An export's [`MANIFEST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exported {
    pub version: u32,
    /// Unix seconds.
    pub exported_at: u64,
    pub entries: Vec<ExportedEntry>,
}

/// Copies the entries `ids` and a [`MANIFEST`] into `dest`: a new directory
/// (or an empty one), private to the user, at an absolute path outside the
/// skills repo at `repo_root`, sk1ll's own directories and those in
/// `outside` (the Harnesses'). It is written beside `dest` and renamed into
/// place, so a failure leaves nothing. Symlinks are copied as links, never
/// followed. The entries stay as they are.
pub fn export(repo_root: &Path, outside: &[PathBuf], ids: &[String], dest: &Path) -> Result<Exported> {
    let mut seen = std::collections::BTreeSet::new();
    let ids: Vec<&String> = ids.iter().filter(|id| seen.insert(*id)).collect();
    if ids.is_empty() {
        return Err(Error::Invalid("choose at least one recovered copy to export".into()));
    }
    let (parent, name) = destination(repo_root, outside, dest)?;
    let dest = parent.join(&name);
    let staged = tempfile::Builder::new().prefix(".sk1ll-export-").tempdir_in(&parent).at(&parent)?;
    let stage = staged.path();
    set_dir_mode(stage, 0o700)?;
    let mut entries = Vec::new();
    for id in ids {
        entries.push(export_entry(repo_root, stage, id)?);
    }
    let exported = Exported { version: VERSION, exported_at: store::secs(SystemTime::now()), entries };
    let mut manifest = serde_json::to_vec_pretty(&exported).map_err(|e| Error::Invalid(e.to_string()))?;
    manifest.push(b'\n');
    config_file::write_new(&stage.join(MANIFEST), &manifest, Some(0o600))?;
    if let Some(e) = crate::failpoint_error!(ExportPublish, &dest) {
        return Err(e).at(&dest);
    }
    // Renaming a directory onto one replaces it only while that is empty.
    // Windows replaces none.
    #[cfg(not(unix))]
    if dest.exists() {
        fs::remove_dir(&dest).at(&dest)?;
    }
    fs::rename(stage, &dest).at(&dest)?;
    // It is at `dest` now: nothing is left to clean up.
    let _ = staged.keep();
    config_file::sync_dir(&dest)?;
    Ok(exported)
}

/// The directories of a Harness that nothing but its content belongs in:
/// its config directory, skills directory and rules directory (or
/// instructions file).
pub fn harness_dirs(harness: &crate::Harness) -> Vec<PathBuf> {
    let home = harness.home.as_deref().map(crate::expand_tilde);
    let dirs = [home, harness.skills_dir(), harness.instructions_file()];
    dirs.into_iter().flatten().filter(|dir| dir.is_absolute()).collect()
}

/// The canonical directory `dest` is in, and its name there, if an export
/// may go there.
fn destination(repo_root: &Path, outside: &[PathBuf], dest: &Path) -> Result<(PathBuf, std::ffi::OsString)> {
    let refuse = |why: &str| Err(Error::Invalid(format!("can't export to {}: {why}", dest.display())));
    if !dest.is_absolute() {
        return refuse("give an absolute path");
    }
    if dest.components().any(|part| part == Component::ParentDir) {
        return refuse("give a path without `..`");
    }
    let (Some(parent), Some(name)) = (dest.parent(), dest.file_name()) else {
        return refuse("give a new directory");
    };
    match fs::symlink_metadata(dest) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).at(dest),
        Ok(meta) if !meta.is_dir() => return refuse("something that isn't a directory is there"),
        Ok(_) if fs::read_dir(dest).at(dest)?.next().is_some() => return refuse("that directory isn't empty"),
        Ok(_) => {}
    }
    let parent = match parent.canonicalize() {
        Ok(parent) => parent,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return refuse("the directory to create it in doesn't exist");
        }
        Err(e) => return Err(e).at(parent),
    };
    let at = parent.join(name);
    let scratch = [".git", crate::sync::TMP_DIR];
    if at.components().any(|part| scratch.iter().any(|name| part.as_os_str() == *name)) {
        return refuse("that is inside a directory Git or sk1ll keeps its own files in");
    }
    // A directory whose path can't be resolved counts as given.
    let inside = |dir: &Path| {
        let dir = crate::real_path::real_path(dir).unwrap_or_else(|_| dir.to_path_buf());
        at.starts_with(&dir) || dir.starts_with(&at)
    };
    if inside(repo_root) || git_dirs(repo_root).iter().any(|dir| inside(dir)) {
        return refuse("that is the skills repo");
    }
    if inside(&crate::paths::state_dir()?) || inside(&crate::paths::cache_dir()?) {
        return refuse("that is sk1ll's own directory");
    }
    if outside.iter().any(|dir| inside(dir)) {
        return refuse("that is the directory of a Harness, or sk1ll's own");
    }
    Ok((parent, name.to_owned()))
}

/// The repo's git directories, which may be outside its working tree.
fn git_dirs(repo_root: &Path) -> Vec<PathBuf> {
    let dir = |flag: &str| {
        let out =
            crate::git::Git::repo(repo_root).ok()?.args(["rev-parse", "--path-format=absolute", flag]).run().ok()?;
        Some(crate::git::path_from_bytes(out.strip_suffix(b"\n").unwrap_or(&out)))
    };
    ["--absolute-git-dir", "--git-common-dir"].into_iter().filter_map(dir).collect()
}

fn export_entry(repo_root: &Path, stage: &Path, id: &str) -> Result<ExportedEntry> {
    let record = store::get(id)?;
    let before = Stamp::of(&record.path, None, false)?;
    let dir = stage.join(id);
    make_dir(&dir, 0o700)?;
    let copy = dir.join(record.dest.file_name().unwrap_or("content".as_ref()));
    let mut left_out = Vec::new();
    copy_node(&record.path, &copy, &mut left_out)?;
    config_file::sync_dir(&copy)?;
    if Stamp::of(&record.path, None, false)?.digest() != before.digest() {
        return Err(Error::Changed(format!(
            "the recovered copy `{id}` was written to while it was exported; try again"
        )));
    }
    let from_stage = |path: &Path| path.strip_prefix(stage).unwrap_or(path).display().to_string();
    Ok(ExportedEntry {
        item: item_of(&record, repo_root),
        state: record.state(),
        original_path: from_home(&record.dest),
        path: from_stage(&copy),
        left_out: left_out.iter().map(|path| from_stage(path)).collect(),
        id: record.id,
        item_id: record.item_id,
        kind: record.kind,
        harness: record.harness,
        reason: record.reason,
        operation: record.operation,
        displaced_at: record.displaced_at,
    })
}

fn from_home(path: &Path) -> String {
    let home = dirs::home_dir();
    let below = home.as_deref().and_then(|home| {
        path.strip_prefix(home)
            .ok()
            .or_else(|| path.strip_prefix(home.canonicalize().ok()?).ok())
            .map(Path::to_path_buf)
    });
    match below {
        Some(below) => format!("~/{}", below.display()),
        None => path.display().to_string(),
    }
}

/// Copies what is at `from`, following no symlink. What isn't a file, a
/// directory or a symlink goes into `left_out`.
fn copy_node(from: &Path, to: &Path, left_out: &mut Vec<PathBuf>) -> Result<()> {
    if let Some(e) = crate::failpoint_error!(ExportCopy, from) {
        return Err(e).at(from);
    }
    let meta = fs::symlink_metadata(from).at(from)?;
    if meta.is_dir() {
        make_dir(to, 0o700)?;
        for entry in fs::read_dir(from).at(from)? {
            let name = entry.at(from)?.file_name();
            copy_node(&from.join(&name), &to.join(&name), left_out)?;
        }
        return set_dir_mode(to, mode(&meta) | 0o700);
    }
    if meta.file_type().is_symlink() {
        return copy_link(&fs::read_link(from).at(from)?, to);
    }
    if !meta.is_file() {
        left_out.push(to.to_path_buf());
        return Ok(());
    }
    match config_file::open_entry(from)? {
        Opened::File(mut file, _) => {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut out = options.open(to).at(to)?;
            std::io::copy(&mut file, &mut out).at(from)?;
            #[cfg(unix)]
            out.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode(&meta) | 0o600)).at(to)?;
            out.sync_all().at(to)
        }
        _ => Err(Error::Changed(format!("{} changed while it was exported; try again", from.display()))),
    }
}

/// The permission bits a copy keeps: none that run it as another user.
#[cfg(unix)]
fn mode(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode(_: &fs::Metadata) -> u32 {
    0
}

fn make_dir(dir: &Path, mode: u32) -> Result<()> {
    fs::create_dir(dir).at(dir)?;
    set_dir_mode(dir, mode)
}

fn set_dir_mode(dir: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(mode)).at(dir)?;
    let _ = (dir, mode);
    Ok(())
}

fn copy_link(target: &Path, to: &Path) -> Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, to).at(to);
    #[cfg(not(unix))]
    return Err(Error::Invalid(format!("can't copy the symlink to {} as {}", target.display(), to.display())));
}
