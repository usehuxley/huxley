//! Network discovery's API (ADR-158), part of the `cmdb` module.
//!
//! - `discovery:read` at an organization: the devices found there.
//! - `discovery:review`: approve them as assets, merge them into existing
//!   assets, ignore them, or bring ignored ones back.
//! - `discovery:read` at an organization: its topology map.
//! - `asset:write`: let discovery relate a pair again after someone
//!   deleted the relationship it made.
//! - `asset:read`: an asset's Network card (what discovery knows of it, and
//!   what it's connected to).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_cmdb::MODULE;
use huxley_db::{OrgScope, begin_scoped};
use huxley_discovery::DiscoveryError;
use huxley_discovery::decide::{self, ApproveInput, IgnoreInput};
use huxley_discovery::devices::{self, DeviceQuery, DiscoveredDevice};
use huxley_discovery::topology::{self, Connection, Topology};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/discovery/devices", get(list_discovered_devices))
        .route("/discovery/devices/bulk", post(decide_discovered_devices))
        .route("/discovery/devices/{id}", get(get_discovered_device))
        .route(
            "/discovery/devices/{id}/approve",
            post(approve_discovered_device),
        )
        .route(
            "/discovery/devices/{id}/ignore",
            post(ignore_discovered_device),
        )
        .route(
            "/discovery/devices/{id}/restore",
            post(restore_discovered_device),
        )
        .route("/discovery/topology", get(discovery_topology))
        .route(
            "/discovery/topology/blocks/{id}",
            delete(allow_discovery_relationship),
        )
        .route("/assets/{id}/network", get(asset_network))
}

fn map(e: DiscoveryError) -> ApiError {
    match e {
        DiscoveryError::NotFound => ApiError::not_found(),
        DiscoveryError::Invalid(message) => ApiError::validation().with_field_error("/", message),
        DiscoveryError::VersionConflict => ApiError::conflict(
            "It was changed by someone else since you loaded it. Reload and try again.",
        ),
        DiscoveryError::Cmdb(e) => ApiError::validation().with_field_error("/", e.to_string()),
        DiscoveryError::Db(e) => ApiError::internal(&e),
        DiscoveryError::Sqlx(e) => ApiError::internal(&e),
    }
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, DiscoveryError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope).await.map_err(db_err)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

/// The organization a record belongs to (404 if there's none).
async fn owner(state: &AppState, table: &str, id: Uuid) -> ApiResult<Uuid> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org: Option<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT org_id FROM {table} WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    org.ok_or_else(ApiError::not_found)
}

/// Assets and CMDB is on at the device's organization and the caller holds
/// `permission` there: the scope to work in.
async fn device_access(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<OrgScope> {
    let org = owner(state, "discovered_devices", id).await?;
    require_module_at(state, MODULE, org).await?;
    authed.require_at(state, permission, org).await?;
    authed.scope(state).await
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredDeviceParams {
    /// `new` (waiting for review), `approved`, `ignored` or `managed`.
    pub status: Option<String>,
    pub org_id: Option<Uuid>,
    pub site_id: Option<Uuid>,
    /// A suggested asset type's key, e.g. `switch`.
    #[serde(rename = "type")]
    #[param(rename = "type")]
    pub type_key: Option<String>,
    /// Only devices not seen lately.
    pub missing: Option<bool>,
    /// Name, hostname, IP, MAC, vendor or model contains this.
    pub q: Option<String>,
    /// Default 200, at most 1000.
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// How many devices have each status (of those you can see).
#[derive(Debug, Default, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryCounts {
    pub new: i64,
    pub approved: i64,
    pub ignored: i64,
    pub managed: i64,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredDevicePage {
    pub items: Vec<DiscoveredDevice>,
    pub counts: DiscoveryCounts,
}

/// Devices network discovery found that you can see (`discovery:read`),
/// most recently seen first.
#[utoipa::path(get, path = "/api/v1/discovery/devices", tag = "discovery", params(DiscoveredDeviceParams),
    responses((status = 200, body = DiscoveredDevicePage), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_discovered_devices(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<DiscoveredDeviceParams>,
) -> ApiResult<Json<DiscoveredDevicePage>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::DISCOVERY_READ, MODULE)
        .await?;
    let query = DeviceQuery {
        status: params.status,
        org_id: params.org_id,
        site_id: params.site_id,
        type_key: params.type_key,
        missing: params.missing,
        q: params.q,
        limit: params.limit,
        offset: params.offset,
    };
    let (items, counts) = scoped(&state, &scope, async |tx| {
        let items = devices::list(tx, &query).await?;
        let counts: DiscoveryCounts = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE status = 'new') AS new, \
                    count(*) FILTER (WHERE status = 'approved') AS approved, \
                    count(*) FILTER (WHERE status = 'ignored') AS ignored, \
                    count(*) FILTER (WHERE status = 'managed') AS managed \
               FROM discovered_devices WHERE ($1::uuid IS NULL OR org_id = $1)",
        )
        .bind(query.org_id)
        .fetch_one(&mut *tx)
        .await?;
        Ok((items, counts))
    })
    .await?;
    Ok(Json(DiscoveredDevicePage { items, counts }))
}

/// A device network discovery found (`discovery:read`).
#[utoipa::path(get, path = "/api/v1/discovery/devices/{id}", tag = "discovery", params(("id" = Uuid, Path)),
    responses((status = 200, body = DiscoveredDevice), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_discovered_device(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<DiscoveredDevice>> {
    let scope = device_access(&state, &authed, id, permissions::DISCOVERY_READ).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| devices::get(tx, id).await).await?,
    ))
}

/// Keeps a found device as an asset (`discovery:review`): a new one of
/// `typeKey` (default: the suggested type), or `mergeInto` an existing
/// asset of its organization, whose values set by hand stay.
#[utoipa::path(post, path = "/api/v1/discovery/devices/{id}/approve", tag = "discovery", params(("id" = Uuid, Path)),
    request_body = ApproveInput,
    responses((status = 200, body = DiscoveredDevice), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn approve_discovered_device(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ApproveInput>,
) -> ApiResult<Json<DiscoveredDevice>> {
    let scope = device_access(&state, &authed, id, permissions::DISCOVERY_REVIEW).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            decide::approve(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Sets a found device aside (`discovery:review`): out of the review
/// queue, and scans stop updating its asset.
#[utoipa::path(post, path = "/api/v1/discovery/devices/{id}/ignore", tag = "discovery", params(("id" = Uuid, Path)),
    request_body = IgnoreInput,
    responses((status = 200, body = DiscoveredDevice), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn ignore_discovered_device(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<IgnoreInput>,
) -> ApiResult<Json<DiscoveredDevice>> {
    let scope = device_access(&state, &authed, id, permissions::DISCOVERY_REVIEW).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            decide::ignore(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Brings an ignored device back (`discovery:review`): to review, or kept
/// as its asset again.
#[utoipa::path(post, path = "/api/v1/discovery/devices/{id}/restore", tag = "discovery", params(("id" = Uuid, Path)),
    responses((status = 200, body = DiscoveredDevice), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn restore_discovered_device(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<DiscoveredDevice>> {
    let scope = device_access(&state, &authed, id, permissions::DISCOVERY_REVIEW).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            decide::restore(tx, &ctx, id).await
        })
        .await?,
    ))
}

/// Several devices approved (each as its suggested type, or `typeKey`) or
/// ignored at once.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoveryBulkInput {
    /// At most 200.
    pub ids: Vec<Uuid>,
    /// `approve` or `ignore`.
    pub action: String,
    #[serde(default)]
    pub type_key: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// A device a bulk decision skipped, and why.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryBulkProblem {
    pub id: Uuid,
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryBulkResult {
    pub done: Vec<DiscoveredDevice>,
    pub problems: Vec<DiscoveryBulkProblem>,
}

/// Approves or ignores several found devices (`discovery:review` at each
/// one's organization). Each is its own change: one that can't be done is
/// listed in `problems`, and the rest go ahead.
#[utoipa::path(post, path = "/api/v1/discovery/devices/bulk", tag = "discovery", request_body = DiscoveryBulkInput,
    responses((status = 200, body = DiscoveryBulkResult), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn decide_discovered_devices(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<DiscoveryBulkInput>,
) -> ApiResult<Json<DiscoveryBulkResult>> {
    if !matches!(body.action.as_str(), "approve" | "ignore") {
        return Err(ApiError::validation().with_field_error("/action", "approve or ignore"));
    }
    if body.ids.is_empty() || body.ids.len() > 200 {
        return Err(ApiError::validation().with_field_error("/ids", "1 to 200 devices"));
    }
    let ctx = authed.user.ctx.clone();
    let mut result = DiscoveryBulkResult {
        done: Vec::new(),
        problems: Vec::new(),
    };
    for id in body.ids {
        let scope = match device_access(&state, &authed, id, permissions::DISCOVERY_REVIEW).await {
            Ok(scope) => scope,
            Err(e) if e.status.is_client_error() => {
                result.problems.push(DiscoveryBulkProblem {
                    id,
                    reason: "not found, or you may not review it".into(),
                });
                continue;
            }
            Err(e) => return Err(e),
        };
        let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
        let done = if body.action == "approve" {
            decide::approve(
                &mut tx,
                &ctx,
                id,
                &ApproveInput {
                    type_key: body.type_key.clone(),
                    ..ApproveInput::default()
                },
            )
            .await
        } else {
            decide::ignore(
                &mut tx,
                &ctx,
                id,
                &IgnoreInput {
                    reason: body.reason.clone(),
                    version: None,
                },
            )
            .await
        };
        match done {
            Ok(d) => {
                tx.commit().await.map_err(db_err)?;
                result.done.push(d);
            }
            Err(DiscoveryError::Invalid(reason)) => {
                result.problems.push(DiscoveryBulkProblem { id, reason });
            }
            Err(e) => return Err(map(e)),
        }
    }
    Ok(Json(result))
}

/// Something that identifies an asset on the network.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AssetIdentifier {
    /// `mac` or `snmp_engine_id`.
    pub kind: String,
    pub value: String,
    /// Who saw it: `huxley_agent`, `huxley_discovery` or `manual`.
    pub source: String,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen: OffsetDateTime,
}

/// What network discovery knows of an asset.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AssetNetwork {
    /// The discovered devices kept as this asset (usually one).
    pub devices: Vec<DiscoveredDevice>,
    pub identifiers: Vec<AssetIdentifier>,
    /// What it's connected to (from LLDP, CDP and switches' forwarding
    /// tables).
    pub connections: Vec<Connection>,
}

/// An asset's network details: its discovered devices and the MAC
/// addresses and SNMP engine IDs that recognise it (`asset:read`).
#[utoipa::path(get, path = "/api/v1/assets/{id}/network", tag = "discovery", params(("id" = Uuid, Path)),
    responses((status = 200, body = AssetNetwork), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn asset_network(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AssetNetwork>> {
    let org = owner(&state, "assets", id).await?;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::ASSET_READ, org)
        .await?;
    let scope = authed.scope(&state).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            let devices = devices::for_asset(tx, id).await?;
            let identifiers: Vec<AssetIdentifier> = sqlx::query_as(
                "SELECT kind, value, source, last_seen FROM cmdb_asset_identifiers WHERE asset_id = $1 ORDER BY kind, value",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
            let connections = topology::connections(tx, id).await?;
            Ok(AssetNetwork {
                devices,
                identifiers,
                connections,
            })
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct TopologyParams {
    /// The organization (a client) to map.
    pub org_id: Uuid,
    /// Only one of its sites.
    pub site_id: Option<Uuid>,
}

/// An organization's network map (`discovery:read` there): its discovered
/// devices that aren't ignored, the links between them seen in the last 30
/// days, and a node for each MAC a switch reported that no device has yet.
#[utoipa::path(get, path = "/api/v1/discovery/topology", tag = "discovery", params(TopologyParams),
    responses((status = 200, body = Topology), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn discovery_topology(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<TopologyParams>,
) -> ApiResult<Json<Topology>> {
    require_module_at(&state, MODULE, params.org_id).await?;
    authed
        .require_at(&state, permissions::DISCOVERY_READ, params.org_id)
        .await?;
    let scope = authed.scope(&state).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            topology::map(tx, params.org_id, params.site_id).await
        })
        .await?,
    ))
}

/// Lets discovery relate a pair again (`asset:write` where the block
/// belongs): someone deleted the relationship it made, so it was left out
/// of the CMDB. The relationship comes back at once if the link is still
/// seen.
#[utoipa::path(delete, path = "/api/v1/discovery/topology/blocks/{id}", tag = "discovery", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn allow_discovery_relationship(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = owner(&state, "cmdb_relationship_blocks", id).await?;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::ASSET_WRITE, org)
        .await?;
    let scope = authed.scope(&state).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        let org = huxley_cmdb::relationships::unblock(tx, &ctx, id).await?;
        topology::mirror(tx, &ctx, org, None).await?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
