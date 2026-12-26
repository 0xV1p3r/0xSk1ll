//! `sk1ll explain`, through the binary.
mod common;

use common::*;
use sk1ll_core::explain::{AssignmentState, Explanation, PlacementState};
use sk1ll_testkit::{Harness, InstructionsFormat, Machine, Rule, Skill, eventually, server::Server, write};

#[test]
fn text_says_where_an_item_stands_and_what_to_run() {
    let mut machine = with_pdf();
    let root = machine.root().to_path_buf();
    machine.add_harness(Harness::copy("t", root.join("t")).instructions(root.join("rules"), InstructionsFormat::Rules));
    machine.repo.rule(Rule::new("pdf").id("rule-id").body("Read PDFs."));
    machine.repo.skill(Skill::new("pdf").id("pdf-id").body("PDFs."));
    run(&machine, &["sync"]).unwrap();
    run(&machine, &["assign", "h", "skill", "pdf", "off"]).unwrap();
    write(&root.join("t/pdf/SKILL.md"), "Edited.");

    let error = run(&machine, &["explain", "pdf"]).unwrap_err();
    assert!(error.contains("say `skill:pdf` or `rule:pdf`"), "{error}");
    let out = run(&machine, &["explain", "skill:pdf"]).unwrap();
    let expected = format!(
        "skill:pdf (Item ID pdf-id)\n\n\
         h\n  off: set for this item\n  not placed\n\n\
         t\n  on: the default for a harness without an Assignment\n  conflict, sync leaves it alone: {0} (copy)\n  \
         ! It was edited by hand in the harness, so sync leaves {0} alone.\n    \
         Adopt the edit into the repo, or force a sync, which keeps it in recovery.\n    \
         $ sk1ll adopt t skill:pdf\n",
        root.join("t/pdf").display()
    );
    assert_eq!(out, expected);
    // The command it names settles it.
    run(&machine, &["adopt", "t", "skill:pdf"]).unwrap();
    let out = run(&machine, &["explain", "skill:pdf", "--harness", "t"]).unwrap();
    assert!(out.contains("  placed, up to date: ") && !out.contains('!'), "{out}");

    let out = run(&machine, &["explain", "skill:pdf", "--harness", "t", "--json"]).unwrap();
    let json: Explanation = serde_json::from_str(&out).unwrap();
    assert_eq!(json.assignment, AssignmentState::Current);
    assert_eq!(json.harnesses.len(), 1);
    assert_eq!(json.harnesses[0].placement.state, PlacementState::Placed);

    // Names from disk can't reach the terminal as control characters.
    machine.repo.skill(Skill::new("a\u{1b}[31mb").id("odd-id"));
    let out = run(&machine, &["explain", "a\u{1b}[31mb"]).unwrap();
    assert!(!out.contains('\u{1b}') && out.contains("\\u{1b}[31mb"), "{out}");
    let error = run(&machine, &["explain", "no\u{1b}pe"]).unwrap_err();
    assert!(!error.contains('\u{1b}') && error.contains("no skill or rule"), "{error}");
}

#[test]
fn an_issue_every_harness_shares_is_said_once() {
    let machine = with_harnesses();
    machine.repo.skill(Skill::new("pdf").body("PDFs."));
    let out = run(&machine, &["explain", "pdf"]).unwrap();
    let (shared, each) = out.split_once("\n\na\n").unwrap();
    assert!(shared.contains("\nin every harness below\n  ! It has no Item ID yet"), "{out}");
    assert_eq!(out.matches("no Item ID yet, so").count(), 1, "{out}");
    assert!(!each.contains('!') && each.contains("\n\nb\n") && each.contains("\n\nc\n"), "{out}");
    // With one harness there is nothing to share.
    let out = run(&machine, &["explain", "pdf", "--harness", "a"]).unwrap();
    assert!(!out.contains("in every harness") && out.contains("\na\n") && out.contains("! It has no Item ID"), "{out}");
}

#[test]
fn an_unknown_or_old_assignment_is_never_shown_as_off() {
    runtime().block_on(async {
        let mut server = Server::start().await;
        let mut machine = Machine::new();
        machine.harness("desk");
        join_fleet(&machine, &server, "home", None);
        run(&machine, &["new", "skill", "pdf"]).unwrap();
        run(&machine, &["assign", "desk", "skill", "pdf", "on"]).unwrap();
        let daemon = RunningDaemon::start(&machine, machine.repo.root()).await;
        let explain = || run_on(&machine, &daemon.socket, &["explain", "pdf"]).unwrap();
        let out = eventually(|| async { Some(explain()).filter(|out| !out.contains("STALE")) }).await;
        assert!(out.contains("  on: set for this item\n  placed, up to date"), "{out}");
        assert!(out.contains("$ sk1ll commit skill:pdf"), "{out}");
        server.stop();
        let out = eventually(|| async { Some(explain()).filter(|out| out.contains("STALE ASSIGNMENT: ")) }).await;
        assert!(out.contains("  on: set for this item\n  placed, up to date"), "{out}");
        drop(daemon);
    });

    let machine = with_pdf();
    joined(&machine, "http://127.0.0.1:1");
    let out = run(&machine, &["explain", "pdf"]).unwrap();
    assert!(out.contains("NO ASSIGNMENT YET: "), "{out}");
    assert!(out.contains("  on or off: unknown, no Assignment received yet\n  placement unknown: "), "{out}");
    assert!(!out.contains("not placed") && !out.contains("  off"), "{out}");
}
