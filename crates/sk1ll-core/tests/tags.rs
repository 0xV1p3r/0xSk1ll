//! `tags.toml`: editing an item's tags, and tags following their item.

mod common;

use common::{Scratch, commit_all, write};
use sk1ll_core::tags::{EditTags, TAGS_FILE, edit, edit_many};
use sk1ll_core::{Assignment, Error, ItemRef, Repo, content};
use std::{collections::BTreeMap, fs};

fn change(item: ItemRef, add: &[&str], remove: &[&str]) -> EditTags {
    let owned = |tags: &[&str]| tags.iter().map(|tag| tag.to_string()).collect();
    EditTags { item, add: owned(add), remove: owned(remove) }
}

fn skill(name: &str) -> ItemRef {
    ItemRef::Skill(name.into())
}

/// The tags the Library shows for `name`.
fn shown(repo: &Repo, name: &str) -> Vec<String> {
    let items = content::list(repo, &BTreeMap::new(), &Assignment::default(), Some("HEAD")).unwrap();
    items.into_iter().find(|item| item.name == name).unwrap().tags
}

#[test]
fn tags_follow_an_item_and_never_touch_its_files() {
    let tmp = Scratch::new();
    let mut repo = tmp.init();
    repo.create_item("skill", "pdf", "PDF").unwrap();
    repo.create_item("rule", "style", "").unwrap();
    write(&repo.imported_dir().join("web/SKILL.md"), "---\nname: web\n---\nVendored.");
    write(&repo.root().join("sk1ll.toml"), "[import.web]\nid = \"web-id\"\nsource = 'github:o/r'\n");
    repo = Repo::open(repo.root()).unwrap();
    commit_all(repo.root(), "baseline");
    let files = |repo: &Repo| common::git(repo.root(), &["status", "--porcelain", "-uall"]);

    let saved = edit(&repo, &change(skill("web"), &[" Web ", "web", "Front End"], &[])).unwrap();
    assert_eq!(saved.tags, ["front end", "web"]);
    edit(&repo, &change(skill("pdf"), &["docs"], &[])).unwrap();
    edit(&repo, &change(ItemRef::Rule("style".into()), &["docs", "tone"], &[])).unwrap();
    assert_eq!(files(&repo).trim(), format!("?? {TAGS_FILE}"));
    assert_eq!(shown(&repo, "web"), ["front end", "web"]);
    assert_eq!(shown(&repo, "style"), ["docs", "tone"]);

    repo.rename_item("skill", "pdf", "documents").unwrap();
    assert_eq!(shown(&repo, "documents"), ["docs"]);
    repo.fork("web").unwrap();
    assert_eq!(shown(&repo, "web"), ["front end", "web"]);

    // A deleted item's tags wait for its Restore.
    commit_all(repo.root(), "tagged");
    fs::remove_dir_all(repo.personal_dir().join("documents")).unwrap();
    edit(&repo, &change(skill("web"), &[], &["WEB", "not there"])).unwrap();
    common::git(repo.root(), &["checkout", "--", "personal/documents"]);
    assert_eq!(shown(&repo, "documents"), ["docs"]);
    assert_eq!(shown(&repo, "web"), ["front end"]);
}

#[test]
fn an_edit_keeps_the_rest_of_the_file_and_refuses_what_it_cannot_save() {
    let tmp = Scratch::new();
    let repo = tmp.init();
    repo.create_item("skill", "pdf", "PDF").unwrap();
    write(&repo.personal_dir().join("bare/SKILL.md"), "no id");
    let path = repo.root().join(TAGS_FILE);
    let kept = "# Mine.\n[tags]\nelsewhere = [\"Kept\"] # as is\n";
    write(&path, kept);
    edit(&repo, &change(skill("pdf"), &["docs"], &[])).unwrap();
    assert!(common::read(&path).starts_with(kept));
    edit(&repo, &change(skill("pdf"), &[], &["docs"])).unwrap();
    assert_eq!(common::read(&path), kept);

    let long = "x".repeat(41);
    let many: Vec<String> = (0..21).map(|i| format!("t{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    for (item, add, message) in [
        ("pdf", vec![" "], "invalid tag"),
        ("pdf", vec!["a,b"], "invalid tag"),
        ("pdf", vec!["a\nb"], "invalid tag"),
        ("pdf", vec![long.as_str()], "invalid tag"),
        ("pdf", many, "at most 20 tags"),
        ("missing", vec!["docs"], "no Skill or Rule"),
        ("bare", vec!["docs"], "no Item ID"),
    ] {
        let error = edit(&repo, &change(skill(item), &add, &[])).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
        assert_eq!(common::read(&path), kept);
    }

    for broken in ["<<<<<<< HEAD\n", "[tags]\nx = \"docs\"\n", "[tags]\nx = [\"a,b\"]\n", "[tag]\n"] {
        write(&path, broken);
        assert!(matches!(edit(&repo, &change(skill("pdf"), &["docs"], &[])), Err(Error::Parse { .. })), "{broken}");
        assert_eq!(common::read(&path), broken);
        assert!(shown(&repo, "pdf").is_empty(), "the Library still lists the item");
    }
}

#[test]
fn a_renamed_item_keeps_its_tags_beside_the_deleted_old_name() {
    // The old name is listed before the new one, then after it.
    for to in ["reader", "a-reader"] {
        let tmp = Scratch::new();
        let repo = tmp.init();
        repo.create_item("skill", "pdf", "PDF").unwrap();
        edit(&repo, &change(skill("pdf"), &["docs"], &[])).unwrap();
        commit_all(repo.root(), "baseline");
        repo.rename_item("skill", "pdf", to).unwrap();
        assert_eq!(
            (shown(&repo, to), shown(&repo, "pdf")),
            (vec!["docs".to_string()], vec!["docs".to_string()]),
            "{to}"
        );
    }
}

#[test]
fn an_item_id_spelled_twice_is_refused_rather_than_edited_in_one_place() {
    let tmp = Scratch::new();
    let repo = tmp.init();
    write(&repo.personal_dir().join("pdf/SKILL.md"), "PDFs.");
    write(&repo.personal_dir().join("pdf/.sk1ll-id"), "pdf-id\n");
    let text = "[tags]\n\" pdf-id\" = [\"a\"]\npdf-id = [\"b\"]\n";
    write(&repo.root().join(TAGS_FILE), text);
    let error = edit(&repo, &change(skill("pdf"), &["fresh"], &[])).unwrap_err();
    assert!(error.to_string().contains("\"pdf-id\" is there twice"), "{error}");
    assert_eq!(fs::read_to_string(repo.root().join(TAGS_FILE)).unwrap(), text);
}

#[test]
fn several_items_are_tagged_in_one_write_or_not_at_all() {
    let tmp = Scratch::new();
    let repo = tmp.init();
    for name in ["pdf", "web", "full"] {
        repo.create_item("skill", name, "").unwrap();
    }
    let twenty: Vec<String> = (0..20).map(|i| format!("t{i:02}")).collect();
    edit_many(&repo, &[skill("full")], &twenty, &[]).unwrap();
    edit(&repo, &change(skill("web"), &["old"], &[])).unwrap();
    let path = repo.root().join(TAGS_FILE);
    let before = common::read(&path);

    let docs = ["Docs".to_string()];
    for (other, why) in [("full", "`skill:full` would have 21"), ("gone", "no Skill or Rule `skill:gone`")] {
        let error = edit_many(&repo, &[skill("pdf"), skill(other)], &docs, &[]).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
        assert_eq!(common::read(&path), before, "{other}");
    }
    let done = edit_many(&repo, &[skill("web"), skill("pdf"), skill("web")], &docs, &["OLD".into()]).unwrap();
    let tags: Vec<_> = done.iter().map(|d| (d.item.name(), d.tags.join(","))).collect();
    let docs = || "docs".to_string();
    assert_eq!(tags, [("web", docs()), ("pdf", docs()), ("web", docs())]);
    assert_eq!(shown(&repo, "web"), ["docs"]);
}
