//! `/api/v1/agents/bindings`: signed per-client secret bindings (sc-229,
//! ADR-123). A script version can mark a secret slot as bound; on each
//! client's devices, the slot is then filled from the vault item that
//! client's binding names. Approvers sign each binding with their passkey
//! (and ML-DSA-87), as they sign script versions; devices check them.
//!
//! Seeing bindings needs `agent:read` at the script's organization or the
//! client's. Making, approving and revoking one needs `agent:approve` at
//! the client it's for (revoking: or `agent:manage`); making one also
//! needs `vault:read` where the item is.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{Approval, Check};
use huxley_agent_crypto::wrap::{self, Purpose};
use huxley_agent_gateway::approvals::{self, MyApprover, Who};
use huxley_agent_gateway::bindings::{self, BindingView, NewBinding};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::agent_routes::map_err;
use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/bindings", get(list_bindings).post(create_binding))
        .route("/bindings/{id}", get(get_binding))
        .route("/bindings/{id}/approve", post(approve_binding))
        .route("/bindings/{id}/revoke", post(revoke_binding))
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

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub struct BindingFilter {
    /// One script's bindings (needs `agent:read` at its organization).
    pub script_id: Option<Uuid>,
    /// The bindings for one organization's devices, and its clients'
    /// (needs `agent:read` there).
    pub org_id: Option<Uuid>,
    /// Revoked ones too.
    #[serde(default)]
    pub include_revoked: bool,
}

/// Secret bindings of a script, or for an organization's devices (live
/// first).
#[utoipa::path(get, path = "/api/v1/agents/bindings", operation_id = "list_agent_secret_bindings", tag = "agents",
    params(BindingFilter), responses((status = 200, body = Vec<BindingView>),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_bindings(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<BindingFilter>,
) -> ApiResult<Json<Vec<BindingView>>> {
    enabled(&state)?;
    if q.script_id.is_none() && q.org_id.is_none() {
        return Err(ApiError::validation().with_detail("Give a scriptId or an orgId."));
    }
    if let Some(org) = q.org_id {
        authed
            .require_at(&state, permissions::AGENT_READ, org)
            .await?;
    }
    if let Some(script) = q.script_id {
        let org = script_org(&state, script).await?;
        authed
            .require_at(&state, permissions::AGENT_READ, org)
            .await?;
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    // An organization's bindings, and those of the clients below it.
    let org_ids = match q.org_id {
        None => None,
        Some(org) => Some(
            sqlx::query_scalar::<_, Uuid>(
                "SELECT o.id FROM organizations o, organizations p \
                  WHERE p.id = $1 AND o.path <@ p.path",
            )
            .bind(org)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?,
        ),
    };
    let list = bindings::list(
        &mut tx,
        &bindings::Filter {
            script_id: q.script_id,
            org_ids,
            include_revoked: q.include_revoked,
        },
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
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

/// Binds a vault item to a script's bound secret for one organization's
/// devices. It waits for approvals; once there are enough, it replaces
/// that organization's previous binding for the secret.
#[utoipa::path(post, path = "/api/v1/agents/bindings", operation_id = "create_agent_secret_binding", tag = "agents",
    request_body = NewBinding, responses((status = 201, body = BindingView),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_binding(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewBinding>,
) -> ApiResult<(StatusCode, Json<BindingView>)> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_APPROVE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let item_org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM vault_items WHERE id = $1")
        .bind(body.item_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let item_org = item_org
        .ok_or_else(|| ApiError::validation().with_detail("The vault item wasn't found."))?;
    crate::module_routes::require_module_at(&state, huxley_vault::MODULE, item_org).await?;
    authed
        .require_at(&state, permissions::VAULT_READ, item_org)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = bindings::create(
        &mut tx,
        &authed.user.ctx,
        &body,
        Who::User(authed.user.auth.user.id),
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(view)))
}

/// A binding and what approving it takes.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentSecretBindingState)]
pub struct BindingState {
    pub binding: BindingView,
    pub rp_id: String,
    pub prf_salt: String,
    /// The caller's approver key at the provider, to approve with.
    pub me: Option<MyApprover>,
    /// The signed policy needs the script's bindings approved in the CLI
    /// (`huxley agent approve binding`).
    pub cli_only: bool,
}

async fn binding_org(state: &AppState, id: Uuid) -> ApiResult<Uuid> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let (org, _) = bindings::owner(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(org)
}

/// One binding, with what the browser or the CLI needs to approve it.
#[utoipa::path(get, path = "/api/v1/agents/bindings/{id}", operation_id = "get_agent_secret_binding", tag = "agents",
    params(("id" = Uuid, Path)), responses((status = 200, body = BindingState)))]
pub async fn get_binding(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BindingState>> {
    enabled(&state)?;
    let org = binding_org(&state, id).await?;
    authed
        .require_at(&state, permissions::AGENT_READ, org)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let binding = bindings::get(&mut tx, id).await.map_err(map_err)?;
    let me = approvals::my_approver(
        &mut tx,
        binding.provider_org_id,
        Who::User(authed.user.auth.user.id),
    )
    .await
    .map_err(map_err)?;
    let cli_only = approvals::rules(&mut tx, binding.provider_org_id)
        .await
        .map_err(map_err)?
        .is_some_and(|r| r.cli_only_scripts.contains(&binding.script_id));
    tx.commit().await.map_err(db_err)?;
    Ok(Json(BindingState {
        binding,
        rp_id: crate::agent_approval_routes::rp(&state).0,
        prf_salt: URL_SAFE_NO_PAD.encode(wrap::prf_salt(Purpose::ApproverKey)),
        me,
        cli_only,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ApproveAgentSecretBinding)]
pub struct ApproveBindingRequest {
    #[schema(value_type = Object)]
    pub approval: Approval,
}

/// Approves a binding with the caller's approver key.
#[utoipa::path(post, path = "/api/v1/agents/bindings/{id}/approve", operation_id = "approve_agent_secret_binding", tag = "agents",
    params(("id" = Uuid, Path)), request_body = ApproveBindingRequest,
    responses((status = 201, body = BindingView),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn approve_binding(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ApproveBindingRequest>,
) -> ApiResult<(StatusCode, Json<BindingView>)> {
    enabled(&state)?;
    let org = binding_org(&state, id).await?;
    authed
        .require_at(&state, permissions::AGENT_APPROVE, org)
        .await?;
    let (rp_id, origin) = crate::agent_approval_routes::rp(&state);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = bindings::approve(
        &mut tx,
        &authed.user.ctx,
        id,
        Who::User(authed.user.auth.user.id),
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

/// Revokes a binding: runs stop using it at once (its queued tasks
/// expire), and the next draft policy revokes it on devices too.
#[utoipa::path(post, path = "/api/v1/agents/bindings/{id}/revoke", operation_id = "revoke_agent_secret_binding", tag = "agents",
    params(("id" = Uuid, Path)), responses((status = 200, body = BindingView)))]
pub async fn revoke_binding(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BindingView>> {
    enabled(&state)?;
    let org = binding_org(&state, id).await?;
    if authed
        .require_at(&state, permissions::AGENT_APPROVE, org)
        .await
        .is_err()
    {
        authed
            .require_at(&state, permissions::AGENT_MANAGE, org)
            .await?;
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = bindings::revoke(
        &mut tx,
        &authed.user.ctx,
        id,
        Who::User(authed.user.auth.user.id),
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}
