//! `GET /explain`: what the Machine's own state (its Assignment, the pull,
//! the last sync) adds to an item's explanation, and that asking writes
//! nothing.
use std::collections::BTreeMap;
use std::path::Path;

use sk1ll_core::explain::{AssignmentState as A, Explanation, PlacementState as P, SettingSource};
use sk1ll_core::{Assignment, HarnessAssignment, ItemRef};
use sk1ll_daemon::client::ClientError;
use sk1ll_daemon::local_api::ExplainQuery;
use sk1ll_daemon::state::{PullRecord, PullState, PushRefusal, save_snapshot};
use sk1ll_daemon::{DaemonState, local::Engine};
use sk1ll_proto::AssignmentSnapshot;
use sk1ll_testkit::{Rule, Skill};

use super::*;

/// Every file under `dir`, with its content.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        }
        found.insert(path.clone(), std::fs::read(&path).unwrap_or_default());
    }
    found
}

/// Asks a read-only engine, as a CLI command that only reads does, and
/// checks that it left every file as it was.
fn explain(m: &Machine, cfg: &Config, item: &str, harness: Option<&str>) -> Result<Explanation, ClientError> {
    let before = (files(m.root()), files(m.home.path()));
    let found = runtime(m.home.dirs()).block_on(async {
        let reader = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        let query = ExplainQuery { item: item.into(), harness: harness.map(Into::into) };
        reader.client().call::<ep::Explain>(&query, &()).await
    });
    assert!(before == (files(m.root()), files(m.home.path())), "explaining {item} wrote something");
    found
}

fn commands(found: &Explanation) -> Vec<&str> {
    found.harnesses[0].issues.iter().map(|issue| issue.command.as_deref().unwrap_or("-")).collect()
}

fn joined(m: &Machine, cfg: &Config, assignment: Option<Assignment>, revoked: bool, record: PullRecord) {
    let mut state = DaemonState::new("test".into(), "http://127.0.0.1:1".into(), "token".into(), m.repo.root().into());
    (state.revoked, state.record) = (revoked, record);
    state.save(&cfg.state).unwrap();
    let _ = std::fs::remove_file(cfg.snapshot_path());
    if let Some(assignment) = assignment {
        let snapshot = AssignmentSnapshot { revision: 1, assignment, registration: None };
        save_snapshot(&cfg.snapshot_path(), &snapshot, Some(&state.registration_key())).unwrap();
    }
}

#[test]
fn a_standalone_machine_explains_its_items_without_writing_even_an_item_id() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf"));
    m.repo.rule(Rule::new("style").id("style-id").body("Be brief."));

    let found = explain(&m, &cfg, "pdf", None).unwrap();
    assert_eq!((found.item.clone(), &found.id, found.assignment), (ItemRef::Skill("pdf".into()), &None, A::Current));
    assert_eq!(found.harnesses.len(), 1, "{found:?}");
    assert_eq!(found.harnesses[0].placement.state, P::Pending);
    // Nothing about other Machines: there are none.
    assert_eq!(commands(&found), ["sk1ll repair-ids", "sk1ll sync"]);

    // An opt-in or absent preset is explained when asked for by name.
    let found = explain(&m, &cfg, "rule:style", Some("codex")).unwrap();
    assert!(found.harnesses[0].not_applicable.as_ref().unwrap().contains("disabled"), "{found:?}");
    assert_eq!(commands(&found), ["sk1ll harnesses enable codex"]);

    write(&m.root().join("skills/loose/SKILL.md"), "Unmanaged.");
    for (item, harness, status, message) in [
        ("loose", None, 404, "adopt it there with `sk1ll adopt agent loose`"),
        ("nope", None, 404, "no skill or rule `nope`"),
        ("pdf", Some("nope"), 404, "no harness `nope`"),
        ("skill:", None, 400, ""),
    ] {
        let error = explain(&m, &cfg, item, harness).unwrap_err();
        assert!(error.status == Some(status) && error.message.contains(message), "{item}: {error:?}");
    }
}

#[test]
fn what_keeps_sync_from_planning_leaves_the_placement_unknown_and_says_why() {
    let (mut m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    m.repo.rule(Rule::new("style").id("style-id").body("Be brief."));
    m.repo.commit_all("items");
    let block = m.root().join("AGENTS.md");
    m.add_harness(Harness::copy("block", m.root().join("other")).instructions(&block, InstructionsFormat::Block));

    // One Harness's malformed block holds up the others too.
    write(&block, "<!-- 0xSk1ll:begin x -->\nText.\n");
    let found = explain(&m, &cfg, "pdf", None).unwrap();
    let states: Vec<_> = found.harnesses.iter().map(|h| h.placement.state).collect();
    assert_eq!(states, [P::Pending, P::Unknown], "{found:?}");
    assert!(found.harnesses[0].issues[0].message.contains("because of `block`"), "{found:?}");
    assert!(found.harnesses[1].issues[0].message.contains("unterminated"), "{found:?}");
    std::fs::remove_file(&block).unwrap();

    let unknown = |commands_: &[&str], message: &str| {
        let found = explain(&m, &cfg, "pdf", Some("agent")).unwrap();
        assert_eq!(found.harnesses[0].placement.state, P::Unknown, "{found:?}");
        assert_eq!(commands(&found), commands_, "{found:?}");
        assert!(found.harnesses[0].issues[0].message.contains(message), "{found:?}");
        found
    };
    let broken = m.repo.write("instructions/broken.md", "---\nharnesses: 3\n---\n");
    unknown(&["-"], "broken.md");
    std::fs::remove_file(broken).unwrap();
    m.repo.skill(Skill::new("twin").id("pdf-id"));
    unknown(&["sk1ll repair-ids"], "pdf-id");
    std::fs::remove_dir_all(m.repo.root().join("personal/twin")).unwrap();
    let journal = m.repo.write(".git/sk1ll-pull.json", "interrupted journal");
    unknown(&["sk1ll pull"], "stopped half-way");
    std::fs::remove_file(journal).unwrap();

    joined(&m, &cfg, None, false, PullRecord::default());
    let found = unknown(&["-"], "no Assignment");
    assert_eq!(found.assignment, A::Awaiting);
    let setting = &found.harnesses[0].setting;
    assert_eq!((setting.source, setting.enabled), (SettingSource::Unknown, None));

    joined(&m, &cfg, Some(Assignment::default()), true, PullRecord::default());
    assert_eq!(unknown(&["-"], "removed from the fleet").assignment, A::Stale);
}

#[test]
fn a_joined_machine_adds_where_the_item_stands_in_the_fleet() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    let baseline = m.repo.commit_all("items");
    m.repo.git(&["update-ref", "refs/remotes/origin/main", &baseline]);
    let on = || Some(Assignment { harnesses: BTreeMap::new(), new_harnesses_default: true });
    let blocked = |item: &str| PullRecord {
        pull: PullState::Blocked { baseline: "next".into(), items: vec![ItemRef::Skill(item.into())] },
        ..PullRecord::default()
    };
    let behind = PullRecord { server_baseline: Some("next".into()), ..PullRecord::default() };
    let sync = "sk1ll sync";
    for (record, expected) in [
        (PullRecord::default(), vec![sync]),
        (behind, vec!["sk1ll pull", sync]),
        (blocked("pdf"), vec!["sk1ll pull --keep skill:pdf", sync]),
        (blocked("other"), vec!["-", sync]),
    ] {
        joined(&m, &cfg, on(), false, record);
        let found = explain(&m, &cfg, "pdf", None).unwrap();
        // Not connected, so the Assignment may have changed since.
        assert_eq!(found.assignment, A::Stale);
        assert_eq!(commands(&found), expected);
    }

    // What other Machines don't have yet matters only where the item is on.
    let mut off = Assignment::default();
    off.harnesses.insert("agent".into(), HarnessAssignment::uniform(true));
    off.set_skill("agent", &"pdf-id".parse_id(), false);
    m.repo.skill(Skill::new("pdf").id("pdf-id").body("Changed."));
    joined(&m, &cfg, on(), false, PullRecord::default());
    assert_eq!(commands(&explain(&m, &cfg, "pdf", None).unwrap()), [sync, "sk1ll commit skill:pdf"]);
    joined(&m, &cfg, Some(off.clone()), false, PullRecord::default());
    assert_eq!(commands(&explain(&m, &cfg, "pdf", None).unwrap()), [""; 0]);
    m.repo.commit_all("change");
    joined(&m, &cfg, on(), false, PullRecord::default());
    assert_eq!(commands(&explain(&m, &cfg, "pdf", None).unwrap()), [sync, "sk1ll push"]);
    let commit = m.repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    let refusal = PushRefusal { commit, reason: "no filter drivers".into() };
    joined(&m, &cfg, on(), false, PullRecord { push_refused: Some(refusal), ..PullRecord::default() });
    let found = explain(&m, &cfg, "pdf", None).unwrap();
    assert_eq!(commands(&found), [sync, "sk1ll push"]);
    let message = &found.harnesses[0].issues[1].message;
    assert!(message.contains("the Server refused the push: no filter drivers"), "{message}");
    joined(&m, &cfg, on(), false, PullRecord::default());

    // Deleted here, still in the Baseline.
    m.repo.git(&["rm", "-r", "--quiet", "personal/pdf"]);
    assert_eq!(commands(&explain(&m, &cfg, "pdf", None).unwrap()), ["sk1ll restore skill:pdf"]);
    m.repo.git(&["commit", "--quiet", "-m", "delete"]);
    let found = explain(&m, &cfg, "pdf", None).unwrap();
    assert_eq!(found.id, Some("pdf-id".parse_id()));
    assert_eq!(commands(&found), ["sk1ll push"]);
}

trait ParseId {
    fn parse_id(&self) -> sk1ll_core::ItemId;
}

impl ParseId for str {
    fn parse_id(&self) -> sk1ll_core::ItemId {
        sk1ll_core::ItemId::from_text(self).unwrap()
    }
}

#[test]
fn a_running_engine_adds_what_its_last_sync_failed_with() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id"));
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let query = ExplainQuery { item: "pdf".into(), harness: None };
        let ask = || async { engine.client().call::<ep::Explain>(&query, &()).await.unwrap() };
        engine.client().sync(&Default::default()).await.unwrap();
        let found = ask().await;
        assert_eq!((found.harnesses[0].placement.state, commands(&found)), (P::Placed, vec![]), "{found:?}");
        // Where a skill can't be written: the next sync fails.
        write(&m.repo.root().join("personal/pdf/SKILL.md"), "Changed.");
        let skills = m.root().join("skills");
        let mode = |mode| std::fs::set_permissions(&skills, std::os::unix::fs::PermissionsExt::from_mode(mode));
        mode(0o500).unwrap();
        let _ = engine.client().sync(&Default::default()).await;
        let found = ask().await;
        mode(0o700).unwrap();
        assert_eq!(found.harnesses[0].placement.state, P::Pending, "{found:?}");
        assert!(found.harnesses[0].issues[0].message.starts_with("The last sync failed: "), "{found:?}");
        engine.client().sync(&Default::default()).await.unwrap();
        let found = ask().await;
        assert_eq!((found.harnesses[0].placement.state, commands(&found)), (P::Placed, vec![]), "{found:?}");
    });
}
