//! `sk1ll lint`: its output, filters and exit codes, with and without a daemon.

mod common;

use common::{RunningDaemon, command, command_for, failure, run, runtime};
use sk1ll_core::lint::LintReport;
use sk1ll_testkit::{Machine, Rule, Skill, text};
use std::fs;

fn machine() -> Machine {
    let machine = Machine::new();
    machine.repo.skill(Skill::new("good").id("good-id"));
    machine.repo.rule(Rule::new("git").id("git-id"));
    machine
}

#[test]
fn exit_codes_and_filters() {
    let m = machine();
    assert_eq!(run(&m, &["lint", "--strict"]).unwrap(), "no problems in 2 items\n");
    m.repo.skill(Skill::new("bad").id("bad-id").body("\n[x](gone.md)\n"));
    m.repo.skill(Skill::new("maybe").id("maybe-id").body("`scripts/gone.py`\n"));
    // A name a Skill and a Rule both have means both.
    m.repo.rule(Rule::new("good").id("rule-id").body("[x](gone.md)\n"));

    for (args, passes, summary) in [
        (&["lint"][..], false, "1 error, 1 warning, 1 possible problem in 5 items"),
        (&["lint", "bad"], false, "1 error, 0 warnings, 0 possible problems in 1 item"),
        (&["lint", "rule:good"], true, "0 errors, 1 warning, 0 possible problems in 1 item"),
        (&["lint", "good"], true, "0 errors, 1 warning, 0 possible problems in 2 items"),
        (&["lint", "good", "--strict"], false, "0 errors, 1 warning, 0 possible problems in 2 items"),
        (&["lint", "maybe", "--strict"], true, "0 errors, 0 warnings, 1 possible problem in 1 item"),
        (&["lint", "skill:good", "git", "--strict"], true, "no problems in 2 items"),
        (&["lint", "nope"], false, "no skill or rule named `nope`"),
        (&["lint", "rule:bad"], false, "no skill or rule named `rule:bad`"),
    ] {
        let out = command(&m, args).output().unwrap();
        assert_eq!(out.status.code(), Some(if passes { 0 } else { 1 }), "{args:?}: {}", text(&out));
        assert_eq!(text(&out).matches(summary).count(), 1, "{args:?}: {}", text(&out));
        if !passes {
            assert_eq!(String::from_utf8_lossy(&out.stderr).lines().count(), 1, "{args:?}: {}", text(&out));
        }
    }

    let out = text(&command(&m, &["lint"]).output().unwrap());
    assert!(out.contains("personal/bad/SKILL.md:6: error: Skill `bad` links to `gone.md`"), "{out}");
    assert!(out.contains("[broken-link]\n    Add the file"), "{out}");
    assert!(out.contains("personal/maybe/SKILL.md:5: possible warning: "), "{out}");
}

#[test]
fn json_is_the_report_alone() {
    let m = machine();
    m.repo.skill(Skill::new("bad").id("bad-id").body("[x](<gone\u{1b}[31m.md>)\n"));
    for (args, checked) in [(&["lint", "--json"][..], 3), (&["lint", "bad", "--json"], 1)] {
        let out = command(&m, args).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        let report: LintReport = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!((report.findings.len(), report.checked), (1, checked));
        assert_eq!(report.findings[0].code, "broken-link");
    }
    let out = command(&m, &["lint", "good", "--json"]).output().unwrap();
    assert!(out.status.success());
    assert_eq!(serde_json::from_slice::<LintReport>(&out.stdout).unwrap(), LintReport { findings: vec![], checked: 1 });
    let out = text(&command(&m, &["lint"]).output().unwrap());
    assert!(!out.contains('\u{1b}') && out.contains("\\u{1b}"), "{out}");
}

/// A repo no other command opens: `lint` says what is wrong with it.
#[test]
fn a_damaged_repo_is_linted_with_and_without_a_daemon() {
    let m = machine();
    let damage = || {
        m.repo.write("sk1ll.toml", "[import.\n");
        m.repo.write("instructions/bad.md", "---\n{: \n---\nx");
        m.repo.skill(Skill::new("twin").id("good-id"));
    };
    let check = |socket: &std::path::Path| {
        let lint = |args: &[&str]| command_for(&m, m.repo.root(), socket, args).output().unwrap();
        let out = lint(&["lint"]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out));
        for code in ["[invalid-manifest]", "[invalid-rule-frontmatter]", "[shared-item-id]"] {
            assert!(text(&out).contains(code), "{code}: {}", text(&out));
        }
        let out = lint(&["lint", "git"]);
        assert!(out.status.success(), "{}", text(&out));
        assert!(String::from_utf8_lossy(&out.stderr).contains("1 problem with the repo itself"), "{}", text(&out));
        assert!(failure(lint(&["lint", "twin"])).contains("1 error"));
    };
    damage();
    check(&m.no_daemon());
    runtime().block_on(async {
        let daemon = RunningDaemon::start(&m, m.repo.root()).await;
        check(&daemon.socket);
    });
    // Without a manifest the repo is still found from inside it.
    fs::remove_file(m.repo.root().join("sk1ll.toml")).unwrap();
    let out = command(&m, &["lint"]).env_remove("SK1LL_REPO").current_dir(m.repo.root()).output().unwrap();
    assert!(text(&out).contains("sk1ll.toml is missing"), "{}", text(&out));
}
