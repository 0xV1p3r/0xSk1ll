use std::sync::mpsc;
use std::time::Duration;

use sk1ll_core::failpoints::{self, Action, Point};
use sk1ll_core::{Assignment, HarnessChange, MachineConfig};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AssignmentOrigin, ConflictDiffRequest, HarnessChangeRequest, SyncPreviewQuery, SyncRequest,
};
use sk1ll_daemon::{Config, state};
use sk1ll_testkit::{Machine, MachineToml, Skill, child, read, write};

use super::{fixture, placed, runtime, writer};

#[test]
fn reviewed_sync_reports_partial_progress_and_stops_on_digest_mismatch() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    for skill in ["a-success", "b-io-error", "pdf", "z-later"] {
        m.repo.skill(Skill::new(skill).id(skill).description(None).body(skill));
    }
    let source = m.repo.root().join("personal/pdf/SKILL.md");
    let missing = m.repo.root().join("personal/b-io-error");

    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let reviewed = c.call::<ep::PreviewSync>(SyncPreviewQuery::default(), &()).await.unwrap().fingerprint.unwrap();
        let hook = failpoints::once_shared(Point::DaemonAfterSyncReview, &cfg.machine_config, move |_| {
            std::fs::remove_dir_all(missing).unwrap();
            write(&source, "changed after review");
        });
        let returned = c.apply_sync_preview(reviewed.clone()).await.unwrap();
        drop(hook);

        let fresh = returned.fingerprint.unwrap();
        assert_ne!(fresh, reviewed);
        let remaining: Vec<_> = returned.actions.unwrap().into_iter().map(|action| action.name).collect();
        assert_eq!(remaining, ["pdf", "z-later"]);
        assert_eq!(returned.completed.len(), 1);
        assert_eq!(returned.completed[0].name, "a-success");
        assert_eq!(returned.changed.unwrap().name, "pdf");
        assert_eq!(returned.errors.len(), 1);
        assert!(returned.errors[0].contains("b-io-error"));
        assert_eq!(c.status().await.unwrap().last_error.as_ref(), returned.errors.first());
        assert!(placed(&m, "a-success").exists());
        assert!(!placed(&m, "z-later").exists());
        assert!(!placed(&m, "pdf").exists());
        assert_eq!(
            c.call::<ep::PreviewSync>(SyncPreviewQuery::default(), &()).await.unwrap().fingerprint.as_deref(),
            Some(fresh.as_str())
        );
        let error = c.sync(&SyncRequest { fingerprint: Some(reviewed), ..Default::default() }).await.unwrap_err();
        assert_eq!(error.status, Some(409));
        assert!(c.apply_sync_preview(fresh).await.unwrap().errors.is_empty());
        assert_eq!(read(&placed(&m, "pdf")), "changed after review");
    });
}

#[test]
fn readers_see_the_published_snapshot_while_fresh_reads_wait_for_reconcile() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.write("personal/pdf/SKILL.md", "PDFs.");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        assert!(c.items_fresh().await.unwrap().iter().any(|item| item.item.to_string() == "skill:pdf"));

        let (started, busy) = tokio::sync::oneshot::channel();
        let (finish, blocked) = mpsc::channel::<()>();
        let _hook = failpoints::once_shared(Point::BeforeCopy, &m.repo.root().join("personal/notes"), move |_| {
            started.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        // A new item starts a reconcile. While it plans, add a harness edit.
        m.repo.write("personal/notes/SKILL.md", "Notes.");
        let reconcile = tokio::spawn({
            let c = c.clone();
            async move { c.draft_fresh().await }
        });
        tokio::time::timeout(Duration::from_secs(5), busy).await.unwrap().unwrap();
        write(&placed(&m, "pdf"), "Harness edit");
        let names = |draft: Vec<sk1ll_daemon::local_api::DraftEntry>| {
            draft.into_iter().map(|entry| entry.item.to_string()).collect::<Vec<_>>()
        };
        tokio::time::timeout(Duration::from_secs(3), async {
            assert_eq!(names(c.draft().await.unwrap()), ["skill:pdf"]);
            assert!(!c.items().await.unwrap().iter().any(|item| item.item.to_string() == "skill:notes"));
            assert!(c.conflicts().await.unwrap().is_empty());
            assert!(c.recovered().await.unwrap().is_empty());
            assert_eq!(c.status().await.unwrap().report.drafts.len(), 1);
        })
        .await
        .expect("a read waited for the engine");

        let diff = ConflictDiffRequest::Target(sk1ll_daemon::local_api::ConflictTarget {
            harness: "agent".into(),
            name: "pdf".into(),
            kind: sk1ll_daemon::local_api::ConflictKind::Skill,
        });
        let mut waiting =
            std::pin::pin!(async { tokio::join!(c.draft_fresh(), c.call::<ep::ConflictDiff>((), &diff)) });
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("fresh reads returned while reconcile held the engine"),
            _ = std::future::ready(()) => {}
        }
        finish.send(()).unwrap();
        reconcile.await.unwrap().unwrap();
        let (draft, diff) = waiting.await;
        assert_eq!(names(draft.unwrap()), ["skill:notes", "skill:pdf"]);
        let diff = diff.unwrap().diff;
        assert!(diff.contains("-Harness edit") && diff.contains("+PDFs."), "{diff}");
    });
}

#[test]
fn assignment_store_retries_on_a_newer_hand_edit_and_keeps_the_record_in_step() {
    use std::os::unix::fs::MetadataExt;

    for operation in ["startup", "refresh", "toggle"] {
        let (m, cfg) = fixture();
        let _home = m.home.enter();
        let initial = Assignment::default();
        initial.save(&cfg.assignment).unwrap();
        let record = cfg.assignment_revision_path();
        runtime(m.home.dirs()).block_on(async {
            let first = writer(&cfg);
            let base = first.client().status().await.unwrap().assignment_revision;
            drop(first);
            let stamp = |path: &std::path::Path| {
                std::fs::metadata(path).map(|meta| (meta.ino(), meta.mtime_nsec(), meta.len())).ok()
            };
            let before = (stamp(&cfg.assignment), stamp(&record));
            let mut engine = Some(writer(&cfg));
            assert_eq!((stamp(&cfg.assignment), stamp(&record)), before, "startup without edits");
            if operation == "startup" {
                drop(engine.take());
            }
            if operation != "toggle" {
                let mut hand = initial;
                hand.set_harness("agent", false);
                hand.save(&cfg.assignment).unwrap();
            }
            let _hook = failpoints::once_shared(Point::DaemonStoreBeforeSwap, &cfg.assignment, |file| {
                let mut hand = Assignment::load(file).unwrap();
                hand.set_harness("other", false);
                hand.save(file).unwrap();
            });
            let engine = engine.unwrap_or_else(|| writer(&cfg));
            let c = engine.client();
            if operation == "toggle" {
                c.set_harness_assignment("agent", false).await.unwrap();
            } else {
                c.draft_fresh().await.unwrap();
            }
            let saved = Assignment::load(&cfg.assignment).unwrap();
            assert!(!saved.harness("agent").new_skills_default, "{operation}");
            assert!(!saved.harness("other").new_skills_default, "{operation}");
            let applied = c.status().await.unwrap().assignment_revision;
            assert_eq!(applied, base + if operation == "toggle" { 2 } else { 1 }, "{operation}");
            let snapshot = state::load_snapshot(&record).unwrap().unwrap();
            assert_eq!((snapshot.revision, snapshot.assignment), (applied, saved), "{operation}");
            // The edit and the toggle are changes of their own in the history.
            let history = c.call::<ep::AssignmentHistory>(&Default::default(), &()).await.unwrap().changes;
            let origins: Vec<_> = history.iter().map(|c| (c.revision, c.origin.clone())).collect();
            let mut expected = vec![(base + 1, Some(AssignmentOrigin::HandEdit)), (base, None)];
            if operation == "toggle" {
                expected.insert(0, (applied, Some(AssignmentOrigin::Local)));
            }
            assert_eq!(origins, expected, "{operation}");
        });
    }
}

async fn take_out_request(c: &sk1ll_daemon::client::Client) -> HarnessChangeRequest {
    c.items_fresh().await.unwrap();
    let change = HarnessChange::Disable { name: "agent".into() };
    let fingerprint = Some(
        c.preview_harness(&HarnessChangeRequest {
            copy_assignment_from: None,
            change: change.clone(),
            fingerprint: None,
        })
        .await
        .unwrap()
        .fingerprint,
    );
    HarnessChangeRequest { copy_assignment_from: None, change, fingerprint }
}

#[test]
fn take_out_only_disables_a_harness_after_a_complete_scan_and_preserves_concurrent_edits() {
    for scenario in [
        "stale preview",
        "first scan",
        "removal fails",
        "second scan",
        "config edit",
        "removed by hand",
        "disabled by hand",
        "clean",
    ] {
        let (m, cfg) = fixture();
        let _home = m.home.enter();
        m.repo.skill(Skill::new("pdf").id("pdf"));
        runtime(m.home.dirs()).block_on(async {
            let engine = writer(&cfg);
            let c = engine.client();
            let mut req = take_out_request(c).await;
            let before = read(&cfg.machine_config);
            let index = m.root().join("skills").join(sk1ll_core::sync::INDEX_PATH);
            if scenario == "stale preview" {
                req.fingerprint = Some("stale".into());
                let err = c.take_out_harness(&req).await.unwrap_err();
                assert_eq!(err.status, Some(409));
                assert!(placed(&m, "pdf").exists());
                assert!(c.assignment().await.unwrap().assignment.harness("agent").new_skills_default);
                return;
            }
            if scenario == "first scan" {
                write(&index, "corrupt");
            }
            // The copy can't be moved aside, so it stays, and so does a readable index.
            let skills = m.root().join("skills");
            let blocked = (scenario == "removal fails").then(|| {
                failpoints::install_shared(move |point, path| match point {
                    Point::RecoveryRename if path.starts_with(&skills) => {
                        Action::Fail(std::io::ErrorKind::PermissionDenied)
                    }
                    _ => Action::Continue,
                })
            });
            let point = if scenario == "second scan" {
                Point::DaemonBeforeTakeOutWrite
            } else {
                Point::DaemonBeforeTakeOutApply
            };
            let _hook = failpoints::once_shared(point, &cfg.machine_config, move |path| match scenario {
                "second scan" => write(&index, "corrupt"),
                "config edit" => write(path, &format!("{}\n# edited by hand\n", read(path))),
                "removed by hand" => MachineToml::new().id("test").write(path),
                "disabled by hand" => {
                    MachineConfig::set_enabled(path, "agent", false, std::path::Path::new("/nonexistent-repo")).unwrap()
                }
                _ => {}
            });
            let result = c.take_out_harness(&req).await.unwrap();
            let applied = scenario == "clean";
            assert_eq!(result.applied, applied, "{scenario}: {result:?}");
            assert_eq!(result.errors.is_empty(), applied, "{scenario}: {result:?}");
            assert!(!c.assignment().await.unwrap().assignment.harness("agent").new_skills_default);
            if scenario == "first scan" {
                assert!(result.errors.iter().any(|e| e.contains("Could not list old placements")), "{result:?}");
                assert_eq!(read(&cfg.machine_config), before);
                assert!(placed(&m, "pdf").exists());
                assert!(result.taken_out.is_empty());
            } else if scenario == "removal fails" {
                assert_eq!(read(&cfg.machine_config), before);
                assert!(placed(&m, "pdf").exists());
                assert!(result.taken_out.is_empty(), "{result:?}");
                let left: Vec<_> = result.left.iter().map(|p| (p.kind.as_str(), p.name.as_str())).collect();
                assert_eq!(left, [("remove", "pdf")], "{result:?}");
            } else {
                assert_eq!(
                    result.taken_out.len(),
                    usize::from(scenario != "removed by hand"),
                    "{scenario}: {result:?}"
                );
                assert!(result.left.is_empty(), "{scenario}: {result:?}");
                assert!(!placed(&m, "pdf").exists());
            }
            let message = match scenario {
                "removal fails" => "1 placed item is still there",
                "second scan" => "machine.toml was not changed",
                "config edit" => "agent is still on",
                "removed by hand" => "agent is no longer in machine.toml",
                "disabled by hand" => "agent is off in machine.toml",
                _ => "",
            };
            if !message.is_empty() {
                assert!(result.errors.iter().any(|e| e.contains(message)), "{result:?}");
            }
            let enabled = ["first scan", "removal fails", "second scan", "config edit"].contains(&scenario);
            assert_eq!(c.harnesses().await.unwrap().iter().any(|h| h.name == "agent"), enabled);
            if scenario == "config edit" {
                assert!(read(&cfg.machine_config).ends_with("# edited by hand\n"));
            }
            if scenario == "removal fails" {
                drop(blocked);
                let retried = c.take_out_harness(&req).await.unwrap();
                assert!(retried.applied && retried.left.is_empty(), "{retried:?}");
                assert_eq!(retried.taken_out.len(), 1, "{retried:?}");
                assert!(!placed(&m, "pdf").exists());
                assert!(!c.harnesses().await.unwrap().iter().any(|h| h.name == "agent"));
            }
        });
    }
}

#[test]
fn applying_a_harness_change_waits_for_take_out_then_rechecks_its_preview() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf"));
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let req = take_out_request(c).await;
        let (started, entered) = tokio::sync::oneshot::channel();
        let (proceed, blocked) = mpsc::channel();
        let _in_take_out = failpoints::once_shared(Point::DaemonTakeOutEntered, &cfg.machine_config, move |_| {
            started.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        let taking_out = tokio::spawn({
            let (c, req) = (c.clone(), req.clone());
            async move { c.take_out_harness(&req).await }
        });
        tokio::time::timeout(Duration::from_secs(5), entered).await.unwrap().unwrap();
        let (applied, entered_apply) = mpsc::channel();
        let _in_apply = failpoints::once_shared(Point::DaemonApplyEntered, &cfg.machine_config, move |_| {
            applied.send(()).unwrap();
        });
        let mut applying = std::pin::pin!(c.apply_harness(&req));
        tokio::select! {
            biased;
            _ = &mut applying => panic!("applied while a take-out holds the lock"),
            _ = std::future::ready(()) => {}
        }
        assert!(entered_apply.try_recv().is_err());
        proceed.send(()).unwrap();
        assert!(taking_out.await.unwrap().unwrap().applied);
        assert_eq!(applying.await.unwrap_err().status, Some(409));
        entered_apply.try_recv().unwrap();
    });
}

fn exit_at(point: Point, path: &std::path::Path) -> failpoints::Guard {
    let path = path.to_path_buf();
    failpoints::install_shared(move |current, about| {
        if point == current && about == path { Action::Exit(sk1ll_testkit::child::CRASHED) } else { Action::Continue }
    })
}

fn replay_child(test: &str, m: &Machine, cfg: &Config) -> std::process::Command {
    let mut command = child::command(test, m.root());
    m.home
        .apply(&mut command)
        .env("SK1LL_REPO", cfg.repo.as_ref().unwrap())
        .env("SK1LL_DAEMON_STATE", &cfg.state)
        .env("SK1LL_MACHINE_CONFIG", &cfg.machine_config)
        .env("SK1LL_ASSIGNMENT", &cfg.assignment)
        .env("SK1LL_DAEMON_SOCKET", &cfg.socket);
    command
}

fn child_runtime(config: &Config) -> tokio::runtime::Runtime {
    runtime(sk1ll_core::paths::Dirs { state: config.state_dir.clone(), cache: config.cache_dir.clone() })
}

/// A history that can't be written fails no write; the next one that can
/// notes what is missing.
#[test]
fn an_unwritable_history_fails_no_assignment_write_and_leaves_a_gap() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let base = c.status().await.unwrap().assignment_revision;
        let history = cfg.assignment_history_path();
        let full = failpoints::install_shared(move |point, path| match point {
            Point::DaemonStoreBeforeHistory if path == history => Action::Fail(std::io::ErrorKind::StorageFull),
            _ => Action::Continue,
        });
        for enabled in [false, true, false] {
            assert!(c.set_harness_assignment("agent", enabled).await.unwrap().errors.is_empty());
        }
        drop(full);
        c.set_harness_assignment("agent", true).await.unwrap();
        let changes = c.call::<ep::AssignmentHistory>(&Default::default(), &()).await.unwrap().changes;
        let origins: Vec<_> = changes.iter().map(|c| (c.revision, c.previous, c.origin.clone())).collect();
        let local = Some(AssignmentOrigin::Local);
        assert_eq!(origins, [(base + 4, Some(base + 3), local), (base + 3, Some(base), None), (base, None, None)]);
    });
}

/// A write that stops before the file changes made no revision. One that
/// stops after it did: the next engine counts the file as a change it found,
/// or, if the revision is recorded too, as one of unknown origin.
#[test]
fn a_crash_during_an_assignment_write_leaves_a_whole_revision_and_an_honest_history() {
    const POINT: &str = "SK1LL_TEST_POINT";
    let points = [
        (Point::DaemonStoreBeforeSwap, false, None),
        (Point::DaemonStoreBeforeRecord, true, Some(AssignmentOrigin::HandEdit)),
        (Point::DaemonStoreBeforeHistory, true, None),
    ];
    if child::dir().is_some() {
        let config = Config::from_env().unwrap();
        let name = std::env::var(POINT).unwrap();
        let point = points.iter().find(|(point, ..)| point.name() == name).unwrap().0;
        let path = match point {
            Point::DaemonStoreBeforeHistory => config.assignment_history_path(),
            _ => config.assignment.clone(),
        };
        child_runtime(&config).block_on(async {
            let engine = writer(&config);
            let _crash = exit_at(point, &path);
            engine.client().set_harness_assignment("agent", true).await.unwrap();
        });
        panic!("the store reached no failpoint");
    }
    for (point, written, origin) in points {
        let (m, cfg) = fixture();
        let _home = m.home.enter();
        let mut original = Assignment::default();
        original.set_harness("agent", false);
        original.harnesses.get_mut("agent").unwrap().collections.insert("docs".parse().unwrap(), false);
        original.save(&cfg.assignment).unwrap();
        let run = runtime(m.home.dirs());
        let base = run.block_on(async { writer(&cfg).client().status().await.unwrap().assignment_revision });
        let test = "races::a_crash_during_an_assignment_write_leaves_a_whole_revision_and_an_honest_history";
        let output = replay_child(test, &m, &cfg).env(POINT, point.name()).output().unwrap();
        assert_eq!(output.status.code(), Some(child::CRASHED), "{}", sk1ll_testkit::text(&output));
        let mut changed = original.clone();
        changed.set_harness("agent", true);
        let left = if written { &changed } else { &original };
        assert_eq!(&Assignment::load(&cfg.assignment).unwrap(), left, "{point:?}");
        run.block_on(async {
            let engine = writer(&cfg);
            let c = engine.client();
            let revision = c.status().await.unwrap().assignment_revision;
            assert_eq!(revision, base + u64::from(written), "{point:?}");
            let history = async || c.call::<ep::AssignmentHistory>(&Default::default(), &()).await.unwrap().changes;
            let changes = history().await;
            assert_eq!(changes.len(), 1 + usize::from(written), "{point:?}: {changes:?}");
            if written {
                assert_eq!((changes[0].previous, &changes[0].origin), (Some(base), &origin), "{point:?}");
                assert!(changes[0].complete && changes[0].harnesses == ["agent"], "{point:?}: {changes:?}");
            }
            // What the stop left is a revision like any other: the next follows it.
            let next = c.set_harness_assignment("agent", !written).await.unwrap();
            assert_eq!(next.revision, revision + 1);
            assert_eq!(Assignment::load(&cfg.assignment).unwrap(), next.assignment);
            let changes = history().await;
            assert_eq!((changes[0].previous, &changes[0].origin), (Some(revision), &Some(AssignmentOrigin::Local)));
        });
    }
}

/// An edit saved between the check of what was reviewed and git reading the
/// files is not committed: the commit is refused, and the edit stays Draft.
#[test]
fn a_commit_refuses_an_edit_saved_after_its_review_was_checked() {
    use sk1ll_daemon::local_api::{CommitRequest, ReviewedDraftItem};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let path = m.repo.write("payload", "baseline\n");
    let head = m.repo.commit_all("Baseline");
    m.repo.write("payload", "reviewed\n");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let review = || async {
            let draft = c.draft_fresh().await.unwrap().into_iter();
            let reviewed = draft.map(|d| ReviewedDraftItem { item: d.item, fingerprint: d.fingerprint }).collect();
            CommitRequest { items: vec!["other:payload".into()], reviewed: Some(reviewed), ..Default::default() }
        };
        let request = review().await;
        let edited = path.clone();
        let root = m.repo.root().canonicalize().unwrap();
        let hook = failpoints::once_shared(Point::CommitBeforeStage, &root, move |_| write(&edited, "late edit\n"));
        let error = c.call::<ep::Commit>((), &request).await.unwrap_err();
        drop(hook);
        assert_eq!(error.status, Some(409), "{error}");
        assert!(error.message.starts_with("Draft changed since review: other:payload"), "{error}");
        assert_eq!((m.repo.head(), read(&path)), (head.clone(), "late edit\n".into()));

        c.call::<ep::Commit>((), &review().await).await.unwrap();
        assert_ne!(m.repo.head(), head);
        assert_eq!(m.repo.git(&["show", "HEAD:payload"]).trim(), "late edit");
    });
}

/// An edit saved between the check of what was reviewed and the Restore is
/// kept in recovery, comes back with Adopt, and makes no Conflict.
#[test]
fn a_restore_keeps_an_edit_saved_after_its_review_was_checked() {
    use sk1ll_daemon::local_api::{RestoreRequest, ReviewedDraftItem};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let path = m.repo.write("payload", "baseline\n");
    m.repo.commit_all("Baseline");
    m.repo.write("payload", "reviewed\n");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let draft = c.draft_fresh().await.unwrap().into_iter();
        let reviewed = draft.map(|d| ReviewedDraftItem { item: d.item, fingerprint: d.fingerprint }).collect();
        let request =
            RestoreRequest { items: vec!["other:payload".into()], reviewed: Some(reviewed), ..Default::default() };
        let edited = path.clone();
        let root = m.repo.root().canonicalize().unwrap();
        let hook = failpoints::once_shared(Point::RestoreAside, &root, move |_| write(&edited, "late edit\n"));
        let restored = c.call::<ep::Restore>((), &request).await.unwrap();
        drop(hook);
        assert_eq!(read(&path), "baseline\n");
        assert!(restored.kept.is_empty(), "{restored:?}");
        let [id] = &restored.overwritten[..] else { panic!("one entry: {restored:?}") };
        let status = c.status().await.unwrap();
        assert_ne!(status.headline, sk1ll_proto::MachineStatus::Conflict, "{status:?}");

        c.call::<ep::AdoptDisplaced>(id, &()).await.unwrap();
        assert_eq!(read(&path), "late edit\n");
    });
}
