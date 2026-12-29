//! An item's history through the local API: reading it writes nothing, and
//! a restored item is the same one to this Machine, toggles and tags too.
use sk1ll_core::{Assignment, HarnessAssignment, ItemRef};
use sk1ll_daemon::client::ClientError;
use sk1ll_daemon::local_api::{
    BlockerKind, CompareQuery, EditTags, HistoryQuery, MachineSource, RestoreRevision, RestoreRevisionRequest,
};
use sk1ll_testkit::Skill;

use super::*;

fn query(item: &str) -> HistoryQuery {
    HistoryQuery { item: item.into(), ..Default::default() }
}

fn status<T: std::fmt::Debug>(result: Result<T, ClientError>) -> Option<u16> {
    result.unwrap_err().status
}

#[test]
fn a_restored_item_gets_its_toggles_and_tags_back() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id").body("One."));
    m.repo.skill(Skill::new("web").id("web-id").body("Web."));
    m.repo.commit_all("add");
    let mut assignment = Assignment::default();
    let mut agent = HarnessAssignment::all_off();
    agent.skills.insert("pdf-id".parse().unwrap(), true);
    assignment.harnesses.insert("agent".into(), agent);
    assignment.save(&cfg.assignment).unwrap();

    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let item = ItemRef::Skill("pdf".into());
        c.call::<ep::EditTags>((), &EditTags { item: item.clone(), add: vec!["docs".into()], remove: vec![] })
            .await
            .unwrap();
        m.repo.commit_all("tag");
        c.sync(&Default::default()).await.unwrap();
        assert!(placed(&m, "pdf").exists() && !placed(&m, "web").exists());

        std::fs::remove_dir_all(m.repo.root().join("personal/pdf")).unwrap();
        m.repo.git(&["add", "-A"]);
        m.repo.git(&["-c", "user.name=my laptop", "-c", "user.email=sk1ll@my-laptop", "commit", "-qm", "clean up"]);
        c.sync(&Default::default()).await.unwrap();
        assert!(!placed(&m, "pdf").exists());

        let deleted = c.call::<ep::DeletedItems>((), &()).await.unwrap().remove(0);
        let machine = deleted.deleted.as_ref().unwrap().machine.clone().unwrap();
        assert_eq!((machine.name.as_str(), machine.source), ("my laptop", MachineSource::Author));
        let revision = RestoreRevision { item: deleted.key.clone(), commit: deleted.last_commit.clone(), name: None };
        let preview = c.call::<ep::PreviewRestoreRevision>(&revision, &()).await.unwrap();
        let mut request =
            RestoreRevisionRequest { revision, fingerprint: preview.fingerprint.clone(), replace_draft: false };
        let head = m.repo.head();
        let done = c.call::<ep::RestoreRevision>((), &request).await.unwrap();
        assert_eq!((done.item, done.id), (item.clone(), Some("pdf-id".parse().unwrap())));
        assert_eq!(m.repo.head(), head);
        // The restore's own reconcile placed it, as its toggle says.
        assert!(placed(&m, "pdf").exists() && !placed(&m, "web").exists());
        let entries = c.call::<ep::Skills>((), &()).await.unwrap();
        assert_eq!(entries.iter().find(|e| e.item.as_ref() == Some(&item)).unwrap().tags, ["docs"]);
        let draft = c.draft_fresh().await.unwrap();
        assert_eq!(draft.iter().map(|d| d.item.clone()).collect::<Vec<_>>(), [item]);

        // Seen once, restored once.
        assert_eq!(status(c.call::<ep::RestoreRevision>((), &request).await), Some(409));
        // An edit since: refused until told to replace it, which keeps it.
        let file = m.repo.root().join("personal/pdf/SKILL.md");
        write(&file, "my edit");
        let preview = c.call::<ep::PreviewRestoreRevision>(&request.revision, &()).await.unwrap();
        assert!(preview.replaces_draft && preview.blockers.is_empty());
        request.fingerprint = preview.fingerprint;
        assert_eq!(status(c.call::<ep::RestoreRevision>((), &request).await), Some(409));
        assert_eq!(read(&file), "my edit");
        request.replace_draft = true;
        let done = c.call::<ep::RestoreRevision>((), &request).await.unwrap();
        let recovered = c.recovered().await.unwrap();
        assert_eq!(done.recovered.len(), 1);
        assert!(recovered.iter().any(|e| e.id.as_ref() == Some(&done.recovered[0])), "{recovered:?}");
        // The user chose this, so it is no conflict.
        assert!(c.call::<ep::Conflicts>(sk1ll_daemon::local_api::Fresh { fresh: true }, &()).await.unwrap().is_empty());
        c.call::<ep::AdoptDisplaced>(&done.recovered[0], &()).await.unwrap_err();
        assert!(read(&file).contains("One."));
    });
}

/// Everything but the restore works beside another engine, writing nothing,
/// and an interrupted restore is finished by the next engine's reconcile.
#[test]
fn reads_need_no_engine_and_a_new_engine_finishes_an_interrupted_restore() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf-id").body("One."));
    m.repo.commit_all("add");
    m.repo.skill(Skill::new("pdf").id("pdf-id").body("Two."));
    m.repo.commit_all("edit");
    let first = m.repo.git(&["rev-parse", "HEAD~1"]);
    let revision = RestoreRevision { item: "pdf".into(), commit: first.clone(), name: None };
    let (rt, before) = (runtime(m.home.dirs()), m.repo.git(&["status", "--porcelain", "--ignored"]));
    let preview = rt.block_on(async {
        let reader = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        let c = reader.client();
        let page = c.call::<ep::ItemHistory>(&HistoryQuery { limit: Some(1), ..query("pdf") }, &()).await.unwrap();
        assert_eq!((page.total, page.revisions.len(), page.revisions[0].subject.as_str()), (2, 1, "edit"));
        let after = HistoryQuery { after: page.next, ..query(&page.key) };
        assert_eq!(c.call::<ep::ItemHistory>(&after, &()).await.unwrap().revisions[0].commit, first);
        assert!(c.call::<ep::DeletedItems>((), &()).await.unwrap().is_empty());
        let compare = CompareQuery { item: "pdf".into(), from: first.clone(), to: None };
        let diff = c.call::<ep::CompareRevisions>(&compare, &()).await.unwrap().diff;
        assert!(diff.contains("-One.") && diff.contains("+Two."), "{diff}");
        assert_eq!(status(c.call::<ep::ItemHistory>(&query("nope"), &()).await), Some(400));
        let preview = c.call::<ep::PreviewRestoreRevision>(&revision, &()).await.unwrap();
        let latest = RestoreRevision { commit: m.repo.head(), ..revision.clone() };
        let same = c.call::<ep::PreviewRestoreRevision>(&latest, &()).await.unwrap();
        assert_eq!(same.blockers[0].kind, BlockerKind::Unchanged);
        let request =
            RestoreRevisionRequest { revision, fingerprint: preview.fingerprint.clone(), replace_draft: false };
        assert!(c.call::<ep::RestoreRevision>((), &request).await.is_err(), "a reader changes nothing");
        preview
    });
    assert_eq!(m.repo.git(&["status", "--porcelain", "--ignored"]), before);

    let lock = sk1ll_core::EngineLock::acquire(m.repo.root()).unwrap();
    let revision = RestoreRevision { item: "pdf".into(), commit: first, name: None };
    failpoints::scoped(
        |point, _| match point {
            failpoints::Point::ItemRestoreFile => failpoints::Action::Crash,
            _ => failpoints::Action::Continue,
        },
        || {
            failpoints::catch(|| {
                sk1ll_core::history::restore_revision(&m.repo.open(), &lock, &revision, &preview.fingerprint, false)
            })
            .unwrap_err()
        },
    );
    drop(lock);
    let file = m.repo.root().join("personal/pdf/SKILL.md");
    assert!(read(&file).contains("Two."));
    rt.block_on(async {
        let engine = writer(&cfg);
        engine.client().sync(&Default::default()).await.unwrap();
        assert!(read(&file).contains("One.") && read(&placed(&m, "pdf")).contains("One."));
    });
}

/// While an interrupted restore can't be finished, the half of it that is
/// there goes into no Harness; once it is, it is logged like any other.
#[test]
fn half_a_restore_is_never_placed() {
    use std::os::unix::fs::PermissionsExt;
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    let dir = m.repo.root().join("personal/pdf");
    let revision = |n: &str| {
        m.repo.skill(Skill::new("pdf").id("pdf-id").body(n));
        write(&dir.join("sub/z.md"), n);
        m.repo.commit_all(n)
    };
    let first = revision("One.");
    revision("Two.");
    let rt = runtime(m.home.dirs());
    rt.block_on(async { writer(&cfg).client().sync(&Default::default()).await.unwrap() });
    let there = placed(&m, "pdf");
    let z = there.parent().unwrap().join("sub/z.md");
    assert!(read(&there).contains("Two.") && read(&z).contains("Two."));

    let lock = sk1ll_core::EngineLock::acquire(m.repo.root()).unwrap();
    let revision = RestoreRevision { item: "pdf".into(), commit: first.trim().into(), name: None };
    let fingerprint = sk1ll_core::history::preview_restore(&m.repo.open(), &revision).unwrap().fingerprint;
    let mut files = 0;
    failpoints::scoped(
        move |point, _| {
            files += usize::from(point == failpoints::Point::ItemRestoreFile);
            if files == 2 { failpoints::Action::Crash } else { failpoints::Action::Continue }
        },
        || {
            failpoints::catch(|| {
                sk1ll_core::history::restore_revision(&m.repo.open(), &lock, &revision, &fingerprint, false)
            })
            .unwrap_err()
        },
    );
    drop(lock);
    assert!(read(&dir.join("SKILL.md")).contains("One.") && read(&dir.join("sub/z.md")).contains("Two."));

    let mode = |mode| std::fs::set_permissions(dir.join("sub"), std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    rt.block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let _ = c.sync(&Default::default()).await;
        assert!(read(&there).contains("Two.") && read(&z).contains("Two."), "nothing was placed");
        mode(0o755);
        c.sync(&Default::default()).await.unwrap();
        assert!(read(&there).contains("One.") && read(&z).contains("One."));
        let log = c.call::<ep::Activity>(&Default::default(), &()).await.unwrap().entries;
        let restored: Vec<_> =
            log.iter().filter(|e| e.action == sk1ll_daemon::local_api::ActivityAction::ItemRestored).collect();
        assert_eq!(restored.len(), 1, "{log:?}");
        assert_eq!(restored[0].commit.as_deref(), Some(first.trim()));
    });
}
