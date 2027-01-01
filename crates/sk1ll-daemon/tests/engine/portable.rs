//! This Machine's configuration as a file: what an export leaves out, and
//! what a restore does, also when it is stopped half-way.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use sk1ll_core::failpoints::{self, Action, Point};
use sk1ll_core::git::plumbing::set_harness_review;
use sk1ll_core::harness_rename::{RenameIntent, RenameRequest};
use sk1ll_core::portable::{KIND, PathMapping, Request};
use sk1ll_core::{Assignment, HarnessAssignment, ItemId, MachineConfig};
use sk1ll_daemon::client::Client;
use sk1ll_daemon::local::Engine;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    ActivityAction, ActivityQuery, AppPreferences, ExportConfigRequest, HarnessEffect, RestoreConfigPreview,
    RestoreConfigRequest, RestoredConfig, Theme,
};
use sk1ll_daemon::{Config, client};
use sk1ll_testkit::{Harness, Machine, Skill, read, write};

use super::{fixture, runtime, writer};

fn request(document: &str) -> RestoreConfigRequest {
    RestoreConfigRequest { request: Request { document: document.into(), ..Request::default() }, fingerprint: None }
}

async fn preview(c: &Client, req: &RestoreConfigRequest) -> client::Result<RestoreConfigPreview> {
    c.call::<ep::PreviewRestoreConfig>((), req).await
}

/// Previews and restores what was previewed.
async fn restore(c: &Client, req: &RestoreConfigRequest) -> client::Result<RestoredConfig> {
    let fingerprint = Some(preview(c, req).await?.fingerprint);
    c.call::<ep::RestoreConfig>((), &RestoreConfigRequest { fingerprint, ..req.clone() }).await
}

async fn export(c: &Client) -> String {
    c.call::<ep::ExportConfig>((), &ExportConfigRequest::default()).await.unwrap().text
}

fn id(text: &str) -> ItemId {
    ItemId::from_text(text).unwrap()
}

/// `agent` has `pdf` and not `web`.
fn with_items(m: &Machine, cfg: &Config) {
    for name in ["pdf", "web"] {
        m.repo.skill(Skill::new(name).id(name));
    }
    m.repo.commit_all("items");
    let mut assignment = Assignment::default();
    let mut agent = HarnessAssignment::uniform(true);
    agent.skills.insert(id("web"), false);
    assignment.harnesses.insert("agent".into(), agent);
    assignment.save(&cfg.assignment).unwrap();
}

/// Everything a Machine has that isn't its configuration, each with a value
/// that would be found.
#[test]
fn an_export_holds_nothing_that_is_this_machines_alone() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    with_items(&m, &cfg);
    let config = read(&cfg.machine_config).replace("id = \"test\"", "id = \"secret-name\"");
    write(&cfg.machine_config, &format!("# secret-comment\n{config}\n[backup]\nautomatic = true\n"));
    m.repo.git(&["remote", "add", "origin", "https://secret-user:secret-token@secret-backup.example/repo"]);
    write(&cfg.identity_path(), "{\"id\": \"secret-identity\"}");
    write(
        &cfg.peers_path(),
        r#"[{"id": "secret-peer", "name": "secret-peer-name", "key": "secret-key", "destinations": ["secret-host"],
            "stage": "linked", "may_manage": true}]"#,
    );
    write(&cfg.notifications_path(), "{\"secret\": \"secret-notice\"}");
    write(&cfg.config_copy(), "secret = \"secret-copy\"");
    write(&m.home.state_dir().join("activity.json"), "secret-activity");
    write(&m.home.state_dir().join("recovery/entry/content"), "secret-recovered");
    runtime(m.home.dirs()).block_on(async {
        let engine = Engine::for_tests(cfg.clone(), true, Duration::ZERO).unwrap();
        let app = AppPreferences { theme: Some(Theme::Dark), ..AppPreferences::default() };
        let exported =
            engine.client().call::<ep::ExportConfig>((), &ExportConfigRequest { app: Some(app) }).await.unwrap();
        let text = &exported.text;
        assert!(text.contains("theme = \"dark\"") && text.contains("[harnesses.agent]"), "{text}");
        assert!(text.contains("name = \"web\", id = \"web\", enabled = false"), "{text}");
        // The Harness's own path is configuration, and named as one to look at.
        assert!(exported.warnings.iter().any(|w| w.starts_with("agent uses /")), "{:?}", exported.warnings);
        let values: String = text.lines().filter(|line| !line.starts_with('#')).collect();
        let repo = m.repo.root().display().to_string();
        for left_out in ["secret", "may_manage", "automatic", "backup", "remote", "revision", &m.repo.head(), &repo] {
            assert!(!values.contains(left_out), "{left_out} in {text}");
        }
        assert!(!text.contains("secret"));
    });
}

#[test]
fn a_file_from_another_machine_is_restored_as_previewed() {
    let (there, there_cfg) = fixture();
    with_items(&there, &there_cfg);
    write(&there_cfg.machine_config, &format!("{}[notifications]\nenabled = false\n", read(&there_cfg.machine_config)));
    let file = {
        let _home = there.home.enter();
        runtime(there.home.dirs()).block_on(async { export(writer(&there_cfg).client()).await })
    };

    let (mut m, cfg) = fixture();
    m.add_harness(Harness::copy("own", m.root().join("own")));
    let _home = m.home.enter();
    with_items(&m, &cfg);
    Assignment::default().save(&cfg.assignment).unwrap();
    write(&cfg.machine_config, &format!("# mine\n{}", read(&cfg.machine_config)));
    let original = read(&cfg.machine_config);
    let mut req = request(&file);
    let map = |from: &std::path::Path, to: &str| PathMapping {
        from: from.display().to_string(),
        to: m.root().join(to).display().to_string(),
    };
    req.request.mappings = vec![map(there.root(), "moved")];
    runtime(m.home.dirs()).block_on(async {
        // A preview works beside another engine, and writes nothing.
        let reader = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        let seen = preview(reader.client(), &req).await.unwrap();
        assert_eq!(read(&cfg.machine_config), original);
        let engine = writer(&cfg);
        let c = engine.client();
        c.draft_fresh().await.unwrap();
        assert!(m.root().join("skills/web").exists());

        let seen_now = preview(c, &req).await.unwrap();
        assert_eq!(seen.harnesses.len(), seen_now.harnesses.len());
        let agent = seen_now.harnesses.iter().find(|h| h.name == "agent").unwrap();
        assert_eq!((agent.effect, &agent.problem), (HarnessEffect::Changed, &None));
        assert_eq!(seen_now.kept, ["own"]);
        assert_eq!(seen_now.placed.len(), 2, "both skills stay where agent was");
        assert_eq!(seen_now.sync.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["pdf"]);
        assert!(seen_now.app.is_none());

        // Not without the preview's fingerprint, nor once something it was made from changed.
        assert_eq!(c.call::<ep::RestoreConfig>((), &req).await.unwrap_err().status, Some(400));
        let stale = RestoreConfigRequest { fingerprint: Some(seen_now.fingerprint), ..req.clone() };
        c.set_harness_assignment("own", false).await.unwrap();
        assert_eq!(c.call::<ep::RestoreConfig>((), &stale).await.unwrap_err().status, Some(409));
        c.set_harness_assignment("own", true).await.unwrap();
        let fingerprint = Some(preview(c, &req).await.unwrap().fingerprint);
        let mut other = RestoreConfigRequest { fingerprint, ..req.clone() };
        other.request.parts.assignment = false;
        assert_eq!(c.call::<ep::RestoreConfig>((), &other).await.unwrap_err().status, Some(409));
        assert_eq!(read(&cfg.machine_config), original);

        let done = restore(c, &req).await.unwrap();
        assert!(done.complete && done.errors.is_empty() && done.paused.is_empty(), "{done:?}");
        assert_eq!(done.previous.as_ref(), Some(&cfg.config_copy()));
        assert_eq!(read(&cfg.config_copy()), original);
        assert!(!cfg.pending_config_copy().exists());
        assert!(read(&cfg.machine_config).starts_with("# mine\n"));
        assert!(!MachineConfig::load(&cfg.machine_config).unwrap().notifications.enabled);
        assert!(m.root().join("moved/skills/pdf").exists() && !m.root().join("moved/skills/web").exists());
        assert!(m.root().join("skills/web").exists(), "what was placed stays");
        assert!(m.root().join("own/web").exists());

        // The log has the move, and not that agent was off while it was made.
        let query = ActivityQuery { limit: Some(500), ..Default::default() };
        let log = c.call::<ep::Activity>(&query, &()).await.unwrap().entries;
        let about = |action| log.iter().filter(|entry| entry.action == action).count();
        assert_eq!(about(ActivityAction::HarnessChanged), 1);
        assert_eq!((about(ActivityAction::HarnessEnabled), about(ActivityAction::HarnessDisabled)), (0, 0));
        assert_eq!((about(ActivityAction::AssignmentRestored), about(ActivityAction::ConfigRestored)), (1, 1));

        // Restored: the same file changes nothing any more, and the export says the same.
        let again = preview(c, &req).await.unwrap();
        assert!(!again.assignment.unwrap().changed && again.sync.is_empty() && again.notifications.is_none());
        assert!(again.harnesses.iter().all(|h| h.effect == HarnessEffect::Unchanged));
        let back = Request { document: export(c).await, ..Request::default() };
        let back = preview(c, &RestoreConfigRequest { request: back, fingerprint: None }).await.unwrap();
        assert!(back.harnesses.iter().all(|h| h.effect == HarnessEffect::Unchanged));
    });
}

/// `agent` moves to `skills2` and gets `web` instead of `pdf`; `fresh` is
/// new and gets the same.
fn moving(m: &Machine) -> String {
    let (moved, fresh) = (m.root().join("skills2"), m.root().join("fresh"));
    let toggles = |name| {
        format!(
            "[assignment.harnesses.{name}]\nnew_skills_default = true\nnew_rules_default = true\n\
             skills = [{{ id = \"pdf\", enabled = false }}]\n"
        )
    };
    format!(
        "kind = \"{KIND}\"\nversion = 1\n[harnesses.agent]\nskills = {moved:?}\nmode = \"copy\"\n\
         [harnesses.fresh]\nskills = {fresh:?}\nmode = \"copy\"\n[assignment]\nnew_harnesses_default = true\n{}{}",
        toggles("agent"),
        toggles("fresh")
    )
}

/// Nothing is anywhere neither configuration has it.
fn nothing_unwanted(m: &Machine, at: &str) {
    for unwanted in ["skills/web", "skills2/pdf", "fresh/pdf"] {
        assert!(!m.root().join(unwanted).exists(), "{at}: {unwanted}");
    }
}

#[test]
fn a_restore_stopped_anywhere_places_nothing_unwanted_and_can_be_finished() {
    // Writing `machine.toml` with agent off, the Assignment, `machine.toml` as restored.
    let steps = [(Point::ConfigBeforePublish, 0), (Point::DaemonStoreBeforeSwap, 0), (Point::ConfigBeforePublish, 1)];
    for (stopped, (point, nth)) in steps.into_iter().enumerate() {
        let at = format!("{point:?} {nth}");
        let (m, cfg) = fixture();
        let _home = m.home.enter();
        with_items(&m, &cfg);
        let original = read(&cfg.machine_config);
        let req = request(&moving(&m));
        runtime(m.home.dirs()).block_on(async {
            {
                let engine = writer(&cfg);
                engine.client().draft_fresh().await.unwrap();
                let (reached, root) = (AtomicUsize::new(0), m.root().canonicalize().unwrap());
                let _crash = failpoints::install_shared(move |now, about| {
                    let mine = now == point && about.parent().is_some_and(|dir| dir.canonicalize().unwrap() == root);
                    if mine && reached.fetch_add(1, Ordering::SeqCst) == nth { Action::Crash } else { Action::Continue }
                });
                restore(engine.client(), &req).await.unwrap_err();
            }
            nothing_unwanted(&m, &at);
            let engine = writer(&cfg);
            let c = engine.client();
            c.draft_fresh().await.unwrap();
            nothing_unwanted(&m, &at);
            let on = MachineConfig::load(&cfg.machine_config).unwrap().harnesses();
            assert_eq!(on.contains_key("agent"), stopped == 0, "{at}");
            let seen = preview(c, &req).await.unwrap();
            assert!(seen.warnings.iter().any(|w| w.contains("stopped half-way")), "{at}: {:?}", seen.warnings);

            let done = restore(c, &req).await.unwrap();
            assert!(done.complete && done.errors.is_empty(), "{at}: {done:?}");
            nothing_unwanted(&m, &at);
            assert!(m.root().join("skills2/web").exists() && m.root().join("fresh/web").exists(), "{at}");
            assert_eq!(read(&cfg.config_copy()), original, "{at}: the copy is of before it all");
            assert!(preview(c, &req).await.unwrap().warnings.is_empty(), "{at}");
        });
    }
}

/// The Assignment is in its file, and its revision can't be recorded: the
/// old machine.toml would put `web` where `agent` was.
#[test]
fn an_assignment_written_without_its_revision_keeps_the_harness_off() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    with_items(&m, &cfg);
    let original = read(&cfg.machine_config);
    let req = request(&moving(&m));
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.draft_fresh().await.unwrap();
        // A preview of other placements is no preview of this.
        let stale =
            RestoreConfigRequest { fingerprint: Some(preview(c, &req).await.unwrap().fingerprint), ..req.clone() };
        m.repo.skill(Skill::new("late").id("late"));
        assert_eq!(c.call::<ep::RestoreConfig>((), &stale).await.unwrap_err().status, Some(409));
        assert_eq!(read(&cfg.machine_config), original);

        let record = cfg.assignment_revision_path();
        let (saved, at) = (std::fs::read(&record).unwrap(), record.clone());
        let hook = failpoints::once_shared(Point::DaemonStoreBeforeRecord, &cfg.assignment, move |_| {
            std::fs::remove_file(&at).unwrap();
            std::fs::create_dir(&at).unwrap();
        });
        let done = restore(c, &req).await.unwrap();
        drop(hook);
        assert!(!done.complete, "{done:?}");
        assert_eq!(
            (done.paused.as_slice(), done.previous.as_ref()),
            (&["agent".into()][..], Some(&cfg.pending_config_copy()))
        );
        nothing_unwanted(&m, "not recorded");
        std::fs::remove_dir(&record).unwrap();
        std::fs::write(&record, saved).unwrap();
        c.draft_fresh().await.unwrap();
        nothing_unwanted(&m, "synced");

        let done = restore(c, &req).await.unwrap();
        assert!(done.complete && done.errors.is_empty(), "{done:?}");
        assert!(m.root().join("skills2/web").exists());
        assert_eq!(read(&cfg.config_copy()), original);
        nothing_unwanted(&m, "finished");
    });
}

#[test]
fn a_restore_that_fails_half_way_says_what_it_did() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    with_items(&m, &cfg);
    let original = read(&cfg.machine_config);
    let req = request(&moving(&m));
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        c.draft_fresh().await.unwrap();

        // The Assignment is edited by hand as it is written: machine.toml goes back.
        let file = cfg.assignment.clone();
        let edited = Assignment { new_harnesses_default: false, ..Assignment::load(&file).unwrap() };
        let hook = failpoints::once_shared(Point::DaemonStoreBeforeSwap, &cfg.assignment, move |_| {
            edited.save(&file).unwrap();
        });
        let error = restore(c, &req).await.unwrap_err();
        drop(hook);
        assert_eq!(error.status, Some(409), "{error}");
        assert!(error.message.starts_with("nothing was restored: "), "{error}");
        assert_eq!(read(&cfg.machine_config), original);
        assert!(!cfg.pending_config_copy().exists());
        nothing_unwanted(&m, "taken back");

        // machine.toml is edited by hand meanwhile: the Assignment stands, agent is off.
        let config = cfg.machine_config.clone();
        let hook = failpoints::once_shared(Point::DaemonStoreBeforeSwap, &cfg.assignment, move |_| {
            write(&config, &format!("{}# by hand\n", read(&config)));
        });
        let done = restore(c, &req).await.unwrap();
        drop(hook);
        assert!(!done.complete);
        assert_eq!(done.paused, ["agent"]);
        assert_eq!(done.previous.as_ref(), Some(&cfg.pending_config_copy()));
        assert_eq!(read(&cfg.pending_config_copy()), original);
        assert!(done.errors[0].contains("the Assignment is restored, but machine.toml is not"), "{done:?}");
        assert!(read(&cfg.machine_config).ends_with("# by hand\n"));
        assert!(
            !Assignment::load(&cfg.assignment)
                .unwrap()
                .harness("agent")
                .skill_enabled(Some(&id("pdf")), &Default::default())
        );
        nothing_unwanted(&m, "left off");

        let done = restore(c, &req).await.unwrap();
        assert!(done.complete, "{done:?}");
        assert!(read(&cfg.machine_config).contains("# by hand"));
        assert_eq!(read(&cfg.config_copy()), original);
    });
}

#[test]
fn a_restore_waits_for_a_rename_and_a_repo_and_leaves_the_review_to_the_user() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    with_items(&m, &cfg);
    let req = request(&moving(&m));
    runtime(m.home.dirs()).block_on(async {
        // A repo from elsewhere, not confirmed yet: configured, nothing placed.
        set_harness_review(m.repo.root(), true).unwrap();
        {
            let engine = writer(&cfg);
            let c = engine.client();
            let seen = preview(c, &req).await.unwrap();
            assert!(seen.warnings.iter().any(|w| w.contains("confirm")), "{:?}", seen.warnings);
            assert!(restore(c, &req).await.unwrap().complete);
            assert!(!m.root().join("skills2").exists() && !m.root().join("fresh").exists());
            assert!(c.status().await.unwrap().review_harnesses);
            c.call::<ep::ConfirmHarnesses>((), &()).await.unwrap();
            assert!(m.root().join("skills2/web").exists());
            nothing_unwanted(&m, "confirmed");
        }

        // A pending rename, seen by a reader: a writer finishes it on its own.
        let rename = RenameRequest { from: "agent".into(), to: "renamed".into(), replace: false };
        let assignment = Assignment::load(&cfg.assignment).unwrap();
        RenameIntent::prepare(&cfg.state_dir, &cfg.machine_config, m.repo.root(), rename, &assignment).unwrap();
        let reader = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        let error = preview(reader.client(), &req).await.unwrap_err();
        assert_eq!(error.status, Some(409));
        assert!(error.message.contains("finish the pending Harness rename from `agent` to `renamed`"), "{error}");
        let writing = writer(&cfg);
        assert_eq!(restore(writing.client(), &req).await.unwrap_err().status, Some(409));
        drop(writing);

        std::fs::remove_dir_all(m.repo.root()).unwrap();
        let engine = writer(&cfg);
        for error in [
            preview(engine.client(), &req).await.unwrap_err(),
            engine.client().call::<ep::ExportConfig>((), &ExportConfigRequest::default()).await.unwrap_err(),
        ] {
            assert_eq!(error.status, Some(409));
            assert!(error.message.contains("no skills repo yet"), "{error}");
        }
    });
}

#[test]
fn a_bad_file_is_the_clients_mistake() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let large = "\"\n".repeat(sk1ll_core::portable::MAX_BYTES / 2 + 1);
        for (document, why) in [
            ("nonsense", "not a sk1ll configuration file"),
            (&format!("kind = \"{KIND}\"\nversion = 9\n"), "format version 9"),
            (&large, "too large"),
        ] {
            let error = preview(engine.client(), &request(document)).await.unwrap_err();
            assert_eq!(error.status, Some(400), "{error}");
            assert!(error.message.contains(why), "{error}");
        }
        let blocked = request(&format!("kind = \"{KIND}\"\nversion = 1\n[harnesses.x]\nskills = \"nowhere\"\n"));
        assert_eq!(restore(engine.client(), &blocked).await.unwrap_err().status, Some(400));
    });
}

#[test]
fn a_restore_adds_to_the_librarys_marks_as_previewed() {
    use sk1ll_daemon::local_api::EditLibrary;
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    with_items(&m, &cfg);
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let edit = |edit: EditLibrary| async move { c.call::<ep::EditLibrary>((), &edit).await.unwrap() };
        edit(EditLibrary { favorite: vec![id("pdf")], pin: vec![id("web")], ..Default::default() }).await;
        let file = export(c).await;
        assert!(file.contains("name = \"pdf\", id = \"pdf\" }"), "{file}");
        let same = preview(c, &request(&file)).await.unwrap();
        assert!(same.contents.library && !same.library.unwrap().changes());

        let other = EditLibrary { unfavorite: vec![id("pdf")], unpin: vec![id("web")], ..Default::default() };
        edit(EditLibrary { pin: vec![id("pdf")], ..other }).await;
        let seen = preview(c, &request(&file)).await.unwrap();
        let library = seen.library.as_ref().unwrap();
        assert_eq!((library.favorites.len(), library.pins[0].name.as_deref()), (1, Some("web")));
        // A mark set since the preview makes it another restore.
        edit(EditLibrary { favorite: vec![id("web")], ..Default::default() }).await;
        let stale = RestoreConfigRequest { fingerprint: Some(seen.fingerprint), ..request(&file) };
        assert_eq!(c.call::<ep::RestoreConfig>((), &stale).await.unwrap_err().status, Some(409));

        let mut without = request(&file);
        without.request.parts.library = false;
        assert_eq!(preview(c, &without).await.unwrap().library, None);
        let done = restore(c, &request(&file)).await.unwrap();
        assert!(done.complete && done.errors.is_empty(), "{done:?}");
        let marks = c.call::<ep::Library>((), &()).await.unwrap().marks;
        assert_eq!((marks.favorites, marks.pins), (vec![id("pdf"), id("web")], vec![id("pdf"), id("web")]));
    });
}
