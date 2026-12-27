//! Histories that went apart (`Repo::preview_merge`, `confirm_merge`), and
//! handing committed history between repos without a shared remote
//! (`sk1ll_core::git::exchange`).
#![cfg(unix)]

mod common;

use std::collections::BTreeMap;
use std::fs;

use common::*;
use sk1ll_core::draft::{MergePreview, PullOutcome, Relation, Settlement};
use sk1ll_core::failpoints::{self, Action, Point};
use sk1ll_core::git::{exchange, plumbing};
use sk1ll_core::{EngineLock, Repo, Result};

/// `a` and `b` both changed `pdf`'s `SKILL.md`; `a` also changed the rule
/// `git`, and `b` the rule `style`. Each committed; `b` has `a`'s commits.
fn diverged(f: &Clones) -> String {
    let b = f.b();
    write(&f.a.join("instructions/git.md"), "a's rule\n");
    f.a().commit(&[item("rule:git")], "a rule", None).unwrap();
    let theirs = f.publish("personal/pdf/SKILL.md", "a's edit\n", "skill:pdf", "a edits pdf");
    // The same Item ID, so only the text overlaps.
    let id = fs::read(f.a.join("personal/pdf/.sk1ll-id")).unwrap();
    fs::write(f.b.join("personal/pdf/.sk1ll-id"), id).unwrap();
    write(&f.b.join("personal/pdf/SKILL.md"), "b's edit\n");
    write(&f.b.join("instructions/style.md"), "b's style\n");
    b.commit(&[item("skill:pdf"), item("rule:style")], "b edits", None).unwrap();
    b.fetch().unwrap();
    theirs
}

fn confirm(repo: &Repo, preview: &MergePreview, settled: &[(&str, Settlement)]) -> Result<PullOutcome> {
    let settled: BTreeMap<_, _> = settled.iter().map(|(p, s)| (p.to_string(), s.clone())).collect();
    let lock = EngineLock::acquire(repo.root())?;
    repo.confirm_merge(&lock, &preview.ours, &preview.theirs, &settled, "merge", None)
}

const SKILL: &str = "personal/pdf/SKILL.md";

/// The preview changes nothing and shows both sides; the merge needs every
/// overlap settled, has both tips as parents, and carries the Draft. The
/// other side then only fast-forwards.
#[test]
fn a_divergence_is_previewed_settled_and_then_the_same_on_both_sides() {
    for (settlement, expected) in [
        (Settlement::Ours, "b's edit\n"),
        (Settlement::Theirs, "a's edit\n"),
        (Settlement::Content { text: "both edits\n".into() }, "both edits\n"),
    ] {
        let f = Clones::new();
        let theirs = diverged(&f);
        let b = f.b();
        write(&f.b.join("imported/web/SKILL.md"), "b's draft\n");
        let before = snapshot(&f.b);
        assert_eq!(pull(&b).unwrap(), PullOutcome::Diverged { incoming: theirs.clone() });
        let preview = b.preview_merge(&theirs).unwrap();
        assert_eq!(snapshot(&f.b), before);
        let subjects = |commits: &[sk1ll_core::draft::CommitInfo]| -> Vec<String> {
            commits.iter().map(|c| c.subject.clone()).collect()
        };
        assert_eq!(subjects(&preview.our_commits), ["b edits"]);
        assert_eq!(subjects(&preview.their_commits), ["a edits pdf", "a rule"]);
        assert_eq!(preview.their_commits[0].items, [item("skill:pdf")]);
        assert_eq!(preview.incoming, [item("skill:pdf"), item("rule:git")]);
        assert_eq!(preview.draft_clashes, []);
        let [overlap] = &preview.overlaps[..] else { panic!("{:?}", preview.overlaps) };
        assert_eq!((overlap.path.as_str(), &overlap.item, overlap.binary), (SKILL, &item("skill:pdf"), false));
        assert_eq!((overlap.ours.as_deref(), overlap.theirs.as_deref()), (Some("b's edit\n"), Some("a's edit\n")));
        let merged = overlap.merged.clone().unwrap();
        assert!(merged.contains("<<<<<<< ") && merged.contains(">>>>>>> "), "{merged}");

        assert!(invalid(confirm(&b, &preview, &[])).contains("settle each of them first"));
        let marked = Settlement::Content { text: merged };
        assert!(invalid(confirm(&b, &preview, &[(SKILL, marked)])).contains("conflict markers"));
        let extra = [(SKILL, settlement.clone()), ("instructions/git.md", Settlement::Ours)];
        assert!(invalid(confirm(&b, &preview, &extra)).contains("nothing to settle"));
        assert_eq!(snapshot(&f.b), before);

        let outcome = confirm(&b, &preview, &[(SKILL, settlement)]).unwrap();
        assert!(matches!(outcome, PullOutcome::Updated { .. }), "{outcome:?}");
        assert_eq!(git(&f.b, &["rev-parse", "HEAD^1", "HEAD^2"]), format!("{}\n{theirs}", preview.ours));
        assert_eq!(read(&f.b.join(SKILL)), expected);
        assert_eq!(read(&f.b.join("instructions/git.md")), read(&f.a.join("instructions/git.md")));
        assert!(read(&f.b.join("instructions/style.md")).ends_with("b's style\n"));
        assert_eq!(items_of(&b), [item("skill:web")], "the draft came along");
        b.push().unwrap();
        assert!(matches!(pull(&f.a()).unwrap(), PullOutcome::Updated { .. }));
        assert_eq!((head(&f.a), read(&f.a.join(SKILL))), (head(&f.b), expected.to_string()));
        assert!(f.a().draft().unwrap().is_empty());
    }
}

/// A file one side deleted and the other changed is settled either way.
#[test]
fn a_deletion_against_an_edit_is_settled_by_side() {
    for (settlement, kept) in [(Settlement::Ours, false), (Settlement::Theirs, true)] {
        let f = Clones::new();
        let b = f.b();
        let theirs = f.publish("imported/web/SKILL.md", "a's web\n", "skill:web", "a");
        fs::remove_dir_all(f.b.join("imported/web")).unwrap();
        b.commit(&[item("skill:web")], "b removes web", None).unwrap();
        b.fetch().unwrap();
        let preview = b.preview_merge(&theirs).unwrap();
        let [overlap] = &preview.overlaps[..] else { panic!("{:?}", preview.overlaps) };
        assert_eq!((&overlap.ours, overlap.theirs.as_deref(), &overlap.merged), (&None, Some("a's web\n"), &None));
        confirm(&b, &preview, &[(&overlap.path, settlement)]).unwrap();
        assert_eq!(f.b.join("imported/web/SKILL.md").exists(), kept);
    }
}

/// A preview goes stale with either tip; a clashing Draft blocks the merge,
/// which is then not made at all; one no Machine could use is refused.
#[test]
fn a_merge_that_cant_go_through_leaves_everything_as_it_was() {
    let f = Clones::new();
    let theirs = diverged(&f);
    let b = f.b();
    let settled = [(SKILL, Settlement::Ours)];
    let stale = b.preview_merge(&theirs).unwrap();
    write(&f.b.join("instructions/git.md"), "b's draft\n");
    let preview = b.preview_merge(&theirs).unwrap();
    assert_eq!(preview.draft_clashes, [item("rule:git")]);
    let before = snapshot(&f.b);
    let outcome = confirm(&b, &preview, &settled).unwrap();
    assert!(matches!(&outcome, PullOutcome::Blocked { items, .. } if *items == [item("rule:git")]), "{outcome:?}");
    assert_eq!(snapshot(&f.b), before);
    b.commit(&[item("rule:git")], "b's rule", None).unwrap();
    let error = confirm(&b, &stale, &settled).unwrap_err().to_string();
    assert!(error.contains("new commits since the preview"), "{error}");

    // Both made a copy of one skill: together, two items have one ID.
    let f = Clones::new();
    let (a, b) = (f.a(), f.b());
    a.create_item("skill", "a-copy", "").unwrap();
    fs::create_dir(f.b.join("personal/b-copy")).unwrap();
    for name in ["SKILL.md", ".sk1ll-id"] {
        fs::copy(f.a.join("personal/a-copy").join(name), f.b.join("personal/b-copy").join(name)).unwrap();
    }
    let theirs = a.commit(&[item("skill:a-copy")], "a", None).unwrap();
    a.push().unwrap();
    b.commit(&[item("skill:b-copy")], "b", None).unwrap();
    b.fetch().unwrap();
    let before = snapshot(&f.b);
    let preview = b.preview_merge(&theirs).unwrap();
    assert_eq!(preview.overlaps, []);
    assert!(invalid(confirm(&b, &preview, &[])).contains("no Machine could use the merge"));
    assert_eq!(snapshot(&f.b), before);
}

/// Interrupted while the merge is applied, the next refresh finishes it.
#[test]
fn an_interrupted_merge_is_finished_by_the_next_refresh() {
    let f = Clones::new();
    let theirs = diverged(&f);
    let b = f.b();
    let preview = b.preview_merge(&theirs).unwrap();
    failpoints::scoped(
        |point, _| if point == Point::PullIndex { Action::Crash } else { Action::Continue },
        || failpoints::catch(|| confirm(&b, &preview, &[(SKILL, Settlement::Theirs)])),
    )
    .expect_err("the merge reached the index");
    assert!(pending(&b));
    assert!(matches!(finish(&b).unwrap(), Some(PullOutcome::Updated { .. })));
    assert_eq!(git(&f.b, &["rev-parse", "HEAD^2"]), theirs);
    assert!(b.draft().unwrap().is_empty());
}

/// Ancestry decides, by one commit id.
#[test]
fn a_tip_is_the_same_contained_newer_apart_or_unrelated() {
    let f = Clones::new();
    let b = f.b();
    let base = head(&f.b);
    assert_eq!(b.relation(&base).unwrap(), Relation::Same);
    let theirs = diverged(&f);
    assert_eq!(b.relation(&base).unwrap(), Relation::Contained);
    assert_eq!(b.relation(&theirs).unwrap(), Relation::Diverged { base: base.clone() });
    let tree = git(&f.b, &["rev-parse", "HEAD^{tree}"]);
    let ids = ["-c", "user.name=x", "-c", "user.email=x@example.com"];
    let other = git(&f.b, &[&ids[..], &["commit-tree", &tree, "-m", "root"]].concat());
    assert_eq!(b.relation(&other).unwrap(), Relation::Unrelated);
    git(&f.b, &["reset", "--quiet", "--hard", &base]);
    assert_eq!(b.relation(&theirs).unwrap(), Relation::Newer);
}

/// A bundle carries the offered history and nothing else, in full or on top
/// of what the peer has; it is taken only whole, for the tip announced, and
/// with its prerequisites. Only the peer's own ref moves.
#[test]
fn a_bundle_carries_exactly_the_announced_history() {
    let f = Clones::new();
    let base = head(&f.a);
    write(&f.a.join("instructions/git.md"), "v2\n");
    let middle = f.a().commit(&[item("rule:git")], "v2", None).unwrap();
    write(&f.a.join(SKILL), "v3\n");
    let tip = f.a().commit(&[item("skill:pdf")], "v3", None).unwrap();
    // Private to `a`: another branch, and a draft.
    git(&f.a, &["checkout", "--quiet", "-b", "private"]);
    write(&f.a.join("secret.md"), "secret\n");
    commit_all(&f.a, "private");
    let private = head(&f.a);
    git(&f.a, &["checkout", "--quiet", "main"]);

    let bundle = |have: &[String]| {
        let file = f.tmp.path().join(format!("{}.bundle", have.len()));
        exchange::create_bundle(&f.a, &tip, have, &file).unwrap();
        file
    };
    let unknown = "0".repeat(40);
    let full = bundle(&[]);
    let small = bundle(&[middle.clone(), unknown.clone()]);
    assert!(fs::metadata(&small).unwrap().len() < fs::metadata(&full).unwrap().len());
    assert_eq!(git(&f.a, &["for-each-ref", "refs/sk1ll"]), "", "offering leaves nothing here");

    let before = snapshot(&f.b);
    assert!(exchange::take_bundle(&f.b, "a1", &tip, &small).is_err(), "it builds on a commit that isn't here");
    assert!(exchange::take_bundle(&f.b, "a1", &base, &full).is_err(), "not the announced tip");
    assert!(exchange::take_bundle(&f.b, "../a", &tip, &full).is_err());
    assert!(exchange::take_bundle(&f.b, "a1", "--upload-pack=x", &full).is_err());
    let whole = fs::read(&full).unwrap();
    let cut = f.tmp.path().join("cut.bundle");
    fs::write(&cut, &whole[..whole.len() - 40]).unwrap();
    assert!(exchange::take_bundle(&f.b, "a1", &tip, &cut).is_err());
    assert_eq!(exchange::peer_tip(&f.b, "a1").unwrap(), None);

    exchange::take_bundle(&f.b, "a1", &tip, &full).unwrap();
    assert_eq!(exchange::peer_tip(&f.b, "a1").unwrap(), Some(tip.clone()));
    assert_eq!(plumbing::remote_head(&f.b).unwrap(), Some(base), "the backup's ref is another");
    assert!(!exchange::has_commit(&f.b, &private).unwrap());
    assert_eq!(snapshot(&f.b), before);
    let outcome = f.b().apply_incoming(&EngineLock::acquire(&f.b).unwrap(), &tip).unwrap();
    assert!(matches!(outcome, PullOutcome::Updated { .. }));
    assert_eq!((head(&f.b), read(&f.b.join(SKILL))), (tip.clone(), "v3\n".into()));
    exchange::forget_peer(&f.b, "a1").unwrap();
    assert_eq!(exchange::peer_tip(&f.b, "a1").unwrap(), None);
    assert!(exchange::has_commit(&f.b, &tip).unwrap() && !exchange::has_commit(&f.b, &unknown).unwrap());
}
