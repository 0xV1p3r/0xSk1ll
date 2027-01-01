//! Collections: the file they are in, and what they make of an Assignment.
mod common;

use common::Scratch;
use sk1ll_core::assignment::{ExistingItems, Toggle, ToggleKind};
use sk1ll_core::collections::{self, CreateCollection, Decided, EditCollection};
use sk1ll_core::{Assignment, Collection, Collections, HarnessAssignment, ItemId};

fn id(s: &str) -> ItemId {
    s.parse().unwrap()
}

fn all() -> Collections {
    let collection = |name: &str, items: &[&str]| Collection {
        id: id(name),
        name: name.into(),
        description: None,
        items: items.iter().map(|s| id(s)).collect(),
    };
    Collections::default().with(collection("A", &["x", "both"])).with(collection("B", &["y", "both"]))
}

/// Each row: the collections set in a Harness, the item's toggle, and what
/// the item `both`, in A and B, gets where the default is on, then off.
#[test]
fn a_toggle_overrules_the_collections_which_overrule_the_default() {
    use Decided::{Collection, Default, Toggle};
    for (set, toggle, on, off) in [
        (&[][..], None, (true, Default), (false, Default)),
        (&[("A", true)], None, (true, Collection), (true, Collection)),
        (&[("A", false)], None, (false, Collection), (false, Collection)),
        // One that is on wins over one that is off.
        (&[("A", false), ("B", true)], None, (true, Collection), (true, Collection)),
        (&[("A", false), ("B", false)], None, (false, Collection), (false, Collection)),
        (&[("A", true)], Some(false), (false, Toggle), (false, Toggle)),
        (&[("A", false)], Some(true), (true, Toggle), (true, Toggle)),
        // No such collection (any more): it decides nothing.
        (&[("gone", false)], None, (true, Default), (false, Default)),
    ] {
        for (default, expected) in [(true, on), (false, off)] {
            for rule in [false, true] {
                let mut h = HarnessAssignment::uniform(default);
                h.collections = set.iter().map(|(c, on)| (id(c), *on)).collect();
                let toggles = if rule { &mut h.rules } else { &mut h.skills };
                toggles.extend(toggle.map(|on| (id("both"), on)));
                let found = all().resolve(&h, rule, Some(&id("both")));
                assert_eq!((found.enabled, found.by), expected, "{set:?} {toggle:?} default {default} rule {rule}");
                assert_eq!(all().resolve(&h, rule, None).by, Default, "without an ID");
            }
        }
    }
}

/// An item that follows a collection keeps following it: a toggle with the
/// old default would take it out of the collection's hands.
#[test]
fn a_changed_default_gives_no_toggle_to_what_a_collection_decides() {
    let mut a = Assignment::default();
    let change = |kind, item_id, value| Toggle { harness: "h", kind, item_id, value: Some(value) };
    let existing = ExistingItems::new([id("x"), id("y"), id("z")], []).with_collections(all());
    let on = id("A");
    a.apply(change(ToggleKind::Collection, Some(&on), true), &existing).unwrap();
    let applied = a.apply(change(ToggleKind::NewSkillsDefault, None, false), &existing).unwrap().unwrap();
    let given: Vec<_> = applied.materialized.iter().map(|m| m.item_id.to_string()).collect();
    assert_eq!(given, ["y", "z"]);
    assert!(a.skill_enabled("h", Some(&id("x")), &all()));
}

#[test]
fn the_file_keeps_comments_and_what_it_was_not_asked_to_change() {
    let scratch = Scratch::new();
    let repo = scratch.init();
    repo.create_item("skill", "pdf", "").unwrap();
    repo.create_item("rule", "style", "").unwrap();
    repo.assign_missing_ids().unwrap();
    let new = CreateCollection {
        name: " Docs ".into(),
        description: Some("For writing".into()),
        items: vec!["skill:pdf".parse().unwrap()],
    };
    let docs = collections::create(&repo, &new).unwrap();
    assert_eq!((docs.name.as_str(), docs.items.len()), ("Docs", 1));
    let taken = CreateCollection { name: "docs".into(), ..Default::default() };
    assert!(collections::create(&repo, &taken).unwrap_err().to_string().contains("already"));

    let path = repo.root().join(collections::COLLECTIONS_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        format!("# mine\n{text}\n[collections.absent]\nname = \"Other\" # kept\nitems = [\"gone\"]\n"),
    )
    .unwrap();
    let rule = "rule:style".parse().unwrap();
    let edit = EditCollection {
        name: Some("Writing".into()),
        description: Some(String::new()),
        add: vec![rule],
        ..EditCollection::new(docs.id.clone())
    };
    let edited = collections::edit(&repo, &edit).unwrap();
    assert_eq!((edited.name.as_str(), edited.description.as_ref(), edited.items.len()), ("Writing", None, 2));
    assert_eq!(Collections::load(repo.root()).unwrap().get(&docs.id), Some(&edited));
    collections::delete(&repo, &docs.id).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("# mine") && text.contains("name = \"Other\" # kept"), "{text}");
    assert_eq!(Collections::load(repo.root()).unwrap().iter().count(), 1);

    // Unreadable, it stops what depends on it, and is never overwritten.
    std::fs::write(&path, "[collections").unwrap();
    assert!(collections::create(&repo, &new).is_err());
    assert!(Collections::for_assignment(repo.root(), &Assignment::default()).unwrap().is_empty());
    let mut set = Assignment::default();
    let toggle = Toggle { harness: "h", kind: ToggleKind::Collection, item_id: Some(&docs.id), value: Some(true) };
    set.apply(toggle, &ExistingItems::default()).unwrap();
    assert!(Collections::for_assignment(repo.root(), &set).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[collections");
}

#[test]
fn a_collection_is_found_by_its_id_or_a_name_only_it_has() {
    let all = [("1", "Rust"), ("2", "Docs"), ("3", "docs"), ("4", "1")].map(|(i, name)| (id(i), name));
    for (wanted, expected) in [
        ("rust", Ok("1")),
        (" Rust ", Ok("1")),
        ("3", Ok("3")),
        ("1", Ok("1")), // an ID before a name
        ("Docs", Err("2 collections are named `Docs`; say which by its ID: 2 (Docs), 3 (docs)")),
        ("nope", Err("no collection `nope`")),
    ] {
        let found = collections::find(all.iter().map(|(id, name)| (id, *name, id.to_string())), wanted);
        let found = found.map_err(|e| e.to_string());
        assert_eq!(found.as_deref().map_err(String::as_str), expected, "{wanted}");
    }
}

/// Membership goes by Item ID: nothing an item goes through ends it.
#[test]
fn a_member_stays_one_through_rename_fork_and_deletion() {
    use common::{commit_all, git, write};
    let scratch = Scratch::new();
    let repo = scratch.init();
    repo.create_item("skill", "pdf", "").unwrap();
    write(&repo.imported_dir().join("web/SKILL.md"), "---\nname: web\n---\nVendored.");
    write(&repo.root().join("sk1ll.toml"), "[import.web]\nid = \"web-id\"\nsource = 'github:o/r'\n");
    let mut repo = sk1ll_core::Repo::open(repo.root()).unwrap();
    let items = ["skill:pdf", "skill:web"].map(|item| item.parse().unwrap()).to_vec();
    let made =
        collections::create(&repo, &CreateCollection { name: "All".into(), items, ..Default::default() }).unwrap();
    commit_all(repo.root(), "baseline");

    repo.rename_item("skill", "pdf", "documents").unwrap();
    repo.fork("web").unwrap();
    commit_all(repo.root(), "renamed and forked");
    std::fs::remove_dir_all(repo.personal_dir().join("documents")).unwrap();
    let edit = EditCollection { description: Some("x".into()), ..EditCollection::new(made.id.clone()) };
    let edited = collections::edit(&repo, &edit).unwrap();
    assert_eq!(edited.items, made.items, "a deleted member is kept");
    git(repo.root(), &["checkout", "--", "personal/documents"]);
    let repo = sk1ll_core::Repo::open(repo.root()).unwrap();
    let members: Vec<_> = repo
        .item_ids()
        .unwrap()
        .into_iter()
        .filter(|(_, id)| id.as_ref().is_some_and(|id| made.items.contains(id)))
        .map(|(item, _)| item.to_string())
        .collect();
    assert_eq!(members, ["skill:documents", "skill:web"]);

    // One that is gone for good is taken out by its ID.
    let gone = made.items.iter().next().unwrap().clone();
    let edit = EditCollection { remove_ids: vec![gone.clone()], ..EditCollection::new(made.id) };
    assert!(!collections::edit(&repo, &edit).unwrap().items.contains(&gone));
}
