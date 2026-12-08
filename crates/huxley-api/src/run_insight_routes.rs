//! The Engine dashboard's numbers and the Runs page's failures.

use axum::Json;
use axum::extract::{Query, State};
use huxley_authz::permissions;
use huxley_db::begin_scoped;
use huxley_engine::insights::{self, EngineStats, Failures, Range};
use serde::Deserialize;
use time::OffsetDateTime;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RangeQuery {
    /// `24h`, `7d` (the default) or `30d`, ending now.
    pub range: Option<Range>,
}

/// Organizations in the caller's scope where they may read workflow runs.
async fn readable_orgs(state: &AppState, authed: &Authed) -> ApiResult<Vec<Uuid>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let rows: Vec<(Uuid, String)> = sqlx::query_as("SELECT id, path::text FROM organizations")
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(rows
        .into_iter()
        .filter(|(_, path)| {
            authed
                .principal
                .can_at_path(permissions::WORKFLOW_READ, path)
        })
        .map(|(id, _)| id)
        .collect())
}

/// Run counts, success rate, run times and what's running now, over runs
/// of published workflow versions the caller can view.
#[utoipa::path(get, path = "/api/v1/runs/stats", operation_id = "engine_run_stats", tag = "workflows",
    params(RangeQuery), responses((status = 200, body = EngineStats)))]
pub async fn run_stats(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<RangeQuery>,
) -> ApiResult<Json<EngineStats>> {
    let orgs = readable_orgs(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let numbers = insights::stats(
        &mut tx,
        &orgs,
        query.range.unwrap_or_default(),
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(numbers))
}

/// Failed runs of published workflow versions the caller can view, grouped
/// by workflow, the step that failed and the message, latest first.
#[utoipa::path(get, path = "/api/v1/runs/failures", operation_id = "engine_run_failures", tag = "workflows",
    params(RangeQuery), responses((status = 200, body = Failures)))]
pub async fn run_failures(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<RangeQuery>,
) -> ApiResult<Json<Failures>> {
    let orgs = readable_orgs(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let failures = insights::failures(
        &mut tx,
        &orgs,
        query.range.unwrap_or_default(),
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(failures))
}
