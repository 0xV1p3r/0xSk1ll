//! In-process local API tests. Each runtime owns its core paths and git environment.
#![cfg(feature = "failpoints")]

mod explain;
mod races;

use std::path::PathBuf;
use std::time::Duration;

use sk1ll_core::failpoints::{self, Guard};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{ItemQuery, SetHarnessEnabled, SyncPreviewQuery};
use sk1ll_daemon::{Config, local::Engine};
use sk1ll_testkit::{Harness, InstructionsFormat, Machine, git, read, write};

fn fixture() -> (Machine, Config) {
    let mut machine = Machine::new();
    let root = machine.root().to_path_buf();
    machine.add_harness(
        Harness::copy("agent", root.join("skills")).instructions(root.join("rules"), InstructionsFormat::Rules),
    );
    let config = Config {
        repo: Some(machine.repo.root().into()),
        state: machine.daemon_state(),
        machine_config: machine.machine_toml(),
        assignment: machine.assignment(),
        state_dir: machine.home.state_dir(),
        cache_dir: machine.home.cache_dir(),
        socket: machine.no_daemon(),
        ..Config::new().unwrap()
    };
    (machine, config)
}

fn runtime(dirs: sk1ll_core::paths::Dirs) -> tokio::runtime::Runtime {
    thread_local! {
        static ISOLATION: std::cell::OnceCell<(Guard, Guard)> = const { std::cell::OnceCell::new() };
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .on_thread_start(move || {
            ISOLATION.with(|isolation| {
                isolation.get_or_init(|| (failpoints::dirs(dirs.clone()), failpoints::git_env(git::ENV)));
            });
        })
        .build()
        .unwrap()
}

fn writer(config: &Config) -> Engine {
    Engine::for_tests(config.clone(), true, Duration::ZERO).unwrap()
}

fn placed(machine: &Machine, name: &str) -> PathBuf {
    machine.root().join("skills").join(name).join("SKILL.md")
}

/// The router serves every declared endpoint at its method and route: a
/// forgotten registration answers the router's own 404 (no error body) or
/// 405. Requests carry no body or query, so most handlers refuse them.
#[test]
fn the_router_serves_every_declared_endpoint() {
    use sk1ll_daemon::local_api::{ErrorBody, endpoints};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        assert!(endpoints::ALL.len() > 70);
        for route in endpoints::ALL {
            let path: Vec<&str> =
                route.route.split('/').map(|segment| if segment.starts_with('{') { "x" } else { segment }).collect();
            let (status, body) = engine.client().probe(route.method.clone(), &path.join("/")).await.unwrap();
            let served = status != 405 && (status != 404 || serde_json::from_slice::<ErrorBody>(&body).is_ok());
            assert!(served, "{} {} {}: {status}", route.name, route.method, route.route);
        }
    });
}

#[test]
fn inventory_reads_the_applied_baseline_and_leaves_the_index_alone() {
    use sk1ll_daemon::local_api::ChangeKind;
    use sk1ll_testkit::Skill;

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let repo = &m.repo;
    repo.skill(Skill::new("pdf").id("first").description(Some("Baseline")));
    repo.skill(Skill::new("my skill").id("spaced").description(Some("Spaced")).body("\0\nbody"));
    repo.skill(Skill::new("huge").id("huge").description(Some("Too big")).body(&"x".repeat(17 * 1024)));
    let baseline = repo.commit_all("baseline");
    repo.git(&["update-ref", "refs/remotes/origin/main", &baseline]);
    repo.git(&["branch", "remote"]);
    repo.git(&["switch", "remote"]);
    repo.write("instructions/remote.md", "A fetched rule");
    let remote = repo.commit_all("remote");
    repo.git(&["update-ref", "refs/remotes/origin/main", &remote]);
    repo.git(&["switch", "main"]);
    repo.skill(Skill::new("queued").id("queued").description(Some("Queued")));
    let head = repo.commit_all("local commit");
    repo.skill(Skill::new("pdf").id("second").description(Some("Draft")));
    let index = repo.root().join(".git/index");
    let before = std::fs::read(&index).unwrap();

    runtime(m.home.dirs()).block_on(async {
        let engine = Engine::for_tests(cfg, false, Duration::ZERO).unwrap();
        let items = engine.client().items().await.unwrap();
        let with_id =
            |id: &str| items.iter().find(|entry| entry.id.as_ref().is_some_and(|i| i.to_string() == id)).unwrap();
        let old = with_id("first");
        assert!(old.in_baseline);
        assert_eq!(old.draft, Some(ChangeKind::Deleted));
        let current = with_id("second");
        assert!(!current.in_baseline);
        assert_eq!(current.draft, Some(ChangeKind::Added));
        assert_eq!(current.description.as_deref(), Some("Draft"));
        assert_eq!(with_id("spaced").description.as_deref(), Some("Spaced"));
        assert_eq!(with_id("huge").description, None);
        assert!(with_id("queued").unpushed);
        assert!(!with_id("queued").in_baseline);
        assert!(!items.iter().any(|entry| entry.item.to_string() == "rule:remote"));

        repo.write("sk1ll.toml", "[import.vendored]\nid = 42\n");
        let error = engine.client().items().await.unwrap_err();
        assert!(error.message.contains("sk1ll.toml"), "{error}");
    });
    assert_eq!(std::fs::read(index).unwrap(), before);
    assert_eq!(repo.head(), head);
}

#[test]
fn previews_leave_a_pending_rename_for_the_writer_even_through_a_second_config_link() {
    use sk1ll_core::Assignment;
    use sk1ll_core::harness_rename::{RenameIntent, RenameRequest};
    use std::os::unix::fs::symlink;

    let (m, mut cfg) = fixture();
    let _home = m.home.enter();
    let config = cfg.machine_config.clone();
    let a = m.root().join("a.toml");
    let b = m.root().join("b.toml");
    symlink(&config, &a).unwrap();
    symlink("machine.toml", &b).unwrap();
    cfg.machine_config = b.clone();
    let mut assignment = Assignment::default();
    assignment.set_harness("agent", false);
    assignment.save(&cfg.assignment).unwrap();
    let request = RenameRequest { from: "agent".into(), to: "renamed".into(), replace: false };
    let intent = RenameIntent::prepare(&cfg.state_dir, &a, m.repo.root(), request, &assignment, None).unwrap();
    intent.apply_config(&a).unwrap();
    let before = (read(&config), read(&cfg.assignment));
    let skill = m.repo.write("personal/new/SKILL.md", "New.");
    let id = skill.with_file_name(".sk1ll-id");

    runtime(m.home.dirs()).block_on(async {
        let reader = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        let c = reader.client();
        assert!(c.assignment("test").await.unwrap().assignment.harnesses.contains_key("agent"));
        let content = c.repo(false).await.unwrap();
        assert!(content.skills.iter().any(|s| s.name == "new" && s.id.is_none()));
        let plan = c.call::<ep::PreviewSync>(SyncPreviewQuery::default(), &()).await.unwrap();
        assert!(!plan.actions.unwrap().iter().any(|a| a.name == "new"), "preview sees the renamed harness's toggles");
        c.draft().await.unwrap();
        c.harnesses().await.unwrap();
        c.call::<ep::HarnessSettings>((), &()).await.unwrap();
        c.call::<ep::RenderInstructions>("renamed", &()).await.unwrap();
        c.call::<ep::Diff>(&ItemQuery { item: "skill:new".into() }, &()).await.unwrap();
        c.call::<ep::Editable>(&ItemQuery { item: "new".into() }, &()).await.unwrap();
        assert_eq!((read(&config), read(&cfg.assignment)), before);
        assert!(RenameIntent::exists(&cfg.state_dir, &b).unwrap());
        assert!(!id.exists());

        let writer = writer(&cfg);
        writer.client().repo(true).await.unwrap();
        assert!(id.exists());
        assert!(!RenameIntent::exists(&cfg.state_dir, &a).unwrap());
        let saved = Assignment::load(&cfg.assignment).unwrap();
        assert!(!saved.harnesses.contains_key("agent"));
        assert!(!saved.harness("renamed").new_skills_default);
        assert!(!placed(&m, "new").exists());
    });
}

#[test]
fn reconcile_publishes_and_dismisses_the_note_from_an_interrupted_keep() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let dest = m.repo.write("personal/pdf/SKILL.md", "my draft");
    let journal = m.repo.write(
        ".git/sk1ll-keep.json",
        &serde_json::json!({
            "phase": "pulling",
            "kept": [{ "item": "skill:pdf", "dest": format!("\"{}\"", dest.display()), "entry": null }],
            "staged": []
        })
        .to_string(),
    );
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        for _ in 0..2 {
            c.draft_fresh().await.unwrap();
            assert!(!journal.exists());
            assert_eq!(read(&dest), "my draft");
            let report = c.status().await.unwrap().keep_report;
            assert_eq!(report.len(), 1);
            assert_eq!(report[0].item.to_string(), "skill:pdf");
            assert!(report[0].entry.is_none());
        }
        assert_eq!(c.call::<ep::DismissKeepNotes>((), &()).await.unwrap(), 1);
        assert!(c.status().await.unwrap().keep_report.is_empty());
    });
}

#[test]
fn a_restart_clears_a_finished_pull_and_keeps_a_newer_baseline_pending() {
    use sk1ll_daemon::DaemonState;
    use sk1ll_daemon::state::{PullRecord, PullState};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let repo = &m.repo;
    let head = repo.head();
    let future = repo.git(&["commit-tree", "HEAD^{tree}", "-p", &head, "-m", "next baseline"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", &future]);
    let state = DaemonState::new("test".into(), "http://127.0.0.1:1".into(), "token".into(), repo.root().into());
    runtime(m.home.dirs()).block_on(async {
        for (baseline, blocked) in [(&head, false), (&future, true)] {
            let saved = DaemonState {
                record: PullRecord {
                    server_baseline: Some(future.clone()),
                    pull: PullState::Pending { baseline: baseline.clone(), items: vec!["skill:pdf".parse().unwrap()] },
                    ..PullRecord::default()
                },
                ..state.clone()
            };
            saved.save(&cfg.state).unwrap();
            let engine = writer(&cfg);
            engine.client().draft_fresh().await.unwrap();
            let status = engine.client().status().await.unwrap();
            assert!(status.report.behind);
            assert_eq!(status.report.blocked, blocked, "{status:?}");
            let pull = DaemonState::load(&cfg.state).unwrap().unwrap().record.pull;
            if blocked {
                assert!(matches!(pull, PullState::Blocked { baseline, .. } if baseline == future));
            } else {
                assert_eq!(pull, PullState::Clear);
            }
        }
        let mut old = serde_json::to_value(state).unwrap();
        old["pull"] = serde_json::json!({ "state": "pending", "items": ["skill:pdf"] });
        write(&cfg.state, &old.to_string());
        let engine = writer(&cfg);
        engine.client().draft_fresh().await.unwrap();
        assert!(!engine.client().status().await.unwrap().report.blocked);
    });
}

#[test]
fn an_on_demand_engine_reports_its_inventory_and_protects_server_only_assignment() {
    use sk1ll_daemon::local_api::HarnessRenameRequest;
    use sk1ll_daemon::{DaemonState, JoinOptions, join, state};
    use sk1ll_proto::{AssignmentSnapshot, AssignmentUpdate};
    use sk1ll_testkit::server::{ADMIN, Server};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let repo = m.repo.root();
    std::fs::remove_dir_all(repo).unwrap();
    runtime(m.home.dirs()).block_on(async {
        let server = Server::start().await;
        join(&cfg, JoinOptions {
            server_url: server.url(),
            code: server.join_code().await,
            admin_token: None,
            machine_id: Some("test".into()),
            copy_from: None,
            repo: repo.into(),
        })
        .await
        .unwrap();
        m.repo.skill(sk1ll_testkit::Skill::new("pdf").id("pdf"));
        let engine = writer(&cfg);
        let c = engine.client();
        assert!(!server.row("test").await.unwrap().connected);
        let confirmed = c.set_harness_assignment("agent", false).await.unwrap();
        let report = server.row("test").await.unwrap().report.unwrap();
        assert!(report.items.iter().any(|item| item.id.to_string() == "pdf"));
        let owner = DaemonState::load(&cfg.state).unwrap().unwrap().registration_key();
        let stored = state::load_snapshot(&cfg.snapshot_path(), Some(&owner)).unwrap().unwrap();
        assert_eq!((stored.revision, stored.assignment), (confirmed.revision, confirmed.assignment));

        let updated: AssignmentUpdate = server.http().put(format!("{}/api/machines/test/assignment", server.url()))
            .bearer_auth(ADMIN)
            .json(&serde_json::json!({"changes":[{"harness":"occupied","kind":"skill","item_id":"absent","enabled":true}]}))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        let before = read(&cfg.machine_config);
        let req = HarnessRenameRequest { from: "agent".into(), to: "occupied".into(), replace: false };
        let error = c.call::<ep::RenameHarness>((), &req).await.unwrap_err();
        assert!(error.message.contains("still has an Assignment"), "{error}");
        assert_eq!(read(&cfg.machine_config), before);
        let remote: AssignmentSnapshot = server.get("/machines/test/assignment").await;
        assert_eq!((remote.revision, remote.assignment), (updated.revision, updated.assignment));
    });
}

#[test]
fn standalone_assignment_tracks_item_ids_through_adopt_and_recreate() {
    use sk1ll_core::Assignment;
    use sk1ll_daemon::local_api::{ConflictTarget, CreateItemRequest, DeleteItemRequest};
    use sk1ll_proto::{AssignmentChanges, ToggleChange, ToggleKind};
    use sk1ll_testkit::Skill;

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("old name").id("spaced"));
    let source = placed(&m, "pdf");
    write(&source, "unmanaged");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let assignment = c.set_harness_assignment("agent", false).await.unwrap();
        assert!(assignment.errors.is_empty());
        assert!(!assignment.assignment.skill_enabled("agent", &"spaced".parse().unwrap()));
        c.call::<ep::AdoptUnmanaged>(
            (),
            &ConflictTarget {
                harness: "agent".into(),
                name: "pdf".into(),
                kind: sk1ll_daemon::local_api::ConflictKind::Skill,
            },
        )
        .await
        .unwrap();
        assert_eq!(m.repo.read("personal/pdf/SKILL.md"), "unmanaged");
        assert_eq!(read(&source), "unmanaged");
        let id = || m.repo.open().skills().unwrap().into_iter().find(|s| s.name == "pdf").unwrap().id.unwrap();
        let old = id();
        assert!(Assignment::load(&cfg.assignment).unwrap().skill_enabled("agent", &old));
        let index = source.ancestors().nth(2).unwrap().join(sk1ll_core::sync::INDEX_PATH);
        let entry: serde_json::Value = serde_json::from_str(&read(&index)).unwrap();
        assert_eq!(entry["entries"]["pdf"]["kind"], "copy");
        assert_eq!(entry["entries"]["pdf"]["token"], read(&source.with_file_name(sk1ll_core::sync::PLACEMENT_MARKER)));
        assert!(c.draft().await.unwrap().iter().any(|entry| entry.item.to_string() == "skill:pdf"));

        // With the harness back to its default, an explicit off applies to the old ID.
        c.set_harness_assignment("agent", true).await.unwrap();
        c.set_assignment(
            "test",
            &AssignmentChanges {
                changes: vec![ToggleChange {
                    harness: "agent".into(),
                    kind: ToggleKind::Skill,
                    item_id: Some(old.clone()),
                    name: Some("pdf".into()),
                    enabled: Some(false),
                }],
                expected: None,
            },
        )
        .await
        .unwrap();
        assert!(!source.exists());
        c.call::<ep::DeleteItem>((), &DeleteItemRequest { kind: "skill".into(), name: "pdf".into() }).await.unwrap();
        c.call::<ep::CreateItem>(
            (),
            &CreateItemRequest { kind: "skill".into(), name: "pdf".into(), description: None, bundled: None },
        )
        .await
        .unwrap();
        assert_ne!(id(), old);
        assert!(source.exists());
        assert!(!c.assignment("test").await.unwrap().assignment.skill_enabled("agent", &old));
    });
}

#[test]
fn a_bundled_skill_is_created_as_a_personal_draft_skill() {
    use sk1ll_daemon::local_api::CreateItemRequest;
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let bundled = |kind: &str, name: &str, bundled: &str| CreateItemRequest {
            kind: kind.into(),
            name: name.into(),
            description: None,
            bundled: Some(bundled.into()),
        };
        // The kit seeds built-in items. Remove this skill to request a fresh copy.
        let skill = m.repo.root().join("personal/sk1ll");
        if skill.exists() {
            std::fs::remove_dir_all(skill).unwrap();
        }
        c.call::<ep::CreateItem>((), &bundled("skill", "sk1ll", "sk1ll")).await.unwrap();
        assert_eq!(Some(m.repo.read("personal/sk1ll/SKILL.md").as_str()), sk1ll_core::bundled::skill("sk1ll"));
        for (kind, name, from) in [("skill", "other", "pdf"), ("rule", "rule", "sk1ll"), ("skill", "sk1ll", "sk1ll")] {
            let err = c.call::<ep::CreateItem>((), &bundled(kind, name, from)).await.unwrap_err();
            assert_eq!(err.status, Some(400), "{kind} {name} from {from}: {err:?}");
        }
    });
}

#[test]
fn reviewed_sync_replans_after_recovering_an_interrupted_import() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.write("imported/pdf/SKILL.md", "pdf");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.items_fresh().await.unwrap();
        assert_eq!(read(&placed(&m, "pdf")), "pdf");
        let imported = m.repo.root().join("imported");
        std::fs::rename(imported.join("pdf"), imported.join(".sk1ll-stage-old-pdf")).unwrap();
        let preview = c.call::<ep::PreviewSync>(SyncPreviewQuery::default(), &()).await.unwrap();
        assert!(preview.actions.unwrap().iter().any(|action| action.kind == "remove" && action.name == "pdf"));
        let fresh = c.apply_sync_preview(preview.fingerprint.unwrap()).await.unwrap();
        assert!(fresh.fingerprint.is_some());
        assert!(fresh.actions.unwrap().is_empty());
        assert_eq!(read(&imported.join("pdf/SKILL.md")), "pdf");
        assert_eq!(read(&placed(&m, "pdf")), "pdf");
    });
}

#[test]
fn a_starting_daemon_waits_for_an_on_demand_engine_and_loads_its_revision() {
    use sk1ll_daemon::client::Client;
    use sk1ll_testkit::eventually;

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(sk1ll_testkit::Skill::new("pdf").id("pdf"));
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let command = engine.client();
        let base = command.status().await.unwrap().assignment_revision;
        let mut launch = m.home.command(env!("CARGO_BIN_EXE_sk1ll-daemon"));
        launch
            .env("SK1LL_REPO", m.repo.root())
            .env("SK1LL_DAEMON_STATE", &cfg.state)
            .env("SK1LL_MACHINE_CONFIG", &cfg.machine_config)
            .env("SK1LL_ASSIGNMENT", &cfg.assignment)
            .env("SK1LL_DAEMON_SOCKET", m.home.socket())
            .env("TOKIO_WORKER_THREADS", "2")
            .env("SK1LL_NOTIFICATIONS", "0");
        let mut process = tokio::process::Command::from(launch).kill_on_drop(true).spawn().unwrap();
        let client = Client::new(m.home.socket());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(process.try_wait().unwrap().is_none());
        assert!(client.status().await.unwrap_err().is_not_running());
        let updated = command.set_harness_assignment("agent", false).await.unwrap();
        assert_eq!(updated.revision, base + 1);
        drop(engine);
        let ready = eventually(|| async { client.status().await.ok() }).await;
        assert_eq!(ready.assignment_revision, updated.revision);
        assert!(!client.assignment("test").await.unwrap().assignment.harness("agent").new_skills_default);
        assert!(!placed(&m, "pdf").exists());
        process.kill().await.unwrap();
    });
}

#[test]
fn reconcile_follows_symlinked_config_and_distinguishes_skill_content_from_staging() {
    use sk1ll_core::failpoints::{Action, Point};
    use sk1ll_testkit::{MachineToml, Skill};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let config = m.root().join("dotfiles/machine.toml");
    write(&config, &read(&cfg.machine_config));
    std::fs::remove_file(&cfg.machine_config).unwrap();
    std::os::unix::fs::symlink(&config, &cfg.machine_config).unwrap();
    let rel = "refs/.sk1ll-stage-notes.md";
    m.repo.skill(Skill::new("pdf").id("pdf").file(rel, "notes"));
    let installed = m.root().join("skills/pdf").join(rel);
    let counts = Arc::new(AtomicUsize::new(0));
    let placement = m.root().join("skills/pdf");
    let _plans = failpoints::install_shared({
        let counts = counts.clone();
        move |point, path| {
            if point == Point::PlanSource && path == placement {
                counts.fetch_add(1, Ordering::Relaxed);
            }
            Action::Continue
        }
    });

    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.items_fresh().await.unwrap();
        c.items_fresh().await.unwrap();
        let settled = counts.load(Ordering::Relaxed);
        assert!(settled > 0);
        m.repo.write("imported/.sk1ll-stage-1-2-3/tree/SKILL.md", "being staged");
        c.items_fresh().await.unwrap();
        assert_eq!(counts.load(Ordering::Relaxed), settled);

        m.repo.write(&format!("personal/pdf/{rel}"), "edited notes");
        c.items_fresh().await.unwrap();
        assert_eq!(read(&installed), "edited notes");
        assert!(counts.load(Ordering::Relaxed) > settled);

        let other = m.root().join("other-skills");
        MachineToml::new().id("test").harness(Harness::copy("agent", &other)).write(&config);
        c.items_fresh().await.unwrap();
        assert_eq!(read(&other.join("pdf").join(rel)), "edited notes");
        assert!(cfg.machine_config.is_symlink());
    });
}

#[test]
fn a_full_reconcile_rehashes_the_same_files_after_the_interval() {
    use sk1ll_core::failpoints::{Action, Point};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let (m, mut cfg) = fixture();
    let _home = m.home.enter();
    // Long enough for the first reads to finish inside it on a loaded machine.
    cfg.full_reconcile_every = Duration::from_secs(3);
    let skill = m.repo.skill(sk1ll_testkit::Skill::new("pdf").id("pdf"));
    let source = skill.join("SKILL.md");
    let hashes = Arc::new(AtomicUsize::new(0));
    let _reads = failpoints::install_shared({
        let hashes = hashes.clone();
        move |point, path| {
            if point == Point::HashMidRead && path == source {
                hashes.fetch_add(1, Ordering::Relaxed);
            }
            Action::Continue
        }
    });
    runtime(m.home.dirs()).block_on(async {
        let started = std::time::Instant::now();
        let engine = writer(&cfg);
        let c = engine.client();
        c.items_fresh().await.unwrap();
        c.items_fresh().await.unwrap();
        let settled = hashes.load(Ordering::Relaxed);
        assert!(settled > 0);
        c.items_fresh().await.unwrap();
        // The interval is wall-clock: on a machine loaded enough that the
        // reads above outlasted it, this reconcile was a full one by design.
        if started.elapsed() < cfg.full_reconcile_every {
            assert_eq!(hashes.load(Ordering::Relaxed), settled, "rehashed {:?} after the start", started.elapsed());
        } else {
            eprintln!("skipped the cached-read check: the first reads took {:?}", started.elapsed());
        }

        tokio::time::sleep(cfg.full_reconcile_every).await;
        c.items_fresh().await.unwrap();
        assert!(hashes.load(Ordering::Relaxed) > settled, "the full reconcile bypasses the hash cache");
    });
}

/// A commit is noticed through a `.git` pointer file, though the tree is
/// unchanged: in a linked worktree (whose branch is in the common git dir)
/// and in a repo whose git dir is elsewhere.
#[test]
fn a_commit_behind_a_git_pointer_is_noticed_without_a_change_to_the_tree() {
    use sk1ll_daemon::local_api::DraftEntry;

    for layout in ["linked worktree", "separate git dir"] {
        let (m, mut cfg) = fixture();
        let _home = m.home.enter();
        let repo = if layout == "linked worktree" {
            let tree = m.root().join("worktree");
            m.repo.git(&["worktree", "add", "-q", "-b", "elsewhere", tree.to_str().unwrap()]);
            tree
        } else {
            let separate = m.root().join("separate.git");
            std::fs::rename(m.repo.root().join(".git"), &separate).unwrap();
            write(&m.repo.root().join(".git"), &format!("gitdir: {}\n", separate.display()));
            m.repo.root().to_path_buf()
        };
        cfg.repo = Some(repo.clone());
        sk1ll_testkit::Skill::new("notes").id("notes").write(&repo.join("personal"));
        runtime(m.home.dirs()).block_on(async {
            let engine = writer(&cfg);
            let c = engine.client();
            let drafted = |draft: Vec<DraftEntry>| draft.iter().any(|entry| entry.item.to_string() == "skill:notes");
            for _ in 0..2 {
                assert!(drafted(c.draft_fresh().await.unwrap()), "{layout}");
            }
            git::git(&repo, &["add", "-A"]);
            git::git(&repo, &["commit", "-qm", "notes"]);
            assert!(!drafted(c.draft_fresh().await.unwrap()), "{layout}: the commit went unnoticed");
        });
    }
}

/// A reconcile that saw an Input change within the racy window records no
/// fingerprint, so the next one runs again instead of trusting it; once the
/// window has passed, an unchanged reconcile is skipped.
#[test]
fn a_harness_edit_within_the_racy_window_is_reconciled_again() {
    use sk1ll_core::failpoints::{Action, Point};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    // Wide enough for both reads after the edit to fall inside it on a
    // loaded machine.
    let window = Duration::from_secs(1);
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(sk1ll_testkit::Skill::new("pdf").id("pdf"));
    let plans = Arc::new(AtomicUsize::new(0));
    let placement = m.root().join("skills/pdf");
    let _plans = failpoints::install_shared({
        let (plans, placement) = (plans.clone(), placement.clone());
        move |point, path| {
            if point == Point::PlanSource && path == placement {
                plans.fetch_add(1, Ordering::Relaxed);
            }
            Action::Continue
        }
    });
    runtime(m.home.dirs()).block_on(async {
        let engine = Engine::for_tests(cfg, true, window).unwrap();
        let c = engine.client();
        let planned = || plans.load(Ordering::Relaxed);
        let settle = || async {
            tokio::time::sleep(window + Duration::from_millis(200)).await;
            c.items_fresh().await.unwrap();
            let settled = planned();
            c.items_fresh().await.unwrap();
            assert_eq!(planned(), settled, "a settled reconcile is skipped");
        };
        c.items_fresh().await.unwrap();
        settle().await;

        write(&placement.join("SKILL.md"), "Edited in the harness.");
        for _ in 0..2 {
            let before = planned();
            c.items_fresh().await.unwrap();
            assert!(planned() > before, "an edit within the window is reconciled again");
        }
        settle().await;
    });
}

/// First-run setup: the client sends its variables (with `~` expanded
/// against its own home), and the engine derives the candidates, names them
/// as it names an instance added by hand, and adds the selected ones in one
/// operation, saying what became of each. Interactive setup selects what the
/// user kept by variable and home: one it never saw offered (it became
/// eligible since) is left out, and one the engine no longer derives as it
/// was reviewed is refused. Unattended setup selects every eligible one. The
/// writer refuses one a concurrent edit got in the way of: its directory
/// taken, or its name. Only before the repo exists.
#[test]
fn first_run_setup_adopts_the_candidates_a_client_found() {
    use sk1ll_core::failpoints::Point;
    use sk1ll_daemon::local_api::{
        AdoptCandidatesRequest, CandidateOutcome, CandidateSelection, HarnessCandidatesRequest, InstanceRequest,
        ReviewedCandidate,
    };

    let (m, mut cfg) = fixture();
    let _home = m.home.enter();
    let existing = cfg.clone();
    cfg.repo = Some(m.root().join("new-repo"));
    let dir = |rel: &str| {
        let path = m.root().join(rel);
        std::fs::create_dir_all(&path).unwrap();
        path.to_str().unwrap().to_string()
    };
    let root = dir("");
    let (work, other, late, late2) = (dir(".claude_work"), dir(".Copilot X"), dir("alt"), dir("y/alt"));
    let client_home = m.root().join("client");
    let at_client = dir("client/.claude_c");
    let vars = |pairs: &[(&str, &str)]| -> std::collections::BTreeMap<String, String> {
        pairs.iter().map(|(var, value)| (var.to_string(), value.to_string())).collect()
    };
    // CODEX_HOME's skills directory is `agent`'s, until `agent` is turned off.
    let first = vars(&[("CLAUDE_CONFIG_DIR", &work), ("CODEX_HOME", &root), ("COPILOT_HOME", &other)]);
    let adopt = |vars, adopt| AdoptCandidatesRequest { vars, adopt };
    let before = read(&cfg.machine_config);

    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        assert!(!c.status().await.unwrap().repo_ready);
        let found =
            c.call::<ep::HarnessCandidates>((), &HarnessCandidatesRequest { vars: first.clone() }).await.unwrap();
        let named: Vec<_> = found.iter().map(|f| (f.var.as_str(), f.warning.as_deref())).collect();
        assert_eq!(
            named,
            [("CLAUDE_CONFIG_DIR", None), ("CODEX_HOME", Some("overlaps agent")), ("COPILOT_HOME", None)]
        );
        assert_eq!((found[0].name.as_str(), found[2].name.as_str()), ("claude_work", "copilot-x"));
        // The name and settings a home chosen by hand gets.
        let chosen = InstanceRequest { preset: "claude".into(), home: format!("{work}/") };
        let suggested = c.call::<ep::SuggestInstance>((), &chosen).await.unwrap();
        assert_eq!((&suggested.name, &suggested.harness), (&found[0].name, &found[0].harness));

        // `~` is the client's home: it expands it; the engine resolves no `~` (nor a `..`) of its own.
        let client = |home: Option<&std::path::Path>, value: &str| {
            HarnessCandidatesRequest::from_vars([("CLAUDE_CONFIG_DIR", value.to_string())], home)
        };
        let found = c.call::<ep::HarnessCandidates>((), &client(Some(&client_home), "~/.claude_c/")).await.unwrap();
        assert_eq!(found.iter().map(|f| f.harness.home.as_deref()).collect::<Vec<_>>(), [Some(at_client.as_str())]);
        for raw in [client(None, "~/.claude_c"), client(None, &format!("{root}/client/../.Copilot X"))] {
            assert_eq!(c.call::<ep::HarnessCandidates>((), &raw).await.unwrap(), [], "{raw:?}");
        }
        assert_eq!(read(&cfg.machine_config), before, "listing writes nothing");

        // The user keeps claude_work only, and turns `agent` off: CODEX_HOME is eligible now, but was never
        // offered, so it is left out with copilot-x, which the user didn't keep.
        let reviewed =
            c.call::<ep::HarnessCandidates>((), &HarnessCandidatesRequest { vars: first.clone() }).await.unwrap();
        c.call::<ep::SetSetupHarness>("agent", &SetHarnessEnabled { enabled: false }).await.unwrap();
        let kept = CandidateSelection::Kept(vec![ReviewedCandidate::from(&reviewed[0])]);
        let adopted = c.adopt_candidates(&adopt(first.clone(), kept)).await.unwrap();
        let outcomes: Vec<_> = adopted.iter().map(|a| (a.candidate.var.as_str(), a.outcome.clone())).collect();
        assert_eq!(
            outcomes,
            [
                ("CLAUDE_CONFIG_DIR", CandidateOutcome::Added),
                ("CODEX_HOME", CandidateOutcome::Declined),
                ("COPILOT_HOME", CandidateOutcome::Declined),
            ]
        );
        let config = read(&cfg.machine_config);
        assert!(
            config.contains(&format!("[harnesses.claude_work]\npreset = \"claude\"\nhome = \"{work}\"\n")),
            "{config}"
        );
        assert!(!config.contains("preset = \"codex\"") && !config.contains("preset = \"copilot\""), "{config}");
        // Added, it is a Harness, no longer a candidate.
        let req = HarnessCandidatesRequest { vars: vars(&[("CLAUDE_CONFIG_DIR", &work)]) };
        assert!(c.call::<ep::HarnessCandidates>((), &req).await.unwrap().is_empty());

        // Kept, but the engine derives it elsewhere, or no longer offers it: refused, nothing written.
        let stale = CandidateSelection::Kept(vec![
            ReviewedCandidate { var: "CLAUDE_CONFIG_DIR".into(), home: late2.clone(), name: "late2".into() },
            ReviewedCandidate { var: "COPILOT_HOME".into(), home: other.clone(), name: "copilot-x".into() },
        ]);
        let adopted = c.adopt_candidates(&adopt(vars(&[("CLAUDE_CONFIG_DIR", &late)]), stale)).await.unwrap();
        let reasons: Vec<_> = adopted
            .iter()
            .map(|a| match &a.outcome {
                CandidateOutcome::Refused { reason } => (a.candidate.var.as_str(), reason.as_str()),
                outcome => panic!("{outcome:?}"),
            })
            .collect();
        assert_eq!(reasons.len(), 2, "{reasons:?}");
        assert!(reasons[0].0 == "CLAUDE_CONFIG_DIR" && reasons[0].1.contains("as reviewed"), "{reasons:?}");
        assert!(reasons[1].0 == "COPILOT_HOME" && reasons[1].1.contains("no longer offered"), "{reasons:?}");
        assert_eq!(adopted[1].candidate.name, "copilot-x");
        let error = c
            .adopt_candidates(&adopt(
                first.clone(),
                CandidateSelection::Kept(vec![ReviewedCandidate {
                    var: "PATH".into(),
                    home: other.clone(),
                    name: "path".into(),
                }]),
            ))
            .await
            .unwrap_err();
        assert_eq!(error.status, Some(400), "{error}");
        assert_eq!(read(&cfg.machine_config), config);

        // Another writer takes the directory just before it is added: the writer refuses it, and says why.
        let edit = |entry: String| {
            let path = cfg.machine_config.clone();
            failpoints::once_shared(Point::DaemonBeforeCandidateAdd, &cfg.machine_config, move |_| {
                let mut text = std::fs::read_to_string(&path).unwrap();
                text.push_str(&entry);
                std::fs::write(&path, text).unwrap();
            })
        };
        let all = |pairs: &[(&str, &str)]| adopt(vars(pairs), CandidateSelection::AllEligible);
        let _edit = edit(format!("[harnesses.squatter]\nskills = \"{late}/skills\"\n"));
        let adopted = c.adopt_candidates(&all(&[("CLAUDE_CONFIG_DIR", &late)])).await.unwrap();
        let [refused] = adopted.as_slice() else { panic!("{adopted:?}") };
        assert_eq!(refused.candidate.name, "alt");
        let CandidateOutcome::Refused { reason } = &refused.outcome else { panic!("{refused:?}") };
        assert!(reason.contains("squatter"), "{reason}");
        assert!(!read(&cfg.machine_config).contains("[harnesses.alt]"));
        drop(_edit);
        // Or the name it is offered under: refused, and what the other writer added stays as it wrote it.
        let theirs = format!("[harnesses.alt]\nskills = \"{root}/elsewhere/skills\"\n");
        let _edit = edit(theirs.clone());
        let adopted = c.adopt_candidates(&all(&[("CLAUDE_CONFIG_DIR", &late2)])).await.unwrap();
        let [refused] = adopted.as_slice() else { panic!("{adopted:?}") };
        assert_eq!(refused.candidate.name, "alt");
        let CandidateOutcome::Refused { reason } = &refused.outcome else { panic!("{refused:?}") };
        assert!(reason.contains("was added"), "{reason}");
        let config = read(&cfg.machine_config);
        assert!(config.ends_with(&theirs), "{config}");
        drop(_edit);

        // Unattended, every eligible one is added: CODEX_HOME too, now that `agent` is off.
        let adopted = c.adopt_candidates(&all(&[("CODEX_HOME", &root), ("COPILOT_HOME", &other)])).await.unwrap();
        let outcomes: Vec<_> = adopted.iter().map(|a| (a.candidate.var.as_str(), a.outcome.clone())).collect();
        assert_eq!(outcomes, [("CODEX_HOME", CandidateOutcome::Added), ("COPILOT_HOME", CandidateOutcome::Added)]);
    });

    // Once the repo exists, setup is over: the operation is refused as a whole.
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&existing);
        let req = adopt(vars(&[("COPILOT_HOME", &other)]), CandidateSelection::AllEligible);
        let error = engine.client().adopt_candidates(&req).await.unwrap_err();
        assert_eq!(error.status, Some(409), "{error}");
        assert!(error.message.contains("first-run setup"), "{error}");
    });
}

/// Only the candidates the user kept take part in what overlaps what: one
/// they declined, eligible now that what it overlapped is off, never makes
/// one they kept overlap it.
#[test]
fn a_declined_candidate_never_blocks_a_kept_one() {
    use sk1ll_daemon::local_api::{
        AdoptCandidatesRequest, CandidateOutcome, CandidateSelection, HarnessCandidatesRequest, ReviewedCandidate,
    };

    let (m, mut cfg) = fixture();
    let _home = m.home.enter();
    cfg.repo = Some(m.root().join("new-repo"));
    let dir = |rel: &str| {
        let path = m.root().join(rel);
        std::fs::create_dir_all(&path).unwrap();
        path.to_str().unwrap().to_string()
    };
    // Claude's candidate overlaps `h` with its rules; Codex's is inside Claude's skills directory, clear of `h`.
    let (claude, codex) = (dir("cl"), dir("cl/skills/cx"));
    let mut config = read(&cfg.machine_config);
    config.push_str(&format!("[harnesses.h]\nskills = \"{claude}/rules\"\n"));
    std::fs::write(&cfg.machine_config, config).unwrap();
    let vars: std::collections::BTreeMap<String, String> =
        [("CLAUDE_CONFIG_DIR", &claude), ("CODEX_HOME", &codex)].map(|(k, v)| (k.to_string(), v.clone())).into();

    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let found =
            c.call::<ep::HarnessCandidates>((), &HarnessCandidatesRequest { vars: vars.clone() }).await.unwrap();
        let named: Vec<_> = found.iter().map(|f| (f.var.as_str(), f.warning.as_deref())).collect();
        assert_eq!(named, [("CLAUDE_CONFIG_DIR", Some("overlaps h")), ("CODEX_HOME", None)]);
        // The user turns `h` off and keeps only Codex's: Claude's, eligible now, doesn't claim its skills directory.
        c.call::<ep::SetSetupHarness>("h", &SetHarnessEnabled { enabled: false }).await.unwrap();
        let kept = CandidateSelection::Kept(vec![ReviewedCandidate::from(&found[1])]);
        let req = AdoptCandidatesRequest { vars: vars.clone(), adopt: kept };
        let adopted = c.adopt_candidates(&req).await.unwrap();
        let outcomes: Vec<_> = adopted.iter().map(|a| (a.candidate.var.as_str(), a.outcome.clone())).collect();
        assert_eq!(
            outcomes,
            [("CLAUDE_CONFIG_DIR", CandidateOutcome::Declined), ("CODEX_HOME", CandidateOutcome::Added)]
        );
        let config = read(&cfg.machine_config);
        assert!(config.contains(&format!("preset = \"codex\"\nhome = \"{codex}\"\n")), "{config}");
        assert!(!config.contains("preset = \"claude\""), "{config}");
    });
}

/// A pending Harness rename owns `machine.toml` until it finishes: adopting
/// candidates under it is refused as a whole, and writes nothing.
#[test]
fn candidates_are_not_adopted_under_a_pending_rename() {
    use sk1ll_core::Assignment;
    use sk1ll_core::harness_rename::{RenameIntent, RenameRequest};
    use sk1ll_daemon::local_api::{AdoptCandidatesRequest, CandidateSelection};

    let (m, mut cfg) = fixture();
    let _home = m.home.enter();
    cfg.repo = Some(m.root().join("new-repo"));
    let work = m.root().join(".claude_work");
    std::fs::create_dir_all(&work).unwrap();
    let vars = [("CLAUDE_CONFIG_DIR".to_string(), work.to_str().unwrap().to_string())].into();
    let before = read(&cfg.machine_config);

    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let request = RenameRequest { from: "agent".into(), to: "renamed".into(), replace: false };
        let assignment = Assignment::default();
        RenameIntent::prepare(&cfg.state_dir, &cfg.machine_config, m.repo.root(), request, &assignment, None).unwrap();
        let req = AdoptCandidatesRequest { vars, adopt: CandidateSelection::AllEligible };
        let error = c.adopt_candidates(&req).await.unwrap_err();
        assert_eq!(error.status, Some(409), "{error}");
        assert!(error.message.contains("pending Harness rename"), "{error}");
        assert_eq!(read(&cfg.machine_config), before);
    });
}

/// `sk1ll harnesses add --preset --home` and the GUI's instance dialog send
/// an `add` change: the engine derives the instance from `machine.toml`
/// (the same settings it suggests for that home), writes only `preset` and
/// `home`, and refuses what it can't add with the reason.
#[test]
fn an_add_change_is_derived_and_checked_by_the_engine() {
    use sk1ll_daemon::local_api::{HarnessChange, HarnessChangeRequest, InstanceRequest};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let home = m.root().join(".codex_2");
    std::fs::create_dir_all(&home).unwrap();
    let home = home.to_str().unwrap().to_string();
    let add = |name: &str, preset: &str, home: &str| HarnessChangeRequest {
        fingerprint: None,
        change: HarnessChange::Add {
            name: name.into(),
            preset: Some(preset.into()),
            home: Some(home.into()),
            skills: None,
            instructions: None,
            instructions_format: None,
            mode: None,
        },
        copy_assignment_from: None,
    };

    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let suggested = c
            .call::<ep::SuggestInstance>((), &InstanceRequest { preset: "codex".into(), home: home.clone() })
            .await
            .unwrap();
        assert_eq!(suggested.name, "codex_2");
        let mut req = add(&suggested.name, "codex", &home);
        let preview = c.preview_harness(&req).await.unwrap();
        assert_eq!(preview.after.as_ref(), Some(&suggested.harness));
        req.fingerprint = Some(preview.fingerprint);
        c.apply_harness(&req).await.unwrap();
        let config = read(&cfg.machine_config);
        assert!(config.ends_with(&format!("[harnesses.codex_2]\npreset = \"codex\"\nhome = \"{home}\"\n")), "{config}");

        // Refused with the reason: an unknown preset, a home that overlaps a Harness, a home that isn't one.
        for (req, why) in [
            (add("x", "nope", &home), "no preset `nope`"),
            (add("y", "claude", m.root().to_str().unwrap()), "`agent`"),
            (add("z", "claude", "relative"), "absolute"),
        ] {
            let error = c.preview_harness(&req).await.unwrap_err();
            assert_eq!(error.status, Some(400), "{error}");
            assert!(error.message.contains(why), "{why}: {error}");
        }
        let error = c
            .call::<ep::SuggestInstance>((), &InstanceRequest { preset: "codex".into(), home: "~".into() })
            .await
            .unwrap_err();
        assert_eq!(error.status, Some(400), "{error}");
        assert_eq!(read(&cfg.machine_config), config);
    });
}

#[test]
fn same_name_conflicts_are_diffed_and_resolved_independently() {
    use sk1ll_daemon::local_api::{ConflictDiffRequest, ConflictKind, ConflictTarget};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let skill = m.repo.write("personal/shared/SKILL.md", "Baseline skill\n");
    let rule = m.repo.write("instructions/shared.md", "Baseline rule\n");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let client = engine.client();
        client.sync(&Default::default()).await.unwrap();
        let harness_skill = placed(&m, "shared");
        let harness_rule = m.root().join("rules/shared.md");
        write(&harness_skill, "Harness skill\n");
        write(&harness_rule, "Harness rule\n");
        let target = |kind| ConflictTarget { harness: "agent".into(), name: "shared".into(), kind };
        for (kind, item, line) in [
            (ConflictKind::Skill, "skill:shared", "-Harness skill"),
            (ConflictKind::Rule, "rule:shared", "-Harness rule"),
        ] {
            let diff = client.call::<ep::ConflictDiff>((), &ConflictDiffRequest::Target(target(kind))).await.unwrap();
            assert_eq!(diff.item.to_string(), item);
            assert!(diff.diff.contains(line), "{}", diff.diff);
        }
        client.call::<ep::Overwrite>((), &target(ConflictKind::Skill)).await.unwrap();
        assert_eq!(read(&harness_skill), "Baseline skill\n");
        assert_eq!(read(&harness_rule), "Harness rule\n");
        assert!(read(&rule).contains("Baseline rule\n"));
        client.call::<ep::Adopt>((), &target(ConflictKind::Rule)).await.unwrap();
        assert!(read(&rule).contains("Harness rule\n"));
        assert_eq!(read(&skill), "Baseline skill\n");
    });
}

#[cfg(unix)]
#[test]
fn reviewed_commit_and_restore_refuse_edits_after_the_draft_read() {
    use sk1ll_daemon::local_api::{CommitRequest, RestoreRequest, ReviewedDraftItem};
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let path = m.repo.write("payload", "baseline\n");
    let head = m.repo.commit_all("Baseline");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let client = engine.client();
        let reviewed = || async {
            client
                .draft_fresh()
                .await
                .unwrap()
                .into_iter()
                .map(|entry| ReviewedDraftItem { item: entry.item, fingerprint: entry.fingerprint })
                .collect::<Vec<_>>()
        };
        let request_items = || vec!["other:payload".to_string()];
        for change in ["binary", "executable", "symlink", "deleted"] {
            fs::write(&path, [0, 1]).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            if change == "symlink" {
                fs::remove_file(&path).unwrap();
                symlink("first-target", &path).unwrap();
            }
            let review = Some(reviewed().await);
            match change {
                "binary" => fs::write(&path, [0, 2]).unwrap(),
                "executable" => fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap(),
                "symlink" => {
                    fs::remove_file(&path).unwrap();
                    symlink("second-target", &path).unwrap();
                }
                "deleted" => fs::remove_file(&path).unwrap(),
                _ => unreachable!(),
            }
            let expected = reviewed().await;
            assert_ne!(review.as_ref().unwrap(), &expected, "{change}");
            let commit = CommitRequest { items: request_items(), reviewed: review.clone(), ..Default::default() };
            let restore = RestoreRequest { items: request_items(), reviewed: review, ..Default::default() };
            for error in [
                client.call::<ep::Commit>((), &commit).await.unwrap_err(),
                client.call::<ep::Restore>((), &restore).await.unwrap_err(),
            ] {
                assert_eq!(error.status, Some(409), "{change}: {error}");
                assert!(error.message.contains("other:payload"), "{error}");
                assert_eq!(m.repo.head(), head);
                assert_eq!(reviewed().await, expected, "{change}: the rejected write changed the Draft");
            }
            client.call::<ep::Restore>((), &RestoreRequest { reviewed: Some(expected), ..restore }).await.unwrap();
            assert_eq!(read(&path), "baseline\n");
        }

        fs::write(&path, "reviewed\n").unwrap();
        let review = reviewed().await;
        let new_path = m.repo.write("unreviewed", "arrived after confirmation\n");
        let restore = RestoreRequest { all: true, reviewed: Some(review.clone()), ..Default::default() };
        let error = client.call::<ep::Restore>((), &restore).await.unwrap_err();
        assert_eq!(error.status, Some(409));
        assert!(error.message.contains("other:unreviewed"), "{error}");
        assert_eq!(read(&path), "reviewed\n");
        assert!(new_path.is_file());
        client
            .call::<ep::Commit>(
                (),
                &CommitRequest { items: request_items(), reviewed: Some(review), ..Default::default() },
            )
            .await
            .unwrap();
        assert_ne!(m.repo.head(), head);
        assert!(new_path.is_file());
    });
}

#[cfg(unix)]
#[test]
fn draft_snapshot_lists_quoted_paths_unreadable_files_and_a_nested_repo() {
    use sk1ll_daemon::local_api::ItemQuery;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let unusual = m.repo.root().join(OsStr::from_bytes(b"bad\xff.txt"));
    std::fs::write(&unusual, "first edit\n").unwrap();
    let nested = sk1ll_testkit::SkillsRepo::init(m.repo.root().join("nested"));
    let locked = m.repo.root().join("locked.txt");
    std::fs::write(&locked, "secret\n").unwrap();
    std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let client = engine.client();
        let draft = client.draft_fresh().await.unwrap();
        let unusual_item = r#"other:"bad\377.txt""#;
        let entry = draft.iter().find(|entry| entry.item.to_string() == unusual_item).unwrap();
        assert_eq!(entry.paths, [r#""bad\377.txt""#]);
        assert!(client.status().await.unwrap().report.drafts.contains(&entry.item));
        let diff = client.call::<ep::Diff>(&ItemQuery { item: unusual_item.into() }, &()).await.unwrap();
        assert!(diff.diff.contains("+first edit"), "{}", diff.diff);
        assert!(draft.iter().any(|entry| entry.paths == ["locked.txt"]), "{draft:?}");
        let nested_item = draft.iter().find(|entry| entry.paths.iter().any(|path| path.starts_with("nested"))).unwrap();
        nested.write("notes", "nested edit\n");
        let draft = client.draft_fresh().await.unwrap();
        let changed = draft.iter().find(|entry| entry.item == nested_item.item).unwrap();
        assert_ne!(changed.fingerprint, nested_item.fingerprint);
    });
}
