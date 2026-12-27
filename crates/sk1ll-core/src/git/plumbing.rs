//! Git plumbing beyond [`crate::Repo`]: reading refs, ancestry, what the
//! Git backup lacks, and setting up a clone. Never prompts.
//!
//! Every command, clone included, runs through [`super::Git`], so it
//! has the same execution deadline as core's own git calls
//! (`SK1LL_GIT_TIMEOUT` / `SK1LL_GIT_LOCAL_TIMEOUT`): a remote that accepts the
//! connection and then never answers can't hold the daemon forever.
//!
//! No URL here carries credentials (git authenticates through its
//! environment, see [`super::config_env`]), and error messages are redacted
//! all the same ([`crate::redact`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Output;

use super::{Git, RepoGit};
use crate::draft::{REMOTE, REPO_BRANCH};
use crate::redact::redact;
use crate::{Error, IoExt, ItemRef, Repo, Result};

type Env<'a> = &'a [(String, String)];

/// Every command here runs on the skills repo (or its clone being made),
/// so it is built by [`RepoGit`]: with each filter driver git's
/// configuration for `dir` names turned off.
fn command(dir: &Path, args: &[&str], env: Env) -> Result<Git> {
    Ok(RepoGit::with_env(dir, env).map_err(redacted)?.git().env("GIT_TERMINAL_PROMPT", "0").args(args))
}

/// A core error with the URL-ish parts redacted: a git one's arguments and
/// output, any other's message (kept as it is when there is nothing to
/// redact in it).
fn redacted(e: Error) -> Error {
    match e {
        Error::Git { args, stderr } => Error::Git { args: redact(&args), stderr: redact(&stderr) },
        e => {
            let message = e.to_string();
            let clean = redact(&message);
            if clean == message { e } else { Error::Invalid(clean) }
        }
    }
}

fn output(dir: &Path, args: &[&str], env: Env) -> Result<Output> {
    command(dir, args, env)?.output().map_err(redacted)
}

fn failed(args: &[&str], out: &Output) -> Error {
    Error::Git { args: redact(&args.join(" ")), stderr: redact(String::from_utf8_lossy(&out.stderr).trim()) }
}

/// Diff two text snapshots using Git's unified diff, without touching the repo.
pub fn diff_text(before: Option<&str>, after: &str) -> Result<String> {
    if before == Some(after) {
        return Ok(String::new());
    }
    let scratch = temp_dir()?;
    let old = if let Some(before) = before {
        let path = scratch.path().join("on-disk");
        std::fs::write(&path, before).at(path)?;
        "on-disk"
    } else {
        "/dev/null"
    };
    let next = scratch.path().join("next-sync");
    std::fs::write(&next, after).at(next)?;
    let args = ["diff", "--no-index", "--no-color", "--no-ext-diff", "--no-textconv", "--text", "--", old, "next-sync"];
    let out = output(scratch.path(), &args, &[])?;
    if !matches!(out.status.code(), Some(0 | 1)) {
        return Err(failed(&args, &out));
    }
    String::from_utf8(out.stdout).map_err(|_| Error::Invalid("`git diff` printed text that is not UTF-8".into()))
}

/// A scratch directory in the system's temporary directory.
fn temp_dir() -> Result<tempfile::TempDir> {
    tempfile::tempdir().at(std::env::temp_dir())
}

/// `git diff --no-index` of two paths outside any repo, without external
/// diff drivers or textconv: exit status 1 means they differ.
pub fn diff_no_index(left: &Path, right: &Path) -> std::io::Result<Output> {
    std::process::Command::new("git")
        .args(["diff", "--no-index", "--no-ext-diff", "--no-textconv", "--"])
        .arg(left)
        .arg(right)
        .output()
}

/// Runs git; non-zero is an error. Returns trimmed stdout.
pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    run_env(dir, args, &[])
}

fn run_env(dir: &Path, args: &[&str], env: Env) -> Result<String> {
    let out = output(dir, args, env)?;
    if !out.status.success() {
        return Err(failed(args, &out));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Runs git; `None` on a non-zero exit.
fn try_run(dir: &Path, args: &[&str]) -> Result<Option<String>> {
    let out = output(dir, args, &[])?;
    Ok(out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()))
}

pub fn rev(dir: &Path, name: &str) -> Result<Option<String>> {
    try_run(dir, &["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")])
}

pub fn branch(dir: &Path) -> Result<Option<String>> {
    try_run(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
}

/// `refs/remotes/origin/main`: the Git backup's tip as last fetched or pushed.
pub fn remote_head(dir: &Path) -> Result<Option<String>> {
    rev(dir, &format!("refs/remotes/{REMOTE}/{REPO_BRANCH}"))
}

pub fn is_ancestor(dir: &Path, a: &str, b: &str) -> Result<bool> {
    Ok(output(dir, &["merge-base", "--is-ancestor", a, b], &[])?.status.success())
}

/// The Baseline: this Machine's committed tip, `HEAD` (ADR 0011).
pub fn baseline(dir: &Path) -> Result<Option<String>> {
    rev(dir, "HEAD")
}

/// The newest commit of `HEAD`'s history the Git backup had when last
/// fetched or pushed.
pub fn backed_up(dir: &Path) -> Result<Option<String>> {
    let (Some(remote), Some(head)) = (remote_head(dir)?, rev(dir, "HEAD")?) else {
        return Ok(None);
    };
    try_run(dir, &["merge-base", &head, &remote])
}

/// Whether `HEAD` has commits the Git backup doesn't; never without one.
pub fn has_unpushed(dir: &Path) -> Result<bool> {
    let Some(head) = rev(dir, "HEAD")? else {
        return Ok(false);
    };
    match remote_head(dir)? {
        Some(remote) => Ok(!is_ancestor(dir, &head, &remote)?),
        None => has_origin(dir),
    }
}

/// Items touched by commits in `HEAD` that the Git backup doesn't have.
pub fn unpushed_items(dir: &Path) -> Result<Vec<ItemRef>> {
    if !has_unpushed(dir)? {
        return Ok(Vec::new());
    }
    let range = match remote_head(dir)? {
        Some(remote) => format!("{remote}..HEAD"),
        None => "HEAD".to_string(),
    };
    let args = ["log", "--format=", "--name-only", "--no-renames", "-z", &range, "--"];
    let out = output(dir, &args, &[])?;
    if !out.status.success() {
        return Err(failed(&args, &out));
    }
    let items: BTreeSet<ItemRef> = out
        .stdout
        .split(|b| *b == 0)
        .map(|p| String::from_utf8_lossy(p).trim_matches('\n').to_string())
        .filter(|p| !p.is_empty())
        .map(|p| ItemRef::for_path(Path::new(&p)))
        .collect();
    Ok(items.into_iter().collect())
}

/// The first baseline can clash with files even though HEAD is unborn.
pub enum FirstBaseline {
    Adopted(String),
    Blocked { baseline: String, items: Vec<ItemRef> },
}

/// Takes `incoming`, fetched already, as the first commit of a repo without
/// any, keeping the generated init files as draft. Every checkout destination
/// is checked before HEAD or the index moves. Ignored files and symlinks are
/// checked directly on disk too.
pub fn adopt_first_baseline(dir: &Path, incoming: &str) -> Result<FirstBaseline> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let remote = incoming.to_string();
    let args = ["ls-tree", "-rz", &remote];
    let tree = output(dir, &args, &[])?;
    if !tree.status.success() {
        return Err(failed(&args, &tree));
    }
    // `init` made core's starter files.
    // Keep those untouched; any other existing target belongs to the user.
    let template = temp_dir()?;
    Repo::init(template.path())?;
    let mut missing = Vec::new();
    let mut blocked = BTreeSet::new();
    for entry in tree.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let tab =
            entry.iter().position(|b| *b == b'\t').ok_or_else(|| Error::Invalid("invalid ls-tree entry".into()))?;
        let fields = std::str::from_utf8(&entry[..tab])
            .map_err(|_| Error::Invalid("invalid ls-tree entry".into()))?
            .split_whitespace()
            .collect::<Vec<_>>();
        let path = Path::new(OsStr::from_bytes(&entry[tab + 1..]));
        let mut destination = dir.to_path_buf();
        let mut obstructed = false;
        for component in path.components() {
            destination.push(component);
            match destination.symlink_metadata() {
                Ok(meta) if destination != dir.join(path) => {
                    if !meta.is_dir() {
                        obstructed = true;
                        break;
                    }
                }
                Ok(meta) => {
                    let starter = template.path().join(path);
                    if !meta.is_file()
                        || !starter.is_file()
                        || std::fs::read(&destination).at(&destination)? != std::fs::read(&starter).at(&starter)?
                    {
                        obstructed = true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).at(destination),
            }
        }
        if obstructed {
            blocked.insert(ItemRef::for_path(path));
        } else if destination.symlink_metadata().is_err() {
            missing.push((path.to_path_buf(), fields[0].to_string(), fields[2].to_string()));
        }
    }
    if !blocked.is_empty() {
        return Ok(FirstBaseline::Blocked { baseline: remote, items: blocked.into_iter().collect() });
    }
    crate::failpoint!(BaselinePublish, dir);
    let directory = crate::placement::Directory::open(dir, false).at(dir)?;
    for (path, mode, oid) in missing {
        let blob = output(dir, &["cat-file", "blob", &oid], &[])?;
        if !blob.status.success() {
            return Err(failed(&["cat-file", "blob", &oid], &blob));
        }
        let published = match mode.as_str() {
            "100644" | "100755" => directory.create_file(&path, &blob.stdout, mode == "100755"),
            "120000" => directory.create_symlink(&path, OsStr::from_bytes(&blob.stdout)),
            _ => Err(std::io::Error::other("unsupported baseline file mode")),
        };
        if published.is_err() {
            blocked.insert(ItemRef::for_path(&path));
        }
    }
    if !blocked.is_empty() {
        // Keep earlier, exclusively published files. Removing them could lose
        // an edit made after publication. HEAD and index remain unborn.
        return Ok(FirstBaseline::Blocked { baseline: remote, items: blocked.into_iter().collect() });
    }
    // Git only writes metadata, after every working-tree publication succeeds.
    set_harness_review(dir, true)?;
    run(dir, &["symbolic-ref", "HEAD", &format!("refs/heads/{REPO_BRANCH}")])?;
    run_env(dir, &["reset", "--quiet", "--mixed", &remote], &[])?;
    Ok(FirstBaseline::Adopted(remote))
}

/// A repo holding only the commit `init_committed` makes takes a first
/// baseline of unrelated history as an unborn init would: that commit is
/// dropped, so the starter files are draft again, and the baseline adopted.
/// Unless it is adopted, the commit is restored. `None` when this doesn't apply.
pub fn adopt_first_baseline_over_init(dir: &Path, incoming: &str) -> Result<Option<FirstBaseline>> {
    let Some(head) = rev(dir, "HEAD")? else { return Ok(None) };
    if branch(dir)?.as_deref() != Some(REPO_BRANCH) || rev(dir, "HEAD^")?.is_some() {
        return Ok(None);
    }
    let template = temp_dir()?;
    Repo::init(template.path())?;
    run(template.path(), &["add", "--all"])?;
    if run(template.path(), &["write-tree"])? != run(dir, &["rev-parse", "HEAD^{tree}"])? {
        return Ok(None);
    }
    if try_run(dir, &["merge-base", &head, incoming])?.is_some() {
        return Ok(None);
    }
    let branch = format!("refs/heads/{REPO_BRANCH}");
    run(dir, &["update-ref", "-d", &branch, &head])?;
    let adopted = adopt_first_baseline(dir, incoming);
    if !matches!(adopted, Ok(FirstBaseline::Adopted(_))) {
        // Files published before a block stay as draft, as for an unborn init.
        run(dir, &["update-ref", &branch, &head, ""])?;
    }
    adopted.map(Some)
}

/// Clones `source` (a URL, a path or a bundle) to `dir`, which must be
/// missing or an empty directory: a skills repo is never replaced. A source
/// without any commits gives a new repo instead, with its starter files
/// committed. With `keep_remote`, `source` stays as [`REMOTE`], the Git
/// backup; credentials in it are refused, git has helpers for them.
pub fn clone(dir: &Path, source: &str, keep_remote: bool) -> Result<()> {
    if has_credentials(source) {
        return Err(credentials_in_url());
    }
    require_vacant(dir)?;
    let stage = clone_stage(dir)?;
    let target = stage.path().join("repo");
    let clone = ["clone", "--quiet", "--no-checkout", "--origin", REMOTE, "--", source, &target.to_string_lossy()];
    run_env(stage.path(), &clone, &[])?;
    let branch = format!("refs/heads/{REPO_BRANCH}");
    match Repo::remote_tip_at(&target)? {
        Some(tip) => {
            run(&target, &["update-ref", &branch, &tip])?;
            run(&target, &["symbolic-ref", "HEAD", &branch])?;
            check_out_clone(&target)?;
            set_harness_review(&target, true)?;
            if let Some(reason) = crate::baseline_check::check_metadata(&target, "HEAD")? {
                return Err(Error::Invalid(format!("{} is no skills repo: {reason}", redact(source))));
            }
        }
        None => {
            std::fs::remove_dir_all(&target).at(&target)?;
            Repo::init_committed(&target)?;
            run(&target, &["remote", "add", REMOTE, source])?;
        }
    }
    if !keep_remote {
        run(&target, &["remote", "remove", REMOTE])?;
    }
    private_config(&target)?;
    place_clone(&target, dir)
}

/// Starts the repo at `dir` from the bundle `file` peer `id` sent for `tip`,
/// as [`clone`] does: never over anything that exists, complete once it is
/// there, and with its Harnesses to be reviewed. It has no backup.
pub fn seed(dir: &Path, id: &str, tip: &str, file: &Path) -> Result<()> {
    require_vacant(dir)?;
    let stage = clone_stage(dir)?;
    let target = stage.path().join("repo");
    let format = super::exchange::object_format(tip);
    run_env(stage.path(), &["init", "--quiet", format, "-b", REPO_BRANCH, &target.to_string_lossy()], &[])?;
    super::exchange::take_bundle(&target, id, tip, file)?;
    run(&target, &["update-ref", &format!("refs/heads/{REPO_BRANCH}"), tip])?;
    check_out_clone(&target)?;
    set_harness_review(&target, true)?;
    if let Some(reason) = crate::baseline_check::check_metadata(&target, "HEAD")? {
        return Err(Error::Invalid(format!("what the other Machine sent is no skills repo: {reason}")));
    }
    private_config(&target)?;
    place_clone(&target, dir)
}

/// The commits `HEAD`'s history starts with: two repos are one if they share
/// one. Empty before any commit.
pub fn roots(dir: &Path) -> Result<Vec<String>> {
    if rev(dir, "HEAD")?.is_none() {
        return Ok(Vec::new());
    }
    Ok(run(dir, &["rev-list", "--max-parents=0", "HEAD"])?.lines().map(String::from).collect())
}

fn require_vacant(dir: &Path) -> Result<()> {
    match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).at(dir),
        Ok(mut entries) => match entries.next() {
            Some(_) => Err(Error::Invalid(format!("{} is not empty; clone into a directory that is", dir.display()))),
            None => Ok(()),
        },
    }
}

/// A clone is made beside `dir` and moved into place once complete, so
/// nothing that runs meanwhile takes a half-made one for the repo.
fn clone_stage(dir: &Path) -> Result<tempfile::TempDir> {
    let parent: PathBuf = dir.parent().map(Path::to_path_buf).unwrap_or_else(|| ".".into());
    std::fs::create_dir_all(&parent).at(&parent)?;
    tempfile::Builder::new().prefix(".sk1ll-clone-").tempdir_in(&parent).at(&parent)
}

/// Moves a complete clone to `dir`: a rename replaces an empty directory
/// only, so anything that appeared there meanwhile stays.
fn place_clone(target: &Path, dir: &Path) -> Result<()> {
    std::fs::rename(target, dir).at(dir)
}

/// Makes `url` the Git backup of the repo at `dir`, in place of any other:
/// what was known of that one is forgotten. `None`: no backup.
pub fn set_remote(dir: &Path, url: Option<&str>) -> Result<()> {
    if url.is_some_and(has_credentials) {
        return Err(credentials_in_url());
    }
    if has_origin(dir)? {
        run(dir, &["remote", "remove", REMOTE])?;
    }
    if let Some(url) = url {
        run(dir, &["remote", "add", "--", REMOTE, url])?;
    }
    private_config(dir)
}

/// Set in the git config of a repo whose content came from elsewhere, until
/// the user has reviewed which Harnesses it goes into. It is there before the
/// repo is, so nothing is ever placed unreviewed.
const HARNESS_REVIEW: &str = "sk1ll.reviewHarnesses";

pub fn needs_harness_review(dir: &Path) -> Result<bool> {
    Ok(try_run(dir, &["config", "--local", "--type=bool", "--get", HARNESS_REVIEW])?.as_deref() == Some("true"))
}

pub fn set_harness_review(dir: &Path, needed: bool) -> Result<()> {
    match needed {
        true => run(dir, &["config", "--local", HARNESS_REVIEW, "true"]).map(drop),
        false => try_run(dir, &["config", "--local", "--unset-all", HARNESS_REVIEW]).map(drop),
    }
}

fn credentials_in_url() -> Error {
    Error::Invalid(
        "the URL carries a password or token, which would be stored in plain text; leave it out and let a git \
         credential helper or SSH authenticate"
            .into(),
    )
}

/// The Git backup's URL, for display.
pub fn remote_url(dir: &Path) -> Result<Option<String>> {
    Ok(try_run(dir, &["remote", "get-url", REMOTE])?.map(|url| redact(&url)))
}

/// Checks out a clone made with `--no-checkout`. Its filter drivers are
/// read from the clone itself, where git's configuration (a conditional
/// include on its `gitdir`, say) applies as it does for the checkout, and
/// turned off for it; a Baseline that writes a file through one is refused,
/// as a pull refuses it (see [`crate::git::driver_paths`]).
fn check_out_clone(dir: &Path) -> Result<()> {
    let repo = RepoGit::with_env(dir, &[]).map_err(redacted)?;
    let listed = repo.git().args(["ls-tree", "-r", "-z", "--name-only", "HEAD"]).run().map_err(redacted)?;
    let paths: Vec<PathBuf> = crate::git::split_paths(&listed).collect();
    let paths: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let filtered = crate::git::driver_paths(repo.git(), Some("HEAD"), &paths, repo.drivers()).map_err(redacted)?;
    if !filtered.is_empty() {
        let names: Vec<String> = filtered.iter().map(|p| p.display().to_string()).collect();
        return Err(Error::Invalid(format!(
            "the repo writes {} through a git filter driver (`filter` in .gitattributes), which the \
             skills repo doesn't support; remove it from .gitattributes there",
            names.join(", ")
        )));
    }
    repo.git().args(["reset", "--quiet", "--hard", "HEAD"]).run().map_err(redacted)?;
    Ok(())
}

fn private_config(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(".git").join("config");
    if path.is_file() {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).at(&path)?;
    }
    Ok(())
}

/// Whether this repo defines its own origin remote.
pub fn has_origin(dir: &Path) -> Result<bool> {
    Ok(try_run(dir, &["remote", "get-url", "origin"])?.is_some())
}

/// Fails unless a push to origin goes where a fetch from it comes from, and
/// nowhere else: a push URL (`remote.origin.pushurl`), a second URL or a
/// `url.<base>.pushInsteadOf` rule would send commits elsewhere while they
/// count as backed up.
pub fn check_push_url(dir: &Path) -> Result<()> {
    let fetch = run(dir, &["remote", "get-url", REMOTE])?;
    let push = run(dir, &["remote", "get-url", "--push", "--all", REMOTE])?;
    if push.lines().eq([fetch.as_str()]) {
        return Ok(());
    }
    let push: Vec<String> = push.lines().map(without_credentials).collect();
    Err(Error::Invalid(format!(
        "nothing was pushed: git would push {} to {}, not only to the backup it fetches from ({}); remove `remote.{REMOTE}.pushurl`, \
         any second URL of `{REMOTE}` and any `url.<base>.pushInsteadOf` rule for it from git's configuration",
        dir.display(),
        push.join(", "),
        without_credentials(&fetch)
    )))
}

/// `url` without `user:password@`, for messages.
pub fn without_credentials(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
            let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
            let path = path.trim_end_matches('/');
            if path.is_empty() { format!("{scheme}://{host}") } else { format!("{scheme}://{host}/{path}") }
        }
        None => url.trim_end_matches('/').to_string(),
    }
}

/// Whether `url` carries a secret: `user:password@`, or a lone user (often
/// a token) over HTTP. The user of an SSH URL is none.
pub fn has_credentials(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let host = rest.split('/').next().unwrap_or_default();
    host.rsplit_once('@').is_some_and(|(user, _)| user.contains(':') || scheme.starts_with("http"))
}

/// The canonical git directory of the repo at `root`, `None` while it is no
/// git repo (yet).
pub fn absolute_git_dir(root: &Path) -> Option<PathBuf> {
    let out = RepoGit::open(root)
        .ok()?
        .git()
        .args(["rev-parse", "--absolute-git-dir"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let text = String::from_utf8(out.stdout).ok()?;
    Path::new(text.trim_end_matches('\n')).canonicalize().ok()
}
