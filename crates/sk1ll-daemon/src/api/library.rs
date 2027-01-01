//! Handlers of [`crate::local_api`]'s library endpoints.

use super::*;
use crate::local_api::{DeleteSearch, EditLibrary, LibraryMarks, LibraryView, SaveSearch};

pub(super) async fn library(State(d): St) -> Result<Json<LibraryView>> {
    Ok(Json(d.reading(|d| Ok(d.library())).await?))
}

pub(super) async fn edit(State(d): St, Json(req): Json<EditLibrary>) -> Result<Json<LibraryMarks>> {
    change(d, move |d| d.edit_library(&req)).await
}

pub(super) async fn save_search(State(d): St, Json(req): Json<SaveSearch>) -> Result<Json<LibraryMarks>> {
    change(d, move |d| d.save_search(req)).await
}

pub(super) async fn delete_search(State(d): St, Json(req): Json<DeleteSearch>) -> Result<Json<LibraryMarks>> {
    change(d, move |d| d.delete_search(&req.name)).await
}

/// Without the engine mutex, and never tried twice.
async fn change(
    d: Arc<Daemon>,
    f: impl FnOnce(&Daemon) -> Result<LibraryMarks> + Send + 'static,
) -> Result<Json<LibraryMarks>> {
    let done = tokio::task::spawn_blocking(move || f(&d)).await;
    Ok(Json(done.map_err(|e| Error::Internal(anyhow::anyhow!("daemon task failed: {e}")))??))
}
