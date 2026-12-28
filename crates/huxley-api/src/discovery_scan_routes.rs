//! Network discovery scans through agents (ADR-158, slice D3), part of
//! the `cmdb` module, with agents on.
//!
//! - `discovery:manage` at a client: opt it in to discovery (off by
//!   default), and scan now with one of its collectors.
//! - `discovery:read`: see a scan and the client's opt-in.
//!
//! Profiles, collector failover and schedules come with slice D4; this is
//! enough to scan with one device and reconcile what it finds.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_agent_gateway::scans::{self, NewScan, ScanView, Settings};
use huxley_authz::permissions;
use huxley_cmdb::MODULE;
use huxley_db::{OrgScope, begin_scoped};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::agent_routes::map_err;
use crate::authz::Authed;
use crate::module_routes::require_module_at;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/discovery/scans", post(create_discovery_scan))
        .route("/discovery/scans/{id}", get(get_discovery_scan))
        .route(
            "/discovery/settings/{org_id}",
            get(get_discovery_settings).put(set_discovery_settings),
        )
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn agents_on(state: &AppState) -> ApiResult<()> {
    state
        .agents
        .as_deref()
        .map(|_| ())
        .ok_or_else(ApiError::not_found)
}

/// Asks a collector to scan now (`discovery:manage` at the device's
/// organization). The device scans only the parts of `ranges` its own
/// config allows, and reports the rest as refused. Once it has finished,
/// `discovery.scan_finished` is raised and the results are reconciled.
#[utoipa::path(post, path = "/api/v1/discovery/scans", tag = "discovery", request_body = NewScan,
    responses((status = 201, body = ScanView), (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_discovery_scan(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewScan>,
) -> ApiResult<(StatusCode, Json<ScanView>)> {
    agents_on(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org = scans::device_org(&mut tx, body.device_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let org = org.ok_or_else(ApiError::not_found)?;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_MANAGE, org)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let scan = scans::create(&mut tx, &state.crypto, &authed.user.ctx, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(scan)))
}

/// One scan (`discovery:read` at its organization).
#[utoipa::path(get, path = "/api/v1/discovery/scans/{id}", tag = "discovery", params(("id" = Uuid, Path)),
    responses((status = 200, body = ScanView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_discovery_scan(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ScanView>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let scan = scans::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    require_module_at(&state, MODULE, scan.org_id).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_READ, scan.org_id)
        .await
        .map_err(|_| ApiError::not_found())?;
    Ok(Json(scan))
}

/// Whether a client is opted in to network discovery (`discovery:read`).
#[utoipa::path(get, path = "/api/v1/discovery/settings/{org_id}", tag = "discovery", params(("org_id" = Uuid, Path)),
    responses((status = 200, body = Settings), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_discovery_settings(
    State(state): State<AppState>,
    authed: Authed,
    Path(org_id): Path<Uuid>,
) -> ApiResult<Json<Settings>> {
    require_module_at(&state, MODULE, org_id).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_READ, org_id)
        .await
        .map_err(|_| ApiError::not_found())?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let settings = scans::settings(&mut tx, org_id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(settings))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SetDiscoverySettings)]
pub struct SetSettings {
    pub enabled: bool,
}

/// Opts a client in to network discovery, or out (`discovery:manage`).
/// Devices still scan only what their own config allows, and only when the
/// signed agent policy turns discovery on.
#[utoipa::path(put, path = "/api/v1/discovery/settings/{org_id}", tag = "discovery", params(("org_id" = Uuid, Path)),
    request_body = SetSettings,
    responses((status = 200, body = Settings), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_discovery_settings(
    State(state): State<AppState>,
    authed: Authed,
    Path(org_id): Path<Uuid>,
    Json(body): Json<SetSettings>,
) -> ApiResult<Json<Settings>> {
    require_module_at(&state, MODULE, org_id).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_MANAGE, org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM organizations WHERE id = $1)")
            .bind(org_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
    if !exists {
        return Err(ApiError::not_found());
    }
    let settings = scans::set_settings(&mut tx, &authed.user.ctx, org_id, body.enabled)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(settings))
}
