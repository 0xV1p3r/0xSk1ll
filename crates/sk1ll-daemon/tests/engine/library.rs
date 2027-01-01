//! `/library`: this Machine's marks and their file, and what the Library is
//! told about placement.

use sk1ll_core::ItemId;
use sk1ll_core::library::{LibraryPlacement, Reported, placement};
use sk1ll_daemon::local_api::{
    DeleteSearch, EditLibrary, Event, LibraryFilters, LibraryView, MovePin, SaveSearch, SavedSearch,
};
use sk1ll_testkit::Skill;

use super::*;

fn id(text: &str) -> ItemId {
    ItemId::from_text(text).unwrap()
}

async fn view(engine: &Engine) -> LibraryView {
    engine.client().call::<ep::Library>((), &()).await.unwrap()
}

#[test]
fn marks_are_kept_in_a_private_file_that_is_never_overwritten_unread() {
    use std::os::unix::fs::PermissionsExt;
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf"));
    m.repo.commit_all("items");
    let file = cfg.library_path();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let edit = |edit: EditLibrary| async move { c.call::<ep::EditLibrary>((), &edit).await };
        assert_eq!(view(&engine).await.marks, Default::default());
        assert!(!file.exists(), "reading writes nothing");

        // An Item ID no item has is kept, for when the item comes back.
        let pin = vec![id("pdf"), id("gone")];
        edit(EditLibrary { favorite: vec![id("gone")], pin, ..Default::default() }).await.unwrap();
        let move_pin = Some(MovePin { id: id("gone"), before: Some(id("pdf")) });
        let marks = edit(EditLibrary { move_pin, ..Default::default() }).await.unwrap();
        assert_eq!((marks.favorites, marks.pins), (vec![id("gone")], vec![id("gone"), id("pdf")]));
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(m.repo.git(&["status", "--porcelain"]), "", "nothing of it is in the repo");

        let search = |text: &str| SavedSearch {
            name: "Docs".into(),
            search: text.into(),
            filters: LibraryFilters { broken: true, ..Default::default() },
        };
        let save = |search, replace| async move { c.call::<ep::SaveSearch>((), &SaveSearch { search, replace }).await };
        save(search("a"), false).await.unwrap();
        assert_eq!(save(search("b"), false).await.unwrap_err().status, Some(409));
        assert_eq!(save(search("b"), true).await.unwrap().searches, [search("b")]);
        let delete = |name: &str| {
            let name = name.to_string();
            async move { c.call::<ep::DeleteSearch>((), &DeleteSearch { name }).await }
        };
        assert_eq!(delete("nope").await.unwrap_err().status, Some(404));
        assert_eq!(delete("docs").await.unwrap().searches, []);

        // What can't be read says so, stops nothing, and is kept twice over.
        for (n, kept) in ["library.json.unreadable", "library.json.unreadable-2"].into_iter().enumerate() {
            let text = format!("{{\"version\": 99, \"n\": {n}}}");
            write(&file, &text);
            let seen = view(&engine).await;
            assert!(seen.marks.problem.as_ref().unwrap().contains("another version"), "{seen:?}");
            assert_eq!((seen.marks.pins.len(), seen.changed.len()), (0, 1));
            assert_eq!(read(&file), text);
            let marks = edit(EditLibrary { pin: vec![id("pdf")], ..Default::default() }).await.unwrap();
            assert_eq!((marks.pins, marks.problem), (vec![id("pdf")], None));
            assert_eq!(read(&file.with_file_name(kept)), text);
        }

        // A reader changes nothing.
        drop(engine);
        let reader = Engine::for_tests(cfg.clone(), false, Duration::ZERO).unwrap();
        assert_eq!(view(&reader).await.marks.pins, [id("pdf")]);
        let refused = reader.client().call::<ep::EditLibrary>((), &EditLibrary::default()).await;
        assert_eq!(refused.unwrap_err().status, Some(409));
    });
}

#[test]
fn a_report_from_before_a_failed_sync_says_nothing_about_placement() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    m.repo.skill(Skill::new("pdf").id("pdf"));
    m.repo.commit_all("items");
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let c = engine.client();
        let state = || async {
            let (view, status) = (view(&engine).await, c.status().await.unwrap());
            let entry = c.call::<ep::Skills>((), &()).await.unwrap_or_default();
            let on = entry.first().map_or(vec!["agent".to_string()], |entry| entry.enabled_harnesses.clone());
            let placed = status.report.items.iter().find(|i| i.id == id("pdf")).and_then(|i| i.placed_in.clone());
            let stale = view.sync_error.is_some();
            placement(&on, Reported { stale, complete: status.report.inventory_complete, placed_in: placed.as_deref() })
        };
        assert_eq!(state().await, LibraryPlacement::Unknown, "nothing synced yet");
        c.draft_fresh().await.unwrap();
        assert_eq!(state().await, LibraryPlacement::Placed);
        let manifest = m.repo.root().join("sk1ll.toml");
        let good = read(&manifest);
        write(&manifest, "not toml");
        let _ = c.draft_fresh().await;
        assert!(view(&engine).await.sync_error.is_some());
        assert_eq!(state().await, LibraryPlacement::Unknown);
        write(&manifest, &good);
        c.draft_fresh().await.unwrap();
        assert_eq!(state().await, LibraryPlacement::Placed);
        // A hand edit is a Conflict, so the item isn't there.
        write(&placed(&m, "pdf"), "by hand");
        c.draft_fresh().await.unwrap();
        assert_eq!(state().await, LibraryPlacement::Unplaced);
    });
}

#[test]
fn a_change_of_the_marks_tells_open_windows() {
    let (m, cfg) = fixture();
    let _home = m.home.enter();
    runtime(m.home.dirs()).block_on(async {
        let engine = writer(&cfg);
        let mut events = engine.client().events().await.unwrap();
        let edit = EditLibrary { favorite: vec![id("pdf")], ..Default::default() };
        for _ in 0..2 {
            engine.client().call::<ep::EditLibrary>((), &edit).await.unwrap();
        }
        assert_eq!(events.next().await.unwrap().unwrap(), Event::Library);
        // Made twice, it changed something once.
        let more = tokio::time::timeout(Duration::from_millis(200), events.next()).await;
        assert!(more.is_err(), "{more:?}");
    });
}
