//! The Assignment snapshot and pull records on disk.

use std::fs;

use sk1ll_daemon::local_api::{Confirmed, Source};
use sk1ll_daemon::state::*;
use sk1ll_proto::AssignmentSnapshot;
use sk1ll_testkit::SkillsRepo;

fn blocked() -> PullRecord {
    PullRecord {
        confirmed: Some(Confirmed { commit: "abc".into(), at: 7 }),
        pull: PullState::Blocked {
            source: Some(Source::Peer("a1".into())),
            baseline: "abc".into(),
            items: vec!["skill:pdf".parse().unwrap()],
        },
        push_refused: None,
        backup_authorization_required: false,
        draft_commit_complete: true,
    }
}

#[test]
fn private_write_ignores_staging_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon-state.json");
    let target = dir.path().join("existing");
    fs::write(&target, b"keep").unwrap();
    for name in [".daemon-state.json.tmp", ".daemon-state.json.sk1ll-tmp"] {
        symlink(&target, dir.path().join(name)).unwrap();
    }
    let repo = dir.path().join("repo");
    SkillsRepo::init(&repo);
    save_record(&path, &repo, &blocked()).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"keep");
    assert_eq!(load_record(&path, &repo).unwrap(), blocked());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

/// A record another version wrote (a pending pull without its
/// Baseline) loads without it, the rest intact.
#[test]
fn an_unreadable_pull_record_is_dropped_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    SkillsRepo::init(&repo);
    let path = dir.path().join("daemon-state.json");
    save_record(&path, &repo, &blocked()).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    json["pull"] = serde_json::json!({ "state": "pending", "items": [] });
    fs::write(&path, json.to_string()).unwrap();
    assert_eq!(load_record(&path, &repo).unwrap(), PullRecord { pull: PullState::Clear, ..blocked() });
    json["confirmed"] = serde_json::json!(["not", "a", "commit"]);
    fs::write(&path, json.to_string()).unwrap();
    let rest = PullRecord { draft_commit_complete: true, ..PullRecord::default() };
    assert_eq!(load_record(&path, &repo).unwrap(), rest);
}

#[cfg(unix)]
#[test]
fn a_dangling_snapshot_link_is_an_error_not_a_missing_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.json");
    assert!(load_snapshot(&path).unwrap().is_none());
    std::os::unix::fs::symlink(dir.path().join("gone.json"), &path).unwrap();
    let err = load_snapshot(&path).unwrap_err();
    assert!(format!("{err:#}").contains("symlink to a missing file"), "{err:#}");
}

/// A record is about one repo: another repo, at another path or re-created
/// at the same one, starts without it.
#[test]
fn a_record_is_not_restored_for_another_repo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sk1ll/daemon-state.json");
    let record = blocked();
    let (one, other) = (dir.path().join("one"), dir.path().join("other"));
    SkillsRepo::init(&one);
    SkillsRepo::init(&other);
    assert_eq!(load_record(&path, &one).unwrap(), PullRecord::default());
    save_record(&path, &one, &record).unwrap();
    assert_eq!(load_record(&path, &other).unwrap(), PullRecord::default());
    assert_eq!(load_record(&path, &one).unwrap(), record);
    fs::remove_dir_all(&one).unwrap();
    assert_eq!(load_record(&path, &one).unwrap(), PullRecord::default(), "no repo there");
    fs::rename(&other, &one).unwrap();
    assert_eq!(load_record(&path, &one).unwrap(), PullRecord::default(), "another repo at the same path");
    // A record without a repo is about none.
    fs::write(&path, r#"{"draft_commit_complete":true,"pull":{"state":"clear"}}"#).unwrap();
    assert_eq!(load_record(&path, &one).unwrap(), PullRecord::default());
}

#[test]
fn snapshots_keep_revision_and_content_together() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sk1ll/assignment-revision.json");
    assert_eq!(load_snapshot(&path).unwrap(), None);
    let mut snap = AssignmentSnapshot { revision: 7, ..Default::default() };
    snap.assignment.set_skill("h", &"x".parse().unwrap(), false);
    save_snapshot(&path, &snap).unwrap();
    assert_eq!(load_snapshot(&path).unwrap(), Some(snap));
    fs::write(&path, "{broken").unwrap();
    assert!(load_snapshot(&path).is_err());
}
