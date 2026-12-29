use std::time::Duration;

use sk1ll_core::recovery::{Listed, Reason};
use sk1ll_daemon::local::Engine;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    ConflictKind, ConflictTarget, DiscardReviewed, ExportRecovered, Fresh, RecoveryQuery, RecoverySelection,
    RestoreRecovered,
};
use sk1ll_testkit::{Skill, read, write};

use super::{fixture, placed, runtime, writer};

/// Each engine operation is one group; a selection is previewed by any
/// engine and changed only as previewed, by one that may.
#[test]
fn recovery_is_managed_by_operation() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    for name in ["pdf", "web"] {
        m.repo.skill(Skill::new(name).id(name).description(None).body("One."));
    }
    m.repo.commit_all("skills");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let groups = async |query: RecoveryQuery| {
            c.call::<ep::Recovery>(&RecoveryQuery { fresh: true, ..query }, &()).await.unwrap()
        };
        assert_eq!(groups(RecoveryQuery::default()).await.total, 0);
        // The one reconcile after both edits.
        for name in ["pdf", "web"] {
            m.repo.skill(Skill::new(name).id(name).description(None).body("Two."));
        }
        let synced = groups(RecoveryQuery { sizes: true, ..Default::default() }).await;
        assert_eq!(synced.groups.len(), 1, "{synced:?}");
        assert_eq!((synced.groups[0].reason, synced.groups[0].entries.len()), (Reason::Sync, 2));
        assert!(synced.total_usage.unwrap().bytes > 0 && synced.usage == synced.total_usage);
        // The listing of single entries is of the same.
        let entries = c.call::<ep::Recovered>(Fresh::default(), &()).await.unwrap();
        let views: Vec<_> = synced.groups[0].entries.iter().map(|entry| entry.view.clone()).collect();
        assert_eq!(entries, views);

        m.repo.commit_all("updates");
        write(&placed(&m, "pdf"), "By hand.");
        let target = ConflictTarget { harness: "agent".into(), name: "pdf".into(), kind: ConflictKind::Skill };
        c.call::<ep::Overwrite>((), &target).await.unwrap();
        let forced = groups(RecoveryQuery { reason: Some(Reason::ForcedSync), ..Default::default() }).await;
        let [group] = &forced.groups[..] else { panic!("{forced:?}") };
        let select = RecoverySelection { groups: vec![group.id.clone()], ..Default::default() };

        let missing = RecoverySelection { groups: vec!["nope".into()], ..Default::default() };
        let error = c.call::<ep::PreviewRecoveryRestore>((), &missing).await.unwrap_err();
        assert_eq!(error.status, Some(404));

        // An engine that only reads lists and previews.
        let plan = {
            let reader = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
            let r = reader.client();
            assert_eq!(r.call::<ep::Recovery>(&RecoveryQuery::default(), &()).await.unwrap().total, 3);
            r.call::<ep::PreviewRecoveryDiscard>((), &select).await.unwrap();
            let plan = r.call::<ep::PreviewRecoveryRestore>((), &select).await.unwrap();
            let ids = plan.entries.iter().map(|step| step.id.clone()).collect();
            let request = RestoreRecovered { ids, fingerprint: plan.fingerprint.clone() };
            assert_eq!(r.call::<ep::RestoreRecovered>((), &request).await.unwrap_err().status, Some(409));
            plan
        };

        let ids: Vec<String> = plan.entries.iter().map(|step| step.id.clone()).collect();
        let stale = RestoreRecovered { ids: ids.clone(), fingerprint: "stale".into() };
        assert_eq!(c.call::<ep::RestoreRecovered>((), &stale).await.unwrap_err().status, Some(409));
        let export = |dest| ExportRecovered { select: select.clone(), dest };
        let inside = m.root().join("skills/export");
        assert_eq!(c.call::<ep::ExportRecovered>((), &export(inside)).await.unwrap_err().status, Some(400));
        let outside = m.root().join("export");
        assert_eq!(c.call::<ep::ExportRecovered>((), &export(outside.clone())).await.unwrap().entries.len(), 1);
        assert!(outside.join("manifest.json").is_file());

        let request = RestoreRecovered { ids, fingerprint: plan.fingerprint };
        let restored = c.call::<ep::RestoreRecovered>((), &request).await.unwrap();
        assert!(restored[0].target.is_some() && !restored[0].kept, "{restored:?}");
        assert_eq!(read(&m.repo.root().join("personal/pdf/SKILL.md")), "By hand.");

        let all = RecoverySelection { all: true, ..Default::default() };
        let plan = c.call::<ep::PreviewRecoveryDiscard>((), &all).await.unwrap();
        let entries: Vec<Listed> =
            plan.entries.into_iter().map(|step| Listed { id: step.id, fingerprint: step.fingerprint }).collect();
        let request = DiscardReviewed { entries, only_copies: true };
        let results = c.call::<ep::DiscardReviewed>((), &request).await.unwrap();
        assert!(results.iter().all(|result| result.error.is_none()), "{results:?}");
        assert_eq!(groups(RecoveryQuery::default()).await.total, 0);
    });
}
