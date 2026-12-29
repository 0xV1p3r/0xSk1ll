use super::*;
use sk1ll_core::content::ContentType;

const COMMIT: &str = "9f3c2a17d4e1b8a05c6d7e8f90a1b2c3d4e5f607";

fn revision(change: RevisionChange) -> Revision {
    Revision {
        commit: COMMIT.into(),
        at: 1_760_000_000,
        subject: "commit deploy from laptop".into(),
        author: "sk1ll".into(),
        email: "sk1ll@laptop".into(),
        machine: Some(CommitMachine { name: "laptop".into(), source: MachineSource::Author }),
        change,
        item: item("skill:deploy"),
        kind: ContentType::Personal,
        previous: None,
        matched_by: MatchedBy::Id,
        merge: false,
    }
}

pub fn golden() -> Value {
    let renamed = Revision { previous: Some(item("skill:ship")), ..revision(RevisionChange::Renamed) };
    let unknown =
        Revision { machine: None, matched_by: MatchedBy::Path, merge: true, ..revision(RevisionChange::Modified) };
    let history = ItemHistory {
        key: "01J0DEPLOY".into(),
        id: Some(id("01J0DEPLOY")),
        item: item("skill:deploy"),
        kind: ContentType::Personal,
        exists: true,
        draft: true,
        total: 9,
        revisions: vec![renamed, unknown],
        next: Some(COMMIT.into()),
        ambiguous: false,
    };
    let without_id = ItemHistory {
        key: "path:instructions/style".into(),
        id: None,
        item: item("rule:style"),
        kind: ContentType::Rule,
        exists: false,
        draft: false,
        total: 0,
        revisions: vec![],
        next: None,
        ambiguous: true,
    };
    let deleted = DeletedItem {
        key: "01J0DEPLOY".into(),
        id: Some(id("01J0DEPLOY")),
        item: item("skill:deploy"),
        kind: ContentType::Personal,
        in_draft: false,
        deleted: Some(revision(RevisionChange::Deleted)),
        last_commit: COMMIT.into(),
    };
    let in_draft = DeletedItem { id: None, in_draft: true, deleted: None, ..deleted.clone() };
    let restore =
        RestoreRevision { item: "01J0DEPLOY".into(), commit: COMMIT.into(), name: Some("deploy-again".into()) };
    let blockers = [
        BlockerKind::PullPending,
        BlockerKind::NameTaken,
        BlockerKind::InTheWay,
        BlockerKind::Staged,
        BlockerKind::Unsupported,
        BlockerKind::Unchanged,
    ];
    json!({
        "item_history": sample(vec![history, without_id]),
        "revision_change": by_name([
            RevisionChange::Added,
            RevisionChange::Modified,
            RevisionChange::Renamed,
            RevisionChange::Deleted,
        ]),
        "matched_by": by_name([MatchedBy::Id, MatchedBy::Path]),
        "machine_source": by_name([MachineSource::Author, MachineSource::Message]),
        "history_query": sample(HistoryQuery { item: "skill:deploy".into(), after: Some(COMMIT.into()), limit: Some(50) }),
        "deleted_item": sample(vec![deleted, in_draft]),
        "compare_query": sample(CompareQuery { item: "skill:deploy".into(), from: COMMIT.into(), to: Some(COMMIT.into()) }),
        "comparison": sample(Comparison {
            before: Some(item("skill:ship")),
            after: None,
            diff: "@@ -1 +0,0 @@\n-Ship it.\n".into(),
            too_large: vec!["model.bin".into()],
        }),
        "restore_revision": sample(restore.clone()),
        "blocker_kind": by_name(blockers),
        "restore_preview": sample(RestorePreview {
            item: item("skill:deploy-again"),
            kind: ContentType::Personal,
            id: Some(id("01J0DEPLOY")),
            commit: COMMIT.into(),
            was: item("skill:deploy"),
            deleted: true,
            added: vec!["SKILL.md".into()],
            changed: vec!["run.sh".into()],
            removed: vec!["old.md".into()],
            import_entry: false,
            diff: "@@ -0,0 +1 @@\n+Ship it.\n".into(),
            too_large: vec!["model.bin".into()],
            replaces_draft: true,
            blockers: vec![Blocker {
                kind: BlockerKind::NameTaken,
                message: "The name `deploy-again` is taken. Give it another".into(),
            }],
            fingerprint: "sha256:1f2e".into(),
        }),
        "restore_revision_request": sample(RestoreRevisionRequest {
            revision: restore,
            fingerprint: "sha256:1f2e".into(),
            replace_draft: true,
        }),
        "restored_revision": sample(RestoredRevision {
            item: item("skill:deploy-again"),
            id: Some(id("01J0DEPLOY")),
            commit: COMMIT.into(),
            recovered: vec!["r-1".into()],
            left: vec!["SKILL.md".into()],
        }),
    })
}
