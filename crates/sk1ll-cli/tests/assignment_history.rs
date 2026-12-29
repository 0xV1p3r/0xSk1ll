//! `sk1ll assignments`: history, comparisons, undo, restore and snapshots.

mod common;

use common::{RunningDaemon, run, run_on, runtime, with_pdf};
use sk1ll_core::Assignment;
use sk1ll_testkit::Machine;

fn ok(m: &Machine, args: &[&str]) -> String {
    run(m, args).unwrap()
}

fn refused(m: &Machine, args: &[&str]) -> String {
    run(m, args).unwrap_err()
}

fn saved(m: &Machine) -> Assignment {
    Assignment::load(&m.assignment()).unwrap()
}

#[test]
fn a_change_is_listed_shown_undone_and_brought_back() {
    let m = with_pdf();
    let pdf = m.root().join("h/pdf/SKILL.md");
    ok(&m, &["sync"]);
    assert!(refused(&m, &["assignments", "undo", "--yes"]).contains("no change of the Assignment is recorded yet"));
    let before = saved(&m);
    ok(&m, &["assign", "h", "skill", "pdf", "off"]);
    let off = saved(&m);
    assert!(!pdf.exists());

    let history = ok(&m, &["assignments", "history"]);
    let lines: Vec<_> = history.lines().collect();
    assert_eq!(lines.len(), 2, "{history}");
    assert!(lines[0].contains("this Machine") && lines[0].ends_with("h: 1 value skill:pdf"), "{history}");
    assert!(lines[1].ends_with("the history starts"), "{history}");
    let revision = lines[0].split_whitespace().next().unwrap();
    let shown = ok(&m, &["assignments", "show", revision]);
    assert!(shown.contains("skill:pdf: following the default -> off (is then off)"), "{shown}");
    assert!(ok(&m, &["assignments", "history", "--origin", "hand-edit"]).contains("no such change"));

    let undo = ["assignments", "undo"];
    let dry = ok(&m, &["assignments", "undo", "--dry-run"]);
    assert!(dry.contains("off -> following the default (is then on)") && dry.contains("+ h"), "{dry}");
    let json: serde_json::Value =
        serde_json::from_str(&ok(&m, &["assignments", "undo", "--dry-run", "--json"])).unwrap();
    assert_eq!(json["changes"]["harnesses"][0]["harness"], "h");
    assert!(refused(&m, &undo).contains("requires terminal confirmation or `--yes`"));
    assert_eq!(saved(&m), off, "nothing yet");
    ok(&m, &["assignments", "undo", "--yes"]);
    assert_eq!(saved(&m), before);
    assert!(pdf.exists());
    // The latest change is the undo now.
    ok(&m, &["assignments", "undo", "-y"]);
    assert_eq!(saved(&m), off);
    let history = ok(&m, &["assignments", "history", "--limit", "1"]);
    assert!(history.contains("undo of") && history.contains("older ones: `--before"), "{history}");
}

#[test]
fn an_undo_names_what_changed_since_and_takes_it_back_only_when_told() {
    let m = with_pdf();
    ok(&m, &["sync"]);
    ok(&m, &["assign", "h", "skill", "pdf", "off"]);
    let history = ok(&m, &["assignments", "history", "--limit", "1", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&history).unwrap();
    let revision = json["changes"][0]["revision"].to_string();
    ok(&m, &["assign", "h", "skill", "pdf", "on"]);
    let on = saved(&m);
    let left = ok(&m, &["assignments", "undo", &revision, "--yes"]);
    assert!(left.contains("changed since: skill:pdf in h is on now, left alone"), "{left}");
    assert_eq!(saved(&m), on);
    let taken = ok(&m, &["assignments", "undo", &revision, "--include-changed", "--yes"]);
    assert!(taken.contains("goes back too"), "{taken}");
    assert!(saved(&m).harness("h").skills.is_empty());
}

#[test]
fn snapshots_are_saved_compared_restored_and_deleted() {
    let m = with_pdf();
    ok(&m, &["sync"]);
    let snapshot = |args: &[&str]| run(&m, &[&["assignments", "snapshot"], args].concat());
    assert!(snapshot(&["list"]).unwrap().contains("no Assignment snapshots"));
    assert!(snapshot(&["save", "all on"]).unwrap().contains("as `all on`"));
    ok(&m, &["assign", "h", "--all", "off"]);
    assert!(snapshot(&["save", "7"]).is_ok());
    assert!(snapshot(&["save", "7"]).unwrap_err().contains("already"));
    let diff = ok(&m, &["assignments", "diff", "all on", "snapshot:7"]);
    assert!(diff.contains("new skills: on -> off"), "{diff}");
    assert_eq!(ok(&m, &["assignments", "diff", "snapshot:7"]).trim(), "no difference");
    ok(&m, &["assignments", "restore", "all on", "--yes"]);
    assert!(saved(&m).harness("h").new_skills_default);
    assert!(ok(&m, &["assignments", "restore", "all on", "--yes"]).contains("no difference"));
    assert!(refused(&m, &["assignments", "restore", "nope", "--yes"]).contains("no Assignment snapshot is called"));
    assert!(refused(&m, &["assignments", "restore", "now", "--yes"]).contains("already"));

    snapshot(&["rename", "7", "all off"]).unwrap();
    assert!(snapshot(&["delete", "all off"]).unwrap_err().contains("--yes"));
    let before = saved(&m);
    snapshot(&["delete", "all off", "--yes"]).unwrap();
    assert_eq!(saved(&m), before);
    let list = snapshot(&["list"]).unwrap();
    assert!(list.contains("all on") && !list.contains("all off"), "{list}");
}

#[test]
fn the_daemon_and_the_commands_share_one_history() {
    let m = with_pdf();
    ok(&m, &["sync"]);
    runtime().block_on(async {
        let daemon = RunningDaemon::start(&m, m.repo.root()).await;
        run_on(&m, &daemon.socket, &["assign", "h", "skill", "pdf", "off"]).unwrap();
        let there = run_on(&m, &daemon.socket, &["assignments", "history"]).unwrap();
        assert_eq!(there.lines().count(), 2, "{there}");
        // Read while the daemon holds the engine, by an engine of its own.
        let here = ok(&m, &["assignments", "history"]);
        assert_eq!(here.lines().count(), 2, "{here}");
        run_on(&m, &daemon.socket, &["assignments", "undo", "--yes"]).unwrap();
        assert!(m.root().join("h/pdf/SKILL.md").exists());
    });
}
