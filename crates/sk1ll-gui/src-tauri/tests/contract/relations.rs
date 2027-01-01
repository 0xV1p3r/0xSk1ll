use super::*;

fn evidence() -> Vec<Evidence> {
    vec![Evidence { path: "SKILL.md".into(), line: 12, text: "Run the `/grilling` skill first.".into() }]
}

fn unmet(why: UnmetWhy) -> Unmet {
    Unmet { needs: item("skill:grilling"), why, via: vec![item("skill:review")] }
}

pub fn golden() -> Value {
    let _every = |k: LinkKind| match k {
        LinkKind::Requires | LinkKind::Recommends | LinkKind::Refers => (),
    };
    let _every = |w: UnmetWhy| match w {
        UnmetWhy::Missing | UnmetWhy::Off | UnmetWhy::NotApplicable => (),
    };
    let collection = CollectionName { id: id("01J0RELEASE"), name: "Release work".into() };
    json!({
        "relation_kind": by_name([RelationKind::Requires, RelationKind::Recommends]),
        "link_kind": by_name([LinkKind::Requires, LinkKind::Recommends, LinkKind::Refers]),
        "unmet_why": by_name([UnmetWhy::Missing, UnmetWhy::Off, UnmetWhy::NotApplicable]),
        "item_relations": sample(ItemRelations {
            item: item("skill:deploy"),
            id: Some(id("01J0DEPLOY")),
            outgoing: vec![Outgoing {
                kind: LinkKind::Requires,
                target: item("skill:grilling"),
                id: Some(id("01J0GRILL")),
                present: false,
                source: Some("github:owner/repo".into()),
                evidence: evidence(),
            }],
            incoming: vec![Incoming {
                kind: LinkKind::Refers,
                item: item("rule:style"),
                id: Some(id("01J0STYLE")),
                evidence: evidence(),
            }],
            collections: vec![collection.clone()],
            cycles: vec![vec![item("skill:deploy"), item("skill:review")]],
            harnesses: vec![HarnessRequirements {
                harness: "claude".into(),
                enabled: true,
                unmet: vec![unmet(UnmetWhy::Missing)],
            }],
            deletion: DeletionImpact {
                required_by: vec![item("skill:review")],
                recommended_by: vec![item("skill:notes")],
                referred_by: vec![item("rule:style")],
                harnesses: vec!["claude".into()],
                collections: vec![collection],
            },
            problem: Some("relations.toml does not parse".into()),
        }),
        "relations_view": sample(RelationsView {
            items: vec![RelationSummary {
                item: item("skill:deploy"),
                id: Some(id("01J0DEPLOY")),
                requires: vec![item("skill:grilling")],
                missing: vec![item("skill:grilling")],
                unmet_in: vec!["claude".into()],
                suggestions: 2,
            }],
            cycles: vec![vec![item("skill:deploy"), item("skill:review")]],
            problem: Some("relations.toml does not parse".into()),
        }),
        "edit_relations": sample(EditRelations {
            item: item("skill:deploy"),
            set: vec![SetRelation {
                target: item("skill:grilling"),
                kind: RelationKind::Requires,
                source: Some("github:owner/repo".into()),
            }],
            remove: vec![item("rule:style")],
        }),
        "planned_change": by_tag("do", [
            PlannedChange::Assignment {
                machine: Some("peer-laptop".into()),
                changes: AssignmentChanges::default(),
            },
            PlannedChange::Harness { harness: "claude".into(), enabled: false },
            PlannedChange::DeleteItem { item: item("skill:deploy") },
            PlannedChange::EditCollection { edit: contract_collections::edit() },
            PlannedChange::DeleteCollection { id: id("01J0RELEASE") },
        ]),
        "impact": sample(Impact {
            harnesses: vec![HarnessImpact {
                harness: "claude".into(),
                on: vec![item("rule:style")],
                off: vec![item("skill:grilling")],
                unmet: vec![NewlyUnmet { item: item("skill:deploy"), unmet: unmet(UnmetWhy::Off) }],
            }],
            required_by: vec![item("skill:deploy")],
            problem: Some("the collections of laptop are not known".into()),
        }),
        "related_imports_request": sample(RelatedImportsRequest {
            source: "github:owner/repo".into(),
            git_ref: "HEAD".into(),
            commit: "9f3c2a17d4e1".into(),
            paths: vec!["skills/review".into()],
        }),
        "related_imports": sample(RelatedImports {
            related: vec![RelatedImport {
                name: "grilling".into(),
                path: Some("skills/grilling".into()),
                description: Some("Grill a plan.".into()),
                installed: Some(item("skill:grilling")),
                mentioned_by: vec!["review".into()],
                evidence: evidence(),
            }],
        }),
    })
}
