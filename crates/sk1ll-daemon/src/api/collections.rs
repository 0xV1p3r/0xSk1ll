//! Handlers of [`crate::local_api`]'s collection endpoints, and of tagging
//! several items.

use super::*;
use crate::local_api::{
    CollectionView, CollectionsView, CreateCollection, DeleteCollection, EditCollection, EditTagsOfMany, ItemTags,
};

pub(super) async fn collections(State(d): St) -> Result<Json<CollectionsView>> {
    Ok(Json(d.reading(|d| d.collections()).await?))
}

pub(super) async fn create(State(d): St, Json(req): Json<CreateCollection>) -> Result<Json<CollectionView>> {
    Ok(Json(d.blocking(move |d, eng| d.create_collection(eng, &req)).await?))
}

pub(super) async fn edit(State(d): St, Json(req): Json<EditCollection>) -> Result<Json<CollectionView>> {
    Ok(Json(d.blocking(move |d, eng| d.edit_collection(eng, &req)).await?))
}

pub(super) async fn delete(State(d): St, Json(req): Json<DeleteCollection>) -> Result<StatusCode> {
    d.blocking(move |d, eng| d.delete_collection(eng, &req.id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn edit_tags_of_many(State(d): St, Json(req): Json<EditTagsOfMany>) -> Result<Json<Vec<ItemTags>>> {
    Ok(Json(d.blocking(move |d, eng| d.edit_tags_of_many(eng, &req)).await?))
}
