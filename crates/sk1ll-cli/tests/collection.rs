//! `sk1ll collection`, and what the other commands say of collections.

mod common;

use common::{RunningDaemon, run, run_on, runtime, with_pdf};
use sk1ll_core::Assignment;
use sk1ll_testkit::{Machine, Rule, Skill};

fn ok(m: &Machine, args: &[&str]) -> String {
    run(m, args).unwrap()
}

/// `h` starts with everything off, and the repo has `pdf`, `web` and a rule.
fn machine() -> Machine {
    let m = with_pdf();
    m.repo.skill(Skill::new("web").id("web-id"));
    m.repo.rule(Rule::new("style").id("style-id"));
    ok(&m, &["assign", "h", "--all", "off"]);
    m
}

fn has(m: &Machine, name: &str) -> bool {
    m.root().join("h").join(name).join("SKILL.md").exists()
}

fn saved(m: &Machine) -> Assignment {
    Assignment::load(&m.assignment()).unwrap()
}

#[test]
fn a_collection_is_made_changed_and_turned_on_by_name() {
    let m = machine();
    assert!(ok(&m, &["collection", "list"]).contains("no collections"));
    let made = ok(&m, &["collection", "create", "Docs", "pdf", "rule:style", "--description", "For writing"]);
    assert!(made.contains("created collection `Docs` (") && made.contains("2 items in the draft"), "{made}");
    assert!(ok(&m, &["draft"]).contains("collections.toml"));
    assert!(ok(&m, &["collection", "add", "docs", "web"]).contains("holds 3 items now"));
    assert!(ok(&m, &["collection", "remove", "docs", "style"]).contains("holds 2 items now"));

    ok(&m, &["assign", "h", "skill", "web", "off"]);
    let on = ok(&m, &["collection", "on", "docs", "--harness", "h"]);
    assert!(on.contains("h: collection `Docs` on\n"), "{on}");
    assert!(on.contains("1 item keeps a setting of its own, which wins; `--clear-items` removes that"), "{on}");
    assert!(has(&m, "pdf") && !has(&m, "web"));
    let shown = ok(&m, &["collection", "show", "docs"]);
    assert!(shown.contains("For writing") && shown.contains("  skill:pdf\n  skill:web\n"), "{shown}");
    assert!(shown.contains("h: on, but 1 item keeps a setting of its own there"), "{shown}");
    let explained = ok(&m, &["explain", "web"]);
    assert!(explained.contains("off: set for this item, which wins over its collections (`Docs` on)"), "{explained}");

    // In one write, which one undo takes back.
    let before = saved(&m);
    let on = ok(&m, &["collection", "on", "docs", "--harness", "h", "--clear-items"]);
    assert!(on.contains("removed the setting 1 item had"), "{on}");
    assert!(has(&m, "web"));
    let explained = ok(&m, &["explain", "web"]);
    assert!(explained.contains("on: by its collection `Docs`; nothing is set for the item itself"), "{explained}");
    ok(&m, &["assignments", "undo", "--yes"]);
    assert_eq!(saved(&m), before);

    ok(&m, &["collection", "off", "docs", "--harness", "h"]);
    assert!(!has(&m, "pdf"));
    let history = ok(&m, &["assignments", "history", "--item", "collection:docs", "--limit", "1"]);
    assert!(history.contains("h: 1 value collection:Docs"), "{history}");
    let revision = history.split_whitespace().next().unwrap();
    let change = ok(&m, &["assignments", "show", revision]);
    assert!(change.contains("collection:Docs: on -> off"), "{change}");
    assert!(change.contains("skill:pdf: follows its collections (is then off)"), "{change}");
    assert!(change.contains("these are its items as they are now"), "{change}");

    ok(&m, &["collection", "rename", "docs", "Writing"]);
    ok(&m, &["collection", "describe", "writing", ""]);
    let list = ok(&m, &["collection", "list"]);
    assert!(list.starts_with("Writing") && list.contains("2 items") && list.contains("off in h"), "{list}");
    assert!(run(&m, &["collection", "delete", "writing"]).unwrap_err().contains("--yes"));
    ok(&m, &["collection", "delete", "writing", "--yes"]);
    let list = ok(&m, &["collection", "list"]);
    assert!(list.contains("no collection here has the ID") && list.contains("off in h"), "{list}");
    let id = saved(&m).harness("h").collections.keys().next().unwrap().to_string();
    assert!(run(&m, &["collection", "on", &id, "--harness", "h"]).unwrap_err().contains("no collection"));
    ok(&m, &["collection", "unset", &id, "--harness", "h"]);
    assert!(saved(&m).harness("h").collections.is_empty());
}

#[test]
fn what_others_require_is_not_taken_away_unasked() {
    let m = machine();
    ok(&m, &["collection", "create", "Docs", "web"]);
    ok(&m, &["collection", "on", "docs", "--harness", "h", "--clear-items"]);
    ok(&m, &["assign", "h", "skill", "pdf", "on"]);
    ok(&m, &["requires", "pdf", "web"]);
    // Neither takes anything away.
    ok(&m, &["collection", "add", "docs", "style"]);
    ok(&m, &["collection", "remove", "docs", "style"]);
    for args in [
        &["collection", "off", "docs", "--harness", "h"][..],
        &["collection", "unset", "docs", "--harness", "h"],
        &["collection", "remove", "docs", "web"],
    ] {
        let error = run(&m, args).unwrap_err();
        assert!(error.contains("h: skill:pdf requires skill:web, which would be off"), "{args:?}: {error}");
        assert!(error.contains("--yes") && has(&m, "web"), "{args:?}: {error}");
        ok(&m, &[args, &["--yes"]].concat());
        assert!(!has(&m, "web"), "{args:?}");
        ok(&m, &["collection", "add", "docs", "web"]);
        ok(&m, &["collection", "on", "docs", "--harness", "h"]);
    }
}

#[test]
fn what_cannot_be_told_apart_or_found_is_refused() {
    let m = machine();
    let text =
        "[collections.c1]\nname = \"Docs\"\nitems = [\"web-id\", \"gone-id\"]\n[collections.c2]\nname = \"docs\"\n";
    m.repo.write("collections.toml", text);
    for (args, why) in [
        (&["collection", "on", "docs", "--harness", "h"][..], "say which by its ID: c1 (Docs), c2 (docs)"),
        (&["collection", "show", "nope"], "no collection `nope`"),
        (&["collection", "create", "DOCS"], "already"),
        (&["collection", "add", "c1", "nope"], "no skill or rule named `nope`"),
        (&["collection", "remove", "c1", "pdf"], "`pdf` isn't in the collection `Docs`"),
        (&["collection", "on", "c1", "--harness", "nope"], "nope"),
    ] {
        let error = run(&m, args).unwrap_err();
        assert!(error.contains(why), "{args:?}: {error}");
        assert_eq!(m.repo.read("collections.toml"), text);
    }
    assert!(ok(&m, &["collection", "show", "c1"]).contains("gone-id (no item here has this ID"));
    assert!(run(&m, &["lint"]).unwrap_err().contains("duplicate-collection"));
    ok(&m, &["collection", "remove", "c1", "gone-id"]);
    runtime().block_on(async {
        let daemon = RunningDaemon::start(&m, m.repo.root()).await;
        run_on(&m, &daemon.socket, &["collection", "on", "c1", "--harness", "h"]).unwrap();
        assert!(has(&m, "web"));
    });
    m.repo.write("collections.toml", "nonsense");
    for args in [&["collection", "list"][..], &["collection", "add", "c1", "pdf"]] {
        assert!(run(&m, args).unwrap_err().contains("can't be read"), "{args:?}");
    }
}

#[test]
fn several_items_are_tagged_at_once() {
    let m = machine();
    let out = ok(&m, &["tag", "pdf", "docs", "--also", "web,rule:style"]);
    assert_eq!(out, "skill:pdf: docs\nskill:web: docs\nrule:style: docs\n");
    assert!(run(&m, &["tag", "pdf", "more", "--also", "nope"]).unwrap_err().contains("`nope`"));
    assert_eq!(ok(&m, &["tag", "pdf", "--also", "web"]), "skill:pdf: docs\nskill:web: docs\n");
}

#[test]
fn a_configuration_file_says_what_its_collections_do_here() {
    let m = machine();
    ok(&m, &["collection", "create", "Docs", "pdf"]);
    ok(&m, &["collection", "on", "docs", "--harness", "h"]);
    let file = m.root().join("config.toml");
    ok(&m, &["config", "export", file.to_str().unwrap()]);
    ok(&m, &["collection", "unset", "docs", "--harness", "h"]);
    let preview = ok(&m, &["config", "restore", file.to_str().unwrap(), "--dry-run"]);
    assert!(preview.contains("h: collection Docs on; on pdf"), "{preview}");
    std::fs::remove_file(m.repo.root().join("collections.toml")).unwrap();
    let preview = ok(&m, &["config", "restore", file.to_str().unwrap(), "--dry-run"]);
    assert!(preview.contains("h: collection Docs on\n") && preview.contains("    collection Docs\n"), "{preview}");
}
