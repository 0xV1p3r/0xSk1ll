//! What a tree must pass to become the Baseline: a Machine can open it (its
//! `sk1ll.toml`, and its `sk1ll.lock` if it has one, are files that parse),
//! every item (personal skill, Rule, Import) has an Item ID of its own, it
//! holds no submodule, and no file goes through a git filter driver (the
//! skills repo supports neither, see [`crate::git::filtered_paths`]). A
//! commit checks its tree by these rules first, and an incoming commit is
//! checked before it is applied.

use std::collections::BTreeSet;
use std::path::Path;

use crate::git::{RepoGit, filtered_paths, split_paths};
use crate::item_id::{IdProblems, import_claims};
use crate::lock::{LOCK_FILE, Lockfile};
use crate::manifest::{MANIFEST_FILE, Manifest};
use crate::{Error, Result};

/// The files [`Metadata::of`] judges, at the top of the skills repo.
pub const METADATA_FILES: [&str; 2] = [MANIFEST_FILE, LOCK_FILE];

/// The mode of a submodule (a gitlink) in a tree.
pub const GITLINK: &str = "160000";

/// What a tree has at a path: nothing, a regular file's bytes, or why there
/// are none to read.
pub type TreeFile = Option<std::result::Result<Vec<u8>, String>>;

/// Why a Machine couldn't open a repo with these files; the default is that
/// it can.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    pub manifest: Option<String>,
    pub lock: Option<String>,
}

impl Metadata {
    /// Reads `sk1ll.toml` and `sk1ll.lock` as opening the repo does. Only
    /// the manifest has to be there.
    pub fn of(manifest: TreeFile, lock: TreeFile) -> Self {
        let regular = |file: &str, bytes: std::result::Result<Vec<u8>, String>| {
            bytes.map_err(|why| Error::Parse { path: file.into(), message: why })
        };
        let manifest = match manifest {
            None => Some(format!("{MANIFEST_FILE} is missing, and no Machine can open the repo without it")),
            Some(bytes) => regular(MANIFEST_FILE, bytes)
                .and_then(|bytes| Manifest::parse(&bytes, Path::new(MANIFEST_FILE)))
                .and_then(|manifest| import_claims(&manifest))
                .err()
                .map(|e| format!("no Machine can read {MANIFEST_FILE}: {e}")),
        };
        let lock = lock.and_then(|bytes| {
            regular(LOCK_FILE, bytes)
                .and_then(|bytes| Lockfile::parse(&bytes, Path::new(LOCK_FILE)))
                .err()
                .map(|e| format!("no Machine can read {LOCK_FILE}: {e}"))
        });
        Self { manifest, lock }
    }
}

/// The submodules in a tree listed with `ls-tree -r -z`.
fn submodules(listing: &[u8]) -> Vec<String> {
    let gitlink = |row: &[u8]| {
        let tab = row.iter().position(|b| *b == b'\t')?;
        row.starts_with(GITLINK.as_bytes()).then(|| String::from_utf8_lossy(&row[tab + 1..]).into_owned())
    };
    listing.split(|b| *b == 0).filter_map(gitlink).collect()
}

/// Up to five of `paths`, for messages.
fn name_paths(paths: &[String]) -> String {
    let mut named = paths.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
    if paths.len() > 5 {
        named.push_str(&format!(" and {} more", paths.len() - 5));
    }
    named
}

/// Why a tree can't be the Baseline:
/// what is wrong with its `metadata`, its `submodules`, `ids`, from
/// [`crate::item_id::ItemInventory::id_problems`], and the files a filter
/// driver would write (`filtered`). `None`: it can. Without a manifest to
/// read, the Imports' Item IDs are unknown, so `ids` are left for when it is
/// repaired.
fn refusal(
    metadata: &Metadata,
    submodules: &[String],
    ids: Option<&IdProblems>,
    filtered: &[String],
) -> Option<String> {
    let mut reasons: Vec<String> = metadata.manifest.iter().chain(&metadata.lock).cloned().collect();
    if !submodules.is_empty() {
        reasons.push(format!(
            "submodules aren't supported in a skills repo, and no Machine can pull one: remove {}",
            name_paths(submodules)
        ));
    }
    if let Some(ids) = ids.filter(|_| metadata.manifest.is_none()) {
        reasons.push(ids.to_string());
    }
    if !filtered.is_empty() {
        let named = name_paths(filtered);
        reasons.push(format!(
            "the skills repo uses a git filter driver (e.g. Git LFS) on {named}; sk1ll doesn't support filter drivers \
             in the skills repo — remove `filter=` from .gitattributes"
        ));
    }
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

/// [`refusal`] for the tree (or commit) `tree` of the repo at `root`, read
/// with its own `.gitattributes` and no driver configured. Items without an Item ID count only where `missing`
/// says so, given the item and where its claim is (see
/// [`IdProblems::retain_missing`]): a commit answers for what it commits,
/// and the Baseline under it has its IDs.
pub fn check_tree(
    root: &Path,
    tree: &str,
    missing: impl Fn(&crate::ItemRef, Option<&str>) -> bool,
) -> Result<Option<String>> {
    let git = RepoGit::with_env(root, &[("GIT_OPTIONAL_LOCKS".into(), "0".into())])?;
    // The skills repo may be a subdirectory of the worktree `tree` is of.
    let skills = git.git().args(["rev-parse", "--verify", "--end-of-options", &format!("{tree}:./")]).text()?;
    let listed = git.git().args(["ls-tree", "-r", "-z", "--name-only", "--full-tree", &skills]).run()?;
    let paths: Vec<String> = split_paths(&listed).map(|p| p.to_string_lossy().into_owned()).collect();
    let [manifest, lock] = METADATA_FILES.map(|file| tree_file(&git, &skills, file));
    let metadata = Metadata::of(manifest?, lock?);
    let ids = crate::item_id::committed_inventory(root, &skills, &paths);
    let submodules = submodules(&git.git().args(["ls-tree", "-r", "-z", "--full-tree", tree]).run()?);
    let whole = git.git().args(["ls-tree", "-r", "-z", "--name-only", "--full-tree", tree]).run()?;
    let filtered = if whole.is_empty() { Vec::new() } else { tree_filtered(&git, tree, whole)? };
    let ids = ids.id_problems().and_then(|problems| problems.retain_missing(missing));
    Ok(refusal(&metadata, &submodules, ids.as_ref(), &filtered))
}

/// Why no Machine could open the repo at the commit (or tree) `tree` of the
/// repo at `root`; `None`: it can.
pub fn check_metadata(root: &Path, tree: &str) -> Result<Option<String>> {
    let git = RepoGit::with_env(root, &[("GIT_OPTIONAL_LOCKS".into(), "0".into())])?;
    let skills = git.git().args(["rev-parse", "--verify", "--end-of-options", &format!("{tree}:./")]).text()?;
    let [manifest, lock] = METADATA_FILES.map(|file| tree_file(&git, &skills, file));
    Ok(refusal(&Metadata::of(manifest?, lock?), &[], None, &[]))
}

/// What the tree `skills` has at `file`, one of its top-level names.
fn tree_file(git: &RepoGit, skills: &str, file: &str) -> Result<TreeFile> {
    let row = git.git().args(["ls-tree", "-z", "--full-tree", skills, "--", file]).run()?;
    Ok(match regular_blob(&row) {
        None => None,
        Some(Ok(oid)) => Some(Ok(git.git().args(["cat-file", "blob", &oid]).run()?)),
        Some(Err(why)) => Some(Err(why)),
    })
}

/// The blob of the file `ls-tree -z` lists as its one row: `None` if it
/// lists nothing, an error if it isn't a regular file.
fn regular_blob(row: &[u8]) -> Option<std::result::Result<String, String>> {
    let row = String::from_utf8_lossy(row.split(|b| *b == 0).next().filter(|row| !row.is_empty())?).into_owned();
    let mut fields = row.split_whitespace();
    Some(match (fields.next(), fields.nth(1)) {
        (Some("100644" | "100755"), Some(oid)) => Ok(oid.to_string()),
        _ => Err("expected a regular file".into()),
    })
}

/// The files of `tree` (listed `-z` in `paths`) its own `.gitattributes`
/// give a filter driver, read in a bare repo of
/// its own that borrows this one's objects, so neither `info/attributes`
/// nor any configuration of this repo or user counts.
fn tree_filtered(git: &RepoGit, tree: &str, paths: Vec<u8>) -> Result<Vec<String>> {
    let objects = git.git().args(["rev-parse", "--path-format=absolute", "--git-path", "objects"]).text()?;
    let tree = git.git().args(["rev-parse", "--verify", "--end-of-options", &format!("{tree}^{{tree}}")]).text()?;
    let bare = tempfile::tempdir().map_err(|e| Error::Invalid(format!("creating a scratch repo: {e}")))?;
    let isolated = |args: &[&str]| {
        crate::git::Git::new(bare.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &objects)
            .args(args)
    };
    isolated(&["init", "--quiet", "--bare", "--template="]).run()?;
    let source = format!("--source={tree}");
    let out = isolated(&["check-attr", &source, "-z", "--stdin", "filter"]).stdin(paths).run()?;
    Ok(filtered_paths(&out, &BTreeSet::new()).iter().map(|p| p.to_string_lossy().into_owned()).collect())
}
