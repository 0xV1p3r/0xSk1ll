//! One Machine end to end: a `sk1ll-daemon` process with its own HOME and
//! XDG dirs and no global git config, driven through its local API, its
//! backup a bare repo in the same directory. Linked Machines are in
//! `peers.rs`.

use std::path::Path;
use std::time::Duration;

use sk1ll_daemon::client::Client;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AddImportRequest, BackupState, CommitRequest, ConflictDiffRequest, ConflictKind, ConflictTarget, Fresh,
    ImportChangesQuery, ItemQuery, ItemsQuery, PullKeepRequest, PullResult, ResolveImportRequest, RestoreRequest,
    SetHarnessEnabled, SyncPreviewQuery, UpdateImportQuery,
};
use sk1ll_daemon::state::{PullState, load_record};
use sk1ll_proto::{
    Assignment, AssignmentChanges, HarnessAssignment, ItemRef, MachineReport, MachineStatus, ToggleChange, ToggleKind,
};

use sk1ll_testkit::daemon::{DaemonMachine, HARNESS, skill_id};
use sk1ll_testkit::eventually;
use sk1ll_testkit::git::git;

fn machine(id: &str) -> DaemonMachine {
    DaemonMachine::new(id, env!("CARGO_BIN_EXE_sk1ll-daemon"))
        .with_env("TOKIO_WORKER_THREADS", "2")
        .with_env("SK1LL_NOTIFICATIONS", "0")
}

/// The report once it lists a conflict of `item`. `conflicts()` can't stand in
/// for this wait: it answers from the Snapshot, which a reconcile publishes
/// just before its report.
async fn report_with_conflict(m: &DaemonMachine, item: ItemRef) -> MachineReport {
    eventually(|| async { Some(m.status().await.report).filter(|r| r.conflicts.iter().any(|c| c.item == item)) }).await
}

fn assert_indexed_copy(dir: &Path, name: &str) {
    let bytes = std::fs::read(dir.join(sk1ll_core::sync::INDEX_PATH)).unwrap();
    let index: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let copy = dir.join(name);
    let token = std::fs::read_to_string(copy.join(sk1ll_core::sync::PLACEMENT_MARKER)).unwrap();
    let entry = &index["entries"][name];
    assert_eq!(entry["kind"], "copy");
    assert_eq!(entry["hash"], sk1ll_core::hash::hash_dir(&copy).unwrap());
    assert_eq!(entry["token"], token);
    assert!(entry["payload"].as_str().is_some_and(|hash| hash.starts_with("sha256:")));
    assert_eq!(index["pending"], serde_json::json!({}));
}

fn write(dir: &Path, file: &str, body: &str) {
    sk1ll_testkit::write(&dir.join(file), body);
}

/// A Machine whose repo has skills x, y, z, backed up to a bare repo of its
/// own, with exactly `on` of them assigned.
fn solo(id: &str, on: &[&str]) -> DaemonMachine {
    let m = machine(id);
    let repo = m.repo();
    sk1ll_core::Repo::init(&repo).unwrap();
    for s in ["x", "y", "z"] {
        m.write_repo(&format!("personal/{s}/SKILL.md"), &format!("{s}\n"));
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "--quiet", "-m", "seed"]);
    m.back_up_to(&m.home.path().join("origin.git"));
    git(&repo, &["push", "--quiet", "-u", "origin", "main"]);
    let skills = ["x", "y", "z"].iter().map(|s| (skill_id(s), on.contains(s))).collect();
    let harness = HarnessAssignment { skills, ..HarnessAssignment::all_off() };
    assigned(&m, |a| drop(a.harnesses.insert(HARNESS.into(), harness)));
    m
}

/// Changes the Assignment file as a hand edit would.
fn assigned(m: &DaemonMachine, change: impl FnOnce(&mut Assignment)) {
    let mut assignment = Assignment::load(&m.assignment_path()).unwrap();
    change(&mut assignment);
    assignment.save(&m.assignment_path()).unwrap();
}

/// `alpha` and `beta` with one repo, holding skill `x`, and one backup, not
/// linked: each takes the other's commits by pulling. Returns both and the
/// Baseline.
async fn pair() -> (DaemonMachine, DaemonMachine, String) {
    let (mut a, mut b) = (machine("alpha"), machine("beta"));
    sk1ll_core::Repo::init(&a.repo()).unwrap();
    a.write_repo("personal/x/SKILL.md", "x v1\n");
    let bare = a.home.path().join("origin.git");
    a.back_up_to(&bare);
    a.start().await;
    let first = a.commit_all().await.sha;
    assert!(a.client.push().await.unwrap().pushed);
    std::fs::create_dir_all(b.repo().parent().unwrap()).unwrap();
    git(b.home.path(), &["clone", "--quiet", bare.to_str().unwrap(), b.repo().to_str().unwrap()]);
    b.start().await;
    (a, b, first)
}

/// Another clone of `bare`, for commits made elsewhere.
fn elsewhere(m: &DaemonMachine, bare: &Path) -> std::path::PathBuf {
    let clone = m.home.path().join("elsewhere");
    git(m.home.path(), &["clone", "--quiet", bare.to_str().unwrap(), clone.to_str().unwrap()]);
    clone
}

/// Commits everything in `clone` and pushes it; returns the commit.
fn push_all(clone: &Path, message: &str) -> String {
    git(clone, &["add", "-A"]);
    git(clone, &["commit", "--quiet", "-m", message]);
    git(clone, &["push", "--quiet", "origin", "main"]);
    git(clone, &["rev-parse", "HEAD"])
}

fn toggle(name: &str, enabled: bool) -> ToggleChange {
    ToggleChange {
        harness: HARNESS.into(),
        kind: ToggleKind::Skill,
        item_id: Some(skill_id(name)),
        name: Some(name.into()),
        enabled: Some(enabled),
    }
}

#[tokio::test]
async fn blocked_pull_reports_clashes_and_keeps_files() {
    let (a, mut b, base) = pair().await;
    b.write_repo("personal/x/SKILL.md", "x by beta\n");
    a.write_repo("personal/x/SKILL.md", "x by alpha\n");
    let p = a.commit(&["x"]).await;
    a.client.push().await.unwrap();

    let blocked = b.client.pull().await.unwrap();
    assert!(matches!(blocked, PullResult::Blocked { pending: false, .. }), "{blocked:?}");
    let s = b.status().await;
    assert_eq!(s.report.clashes, [ItemRef::Skill("x".into())]);
    assert_eq!(s.report.baseline.as_deref(), Some(base.as_str()), "stays on the old baseline");
    assert_eq!(s.headline, MachineStatus::Blocked);
    assert_eq!(std::fs::read_to_string(b.repo().join("personal/x/SKILL.md")).unwrap(), "x by beta\n");
    assert_eq!(b.head(), base);

    // The state file remembers the block and what it is about, so a daemon
    // restarted without its backup still reports it.
    let record = load_record(&b.state_path(), &b.repo()).unwrap();
    assert!(
        matches!(&record.pull, PullState::Blocked { baseline, items, .. } if *baseline == p.sha && *items == s.report.clashes),
        "{record:?}"
    );
    b.stop();
    let bare = a.home.path().join("origin.git");
    let away = a.home.path().join("away.git");
    std::fs::rename(&bare, &away).unwrap();
    b.start().await;
    let s = b.status().await;
    assert!(s.report.blocked && s.report.behind, "{s:?}");
    assert_eq!(s.report.clashes, [ItemRef::Skill("x".into())]);
    assert_eq!(s.stopped.unwrap().commit, p.sha);

    // Restoring the clashing item is a draft change: the pull is retried.
    let kept = b
        .client
        .call::<ep::Restore>((), &RestoreRequest { items: vec!["x".into()], ..Default::default() })
        .await
        .unwrap()
        .kept;
    eventually(|| async {
        let s = b.status().await;
        (!s.report.blocked && s.report.baseline.as_deref() == Some(p.sha.as_str())).then_some(())
    })
    .await;
    assert_eq!(std::fs::read_to_string(b.repo().join("personal/x/SKILL.md")).unwrap(), "x by alpha\n");
    let id = kept.into_iter().next().expect("a recovery entry");
    let report = serde_json::json!([{ "item": "skill:x", "entry": id, "error": "the keep stopped after its pull" }]);
    std::fs::write(b.repo().join(".git/sk1ll-keep-report.json"), report.to_string()).unwrap();
    // A fresh read waits for, and runs, a reconcile, which reads the report.
    let listed = || async {
        b.client.call::<ep::Recovered>(Fresh { fresh: true }, &()).await.unwrap();
        b.client.status().await.unwrap().keep_report.iter().any(|u| u.entry.as_ref() == Some(&id))
    };
    eventually(|| async { listed().await.then_some(()) }).await;
    assert!(listed().await, "still there after another reconcile");
    b.client.call::<ep::DiscardDisplaced>(&id, &()).await.unwrap();
    eventually(|| async { (!listed().await).then_some(()) }).await;
    assert!(!b.repo().join(".git/sk1ll-keep-report.json").exists());
}

/// `POST /pull/keep` takes the new Baseline and puts the Draft's version
/// back on top: the Machine is no longer Blocked and its version is Draft.
/// Here, not among the library's tests: its recovery entries are in this
/// daemon's own state directory, which no other test's reconcile lists.
#[tokio::test]
async fn keep_mine_clears_blocked_with_the_draft_on_top() {
    let (a, b, _) = pair().await;
    b.write_repo("personal/x/SKILL.md", "x by beta\n");
    a.write_repo("personal/x/SKILL.md", "x by alpha\n");
    let p = a.commit(&["x"]).await;
    a.client.push().await.unwrap();
    b.client.pull().await.unwrap();
    assert!(b.status().await.report.blocked);

    let request = |items: &[&str], all| PullKeepRequest { items: items.iter().map(|i| i.to_string()).collect(), all };
    let refused = b.client.call::<ep::PullKeep>((), &request(&["rule:none"], false)).await.unwrap_err();
    assert!(refused.to_string().contains("is not in the Draft"), "{refused}");
    let kept = b.client.call::<ep::PullKeep>((), &request(&["x"], false)).await.unwrap();
    assert!(matches!(kept.pull, PullResult::Updated { .. }), "{kept:?}");
    assert_eq!(kept.kept, [ItemRef::Skill("x".into())]);
    assert_eq!(std::fs::read_to_string(b.repo().join("personal/x/SKILL.md")).unwrap(), "x by beta\n");
    assert_eq!(b.head(), p.sha, "on the new baseline");
    let s = b.status().await;
    assert!(!s.report.blocked, "{s:?}");
    assert!(s.report.drafts.contains(&ItemRef::Skill("x".into())), "{s:?}");
}

// ---------------------------------------------------------------------------
// Review findings

/// The local API answers only once local edits are watched.
#[tokio::test]
async fn edits_made_once_the_api_answers_reach_the_harness() {
    let mut m = solo("solo", &["x"]);
    m.start().await;
    m.write_repo("personal/x/SKILL.md", "edited\n");
    eventually(|| async { (m.harness_skill("x").as_deref() == Some("edited\n")).then_some(()) }).await;
}

/// #10: edits arriving faster than the debounce still sync within the
/// maximum debounce.
#[tokio::test]
async fn a_stream_of_edits_cannot_postpone_the_sync() {
    let mut m = solo("solo", &["x"]).with_env("SK1LL_DEBOUNCE", "300ms").with_env("SK1LL_DEBOUNCE_MAX", "1s");
    m.start().await;
    eventually(|| async { (m.harness_skill("x").as_deref() == Some("x\n")).then_some(()) }).await;

    let started = std::time::Instant::now();
    for i in 0.. {
        m.write_repo("personal/x/SKILL.md", &format!("x {i}\n"));
        if m.harness_skill("x").as_deref() != Some("x\n") {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(8), "never synced while edits kept coming");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// #5: the daemon holds core's engine lock while it runs, and refuses to
/// start while another process holds it.
#[tokio::test]
async fn the_daemon_holds_the_engine_lock() {
    let mut a = machine("alpha");
    sk1ll_core::Repo::init(&a.repo()).unwrap();
    a.start().await;
    assert!(sk1ll_core::EngineLock::try_acquire(&a.repo()).unwrap().is_none(), "held by the running daemon");

    a.stop();
    let held = sk1ll_core::EngineLock::acquire(&a.repo()).unwrap();
    a.start_fails().await;
    assert!(a.log().contains("another sk1ll process"), "{}", a.log());
    assert!(!a.client.socket().exists(), "its socket is gone");

    drop(held);
    a.start().await;
    assert!(sk1ll_core::EngineLock::try_acquire(&a.repo()).unwrap().is_none());
}

#[tokio::test]
async fn replacing_a_watched_skills_directory_rearms_the_watch() {
    const WAKE: &str = "file changes: waking a reconcile";
    // No periodic reconcile within the test, wakes that fire fast,
    // and a log line for each wake file events cause.
    let mut m = solo("solo", &["x"])
        .with_env("SK1LL_RECONCILE_INTERVAL", "1h")
        .with_env("SK1LL_FULL_RECONCILE_INTERVAL", "1h")
        .with_env("SK1LL_DEBOUNCE", "100ms")
        .with_env("SK1LL_DEBOUNCE_MAX", "300ms")
        .with_env("RUST_LOG", "info,sk1ll_daemon=debug");
    m.start().await;
    // The initial watches are in place before the local API answers.
    eventually(|| async { (m.harness_skill("x").as_deref() == Some("x\n")).then_some(()) }).await;
    std::fs::rename(m.skills(), m.skills().with_file_name("old-skills")).unwrap();
    std::fs::create_dir(m.skills()).unwrap();
    // Placed again: the daemon saw the replacement, with no reconcile due for an hour.
    eventually(|| async { (m.harness_skill("x").as_deref() == Some("x\n")).then_some(()) }).await;
    // Idle: no file-event wake in a whole cycle of waiting out the debounce
    // maximum and a fresh read, which waits for the reconcile running.
    let wakes = || m.log().matches(WAKE).count();
    let mut before = wakes();
    loop {
        tokio::time::sleep(Duration::from_millis(600)).await;
        m.client.call::<ep::Recovered>(Fresh { fresh: true }, &()).await.unwrap();
        match wakes() {
            now if now == before => break,
            now => before = now,
        }
    }
    // One edit, no retry: the conflict it causes must come with a wake the watch caused.
    std::fs::write(m.skills().join("x/SKILL.md"), "edited in the replacement directory\n").unwrap();
    eventually(|| async {
        m.status().await.report.conflicts.iter().any(|c| c.item == ItemRef::Skill("x".into())).then_some(())
    })
    .await;
    assert!(wakes() > before, "the edit's wake came from the watch on the new directory");
}

/// Sends `route` with `body` to the daemon's socket, and disconnects without
/// reading the response once `reached` is done.
async fn request_and_leave(m: &DaemonMachine, route: &str, body: &str, reached: impl Future<Output = ()>) {
    use tokio::io::AsyncWriteExt;
    let mut stream = tokio::net::UnixStream::connect(m.client.socket()).await.unwrap();
    let request = format!(
        "{route} HTTP/1.1\r\nHost: localhost\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), reached).await.expect("the request got that far");
    drop(stream);
    // Long enough for the daemon to notice.
    tokio::time::sleep(Duration::from_millis(300)).await;
}

/// A pull whose client leaves while git fetches keeps the next git network
/// operation waiting until that git has ended.
#[tokio::test]
async fn a_disconnected_clients_fetch_still_holds_up_the_next_one() {
    let probe = tempfile::tempdir().unwrap();
    let (runs, release) = (probe.path().join("runs"), probe.path().join("release"));
    let ssh = format!(
        "echo start >> '{runs}'; until test -f '{release}'; do sleep 0.04; done; echo end >> '{runs}'; exit 7; :",
        runs = runs.display(),
        release = release.display()
    );
    let mut m = solo("solo", &["x"])
        .with_env("GIT_SSH_COMMAND", &ssh)
        .with_env("GIT_SSH_VARIANT", "simple")
        .with_env("SK1LL_GIT_TIMEOUT", "20s");
    m.start().await;
    git(&m.repo(), &["remote", "set-url", "origin", "ssh://sk1ll.invalid/slow.git"]);
    let log = || std::fs::read_to_string(&runs).unwrap_or_default();
    let started = async { eventually(|| async { (!log().is_empty()).then_some(()) }).await };
    request_and_leave(&m, "POST /pull", "", started).await;

    let client = m.client.clone();
    let next = tokio::spawn(async move { client.pull().await });
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(log(), "start\n", "the next fetch started beside the first");
    sk1ll_testkit::write(&release, "");
    assert!(next.await.unwrap().unwrap_err().message.contains("Could not read from remote repository"));
    assert_eq!(log(), "start\nend\nstart\nend\n");
}

/// Processes whose command line mentions `needle`.
#[cfg(target_os = "linux")]
fn processes_mentioning(needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        if let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) {
            let cmdline = String::from_utf8_lossy(&cmdline).replace('\0', " ");
            if cmdline.contains(needle) {
                found.push(format!("{}: {cmdline}", entry.file_name().to_string_lossy()));
            }
        }
    }
    found
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_clone_gives_up_at_the_git_deadline() {
    use sk1ll_daemon::local_api::CloneRequest;
    // A host that accepts connections and then never says a word.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for s in listener.incoming() {
            held.push(s);
        }
    });
    let mut m = machine("slow").with_env("SK1LL_GIT_TIMEOUT", "300ms");
    m.start().await;
    let url = format!("http://127.0.0.1:{port}/repo.git");
    let error = m.client.call::<ep::Clone>((), &CloneRequest { url }).await.unwrap_err();
    assert!(error.message.contains("timed out"), "{error}");
    assert!(!m.repo().join(".git").exists(), "no half-made clone is left behind");
    // git and its remote helper are gone, not left hanging on the connection.
    let needle = format!("127.0.0.1:{port}/");
    let gone = std::time::Instant::now() + Duration::from_secs(5);
    while !processes_mentioning(&needle).is_empty() && std::time::Instant::now() < gone {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(processes_mentioning(&needle), Vec::<String>::new());
}

#[tokio::test]
async fn displaced_conflicts_are_reported_and_resolved() {
    let mut m = solo("solo", &["x"]);
    let state = m.home.path().join("state");
    m = m.with_env("XDG_STATE_HOME", state.to_str().unwrap());
    m.start().await;
    eventually(|| async { m.harness_skill("x").map(drop) }).await;
    let mut open = std::fs::OpenOptions::new().append(true).open(m.skills().join("x/SKILL.md")).unwrap();
    m.write_repo("personal/x/SKILL.md", "draft v2\n");
    let entry =
        eventually(|| async { m.client.recovered().await.ok()?.into_iter().find(|entry| entry.name == "x") }).await;
    use std::io::Write;
    open.write_all(b"late harness edit\n").unwrap();
    drop(open);
    let id = entry.id.unwrap();
    let index = state.join("sk1ll/displaced/.index").join(&id);
    std::fs::remove_file(index).unwrap();
    m.client.sync(&Default::default()).await.unwrap();
    eventually(|| async {
        m.status()
            .await
            .report
            .conflicts
            .iter()
            .any(|c| c.harness == HARNESS && c.item == ItemRef::Skill("x".into()))
            .then_some(())
    })
    .await;
    let target = m.client.call::<ep::AdoptDisplaced>(&id, &()).await.unwrap();
    assert_eq!(target, m.repo().join("personal/x"));
    assert_eq!(std::fs::read_to_string(target.join("SKILL.md")).unwrap(), "x\nlate harness edit\n");
    assert!(m.client.conflicts().await.unwrap().is_empty());
    // The Draft edit it replaced is in no other copy: kept, and it counts.
    let draft = m.client.recovered().await.unwrap().into_iter().find(|e| e.harness == "repo").unwrap();
    assert!(draft.changed, "{draft:?}");
    assert_eq!(std::fs::read_to_string(draft.path.unwrap().join("SKILL.md")).unwrap(), "draft v2\n");
    assert_eq!(m.status().await.report.conflicts.len(), 1);
    m.client.call::<ep::DiscardDisplaced>(draft.id.as_deref().unwrap(), &()).await.unwrap();
    assert!(m.status().await.report.conflicts.is_empty());
}

/// A pasted link is resolved without touching the repo, then one of its
/// skills is added into the draft.
#[tokio::test]
async fn imports_resolve_links_and_add_one_skill() {
    let mut m = solo("solo", &["x"]);
    let source = m.home.path().join("source");
    write(&source.join("skills/pdf"), "SKILL.md", "---\ndescription: Work with PDFs\n---\n");
    write(&source.join("skills/x"), "SKILL.md", "---\ndescription: Clashes with personal x\n---\n");
    git(&source, &["init", "--quiet", "-b", "main"]);
    git(&source, &["add", "-A"]);
    git(&source, &["commit", "--quiet", "-m", "skills"]);
    let link = source.to_string_lossy().into_owned();
    m.start().await;

    let req = ResolveImportRequest { link: link.clone(), path: String::new(), git_ref: String::new() };
    let r = m.client.call::<ep::ResolveImport>((), &req).await.unwrap();
    assert_eq!((r.source.as_str(), r.git_ref.as_str()), (link.as_str(), "HEAD"));
    let found: Vec<_> = r.candidates.iter().map(|c| (c.path.as_str(), c.default_name.as_str(), c.taken)).collect();
    assert_eq!(found, [("skills/pdf", "pdf", false), ("skills/x", "x", true)]);
    assert_eq!(r.candidates[0].description.as_deref(), Some("Work with PDFs"));
    assert!(m.client.draft().await.unwrap().is_empty(), "resolving leaves the repo alone");

    let add = |path: Option<&str>| AddImportRequest {
        name: String::new(),
        source: link.clone(),
        path: path.map(Into::into),
        git_ref: None,
        commit: None,
    };
    let err = m.client.call::<ep::AddImport>((), &add(None)).await.unwrap_err();
    assert_eq!(err.status, Some(400));
    assert!(err.message.contains("skills/pdf, skills/x"), "{}", err.message);
    // Upstream moves on after the preview; the previewed commit is what's added.
    write(&source.join("skills/pdf"), "SKILL.md", "---\ndescription: v2\n---\n");
    git(&source, &["commit", "--quiet", "-am", "v2"]);
    let added = m
        .client
        .call::<ep::AddImport>((), &AddImportRequest { commit: Some(r.commit.clone()), ..add(Some("skills/pdf")) })
        .await
        .unwrap();
    assert_eq!((added.name.as_str(), added.new_commit.as_str()), ("pdf", r.commit.as_str()));
    let vendored = std::fs::read_to_string(m.repo().join("imported/pdf/SKILL.md")).unwrap();
    assert!(vendored.contains("Work with PDFs"), "{vendored}");
    let draft = eventually(|| async {
        let d = m.client.draft().await.unwrap();
        (!d.is_empty()).then_some(d)
    })
    .await;
    assert!(draft.iter().any(|d| d.item == ItemRef::Skill("pdf".into())), "{draft:?}");

    let selected_ref =
        m.client.call::<ep::ResolveImport>((), &ResolveImportRequest { git_ref: "main".into(), ..req }).await.unwrap();
    assert_eq!(selected_ref.git_ref, "main");
    let local = m.repo().join("imported/pdf/SKILL.md");
    std::fs::write(&local, "my edits").unwrap();
    let preview = m
        .client
        .call::<ep::ImportChanges>(("pdf", &ImportChangesQuery { upstream: Some(selected_ref.commit.clone()) }), &())
        .await
        .unwrap();
    assert_eq!(preview.locked, r.commit);
    assert_eq!(preview.commits[0].subject, "v2");
    assert_eq!(preview.files, ["skills/pdf/SKILL.md"]);
    let error = m.client.call::<ep::UpdateImport>(("pdf", UpdateImportQuery::default()), &()).await.unwrap_err();
    assert_eq!(error.status, Some(400));
    assert!(error.message.contains("locally modified imports: pdf"), "{}", error.message);
    assert!(error.message.contains("fork") && error.message.contains("overwrite"), "{}", error.message);
    assert_eq!(std::fs::read_to_string(&local).unwrap(), "my edits");
    write(&source.join("skills/pdf"), "SKILL.md", "---\ndescription: v3\n---\n");
    git(&source, &["commit", "--quiet", "-am", "v3"]);
    let rejected = m.client.update_reviewed_import("pdf", true, Some(&preview.upstream)).await.unwrap_err();
    assert_eq!(rejected.status, Some(409));
    assert_eq!(std::fs::read_to_string(&local).unwrap(), "my edits");
    let fresh = m.client.call::<ep::ImportChanges>(("pdf", &ImportChangesQuery { upstream: None }), &()).await.unwrap();
    let updated = m.client.update_reviewed_import("pdf", true, Some(&fresh.upstream)).await.unwrap();
    assert_eq!(updated.new_commit, fresh.upstream);
    assert!(std::fs::read_to_string(&local).unwrap().contains("v3"));
}

/// A GitHub folder link with an explicit `ref` and an explicit root `path`
/// (`""`, as the GUI sends it): both override the link. GitHub is a local
/// repo here (`url.<dir>.insteadOf`).
#[tokio::test]
async fn an_explicit_root_path_overrides_a_folder_link() {
    let gh = tempfile::tempdir().unwrap();
    let source = gh.path().join("o/r.git");
    write(&source, "SKILL.md", "---\ndescription: The root skill\n---\n");
    write(&source.join("sub/pdf"), "SKILL.md", "---\ndescription: PDFs\n---\n");
    git(&source, &["init", "--quiet", "-b", "main"]);
    git(&source, &["add", "-A"]);
    git(&source, &["commit", "--quiet", "-m", "skills"]);
    let base = format!("file://{}/", gh.path().display());
    let mut m = solo("solo", &["x"])
        .with_env("GIT_CONFIG_COUNT", "1")
        .with_env("GIT_CONFIG_KEY_0", &format!("url.{base}.insteadOf"))
        .with_env("GIT_CONFIG_VALUE_0", "https://github.com/");
    m.start().await;

    let link = "https://github.com/o/r/tree/main/sub/pdf";
    let r = m
        .client
        .call::<ep::ResolveImport>(
            (),
            &ResolveImportRequest { link: link.into(), path: String::new(), git_ref: String::new() },
        )
        .await
        .unwrap();
    assert_eq!((r.source.as_str(), r.git_ref.as_str()), ("github:o/r", "main"));
    assert_eq!(r.candidates.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["sub/pdf"]);

    let req: AddImportRequest = serde_json::from_value(serde_json::json!({
        "name": "", "source": link, "path": "", "ref": "HEAD",
    }))
    .unwrap();
    let added = m.client.call::<ep::AddImport>((), &req).await.unwrap();
    assert_eq!((added.name.as_str(), added.new_commit.as_str()), ("r", r.commit.as_str()));
    let vendored = std::fs::read_to_string(m.repo().join("imported/r/SKILL.md")).unwrap();
    assert!(vendored.contains("The root skill"), "{vendored}");
    let manifest = std::fs::read_to_string(m.repo().join("sk1ll.toml")).unwrap();
    assert!(manifest.contains("[import.r]\nsource = \"github:o/r\"\nref = \"HEAD\""), "{manifest}");
}

/// A resolve stuck fetching (an ssh that never answers) holds up no other
/// call, including ones that need the engine mutex, and ends at the git
/// deadline.
#[tokio::test]
async fn a_hanging_fetch_blocks_no_other_call() {
    let probe = tempfile::tempdir().unwrap();
    let pidfile = probe.path().join("ssh.pid");
    let ssh = format!("sleep 30 & echo $! > '{}'; wait; :", pidfile.display());
    let mut m = solo("solo", &["x"])
        .with_env("GIT_SSH_COMMAND", &ssh)
        .with_env("GIT_SSH_VARIANT", "simple")
        .with_env("SK1LL_GIT_TIMEOUT", "4s");
    m.start().await;

    let client = m.client.clone();
    let req = ResolveImportRequest {
        link: "ssh://sk1ll.invalid/slow.git".into(),
        path: String::new(),
        git_ref: String::new(),
    };
    let stuck = tokio::spawn(async move { client.call::<ep::ResolveImport>((), &req).await });
    eventually(|| async { pidfile.exists().then_some(()) }).await;

    let started = std::time::Instant::now();
    m.client.status().await.unwrap();
    m.client.items().await.unwrap();
    m.client.draft().await.unwrap();
    m.client.sync(&Default::default()).await.unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(2), "other calls waited {elapsed:?} for the fetch");
    assert!(!stuck.is_finished(), "the fetch was still hanging");

    let err = stuck.await.unwrap().unwrap_err();
    assert!(err.message.contains("timed out"), "{}", err.message);
}

/// A pull's fetch waits for the backup without the engine mutex, so the
/// read-only endpoints (which never take it) and engine operations alike keep
/// answering.
#[tokio::test]
async fn reads_and_syncs_answer_while_a_pull_fetches() {
    use sk1ll_daemon::local_api::{ContentQuery, FileQuery};
    let probe = tempfile::tempdir().unwrap();
    let pidfile = probe.path().join("ssh.pid");
    let release = probe.path().join("release");
    let ssh = format!(
        "echo ready > '{}'; for i in $(seq 1 250); do test -f '{}' && exit 7; sleep 0.04; done; exit 8",
        pidfile.display(),
        release.display()
    );
    let mut m = solo("solo", &["x"])
        .with_env("GIT_SSH_COMMAND", &ssh)
        .with_env("GIT_SSH_VARIANT", "simple")
        .with_env("SK1LL_GIT_TIMEOUT", "8s")
        .with_env("SK1LL_RECONCILE_INTERVAL", "1h");
    m.start().await;
    eventually(|| async { m.harness_skill("x").map(drop) }).await;
    // A draft change, and a conflict: a hand edit of a synced skill.
    m.write_repo("personal/x/SKILL.md", "x edited\n");
    eventually(|| async { (m.harness_skill("x")? == "x edited\n").then_some(()) }).await;
    write(&m.skills().join("x"), "SKILL.md", "edited in the harness\n");
    eventually(|| async { (!m.status().await.report.conflicts.is_empty()).then_some(()) }).await;

    git(&m.repo(), &["remote", "set-url", "origin", "ssh://sk1ll.invalid/slow.git"]);
    let client = m.client.clone();
    let stuck = tokio::spawn(async move { client.pull().await });
    eventually(|| async { pidfile.exists().then_some(()) }).await;

    let query = ContentQuery { item: "skill:x".into(), hash: None, harness: None };
    let started = std::time::Instant::now();
    let draft = m.client.draft().await.unwrap();
    assert_eq!(draft.iter().map(|d| d.item.to_string()).collect::<Vec<_>>(), ["skill:x"]);
    assert!(
        m.client.call::<ep::Diff>(&ItemQuery { item: "skill:x".into() }, &()).await.unwrap().diff.contains("+x edited")
    );
    assert!(
        m.client
            .call::<ep::CommitMessage>(&ItemsQuery::new(&["skill:x".into()]), &())
            .await
            .unwrap()
            .message
            .contains('x')
    );
    assert!(m.client.call::<ep::Skills>((), &()).await.unwrap().iter().any(|e| e.name == "x"));
    assert!(m.client.call::<ep::SkillTree>(&query, &()).await.unwrap().iter().any(|f| f.path == "SKILL.md"));
    let query = FileQuery { content: query, path: "SKILL.md".into() };
    assert_eq!(m.client.skill_file(&query).await.unwrap().text.as_deref(), Some("x edited\n"));
    let conflicts = m.client.conflicts().await.unwrap();
    assert_eq!(conflicts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["x"]);
    m.client.recovered().await.unwrap();
    let request = ConflictDiffRequest::Target(ConflictTarget {
        harness: HARNESS.into(),
        name: "x".into(),
        kind: ConflictKind::Skill,
    });
    assert!(m.client.call::<ep::ConflictDiff>((), &request).await.unwrap().diff.contains("edited in the harness"));
    assert_eq!(m.client.harnesses().await.unwrap().len(), 1);
    assert!(!m.client.items().await.unwrap().is_empty());
    m.client.status().await.unwrap();
    m.client.sync(&Default::default()).await.unwrap();
    // The fetch holds the pull for 8 s (the git timeout): well under that
    // is not waiting for it, with room for a loaded machine.
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(6), "the calls waited {elapsed:?} for the pull");
    assert!(!stuck.is_finished(), "the pull was still fetching");

    sk1ll_testkit::write(&release, "answered");
    let err = stuck.await.unwrap().unwrap_err();
    assert!(err.message.contains("Could not read from remote repository"), "{}", err.message);
}

#[tokio::test]
async fn skills_api_browses_content_and_adopts() {
    use sk1ll_daemon::local_api::{ContentQuery, ContentType, FileQuery};
    let mut m = machine("skills");
    // Identical copies in two Harnesses, a differing third, and an empty
    // fourth whose new-skills default is off.
    let config = m.machine_toml();
    let mut text = std::fs::read_to_string(&config).unwrap();
    for h in ["second", "different", "empty"] {
        text.push_str(&format!(
            "\n[harnesses.{h}]\nskills = {:?}\nmode = \"copy\"\n",
            m.home.path().join(h).to_str().unwrap()
        ));
    }
    std::fs::write(config, text).unwrap();
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    assigned(&m, |a| {
        for h in ["different", "empty"] {
            a.harnesses.insert(h.into(), HarnessAssignment::all_off());
        }
    });
    m.start().await;
    m.write_repo("personal/baseline/SKILL.md", "---\ndescription: baseline\n---\nold");
    m.write_repo("instructions/git.md", "---\ndescription: Git\n---\nrule baseline");
    m.commit_all().await;
    m.write_repo("personal/baseline/SKILL.md", "---\ndescription: draft\n---\nnew");
    std::fs::remove_file(m.repo().join("instructions/git.md")).unwrap();
    let items = m.client.call::<ep::Skills>((), &()).await.unwrap();
    let baseline = items.iter().find(|s| s.name == "baseline").unwrap();
    assert!(baseline.in_baseline);
    assert_eq!(baseline.description.as_deref(), Some("draft"));
    assert_eq!(baseline.draft, Some(sk1ll_core::Change::Modified));
    let rule = items.iter().find(|s| s.name == "git").unwrap();
    assert_eq!(rule.kind, ContentType::Rule);
    assert_eq!(rule.draft, Some(sk1ll_core::Change::Deleted));
    let q = |item: &str| ContentQuery { item: item.into(), hash: None, harness: None };
    let file = |item: &str, path: &str| FileQuery { content: q(item), path: path.into() };
    assert!(m.client.skill_file(&file("skill:baseline", "SKILL.md")).await.unwrap().text.unwrap().ends_with("new"));
    assert!(m.client.skill_file(&file("rule:git", "git.md")).await.unwrap().text.unwrap().ends_with("rule baseline"));
    assert_eq!(m.client.call::<ep::SkillTree>(&q("rule:git"), &()).await.unwrap()[0].path, "git.md");
    assert!(m.client.skill_file(&file("skill:baseline", "../sk1ll.toml")).await.is_err());
    std::fs::write(m.repo().join("personal/baseline/binary"), b"\x00\xff").unwrap();
    assert!(m.client.skill_file(&file("skill:baseline", "binary")).await.unwrap().binary);
    for path in [m.skills(), m.home.path().join("second")] {
        write(&path.join("pdf"), "SKILL.md", "---\ndescription: PDFs\n---\nsame");
    }
    write(&m.home.path().join("different/pdf"), "SKILL.md", "different");
    let skills = m.client.call::<ep::Skills>((), &()).await.unwrap();
    let unmanaged = skills.iter().find(|s| s.kind == ContentType::Unmanaged && s.name == "pdf").unwrap();
    assert_eq!(unmanaged.variants.len(), 2);
    assert!(!unmanaged.clashes_with_repo);
    let variant = unmanaged.variants.iter().find(|v| v.locations.len() == 2).unwrap();
    let selected = ContentQuery { hash: Some(variant.hash.clone()), ..q("unmanaged:pdf") };
    assert_eq!(m.client.call::<ep::SkillTree>(&selected, &()).await.unwrap()[0].path, "SKILL.md");
    assert!(
        m.client
            .skill_file(&FileQuery { content: selected, path: "SKILL.md".into() })
            .await
            .unwrap()
            .text
            .unwrap()
            .ends_with("same")
    );
    assert!(m.client.call::<ep::SkillTree>(&q("unmanaged:pdf"), &()).await.is_err());
    let target = ConflictTarget { harness: HARNESS.into(), name: "pdf".into(), kind: ConflictKind::Skill };
    m.client.call::<ep::AdoptUnmanaged>((), &target).await.unwrap();
    assert!(m.repo().join("personal/pdf/SKILL.md").is_file());
    assert_indexed_copy(&m.skills(), "pdf");
    assert_indexed_copy(&m.home.path().join("second"), "pdf");
    // The entire operation may have completed before the local response was
    // lost. Repeating it must still succeed and keep its explicit Assignment.
    m.client.call::<ep::AdoptUnmanaged>((), &target).await.unwrap();

    let snap = m.client.assignment().await.unwrap();
    let pdf = sk1ll_core::Repo::open(m.repo()).unwrap().skills().unwrap().into_iter().find(|s| s.name == "pdf");
    let pdf = pdf.unwrap().id.unwrap();
    assert!(!snap.assignment.skill_enabled("different", Some(&pdf), &Default::default()));
    assert!(!snap.assignment.skill_enabled("empty", Some(&pdf), &Default::default()));
    assert!(!m.home.path().join("empty/pdf").exists());
    assert_eq!(std::fs::read_to_string(m.home.path().join("different/pdf/SKILL.md")).unwrap(), "different");
    assert!(m.skills().join(".sk1ll-tmp/displaced").is_dir());
    let recovered = m.client.recovered().await.unwrap();
    let originals: Vec<_> = recovered
        .iter()
        .filter(|entry| {
            entry.name == "pdf"
                && entry.path.as_ref().is_some_and(|path| {
                    std::fs::read_to_string(path.join("SKILL.md")).is_ok_and(|text| text.ends_with("same"))
                })
        })
        .collect();
    assert_eq!(originals.len(), 2);
    // Each original maps to the skill it was adopted as: its diff and its
    // Adopt both go there.
    let personal = m.repo().canonicalize().unwrap().join("personal/pdf");
    for entry in &originals {
        assert!(entry.adoptable && !entry.changed, "{entry:?}");
        let request = ConflictDiffRequest::Recovery { id: entry.id.clone().unwrap() };
        let diff = m.client.call::<ep::ConflictDiff>((), &request).await.unwrap();
        assert_eq!(diff.target.as_ref().and_then(|t| t.canonicalize().ok()), Some(personal.clone()));
    }
    // Routine copies need no one: the report has no conflict.
    assert!(m.status().await.report.conflicts.is_empty());
    let adopted_to = m.client.call::<ep::AdoptDisplaced>(originals[0].id.as_deref().unwrap(), &()).await.unwrap();
    assert_eq!(adopted_to.canonicalize().unwrap(), personal);

    let skills = m.client.call::<ep::Skills>((), &()).await.unwrap();
    let adopted = skills.iter().find(|s| s.name == "pdf" && s.kind == ContentType::Personal).unwrap();
    assert_eq!(adopted.enabled_harnesses, [HARNESS, "second"]);
    assert_eq!(adopted.draft, Some(sk1ll_core::Change::Added));
    let unmanaged = skills.iter().find(|s| s.kind == ContentType::Unmanaged && s.name == "pdf").unwrap();
    assert!(unmanaged.clashes_with_repo);
    assert!(
        m.client
            .call::<ep::AdoptUnmanaged>(
                (),
                &ConflictTarget { harness: "different".into(), name: "pdf".into(), kind: ConflictKind::Skill }
            )
            .await
            .unwrap_err()
            .message
            .contains("already exists")
    );
}

#[tokio::test]
async fn unmanaged_adoption_retries_after_crash_between_publication_and_assignment() {
    let mut m = machine("adopt-retry");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    write(&m.skills().join("pdf"), "SKILL.md", "original user content");
    let repo = sk1ll_core::Repo::open(m.repo()).unwrap();
    let hs = sk1ll_core::MachineConfig::load(&m.machine_toml()).unwrap().harnesses();
    // Simulate a process dying just after atomic draft publication. There is
    // no intent or startup reconciliation; the original is still unmanaged.
    sk1ll_core::sync::unmanaged::prepare(&repo, &hs, HARNESS, "pdf").unwrap();
    m.start().await;
    assert!(!m.skills().join(sk1ll_core::sync::INDEX_PATH).exists());
    let target = ConflictTarget { harness: HARNESS.into(), name: "pdf".into(), kind: ConflictKind::Skill };
    m.client.call::<ep::Adopt>((), &target).await.unwrap();
    let snap = m.client.assignment().await.unwrap();
    let pdf = sk1ll_core::Repo::open(m.repo()).unwrap().skills().unwrap().into_iter().find(|s| s.name == "pdf");
    let pdf = pdf.unwrap().id.unwrap();
    assert!(snap.assignment.skill_enabled(HARNESS, Some(&pdf), &Default::default()));
    assert_indexed_copy(&m.skills(), "pdf");
    assert_eq!(m.harness_skill("pdf").unwrap(), "original user content");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gui_creation_import_inventory_check_and_conflict_diff() {
    use sk1ll_core::ImportState;
    use sk1ll_daemon::local_api::{CreateItemRequest, RemoveImportRequest};
    let mut m = solo("gui", &["x"]);
    assigned(&m, |a| {
        a.set_rule(HARNESS, &"diff-rule-id".parse().unwrap(), true);
        // The Import added below gets its Item ID then: the default enables it.
        a.harnesses.get_mut(HARNESS).unwrap().new_skills_default = true;
    });
    m.write_repo(
        "instructions/diff-rule.md",
        &format!("---\nid: diff-rule-id\nharnesses: [{HARNESS}]\npaths: [src/**]\n---\nDraft rule.\n"),
    );
    m.start().await;
    m.client
        .call::<ep::CreateItem>(
            (),
            &CreateItemRequest {
                kind: "rule".into(),
                name: "style".into(),
                description: Some("House style".into()),
                bundled: None,
            },
        )
        .await
        .unwrap();
    assert!(m.repo().join("instructions/style.md").exists());
    assert!(
        m.client
            .call::<ep::CreateItem>(
                (),
                &CreateItemRequest { kind: "rule".into(), name: "style".into(), description: None, bundled: None }
            )
            .await
            .is_err()
    );
    let upstream = tempfile::tempdir().unwrap();
    git(upstream.path(), &["init", "-q", "-b", "main"]);
    write(upstream.path(), "SKILL.md", "upstream v1\n");
    write(upstream.path(), ".sk1ll-id", "vendored content\n");
    std::os::unix::fs::symlink("SKILL.md", upstream.path().join("alias")).unwrap();
    git(upstream.path(), &["add", "."]);
    git(upstream.path(), &["commit", "-qm", "first"]);
    m.client
        .call::<ep::AddImport>(
            (),
            &AddImportRequest {
                name: "external".into(),
                source: upstream.path().display().to_string(),
                path: Some("".into()),
                git_ref: Some("main".into()),
                commit: None,
            },
        )
        .await
        .unwrap();
    let inventory = m.client.call::<ep::Imports>((), &()).await.unwrap();
    assert_eq!(inventory.imports.len(), 1);
    assert_eq!(inventory.imports[0].name, "external");
    assert!(inventory.imports[0].locked.is_some());
    assert_eq!(inventory.imports[0].state, ImportState::Clean);
    write(upstream.path(), "SKILL.md", "upstream v2\n");
    git(upstream.path(), &["commit", "-qam", "second"]);
    let checked = m.client.call::<ep::CheckImports>((), &()).await.unwrap();
    assert!(checked.errors.is_empty(), "{:?}", checked.errors);
    assert_eq!(checked.updates.len(), 1);
    assert_eq!(m.client.call::<ep::Imports>((), &()).await.unwrap().updates, checked.updates);
    eventually(|| async { m.harness_skill("x").filter(|s| s == "x\n") }).await;
    write(&m.skills().join("x"), "SKILL.md", "Harness edit\n");
    let report = report_with_conflict(&m, ItemRef::Skill("x".into())).await;
    let tools = |item: ItemRef| report.items.iter().find(|i| i.item == item).unwrap().placed_in.as_ref().unwrap();
    assert!(tools(ItemRef::Skill("x".into())).is_empty(), "a hand edit is not a successful placement");
    assert_eq!(tools(ItemRef::Rule("diff-rule".into())), &[HARNESS]);
    let edited = std::fs::metadata(m.skills().join("x/SKILL.md"))
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let conflict = m.client.conflicts().await.unwrap().into_iter().find(|v| v.name == "x").unwrap();
    assert!(conflict.detected_at.is_some_and(|at| at >= edited), "{conflict:?}");
    assert_eq!(conflict.overwritable, Some(true), "{conflict:?}");
    // A file sk1ll didn't place is a conflict too, one an overwrite refuses.
    write(&m.skills().join("theirs"), "SKILL.md", "not sk1ll's\n");
    write(&m.repo().join("personal/theirs"), "SKILL.md", "from the repo\n");
    let foreign =
        eventually(|| async { m.client.conflicts().await.ok()?.into_iter().find(|v| v.name == "theirs") }).await;
    assert_eq!(foreign.overwritable, Some(false), "{foreign:?}");
    let target = ConflictTarget { harness: HARNESS.into(), name: "theirs".into(), kind: ConflictKind::Skill };
    assert!(m.client.call::<ep::Overwrite>((), &target).await.is_err());
    std::fs::remove_dir_all(m.skills().join("theirs")).unwrap();
    std::fs::remove_dir_all(m.repo().join("personal/theirs")).unwrap();
    eventually(|| async { m.client.conflicts().await.ok().filter(|v| v.iter().all(|v| v.name != "theirs")) }).await;
    let diff = m
        .client
        .call::<ep::ConflictDiff>(
            (),
            &ConflictDiffRequest::Target(ConflictTarget {
                harness: HARNESS.into(),
                name: "x".into(),
                kind: ConflictKind::Skill,
            }),
        )
        .await
        .unwrap();
    assert!(diff.diff.contains("-Harness edit"), "{}", diff.diff);
    assert!(diff.diff.contains("+x"), "{}", diff.diff);
    assert!(!diff.diff.contains(sk1ll_core::sync::PLACEMENT_MARKER), "{}", diff.diff);
    assert!(!diff.diff.contains(".sk1ll-id"), "{}", diff.diff);

    let rule_dir = m.home.path().join("agent/rules");
    let rule = rule_dir.join("diff-rule.md");
    eventually(|| async { std::fs::read_to_string(&rule).ok() }).await;
    write(&rule_dir, "diff-rule.md", "---\npaths: [src/**]\n---\n\nHarness rule.\n");
    eventually(|| async { m.client.conflicts().await.ok().filter(|v| v.iter().any(|v| v.name == "diff-rule")) }).await;
    let rule_diff = m
        .client
        .call::<ep::ConflictDiff>(
            (),
            &ConflictDiffRequest::Target(ConflictTarget {
                harness: HARNESS.into(),
                name: "diff-rule".into(),
                kind: ConflictKind::Rule,
            }),
        )
        .await
        .unwrap()
        .diff;
    assert!(rule_diff.contains("-Harness rule.") && rule_diff.contains("+Draft rule."), "{rule_diff}");
    assert!(!rule_diff.contains("diff-rule-id") && !rule_diff.contains("harnesses:"), "{rule_diff}");
    eventually(|| async { m.harness_skill("external") }).await;
    let external = m.skills().join("external");
    write(&external, ".sk1ll-id", "changed sidecar\n");
    std::fs::remove_file(external.join("alias")).unwrap();
    std::os::unix::fs::symlink(".sk1ll-id", external.join("alias")).unwrap();
    let diff = m
        .client
        .call::<ep::ConflictDiff>(
            (),
            &ConflictDiffRequest::Target(ConflictTarget {
                harness: HARNESS.into(),
                name: "external".into(),
                kind: ConflictKind::Skill,
            }),
        )
        .await
        .unwrap();
    assert!(diff.diff.contains("-changed sidecar") && diff.diff.contains("+vendored content"), "{}", diff.diff);
    assert!(diff.diff.contains("120000") && diff.diff.contains("alias"), "{}", diff.diff);
    assert_eq!(diff.target, Some(m.repo().join("imported/external")));
    // The local API was last read while the import was clean.
    m.write_repo("imported/external/SKILL.md", "saved after review\n");
    let mut remove = RemoveImportRequest { name: "external".into(), force: false };
    let error = m.client.call::<ep::RemoveImport>((), &remove).await.unwrap_err();
    assert!(error.message.contains("sk1ll fork external") && error.message.contains("--force"), "{error}");
    assert_eq!(std::fs::read_to_string(m.repo().join("imported/external/SKILL.md")).unwrap(), "saved after review\n");
    let inventory = m.client.call::<ep::Imports>((), &()).await.unwrap();
    assert_eq!(inventory.imports[0].state, ImportState::Modified);
    remove.force = true;
    m.client.call::<ep::RemoveImport>((), &remove).await.unwrap();
    assert!(m.client.call::<ep::Imports>((), &()).await.unwrap().imports.is_empty());
    assert!(!m.repo().join("imported/external").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daemon_repairs_duplicate_ids_and_persists_handmade_ids_in_the_draft() {
    let mut m = solo("repair", &["x"]);
    let source = m.repo().join("personal/x");
    let copy = m.repo().join("personal/copy");
    std::fs::create_dir(&copy).unwrap();
    for file in ["SKILL.md", ".sk1ll-id"] {
        std::fs::copy(source.join(file), copy.join(file)).unwrap();
    }
    m.write_repo("instructions/handmade.md", "Plain rule.\n");
    m.start().await;
    let error = m.client.items().await.unwrap_err();
    assert!(error.message.contains("personal/copy/.sk1ll-id") && error.message.contains("personal/x/.sk1ll-id"));
    // The copy, and the hand-made rule without one.
    assert_eq!(m.client.call::<ep::RepairIds>((), &()).await.unwrap(), 2);
    let items = m.client.items().await.unwrap();
    let get = |item| items.iter().find(|entry| entry.item == item).unwrap();
    let copy = get(ItemRef::Skill("copy".into()));
    let source = get(ItemRef::Skill("x".into()));
    assert!(copy.id.is_some() && source.id.is_some() && copy.id != source.id);
    assert!(get(ItemRef::Rule("handmade".into())).id.is_some());
    assert_eq!(m.client.call::<ep::RepairIds>((), &()).await.unwrap(), 0);
}

#[tokio::test]
async fn block_conflict_diff_preserves_surrounding_notes() {
    let mut m = solo("block-diff", &[]);
    assigned(&m, |a| a.harnesses.get_mut(HARNESS).unwrap().new_rules_default = true);
    let config = m.machine_toml();
    let cfg = std::fs::read_to_string(&config)
        .unwrap()
        .replace("instructions_format = \"rules\"", "instructions_format = \"block\"");
    std::fs::write(config, cfg).unwrap();
    m.write_repo("instructions/style.md", "---\ndescription: Style\n---\nExpected rule\n");
    git(&m.repo(), &["add", "."]);
    git(&m.repo(), &["commit", "-qm", "rule"]);
    m.start().await;
    let path = m.home.path().join("agent/rules");
    let original =
        eventually(|| async { std::fs::read_to_string(&path).ok().filter(|s| s.contains("Expected rule")) }).await;
    let placed = || async {
        m.status().await.report.items.into_iter().find(|i| i.item == ItemRef::Rule("style".into()))?.placed_in
    };
    assert_eq!(placed().await.unwrap(), [HARNESS]);
    std::fs::write(
        &path,
        format!("My private notes\n{}\nMore notes\n", original.replace("Expected rule", "Edited rule")),
    )
    .unwrap();
    report_with_conflict(&m, ItemRef::Rule("style".into())).await;
    assert!(m.client.conflicts().await.unwrap().iter().any(|v| v.name == "instructions"));
    assert!(placed().await.unwrap().is_empty(), "an edited block must not be reported as placed");
    let diff = m
        .client
        .call::<ep::ConflictDiff>(
            (),
            &ConflictDiffRequest::Target(ConflictTarget {
                harness: HARNESS.into(),
                name: "instructions".into(),
                kind: ConflictKind::Instructions,
            }),
        )
        .await
        .unwrap();
    assert!(diff.diff.contains("-Edited rule"), "{}", diff.diff);
    assert!(diff.diff.contains("+Expected rule"), "{}", diff.diff);
    assert!(!diff.diff.contains("private notes"), "{}", diff.diff);
    assert!(!diff.diff.contains("More notes"), "{}", diff.diff);

    // Overwrite resolves the conflict, Conflict status included: the edit
    // stays as recovered content, changed and adoptable, but the user chose
    // to overwrite it, so it needs no one.
    let target =
        ConflictTarget { harness: HARNESS.into(), name: "instructions".into(), kind: ConflictKind::Instructions };
    let error = m.client.call::<ep::Adopt>((), &target).await.unwrap_err();
    assert_eq!(error.status, Some(400));
    assert!(std::fs::read_to_string(&path).unwrap().contains("Edited rule"));
    m.client.call::<ep::Overwrite>((), &target).await.unwrap();
    assert_eq!(m.client.call::<ep::Conflicts>(Fresh { fresh: true }, &()).await.unwrap(), []);
    let kept: Vec<_> = m.client.recovered().await.unwrap().into_iter().filter(|e| e.changed).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].overwritten && kept[0].adoptable, "{kept:?}");
    assert!(std::fs::read_to_string(kept[0].path.as_ref().unwrap()).unwrap().contains("Edited rule"));
    let status = m.status().await;
    assert!(status.report.conflicts.is_empty(), "{:?}", status.report.conflicts);
    assert_ne!(status.headline, MachineStatus::Conflict);
    assert!(m.client.call::<ep::Overwrite>((), &target).await.unwrap_err().message.contains("no conflict"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_starts_without_a_repo_and_init_creates_it() {
    let mut m = machine("solo");
    m.start().await;
    let status = m.status().await;
    assert!(!status.repo_ready);
    assert_eq!(status.backup, None);
    assert!(!status.review_harnesses);
    assert_eq!(status.headline, MachineStatus::InSync);
    assert_eq!(status.machine_id, "solo");
    assert_eq!(status.repo, m.repo());
    let error = m.client.call::<ep::Skills>((), &()).await.unwrap_err();
    assert_eq!(error.status, Some(409));
    assert!(error.message.contains("no skills repo"));
    m.write("notes.txt", "keep this");
    assert_eq!(m.client.init().await.unwrap_err().status, Some(409));
    assert_eq!(std::fs::read_to_string(m.repo().join("notes.txt")).unwrap(), "keep this");
    assert!(!m.repo().join(".git").exists());
    std::fs::remove_file(m.repo().join("notes.txt")).unwrap();
    m.client.init().await.unwrap();
    assert!(m.repo().join("sk1ll.toml").is_file());
    assert!(m.status().await.repo_ready);
    assert!(sk1ll_core::EngineLock::try_acquire(&m.repo()).unwrap().is_none());
    assert_eq!(m.client.init().await.unwrap_err().status, Some(409));
    let error = m.client.push().await.unwrap_err();
    assert_eq!(error.status, Some(409));
    assert_eq!(error.message, "this repo has no Git backup; name one with `sk1ll backup set <url>`");
    let error = m.client.pull().await.unwrap_err();
    assert_eq!(error.status, Some(409));
    assert_eq!(error.message, "this repo has no Git backup; name one with `sk1ll backup set <url>`");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_syncs_and_keeps_the_assignment_across_restarts() {
    let mut m = machine("solo");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    m.write_repo("personal/pdf/SKILL.md", "original");
    m.start().await;
    eventually(|| async { (m.harness_skill("pdf").as_deref() == Some("original")).then_some(()) }).await;
    m.write_repo("personal/pdf/SKILL.md", "edited");
    eventually(|| async { (m.harness_skill("pdf").as_deref() == Some("edited")).then_some(()) }).await;
    let original = m.client.assignment().await.unwrap();
    let changes = AssignmentChanges {
        changes: vec![ToggleChange {
            harness: HARNESS.into(),
            kind: ToggleKind::Skill,
            item_id: Some(skill_id("pdf")),
            name: Some("pdf".into()),
            enabled: Some(false),
        }],
        ..Default::default()
    };
    let update = m.client.set_assignment(&changes).await.unwrap();
    assert!(update.revision > original.revision);
    assert!(!Assignment::load(&m.assignment_path()).unwrap().skill_enabled(
        HARNESS,
        Some(&skill_id("pdf")),
        &Default::default()
    ));
    assert!(m.harness_skill("pdf").is_none());
    let revision = update.revision;
    m.stop();
    // Clearing caches is always safe.
    let _ = std::fs::remove_dir_all(m.home.cache_dir());
    m.start().await;
    assert_eq!(m.client.assignment().await.unwrap().revision, revision);
    assert!(m.harness_skill("pdf").is_none());
    // A direct CLI assign atomically replaces this same file.
    let mut assignment = Assignment::load(&m.assignment_path()).unwrap();
    assignment.set_skill(HARNESS, &skill_id("pdf"), true);
    assignment.save(&m.assignment_path()).unwrap();
    eventually(|| async { (m.harness_skill("pdf").as_deref() == Some("edited")).then_some(()) }).await;
    assert!(m.status().await.assignment_revision > revision);
    // Defaults preserve current items, while later skills follow the new default.
    m.client
        .set_assignment(&AssignmentChanges {
            changes: vec![ToggleChange {
                harness: HARNESS.into(),
                kind: ToggleKind::NewSkillsDefault,
                item_id: None,
                name: None,
                enabled: Some(false),
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    m.write_repo("personal/new/SKILL.md", "new skill");
    m.client.sync(&Default::default()).await.unwrap();
    assert!(m.harness_skill("pdf").is_some());
    assert!(m.harness_skill("new").is_none());
}

/// An agent refusal pauses even after restart and new commits. One explicit
/// retry sends the accumulated history and re-enables automatic pushes.
#[tokio::test]
async fn backup_waits_for_authorization() {
    use sk1ll_daemon::local_api::BackupChange;
    let m = solo("solo", &["x"]);
    let log = m.home.path().join("attempts");
    let allow = m.home.path().join("allow");
    let bare = m.home.path().join("origin.git");
    let ssh = format!(
        "echo push >> '{}'; if test -f '{}'; then exec git-receive-pack '{}'; fi; echo 'sign_and_send_pubkey: signing failed: agent refused operation' >&2; exit 1; :",
        log.display(),
        allow.display(),
        bare.display()
    );
    let mut m = m
        .with_env("GIT_SSH_COMMAND", &ssh)
        .with_env("GIT_SSH_VARIANT", "simple")
        .with_env("SK1LL_BACKUP_RETRY", "100ms");
    git(&m.repo(), &["remote", "set-url", "origin", "ssh://sk1ll.invalid/test.git"]);
    m.start().await;
    m.client.call::<ep::ChangeBackup>((), &BackupChange::Automatic { enabled: true }).await.unwrap();
    m.write_repo("personal/x/SKILL.md", "one");
    m.commit(&["x"]).await;
    eventually(|| async { m.status().await.backup.filter(|b| b.authorization_required) }).await;
    m.stop();
    m.start().await;
    assert!(m.status().await.backup.unwrap().authorization_required);
    m.write_repo("personal/x/SKILL.md", "two");
    let latest = m.commit(&["x"]).await.sha;
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "push\n");
    std::fs::write(&allow, "").unwrap();
    assert!(m.client.push().await.unwrap().pushed);
    assert_eq!(git(&bare, &["rev-parse", "main"]), latest);
    assert!(!m.status().await.backup.unwrap().authorization_required);
    m.write_repo("personal/x/SKILL.md", "three");
    let next = m.commit(&["x"]).await.sha;
    eventually(|| async { (git(&bare, &["rev-parse", "main"]) == next).then_some(()) }).await;
}

/// Commit is local; the backup takes it on a Push and gives others' commits
/// on a Pull. If both have commits the other lacks, neither is rewritten.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_commits_locally_and_pushes_and_pulls_its_backup() {
    let mut m = machine("solo");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    let bare = m.home.path().join("origin.git");
    m.back_up_to(&bare);
    m.write_repo("personal/pdf/SKILL.md", "initial");
    m.start().await;
    let backup = || async { m.status().await.backup.unwrap() };
    assert_eq!(backup().await.confirmed, None);
    assert!(!m.status().await.draft_commit_complete);
    let commit = m.commit_all().await;
    assert!(m.status().await.draft_commit_complete);
    assert_eq!(backup().await.state, BackupState::Pending);
    assert!(git(&bare, &["for-each-ref"]).is_empty());
    assert!(m.client.push().await.unwrap().pushed);
    assert_eq!(git(&bare, &["rev-parse", "HEAD"]), commit.sha);
    assert_eq!(backup().await.state, BackupState::Current);
    assert_eq!(backup().await.confirmed.unwrap().commit, commit.sha);

    let peer = elsewhere(&m, &bare);
    write(&peer.join("personal/pdf"), "SKILL.md", "remote edit");
    push_all(&peer, "remote edit");
    // Looking changes nothing.
    let checked = m.client.call::<ep::CheckBackup>((), &()).await.unwrap().unwrap();
    assert_eq!(checked.state, BackupState::Ahead);
    assert_eq!(m.head(), commit.sha);
    assert!(matches!(m.client.pull().await.unwrap(), PullResult::Updated { .. }));
    assert_eq!(m.harness_skill("pdf").as_deref(), Some("remote edit"));

    m.write_repo("personal/queued/SKILL.md", "local commit");
    let local = m.commit(&["queued"]).await;
    write(&peer, "remote-notes", "a concurrent change");
    let theirs = push_all(&peer, "won the race");
    m.write_repo("personal/pdf/SKILL.md", "local draft");
    let error = m.client.push().await.unwrap_err();
    assert_eq!(error.status, Some(409));
    assert!(error.message.contains("sk1ll resolve backup"), "{error}");
    let pulled = m.client.pull().await.unwrap();
    assert!(matches!(&pulled, PullResult::Diverged { incoming } if *incoming == theirs), "{pulled:?}");
    assert_eq!(m.head(), local.sha, "nothing was rewritten");
    assert_eq!(git(&bare, &["rev-parse", "HEAD"]), theirs, "nothing was pushed over it");
    let status = m.status().await;
    assert_eq!(status.headline, MachineStatus::Diverged);
    assert_eq!(status.backup.unwrap().state, BackupState::Diverged);
    assert_eq!(std::fs::read_to_string(m.repo().join("personal/pdf/SKILL.md")).unwrap(), "local draft");

    // Integrated here, in one commit with both as parents, and then pushed.
    use sk1ll_daemon::local_api::{DivergenceQuery, ResolveRequest, Source};
    let preview = m.client.call::<ep::Divergence>(&DivergenceQuery { source: Source::Backup }, &()).await.unwrap();
    assert!(preview.overlaps.is_empty(), "{preview:?}");
    let resolve = ResolveRequest {
        ours: preview.ours.clone(),
        theirs: preview.theirs.clone(),
        settled: Default::default(),
        message: None,
    };
    let merged = m.client.call::<ep::ResolveDivergence>((), &resolve).await.unwrap();
    assert!(matches!(merged, PullResult::Updated { .. }), "{merged:?}");
    assert_eq!(git(&m.repo(), &["rev-parse", "HEAD^1", "HEAD^2"]), format!("{}\n{theirs}", local.sha));
    assert_eq!(std::fs::read_to_string(m.repo().join("personal/pdf/SKILL.md")).unwrap(), "local draft");
    assert!(m.client.push().await.unwrap().pushed);
    assert_eq!(git(&bare, &["rev-parse", "HEAD"]), m.head());
}

/// What a reconcile failed at stays in the status until one is clean,
/// whatever pulls succeed meanwhile, and is gone then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sync_error_stays_in_the_status_until_a_clean_sync() {
    let mut m = machine("solo");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    let bare = m.home.path().join("origin.git");
    m.back_up_to(&bare);
    m.write_repo("personal/pdf/SKILL.md", "initial");
    m.start().await;
    m.commit_all().await;
    assert!(m.client.push().await.unwrap().pushed);

    // A file where the skills directory should be.
    let skills = m.skills();
    std::fs::remove_dir_all(&skills).unwrap();
    std::fs::write(&skills, "in the way").unwrap();
    let _ = m.client.sync(&Default::default()).await;
    let error = eventually(|| async { m.status().await.last_error }).await;
    let _ = m.client.pull().await;
    assert_eq!(m.status().await.last_error, Some(error));

    std::fs::remove_file(&skills).unwrap();
    m.client.sync(&Default::default()).await.unwrap();
    eventually(|| async { m.status().await.last_error.is_none().then_some(()) }).await;
    assert_eq!(m.harness_skill("pdf").as_deref(), Some("initial"));
}

/// A Baseline that writes a file through a filter driver (Git LFS) leaves
/// the Machine Blocked on it, changes nothing and runs no driver, and the
/// error says why.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pull_through_a_filter_driver_stays_blocked_and_says_why() {
    let mut m = machine("solo");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    let bare = m.home.path().join("origin.git");
    m.back_up_to(&bare);
    let ran = m.home.path().join("driver-ran");
    for key in ["clean", "smudge"] {
        git(&m.repo(), &["config", &format!("filter.lfs.{key}"), &format!("touch {}; cat", ran.display())]);
    }
    m.write_repo("personal/pdf/SKILL.md", "initial");
    m.start().await;
    m.commit_all().await;
    assert!(m.client.push().await.unwrap().pushed);
    let peer = elsewhere(&m, &bare);
    write(&peer, ".gitattributes", "*.md filter=lfs\n");
    write(&peer.join("personal/pdf"), "SKILL.md", "pdf v2");
    git(&peer, &["-c", "filter.lfs.clean=cat", "add", "-A"]);
    git(&peer, &["commit", "--quiet", "-m", "v2"]);
    git(&peer, &["push", "--quiet", "origin", "main"]);
    let before = m.head();

    let error = m.client.pull().await.unwrap_err().to_string();
    assert!(error.contains("filter driver") && error.contains("personal/pdf/SKILL.md"), "{error}");
    let status = m.status().await;
    assert_eq!(status.headline, MachineStatus::Blocked);
    assert!(status.last_error.as_deref().unwrap_or_default().contains("filter="), "{status:?}");
    assert_eq!(m.head(), before);
    assert!(!m.repo().join(".git/sk1ll-pull.json").exists());
    assert_eq!(std::fs::read_to_string(m.repo().join("personal/pdf/SKILL.md")).unwrap(), "initial");
    assert!(!ran.exists(), "a filter driver ran");
}

/// sk1ll refuses to commit a tree with a filter driver. A commit the backup
/// refuses for good stays, unsent: the error says why, and the status shows
/// it until a fix is committed on top.
#[cfg(unix)]
#[tokio::test]
async fn a_push_the_backup_refuses_for_good_is_reported_until_fixed() {
    use std::os::unix::fs::PermissionsExt;
    let (a, _b, before) = pair().await;
    a.write_repo(".gitattributes", "*.bin filter=lfs\n");
    a.write_repo("personal/x/data.bin", "data\n");
    let request = CommitRequest { items: vec!["x".into(), "other:.gitattributes".into()], ..Default::default() };
    let error = a.client.call::<ep::Commit>((), &request).await.unwrap_err().to_string();
    assert!(error.contains("filter driver") && error.contains("personal/x/data.bin"), "{error}");
    git(&a.repo(), &["add", "-A"]);
    git(&a.repo(), &["commit", "--quiet", "-m", "by hand"]);

    let bare = a.home.path().join("origin.git");
    let hook = bare.join("hooks/pre-receive");
    let refuse = "#!/bin/sh\nread -r old new ref\nif git cat-file -e \"$new:.gitattributes\" 2>/dev/null; then\n  \
                  echo \"refusing $new: it uses a git filter driver\" >&2\n  exit 1\nfi\n";
    write(&bare, "hooks/pre-receive", refuse);
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let error = a.client.push().await.unwrap_err().to_string();
    assert!(error.contains("refused the push for good") && error.contains("filter driver"), "{error}");
    assert_eq!(git(&bare, &["rev-parse", "main"]), before);
    let status = a.status().await;
    assert!(status.report.push_refused.as_deref().unwrap_or_default().contains("filter driver"), "{status:?}");
    assert_eq!(status.backup.unwrap().state, BackupState::Refused);
    a.client.pull().await.unwrap();
    assert!(a.status().await.report.push_refused.is_some());

    std::fs::remove_file(a.repo().join(".gitattributes")).unwrap();
    let fixed = a.commit(&["other:.gitattributes"]).await;
    assert!(a.status().await.report.push_refused.is_none());
    assert!(a.client.push().await.unwrap().pushed);
    assert_eq!(git(&bare, &["rev-parse", "main"]), fixed.sha);
}

/// A pull that stopped half-way (here: at a directory it can't write to)
/// is finished by the daemon's next refresh, without another pull.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refresh_finishes_a_pull_that_stopped_half_way() {
    use sk1ll_daemon::local_api::{PullResult, RenameItemRequest, SyncRequest};
    use std::os::unix::fs::PermissionsExt;
    let mut m = machine("solo");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    let bare = m.home.path().join("origin.git");
    m.back_up_to(&bare);
    m.write_repo("personal/pdf/SKILL.md", "initial");
    m.start().await;
    m.commit_all().await;
    assert!(m.client.push().await.unwrap().pushed);
    let peer = elsewhere(&m, &bare);
    write(&peer.join("instructions"), "git.md", "Use Conventional Commits.");
    write(&peer.join("personal/pdf"), "SKILL.md", "remote edit");
    let remote = push_all(&peer, "remote edit");

    let pdf = m.repo().join("personal/pdf");
    let mode = |mode| std::fs::set_permissions(&pdf, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    if std::fs::write(pdf.join("probe"), "").is_ok() {
        return; // root writes into read-only directories
    }
    m.client.pull().await.unwrap_err();
    let journal = m.repo().join(".git/sk1ll-pull.json");
    assert!(journal.exists());
    let rule = std::fs::read_to_string(m.repo().join("instructions/git.md")).unwrap();
    assert_eq!(rule, "Use Conventional Commits.", "rolled forward, never back");
    let report = m.status().await.report;
    assert_eq!(report.pull_pending, Some(vec![]));
    assert!(report.drafts.is_empty(), "the partial checkout is not a Draft");
    assert_eq!(m.harness_skill("pdf").as_deref(), Some("initial"));
    let error = m.client.sync(&SyncRequest { force: true, ..Default::default() }).await.unwrap_err();
    assert!(error.to_string().contains("pull pending"), "{error}");
    // Nor does anything write Item IDs into the partial tree meanwhile.
    let error = m.client.call::<ep::RepairIds>((), &()).await.unwrap_err();
    assert!(error.to_string().contains("pull stopped half-way"), "{error}");
    let rename = RenameItemRequest { kind: "skill".into(), name: "pdf".into(), to: "new-pdf".into() };
    let error = m.client.call::<ep::RenameItem>((), &rename).await.unwrap_err();
    assert!(error.to_string().contains("pull stopped half-way"), "{error}");
    assert!(pdf.join("SKILL.md").is_file() && !m.repo().join("personal/new-pdf").exists());

    // An editor can still write to a file in the read-only directory.
    m.write_repo("personal/pdf/SKILL.md", "saved while pull was pending");
    let pdf_item = ItemRef::Skill("pdf".into());
    eventually(|| async {
        let report = m.status().await.report;
        (report.pull_pending.as_deref() == Some(std::slice::from_ref(&pdf_item))).then_some(())
    })
    .await;
    assert_eq!(m.harness_skill("pdf").as_deref(), Some("initial"));
    assert!(m.status().await.report.drafts.is_empty());
    assert!(matches!(m.client.pull().await.unwrap(), PullResult::Blocked { pending: true, .. }));
    m.write_repo("personal/pdf/SKILL.md", "initial");
    mode(0o755);

    // Any refresh finishes it; this one follows a draft edit.
    m.write_repo("notes.txt", "a draft");
    eventually(|| async { (m.head() == remote && !journal.exists()).then_some(()) }).await;
    eventually(|| async { (m.harness_skill("pdf").as_deref() == Some("remote edit")).then_some(()) }).await;
    assert_eq!(git(&m.repo(), &["symbolic-ref", "HEAD"]), "refs/heads/main");
    // The peer's Rule came without an Item ID: once the pull is done, the
    // refresh writes one, as a Draft change.
    assert_eq!(git(&m.repo(), &["status", "--porcelain"]), "M instructions/git.md\n?? notes.txt");
    let rule = std::fs::read_to_string(m.repo().join("instructions/git.md")).unwrap();
    assert!(rule.contains("id: ") && rule.ends_with("Use Conventional Commits."), "{rule}");
    eventually(|| async {
        let status = m.status().await;
        (status.report.pull_pending.is_none() && status.headline != MachineStatus::Blocked).then_some(())
    })
    .await;
    assert!(m.log().contains("finished a pull that had stopped half-way"), "{}", m.log());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setup_chooses_harnesses_only_before_the_repo_exists() {
    let mut m = machine("solo");
    for d in [".claude", ".kiro", ".cursor"] {
        std::fs::create_dir_all(m.home.path().join(d)).unwrap();
    }
    // This test asks which presets setup detects in an otherwise unconfigured HOME.
    let config = format!(
        "id = \"solo\"\n{}",
        sk1ll_testkit::Harness::copy(HARNESS, m.skills())
            .instructions(m.rules(), sk1ll_testkit::InstructionsFormat::Rules)
            .toml()
    );
    sk1ll_testkit::write(&m.machine_toml(), &config);
    m.start().await;
    let enabled = |choices: &[sk1ll_daemon::local_api::HarnessChoice], name: &str| {
        choices.iter().find(|c| c.name == name).map(|c| (c.installed, c.enabled))
    };
    let path = m.machine_toml();
    let before = std::fs::read_to_string(&path).unwrap();
    let choices = m.client.call::<ep::SetupHarnesses>((), &()).await.unwrap();
    assert_eq!(enabled(&choices, "claude"), Some((true, true)));
    // Opt-in presets found here are offered on; listing them writes nothing.
    assert_eq!(enabled(&choices, "kiro"), Some((true, true)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    m.client.call::<ep::SetSetupHarness>("cursor", &SetHarnessEnabled { enabled: false }).await.unwrap();
    assert_eq!(enabled(&choices, HARNESS), Some((true, true)));
    assert_eq!(enabled(&choices, "codex"), Some((false, false)));
    let choices = m.client.call::<ep::SetSetupHarness>("claude", &SetHarnessEnabled { enabled: false }).await.unwrap();
    assert_eq!(enabled(&choices, "claude"), Some((true, false)));
    assert!(m.client.harnesses().await.unwrap().iter().all(|h| h.name != "claude"));
    let config = std::fs::read_to_string(&path).unwrap();
    assert!(config.contains("instructions_format = \"rules\""), "{config}");
    assert_eq!(
        m.client.call::<ep::SetSetupHarness>("nope", &SetHarnessEnabled { enabled: false }).await.unwrap_err().status,
        Some(404)
    );

    m.client.init().await.unwrap();
    // Setup ended: the opt-in presets it kept on are enabled in machine.toml.
    let config = std::fs::read_to_string(&path).unwrap();
    assert!(config.contains("[harnesses.kiro]\nenabled = true\n"), "{config}");
    assert!(config.contains("[harnesses.cursor]\nenabled = false\n"), "{config}");
    let error = m.client.call::<ep::SetSetupHarness>("claude", &SetHarnessEnabled { enabled: true }).await.unwrap_err();
    assert_eq!(error.status, Some(409));
    assert!(error.message.contains("first-run setup"), "{}", error.message);
    assert_eq!(enabled(&m.client.call::<ep::SetupHarnesses>((), &()).await.unwrap(), "claude"), Some((true, false)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn harnesses_change_after_setup_with_a_preview_of_what_stays() {
    use sk1ll_daemon::local_api::{HarnessChange, HarnessChangeRequest};
    let mut m = machine("solo");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    m.write_repo("personal/pdf/SKILL.md", "original");
    write(&m.skills().join("mine"), "SKILL.md", "unmanaged");
    m.start().await;
    eventually(|| async { (m.harness_skill("pdf").as_deref() == Some("original")).then_some(()) }).await;
    let settings = m.client.call::<ep::HarnessSettings>((), &()).await.unwrap();
    assert_eq!(settings.path, m.machine_toml());
    assert!(settings.harnesses.iter().any(|c| c.name == HARNESS && c.configured && !c.preset));

    let config_text = std::fs::read_to_string(&settings.path).unwrap();
    std::fs::write(&settings.path, "broken = [").unwrap();
    assert!(m.client.call::<ep::HarnessSettings>((), &()).await.is_err());
    assert_eq!(m.client.call::<ep::MachineConfigPath>((), &()).await.unwrap(), settings.path);
    std::fs::write(&settings.path, config_text).unwrap();

    // Adding a custom harness previews what it receives, then syncs it.
    let extra = m.home.path().join("extra/skills");
    let harness = sk1ll_core::Harness {
        skills: Some(extra.to_string_lossy().into_owned()),
        mode: sk1ll_core::LinkMode::Copy,
        ..Default::default()
    };
    // A request without the preview's fingerprint changes nothing, a copy it asks for included.
    let revision = m.client.status().await.unwrap().assignment_revision;
    for body in [
        r#"{"change":{"op":"disable","name":"agent"}}"#,
        r#"{"change":{"op":"enable","name":"codex"},"copy_assignment_from":"agent"}"#,
    ] {
        let mut stream = tokio::net::UnixStream::connect(m.client.socket()).await.unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let request = format!(
            "POST /harnesses/apply HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{}: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            sk1ll_daemon::local_api::API_HEADER,
            sk1ll_daemon::local_api::API_VERSION,
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 400"), "{response}");
        assert!(response.contains("this client is older than the Daemon; update it"), "{response}");
    }
    assert_eq!(m.client.status().await.unwrap().assignment_revision, revision, "nothing copied");

    let mut add = HarnessChangeRequest {
        copy_assignment_from: None,
        fingerprint: None,
        change: HarnessChange::Set { name: "extra".into(), harness },
    };
    let preview = m.client.preview_harness(&add).await.unwrap();
    assert!(preview.before.is_none() && preview.placed.is_empty());
    assert_eq!(
        preview.sync.iter().map(|p| (p.kind.as_str(), p.name.as_str())).collect::<Vec<_>>(),
        [("create", "pdf")]
    );
    assert!(!extra.exists(), "a preview changes nothing");
    let original = std::fs::read_to_string(&settings.path).unwrap();
    let edited = format!(
        "{original}
# External edit
"
    );
    std::fs::write(&settings.path, &edited).unwrap();
    add.fingerprint = Some(preview.fingerprint);
    let error = m.client.apply_harness(&add).await.unwrap_err();
    assert_eq!(error.status, Some(409));
    assert!(error.message.contains("machine.toml changed since the preview"));
    assert_eq!(std::fs::read_to_string(&settings.path).unwrap(), edited);
    add.fingerprint = Some(m.client.preview_harness(&add).await.unwrap().fingerprint);
    let applied = m.client.apply_harness(&add).await.unwrap();
    assert!(applied.errors.is_empty(), "{:?}", applied.errors);
    assert!(extra.join("pdf/SKILL.md").is_file());

    // Disabling shows what sk1ll placed, and leaves it.
    let mut disable = HarnessChangeRequest {
        copy_assignment_from: None,
        fingerprint: None,
        change: HarnessChange::Disable { name: "extra".into() },
    };
    let preview = m.client.preview_harness(&disable).await.unwrap();
    assert!(preview.after.is_none());
    assert_eq!(
        preview.placed.iter().map(|p| (p.kind.as_str(), p.name.as_str())).collect::<Vec<_>>(),
        [("remove", "pdf")]
    );
    disable.fingerprint = Some(preview.fingerprint);
    let applied = m.client.apply_harness(&disable).await.unwrap();
    assert!(applied.errors.is_empty(), "{:?}", applied.errors);
    assert!(extra.join("pdf/SKILL.md").is_file(), "left in place");
    assert!(m.status().await.report.harnesses.iter().all(|h| h.name != "extra"));

    // Turning a harness's items off first lets sync take them out; then disabling leaves nothing.
    let result = m.client.set_harness_assignment(HARNESS, false).await.unwrap();
    assert!(!result.assignment.skill_enabled(HARNESS, Some(&skill_id("pdf")), &Default::default()));
    eventually(|| async { m.harness_skill("pdf").is_none().then_some(()) }).await;
    let mut disable = HarnessChangeRequest {
        copy_assignment_from: None,
        fingerprint: None,
        change: HarnessChange::Disable { name: HARNESS.into() },
    };
    assert!(m.client.preview_harness(&disable).await.unwrap().placed.is_empty());
    disable.fingerprint = Some(m.client.preview_harness(&disable).await.unwrap().fingerprint);
    m.client.apply_harness(&disable).await.unwrap();
    assert_eq!(m.harness_skill("mine").as_deref(), Some("unmanaged"));
    assert!(m.client.harnesses().await.unwrap().iter().all(|h| h.name != HARNESS));

    // What the sync after a change fails to place is in the result, not just the log.
    // A skills directory sync can read but not write into.
    std::fs::create_dir_all(m.home.path().join("blocked/skills")).unwrap();
    std::fs::set_permissions(m.home.path().join("blocked/skills"), std::os::unix::fs::PermissionsExt::from_mode(0o555))
        .unwrap();
    let blocked = sk1ll_core::Harness {
        skills: Some(m.home.path().join("blocked/skills").to_string_lossy().into_owned()),
        mode: sk1ll_core::LinkMode::Copy,
        ..Default::default()
    };
    let mut add_blocked = HarnessChangeRequest {
        copy_assignment_from: None,
        fingerprint: None,
        change: HarnessChange::Set { name: "blocked".into(), harness: blocked },
    };
    add_blocked.fingerprint = Some(m.client.preview_harness(&add_blocked).await.unwrap().fingerprint);
    let applied = m.client.apply_harness(&add_blocked).await.unwrap();
    assert!(applied.errors.iter().any(|e| e.contains("blocked/skills")), "{:?}", applied.errors);
    assert!(applied.harnesses.iter().any(|c| c.name == "blocked" && c.enabled), "machine.toml changed anyway");
    let mut drop_blocked = HarnessChangeRequest {
        copy_assignment_from: None,
        fingerprint: None,
        change: HarnessChange::Remove { name: "blocked".into() },
    };
    drop_blocked.fingerprint = Some(m.client.preview_harness(&drop_blocked).await.unwrap().fingerprint);
    m.client.apply_harness(&drop_blocked).await.unwrap();
    std::fs::set_permissions(m.home.path().join("blocked/skills"), std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .unwrap();

    let mut bad = HarnessChangeRequest {
        copy_assignment_from: None,
        fingerprint: None,
        change: HarnessChange::Set { name: "Bad Name".into(), harness: Default::default() },
    };
    assert_eq!(m.client.preview_harness(&bad).await.unwrap_err().status, Some(400));
    // Without a reviewed preview the client refuses before asking the daemon.
    let unreviewed = m.client.apply_harness(&bad).await.unwrap_err();
    assert_eq!(unreviewed.status, None);
    assert!(unreviewed.message.contains("reviewed preview is required"), "{}", unreviewed.message);
    // A preview of a bad name fails, so any fingerprint sent with it is stale.
    bad.fingerprint = Some("stale".into());
    assert_eq!(m.client.apply_harness(&bad).await.unwrap_err().status, Some(409));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_uses_the_repo_environment_override() {
    let mut m = machine("solo");
    let custom = m.home.path().join("custom-skills");
    m = m.with_env("SK1LL_REPO", custom.to_str().unwrap());
    m.start().await;
    assert_eq!(m.status().await.repo, custom);
    m.client.init().await.unwrap();
    assert!(custom.join("sk1ll.toml").is_file());
    assert!(!m.repo().exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_pull_blocks_on_an_ignored_ancestor_without_changing_head_or_index() {
    use sk1ll_daemon::local_api::PullResult;
    let mut m = machine("solo");
    m.start().await;
    m.client.init().await.unwrap();
    let peer = m.home.path().join("peer");
    sk1ll_core::Repo::init(&peer).unwrap();
    write(&peer.join("personal/pdf"), "SKILL.md", "remote skill");
    git(&peer, &["add", "-A"]);
    git(&peer, &["commit", "--quiet", "-m", "baseline"]);
    git(&m.repo(), &["remote", "add", "origin", peer.to_str().unwrap()]);
    m.write_repo("personal/pdf", "private notes");
    write(&m.repo().join(".git"), "info/exclude", "personal/pdf\n");
    let head = std::fs::read(m.repo().join(".git/HEAD")).unwrap();
    let index = std::fs::read(m.repo().join(".git/index")).ok();
    let result = m.client.pull().await.unwrap();
    assert!(
        matches!(result, PullResult::Blocked { ref items, .. } if items.contains(&ItemRef::Skill("pdf".into()))),
        "{result:?}"
    );
    assert_eq!(std::fs::read_to_string(m.repo().join("personal/pdf")).unwrap(), "private notes");
    assert_eq!(std::fs::read(m.repo().join(".git/HEAD")).unwrap(), head);
    assert_eq!(std::fs::read(m.repo().join(".git/index")).ok(), index);
    assert_eq!(m.status().await.headline, MachineStatus::Blocked);
}

#[tokio::test]
async fn the_local_api_routes_requests_and_rejects_incompatible_clients() {
    use sk1ll_daemon::local_api::API_VERSION;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut m = machine("api");
    m.start().await;
    assert_eq!(m.status().await.version, sk1ll_core::VERSION);
    let valid = format!("sk1ll-api: {API_VERSION}\r\n");
    let future = format!("sk1ll-api: {}\r\n", API_VERSION + 1);
    for (route, header, status, message) in [
        ("GET /status", valid.as_str(), 200, Some("machine_id")),
        ("GET /status", "", 200, Some("machine_id")),
        ("GET /status", future.as_str(), 426, Some("restart the Daemon")),
        ("GET /status", "sk1ll-api: invalid\r\n", 426, Some("speaks invalid")),
        ("POST /status", valid.as_str(), 405, None),
        ("GET /skills", valid.as_str(), 409, Some("no skills repo")),
    ] {
        let request = format!("{route} HTTP/1.1\r\nHost: localhost\r\n{header}Connection: close\r\n\r\n");
        let mut stream = tokio::net::UnixStream::connect(m.client.socket()).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with(&format!("HTTP/1.1 {status}")), "{route}: {response}");
        if let Some(expected) = message {
            let (_, body) = response.split_once("\r\n\r\n").unwrap();
            let body: serde_json::Value = serde_json::from_str(body).unwrap();
            if status == 200 {
                assert_eq!(body[expected], "api");
            } else {
                assert!(body["error"].as_str().unwrap().contains(expected), "{route}: {body}");
            }
        }
    }
    m.client.init().await.unwrap();
    assert_eq!(
        m.client.call::<ep::Editable>(&ItemQuery { item: "missing skill".into() }, &()).await.unwrap_err().status,
        Some(400)
    );
}

#[tokio::test]
async fn the_socket_requires_a_private_directory_and_refuses_overlong_paths() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let m = machine("socket");
    let public = m.home.path().join("public");
    std::fs::create_dir(&public).unwrap();
    std::fs::set_permissions(&public, std::fs::Permissions::from_mode(0o755)).unwrap();
    let link = m.home.path().join("link");
    symlink(&public, &link).unwrap();
    let deep = m.home.path().join("d".repeat(120));
    for (parent, message) in [(&public, "mode is 755"), (&link, "not a symlink"), (&deep, "too long")] {
        let socket = parent.join("daemon.sock");
        let output = m.command().env("SK1LL_DAEMON_SOCKET", &socket).output().unwrap();
        assert!(!output.status.success());
        assert!(sk1ll_testkit::text(&output).contains(message), "{}", sk1ll_testkit::text(&output));
        assert!(!socket.exists());
    }
    assert!(!deep.exists());

    // What is at the path is only ever replaced if it is a socket.
    let private = m.home.path().join("private");
    std::fs::create_dir(&private).unwrap();
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = private.join("notes");
    std::fs::write(&file, "the user's").unwrap();
    let link = private.join("link");
    symlink(&file, &link).unwrap();
    for socket in [&file, &link] {
        let output = m.command().env("SK1LL_DAEMON_SOCKET", socket).output().unwrap();
        assert!(!output.status.success());
        assert!(sk1ll_testkit::text(&output).contains("not a socket"), "{}", sk1ll_testkit::text(&output));
        assert_eq!(std::fs::read_to_string(socket).unwrap(), "the user's");
        assert!(link.is_symlink());
    }
    let stale = private.join("stale");
    drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
    let mut m = m.with_env("SK1LL_DAEMON_SOCKET", stale.to_str().unwrap());
    m.client = Client::new(&stale);
    m.start().await;
    m.stop();

    let fresh = m.home.path().join("fresh");
    let socket = fresh.join("daemon.sock");
    let mut m = m.with_env("SK1LL_DAEMON_SOCKET", socket.to_str().unwrap());
    m.client = Client::new(&socket);
    m.start().await;
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&fresh), 0o700);
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(m.status().await.machine_id, "socket");
    let other = machine("other");
    let output = other.command().env("SK1LL_DAEMON_SOCKET", &socket).output().unwrap();
    assert!(!output.status.success());
    assert!(sk1ll_testkit::text(&output).contains("already listening"));
}

#[tokio::test]
async fn skill_file_writes_require_current_personal_or_rule_text() {
    use sk1ll_daemon::local_api::{ContentQuery, FileQuery, WriteFileRequest};
    use std::os::unix::fs::{PermissionsExt, symlink};

    let mut m = machine("file-writes");
    sk1ll_core::Repo::init(&m.repo()).unwrap();
    m.start().await;
    let skill = "personal/writing/SKILL.md";
    m.write_repo(skill, "# Original");
    m.write_repo("instructions/style.md", "# Style");
    m.write_repo("imported/other/SKILL.md", "# Import");
    std::fs::set_permissions(m.repo().join(skill), std::fs::Permissions::from_mode(0o640)).unwrap();

    let file = |item: &str, path: &str| FileQuery {
        content: ContentQuery { item: item.into(), hash: None, harness: None },
        path: path.into(),
    };
    // Tags of a Skill, an Import and a Rule are one Draft change of their own.
    use sk1ll_daemon::local_api::{EditTags, SearchQuery};
    m.write_repo("sk1ll.toml", "[import.other]\nsource = 'github:o/r'\n");
    for item in ["skill:writing", "skill:other", "rule:style"] {
        let tags = EditTags { item: item.parse().unwrap(), add: vec!["Docs".into()], remove: vec![] };
        assert_eq!(m.client.call::<ep::EditTags>((), &tags).await.unwrap().tags, ["docs"]);
    }
    assert!(m.client.call::<ep::Skills>((), &()).await.unwrap().iter().all(|item| item.tags == ["docs"]));
    assert!(m.client.draft().await.unwrap().iter().any(|item| item.item.to_string() == "other:tags.toml"));
    let found = m.client.call::<ep::SearchSkills>(&SearchQuery { q: "import".into() }, &()).await.unwrap();
    assert_eq!(found.items.iter().map(|item| item.item.as_str()).collect::<Vec<_>>(), ["skill:other"]);

    let edit = file("skill:writing", "SKILL.md");
    let expected = m.client.skill_file(&edit).await.unwrap().fingerprint.unwrap();
    let mut request = WriteFileRequest { file: edit, content: "# Saved".into(), expected };
    m.client.call::<ep::WriteSkillFile>((), &request).await.unwrap();
    assert_eq!(std::fs::read_to_string(m.repo().join(skill)).unwrap(), "# Saved");
    assert_eq!(std::fs::metadata(m.repo().join(skill)).unwrap().permissions().mode() & 0o777, 0o640);
    assert!(m.client.draft().await.unwrap().iter().any(|item| item.item.to_string() == "skill:writing"));

    request.expected = m.client.skill_file(&request.file).await.unwrap().fingerprint.unwrap();
    m.write_repo(skill, "# External edit");
    assert_eq!(m.client.call::<ep::WriteSkillFile>((), &request).await.unwrap_err().status, Some(409));
    assert_eq!(std::fs::read_to_string(m.repo().join(skill)).unwrap(), "# External edit");

    request.content = "x".repeat(1024 * 1024 + 1);
    let error = m.client.call::<ep::WriteSkillFile>((), &request).await.unwrap_err();
    assert_eq!(error.status, Some(400));
    assert!(error.message.contains("1 MiB"));
    request.content = "# Saved".into();

    for (item, path, message) in [
        ("skill:other", "SKILL.md", "Fork"),
        ("unmanaged:other", "SKILL.md", "Adopt"),
        ("skill:writing", "../SKILL.md", "stay inside"),
        ("rule:style", "other.md", "escapes the Rule"),
    ] {
        request.file = file(item, path);
        let error = m.client.call::<ep::WriteSkillFile>((), &request).await.unwrap_err();
        assert_eq!(error.status, Some(400), "{error}");
        assert!(error.message.contains(message), "{error}");
    }
    symlink(m.repo().join("instructions"), m.repo().join("personal/writing/link")).unwrap();
    request.file = file("skill:writing", "link/style.md");
    assert!(m.client.call::<ep::WriteSkillFile>((), &request).await.is_err());

    request.file = file("rule:style", "style.md");
    request.expected = m.client.skill_file(&request.file).await.unwrap().fingerprint.unwrap();
    request.content = "---\nharnesses: [false]\n---\n# Invalid".into();
    let error = m.client.call::<ep::WriteSkillFile>((), &request).await.unwrap_err();
    assert_eq!(error.status, Some(400));
    assert!(error.message.contains("Invalid Rule frontmatter"));
    request.content = "---\nharnesses: [claude]\n---\n# Valid".into();
    m.client.call::<ep::WriteSkillFile>((), &request).await.unwrap();
    let saved = m.client.skill_file(&request.file).await.unwrap().text.unwrap();
    assert!(saved.contains("id:") && saved.contains("harnesses: [claude]") && saved.ends_with("# Valid"), "{saved}");
}

#[tokio::test]
async fn render_and_dry_run_use_the_current_draft_without_writing() {
    use sk1ll_daemon::local_api::{API_VERSION, SyncResult};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut m = machine("preview").with_env("SK1LL_DEBOUNCE", "60s");
    let repo = sk1ll_core::Repo::init(&m.repo()).unwrap();
    m.start().await;
    let draft = "---\nharnesses: [agent]\n---\n\nKeep functions short.\n";
    m.write_repo("instructions/style.md", draft);
    m.write_repo("instructions/other.md", "---\nharnesses: [elsewhere]\n---\n\nSkip this.\n");
    let path = m.home.path().join("agent/rules/style.md");
    let config = sk1ll_core::MachineConfig::load(&m.machine_toml()).unwrap();
    let assignment = Assignment::load(&m.assignment_path()).unwrap();
    let cli_files = sk1ll_core::sync::render_instructions(&repo, &config.harnesses(), &assignment, HARNESS).unwrap();

    let files = m.client.call::<ep::RenderInstructions>(HARNESS, &()).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, path);
    assert_eq!(files[0].path, cli_files[0].path);
    assert_eq!(files[0].content, cli_files[0].content);
    assert_eq!(files[0].content, "Keep functions short.\n");
    assert!(files[0].differs && files[0].diff.contains("+Keep functions short."));

    let body = r#"{"dry_run":true}"#;
    let request = format!(
        "POST /sync HTTP/1.1\r\nHost: localhost\r\nsk1ll-api: {API_VERSION}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = tokio::net::UnixStream::connect(m.client.socket()).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let plan: SyncResult = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(plan, m.client.call::<ep::PreviewSync>(SyncPreviewQuery::default(), &()).await.unwrap());
    let actions = plan.actions.unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].kind, "create");
    assert_eq!(actions[0].dest, path);
    assert!(!path.parent().unwrap().exists());
    assert_eq!(std::fs::read_to_string(m.repo().join("instructions/style.md")).unwrap(), draft);

    m.write_repo("instructions/style.md", &draft.replace("short", "readable"));
    let reviewed = plan.fingerprint.unwrap();
    let refused = m
        .client
        .sync(&sk1ll_daemon::local_api::SyncRequest { fingerprint: Some(reviewed.clone()), ..Default::default() })
        .await
        .unwrap_err();
    assert_eq!(refused.status, Some(409));
    let fresh = m.client.apply_sync_preview(reviewed).await.unwrap();
    assert!(fresh.actions.is_some());
    assert!(!path.exists());
    let applied = m.client.apply_sync_preview(fresh.fingerprint.unwrap()).await.unwrap();
    assert!(applied.errors.is_empty());
    assert!(applied.fingerprint.is_none());
    assert!(std::fs::read_to_string(&path).unwrap().contains("readable"));
    let files = m.client.call::<ep::RenderInstructions>(HARNESS, &()).await.unwrap();
    assert!(!files[0].differs && files[0].diff.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_item_rename_keeps_both_machines_assignments() {
    use sk1ll_daemon::local_api::RenameItemRequest;

    let (a, b, _) = pair().await;
    let changes = AssignmentChanges { changes: vec![toggle("x", true)], ..Default::default() };
    let before_a = a.client.set_assignment(&changes).await.unwrap();
    let before_b = b.client.set_assignment(&changes).await.unwrap();
    let renamed = a
        .client
        .call::<ep::RenameItem>((), &RenameItemRequest { kind: "skill".into(), name: "x".into(), to: "new-x".into() })
        .await
        .unwrap();
    assert_eq!(renamed.item, ItemRef::Skill("new-x".into()));
    assert_eq!(a.harness_skill("new-x").as_deref(), Some("x v1\n"));
    a.commit_all().await;
    a.client.push().await.unwrap();
    b.client.pull().await.unwrap();
    assert_eq!(b.harness_skill("new-x").as_deref(), Some("x v1\n"));
    assert_eq!(a.client.assignment().await.unwrap().assignment, before_a.assignment);
    assert_eq!(b.client.assignment().await.unwrap().assignment, before_b.assignment);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_id_is_inert_and_harness_rename_moves_explicit_toggles() {
    let mut a = solo("alpha", &["x"]);
    a.start().await;
    let mut unknown = toggle("x", true);
    unknown.item_id = Some("absent-id".parse().unwrap());
    a.client.set_assignment(&AssignmentChanges { changes: vec![unknown], ..Default::default() }).await.unwrap();
    assert!(a.harness_skill("y").is_none());

    let update = a
        .client
        .call::<ep::RenameHarness>(
            (),
            &sk1ll_daemon::local_api::HarnessRenameRequest {
                from: HARNESS.into(),
                to: "new-agent".into(),
                replace: false,
            },
        )
        .await
        .unwrap();
    let update = update.update;
    assert!(!update.assignment.harnesses.contains_key(HARNESS));
    assert!(update.assignment.skill_enabled("new-agent", Some(&skill_id("x")), &Default::default()));
    assert!(!update.assignment.harness("new-agent").new_skills_default);
    assert!(update.assignment.harness("new-agent").skills.contains_key(&"absent-id".parse().unwrap()));
    assert_eq!(
        a.harness_skill("x").as_deref(),
        Some(
            "x
"
        )
    );
    assert!(a.client.harnesses().await.unwrap().iter().any(|h| h.name == "new-agent"));
    assert_eq!(a.client.assignment().await.unwrap().revision, update.revision);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_rule_reports_partial_inventory_and_still_pulls() {
    let (mut a, b, _) = pair().await;
    a.stop();
    a.write_repo("instructions/unreadable.md", "---\nid: [bad]\n---\nrule\n");
    a.write_repo("personal/ok/SKILL.md", "valid skill");
    a.write_repo("personal/ok/.sk1ll-id", "ok-id");
    a.start().await;
    let first = a.status().await.report;
    assert!(first.inventory_error.as_ref().is_some_and(|e| e.contains("unreadable.md")), "{first:?}");
    assert!(!first.inventory_complete);
    assert!(first.items.iter().any(|item| item.id.to_string() == "ok-id"));
    b.write_repo("notes", "a change to pull");
    let commit = b.commit_all().await.sha;
    b.client.push().await.unwrap();
    a.client.pull().await.unwrap();
    assert_eq!(a.status().await.report.baseline, Some(commit));
    assert_eq!(std::fs::read_to_string(a.repo().join("notes")).unwrap(), "a change to pull");
}

#[tokio::test]
async fn a_disappearing_repo_clears_the_daemons_published_inventory() {
    use sk1ll_testkit::{SkillsRepo, read, write};

    let mut m = machine("disappearing").with_env("SK1LL_RECONCILE_INTERVAL", "150ms");
    SkillsRepo::init(m.repo());
    m.write_repo("personal/pdf/SKILL.md", "PDFs");
    let separate = m.home.path().join("separate.git");
    let pointer = m.repo().join(".git");
    std::fs::rename(&pointer, &separate).unwrap();
    let gitdir = format!("gitdir: {}\n", separate.display());
    write(&pointer, &gitdir);
    m.start().await;
    let inventory_returns = || async {
        let view = m.status().await;
        (view.repo_ready && view.report.items.iter().any(|item| item.item.to_string() == "skill:pdf")).then_some(())
    };
    eventually(inventory_returns).await;
    let moved = m.home.path().join("moved");
    for missing in ["work tree", "git directory", "invalid pointer"] {
        match missing {
            "work tree" => std::fs::rename(m.repo(), &moved).unwrap(),
            "git directory" => std::fs::rename(&separate, &moved).unwrap(),
            _ => write(&pointer, "this is not a git pointer"),
        }
        eventually(|| async { (!m.status().await.repo_ready).then_some(()) }).await;
        assert!(m.status().await.report.items.is_empty(), "{missing}");
        assert!(m.client.items().await.is_err(), "{missing}");
        assert!(m.client.draft().await.is_err(), "{missing}");
        assert!(m.client.conflicts().await.is_err(), "{missing}");
        assert!(m.client.recovered().await.is_err(), "{missing}");
        match missing {
            "work tree" => std::fs::rename(&moved, m.repo()).unwrap(),
            "git directory" => std::fs::rename(&moved, &separate).unwrap(),
            _ => write(&pointer, &gitdir),
        }
        eventually(inventory_returns).await;
    }

    let config = m.machine_toml();
    let original = read(&config);
    write(&config, "invalid = [");
    for _ in 0..2 {
        assert!(m.client.items_fresh().await.is_err());
    }
    write(&config, &original);
    assert!(m.client.items_fresh().await.unwrap().iter().any(|item| item.item.to_string() == "skill:pdf"));
    assert_eq!(m.harness_skill("pdf").as_deref(), Some("PDFs"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn desktop_notifications_deliver_conflicts_and_remember_retries_across_restarts() {
    use sk1ll_testkit::{SkillsRepo, read, write};
    use std::os::unix::fs::PermissionsExt;

    let mut m = machine("alerts");
    let root = m.home.path();
    let command = root.join("bin/notify-send");
    let output = root.join("delivered");
    let failed = root.join("failed");
    write(
        &command,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$SK1LL_TEST_NOTIFY_OUTPUT\"\ntest ! -f \"$SK1LL_TEST_NOTIFY_FAIL\"\n",
    );
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();
    write(&failed, "fail delivery");
    let command_path = format!("{}:{}", command.parent().unwrap().display(), std::env::var("PATH").unwrap());
    m = m
        .with_env("SK1LL_NOTIFICATIONS", "1")
        .with_env("PATH", &command_path)
        .with_env("SK1LL_TEST_NOTIFY_OUTPUT", output.to_str().unwrap())
        .with_env("SK1LL_TEST_NOTIFY_FAIL", failed.to_str().unwrap());
    let history = m.state_path().with_extension("notifications.json");
    let current =
        || std::fs::read_to_string(&history).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    SkillsRepo::init(m.repo());
    m.write_repo("personal/pdf/SKILL.md", "from the draft");
    m.start().await;
    eventually(|| async { m.harness_skill("pdf") }).await;
    write(&m.skills().join("pdf/SKILL.md"), "user edit");
    let mut retries = eventually(|| async {
        let recorded = current()?;
        (recorded["Conflict"]["failures"] == 1).then_some(recorded)
    })
    .await;
    assert_eq!(retries["Conflict"]["pending"], true);
    assert!(retries["Conflict"]["retry_at"].is_number());
    assert!(retries["Conflict"]["sent_at"].is_null());
    assert_eq!(std::fs::metadata(&history).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
        read(&output),
        "--app-name=0xSk1ll\n--icon=sk1ll-gui\n--\nNew Harness Conflicts\nskill:pdf in agent. Open 0xSk1ll to resolve.\n"
    );

    m.stop();
    std::fs::remove_file(failed).unwrap();
    // Resume from the stored schedule with the retry already due.
    retries["Conflict"]["retry_at"] = serde_json::json!(0);
    write(&history, &retries.to_string());
    m.start().await;
    let sent = eventually(|| async {
        let recorded = current()?;
        recorded["Conflict"]["sent_at"].is_number().then_some(recorded)
    })
    .await;
    assert_eq!(sent["Conflict"]["failures"], 0);
    assert_eq!(sent["Conflict"]["pending"], false);
    assert!(sent["Conflict"]["retry_at"].is_null());
    assert_eq!(read(&output).matches("New Harness Conflicts").count(), 2);

    m.stop();
    m.start().await;
    m.write_repo("personal/second/SKILL.md", "second skill");
    eventually(|| async { m.harness_skill("second") }).await;
    write(&m.skills().join("second/SKILL.md"), "second user edit");
    eventually(|| async {
        let recorded = current()?;
        (recorded["Conflict"]["active"].as_array()?.len() == 2).then_some(())
    })
    .await;
    let output = read(&output);
    assert_eq!(output.matches("New Harness Conflicts").count(), 3, "{output}");
    assert!(output.contains("skill:pdf in agent, skill:second in agent"));
}

/// A change that sets what is already there is a no-op: no new revision, `assignment.json` untouched, and no item gets an
/// explicit toggle, so a later default flip still reaches the items that
/// inherited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_to_what_is_there_writes_nothing() {
    let mut m = machine("solo");
    m.start().await;
    m.client.init().await.unwrap();
    let change = |kind, item_id, enabled| AssignmentChanges {
        changes: vec![ToggleChange { harness: HARNESS.into(), kind, item_id, name: None, enabled }],
        ..Default::default()
    };
    let first = m.client.set_assignment(&change(ToggleKind::NewSkillsDefault, None, Some(false))).await.unwrap();
    let file = std::fs::read(m.assignment_path()).unwrap();
    for (kind, item_id, enabled) in
        [(ToggleKind::NewSkillsDefault, None, Some(false)), (ToggleKind::Skill, Some(skill_id("pdf")), None)]
    {
        let again = m.client.set_assignment(&change(kind, item_id, enabled)).await.unwrap();
        assert_eq!(again.revision, first.revision, "{kind:?}");
        assert_eq!(again.assignment, first.assignment, "{kind:?}");
        assert!(again.assignment.harness(HARNESS).skills.is_empty(), "{kind:?}");
        assert_eq!(std::fs::read(m.assignment_path()).unwrap(), file, "{kind:?}");
    }
}
