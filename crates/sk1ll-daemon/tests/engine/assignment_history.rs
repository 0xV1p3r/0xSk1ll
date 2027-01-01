//! This Machine's Assignment history: what is recorded, by which origin,
//! and what comparing, undoing and restoring make of it (ADR 0014).

use std::os::unix::fs::PermissionsExt;

use sk1ll_core::harness_rename::{RenameIntent, RenameRequest};
use sk1ll_core::{Assignment, HarnessAssignment, HarnessChange};
use sk1ll_daemon::client::Client;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AssignmentChangeView, AssignmentHistory, AssignmentHistoryQuery, AssignmentOrigin, AssignmentOriginKind,
    AssignmentPoint, AssignmentRestorePreview, AssignmentToggle, CompareAssignmentsRequest, ConflictKind,
    ConflictTarget, DeleteNamedAssignment, HarnessChangeRequest, HarnessCopyRequest, HarnessRenamed,
    RenameNamedAssignment, RestoreAssignmentRequest, RestoreTarget, SaveNamedAssignment,
};
use sk1ll_daemon::{Config, local::Engine};
use sk1ll_proto::{AssignmentChanges, AssignmentUpdate, ToggleChange, ToggleKind};
use sk1ll_testkit::{Harness, Machine, Skill, read, write};

use super::{fixture, placed, runtime, writer};

/// Two Harnesses, `agent` and `other`, and the skills `pdf` and `notes`.
fn machine() -> (Machine, Config) {
    let (mut m, cfg) = fixture();
    let other = m.root().join("other");
    m.add_harness(Harness::copy("other", other));
    for name in ["pdf", "notes"] {
        m.repo.skill(Skill::new(name).id(name));
    }
    (m, cfg)
}

fn toggle(harness: &str, item: &str, enabled: Option<bool>) -> ToggleChange {
    ToggleChange {
        harness: harness.into(),
        kind: ToggleKind::Skill,
        item_id: Some(item.parse().unwrap()),
        name: None,
        enabled,
    }
}

async fn set(c: &Client, harness: &str, item: &str, enabled: Option<bool>) -> AssignmentUpdate {
    let changes = vec![toggle(harness, item, enabled)];
    c.set_assignment(&AssignmentChanges { changes, ..Default::default() }).await.unwrap()
}

async fn list(c: &Client, query: &AssignmentHistoryQuery) -> AssignmentHistory {
    c.call::<ep::AssignmentHistory>(query, &()).await.unwrap()
}

async fn changes(c: &Client) -> Vec<AssignmentChangeView> {
    list(c, &AssignmentHistoryQuery::default()).await.changes
}

fn restore(target: RestoreTarget) -> RestoreAssignmentRequest {
    RestoreAssignmentRequest { target, include: Vec::new(), fingerprint: None }
}

fn undo(revision: u64) -> RestoreAssignmentRequest {
    restore(RestoreTarget::Undo { revision })
}

async fn preview(c: &Client, req: &RestoreAssignmentRequest) -> AssignmentRestorePreview {
    c.call::<ep::PreviewAssignmentRestore>((), req).await.unwrap()
}

/// Previewed, then made.
async fn apply(c: &Client, mut req: RestoreAssignmentRequest) -> AssignmentUpdate {
    req.fingerprint = Some(preview(c, &req).await.fingerprint);
    c.call::<ep::RestoreAssignment>((), &req).await.unwrap()
}

async fn save(c: &Client, name: &str, from: AssignmentPoint) -> Result<Vec<String>, sk1ll_daemon::client::ClientError> {
    let saved = c.call::<ep::SaveNamedAssignment>((), &SaveNamedAssignment { name: name.into(), from }).await?;
    Ok(saved.into_iter().map(|s| s.name).collect())
}

fn revision(revision: u64) -> AssignmentPoint {
    AssignmentPoint::Revision { revision }
}

fn snapshot(name: &str) -> RestoreTarget {
    RestoreTarget::Snapshot { name: name.into() }
}

fn renamed(from: &str, to: &str) -> HarnessRenamed {
    HarnessRenamed { from: from.into(), to: to.into() }
}

fn on_disk(cfg: &Config) -> Assignment {
    Assignment::load(&cfg.assignment).unwrap()
}

/// Every way to change the Assignment makes one entry, saying what made it,
/// from which one can go back to exactly what was there before.
#[test]
fn every_write_path_is_recorded_with_its_origin_and_goes_back_exactly() {
    use AssignmentOrigin::{HandEdit, Local, Restore, Undo};

    let (m, cfg) = machine();
    let _home = m.home.enter();
    // An inert toggle, a Harness that isn't here, and new Harnesses off.
    let mut first = Assignment { new_harnesses_default: false, ..Assignment::default() };
    let mut agent = HarnessAssignment::uniform(true);
    agent.skills.insert("gone-item".parse().unwrap(), false);
    first.harnesses.insert("agent".into(), agent);
    first.harnesses.insert("elsewhere".into(), HarnessAssignment::all_off());
    first.save(&cfg.assignment).unwrap();
    write(&placed(&m, "mine"), "unmanaged");
    runtime(m.home.dirs()).block_on(async {
        let mut engine = Some(writer(&cfg));
        let start = changes(engine.as_ref().unwrap().client()).await;
        assert_eq!(start.len(), 1, "the present Assignment starts the history");
        assert_eq!((start[0].previous, &start[0].origin, start[0].complete), (None, &None, true));

        let steps = [
            ("toggle", Local),
            ("collection", Local),
            ("default", Local),
            ("harness off", Local),
            ("adopt", Local),
            ("copy", Local),
            ("hand edit", HandEdit),
            ("hand edit while stopped", HandEdit),
            ("take out", Local),
            ("undo", Undo { revision: 0 }),
            ("restore", Restore),
        ];
        let mut last = start[0].revision;
        for (step, origin) in steps {
            let before = on_disk(&cfg);
            let c = engine.as_ref().unwrap().client();
            match step {
                "toggle" => drop(set(c, "agent", "pdf", Some(false)).await),
                "collection" => {
                    let kind = ToggleKind::Collection;
                    let on = ToggleChange { kind, ..toggle("agent", "gone-collection", Some(true)) };
                    c.set_assignment(&AssignmentChanges { changes: vec![on], ..Default::default() }).await.unwrap();
                }
                "default" => {
                    let kind = ToggleKind::NewSkillsDefault;
                    let off = ToggleChange { kind, item_id: None, ..toggle("agent", "pdf", Some(false)) };
                    c.set_assignment(&AssignmentChanges { changes: vec![off], ..Default::default() }).await.unwrap();
                    let now = on_disk(&cfg);
                    let notes = now.harness("agent").skills.get(&"notes".parse().unwrap()).copied();
                    assert_eq!(notes, Some(true), "an existing item keeps the default it had");
                }
                "harness off" => drop(c.set_harness_assignment("agent", false).await.unwrap()),
                "adopt" => {
                    let target =
                        ConflictTarget { harness: "agent".into(), name: "mine".into(), kind: ConflictKind::Skill };
                    c.call::<ep::AdoptUnmanaged>((), &target).await.unwrap();
                }
                "copy" => {
                    let copy = HarnessCopyRequest { from: "agent".into(), to: "other".into() };
                    c.call::<ep::CopyHarnessAssignment>((), &copy).await.unwrap();
                }
                "hand edit" | "hand edit while stopped" => {
                    let stopped = step != "hand edit";
                    if stopped {
                        drop(engine.take());
                    }
                    let mut hand = before.clone();
                    hand.set_harness("by-hand", !stopped);
                    hand.save(&cfg.assignment).unwrap();
                    let engine = engine.get_or_insert_with(|| writer(&cfg));
                    engine.client().draft_fresh().await.unwrap();
                }
                "take out" => {
                    let change = HarnessChange::Disable { name: "other".into() };
                    let mut req = HarnessChangeRequest { copy_assignment_from: None, change, fingerprint: None };
                    req.fingerprint = Some(c.preview_harness(&req).await.unwrap().fingerprint);
                    c.take_out_harness(&req).await.unwrap();
                }
                "undo" => drop(apply(c, undo(last)).await),
                _ => drop(apply(c, restore(RestoreTarget::Revision { revision: start[0].revision })).await),
            }
            let c = engine.as_ref().unwrap().client();
            let after = on_disk(&cfg);
            assert_ne!(before, after, "{step} changes the Assignment");
            let history = changes(c).await;
            let change = &history[0];
            let origin = if step == "undo" { Undo { revision: last } } else { origin };
            assert_eq!(
                (change.revision, change.previous, change.origin.as_ref(), change.complete),
                (last + 1, Some(last), Some(&origin), true),
                "{step}"
            );
            assert!(!change.harnesses.is_empty() && change.values > 0, "{step}: {change:?}");
            // Taken back, then the undo itself taken back.
            let back = apply(c, undo(change.revision)).await;
            assert_eq!((back.revision, &on_disk(&cfg)), (last + 2, &before), "{step} undone");
            assert_eq!(changes(c).await[0].origin, Some(Undo { revision: last + 1 }));
            let again = apply(c, undo(back.revision)).await;
            assert_eq!((again.revision, &on_disk(&cfg)), (last + 3, &after), "{step} redone");
            last = again.revision;
        }
        assert_eq!(on_disk(&cfg), first, "restored to the start, inert toggles and all");
        let mode = std::fs::metadata(cfg.assignment_history_path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // A write that changes nothing is no change.
        set(engine.as_ref().unwrap().client(), "agent", "gone-item", Some(false)).await;
        assert_eq!(changes(engine.as_ref().unwrap().client()).await[0].revision, last);
    });
}

#[test]
fn an_undo_leaves_what_changed_since_unless_it_is_included() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let both = vec![toggle("agent", "pdf", Some(false)), toggle("agent", "notes", Some(false))];
        let made = c.set_assignment(&AssignmentChanges { changes: both, ..Default::default() }).await.unwrap();
        assert!(!placed(&m, "pdf").exists() && !placed(&m, "notes").exists());
        // `pdf` follows the default again; `other` has nothing to do with it.
        set(c, "agent", "pdf", None).await;
        set(c, "agent", "pdf", Some(true)).await;
        set(c, "other", "pdf", Some(false)).await;

        let mut req = undo(made.revision);
        let p = preview(c, &req).await;
        let since: Vec<_> =
            p.changed_since.iter().map(|s| (s.item.id.to_string(), s.before, s.now, s.included)).collect();
        assert_eq!(since, [("pdf".to_string(), None, Some(true), false)]);
        assert_eq!(p.changed_since[0].item.item.as_ref().unwrap().to_string(), "skill:pdf");
        let [harness] = &p.changes.harnesses[..] else { panic!("{p:?}") };
        let [item] = &harness.items[..] else { panic!("{p:?}") };
        assert_eq!((harness.harness.as_str(), harness.here), ("agent", true));
        assert_eq!((item.item.id.to_string(), item.before, item.after), ("notes".to_string(), Some(false), None));
        assert_eq!((item.on_before, item.on_after), (false, true));
        let placements = p.placements.as_ref().unwrap();
        assert_eq!(placements.len(), 1, "{placements:?}");
        assert_eq!(placements[0].name, "notes");

        // Nothing is made but what was previewed.
        let none = c.call::<ep::RestoreAssignment>((), &req).await.unwrap_err();
        assert_eq!(none.status, Some(400));
        req.fingerprint = Some(p.fingerprint);
        let moved = set(c, "other", "notes", Some(false)).await;
        let error = c.call::<ep::RestoreAssignment>((), &req).await.unwrap_err();
        assert_eq!(error.status, Some(409), "{error}");
        assert_eq!(c.assignment().await.unwrap().revision, moved.revision);

        let id = "pdf".parse().unwrap();
        req.include = vec![AssignmentToggle { harness: "agent".into(), kind: ToggleKind::Skill, id }];
        assert!(preview(c, &req).await.changed_since[0].included);
        let undone = apply(c, req).await;
        assert_eq!(undone.revision, moved.revision + 1, "one revision");
        assert!(undone.assignment.harness("agent").skills.is_empty());
        assert_eq!(undone.assignment.harness("other"), moved.assignment.harness("other"));
        assert!(placed(&m, "pdf").exists() && placed(&m, "notes").exists());

        // The start has nothing before it, and a change that isn't there can't go back.
        let start = changes(c).await.last().unwrap().revision;
        for (revision, status) in [(start, 400), (999, 404)] {
            let error = c.call::<ep::PreviewAssignmentRestore>((), &undo(revision)).await.unwrap_err();
            assert_eq!(error.status, Some(status), "{error}");
        }
    });
}

#[test]
fn the_history_is_paged_filtered_and_compared_without_writing() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let start = changes(c).await[0].revision;
        let off = set(c, "agent", "pdf", Some(false)).await.revision;
        set(c, "other", "notes", Some(false)).await;
        set(c, "other", "unknown-item", Some(false)).await;
        let undone = apply(c, undo(off)).await.revision;
        drop(engine);

        // The read-only engine sees a hand edit nobody recorded yet.
        let mut hand = on_disk(&cfg);
        hand.new_harnesses_default = false;
        hand.save(&cfg.assignment).unwrap();
        let file = read(&cfg.assignment_history_path());
        let reader = Engine::for_tests(cfg.clone(), false, std::time::Duration::ZERO).unwrap();
        let c = reader.client();
        let revisions = async |query: AssignmentHistoryQuery| {
            let page = list(c, &query).await;
            (page.changes.iter().map(|c| c.revision).collect::<Vec<_>>(), page.more)
        };
        let q = AssignmentHistoryQuery::default;
        assert_eq!(revisions(q()).await, ((start..=undone + 1).rev().collect(), false));
        assert_eq!(revisions(AssignmentHistoryQuery { limit: Some(2), ..q() }).await, (vec![undone + 1, undone], true));
        let older = AssignmentHistoryQuery { limit: Some(2), before: Some(off + 1), ..q() };
        assert_eq!(revisions(older).await, (vec![off, start], false));
        for (kind, expected) in [
            (AssignmentOriginKind::HandEdit, vec![undone + 1]),
            (AssignmentOriginKind::Undo, vec![undone]),
            (AssignmentOriginKind::Unknown, vec![start]),
            (AssignmentOriginKind::Peer, vec![]),
        ] {
            assert_eq!(revisions(AssignmentHistoryQuery { origin: Some(kind), ..q() }).await.0, expected, "{kind:?}");
        }
        let harness = AssignmentHistoryQuery { harness: Some("agent".into()), ..q() };
        assert_eq!(revisions(harness).await.0, [undone, off]);
        for (item, expected) in
            [("skill:pdf", vec![undone, off]), ("pdf", vec![undone, off]), ("unknown-item", vec![off + 2])]
        {
            assert_eq!(
                revisions(AssignmentHistoryQuery { item: Some(item.into()), ..q() }).await.0,
                expected,
                "{item}"
            );
        }
        let bad = AssignmentHistoryQuery { item: Some("skill:nope".into()), ..q() };
        assert_eq!(c.call::<ep::AssignmentHistory>(&bad, &()).await.unwrap_err().status, Some(400));

        let compare = CompareAssignmentsRequest { from: revision(start), to: AssignmentPoint::Now };
        let all = c.call::<ep::CompareAssignments>((), &compare).await.unwrap();
        assert_eq!((all.from, all.to), (start, undone + 1));
        let default = all.new_harnesses_default.unwrap();
        assert_eq!((default.before, default.after), (true, false));
        let other = all.harnesses.iter().find(|h| h.harness == "other").unwrap();
        let unknown = other.items.iter().find(|i| i.item.id.to_string() == "unknown-item").unwrap();
        assert_eq!((&unknown.item.item, unknown.before, unknown.after), (&None, None, Some(false)));
        let details = c.call::<ep::AssignmentChange>(&off.to_string(), &()).await.unwrap();
        let comparison = details.comparison.unwrap();
        assert_eq!((comparison.from, comparison.to), (start, off));
        // A preview works here; making it doesn't.
        assert!(preview(c, &undo(off + 1)).await.placements.is_some());
        assert_eq!(read(&cfg.assignment_history_path()), file, "a reader writes nothing");
    });
}

/// A Harness keeps its history through a rename: older revisions are
/// compared and restored under the name it has now.
#[test]
fn a_renamed_harness_is_compared_and_restored_under_its_new_name() {
    for how in ["rename", "stopped rename", "no entry"] {
        let (m, cfg) = machine();
        let _home = m.home.enter();
        runtime(m.home.dirs()).block_on(async {
            let mut engine = writer(&cfg);
            let c = engine.client();
            let start = changes(c).await[0].revision;
            let (off, on) = if how == "no entry" {
                (start, start)
            } else {
                let off = set(c, "agent", "pdf", Some(false)).await.revision;
                (off, set(c, "agent", "pdf", Some(true)).await.revision)
            };
            save(c, "before", revision(off)).await.unwrap();
            let request = RenameRequest { from: "agent".into(), to: "writer".into(), replace: false };
            let old = on_disk(&cfg);
            if how == "stopped rename" {
                drop(engine);
                RenameIntent::prepare(&cfg.state_dir, &cfg.machine_config, m.repo.root(), request, &old).unwrap();
                write(&cfg.machine_config, &read(&cfg.machine_config).replace("harnesses.agent]", "harnesses.writer]"));
                engine = writer(&cfg);
                engine.client().draft_fresh().await.unwrap();
            } else {
                c.call::<ep::RenameHarness>((), &request).await.unwrap();
            }
            let c = engine.client();
            let history = changes(c).await;
            if how == "no entry" {
                assert_eq!(history.len(), 1, "a Harness without an entry leaves the Assignment as it is");
                let p = preview(c, &restore(snapshot("before"))).await;
                assert!(p.changes.harnesses.is_empty(), "{p:?}");
                let made = set(c, "writer", "pdf", Some(false)).await;
                assert_eq!(changes(c).await[0].previous, Some(made.revision - 1));
                return;
            }
            let rename = &history[0];
            assert_eq!(rename.renamed, Some(renamed("agent", "writer")), "{how}: {history:?}");
            assert_eq!((rename.previous, &rename.origin), (Some(on), &Some(AssignmentOrigin::Local)));
            // A rename moved the entry and changed no value in it.
            assert_eq!(rename.values, 0, "{rename:?}");
            assert_eq!(history[1].harnesses, ["agent"], "as it was called then");
            let filtered = AssignmentHistoryQuery { harness: Some("writer".into()), ..Default::default() };
            assert_eq!(list(c, &filtered).await.changes.len(), 3, "its earlier name is it too");

            let compare = CompareAssignmentsRequest { from: revision(off), to: AssignmentPoint::Now };
            let compared = c.call::<ep::CompareAssignments>((), &compare).await.unwrap();
            assert_eq!(compared.renamed, [renamed("agent", "writer")]);
            let [harness] = &compared.harnesses[..] else { panic!("{compared:?}") };
            assert_eq!((harness.harness.as_str(), harness.here, harness.items.len()), ("writer", true, 1));

            // Undone, restored whole and from the snapshot: `writer` in each.
            let undone = c.call::<ep::PreviewAssignmentRestore>((), &undo(rename.revision)).await.unwrap_err();
            assert_eq!(undone.status, Some(400));
            assert!(undone.message.contains("rename writer agent"), "{undone}");
            let targets =
                [RestoreTarget::Undo { revision: on }, RestoreTarget::Revision { revision: off }, snapshot("before")];
            for target in targets {
                let saved = apply(c, restore(target)).await.assignment;
                assert_eq!(saved.harnesses.keys().collect::<Vec<_>>(), ["writer"]);
                assert!(!saved.skill_enabled("writer", Some(&"pdf".parse().unwrap()), &Default::default()));
                set(c, "writer", "pdf", Some(true)).await;
            }
        });
    }
}

#[test]
fn a_restore_names_the_harnesses_that_came_or_went() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    let mut first = Assignment::default();
    first.set_harness("removed", false);
    first.save(&cfg.assignment).unwrap();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let start = changes(c).await[0].revision;
        let mut hand = Assignment::default();
        hand.set_harness("other", false);
        hand.save(&cfg.assignment).unwrap();
        c.draft_fresh().await.unwrap();
        let p = preview(c, &restore(RestoreTarget::Revision { revision: start })).await;
        assert_eq!((p.missing_harnesses, p.new_harnesses), (vec!["removed".into()], vec!["other".into()]));
        apply(c, restore(RestoreTarget::Revision { revision: start })).await;
        assert_eq!(on_disk(&cfg), first);
        // There already: nothing to restore, and no revision for it.
        let same = restore(RestoreTarget::Revision { revision: start });
        assert!(preview(c, &same).await.changes.harnesses.is_empty());
        let now = c.assignment().await.unwrap().revision;
        assert_eq!(apply(c, same).await.revision, now);
    });
}

#[test]
fn named_snapshots_are_unique_bounded_and_outlive_the_history() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let start = changes(c).await[0].revision;
        let off = set(c, "agent", "pdf", Some(false)).await;
        assert_eq!(save(c, "  work ", AssignmentPoint::Now).await.unwrap(), ["work"]);
        assert_eq!(save(c, "clean", revision(start)).await.unwrap(), ["clean", "work"]);
        for (name, from, status) in [
            ("work", AssignmentPoint::Now, 409),
            (" ", AssignmentPoint::Now, 400),
            ("two\nlines", AssignmentPoint::Now, 400),
            (&"x".repeat(81), AssignmentPoint::Now, 400),
            ("fine", revision(999), 404),
            ("fine", AssignmentPoint::Snapshot { name: "nope".into() }, 404),
        ] {
            assert_eq!(save(c, name, from).await.unwrap_err().status, Some(status), "{name:?}");
        }
        let rename = async |name: &str, to: &str| {
            let req = RenameNamedAssignment { name: name.into(), to: to.into() };
            c.call::<ep::RenameNamedAssignment>((), &req).await.map(|s| s.len()).map_err(|e| e.status.unwrap())
        };
        assert_eq!(rename("work", "clean").await, Err(409));
        assert_eq!(rename("nope", "new").await, Err(404));
        assert_eq!(rename("work", " office ").await, Ok(2));

        // The changes are gone; the snapshots aren't.
        let path = cfg.assignment_history_path();
        let mut file: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
        file["changes"] = serde_json::json!([]);
        write(&path, &file.to_string());
        assert_eq!(changes(c).await.len(), 1);
        apply(c, restore(snapshot("clean"))).await;
        assert_eq!(on_disk(&cfg), Assignment::default());
        assert_eq!(apply(c, restore(snapshot("office"))).await.assignment, off.assignment);

        for i in 2..50 {
            save(c, &format!("s{i}"), AssignmentPoint::Now).await.unwrap();
        }
        assert_eq!(save(c, "one too many", AssignmentPoint::Now).await.unwrap_err().status, Some(409));
        let delete = DeleteNamedAssignment { name: "s2".into() };
        assert_eq!(c.call::<ep::DeleteNamedAssignment>((), &delete).await.unwrap().len(), 49);
        assert_eq!(c.call::<ep::DeleteNamedAssignment>((), &delete).await.unwrap_err().status, Some(404));
        save(c, "one more", AssignmentPoint::Now).await.unwrap();
    });
}

/// A history that is gone, no JSON, from another version, in part
/// unreadable or not writable fails neither the start nor a write, and
/// never shows a wrong before or after.
#[test]
fn an_unreadable_history_blocks_nothing_and_is_kept_aside() {
    for damage in ["gone", "no json", "version", "directory", "part", "entry"] {
        let (m, cfg) = machine();
        let _home = m.home.enter();
        runtime(m.home.dirs()).block_on(async {
            let engine = writer(&cfg);
            let c = engine.client();
            let start = changes(c).await[0].revision;
            for (item, on) in [("pdf", false), ("notes", false), ("pdf", true)] {
                set(c, "agent", item, Some(on)).await;
            }
            let last = start + 3;
            drop(engine);
            let path = cfg.assignment_history_path();
            let good = read(&path);
            let mut file: serde_json::Value = serde_json::from_str(&good).unwrap();
            match damage {
                "gone" => std::fs::remove_file(&path).unwrap(),
                "no json" => write(&path, &good[..good.len() / 2]),
                "directory" => {
                    std::fs::remove_file(&path).unwrap();
                    std::fs::create_dir(&path).unwrap();
                }
                _ => {
                    match damage {
                        "version" => file["version"] = 99.into(),
                        // What the second change left, and the third found.
                        "part" => {
                            let key = file["changes"][2]["after"]["harnesses"]["agent"].as_str().unwrap().to_string();
                            file["harnesses"][key]["skills"]["pdf"] = true.into();
                        }
                        _ => file["changes"][2] = "nonsense".into(),
                    }
                    write(&path, &file.to_string());
                }
            }

            let engine = writer(&cfg);
            let c = engine.client();
            let page = list(c, &AssignmentHistoryQuery::default()).await;
            assert_eq!(page.revision, last, "{damage}");
            let whole = !matches!(damage, "part" | "entry");
            if whole {
                assert_eq!(page.changes.len(), 1, "{damage}: it starts again");
            } else {
                assert!(page.problem.is_some(), "{damage}");
                let shown: Vec<_> = page.changes.iter().map(|c| (c.revision, c.origin.is_some(), c.complete)).collect();
                let expected = match damage {
                    "part" => {
                        [(last, true, false), (last - 1, true, false), (last - 2, true, true), (start, false, true)]
                    }
                    _ => [(last, true, true), (last - 1, false, true), (last - 2, true, true), (start, false, true)],
                };
                assert_eq!(shown, expected, "{damage}");
                if damage == "part" {
                    let error = c.call::<ep::PreviewAssignmentRestore>((), &undo(last)).await.unwrap_err();
                    assert_eq!(error.status, Some(409), "{error}");
                }
            }
            let next = set(c, "agent", "pdf", Some(false)).await;
            assert_eq!(next.revision, last + 1, "{damage}");
            let page = list(c, &AssignmentHistoryQuery::default()).await;
            assert_eq!((page.changes[0].revision, page.changes[0].previous), (last + 1, Some(last)), "{damage}");
            assert!(page.changes[0].complete);
            let aside = path.with_extension("json.unreadable");
            assert_eq!(aside.exists(), damage != "gone", "{damage}");
        });
    }
}

/// The revision record and the history can each be lost: revisions still
/// only grow.
#[test]
fn a_lost_revision_record_goes_on_from_the_history() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        set(engine.client(), "agent", "pdf", Some(false)).await;
        let last = set(engine.client(), "agent", "notes", Some(false)).await.revision;
        drop(engine);
        std::fs::remove_file(cfg.assignment_revision_path()).unwrap();
        let engine = writer(&cfg);
        assert_eq!(engine.client().assignment().await.unwrap().revision, last);
        assert_eq!(set(engine.client(), "agent", "notes", None).await.revision, last + 1);
    });
}

#[test]
fn the_oldest_changes_go_when_there_are_too_many() {
    let (m, cfg) = machine();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        set(c, "agent", "pdf", Some(false)).await;
        save(c, "first", AssignmentPoint::Now).await.unwrap();
        // Copies of a change, as many as are kept.
        let path = cfg.assignment_history_path();
        let mut file: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
        let last = file["changes"].as_array().unwrap().last().unwrap().clone();
        let base = last["revision"].as_u64().unwrap();
        let more = (1..=600).map(|i| {
            let mut change = last.clone();
            change["revision"] = (base + i).into();
            change["previous"] = (base + i - 1).into();
            change["before"] = last["after"].clone();
            change
        });
        file["changes"].as_array_mut().unwrap().extend(more);
        write(&path, &file.to_string());
        let mut record: serde_json::Value = serde_json::from_str(&read(&cfg.assignment_revision_path())).unwrap();
        record["revision"] = (base + 600).into();
        drop(engine);
        write(&cfg.assignment_revision_path(), &record.to_string());
        let engine = writer(&cfg);
        let c = engine.client();
        let made = set(c, "agent", "pdf", Some(true)).await.revision;
        let file: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
        let kept = file["changes"].as_array().unwrap();
        assert_eq!((kept.len(), kept[499]["revision"].as_u64()), (500, Some(made)));
        let page = list(c, &AssignmentHistoryQuery { limit: Some(1000), ..Default::default() }).await;
        assert_eq!((page.changes.len(), page.more), (200, true), "a page is bounded too");
        assert!(!apply(c, restore(snapshot("first"))).await.assignment.skill_enabled(
            "agent",
            Some(&"pdf".parse().unwrap()),
            &Default::default()
        ));
    });
}
