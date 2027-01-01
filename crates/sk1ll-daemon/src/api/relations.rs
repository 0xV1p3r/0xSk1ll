//! What items need of each other, and what a change would do to that. Only
//! an edit writes.

use super::*;
use crate::local_api::{
    EditRelations, Impact, ItemRelations, PlannedChange, RelatedImports, RelatedImportsRequest, RelationsQuery,
    RelationsView,
};

pub(super) async fn relations(State(d): St) -> Result<Json<RelationsView>> {
    Ok(Json(d.reading(|d| d.relations()).await?))
}

pub(super) async fn item(State(d): St, Query(q): Query<RelationsQuery>) -> Result<Json<ItemRelations>> {
    Ok(Json(d.reading(move |d| d.item_relations(&q.item)).await?))
}

pub(super) async fn edit(State(d): St, Json(req): Json<EditRelations>) -> Result<Json<ItemRelations>> {
    Ok(Json(d.blocking(move |d, eng| d.edit_relations(eng, &req)).await?))
}

pub(super) async fn impact(State(d): St, Json(change): Json<PlannedChange>) -> Result<Json<Impact>> {
    Ok(Json(d.reading(move |d| d.impact(&change)).await?))
}

pub(super) async fn related(State(d): St, Json(req): Json<RelatedImportsRequest>) -> Result<Json<RelatedImports>> {
    Ok(Json(d.related_imports(req).await?))
}
