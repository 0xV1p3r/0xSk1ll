//! Handlers of [`crate::local_api`]'s activity endpoints.

use axum::Json;
use axum::extract::{Query, State};

use super::St;
use crate::error::Result;
use crate::local_api::{ActivityPage, ActivityQuery};

pub(super) async fn activity(State(d): St, Query(q): Query<ActivityQuery>) -> Result<Json<ActivityPage>> {
    Ok(Json(d.reading(move |d| d.activity(&q)).await?))
}
