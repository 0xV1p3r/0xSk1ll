use super::*;

pub fn golden() -> Value {
    json!({
        "collections_view": sample(CollectionsView {
            collections: vec![CollectionView {
                id: id("01J0RELEASE"),
                name: "Release work".into(),
                description: Some("What a release needs".into()),
                items: vec![
                    AssignedItem { id: id("01J0DEPLOY"), item: Some(item("skill:deploy")) },
                    AssignedItem { id: id("01J0GONE"), item: None },
                ],
            }],
            problem: Some("collections.toml does not parse".into()),
        }),
        "create_collection": sample(CreateCollection {
            name: "Release work".into(),
            description: Some("What a release needs".into()),
            items: vec![item("skill:deploy")],
        }),
        "edit_collection": sample(edit()),
        "edit_tags_of_many": sample(EditTagsOfMany {
            items: vec![item("skill:deploy"), item("rule:style")],
            add: vec!["release".into()],
            remove: vec!["old".into()],
        }),
    })
}

pub fn edit() -> EditCollection {
    EditCollection {
        id: id("01J0RELEASE"),
        name: Some("Releases".into()),
        description: Some(String::new()),
        add: vec![item("rule:style")],
        remove: vec![item("skill:deploy")],
        remove_ids: vec![id("01J0GONE")],
    }
}
