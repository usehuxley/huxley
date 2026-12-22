//! Policies and attestations (ADR-105, the grc module).
//!
//! - `grc:read` at the policy's organization sees it; `grc:assess` drafts
//!   and asks people to read it; `grc:manage` approves and publishes.
//! - Anyone asked to read a policy sees and attests it (staff here, client
//!   contacts in the portal).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::MODULE;
use huxley_grc::policies::{
    self, Attestation, AttestationRequest, DraftInput, Policy, PolicyFilter, PolicyInput,
    PolicyTemplate, PolicyToRead, PolicyVersion, Reader,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_routes::scoped;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/grc/policy-templates", get(list_policy_templates))
        .route(
            "/grc/policies",
            get(list_compliance_policies).post(create_compliance_policy),
        )
        .route(
            "/grc/policies/{id}",
            get(get_compliance_policy).put(update_compliance_policy),
        )
        .route("/grc/policies/{id}/pdf", get(policy_pdf))
        .route("/grc/policies/{id}/draft", put(save_policy_draft))
        .route("/grc/policies/{id}/approve", post(approve_policy))
        .route("/grc/policies/{id}/publish", post(publish_policy))
        .route("/grc/policies/{id}/retire", post(retire_policy))
        .route("/grc/policies/{id}/review", post(review_policy))
        .route(
            "/grc/policies/{id}/attestations",
            get(list_policy_attestations).post(request_policy_attestations),
        )
        .route("/grc/my-policies", get(my_policies))
        .route("/grc/my-policies/{attestation_id}", post(attest_my_policy))
}

/// The policy as a PDF: its published version (else its latest), with the
/// report chosen for policies (or the built-in one).
#[utoipa::path(get, path = "/api/v1/grc/policies/{id}/pdf", operation_id = "policy_pdf", tag = "compliance",
    params(("id" = Uuid, Path)),
    responses((status = 200, description = "The PDF", content_type = "application/pdf", body = Vec<u8>)))]
pub async fn policy_pdf(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<axum::response::Response> {
    let data = report_record(&state, &authed, id).await?;
    crate::report_render::render_record(
        &state,
        huxley_reports::RecordKind::Policy,
        data,
        crate::report_render::Downloader::Staff(&authed),
    )
    .await
}

/// A policy for its PDF (ADR-136): its published version, else its latest.
/// Reading policies there (`grc:read`) is checked.
pub(crate) async fn report_record(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
) -> ApiResult<crate::report_render::RecordData> {
    at(state, authed, id, permissions::GRC_READ).await?;
    scoped(state, &OrgScope::System, async |tx| {
        let p = policies::get(tx, id).await?;
        let versions = policies::versions(tx, id).await?;
        Ok(huxley_reports::records::policy(
            &p,
            huxley_reports::records::policy_version(&p, &versions),
        ))
    })
    .await
}

pub(crate) async fn at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        policies::org_of(tx, id).await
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
    if permission == permissions::GRC_MANAGE {
        authed.require_instance(permission)?;
    } else if permission != permissions::GRC_READ {
        authed.require_at(state, permission, org).await?;
    }
    Ok(org)
}

#[utoipa::path(get, path = "/api/v1/grc/policy-templates", tag = "compliance",
    responses((status = 200, body = Vec<PolicyTemplate>)))]
pub async fn list_policy_templates(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<PolicyTemplate>>> {
    crate::grc_routes::reader(&state, &authed).await?;
    Ok(Json(policies::templates().to_vec()))
}

#[utoipa::path(get, path = "/api/v1/grc/policies", tag = "compliance",
    params(PolicyFilter), responses((status = 200, body = Vec<Policy>)))]
pub async fn list_compliance_policies(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<PolicyFilter>,
) -> ApiResult<Json<Vec<Policy>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::GRC_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| policies::list(tx, &filter).await).await?,
    ))
}

/// Starts a policy, from a built-in template or your own text.
#[utoipa::path(post, path = "/api/v1/grc/policies", tag = "compliance",
    request_body = PolicyInput, responses((status = 201, body = Policy)))]
pub async fn create_compliance_policy(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<PolicyInput>,
) -> ApiResult<(StatusCode, Json<Policy>)> {
    require_module_at(&state, MODULE, body.org_id).await?;
    authed
        .require_at(&state, permissions::GRC_ASSESS, body.org_id)
        .await?;
    let ctx = authed.user.ctx.clone();
    let p = scoped(&state, &OrgScope::System, async |tx| {
        policies::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(p)))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = CompliancePolicyDetail)]
pub struct PolicyDetail {
    #[serde(flatten)]
    pub policy: Policy,
    pub versions: Vec<PolicyVersion>,
}

#[utoipa::path(get, path = "/api/v1/grc/policies/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = PolicyDetail)))]
pub async fn get_compliance_policy(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PolicyDetail>> {
    at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            Ok(PolicyDetail {
                policy: policies::get(tx, id).await?,
                versions: policies::versions(tx, id).await?,
            })
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/grc/policies/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = PolicyInput, responses((status = 200, body = Policy)))]
pub async fn update_compliance_policy(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PolicyInput>,
) -> ApiResult<Json<Policy>> {
    at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            policies::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Saves the draft text (a new version once one is published).
#[utoipa::path(put, path = "/api/v1/grc/policies/{id}/draft", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = DraftInput, responses((status = 200, body = Policy)))]
pub async fn save_policy_draft(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DraftInput>,
) -> ApiResult<Json<Policy>> {
    at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            policies::save_draft(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

macro_rules! step {
    ($name:ident, $path:literal, $permission:expr, $f:path, $doc:literal) => {
        #[doc = $doc]
        #[utoipa::path(post, path = $path, tag = "compliance",
                            params(("id" = Uuid, Path)), responses((status = 200, body = Policy)))]
        pub async fn $name(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
        ) -> ApiResult<Json<Policy>> {
            at(&state, &authed, id, $permission).await?;
            let ctx = authed.user.ctx.clone();
            Ok(Json(
                scoped(&state, &OrgScope::System, async |tx| $f(tx, &ctx, id).await).await?,
            ))
        }
    };
}

step!(
    approve_policy,
    "/api/v1/grc/policies/{id}/approve",
    permissions::GRC_MANAGE,
    policies::approve,
    "Approves the latest draft."
);
step!(
    publish_policy,
    "/api/v1/grc/policies/{id}/publish",
    permissions::GRC_MANAGE,
    policies::publish,
    "Publishes the approved version."
);
step!(
    retire_policy,
    "/api/v1/grc/policies/{id}/retire",
    permissions::GRC_ASSESS,
    policies::retire,
    "Retires the policy."
);
step!(
    review_policy,
    "/api/v1/grc/policies/{id}/review",
    permissions::GRC_ASSESS,
    policies::reviewed,
    "Records a review: the next is due a review interval from today."
);

#[utoipa::path(get, path = "/api/v1/grc/policies/{id}/attestations", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Attestation>)))]
pub async fn list_policy_attestations(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Attestation>>> {
    at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            policies::attestations(tx, id, None).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PolicyAttestationsAsked)]
pub struct AttestationsAsked {
    pub asked: u64,
}

/// Asks client contacts and staff to read the published version.
#[utoipa::path(post, path = "/api/v1/grc/policies/{id}/attestations", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = AttestationRequest, responses((status = 200, body = AttestationsAsked)))]
pub async fn request_policy_attestations(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AttestationRequest>,
) -> ApiResult<Json<AttestationsAsked>> {
    at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let asked = scoped(&state, &OrgScope::System, async |tx| {
        policies::request_attestations(tx, &ctx, id, &body).await
    })
    .await?;
    Ok(Json(AttestationsAsked { asked }))
}

/// Policies you're asked to read (and have).
#[utoipa::path(get, path = "/api/v1/grc/my-policies", tag = "compliance",
    responses((status = 200, body = Vec<PolicyToRead>)))]
pub async fn my_policies(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<PolicyToRead>>> {
    require_module(&state, MODULE).await?;
    let me = authed.user.auth.user.id;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            policies::to_read(tx, Reader::User(me)).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = PolicyAttestInput)]
pub struct AttestInput {
    /// Your full name.
    pub name: String,
}

/// Records that you've read the policy.
#[utoipa::path(post, path = "/api/v1/grc/my-policies/{attestation_id}", tag = "compliance",
    params(("attestation_id" = Uuid, Path)), request_body = AttestInput, responses((status = 204)))]
pub async fn attest_my_policy(
    State(state): State<AppState>,
    authed: Authed,
    Path(attestation): Path<Uuid>,
    Json(body): Json<AttestInput>,
) -> ApiResult<StatusCode> {
    require_module(&state, MODULE).await?;
    let me = authed.user.auth.user.id;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        policies::attest(tx, &ctx, Reader::User(me), attestation, &body.name).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
