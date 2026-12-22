//! Primitives every kind of placement shares: swapping a replacement in
//! while the old content goes into recovery, replacing a file, putting
//! content where nothing is, and the placement records a change leaves.

use super::*;
use skill::{link_target, placement_token};

/// `result` of a change to the placement at `dest`, with the Item ID it now
/// has recorded once the change stood (a displaced edit is still reported).
pub(super) fn record_placed(result: Result<()>, record: impl FnOnce() -> Result<()>) -> Result<()> {
    match result {
        Ok(()) => record(),
        Err(e @ Error::Displaced { .. }) => {
            record()?;
            Err(e)
        }
        Err(e) => Err(e),
    }
}

/// `result` of a change through [`swap_in`] to the placement `name` at
/// `dest`, with the record [`placed::prepare_placement`] prepared for it
/// settled by what the index says now: made if its entry is no longer
/// `before`. While the index still has the change's intent, the recovery
/// that settles the intent settles the record too.
pub(super) fn settle_placed(
    lock: &DirLock,
    kind: Kind,
    name: &str,
    dest: &Path,
    before: Option<&IndexEntry>,
    result: Result<()>,
) -> Result<()> {
    let settled = (|| {
        let index = load_index(lock.dir)?;
        if index.pending.contains_key(name) {
            return Ok(());
        }
        placed::settle_placement(kind, dest, index.entries.get(name) != before)
    })();
    result.and(settled)
}

pub(crate) fn changed_since_plan(dest: &Path) -> Error {
    Error::Invalid(format!("{} changed since the plan was made; re-run sync", dest.display()))
}

/// Swaps the staged `stage` in at `dest`. The destination is checked
/// right before the swap, and again once the old entry has been moved into
/// the recovery area, putting it back if an edit slipped in between.
///
/// The old entry is never deleted: a writer with a file already open can
/// still change it after any check, so it stays in the recovery area (see
/// [`recovery`]), checked once more after the swap. If that last check finds
/// it changed, the swap still stands, and the result is the
/// [`Error::Displaced`] that reports it. The replacement only ever goes in
/// where nothing is (see [`place`]): whatever appears at `dest` meanwhile
/// stays, and the swap is called off. On error, `stage` is left for the
/// caller to remove.
pub(super) fn swap_in(
    stage: Option<&Path>,
    dest: &Path,
    displace: Displace,
    intent: Option<Intent>,
) -> Result<Option<Error>> {
    let holder = dest.parent().unwrap_or(dest);
    let mut held = match displace.expected {
        Some(_) => {
            let placed = displace.ownership.map(Ownership::placed_payload).transpose()?.flatten();
            let mut aside = Aside::new(displace.kind, displace.harness, dest, holder)
                .of_repo(displace.repo)
                .expecting(displace.expected)
                .payload(placed.or(displace.baseline))
                .settled_by_intent(displace.ownership.is_some());
            if let Some((source, id, uncopied)) = displace.adopting {
                aside = aside.item(displace.repo, source, id, uncopied);
            }
            // Only Adopt keeps what it replaces; only a forced sync overwrites.
            debug_assert!(!(displace.overwritten && displace.keep));
            aside = aside.keep(match (displace.overwritten, displace.keep) {
                (true, _) => Keep::Overwritten,
                (false, true) => Keep::Unique,
                (false, false) => Keep::Routine,
            });
            Some(SetAside::begin(aside)?)
        }
        None => None,
    };
    let setup = || -> Result<()> {
        if let (Some(ownership), Some(intent)) = (displace.ownership, intent) {
            ownership.begin(intent.with_recovery(held.as_ref().map(|entry| entry.id().to_owned())))?;
        }
        crate::failpoint!(BeforeSwap, dest);
        if stage.is_some() && recovery::fingerprint(displace.kind, dest)?.as_deref() != displace.expected {
            return Err(changed_since_plan(dest));
        }
        crate::failpoint!(AfterCheck, dest);
        displace.check_ownership()
    };
    if let Err(e) = setup() {
        if let Some(held) = held {
            held.abandon();
        }
        return Err(e);
    }
    let backup = held.as_ref().map(SetAside::content);
    if let Some(error) = backup.as_deref().and_then(|backup| crate::failpoint_error!(RecoveryRename, backup)) {
        if let Some(held) = held {
            held.abandon();
        }
        return Err(error).at(dest);
    }
    let swapped = crate::placement::swap_managed(stage, dest, backup.as_deref(), || {
        if let Some(held) = &mut held {
            crate::failpoint!(AfterRename, dest);
            held.moved(dest)?;
            let intact = held.intact();
            crate::failpoint!(AfterAside, dest);
            if !intact? {
                return Err(changed_since_plan(dest));
            }
        }
        displace.check_ownership()
    });
    let outcome = match swapped {
        Ok(result) => result,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(changed_since_plan(dest)),
        Err(e) => Err(e).at(dest),
    };
    if let Err(e) = outcome {
        // Whatever the swap moved aside goes back where nothing is.
        if let Some(held) = held {
            held.put_back()?;
        }
        return Err(e);
    }
    crate::failpoint!(AfterSwap, dest);
    held.map_or(Ok(None), SetAside::finish)
}

pub(super) fn remove_displacing(dest: &Path, displace: Displace) -> Result<Option<Error>> {
    swap_in(None, dest, displace, None)
}

/// How [`replace_file`] records the content it replaces.
pub(super) struct Displace<'a> {
    /// The repo whose content is placed: recovery entries record where it came from.
    pub(super) repo: &'a Repo,
    pub(super) kind: Kind,
    pub(super) harness: &'a str,
    /// The fingerprint the replaced content should have (`None`: there
    /// should be none, so any content found is someone else's).
    pub(super) expected: Option<&'a str>,
    /// The index entry of a skill or rule file, rechecked right before each
    /// change. For [`replace_file`], also where it records its intent.
    pub(super) ownership: Option<&'a Ownership<'a>>,
    /// Without `ownership`: the payload fingerprint the replaced content
    /// had, so its backup is pruned once it is unchanged and old enough
    /// (`None`: it is kept until discarded).
    pub(super) baseline: Option<&'a str>,
    /// The repo item (its source and Item ID) the replaced content is, or
    /// was copied into, when no placement record says so: an unmanaged
    /// skill Adopt copied into the repo, or the repo's own version Adopt
    /// replaces. The recovery entry records it, so its Adopt goes back
    /// there. `true`: the skill holds what the copy left out (see
    /// [`holds_uncopied`]).
    pub(super) adopting: Option<(&'a Path, Option<&'a ItemId>, bool)>,
    /// The replaced content may be the only copy of what it holds: its
    /// recovery entry is kept, changed, until adopted or discarded.
    pub(super) keep: bool,
    /// The replaced content is a hand edit the user chose to overwrite (a
    /// forced sync): its entry is kept, changed, but needs no one (see
    /// [`recovery::State::Overwritten`]).
    pub(super) overwritten: bool,
}

impl Displace<'_> {
    fn check_ownership(&self) -> Result<()> {
        self.ownership.map_or(Ok(()), Ownership::check)
    }
}

/// `None`: absent. Opened without blocking, so a FIFO there can't stall the engine.
pub(super) fn rule_identity(path: &Path) -> Result<Option<FileId>> {
    use crate::config_file::{Entry, open_entry};
    match open_entry(path)? {
        Entry::File(file, meta) => Ok(Some(FileId::read(&file, &meta, path)?)),
        _ => Ok(None),
    }
}

/// Like [`crate::instructions::write_file`] (atomic, through symlinks), but the new
/// text is staged first and `unchanged()` is checked right before the rename,
/// so an edit made while staging fails the write instead of being lost.
///
/// The rename still can't stop a writer that edits the file after that check
/// (or through a descriptor it already holds), so the old file (the symlink's
/// target, for a linked file) is first hard-linked into the recovery area
/// next to it, checked there against `expected` (calling the write off if it
/// changed), and checked once more after the rename; see [`swap_in`]. With
/// nothing there to replace (a create), the new file only goes in while
/// nothing is there (see [`place`]); a file that appeared meanwhile stays.
pub(super) fn replace_file(
    path: &Path,
    text: &str,
    unchanged: impl FnOnce() -> Result<()>,
    displace: Displace,
    old: Keep,
) -> Result<Option<Error>> {
    replace_file_published(path, text, unchanged, displace, old).map(|(displaced, ..)| displaced)
}

/// The identity and payload fingerprint of a file sync published.
type Published = (FileId, String);

/// [`replace_file`], also returning the identity and payload fingerprint
/// of the file it published, read from the staged file before the rename,
/// and the identity of the file it replaced (`None`: there was none), read
/// from the link to it held in recovery: the very file the swap replaced,
/// whatever was checked before.
pub(super) fn replace_file_published(
    path: &Path,
    text: &str,
    unchanged: impl FnOnce() -> Result<()>,
    displace: Displace,
    old: Keep,
) -> Result<(Option<Error>, Option<Published>, Option<FileId>)> {
    let real = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(path).at(path)?,
        _ => path.to_path_buf(),
    };
    let holder = real.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", real.display())))?;
    fs::create_dir_all(holder).at(holder)?;
    let _lock = DirLock::acquire(holder)?;
    let scratch = Scratch::open(holder)?;
    let leaf = real.file_name().expect("instructions file has a name").to_string_lossy();
    let tmp = scratch.path().join(format!("stage-block-{leaf}"));
    crate::config_file::write_new(&tmp, text.as_bytes(), crate::config_file::existing_mode(&real))?;
    let fail = |e: Error| {
        let _ = fs::remove_file(&tmp);
        Err(e)
    };
    let published = match (rule_identity(&tmp), hash_payload(&tmp)) {
        (Ok(Some(file)), Ok(payload)) => Some((file, payload)),
        (Err(e), _) | (_, Err(e)) => return fail(e),
        _ => None,
    };
    crate::failpoint!(BeforeSwap, path);
    if let Err(e) = unchanged() {
        return fail(e);
    }
    crate::failpoint!(AfterCheck, path);
    let Displace { repo, kind, harness, expected, .. } = displace;
    let aside = Aside::new(kind, harness, path, holder).of_repo(repo).expecting(expected).keep(old);
    let mut held = match SetAside::begin(aside) {
        Ok(held) => held,
        Err(e) => return fail(e),
    };
    let verdict = match held.link(&real) {
        Ok(true) => held.intact().map(Some),
        Ok(false) if kind == Kind::Rule && expected.is_some() => Ok(Some(false)),
        Ok(false) => Ok(None),
        Err(e) => Err(e),
    };
    let (held, replaced) = match verdict {
        Ok(Some(true)) => match rule_identity(&held.content()) {
            Ok(replaced) => (Some(held), replaced),
            Err(e) => {
                held.abandon();
                return fail(e);
            }
        },
        // Nothing there (a create): nothing to displace.
        Ok(None) => {
            held.abandon();
            (None, None)
        }
        // Edited (or, for a create, made) since the check: left as it is.
        verdict => {
            held.abandon();
            return fail(verdict.err().unwrap_or_else(|| changed_since_plan(path)));
        }
    };
    crate::failpoint!(AfterAside, path);
    let swapped = displace.check_ownership().and_then(|()| match held {
        // The old file is held in recovery under a second name: replacing it loses nothing.
        Some(_) => fs::rename(&tmp, &real).at(&real),
        None => place_at(&tmp, &real),
    });
    if let Err(e) = swapped {
        if let Some(held) = held {
            held.abandon();
        }
        return fail(e);
    }
    crate::failpoint!(AfterSwap, path);
    let Some(held) = held else { return Ok((None, published, None)) };
    Ok((held.finish()?, published, replaced))
}

/// [`place`], with something at `to` reported as a change since the plan.
fn place_at(from: &Path, to: &Path) -> Result<()> {
    match place(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(changed_since_plan(to)),
        Err(e) => Err(e).at(to),
    }
}

/// Moves the file, symlink or directory `from` to `to`, atomically, unless
/// something is at `to`: then it fails with `AlreadyExists` and leaves both
/// alone. Sync puts content in place with this wherever nothing should be,
/// so that something that appears there at the last moment is never replaced.
///
/// - A file is hard-linked at `to` (`link(2)` never replaces anything), then
///   its old name is removed: still the same inode, so a writer holding it
///   open loses nothing.
/// - A symlink is made anew at `to` (`symlink(2)` never replaces either).
/// - A directory is renamed with `renameat2(RENAME_NOREPLACE)` on Linux.
///   Elsewhere, or on a filesystem that refuses the flag, it is checked to be
///   free and renamed: a directory can only ever be renamed over an empty
///   directory (rename fails on anything else), so that fallback can't lose
///   content either.
pub(crate) fn place(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(from)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, to)?;
        #[cfg(windows)]
        if fs::metadata(from).map(|m| m.is_dir()).unwrap_or(true) {
            symlink_dir(&target, to)?;
        } else {
            std::os::windows::fs::symlink_file(&target, to)?;
        }
        let _ = fs::remove_file(from).or_else(|_| fs::remove_dir(from));
        Ok(())
    } else if meta.is_dir() {
        rename_noreplace(from, to)
    } else {
        fs::hard_link(from, to)?;
        let _ = fs::remove_file(from);
        Ok(())
    }
}

/// `rename`, failing with `AlreadyExists` instead of replacing; see [`place`].
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let from_c = std::ffi::CString::new(from.as_os_str().as_bytes())?;
        let to_c = std::ffi::CString::new(to.as_os_str().as_bytes())?;
        // SAFETY: both arguments are valid NUL-terminated paths that outlive the call.
        let r = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD as libc::c_long,
                from_c.as_ptr(),
                libc::AT_FDCWD as libc::c_long,
                to_c.as_ptr(),
                libc::RENAME_NOREPLACE as libc::c_long,
            )
        };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // No such call, or a filesystem without the flag: the fallback below.
        if !matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)) {
            return Err(e);
        }
    }
    // Files and symlinks must keep their no-replace guarantee even when the
    // filesystem rejects the rename flag. place uses link/symlink creation.
    if !fs::symlink_metadata(from)?.is_dir() {
        return place(from, to);
    }
    if fs::symlink_metadata(to).is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// Whether what is at `dest` is the very object `entry` records (see
/// [`IndexEntry`]), looked at without following a symlink there.
pub(super) fn holds(dest: &Path, entry: &IndexEntry) -> Result<bool> {
    let meta = match fs::symlink_metadata(dest) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).at(dest),
    };
    Ok(match entry {
        IndexEntry::Link { target, .. } => {
            meta.file_type().is_symlink() && link_target(dest, Some(target))?.1.as_ref() == Some(target)
        }
        IndexEntry::Copy { token, .. } => {
            meta.is_dir()
                && placement_token(dest)?.as_ref() == Some(token)
                && same_anchor(dest.parent().unwrap_or(dest), entry, &dest.join(PLACEMENT_MARKER))?
        }
        IndexEntry::Rule { file, .. } if meta.is_file() => {
            rule_identity(dest)?.as_ref() == Some(file) && same_anchor(dest.parent().unwrap_or(dest), entry, dest)?
        }
        IndexEntry::Rule { .. } => false,
    })
}

pub(super) fn remove_entry(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).at(path)?;
    if meta.file_type().is_symlink() {
        // Directory symlinks on Windows need remove_dir.
        fs::remove_file(path).or_else(|_| fs::remove_dir(path)).at(path)
    } else if meta.is_dir() {
        fs::remove_dir_all(path).at(path)
    } else {
        fs::remove_file(path).at(path)
    }
}

#[cfg(unix)]
pub(super) fn symlink_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, dest)
}

#[cfg(windows)]
pub(super) fn symlink_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(src, dest)
}
