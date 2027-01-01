//! The wire contract between daemons, the CLI and the GUI: every body as
//! golden JSON, what must be refused, and what must be tolerated.

use std::fmt::Debug;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sk1ll_proto::*;

fn id(s: &str) -> ItemId {
    s.parse().unwrap()
}

/// `value` serializes to exactly `golden`, and `golden` parses back to it.
#[track_caller]
fn golden<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T, golden: Value) {
    assert_eq!(serde_json::to_value(&value).unwrap(), golden, "{value:?}");
    assert_eq!(serde_json::from_value::<T>(golden).unwrap(), value);
}

#[track_caller]
fn refused<T: DeserializeOwned + Debug>(text: Value) {
    let parsed = serde_json::from_value::<T>(text.clone());
    assert!(parsed.is_err(), "{text} parsed as {parsed:?}");
}

fn toggle(harness: &str, kind: ToggleKind, item_id: Option<&str>, enabled: Option<bool>) -> ToggleChange {
    ToggleChange { harness: harness.into(), kind, item_id: item_id.map(id), name: None, enabled }
}

#[test]
fn a_machine_report_has_golden_json() {
    golden(
        MachineReport {
            baseline: Some("abc".into()),
            drafts: vec![
                ItemRef::Skill("pdf".into()),
                ItemRef::Rule("git".into()),
                ItemRef::Manifest,
                ItemRef::Other("README.md".into()),
            ],
            unpushed: vec![ItemRef::Skill("wip".into())],
            items: vec![ReportedItem { placed_in: None, item: ItemRef::Skill("pdf".into()), id: id("01J0") }],
            collections: Some(vec![ReportedCollection {
                id: id("01JC"),
                name: "Docs".into(),
                items: vec![id("01J0")],
            }]),
            inventory_complete: true,
            inventory_error: Some("bad Rule ID".into()),
            conflicts: vec![ConflictRef { item: ItemRef::Rule("git".into()), harness: "codex".into() }],
            harnesses: vec![
                ReportedHarness { name: "claude_2".into(), kind: Some("claude".into()) },
                ReportedHarness { name: "agents".into(), kind: None },
            ],
            blocked: true,
            clashes: vec![ItemRef::Skill("pdf".into())],
            pull_pending: Some(vec![ItemRef::Rule("git".into())]),
            behind: true,
            diverged: true,
            push_refused: Some("protected branch".into()),
        },
        json!({
            "baseline": "abc", "drafts": ["skill:pdf", "rule:git", "manifest", "other:README.md"],
            "unpushed": ["skill:wip"], "items": [{"item": "skill:pdf", "id": "01J0"}],
            "collections": [{"id": "01JC", "name": "Docs", "items": ["01J0"]}],
            "inventory_complete": true, "inventory_error": "bad Rule ID",
            "conflicts": [{"item": "rule:git", "harness": "codex"}],
            "harnesses": [{"name": "claude_2", "kind": "claude"}, {"name": "agents", "kind": null}],
            "blocked": true, "clashes": ["skill:pdf"], "pull_pending": ["rule:git"], "behind": true,
            "diverged": true, "push_refused": "protected branch",
        }),
    );
    // A peer that leaves out what it has nothing to say about, or adds what
    // this version doesn't know, is still understood.
    assert_eq!(serde_json::from_value::<MachineReport>(json!({"since": 2})).unwrap(), MachineReport::default());
}

#[test]
fn every_enum_variant_has_its_wire_name() {
    use MachineStatus::*;
    for (status, name) in [
        (Blocked, "blocked"),
        (Diverged, "diverged"),
        (Conflict, "conflict"),
        (Behind, "behind"),
        (Drafting, "drafting"),
        (InSync, "in_sync"),
    ] {
        golden(status, json!(name));
    }
    for (kind, name, has_item) in [
        (ToggleKind::Skill, "skill", true),
        (ToggleKind::Rule, "rule", true),
        (ToggleKind::Collection, "collection", true),
        (ToggleKind::NewSkillsDefault, "new_skills_default", false),
        (ToggleKind::NewRulesDefault, "new_rules_default", false),
    ] {
        golden(kind, json!(name));
        assert_eq!(kind.has_item(), has_item, "{name}");
    }
    for (item, text) in [
        (ItemRef::Skill("pdf".into()), "skill:pdf"),
        (ItemRef::Rule("10-git".into()), "rule:10-git"),
        (ItemRef::Manifest, "manifest"),
        (ItemRef::Other("notes/a.txt".into()), "other:notes/a.txt"),
    ] {
        golden(item, json!(text));
    }
}

/// The most severe status wins.
#[test]
fn the_headline_is_the_most_severe_status_that_applies() {
    let mut r = MachineReport::default();
    assert_eq!(headline(&r), MachineStatus::InSync);
    r.drafts = vec![ItemRef::Manifest];
    assert_eq!(headline(&r), MachineStatus::Drafting);
    r.behind = true;
    assert_eq!(headline(&r), MachineStatus::Behind);
    r.conflicts = vec![ConflictRef { item: ItemRef::Manifest, harness: "claude".into() }];
    assert_eq!(headline(&r), MachineStatus::Conflict);
    r.diverged = true;
    assert_eq!(headline(&r), MachineStatus::Diverged);
    r.pull_pending = Some(vec![]);
    assert_eq!(headline(&r), MachineStatus::Blocked);
}

/// Bodies the GUI reads too have one sample each in `wire.json`, which
/// `crates/sk1ll-gui/ui/src/apiContract.ts` checks against `types.ts`. Each
/// reads back to exactly its sample.
#[test]
fn shared_bodies_match_their_samples() {
    fn same<T: Serialize + DeserializeOwned>(samples: &mut serde_json::Map<String, Value>, key: &str) {
        let sample = samples.remove(key).unwrap_or_else(|| panic!("no sample of `{key}`"));
        let value: T = serde_json::from_value(sample.clone()).unwrap_or_else(|e| panic!("{key}: {e}"));
        assert_eq!(serde_json::to_value(value).unwrap(), sample, "{key}");
    }
    let Value::Object(mut samples) = serde_json::from_str(include_str!("wire.json")).unwrap() else { panic!() };
    same::<AssignmentChanges>(&mut samples, "assignment_changes");
    same::<AssignmentUpdate>(&mut samples, "assignment_update");
    assert!(samples.is_empty(), "unchecked samples: {:?}", samples.keys().collect::<Vec<_>>());
}

/// The other bodies, and the shared ones where fields are left out.
#[test]
fn bodies_have_golden_json() {
    golden(
        AssignmentChanges {
            changes: vec![toggle("claude", ToggleKind::NewSkillsDefault, None, Some(false))],
            ..Default::default()
        },
        json!({"changes": [{"harness": "claude", "kind": "new_skills_default", "enabled": false}]}),
    );
    golden(Expected { revision: 3 }, json!({"revision": 3}));
    let mut assignment = Assignment::default();
    assignment.set_skill("claude", &id("01J0"), false);
    golden(
        AssignmentSnapshot { revision: 7, assignment },
        json!({"revision": 7, "harnesses": {"claude": {
            "new_skills_default": true, "new_rules_default": true, "skills": {"01J0": false}, "rules": {},
        }}, "new_harnesses_default": true}),
    );
    let set = serde_json::from_value::<SetHarnessAssignment>(json!({"enabled": true})).unwrap();
    assert_eq!(serde_json::to_value(set).unwrap(), json!({"enabled": true}));
    golden(
        ImportUpdate {
            name: "pdf".into(),
            source: "github:o/r".into(),
            git_ref: "main".into(),
            locked: "aaa".into(),
            upstream: "bbb".into(),
        },
        json!({"name": "pdf", "source": "github:o/r", "ref": "main", "locked": "aaa", "upstream": "bbb"}),
    );
    golden(ErrorBody { error: "nope".into() }, json!({"error": "nope"}));
}

/// An Assignment harness without defaults has them on, and so does a harness
/// without an entry unless `new_harnesses_default` says otherwise.
#[test]
fn absent_defaults_are_on() {
    let s = serde_json::from_value::<AssignmentSnapshot>(json!({"revision": 1, "harnesses": {"claude": {}}})).unwrap();
    for name in ["claude", "codex"] {
        let h = s.assignment.harness(name);
        assert!(h.new_skills_default && h.new_rules_default && h.skills.is_empty(), "{name}");
    }
    let off = serde_json::from_value::<Assignment>(json!({"new_harnesses_default": false})).unwrap();
    assert!(!off.harness("codex").new_skills_default && !off.harness("codex").new_rules_default);
}

#[test]
fn malformed_values_are_refused() {
    refused::<MachineReport>(json!({"drafts": ["pdf"]}));
    refused::<MachineReport>(json!({"items": [{"item": "skill:pdf", "id": ""}]}));
    refused::<AssignmentSnapshot>(json!({"harnesses": {}}));
    refused::<AssignmentChanges>(json!({}));
    refused::<MachineStatus>(json!("online"));
    refused::<ToggleKind>(json!("skills"));
    for text in ["pdf", "fragment:x", "skill:", "rule:", "other:", "Skill:pdf"] {
        refused::<ItemRef>(json!(text));
    }
    for text in ["", "a\nb"] {
        refused::<ItemId>(json!(text));
    }
}
