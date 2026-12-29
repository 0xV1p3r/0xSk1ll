//! What restoring one item from history needs of Git and the working tree
//! (see [`crate::history`]): reading an item's files at a commit as checking
//! them out would write them, and putting them into the Draft.
//!
//! The write uses pull's publication (see [`super::worktree`]): every new
//! file is staged first, then each path changes in one atomic step, only
//! while it still holds what the user was shown, and what was there goes
//! into recovery. A journal of its own ([`FILE`] in the worktree's git
//! directory) names every step before the first one is made, so a restore
//! that stops half-way is finished by the next reconcile ([`finish`]). A
//! path someone wrote to since is left alone. `HEAD` never moves.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::journal::Operation;
use super::{Change, Content, Convert, Entry, GITLINK, Node, Outcome, Pull, SYMLINK, Worktree, staged_as, with_pull};
use crate::draft::{quote_path, rev, unquote_path};
use crate::git::{path_bytes, path_from_bytes, split_paths};
use crate::{Error, IoExt, Repo, Result};

/// The journal's file name in the worktree's git directory.
const FILE: &str = "sk1ll-item-restore.json";

/// A file or symlink, as it is in the working tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Leaf {
    File { bytes: Vec<u8>, executable: bool },
    Link(Vec<u8>),
}

impl Leaf {
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Self::File { bytes, .. } | Self::Link(bytes) => bytes,
        }
    }
}

/// What is at a path of the working tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Missing,
    Directory,
    Leaf(Leaf),
    /// A FIFO, a socket, ...
    Other,
}

/// One file of an item in a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Blob {
    entry: Entry,
    pub(crate) size: u64,
}

impl Blob {
    pub(crate) fn is_submodule(&self) -> bool {
        self.entry.mode == GITLINK
    }
}

/// One path of a restore: what it holds now, and what goes there (`None`:
/// it is removed). Relative to the skills repo.
#[derive(Debug)]
pub(crate) struct Step {
    pub(crate) path: PathBuf,
    pub(crate) old: Found,
    pub(crate) new: Option<Leaf>,
    /// `sk1ll.toml` or `sk1ll.lock`, where only the item's own entry
    /// changes.
    pub(crate) metadata: bool,
    /// What it replaces in there is in the last commit, so the copy of the
    /// file before is a routine one.
    pub(crate) routine: bool,
}

/// What the index has at each path of the item (relative to the skills
/// repo), as it was checked: a path staged anew since keeps that.
pub(crate) type Staging = BTreeMap<PathBuf, String>;

/// Which restore a journal is of.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct About {
    pub(crate) item: crate::ItemRef,
    pub(crate) id: Option<crate::ItemId>,
    pub(crate) commit: String,
}

/// What a restore did.
#[derive(Debug, Default)]
pub(crate) struct Done {
    /// Paths left alone, because someone wrote to them meanwhile.
    pub(crate) changed: Vec<PathBuf>,
    /// The recovery entries that hold uncommitted content.
    pub(crate) recovered: Vec<String>,
}

/// Reads the repo without changing it.
pub(crate) struct Reader<'a> {
    pull: &'a Pull<'a>,
    convert: Convert<'a>,
    tree: Worktree,
}

pub(crate) fn read<T>(repo: &Repo, f: impl FnOnce(&Reader) -> Result<T>) -> Result<T> {
    with_pull(repo, |pull| {
        let convert = Convert::with_attributes(pull, None)?;
        f(&Reader { pull, convert, tree: Worktree::peek(&pull.root, &pull.git_dir)? })
    })
}

impl Reader<'_> {
    fn top(&self, path: &Path) -> PathBuf {
        self.pull.prefix.join(path)
    }

    /// The files at or below each of `paths` (relative to the skills repo)
    /// in `commit`, by their path relative to it.
    pub(crate) fn blobs(&self, commit: &str, paths: &[&Path]) -> Result<BTreeMap<PathBuf, Blob>> {
        let args = ["ls-tree", "-r", "-l", "-z", "--full-tree", commit, "--"];
        let out = self.pull.git().literal().args(args).args(paths.iter().map(|p| self.top(p))).run()?;
        let invalid = || Error::Invalid("invalid tree entry".into());
        let mut blobs = BTreeMap::new();
        for row in out.split(|b| *b == 0).filter(|row| !row.is_empty()) {
            let tab = row.iter().position(|b| *b == b'\t').ok_or_else(invalid)?;
            let header = std::str::from_utf8(&row[..tab]).map_err(|_| invalid())?;
            let fields: Vec<_> = header.split_ascii_whitespace().collect();
            let [mode, _, oid, size] = fields.as_slice() else { return Err(invalid()) };
            let path = path_from_bytes(&row[tab + 1..]);
            let path = path.strip_prefix(&self.pull.prefix).map_err(|_| invalid())?.to_path_buf();
            // Git refuses such names itself; nothing here relies on that.
            let plain = path.components().all(|c| match c {
                std::path::Component::Normal(name) => !name.eq_ignore_ascii_case(".git"),
                _ => false,
            });
            if !plain {
                return Err(Error::Invalid(format!("commit {commit} has an unsafe path {}", path.display())));
            }
            let entry = Entry { mode: (*mode).into(), oid: (*oid).into() };
            blobs.insert(path, Blob { entry, size: size.parse().unwrap_or(0) });
        }
        Ok(blobs)
    }

    /// What checking out each of `blobs` at the path given with it writes.
    pub(crate) fn checkout(&self, blobs: &[(PathBuf, &Blob)]) -> Result<Vec<Leaf>> {
        if self.converts(blobs)? {
            return blobs
                .iter()
                .map(|(path, blob)| {
                    Ok(match self.convert.content(&blob.entry, &self.top(path))? {
                        Content::File { bytes, executable } => Leaf::File { bytes, executable },
                        Content::Link(target) => Leaf::Link(target),
                    })
                })
                .collect();
        }
        let input = blobs.iter().flat_map(|(_, b)| [b.entry.oid.as_bytes(), b"\n"]).flatten().copied().collect();
        let count = blobs.len();
        let read = self.pull.git().args(["cat-file", "--batch"]).stdin(input);
        let bytes = read.run_stream(move |pipe| {
            let mut reader = std::io::BufReader::new(pipe);
            (0..count).map(|_| crate::history::batch_object(&mut reader)).collect::<std::io::Result<Vec<_>>>()
        })?;
        blobs
            .iter()
            .zip(bytes)
            .map(|((path, blob), bytes)| {
                let bytes = bytes.ok_or_else(|| Error::Invalid(format!("Git lost {}", path.display())))?;
                Ok(match blob.entry.mode.as_str() {
                    SYMLINK if self.convert.symlinks => Leaf::Link(bytes),
                    mode => Leaf::File { bytes, executable: mode == "100755" },
                })
            })
            .collect()
    }

    /// Whether Git may write any of `blobs` other than byte for byte (line
    /// endings, `ident`, an encoding): then each goes through Git's filters.
    fn converts(&self, blobs: &[(PathBuf, &Blob)]) -> Result<bool> {
        if blobs.is_empty() {
            return Ok(false);
        }
        for (key, value) in [("core.autocrlf", "true"), ("core.eol", "crlf")] {
            let out = self.pull.git().args(["config", "--get", key]).output()?;
            let set = String::from_utf8_lossy(&out.stdout).trim().to_ascii_lowercase();
            if set == value || (key == "core.autocrlf" && matches!(set.as_str(), "yes" | "on" | "1")) {
                return Ok(true);
            }
        }
        let paths: Vec<PathBuf> = blobs.iter().map(|(path, _)| self.top(path)).collect();
        let args = ["check-attr", "-z", "--stdin", "eol", "crlf", "ident", "working-tree-encoding"];
        let out = self.pull.git().args(args).stdin(crate::git::nul_list(&paths)).run()?;
        let fields: Vec<&[u8]> = out.split(|b| *b == 0).collect();
        Ok(fields.chunks(3).filter(|f| f.len() == 3).any(|f| !matches!(f[2], b"unspecified" | b"unset" | b"lf")))
    }

    /// Those of `paths` Git would write through a filter driver.
    pub(crate) fn filtered(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let paths: Vec<PathBuf> = paths.iter().map(|path| self.top(path)).collect();
        let paths: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        crate::git::driver_paths(self.pull.git(), None, &paths, &self.pull.drivers)
    }

    /// What Git knows at or below `path`: tracked files, and those it
    /// doesn't ignore. Relative to the skills repo.
    pub(crate) fn known(&self, path: &Path) -> Result<BTreeSet<PathBuf>> {
        let args = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--"];
        let out = self.pull.git().literal().args(args).arg(self.top(path)).run()?;
        Ok(split_paths(&out).filter_map(|p| p.strip_prefix(&self.pull.prefix).ok().map(Path::to_path_buf)).collect())
    }

    pub(crate) fn found(&self, path: &Path) -> Result<Found> {
        Ok(found(self.tree.read(&self.top(path))?))
    }

    /// Those of `paths` whose staged version is neither the last commit's
    /// nor the file's: a restore could keep only the file. And what is
    /// staged at each.
    pub(crate) fn staged_apart(&self, paths: &BTreeSet<PathBuf>) -> Result<(Vec<PathBuf>, Staging)> {
        let index = self.pull.index()?;
        let staging = paths.iter().map(|path| (path.clone(), staging(index.get(&self.top(path))))).collect();
        let head = rev(self.pull.git(), "HEAD")?;
        let mut apart = Vec::new();
        for path in paths {
            let top = self.top(path);
            let Some([(mode, oid, stage)]) = index.get(&top).map(Vec::as_slice) else { continue };
            let entry = Entry { mode: mode.clone(), oid: oid.clone() };
            if self.convert.holds(&self.tree.read(&top)?, Some(&entry), &top)? && stage == "0" {
                continue;
            }
            let committed = head.as_deref().map(|head| self.pull.entry_at(head, &top)).transpose()?.flatten();
            if committed.as_ref() != Some(&entry) {
                apart.push(path.clone());
            }
        }
        Ok((apart, staging))
    }
}

fn staging(entries: Option<&Vec<super::Staged>>) -> String {
    let entries = entries.into_iter().flatten().map(|(mode, oid, stage)| format!("{mode} {oid} {stage}"));
    entries.collect::<Vec<_>>().join(",")
}

fn found(node: Node) -> Found {
    match node {
        Node::Missing => Found::Missing,
        Node::Directory => Found::Directory,
        Node::File { bytes, mode } => Found::Leaf(Leaf::File { bytes, executable: mode & 0o100 != 0 }),
        Node::Link(target) => Found::Leaf(Leaf::Link(target)),
        Node::Other => Found::Other,
    }
}

/// The journal: `ready` once every step is staged and prepared.
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    ready: bool,
    about: About,
    steps: Vec<StoredStep>,
    /// The item's paths whose index entries follow `HEAD` at the end, each
    /// only while it is what goes with it (see [`Staging`]).
    index: Vec<(String, String)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredStep {
    /// From the top of the Git worktree; git-quoted, so any bytes round-trip.
    path: String,
    removes: bool,
    operation: Operation,
    /// Its recovery entry holds what no commit has.
    uncommitted: bool,
}

pub(crate) fn journal_exists(git_dir: &Path) -> bool {
    !matches!(fs::symlink_metadata(git_dir.join(FILE)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

impl Journal {
    fn save(&self, pull: &Pull) -> Result<()> {
        let body = serde_json::to_vec_pretty(self).map_err(|e| Error::Invalid(e.to_string()))?;
        crate::config_file::replace_private(&pull.git_dir.join(FILE), &body)
    }

    fn load(pull: &Pull) -> Result<Option<Self>> {
        let path = pull.git_dir.join(FILE);
        match fs::read_to_string(&path) {
            Ok(text) => {
                serde_json::from_str(&text).map(Some).map_err(|e| Error::Parse { path, message: e.to_string() })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).at(&path),
        }
    }

    fn remove(pull: &Pull, tree: &Worktree) -> Result<()> {
        let path = pull.git_dir.join(FILE);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).at(&path),
            _ => crate::config_file::sync_dir(&path)?,
        }
        tree.clear();
        Ok(())
    }
}

/// Makes `steps`, then takes the index entries at `index` back to `HEAD`'s,
/// so what differs from it is a plain Draft change; one staged anew since
/// `index` was read stays, and so does that of a file left alone. Refused,
/// with nothing changed, if a path no longer holds its step's `old`.
pub(crate) fn write(repo: &Repo, about: About, steps: &[Step], index: &Staging) -> Result<Done> {
    with_pull(repo, |pull| {
        let tree = Worktree::for_item(&pull.root, &pull.git_dir)?;
        let convert = Convert::with_attributes(pull, None)?;
        let head = rev(pull.git(), "HEAD")?.ok_or_else(|| Error::Invalid("there is no commit yet".into()))?;
        let top = |path: &Path| pull.prefix.join(path);
        let any = || Some(Entry { mode: String::new(), oid: String::new() });
        let changes: Vec<Change> = steps
            .iter()
            .map(|step| Change {
                path: top(&step.path),
                old: matches!(step.old, Found::Leaf(_)).then(any).flatten(),
                new: step.new.is_some().then(any).flatten(),
            })
            .collect();
        if journal_exists(&pull.git_dir) {
            return Err(Error::Changed("an earlier restore has yet to finish. Try again".into()));
        }
        // Without a journal, whatever is staged was never going in.
        tree.clear_slots()?;
        tree.preflight(&changes)?;
        let mut journal = Journal { ready: false, about, steps: Vec::new(), index: Vec::new() };
        journal.save(pull)?;
        crate::failpoint!(ItemRestoreStage, repo.root());
        let prepared = (|| {
            for (i, step) in steps.iter().enumerate() {
                let path = top(&step.path);
                let node = tree.read(&path)?;
                let content = step.new.as_ref().map(|leaf| match leaf.clone() {
                    Leaf::File { bytes, executable } => Content::File { bytes, executable },
                    Leaf::Link(target) => Content::Link(target),
                });
                let entry = pull.entry_at(&head, &path)?;
                let committed = step.routine || convert.verbatim(&node, entry.as_ref(), &path)?;
                let uncommitted = !committed && matches!(node, Node::File { .. } | Node::Link(_));
                // Checked last: what is prepared is what the user was shown.
                let operation = tree.prepare(i, &path, &node, content.as_ref(), false, committed)?;
                let same = found(node) == step.old;
                let path = quote_path(&path_bytes(&path));
                journal.steps.push(StoredStep { path, removes: step.new.is_none(), operation, uncommitted });
                if !same {
                    return Err(changed(std::slice::from_ref(&step.path)));
                }
            }
            Ok(())
        })();
        if let Err(e) = prepared {
            call_off(pull, &tree, &journal.steps)?;
            return Err(e);
        }
        journal.index = index.iter().map(|(path, was)| (quote_path(&path_bytes(&top(path))), was.clone())).collect();
        journal.ready = true;
        journal.save(pull)?;
        roll_forward(pull, &tree, &journal, true)
    })
}

/// Finishes a restore that stopped half-way; `None` if there is none. One
/// that stopped before any file changed is called off.
pub(crate) fn finish(repo: &Repo) -> Result<Option<(About, Done)>> {
    let git_dir = crate::git::Git::repo(repo.root())?.args(["rev-parse", "--absolute-git-dir"]).run()?;
    if !journal_exists(&path_from_bytes(git_dir.strip_suffix(b"\n").unwrap_or(&git_dir))) {
        return Ok(None);
    }
    with_pull(repo, |pull| {
        let Some(journal) = Journal::load(pull)? else { return Ok(None) };
        let tree = Worktree::for_item(&pull.root, &pull.git_dir)?;
        if !journal.ready {
            call_off(pull, &tree, &journal.steps)?;
            return Ok(None);
        }
        let done = roll_forward(pull, &tree, &journal, false)?;
        Ok(Some((journal.about, done)))
    })
}

/// Refuses while a restore is stopped half-way: the item may be part one
/// version and part another.
pub(crate) fn require_none(repo: &Repo) -> Result<()> {
    let git_dir = crate::git::Git::repo(repo.root())?.args(["rev-parse", "--absolute-git-dir"]).run()?;
    if journal_exists(&path_from_bytes(git_dir.strip_suffix(b"\n").unwrap_or(&git_dir))) {
        return Err(Error::Changed("restoring an older version stopped half-way. Sync to finish it first".into()));
    }
    Ok(())
}

/// Ends the restore without `steps`, none of which was made: the journal
/// goes first, so a stop in between leaves at most a staged copy.
fn call_off(pull: &Pull, tree: &Worktree, steps: &[StoredStep]) -> Result<()> {
    Journal::remove(pull, tree)?;
    for (i, step) in steps.iter().enumerate() {
        tree.cancel(i, &step.operation)?;
    }
    tree.clear_slots()
}

fn roll_forward(pull: &Pull, tree: &Worktree, journal: &Journal, fresh: bool) -> Result<Done> {
    let unquote = |path: &String| {
        let raw = unquote_path(path).map(|raw| path_from_bytes(&raw));
        raw.ok_or_else(|| Error::Invalid(format!("the item restore's journal has an invalid path {path}")))
    };
    let mut steps =
        journal.steps.iter().enumerate().map(|(i, s)| Ok((i, unquote(&s.path)?, s))).collect::<Result<Vec<_>>>()?;
    // As pull goes: removals first, deepest first, so a file can make way
    // for a directory. A skill's `.sk1ll-id` sorts before its `SKILL.md`, so
    // an item never appears without its Item ID.
    steps.sort_by(|(_, a, x), (_, b, y)| {
        y.removes.cmp(&x.removes).then_with(|| if x.removes { b.cmp(a) } else { a.cmp(b) })
    });
    let removed: Vec<&Path> = steps.iter().filter(|(_, _, s)| s.removes).map(|(_, p, _)| p.as_path()).collect();
    let (mut done, mut wrote, mut pruned, mut left) = (Done::default(), false, false, Vec::new());
    for (i, path, step) in &steps {
        if !step.removes && !pruned {
            tree.prune(removed.iter().copied());
            pruned = true;
        }
        crate::failpoint!(ItemRestoreFile, &pull.root.join(path));
        let outcome = match tree.completed(*i, &step.operation)? {
            Some(outcome) => outcome,
            None => tree.apply(*i, path, &tree.read(path)?, &step.operation)?,
        };
        match outcome {
            Outcome::Done(displaced) => {
                wrote = true;
                if let Operation::Remove { recovery } | Operation::Replace { recovery, .. } = &step.operation
                    && (step.uncommitted || displaced.is_some())
                {
                    done.recovered.push(recovery.clone());
                }
            }
            Outcome::Changed if fresh && !wrote => {
                call_off(pull, tree, &journal.steps)?;
                return Err(changed(std::slice::from_ref(path)));
            }
            Outcome::Changed => {
                left.push((*i, &step.operation));
                done.changed.push(path.strip_prefix(&pull.prefix).unwrap_or(path).to_path_buf());
            }
        }
    }
    if !pruned {
        tree.prune(removed.iter().copied());
    }
    crate::failpoint!(ItemRestoreIndex, pull.repo);
    if let Some(head) = rev(pull.git(), "HEAD")? {
        let index = pull.index()?;
        let mut stale = Vec::new();
        for (path, was) in &journal.index {
            let path = unquote(path)?;
            // Recovery has neither of these.
            let alone = done.changed.iter().any(|left| pull.prefix.join(left) == path);
            if alone || staging(index.get(&path)) != *was {
                continue;
            }
            let staged = index.get(&path).map(Vec::as_slice).unwrap_or_default();
            if !staged_as(staged, pull.entry_at(&head, &path)?.as_ref()) {
                stale.push(path);
            }
        }
        if !stale.is_empty() {
            pull.git().literal().args(["reset", "--quiet", &head, "--"]).args(&stale).run()?;
        }
    }
    crate::failpoint!(ItemRestoreDone, pull.repo);
    Journal::remove(pull, tree)?;
    for (i, operation) in left {
        tree.cancel(i, operation)?;
    }
    tree.clear_slots()?;
    Ok(done)
}

fn changed(paths: &[PathBuf]) -> Error {
    let names: Vec<_> = paths.iter().map(|p| p.display().to_string()).collect();
    Error::Changed(format!("{} changed since you looked. Nothing was restored. Look again", names.join(", ")))
}
