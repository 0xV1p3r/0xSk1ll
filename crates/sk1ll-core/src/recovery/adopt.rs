//! Where an entry's content goes back to (its Adopt target), Adopt itself,
//! and Discard.

use std::fs;
use std::path::{Path, PathBuf};

use super::Kind;
use super::provenance::{Provenance, RepoIdentity};
use super::store::{self, META, Record, hold, keep_entry, locate, release};
use crate::hash::hash_payload;
use crate::sync::{AdoptTarget, Inventory, adopt_target_in, recovery_target_changed};
use crate::{Error, IoExt, ItemId, Repo, Result};

/// Resolves where Adopt would put entries of `repo`, reading the repo's
/// git directory and its skills and rules at most once, however many
/// entries it is asked about.
pub(super) struct Resolver<'a> {
    repo: &'a Repo,
    git_dir: std::cell::OnceCell<Option<PathBuf>>,
    inventory: std::cell::OnceCell<Inventory>,
}

impl<'a> Resolver<'a> {
    pub(super) fn new(repo: &'a Repo) -> Self {
        Self { repo, git_dir: Default::default(), inventory: Default::default() }
    }

    /// Where Adopt can tell `entry`'s content goes: a destination
    /// [`Self::resolve`] finds for it, unless it is a skill link (which
    /// holds no content of its own). Only the walk through the history
    /// since its placement is left to Adopt, which refuses an Item ID the
    /// history lost in between.
    pub(super) fn adoptable(&self, entry: &Record) -> Option<AdoptTarget> {
        let link = || fs::symlink_metadata(&entry.path).is_ok_and(|m| m.file_type().is_symlink());
        if entry.kind == Kind::Skill && link() {
            return None;
        }
        self.resolve(entry, false).ok()
    }

    /// The repo's canonical git directory; `None` if it can't be read.
    fn git_dir(&self) -> Option<&Path> {
        self.git_dir
            .get_or_init(|| {
                let out = crate::git::Git::repo(self.repo.root())
                    .ok()?
                    .args(["rev-parse", "--absolute-git-dir"])
                    .run()
                    .ok()?;
                crate::git::path_from_bytes(out.strip_suffix(b"\n").unwrap_or(&out)).canonicalize().ok()
            })
            .as_deref()
    }

    fn inventory(&self) -> Result<&Inventory> {
        if let Some(inventory) = self.inventory.get() {
            return Ok(inventory);
        }
        let loaded = self.repo.content()?;
        Ok(self.inventory.get_or_init(|| loaded))
    }

    /// Refuses an entry of another repo.
    pub(super) fn check_repo(&self, entry: &Record) -> Result<()> {
        let other = match &entry.provenance {
            Some(provenance) => (RepoIdentity::of(self.repo)? != provenance.repo).then(|| provenance.repo.root.clone()),
            // Pull's entries are in the git directory of the repo they came from.
            None if entry.kind == Kind::Draft => {
                let holder = entry.path.ancestors().nth(4).unwrap_or(&entry.path);
                let same = matches!((self.git_dir(), holder.canonicalize()), (Some(a), Ok(b)) if a == b);
                (!same).then(|| holder.to_path_buf())
            }
            None => None,
        };
        match other {
            Some(root) => Err(Error::Invalid(format!(
                "recovery entry `{}` belongs to another repo ({})",
                entry.id,
                root.display()
            ))),
            None => Ok(()),
        }
    }

    /// Where Adopt puts an entry's content. Refused for an entry of another
    /// repo, and when the Item ID it was placed with no longer leads to the
    /// item it came from. `history`: also check that the Item ID leads to
    /// the same item through every commit since its placement.
    pub(super) fn resolve(&self, entry: &Record, history: bool) -> Result<AdoptTarget> {
        self.check_repo(entry)?;
        if entry.kind == Kind::Draft {
            return Ok(AdoptTarget::at(&entry.dest));
        }
        let provenance = entry.provenance.as_ref().ok_or_else(|| recovery_target_changed(entry.item_id.as_ref()))?;
        let mut target = match entry.kind {
            Kind::Instructions => AdoptTarget::at(&entry.dest),
            _ => adopt_target_in(self.repo, self.inventory()?, entry.kind, &entry.dest, entry.item_id.as_ref())?,
        };
        if target.existing {
            let Some(id) = entry.item_id.as_ref() else { return Err(recovery_target_changed(None)) };
            if history && !history_connects(self.repo, provenance, id)? {
                return Err(recovery_target_changed(Some(id)));
            }
        }
        target.placed_origin = provenance.origin();
        Ok(target)
    }
}

fn history_connects(repo: &Repo, placed: &Provenance, id: &ItemId) -> Result<bool> {
    let Some(start) = placed.head.as_deref() else { return Ok(true) };
    let root = repo.root();
    let repo_git = crate::git::RepoGit::with_env(root, &[("GIT_OPTIONAL_LOCKS".into(), "0".into())])?;
    let git = || repo_git.git();
    if !git().args(["merge-base", "--is-ancestor", start, "HEAD"]).succeeds()? {
        return Ok(false);
    }
    let contains = |rev| {
        crate::item_id::claims_at(root, rev, |_| true, true)
            .map(|claims| claims.values().any(|claimed| claimed.as_ref() == Some(id)))
    };
    let mut seen = contains(start)?;
    let history = git().args(["rev-list", "--ancestry-path", "--reverse", &format!("{start}..HEAD")]).text()?;
    for rev in history.lines() {
        let current = contains(rev)?;
        if seen && !current {
            return Ok(false);
        }
        seen |= current;
    }
    Ok(true)
}

/// See [`super::adopt`].
pub(super) fn adopt(repo: &Repo, id: &str, lock: &crate::EngineLock) -> Result<PathBuf> {
    let entry = store::get(id)?;
    let target = Resolver::new(repo).resolve(&entry, true)?;
    let root = store::root()?;
    let dir = locate(&root, id).ok_or_else(|| Error::Invalid(format!("no recovered copy `{id}`")))?;
    // In use until Adopt is done, so no prune on the way (the one each
    // displacement runs) takes it: Adopt's input, past its grace period.
    hold(&dir, Some(std::process::id()))?;
    let adopted = adopt_entry(repo, &entry, target, lock, &root, &dir);
    if dir.join(META).exists() {
        let _ = hold(&dir, None);
    }
    adopted
}

/// [`adopt`] of `entry`, held in use at `dir`.
fn adopt_entry(
    repo: &Repo,
    entry: &Record,
    target: AdoptTarget,
    lock: &crate::EngineLock,
    root: &Path,
    dir: &Path,
) -> Result<PathBuf> {
    let id = &entry.id;
    let (payload, displaced) = match entry.kind {
        Kind::Skill if fs::symlink_metadata(&entry.path).at(&entry.path)?.file_type().is_symlink() => {
            return Err(Error::Invalid(format!(
                "recovered copy `{id}` is a skill link, which holds no content of its own; discard it"
            )));
        }
        Kind::Skill => {
            let recovered = entry.item_id.as_ref();
            let (_, payload, displaced) =
                crate::sync::copy_into_repo(repo, &entry.path, &target, recovered, target.placed_origin)?;
            (payload, displaced)
        }
        Kind::Rule => {
            let (payload, text) = crate::hash::read_payload(&entry.path, || read_text(&entry.path))?;
            (payload, crate::sync::rule_into_repo(repo, &target, &text, entry.item_id.as_ref())?)
        }
        Kind::Instructions => {
            let payload = hash_payload(&entry.path)?;
            let read = || read_text(&entry.path);
            (payload, crate::sync::restore_instructions(repo, &entry.harness, &entry.dest, &entry.path, id, read)?)
        }
        Kind::Draft => {
            crate::draft::adopt_displaced(repo, entry, lock)?;
            return Ok(target.path);
        }
    };
    // What the copy couldn't take (a `.git`, extended attributes) is
    // nowhere else: the entry stays, changed.
    let uncopied = match entry.kind {
        Kind::Skill => crate::sync::holds_uncopied(&entry.path),
        _ => crate::hash::has_local_xattrs(&entry.path).unwrap_or(true),
    };
    if uncopied {
        keep_entry(dir)?;
    } else if crate::hash::remove_payload(&entry.path, &payload)? {
        release(root, id, dir)?;
    } else {
        keep_entry(dir)?;
    }
    displaced.map_or(Ok(target.path), Err)
}

/// Refuses to discard an entry of another repo, and one of a pending pull.
pub(super) fn check_discard(resolver: &Resolver, entry: &Record) -> Result<()> {
    resolver.check_repo(entry)?;
    if entry.kind == Kind::Draft
        && let Some(git_dir) = entry.path.ancestors().nth(4)
        && crate::draft::pull_journal_exists(git_dir)?
    {
        return Err(Error::Invalid("pull pending. Finish the pull before discarding Draft recovery content".into()));
    }
    Ok(())
}

/// See [`super::discard`].
pub(super) fn discard(resolver: &Resolver, id: &str) -> Result<()> {
    check_discard(resolver, &store::get(id)?)?;
    delete(id)
}

/// Deletes the entry `id`, whatever it holds.
pub(super) fn delete(id: &str) -> Result<()> {
    let root = store::root()?;
    let Some(dir) = locate(&root, id) else { return Ok(()) };
    match fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).at(&dir),
        _ => {}
    }
    release(&root, id, &dir).map(drop)
}

/// The text of a recovered rule or instructions file, for Adopt: refused
/// if it isn't UTF-8, as writing it back as text would change its bytes.
fn read_text(path: &Path) -> Result<String> {
    let bytes = crate::config_file::read_regular(path, false)?
        .ok_or_else(|| Error::Invalid(format!("{} no longer exists", path.display())))?;
    String::from_utf8(bytes).map_err(|_| {
        Error::Invalid(format!(
            "{} isn't UTF-8 text, so adopting it would change its bytes; it stays in recovery. Copy what you need \
             from it by hand, then discard it",
            path.display()
        ))
    })
}
