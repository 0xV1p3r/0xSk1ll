//! Handlers of [`crate::local_api`]'s portable endpoints.

use super::*;
use crate::local_api::{
    ExportConfigRequest, ExportedConfig, RestoreConfigPreview, RestoreConfigRequest, RestoredConfig,
};

/// A document in a JSON string, where most of its quotes and line ends take
/// two bytes. The document's own limit is checked as it is read.
pub(super) const MAX_BODY: usize = 2 * sk1ll_core::portable::MAX_BYTES + 64 * 1024;

pub(super) async fn export(State(d): St, Json(req): Json<ExportConfigRequest>) -> Result<Json<ExportedConfig>> {
    Ok(Json(d.blocking(move |d, _| d.export_config(req.app)).await?))
}

pub(super) async fn preview(State(d): St, Json(req): Json<RestoreConfigRequest>) -> Result<Json<RestoreConfigPreview>> {
    Ok(Json(d.reading(move |d| d.preview_restore_config(&req.request)).await?))
}

pub(super) async fn restore(State(d): St, Json(req): Json<RestoreConfigRequest>) -> Result<Json<RestoredConfig>> {
    let _harnesses = d.harness_changes.lock().await;
    Ok(Json(d.blocking(move |d, eng| d.restore_config(eng, &req)).await?))
}
