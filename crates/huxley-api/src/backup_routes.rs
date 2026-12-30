//! System backups (ADR-145): the settings, Back Up Now, test restores, and
//! the history.
//! Needs `platform:backup:manage` (instance-wide).

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::EngineError;
use huxley_engine::backup::test_restore::{self, TestRun};
use huxley_engine::backup::{self, Run, Settings, State as BackupState};
use serde::Deserialize;
use utoipa::IntoParams;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/platform/backup", get(get_backup).put(put_backup))
        .route("/platform/backup/run", post(run_backup))
        .route("/platform/backup/runs", get(list_runs))
        .route("/platform/backup/test", post(run_test_restore))
        .route("/platform/backup/tests", get(list_test_restores))
}

fn map(e: EngineError) -> ApiError {
    match e {
        EngineError::Invalid(m) => {
            let (field, message) = m.split_once(": ").unwrap_or(("", m.as_str()));
            ApiError::validation().with_field_error(format!("/{field}"), message.to_owned())
        }
        other => ApiError::internal(&other),
    }
}

/// Test restores need `CREATEDB` on the database owner's login (sc-428):
/// said when they're turned on or run, not first at 4 a.m. Checked where
/// this process has the owner's connection.
pub(crate) async fn can_test_restore(state: &AppState) -> Result<(), String> {
    let Some(owner) = &state.owner_db else {
        return Ok(());
    };
    test_restore::check_can_create_databases(owner)
        .await
        .map_err(|m| sentence(&m))
}

/// `m` with a capital letter and a full stop, for a form.
pub(crate) fn sentence(m: &str) -> String {
    let mut chars = m.chars();
    let mut out: String = chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect());
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

#[utoipa::path(get, path = "/api/v1/platform/backup", operation_id = "get_backup", tag = "system",
    responses((status = 200, body = BackupState)))]
pub async fn get_backup(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<BackupState>> {
    authed.require_instance(permissions::BACKUP_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let s = backup::get(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(s))
}

#[utoipa::path(put, path = "/api/v1/platform/backup", operation_id = "put_backup", tag = "system",
    request_body = Settings,
    responses((status = 200, body = BackupState),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn put_backup(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<Settings>,
) -> ApiResult<Json<BackupState>> {
    authed.require_instance(permissions::BACKUP_MANAGE)?;
    if body.test_restores
        && let Err(m) = can_test_restore(&state).await
    {
        return Err(ApiError::validation().with_field_error("/testRestores", m));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let s = backup::set(&mut tx, &authed.user.ctx, &body)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(s))
}

/// Queues a backup now; a scheduler process starts it within seconds.
#[utoipa::path(post, path = "/api/v1/platform/backup/run", operation_id = "run_backup", tag = "system",
    responses((status = 202, body = Run),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn run_backup(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<(StatusCode, Json<Run>)> {
    authed.require_instance(permissions::BACKUP_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let run = backup::request(&mut tx, &authed.user.ctx)
        .await
        .map_err(map)?;
    let Some(run) = run else {
        return Err(ApiError::conflict("A backup is already queued or running."));
    };
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RunsQuery {
    /// At most this many (default 50).
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/api/v1/platform/backup/runs", operation_id = "list_backup_runs", tag = "system",
    params(RunsQuery), responses((status = 200, body = Vec<Run>)))]
pub async fn list_runs(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<RunsQuery>,
) -> ApiResult<Json<Vec<Run>>> {
    authed.require_instance(permissions::BACKUP_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let runs = backup::runs(&mut tx, query.limit.unwrap_or(50))
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(runs))
}

/// Queues a test restore of the newest backup now (Test Restore Now); a
/// scheduler process starts it within seconds.
#[utoipa::path(post, path = "/api/v1/platform/backup/test", operation_id = "run_backup_test", tag = "system",
    responses((status = 202, body = TestRun),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn run_test_restore(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<(StatusCode, Json<TestRun>)> {
    authed.require_instance(permissions::BACKUP_MANAGE)?;
    if let Err(m) = can_test_restore(&state).await {
        return Err(ApiError::validation().with_field_error("/testRestores", m));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let run = test_restore::request(&mut tx, &authed.user.ctx)
        .await
        .map_err(map)?;
    let Some(run) = run else {
        return Err(ApiError::conflict(
            "A test restore is already queued or running.",
        ));
    };
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[utoipa::path(get, path = "/api/v1/platform/backup/tests", operation_id = "list_backup_tests", tag = "system",
    params(RunsQuery), responses((status = 200, body = Vec<TestRun>)))]
pub async fn list_test_restores(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<RunsQuery>,
) -> ApiResult<Json<Vec<TestRun>>> {
    authed.require_instance(permissions::BACKUP_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let runs = test_restore::runs(&mut tx, query.limit.unwrap_or(20))
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(runs))
}
