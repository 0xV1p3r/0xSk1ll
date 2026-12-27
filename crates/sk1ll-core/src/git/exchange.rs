//! Handing committed history to a peer as a Git bundle, and taking one.
//! A bundle holds only what the offered tip reaches: no other branch, no
//! Draft, no recovery entry. What comes in lands behind a ref of the peer's
//! own; applying it is [`Repo::apply_incoming`](crate::Repo::apply_incoming)'s.

use std::path::Path;

use super::{Git, RepoGit, plumbing};
use crate::{Error, Result};

/// The name a tip travels under, on both sides.
const OFFER: &str = "refs/sk1ll/offer";

/// The ref that holds what peer `id` sent last.
pub fn peer_ref(id: &str) -> Result<String> {
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid(format!("`{id}` is no Machine identity")));
    }
    Ok(format!("refs/sk1ll/peers/{id}"))
}

/// The tip peer `id` sent last, if its objects are here.
pub fn peer_tip(root: &Path, id: &str) -> Result<Option<String>> {
    plumbing::rev(root, &peer_ref(id)?)
}

/// Every peer's tip, by the peer's identity.
pub fn peer_tips(root: &Path) -> Result<Vec<(String, String)>> {
    let refs =
        plumbing::run(root, &["for-each-ref", "--format=%(objectname) %(refname:lstrip=3)", "refs/sk1ll/peers/"])?;
    Ok(refs.lines().filter_map(|line| line.split_once(' ')).map(|(tip, id)| (id.into(), tip.into())).collect())
}

/// Forgets what peer `id` sent; commits only it holds go with git's next
/// cleanup.
pub fn forget_peer(root: &Path, id: &str) -> Result<()> {
    plumbing::run(root, &["update-ref", "-d", &peer_ref(id)?]).map(drop)
}

fn git(root: &Path) -> Result<Git> {
    Ok(RepoGit::open(root)?.git().env("GIT_TERMINAL_PROMPT", "0"))
}

/// A full commit id, as peers send them: never an option or another revision.
pub fn is_commit_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The option that makes `git init` take commits with ids like `tip`.
pub(super) fn object_format(tip: &str) -> &'static str {
    if tip.len() == 64 { "--object-format=sha256" } else { "--object-format=sha1" }
}

/// Whether the commit `id` is here.
pub fn has_commit(root: &Path, id: &str) -> Result<bool> {
    Ok(is_commit_id(id) && plumbing::rev(root, id)?.is_some())
}

/// A bundle of `tip`'s history at `file`, without what `have` reaches: those
/// commits the peer said it has. Ones unknown here are left out, and so
/// are ones `tip` doesn't build on.
pub fn create_bundle(root: &Path, tip: &str, have: &[String], file: &Path) -> Result<()> {
    if !has_commit(root, tip)? {
        return Err(Error::Invalid("the offered commit is not here".into()));
    }
    // A bundle names what it holds. The ref lives in a scratch repo that
    // borrows this one's objects, so offers to several peers don't meet.
    let objects = git(root)?.args(["rev-parse", "--path-format=absolute", "--git-path", "objects"]).text()?;
    let scratch = tempfile::tempdir().map_err(|e| Error::Invalid(format!("creating a scratch repo: {e}")))?;
    let isolated = || {
        Git::new(scratch.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &objects)
    };
    isolated().args(["init", "--quiet", "--bare", "--template=", object_format(tip)]).run()?;
    isolated().args(["update-ref", OFFER, tip]).run()?;
    let mut args = vec!["bundle".to_string(), "create".into(), "--quiet".into()];
    let mut bundle = isolated().args(args.drain(..)).arg(file).arg(OFFER);
    for commit in have {
        if commit != tip && has_commit(root, commit)? && plumbing::is_ancestor(root, commit, tip)? {
            bundle = bundle.arg(format!("^{commit}"));
        }
    }
    bundle.run()?;
    Ok(())
}

/// Takes the bundle `file` peer `id` sent for `tip`: the commits it builds on
/// must be here, it must hold exactly that tip, and git checks every object.
/// Then the peer's ref moves to `tip`. Neither `HEAD`, the index nor the
/// working tree changes, so it needs no engine lock.
pub fn take_bundle(root: &Path, id: &str, tip: &str, file: &Path) -> Result<()> {
    let reference = peer_ref(id)?;
    if !is_commit_id(tip) {
        return Err(Error::Invalid("the peer sent an invalid commit id".into()));
    }
    git(root)?.args(["bundle", "verify", "--quiet"]).arg(file).run()?;
    let heads = git(root)?.args(["bundle", "list-heads"]).arg(file).text()?;
    if heads != format!("{tip} {OFFER}") {
        return Err(Error::Invalid("the peer sent other commits than it announced".into()));
    }
    let args = ["-c", "fetch.fsckObjects=true", "-c", "core.hooksPath=/dev/null", "fetch", "--quiet", "--no-tags"];
    git(root)?
        .args(args)
        .args(["--no-write-fetch-head", "--no-recurse-submodules", "--no-auto-maintenance"])
        .arg(file)
        .arg(format!("+{OFFER}:{reference}"))
        .run()?;
    match plumbing::rev(root, &reference)? {
        Some(at) if at == tip => Ok(()),
        _ => Err(Error::Invalid("the peer's commits did not arrive whole".into())),
    }
}

/// Records that peer `id` has `tip`, a commit that is here already.
pub fn note_peer_tip(root: &Path, id: &str, tip: &str) -> Result<()> {
    if !has_commit(root, tip)? {
        return Err(Error::Invalid("that commit is not here".into()));
    }
    plumbing::run(root, &["update-ref", &peer_ref(id)?, tip]).map(drop)
}
