//! `/api/v1/platform/updates`: whether a newer Huxley release is out
//! (ADR-126), and a check now. Needs `platform:email:manage`
//! (instance-wide), like the other instance settings owners look after.

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_updates::UpdateStatus;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/platform/updates", get(get_updates))
        .route("/platform/updates/check", post(check_updates))
}

/// The running version and what the last check found.
#[utoipa::path(get, path = "/api/v1/platform/updates", operation_id = "get_updates", tag = "system",
    responses((status = 200, body = UpdateStatus)))]
pub async fn get_updates(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<UpdateStatus>> {
    authed.require_instance(permissions::EMAIL_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let status = huxley_updates::status(&mut tx, &state.updates)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(status))
}

/// Checks for a new release now. A failed lookup isn't an error here: it's
/// in `lastError`.
#[utoipa::path(post, path = "/api/v1/platform/updates/check", operation_id = "check_updates", tag = "system",
    responses((status = 200, body = UpdateStatus),
              (status = 409, description = "Update checks are off (`updates.check = false`)",
                body = ApiError, content_type = "application/problem+json")))]
pub async fn check_updates(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<UpdateStatus>> {
    authed.require_instance(permissions::EMAIL_MANAGE)?;
    if !state.updates.enabled() {
        return Err(ApiError::conflict(
            "Update checks are off (`updates.check = false`).",
        ));
    }
    let status = huxley_updates::check(&state.db, &state.updates)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    Ok(Json(status))
}
