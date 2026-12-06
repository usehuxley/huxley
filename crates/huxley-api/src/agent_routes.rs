//! `/api/v1/agents`: the Huxley agent's enrolment tokens and devices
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
    self, DeviceView, InventoryView, NewToken, RegistryError, TokenView,
};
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
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn map_err(e: RegistryError) -> ApiError {
    match e {
        RegistryError::NotFound => ApiError::not_found(),
        RegistryError::Invalid(message) => ApiError::validation().with_detail(message),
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
