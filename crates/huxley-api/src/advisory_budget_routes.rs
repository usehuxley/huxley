//! Advisory budgets and the lifecycle forecast (ADR-110).
//!
//! - Lifecycle rules are instance-wide: anyone with `advisory:read`
//!   somewhere reads them, and `advisory:manage` keeps them.
//! - A client's forecast and budget: `advisory:read` there; drafting
//!   replacements and keeping budget lines: `advisory:advise`.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use huxley_advisory::budget::{
    self, Budget, BudgetItem, BudgetItemInput, LifecycleItem, LifecycleRule, LifecycleRuleInput,
};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::advisory_routes::{client_at, manager, reader, scoped};
use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/advisory/lifecycle-rules", get(list_lifecycle_rules))
        .route(
            "/advisory/lifecycle-rules/{asset_type_id}",
            put(save_lifecycle_rule),
        )
        .route("/advisory/clients/{id}/lifecycle", get(get_lifecycle))
        .route(
            "/advisory/clients/{id}/lifecycle/recommend",
            post(recommend_replacements),
        )
        .route("/advisory/clients/{id}/budget", get(get_budget))
        .route("/advisory/clients/{id}/budget.csv", get(export_budget))
        .route(
            "/advisory/clients/{id}/budget-items",
            get(list_budget_items).post(add_budget_item),
        )
        .route("/advisory/budget-items/{id}", delete(delete_budget_item))
}

#[utoipa::path(get, path = "/api/v1/advisory/lifecycle-rules", tag = "advisory",
    responses((status = 200, body = Vec<LifecycleRule>)))]
pub async fn list_lifecycle_rules(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<LifecycleRule>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            budget::rules(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/advisory/lifecycle-rules/{asset_type_id}", tag = "advisory",
    params(("asset_type_id" = Uuid, Path)), request_body = LifecycleRuleInput,
    responses((status = 200, body = LifecycleRule)))]
pub async fn save_lifecycle_rule(
    State(state): State<AppState>,
    authed: Authed,
    Path(asset_type): Path<Uuid>,
    Json(body): Json<LifecycleRuleInput>,
) -> ApiResult<Json<LifecycleRule>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            budget::save_rule(tx, &ctx, asset_type, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct YearsQuery {
    /// How many years ahead (1 to 5, default 3).
    pub years: Option<i32>,
}

/// The client's assets due for replacement within `years`, soonest first.
#[utoipa::path(get, path = "/api/v1/advisory/clients/{id}/lifecycle", tag = "advisory",
    params(("id" = Uuid, Path), YearsQuery), responses((status = 200, body = Vec<LifecycleItem>)))]
pub async fn get_lifecycle(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(q): Query<YearsQuery>,
) -> ApiResult<Json<Vec<LifecycleItem>>> {
    client_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    // The forecast is the client's assets.
    authed
        .require_at(&state, permissions::ASSET_READ, id)
        .await?;
    let years = q.years.unwrap_or(3).clamp(1, 5);
    let today = time::OffsetDateTime::now_utc().date();
    let through = today.replace_year(today.year() + years).unwrap_or(today);
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            budget::forecast(tx, id, through).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplacementsDrafted {
    pub drafted: usize,
}

/// Drafts a recommendation per asset type and quarter coming due.
#[utoipa::path(post, path = "/api/v1/advisory/clients/{id}/lifecycle/recommend", tag = "advisory",
    params(("id" = Uuid, Path), YearsQuery), responses((status = 200, body = ReplacementsDrafted)))]
pub async fn recommend_replacements(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(q): Query<YearsQuery>,
) -> ApiResult<Json<ReplacementsDrafted>> {
    client_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    authed
        .require_at(&state, permissions::ASSET_READ, id)
        .await?;
    let ctx = authed.user.ctx.clone();
    let drafted = scoped(&state, &OrgScope::System, async |tx| {
        budget::recommend_replacements(tx, &ctx, id, q.years.unwrap_or(3)).await
    })
    .await?;
    Ok(Json(ReplacementsDrafted { drafted }))
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct BudgetQuery {
    /// The first quarter, YYYY-Qn (default this one).
    pub from: Option<String>,
    /// How many years (1 to 5, default 3).
    pub years: Option<usize>,
}

#[utoipa::path(get, path = "/api/v1/advisory/clients/{id}/budget", tag = "advisory",
    params(("id" = Uuid, Path), BudgetQuery), responses((status = 200, body = Budget)))]
pub async fn get_budget(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(q): Query<BudgetQuery>,
) -> ApiResult<Json<Budget>> {
    client_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    let reach = crate::advisory_routes::reach(&state, &authed, id).await;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            budget::budget(tx, id, q.from.as_deref(), q.years.unwrap_or(3), reach).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/advisory/clients/{id}/budget.csv", tag = "advisory",
    params(("id" = Uuid, Path), BudgetQuery), responses((status = 200, content_type = "text/csv", body = String)))]
pub async fn export_budget(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(q): Query<BudgetQuery>,
) -> ApiResult<impl IntoResponse> {
    client_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    let reach = crate::advisory_routes::reach(&state, &authed, id).await;
    let b = scoped(&state, &OrgScope::System, async |tx| {
        budget::budget(tx, id, q.from.as_deref(), q.years.unwrap_or(3), reach).await
    })
    .await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"technology-budget-{id}.csv\""),
            ),
        ],
        budget::csv(&b),
    ))
}

#[utoipa::path(get, path = "/api/v1/advisory/clients/{id}/budget-items", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<BudgetItem>)))]
pub async fn list_budget_items(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<BudgetItem>>> {
    client_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            budget::items(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/clients/{id}/budget-items", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = BudgetItemInput, responses((status = 201, body = BudgetItem)))]
pub async fn add_budget_item(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<BudgetItemInput>,
) -> ApiResult<(StatusCode, Json<BudgetItem>)> {
    client_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    let item = scoped(&state, &OrgScope::System, async |tx| {
        budget::add_item(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(item)))
}

#[utoipa::path(delete, path = "/api/v1/advisory/budget-items/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_budget_item(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = scoped(&state, &OrgScope::System, async |tx| {
        budget::item_org(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(&state, &authed, org, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        budget::delete_item(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
