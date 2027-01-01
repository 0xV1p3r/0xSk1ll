use super::*;

fn change() -> AssignmentChangeView {
    AssignmentChangeView {
        revision: 43,
        previous: Some(42),
        at: 1_700_000_000,
        origin: Some(AssignmentOrigin::Local),
        renamed: Some(HarnessRenamed { from: "claude".into(), to: "claude_2".into() }),
        harnesses: vec!["claude".into()],
        items: vec![
            AssignedItem { id: id("01J0DEPLOY"), item: Some(item("skill:deploy")) },
            AssignedItem { id: id("01J0GONE"), item: None },
        ],
        collections: vec![ChangedCollection { id: id("01J0RELEASE"), name: Some("Release work".into()) }],
        values: 3,
        complete: true,
    }
}

fn comparison() -> AssignmentComparison {
    let default = Some(DefaultChange { before: true, after: false });
    let harness = HarnessComparison {
        harness: "claude".into(),
        here: true,
        own_before: false,
        own_after: true,
        new_skills_default: default,
        new_rules_default: None,
        collections: vec![CollectionChange {
            id: id("01J0RELEASE"),
            name: Some("Release work".into()),
            before: None,
            after: Some(true),
        }],
        items: vec![ItemToggleChange {
            item: AssignedItem { id: id("01J0DEPLOY"), item: Some(item("skill:deploy")) },
            kind: ToggleKind::Skill,
            before: None,
            after: Some(false),
            on_before: true,
            on_after: false,
        }],
    };
    AssignmentComparison {
        from: 42,
        to: 43,
        renamed: vec![HarnessRenamed { from: "claude".into(), to: "claude_2".into() }],
        new_harnesses_default: default,
        harnesses: vec![harness],
    }
}

pub fn golden() -> Value {
    let start = AssignmentChangeView { previous: None, origin: None, renamed: None, ..change() };
    let machine = MachineName { id: "peer-laptop".into(), name: "laptop".into() };
    let origins = [
        AssignmentOrigin::Local,
        AssignmentOrigin::HandEdit,
        AssignmentOrigin::Peer { machine },
        AssignmentOrigin::Undo { revision: 42 },
        AssignmentOrigin::Restore,
        AssignmentOrigin::MachineConfig,
    ];
    let kinds =
        origins.iter().map(|origin| AssignmentOriginKind::of(Some(origin))).chain([AssignmentOriginKind::Unknown]);
    json!({
        "origin_kind": by_name(kinds),
        "origin": by_tag("by", origins.clone()),
        "query": sample(AssignmentHistoryQuery {
            before: Some(43),
            limit: Some(50),
            origin: Some(AssignmentOriginKind::Local),
            harness: Some("claude".into()),
            item: Some("skill:deploy".into()),
        }),
        "history": sample(AssignmentHistory {
            changes: vec![change(), start],
            more: true,
            revision: 43,
            problem: Some("some of the Assignment history could not be read (1 in all)".into()),
        }),
        "details": sample(AssignmentChangeDetails { change: change(), comparison: Some(comparison()) }),
        "point": by_tag("at", [
            AssignmentPoint::Now,
            AssignmentPoint::Revision { revision: 42 },
            AssignmentPoint::Snapshot { name: "work".into() },
        ]),
        "snapshots": sample(vec![NamedAssignment { name: "work".into(), at: 1_700_000_000, revision: 42 }]),
        "target": by_tag("what", [
            RestoreTarget::Undo { revision: 42 },
            RestoreTarget::Revision { revision: 42 },
            RestoreTarget::Snapshot { name: "work".into() },
        ]),
        "restore": sample(RestoreAssignmentRequest {
            target: RestoreTarget::Undo { revision: 42 },
            include: vec![AssignmentToggle { harness: "claude".into(), kind: ToggleKind::Skill, id: id("01J0DEPLOY") }],
            fingerprint: Some("sha256:ab".into()),
        }),
        "preview": sample(AssignmentRestorePreview {
            fingerprint: "sha256:ab".into(),
            changes: comparison(),
            changed_since: vec![ChangedSince {
                harness: "claude".into(),
                kind: ToggleKind::Skill,
                item: AssignedItem { id: id("01J0DEPLOY"), item: None },
                collection: Some("Release work".into()),
                before: None,
                now: Some(true),
                included: false,
            }],
            missing_harnesses: vec!["old".into()],
            new_harnesses: vec!["codex".into()],
            placements: Some(vec![placement("create", None)]),
        }),
    })
}
