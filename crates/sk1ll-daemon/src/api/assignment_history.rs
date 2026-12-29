use axum::Json;
use axum::extract::{Path, Query, State};

use super::St;
use crate::error::{Error, Result};
use crate::local_api::{
    AssignmentChangeDetails, AssignmentComparison, AssignmentHistory, AssignmentHistoryQuery, AssignmentRestorePreview,
    AssignmentUpdate, CompareAssignmentsRequest, DeleteNamedAssignment, NamedAssignment, RenameNamedAssignment,
    RestoreAssignmentRequest, SaveNamedAssignment,
};

pub(super) async fn history(
    State(d): St,
    Query(query): Query<AssignmentHistoryQuery>,
) -> Result<Json<AssignmentHistory>> {
    Ok(Json(d.reading(move |d| d.assignment_history(&query)).await?))
}

pub(super) async fn change(State(d): St, Path(revision): Path<String>) -> Result<Json<AssignmentChangeDetails>> {
    let revision = revision.parse().map_err(|_| Error::BadRequest(format!("`{revision}` is no revision")))?;
    Ok(Json(d.reading(move |d| d.assignment_change(revision)).await?))
}

pub(super) async fn compare(
    State(d): St,
    Json(req): Json<CompareAssignmentsRequest>,
) -> Result<Json<AssignmentComparison>> {
    Ok(Json(d.reading(move |d| d.compare_assignments(&req)).await?))
}

pub(super) async fn snapshots(State(d): St) -> Result<Json<Vec<NamedAssignment>>> {
    Ok(Json(d.reading(|d| d.named_assignments()).await?))
}

pub(super) async fn save_snapshot(
    State(d): St,
    Json(req): Json<SaveNamedAssignment>,
) -> Result<Json<Vec<NamedAssignment>>> {
    Ok(Json(d.blocking(move |d, _| d.save_named_assignment(&req)).await?))
}

pub(super) async fn rename_snapshot(
    State(d): St,
    Json(req): Json<RenameNamedAssignment>,
) -> Result<Json<Vec<NamedAssignment>>> {
    Ok(Json(d.blocking(move |d, _| d.rename_named_assignment(&req)).await?))
}

pub(super) async fn delete_snapshot(
    State(d): St,
    Json(req): Json<DeleteNamedAssignment>,
) -> Result<Json<Vec<NamedAssignment>>> {
    Ok(Json(d.blocking(move |d, _| d.delete_named_assignment(&req.name)).await?))
}

pub(super) async fn preview_restore(
    State(d): St,
    Json(req): Json<RestoreAssignmentRequest>,
) -> Result<Json<AssignmentRestorePreview>> {
    Ok(Json(d.reading(move |d| d.preview_assignment_restore(&req)).await?))
}

pub(super) async fn restore(State(d): St, Json(req): Json<RestoreAssignmentRequest>) -> Result<Json<AssignmentUpdate>> {
    Ok(Json(d.blocking(move |d, eng| d.restore_assignment(eng, &req)).await?))
}
