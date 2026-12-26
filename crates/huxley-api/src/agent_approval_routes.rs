//! `/api/v1/agents/approvers` and `/api/v1/agents/approvals`: hybrid
//! approvals for the Huxley Agent (design §6.10.3.3, ADR-123).
//!
//! An approver enrols once per provider with one of their passkeys (it must
//! support the PRF extension); approving a script version then takes a
//! touch of that passkey in the browser, which signs the version's
//! statement twice: as a passkey and with ML-DSA-87. The server checks both
//! here; agents check them again, offline, against the root-signed policy.
//!
//! Enrolling and approving need `agent:approve`; seeing approvers and
//! approvals needs `agent:read`; revoking someone else's approver key needs
//! `agent:manage`.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{self, Approval, Check};
use huxley_agent_crypto::webauthn::{CoseAlgorithm, PasskeyCredential};
use huxley_agent_crypto::wrap::{self, Purpose, Wrapped};
use huxley_agent_gateway::approvals::{self, ApprovalView, ApproverView, Enrolment, MyApprover};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::agent_routes::{OrgParam, map_err};
use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/approvers", get(list_approvers))
        .route("/approvers/enrol", post(begin_enrolment))
        .route("/approvers/enrol/finish", post(finish_enrolment))
        .route("/approvers/{id}/revoke", post(revoke_approver))
        .route(
            "/approvals/scripts/{script_id}/versions/{version}",
            get(script_approvals).post(approve_script),
        )
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn enabled(state: &AppState) -> ApiResult<()> {
    state
        .agents
        .as_deref()
        .map(|_| ())
        .ok_or_else(ApiError::not_found)
}

/// The relying party and origin approvals are checked against: this
/// server's public URL, as passkeys were registered.
pub(crate) fn rp(state: &AppState) -> (String, String) {
    let origin = state
        .auth
        .public_url()
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_owned();
    (crate::agent_routes::url_host(&origin), origin)
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Approvers at a provider organization, live first.
#[utoipa::path(get, path = "/api/v1/agents/approvers", operation_id = "list_agent_approvers", tag = "agents",
    params(OrgParam), responses((status = 200, body = Vec<ApproverView>)))]
pub async fn list_approvers(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<OrgParam>,
) -> ApiResult<Json<Vec<ApproverView>>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_READ, q.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = approvals::list_approvers(&mut tx, q.org_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// What the browser needs to enrol.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnrolmentChallenge {
    pub org_id: Uuid,
    pub user_id: Uuid,
    /// Goes into the statement; single use, 10 minutes.
    pub nonce: String,
    pub rp_id: String,
    /// base64url PRF input (`eval.first`) for unlocking approver keys.
    pub prf_salt: String,
    /// base64url IDs of the caller's passkeys (`allowCredentials`).
    pub credential_ids: Vec<String>,
}

/// Starts enrolling the caller as an approver at a provider organization.
#[utoipa::path(post, path = "/api/v1/agents/approvers/enrol", operation_id = "begin_agent_approver_enrolment", tag = "agents",
    request_body = OrgParam, responses((status = 200, body = EnrolmentChallenge),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn begin_enrolment(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<OrgParam>,
) -> ApiResult<Json<EnrolmentChallenge>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_APPROVE, body.org_id)
        .await?;
    let user_id = authed.user.auth.user.id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let provider = huxley_agent_gateway::policy::provider_of(&mut tx, body.org_id)
        .await
        .map_err(map_err)?;
    if provider != body.org_id {
        return Err(ApiError::validation()
            .with_detail("Approvers belong to a provider organization, not a client."));
    }
    let credential_ids: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT credential_id FROM user_passkeys WHERE user_id = $1")
            .bind(user_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
    if credential_ids.is_empty() {
        return Err(ApiError::validation().with_detail("Register a passkey first."));
    }
    let nonce = approvals::begin_enrolment(&mut tx, body.org_id, approvals::Who::User(user_id))
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(EnrolmentChallenge {
        org_id: body.org_id,
        user_id,
        nonce,
        rp_id: rp(&state).0,
        prf_salt: b64(&wrap::prf_salt(Purpose::ApproverKey)),
        credential_ids: credential_ids.iter().map(|c| b64(c)).collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FinishEnrolmentRequest {
    pub org_id: Uuid,
    /// What to call this approver key (shown to the root holder).
    pub name: String,
    /// The enrolment statement, signed by the passkey and the new key.
    #[schema(value_type = Object)]
    pub approval: Approval,
    /// The new key's seed, wrapped under the passkey's PRF output.
    #[schema(value_type = Object)]
    pub wrapped_seed: Wrapped,
}

/// The caller's passkey `credential_id` (base64url) in the agent's form.
pub(crate) async fn passkey_of(
    tx: &mut sqlx::PgConnection,
    user_id: Uuid,
    credential_id: &str,
) -> ApiResult<PasskeyCredential> {
    let id = URL_SAFE_NO_PAD
        .decode(credential_id)
        .map_err(|_| ApiError::validation().with_detail("Unknown passkey."))?;
    let raw = huxley_auth::passkey::raw_public_key(tx, user_id, &id)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .ok_or_else(|| {
            ApiError::validation().with_detail(
                "That passkey isn't yours, or uses an algorithm agents can't check (use ES256, ES384, RS256 or EdDSA).",
            )
        })?;
    let algorithm = CoseAlgorithm::from_name(raw.algorithm)
        .ok_or_else(|| ApiError::internal(&format!("unmapped algorithm {}", raw.algorithm)))?;
    Ok(PasskeyCredential {
        credential_id: credential_id.to_owned(),
        algorithm,
        public_key: b64(&raw.public_key),
    })
}

/// Finishes enrolling: both signatures over the statement are checked, and
/// the public key and wrapped seed stored. The next policy draft lists the
/// approver; agents accept their approvals once that policy is signed.
#[utoipa::path(post, path = "/api/v1/agents/approvers/enrol/finish", operation_id = "finish_agent_approver_enrolment", tag = "agents",
    request_body = FinishEnrolmentRequest, responses((status = 201, body = ApproverView),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn finish_enrolment(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<FinishEnrolmentRequest>,
) -> ApiResult<(StatusCode, Json<ApproverView>)> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_APPROVE, body.org_id)
        .await?;
    let user_id = authed.user.auth.user.id;
    let (rp_id, origin) = rp(&state);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let passkey = passkey_of(&mut tx, user_id, &body.approval.assertion.credential_id).await?;
    let view = approvals::finish_enrolment(
        &mut tx,
        &authed.user.ctx,
        Enrolment {
            org_id: body.org_id,
            who: approvals::Who::User(user_id),
            name: &body.name,
            passkey,
            approval: &body.approval,
            wrapped_seed: body.wrapped_seed,
        },
        &Check {
            rp_id: &rp_id,
            origins: &[origin.as_str()],
            user_verification: true,
            require_post_quantum: true,
        },
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(view)))
}

/// Revokes an approver key: yours, or anyone's with `agent:manage`.
#[utoipa::path(post, path = "/api/v1/agents/approvers/{id}/revoke", operation_id = "revoke_agent_approver", tag = "agents",
    params(("id" = Uuid, Path)), responses((status = 200, body = ApproverView)))]
pub async fn revoke_approver(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ApproverView>> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let (org_id, owner) = approvals::approver_owner(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    if owner == Some(authed.user.auth.user.id) {
        authed
            .require_at(&state, permissions::AGENT_READ, org_id)
            .await?;
    } else {
        authed
            .require_at(&state, permissions::AGENT_MANAGE, org_id)
            .await?;
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = approvals::revoke_approver(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

/// A script version's approval state.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScriptApprovalState {
    pub statement: approvals::ScriptStatement,
    /// base64url of the exact statement bytes that are signed.
    pub statement_bytes: String,
    /// base64url SHA-384 digest: the passkey's challenge.
    pub digest: String,
    pub approvals: Vec<ApprovalView>,
    /// Approvals the policy asks for (live approvers, current policy).
    pub required: u32,
    /// Whether the version's author may approve it.
    pub author_may_approve: bool,
    pub author_id: Option<Uuid>,
    pub rp_id: String,
    pub prf_salt: String,
    /// The caller's approver key at the provider, to approve with.
    pub me: Option<MyApprover>,
    /// The signed policy needs this script approved in the CLI
    /// (`huxley agent approve`), not the browser.
    pub cli_only: bool,
}

async fn script_org(state: &AppState, script_id: Uuid) -> ApiResult<Uuid> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM scripts WHERE id = $1")
        .bind(script_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    org.ok_or_else(ApiError::not_found)
}

/// A script version's statement, its approvals, and what approving takes.
#[utoipa::path(get, path = "/api/v1/agents/approvals/scripts/{script_id}/versions/{version}", operation_id = "get_agent_script_approvals", tag = "agents",
    params(("script_id" = Uuid, Path), ("version" = i32, Path)),
    responses((status = 200, body = ScriptApprovalState)))]
pub async fn script_approvals(
    State(state): State<AppState>,
    authed: Authed,
    Path((script_id, version)): Path<(Uuid, i32)>,
) -> ApiResult<Json<ScriptApprovalState>> {
    enabled(&state)?;
    let org_id = script_org(&state, script_id).await?;
    authed
        .require_at(&state, permissions::AGENT_READ, org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let target = approvals::script_version(&mut tx, script_id, version)
        .await
        .map_err(map_err)?;
    let provider = target.statement.provider_org_id;
    let list = approvals::script_approvals(&mut tx, script_id, version)
        .await
        .map_err(map_err)?;
    let rules = approvals::rules(&mut tx, provider).await.map_err(map_err)?;
    let me = approvals::my_approver(
        &mut tx,
        provider,
        approvals::Who::User(authed.user.auth.user.id),
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let cli_only = rules
        .as_ref()
        .is_some_and(|r| r.cli_only_scripts.contains(&script_id));
    let quorum = rules.map_or_default(|r| r.quorum);
    Ok(Json(ScriptApprovalState {
        cli_only,
        statement_bytes: b64(&target.bytes),
        digest: b64(&approval::digest(&target.bytes)),
        statement: target.statement,
        approvals: list,
        required: quorum.default,
        author_may_approve: quorum.author_may_approve,
        author_id: target.created_by,
        rp_id: rp(&state).0,
        prf_salt: b64(&wrap::prf_salt(Purpose::ApproverKey)),
        me,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApproveScriptRequest {
    #[schema(value_type = Object)]
    pub approval: Approval,
}

/// Approves a script version with the caller's approver key.
#[utoipa::path(post, path = "/api/v1/agents/approvals/scripts/{script_id}/versions/{version}", operation_id = "approve_agent_script", tag = "agents",
    params(("script_id" = Uuid, Path), ("version" = i32, Path)),
    request_body = ApproveScriptRequest,
    responses((status = 201, body = ApprovalView),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn approve_script(
    State(state): State<AppState>,
    authed: Authed,
    Path((script_id, version)): Path<(Uuid, i32)>,
    Json(body): Json<ApproveScriptRequest>,
) -> ApiResult<(StatusCode, Json<ApprovalView>)> {
    enabled(&state)?;
    let org_id = script_org(&state, script_id).await?;
    authed
        .require_at(&state, permissions::AGENT_APPROVE, org_id)
        .await?;
    let (rp_id, origin) = rp(&state);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = approvals::approve_script(
        &mut tx,
        &authed.user.ctx,
        script_id,
        version,
        approvals::Who::User(authed.user.auth.user.id),
        &body.approval,
        &Check {
            rp_id: &rp_id,
            // The browser, or `huxley agent approve` with a security key.
            origins: &[origin.as_str(), huxley_agent_crypto::webauthn::CLI_ORIGIN],
            user_verification: true,
            require_post_quantum: true,
        },
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(view)))
}
