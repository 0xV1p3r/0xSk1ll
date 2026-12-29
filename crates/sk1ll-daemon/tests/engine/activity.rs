//! The activity log (`GET /activity`): what each kind of operation records,
//! what a client can ask for, and what never gets into it. Linked Machines
//! are in `tests/peers.rs`, and the file itself in `src/activity.rs`.
use sk1ll_core::HarnessChange;
use sk1ll_daemon::client::Client;
use sk1ll_daemon::local_api::{
    ActivityAction as A, ActivityEntry, ActivityPage, ActivityQuery, AddImportRequest, BackupChange, CommitRequest,
    DiscardRecoveredRequest, DivergenceQuery, HarnessChangeRequest, HarnessCopyRequest, HarnessRenameRequest,
    ImportName, RemoveImportRequest, ResolveRequest, RestoreRequest, Source, UpdateImportsRequest,
};
use sk1ll_proto::{AssignmentChanges, ToggleChange, ToggleKind};
use sk1ll_testkit::git::git;
use sk1ll_testkit::{Rule, Skill};

use super::*;

async fn page(c: &Client, query: ActivityQuery) -> ActivityPage {
    c.call::<ep::Activity>(&query, &()).await.unwrap()
}

/// An entry in one line. An item without an Item ID has a `?`.
fn line(e: &ActivityEntry) -> String {
    let mut line = e.action.name().to_string();
    for item in &e.items {
        line += &format!(" {}{}", item.item, if item.id.is_none() { "?" } else { "" });
    }
    if !e.harnesses.is_empty() {
        line += &format!(" in {}", e.harnesses.join(","));
    }
    if let Some(count) = e.count {
        line += &format!(" x{count}");
    }
    if let Some(failure) = &e.failure {
        line += &format!(" {failure:?}");
    }
    line
}

/// Follows the log: each look returns what was recorded since the last one.
struct Log<'a> {
    c: &'a Client,
    seen: u64,
}

impl Log<'_> {
    async fn news(&mut self) -> Vec<String> {
        let page = page(self.c, ActivityQuery { limit: Some(500), ..Default::default() }).await;
        let mut new: Vec<_> = page.entries.into_iter().filter(|entry| entry.id > self.seen).collect();
        new.reverse();
        self.seen = new.last().map_or(self.seen, |entry| entry.id);
        new.iter().map(line).collect()
    }
}

async fn commit(c: &Client, items: &[&str]) -> String {
    let req = CommitRequest { items: items.iter().map(ToString::to_string).collect(), ..Default::default() };
    c.call::<ep::Commit>((), &req).await.unwrap().sha
}

async fn change_harness(c: &Client, change: HarnessChange, take_out: bool) {
    let mut req = HarnessChangeRequest { fingerprint: None, change, copy_assignment_from: None };
    req.fingerprint = Some(c.preview_harness(&req).await.unwrap().fingerprint);
    if take_out {
        assert!(c.take_out_harness(&req).await.unwrap().applied);
    } else {
        c.apply_harness(&req).await.unwrap();
    }
}

fn toggle(id: &str, enabled: bool) -> AssignmentChanges {
    let change = ToggleChange {
        harness: "agent".into(),
        kind: ToggleKind::Skill,
        item_id: sk1ll_core::ItemId::from_text(id),
        name: None,
        enabled: Some(enabled),
    };
    AssignmentChanges { changes: vec![change], ..Default::default() }
}

#[test]
fn commits_and_the_backup_are_recorded() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let bare = m.root().join("backup.git");
    let away = m.root().join("away.git");
    sk1ll_testkit::git::init_bare(&bare);
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    m.repo.commit_all("first");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.draft_fresh().await.unwrap();
        let mut log = Log { c, seen: 0 };
        assert!(log.news().await.is_empty(), "nothing happened yet");

        m.repo.rule(Rule::new("style").id("style-id").body("Be brief."));
        m.repo.write("notes/private.txt", "x");
        let first = commit(c, &["rule:style", "other:notes/private.txt"]).await;
        assert_eq!(log.news().await, ["commit_created rule:style other:file?"]);
        assert_eq!(page(c, Default::default()).await.entries[0].commit.as_deref(), Some(&*first));

        let set = BackupChange::Set { url: bare.to_str().unwrap().into() };
        c.call::<ep::ChangeBackup>((), &set).await.unwrap();
        assert!(c.push().await.unwrap().pushed);
        assert_eq!(log.news().await, ["backup_succeeded x3"]);
        assert!(!c.push().await.unwrap().pushed);
        assert!(log.news().await.is_empty(), "there was nothing to push");

        // Out of reach, then back. The user asked each time, so each is an entry.
        m.repo.skill(Skill::new("pdf").id("pdf-id").body("two"));
        commit(c, &["pdf"]).await;
        std::fs::rename(&bare, &away).unwrap();
        c.push().await.unwrap_err();
        c.push().await.unwrap_err();
        std::fs::rename(&away, &bare).unwrap();
        c.push().await.unwrap();
        assert_eq!(
            log.news().await,
            [
                "commit_created skill:pdf",
                "backup_failed Unreachable",
                "backup_failed Unreachable",
                "backup_succeeded x1"
            ]
        );

        // Another clone pushes: a rename, a removal and a new Skill, in two commits.
        let clone = m.root().join("clone");
        git(m.root(), &["clone", "--quiet", bare.to_str().unwrap(), clone.to_str().unwrap()]);
        sk1ll_testkit::git::configure(&clone);
        git(&clone, &["rm", "--quiet", "instructions/style.md"]);
        git(&clone, &["commit", "--quiet", "-m", "one"]);
        Skill::new("web").id("web-id").write(&clone.join("personal"));
        git(&clone, &["add", "-A"]);
        git(&clone, &["commit", "--quiet", "-m", "two"]);
        git(&clone, &["push", "--quiet"]);
        c.pull().await.unwrap();
        assert_eq!(log.news().await, ["commits_received skill:web rule:style x2"]);
        c.pull().await.unwrap();
        assert!(log.news().await.is_empty(), "nothing new");

        // Both go on: the push is refused, and the user merges.
        Skill::new("web").id("web-id").body("theirs").write(&clone.join("personal"));
        git(&clone, &["commit", "--quiet", "-am", "three"]);
        git(&clone, &["push", "--quiet"]);
        m.repo.skill(Skill::new("pdf").id("pdf-id").body("ours"));
        commit(c, &["pdf"]).await;
        c.push().await.unwrap_err();
        let preview = c.call::<ep::Divergence>(&DivergenceQuery { source: Source::Backup }, &()).await.unwrap();
        let resolve =
            ResolveRequest { ours: preview.ours, theirs: preview.theirs, settled: Default::default(), message: None };
        c.call::<ep::ResolveDivergence>((), &resolve).await.unwrap();
        assert_eq!(
            log.news().await,
            ["commit_created skill:pdf", "backup_failed OutOfStep", "commit_created skill:web"]
        );

        // A hook that says no, and a backup that holds another repo.
        let hook = bare.join("hooks/pre-receive");
        write(&hook, "#!/bin/sh\necho 'no s3cret' >&2\nexit 1\n");
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        c.push().await.unwrap_err();
        assert_eq!(log.news().await, ["backup_failed Refused"]);
    });
}

#[test]
fn assignment_changes_are_recorded_whoever_makes_them() {
    let (mut m, cfg) = fixture();
    m.harness("other");
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    m.repo.skill(Skill::new("web").id("web-id"));
    m.repo.commit_all("first");
    let by_hand = |enabled: bool| {
        let mut assignment = sk1ll_core::Assignment::load(&cfg.assignment).unwrap();
        assignment.set_skill("agent", &sk1ll_core::ItemId::from_text("web-id").unwrap(), enabled);
        assignment.save(&cfg.assignment).unwrap();
    };
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let mut log = Log { c, seen: 0 };
        c.set_assignment(&toggle("pdf-id", false)).await.unwrap();
        c.set_assignment(&toggle("pdf-id", false)).await.unwrap();
        assert_eq!(log.news().await, ["assignment_changed skill:pdf in agent x1"], "and none for no change");
        let entry = page(c, Default::default()).await.entries.remove(0);
        assert_eq!(entry.revision, Some(c.assignment().await.unwrap().revision));

        // By hand: seen by a reconcile, and by a write that comes first.
        by_hand(false);
        c.draft_fresh().await.unwrap();
        assert_eq!(log.news().await, ["assignment_changed skill:web in agent x1"]);
        by_hand(true);
        c.set_assignment(&toggle("pdf-id", true)).await.unwrap();
        assert_eq!(
            log.news().await,
            ["assignment_changed skill:web in agent x1", "assignment_changed skill:pdf in agent x1"]
        );

        // A whole Harness: both defaults, and the two Skills it had on.
        c.set_harness_assignment("agent", false).await.unwrap();
        let copy = HarnessCopyRequest { from: "agent".into(), to: "other".into() };
        c.call::<ep::CopyHarnessAssignment>((), &copy).await.unwrap();
        assert_eq!(
            log.news().await,
            [
                "assignment_changed skill:pdf skill:web in agent x4",
                "assignment_changed skill:pdf skill:web in other x4"
            ]
        );
        let rename = HarnessRenameRequest { from: "other".into(), to: "third".into(), replace: false };
        c.call::<ep::RenameHarness>((), &rename).await.unwrap();
        c.draft_fresh().await.unwrap();
        assert_eq!(log.news().await, ["harness_renamed in other,third", "assignment_changed in other,third"]);
    });
    // While no engine runs.
    by_hand(true);
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let page = page(engine.client(), Default::default()).await;
        assert_eq!(line(&page.entries[0]), "assignment_changed skill:web in agent x1");
        assert_eq!(page.entries.len(), 9);
    });
}

#[test]
fn harness_and_import_changes_are_recorded() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    m.repo.commit_all("first");
    let upstream = m.root().join("upstream");
    let skill = |body: &str| {
        Skill::new("vendored").body(body).write(&upstream);
        git(&upstream, &["add", "-A"]);
        git(&upstream, &["commit", "--quiet", "-m", body]);
    };
    std::fs::create_dir_all(&upstream).unwrap();
    git(&upstream, &["init", "--quiet", "--initial-branch=main"]);
    sk1ll_testkit::git::configure(&upstream);
    skill("one");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.draft_fresh().await.unwrap();
        let mut log = Log { c, seen: 0 };
        let dir = |name: &str| Some(m.root().join(name).to_str().unwrap().to_string());
        let set = |name: &str, skills: &str| HarnessChange::Set {
            name: name.into(),
            harness: sk1ll_core::Harness { skills: dir(skills), ..Default::default() },
        };
        let named = |name: &str| name.to_string();
        for (change, take_out, recorded) in [
            (set("extra", "extra"), false, &["harness_added in extra"][..]),
            (set("extra", "moved"), false, &["harness_changed in extra"]),
            (HarnessChange::Disable { name: named("extra") }, false, &["harness_disabled in extra"]),
            (HarnessChange::Enable { name: named("extra") }, false, &["harness_enabled in extra"]),
            (
                HarnessChange::Remove { name: named("extra") },
                true,
                &["assignment_changed skill:pdf in extra x3", "harness_removed in extra"],
            ),
        ] {
            change_harness(c, change.clone(), take_out).await;
            assert_eq!(log.news().await, recorded, "{change:?}");
        }
        // By hand.
        let config = read(&cfg.machine_config);
        write(&cfg.machine_config, &format!("{config}\n[harnesses.mine]\nskills = \"{}\"\n", dir("mine").unwrap()));
        c.draft_fresh().await.unwrap();
        write(&cfg.machine_config, &config);
        c.draft_fresh().await.unwrap();
        assert_eq!(log.news().await, ["harness_added in mine", "harness_removed in mine"]);

        let add = AddImportRequest {
            name: String::new(),
            source: upstream.to_str().unwrap().into(),
            path: Some("vendored".into()),
            git_ref: None,
            commit: None,
        };
        c.call::<ep::AddImport>((), &add).await.unwrap();
        c.update_imports(&UpdateImportsRequest::default()).await.unwrap();
        assert_eq!(log.news().await, ["import_added skill:vendored"], "an update that changed nothing is no entry");
        skill("two");
        c.update_imports(&UpdateImportsRequest::default()).await.unwrap();
        c.call::<ep::RemoveImport>((), &RemoveImportRequest { name: named("vendored"), force: false }).await.unwrap();
        c.call::<ep::AddImport>((), &add).await.unwrap();
        c.call::<ep::Fork>((), &ImportName { name: named("vendored") }).await.unwrap();
        assert_eq!(
            log.news().await,
            [
                "import_updated skill:vendored",
                "import_removed skill:vendored",
                "import_added skill:vendored",
                "import_forked skill:vendored"
            ]
        );
    });
}

#[test]
fn recovery_is_recorded_once_also_across_a_restart() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    m.repo.skill(Skill::new("web").id("web-id"));
    m.repo.commit_all("first");
    let discard_draft = async |c: &Client| {
        for name in ["pdf", "web"] {
            m.repo.skill(Skill::new(name).id(&format!("{name}-id")).body("a draft"));
        }
        c.draft_fresh().await.unwrap();
        c.call::<ep::Restore>((), &RestoreRequest { all: true, ..Default::default() }).await.unwrap().overwritten
    };
    let kept = runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let kept = discard_draft(engine.client()).await;
        let mut log = Log { c: engine.client(), seen: 0 };
        assert_eq!(log.news().await, ["recovery_kept skill:pdf skill:web x2"]);
        kept
    });
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.draft_fresh().await.unwrap();
        let mut log = Log { c, seen: 1 };
        assert!(log.news().await.is_empty(), "they are recorded already");
        c.call::<ep::AdoptDisplaced>(&kept[0], &()).await.unwrap();
        c.call::<ep::DiscardDisplaced>(&kept[1], &()).await.unwrap();
        assert_eq!(log.news().await, ["recovery_adopted skill:pdf x1", "recovery_discarded skill:web x1"]);
        let mut ids = discard_draft(c).await;
        ids.push("0000000000000-gone".into());
        c.call::<ep::DiscardRecovered>((), &DiscardRecoveredRequest { ids }).await.unwrap();
        assert_eq!(
            log.news().await,
            ["recovery_kept skill:pdf skill:web x2", "recovery_discarded skill:pdf skill:web x2"]
        );
    });
}

/// Filters, paging and what they offer, also without a repo and in an engine
/// that only reads.
#[test]
fn the_log_is_filtered_and_paged() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    // Written by an older engine, before the Skill had an Item ID and its name.
    let entries = [
        r#"{"id":1,"at":100,"action":"commit_created","items":[{"item":"skill:pdf"}]}"#,
        r#"{"id":2,"at":200,"action":"commits_received","machine":{"id":"m1","name":"old"},"items":[{"item":"skill:doc","id":"pdf-id"}],"count":2}"#,
        r#"{"id":3,"at":300,"action":"link_removed","machine":{"id":"m1","name":"laptop"}}"#,
        r#"{"id":4,"at":400,"action":"commit_created","items":[{"item":"skill:gone","id":"gone-id"}]}"#,
        r#"{"id":5,"at":500,"action":"commit_created","items":[{"item":"skill:other","id":"gone-id"},{"item":"skill:pdf","id":"before-id"}]}"#,
        r#"{"id":6,"at":600,"action":"teleported"}"#,
    ];
    write(&cfg.activity_path(), &(entries.join("\n") + "\n"));
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    m.repo.commit_all("first");
    let before = read(&cfg.activity_path());
    let mut without_repo = cfg.clone();
    without_repo.repo = Some(m.root().join("none"));
    runtime(m.home.dirs()).block_on(async {
        let engine = Engine::for_tests(without_repo, false, Duration::ZERO).unwrap();
        assert_eq!(page(engine.client(), Default::default()).await.entries.len(), 5);
    });
    // Its identity is what a filter names it by.
    write(&cfg.identity_path(), r#"{"id":"0123456789abcdef0123456789abcdef"}"#);
    runtime(m.home.dirs()).block_on(async {
        let engine = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        let c = engine.client();
        let all = page(c, Default::default()).await;
        let names: Vec<_> = all.machines.iter().map(|m| (&*m.id, &*m.name)).collect();
        assert_eq!(names, [("m1", "laptop")], "by its latest name");
        assert_eq!(all.actions, [A::CommitCreated, A::CommitsReceived, A::LinkRemoved]);
        let q = ActivityQuery::default;
        let text = |s: &str| Some(s.to_string());
        for (query, ids) in [
            (q(), &[5, 4, 3, 2, 1][..]),
            (ActivityQuery { machine: text("m1"), ..q() }, &[3, 2]),
            (ActivityQuery { machine: Some(all.machine.id.clone()), ..q() }, &[5, 4, 1]),
            (ActivityQuery { machine: text("nobody"), ..q() }, &[]),
            (ActivityQuery { action: vec![A::CommitsReceived, A::LinkRemoved], ..q() }, &[3, 2]),
            (ActivityQuery { item: text("pdf-id"), ..q() }, &[2]),
            // What is called pdf now, and what was before it had an Item ID.
            (ActivityQuery { item: text("skill:pdf"), ..q() }, &[2, 1]),
            (ActivityQuery { item: text("pdf"), ..q() }, &[2, 1]),
            // Nothing is called that any more: through its Item ID, also under its other name.
            (ActivityQuery { item: text("skill:gone"), ..q() }, &[5, 4]),
            (ActivityQuery { from: Some(200), to: Some(400), ..q() }, &[3, 2]),
            (ActivityQuery { before: Some(3), ..q() }, &[2, 1]),
        ] {
            let found: Vec<_> = page(c, query.clone()).await.entries.iter().map(|entry| entry.id).collect();
            assert_eq!(found, ids, "{query:?}");
        }
        let (mut query, mut pages) = (ActivityQuery { limit: Some(2), ..q() }, Vec::new());
        loop {
            let page = page(c, query.clone()).await;
            pages.push(page.entries.iter().map(|entry| entry.id).collect::<Vec<_>>());
            query.before = page.next;
            if page.next.is_none() {
                break;
            }
        }
        assert_eq!(pages, [vec![5, 4], vec![3, 2], vec![1]]);
        for path in ["/activity?action=teleported", "/activity?item=", "/activity?item=what:pdf"] {
            let (status, _) = c.probe(sk1ll_daemon::local_api::Method::GET, path).await.unwrap();
            assert_eq!(status, 400, "{path}");
        }
    });
    assert_eq!(read(&cfg.activity_path()), before);
}

/// The log names items, Harnesses and Machines. Whatever else an operation
/// touches stays out of it, also when it fails.
#[test]
fn nothing_private_gets_into_the_log() {
    const SECRET: &str = "s3cret";
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    m.repo.commit_all("first");
    let bare = m.root().join("s3cret-backup.git");
    sk1ll_testkit::git::init_bare(&bare);
    let hook = bare.join("hooks/pre-receive");
    write(&hook, "#!/bin/sh\necho 'token s3cret refused' >&2\nexit 1\n");
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.draft_fresh().await.unwrap();
        m.repo.skill(Skill::new("pdf").id("pdf-id").body("content s3cret"));
        m.repo.write("notes/s3cret.txt", SECRET);
        let commit = CommitRequest {
            items: vec!["pdf".into(), "other:notes/s3cret.txt".into()],
            message: Some("message s3cret".into()),
            author: Some("s3cret <s3cret@example.com>".into()),
            reviewed: None,
        };
        c.call::<ep::Commit>((), &commit).await.unwrap();
        // Credentials in a URL nothing listens at, then a remote that prints a secret.
        m.repo.git(&["remote", "add", "origin", "http://me:s3cret@127.0.0.1:9/s3cret.git"]);
        c.draft_fresh().await.unwrap();
        c.push().await.unwrap_err();
        for url in ["http://127.0.0.1:9/s3cret.git", bare.to_str().unwrap()] {
            c.call::<ep::ChangeBackup>((), &BackupChange::Set { url: url.into() }).await.unwrap();
            c.push().await.unwrap_err();
        }
        // Set aside, with a file name: from the repo, and from a Harness.
        m.repo.write("notes/s3cret.txt", "a draft s3cret");
        c.draft_fresh().await.unwrap();
        let all = RestoreRequest { all: true, ..Default::default() };
        let kept = c.call::<ep::Restore>((), &all).await.unwrap().overwritten;
        assert!(kept[0].contains(SECRET), "the id of a recovery entry has the file's name: {kept:?}");
        c.call::<ep::DiscardDisplaced>(&kept[0], &()).await.unwrap();
        let config = read(&cfg.machine_config);
        let dir = m.root().join("s3cret-skills");
        write(&cfg.machine_config, &format!("{config}\n[harnesses.mine]\nskills = \"{}\"\n", dir.display()));
        c.draft_fresh().await.unwrap();

        let page = page(c, Default::default()).await;
        let mut lines: Vec<_> = page.entries.iter().map(line).collect();
        lines.reverse();
        assert_eq!(
            lines,
            [
                "commit_created skill:pdf other:file?",
                "backup_failed Unreachable",
                "backup_failed Unreachable",
                "backup_failed Refused",
                "recovery_kept other:file? x1",
                "recovery_discarded other:file? x1",
                "harness_added in mine",
            ]
        );
        let shown = serde_json::to_string(&page).unwrap();
        let stored = read(&cfg.activity_path());
        for text in [&shown, &stored] {
            let root = m.root().to_str().unwrap();
            for private in [SECRET, "127.0.0.1", "example.com", "notes", root] {
                assert!(!text.contains(private), "{private} in {text}");
            }
        }
    });
}

/// A log that can't be written costs entries, never the operation.
#[test]
fn a_log_that_cannot_be_written_stops_nothing() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    std::fs::create_dir_all(cfg.activity_path()).unwrap();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let sha = commit(c, &["pdf"]).await;
        assert_eq!(m.repo.head(), sha);
        c.set_assignment(&toggle("pdf-id", false)).await.unwrap();
        c.call::<ep::Activity>(&ActivityQuery::default(), &()).await.unwrap_err();
        std::fs::remove_dir(cfg.activity_path()).unwrap();
        c.set_assignment(&toggle("pdf-id", true)).await.unwrap();
        assert_eq!(page(c, Default::default()).await.entries.len(), 1);
    });
}
