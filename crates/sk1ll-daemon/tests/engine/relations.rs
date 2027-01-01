//! Relations over the local API: a Draft change, and what a planned change
//! would do, which writes nothing.
use sk1ll_core::collections::EditCollection;
use sk1ll_core::{Assignment, ItemRef};
use sk1ll_daemon::client::ClientError;
use sk1ll_daemon::local::Engine;
use sk1ll_daemon::local_api::{
    CreateCollection, EditRelations, Impact, ItemRelations, PlannedChange, RelatedImportsRequest, RelationKind,
    RelationsQuery, RenameItemRequest, ResolveImportRequest, SetRelation,
};
use sk1ll_proto::{AssignmentChanges, ToggleChange, ToggleKind};
use sk1ll_testkit::{Rule, Skill, SkillsRepo};

use super::*;

fn item(text: &str) -> ItemRef {
    text.parse().unwrap()
}

fn requires(of: &str, targets: &[&str]) -> EditRelations {
    let set = targets.iter().map(|t| SetRelation { target: item(t), kind: RelationKind::Requires, source: None });
    EditRelations { item: item(of), set: set.collect(), remove: vec![] }
}

async fn relations(engine: &Engine, of: &str) -> Result<ItemRelations, ClientError> {
    engine.client().call::<ep::ItemRelations>(&RelationsQuery { item: of.into() }, &()).await
}

fn toggle(kind: ToggleKind, id: Option<&str>, enabled: Option<bool>) -> ToggleChange {
    ToggleChange { harness: "agent".into(), kind, item_id: id.map(|id| id.parse().unwrap()), name: None, enabled }
}

fn assignment(machine: Option<&str>, changes: Vec<ToggleChange>) -> PlannedChange {
    PlannedChange::Assignment {
        machine: machine.map(Into::into),
        changes: AssignmentChanges { changes, ..Default::default() },
    }
}

/// `-off +on !item>needs<required by`, by name.
fn brief(impact: &Impact) -> String {
    let mut out = Vec::new();
    for h in &impact.harnesses {
        out.extend(h.off.iter().map(|i| format!("-{}", i.name())));
        out.extend(h.on.iter().map(|i| format!("+{}", i.name())));
        out.extend(h.unmet.iter().map(|u| format!("!{}>{}", u.item.name(), u.unmet.needs.name())));
    }
    out.extend(impact.required_by.iter().map(|i| format!("<{}", i.name())));
    out.join(" ")
}

#[test]
fn a_planned_change_shows_what_it_would_break_and_writes_nothing() {
    use PlannedChange::{DeleteCollection, DeleteItem, Harness};
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    for name in ["deploy", "grilling", "web"] {
        m.repo.skill(Skill::new(name).id(&format!("{name}-id")));
    }
    m.repo.rule(Rule::new("style").id("style-id").body("Be brief.\n"));
    // Behind the personal one of its name.
    m.repo.write("sk1ll.toml", "[import.web]\nid = 'import-id'\nsource = 'github:o/r'\n");
    m.repo.write("imported/web/SKILL.md", "---\nname: web\n---\nVendored.");
    m.repo.commit_all("items");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let client = engine.client();
        client
            .call::<ep::EditRelations>((), &requires("skill:deploy", &["skill:grilling", "rule:style"]))
            .await
            .unwrap();
        let edited = client.call::<ep::EditRelations>((), &requires("skill:grilling", &["skill:web"])).await.unwrap();
        assert_eq!(edited.incoming[0].item, item("skill:deploy"));
        assert!(client.draft().await.unwrap().iter().any(|d| d.item == item("other:relations.toml")));
        let docs = CreateCollection {
            name: "Docs".into(),
            description: None,
            items: vec![item("skill:web"), item("rule:style")],
        };
        let docs = sk1ll_core::collections::create(&m.repo.open(), &docs).unwrap().id;
        // Not synced, so it has no Item ID yet.
        m.repo.skill(Skill::new("fresh"));

        let before = common_files(&m);
        let skill = |id, on| assignment(None, vec![toggle(ToggleKind::Skill, Some(id), on)]);
        let default = |on| assignment(None, vec![toggle(ToggleKind::NewSkillsDefault, None, Some(on))]);
        let without_style = EditCollection { remove: vec![item("rule:style")], ..EditCollection::new(docs.clone()) };
        let mut impacts = Vec::new();
        for change in [
            skill("grilling-id", Some(false)),
            skill("web-id", Some(false)),
            skill("deploy-id", Some(false)),
            skill("deploy-id", Some(true)),
            // Existing items keep what they have.
            default(false),
            assignment(None, vec![toggle(ToggleKind::Collection, Some(&docs.to_string()), Some(false))]),
            Harness { harness: "agent".into(), enabled: false },
            DeleteItem { item: item("skill:grilling") },
            // The Import behind it stands in.
            DeleteItem { item: item("skill:web") },
            DeleteCollection { id: docs.clone() },
        ] {
            impacts.push(brief(&client.call::<ep::Impact>((), &change).await.unwrap()));
        }
        assert_eq!(
            impacts,
            [
                "-grilling !deploy>grilling",
                "-web !deploy>web !grilling>web",
                "-deploy",
                "",
                "",
                "-web -style !deploy>style !deploy>web !grilling>web",
                "-deploy -fresh -grilling -web -style",
                "-grilling !deploy>grilling <deploy",
                "",
                "",
            ]
        );
        for (change, status) in [
            (Harness { harness: "nope".into(), enabled: true }, 400),
            (DeleteItem { item: item("skill:nope") }, 404),
            (DeleteCollection { id: "nope".parse().unwrap() }, 404),
            (assignment(Some("nope"), vec![]), 404),
        ] {
            assert_eq!(client.call::<ep::Impact>((), &change).await.unwrap_err().status, Some(status), "{change:?}");
        }
        assert!(before == common_files(&m), "a preview wrote something");

        // What only the collection keeps on goes with it.
        let mut only: Assignment = client.call::<ep::Assignment>((), &()).await.unwrap().assignment;
        only.set_harness("agent", false);
        only.set_skill("agent", &"grilling-id".parse().unwrap(), true);
        only.harnesses.get_mut("agent").unwrap().collections.insert(docs.clone(), true);
        only.save(&cfg.assignment).unwrap();
        for (change, expected) in [
            (DeleteCollection { id: docs.clone() }, "-web -style !grilling>web"),
            (PlannedChange::EditCollection { edit: without_style }, "-style"),
        ] {
            assert_eq!(brief(&client.call::<ep::Impact>((), &change).await.unwrap()), expected);
        }

        // Unreadable, what is declared is unknown, and sync goes on.
        write(&m.repo.root().join("relations.toml"), "[relations");
        let found = client.call::<ep::Impact>((), &skill("grilling-id", Some(false))).await.unwrap();
        assert_eq!(brief(&found), "-grilling");
        assert!(found.problem.unwrap().contains("relations.toml"));
        assert!(client.call::<ep::Relations>((), &()).await.unwrap().problem.is_some());
        assert!(client.call::<ep::EditRelations>((), &requires("skill:deploy", &[])).await.is_err());
        client.sync(&Default::default()).await.unwrap();
    });
}

fn common_files(m: &Machine) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut dirs = vec![m.root().to_path_buf(), m.home.path().to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => dirs.push(path),
                false => found.push((path.clone(), std::fs::read(&path).unwrap_or_default())),
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_rename_keeps_relations_that_only_name_the_item() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("deploy").id("deploy-id").body("Use the `handoff` skill."));
    m.repo.commit_all("items");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let client = engine.client();
        let found = client.call::<ep::EditRelations>((), &requires("skill:deploy", &["skill:handoff"])).await.unwrap();
        assert!(!found.outgoing[0].present && found.outgoing[0].evidence.len() == 1, "{found:?}");
        m.repo.skill(Skill::new("handoff"));
        let rename = RenameItemRequest { kind: "skill".into(), name: "handoff".into(), to: "hand-over".into() };
        client.call::<ep::RenameItem>((), &rename).await.unwrap();
        let found = relations(&engine, "deploy").await.unwrap();
        assert_eq!((&found.outgoing[0].target, found.outgoing[0].present), (&item("skill:hand-over"), true));
        assert_eq!(relations(&engine, "nope").await.unwrap_err().status, Some(404));
    });
}

/// A linked Machine is judged by what it last reported, not by what is here.
#[test]
fn a_linked_machines_change_is_looked_at_from_its_last_report() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("deploy").id("deploy-id"));
    m.repo.skill(Skill::new("grilling").id("grilling-id"));
    m.repo.write(
        "relations.toml",
        "[relations.deploy-id]\nrequires = [{ item = 'skill:grilling', id = 'grilling-id' }]\n",
    );
    m.repo.commit_all("items");
    let link = |name: &str, state: serde_json::Value| serde_json::json!({"id": format!("{name}-id"), "name": name, "key": "k", "stage": "linked", "state": state});
    let state = |complete: bool, collections: serde_json::Value| {
        serde_json::json!({
            "machine": {"id": "x", "name": "x"},
            "may_manage": true,
            "assignment": {"revision": 3,
                "harnesses": {"agent": {"new_skills_default": false, "collections": {"docs": true}}}},
            "report": {
                "inventory_complete": complete,
                "harnesses": [{"name": "agent", "kind": null}],
                "items": [{"item": "skill:deploy", "id": "deploy-id"}, {"item": "skill:asks", "id": "grilling-id"}],
                "collections": collections,
            },
        })
    };
    let docs = serde_json::json!([{"id": "docs", "name": "Docs", "items": ["deploy-id", "grilling-id"]}]);
    let links = serde_json::json!([
        link("laptop", state(true, docs)),
        link("old", state(false, serde_json::Value::Null)),
        link("silent", serde_json::Value::Null),
    ]);
    write(&cfg.peers_path(), &links.to_string());
    runtime(m.home.dirs()).block_on(async {
        let engine = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        let off =
            |machine| assignment(Some(machine), vec![toggle(ToggleKind::Skill, Some("grilling-id"), Some(false))]);
        let ask = async |machine| engine.client().call::<ep::Impact>((), &off(machine)).await.unwrap();
        let found = ask("laptop").await;
        assert_eq!((brief(&found).as_str(), &found.problem), ("-asks !deploy>asks", &None));
        for (machine, problems) in [("old", &["list all", "collections"][..]), ("silent", &["hasn't reported"])] {
            let found = ask(machine).await;
            let problem = found.problem.clone().unwrap();
            assert!(found.harnesses.is_empty() && problems.iter().all(|p| problem.contains(p)), "{found:?}");
        }
    });
}

#[test]
fn what_skills_to_import_mention_is_read_from_the_resolved_commit() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("handoff").id("handoff-id"));
    m.repo.commit_all("items");
    let source = SkillsRepo::init(m.root().join("source"));
    source.write("deploy/SKILL.md", "---\nname: deploy\n---\nUse the `grilling`, `handoff` and `gone-one` skills.");
    source.write("grilling/SKILL.md", "---\nname: grilling\ndescription: Asks\n---\nAsk.");
    source.commit_all("skills");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let link = source.root().to_string_lossy().into_owned();
        let resolve = ResolveImportRequest { link, path: String::new(), git_ref: String::new() };
        let resolved = engine.client().call::<ep::ResolveImport>((), &resolve).await.unwrap();
        // The source may be gone by now: nothing is fetched.
        std::fs::remove_dir_all(source.root()).unwrap();
        let mut request = RelatedImportsRequest {
            source: resolved.source,
            git_ref: resolved.git_ref,
            commit: resolved.commit,
            paths: vec!["deploy".into()],
        };
        let found = engine.client().call::<ep::RelatedImports>((), &request).await.unwrap().related;
        let found: Vec<_> = found.iter().map(|r| (r.name.as_str(), r.path.as_deref(), r.installed.as_ref())).collect();
        assert_eq!(
            found,
            [
                ("grilling", Some("grilling"), None),
                ("gone-one", None, None),
                ("handoff", None, Some(&item("skill:handoff")))
            ]
        );
        assert!(!m.repo.root().join("imported/grilling").exists());
        request.paths = vec!["nope".into()];
        assert_eq!(engine.client().call::<ep::RelatedImports>((), &request).await.unwrap_err().status, Some(400));
    });
}
