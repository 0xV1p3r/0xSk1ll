use super::*;

pub fn golden() -> Value {
    let laptop = || MachineName { id: "peer-1".into(), name: "laptop".into() };
    let entry = ActivityEntry {
        id: 7,
        at: 1_700_000_000,
        action: ActivityAction::CommitsReceived,
        machine: Some(laptop()),
        items: vec![
            ActivityItem { item: "skill:pdf".parse().unwrap(), id: ItemId::from_text("id-pdf") },
            ActivityItem { item: "other:file".parse().unwrap(), id: None },
        ],
        harnesses: vec!["claude".into()],
        commit: Some("c0ffee".into()),
        revision: Some(3),
        count: Some(2),
        failure: Some(ActivityFailure::Unreachable),
    };
    let plain = ActivityEntry {
        id: 6,
        at: 1_600_000_000,
        action: ActivityAction::ConfigExported,
        machine: None,
        items: Vec::new(),
        harnesses: Vec::new(),
        commit: None,
        revision: None,
        count: None,
        failure: None,
    };
    json!({
        "activity_action": by_name(ActivityAction::ALL),
        "activity_failure": by_name([
            ActivityFailure::Unreachable,
            ActivityFailure::Refused,
            ActivityFailure::OutOfStep,
            ActivityFailure::Unrelated,
            ActivityFailure::Other,
        ]),
        "activity_query": sample(ActivityQuery {
            machine: Some("peer-1".into()),
            item: Some("skill:pdf".into()),
            action: vec![ActivityAction::CommitCreated, ActivityAction::CommitsReceived],
            from: Some(1_600_000_000),
            to: Some(1_700_000_000),
            before: Some(8),
            limit: Some(50),
        }),
        "activity_page": sample(ActivityPage {
            entries: vec![entry, plain],
            next: Some(6),
            machine: MachineName { id: "peer-0".into(), name: "workstation".into() },
            machines: vec![laptop()],
            actions: vec![ActivityAction::CommitsReceived, ActivityAction::ConfigExported],
        }),
    })
}
