//! `sk1ll activity`: what commands record in their own engines, its filters
//! and dates, and that it only reads.
mod common;

use common::*;
use sk1ll_testkit::{Machine, read, write};

#[test]
fn commands_are_recorded_and_listed() {
    let machine = with_pdf();
    assert_eq!(run(&machine, &["activity"]).unwrap(), "no activity yet\n");
    run(&machine, &["commit", "pdf", "-m", "s3cret message"]).unwrap();
    run(&machine, &["assign", "h", "skill", "pdf", "off"]).unwrap();
    let all = run(&machine, &["activity"]).unwrap();
    let lines: Vec<_> = all.lines().map(|line| line.split_once("  ").unwrap().1).collect();
    let commit = &machine.repo.head()[..10];
    assert!(lines[0].starts_with("Assignment changed in h: skill:pdf (revision "), "{all}");
    assert_eq!(lines[1..], [format!("committed: skill:pdf ({commit})")]);
    assert!(!all.contains("s3cret"));
    let only = |args: &[&str]| run(&machine, &[&["activity"], args].concat()).unwrap();
    assert_eq!(only(&["--action", "commit_created", "--action", "backup_failed"]).lines().count(), 1);
    assert_eq!(only(&["--item", "pdf", "--since", "1d"]).lines().count(), 2);
    assert_eq!(only(&["--until", "2001-02-03"]), "no activity matches\n");
    assert_eq!(only(&["--limit", "1"]), format!("{}\n", all.lines().next().unwrap()));
    let json: serde_json::Value = serde_json::from_str(&only(&["--json"])).unwrap();
    assert_eq!(json[1]["action"], "commit_created");
    for (args, error) in [
        (&["--since", "yesterday"][..], "`yesterday` is no date"),
        (&["--machine", "nobody"], "nothing about a Machine `nobody`"),
        (&["--action", "nothing"], "possible values: commit_created"),
    ] {
        let failed = run(&machine, &[&["activity"], args].concat()).unwrap_err();
        assert!(failed.contains(error), "{failed}");
    }
}

/// It answers without a repo, by a Machine's name, and changes nothing.
#[test]
fn the_log_is_read_without_a_repo() {
    let machine = Machine::new();
    let log = machine.daemon_state().with_extension("activity.jsonl");
    let lines = [
        r#"{"id":1,"at":0,"action":"commits_received","machine":{"id":"m1","name":"laptop"},"items":[{"item":"skill:pdf"}],"count":2}"#,
        r#"{"id":2,"at":60,"action":"backup_failed","failure":"out_of_step"}"#,
        r#"{"id":3,"at":120,"action":"link_removed","machine":{"id":"m1","name":"laptop\u001b[31m"}}"#,
    ];
    write(&log, &(lines.join("\n") + "\n"));
    let activity = |args: &[&str]| {
        let mut command = command(&machine, &[&["activity"], args].concat());
        command.env_remove("SK1LL_REPO").current_dir(machine.home.path());
        sk1ll_testkit::outcome(command.output().unwrap()).unwrap()
    };
    assert_eq!(
        activity(&[]),
        "1970-01-01 00:02  link with laptop\\u{1b}[31m removed\n\
         1970-01-01 00:01  BACKUP FAILED: it has commits this Machine lacks\n\
         1970-01-01 00:00  received 2 commits from laptop: skill:pdf\n"
    );
    assert_eq!(activity(&["--machine", "m1"]).lines().count(), 2);
    assert_eq!(activity(&["--since", "1970-01-02"]), "no activity matches\n");
    assert_eq!(read(&log), lines.join("\n") + "\n");
}
