//! `sk1ll list` with filters, `sk1ll favorite`, `sk1ll pin` and
//! `sk1ll searches`.
mod common;

use common::*;
use sk1ll_testkit::{Rule, Skill, text, write};

/// The names a list prints, in order.
fn names(out: &str) -> Vec<&str> {
    out.lines().map(|line| line.split_whitespace().next().unwrap()).collect()
}

#[test]
fn items_are_marked_filtered_sorted_and_searched_for() {
    let machine = with_pdf();
    machine.repo.skill(Skill::new("pdf").id("pdf-id").description(Some("Fill forms")));
    machine.repo.skill(Skill::new("web").id("web-id").description(Some("Fetch pages")));
    machine.repo.rule(Rule::new("style").id("style-id").body("Be brief.\n"));
    machine
        .repo
        .write("collections.toml", "[collections.work-id]\nname = \"Work\"\nitems = [\"web-id\", \"style-id\"]\n");
    machine.repo.commit_all("items");
    let on = |args: &[&str]| run(&machine, args).unwrap();
    let plain = on(&["list"]);
    assert_eq!(names(&plain), ["pdf", "web", "style"]);

    assert_eq!(on(&["favorite"]), "no favorites\n");
    on(&["favorite", "web", "rule:style"]);
    on(&["pin", "pdf", "web"]);
    on(&["pin", "style", "--before", "pdf"]);
    assert_eq!(on(&["pin"]), "rule:style\nskill:pdf\nskill:web\n");
    on(&["pin", "pdf", "--remove"]);
    assert_eq!(on(&["list"]), plain, "marks leave the plain list as it is");
    for (args, message) in [
        (&["favorite", "nope"][..], "no skill or rule named `nope`"),
        (&["pin", "web", "--before", "pdf"], "isn't pinned"),
        (&["list", "--collection", "nope"], "no collection `nope`"),
    ] {
        let error = run(&machine, args).unwrap_err();
        assert!(error.contains(message), "{args:?}: {error}");
    }

    machine.repo.skill(Skill::new("web").id("web-id").description(None).body("See [x](gone.md).\n"));
    on(&["tag", "pdf", "docs"]);
    on(&["assign", "h", "skill", "pdf", "off"]);
    for (filter, expected) in [
        (&["--favorites"][..], &["web", "style"][..]),
        (&["--pinned"], &["style", "web"]),
        (&["--pinned", "--sort", "name", "--reverse"], &["web", "style"]),
        (&["--tag", "Docs"], &["pdf"]),
        (&["--type", "rule"], &["style"]),
        (&["--collection", "work"], &["web", "style"]),
        (&["--harness", "h", "--favorites"], &["web"]),
        (&["--placement", "unassigned"], &["pdf", "style"]),
        // Without a Daemon nothing says where an item is.
        (&["--placement", "unplaced"], &[]),
        (&["--placement", "unknown"], &["web"]),
        (&["--search", "brief"], &["style"]),
        (&["--search", "forms"], &["pdf"]),
        (&["--search", "forms", "--favorites"], &[]),
        (&["--changed-within", "1"], &["pdf", "web", "style"]),
    ] {
        let out = on(&[&["list"], filter].concat());
        assert_eq!(names(&out), expected, "{filter:?}");
    }
    let output = command(&machine, &["list", "--placement", "unknown"]).output().unwrap();
    assert!(text(&output).contains("no Daemon runs"), "{}", text(&output));
    assert!(on(&["list", "--sort", "changed"]).lines().next().unwrap().contains("(Draft)"));
    let json: serde_json::Value = serde_json::from_str(&on(&["list", "--json", "--pinned"])).unwrap();
    assert_eq!(json["skills"][0]["name"], "web");
    assert_eq!(json["skills"][0]["library"]["changed"]["source"], "draft");
    assert_eq!(json["rules"][0]["library"]["placement"], "unassigned");

    // A saved search is its words and filters, not what they found.
    on(&["searches", "save", "Mine", "--favorites", "--collection", "Work", "--search", "be brief"]);
    let error = run(&machine, &["searches", "save", "mine", "--pinned"]).unwrap_err();
    assert!(error.contains("--replace"), "{error}");
    assert!(run(&machine, &["searches", "save", "Empty"]).unwrap_err().contains("nothing to save"));
    assert!(on(&["searches"]).ends_with(" --search 'be brief' --collection Work --favorites\n"));
    assert_eq!(names(&on(&["searches", "run", "mine"])), ["style"]);
    on(&["favorite", "style", "--remove"]);
    assert_eq!(on(&["searches", "run", "mine"]), "");
    on(&["searches", "delete", "mine"]);
    assert!(run(&machine, &["searches", "run", "mine"]).unwrap_err().contains("no saved search named"));

    // The marks of an item that is gone are kept.
    std::fs::remove_dir_all(machine.repo.root().join("personal/web")).unwrap();
    assert_eq!(on(&["pin"]), "rule:style\nweb-id (not in this repo; kept)\n");
    on(&["favorite", "web-id", "--remove"]);

    write(&machine.assignment().with_file_name("library.json"), "{");
    let output = command(&machine, &["pin"]).output().unwrap();
    assert!(output.status.success() && text(&output).contains("can't be read"), "{}", text(&output));
}

#[test]
fn the_daemon_knows_what_is_placed() {
    let machine = with_pdf();
    runtime().block_on(async {
        let daemon = RunningDaemon::start(&machine, machine.repo.root()).await;
        let on = |args: &[&str]| run_on(&machine, &daemon.socket, args).unwrap();
        on(&["sync"]);
        assert_eq!(names(&on(&["list", "--placement", "placed"])), ["pdf"]);
        write(&machine.root().join("h/pdf/SKILL.md"), "by hand");
        sk1ll_testkit::eventually(|| async { (!on(&["list", "--placement", "unplaced"]).is_empty()).then_some(()) })
            .await;
    });
}
