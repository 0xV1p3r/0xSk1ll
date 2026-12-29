//! An item's history (see [`crate::local_api::HistoryQuery`]). Everything
//! but the restore only reads, on the reading path.

use super::*;
use crate::local_api::{
    CompareQuery, Comparison, DeletedItem, HistoryQuery, ItemHistory, RestorePreview, RestoreRevision,
    RestoreRevisionRequest, RestoredRevision,
};

pub(super) async fn history(State(d): St, Query(q): Query<HistoryQuery>) -> Result<Json<ItemHistory>> {
    Ok(Json(d.reading(move |d| d.item_history(&q)).await?))
}

pub(super) async fn deleted(State(d): St) -> Result<Json<Vec<DeletedItem>>> {
    Ok(Json(d.reading(|d| d.deleted_items()).await?))
}

pub(super) async fn compare(State(d): St, Query(q): Query<CompareQuery>) -> Result<Json<Comparison>> {
    Ok(Json(d.reading(move |d| d.compare_revisions(&q)).await?))
}

pub(super) async fn preview(State(d): St, Query(q): Query<RestoreRevision>) -> Result<Json<RestorePreview>> {
    Ok(Json(d.reading(move |d| d.preview_restore_revision(&q)).await?))
}

pub(super) async fn restore(State(d): St, Json(req): Json<RestoreRevisionRequest>) -> Result<Json<RestoredRevision>> {
    Ok(Json(d.restore_revision(req).await?))
}
