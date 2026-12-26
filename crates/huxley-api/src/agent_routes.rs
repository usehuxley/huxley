//! `/api/v1/agents`: the Huxley Agent's enrolment tokens and devices
//! (design §6.10.4.4, ADR-117, ADR-123). Answers 404 while agents are off
//! (`agents.enabled`).
//!
//! Reading needs `agent:read` and changing needs `agent:manage`, both at the
//! device's or token's organization. Lists show only organizations where the
//! caller holds the permission.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_agent_gateway::registry::{
    self, AgentSiteView, DeviceView, InventoryView, NewToken, RegistryError, RelayListView,
    RelayView, SiteRelayListView, TokenView,
};
use huxley_agent_gateway::tunnel_allowlists::{self, AllowlistState};
use huxley_agent_gateway::tunnel_state::{self, TunnelsView};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tokens", get(list_tokens).post(create_token))
        .route("/tokens/{id}/revoke", post(revoke_token))
        .route("/devices", get(list_devices))
        .route("/devices/{id}", get(get_device))
        .route("/devices/{id}/inventory", get(get_inventory))
        .route("/devices/{id}/approve", post(approve_device))
        .route("/devices/{id}/revoke", post(revoke_device))
        .route("/relays", get(list_relays))
        .route("/relays/{id}/disable", post(disable_relay))
        .route("/relays/{id}/enable", post(enable_relay))
        .route("/relay-lists", get(list_relay_lists))
        .route(
            "/relay-lists/{org_id}",
            axum::routing::put(set_relay_list).delete(remove_relay_list),
        )
        .route("/sites", get(list_agent_sites))
        .route("/site-relay-lists", get(list_site_relay_lists))
        .route(
            "/site-relay-lists/{site_id}",
            axum::routing::put(set_site_relay_list).delete(remove_site_relay_list),
        )
        .route("/tunnels", get(list_tunnels))
        .route("/devices/{id}/tunnels", get(get_tunnels))
        .route("/devices/{id}/tunnels/disable", post(disable_tunnels))
        .route("/devices/{id}/tunnels/enable", post(enable_tunnels))
        .route(
            "/devices/{id}/tunnels/shares",
            get(get_tunnel_shares).put(set_tunnel_shares),
        )
        .route(
            "/tunnels/allowlists",
            get(list_tunnel_allowlists).post(upload_tunnel_allowlist),
        )
        .route(
            "/tunnels/allowlists/{org_id}",
            get(get_tunnel_allowlist).put(draft_tunnel_allowlist),
        )
        .route("/root", get(get_root).post(register_root))
        .route("/policy", get(get_policy).post(upload_policy))
        .route("/evidence", get(get_evidence))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub(crate) fn map_err(e: RegistryError) -> ApiError {
    match e {
        RegistryError::NotFound => ApiError::not_found(),
        RegistryError::Invalid(message) => ApiError::validation().with_detail(message),
        RegistryError::ConfirmationRequired(message) => ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "passkey-confirmation-required",
            "Passkey confirmation required",
        )
        .with_detail(message),
        other => ApiError::internal(&other),
    }
}

/// What the API needs to know about the agent (set when `agents.enabled`).
#[derive(Debug, Clone)]
pub struct AgentsApi {
    /// Where agents connect, `host:port`, written into install configs.
    pub gateway_address: String,
    /// The name the gateway's certificate is checked against.
    pub gateway_server_name: String,
}

fn enabled(state: &AppState) -> ApiResult<&AgentsApi> {
    state.agents.as_deref().ok_or_else(ApiError::not_found)
}

/// Enrolment tokens in organizations where the caller holds `agent:read`.
#[utoipa::path(get, path = "/api/v1/agents/tokens", operation_id = "list_agent_tokens", tag = "agents",
    responses((status = 200, body = Vec<TokenView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_tokens(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<TokenView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let tokens = registry::list_tokens(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(tokens))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateAgentTokenRequest {
    /// The client organization the devices will belong to.
    pub org_id: Uuid,
    pub name: String,
    /// 1 to 365.
    pub expires_in_days: i64,
    /// How many devices may enrol with it (1 to 100000).
    pub max_uses: i32,
    /// Approve the first this-many devices without an admin. Absent: every
    /// device waits for approval.
    #[serde(default)]
    pub auto_approve_max: Option<i32>,
    /// Auto-approve only hostnames matching this glob, e.g. `ACME-*`.
    #[serde(default)]
    pub hostname_pattern: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatedAgentToken {
    pub token: TokenView,
    /// Shown once. Goes into the agent's install config.
    pub secret: String,
    /// Where agents connect, `host:port`.
    pub gateway_address: String,
    /// The name the gateway's certificate is checked against.
    pub gateway_server_name: String,
    /// The CA certificates the agent pins for the gateway (PEM).
    pub ca_pem: String,
    /// The provider's root public key (`root_key` in the config), once
    /// registered: without it, the device can run no scripts.
    pub root_key: Option<String>,
}

/// A new enrolment token. The secret is returned once.
#[utoipa::path(post, path = "/api/v1/agents/tokens", operation_id = "create_agent_token", tag = "agents",
    request_body = CreateAgentTokenRequest,
    responses((status = 201, body = CreatedAgentToken), (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_token(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateAgentTokenRequest>,
) -> ApiResult<(StatusCode, Json<CreatedAgentToken>)> {
    let agents = enabled(&state)?.clone();
    authed
        .require_at(&state, permissions::AGENT_MANAGE, body.org_id)
        .await?;
    if !(1..=registry::MAX_TOKEN_DAYS).contains(&body.expires_in_days) {
        return Err(ApiError::validation().with_field_error(
            "/expiresInDays",
            format!("1 to {} days", registry::MAX_TOKEN_DAYS),
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let ca_pem = registry::ca_bundle(&mut tx).await.map_err(map_err)?;
    let provider = huxley_agent_gateway::policy::provider_of(&mut tx, body.org_id)
        .await
        .map_err(map_err)?;
    let root_key = huxley_agent_gateway::policy::get_root(&mut tx, provider)
        .await
        .map_err(map_err)?
        .map(|r| r.public_key);
    if ca_pem.is_empty() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "agent-ca-pending",
            "The agent CA isn't ready yet",
        )
        .with_detail("The server makes it within a few seconds of agents being enabled."));
    }
    let (token, secret) = registry::create_token(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        &NewToken {
            name: body.name,
            expires_in: time::Duration::days(body.expires_in_days),
            max_uses: body.max_uses,
            auto_approve_max: body.auto_approve_max,
            hostname_pattern: body.hostname_pattern,
        },
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedAgentToken {
            token,
            secret,
            gateway_address: agents.gateway_address,
            gateway_server_name: agents.gateway_server_name,
            ca_pem,
            root_key,
        }),
    ))
}

/// Stops a token working. Devices already enrolled with it stay.
#[utoipa::path(post, path = "/api/v1/agents/tokens/{id}/revoke", operation_id = "revoke_agent_token", tag = "agents",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = TokenView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn revoke_token(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<TokenView>> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let token = registry::get_token(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(&state, permissions::AGENT_MANAGE, token.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let token = registry::revoke_token(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(token))
}

/// Devices in organizations where the caller holds `agent:read`.
#[utoipa::path(get, path = "/api/v1/agents/devices", operation_id = "list_agent_devices", tag = "agents",
    responses((status = 200, body = Vec<DeviceView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_devices(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<DeviceView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let devices = registry::list_devices(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(devices))
}

/// A device the caller may change (`agent:manage`) or see (`agent:read`).
async fn device_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<DeviceView> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let device = registry::get_device(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed.require_at(state, permission, device.org_id).await?;
    Ok(device)
}

#[utoipa::path(get, path = "/api/v1/agents/devices/{id}", operation_id = "get_agent_device", tag = "agents",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = DeviceView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_device(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<DeviceView>> {
    enabled(&state)?;
    Ok(Json(
        device_at(&state, &authed, id, permissions::AGENT_READ).await?,
    ))
}

/// The device's latest inventory: hardware, OS, disks, network, software.
#[utoipa::path(get, path = "/api/v1/agents/devices/{id}/inventory", operation_id = "get_agent_device_inventory", tag = "agents",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = InventoryView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_inventory(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<InventoryView>> {
    enabled(&state)?;
    let device = device_at(&state, &authed, id, permissions::AGENT_READ).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![device.org_id]))
        .await
        .map_err(db_err)?;
    let inventory = registry::get_inventory(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(inventory))
}

/// Approves a pending or quarantined device; it gets its certificate on its
/// next poll.
#[utoipa::path(post, path = "/api/v1/agents/devices/{id}/approve", operation_id = "approve_agent_device", tag = "agents",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = DeviceView), (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn approve_device(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<DeviceView>> {
    enabled(&state)?;
    device_at(&state, &authed, id, permissions::AGENT_MANAGE).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let device = registry::approve_device(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(device))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevokeAgentDeviceRequest {
    /// Recorded with the device and in the audit log.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Revokes a device: its certificate stops working on its next call. It
/// must enrol again to come back.
#[utoipa::path(post, path = "/api/v1/agents/devices/{id}/revoke", operation_id = "revoke_agent_device", tag = "agents",
    params(("id" = Uuid, Path)), request_body = RevokeAgentDeviceRequest,
    responses((status = 200, body = DeviceView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn revoke_device(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RevokeAgentDeviceRequest>,
) -> ApiResult<Json<DeviceView>> {
    enabled(&state)?;
    device_at(&state, &authed, id, permissions::AGENT_MANAGE).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let device = registry::revoke_device(&mut tx, &authed.user.ctx, id, body.reason.as_deref())
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(device))
}

// ---------------------------------------------------------------------------
// The org root and its policy (§6.10.3.2, §6.10.3.5)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, utoipa::IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
#[schema(as = AgentOrg)]
pub struct OrgParam {
    /// A provider organization.
    pub org_id: Uuid,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub struct EvidenceParams {
    /// The organization (a client, or the provider).
    pub org_id: Uuid,
    /// The period the runs cover, 1 to 366 days (default 30).
    pub days: Option<i64>,
}

/// An organization's Huxley Agent posture and what ran on its devices,
/// for audits and GRC evidence: the signing root, the signed policy's
/// rules, the organization's controls, approvers, devices, and runs by
/// script with who approved them. Metadata only (no sources or output).
#[utoipa::path(get, path = "/api/v1/agents/evidence", operation_id = "get_agent_evidence", tag = "agents",
    params(EvidenceParams),
    responses((status = 200, body = huxley_agent_gateway::evidence::Evidence)))]
pub async fn get_evidence(
    State(state): State<AppState>,
    authed: Authed,
    axum::extract::Query(q): axum::extract::Query<EvidenceParams>,
) -> ApiResult<Json<huxley_agent_gateway::evidence::Evidence>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_READ, q.org_id)
        .await?;
    // The provider's root, policy and approvers live above the client.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let evidence =
        huxley_agent_gateway::evidence::snapshot(&mut tx, q.org_id, q.days.unwrap_or(30))
            .await
            .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(evidence))
}

/// Checks `agent:manage` at a provider organization.
pub(crate) async fn provider_admin(
    state: &AppState,
    authed: &Authed,
    org_id: Uuid,
) -> ApiResult<()> {
    authed
        .require_at(state, permissions::AGENT_MANAGE, org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let provider = huxley_agent_gateway::policy::provider_of(&mut tx, org_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    if provider != org_id {
        return Err(ApiError::validation()
            .with_detail("The org root belongs to a provider organization, not a client."));
    }
    Ok(())
}

/// The provider organization's registered root, if any.
#[utoipa::path(get, path = "/api/v1/agents/root", operation_id = "get_agent_root", tag = "agents",
    params(OrgParam),
    responses((status = 200, body = Option<huxley_agent_gateway::policy::RootView>),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_root(
    State(state): State<AppState>,
    authed: Authed,
    axum::extract::Query(q): axum::extract::Query<OrgParam>,
) -> ApiResult<Json<Option<huxley_agent_gateway::policy::RootView>>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_READ, q.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let root = huxley_agent_gateway::policy::get_root(&mut tx, q.org_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(root))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterRootRequest {
    pub org_id: Uuid,
    /// As `huxley-root init` prints it: `<suite>:<base64url>`.
    pub public_key: String,
    /// `offline` (hardware keys) or `kms`.
    pub custody: String,
}

/// Registers a provider organization's root public key, once. Changing it
/// later takes a rotation signed by both roots.
#[utoipa::path(post, path = "/api/v1/agents/root", operation_id = "register_agent_root", tag = "agents",
    request_body = RegisterRootRequest,
    responses((status = 201, body = huxley_agent_gateway::policy::RootView),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn register_root(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<RegisterRootRequest>,
) -> ApiResult<(StatusCode, Json<huxley_agent_gateway::policy::RootView>)> {
    enabled(&state)?;
    provider_admin(&state, &authed, body.org_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let root = huxley_agent_gateway::policy::register_root(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        &body.public_key,
        &body.custody,
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(root)))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentPolicyState {
    pub root: Option<huxley_agent_gateway::policy::RootView>,
    /// The version agents hold (once they fetch it).
    pub current_version: Option<u64>,
    /// The current signed policy, as uploaded.
    #[schema(value_type = Option<Object>)]
    pub current: Option<huxley_agent_crypto::Signed>,
    /// What the next policy should say, for `huxley-root sign-policy`.
    #[schema(value_type = Option<Object>)]
    pub draft: Option<huxley_agent_proto::policy::Policy>,
}

/// The current policy and a draft of the next one, to sign offline.
#[utoipa::path(get, path = "/api/v1/agents/policy", operation_id = "get_agent_policy", tag = "agents",
    params(OrgParam), responses((status = 200, body = AgentPolicyState)))]
pub async fn get_policy(
    State(state): State<AppState>,
    authed: Authed,
    axum::extract::Query(q): axum::extract::Query<OrgParam>,
) -> ApiResult<Json<AgentPolicyState>> {
    enabled(&state)?;
    provider_admin(&state, &authed, q.org_id).await?;
    let public_url = state
        .auth
        .public_url()
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_owned();
    let rp_id = url_host(&public_url);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let root = huxley_agent_gateway::policy::get_root(&mut tx, q.org_id)
        .await
        .map_err(map_err)?;
    let current = huxley_agent_gateway::policy::latest_policy(&mut tx, q.org_id)
        .await
        .map_err(map_err)?;
    let draft = if root.is_some() {
        // The draft lists the dispatch key, so make it if there's none.
        huxley_agent_gateway::dispatch::ensure_key(
            &mut tx,
            &state.crypto,
            &authed.user.ctx,
            q.org_id,
        )
        .await
        .map_err(map_err)?;
        Some(
            huxley_agent_gateway::policy::draft(
                &mut tx,
                q.org_id,
                &rp_id,
                vec![
                    public_url,
                    huxley_agent_crypto::webauthn::CLI_ORIGIN.to_owned(),
                ],
                // Clients' approvers approve in the portal, with its passkeys.
                state.config.portal_public_url.as_deref().map(|url| {
                    let origin = url.trim_end_matches('/').to_owned();
                    huxley_agent_proto::policy::RelyingParty {
                        rp_id: url_host(&origin),
                        origins: vec![origin],
                    }
                }),
            )
            .await
            .map_err(map_err)?,
        )
    } else {
        None
    };
    tx.commit().await.map_err(db_err)?;
    Ok(Json(AgentPolicyState {
        root,
        current_version: current.as_ref().map(|(v, _)| *v),
        current: current.map(|(_, s)| s),
        draft,
    }))
}

/// The host of a URL like `https://huxley.example.com:8443/x`.
pub(crate) fn url_host(url: &str) -> String {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', ':'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadPolicyRequest {
    pub org_id: Uuid,
    /// The policy as `huxley-root sign-policy` wrote it.
    #[schema(value_type = Object)]
    pub signed: huxley_agent_crypto::Signed,
}

/// Uploads a policy the root signed. It's checked exactly as agents check
/// it: the registered root's signature (both roots for a rotation), a
/// newer version, this organization.
#[utoipa::path(post, path = "/api/v1/agents/policy", operation_id = "upload_agent_policy", tag = "agents",
    request_body = UploadPolicyRequest,
    responses((status = 200, body = AgentPolicyState),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn upload_policy(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<UploadPolicyRequest>,
) -> ApiResult<Json<AgentPolicyState>> {
    enabled(&state)?;
    provider_admin(&state, &authed, body.org_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_agent_gateway::policy::upload_policy(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        &body.signed,
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    get_policy(
        State(state),
        authed,
        axum::extract::Query(OrgParam {
            org_id: body.org_id,
        }),
    )
    .await
}

/// Relays (ADR-138) in organizations where the caller holds `agent:read`.
#[utoipa::path(get, path = "/api/v1/agents/relays", operation_id = "list_agent_relays", tag = "agents",
    responses((status = 200, body = Vec<RelayView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_relays(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<RelayView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let relays = registry::list_relays(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(relays))
}

async fn set_relay(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    on: bool,
) -> ApiResult<Json<RelayView>> {
    enabled(state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let relay = registry::get_relay(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(state, permissions::AGENT_MANAGE, relay.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let relay = registry::set_relay_enabled(&mut tx, &authed.user.ctx, id, on)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(relay))
}

/// Switches a relay off: it stops forwarding (and closes its tunnels) at
/// its next heartbeat. Huxley can't make a device a relay; only its local
/// config can.
#[utoipa::path(post, path = "/api/v1/agents/relays/{id}/disable", operation_id = "disable_agent_relay", tag = "agents",
    params(("id" = Uuid, Path, description = "The relay's device ID")),
    responses((status = 200, body = RelayView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn disable_relay(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RelayView>> {
    set_relay(&state, &authed, id, false).await
}

/// Switches a relay that was switched off back on.
#[utoipa::path(post, path = "/api/v1/agents/relays/{id}/enable", operation_id = "enable_agent_relay", tag = "agents",
    params(("id" = Uuid, Path, description = "The relay's device ID")),
    responses((status = 200, body = RelayView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn enable_relay(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RelayView>> {
    set_relay(&state, &authed, id, true).await
}

/// A client's relay list, to set (sc-249).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetRelayList {
    /// `host:port` each, tried in order (at most 16).
    pub relays: Vec<String>,
}

/// Relay lists (sc-249) in organizations where the caller holds
/// `agent:read`: the relays each client's devices try after the ones in
/// their own config.
#[utoipa::path(get, path = "/api/v1/agents/relay-lists", operation_id = "list_agent_relay_lists", tag = "agents",
    responses((status = 200, body = Vec<RelayListView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_relay_lists(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<RelayListView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let lists = registry::list_relay_lists(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(lists))
}

/// Sets an organization's relay list. Its devices pick it up at their next
/// heartbeat and try these relays after the ones in their own config.
#[utoipa::path(put, path = "/api/v1/agents/relay-lists/{org_id}", operation_id = "set_agent_relay_list", tag = "agents",
    params(("org_id" = Uuid, Path, description = "The client (or provider) organization")),
    request_body = SetRelayList,
    responses((status = 200, body = RelayListView), (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_relay_list(
    State(state): State<AppState>,
    authed: Authed,
    Path(org_id): Path<Uuid>,
    Json(body): Json<SetRelayList>,
) -> ApiResult<Json<RelayListView>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_MANAGE, org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org_id]))
        .await
        .map_err(db_err)?;
    let list = registry::set_relay_list(&mut tx, &authed.user.ctx, org_id, &body.relays)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// Removes an organization's relay list: its devices drop it at their next
/// heartbeat.
#[utoipa::path(delete, path = "/api/v1/agents/relay-lists/{org_id}", operation_id = "remove_agent_relay_list", tag = "agents",
    params(("org_id" = Uuid, Path, description = "The organization")),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove_relay_list(
    State(state): State<AppState>,
    authed: Authed,
    Path(org_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_MANAGE, org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org_id]))
        .await
        .map_err(db_err)?;
    registry::remove_relay_list(&mut tx, &authed.user.ctx, org_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sites with Huxley Agent devices (through the CRM assets they're linked
/// to), in organizations where the caller holds `agent:read`: the sites a
/// relay list can be set for (sc-288).
#[utoipa::path(get, path = "/api/v1/agents/sites", operation_id = "list_agent_sites", tag = "agents",
    responses((status = 200, body = Vec<AgentSiteView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_agent_sites(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<AgentSiteView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let sites = registry::list_agent_sites(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(sites))
}

/// Site relay lists (sc-288) in organizations where the caller holds
/// `agent:read`. A device at a site with a list (through its CRM asset)
/// gets that list instead of its organization's.
#[utoipa::path(get, path = "/api/v1/agents/site-relay-lists", operation_id = "list_agent_site_relay_lists", tag = "agents",
    responses((status = 200, body = Vec<SiteRelayListView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_site_relay_lists(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<SiteRelayListView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let lists = registry::list_site_relay_lists(&mut tx)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(lists))
}

/// Sets a site's relay list. The site's devices pick it up at their next
/// heartbeat, in place of their organization's list. Needs `agent:manage`
/// in the site's organization.
#[utoipa::path(put, path = "/api/v1/agents/site-relay-lists/{site_id}", operation_id = "set_agent_site_relay_list", tag = "agents",
    params(("site_id" = Uuid, Path, description = "The CRM site")),
    request_body = SetRelayList,
    responses((status = 200, body = SiteRelayListView), (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_site_relay_list(
    State(state): State<AppState>,
    authed: Authed,
    Path(site_id): Path<Uuid>,
    Json(body): Json<SetRelayList>,
) -> ApiResult<Json<SiteRelayListView>> {
    enabled(&state)?;
    // Only sites in organizations where the caller may manage agents are
    // visible in this scope: any other site is not found.
    let scope = authed
        .permission_scope(&state, permissions::AGENT_MANAGE, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let list = registry::set_site_relay_list(&mut tx, &authed.user.ctx, site_id, &body.relays)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// Removes a site's relay list: its devices go back to their
/// organization's list at their next heartbeat.
#[utoipa::path(delete, path = "/api/v1/agents/site-relay-lists/{site_id}", operation_id = "remove_agent_site_relay_list", tag = "agents",
    params(("site_id" = Uuid, Path, description = "The CRM site")),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove_site_relay_list(
    State(state): State<AppState>,
    authed: Authed,
    Path(site_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_MANAGE, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    registry::remove_site_relay_list(&mut tx, &authed.user.ctx, site_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Tunnels through agents (ADR-151)

/// Devices with `[tunnels]` in their local config, in organizations where
/// the caller holds `agent:read`: what each last reported (allowlist sizes,
/// never entries) and the Tunnels switch.
#[utoipa::path(get, path = "/api/v1/agents/tunnels", operation_id = "list_agent_tunnels", tag = "agents",
    responses((status = 200, body = Vec<TunnelsView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_tunnels(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<TunnelsView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let list = tunnel_state::list(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// A device's tunnels; `null` when its local config has no `[tunnels]`.
#[utoipa::path(get, path = "/api/v1/agents/devices/{id}/tunnels", operation_id = "get_agent_device_tunnels", tag = "agents",
    params(("id" = Uuid, Path, description = "The device ID")),
    responses((status = 200, body = Option<TunnelsView>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_tunnels(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Option<TunnelsView>>> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let device = registry::get_device(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(&state, permissions::AGENT_READ, device.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![device.org_id]))
        .await
        .map_err(db_err)?;
    let view = tunnel_state::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

async fn set_tunnels(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    on: bool,
) -> ApiResult<Json<TunnelsView>> {
    enabled(state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let device = registry::get_device(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(state, permissions::AGENT_MANAGE, device.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![device.org_id]))
        .await
        .map_err(db_err)?;
    let view = tunnel_state::set_enabled(&mut tx, &authed.user.ctx, id, on)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

/// Switches a device's tunnels off: the gateway refuses new tunnels at
/// once, and the device at its next heartbeat. Huxley can't turn tunnels
/// on for a device; only its local config can.
#[utoipa::path(post, path = "/api/v1/agents/devices/{id}/tunnels/disable", operation_id = "disable_agent_tunnels", tag = "agents",
    params(("id" = Uuid, Path, description = "The device ID")),
    responses((status = 200, body = TunnelsView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn disable_tunnels(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<TunnelsView>> {
    set_tunnels(&state, &authed, id, false).await
}

/// Switches a device's tunnels back on after they were switched off.
#[utoipa::path(post, path = "/api/v1/agents/devices/{id}/tunnels/enable", operation_id = "enable_agent_tunnels", tag = "agents",
    params(("id" = Uuid, Path, description = "The device ID")),
    responses((status = 200, body = TunnelsView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn enable_tunnels(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<TunnelsView>> {
    set_tunnels(&state, &authed, id, true).await
}

/// Pushed tunnel allowlists in organizations where the caller holds
/// `agent:read`.
#[utoipa::path(get, path = "/api/v1/agents/tunnels/allowlists", operation_id = "list_agent_tunnel_allowlists", tag = "agents",
    responses((status = 200, body = Vec<AllowlistState>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_tunnel_allowlists(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<AllowlistState>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_READ, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let list = tunnel_allowlists::list_visible(&mut tx)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// An organization's pushed tunnel allowlist: the signed one its devices
/// get, and the draft waiting for `huxley-root tunnel-sign`. `null` when
/// it has neither.
#[utoipa::path(get, path = "/api/v1/agents/tunnels/allowlists/{org_id}", operation_id = "get_agent_tunnel_allowlist", tag = "agents",
    params(("org_id" = Uuid, Path, description = "The organization whose devices it's for")),
    responses((status = 200, body = Option<AllowlistState>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_tunnel_allowlist(
    State(state): State<AppState>,
    authed: Authed,
    Path(org_id): Path<Uuid>,
) -> ApiResult<Json<Option<AllowlistState>>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_READ, org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org_id]))
        .await
        .map_err(db_err)?;
    let found = tunnel_allowlists::get(&mut tx, org_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(found))
}

/// A new draft of an organization's pushed allowlist.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftTunnelAllowlist {
    /// `name:port`, `ip:port` or `cidr:port` each (at most 256); `null`
    /// lifts the pushed list, so devices follow their local list alone.
    pub allow: Option<Vec<String>>,
}

/// Drafts an organization's pushed allowlist, for the provider's root to
/// sign offline (`huxley-root tunnel-sign`). Nothing changes on devices
/// until the signed list is uploaded.
#[utoipa::path(put, path = "/api/v1/agents/tunnels/allowlists/{org_id}", operation_id = "draft_agent_tunnel_allowlist", tag = "agents",
    params(("org_id" = Uuid, Path, description = "The organization whose devices it's for")),
    request_body = DraftTunnelAllowlist,
    responses((status = 200, body = AllowlistState), (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn draft_tunnel_allowlist(
    State(state): State<AppState>,
    authed: Authed,
    Path(org_id): Path<Uuid>,
    Json(body): Json<DraftTunnelAllowlist>,
) -> ApiResult<Json<AllowlistState>> {
    enabled(&state)?;
    require_provider_manage(&state, &authed, org_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let draft = tunnel_allowlists::set_draft(&mut tx, &authed.user.ctx, org_id, body.allow)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(draft))
}

/// A signed tunnel allowlist, from `huxley-root tunnel-sign`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadTunnelAllowlist {
    #[schema(value_type = Object)]
    pub signed: huxley_agent_crypto::Signed,
}

/// Uploads a signed allowlist: checked against the provider's registered
/// root and the version held. The organization's devices fetch it at their
/// next heartbeat and check it again against the root they pinned.
#[utoipa::path(post, path = "/api/v1/agents/tunnels/allowlists", operation_id = "upload_agent_tunnel_allowlist", tag = "agents",
    request_body = UploadTunnelAllowlist,
    responses((status = 200, body = AllowlistState), (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn upload_tunnel_allowlist(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<UploadTunnelAllowlist>,
) -> ApiResult<Json<AllowlistState>> {
    enabled(&state)?;
    let org_id = body
        .signed
        .unverified_payload()
        .ok()
        .and_then(|b| {
            serde_json::from_slice::<huxley_agent_proto::tunnels::PushedAllowlist>(&b).ok()
        })
        .map(|l| l.org_id)
        .ok_or_else(|| ApiError::validation().with_detail("not a tunnel allowlist"))?;
    require_provider_manage(&state, &authed, org_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = tunnel_allowlists::upload(&mut tx, &authed.user.ctx, &body.signed)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// A pushed allowlist is the provider's to change: `agent:manage` at the
/// organization's provider (whose root signs it), not only at the client.
async fn require_provider_manage(state: &AppState, authed: &Authed, org_id: Uuid) -> ApiResult<()> {
    // Not even its existence to someone who can't see the organization.
    authed
        .require_at(state, permissions::AGENT_READ, org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let provider = huxley_agent_gateway::policy::provider_of(&mut tx, org_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(state, permissions::AGENT_MANAGE, provider)
        .await
}

/// The organizations below a device's that may use its tunnels.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelShares {
    pub org_ids: Vec<Uuid>,
}

/// Which organizations below the device's may use its tunnels (ADR-151:
/// by default only the device's own organization's steps may).
#[utoipa::path(get, path = "/api/v1/agents/devices/{id}/tunnels/shares", operation_id = "get_agent_tunnel_shares", tag = "agents",
    params(("id" = Uuid, Path, description = "The device ID")),
    responses((status = 200, body = TunnelShares), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_tunnel_shares(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<TunnelShares>> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let device = registry::get_device(&mut tx, id).await.map_err(map_err)?;
    let org_ids = tunnel_allowlists::shares_of(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(&state, permissions::AGENT_READ, device.org_id)
        .await?;
    Ok(Json(TunnelShares { org_ids }))
}

/// Shares a device's tunnels with organizations below its own (replacing
/// the list), with `agent:manage` at the device's organization. Huxley
/// checks it at once; the device once the provider's root signs the
/// organization's next allowlist, which this drafts. Audited as
/// `agent.tunnel_shares_set`.
#[utoipa::path(put, path = "/api/v1/agents/devices/{id}/tunnels/shares", operation_id = "set_agent_tunnel_shares", tag = "agents",
    params(("id" = Uuid, Path, description = "The device ID")),
    request_body = TunnelShares,
    responses((status = 200, body = TunnelShares), (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_tunnel_shares(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<TunnelShares>,
) -> ApiResult<Json<TunnelShares>> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let device = registry::get_device(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(&state, permissions::AGENT_MANAGE, device.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org_ids = tunnel_allowlists::set_shares(&mut tx, &authed.user.ctx, id, body.org_ids)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(TunnelShares { org_ids }))
}
