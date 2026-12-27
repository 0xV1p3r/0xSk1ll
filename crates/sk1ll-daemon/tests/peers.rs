//! Linked Machines and the optional Git backup, end to end: one
//! `sk1ll-daemon` process per Machine, each with its own HOME. Machines
//! reach each other through a script in place of SSH
//! ([`DaemonMachine::reaches`]); the real client and server are in
//! `over_ssh`. No test here gives a Machine a backup unless it is about one.

use std::path::Path;
use std::time::Duration;

use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AddPeerRequest, AnswerPeerRequest, BackupChange, BackupState, CheckStep, CloneRequest, CopyAssignmentRequest,
    DivergenceQuery, FoundMachine, HarnessOf, LetPeerManage, LinkState, PeerCheck, PeerProblem, PeerRequestView,
    PeerSync, PeerView, ProbePeerRequest, PullKeepRequest, PullResult, ResolveRequest, SetPeerDestinations, Settlement,
    Source, TailnetState,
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
    from.client.call::<ep::ProbePeer>((), &ProbePeerRequest { destination: destination.into() }).await.unwrap()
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
    let key = "a key of its own".into();
    let pair = hello("00112233445566778899aabbccddeeff", "tablet", "pair", &key);
    let mut raw = Raw::to(&b).await;
    raw.say(pair.clone()).await;
    assert_eq!(raw.hear().await.unwrap()["verdict"]["verdict"], "waiting");
    let tablet = b.client.call::<ep::Peers>((), &()).await.unwrap().requests.remove(0);
    drop(raw);
    // It may be gone before the answer, which is then no answer at all.
    if answer(&b, &tablet, false).await.is_ok() {
        let mut raw = Raw::to(&b).await;
        raw.say(pair).await;
        assert_eq!(raw.hear().await.unwrap()["verdict"]["reason"], "declined");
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
    let pair = hello("00112233445566778899aabbccddeeff", "tablet", "pair", &"k".into());
    let mut old = Raw::to(&b).await;
    old.say(pair.clone()).await;
    old.hear().await.unwrap();
    let tablet = async || {
        let view = b.client.call::<ep::Peers>((), &()).await.unwrap();
        view.requests.into_iter().find(|r| r.machine.name == "tablet")
    };
    let seen = tablet().await.unwrap();
    let mut new = Raw::to(&b).await;
    new.say(pair).await;
    new.hear().await.unwrap();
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
        raw.say(hello("00112233445566778899aabbccddeeff", "tablet", "pair", &format!("key {key}").into())).await;
        raw.hear().await.unwrap();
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
        ("Host key verification failed.", "exit 255", S::Host, "check its fingerprint"),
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
    let bad = ProbePeerRequest { destination: "-oProxyCommand=id".into() };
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
        let hello = hello(read("machine-identity.json")["id"].as_str().unwrap(), &peer.id, "connect", &link["key"]);
        // Refused until `m` notices that the session `peer` had has ended.
        eventually(|| async {
            let mut raw = Self::to(m).await;
            raw.say(hello.clone()).await;
            (raw.hear().await.unwrap()["verdict"]["verdict"] == "connected").then_some(raw)
        })
        .await
    }
}

fn hello(id: &str, name: &str, purpose: &str, key: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "sk1ll_peer": 1, "version": "test", "machine": { "id": id, "name": name },
        "roots": [], "purpose": purpose, "key": key })
}

/// What a peer can ask for ends at the shared branch: no other object, no
/// Draft, no command. Strangers and other versions get no session at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_gets_nothing_but_the_shared_history() {
    let (a, mut b) = two().await;
    let stranger = "00112233445566778899aabbccddeeff";
    let mut future = hello(stranger, "x", "connect", &"k".into());
    future["sk1ll_peer"] = 99.into();
    for (hello, reason) in [
        (future, "incompatible"),
        (hello(stranger, "x", "connect", &"guess".into()), "not_linked"),
        (hello("../../etc", "x", "pair", &"k".into()), "not_linked"),
    ] {
        let mut raw = Raw::to(&a).await;
        raw.say(hello).await;
        assert_eq!(raw.hear().await.unwrap()["verdict"]["reason"], reason);
        assert_eq!(raw.hear().await, None);
    }
    // One that knows a link's Machine, but not its key.
    let b_id = a.client.call::<ep::Peers>((), &()).await.unwrap().peers[0].id.clone();
    a.cut("beta");
    b.stop();
    let mut raw = Raw::to(&a).await;
    raw.say(hello(&b_id, "beta", "connect", &"guess".into())).await;
    assert_eq!(raw.hear().await.unwrap()["verdict"]["reason"], "not_linked");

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
    assert!(!update.assignment.skill_enabled(HARNESS, &skill_id("x")));
    assert_eq!(laptop.harness_skill("x"), None);
    assert!(desktop.harness_skill("x").is_some(), "the other Machine's own is its own");
    assert_eq!((desktop.head(), laptop.head()), heads, "no commit");
    assert_eq!(laptop.client.assignment().await.unwrap().revision, update.revision);

    // The laptop's user was faster: the change made from an old view is refused.
    let mine = laptop.client.set_assignment(&toggle("x", true, update.revision)).await.unwrap();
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
    b.client.call::<ep::Clone>((), &CloneRequest { url: url.clone() }).await.unwrap();
    let s = b.status().await;
    assert_eq!((s.report.baseline.as_deref(), s.review_harnesses), (Some(first.as_str()), true));
    assert_eq!(s.backup.unwrap().confirmed.unwrap().commit, first);
    assert_eq!(b.harness_skill("x"), None);
    b.client.call::<ep::ConfirmHarnesses>((), &()).await.unwrap();
    assert_eq!(b.harness_skill("x").as_deref(), Some("x v1\n"));
    assert!(!b.repo().join("personal/private").exists(), "a Draft is in no backup");
    assert!(b.client.call::<ep::Clone>((), &CloneRequest { url }).await.is_err(), "never over a repo");

    let empty = a.home.path().join("empty.git");
    sk1ll_testkit::git::init_bare(&empty);
    let mut c = machine("gamma");
    c.start().await;
    c.client.call::<ep::Clone>((), &CloneRequest { url: empty.to_str().unwrap().into() }).await.unwrap();
    assert!(!c.status().await.review_harnesses);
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
}

// ---------------------------------------------------------------------------
// The real SSH

/// A disposable SSH server on this host: its own host key, config and
/// `authorized_keys`, which forces `peer-serve` for the one key it knows.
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

impl Sshd {
    /// `forced`: the client's key runs the one command and nothing else.
    /// Otherwise it runs what the client asks for, as native Tailscale SSH
    /// does: in a shell with little but `HOME` and a short `PATH`, so with
    /// no `XDG_RUNTIME_DIR`, and with sk1ll in `~/.local/bin`.
    fn start(serves: &DaemonMachine, forced: bool) -> Self {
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
        if !forced {
            // Never the account's own shell and HOME: that one is the developer's.
            let home = serves.home.path();
            let sk1ll = home.join(".local/bin/sk1ll");
            let body = "[ \"$*\" = \"peer serve\" ] || exit 2";
            executable(&sk1ll, &format!("{body}\nexec '{}' peer-serve", env!("CARGO_BIN_EXE_sk1ll-daemon")));
            // Nor its programs: a sk1ll may be installed there.
            let bin = home.join("bin");
            std::fs::create_dir(&bin).unwrap();
            std::os::unix::fs::symlink("/bin/sh", bin.join("sh")).unwrap();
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
        let config = format!(
            "ListenAddress 127.0.0.1:{port}\nHostKey {}\nAuthorizedKeysFile {}\nPidFile none\nStrictModes no\n\
             UsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n",
            at("host").display(),
            at("authorized_keys").display()
        );
        sk1ll_testkit::write(&at("sshd_config"), &config);
        let log = std::fs::File::create(at("sshd.log")).unwrap();
        let child = std::process::Command::new(SSHD)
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
            "Host laptop\n  HostName 127.0.0.1\n  Port {}\n  IdentityFile {}\n  IdentitiesOnly yes\n  \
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
    let sshd = Sshd::start(&b, true);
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
    let sshd = Sshd::start(&b, false);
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
