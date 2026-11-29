//! Compliance in the client portal (ADR-098): the company's programs, how
//! they stand, and signing off the shared responsibility matrix. For
//! approvers and admins; empty when the grc module is off.

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_grc::policies::{self, PolicyToRead, Reader};
use huxley_grc::requests::{self, Answer, EvidenceRequest, Responder};
use huxley_grc::risks::{self, AcceptanceDecision, Decider, PortalRiskAcceptance, RiskAcceptance};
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
        .route("/compliance-requests", get(list_requests))
        .route("/risk-acceptances", get(list_risk_acceptances))
        .route("/policies", get(list_policies_to_read))
        .route("/policies/{attestation_id}", post(attest_policy))
        .route("/risk-acceptances/{id}", post(decide_risk_acceptance))
}

pub fn upload_routes(limit: usize) -> Router<AppState> {
    Router::new().route(
        "/compliance-requests/{id}",
        post(answer_request).layer(axum::extract::DefaultBodyLimit::max(limit)),
    )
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

fn responder(authed: &PortalAuthed) -> Responder {
    Responder {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
    }
}

/// Evidence the company is asked for: open requests addressed to you or to
/// nobody in particular, and answers waiting for review.
#[utoipa::path(get, path = "/api/portal/v1/compliance-requests", operation_id = "portal_evidence_requests", tag = "portal",
    responses((status = 200, body = Vec<EvidenceRequest>)))]
pub async fn list_requests(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<EvidenceRequest>>> {
    if !allowed(&state, &authed).await? {
        return Ok(Json(Vec::new()));
    }
    let who = responder(&authed);
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            requests::for_contact(tx, who).await
        })
        .await?,
    ))
}

/// Answers a request (multipart: a `file`, a `response` note, or both).
#[utoipa::path(post, path = "/api/portal/v1/compliance-requests/{id}", operation_id = "portal_answer_evidence_request",
    tag = "portal", params(("id" = Uuid, Path)),
    request_body(content_type = "multipart/form-data", description = "`file` and/or `response`"),
    responses((status = 200, body = EvidenceRequest)))]
pub async fn answer_request(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    mut multipart: axum::extract::Multipart,
) -> ApiResult<Json<EvidenceRequest>> {
    if !allowed(&state, &authed).await? {
        return Err(ApiError::not_found());
    }
    let mut response = None;
    let mut file = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        match field.name().unwrap_or_default() {
            "file" => {
                let name = field.file_name().unwrap_or("evidence").to_owned();
                let kind = field
                    .content_type()
                    .unwrap_or("application/octet-stream")
                    .to_owned();
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError::bad_request(e.body_text()))?;
                if !data.is_empty() {
                    file = Some((name, kind, data));
                }
            }
            "response" => {
                response = Some(
                    field
                        .text()
                        .await
                        .map_err(|e| ApiError::bad_request(e.body_text()))?,
                );
            }
            _ => {}
        }
    }
    let who = responder(&authed);
    let ctx = authed.ctx.clone();
    let storage = state.storage.clone();
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            requests::answer(
                tx,
                &storage,
                &ctx,
                who,
                id,
                Answer {
                    response: response.as_deref(),
                    file: file
                        .as_ref()
                        .map(|(n, k, d)| (n.as_str(), k.as_str(), d.clone())),
                },
            )
            .await
        })
        .await?,
    ))
}

fn decider(authed: &PortalAuthed) -> Decider {
    Decider {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        account_id: authed.principal.account_id,
    }
}

/// Risks you're asked to accept, and those you've accepted (still in force).
#[utoipa::path(get, path = "/api/portal/v1/risk-acceptances", operation_id = "portal_risk_acceptances", tag = "portal",
    responses((status = 200, body = Vec<PortalRiskAcceptance>)))]
pub async fn list_risk_acceptances(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<PortalRiskAcceptance>>> {
    if !allowed(&state, &authed).await? {
        return Ok(Json(Vec::new()));
    }
    let who = decider(&authed);
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            risks::for_contact(tx, who).await
        })
        .await?,
    ))
}

/// Accepts (with your full name) or declines a risk.
#[utoipa::path(post, path = "/api/portal/v1/risk-acceptances/{id}", operation_id = "portal_decide_risk_acceptance",
    tag = "portal", params(("id" = Uuid, Path)), request_body = AcceptanceDecision,
    responses((status = 200, body = RiskAcceptance)))]
pub async fn decide_risk_acceptance(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    Json(body): Json<AcceptanceDecision>,
) -> ApiResult<Json<RiskAcceptance>> {
    if !allowed(&state, &authed).await? {
        return Err(ApiError::not_found());
    }
    let who = decider(&authed);
    let ctx = authed.ctx.clone();
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            risks::decide(tx, &ctx, who, id, &body).await
        })
        .await?,
    ))
}

/// Policies you're asked to read, and those you have.
#[utoipa::path(get, path = "/api/portal/v1/policies", operation_id = "portal_policies", tag = "portal",
    responses((status = 200, body = Vec<PolicyToRead>)))]
pub async fn list_policies_to_read(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<PolicyToRead>>> {
    if !grc_on(&state, &authed).await? {
        return Ok(Json(Vec::new()));
    }
    let who = Reader::Contact {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        account_id: authed.principal.account_id,
    };
    Ok(Json(
        crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
            policies::to_read(tx, who).await
        })
        .await?,
    ))
}

#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortalAttestInput {
    /// Your full name.
    pub name: String,
}

/// Records that you've read a policy.
#[utoipa::path(post, path = "/api/portal/v1/policies/{attestation_id}", operation_id = "portal_attest_policy",
    tag = "portal", params(("attestation_id" = Uuid, Path)), request_body = PortalAttestInput,
    responses((status = 204)))]
pub async fn attest_policy(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(attestation): Path<Uuid>,
    Json(body): Json<PortalAttestInput>,
) -> ApiResult<axum::http::StatusCode> {
    if !grc_on(&state, &authed).await? {
        return Err(ApiError::not_found());
    }
    let who = Reader::Contact {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        account_id: authed.principal.account_id,
    };
    let ctx = authed.ctx.clone();
    crate::grc_routes::scoped(&state, &authed.scope(), async |tx| {
        policies::attest(tx, &ctx, who, attestation, &body.name).await
    })
    .await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Whether the grc module is on for the contact's company (any portal
/// user may read the policies they're asked to).
async fn grc_on(state: &AppState, authed: &PortalAuthed) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let on = huxley_modules::is_active_at(&mut tx, huxley_grc::MODULE, authed.principal.org_id)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(on)
}
