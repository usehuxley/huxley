//! `/api/v1/orgs/{id}/variables`: organization variables for workflows.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::begin_scoped;
use huxley_variables::{OrgVariables, ResolvedVariable, VariableError, VariableInput};
use huxley_workflows::variable_usage::VariableUsage;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/orgs/{id}/variables", get(list))
        .route("/orgs/{id}/variables/overview", get(overview))
        .route("/orgs/{id}/variables/{key}", put(set).delete(clear))
}

fn map(e: VariableError) -> ApiError {
    match e {
        VariableError::OrgNotFound | VariableError::NotFound => ApiError::not_found(),
        VariableError::InvalidKey | VariableError::InvalidValue(_) => {
            ApiError::validation().with_detail(e.to_string())
        }
        VariableError::Locked(_) => ApiError::new(
            StatusCode::CONFLICT,
            "variable-locked",
            "This variable is locked by an organization above",
        )
        .with_detail(e.to_string()),
        VariableError::Crypto(e) => ApiError::internal(&e),
        VariableError::Db(e) => ApiError::internal(&e),
    }
}

/// The variables in effect at an organization: its own and inherited ones.
/// Secret values are never returned.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/variables", operation_id = "list_org_variables", tag = "workflows",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<ResolvedVariable>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ResolvedVariable>>> {
    authed
        .require_at(&state, permissions::WORKFLOW_READ, id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let variables = huxley_variables::resolve(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(variables))
}

/// The variables page's view of an organization: what's in effect at it and
/// at each organization below it, and which workflows read which variables.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VariablesOverview {
    /// The organization first, then those below it the caller can see.
    pub orgs: Vec<OrgVariables>,
    /// Variables read by active workflows the caller can see.
    pub usage: Vec<VariableUsage>,
}

/// An organization's variables beside those of the organizations below it,
/// and which workflows read them. Secret values are never returned.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/variables/overview", operation_id = "org_variables_overview", tag = "workflows",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = VariablesOverview)))]
pub async fn overview(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<VariablesOverview>> {
    authed
        .require_at(&state, permissions::WORKFLOW_READ, id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let orgs = huxley_variables::resolve_below(&mut tx, id)
        .await
        .map_err(map)?;
    let usage = huxley_workflows::variable_usage::list(&mut tx)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    let mut ids: Vec<Uuid> = orgs.iter().map(|o| o.org_id).collect();
    ids.extend(
        usage
            .iter()
            .flat_map(|u| u.workflows.iter().map(|w| w.org_id)),
    );
    ids.sort_unstable();
    ids.dedup();
    let paths = crate::workflow_routes::org_paths(&state, ids).await?;
    let can = |org: Uuid| {
        paths
            .get(&org)
            .is_some_and(|p| authed.principal.can_at_path(permissions::WORKFLOW_READ, p))
    };
    let orgs = orgs.into_iter().filter(|o| can(o.org_id)).collect();
    let usage = usage
        .into_iter()
        .filter_map(|mut u| {
            u.workflows.retain(|w| can(w.org_id));
            (!u.workflows.is_empty()).then_some(u)
        })
        .collect();
    Ok(Json(VariablesOverview { orgs, usage }))
}

/// An AI model variable must name an AI provider that chats, at or above
/// its organization (ADR-140).
async fn check_ai_model(
    state: &AppState,
    org_id: Uuid,
    value: &serde_json::Value,
) -> ApiResult<()> {
    let invalid = |m: String| ApiError::validation().with_field_error("value", m);
    let choice = huxley_integrations::ai::Choice::from_json(value).map_err(invalid)?;
    // Providers usually live above the organization.
    let mut tx = begin_scoped(&state.db, &huxley_db::OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let found = huxley_integrations::ai::find(&mut tx, org_id, &choice.integration)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    match found {
        Some(Ok((_, profile))) if profile.provider.chats() => Ok(()),
        Some(Ok((_, profile))) => Err(invalid(format!(
            "{} only makes embeddings",
            profile.provider.label()
        ))),
        Some(Err(())) => Err(invalid(format!(
            "the integration {:?} isn't an AI provider",
            choice.integration
        ))),
        None => Err(invalid(format!(
            "there is no AI provider {:?} here or above",
            choice.integration
        ))),
    }
}

/// Sets a variable at an organization (for it and those below).
#[utoipa::path(put, path = "/api/v1/orgs/{id}/variables/{key}", operation_id = "set_org_variable", tag = "workflows",
    params(("id" = Uuid, Path), ("key" = String, Path)), request_body = VariableInput,
    responses(
        (status = 204),
        (status = 409, description = "Locked above", body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn set(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, key)): Path<(Uuid, String)>,
    Json(body): Json<VariableInput>,
) -> ApiResult<StatusCode> {
    authed
        .require_at(&state, permissions::VARIABLE_MANAGE, id)
        .await?;
    if body.kind == huxley_variables::VariableType::AiModel {
        check_ai_model(&state, id, &body.value).await?;
    }
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    huxley_variables::set(&mut tx, &authed.user.ctx, &state.crypto, id, &key, &body)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes a variable from an organization; it inherits again.
#[utoipa::path(delete, path = "/api/v1/orgs/{id}/variables/{key}", operation_id = "clear_org_variable", tag = "workflows",
    params(("id" = Uuid, Path), ("key" = String, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn clear(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, key)): Path<(Uuid, String)>,
) -> ApiResult<StatusCode> {
    authed
        .require_at(&state, permissions::VARIABLE_MANAGE, id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    huxley_variables::clear(&mut tx, &authed.user.ctx, id, &key)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(StatusCode::NO_CONTENT)
}
