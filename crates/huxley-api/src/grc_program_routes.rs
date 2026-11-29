//! Compliance programs (ADR-097, the grc module): frameworks in scope,
//! applicability, and how each control is implemented.
//!
//! - `grc:read` at the program's organization sees it.
//! - `grc:assess` there creates and changes it.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::MODULE;
use huxley_grc::audit_links::{self, AuditLink, AuditLinkInput, NewAuditLink};
use huxley_grc::programs::{
    self, ApplicabilityInput, FrameworkChoice, ImplementationInput, Program, ProgramControl,
    ProgramFilter, ProgramInput, ProgramRequirement, ProgramRequirementFilter, ProgramUpdate,
};
use huxley_grc::signoffs::{self, SignoffStatus};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_routes::scoped;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/grc/programs", get(list_programs).post(create_program))
        .route("/grc/programs/{id}", get(get_program).put(update_program))
        .route("/grc/programs/{id}/frameworks", post(set_program_framework))
        .route(
            "/grc/programs/{id}/frameworks/{version_id}",
            delete(remove_program_framework),
        )
        .route(
            "/grc/programs/{id}/requirements",
            get(list_program_requirements),
        )
        .route(
            "/grc/programs/{id}/applicability",
            put(set_program_applicability),
        )
        .route("/grc/programs/{id}/controls", get(list_program_controls))
        .route(
            "/grc/programs/{id}/controls/{control_id}",
            put(set_program_control),
        )
        .route(
            "/grc/programs/{id}/audit-links",
            get(list_audit_links).post(create_audit_link),
        )
        .route("/grc/audit-links/{id}/revoke", post(revoke_audit_link))
        .route("/grc/programs/{id}/signoff", get(get_program_signoff))
        .route(
            "/grc/programs/{id}/signoff-request",
            post(request_program_signoff),
        )
        .route(
            "/grc/programs/{id}/statement-of-applicability",
            get(statement_of_applicability),
        )
}

/// The program's organization, checking `permission` there (404 when
/// there's no such program, or it can't be seen).
pub(crate) async fn program_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        programs::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    require_module_at(state, MODULE, org).await?;
    // Someone who can't read it doesn't learn it exists.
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

/// Programs where you have `grc:read`, optionally for one organization.
#[utoipa::path(get, path = "/api/v1/grc/programs", tag = "compliance",
    params(ProgramFilter), responses((status = 200, body = Vec<Program>)))]
pub async fn list_programs(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<ProgramFilter>,
) -> ApiResult<Json<Vec<Program>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::GRC_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| programs::list(tx, &filter).await).await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/grc/programs", tag = "compliance",
    request_body = ProgramInput, responses((status = 201, body = Program)))]
pub async fn create_program(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ProgramInput>,
) -> ApiResult<(StatusCode, Json<Program>)> {
    require_module_at(&state, MODULE, body.org_id).await?;
    authed
        .require_at(&state, permissions::GRC_ASSESS, body.org_id)
        .await?;
    let ctx = authed.user.ctx.clone();
    let p = scoped(&state, &OrgScope::System, async |tx| {
        programs::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(p)))
}

#[utoipa::path(get, path = "/api/v1/grc/programs/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Program)))]
pub async fn get_program(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Program>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            programs::get(tx, id).await
        })
        .await?,
    ))
}

/// Changes a program's details, or archives it (send the `version` read).
#[utoipa::path(put, path = "/api/v1/grc/programs/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = ProgramUpdate, responses((status = 200, body = Program)))]
pub async fn update_program(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ProgramUpdate>,
) -> ApiResult<Json<Program>> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            programs::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Adds a framework version to the program, or changes its profile.
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/frameworks", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = FrameworkChoice, responses((status = 200, body = Program)))]
pub async fn set_program_framework(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<FrameworkChoice>,
) -> ApiResult<Json<Program>> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            programs::set_framework(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/grc/programs/{id}/frameworks/{version_id}", tag = "compliance",
    params(("id" = Uuid, Path), ("version_id" = Uuid, Path)), responses((status = 204)))]
pub async fn remove_program_framework(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, version)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        programs::remove_framework(tx, &ctx, id, version).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A framework's requirements in the program: applicability, status, and
/// the controls behind each.
#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/requirements", tag = "compliance",
    params(("id" = Uuid, Path), ProgramRequirementFilter), responses((status = 200, body = Vec<ProgramRequirement>)))]
pub async fn list_program_requirements(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(filter): Query<ProgramRequirementFilter>,
) -> ApiResult<Json<Vec<ProgramRequirement>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            programs::requirements(tx, id, &filter).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApplicabilityResult {
    pub changed: u64,
}

/// Decides whether requirements apply (a justification is needed when
/// they don't); `applicable: null` returns them to the default.
#[utoipa::path(put, path = "/api/v1/grc/programs/{id}/applicability", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = ApplicabilityInput, responses((status = 200, body = ApplicabilityResult)))]
pub async fn set_program_applicability(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ApplicabilityInput>,
) -> ApiResult<Json<ApplicabilityResult>> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let changed = scoped(&state, &OrgScope::System, async |tx| {
        programs::set_applicability(tx, &ctx, id, &body).await
    })
    .await?;
    Ok(Json(ApplicabilityResult { changed }))
}

/// The controls in the program's scope: the shared responsibility matrix.
#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/controls", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<ProgramControl>)))]
pub async fn list_program_controls(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ProgramControl>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            programs::controls(tx, id).await
        })
        .await?,
    ))
}

/// Records a control's implementation in the program (send the `version`
/// read; 0 when there was none).
#[utoipa::path(put, path = "/api/v1/grc/programs/{id}/controls/{control_id}", tag = "compliance",
    params(("id" = Uuid, Path), ("control_id" = Uuid, Path)), request_body = ImplementationInput,
    responses((status = 200, body = ProgramControl)))]
pub async fn set_program_control(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, control)): Path<(Uuid, Uuid)>,
    Json(body): Json<ImplementationInput>,
) -> ApiResult<Json<ProgramControl>> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            programs::set_implementation(tx, &ctx, id, control, &body).await
        })
        .await?,
    ))
}

/// Whether the client has signed off the matrix, and whether it's changed
/// since.
#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/signoff", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = SignoffStatus)))]
pub async fn get_program_signoff(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<SignoffStatus>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            signoffs::status(tx, id).await
        })
        .await?,
    ))
}

/// Asks the client to sign off the matrix in their portal.
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/signoff-request", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn request_program_signoff(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        signoffs::request(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct SoaParams {
    pub version_id: Uuid,
}

/// The Statement of Applicability for one framework in the program (CSV).
#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/statement-of-applicability", tag = "compliance",
    params(("id" = Uuid, Path), SoaParams), responses((status = 200, content_type = "text/csv", body = String)))]
pub async fn statement_of_applicability(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<SoaParams>,
) -> ApiResult<impl IntoResponse> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    let csv = scoped(&state, &OrgScope::System, async |tx| {
        programs::statement_of_applicability(tx, id, params.version_id).await
    })
    .await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"statement-of-applicability-{id}.csv\""),
            ),
        ],
        csv,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/audit-links", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<AuditLink>)))]
pub async fn list_audit_links(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<AuditLink>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            audit_links::list(tx, id).await
        })
        .await?,
    ))
}

/// Makes a read-only link for an auditor (its token is shown only now).
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/audit-links", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = AuditLinkInput, responses((status = 201, body = NewAuditLink)))]
pub async fn create_audit_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AuditLinkInput>,
) -> ApiResult<(StatusCode, Json<NewAuditLink>)> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let link = scoped(&state, &OrgScope::System, async |tx| {
        audit_links::create(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(link)))
}

#[utoipa::path(post, path = "/api/v1/grc/audit-links/{id}/revoke", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = AuditLink)))]
pub async fn revoke_audit_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AuditLink>> {
    let program = scoped(&state, &OrgScope::System, async |tx| {
        audit_links::program_of(tx, id).await
    })
    .await?
    .ok_or_else(crate::ApiError::not_found)?;
    program_at(&state, &authed, program, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            audit_links::revoke(tx, &ctx, id).await
        })
        .await?,
    ))
}
