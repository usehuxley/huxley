//! Assessments and findings (ADR-102, the grc module).
//!
//! - `grc:read` at the program's organization sees them; `grc:assess`
//!   runs assessments and keeps findings. Raising a risk from a finding
//!   also needs `risk:manage`.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::assessments::{
    self, Assessment, AssessmentInput, AssessmentResult, CompleteInput, Finding, FindingFilter,
    FindingInput, ResultInput,
};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_program_routes::program_at;
use crate::grc_routes::scoped;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/grc/programs/{id}/assessments",
            get(list_assessments).post(create_assessment),
        )
        .route("/grc/assessments/{id}", get(get_assessment))
        .route(
            "/grc/assessments/{id}/results",
            get(list_assessment_results).put(set_assessment_results),
        )
        .route("/grc/assessments/{id}/complete", post(complete_assessment))
        .route(
            "/grc/programs/{id}/findings",
            get(list_findings).post(create_finding),
        )
        .route("/grc/programs/{id}/poam.csv", get(export_poam))
        .route("/grc/findings/{id}", put(update_finding))
        .route("/grc/findings/{id}/risk", post(raise_finding_risk))
}

async fn assessment_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<()> {
    let program = scoped(state, &OrgScope::System, async |tx| {
        assessments::program_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    program_at(state, authed, program, permission).await?;
    Ok(())
}

async fn finding_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let program = scoped(state, &OrgScope::System, async |tx| {
        assessments::finding_program(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    program_at(state, authed, program, permission).await
}

#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/assessments", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Assessment>)))]
pub async fn list_assessments(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Assessment>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::list(tx, id).await
        })
        .await?,
    ))
}

/// Starts an assessment of one of the program's framework versions, with
/// results suggested from its controls.
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/assessments", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = AssessmentInput, responses((status = 201, body = Assessment)))]
pub async fn create_assessment(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AssessmentInput>,
) -> ApiResult<(StatusCode, Json<Assessment>)> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let a = scoped(&state, &OrgScope::System, async |tx| {
        assessments::create(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(a)))
}

#[utoipa::path(get, path = "/api/v1/grc/assessments/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Assessment)))]
pub async fn get_assessment(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Assessment>> {
    assessment_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/assessments/{id}/results", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<AssessmentResult>)))]
pub async fn list_assessment_results(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<AssessmentResult>>> {
    assessment_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::results(tx, id).await
        })
        .await?,
    ))
}

/// Records results while the assessment is in progress.
#[utoipa::path(put, path = "/api/v1/grc/assessments/{id}/results", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = Vec<ResultInput>, responses((status = 200, body = Assessment)))]
pub async fn set_assessment_results(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<Vec<ResultInput>>,
) -> ApiResult<Json<Assessment>> {
    assessment_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::set_results(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Completes the assessment, freezing its score, and raises findings for
/// what wasn't met.
#[utoipa::path(post, path = "/api/v1/grc/assessments/{id}/complete", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = CompleteInput, responses((status = 200, body = Assessment)))]
pub async fn complete_assessment(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CompleteInput>,
) -> ApiResult<Json<Assessment>> {
    assessment_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::complete(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Findings: open and in progress first by severity (closed ones too with
/// `closed`).
#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/findings", tag = "compliance",
    params(("id" = Uuid, Path), FindingFilter), responses((status = 200, body = Vec<Finding>)))]
pub async fn list_findings(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(filter): Query<FindingFilter>,
) -> ApiResult<Json<Vec<Finding>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::findings(tx, id, &filter).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/findings", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = FindingInput, responses((status = 201, body = Finding)))]
pub async fn create_finding(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<FindingInput>,
) -> ApiResult<(StatusCode, Json<Finding>)> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let f = scoped(&state, &OrgScope::System, async |tx| {
        assessments::create_finding(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(f)))
}

/// Changes a finding (send the `version` read).
#[utoipa::path(put, path = "/api/v1/grc/findings/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = FindingInput, responses((status = 200, body = Finding)))]
pub async fn update_finding(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<FindingInput>,
) -> ApiResult<Json<Finding>> {
    finding_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::update_finding(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Raises a risk from the finding, linked to it.
#[utoipa::path(post, path = "/api/v1/grc/findings/{id}/risk", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Finding)))]
pub async fn raise_finding_risk(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Finding>> {
    let org = finding_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    authed
        .require_at(&state, permissions::RISK_MANAGE, org)
        .await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            assessments::raise_risk(tx, &ctx, id).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct PoamParams {
    /// Include resolved and risk-accepted findings.
    #[serde(default)]
    pub closed: bool,
}

/// The program's plan of action and milestones (CSV).
#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/poam.csv", tag = "compliance",
    params(("id" = Uuid, Path), PoamParams), responses((status = 200, content_type = "text/csv", body = String)))]
pub async fn export_poam(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<PoamParams>,
) -> ApiResult<impl IntoResponse> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    let csv = scoped(&state, &OrgScope::System, async |tx| {
        assessments::poam_csv(tx, id, params.closed).await
    })
    .await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"poam-{id}.csv\""),
            ),
        ],
        csv,
    ))
}
