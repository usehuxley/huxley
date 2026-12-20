//! `/api/v1/me/ui-preferences/{key}`: the signed-in person's own UI
//! preferences (sc-184), small JSON values by key such as the ticket page's
//! layout. Only ever the caller's own: the user comes from the session,
//! never from the request.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::session::CurrentUser;
use crate::{ApiError, ApiResult, AppState};

/// The most a value may take, as JSON.
pub const MAX_VALUE_BYTES: usize = 32 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/me/ui-preferences/{key}",
        get(get_ui_preference)
            .put(set_ui_preference)
            .delete(clear_ui_preference),
    )
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// A key: lowercase letters, digits, `.`, `_` and `-`, starting with a
/// letter, at most 64 characters (`ticket.layout`).
fn check_key(key: &str) -> ApiResult<()> {
    let mut chars = key.chars();
    let ok = key.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c));
    if ok {
        Ok(())
    } else {
        Err(ApiError::validation().with_field_error(
            "/key",
            "Use lowercase letters, digits, '.', '_' and '-', starting with a letter.",
        ))
    }
}

/// One preference: `value` is null when it was never set (or was cleared).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UiPreference {
    pub key: String,
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetUiPreference {
    /// Any JSON, up to 32 KiB.
    pub value: serde_json::Value,
}

/// One of your UI preferences.
#[utoipa::path(get, path = "/api/v1/me/ui-preferences/{key}", tag = "auth",
    params(("key" = String, Path, description = "Preference key, e.g. ticket.layout")),
    responses((status = 200, body = UiPreference), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_ui_preference(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(key): Path<String>,
) -> ApiResult<Json<UiPreference>> {
    check_key(&key)?;
    let mut conn = state.db.acquire().await.map_err(db_err)?;
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM user_ui_preferences WHERE user_id = $1 AND key = $2")
            .bind(user.auth.user.id)
            .bind(&key)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    Ok(Json(UiPreference { key, value }))
}

/// Sets one of your UI preferences.
#[utoipa::path(put, path = "/api/v1/me/ui-preferences/{key}", tag = "auth",
    params(("key" = String, Path, description = "Preference key, e.g. ticket.layout")),
    request_body = SetUiPreference,
    responses((status = 204), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_ui_preference(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(key): Path<String>,
    Json(body): Json<SetUiPreference>,
) -> ApiResult<StatusCode> {
    check_key(&key)?;
    if body.value.is_null() {
        return Err(ApiError::validation()
            .with_field_error("/value", "Clear a preference with DELETE instead."));
    }
    if body.value.to_string().len() > MAX_VALUE_BYTES {
        return Err(
            ApiError::validation().with_field_error("/value", "Too large (32 KiB at most).")
        );
    }
    let mut conn = state.db.acquire().await.map_err(db_err)?;
    sqlx::query(
        "INSERT INTO user_ui_preferences (user_id, key, value) VALUES ($1, $2, $3) \
         ON CONFLICT (user_id, key) DO UPDATE SET value = excluded.value, updated_at = now()",
    )
    .bind(user.auth.user.id)
    .bind(&key)
    .bind(&body.value)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Clears one of your UI preferences, back to the default.
#[utoipa::path(delete, path = "/api/v1/me/ui-preferences/{key}", tag = "auth",
    params(("key" = String, Path, description = "Preference key, e.g. ticket.layout")),
    responses((status = 204), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn clear_ui_preference(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(key): Path<String>,
) -> ApiResult<StatusCode> {
    check_key(&key)?;
    let mut conn = state.db.acquire().await.map_err(db_err)?;
    sqlx::query("DELETE FROM user_ui_preferences WHERE user_id = $1 AND key = $2")
        .bind(user.auth.user.id)
        .bind(&key)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}
