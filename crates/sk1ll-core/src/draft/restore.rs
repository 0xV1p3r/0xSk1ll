//! The ordinary half of [`Repo::restore`]: each restored file moves into
//! recovery as an edit the user chose to overwrite
//! ([`crate::recovery::State::Overwritten`]), then git writes the Baseline's
//! where nothing is. So a save that lands after the Draft was reviewed is
//! in recovery or still at its path, never lost.

use std::fs;
use std::path::{Path, PathBuf};

use super::{Status, prune_empty_parents, remove_empty_dirs};
use crate::git::{nul_list, split_paths};
use crate::recovery::{Aside, Keep, Kind, PULL, SetAside, fingerprint};
use crate::{Error, Repo, Result};

impl Repo {
    /// Restores `paths` (repo-relative) and returns the ids of the recovery
    /// entries with what they held; a deletion has none. If a file can't
    /// move into recovery, those that did go back and nothing is restored.
    pub(super) fn set_aside_and_restore(&self, paths: &[&PathBuf], st: &Status) -> Result<Vec<String>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        crate::failpoint!(RestoreAside, self.root());
        let held = self.set_all_aside(paths)?;
        crate::failpoint!(RestorePlace, self.root());
        let placed = self.place_restored(paths, st);
        // Whatever git did, the entries hold the only copies now.
        let finished = finish_all(held);
        placed?;
        finished
    }

    /// Moves what the last commit doesn't have of the item at `item` (its
    /// path from the repo's root) into recovery, and returns the entries'
    /// ids: what deleting that item calls first. Ignored files aren't in
    /// the Draft, so they stay. If a file can't move, those that did go back.
    pub(crate) fn set_uncommitted_aside(&self, item: &Path) -> Result<Vec<String>> {
        let _operation = crate::recovery::Operation::begin(crate::recovery::Reason::Restore);
        let mut drafted = self.draft()?;
        for d in &mut drafted {
            d.paths.retain(|path| path.starts_with(item));
        }
        drafted.retain(|d| !d.paths.is_empty());
        self.refuse_nested_repos(&drafted, "deleted")?;
        finish_all(self.set_all_aside(&drafted.iter().flat_map(|d| &d.paths).collect::<Vec<_>>())?)
    }

    /// Moves every file at `paths` into recovery, or none of them.
    fn set_all_aside(&self, paths: &[&PathBuf]) -> Result<Vec<SetAside>> {
        let git_dir = PathBuf::from(self.git()?.args(["rev-parse", "--absolute-git-dir"]).text()?);
        let mut held = Vec::new();
        for rel in paths {
            match self.set_aside(rel, &git_dir) {
                Ok(aside) => held.extend(aside),
                Err(e) => {
                    // One that can't go back stays in its entry, changed.
                    for aside in held.into_iter().rev() {
                        let _ = aside.put_back();
                    }
                    return Err(e);
                }
            }
        }
        Ok(held)
    }

    /// Moves the file or symlink at `rel` into a recovery entry; `None` if
    /// there is none.
    fn set_aside(&self, rel: &Path, git_dir: &Path) -> Result<Option<SetAside>> {
        let path = self.root().join(rel);
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
            return Ok(None);
        }
        // A write between this and the move makes the entry changed.
        let Some(expected) = fingerprint(Kind::Draft, &path)? else { return Ok(None) };
        let aside = Aside::new(Kind::Draft, PULL, &path, git_dir).expecting(Some(&expected)).keep(Keep::Overwritten);
        let mut held = SetAside::begin(aside)?;
        match held.take(&path) {
            Ok(()) => Ok(Some(held)),
            Err(e) => {
                let gone = |path: &Path| fs::symlink_metadata(path).is_err();
                let deleted = gone(&path) && gone(&held.content());
                let _ = held.put_back();
                if deleted { Ok(None) } else { Err(e) }
            }
        }
    }

    /// Puts the index back to the Baseline at `paths`, and its files where
    /// nothing is: `checkout-index` without `--force` creates files, and
    /// never replaces one. An error if something new is at a path (it stays).
    fn place_restored(&self, paths: &[&PathBuf], st: &Status) -> Result<()> {
        let (in_head, mut new): (Vec<&PathBuf>, Vec<&PathBuf>) =
            paths.iter().copied().partition(|p| st.head_paths.contains(*p));
        let there = |rel: &Path| fs::symlink_metadata(self.root().join(rel)).is_ok();
        // Empty directories don't count as content, so one is never in the way.
        let clear = |rel: &Path| {
            let path = self.root().join(rel);
            if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                let _ = remove_empty_dirs(&path);
            }
        };
        let mut taken: Vec<PathBuf> = Vec::new();
        // New paths go first: one may be in the way of a baseline file (a file
        // that became a directory).
        if !new.is_empty() {
            self.git()?.args(["update-index", "--force-remove", "-z", "--stdin"]).stdin(nul_list(&new)).run()?;
            // What is in a directory goes before the directory.
            new.sort_by(|a, b| b.cmp(a));
            for rel in new {
                clear(rel);
                prune_empty_parents(self.root(), rel);
                if there(rel) {
                    taken.push(rel.clone());
                }
            }
        }
        if let (Some(head), false) = (&st.head, in_head.is_empty()) {
            in_head.iter().for_each(|rel| clear(rel));
            self.git()?.literal().args(["reset", "--quiet", head, "--"]).args(&in_head).run()?;
            let args = ["checkout-index", "--quiet", "--index", "-z", "--stdin"];
            let out = self.git()?.args(args).stdin(nul_list(&in_head)).output()?;
            // With `--stdin`, git's exit code doesn't say that it left a file out.
            let args = ["diff", "--name-only", "-z", "--relative", "--no-renames", "--"];
            let differs = self.git()?.literal().args(args).args(&in_head).run()?;
            let (new, missing): (Vec<PathBuf>, Vec<PathBuf>) = split_paths(&differs).partition(|rel| there(rel));
            taken.extend(new);
            if taken.is_empty() && !missing.is_empty() {
                return Err(Error::Invalid(format!(
                    "git couldn't write the last commit's {}: {}. Your version is in recovery (see `sk1ll recover list`); \
                     restore again to finish",
                    names(&missing),
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
        }
        if taken.is_empty() {
            return Ok(());
        }
        Err(Error::Changed(format!(
            "{} {} written to while it was restored; that new version stays where it is, and the one before it is kept \
             in recovery (see `sk1ll recover list`)",
            names(&taken),
            if taken.len() == 1 { "was" } else { "were" }
        )))
    }
}

/// The ids of the entries `held`, each finished even if another fails.
fn finish_all(held: Vec<SetAside>) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    let mut finished = Ok(());
    for aside in held {
        ids.push(aside.id().to_string());
        finished = finished.and(aside.finish().map(drop));
    }
    finished.map(|()| ids)
}

fn names(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
}
