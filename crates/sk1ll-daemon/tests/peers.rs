//! Linked Machines and the optional Git backup, end to end: one
//! `sk1ll-daemon` process per Machine, each with its own HOME. Machines
//! reach each other through a script in place of SSH
//! ([`DaemonMachine::reaches`]); the real client and server are in
//! `over_ssh`. No test here gives a Machine a backup unless it is about one.

use std::path::Path;
use std::time::Duration;

use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AddPeerRequest, AnswerPeerRequest, AssignmentOrigin, BackupChange, BackupState, CheckStep, CloneRequest,
    CopyAssignmentRequest, CreateCollection, DivergenceQuery, FoundMachine, HarnessOf, KeyAnswer, LetPeerManage,
    LinkState, ListenForPeers, PeerCheck, PeerListener, PeerProblem, PeerRequestView, PeerSync, PeerView,
    ProbePeerRequest, PullKeepRequest, PullResult, ResolveRequest, SetPeerDestinations, SetUpKeyRequest, Settlement,
    Source, TailnetState, TrustHostRequest,
};
use sk1ll_proto::{AssignmentChanges, Expected, ItemRef, MachineStatus, ToggleChange, ToggleKind};
use sk1ll_testkit::daemon::{DaemonMachine, HARNESS, skill_id};
use sk1ll_testkit::eventually;
use sk1ll_testkit::git::git;

fn machine(id: &str) -> DaemonMachine {
    DaemonMachine::new(id, env!("CARGO_BIN_EXE_sk1ll-daemon"))
        .with_env("TOKIO_WORKER_THREADS", "2")
        .with_env("SK1LL_NOTIFICATIONS", "0")
}

/// A running Machine with a repo that holds skill `x`; returns its Baseline too.
async fn with_repo(id: &str) -> (DaemonMachine, String) {
    let mut m = machine(id);
    m.start().await;
    m.client.init().await.unwrap();
    m.write_repo("personal/x/SKILL.md", "x v1\n");
    let baseline = m.commit_all().await.sha;
    (m, baseline)
}

async fn peer(of: &DaemonMachine, name: &str) -> Option<PeerView> {
    let view = of.client.call::<ep::Peers>((), &()).await.unwrap();
    view.peers.into_iter().find(|peer| peer.name == name)
}

async fn check(from: &DaemonMachine, destination: &str) -> PeerCheck {
    let probe = ProbePeerRequest { destination: destination.into(), machine: None };
    from.client.call::<ep::ProbePeer>((), &probe).await.unwrap()
}

/// Who answers at `destination`, which must work.
async fn found(from: &DaemonMachine, destination: &str) -> FoundMachine {
    let checked = check(from, destination).await;
    assert_eq!(checked.problem, None);
    checked.found.unwrap()
}

/// What stands in the way to `destination`.
async fn stopped(from: &DaemonMachine, destination: &str) -> PeerProblem {
    let checked = check(from, destination).await;
    assert_eq!(checked.found, None);
    checked.problem.unwrap()
}

/// Asks the Machine at `destination` to be linked; returns the code shown.
async fn ask(from: &DaemonMachine, destination: &str) -> String {
    let machine = found(from, destination).await.machine.id;
    let add = AddPeerRequest { destination: destination.into(), machine: machine.clone() };
    let view = from.client.call::<ep::AddPeer>((), &add).await.unwrap();
    let asked = view.peers.into_iter().find(|p| p.id == machine).unwrap();
    assert_eq!(asked.link, LinkState::Waiting);
    asked.code.unwrap()
}

/// The request that shows `code` on `on`.
async fn asked(on: &DaemonMachine, code: &str) -> PeerRequestView {
    eventually(|| async {
        let view = on.client.call::<ep::Peers>((), &()).await.unwrap();
        view.requests.into_iter().find(|r| r.code == code)
    })
    .await
}

async fn answer(on: &DaemonMachine, request: &PeerRequestView, accept: bool) -> Result<(), Option<u16>> {
    let answer = AnswerPeerRequest { request: request.id.clone(), accept };
    on.client.call::<ep::AnswerPeer>(&request.machine.id, &answer).await.map(drop).map_err(|e| e.status)
}

async fn becomes(on: &DaemonMachine, name: &str, link: LinkState) {
    eventually(|| async { (peer(on, name).await?.link == link).then_some(()) }).await;
}

/// Links `from` to `to` as the two users would: found, asked, the same code
/// on both ends, accepted. Ends when both say they are connected.
async fn link(from: &DaemonMachine, to: &DaemonMachine) {
    from.reaches(&to.id, to);
    assert_eq!(found(from, &to.id).await.machine.name, to.id);
    // Both users see one code.
    let code = ask(from, &to.id).await;
    let request = asked(to, &code).await;
    assert_eq!(request.machine.name, from.id);
    answer(to, &request, true).await.unwrap();
    connected(from, to).await;
}

async fn connected(a: &DaemonMachine, b: &DaemonMachine) {
    for (here, there) in [(a, b), (b, a)] {
        eventually(|| async { (peer(here, &there.id).await?.link == LinkState::Connected).then_some(()) }).await;
    }
}

/// Waits until `m` has applied `commit` and answers for its Harness.
async fn applied(m: &DaemonMachine, commit: &str) {
    eventually(|| async { (m.status().await.report.baseline.as_deref() == Some(commit)).then_some(()) }).await;
}

/// `a` with a repo, linked to `b`, which got it and has confirmed its Harnesses.
async fn two() -> (DaemonMachine, DaemonMachine) {
    let (a, first) = with_repo("alpha").await;
    let mut b = machine("beta");
    b.start().await;
    link(&a, &b).await;
    applied(&b, &first).await;
    b.client.call::<ep::ConfirmHarnesses>((), &()).await.unwrap();
    (a, b)
}

fn toggle(name: &str, enabled: bool, revision: u64) -> AssignmentChanges {
    let change = ToggleChange {
        harness: HARNESS.into(),
        kind: ToggleKind::Skill,
        item_id: Some(skill_id(name)),
        name: Some(name.into()),
        enabled: Some(enabled),
    };
    AssignmentChanges { changes: vec![change], expected: Some(Expected { revision }), ..Default::default() }
}

/// A Machine without a repo takes part in another's by linking to it: it
/// gets the history, and nothing goes into its Harnesses before its user
/// confirmed them. Commits then flow both ways, with no Git remote at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_machine_gets_the_repo_from_a_linked_one_and_commits_flow_both_ways() {
    let (a, first) = with_repo("alpha").await;
    let mut b = machine("beta");
    b.start().await;
    link(&a, &b).await;
    applied(&b, &first).await;
    assert!(b.status().await.review_harnesses);
    b.client.sync(&Default::default()).await.ok();
    assert_eq!(b.harness_skill("x"), None, "nothing is placed under review");
    b.client.call::<ep::ConfirmHarnesses>((), &()).await.unwrap();
    assert_eq!(b.harness_skill("x").as_deref(), Some("x v1\n"));

    a.write_repo("personal/y/SKILL.md", "y from alpha\n");
    let commit = a.commit(&["y"]).await.sha;
    eventually(|| async { b.harness_skill("y").filter(|s| s == "y from alpha\n") }).await;
    assert_eq!(b.head(), commit);
    b.write_repo("personal/y/SKILL.md", "y from beta\n");
    let commit = b.commit(&["y"]).await.sha;
    eventually(|| async { a.harness_skill("y").filter(|s| s == "y from beta\n") }).await;
    // Each knows the other has applied it.
    for (here, there) in [(&a, "beta"), (&b, "alpha")] {
        let seen = eventually(|| async { peer(here, there).await.filter(|p| p.sync == PeerSync::Same) }).await;
        assert_eq!(seen.report.unwrap().baseline.as_ref(), Some(&commit));
    }
    for m in [&a, &b] {
        assert_eq!(m.status().await.backup, None);
        assert_eq!(git(&m.repo(), &["remote"]), "");
    }
}

/// A chain: what one Machine commits reaches a third through the one
/// between, which gives it no link of its own. Then nothing more is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commits_pass_through_a_machine_to_a_third_and_then_nothing_is_sent() {
    let (a, b) = two().await;
    let mut c = machine("gamma");
    c.start().await;
    link(&b, &c).await;
    applied(&c, &a.head()).await;
    c.client.call::<ep::ConfirmHarnesses>((), &()).await.unwrap();

    a.write_repo("personal/x/SKILL.md", "x v2\n");
    let commit = a.commit(&["x"]).await.sha;
    eventually(|| async { c.harness_skill("x").filter(|s| s == "x v2\n") }).await;
    assert_eq!((b.head(), c.head()), (commit.clone(), commit.clone()));
    c.write_repo("personal/z/SKILL.md", "z\n");
    let back = c.commit(&["z"]).await.sha;
    eventually(|| async { a.harness_skill("z") }).await;
    assert_eq!((a.head(), b.head()), (back.clone(), back));
    assert_eq!(peer(&a, "gamma").await, None);
    assert_eq!(peer(&c, "alpha").await, None);

    // Reports settle first; then nothing is sent, not even again.
    let sent = || [&a, &b, &c].map(|m| m.log().matches("sending ").count());
    let before = sent();
    a.client.sync(&Default::default()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(sent(), before, "idle Machines send no history");
}

/// Commits made on both sides while they were apart. Neither Machine merges
/// on its own; one user settles it once, and everyone moves to that commit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn simultaneous_offline_commits_wait_for_one_user_to_settle_them() {
    let (a, b) = two().await;
    let mut c = machine("gamma");
    c.start().await;
    link(&b, &c).await;
    applied(&c, &a.head()).await;
    a.cut("beta");
    eventually(|| async { (peer(&a, "beta").await?.link == LinkState::Offline).then_some(()) }).await;
    a.write_repo("personal/x/SKILL.md", "x by alpha\n");
    a.write_repo("personal/only-a/SKILL.md", "a\n");
    let ours = a.commit_all().await.sha;
    b.write_repo("personal/x/SKILL.md", "x by beta\n");
    b.write_repo("personal/only-b/SKILL.md", "b\n");
    let theirs = b.commit_all().await.sha;
    applied(&c, &theirs).await;
    // An uncommitted edit of something else rides along.
    a.write_repo("notes.txt", "private\n");

    a.reaches("beta", &b);
    for (m, other) in [(&a, &theirs), (&b, &ours)] {
        let s = eventually(|| async { Some(m.status().await).filter(|s| !s.divergences.is_empty()) }).await;
        assert_eq!(s.headline, MachineStatus::Diverged);
        assert_eq!(&s.divergences[0].commit, other);
        assert!(!s.report.blocked, "apart is not Blocked");
    }
    assert_eq!((a.head(), b.head()), (ours.clone(), theirs.clone()));

    let source = a.status().await.divergences[0].source.clone();
    let preview = a.client.call::<ep::Divergence>(&DivergenceQuery { source }, &()).await.unwrap();
    assert_eq!((&preview.ours, &preview.theirs), (&ours, &theirs));
    let [overlap] = &preview.overlaps[..] else { panic!("{preview:?}") };
    assert_eq!(overlap.item, ItemRef::Skill("x".into()));
    assert_eq!(overlap.ours.as_deref(), Some("x by alpha\n"));
    assert_eq!(overlap.theirs.as_deref(), Some("x by beta\n"));
    assert_eq!(a.head(), ours, "a preview changes nothing");
    assert_eq!(a.harness_skill("only-b"), None);
    let mut resolve = ResolveRequest {
        ours: preview.ours.clone(),
        theirs: preview.theirs.clone(),
        settled: Default::default(),
        message: None,
    };
    a.client.call::<ep::ResolveDivergence>((), &resolve).await.unwrap_err();
    assert_eq!(a.head(), ours, "an overlap nobody settled stops it");
    resolve.settled = [(overlap.path.clone(), Settlement::Content { text: "x by both\n".into() })].into();
    let result = a.client.call::<ep::ResolveDivergence>((), &resolve).await.unwrap();
    assert!(matches!(result, PullResult::Updated { .. }), "{result:?}");
    let merged = a.head();
    assert_eq!(git(&a.repo(), &["rev-parse", "HEAD^1", "HEAD^2"]), format!("{ours}\n{theirs}"));
    assert_eq!(std::fs::read_to_string(a.repo().join("notes.txt")).unwrap(), "private\n");

    for m in [&b, &c] {
        applied(m, &merged).await;
        assert!(m.status().await.divergences.is_empty());
        assert_eq!(std::fs::read_to_string(m.repo().join("personal/x/SKILL.md")).unwrap(), "x by both\n");
        assert!(!m.repo().join("notes.txt").exists());
    }
    eventually(|| async { b.harness_skill("only-a") }).await;
    eventually(|| async { a.harness_skill("only-b") }).await;
    // One the other side has moved past since the preview is refused.
    a.cut("beta");
    a.write_repo("personal/only-a/SKILL.md", "a2\n");
    a.commit_all().await;
    b.write_repo("personal/only-b/SKILL.md", "b2\n");
    b.commit_all().await;
    a.reaches("beta", &b);
    let split = eventually(|| async { a.status().await.divergences.into_iter().next() }).await;
    let query = DivergenceQuery { source: split.source };
    let stale = a.client.call::<ep::Divergence>(&query, &()).await.unwrap();
    b.write_repo("personal/only-b/SKILL.md", "b3\n");
    let newer = b.commit_all().await.sha;
    eventually(|| async { a.status().await.divergences.iter().any(|d| d.commit == newer).then_some(()) }).await;
    let stale = ResolveRequest { ours: stale.ours, theirs: stale.theirs, settled: Default::default(), message: None };
    let error = a.client.call::<ep::ResolveDivergence>((), &stale).await.unwrap_err();
    assert!(error.status == Some(409) && error.message.contains("other side has moved on"), "{error}");
    // The same resolution again is one of a tip that moved on.
    assert_eq!(a.client.call::<ep::ResolveDivergence>((), &resolve).await.unwrap_err().status, Some(409));
}

/// Both users settle the same split at once: the two merges are apart
/// again, and settling that once ends it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_resolutions_at_once_are_settled_like_any_split() {
    let (a, b) = two().await;
    a.cut("beta");
    a.write_repo("personal/only-a/SKILL.md", "a\n");
    a.commit_all().await;
    b.write_repo("personal/only-b/SKILL.md", "b\n");
    b.commit_all().await;
    a.reaches("beta", &b);
    let settle = async |m: &DaemonMachine| {
        let split = eventually(|| async { m.status().await.divergences.into_iter().next() }).await;
        let query = DivergenceQuery { source: split.source };
        let preview = m.client.call::<ep::Divergence>(&query, &()).await.unwrap();
        assert!(preview.overlaps.is_empty(), "{preview:?}");
        ResolveRequest { ours: preview.ours, theirs: preview.theirs, settled: Default::default(), message: None }
    };
    let (here, there) = (settle(&a).await, settle(&b).await);
    a.cut("beta");
    a.client.call::<ep::ResolveDivergence>((), &here).await.unwrap();
    b.client.call::<ep::ResolveDivergence>((), &there).await.unwrap();
    assert_ne!(a.head(), b.head());
    a.reaches("beta", &b);
    let again = eventually(|| async {
        let status = b.status().await;
        status.divergences.iter().any(|d| d.commit == a.head()).then_some(())
    });
    again.await;
    let last = settle(&b).await;
    b.client.call::<ep::ResolveDivergence>((), &last).await.unwrap();
    applied(&a, &b.head()).await;
    assert!(a.status().await.divergences.is_empty() && b.status().await.divergences.is_empty());
}

/// An update that clashes with an uncommitted edit: that Machine stays on
/// what it had, says so to the other, remembers it across a restart, and
/// goes on once its user kept or dropped the edit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clashing_draft_blocks_only_that_machine_and_is_kept() {
    let (a, mut b) = two().await;
    let before = b.head();
    b.write_repo("personal/x/SKILL.md", "beta's draft\n");
    eventually(|| async { b.harness_skill("x").filter(|s| s == "beta's draft\n") }).await;
    a.write_repo("personal/x/SKILL.md", "x v2\n");
    let commit = a.commit(&["x"]).await.sha;
    let s = eventually(|| async { Some(b.status().await).filter(|s| s.report.blocked) }).await;
    assert_eq!((s.report.clashes, s.headline), (vec![ItemRef::Skill("x".into())], MachineStatus::Blocked));
    assert_eq!(s.stopped.unwrap().commit, commit);
    assert!(s.divergences.is_empty(), "Blocked is not apart");
    let seen = eventually(|| async { peer(&a, "beta").await.filter(|p| p.report.as_ref().unwrap().blocked) }).await;
    assert_eq!((seen.sync, seen.report.unwrap().baseline), (PeerSync::Behind, Some(before.clone())));

    // Blocked on that very commit still, with the other Machine gone.
    a.cut("beta");
    b.stop();
    b.start().await;
    let s = b.status().await;
    assert!(s.report.blocked, "{s:?}");
    assert_eq!(s.stopped.unwrap().commit, commit);
    assert_eq!((b.head(), b.harness_skill("x").as_deref()), (before, Some("beta's draft\n")));

    // Its history is here already: keeping the edit needs no connection.
    let keep = PullKeepRequest { items: vec!["x".into()], all: false };
    let kept = b.client.call::<ep::PullKeep>((), &keep).await.unwrap();
    assert!(matches!(kept.pull, PullResult::Updated { .. }), "{kept:?}");
    assert_eq!(b.head(), commit);
    assert_eq!(std::fs::read_to_string(b.repo().join("personal/x/SKILL.md")).unwrap(), "beta's draft\n");
    a.reaches("beta", &b);
    connected(&a, &b).await;
    eventually(|| async { peer(&a, "beta").await.filter(|p| p.sync == PeerSync::Same) }).await;
    // The edit was never sent: it is a Draft.
    assert_eq!(a.harness_skill("x").as_deref(), Some("x v2\n"));
}

/// Connections that break while history is on its way, and daemons killed
/// while they take it in, leave a Machine on one commit or the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn broken_transfers_and_restarts_end_on_the_same_commit() {
    let (a, mut b) = two().await;
    let blob: String = (0..400_000u64).map(|i| format!("{:x}", i.wrapping_mul(0x9e37_79b9_7f4a_7c15))).collect();
    for round in 0..4 {
        a.write_repo("personal/big/SKILL.md", &format!("round {round}\n"));
        a.write("personal/big/data.txt", &format!("{round}{blob}"));
        let sent = a.log().matches("sending ").count();
        let commit = a.commit_all().await.sha;
        eventually(|| async { (a.log().matches("sending ").count() > sent).then_some(()) }).await;
        if round % 2 == 0 {
            a.cut("beta");
        } else {
            tokio::time::sleep(Duration::from_millis(40 * round)).await;
            b.stop();
        }
        let fsck =
            std::process::Command::new("git").current_dir(b.repo()).args(["fsck", "--connectivity-only"]).output();
        assert!(fsck.unwrap().status.success());
        if round % 2 == 0 {
            a.reaches("beta", &b);
        } else {
            b.start().await;
        }
        applied(&b, &commit).await;
        eventually(|| async { b.harness_skill("big").filter(|s| *s == format!("round {round}\n")) }).await;
        assert_eq!(git(&b.repo(), &["status", "--porcelain"]), "");
    }
}

/// Reconnecting announces the same commits again, which sends nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restarts_reconnect_on_their_own_and_repeat_no_transfer() {
    let (mut a, mut b) = two().await;
    let before = [&a, &b].map(|m| m.log().matches("sending ").count());
    a.stop();
    eventually(|| async { (peer(&b, "alpha").await?.link == LinkState::Offline).then_some(()) }).await;
    let away = peer(&b, "alpha").await.unwrap();
    assert!(away.last_contact.is_some() && away.report.is_some(), "what it last said stays, dated: {away:?}");
    a.start().await;
    connected(&a, &b).await;
    b.stop();
    b.start().await;
    connected(&a, &b).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!([&a, &b].map(|m| m.log().matches("sending ").count()), before);
    // A Machine that was away gets what it missed.
    b.stop();
    a.write_repo("personal/x/SKILL.md", "while beta was off\n");
    a.commit(&["x"]).await;
    b.start().await;
    eventually(|| async { b.harness_skill("x").filter(|s| s == "while beta was off\n") }).await;
}

/// A backup that never answers, or fails, holds up neither Commit nor what
/// linked Machines send each other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_backup_holds_up_no_linked_machine() {
    let (mut a, mut b) = two().await;
    for (m, url) in [(&mut a, "ssh://sk1ll.invalid/hangs.git"), (&mut b, "/nowhere/gone.git")] {
        m.stop();
        *m = std::mem::replace(m, machine("spare"))
            .with_env("GIT_SSH_COMMAND", "sleep 60; :")
            .with_env("GIT_SSH_VARIANT", "simple")
            .with_env("SK1LL_GIT_TIMEOUT", "20s");
        git(&m.repo(), &["remote", "add", "origin", url]);
        m.start().await;
        m.client.call::<ep::ChangeBackup>((), &BackupChange::Automatic { enabled: true }).await.unwrap();
    }
    connected(&a, &b).await;
    for (from, to, text) in [(&a, &b, "x v2\n"), (&b, &a, "x v3\n")] {
        from.write_repo("personal/x/SKILL.md", text);
        let started = std::time::Instant::now();
        let commit = from.commit(&["x"]).await.sha;
        applied(to, &commit).await;
        assert!(started.elapsed() < Duration::from_secs(10), "waited for the backup");
        eventually(|| async { to.harness_skill("x").filter(|s| s == text) }).await;
    }
    let backup = eventually(|| async { b.status().await.backup.filter(|backup| backup.error.is_some()) }).await;
    assert_eq!((backup.state, backup.confirmed), (BackupState::Pending, None));
    assert_eq!(a.head(), b.head());
}

/// Another Machine at the address, a removed link, one that was declined and
/// a repo that is none of ours are all refused, and say so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_machine_that_was_linked_is_let_in() {
    let (a, b) = two().await;
    let problem = async |on: &DaemonMachine, name: &str, text: &str| {
        eventually(|| async { peer(on, name).await?.problem.filter(|problem| problem.message.contains(text)) }).await
    };
    // Someone else answers at beta's address.
    let mut c = machine("gamma");
    c.start().await;
    a.cut("beta");
    a.reaches("beta", &c);
    let other = problem(&a, "beta", "another Machine answers").await;
    assert_eq!((other.step, other.lasting), (CheckStep::Machine, true));
    assert_eq!(peer(&a, "beta").await.unwrap().link, LinkState::Offline);
    // Not even one that claims to be beta is told the link's key.
    let (heard, id) = (a.home.path().join("heard"), peer(&a, "beta").await.unwrap().id);
    let prove = serde_json::json!({ "sk1ll_peer": 1, "verdict": { "verdict": "prove", "nonce": "n", "proof": "?" },
        "hello": hello(&id, "beta", "connect") });
    a.cut("beta");
    a.answers("beta", &format!("read -r line; echo \"$line\" >>'{0}'\necho '{prove}'\ncat >>'{0}'", heard.display()));
    found(&a, "beta").await;
    eventually(|| async { sk1ll_testkit::read(&heard).contains("\"connect\"").then_some(()) }).await;
    let links: serde_json::Value =
        serde_json::from_slice(&std::fs::read(a.home.config_dir().join("peers.json")).unwrap()).unwrap();
    assert!(!sk1ll_testkit::read(&heard).contains(links[0]["key"].as_str().unwrap()));
    becomes(&a, "beta", LinkState::Removed).await;
    // It said the link is over. Beta, which still has it, isn't let in with
    // what it knows: that takes a new agreement.
    let mut b = b;
    b.stop();
    let mut raw = Raw::to(&a).await;
    let old = links[0]["key"].as_str().unwrap();
    assert_eq!(raw.greet(hello(&id, "beta", "connect"), old).await["verdict"]["reason"], "not_linked");
    b.start().await;
    a.cut("beta");
    link(&a, &b).await;
    // Someone else again, and back.
    a.cut("beta");
    a.reaches("beta", &c);
    problem(&a, "beta", "another Machine answers").await;
    a.cut("beta");
    a.reaches("beta", &b);
    // It takes a user, so it isn't tried again soon by itself, but at once
    // after a check that finds all well.
    found(&a, "beta").await;
    connected(&a, &b).await;

    // Removed there: the session ends, and coming back is refused.
    b.client.call::<ep::RemovePeer>("alpha", &()).await.unwrap();
    becomes(&a, "beta", LinkState::Removed).await;
    assert_eq!(git(&b.repo(), &["for-each-ref", "refs/sk1ll"]), "");
    a.write_repo("personal/x/SKILL.md", "x v2\n");
    let commit = a.commit(&["x"]).await.sha;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_ne!(b.head(), commit);
    // Linked again, both users agreeing once more.
    link(&a, &b).await;
    applied(&b, &commit).await;

    // Another repo.
    let (d, theirs) = with_repo("delta").await;
    a.reaches("delta", &d);
    let other = stopped(&a, "delta").await;
    assert_eq!((other.step, other.lasting), (CheckStep::Repo, true));
    assert!(other.message.contains("different skills repos"), "{other:?}");
    let add = AddPeerRequest { destination: "delta".into(), machine: "delta".into() };
    assert_eq!(a.client.call::<ep::AddPeer>((), &add).await.unwrap_err().status, Some(409));
    assert_eq!(d.head(), theirs);
    a.reaches("alpha", &a);
    let itself = stopped(&a, "alpha").await;
    assert!(itself.step == CheckStep::Machine && itself.message.contains("is this Machine"), "{itself:?}");
}

/// A request that is turned down stays down, for both daemons, until its
/// user asks again; that is a new request, with a new code.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declined_request_is_not_made_again_by_itself() {
    let (mut a, _) = with_repo("alpha").await;
    let mut b = machine("beta");
    b.start().await;
    a.reaches("beta", &b);
    let there = found(&a, "beta").await;
    assert!(there.takes_repo && !there.brings_repo, "{there:?}");
    let code = ask(&a, "beta").await;
    let request = asked(&b, &code).await;
    answer(&b, &request, false).await.unwrap();
    becomes(&a, "beta", LinkState::Declined).await;
    assert!(!b.repo().join(".git").exists(), "nothing was sent before it agreed");
    let nothing_asked = async |a: &DaemonMachine| {
        // Many times the wait between two tries.
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(b.client.call::<ep::Peers>((), &()).await.unwrap().requests, []);
        assert_eq!(peer(a, "beta").await.unwrap().link, LinkState::Declined);
    };
    nothing_asked(&a).await;
    a.stop();
    a.start().await;
    nothing_asked(&a).await;
    assert_eq!(answer(&b, &request, true).await, Err(Some(404)), "it is answered");

    // One whose connection broke before it heard hears it when it is back.
    let pair = hello("00112233445566778899aabbccddeeff", "tablet", "pair");
    let mut raw = Raw::to(&b).await;
    assert_eq!(raw.greet(pair.clone(), "a key of its own").await["verdict"]["verdict"], "waiting");
    let tablet = b.client.call::<ep::Peers>((), &()).await.unwrap().requests.remove(0);
    drop(raw);
    // It may be gone before the answer, which is then no answer at all.
    if answer(&b, &tablet, false).await.is_ok() {
        let mut raw = Raw::to(&b).await;
        assert_eq!(raw.greet(pair, "a key of its own").await["verdict"]["reason"], "declined");
    }

    let again = ask(&a, "beta").await;
    assert_ne!(again, code);
    answer(&b, &asked(&b, &again).await, true).await.unwrap();
    connected(&a, &b).await;
}

/// An answer is for the request the user saw. Asking anew withdraws the old
/// request, and a connection that broke doesn't take its successor with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_is_for_the_request_the_user_saw() {
    let (a, _) = with_repo("alpha").await;
    let mut b = machine("beta");
    b.start().await;
    a.reaches("beta", &b);
    let first = ask(&a, "beta").await;
    let seen = asked(&b, &first).await;
    let second = ask(&a, "beta").await;
    let now = asked(&b, &second).await;
    assert_eq!(now.machine, seen.machine);
    assert_ne!(now.id, seen.id);
    for accept in [true, false] {
        assert_eq!(answer(&b, &seen, accept).await, Err(Some(409)));
    }
    assert_eq!(peer(&b, "alpha").await, None);
    asked(&b, &second).await;

    // The same request over a new connection is the one that was seen, also
    // after the old connection is found to be dead.
    let pair = hello("00112233445566778899aabbccddeeff", "tablet", "pair");
    let mut old = Raw::to(&b).await;
    old.greet(pair.clone(), "k").await;
    let tablet = async || {
        let view = b.client.call::<ep::Peers>((), &()).await.unwrap();
        view.requests.into_iter().find(|r| r.machine.name == "tablet")
    };
    let seen = tablet().await.unwrap();
    let mut new = Raw::to(&b).await;
    new.greet(pair, "k").await;
    drop(old);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(tablet().await.map(|r| r.id), Some(seen.id));

    answer(&b, &now, true).await.unwrap();
    connected(&a, &b).await;
}

/// Both users ask at once: one agreement is enough, and ends the other request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_machines_that_ask_each_other_need_one_answer() {
    let (a, first) = with_repo("alpha").await;
    let mut b = machine("beta");
    b.start().await;
    a.reaches("beta", &b);
    b.reaches("alpha", &a);
    let (from_a, from_b) = (ask(&a, "beta").await, ask(&b, "alpha").await);
    asked(&a, &from_b).await;
    answer(&b, &asked(&b, &from_a).await, true).await.unwrap();
    connected(&a, &b).await;
    applied(&b, &first).await;
    for m in [&a, &b] {
        eventually(|| async { m.client.call::<ep::Peers>((), &()).await.unwrap().requests.is_empty().then_some(()) })
            .await;
    }
}

/// Every digit of a code depends on the key: the user compares all six.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_digit_of_a_code_tells_keys_apart() {
    let mut b = machine("beta");
    b.start().await;
    let mut codes = Vec::new();
    for key in 0..16 {
        let mut raw = Raw::to(&b).await;
        raw.greet(hello("00112233445566778899aabbccddeeff", "tablet", "pair"), &format!("key {key}")).await;
        codes.push(b.client.call::<ep::Peers>((), &()).await.unwrap().requests.remove(0).code);
    }
    for digit in [0, 1, 2, 4, 5, 6] {
        let seen: std::collections::BTreeSet<u8> = codes.iter().map(|code| code.as_bytes()[digit]).collect();
        assert!(seen.len() >= 4 && seen.iter().all(u8::is_ascii_digit), "digit {digit} of {codes:?}");
    }
}

/// What SSH and the other side say when nothing comes of a connection names
/// the step that failed, and whether it takes somebody to fix it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_connection_says_which_step_failed() {
    use CheckStep as S;
    let mut a = machine("alpha");
    a.start().await;
    let refused =
        r#"echo '{"sk1ll_peer":1,"verdict":{"verdict":"refused","reason":"not_running","message":"no daemon"}}'"#;
    let cases = [
        ("ssh: connect to host x port 22: Connection timed out", "exit 255", S::Reach, "timed out"),
        ("ssh: Could not resolve hostname x: Name or service not known", "exit 255", S::Reach, "resolve"),
        ("Host key verification failed.", "exit 255", S::Host, "known_hosts"),
        ("me@x: Permission denied (publickey).", "exit 255", S::Login, "without a passphrase"),
        // Tailscale SSH: it holds the connection for `check`, and refuses in a banner.
        (
            "# Tailscale SSH requires an additional check.\n# To authenticate, visit: https://login.tailscale.com/a/1",
            "exit 255",
            S::Login,
            "instead of \"check\"",
        ),
        (
            "tailscale: tailnet policy does not permit you to SSH to this node\nme@x: Permission denied (tailscale).",
            "exit 255",
            S::Login,
            "tailnet's SSH policy",
        ),
        ("sh: 1: exec: sk1ll: not found", "exit 127", S::Program, "~/.local/bin"),
        ("error: unrecognized subcommand 'peer'", "exit 2", S::Program, "too old"),
        ("", "yes hello", S::Program, "something other than sk1ll"),
        ("", r#"echo '{"sk1ll_peer":99}'"#, S::Protocol, "protocol 99"),
        ("Welcome!", refused, S::Daemon, "no daemon"),
        ("", "exit 0", S::Daemon, "ended the connection"),
    ];
    for (said, then, step, message) in cases {
        a.answers("x", &format!("printf '%b\\n' \"{said}\" >&2\n{then}\n"));
        let problem = stopped(&a, "x").await;
        assert_eq!(problem.step, step, "{said} {then}: {problem:?}");
        assert!(problem.message.contains(message), "{said} {then}: {problem:?}");
        assert_eq!(problem.lasting, !matches!(step, S::Reach | S::Daemon));
    }
    let bad = ProbePeerRequest { destination: "-oProxyCommand=id".into(), machine: None };
    assert_eq!(a.client.call::<ep::ProbePeer>((), &bad).await.unwrap_err().status, Some(400));
}

/// The destination in use, once `m` is connected to `name` over one.
async fn over(m: &DaemonMachine, name: &str, destination: &str) {
    let in_use = async || {
        let peer = peer(m, name).await?;
        let to = peer.destinations.into_iter().find(|to| to.in_use)?;
        (peer.link == LinkState::Connected && to.destination == destination).then_some(())
    };
    eventually(in_use).await;
}

async fn reach(m: &DaemonMachine, name: &str, destinations: &[&str]) -> Result<PeerView, Option<u16>> {
    let id = peer(m, name).await.unwrap().id;
    let set = SetPeerDestinations { destinations: destinations.iter().map(|to| to.to_string()).collect() };
    let view = m.client.call::<ep::SetPeerDestinations>(&id, &set).await.map_err(|e| e.status)?;
    Ok(view.peers.into_iter().find(|peer| peer.id == id).unwrap())
}

/// A Machine with several destinations is reached at the first that works,
/// and at a preferred one again once that does. A new one needs no new
/// agreement, and one that takes a user to fix doesn't hold up the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_is_reached_at_the_best_destination_that_works() {
    let (a, b) = two().await;
    a.reaches("beta.lan", &b);
    assert!(found(&a, "beta.lan").await.linked);
    let add = AddPeerRequest { destination: "beta.lan".into(), machine: peer(&a, "beta").await.unwrap().id };
    a.client.call::<ep::AddPeer>((), &add).await.unwrap();
    let view = peer(&a, "beta").await.unwrap();
    assert_eq!(view.destinations.iter().map(|to| to.destination.as_str()).collect::<Vec<_>>(), ["beta", "beta.lan"]);
    assert_eq!((view.link, view.code), (LinkState::Connected, None), "it isn't asked again");
    assert_eq!(b.client.call::<ep::Peers>((), &()).await.unwrap().requests, []);
    over(&a, "beta", "beta").await;

    // Preferred: the connection moves there, and commits made meanwhile arrive.
    reach(&a, "beta", &["beta.lan", "beta"]).await.unwrap();
    a.write_repo("personal/x/SKILL.md", "x v2\n");
    let commit = a.commit(&["x"]).await.sha;
    over(&a, "beta", "beta.lan").await;
    applied(&b, &commit).await;

    // Away from home something else answers there, which takes a user to fix.
    a.cut("beta.lan");
    a.answers("beta.lan", "echo 'Host key verification failed.' >&2; exit 255");
    over(&a, "beta", "beta").await;
    let view = peer(&a, "beta").await.unwrap();
    let problem = view.destinations[0].problem.clone().unwrap();
    assert_eq!((problem.step, problem.lasting, view.problem), (CheckStep::Host, true, None));
    // The other one breaks and is back: that is noticed soon all the same.
    a.cut("beta");
    becomes(&a, "beta", LinkState::Offline).await;
    a.reaches("beta", &b);
    over(&a, "beta", "beta").await;

    // Home again: a check has it move back at once.
    a.reaches("beta.lan", &b);
    found(&a, "beta.lan").await;
    over(&a, "beta", "beta.lan").await;
    let view = peer(&a, "beta").await.unwrap();
    assert!(view.destinations.iter().all(|to| to.problem.is_none()), "{view:?}");

    // One taken away while in use is left; the link stays agreed.
    reach(&a, "beta", &["beta"]).await.unwrap();
    over(&a, "beta", "beta").await;
    assert_eq!(reach(&a, "beta", &["beta", "beta"]).await.unwrap_err(), Some(400));
    assert_eq!(reach(&a, "beta", &["-oProxyCommand=id"]).await.unwrap_err(), Some(400));
    assert_eq!(b.client.call::<ep::Peers>((), &()).await.unwrap().requests, []);
    // With none left, the other Machine is the one to connect.
    assert_eq!(reach(&a, "beta", &[]).await.unwrap().destinations, []);
    becomes(&a, "beta", LinkState::Offline).await;
    b.reaches("alpha", &a);
    reach(&b, "alpha", &["alpha"]).await.unwrap();
    connected(&a, &b).await;
}

/// The check of a linked Machine passes only where that one answers, as its
/// link does: neither one it could be linked to nor one with another repo.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_check_of_a_linked_machine_tells_another_one_apart() {
    let (a, b) = two().await;
    let id = peer(&a, "beta").await.unwrap().id;
    let probe = async |destination: &str, machine: &str| {
        let probe = ProbePeerRequest { destination: destination.into(), machine: Some(machine.into()) };
        a.client.call::<ep::ProbePeer>((), &probe).await
    };
    assert_eq!(probe("beta", &id).await.unwrap().found.unwrap().machine.id, id);
    assert_eq!(probe("beta", "gone").await.unwrap_err().status, Some(404));

    a.reaches("beta.lan", &b);
    reach(&a, "beta", &["beta", "beta.lan"]).await.unwrap();
    let mut empty = machine("gamma");
    empty.start().await;
    let (unrelated, _) = with_repo("delta").await;
    for other in [&empty, &unrelated] {
        a.cut("beta");
        a.reaches("beta", other);
        let checked = probe("beta", &id).await.unwrap();
        assert_eq!((&checked.found, checked.offers_key), (&None, false));
        let problem = checked.problem.unwrap();
        assert_eq!((problem.step, problem.lasting), (CheckStep::Machine, true), "{problem:?}");
        assert!(problem.message.contains(&format!("answers at beta: {} (", other.id)), "{problem:?}");
        assert!(problem.message.contains(&format!("not beta ({id})")), "{problem:?}");
        // Its other destination is as good as before.
        assert_eq!(probe("beta.lan", &id).await.unwrap().problem, None);
        over(&a, "beta", "beta.lan").await;
    }
    // Asked who is there, it still says so.
    a.reaches("gamma", &empty);
    assert_eq!(found(&a, "gamma").await.machine.name, "gamma");
}

/// Nobody has to notice that a preferred destination works again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_preferred_destination_takes_over_by_itself() {
    let (first, b) = (machine("alpha").with_env("SK1LL_PEER_RETRY", "10ms"), machine("beta"));
    let (mut a, mut b) = (first, b);
    a.start().await;
    b.start().await;
    a.client.init().await.unwrap();
    link(&a, &b).await;
    reach(&a, "beta", &["beta.lan", "beta"]).await.unwrap();
    let failed = async || peer(&a, "beta").await?.destinations[0].problem.clone();
    eventually(failed).await;
    over(&a, "beta", "beta").await;
    a.reaches("beta.lan", &b);
    over(&a, "beta", "beta.lan").await;
}

/// What the Tailscale client says is used to suggest destinations and to
/// explain a failure, and only that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tailnet_suggests_destinations_and_explains_failures() {
    let (a, b) = two().await;
    let tailnet = async || a.client.call::<ep::Tailnet>((), &()).await.unwrap();
    assert_eq!(tailnet().await.state, TailnetState::Missing);
    a.tailscale(r#"{"BackendState":"Stopped","Self":null,"Peer":null}"#);
    assert_eq!(tailnet().await.state, TailnetState::Down);
    let why = stopped(&a, "me@nas.tail1.ts.net").await;
    assert!(why.step == CheckStep::Reach && why.message.contains("tailscale up"), "{why:?}");
    assert!(why.message.contains("No route to host"), "what SSH said stays: {why:?}");
    assert!(!stopped(&a, "nas.lan").await.message.contains("ailscale"));

    let node = |name: &str, os: &str, user: u64, ip: u8, more: &str| {
        format!(
            r#""nodekey:{name}{ip}":{{"HostName":"{name}-host","DNSName":"{name}.tail1.ts.net.","OS":"{os}","UserID":{user},
               "TailscaleIPs":["100.64.0.{ip}","fd7a:115c:a1e0::{ip}"]{more}}}"#
        )
    };
    let nodes = [
        node("nas", "linux", 7, 1, r#","Online":false"#),
        node("beta", "linux", 7, 2, r#","Online":true,"sshHostKeys":["ssh-ed25519 AAAA"]"#),
        node("build", "linux", 9, 3, r#","Online":true,"Tags":["tag:ci"]"#),
        node("phone", "iOS", 7, 4, r#","Online":true"#),
        node("colleague", "linux", 8, 5, r#","Online":true"#),
        node("guest", "linux", 7, 6, r#","Online":true,"ShareeNode":true"#),
        node("se-sto-wg-001.mullvad", "linux", 9, 7, r#","Online":true,"Tags":["tag:mullvad-exit-node"]"#)
            .replace(".mullvad.tail1.ts.net", ".mullvad.ts.net"),
    ];
    let status = |magic: bool| {
        format!(
            r#"{{"BackendState":"Running","Self":{{"HostName":"alpha","UserID":7}},
               "CurrentTailnet":{{"Name":"x","MagicDNSEnabled":{magic}}},"Peer":{{{}}}}}"#,
            nodes.join(",")
        )
    };
    a.tailscale(&status(true));
    let view = tailnet().await;
    assert_eq!(view.state, TailnetState::Up);
    let shown: Vec<_> = view.machines.iter().map(|m| (m.name.as_str(), m.online, m.tailscale_ssh)).collect();
    assert_eq!(shown, [("beta", true, true), ("build", true, false), ("nas", false, false)]);
    assert_eq!(view.machines[0].destination, "beta.tail1.ts.net");
    // By any of its names and addresses.
    let beta = peer(&a, "beta").await.unwrap().id;
    for to in ["beta", "me@beta.tail1.ts.net", "100.64.0.2", "ssh://me@[fd7a:115c:a1e0::2]:22"] {
        reach(&a, "beta", &[to]).await.unwrap();
        let linked: Vec<_> = tailnet().await.machines.into_iter().map(|m| m.peer).collect();
        assert_eq!(linked, [Some(beta.clone()), None, None], "{to}");
    }
    let why = stopped(&a, "me@nas").await;
    assert!(why.message.starts_with("Tailscale says nas is offline"), "{why:?}");
    let why = stopped(&a, "100.64.0.3").await;
    assert!(why.message.contains("build is online"), "{why:?}");
    a.tailscale(&status(false));
    assert_eq!(tailnet().await.machines[0].destination, "100.64.0.2");
    // One that says something else entirely is no worse than none.
    a.tailscale("[]");
    assert_eq!(tailnet().await.state, TailnetState::Down);
    reach(&a, "beta", &["beta"]).await.unwrap();
    connected(&a, &b).await;
}

/// A connection the test speaks itself, on a daemon's peer socket.
struct Raw(tokio::io::BufReader<tokio::net::UnixStream>);

impl Raw {
    async fn to(m: &DaemonMachine) -> Self {
        let socket = m.client.socket().with_file_name("peer.sock");
        Self(tokio::io::BufReader::new(tokio::net::UnixStream::connect(socket).await.unwrap()))
    }

    async fn say(&mut self, message: serde_json::Value) {
        use tokio::io::AsyncWriteExt;
        self.0.write_all(format!("{message}\n").as_bytes()).await.unwrap();
    }

    /// The next message; `None` once the daemon hung up.
    async fn hear(&mut self) -> Option<serde_json::Value> {
        use tokio::io::AsyncBufReadExt;
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_secs(20), self.0.read_line(&mut line)).await.expect("an answer");
        (read.unwrap_or(0) > 0).then(|| serde_json::from_str(&line).unwrap())
    }

    /// Says `hello`, then the link's key; returns what it is answered.
    async fn greet(&mut self, hello: serde_json::Value, key: &str) -> serde_json::Value {
        self.say(hello).await;
        let answer = self.hear().await.unwrap();
        if answer["verdict"]["verdict"] != "prove" {
            return answer;
        }
        self.say(serde_json::json!({ "key": key })).await;
        self.hear().await.unwrap()
    }

    async fn hear_type(&mut self, kind: &str) -> serde_json::Value {
        loop {
            let message = self.hear().await.unwrap_or_else(|| panic!("hung up before a {kind}"));
            if message["type"] == kind {
                return message;
            }
        }
    }

    /// A session as `peer`, which is stopped, with the key of its link to `m`.
    async fn as_peer(peer: &DaemonMachine, m: &DaemonMachine) -> Self {
        let read = |file: &str| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(peer.home.config_dir().join(file)).unwrap()).unwrap()
        };
        let links = read("peers.json");
        let link = links.as_array().unwrap().iter().find(|link| link["name"] == m.id.as_str()).unwrap();
        let hello = hello(read("machine-identity.json")["id"].as_str().unwrap(), &peer.id, "connect");
        let key = link["key"].as_str().unwrap();
        // Refused until `m` notices that the session `peer` had has ended.
        eventually(|| async {
            let mut raw = Self::to(m).await;
            (raw.greet(hello.clone(), key).await["verdict"]["verdict"] == "connected").then_some(raw)
        })
        .await
    }
}

fn hello(id: &str, name: &str, purpose: &str) -> serde_json::Value {
    serde_json::json!({ "sk1ll_peer": 1, "version": "test", "machine": { "id": id, "name": name },
        "roots": [], "purpose": purpose, "nonce": "n" })
}

/// What a peer can ask for ends at the shared branch: no other object, no
/// Draft, no command. Strangers and other versions get no session at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_gets_nothing_but_the_shared_history() {
    let (a, mut b) = two().await;
    let stranger = "00112233445566778899aabbccddeeff";
    let mut future = hello(stranger, "x", "connect");
    future["sk1ll_peer"] = 99.into();
    for (hello, reason) in [
        (future, "incompatible"),
        (hello(stranger, "x", "connect"), "not_linked"),
        (hello("../../etc", "x", "pair"), "not_linked"),
        // It would be shown in a terminal before anybody agreed.
        (hello(stranger, "x\u{1b}[2J", "pair"), "not_linked"),
    ] {
        let mut raw = Raw::to(&a).await;
        assert_eq!(raw.greet(hello, "k").await["verdict"]["reason"], reason);
        assert_eq!(raw.hear().await, None);
    }
    // One that knows a link's Machine, but not its key.
    let b_id = a.client.call::<ep::Peers>((), &()).await.unwrap().peers[0].id.clone();
    a.cut("beta");
    b.stop();
    let mut raw = Raw::to(&a).await;
    assert_eq!(raw.greet(hello(&b_id, "beta", "connect"), "guess").await["verdict"]["reason"], "not_linked");

    // More than a connection nobody reads takes in, also compressed.
    let mut n = 1u64;
    let mut next = || {
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        format!("{n:016x}\n")
    };
    a.write_repo("personal/x/data.txt", &(0..200_000).map(|_| next()).collect::<String>());
    a.commit_all().await;
    a.write_repo("personal/x/SKILL.md", "a private draft\n");
    git(&a.repo(), &["branch", "private"]);
    let tree = git(&a.repo(), &["rev-parse", "HEAD^{tree}"]);
    let private = git(&a.repo(), &["commit-tree", &tree, "-m", "not on the branch"]);
    git(&a.repo(), &["update-ref", "refs/heads/private", &private]);
    let draft = git(&a.repo(), &["hash-object", "-w", "personal/x/SKILL.md"]);
    let mut raw = Raw::as_peer(&b, &a).await;
    raw.hear_type("state").await;
    for tip in [private.as_str(), draft.as_str(), "refs/heads/private", "--output=/tmp/x"] {
        raw.say(serde_json::json!({ "type": "want", "tip": tip, "have": [] })).await;
        assert_eq!(raw.hear_type("gone").await["tip"], tip);
    }
    raw.say(serde_json::json!({ "type": "want", "tip": a.head(), "have": [] })).await;
    assert_eq!(raw.hear_type("bundle").await["tip"], a.head());
    // Asking again and again without taking anything fills no disk.
    for _ in 0..8 {
        raw.say(serde_json::json!({ "type": "want", "tip": a.head(), "have": [] })).await;
    }
    eventually(|| async { a.log().contains("asks for more history than it takes").then_some(()) }).await;
    drop(raw);
    // Anything else ends the session.
    let mut raw = eventually(|| async {
        let away = peer(&a, "beta").await?.link == LinkState::Offline;
        if away { Some(Raw::as_peer(&b, &a).await) } else { None }
    })
    .await;
    raw.say(serde_json::json!({ "type": "run", "command": "id" })).await;
    while raw.hear().await.is_some() {}
    assert_eq!(std::fs::read_to_string(a.repo().join("personal/x/SKILL.md")).unwrap(), "a private draft\n");
}

/// Another Machine's Assignment is changed there, by its own Engine, only
/// where its user allowed it, and only against the revision that was seen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_machines_assignment_changes_only_with_its_leave_and_against_its_revision() {
    let (desktop, laptop) = two().await;
    let seen = async |allowed: bool| {
        eventually(|| async {
            peer(&desktop, "beta").await.filter(|p| p.assignment.is_some() && p.manageable == allowed)
        })
        .await
    };
    let before = seen(false).await.assignment.unwrap();
    let refused =
        desktop.client.call::<ep::SetPeerAssignment>("beta", &toggle("x", false, before.revision)).await.unwrap_err();
    assert_eq!(refused.status, Some(400));
    assert!(refused.message.contains("sk1ll peer allow alpha"), "{refused}");

    laptop.client.call::<ep::LetPeerManage>("alpha", &LetPeerManage { allow: true }).await.unwrap();
    let seen_now = seen(true).await.assignment.unwrap();
    let heads = (desktop.head(), laptop.head());
    let off = toggle("x", false, seen_now.revision);
    let update = desktop.client.call::<ep::SetPeerAssignment>("beta", &off).await.unwrap();
    assert!(!update.assignment.skill_enabled(HARNESS, Some(&skill_id("x")), &Default::default()));
    assert_eq!(laptop.harness_skill("x"), None);
    assert!(desktop.harness_skill("x").is_some(), "the other Machine's own is its own");
    assert_eq!((desktop.head(), laptop.head()), heads, "no commit");
    assert_eq!(laptop.client.assignment().await.unwrap().revision, update.revision);

    // The laptop's user was faster: the change made from an old view is refused.
    let mine = laptop.client.set_assignment(&toggle("x", true, update.revision)).await.unwrap();
    // Its history says who changed what; the desktop's has nothing of it.
    let history = laptop.client.call::<ep::AssignmentHistory>(&Default::default(), &()).await.unwrap().changes;
    assert_eq!((history[0].revision, &history[0].origin), (mine.revision, &Some(AssignmentOrigin::Local)));
    let Some(AssignmentOrigin::Peer { machine }) = &history[1].origin else { panic!("{history:?}") };
    assert_eq!((history[1].revision, machine.name.as_str()), (update.revision, "alpha"));
    let own = desktop.client.call::<ep::AssignmentHistory>(&Default::default(), &()).await.unwrap().changes;
    assert_eq!(own.len(), 1, "{own:?}");
    let stale = toggle("x", false, update.revision);
    let error = desktop.client.call::<ep::SetPeerAssignment>("beta", &stale).await.unwrap_err();
    assert_eq!(error.status, Some(409), "{error}");
    assert!(laptop.harness_skill("x").is_some());
    let fresh =
        eventually(async || peer(&desktop, "beta").await?.assignment.filter(|a| a.revision == mine.revision)).await;
    assert_eq!(fresh.assignment, mine.assignment);
    // A write without a revision is no write.
    let blind = AssignmentChanges { expected: None, ..stale };
    assert_eq!(desktop.client.call::<ep::SetPeerAssignment>("beta", &blind).await.unwrap_err().status, Some(400));

    // Copied by Item ID, defaults and items nobody has included: `x`, which
    // follows the default on both, follows the copied one.
    let own = desktop.client.assignment().await.unwrap();
    let absent = {
        let off = toggle("x", false, own.revision).changes.remove(0);
        let default = ToggleChange { kind: ToggleKind::NewSkillsDefault, item_id: None, name: None, ..off.clone() };
        let inherit = ToggleChange { enabled: None, ..off.clone() };
        let absent = ToggleChange { item_id: Some("absent-id".parse().unwrap()), ..off };
        AssignmentChanges { changes: vec![default, inherit, absent], ..Default::default() }
    };
    let mut inherit = toggle("x", true, mine.revision);
    inherit.changes[0].enabled = None;
    let mine = laptop.client.set_assignment(&inherit).await.unwrap();
    eventually(async || peer(&desktop, "beta").await?.assignment.filter(|a| a.revision == mine.revision)).await;
    assert!(laptop.harness_skill("x").is_some());
    desktop.client.set_assignment(&absent).await.unwrap();
    let harness = |machine: Option<&str>| HarnessOf { machine: machine.map(Into::into), harness: HARNESS.into() };
    let copy = CopyAssignmentRequest {
        from: harness(None),
        to: harness(Some("beta")),
        expected: Expected { revision: mine.revision },
    };
    let copied = desktop.client.call::<ep::CopyAssignment>((), &copy).await.unwrap();
    let here = desktop.client.assignment().await.unwrap().assignment;
    assert_eq!(copied.assignment.harness(HARNESS), here.harness(HARNESS));
    assert_eq!(laptop.harness_skill("x"), None);

    // Leave withdrawn, then away.
    laptop.client.call::<ep::LetPeerManage>("alpha", &LetPeerManage { allow: false }).await.unwrap();
    seen(false).await;
    let change = toggle("x", true, copied.revision);
    assert_eq!(desktop.client.call::<ep::SetPeerAssignment>("beta", &change).await.unwrap_err().status, Some(400));
    laptop.client.call::<ep::LetPeerManage>("alpha", &LetPeerManage { allow: true }).await.unwrap();
    seen(true).await;
    desktop.cut("beta");
    eventually(|| async { (peer(&desktop, "beta").await?.link == LinkState::Offline).then_some(()) }).await;
    assert_eq!(desktop.client.call::<ep::SetPeerAssignment>("beta", &change).await.unwrap_err().status, Some(503));
    desktop.reaches("beta", &laptop);
    connected(&desktop, &laptop).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(laptop.client.assignment().await.unwrap().revision, copied.revision, "nothing was queued");
}

/// What a collection holds travels with the repo; where it is on is each
/// Machine's own, and is changed on another only if it knows collections.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn collections_are_shared_and_set_only_on_a_machine_that_knows_them() {
    let (a, mut b) = two().await;
    b.client.call::<ep::LetPeerManage>("alpha", &LetPeerManage { allow: true }).await.unwrap();
    let new = CreateCollection { name: "Docs".into(), description: None, items: vec![ItemRef::Skill("x".into())] };
    let docs = a.client.call::<ep::CreateCollection>((), &new).await.unwrap();
    let commit = a.commit_all().await.sha;
    applied(&b, &commit).await;
    let there = eventually(|| async {
        let peer = peer(&a, "beta").await.filter(|p| p.manageable)?;
        let known = peer.report.as_ref()?.collections.clone()?;
        known.iter().any(|c| c.id == docs.id && c.name == "Docs").then_some(peer)
    })
    .await;
    let off = |revision| {
        let change = ToggleChange {
            harness: HARNESS.into(),
            kind: ToggleKind::Collection,
            item_id: Some(docs.id.clone()),
            name: None,
            enabled: Some(false),
        };
        AssignmentChanges { changes: vec![change], expected: Some(Expected { revision }), ..Default::default() }
    };
    let revision = there.assignment.unwrap().revision;
    let set = a.client.call::<ep::SetPeerAssignment>("beta", &off(revision)).await.unwrap();
    assert_eq!(b.harness_skill("x"), None);
    assert!(a.harness_skill("x").is_some(), "on here as before");

    // A copy from there brings the setting.
    eventually(|| async { (peer(&a, "beta").await?.assignment?.revision == set.revision).then_some(()) }).await;
    let harness = |machine: Option<&str>| HarnessOf { machine: machine.map(Into::into), harness: HARNESS.into() };
    let here = a.client.assignment().await.unwrap().revision;
    let copy = |from, to, revision| CopyAssignmentRequest {
        from: harness(from),
        to: harness(to),
        expected: Expected { revision },
    };
    let copied = a.client.call::<ep::CopyAssignment>((), &copy(Some("beta"), None, here)).await.unwrap();
    assert_eq!(copied.assignment.harness(HARNESS).collections.get(&docs.id), Some(&false));
    assert_eq!(a.harness_skill("x"), None);

    // An older sk1ll's report has no collections: neither a change of one
    // nor a copy with one is sent to it; anything else is.
    a.cut("beta");
    b.stop();
    let mut raw = Raw::as_peer(&b, &a).await;
    let mut state = raw.hear_type("state").await;
    state["machine"] = serde_json::json!({ "id": "ignored", "name": "beta" });
    state["may_manage"] = true.into();
    state["report"].as_object_mut().unwrap().remove("collections").expect("this one reports them");
    raw.say(state).await;
    let old =
        async || peer(&a, "beta").await.filter(|p| p.manageable && p.report.as_ref().unwrap().collections.is_none());
    let revision = eventually(old).await.assignment.unwrap().revision;
    for refused in [
        a.client.call::<ep::SetPeerAssignment>("beta", &off(revision)).await,
        a.client.call::<ep::CopyAssignment>((), &copy(None, Some("beta"), revision)).await,
    ] {
        let error = refused.unwrap_err();
        assert!(error.status == Some(400) && error.message.contains("beta reports no collections"), "{error}");
    }
    let client = a.client.clone();
    let write =
        tokio::spawn(async move { client.call::<ep::SetPeerAssignment>("beta", &toggle("x", false, revision)).await });
    assert_eq!(raw.hear_type("set").await["changes"]["changes"][0]["kind"], "skill", "the first one sent");
    drop(raw);
    write.await.unwrap().unwrap_err();
}

/// A connection that ends between the change and its answer: the user is
/// told the outcome isn't known, and it isn't sent again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_whose_answer_never_came_is_reported_as_unknown_and_not_repeated() {
    let (a, mut b) = two().await;
    a.cut("beta");
    b.stop();
    let mut raw = Raw::as_peer(&b, &a).await;
    let mut state = raw.hear_type("state").await;
    state["machine"] = serde_json::json!({ "id": "ignored", "name": "beta" });
    state["may_manage"] = true.into();
    raw.say(state).await;
    let revision = eventually(async || peer(&a, "beta").await.filter(|p| p.manageable)?.assignment).await.revision;
    let client = a.client.clone();
    let write =
        tokio::spawn(async move { client.call::<ep::SetPeerAssignment>("beta", &toggle("x", false, revision)).await });
    assert_eq!(raw.hear_type("set").await["changes"]["expected"]["revision"], revision);
    drop(raw);
    let error = write.await.unwrap().unwrap_err();
    assert_eq!(error.status, Some(503));
    assert!(error.message.contains("may or may not have been made"), "{error}");
    let mut raw = Raw::as_peer(&b, &a).await;
    raw.hear_type("state").await;
    let more = tokio::time::timeout(Duration::from_secs(1), raw.hear_type("set")).await;
    assert!(more.is_err(), "the change was sent again");
}

/// A commit no Machine here can use, as it writes files through a filter
/// driver, stops this one only until a later commit takes that back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_later_commit_gets_a_machine_past_one_it_cannot_use() {
    let (a, b) = two().await;
    let before = b.head();
    // Not through the daemon, which refuses to make such a commit.
    let commit = |files: &[(&str, &str)]| {
        for (file, text) in files {
            a.write_repo(file, text);
        }
        git(&a.repo(), &["add", "-A"]);
        git(&a.repo(), &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "by hand"]);
        a.head()
    };
    let bad = commit(&[(".gitattributes", "*.md filter=lfs\n"), ("personal/x/SKILL.md", "x v2\n")]);
    a.client.sync(&Default::default()).await.unwrap();
    let stopped = eventually(|| async { b.status().await.stopped }).await;
    assert_eq!((stopped.commit, b.head()), (bad, before));
    let good = commit(&[(".gitattributes", "# none\n"), ("personal/x/SKILL.md", "x v3\n")]);
    a.client.sync(&Default::default()).await.unwrap();
    applied(&b, &good).await;
    assert_eq!(b.status().await.stopped, None);
}

/// A repo with SHA-256 commit ids reaches a Machine without one as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_machine_gets_a_sha256_repo() {
    let mut a = machine("alpha").with_env("GIT_DEFAULT_HASH", "sha256");
    a.start().await;
    a.client.init().await.unwrap();
    a.write_repo("personal/x/SKILL.md", "x v1\n");
    let first = a.commit_all().await.sha;
    assert_eq!(first.len(), 64);
    let mut b = machine("beta");
    b.start().await;
    link(&a, &b).await;
    applied(&b, &first).await;
}

// ---------------------------------------------------------------------------
// The Git backup

/// A backup restores committed content on a new Machine, and nothing of it
/// reaches a Harness before the user confirmed them. An empty one starts a
/// new repo.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clone_of_the_backup_restores_committed_content_after_a_review() {
    let (a, first) = with_repo("alpha").await;
    let bare = a.home.path().join("backup.git");
    sk1ll_testkit::git::init_bare(&bare);
    let url = bare.to_str().unwrap().to_string();
    let backup = a.client.call::<ep::ChangeBackup>((), &BackupChange::Set { url: url.clone() }).await.unwrap().unwrap();
    assert_eq!((backup.state, backup.confirmed), (BackupState::Pending, None));
    assert!(a.client.push().await.unwrap().pushed);
    a.write_repo("personal/private/SKILL.md", "never committed\n");

    let mut b = machine("beta");
    b.start().await;
    // The daemon's working directory is none of the user's.
    for relative in ["./backup.git", "../backup.git", "backup.git", "~someone/backup.git", ""] {
        let error = b.client.call::<ep::Clone>((), &CloneRequest { url: relative.into() }).await.unwrap_err();
        assert_eq!(error.status, Some(400), "{relative}: {error}");
        assert!(error.message.contains("neither a URL nor a full path"), "{relative}: {error}");
    }
    assert!(!b.repo().exists());
    b.client.call::<ep::Clone>((), &CloneRequest { url: url.clone() }).await.unwrap();
    let s = b.status().await;
    assert_eq!((s.report.baseline.as_deref(), s.review_harnesses), (Some(first.as_str()), true));
    assert_eq!(s.backup.unwrap().confirmed.unwrap().commit, first);
    assert_eq!(b.harness_skill("x"), None);
    b.client.call::<ep::ConfirmHarnesses>((), &()).await.unwrap();
    assert_eq!(b.harness_skill("x").as_deref(), Some("x v1\n"));
    assert!(!b.repo().join("personal/private").exists(), "a Draft is in no backup");
    assert!(b.client.call::<ep::Clone>((), &CloneRequest { url }).await.is_err(), "never over a repo");

    let mut c = machine("gamma");
    let empty = c.home.path().join("empty.git");
    sk1ll_testkit::git::init_bare(&empty);
    c.start().await;
    c.client.call::<ep::Clone>((), &CloneRequest { url: "~/empty.git".into() }).await.unwrap();
    let s = c.status().await;
    assert_eq!((s.review_harnesses, s.backup.unwrap().url.as_str()), (false, empty.to_str().unwrap()));
    c.write_repo("personal/x/SKILL.md", "x\n");
    c.commit_all().await;
    assert!(c.client.push().await.unwrap().pushed);
    // It isn't ours: seen, and neither pushed to nor pulled.
    let theirs = BackupChange::Set { url: empty.to_str().unwrap().into() };
    let other = a.client.call::<ep::ChangeBackup>((), &theirs).await.unwrap().unwrap();
    assert_eq!(other.state, BackupState::Unrelated);
    a.client.push().await.unwrap_err();
    assert_eq!(a.head(), first);
}

/// Automatic backup pushes each commit; while the backup is away commits go
/// on, and it catches up later, also after a restart. A push it rejects
/// waits for the user.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn automatic_backup_catches_up_and_never_rewrites() {
    let (mut a, _) = with_repo("alpha").await;
    let bare = a.home.path().join("backup.git");
    let away = a.home.path().join("away.git");
    sk1ll_testkit::git::init_bare(&bare);
    a.client.call::<ep::ChangeBackup>((), &BackupChange::Set { url: bare.to_str().unwrap().into() }).await.unwrap();
    assert!(git(&bare, &["for-each-ref"]).is_empty(), "off until it is asked for");
    a.client.call::<ep::ChangeBackup>((), &BackupChange::Automatic { enabled: true }).await.unwrap();
    let backed_up = async |a: &DaemonMachine| {
        eventually(|| async {
            let backup = a.status().await.backup?;
            (backup.state == BackupState::Current && backup.confirmed?.commit == a.head()).then_some(())
        })
        .await;
        assert_eq!(git(&bare, &["rev-parse", "main"]), a.head());
    };
    backed_up(&a).await;

    std::fs::rename(&bare, &away).unwrap();
    a.write_repo("personal/x/SKILL.md", "x v2\n");
    let commit = a.commit(&["x"]).await.sha;
    a.write_repo("personal/x/SKILL.md", "a draft\n");
    eventually(|| async { a.status().await.backup?.error }).await;
    let failed = "backup_failed Unreachable";
    eventually(|| async { (activity(&a).await.last()? == failed).then_some(()) }).await;
    assert_eq!(a.head(), commit);
    a.stop();
    a.start().await;
    assert_eq!(a.status().await.backup.unwrap().state, BackupState::Pending);
    std::fs::rename(&away, &bare).unwrap();
    backed_up(&a).await;
    assert_eq!(std::fs::read_to_string(a.repo().join("personal/x/SKILL.md")).unwrap(), "a draft\n");

    // Someone else pushed first.
    let clone = a.home.path().join("clone");
    git(a.home.path(), &["clone", "--quiet", bare.to_str().unwrap(), clone.to_str().unwrap()]);
    sk1ll_testkit::write(&clone.join("notes"), "theirs");
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "--quiet", "-m", "theirs"]);
    git(&clone, &["push", "--quiet"]);
    let theirs = git(&clone, &["rev-parse", "HEAD"]);
    let ours = a.commit(&["x"]).await.sha;
    let backup = eventually(|| async { a.status().await.backup.filter(|b| b.state == BackupState::Diverged) }).await;
    assert_eq!(backup.confirmed.unwrap().commit, commit);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!((a.head(), git(&bare, &["rev-parse", "main"])), (ours, theirs));
    assert_eq!(a.status().await.divergences[0].source, Source::Backup);
    // It tried many times, also after the restart, and each change is recorded once.
    let backups: Vec<_> = activity(&a).await.into_iter().filter(|line| line.starts_with("backup")).collect();
    assert_eq!(backups, ["backup_succeeded", failed, "backup_succeeded", "backup_failed OutOfStep"]);
}

/// What `m` recorded, oldest first, in one line each.
async fn activity(m: &DaemonMachine) -> Vec<String> {
    let page = m.client.call::<ep::Activity>(&Default::default(), &()).await.unwrap();
    let line = |e: &sk1ll_daemon::local_api::ActivityEntry| {
        let mut line = e.action.name().to_string();
        for item in &e.items {
            line += &format!(" {}", item.item);
        }
        if let Some(machine) = &e.machine {
            line += &format!(" @{}", machine.name);
        }
        if let Some(failure) = &e.failure {
            line += &format!(" {failure:?}");
        }
        line
    };
    page.entries.iter().rev().map(line).collect()
}

/// Each Machine records what happened to it: the link, the commits it got
/// and what the other one's user changed here. Neither tells the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_machine_records_its_side_of_a_link() {
    let (a, b) = two().await;
    a.write_repo("personal/y/SKILL.md", "y\n");
    let commit = a.commit(&["y"]).await.sha;
    applied(&b, &commit).await;
    let on_a = b.client.call::<ep::Peers>((), &()).await.unwrap().peers[0].id.clone();
    b.client.call::<ep::LetPeerManage>(&on_a, &LetPeerManage { allow: true }).await.unwrap();
    eventually(|| async { peer(&a, "beta").await.filter(|p| p.manageable) }).await;
    let on_b = peer(&a, "beta").await.unwrap();
    let revision = b.client.assignment().await.unwrap().revision;
    a.client.call::<ep::SetPeerAssignment>(&on_b.id, &toggle("x", false, revision)).await.unwrap();
    // A reconnect is no new link.
    a.cut("beta");
    a.reaches("beta", &b);
    connected(&a, &b).await;
    b.client.call::<ep::RemovePeer>(&on_a, &()).await.unwrap();
    becomes(&a, "beta", LinkState::Removed).await;
    a.client.call::<ep::RemovePeer>(&on_b.id, &()).await.unwrap();
    assert_eq!(
        activity(&a).await,
        ["commit_created skill:x", "link_added @beta", "commit_created skill:y", "link_removed @beta"]
    );
    assert_eq!(
        activity(&b).await,
        [
            "link_added @alpha",
            "commits_received skill:x manifest other:file @alpha",
            "commits_received skill:y @alpha",
            "assignment_changed skill:x @alpha",
            "link_removed @alpha"
        ]
    );
}

// ---------------------------------------------------------------------------
// Direct connections

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Has `m` take direct connections at `address`, or none; returns what it says of that.
async fn listen(m: &DaemonMachine, address: Option<&str>) -> Result<Option<PeerListener>, Option<u16>> {
    let request = ListenForPeers { address: address.map(String::from) };
    let view = m.client.call::<ep::ListenForPeers>((), &request).await.map_err(|e| e.status)?;
    Ok(view.listener)
}

/// Has `m` listen on a port of this host; returns the destination that leads there.
async fn listens(m: &DaemonMachine) -> (String, String) {
    let address = format!("127.0.0.1:{}", free_port());
    let listener = listen(m, Some(&address)).await.unwrap().unwrap();
    assert_eq!(listener, PeerListener { address: address.clone(), problem: None });
    (format!("sk1ll://{address}"), address)
}

/// The key of `m`'s only link, and the identity of `m`.
fn secrets(m: &DaemonMachine) -> (String, String) {
    let read = |file: &str| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(m.home.config_dir().join(file)).unwrap()).unwrap()
    };
    let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
    (text(&read("peers.json")[0]["key"]), text(&read("machine-identity.json")["id"]))
}

/// A linked Machine is connected to without SSH where it listens, for as
/// long as it does; SSH takes over when it can't be, and gives way again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_linked_machine_is_reached_without_ssh_while_it_listens() {
    let (a, mut b) = two().await;
    assert_eq!(b.client.call::<ep::Peers>((), &()).await.unwrap().listener, None, "nothing listens by itself");
    let (direct, address) = listens(&b).await;
    assert!(found(&a, &direct).await.linked);
    let add = AddPeerRequest { destination: direct.clone(), machine: peer(&a, "beta").await.unwrap().id };
    a.client.call::<ep::AddPeer>((), &add).await.unwrap();
    // Preferred without being told to: otherwise SSH would stay in use.
    over(&a, "beta", &direct).await;
    eventually(|| async { b.log().contains("connected to alpha").then_some(()) }).await;

    // No SSH any more, and more than a frame or a socket's buffer holds.
    a.cut("beta");
    let mut n = 1u64;
    let mut next = || {
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        format!("{n:016x}\n")
    };
    a.write_repo("personal/x/data.txt", &(0..100_000).map(|_| next()).collect::<String>());
    let commit = a.commit_all().await.sha;
    applied(&b, &commit).await;
    b.write_repo("personal/y/SKILL.md", "y from beta\n");
    let commit = b.commit(&["y"]).await.sha;
    applied(&a, &commit).await;
    over(&a, "beta", &direct).await;

    // It listens again after a restart.
    b.stop();
    becomes(&a, "beta", LinkState::Offline).await;
    b.start().await;
    over(&a, "beta", &direct).await;
    connected(&a, &b).await;

    // Turned off, connections that are up end too, and SSH is the way in.
    a.reaches("beta", &b);
    assert_eq!(listen(&b, None).await, Ok(None));
    over(&a, "beta", "beta").await;
    let problem = peer(&a, "beta").await.unwrap().destinations[0].problem.clone().unwrap();
    assert_eq!((problem.step, problem.lasting), (CheckStep::Reach, false), "{problem:?}");
    assert!(problem.message.contains("sk1ll peer listen"), "{problem:?}");
    listen(&b, Some(&address)).await.unwrap();
    found(&a, &direct).await;
    over(&a, "beta", &direct).await;

    // An address that isn't this Machine's is said to be a problem, and kept for when it is.
    let elsewhere = listen(&b, Some("192.0.2.1")).await.unwrap().unwrap();
    assert_eq!(elsewhere.address, "192.0.2.1:47600");
    assert!(elsewhere.problem.unwrap().contains("can't listen on"));
    for bad in ["beta.lan", "127.0.0.1:0", "127.0.0.1:x", ""] {
        assert_eq!(listen(&b, Some(bad)).await, Err(Some(400)), "{bad}");
    }
}

/// Linking takes SSH, and what a direct destination leads to has to know the
/// link: another Machine doesn't, nor one that ended it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_destination_is_only_for_the_machine_that_is_linked() {
    let (a, b) = two().await;
    let (direct, _) = listens(&b).await;
    let mut c = machine("gamma");
    c.start().await;
    let (elsewhere, _) = listens(&c).await;
    // Neither a Machine with no link nor one with another gets an answer.
    for (from, to) in [(&c, &direct), (&a, &elsewhere)] {
        let problem = stopped(from, to).await;
        assert_eq!((problem.step, problem.lasting), (CheckStep::Login, true), "{problem:?}");
        assert!(problem.message.contains("Linking takes an SSH destination"), "{problem:?}");
        assert!(!check(from, to).await.offers_key);
    }
    let add = AddPeerRequest { destination: direct.clone(), machine: "beta".into() };
    assert_eq!(c.client.call::<ep::AddPeer>((), &add).await.unwrap_err().status, Some(503));
    let bad = ["sk1ll://", "sk1ll://me@beta", "sk1ll://beta:0", "sk1ll://beta:x", "sk1ll://::1", "sk1ll://beta/x"];
    for bad in bad {
        assert_eq!(reach(&a, "beta", &[bad]).await.unwrap_err(), Some(400), "{bad}");
    }
    let key = SetUpKeyRequest { destination: direct.clone(), answers: Vec::new(), machine: None };
    assert_eq!(a.client.call::<ep::SetUpKey>((), &key).await.unwrap_err().status, Some(400));

    // One that leads elsewhere by now: SSH is used, and that is said.
    reach(&a, "beta", &[&elsewhere, "beta"]).await.unwrap();
    over(&a, "beta", "beta").await;
    let problem = eventually(|| async { peer(&a, "beta").await?.destinations[0].problem.clone() }).await;
    assert!(problem.step == CheckStep::Login && problem.message.contains("doesn't know this link"), "{problem:?}");

    // Ended there: that can't be told directly, but is over SSH.
    reach(&a, "beta", &[&direct]).await.unwrap();
    over(&a, "beta", &direct).await;
    b.client.call::<ep::RemovePeer>("alpha", &()).await.unwrap();
    let out = eventually(|| async { peer(&a, "beta").await?.problem }).await;
    assert_eq!(out.step, CheckStep::Login, "{out:?}");
    assert_eq!(peer(&a, "beta").await.unwrap().link, LinkState::Offline);
    reach(&a, "beta", &[&direct, "beta"]).await.unwrap();
    becomes(&a, "beta", LinkState::Removed).await;

    // Asked anew, over SSH only until its user agreed; then directly.
    assert_eq!(reach(&a, "beta", &[&direct]).await.unwrap_err(), Some(400));
    let code = ask(&a, "beta").await;
    assert_eq!(peer(&a, "beta").await.unwrap().destinations[0].destination, direct);
    answer(&b, &asked(&b, &code).await, true).await.unwrap();
    over(&a, "beta", &direct).await;
}

/// The other end of a direct connection, as the protocol describes it.
struct RawDirect {
    tcp: tokio::net::TcpStream,
    noise: snow::StatelessTransportState,
    sent: u64,
    heard: u64,
}

impl RawDirect {
    async fn to(address: &str, link_key: &str) -> Self {
        use sha2::Digest;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let key: [u8; 32] = sha2::Sha256::digest(format!("sk1ll direct\0{link_key}")).into();
        let builder = snow::Builder::new("Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s".parse().unwrap());
        let builder = builder.prologue(b"sk1ll direct 1").unwrap().psk(0, &key).unwrap();
        let mut noise = builder.build_initiator().unwrap();
        let mut tcp = tokio::net::TcpStream::connect(address).await.unwrap();
        let mut message = [0; 48];
        assert_eq!(noise.write_message(&[], &mut message).unwrap(), 48);
        tcp.write_all(&message).await.unwrap();
        tcp.read_exact(&mut message).await.unwrap();
        noise.read_message(&message, &mut [0; 48]).unwrap();
        Self { tcp, noise: noise.into_stateless_transport_mode().unwrap(), sent: 0, heard: 0 }
    }

    async fn say(&mut self, message: &serde_json::Value) {
        use tokio::io::AsyncWriteExt;
        let text = format!("{message}\n");
        let mut sealed = vec![0; text.len() + 16];
        self.noise.write_message(self.sent, text.as_bytes(), &mut sealed).unwrap();
        self.sent += 1;
        self.tcp.write_all(&u16::try_from(sealed.len()).unwrap().to_be_bytes()).await.unwrap();
        self.tcp.write_all(&sealed).await.unwrap();
    }

    /// The next message, which has to fit a frame.
    async fn hear(&mut self) -> serde_json::Value {
        use tokio::io::AsyncReadExt;
        let mut sealed = vec![0; self.tcp.read_u16().await.unwrap().into()];
        self.tcp.read_exact(&mut sealed).await.unwrap();
        let mut text = vec![0; sealed.len()];
        let size = self.noise.read_message(self.heard, &sealed, &mut text).unwrap();
        self.heard += 1;
        serde_json::from_slice(&text[..size]).unwrap()
    }
}

/// What the network sees and can do: nothing in the clear, no answer without
/// a link's key, no second use of a recording, no change of what is sent. And
/// a linked Machine gets in as itself only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_connection_gives_nothing_to_anyone_but_its_link() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (a, mut b) = two().await;
    let (_, address) = listens(&a).await;
    let all = async |mut tcp: tokio::net::TcpStream| {
        let mut heard = Vec::new();
        let read = tokio::time::timeout(Duration::from_secs(20), tcp.read_to_end(&mut heard));
        let _ = read.await.expect("hung up");
        heard
    };
    for said in [vec![0u8; 48], b"GET / HTTP/1.1\r\nHost: alpha\r\nUser-Agent: somebody\r\n\r\n".to_vec()] {
        let mut tcp = tokio::net::TcpStream::connect(&address).await.unwrap();
        tcp.write_all(&said).await.unwrap();
        assert_eq!(all(tcp).await, b"");
    }

    // A tap between the two, which notes what beta sends and can spoil it.
    let tap = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tapped = format!("sk1ll://{}", tap.local_addr().unwrap());
    let taken = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
    let spoil = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (notes, spoils, to) = (taken.clone(), spoil.clone(), address.clone());
    tokio::spawn(async move {
        loop {
            let (from, _) = tap.accept().await.unwrap();
            let Ok(there) = tokio::net::TcpStream::connect(&to).await else { continue };
            let ((mut from_b, mut to_b), (mut from_a, mut to_a)) = (from.into_split(), there.into_split());
            tokio::spawn(async move { tokio::io::copy(&mut from_a, &mut to_b).await });
            let (notes, spoils) = (notes.clone(), spoils.clone());
            let nth = {
                let mut notes = notes.lock().unwrap();
                notes.push(Vec::new());
                notes.len() - 1
            };
            tokio::spawn(async move {
                let mut buffer = [0; 4096];
                while let Ok(size @ 1..) = from_b.read(&mut buffer).await {
                    notes.lock().unwrap()[nth].extend_from_slice(&buffer[..size]);
                    if spoils.swap(false, std::sync::atomic::Ordering::SeqCst) {
                        buffer[size - 1] ^= 1;
                    }
                    if to_a.write_all(&buffer[..size]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    a.cut("beta");
    reach(&b, "alpha", &[&tapped]).await.unwrap();
    over(&b, "alpha", &tapped).await;
    b.write_repo("personal/y/SKILL.md", "y from beta\n");
    let commit = b.commit(&["y"]).await.sha;
    applied(&a, &commit).await;
    let recorded = taken.lock().unwrap().last().unwrap().clone();
    let (key, b_id) = secrets(&b);
    for secret in ["sk1ll", "beta", "alpha", &key, &b_id, &commit] {
        assert!(!recorded.windows(secret.len()).any(|part| part == secret.as_bytes()), "{secret} in the clear");
    }
    // One changed bit ends the connection; the next one is fine.
    let before = taken.lock().unwrap().len();
    spoil.store(true, std::sync::atomic::Ordering::SeqCst);
    b.write_repo("personal/y/SKILL.md", "y again\n");
    let commit = b.commit(&["y"]).await.sha;
    applied(&a, &commit).await;
    assert!(taken.lock().unwrap().len() > before, "it connected anew");

    // The recording gets the answer to its first message, and no more.
    b.stop();
    becomes(&a, "beta", LinkState::Offline).await;
    let mut tcp = tokio::net::TcpStream::connect(&address).await.unwrap();
    let _ = tcp.write_all(&recorded).await;
    assert!(all(tcp).await.len() <= 48);
    assert_eq!(peer(&a, "beta").await.unwrap().link, LinkState::Offline);

    // With the link's key, but as somebody else, or to be linked as one.
    let stranger = "00112233445566778899aabbccddeeff";
    for purpose in ["connect", "pair"] {
        let mut raw = RawDirect::to(&address, &key).await;
        raw.say(&hello(stranger, "x", purpose)).await;
        assert_eq!(raw.hear().await["verdict"]["reason"], "not_linked", "{purpose}");
    }
    // As itself, but with a key for a new link.
    let mut raw = RawDirect::to(&address, &key).await;
    raw.say(&hello(&b_id, "beta", "pair")).await;
    assert_eq!(raw.hear().await["verdict"]["verdict"], "prove");
    raw.say(&serde_json::json!({ "key": "another" })).await;
    assert_eq!(raw.hear().await["verdict"]["reason"], "not_linked");
    assert_eq!(a.client.call::<ep::Peers>((), &()).await.unwrap().requests, []);
    // As what it is, it is let in.
    let mut raw = RawDirect::to(&address, &key).await;
    raw.say(&hello(&b_id, "beta", "connect")).await;
    assert_eq!(raw.hear().await["verdict"]["verdict"], "prove");
    raw.say(&serde_json::json!({ "key": key })).await;
    assert_eq!(raw.hear().await["verdict"]["verdict"], "connected");
}

// ---------------------------------------------------------------------------
// The real SSH

/// What the client's key may do at an [`Sshd`].
#[derive(Clone, Copy, PartialEq)]
enum Login {
    /// The one command and nothing else.
    Forced,
    /// What the client asks for, as native Tailscale SSH lets it: in a shell
    /// with little but `HOME` and a short `PATH`, so with no
    /// `XDG_RUNTIME_DIR`, and with sk1ll in `~/.local/bin`.
    Bare,
    /// The same, as an ordinary account whose `~/.ssh/authorized_keys` says
    /// which keys may log in.
    Account,
}

/// A disposable SSH server on this host: its own host key, config and
/// `authorized_keys`.
struct Sshd {
    child: std::process::Child,
    dir: tempfile::TempDir,
    port: u16,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const SSHD: &str = "/usr/sbin/sshd";

fn has_sshd() -> bool {
    let there = Path::new(SSHD).exists();
    assert!(there || std::env::var_os("CI").is_none(), "{SSHD} is missing");
    if !there {
        eprintln!("skipped: no {SSHD}");
    }
    there
}

fn executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    sk1ll_testkit::write(path, &format!("#!/bin/sh\n{body}\n"));
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The regular files under `dir`.
fn files(dir: &Path) -> Vec<std::path::PathBuf> {
    let entries = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap());
    entries
        .flat_map(|entry| match entry.file_type().unwrap() {
            kind if kind.is_dir() => files(&entry.path()),
            kind if kind.is_file() => vec![entry.path()],
            _ => Vec::new(),
        })
        .collect()
}

impl Sshd {
    fn start(serves: &DaemonMachine, login: Login) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for key in ["host", "client"] {
            let made = std::process::Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(at(key))
                .status();
            assert!(made.unwrap().success());
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut command = serves.home.command(env!("CARGO_BIN_EXE_sk1ll-daemon"));
        command.arg("peer-serve");
        let env: Vec<String> = command
            .get_envs()
            .filter_map(|(key, value)| Some(format!("{}='{}'", key.to_str()?, value?.to_str()?)))
            .collect();
        let mut runs = format!("env {} '{}' peer-serve", env.join(" "), env!("CARGO_BIN_EXE_sk1ll-daemon"));
        let home = serves.home.path();
        if login != Login::Forced {
            // Never the account's own shell and HOME: that one is the developer's.
            let sk1ll = home.join(".local/bin/sk1ll");
            let body = "[ \"$*\" = \"peer serve\" ] || exit 2";
            executable(&sk1ll, &format!("{body}\nexec '{}' peer-serve", env!("CARGO_BIN_EXE_sk1ll-daemon")));
            // Nor its programs: a sk1ll may be installed there.
            let bin = home.join("bin");
            std::fs::create_dir(&bin).unwrap();
            for program in ["sh", "mkdir", "grep", "tail", "cat"] {
                std::os::unix::fs::symlink(Path::new("/bin").join(program), bin.join(program)).unwrap();
            }
            let shell = format!(
                "exec env -i HOME='{}' PATH='{}' /bin/sh -c \"$SSH_ORIGINAL_COMMAND\"",
                home.display(),
                bin.display()
            );
            executable(&at("shell"), &shell);
            runs = at("shell").display().to_string();
        }
        let key = sk1ll_testkit::read(&at("client.pub"));
        sk1ll_testkit::write(&at("authorized_keys"), &format!("command=\"{runs}\",restrict {key}"));
        let mut authorized = at("authorized_keys");
        let mut account = String::new();
        if login == Login::Account {
            authorized = home.join(".ssh/authorized_keys");
            // As an editor may leave it: without a newline at the end.
            sk1ll_testkit::write(&authorized, key.trim_end());
            account = format!("PermitUserRC no\nSetEnv HOME={} PATH={}\n", home.display(), home.join("bin").display());
        }
        let config = format!(
            "ListenAddress 127.0.0.1:{port}\nHostKey {}\nAuthorizedKeysFile {}\nPidFile none\nStrictModes no\n\
             UsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n{account}",
            at("host").display(),
            authorized.display()
        );
        sk1ll_testkit::write(&at("sshd_config"), &config);
        let log = std::fs::File::create(at("sshd.log")).unwrap();
        // Refused logins are part of the tests. An older sshd doesn't shut
        // anyone out for them, and doesn't know the option.
        let lenient = ["-o", "PerSourcePenalties=no"];
        let knows = std::process::Command::new(SSHD).args(lenient).arg("-tf").arg(at("sshd_config")).output().unwrap();
        let child = std::process::Command::new(SSHD)
            .args(if knows.status.success() { &lenient[..] } else { &[] })
            .args(["-D", "-e", "-f"])
            .arg(at("sshd_config"))
            .stderr(log)
            .spawn()
            .unwrap();
        Self { child, dir, port }
    }

    /// The SSH client for `m`: the real one, with this server's own config.
    fn client(&self, m: &DaemonMachine) -> std::path::PathBuf {
        let config = format!(
            "Host again\n  HostKeyAlias again\nHost third\n  HostKeyAlias third\nHost laptop again third\n  HostName 127.0.0.1\n  Port {}\n  IdentityFile {}\n  IdentitiesOnly yes\n  IdentityAgent none\n  \
             UserKnownHostsFile {}\n  GlobalKnownHostsFile none\n",
            self.port,
            self.dir.path().join("client").display(),
            self.known_hosts().display()
        );
        let (file, script) = (m.home.path().join("ssh_config"), m.home.path().join("real-ssh"));
        sk1ll_testkit::write(&file, &config);
        executable(&script, &format!("exec ssh -F '{}' \"$@\"", file.display()));
        script
    }

    fn known_hosts(&self) -> std::path::PathBuf {
        self.dir.path().join("known_hosts")
    }

    fn know(&self, key: &Path) {
        let key = sk1ll_testkit::read(key);
        sk1ll_testkit::write(&self.known_hosts(), &format!("[127.0.0.1]:{} {key}", self.port));
    }
}

/// Over OpenSSH: a host nobody checked is refused, the key runs nothing but
/// `peer-serve`, and two Machines link and exchange commits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_ssh() {
    if !has_sshd() {
        return;
    }
    let mut b = machine("laptop");
    b.start().await;
    let sshd = Sshd::start(&b, Login::Forced);
    let mut a = machine("desktop");
    let ssh = sshd.client(&a);
    a = a.with_env("SK1LL_SSH", ssh.to_str().unwrap());
    a.start().await;
    a.client.init().await.unwrap();
    a.write_repo("personal/x/SKILL.md", "x v1\n");
    let first = a.commit_all().await.sha;

    eventually(|| async { std::net::TcpStream::connect(("127.0.0.1", sshd.port)).ok() }).await;
    assert_eq!(stopped(&a, "laptop").await.step, CheckStep::Host);
    sshd.know(&sshd.dir.path().join("client.pub"));
    assert_eq!(stopped(&a, "laptop").await.step, CheckStep::Host);
    sshd.know(&sshd.dir.path().join("host.pub"));

    // Whatever it asks for, the key only reaches the daemon's peer socket.
    let out = std::process::Command::new(&ssh)
        .args(["-o", "BatchMode=yes", "laptop", "echo pwned; cat /etc/passwd"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).contains("pwned"), "{out:?}");

    let code = ask(&a, "laptop").await;
    answer(&b, &asked(&b, &code).await, true).await.unwrap();
    applied(&b, &first).await;
    b.client.call::<ep::ConfirmHarnesses>((), &()).await.unwrap();
    b.write_repo("personal/x/SKILL.md", "from the laptop\n");
    let back = b.commit(&["x"]).await.sha;
    applied(&a, &back).await;
    // The daemon there stops: the connection ends at once, and comes back.
    b.stop();
    eventually(|| async { (peer(&a, "laptop").await?.link == LinkState::Offline).then_some(()) }).await;
    b.start().await;
    connected(&a, &b).await;
}

/// A host SSH has never seen is trusted from here, without a terminal: by
/// the fingerprint the user saw, never by a mere yes. SSH keeps the key, so
/// it is asked about once. A key that changed is not offered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_host_is_trusted_by_the_fingerprint_that_was_shown() {
    if !has_sshd() {
        return;
    }
    let mut b = machine("laptop");
    b.start().await;
    let sshd = Sshd::start(&b, Login::Forced);
    let mut a = machine("desktop");
    let ssh = sshd.client(&a);
    a = a.with_env("SK1LL_SSH", ssh.to_str().unwrap());
    a.start().await;
    eventually(|| async { std::net::TcpStream::connect(("127.0.0.1", sshd.port)).ok() }).await;
    let listed = std::process::Command::new("ssh-keygen").arg("-lf").arg(sshd.dir.path().join("host.pub")).output();
    let listed = String::from_utf8(listed.unwrap().stdout).unwrap();
    let real = listed.split_whitespace().nth(1).unwrap();
    let trust = async |destination: &str, fingerprint: &str| {
        let trust =
            TrustHostRequest { destination: destination.into(), fingerprint: fingerprint.into(), machine: None };
        a.client.call::<ep::TrustHost>((), &trust).await
    };

    let checked = check(&a, "laptop").await;
    let key = checked.host_key.unwrap();
    assert_eq!((key.fingerprint.as_str(), key.kind.as_str(), &key.known_as[..]), (real, "ED25519", &[][..]));
    assert!(key.host.contains("127.0.0.1"), "{key:?}");
    assert!(!sshd.known_hosts().exists(), "looking trusts nothing");
    let other = format!("SHA256:{}", "A".repeat(43));
    let checked = trust("laptop", &other).await.unwrap();
    assert_eq!(checked.host_key.unwrap().fingerprint, real, "the key there is asked about, not trusted");
    assert_eq!(trust("laptop", "yes").await.unwrap_err().status, Some(400));
    assert!(!sshd.known_hosts().exists());

    let checked = trust("laptop", real).await.unwrap();
    assert_eq!((checked.problem, checked.found.unwrap().machine.name), (None, "laptop".into()));
    let checked = check(&a, "laptop").await;
    assert_eq!((checked.problem, checked.host_key), (None, None), "it is known now");
    // Under another name it is asked about again, as the same host.
    let again = check(&a, "again").await.host_key.unwrap();
    assert_eq!(again.fingerprint, real);
    assert!(again.known_as.iter().any(|name| name.contains("127.0.0.1")), "{again:?}");

    sshd.know(&sshd.dir.path().join("client.pub"));
    let changed = check(&a, "laptop").await;
    assert_eq!((changed.problem.unwrap().step, changed.host_key), (CheckStep::Host, None));
}

/// As on a tailnet with native Tailscale SSH: no `authorized_keys` command,
/// but the one sk1ll asks for, in an environment that says neither where
/// sk1ll is nor where its daemon listens. A daemon that isn't there, or is
/// back somewhere else, is told apart from one that can't be found.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn over_ssh_without_a_forced_command_or_an_environment() {
    if !has_sshd() {
        return;
    }
    let mut b = machine("laptop");
    let sshd = Sshd::start(&b, Login::Bare);
    sshd.know(&sshd.dir.path().join("host.pub"));
    let (mut a, first) = {
        let mut a = machine("desktop");
        let ssh = sshd.client(&a);
        a = a.with_env("SK1LL_SSH", ssh.to_str().unwrap());
        a.start().await;
        a.client.init().await.unwrap();
        a.write_repo("personal/x/SKILL.md", "x v1\n");
        let first = a.commit_all().await.sha;
        (a, first)
    };
    eventually(|| async { std::net::TcpStream::connect(("127.0.0.1", sshd.port)).ok() }).await;
    let none = stopped(&a, "laptop").await;
    assert_eq!(none.step, CheckStep::Daemon, "{none:?}");
    b.start().await;
    let code = ask(&a, "laptop").await;
    answer(&b, &asked(&b, &code).await, true).await.unwrap();
    applied(&b, &first).await;

    // Both come back without anybody's help, after a crash too.
    b.stop();
    becomes(&a, "laptop", LinkState::Offline).await;
    assert_eq!(stopped(&a, "laptop").await.step, CheckStep::Daemon, "a stale note is no daemon");
    b.start().await;
    connected(&a, &b).await;
    a.stop();
    a.start().await;
    connected(&a, &b).await;

    std::fs::remove_file(b.home.path().join(".local/bin/sk1ll")).unwrap();
    assert_eq!(stopped(&a, "laptop").await.step, CheckStep::Program);
}

/// A login that needs a passphrase puts the daemon's own key in place, once.
/// From then on that key links the Machines, at each of their addresses, and
/// opens nothing else. What the user typed is nowhere afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dedicated_key_is_installed_with_the_users_own_login() {
    const SECRET: &str = "open sesame 7f3a";
    if !has_sshd() {
        return;
    }
    let mut b = machine("laptop");
    b.start().await;
    let sshd = Sshd::start(&b, Login::Account);
    let at = |name: &str| sshd.dir.path().join(name);
    let host = sk1ll_testkit::read(&at("host.pub"));
    sk1ll_testkit::write(&sshd.known_hosts(), &format!("[127.0.0.1]:{} {host}again {host}", sshd.port));
    let mut a = machine("desktop");
    let ssh = sshd.client(&a);
    a = a.with_env("SK1LL_SSH", ssh.to_str().unwrap());
    a.start().await;
    a.client.init().await.unwrap();
    eventually(|| async { std::net::TcpStream::connect(("127.0.0.1", sshd.port)).ok() }).await;
    let run = |options: &[&str], command: &str| {
        let mut ssh = std::process::Command::new(&ssh);
        ssh.args(["-o", "BatchMode=yes"]).args(options).args(["laptop", command]).stdin(std::process::Stdio::null());
        String::from_utf8(ssh.output().unwrap().stdout).unwrap()
    };
    // Before anything is installed: the login is at home in the test's own
    // directory, not in the developer's.
    let home = b.home.path().display().to_string();
    assert_eq!(run(&[], "echo $HOME; cd; pwd").lines().collect::<Vec<_>>(), [&home, &home]);
    let locked = std::process::Command::new("ssh-keygen")
        .args(["-q", "-p", "-P", "", "-N", SECRET, "-f"])
        .arg(at("client"))
        .status();
    assert!(locked.unwrap().success());

    let authorized = b.home.path().join(".ssh/authorized_keys");
    let before = sk1ll_testkit::read(&authorized);
    let set_up = async |answers: &[(&str, &str)]| {
        let answers = answers.iter().map(|(q, a)| KeyAnswer { question: q.to_string(), answer: a.to_string() });
        let request = SetUpKeyRequest { destination: "laptop".into(), answers: answers.collect(), machine: None };
        a.client.call::<ep::SetUpKey>((), &request).await
    };

    let checked = check(&a, "laptop").await;
    assert_eq!((checked.problem.unwrap().step, checked.offers_key), (CheckStep::Login, true));
    let asks = set_up(&[]).await.unwrap();
    let [question] = &asks.asked[..] else { panic!("{asks:?}") };
    assert!(question.contains("passphrase") && asks.checked.is_none(), "{asks:?}");
    let again = set_up(&[(question, "wrong")]).await.unwrap();
    assert_eq!(again.asked, asks.asked, "{again:?}");
    assert_eq!(sk1ll_testkit::read(&authorized), before);

    let done = set_up(&[(question, SECRET)]).await.unwrap();
    let checked = done.checked.unwrap();
    assert_eq!((checked.problem, checked.found.unwrap().machine.name), (None, "laptop".into()));
    assert!(!checked.offers_key && done.asked.is_empty());
    let line = asks.line.unwrap();
    assert_eq!(sk1ll_testkit::read(&authorized), format!("{before}\n{line}\n"));
    // Done already: nothing is asked, and nothing added.
    assert!(set_up(&[]).await.unwrap().checked.is_some());
    assert_eq!(sk1ll_testkit::read(&authorized), format!("{before}\n{line}\n"));

    let own_key = files(a.home.path()).into_iter().find(|f| f.ends_with("sk1ll_ed25519")).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&own_key).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let own = format!("IdentityFile={}", own_key.display());
    assert!(!run(&["-F", "none", "-o", &own], "echo pwned").contains("pwned"));

    let code = ask(&a, "laptop").await;
    answer(&b, &asked(&b, &code).await, true).await.unwrap();
    connected(&a, &b).await;
    assert!(peer(&a, "laptop").await.unwrap().destinations[0].own_key);
    // Another address of the same Machine takes it without being set up.
    let again = check(&a, "again").await;
    assert_eq!((again.problem, again.offers_key), (None, false));

    // Without its line, a key of the user's that SSH tries too, and that runs
    // some other command, isn't taken for it.
    let unlocked = std::process::Command::new("ssh-keygen")
        .args(["-q", "-p", "-P", SECRET, "-N", "", "-f"])
        .arg(at("client"))
        .status();
    assert!(unlocked.unwrap().success());
    let third = format!("[127.0.0.1]:{0} {host}again {host}third {host}", sshd.port);
    sk1ll_testkit::write(&sshd.known_hosts(), &third);
    sk1ll_testkit::write(&authorized, &format!("command=\"exit 3\",restrict {before}\n"));
    assert!(check(&a, "third").await.found.is_none());
    let noted = sk1ll_testkit::read(&own_key.with_file_name("destinations.json"));
    assert!(noted.contains("again") && !noted.contains("third"), "{noted}");

    // A line that lets the key do anything is not relied on.
    let public = line.split_once("restrict ").unwrap().1;
    sk1ll_testkit::write(&authorized, &format!("{before}\n{public}\n"));
    assert_eq!(set_up(&[]).await.unwrap_err().status, Some(409));

    a.stop();
    for home in [&a.home, &b.home] {
        for file in files(home.path()) {
            let bytes = std::fs::read(&file).unwrap();
            assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()), "{}", file.display());
        }
    }
}
