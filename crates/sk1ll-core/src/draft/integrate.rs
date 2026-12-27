//! Integrating two histories that went apart: what each side has, a preview
//! of merging them, and the merge commit once every overlap is settled.
//!
//! All of it happens in the object store and an index of its own. The
//! working tree, the index and `HEAD` change only at the end, as for any
//! incoming commit ([`Repo::apply_incoming`]): the merge contains `HEAD`, so
//! it is a fast-forward that carries the Draft. Leaving a preview alone
//! leaves nothing behind.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{ItemRef, PullOutcome, Relation, rev, unquote_path};
use crate::git::{path_bytes, path_from_bytes, split_paths};
use crate::{EngineLock, Error, IoExt, Repo, Result};

/// The largest text a preview carries; anything bigger is settled by side.
const MAX_TEXT: usize = 1024 * 1024;

/// How many commits of one side a preview lists.
const MAX_COMMITS: usize = 200;

/// One commit only one side has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub id: String,
    pub subject: String,
    pub author: String,
    /// Unix seconds.
    pub at: i64,
    pub items: Vec<ItemRef>,
}

/// A file both sides changed in ways git can't put together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overlap {
    /// From the top of the Git worktree; git-quoted if it isn't plain text.
    pub path: String,
    pub item: ItemRef,
    /// This side's version. `None`: it deleted the file, or it isn't text
    /// (see `binary`).
    pub ours: Option<String>,
    pub theirs: Option<String>,
    /// Git's attempt, with conflict markers, to start an edit from.
    pub merged: Option<String>,
    /// It can only be settled by taking a side.
    pub binary: bool,
}

/// What merging `theirs` into `ours` gives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergePreview {
    /// `HEAD` when it was made: the merge is refused once it moved.
    pub ours: String,
    pub theirs: String,
    pub base: String,
    /// The newest commits only `ours` has, and only `theirs` has.
    pub our_commits: Vec<CommitInfo>,
    pub their_commits: Vec<CommitInfo>,
    /// The items this Machine gets from the other side, overlaps included.
    pub incoming: Vec<ItemRef>,
    pub overlaps: Vec<Overlap>,
    /// Draft items the merge changes too: commit or restore them first.
    pub draft_clashes: Vec<ItemRef>,
}

/// How one [`Overlap`] is settled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "take", rename_all = "snake_case")]
pub enum Settlement {
    /// This side's version, or its deletion.
    Ours,
    Theirs,
    /// This text.
    Content {
        text: String,
    },
}

/// The merged tree, with each conflicted path's entry (mode, object) on
/// either side.
struct Merged {
    tree: String,
    conflicts: BTreeMap<PathBuf, [Option<(String, String)>; 2]>,
}

impl Repo {
    /// Previews merging `theirs`, a commit whose objects are here, into
    /// `HEAD`. Refuses one that didn't diverge. Writes only objects.
    pub fn preview_merge(&self, theirs: &str) -> Result<MergePreview> {
        self.require_no_pending_pull()?;
        self.on_repo_branch()?;
        let ours = rev(self.git()?, "HEAD")?.ok_or_else(|| Error::Invalid("there are no commits here yet".into()))?;
        let base = self.diverged_base(theirs)?;
        let merged = self.merge(&ours, theirs)?;
        let mut overlaps = Vec::new();
        for (path, sides) in &merged.conflicts {
            let [ours, theirs] = sides;
            let text = |entry: &Option<(String, String)>| -> Result<(Option<String>, bool)> {
                let Some((_, oid)) = entry else { return Ok((None, false)) };
                let text = self.blob_text(oid)?;
                let binary = text.is_none();
                Ok((text, binary))
            };
            let ((ours, a), (theirs, b)) = (text(ours)?, text(theirs)?);
            let binary = a || b;
            let merged = match (&ours, &theirs) {
                (Some(_), Some(_)) => match self.entry_in(&merged.tree, path)? {
                    Some((_, oid)) => self.blob_text(&oid)?,
                    None => None,
                },
                _ => None,
            };
            overlaps.push(Overlap {
                path: super::display_path(path),
                item: self.item_at(path)?,
                ours,
                theirs,
                merged,
                binary,
            });
        }
        let incoming: BTreeSet<ItemRef> = self
            .changed_paths(&ours, &merged.tree)?
            .iter()
            .chain(merged.conflicts.keys())
            .map(|p| self.item_at(p))
            .collect::<Result<_>>()?;
        let draft: BTreeSet<ItemRef> = self.draft()?.into_iter().map(|d| d.item).collect();
        Ok(MergePreview {
            our_commits: self.commits_since(&base, &ours)?,
            their_commits: self.commits_since(&base, theirs)?,
            draft_clashes: incoming.intersection(&draft).cloned().collect(),
            incoming: incoming.into_iter().collect(),
            overlaps,
            ours,
            theirs: theirs.to_string(),
            base,
        })
    }

    /// Merges `theirs` into `ours` as the user settled it: a commit with
    /// both as parents, applied like any incoming commit. Refused, with
    /// nothing changed, unless `HEAD` still is `ours`, every overlap has a
    /// settlement and any Machine could use the result. The merge is undone
    /// by not being applied if a Draft change blocks it: commit or restore
    /// that, then confirm again.
    pub fn confirm_merge(
        &self,
        lock: &EngineLock,
        ours: &str,
        theirs: &str,
        settled: &BTreeMap<String, Settlement>,
        message: &str,
        author: Option<&str>,
    ) -> Result<PullOutcome> {
        lock.check_for(self.root())?;
        self.require_no_pending_pull()?;
        self.on_repo_branch()?;
        if rev(self.git()?, "HEAD")?.as_deref() != Some(ours) {
            return Err(Error::Changed("this Machine has new commits since the preview; look at it again".into()));
        }
        self.diverged_base(theirs)?;
        let merged = self.merge(ours, theirs)?;
        let mut settlements = BTreeMap::new();
        for (quoted, settlement) in settled {
            let raw = unquote_path(quoted).unwrap_or_else(|| quoted.as_bytes().to_vec());
            let path = path_from_bytes(&raw);
            if !merged.conflicts.contains_key(&path) {
                return Err(Error::Invalid(format!("{quoted} doesn't overlap, so there is nothing to settle")));
            }
            settlements.insert(path, settlement);
        }
        let open: Vec<String> = merged
            .conflicts
            .keys()
            .filter(|path| !settlements.contains_key(*path))
            .map(|path| path.display().to_string())
            .collect();
        if !open.is_empty() {
            return Err(Error::Invalid(format!("both sides changed {}; settle each of them first", open.join(", "))));
        }
        let tree = self.settled_tree(&merged, &settlements)?;
        // Items without an Item ID were fine for the commits it joins.
        if let Some(reason) = crate::baseline_check::check_tree(self.root(), &tree, |_, _| false)? {
            return Err(Error::Invalid(format!("no Machine could use the merge: {reason}")));
        }
        let commit = self
            .git()?
            .args(["commit-tree", &tree, "-p", ours, "-p", theirs, "-m", message])
            .envs(&self.identity_env(author)?)
            .text()?;
        self.apply_incoming(lock, &commit)
    }

    fn diverged_base(&self, theirs: &str) -> Result<String> {
        match self.relation(theirs)? {
            Relation::Diverged { base } => Ok(base),
            Relation::Same | Relation::Contained => {
                Err(Error::Changed("this Machine has all of those commits already; there is nothing to merge".into()))
            }
            Relation::Newer => {
                Err(Error::Changed("this Machine has no commits of its own to merge; pull instead".into()))
            }
            Relation::Unrelated => Err(super::unrelated_histories(self.root(), "HEAD", theirs)),
        }
    }

    fn merge(&self, ours: &str, theirs: &str) -> Result<Merged> {
        // Without rename detection, what each side did to a path is what the
        // user is asked about.
        let args =
            ["-c", "merge.renames=false", "-c", "merge.directoryRenames=false", "-c", "merge.conflictStyle=merge"];
        let merge = ["merge-tree", "--write-tree", "-z", "--no-messages", ours, theirs];
        let out = self.git()?.args(args).args(merge).output()?;
        if !matches!(out.status.code(), Some(0 | 1)) {
            return Err(Error::Git {
                args: "merge-tree --write-tree".into(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().into(),
            });
        }
        let bad = || Error::Invalid("can't read git's merge".into());
        // `<tree>\0<mode> <oid> <stage>\t<path>\0...`
        let mut fields = out.stdout.split(|b| *b == 0).filter(|f| !f.is_empty());
        let tree = String::from_utf8_lossy(fields.next().ok_or_else(bad)?).trim().to_string();
        let mut paths = BTreeSet::new();
        for field in fields {
            let tab = field.iter().position(|b| *b == b'\t').ok_or_else(bad)?;
            paths.insert(path_from_bytes(&field[tab + 1..]));
        }
        let mut conflicts = BTreeMap::new();
        for path in paths {
            let sides = [self.entry_in(ours, &path)?, self.entry_in(theirs, &path)?];
            if sides.iter().all(Option::is_none) {
                return Err(Error::Invalid(format!(
                    "one side has a file where the other has a directory ({}); rename one of them on its Machine and \
                     commit that first",
                    path.display()
                )));
            }
            conflicts.insert(path, sides);
        }
        Ok(Merged { tree, conflicts })
    }

    fn settled_tree(&self, merged: &Merged, settled: &BTreeMap<PathBuf, &Settlement>) -> Result<String> {
        if merged.conflicts.is_empty() {
            return Ok(merged.tree.clone());
        }
        let zero = "0".repeat(merged.tree.len());
        let mut index_info = Vec::new();
        let mut add = |mode: &str, oid: &str, path: &Path| {
            index_info.extend_from_slice(format!("{mode} {oid}\t").as_bytes());
            index_info.extend_from_slice(&path_bytes(path));
            index_info.push(0);
        };
        for path in merged.conflicts.keys() {
            add("0", &zero, path);
        }
        for (path, [ours, theirs]) in &merged.conflicts {
            match settled[path] {
                Settlement::Ours => ours.iter().for_each(|(mode, oid)| add(mode, oid, path)),
                Settlement::Theirs => theirs.iter().for_each(|(mode, oid)| add(mode, oid, path)),
                Settlement::Content { text } => {
                    if text.lines().any(|line| line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> ")) {
                        return Err(Error::Invalid(format!("{} still has conflict markers", path.display())));
                    }
                    let mode = ours.as_ref().or(theirs.as_ref()).map_or("100644", |(mode, _)| mode.as_str());
                    if !mode.starts_with("100") {
                        return Err(Error::Invalid(format!("{} is no regular file; take a side", path.display())));
                    }
                    let oid =
                        self.git()?.args(["hash-object", "-w", "--stdin"]).stdin(text.clone().into_bytes()).text()?;
                    add(mode, &oid, path);
                }
            }
        }
        let scratch = tempfile::tempdir().at(std::env::temp_dir())?;
        let index = scratch.path().join("index");
        // The top of the worktree: `--index-info` takes paths from there.
        let git = || Ok::<_, Error>(self.git()?.args(["-c", "core.splitIndex=false"]).env("GIT_INDEX_FILE", &index));
        git()?.args(["read-tree", &merged.tree]).run()?;
        git()?.args(["update-index", "-z", "--index-info"]).stdin(index_info).run()?;
        git()?.arg("write-tree").text()
    }

    /// The mode and object `tree` has at `path`, from the worktree's top.
    fn entry_in(&self, tree: &str, path: &Path) -> Result<Option<(String, String)>> {
        let out = self.git()?.literal().args(["ls-tree", "-z", "--full-tree", tree, "--"]).arg(path).run()?;
        let row = out.split(|b| *b == 0).next().unwrap_or_default();
        let row = String::from_utf8_lossy(row).into_owned();
        let mut fields = row.split_whitespace();
        Ok(match (fields.next(), fields.next(), fields.next()) {
            (Some(mode), Some("blob"), Some(oid)) => Some((mode.into(), oid.into())),
            _ => None,
        })
    }

    /// A blob's text; `None` if it isn't text, or too much of it.
    fn blob_text(&self, oid: &str) -> Result<Option<String>> {
        let bytes = self.git()?.args(["cat-file", "blob", oid]).run()?;
        Ok(if bytes.len() > MAX_TEXT || bytes.contains(&0) { None } else { String::from_utf8(bytes).ok() })
    }

    fn changed_paths(&self, from: &str, to: &str) -> Result<Vec<PathBuf>> {
        let out = self.git()?.args(["diff-tree", "-r", "-z", "--name-only", "--no-relative", "--no-renames", from, to]);
        Ok(split_paths(&out.run()?).collect())
    }

    /// The item of `path`, given from the worktree's top.
    fn item_at(&self, path: &Path) -> Result<ItemRef> {
        let prefix = self.git()?.args(["rev-parse", "--show-prefix"]).run()?;
        let prefix = path_from_bytes(prefix.strip_suffix(b"\n").unwrap_or(&prefix));
        Ok(ItemRef::for_path(path.strip_prefix(&prefix).unwrap_or(path)))
    }

    /// The newest commits `tip` has since `base`, newest first.
    fn commits_since(&self, base: &str, tip: &str) -> Result<Vec<CommitInfo>> {
        let limit = format!("--max-count={MAX_COMMITS}");
        let args = ["log", "--no-show-signature", "-z", "--format=%H%x1f%s%x1f%an%x1f%ct", &limit];
        let out = self.git()?.args(args).arg(format!("{base}..{tip}")).arg("--").run()?;
        let mut commits = Vec::new();
        for record in String::from_utf8_lossy(&out).split('\0').filter(|r| !r.trim().is_empty()) {
            let fields: Vec<&str> = record.trim().split('\u{1f}').collect();
            let &[id, subject, author, at] = fields.as_slice() else {
                return Err(Error::Invalid("can't read git's log".into()));
            };
            let args = ["diff-tree", "-r", "-z", "--name-only", "--no-commit-id", "--no-relative", "--no-renames"];
            let changed = self.git()?.args(args).args(["--root", id]).run()?;
            let items: BTreeSet<ItemRef> = split_paths(&changed).map(|p| self.item_at(&p)).collect::<Result<_>>()?;
            commits.push(CommitInfo {
                id: id.into(),
                subject: subject.into(),
                author: author.into(),
                at: at.parse().unwrap_or_default(),
                items: items.into_iter().collect(),
            });
        }
        Ok(commits)
    }
}
