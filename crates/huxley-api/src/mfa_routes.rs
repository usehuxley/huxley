//! `/api/v1/auth/mfa`: the signed-in user's own second factors. Staff use
//! passkeys (`/api/v1/auth/passkeys`) with recovery codes as the fallback;
//! authenticator apps are only for portal accounts (ADR-124).

use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth_routes::map_auth_error;
use crate::session::CurrentUser;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(status))
        .route("/recovery-codes", post(regenerate_recovery_codes))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MfaStatusView {
    /// Registered passkeys. Staff who sign in with a password need at least one.
    pub passkeys: i64,
    /// Unused recovery codes left.
    pub recovery_codes_remaining: i64,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasswordConfirmation {
    /// The user's current password, re-checked before the change.
    #[schema(format = Password)]
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCodesView {
    /// Shown only now. Each code signs in once if the passkeys are lost.
    pub recovery_codes: Vec<String>,
}

fn no_store<T: Serialize>(body: T) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// The signed-in user's MFA setup.
#[utoipa::path(get, path = "/api/v1/auth/mfa", tag = "auth",
    responses((status = 200, body = MfaStatusView)))]
pub async fn status(
    State(state): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<MfaStatusView>> {
    let status = state
        .auth
        .mfa_status(user.auth.user.id)
        .await
        .map_err(map_auth_error)?;
    Ok(Json(MfaStatusView {
        passkeys: status.passkeys,
        recovery_codes_remaining: status.recovery_codes_remaining,
    }))
}

/// Replaces the recovery codes. The old ones stop working.
#[utoipa::path(post, path = "/api/v1/auth/mfa/recovery-codes", tag = "auth",
    request_body = PasswordConfirmation,
    responses(
        (status = 200, body = RecoveryCodesView),
        (status = 409, description = "MFA not set up", body = ApiError, content_type = "application/problem+json"),
        (status = 422, description = "Wrong password", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn regenerate_recovery_codes(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<PasswordConfirmation>,
) -> ApiResult<Response> {
    let codes = state
        .auth
        .regenerate_recovery_codes(&user.ctx, user.auth.user.id, &body.password)
        .await
        .map_err(map_auth_error)?;
    Ok(no_store(RecoveryCodesView {
        recovery_codes: codes,
    }))
}
