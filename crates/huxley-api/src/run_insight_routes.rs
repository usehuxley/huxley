//! The Engine dashboard's numbers and the Runs page's failures.

use axum::Json;
use axum::extract::{Path, Query, State};
use huxley_authz::permissions;
use huxley_db::begin_scoped;
use huxley_engine::insights::{self, EngineStats, Explanation, Failures, Range, RunFailure};
use huxley_engine::runs;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::workflow_routes::load_run;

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

/// What the Runs page shows about one run beside its steps: the workflow
/// document it ran (to draw it), and where and why it failed.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunInsight {
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub document: JsonValue,
    pub failure: Option<RunFailure>,
}

/// The workflow document a run ran and, if it failed, where and why.
#[utoipa::path(get, path = "/api/v1/runs/{id}/insight", operation_id = "get_run_insight", tag = "workflows",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = RunInsight), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn run_insight(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RunInsight>> {
    let run = load_run(&state, &authed, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let document = runs::document(&mut tx, id)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .unwrap_or(JsonValue::Null);
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(RunInsight {
        document,
        failure: insights::run_failure(&run),
    }))
}

/// An AI's reading of why a run failed.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunExplanation {
    #[serde(flatten)]
    pub explanation: Explanation,
    pub model: String,
}

/// Asks the organization's AI provider why a failed run failed, from its
/// steps, the failed step's definition, input and error. Nothing is saved.
#[utoipa::path(post, path = "/api/v1/runs/{id}/explain", operation_id = "explain_run", tag = "workflows",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = RunExplanation),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "The run didn't fail, or no AI provider is set up", body = ApiError, content_type = "application/problem+json")))]
pub async fn explain_run(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RunExplanation>> {
    let run = load_run(&state, &authed, id).await?;
    let Some(failure) = insights::run_failure(&run) else {
        return Err(ApiError::conflict("only a failed run can be explained"));
    };
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let document = runs::document(&mut tx, id)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .unwrap_or(JsonValue::Null);
    let (name, similar) = match run.summary.workflow_id {
        Some(workflow) => (
            huxley_workflows::summary(&mut tx, workflow)
                .await
                .map(|w| w.name)
                .unwrap_or_default(),
            insights::similar_failures(&mut tx, workflow, &failure, OffsetDateTime::now_utc())
                .await
                .ok(),
        ),
        None => (String::new(), None),
    };
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    let Some(request) = insights::explain_request(&name, &run, &document, similar) else {
        return Err(ApiError::conflict("only a failed run can be explained"));
    };
    let purpose = huxley_ai::Purpose {
        feature: "run_failure_explanation",
        run_id: None,
    };
    let done = state
        .engine
        .ai()
        .complete(run.summary.org_id, purpose, None, &request)
        .await
        .map_err(|e| match e {
            huxley_ai::AiError::Internal(_) => ApiError::internal(&e),
            other => ApiError::conflict(other.to_string()),
        })?;
    let explanation: Explanation = done
        .data
        .and_then(|d| serde_json::from_value(d).ok())
        .ok_or_else(|| ApiError::conflict("the AI's answer couldn't be read; try again"))?;
    Ok(Json(RunExplanation {
        explanation,
        model: done.model,
    }))
}
