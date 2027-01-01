//! The repo's collections, and tagging several items. Each change is one
//! Draft change of one file; what a collection's change means for the
//! Harnesses it is on in, the reconcile after it does.

use super::*;

use std::collections::BTreeMap;

use sk1ll_core::collections::{self, Collection, Inventory};
use sk1ll_core::{Collections, ItemId, ItemRef};

use crate::local_api::{
    AssignedItem, CollectionView, CollectionsView, CreateCollection, EditCollection, EditTagsOfMany, ItemTags,
};

impl Daemon {
    /// A reader: every collection, its members named.
    pub(crate) fn collections(&self) -> Result<CollectionsView> {
        let items = Repo::open(self.repo_root())?.item_ids()?;
        let all = match Collections::load(self.repo_root()) {
            Ok(all) => all,
            Err(e) => return Ok(CollectionsView { collections: Vec::new(), problem: Some(e.to_string()) }),
        };
        let names = names(&items);
        let mut collections: Vec<_> = all.iter().map(|collection| view(collection, &names)).collect();
        collections.sort_by_cached_key(|c| (c.name.to_lowercase(), c.id.clone()));
        Ok(CollectionsView { collections, problem: None })
    }

    pub(crate) fn create_collection(&self, eng: &mut Engine, req: &CreateCollection) -> Result<CollectionView> {
        self.edit_by_item_id(eng, |repo| {
            let collection = collections::create(repo, req)?;
            Ok(view(&collection, &names(&repo.item_ids()?)))
        })
    }

    pub(crate) fn edit_collection(&self, eng: &mut Engine, req: &EditCollection) -> Result<CollectionView> {
        self.edit_by_item_id(eng, |repo| {
            let collection = collections::edit(repo, req)?;
            Ok(view(&collection, &names(&repo.item_ids()?)))
        })
    }

    pub(crate) fn delete_collection(&self, eng: &mut Engine, id: &ItemId) -> Result<()> {
        self.edit_by_item_id(eng, |repo| collections::delete(repo, id))
    }

    pub(crate) fn edit_tags_of_many(&self, eng: &mut Engine, req: &EditTagsOfMany) -> Result<Vec<ItemTags>> {
        self.edit_by_item_id(eng, |repo| sk1ll_core::tags::edit_many(repo, &req.items, &req.add, &req.remove))
    }

    /// Changes a file of the repo that names items by Item ID, then
    /// reconciles. A hand-made item gets its ID first.
    pub(super) fn edit_by_item_id<T>(
        &self,
        eng: &mut Engine,
        edit: impl FnOnce(&Repo) -> sk1ll_core::Result<T>,
    ) -> Result<T> {
        self.require_repo()?;
        self.lock_repo(eng)?;
        let repo = Repo::open(self.repo_root())?;
        repo.assign_missing_ids()?;
        let edited = edit(&repo)?;
        self.reconcile(eng)?;
        Ok(edited)
    }
}

fn names(items: &Inventory) -> BTreeMap<&ItemId, &ItemRef> {
    items.iter().filter_map(|(item, id)| Some((id.as_ref()?, item))).collect()
}

fn view(collection: &Collection, names: &BTreeMap<&ItemId, &ItemRef>) -> CollectionView {
    let Collection { id, name, description, items } = collection;
    let named = |id: &ItemId| AssignedItem { id: id.clone(), item: names.get(id).map(|item| (*item).clone()) };
    let mut items: Vec<_> = items.iter().map(named).collect();
    items.sort_by_cached_key(|i| {
        (i.item.is_none(), i.item.as_ref().map(|item| item.name().to_lowercase()), i.item.clone())
    });
    CollectionView { id: id.clone(), name: name.clone(), description: description.clone(), items }
}
