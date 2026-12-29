//! Handlers of [`crate::local_api`]'s recovery endpoints.

use axum::Json;
use axum::extract::{Query, State};
use sk1ll_core::recovery::{DiscardPlan, Discarded, RestorePlan, Restored};

use super::{Fresh, St, snapshot};
use crate::error::Result;
use crate::local_api::{
    DiscardReviewed, ExportRecovered, RecoveryExport, RecoveryGroups, RecoveryQuery, RecoverySelection,
    RestoreRecovered,
};

pub(super) async fn groups(State(d): St, Query(q): Query<RecoveryQuery>) -> Result<Json<RecoveryGroups>> {
    let entries = snapshot(Fresh { fresh: q.fresh }, &d).await?.recovered_entries()?;
    Ok(Json(d.reading(move |d| d.recovery_groups(entries.clone(), &q)).await?))
}

pub(super) async fn preview_restore(State(d): St, Json(select): Json<RecoverySelection>) -> Result<Json<RestorePlan>> {
    Ok(Json(d.reading(move |d| d.preview_recovery_restore(&select)).await?))
}

pub(super) async fn restore(State(d): St, Json(req): Json<RestoreRecovered>) -> Result<Json<Vec<Restored>>> {
    Ok(Json(d.blocking(move |d, eng| d.restore_recovered(eng, &req)).await?))
}

pub(super) async fn preview_discard(State(d): St, Json(select): Json<RecoverySelection>) -> Result<Json<DiscardPlan>> {
    Ok(Json(d.reading(move |d| d.preview_recovery_discard(&select)).await?))
}

pub(super) async fn discard(State(d): St, Json(req): Json<DiscardReviewed>) -> Result<Json<Vec<Discarded>>> {
    Ok(Json(d.blocking(move |d, eng| d.discard_reviewed(eng, &req)).await?))
}

pub(super) async fn export(State(d): St, Json(req): Json<ExportRecovered>) -> Result<Json<RecoveryExport>> {
    Ok(Json(d.blocking(move |d, eng| d.export_recovered(eng, &req)).await?))
}
