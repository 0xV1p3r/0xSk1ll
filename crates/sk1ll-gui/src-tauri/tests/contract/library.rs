use super::*;

pub fn golden() -> Value {
    let search = || SavedSearch {
        name: "Broken imports".into(),
        search: "pdf".into(),
        filters: LibraryFilters {
            kind: Some(ContentType::Import),
            tag: Some("docs".into()),
            harness: Some("claude".into()),
            collection: Some(id("01J0RELEASE")),
            placement: Some(LibraryPlacement::Unplaced),
            changed_days: Some(7),
            favorite: true,
            pinned: true,
            findings: true,
            broken: true,
        },
    };
    let changed = |source, at| ItemChanged { item: item("skill:deploy"), id: Some(id("01J0DEPLOY")), source, at };
    let marks = || LibraryMarks {
        favorites: vec![id("01J0DEPLOY")],
        pins: vec![id("01J0DEPLOY"), id("01J0GONE")],
        searches: vec![search(), SavedSearch { name: "All".into(), ..SavedSearch::default() }],
        problem: Some("library.json can't be read".into()),
    };
    json!({
        "view": sample(LibraryView {
            marks: marks(),
            changed: vec![ItemChanged { id: None, ..changed(ChangedSource::Unknown, None) }],
            changed_problem: Some("git log failed".into()),
            sync_error: Some("sync: codex is locked".into()),
        }),
        "marks": sample(marks()),
        "changed_source": by_tag("source", [
            changed(ChangedSource::Draft, Some(1_760_000_000)),
            changed(ChangedSource::Commit, Some(1_760_000_000)),
            changed(ChangedSource::Unknown, None),
        ]),
        "placement": by_name([
            LibraryPlacement::Unassigned, LibraryPlacement::Unplaced, LibraryPlacement::Unknown, LibraryPlacement::Placed,
        ]),
        "edit": [
            sample(EditLibrary {
                favorite: vec![id("01J0DEPLOY")],
                unfavorite: vec![id("01J0STYLE")],
                pin: vec![id("01J0DEPLOY")],
                unpin: vec![id("01J0STYLE")],
                move_pin: Some(MovePin { id: id("01J0DEPLOY"), before: Some(id("01J0GONE")) }),
            }),
            sample(EditLibrary {
                move_pin: Some(MovePin { id: id("01J0DEPLOY"), before: None }),
                ..EditLibrary::default()
            }),
        ],
        "save_search": sample(SaveSearch { search: search(), replace: true }),
    })
}
