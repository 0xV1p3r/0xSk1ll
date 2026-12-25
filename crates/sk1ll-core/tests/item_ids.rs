use sk1ll_core::baseline_check::check_tree;
use sk1ll_core::content::{item_ids_at, item_ids_on_disk};
use sk1ll_core::{ItemRef, Repo};
use sk1ll_testkit::{Home, SkillsRepo};

#[test]
fn the_baseline_rejection_names_missing_and_shared_item_ids() {
    let home = Home::new();
    let _entered = home.enter();
    let fixture = SkillsRepo::new();
    for name in ["a", "b"] {
        fixture.write(&format!("personal/{name}/SKILL.md"), "Skill.\n");
        fixture.write(&format!("personal/{name}/.sk1ll-id"), "same\n");
    }
    fixture.write("instructions/r.md", "No ID.\n");
    fixture.write("imported/web/SKILL.md", "Web.\n");
    fixture.write("sk1ll.toml", "[import.web]\nsource = 'github:o/r'\n");
    fixture.commit_all("missing and duplicate IDs");

    let error = check_tree(fixture.root(), "HEAD", |_, _| true).unwrap().unwrap();
    for expected in [
        "skill:web (sk1ll.toml [import.web]) has no Item ID",
        "rule:r (instructions/r.md) has no Item ID",
        "skill:a (personal/a/.sk1ll-id)",
        "skill:b (personal/b/.sk1ll-id)",
        "Run `sk1ll repair-ids`, commit the repaired items and push again",
    ] {
        assert!(error.contains(expected), "{error}");
    }
    fixture.open().repair_ids().unwrap();
    fixture.commit_all("repaired");
    assert_eq!(check_tree(fixture.root(), "HEAD", |_, _| true).unwrap(), None);
}

/// Machines count every Import the manifest declares, so the check does too:
/// one whose files are missing, and one a personal skill of its name hides.
#[test]
fn an_import_without_listed_files_still_may_not_share_its_item_id() {
    for (import, shared) in [
        ("web", "skill:pdf (personal/pdf/.sk1ll-id), skill:web (sk1ll.toml [import.web]) share the Item ID `same`"),
        ("pdf", "skill:pdf (personal/pdf/.sk1ll-id), skill:pdf (sk1ll.toml [import.pdf]) share the Item ID `same`"),
    ] {
        let home = Home::new();
        let _entered = home.enter();
        let fixture = SkillsRepo::new();
        fixture.write("personal/pdf/SKILL.md", "Skill.\n");
        fixture.write("personal/pdf/.sk1ll-id", "same\n");
        let manifest = |id: &str| format!("[import.{import}]\nsource = 'github:o/r'\n{id}");
        fixture.write("sk1ll.toml", &manifest("id = 'same'\n"));
        fixture.commit_all("shared");
        let error = check_tree(fixture.root(), "HEAD", |_, _| true).unwrap().unwrap();
        assert!(error.contains(shared), "{error}");
        fixture.open().repair_ids().unwrap();
        fixture.commit_all("repaired");
        assert_eq!(check_tree(fixture.root(), "HEAD", |_, _| true).unwrap(), None);
        // Without files it isn't an item that needs an ID yet.
        fixture.write("sk1ll.toml", &manifest(""));
        fixture.commit_all("no ID");
        assert_eq!(check_tree(fixture.root(), "HEAD", |_, _| true).unwrap(), None);
    }
}

/// The skills repo may be a subdirectory of a larger worktree.
#[test]
fn a_skills_repo_in_a_subdirectory_is_checked_by_its_own_tree() {
    let home = Home::new();
    let _entered = home.enter();
    let tmp = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| sk1ll_testkit::write(&tmp.path().join(rel), text);
    let commit = |message: &str| {
        sk1ll_testkit::git::git(tmp.path(), &["add", "--all"]);
        sk1ll_testkit::git::git(tmp.path(), &["commit", "--quiet", "-m", message]);
    };
    let check = || check_tree(&tmp.path().join("skills"), "HEAD", |_, _| true).unwrap();
    sk1ll_testkit::git::git(tmp.path(), &["init", "--quiet"]);
    write("skills/sk1ll.toml", "");
    write("skills/instructions/r.md", "---\nid: r\n---\nRule.\n");
    commit("complete");
    assert_eq!(check(), None);
    write("skills/instructions/r.md", "No ID.\n");
    commit("no ID");
    assert!(check().unwrap().contains("rule:r (instructions/r.md) has no Item ID"));
}

#[test]
fn item_id_discovery_agrees_between_git_and_the_working_tree() {
    let home = Home::new();
    let _entered = home.enter();
    let fixture = SkillsRepo::new();
    let repo = fixture.open();
    repo.create_item("skill", "made", "").unwrap();
    repo.create_item("rule", "made", "").unwrap();
    for file in ["personal/hand/SKILL.md", "imported/hand/SKILL.md", "imported/pdf/SKILL.md"] {
        fixture.write(file, "Skill.\n");
    }
    fixture.write("instructions/hand.md", "Rule.\n");
    fixture.write("instructions/long.md", &format!("---\nid: long-id\n---\n{}", "x".repeat(2 * 1024 * 1024)));
    fixture.write("sk1ll.toml", "[import.pdf]\nsource = 'github:o/r'\nid = 'pdf-id'\n");
    let head = fixture.commit_all("record the skills repo layout");
    let on_disk = item_ids_on_disk(repo.root()).unwrap();
    assert_eq!(item_ids_at(repo.root(), &head).unwrap(), on_disk);
    assert_eq!(on_disk[&ItemRef::Skill("pdf".into())].as_ref().unwrap().to_string(), "pdf-id");
    assert_eq!(on_disk[&ItemRef::Rule("long".into())].as_ref().unwrap().to_string(), "long-id");
    assert!(on_disk[&ItemRef::Skill("made".into())].is_some());
    assert_eq!(on_disk[&ItemRef::Skill("hand".into())], None);
    let listed = Repo::open(repo.root()).unwrap().item_ids().unwrap();
    assert_eq!(listed.into_iter().collect::<std::collections::BTreeMap<_, _>>(), on_disk);
}
