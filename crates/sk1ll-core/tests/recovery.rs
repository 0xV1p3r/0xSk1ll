//! Recovery through its own interface: content is set aside the only ways
//! there are (a sync replacing or removing it in a harness, a pull or a
//! Restore in the skills repo's working tree), listed already classified
//! ([`recovery::entries`]), then adopted, discarded, diffed or pruned, with
//! the clock under the test's control.

mod common;
mod sync_common;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sk1ll_core::recovery::{self, Diff, Entry, GRACE, Kind, Source, State};
use sk1ll_core::sync::*;
use sk1ll_core::{Assignment, ItemRef, LinkMode};
use sk1ll_testkit::write;

use sync_common::*;

/// When `entry` was set aside, on the clock [`recovery::prune`] takes.
fn set_aside_at(entry: &Entry) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(entry.displaced_at)
}

/// A hand edit to what `d` placed, which only a forced sync replaces.
fn edit_by_hand(d: &Displacement) {
    let text = fs::read_to_string(&d.file).unwrap();
    match d.target {
        Target::Block => write(&d.file, &text.replace("Use CC.", "Use CC by hand.")),
        _ => write(&d.file, &format!("{text}Edited by hand.\n")),
    }
}

/// One row of [`sync_entries_are_listed_classified`].
type Row = (&'static str, bool, Kind, ItemRef, State, Option<&'static str>);

/// What sync sets aside, as the listing classifies it: the item it is
/// about, what it is to the user, and where Adopt would put it.
#[test]
fn sync_entries_are_listed_classified() {
    // (case, edited by hand and forced, kind, item, state, target in the repo)
    let rows: [Row; 6] = [
        ("skill update", false, Kind::Skill, ItemRef::Skill("pdf".into()), State::Unchanged, Some("personal/pdf")),
        ("skill removal", false, Kind::Skill, ItemRef::Skill("pdf".into()), State::Unchanged, Some("personal/pdf")),
        ("skill update", true, Kind::Skill, ItemRef::Skill("pdf".into()), State::Overwritten, Some("personal/pdf")),
        // A link holds no content of its own: nothing to adopt.
        ("link removal", false, Kind::Skill, ItemRef::Skill("pdf".into()), State::Unchanged, None),
        ("rule update", false, Kind::Rule, ItemRef::Rule("git".into()), State::Unchanged, Some("instructions/git.md")),
        // A block goes back into the harness file it came from.
        ("block update", true, Kind::Instructions, ItemRef::Other(String::new()), State::Overwritten, Some("")),
    ];
    for (case, forced, kind, item, state, target) in rows {
        let label = format!("{case}, forced={forced}");
        let d = Displacement::new(case);
        let _home = d.home.enter();
        let action = match forced {
            true => {
                edit_by_hand(&d);
                plan(&d.repo, &d.harnesses, &d.assignment, PlanOptions { force: true }).unwrap().remove(0)
            }
            false => d.action(),
        };
        apply(&d.repo, &action).unwrap();
        let entry = d.entry();
        let item = match item {
            ItemRef::Other(_) => ItemRef::Other(d.dest.display().to_string()),
            item => item,
        };
        let target = target.map(|rel| if rel.is_empty() { d.dest.clone() } else { d.repo.root().join(rel) });
        assert_eq!((entry.source, entry.harness.as_str(), entry.kind), (Source::Harness, "h", kind), "{label}");
        assert_eq!((&entry.item, entry.state, &entry.target), (&item, state, &target), "{label}");
        assert_eq!(entry.adoptable(), target.is_some(), "{label}");
        // An overwritten edit is kept, but needs no one: no Conflict.
        assert!(!entry.state.needs_user(), "{label}");
        assert_eq!(entry.changed, state == State::Overwritten, "{label}");
        assert!(entry.path.starts_with(recovery::area(&d.holder)), "{label}");
        assert_eq!(recovery::entry(d.repo.root(), &entry.id).unwrap(), entry, "{label}");

        // A write to it since makes it one again (a link holds nothing to write to).
        if target.is_none() {
            continue;
        }
        write(&d.kept_file(&entry), "Written to the recovery copy.\n");
        let entry = recovery::entry(d.repo.root(), &entry.id).unwrap();
        assert_eq!(entry.state, State::Changed, "{label}");
        assert!(entry.state.needs_user(), "{label}");
    }
}

/// The grace period, to the second: an unchanged copy goes once it is
/// over, and not a second before; a changed one never goes, and nothing
/// goes on a clock behind the entry.
#[test]
fn an_unchanged_copy_goes_exactly_when_its_grace_period_is_over() {
    let second = Duration::from_secs(1);
    // (case, written to, how long after it was set aside, pruned)
    let rows = [
        ("just set aside", false, Duration::ZERO, false),
        ("a second short", false, GRACE - second, false),
        ("just over", false, GRACE, true),
        ("long over", false, GRACE * 1000, true),
        ("changed, long over", true, GRACE * 1000, false),
    ];
    for (case, written, after, pruned) in rows {
        let d = Displacement::new("skill update");
        let _home = d.home.enter();
        apply(&d.repo, &d.action()).unwrap();
        let entry = d.entry();
        assert_eq!(entry.state, State::Unchanged, "{case}");
        if written {
            write(&d.kept_file(&entry), "Late.\n");
        }
        assert_eq!(recovery::prune(set_aside_at(&entry) - second).unwrap(), Vec::<String>::new(), "{case}");
        let removed = recovery::prune(set_aside_at(&entry) + after).unwrap();
        assert_eq!(removed, if pruned { vec![entry.id.clone()] } else { vec![] }, "{case}");
        let left = recovery::entries(d.repo.root()).unwrap();
        assert_eq!(left.len(), usize::from(!pruned), "{case}");
        assert_eq!(entry.path.exists(), !pruned, "{case}");
        if written {
            assert_eq!(left[0].state, State::Changed, "{case}");
        }
    }
}

#[test]
fn displaced_content_is_pruned_after_the_grace_period_unless_it_changed() {
    let (tmp, repo, harnesses) = skill_setup(LinkMode::Copy);
    let _home = tmp.enter();
    let assignment = Assignment::default();
    apply(&repo, &plan(&repo, &harnesses, &assignment, PlanOptions::default()).unwrap()[0]).unwrap();
    assert!(recovery::entries(repo.root()).unwrap().is_empty(), "a create displaces nothing");
    for version in ["v2\n", "v3\n"] {
        write(&repo.personal_dir().join("pdf/SKILL.md"), version);
        for a in plan(&repo, &harnesses, &assignment, PlanOptions::default()).unwrap() {
            apply(&repo, &a).unwrap();
        }
    }
    let entries = recovery::entries(repo.root()).unwrap();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(entries.iter().all(|e| !e.changed && e.harness == "h" && e.dest == tmp.path().join("skills/pdf")));
    assert!(changed(repo.root()).is_empty());
    // Too young to prune: a writer may still hold one open. The two may
    // have been set aside in different seconds, so go by the older one.
    let oldest = entries.iter().map(set_aside_at).min().unwrap();
    assert!(recovery::prune(oldest + GRACE - Duration::from_secs(1)).unwrap().is_empty());

    // A late write to the older entry keeps it, however old.
    write(&entries[0].path.join("SKILL.md"), "Late.\n");
    assert_eq!(recovery::prune(set_aside_at(&entries[1]) + GRACE).unwrap(), [entries[1].id.clone()]);
    let left = recovery::entries(repo.root()).unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].changed && left[0].id == entries[0].id);
    recovery::discard(&repo, &left[0].id).unwrap();
    assert!(recovery::entries(repo.root()).unwrap().is_empty());
    assert!(recovery::discard(&repo, "../escape").is_err());
}

#[test]
fn displaced_content_stays_for_the_grace_period_however_much_there_is() {
    let (tmp, repo, harnesses) = skill_setup(LinkMode::Copy);
    let _home = tmp.enter();
    let assignment = Assignment::default();
    write(&repo.personal_dir().join("pdf/asset.bin"), &"x".repeat(64 << 10));
    let sync = || {
        for a in plan(&repo, &harnesses, &assignment, PlanOptions::default()).unwrap() {
            apply(&repo, &a).unwrap();
        }
    };
    sync();
    for version in ["v2\n", "v3\n", "v4\n"] {
        write(&repo.personal_dir().join("pdf/SKILL.md"), version);
        sync();
    }
    let entries = recovery::entries(repo.root()).unwrap();
    assert_eq!(entries.len(), 3, "{entries:?}");
    write(&entries[0].path.join("SKILL.md"), "Late.\n");
    // Young: nothing goes, whatever they take, as a writer may hold one open.
    assert!(recovery::prune(SystemTime::now()).unwrap().is_empty());
    assert_eq!(recovery::entries(repo.root()).unwrap().len(), 3);
    // Old enough: the unchanged ones go; the changed one stays.
    let mut pruned = recovery::prune(after_grace()).unwrap();
    pruned.sort();
    assert_eq!(pruned, [entries[1].id.clone(), entries[2].id.clone()]);
    let left = recovery::entries(repo.root()).unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].changed && left[0].id == entries[0].id);
}

/// Adopt puts an entry's content where the listing said it would; Discard
/// deletes it; both only for the repo it belongs to.
#[test]
fn adopt_goes_to_the_listed_target_and_discard_deletes() {
    for (case, adopt) in [("skill update", true), ("rule update", true), ("skill update", false)] {
        let label = format!("{case}, adopt={adopt}");
        let d = Displacement::new(case);
        let _home = d.home.enter();
        edit_by_hand(&d);
        let forced = plan(&d.repo, &d.harnesses, &d.assignment, PlanOptions { force: true }).unwrap().remove(0);
        apply(&d.repo, &forced).unwrap();
        let entry = d.entry();
        let kept = fs::read_to_string(d.kept_file(&entry)).unwrap();
        assert!(kept.ends_with("Edited by hand.\n"), "{label}");
        let target = entry.target.clone().expect("adoptable");
        // An overwritten edit is never pruned.
        assert!(recovery::prune(set_aside_at(&entry) + GRACE * 1000).unwrap().is_empty(), "{label}");
        if adopt {
            assert_eq!(adopt_test_entry(&d.repo, &entry.id).unwrap(), target, "{label}");
            let adopted = if d.is_skill() { target.join("SKILL.md") } else { target };
            assert!(fs::read_to_string(adopted).unwrap().ends_with("Edited by hand.\n"), "{label}");
        } else {
            recovery::discard(&d.repo, &entry.id).unwrap();
            assert!(!entry.path.exists(), "{label}");
        }
        assert!(recovery::entries(d.repo.root()).unwrap().iter().all(|e| e.id != entry.id), "{label}");
        assert!(recovery::entry(d.repo.root(), &entry.id).is_err(), "{label}");
    }
}

/// What an entry's diff compares it with: the repo item Adopt puts it
/// into, which the caller renders; or, where Adopt can't tell, nothing.
#[test]
fn an_entry_diffs_against_where_adopt_puts_it() {
    for (case, item) in [("skill update", true), ("link removal", false)] {
        let d = Displacement::new(case);
        let _home = d.home.enter();
        apply(&d.repo, &d.action()).unwrap();
        let entry = d.entry();
        match recovery::diff(&d.repo, &entry.id).unwrap() {
            Diff::Item { entry: listed, target } => {
                assert!(item, "{case}");
                assert_eq!(*listed, entry, "{case}");
                assert_eq!(Some(target.path), entry.target, "{case}");
            }
            // The link, against nothing.
            Diff::Text { item: about, target, .. } => {
                assert!(!item, "{case}");
                assert_eq!((about, target), (entry.item.clone(), None), "{case}");
            }
        }
    }
}

/// What a pull replaces, and what a Restore keeps, in the skills repo's
/// working tree: set aside by a pull, about the item at that path, adopted
/// back to that very path. The committed version a clean pull replaced is
/// a routine copy, pruned after the grace period; someone's version a
/// Restore kept needs the user, and is never pruned.
#[cfg(unix)]
#[test]
fn pull_entries_are_listed_classified() {
    use common::{Clones, item, pull};
    use sk1ll_core::PullOutcome;
    for case in ["pull", "restore", "restore keeping"] {
        let f = Clones::new();
        let b = f.b();
        let dest = f.b.join("instructions/git.md");
        let state = match case {
            "pull" => {
                f.publish("instructions/git.md", "New rule.\n", "rule:git", "change the rule");
                assert!(matches!(pull(&b).unwrap(), PullOutcome::Updated { .. }), "{case}");
                State::Unchanged
            }
            // Only the version of an item a pull is Blocked on needs the user.
            "restore" => {
                write(&dest, "My version.\n");
                b.restore(&[item("rule:git")]).unwrap();
                State::Overwritten
            }
            _ => {
                write(&dest, "My version.\n");
                let git = item("rule:git");
                b.restore_keeping(std::slice::from_ref(&git), &BTreeSet::from([git.clone()])).unwrap();
                State::Changed
            }
        };
        let entries = recovery::entries(&f.b).unwrap();
        let [entry] = &entries[..] else { panic!("{case}: one entry, not {entries:#?}") };
        let expected = (Source::Pull, "pull", Kind::Draft, ItemRef::Rule("git".into()), state, Some(dest.clone()));
        let found =
            (entry.source, entry.harness.as_str(), entry.kind, entry.item.clone(), entry.state, entry.target.clone());
        assert_eq!(found, expected, "{case}");
        assert_eq!(entry.state.needs_user(), state == State::Changed, "{case}");
        assert!(entry.path.starts_with(f.b.join(".git").canonicalize().unwrap()), "{case}");
        // Its diff is what is at its path now.
        let Diff::Text { target, .. } = recovery::diff(&b, &entry.id).unwrap() else { panic!("{case}: a text diff") };
        assert_eq!(target, Some(dest.clone()), "{case}");

        assert!(recovery::prune(set_aside_at(entry) + GRACE - Duration::from_secs(1)).unwrap().is_empty(), "{case}");
        let pruned = recovery::prune(set_aside_at(entry) + GRACE).unwrap();
        match state {
            State::Unchanged => assert_eq!(pruned, std::slice::from_ref(&entry.id), "{case}"),
            _ => {
                assert!(pruned.is_empty(), "{case}");
                let lock = sk1ll_core::EngineLock::acquire(&f.b).unwrap();
                assert_eq!(recovery::adopt(&b, &entry.id, &lock).unwrap(), dest, "{case}");
                assert_eq!(fs::read_to_string(&dest).unwrap(), "My version.\n", "{case}");
            }
        }
        // Adopt set aside the committed version it put the Draft one over, in turn.
        let left = recovery::entries(&f.b).unwrap();
        assert!(left.iter().all(|e| e.id != entry.id && e.state == State::Unchanged), "{case}: {left:#?}");
    }
}

#[test]
fn the_recovery_stamp_covers_payloads_beside_instructions() {
    let d = Displacement::new("block update");
    let _home = d.home.enter();
    // Only a block edited by hand leaves an entry when it is rewritten (forced).
    edit_by_hand(&d);
    let forced = plan(&d.repo, &d.harnesses, &d.assignment, PlanOptions { force: true }).unwrap();
    apply(&d.repo, &forced[0]).unwrap();
    let entry = d.entry();
    assert!(entry.path.starts_with(d.area()));
    let before = recovery::stamp().unwrap();
    assert_eq!(recovery::stamp().unwrap(), before);
    std::thread::sleep(Duration::from_millis(30));
    fs::write(d.kept_file(&entry), "Written to the recovery copy.\n").unwrap();
    assert_ne!(recovery::stamp().unwrap(), before);
}

/// Adopt holds its entry for as long as its process runs: a hold a crashed
/// Adopt left keeps nothing from being pruned, adopted or discarded.
#[cfg(unix)]
#[test]
fn a_hold_a_crashed_adopt_left_lapses() {
    let d = Displacement::new("skill update");
    let _home = d.home.enter();
    apply(&d.repo, &d.action()).unwrap();
    let entry = d.entry();
    let meta: PathBuf = entry.path.with_file_name("entry.json");
    let hold = |pid: u32| {
        let mut json: serde_json::Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        json["held_by"] = pid.into();
        fs::write(&meta, json.to_string()).unwrap();
    };
    hold(std::process::id());
    assert!(recovery::prune(after_grace()).unwrap().is_empty(), "held by a running process");
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    hold(pid);
    assert_eq!(recovery::prune(after_grace()).unwrap(), std::slice::from_ref(&entry.id));
}
