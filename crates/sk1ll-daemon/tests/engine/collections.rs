//! Collections through the local API: changed as Drafts, resolved by every
//! reconcile, and carried by the Assignment's history and the configuration
//! file (ADR 0018).

use sk1ll_core::collections::{CreateCollection, EditCollection};
use sk1ll_core::explain::SettingSource;
use sk1ll_core::portable::Request;
use sk1ll_core::{Assignment, HarnessAssignment, ItemId, ItemRef};
use sk1ll_daemon::client::Client;
use sk1ll_daemon::local_api::{
    AssignmentHistoryQuery, CollectionView, CollectionsView, DeleteCollection, DeleteItemRequest, EditTagsOfMany,
    ExplainQuery, ExportConfigRequest, RestoreAssignmentRequest, RestoreConfigRequest, RestoreRequest, RestoreRevision,
    RestoreRevisionRequest, RestoreTarget,
};
use sk1ll_proto::{AssignmentChanges, AssignmentUpdate, ToggleChange, ToggleKind};
use sk1ll_testkit::{Rule, Skill};

use super::*;

const FILE: &str = "collections.toml";

fn id(text: &str) -> ItemId {
    text.parse().unwrap()
}

fn items(names: &[&str]) -> Vec<ItemRef> {
    names.iter().map(|name| name.parse().unwrap()).collect()
}

/// `agent` starts with everything off; the repo has the skills `pdf` and
/// `web` and the rule `style`.
fn machine() -> (Machine, Config) {
    let (m, cfg) = fixture();
    m.repo.skill(Skill::new("pdf").id("pdf"));
    m.repo.skill(Skill::new("web").id("web"));
    m.repo.rule(Rule::new("style").id("style"));
    m.repo.commit_all("items");
    let mut assignment = Assignment::default();
    assignment.harnesses.insert("agent".into(), HarnessAssignment::all_off());
    assignment.save(&cfg.assignment).unwrap();
    (m, cfg)
}

async fn create(c: &Client, name: &str, names: &[&str]) -> CollectionView {
    let new = CreateCollection { name: name.into(), description: None, items: items(names) };
    c.call::<ep::CreateCollection>((), &new).await.unwrap()
}

async fn listed(c: &Client) -> CollectionsView {
    c.call::<ep::Collections>((), &()).await.unwrap()
}

fn change(kind: ToggleKind, item: Option<&ItemId>, enabled: Option<bool>) -> ToggleChange {
    ToggleChange { harness: "agent".into(), kind, item_id: item.cloned(), name: None, enabled }
}

async fn set(c: &Client, changes: Vec<ToggleChange>) -> Result<AssignmentUpdate, sk1ll_daemon::client::ClientError> {
    c.set_assignment(&AssignmentChanges { changes, ..Default::default() }).await
}

async fn turn(c: &Client, collection: &ItemId, enabled: Option<bool>) -> AssignmentUpdate {
    set(c, vec![change(ToggleKind::Collection, Some(collection), enabled)]).await.unwrap()
}

/// Which of the three items `agent` has.
fn has(m: &Machine) -> Vec<&'static str> {
    let style = m.root().join("rules/style.md");
    let skills = ["pdf", "web"].into_iter().filter(|name| placed(m, name).exists());
    skills.chain(style.exists().then_some("style")).collect()
}

#[test]
fn what_a_collection_holds_changes_the_harnesses_and_never_the_assignment() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        assert_eq!(listed(c).await, CollectionsView::default());
        // A hand-made item gets its ID with the edit that needs it.
        m.repo.write("personal/new/SKILL.md", "New.");
        let docs = create(c, "Docs", &["skill:pdf", "rule:style", "skill:new"]).await;
        let members: Vec<_> = docs.items.iter().map(|i| i.item.as_ref().unwrap().to_string()).collect();
        assert_eq!(members, ["skill:new", "skill:pdf", "rule:style"], "by name");
        assert_eq!(listed(c).await.collections, std::slice::from_ref(&docs));
        let draft =
            async || c.draft_fresh().await.unwrap().iter().any(|d| d.item.to_string() == format!("other:{FILE}"));
        assert!(draft().await);
        assert_eq!(has(&m), [""; 0], "a new one is on nowhere");

        let revision = turn(c, &docs.id, Some(true)).await.revision;
        assert_eq!(has(&m), ["pdf", "style"]);
        let edit = EditCollection {
            add: items(&["skill:web"]),
            remove: items(&["skill:new"]),
            ..EditCollection::new(docs.id.clone())
        };
        assert_eq!(c.call::<ep::EditCollection>((), &edit).await.unwrap().items.len(), 3);
        assert_eq!(has(&m), ["pdf", "web", "style"]);
        assert!(!placed(&m, "new").exists());

        // Refused, each with nothing changed.
        let file = m.repo.read(FILE);
        let new =
            |name: &str, names: &[&str]| CreateCollection { name: name.into(), description: None, items: items(names) };
        for (request, why) in [(new("docs", &[]), "already"), (new("x", &["skill:gone"]), "no Skill or Rule")] {
            let error = c.call::<ep::CreateCollection>((), &request).await.unwrap_err();
            assert!(error.status == Some(400) && error.message.contains(why), "{error}");
        }
        let gone = EditCollection { name: Some("x".into()), ..EditCollection::new(id("gone")) };
        assert_eq!(c.call::<ep::EditCollection>((), &gone).await.unwrap_err().status, Some(400));
        assert_eq!(m.repo.read(FILE), file);

        // A change of the file that arrives by git needs no change here.
        m.repo.commit_all("collections");
        assert!(!draft().await);
        m.repo.write(FILE, &file.replace("  \"web\",\n", ""));
        m.repo.commit_all("from elsewhere");
        c.sync(&Default::default()).await.unwrap();
        assert_eq!(has(&m), ["pdf", "style"]);

        // Deleted, its setting stays and does nothing, until it is back.
        c.call::<ep::DeleteCollection>((), &DeleteCollection { id: docs.id.clone() }).await.unwrap();
        assert_eq!(has(&m), [""; 0]);
        let back = RestoreRequest { items: vec![format!("other:{FILE}")], all: false, reviewed: None };
        c.call::<ep::Restore>((), &back).await.unwrap();
        assert_eq!(has(&m), ["pdf", "style"]);
        let now = c.assignment().await.unwrap();
        assert_eq!((now.revision, now.assignment.harness("agent").collections.get(&docs.id)), (revision, Some(&true)));
    });
}

/// From the Draft and from history alike, an item comes back with its Item
/// ID, and so as the member it was.
#[test]
fn a_deleted_member_is_one_again_once_it_is_restored() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let docs = create(c, "Docs", &["skill:pdf"]).await;
        turn(c, &docs.id, Some(true)).await;
        m.repo.commit_all("docs");
        c.call::<ep::DeleteItem>((), &DeleteItemRequest { kind: "skill".into(), name: "pdf".into() }).await.unwrap();
        assert_eq!(has(&m), [""; 0]);
        let member = listed(c).await.collections[0].items[0].clone();
        assert_eq!((member.id, member.item), (id("pdf"), None));
        let back = RestoreRequest { items: vec!["skill:pdf".into()], all: false, reviewed: None };
        c.call::<ep::Restore>((), &back).await.unwrap();
        assert_eq!(has(&m), ["pdf"]);

        c.call::<ep::DeleteItem>((), &DeleteItemRequest { kind: "skill".into(), name: "pdf".into() }).await.unwrap();
        m.repo.commit_all("clean up");
        let deleted = c.call::<ep::DeletedItems>((), &()).await.unwrap().remove(0);
        let revision = RestoreRevision { item: deleted.key, commit: deleted.last_commit, name: None };
        let fingerprint = c.call::<ep::PreviewRestoreRevision>(&revision, &()).await.unwrap().fingerprint;
        let request = RestoreRevisionRequest { revision, fingerprint, replace_draft: false };
        c.call::<ep::RestoreRevision>((), &request).await.unwrap();
        assert_eq!(has(&m), ["pdf"]);
        assert_eq!(listed(c).await.collections, [docs]);
    });
}

/// Taken for empty, an unreadable file would take the members out.
#[test]
fn an_unreadable_file_stops_only_what_depends_on_it() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let docs = create(c, "Docs", &["skill:pdf"]).await;
        let broken = "<<<<<<< HEAD\n";
        let good = m.repo.read(FILE);
        m.repo.write(FILE, broken);
        // None is set, so nothing waits for it.
        let update = set(c, vec![change(ToggleKind::Skill, Some(&id("web")), Some(true))]).await.unwrap();
        assert!(update.errors.is_empty(), "{update:?}");
        assert_eq!(has(&m), ["web"]);
        let view = listed(c).await;
        assert!(view.collections.is_empty() && view.problem.unwrap().contains(FILE));
        let on = vec![change(ToggleKind::Collection, Some(&docs.id), Some(true))];
        assert!(set(c, on).await.unwrap_err().message.contains(FILE));
        let new = CreateCollection { name: "Other".into(), ..Default::default() };
        assert!(c.call::<ep::CreateCollection>((), &new).await.is_err());
        assert_eq!(m.repo.read(FILE), broken, "never overwritten");

        m.repo.write(FILE, &good);
        turn(c, &docs.id, Some(true)).await;
        m.repo.write(FILE, broken);
        let update = set(c, vec![change(ToggleKind::Skill, Some(&id("web")), Some(false))]).await.unwrap();
        assert!(update.errors.iter().any(|e| e.contains(FILE)), "{update:?}");
        assert_eq!(has(&m), ["pdf", "web"], "sync waits");
        let default = change(ToggleKind::NewSkillsDefault, None, Some(true));
        assert!(set(c, vec![default]).await.is_err(), "which items follow it can't be told");
        // The setting can be given up, and then nothing waits any more.
        assert!(turn(c, &docs.id, None).await.errors.is_empty());
        assert_eq!(has(&m), [""; 0]);
    });
}

#[test]
fn the_history_names_collections_and_takes_their_settings_back() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let docs = create(c, "Docs", &["skill:pdf", "skill:web"]).await;
        set(c, vec![change(ToggleKind::Skill, Some(&id("web")), Some(false))]).await.unwrap();
        let on = vec![
            change(ToggleKind::Collection, Some(&docs.id), Some(true)),
            change(ToggleKind::Skill, Some(&id("web")), None),
        ];
        let on = set(c, on).await.unwrap().revision;
        assert_eq!(has(&m), ["pdf", "web"]);

        let list = async |item: &str| {
            let query = AssignmentHistoryQuery { item: Some(item.into()), ..Default::default() };
            c.call::<ep::AssignmentHistory>(&query, &()).await.map(|page| page.changes)
        };
        for item in ["collection:docs", docs.id.to_string().as_str(), "skill:pdf"] {
            let changes = list(item).await.unwrap();
            assert_eq!(changes.iter().map(|c| c.revision).collect::<Vec<_>>(), [on], "{item}");
            assert_eq!((changes[0].values, changes[0].items.len()), (2, 1));
            assert_eq!(changes[0].collections[0].name.as_deref(), Some("Docs"));
        }
        assert_eq!(list("collection:nope").await.unwrap_err().status, Some(400));
        let details = c.call::<ep::AssignmentChange>(&on.to_string(), &()).await.unwrap();
        let harness = details.comparison.unwrap().harnesses.remove(0);
        let set_to = &harness.collections[0];
        assert_eq!((set_to.name.as_deref(), set_to.before, set_to.after), (Some("Docs"), None, Some(true)));
        let moved: Vec<_> =
            harness.items.iter().map(|i| (i.item.id.to_string(), i.before, i.after, i.on_before, i.on_after)).collect();
        assert_eq!(
            moved,
            [("pdf".into(), None, None, false, true), ("web".into(), Some(false), None, false, true)],
            "what follows the collection is there too"
        );

        // Changed since, its setting stays unless it is included.
        turn(c, &docs.id, Some(false)).await;
        let mut undo = RestoreAssignmentRequest {
            target: RestoreTarget::Undo { revision: on },
            include: Vec::new(),
            fingerprint: None,
        };
        let preview = c.call::<ep::PreviewAssignmentRestore>((), &undo).await.unwrap();
        let [since] = &preview.changed_since[..] else { panic!("{preview:?}") };
        assert_eq!((since.kind, since.collection.as_deref()), (ToggleKind::Collection, Some("Docs")));
        assert_eq!((&since.item.id, &since.item.item, since.now), (&docs.id, &None, Some(false)));
        undo.target = RestoreTarget::Revision { revision: on };
        let preview = c.call::<ep::PreviewAssignmentRestore>((), &undo).await.unwrap();
        assert_eq!(preview.placements.unwrap().len(), 2);
        undo.fingerprint = Some(preview.fingerprint);
        c.call::<ep::RestoreAssignment>((), &undo).await.unwrap();
        assert_eq!(has(&m), ["pdf", "web"]);

        // Why an item is on says which collection made it so.
        let query = ExplainQuery { item: "pdf".into(), harness: Some("agent".into()) };
        let setting = c.call::<ep::Explain>(&query, &()).await.unwrap().harnesses.remove(0).setting;
        assert_eq!((setting.source, setting.enabled), (SettingSource::Collection, true));
        assert_eq!(setting.collections[0].name, "Docs");
    });
}

#[test]
fn a_configuration_file_carries_collections_and_a_changed_one_needs_a_new_preview() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let docs = create(c, "Docs", &["skill:pdf"]).await;
        turn(c, &docs.id, Some(true)).await;
        let text = c.call::<ep::ExportConfig>((), &ExportConfigRequest::default()).await.unwrap().text;
        assert!(text.contains(&format!("{{ name = \"Docs\", id = \"{}\", enabled = true }}", docs.id)), "{text}");
        turn(c, &docs.id, None).await;
        assert_eq!(has(&m), [""; 0]);

        let request = Request { document: text, ..Request::default() };
        let mut request = RestoreConfigRequest { request, fingerprint: None };
        let preview = c.call::<ep::PreviewRestoreConfig>((), &request).await.unwrap();
        let row = &preview.assignment.unwrap().harnesses[0];
        assert_eq!((row.collections[0].name.as_deref(), row.on.len()), (Some("Docs"), 1));
        request.fingerprint = Some(preview.fingerprint);
        let edit = EditCollection { add: items(&["skill:web"]), ..EditCollection::new(docs.id) };
        c.call::<ep::EditCollection>((), &edit).await.unwrap();
        assert_eq!(c.call::<ep::RestoreConfig>((), &request).await.unwrap_err().status, Some(409));
        request.fingerprint = None;
        request.fingerprint = Some(c.call::<ep::PreviewRestoreConfig>((), &request).await.unwrap().fingerprint);
        c.call::<ep::RestoreConfig>((), &request).await.unwrap();
        assert_eq!(has(&m), ["pdf", "web"]);
    });
}

#[test]
fn several_items_are_tagged_at_once_hand_made_ones_too() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        m.repo.write("personal/new/SKILL.md", "New.");
        let request = |names: &[&str]| EditTagsOfMany { items: items(names), add: vec!["docs".into()], remove: vec![] };
        let refused = c.call::<ep::EditTagsOfMany>((), &request(&["skill:pdf", "skill:gone"])).await.unwrap_err();
        assert_eq!(refused.status, Some(400));
        assert!(!m.repo.root().join("tags.toml").exists());
        let tagged = c.call::<ep::EditTagsOfMany>((), &request(&["skill:new", "rule:style"])).await.unwrap();
        assert!(tagged.len() == 2 && tagged.iter().all(|t| t.tags == ["docs"]), "{tagged:?}");
    });
}
