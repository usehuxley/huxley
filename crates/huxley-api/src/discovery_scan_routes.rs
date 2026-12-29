//! Network discovery scans through agents (ADR-158, slices D3 and D4),
//! part of the `cmdb` module, with agents on.
//!
//! - `discovery:manage` at a client: opt it in to discovery (off by
//!   default), set up its profiles and their collectors, and scan now.
//! - `discovery:read`: see its scans, profiles, collectors and opt-in.
//!
//! A profile's SNMP credentials (slice D5) are vault items of kind `snmp`
//! of the client or its provider. Adding one to a profile, or naming one
//! in a direct scan, needs `vault:reveal` where it is: each scan reveals
//! it (audited) to seal it to the collector.
//!
//! A profile's collectors are always its own organization's agent
//! devices, so nobody at a client can point a scan at a device of the
//! provider's (and `POST /discovery/scans` needs `discovery:manage` at the
//! device's own organization).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_agent_gateway::scans::{self, NewScan, ProfileScan, ScanQuery, ScanView, Settings};
use huxley_authz::permissions;
use huxley_cmdb::MODULE;
use huxley_db::{OrgScope, begin_scoped};
use huxley_discovery::DiscoveryError;
use huxley_discovery::profiles::{self, Collector, Profile, ProfileInput, ProfileQuery};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::agent_routes::map_err;
use crate::authz::Authed;
use crate::module_routes::require_module_at;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/discovery/scans",
            get(list_discovery_scans).post(create_discovery_scan),
        )
        .route("/discovery/scans/{id}", get(get_discovery_scan))
        .route(
            "/discovery/profiles",
            get(list_discovery_profiles).post(create_discovery_profile),
        )
        .route(
            "/discovery/profiles/{id}",
            get(get_discovery_profile)
                .put(update_discovery_profile)
                .delete(delete_discovery_profile),
        )
        .route(
            "/discovery/profiles/{id}/scan",
            post(scan_discovery_profile),
        )
        .route("/discovery/collectors", get(list_discovery_collectors))
        .route(
            "/discovery/snmp-credentials",
            get(list_discovery_snmp_credentials),
        )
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
/// The `snmp` method needs `snmpItems`, with the same checks as a
/// profile's: SNMP vault items of the device's organization or its
/// provider, each needing `vault:reveal` where it is.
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
    // The same checks as a profile's: each is an SNMP item of the
    // organization or its provider, and the caller may reveal it there.
    may_use_snmp(&state, &authed, org, &body.snmp_items, &[]).await?;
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

fn map_discovery(e: DiscoveryError) -> ApiError {
    match e {
        DiscoveryError::NotFound => ApiError::not_found(),
        DiscoveryError::Invalid(message) => ApiError::validation().with_field_error("/", message),
        DiscoveryError::VersionConflict => ApiError::conflict(
            "It was changed by someone else since you loaded it. Reload and try again.",
        ),
        other => ApiError::internal(&other),
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryScanParams {
    pub org_id: Option<Uuid>,
    pub profile_id: Option<Uuid>,
    pub device_id: Option<Uuid>,
    /// queued, delivered, accepted, running, succeeded, failed,
    /// `timed_out`, rejected or expired.
    pub status: Option<String>,
    /// Default 100, at most 500.
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Scans you can see (`discovery:read`), newest first.
#[utoipa::path(get, path = "/api/v1/discovery/scans", tag = "discovery", params(DiscoveryScanParams),
    responses((status = 200, body = Vec<ScanView>)))]
pub async fn list_discovery_scans(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<DiscoveryScanParams>,
) -> ApiResult<Json<Vec<ScanView>>> {
    crate::module_routes::require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::DISCOVERY_READ, MODULE)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let items = scans::list(
        &mut tx,
        &ScanQuery {
            org_id: params.org_id,
            profile_id: params.profile_id,
            device_id: params.device_id,
            status: params.status,
            limit: params.limit,
            offset: params.offset,
        },
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(items))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryProfileParams {
    pub org_id: Option<Uuid>,
    pub site_id: Option<Uuid>,
    pub enabled: Option<bool>,
}

/// Discovery profiles you can see (`discovery:read`).
#[utoipa::path(get, path = "/api/v1/discovery/profiles", tag = "discovery", params(DiscoveryProfileParams),
    responses((status = 200, body = Vec<Profile>)))]
pub async fn list_discovery_profiles(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<DiscoveryProfileParams>,
) -> ApiResult<Json<Vec<Profile>>> {
    crate::module_routes::require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::DISCOVERY_READ, MODULE)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let items = profiles::list(
        &mut tx,
        &ProfileQuery {
            org_id: params.org_id,
            site_id: params.site_id,
            enabled: params.enabled,
        },
    )
    .await
    .map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(items))
}

/// The caller may reveal each SNMP credential a profile adds
/// (`vault:reveal` where it is, with the vault module on there). The ones
/// it already had stay without the check, so editing other settings
/// doesn't need it.
async fn may_use_snmp(
    state: &AppState,
    authed: &Authed,
    org: Uuid,
    items: &[Uuid],
    already: &[Uuid],
) -> ApiResult<()> {
    let added: Vec<Uuid> = items
        .iter()
        .filter(|i| !already.contains(i))
        .copied()
        .collect();
    if added.is_empty() {
        return Ok(());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let orgs = profiles::snmp_item_orgs(&mut tx, org, &added)
        .await
        .map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    for (_, item_org) in orgs {
        require_module_at(state, huxley_vault::MODULE, item_org).await?;
        authed
            .require_at(state, permissions::VAULT_REVEAL, item_org)
            .await?;
    }
    Ok(())
}

/// The organization a profile belongs to, once Assets and CMDB is on there
/// and the caller holds `permission` there (404 otherwise, for reading).
async fn profile_access(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org = scans::profile_org(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let org = org.ok_or_else(ApiError::not_found)?;
    require_module_at(state, MODULE, org).await?;
    if permission == permissions::DISCOVERY_READ {
        authed
            .require_at(state, permission, org)
            .await
            .map_err(|_| ApiError::not_found())?;
    } else {
        authed
            .require_at(state, permissions::DISCOVERY_READ, org)
            .await
            .map_err(|_| ApiError::not_found())?;
        authed.require_at(state, permission, org).await?;
    }
    Ok(org)
}

/// One profile (`discovery:read`).
#[utoipa::path(get, path = "/api/v1/discovery/profiles/{id}", tag = "discovery", params(("id" = Uuid, Path)),
    responses((status = 200, body = Profile), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_discovery_profile(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Profile>> {
    profile_access(&state, &authed, id, permissions::DISCOVERY_READ).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let profile = profiles::get(&mut tx, id).await.map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(profile))
}

/// Makes a profile for a client (`discovery:manage` there). Its
/// collectors must be the client's own agent devices.
#[utoipa::path(post, path = "/api/v1/discovery/profiles", tag = "discovery", request_body = ProfileInput,
    responses((status = 201, body = Profile), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_discovery_profile(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ProfileInput>,
) -> ApiResult<(StatusCode, Json<Profile>)> {
    let org = body.org_id.ok_or_else(|| {
        ApiError::validation().with_field_error("/orgId", "which client the profile scans for")
    })?;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_MANAGE, org)
        .await?;
    may_use_snmp(&state, &authed, org, &body.snmp_items, &[]).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let profile = profiles::create(&mut tx, &authed.user.ctx, &body)
        .await
        .map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(profile)))
}

/// Changes a profile (`discovery:manage`). Send the `version` you read.
#[utoipa::path(put, path = "/api/v1/discovery/profiles/{id}", tag = "discovery", params(("id" = Uuid, Path)),
    request_body = ProfileInput,
    responses((status = 200, body = Profile), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_discovery_profile(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ProfileInput>,
) -> ApiResult<Json<Profile>> {
    let org = profile_access(&state, &authed, id, permissions::DISCOVERY_MANAGE).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let before = profiles::get(&mut tx, id).await.map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    may_use_snmp(&state, &authed, org, &body.snmp_items, &before.snmp_items).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let profile = profiles::update(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(profile))
}

/// Deletes a profile (`discovery:manage`). Its scans stay.
#[utoipa::path(delete, path = "/api/v1/discovery/profiles/{id}", tag = "discovery", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_discovery_profile(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    profile_access(&state, &authed, id, permissions::DISCOVERY_MANAGE).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    profiles::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Scans a profile now (`discovery:manage`), with its first collector
/// that's ready; one that doesn't take the scan in time hands it to the
/// next.
#[utoipa::path(post, path = "/api/v1/discovery/profiles/{id}/scan", tag = "discovery", params(("id" = Uuid, Path)),
    request_body = ProfileScan,
    responses((status = 201, body = ScanView), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn scan_discovery_profile(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ProfileScan>,
) -> ApiResult<(StatusCode, Json<ScanView>)> {
    agents_on(&state)?;
    profile_access(&state, &authed, id, permissions::DISCOVERY_MANAGE).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let scan = scans::start_profile(&mut tx, &state.crypto, &authed.user.ctx, id, &body, None)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(scan)))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryCollectorParams {
    pub org_id: Uuid,
}

/// An organization's own agent devices, as collectors to pick, best first
/// (`discovery:read` there): whether each has `[discovery]` in its config,
/// is online, can ping, and is busy.
#[utoipa::path(get, path = "/api/v1/discovery/collectors", tag = "discovery", params(DiscoveryCollectorParams),
    responses((status = 200, body = Vec<Collector>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_discovery_collectors(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<DiscoveryCollectorParams>,
) -> ApiResult<Json<Vec<Collector>>> {
    require_module_at(&state, MODULE, params.org_id).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_READ, params.org_id)
        .await
        .map_err(|_| ApiError::not_found())?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let items = profiles::collectors(&mut tx, params.org_id)
        .await
        .map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(items))
}

/// The SNMP vault items a client's profiles can use: the client's own and
/// its provider's (`discovery:read` at the client; only the items the
/// caller may see in the vault, never their secrets).
#[utoipa::path(get, path = "/api/v1/discovery/snmp-credentials", tag = "discovery", params(DiscoveryCollectorParams),
    responses((status = 200, body = Vec<huxley_vault::Item>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_discovery_snmp_credentials(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<DiscoveryCollectorParams>,
) -> ApiResult<Json<Vec<huxley_vault::Item>>> {
    require_module_at(&state, MODULE, params.org_id).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_READ, params.org_id)
        .await
        .map_err(|_| ApiError::not_found())?;
    if crate::module_routes::require_module(&state, huxley_vault::MODULE)
        .await
        .is_err()
    {
        return Ok(Json(Vec::new()));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let orgs = profiles::snmp_orgs(&mut tx, params.org_id)
        .await
        .map_err(map_discovery)?;
    tx.commit().await.map_err(db_err)?;
    let Ok(scope) = authed
        .module_scope(&state, permissions::VAULT_READ, huxley_vault::MODULE)
        .await
    else {
        return Ok(Json(Vec::new()));
    };
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let mut out = Vec::new();
    for org in orgs {
        out.extend(
            huxley_vault::list(
                &mut tx,
                &huxley_vault::Filter {
                    q: None,
                    org_id: Some(org),
                    kind: Some("snmp".into()),
                    limit: 200,
                },
            )
            .await
            .map_err(crate::vault_routes::map)?,
        );
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Json(out))
}
