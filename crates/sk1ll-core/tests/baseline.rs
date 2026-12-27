//! Starting from a Git remote (`sk1ll_core::git::plumbing`): adopting the
//! first Baseline into a repo without any, cloning, and naming the backup.
#![cfg(unix)]

mod common;

use common::{Scratch, git, read, write};
use sk1ll_core::failpoints::{self, Point};
use sk1ll_core::git::plumbing::*;
use sk1ll_core::{ItemRef, Repo, Result};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

/// A bare remote whose `main` holds one Baseline commit (`sk1ll.toml`).
fn remote(s: &Scratch) -> String {
    let seed = s.join("remote-seed");
    git(s.path(), &["init", "--quiet", "-b", "main", seed.to_str().unwrap()]);
    write(&seed.join("sk1ll.toml"), "");
    common::commit_all(&seed, "baseline");
    let bare = s.join("remote.git");
    git(s.path(), &["clone", "--quiet", "--bare", seed.to_str().unwrap(), bare.to_str().unwrap()]);
    bare.to_string_lossy().into_owned()
}

/// An unborn skills repo (`Repo::init`, nothing committed, `sk1ll.toml`
/// staged) whose origin has a first Baseline of `files`.
fn unborn(s: &Scratch, files: &[(&str, &str)]) -> PathBuf {
    let remote = s.join("empty.git");
    sk1ll_testkit::git::init_bare(&remote);
    let seed = s.join("seed");
    Repo::init(&seed).unwrap();
    for (rel, text) in files {
        write(&seed.join(rel), text);
    }
    common::commit_all(&seed, "first baseline");
    git(&seed, &["push", "--quiet", remote.to_str().unwrap(), "main"]);
    let clone = s.join("clone");
    Repo::init(&clone).unwrap();
    git(&clone, &["remote", "add", "origin", remote.to_str().unwrap()]);
    // Keep an index too, so a reset that rewrites it is caught.
    git(&clone, &["add", "sk1ll.toml"]);
    clone
}

fn fetched<T>(dir: &Path, adopt: fn(&Path, &str) -> Result<T>) -> Result<T> {
    Repo::open_git_only(dir)?.fetch()?;
    adopt(dir, &remote_head(dir)?.expect("the origin has commits"))
}

const OBSTRUCTIONS: [&str; 6] =
    ["ancestor-file", "ancestor-symlink", "target-file", "target-directory", "target-symlink", "dangling-symlink"];

/// Puts `obstruction` where the Baseline's `personal/pdf/SKILL.md` goes.
fn obstruct(obstruction: &str, clone: &Path, outside: &Path) {
    let (ancestor, target) = (clone.join("personal/pdf"), clone.join("personal/pdf/SKILL.md"));
    if !obstruction.starts_with("ancestor") {
        fs::create_dir_all(&ancestor).unwrap();
    }
    match obstruction {
        "ancestor-file" => write(&ancestor, "private"),
        "ancestor-symlink" => symlink(outside, &ancestor).unwrap(),
        "target-file" => write(&target, "private"),
        "target-directory" => write(&target.join("notes"), "private"),
        "target-symlink" => symlink(outside.join("notes"), &target).unwrap(),
        _ => symlink(outside.join("missing"), &target).unwrap(),
    }
}

fn assert_obstruction_kept(obstruction: &str, clone: &Path, outside: &Path) {
    let (ancestor, target) = (clone.join("personal/pdf"), clone.join("personal/pdf/SKILL.md"));
    match obstruction {
        "ancestor-file" => assert_eq!(read(&ancestor), "private"),
        "ancestor-symlink" => assert_eq!(fs::read_link(ancestor).unwrap(), outside),
        "target-file" => assert_eq!(read(&target), "private"),
        "target-directory" => assert_eq!(read(&target.join("notes")), "private"),
        _ => assert!(target.symlink_metadata().unwrap().is_symlink()),
    }
    assert_eq!(read(&outside.join("notes")), "outside notes");
    assert!(!outside.join("missing").exists() && !outside.join("SKILL.md").exists());
}

/// Whatever is in the way of the first Baseline, ignored or not, and
/// whether it was there before the preflight or appeared while the
/// Baseline was being published, blocks the adoption: HEAD stays unborn,
/// the index is untouched and the obstruction is left as it was.
#[test]
fn the_first_baseline_never_replaces_an_obstruction_present_or_appearing_later() {
    for appears_during_publish in [false, true] {
        for obstruction in OBSTRUCTIONS {
            for ignored in [false, true] {
                let case = format!("{obstruction}, ignored={ignored}, during publish={appears_during_publish}");
                let s = Scratch::new();
                let clone =
                    unborn(&s, &[("instructions/first.md", "published first"), ("personal/pdf/SKILL.md", "remote")]);
                let outside = s.join("outside");
                write(&outside.join("notes"), "outside notes");
                if ignored {
                    write(&clone.join(".git/info/exclude"), "personal/pdf\n");
                }
                let (head, index) = (fs::read(clone.join(".git/HEAD")).unwrap(), fs::read(clone.join(".git/index")));
                let _later = appears_during_publish.then(|| {
                    let (clone, outside) = (clone.clone(), outside.clone());
                    failpoints::once(Point::BaselinePublish, move |_| obstruct(obstruction, &clone, &outside))
                });
                if !appears_during_publish {
                    obstruct(obstruction, &clone, &outside);
                }
                let outcome = fetched(&clone, adopt_first_baseline).unwrap();
                assert!(
                    matches!(&outcome, FirstBaseline::Blocked { items, .. } if *items == [ItemRef::Skill("pdf".into())]),
                    "{case}"
                );
                assert_eq!(fs::read(clone.join(".git/HEAD")).unwrap(), head, "{case}");
                assert_eq!(fs::read(clone.join(".git/index")).unwrap(), index.unwrap(), "{case}");
                assert_eq!(rev(&clone, "HEAD").unwrap(), None, "{case}");
                // What was published before the obstruction appeared stays.
                assert_eq!(clone.join("instructions/first.md").exists(), appears_during_publish, "{case}");
                assert_obstruction_kept(obstruction, &clone, &outside);
            }
        }
    }
}

#[test]
fn an_unborn_repo_adopts_the_baseline_and_keeps_unrelated_drafts() {
    let s = Scratch::new();
    // NUL-delimited paths must survive whitespace, including newlines.
    let clone = unborn(&s, &[("personal/pdf/SKILL.md", "remote skill"), ("personal/pdf/a\nb", "attachment")]);
    write(&clone.join("notes"), "private notes");
    assert!(matches!(fetched(&clone, adopt_first_baseline).unwrap(), FirstBaseline::Adopted(_)));
    assert_eq!(read(&clone.join("personal/pdf/SKILL.md")), "remote skill");
    assert_eq!(read(&clone.join("personal/pdf/a\nb")), "attachment");
    assert_eq!(read(&clone.join("notes")), "private notes");
}

#[test]
fn a_lone_init_commit_gives_way_to_an_unrelated_first_baseline_only() {
    let s = Scratch::new();
    let remote = remote(&s);
    let repo = s.join("repo");
    Repo::init_committed(&repo).unwrap();
    git(&repo, &["remote", "add", "origin", &remote]);
    let baseline = git(&repo, &["ls-remote", &remote, "refs/heads/main"]);
    assert!(matches!(fetched(&repo, adopt_first_baseline_over_init).unwrap(), Some(FirstBaseline::Adopted(b))
        if baseline.starts_with(&b)));
    assert_eq!(rev(&repo, "HEAD").unwrap(), rev(&repo, "origin/main").unwrap());
    assert!(rev(&repo, "HEAD^").unwrap().is_none());

    // Sharing history with the remote, or holding more than the starter
    // files, is an ordinary pull.
    let shared = s.join("shared");
    git(s.path(), &["clone", "--quiet", repo.to_str().unwrap(), shared.to_str().unwrap()]);
    assert!(fetched(&shared, adopt_first_baseline_over_init).unwrap().is_none());
    let other = s.join("other");
    Repo::init_committed(&other).unwrap();
    write(&other.join("instructions/git.md"), "mine");
    git(&other, &["add", "-A"]);
    git(&other, &["commit", "--quiet", "--amend", "-m", "mine"]);
    git(&other, &["remote", "add", "origin", &remote]);
    assert!(fetched(&other, adopt_first_baseline_over_init).unwrap().is_none());
    assert!(rev(&other, "HEAD").unwrap().is_some());
}

/// Cloning checks everything out, on `main`; an empty source gives a new
/// repo that has it as its backup. Nothing that exists is ever replaced, and
/// what isn't a skills repo any Machine could use leaves nothing behind.
#[test]
fn a_clone_is_complete_or_absent_and_replaces_nothing() {
    let s = Scratch::new();
    let source = remote(&s);
    let dir = s.join("clone");
    clone(&dir, &source, true).unwrap();
    assert!(dir.join("sk1ll.toml").is_file());
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert_eq!(common::head_ref(&dir), "refs/heads/main");
    assert_eq!((backed_up(&dir).unwrap(), has_unpushed(&dir).unwrap()), (rev(&dir, "HEAD").unwrap(), false));
    assert!(clone(&dir, &source, true).unwrap_err().to_string().contains("not empty"));

    let seeded = s.join("seeded");
    fs::create_dir(&seeded).unwrap();
    clone(&seeded, &source, false).unwrap();
    assert!(!has_origin(&seeded).unwrap());
    assert_eq!(rev(&seeded, "HEAD").unwrap(), rev(&dir, "HEAD").unwrap());

    let empty = s.join("empty.git");
    sk1ll_testkit::git::init_bare(&empty);
    let new = s.join("new");
    clone(&new, empty.to_str().unwrap(), true).unwrap();
    assert!(rev(&new, "HEAD").unwrap().is_some() && has_unpushed(&new).unwrap());

    let odd = s.join("odd");
    git(s.path(), &["init", "--quiet", "-b", "main", odd.to_str().unwrap()]);
    write(&odd.join("sk1ll.toml"), "not toml [");
    common::commit_all(&odd, "odd");
    let refused = s.join("refused");
    assert!(clone(&refused, odd.to_str().unwrap(), true).unwrap_err().to_string().contains("no skills repo"));
    assert!(!refused.exists());
    for url in ["https://token@example.invalid/x", "https://me:pw@example.invalid/x"] {
        let error = clone(&refused, url, true).unwrap_err().to_string();
        assert!(error.contains("credential helper") && !error.contains("token@") && !error.contains("pw"), "{error}");
    }
}

/// The backup can be named, replaced and dropped; what was known of the last
/// one goes with it, and commits stay.
#[test]
fn replacing_the_backup_forgets_the_last_one() {
    let s = Scratch::new();
    let source = remote(&s);
    let dir = s.join("clone");
    clone(&dir, &source, true).unwrap();
    let head = rev(&dir, "HEAD").unwrap();
    let other = s.join("other.git");
    sk1ll_testkit::git::init_bare(&other);
    set_remote(&dir, other.to_str()).unwrap();
    assert_eq!((remote_head(&dir).unwrap(), backed_up(&dir).unwrap()), (None, None));
    assert!(has_unpushed(&dir).unwrap());
    set_remote(&dir, None).unwrap();
    assert!(!has_origin(&dir).unwrap() && !has_unpushed(&dir).unwrap());
    set_remote(&dir, None).unwrap();
    assert_eq!(rev(&dir, "HEAD").unwrap(), head);
}

/// A push goes where fetches come from: any configuration that sends it
/// elsewhere is found before one.
#[test]
fn a_clone_that_would_push_elsewhere_is_found() {
    let s = Scratch::new();
    let source = remote(&s);
    let elsewhere = s.join("elsewhere.git").to_string_lossy().into_owned();
    let push_instead = format!("url.{elsewhere}.pushInsteadOf");
    let instead = format!("url.{source}.insteadOf");
    for (i, (config, refused)) in [
        (None, false),
        (Some(("remote.origin.pushurl", elsewhere.as_str())), true),
        (Some(("remote.origin.url", elsewhere.as_str())), true),
        (Some((push_instead.as_str(), source.as_str())), true),
        // Rewrites fetches and pushes alike.
        (Some((instead.as_str(), "https://alias.example/")), false),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = s.join(format!("clone-{i}"));
        clone(&dir, &source, true).unwrap();
        if let Some((key, value)) = config {
            git(&dir, &["config", "--add", key, value]);
        }
        let checked = check_push_url(&dir);
        assert_eq!(checked.is_err(), refused, "{config:?}: {checked:?}");
        if let Err(e) = checked {
            assert!(e.to_string().contains("elsewhere.git"), "{e}");
        }
    }
}

/// A clone runs no filter driver, not even one git's configuration
/// names only for the clone's own git directory (`includeIf.gitdir`),
/// and a Baseline that writes a file through one is refused.
#[test]
fn a_clone_runs_no_filter_driver_a_conditional_include_names() {
    let s = Scratch::new();
    let seed = s.join("seed");
    git(s.path(), &["init", "--quiet", "-b", "main", seed.to_str().unwrap()]);
    write(&seed.join("sk1ll.toml"), "");
    write(&seed.join(".gitattributes"), "*.md filter=x\n");
    write(&seed.join("notes.md"), "notes\n");
    common::commit_all(&seed, "baseline");
    let remote = s.join("remote.git");
    git(s.path(), &["clone", "--quiet", "--bare", seed.to_str().unwrap(), remote.to_str().unwrap()]);
    let marker = s.join("ran");
    let filter = s.join("filter.gitconfig");
    let cmd = format!("touch '{}'; cat", marker.display());
    write(&filter, &format!("[filter \"x\"]\n\tsmudge = {cmd}\n\tclean = {cmd}\n"));
    // Applies to any git directory in the scratch directory: the clone's,
    // not the directory it is made from.
    let global = s.join("global.gitconfig");
    write(&global, &format!("[includeIf \"gitdir:{}/**\"]\n\tpath = {}\n", s.path().display(), filter.display()));
    let _env = failpoints::git_env(&[("GIT_CONFIG_GLOBAL", global.to_str().unwrap())]);
    let dir = s.join("clone");
    let error = clone(&dir, remote.to_str().unwrap(), true).unwrap_err().to_string();
    assert!(error.contains("notes.md") && error.contains("filter driver"), "{error}");
    assert!(!marker.exists(), "a filter driver ran");
    assert!(!dir.exists(), "a refused clone is not moved into place");
    // The include does name the driver where git checks out.
    let plain = s.join("plain");
    let out = std::process::Command::new("git")
        .args(["clone", "--quiet", remote.to_str().unwrap(), plain.to_str().unwrap()])
        .env("GIT_CONFIG_GLOBAL", &global)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(marker.exists(), "the test's driver is not configured as git reads it");
}
