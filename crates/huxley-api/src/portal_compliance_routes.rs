//! Compliance in the client portal (ADR-098): the company's programs, how
//! they stand, and signing off the shared responsibility matrix. For
//! approvers and admins; empty when the grc module is off.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_grc::signoffs::{self, PortalProgram, PortalProgramDetail, SignInput, Signer, Signoff};
use huxley_portal::Perm;
use uuid::Uuid;

use crate::portal_routes::PortalAuthed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/compliance", get(list))
        .route("/compliance/{id}", get(get_one))
        .route("/compliance/{id}/signoff", post(sign))
}

async fn allowed(state: &AppState, authed: &PortalAuthed) -> ApiResult<bool> {
    if !authed.principal.can(Perm::Compliance) {
        return Ok(false);
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let on = huxley_modules::is_active_at(&mut tx, huxley_grc::MODULE, authed.principal.org_id)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(on)
}

/// The company's compliance programs.
#[utoipa::path(get, path = "/api/portal/v1/compliance", operation_id = "portal_compliance_programs", tag = "portal",
    responses((status = 200, body = Vec<PortalProgram>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<PortalProgram>>> {
    if !allowed(&state, &authed).await? {
        return Ok(Json(Vec::new()));
    }
    let org = authed.principal.org_id;
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            signoffs::portal_list(tx, org).await
        })
        .await?,
    ))
}

/// A program, with its shared responsibility matrix.
#[utoipa::path(get, path = "/api/portal/v1/compliance/{id}", operation_id = "portal_compliance_program", tag = "portal",
    params(("id" = Uuid, Path)), responses((status = 200, body = PortalProgramDetail)))]
pub async fn get_one(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PortalProgramDetail>> {
    if !allowed(&state, &authed).await? {
        return Err(ApiError::not_found());
    }
    let org = authed.principal.org_id;
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            signoffs::portal_get(tx, org, id).await
        })
        .await?,
    ))
}

/// Signs off the matrix: their typed name, agreeing, and the digest of
/// the matrix they read.
#[utoipa::path(post, path = "/api/portal/v1/compliance/{id}/signoff", operation_id = "portal_compliance_signoff",
    tag = "portal", params(("id" = Uuid, Path)), request_body = SignInput,
    responses(
        (status = 200, body = Signoff),
        (status = 409, description = "The matrix changed since it was read", body = crate::ApiError, content_type = "application/problem+json"),
    ))]
pub async fn sign(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    Json(body): Json<SignInput>,
) -> ApiResult<Json<Signoff>> {
    if !allowed(&state, &authed).await? {
        return Err(ApiError::not_found());
    }
    let who = Signer {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        account_id: authed.principal.account_id,
    };
    let ctx = authed.ctx.clone();
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            signoffs::sign(tx, &ctx, who, id, &body).await
        })
        .await?,
    ))
}
