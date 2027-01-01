//! Recovery by operation: which entries belong together and why, what they
//! take on disk, and whole selections restored, discarded or exported.

mod common;
mod sync_common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use sk1ll_core::failpoints::{self, Point};
use sk1ll_core::recovery::{self, Destination, Entry, Filter, Group, Groups, Listed, Operation, Reason, State};
use sk1ll_core::sync::*;
use sk1ll_core::{Assignment, EngineLock, Error, ItemRef, LinkMode, Repo};
use sk1ll_testkit::{Home, SkillsRepo, git::git, read, write};

use common::{Clones, finish, pull};
use sync_common::{Displacement, after_grace, skill_setup, with_hook};

fn all(root: &Path) -> Vec<Entry> {
    recovery::entries(root).unwrap()
}

fn find(root: &Path, filter: Filter) -> Vec<Group> {
    recovery::groups(root, all(root), &filter, false).unwrap().groups
}

fn sized(root: &Path) -> Groups {
    recovery::groups(root, all(root), &Filter::default(), true).unwrap()
}

/// The groups of `root`, oldest first: each one's reason and items.
fn shapes(root: &Path) -> Vec<(Reason, Vec<String>)> {
    let mut groups = find(root, Filter::default());
    groups.sort_by(|a, b| a.id.cmp(&b.id));
    let items = |group: &Group| group.entries.iter().map(|(entry, _)| entry.item.to_string()).collect();
    groups.iter().map(|group| (group.reason, items(group))).collect()
}

fn ids(root: &Path) -> Vec<String> {
    all(root).into_iter().map(|entry| entry.id).collect()
}

/// A repo with committed skills `a`, `b` and `c`, one file each, and the
/// lock its engine holds.
struct Fixture {
    home: Home,
    _entered: Box<dyn std::fmt::Debug>,
    files: SkillsRepo,
    repo: Repo,
    lock: EngineLock,
}

impl Fixture {
    fn new() -> Self {
        let home = Home::new();
        let entered: Box<dyn std::fmt::Debug> = Box::new(home.enter());
        let files = SkillsRepo::init(home.path().join("repo"));
        for name in ["a", "b", "c"] {
            files.skill(
                sk1ll_testkit::Skill::new(name).description(None).body("Committed.\n").id(&format!("{name}-id")),
            );
        }
        files.commit_all("Add skills");
        let repo = files.open();
        let lock = EngineLock::acquire(repo.root()).unwrap();
        Self { home, _entered: entered, files, repo, lock }
    }

    fn root(&self) -> &Path {
        self.repo.root()
    }

    fn skill(&self, name: &str) -> PathBuf {
        self.root().join(format!("personal/{name}/SKILL.md"))
    }

    /// Edits the skills and restores them in one go: a group of an entry each.
    fn restore(&self, names: &[&str], text: &str) -> Vec<String> {
        let before = ids(self.root());
        for name in names {
            write(&self.skill(name), text);
        }
        let items: Vec<_> = names.iter().map(|name| ItemRef::Skill(name.to_string())).collect();
        self.repo.restore(&items).unwrap();
        ids(self.root()).into_iter().filter(|id| !before.contains(id)).collect()
    }

    fn commit(&self, name: &str, text: &str) {
        write(&self.skill(name), text);
        self.files.commit_all("Update");
    }
}

/// Each operation is one group with its reason, however many entries it
/// set aside.
#[test]
fn each_operation_is_one_group() {
    // Syncs: each apply alone is an operation, unless one is running.
    let two_updates = |around: Option<Reason>| {
        let (home, repo, harnesses) = skill_setup(LinkMode::Copy);
        let _home = home.enter();
        let sync = |force| {
            for action in plan(&repo, &harnesses, &Assignment::default(), PlanOptions { force }).unwrap() {
                apply(&repo, &action).unwrap();
            }
        };
        write(&repo.root().join("personal/web/SKILL.md"), "Web.\n");
        repo.assign_missing_ids().unwrap();
        sync(false);
        for name in ["pdf", "web"] {
            write(&repo.root().join("personal").join(name).join("SKILL.md"), "Updated.\n");
        }
        let _operation = around.map(Operation::begin);
        sync(true);
        shapes(repo.root())
    };
    let (pdf, web) = ("skill:pdf".to_string(), "skill:web".to_string());
    let alone = two_updates(None);
    assert_eq!(alone, [(Reason::Sync, vec![pdf.clone()]), (Reason::Sync, vec![web.clone()])]);
    for reason in [Reason::Sync, Reason::ForcedSync] {
        assert_eq!(two_updates(Some(reason)), [(reason, vec![pdf.clone(), web.clone()])]);
    }

    // A Restore of two items, then an Adopt of both over other Draft edits.
    let f = Fixture::new();
    let restored = f.restore(&["a", "b"], "Edited.\n");
    let (a, b) = ("skill:a".to_string(), "skill:b".to_string());
    assert_eq!(shapes(f.root()), [(Reason::Restore, vec![a.clone(), b.clone()])]);
    let plan = recovery::restore_plan(&f.repo, &restored).unwrap();
    recovery::restore(&f.repo, &restored, &plan.fingerprint, &f.lock).unwrap();
    assert_eq!(shapes(f.root()), [(Reason::Adopt, vec![a, b])], "the committed versions they replaced");
}

/// Deleting an item keeps what the last commit doesn't have of it, and each
/// kept file goes back where it was. What the commit has needs no copy.
#[test]
fn deleting_an_item_keeps_what_was_not_committed() {
    let f = Fixture::new();
    f.repo.delete_item("skill", "c").unwrap();
    assert!(ids(f.root()).is_empty(), "nothing of c was uncommitted");

    write(&f.skill("a"), "Edited.\n");
    write(&f.root().join("personal/a/notes/new.md"), "New.\n");
    f.repo.delete_item("skill", "a").unwrap();
    f.repo.create_item("rule", "style", "").unwrap();
    f.repo.delete_item("rule", "style").unwrap();
    assert!(!f.root().join("personal/a").exists() && !f.root().join("instructions/style.md").exists());
    let (a, style) = ("skill:a".to_string(), "rule:style".to_string());
    assert_eq!(shapes(f.root()), [(Reason::Restore, vec![a.clone(), a]), (Reason::Restore, vec![style])]);

    f.files.commit_all("Delete");
    let kept = ids(f.root());
    let plan = recovery::restore_plan(&f.repo, &kept).unwrap();
    recovery::restore(&f.repo, &kept, &plan.fingerprint, &f.lock).unwrap();
    assert_eq!(read(&f.skill("a")), "Edited.\n");
    assert_eq!(read(&f.root().join("personal/a/notes/new.md")), "New.\n");
    assert!(f.root().join("instructions/style.md").exists());
}

/// What a pull replaces is one group, also when a later process finishes it.
#[test]
fn a_pull_is_one_group_across_processes() {
    let clones = Clones::new();
    let a = clones.a();
    write(&clones.a.join("personal/pdf/ref.md"), "Newer.\n");
    write(&clones.a.join("instructions/git.md"), "Newer.\n");
    git(&clones.a, &["commit", "--quiet", "-am", "Update"]);
    a.push().unwrap();
    for crash in [false, true] {
        let copy = clones.copy_b();
        let repo = copy.repo();
        if crash {
            let mut reached = 0;
            let _hook = failpoints::install(move |point, _| {
                reached += usize::from(point == Point::PullPublished);
                if reached == 1 { failpoints::Action::Crash } else { failpoints::Action::Continue }
            });
            failpoints::catch(|| pull(&repo)).expect_err("the pull stopped half-way");
        }
        match crash {
            true => drop(finish(&repo).unwrap()),
            false => drop(pull(&repo).unwrap()),
        }
        let groups = shapes(repo.root());
        assert_eq!(groups.len(), 1, "crash={crash}: {groups:?}");
        assert_eq!((groups[0].0, groups[0].1.len()), (Reason::Pull, 2), "crash={crash}: {groups:?}");
    }
}

/// Another thread's operation is another group; one begun within another is
/// part of it; ending the inner one doesn't end the outer.
#[test]
fn operations_nest_on_their_thread_only() {
    let f = Fixture::new();
    let outer = Operation::begin(Reason::Pull);
    f.restore(&["a"], "One.\n");
    let (home, root) = (&f.home, f.root().to_path_buf());
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let _home = home.enter();
            write(&root.join("personal/b/SKILL.md"), "Two.\n");
            Repo::open(&root).unwrap().restore(&[ItemRef::Skill("b".into())]).unwrap();
        });
    });
    f.restore(&["c"], "Three.\n");
    drop(outer);
    f.restore(&["a"], "Four.\n");
    let by = |reason| find(f.root(), Filter { reason: Some(reason), ..Filter::default() });
    let pulled = by(Reason::Pull);
    assert_eq!(pulled.len(), 1);
    assert_eq!(pulled[0].items, BTreeSet::from([ItemRef::Skill("a".into()), ItemRef::Skill("c".into())]));
    assert_eq!(by(Reason::Restore).len(), 2);
}

/// Entries of a version that recorded no operation stand alone, with the
/// reason their metadata states; what a newer version wrote is read as far
/// as it is understood; neither is lost.
#[test]
fn entries_without_a_readable_operation_stand_alone() {
    // (what `operation` holds, the reasons, how many groups)
    let mark = |reason| Some(serde_json::json!({"id": "01OP", "reason": reason, "more": 1}));
    let rows = [
        ("older", None, Reason::Restore, 2),
        ("garbage", Some(serde_json::json!(7)), Reason::Restore, 2),
        ("no id", Some(serde_json::json!({"reason": "sync"})), Reason::Restore, 2),
        ("newer reason", mark("teleport"), Reason::Unknown, 1),
        ("newer field", mark("pull"), Reason::Pull, 1),
    ];
    for (case, operation, reason, count) in rows {
        let f = Fixture::new();
        f.restore(&["a", "b"], "Edited.\n");
        for entry in all(f.root()) {
            let meta = entry.path.with_file_name("entry.json");
            let mut value: serde_json::Value = serde_json::from_str(&read(&meta)).unwrap();
            assert_eq!(value["version"], 3, "an older sk1ll still reads it");
            assert_eq!(value["operation"]["reason"], "restore");
            match &operation {
                Some(operation) => value["operation"] = operation.clone(),
                None => drop(value.as_object_mut().unwrap().remove("operation")),
            }
            write(&meta, &value.to_string());
        }
        // Also when the index is built again from the entries themselves.
        fs::remove_dir_all(recovery::root().unwrap().join(".index")).unwrap();
        assert!(all(f.root()).is_empty());
        // An Adopt of a Draft entry lists the others beside it again.
        recovery::adopt(&f.repo, &f.restore(&["c"], "Edited.\n")[0], &f.lock).unwrap();
        for entry in all(f.root()).iter().filter(|entry| entry.item.to_string() == "skill:c") {
            recovery::discard(&f.repo, &entry.id).unwrap();
        }
        let groups = find(f.root(), Filter::default());
        assert_eq!(groups.len(), count, "{case}: {groups:?}");
        assert!(groups.iter().all(|group| group.reason == reason), "{case}: {groups:?}");
        assert_eq!(groups.iter().map(|group| group.entries.len()).sum::<usize>(), 2, "{case}");
        if count == 2 {
            assert!(groups.iter().all(|group| group.id == group.entries[0].0.id), "{case}");
        }
    }
}

#[test]
fn filters_narrow_groups_and_say_what_they_hide() {
    let f = Fixture::new();
    f.restore(&["a", "b"], "Edited.\n");
    let entry = &all(f.root())[0];
    let at = entry.displaced_at;
    let count = |filter: Filter| {
        let groups = find(f.root(), filter);
        (groups.iter().map(|g| g.entries.len()).sum::<usize>(), groups.iter().map(|g| g.hidden).sum::<usize>())
    };
    let item = |text: &str| Filter { item: Some(text.into()), ..Filter::default() };
    let rows = [
        ("everything", Filter::default(), (2, 0)),
        ("since", Filter { since: Some(at), ..Filter::default() }, (2, 0)),
        ("later", Filter { since: Some(at + 60), ..Filter::default() }, (0, 0)),
        ("until", Filter { until: Some(at + 60), ..Filter::default() }, (2, 0)),
        ("earlier", Filter { until: Some(at - 60), ..Filter::default() }, (0, 0)),
        ("ref", item("skill:a"), (1, 1)),
        ("bare name", item("a"), (1, 1)),
        ("other kind", item("rule:a"), (0, 0)),
        ("Item ID", item("b-id"), (1, 1)),
        ("unknown", item("zzz"), (0, 0)),
        ("reason", Filter { reason: Some(Reason::Restore), ..Filter::default() }, (2, 0)),
        ("other reason", Filter { reason: Some(Reason::Pull), ..Filter::default() }, (0, 0)),
        // The user chose to discard these edits.
        ("needs a decision", Filter { needs_user: true, ..Filter::default() }, (0, 0)),
    ];
    for (case, filter, expected) in rows {
        assert_eq!(count(filter), expected, "{case}");
    }
    write(&entry.path, "Written to since.\n");
    assert_eq!(count(Filter { needs_user: true, ..Filter::default() }), (1, 1));
    assert!(recovery::groups(f.root(), all(f.root()), &item(" "), false).is_err());
}

/// An item is found by its name now, whatever its entries call it.
#[test]
fn the_item_filter_follows_a_rename() {
    let d = Displacement::new("skill update");
    let _home = d.home.enter();
    apply(&d.repo, &d.action()).unwrap();
    git(d.repo.root(), &["mv", "personal/pdf", "personal/papers"]);
    for name in ["skill:papers", "papers", "pdf-id", "skill:pdf"] {
        let found = find(d.repo.root(), Filter { item: Some(name.into()), ..Filter::default() });
        assert_eq!(found.len(), 1, "{name}");
        assert_eq!(found[0].items, BTreeSet::from([ItemRef::Skill("pdf".into())]), "{name}");
    }
}

/// Bytes on disk: a hard link elsewhere is counted, as shared; one within
/// Recovery once; a symlink never followed; and what can't be read is
/// unknown, not zero.
#[cfg(unix)]
#[test]
fn sizes_count_what_is_on_disk() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let d = Displacement::new("skill update");
    let _home = d.home.enter();
    apply(&d.repo, &d.action()).unwrap();
    let entry = d.entry();
    let usage = || sized(d.repo.root()).total_usage.unwrap();
    let plain = usage();
    assert!(plain.bytes > 0 && plain.shared == 0 && plain.unknown == 0, "{plain:?}");

    let big = d.home.path().join("big");
    fs::write(&big, vec![7; 1 << 20]).unwrap();
    let on_disk = big.metadata().unwrap().blocks() * 512;
    symlink(&big, entry.path.join("link")).unwrap();
    assert!(usage().bytes < plain.bytes + on_disk, "a symlink isn't followed");
    let linked = usage().bytes;
    fs::hard_link(&big, entry.path.join("one")).unwrap();
    fs::hard_link(&big, entry.path.join("two")).unwrap();
    let shared = usage();
    assert_eq!((shared.bytes, shared.shared), (linked + on_disk, on_disk));
    fs::remove_file(&big).unwrap();
    assert_eq!(usage().shared, 0, "every link of it is in Recovery now");

    let locked = entry.path.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it anyway.
    if fs::read_dir(&locked).is_err() {
        let groups = sized(d.repo.root());
        assert_eq!(groups.groups[0].usage.unwrap().unknown, 1);
        assert_eq!(groups.groups[0].entries[0].1.unwrap().unknown, 1);
        assert_eq!(groups.total_usage.unwrap().unknown, 1);
    }
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();

    // One whose metadata is another version's is still counted as there.
    let meta = entry.path.with_file_name("entry.json");
    write(&meta, &read(&meta).replace("\"version\":3", "\"version\":9").replace("\"version\": 3", "\"version\": 9"));
    let groups = sized(d.repo.root());
    assert_eq!((groups.total, groups.unreadable), (0, 1));
    assert_eq!(groups.total_usage.unwrap().unknown, 1);
}

/// A preview says what each entry would do; the restore does just that,
/// carrying on past what it refuses, and never loses a Draft edit.
#[test]
fn a_selection_is_restored_as_previewed() {
    let f = Fixture::new();
    let first = f.restore(&["a", "b", "c"], "First.\n");
    let second = f.restore(&["c"], "Second.\n");
    // `a` has Draft changes now, and `b` a newer commit.
    f.commit("b", "Committed later.\n");
    write(&f.skill("a"), "My edit.\n");
    let every: Vec<String> = first.iter().chain(&second).cloned().collect();

    let plan = recovery::restore_plan(&f.repo, &every).unwrap();
    let step = |id: &String| plan.entries.iter().find(|step| step.id == *id).unwrap();
    let (a, b, c, c2) = (step(&first[0]), step(&first[1]), step(&first[2]), step(&second[0]));
    assert_eq!(a.holds, Some(Destination::Draft));
    assert!(a.refused.is_some());
    assert_eq!((b.holds, &b.refused), (Some(Destination::Committed), &None));
    assert_eq!(b.target.as_deref(), Some(&*f.skill("b").display().to_string()));
    assert_eq!((&c.same_place, &c2.same_place), (&second, &vec![first[2].clone()]), "the user picks one");

    let results = recovery::restore(&f.repo, &every, &plan.fingerprint, &f.lock).unwrap();
    let restored: Vec<bool> = results.iter().map(|result| result.target.is_some()).collect();
    assert_eq!(restored, [false, true, false, false], "{results:?}");
    assert!(results.iter().all(|result| result.kept != result.target.is_some()), "{results:?}");
    assert!(results.iter().all(|result| result.error.is_some() == result.target.is_none()), "{results:?}");
    assert_eq!(read(&f.skill("a")), "My edit.\n");
    assert_eq!(read(&f.skill("b")), "First.\n");
    assert_eq!(read(&f.skill("c")), "Committed.\n");

    // The one picked goes in.
    let plan = recovery::restore_plan(&f.repo, &second).unwrap();
    assert!(plan.entries[0].same_place.is_empty());
    recovery::restore(&f.repo, &second, &plan.fingerprint, &f.lock).unwrap();
    assert_eq!(read(&f.skill("c")), "Second.\n");
    assert!(matches!(recovery::restore_plan(&f.repo, &["nope".into()]), Err(Error::Invalid(_))));
}

/// Commits since the content was placed are reported: restoring it takes
/// them back.
#[test]
fn a_preview_says_whether_the_item_changed_since() {
    let same = sync_common::Placed::new(sync_common::Target::Copy);
    let changed = Displacement::new("skill update");
    for (d, commit) in [(&same, false), (&*changed, true)] {
        let _home = d.home.enter();
        if commit {
            git(d.repo.root(), &["commit", "--quiet", "-am", "Update"]);
        } else {
            d.sync();
            write(&d.file(&d.dest), "Edited by hand.\n");
        }
        for action in plan(&d.repo, &d.harnesses, &d.assignment, PlanOptions { force: true }).unwrap() {
            apply(&d.repo, &action).unwrap();
        }
        let plan = recovery::restore_plan(&d.repo, &ids(d.repo.root())).unwrap();
        let step = &plan.entries[0];
        assert_eq!((step.holds, step.changed_since), (Some(Destination::Committed), Some(commit)), "{step:?}");
    }
}

/// Anything the preview was made from that changed since calls the restore
/// off, before it changes anything.
#[test]
fn a_restore_is_of_what_was_previewed() {
    for case in ["entry written to", "entry gone", "draft edit", "commit"] {
        let f = Fixture::new();
        let ids = f.restore(&["a", "b"], "Edited.\n");
        let plan = recovery::restore_plan(&f.repo, &ids).unwrap();
        match case {
            "entry written to" => write(&all(f.root())[1].path, "Late.\n"),
            "entry gone" => recovery::discard(&f.repo, &ids[1]).unwrap(),
            "draft edit" => write(&f.skill("b"), "Mine.\n"),
            _ => f.commit("c", "Newer.\n"),
        }
        let result = recovery::restore(&f.repo, &ids, &plan.fingerprint, &f.lock);
        assert!(matches!(result, Err(Error::Changed(_))), "{case}: {result:?}");
        assert_eq!(read(&f.skill("a")), "Committed.\n", "{case}");
        assert_eq!(all(f.root()).len(), if case == "entry gone" { 1 } else { 2 }, "{case}");
    }
}

/// An edit made to one item while the one before it goes in is not replaced.
#[test]
fn a_restore_leaves_an_edit_made_meanwhile() {
    let (home, repo, harnesses) = skill_setup(LinkMode::Copy);
    let _home = home.enter();
    write(&repo.root().join("personal/web/SKILL.md"), "Web.\n");
    repo.assign_missing_ids().unwrap();
    git(repo.root(), &["add", "-A"]);
    git(repo.root(), &["commit", "--quiet", "-m", "Add web"]);
    for force in [false, true] {
        for action in plan(&repo, &harnesses, &Assignment::default(), PlanOptions { force }).unwrap() {
            apply(&repo, &action).unwrap();
        }
        for name in ["pdf", "web"] {
            write(&home.path().join("skills").join(name).join("SKILL.md"), "Edited by hand.\n");
        }
    }
    let lock = EngineLock::acquire(repo.root()).unwrap();
    let ids = ids(repo.root());
    let plan = recovery::restore_plan(&repo, &ids).unwrap();
    assert!(plan.entries.len() == 2 && plan.entries.iter().all(|step| step.refused.is_none()), "{plan:?}");
    let source = repo.root().join("personal/web/SKILL.md");
    let edited = source.clone();
    let results = with_hook(
        Point::HashBeforeRemoval,
        move |_| write(&edited, "Mine.\n"),
        || recovery::restore(&repo, &ids, &plan.fingerprint, &lock).unwrap(),
    );
    assert!(results[0].target.is_some() && results[1].target.is_none() && results[1].kept, "{results:?}");
    assert_eq!(read(&repo.root().join("personal/pdf/SKILL.md")), "Edited by hand.\n");
    assert_eq!(read(&source), "Mine.\n");
}

#[test]
fn a_discard_takes_exactly_what_was_listed() {
    let f = Fixture::new();
    let ids = f.restore(&["a", "b", "c"], "Edited.\n");
    let plan = recovery::discard_plan(&f.repo, &ids).unwrap();
    assert_eq!((plan.entries.len(), plan.only_copies), (3, 3), "edits exist nowhere else");
    assert!(plan.usage.bytes > 0);
    let listed: Vec<Listed> =
        plan.entries.iter().map(|step| Listed { id: step.id.clone(), fingerprint: step.fingerprint.clone() }).collect();

    let refused = recovery::discard_reviewed(&f.repo, &listed, false);
    assert!(refused.iter().all(|entry| entry.error.is_some()), "not confirmed: {refused:?}");
    assert_eq!(all(f.root()).len(), 3);

    let late = recovery::entry(f.root(), &ids[1]).unwrap();
    write(&late.path, "Written since.\n");
    recovery::discard(&f.repo, &ids[2]).unwrap();
    let results = recovery::discard_reviewed(&f.repo, &listed, true);
    let kept: Vec<&str> = results.iter().filter(|r| r.error.is_some()).map(|r| r.id.as_str()).collect();
    assert_eq!(kept, [&ids[1]], "{results:?}");
    assert_eq!(read(&late.path), "Written since.\n");
    assert_eq!(all(f.root()).len(), 1);

    // An unchanged copy needs no such word, unless it was written to.
    let d = Displacement::new("skill update");
    let _home = d.home.enter();
    apply(&d.repo, &d.action()).unwrap();
    let plan = recovery::discard_plan(&d.repo, &[d.entry().id]).unwrap();
    assert_eq!((plan.only_copies, plan.entries[0].state), (0, State::Unchanged));
    let step = &plan.entries[0];
    let listed = [Listed { id: step.id.clone(), fingerprint: step.fingerprint.clone() }];
    assert_eq!(recovery::discard_reviewed(&d.repo, &listed, false)[0].error, None);
    assert!(all(d.repo.root()).is_empty());
}

fn manifest(dest: &Path) -> serde_json::Value {
    serde_json::from_str(&read(&dest.join(recovery::MANIFEST))).unwrap()
}

/// An export is a complete copy, private to the user, that follows no link
/// and leaves the entries as they are.
#[cfg(unix)]
#[test]
fn an_export_copies_entries_and_says_what_they_are() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let d = Displacement::new("skill update");
    let _home = d.home.enter();
    apply(&d.repo, &d.action()).unwrap();
    let entry = d.entry();
    let secret = d.home.path().join("secret");
    write(&secret, "Not part of it.\n");
    symlink(&secret, entry.path.join("escape")).unwrap();
    symlink(d.home.path(), entry.path.join("escape-dir")).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(entry.path.join("socket")).unwrap();
    write(&entry.path.join("run.sh"), "#!/bin/sh\n");
    fs::set_permissions(entry.path.join("run.sh"), fs::Permissions::from_mode(0o4755)).unwrap();
    let before = all(d.repo.root());

    let dest = d.home.path().join("export");
    let exported = recovery::export(d.repo.root(), &[], std::slice::from_ref(&entry.id), &dest).unwrap();
    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&dest), 0o700);
    let copy = dest.join(&exported.entries[0].path);
    assert_eq!(read(&copy.join("SKILL.md")), "PDFs.\n");
    assert_eq!(fs::read_link(copy.join("escape")).unwrap(), secret);
    assert_eq!(fs::read_link(copy.join("escape-dir")).unwrap(), d.home.path());
    assert_eq!(mode(&copy.join("run.sh")), 0o755, "never set-user-ID");
    assert!(!copy.join("socket").exists());
    let manifest = manifest(&dest);
    let listed = &manifest["entries"][0];
    assert_eq!(manifest["version"], 1);
    assert_eq!(
        (&listed["id"], &listed["item"], &listed["harness"]),
        (&entry.id.into(), &"skill:pdf".into(), &"h".into())
    );
    assert_eq!((&listed["reason"], &listed["state"]), (&"sync".into(), &"changed".into()));
    assert_eq!(listed["left_out"].as_array().unwrap().len(), 1);
    assert_eq!(all(d.repo.root()), before, "the entries stay as they are");

    // A second one never goes over the first.
    let again = recovery::export(d.repo.root(), &[], &[before[0].id.clone()], &dest);
    assert!(matches!(again, Err(Error::Invalid(_))), "{again:?}");
}

#[cfg(unix)]
#[test]
fn an_export_goes_only_where_it_harms_nothing() {
    let f = Fixture::new();
    let ids = f.restore(&["a"], "Edited.\n");
    let home = f.home.path();
    let harness = home.join("harness/skills");
    fs::create_dir_all(&harness).unwrap();
    fs::create_dir_all(home.join("empty")).unwrap();
    write(&home.join("full/file"), "");
    write(&home.join("file"), "");
    std::os::unix::fs::symlink(f.root(), home.join("alias")).unwrap();
    std::os::unix::fs::symlink(home.join("empty"), home.join("link")).unwrap();
    let state = sk1ll_core::paths::state_dir().unwrap();
    fs::create_dir_all(&state).unwrap();
    let refused = [
        ("relative", PathBuf::from("export")),
        ("dots", home.join("empty/../repo/x")),
        ("not empty", home.join("full")),
        ("a file", home.join("file")),
        ("a link", home.join("link")),
        ("no parent", home.join("no/such")),
        ("in the repo", f.root().join("personal/x")),
        ("in the repo by a link", home.join("alias/x")),
        ("in its git directory", f.root().join(".git/x")),
        ("in a Harness", harness.join("x")),
        ("in the state directory", state.join("x")),
    ];
    for (case, dest) in refused {
        let result = recovery::export(f.root(), std::slice::from_ref(&harness), &ids, &dest);
        assert!(matches!(result, Err(Error::Invalid(_))), "{case}: {result:?}");
    }
    assert!(recovery::export(f.root(), &[], &[], &home.join("none")).is_err(), "nothing chosen");
    recovery::export(f.root(), &[harness], &ids, &home.join("empty")).unwrap();
    assert!(home.join("empty").join(recovery::MANIFEST).is_file());
}

/// A failure anywhere on the way leaves nothing behind.
#[test]
fn a_failed_export_leaves_nothing() {
    let f = Fixture::new();
    let ids = f.restore(&["a", "b"], "Edited.\n");
    let parent = f.home.path().join("out");
    fs::create_dir(&parent).unwrap();
    let export = || recovery::export(f.root(), &[], &ids, &parent.join("export"));
    let recording = failpoints::record();
    export().unwrap();
    let hits = recording.hits();
    drop(recording);
    fs::remove_dir_all(parent.join("export")).unwrap();
    let faults: Vec<_> =
        hits.iter().map(|hit| hit.point).filter(|p| matches!(p, Point::ExportCopy | Point::ExportPublish)).collect();
    assert_eq!(faults, [Point::ExportCopy, Point::ExportCopy, Point::ExportPublish]);
    for nth in 0..faults.len() {
        let mut reached = 0;
        let hook = failpoints::install(move |point, _| {
            if !matches!(point, Point::ExportCopy | Point::ExportPublish) {
                return failpoints::Action::Continue;
            }
            reached += 1;
            match reached == nth + 1 {
                true => failpoints::Action::Fail(std::io::ErrorKind::StorageFull),
                false => failpoints::Action::Continue,
            }
        });
        assert!(export().is_err(), "{nth}");
        drop(hook);
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0, "{nth}");
        assert_eq!(all(f.root()).len(), 2, "{nth}");
    }
    // Written to while it was copied: half of each version is no copy.
    let content = all(f.root())[0].path.clone();
    let result = with_hook(Point::ExportCopy, move |_| write(&content, "Late, and longer.\n"), export);
    assert!(matches!(result, Err(Error::Changed(_))), "{result:?}");
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    export().unwrap();
}

/// What the user chose is all there after a prune, as before.
#[test]
fn a_prune_takes_only_unchanged_entries_of_a_group() {
    let f = Fixture::new();
    f.restore(&["a", "b"], "Edited.\n");
    assert!(recovery::prune(after_grace()).unwrap().is_empty());
    assert_eq!(all(f.root()).len(), 2);
}
