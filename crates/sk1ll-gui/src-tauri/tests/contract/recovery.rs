use super::*;

use sk1ll_core::recovery::{
    Destination, DiscardPlan, DiscardStep, Discarded, ExportedEntry, Kind, Listed, Reason, RestorePlan, RestoreStep,
    Restored, Usage,
};

fn step(holds: Option<Destination>) -> RestoreStep {
    RestoreStep {
        id: "1760000000000-claude-notes".into(),
        item: item("skill:notes"),
        harness: "claude".into(),
        target: Some("/home/dev/skills/personal/notes".into()),
        holds,
        changed_since: Some(true),
        refused: Some("skill:notes has Draft changes".into()),
        same_place: vec!["1760000000001-codex-notes".into()],
    }
}

pub fn golden() -> Value {
    let usage = Usage { bytes: 12288, shared: 4096, unknown: 1 };
    let view = ConflictView {
        kind: Some("displaced".into()),
        id: Some("1760000000000-claude-notes".into()),
        path: Some("/home/dev/.claude/skills/.sk1ll-tmp/displaced/1760000000000-claude-notes/content".into()),
        displaced_at: Some(1_760_000_000),
        detected_at: None,
        conflict_kind: None,
        overwritable: None,
        changed: true,
        source: Some(RecoverySource::Harness),
        state: Some(RecoveryState::Changed),
        ..conflict()
    };
    let entry = RecoveredEntry { view, item_id: Some(id("01J0NOTES")), usage: Some(usage) };
    let group = RecoveryGroup {
        id: "01K7OPERATION".into(),
        reason: Reason::Sync,
        at: 1_760_000_000,
        harnesses: vec!["claude".into()],
        items: vec![item("skill:notes")],
        entries: vec![entry],
        hidden: 1,
        usage: Some(usage),
    };
    let discard = DiscardStep {
        id: "1760000000000-claude-notes".into(),
        item: item("skill:notes"),
        harness: "claude".into(),
        state: RecoveryState::Changed,
        only_copy: true,
        usage,
        refused: Some("pull pending".into()),
        fingerprint: "ab12".into(),
    };
    let exported = ExportedEntry {
        id: "1760000000000-claude-notes".into(),
        item: item("skill:notes"),
        item_id: Some(id("01J0NOTES")),
        kind: Kind::Skill,
        harness: "claude".into(),
        reason: Reason::Sync,
        operation: Some("01K7OPERATION".into()),
        displaced_at: 1_760_000_000,
        state: RecoveryState::Changed,
        original_path: "~/.claude/skills/notes".into(),
        path: "1760000000000-claude-notes/notes".into(),
        left_out: vec!["1760000000000-claude-notes/notes/socket".into()],
    };
    json!({
        "reason": by_name([
            Reason::Sync, Reason::ForcedSync, Reason::Adopt, Reason::Pull, Reason::Restore, Reason::ItemRestore,
            Reason::Unknown,
        ]),
        "recovery_query": sample(RecoveryQuery {
            since: Some(1_760_000_000),
            until: Some(1_760_086_400),
            item: Some("skill:notes".into()),
            reason: Some(Reason::Pull),
            needs_user: true,
            sizes: true,
            fresh: false,
        }),
        "recovery_groups": sample(RecoveryGroups {
            groups: vec![group],
            total: 2,
            unreadable: 1,
            usage: Some(usage),
            total_usage: Some(usage),
        }),
        "recovery_selection": sample(RecoverySelection {
            ids: vec!["1760000000000-claude-notes".into()],
            groups: vec!["01K7OPERATION".into()],
            all: false,
        }),
        "destination": by_name([
            Destination::Vacant, Destination::Committed, Destination::Draft, Destination::Harness,
        ]),
        "restore_plan": sample(RestorePlan { entries: vec![step(Some(Destination::Draft))], fingerprint: "ab12".into() }),
        "restore_recovered": sample(RestoreRecovered { ids: vec!["x".into()], fingerprint: "ab12".into() }),
        "restored": sample(vec![Restored {
            id: "1760000000000-claude-notes".into(),
            item: item("skill:notes"),
            target: Some("/home/dev/skills/personal/notes".into()),
            error: Some("skill:notes has Draft changes".into()),
            kept: true,
        }]),
        "discard_plan": sample(DiscardPlan { entries: vec![discard], usage, only_copies: 1 }),
        "discard_reviewed": sample(DiscardReviewed {
            entries: vec![Listed { id: "x".into(), fingerprint: "ab12".into() }],
            only_copies: true,
        }),
        "discarded": sample(vec![Discarded { id: "x".into(), error: Some("it was written to".into()) }]),
        "export_recovered": sample(ExportRecovered {
            select: RecoverySelection { ids: vec!["x".into()], ..Default::default() },
            dest: "/home/dev/recovered".into(),
        }),
        "recovery_export": sample(RecoveryExport { dest: "/home/dev/recovered".into(), entries: vec![exported] }),
    })
}
