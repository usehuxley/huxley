//! Risk management (ADR-101, the grc module).
//!
//! - `grc:read` at an organization sees its risks; `risk:manage` keeps
//!   them and asks the client to accept them.
//! - Matrices are instance-wide: `grc:manage` keeps them.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::MODULE;
use huxley_grc::risks::{
    self, AcceptanceRequest, HeatCell, Risk, RiskAcceptance, RiskFilter, RiskInput, RiskMatrix,
    RiskMatrixInput,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_routes::{reader, scoped};
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/grc/risk-matrices",
            get(list_risk_matrices).post(create_risk_matrix),
        )
        .route("/grc/risk-matrices/{id}", put(update_risk_matrix))
        .route("/grc/risks", get(list_risks).post(create_risk))
        .route(
            "/grc/risks/{id}",
            get(get_risk).put(update_risk).delete(delete_risk),
        )
        .route("/grc/risks/{id}/review", post(review_risk))
        .route(
            "/grc/risks/{id}/acceptances",
            get(list_risk_acceptances).post(request_risk_acceptance),
        )
        .route(
            "/grc/risk-acceptances/{id}/withdraw",
            post(withdraw_risk_acceptance),
        )
}

async fn manager(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    authed.require_instance(permissions::GRC_MANAGE)
}

/// The risk's organization, checking `permission` there (404 when it
/// can't be read).
async fn risk_at(state: &AppState, authed: &Authed, id: Uuid, permission: &str) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        risks::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    require_module_at(state, MODULE, org).await?;
    if authed
        .require_at(state, permissions::GRC_READ, org)
        .await
        .is_err()
    {
        return Err(ApiError::not_found());
    }
    if permission != permissions::GRC_READ {
        authed.require_at(state, permission, org).await?;
    }
    Ok(org)
}

#[utoipa::path(get, path = "/api/v1/grc/risk-matrices", tag = "compliance",
    responses((status = 200, body = Vec<RiskMatrix>)))]
pub async fn list_risk_matrices(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<RiskMatrix>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            risks::matrices(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/grc/risk-matrices", tag = "compliance",
    request_body = RiskMatrixInput, responses((status = 201, body = RiskMatrix)))]
pub async fn create_risk_matrix(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<RiskMatrixInput>,
) -> ApiResult<(StatusCode, Json<RiskMatrix>)> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let m = scoped(&state, &OrgScope::System, async |tx| {
        risks::save_matrix(tx, &ctx, None, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(m)))
}

#[utoipa::path(put, path = "/api/v1/grc/risk-matrices/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = RiskMatrixInput, responses((status = 200, body = RiskMatrix)))]
pub async fn update_risk_matrix(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RiskMatrixInput>,
) -> ApiResult<Json<RiskMatrix>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            risks::save_matrix(tx, &ctx, Some(id), &body).await
        })
        .await?,
    ))
}

/// Risks, and how they fall on the heat map.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RiskList {
    pub risks: Vec<Risk>,
    pub heat_map: Vec<HeatCell>,
}

/// Risks where you have `grc:read`, highest current score first.
#[utoipa::path(get, path = "/api/v1/grc/risks", tag = "compliance",
    params(RiskFilter), responses((status = 200, body = RiskList)))]
pub async fn list_risks(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<RiskFilter>,
) -> ApiResult<Json<RiskList>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::GRC_READ, MODULE)
        .await?;
    let list = scoped(&state, &scope, async |tx| risks::list(tx, &filter).await).await?;
    Ok(Json(RiskList {
        heat_map: risks::heat_map(&list),
        risks: list,
    }))
}

#[utoipa::path(post, path = "/api/v1/grc/risks", tag = "compliance",
    request_body = RiskInput, responses((status = 201, body = Risk)))]
pub async fn create_risk(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<RiskInput>,
) -> ApiResult<(StatusCode, Json<Risk>)> {
    require_module_at(&state, MODULE, body.org_id).await?;
    authed
        .require_at(&state, permissions::RISK_MANAGE, body.org_id)
        .await?;
    let ctx = authed.user.ctx.clone();
    let r = scoped(&state, &OrgScope::System, async |tx| {
        risks::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(r)))
}

#[utoipa::path(get, path = "/api/v1/grc/risks/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Risk)))]
pub async fn get_risk(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Risk>> {
    risk_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            risks::get(tx, id).await
        })
        .await?,
    ))
}

/// Changes a risk (send the `version` read).
#[utoipa::path(put, path = "/api/v1/grc/risks/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = RiskInput, responses((status = 200, body = Risk)))]
pub async fn update_risk(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RiskInput>,
) -> ApiResult<Json<Risk>> {
    risk_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            risks::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/grc/risks/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_risk(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    risk_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        risks::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RiskReviewInput {
    #[serde(default)]
    pub note: Option<String>,
}

/// Records a review of the risk: the next is due a review interval from
/// today.
#[utoipa::path(post, path = "/api/v1/grc/risks/{id}/review", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = RiskReviewInput, responses((status = 200, body = Risk)))]
pub async fn review_risk(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RiskReviewInput>,
) -> ApiResult<Json<Risk>> {
    risk_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            risks::reviewed(tx, &ctx, id, body.note.as_deref()).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/risks/{id}/acceptances", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<RiskAcceptance>)))]
pub async fn list_risk_acceptances(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<RiskAcceptance>>> {
    risk_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            risks::acceptances(tx, id).await
        })
        .await?,
    ))
}

/// Asks a client contact to accept the risk in the portal
/// (`risk_acceptance.requested` lets a workflow email them).
#[utoipa::path(post, path = "/api/v1/grc/risks/{id}/acceptances", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = AcceptanceRequest, responses((status = 201, body = RiskAcceptance)))]
pub async fn request_risk_acceptance(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AcceptanceRequest>,
) -> ApiResult<(StatusCode, Json<RiskAcceptance>)> {
    risk_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    let a = scoped(&state, &OrgScope::System, async |tx| {
        risks::request_acceptance(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(a)))
}

/// Withdraws an acceptance (waiting, or given: the risk goes back to
/// identified).
#[utoipa::path(post, path = "/api/v1/grc/risk-acceptances/{id}/withdraw", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = RiskAcceptance)))]
pub async fn withdraw_risk_acceptance(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RiskAcceptance>> {
    let risk = scoped(&state, &OrgScope::System, async |tx| {
        Ok(
            sqlx::query_scalar::<_, Uuid>("SELECT risk_id FROM grc_risk_acceptances WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?,
        )
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    risk_at(&state, &authed, risk, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            risks::withdraw_acceptance(tx, &ctx, id).await
        })
        .await?,
    ))
}
