//! The `cmdb` module's API (design doc §8.5): assets, their types and
//! relationships, and impact analysis.
//!
//! - `asset:read` at an organization: its assets, relationships and impact.
//! - `asset:write`: add, change, relate and delete them.
//! - `cmdb:configure` (instance-wide): keep asset types and their fields.
//! - Labels (sc-136): `asset:read` to print an asset's tag label,
//!   `asset:write` to give it a generated tag.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_cmdb::assets::{self, Asset, AssetInput, Filter};
use huxley_cmdb::labels::{self, CodeKind, LabelFormat};
use huxley_cmdb::mappings::{self, Mapping, MappingInput, SyncResult};
use huxley_cmdb::relationships::{self, DependencyMap, Impacted, Relationship, RelationshipInput};
use huxley_cmdb::tickets::{self, AssetTicket, TicketAsset};
use huxley_cmdb::types::{self, AssetType, AssetTypeInput};
use huxley_cmdb::warranties::{self, Warranty, WarrantyInput};
use huxley_cmdb::{CmdbError, MODULE};
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/asset-types",
            get(list_asset_types).post(create_asset_type),
        )
        .route(
            "/asset-types/{id}",
            put(update_asset_type).delete(archive_asset_type),
        )
        .route("/assets", get(list_assets).post(create_asset))
        .route(
            "/assets/{id}",
            get(get_asset).put(update_asset).delete(delete_asset),
        )
        .route("/assets/{id}/relationships", post(relate_asset))
        .route("/assets/{id}/impact", get(asset_impact))
        .route("/asset-relationships/{id}", delete(unrelate_asset))
        .route("/assets/{id}/map", get(asset_map))
        .route(
            "/asset-mappings",
            get(list_asset_mappings).post(create_asset_mapping),
        )
        .route(
            "/asset-mappings/{id}",
            put(update_asset_mapping).delete(delete_asset_mapping),
        )
        .route("/asset-mappings/{id}/run", post(run_asset_mapping))
        .route(
            "/assets/{id}/warranties",
            get(list_warranties).post(add_warranty),
        )
        .route(
            "/asset-warranties/{id}",
            put(update_warranty).delete(delete_warranty),
        )
        .route("/assets/{id}/tickets", get(asset_tickets))
        .route("/assets/{id}/tag", post(assign_asset_tag))
        .route("/asset-labels", post(asset_labels))
        .route("/asset-labels/formats", get(list_asset_label_formats))
        .route(
            "/tickets/{ticket_id}/assets",
            get(ticket_assets).post(link_ticket_asset),
        )
        .route(
            "/tickets/{ticket_id}/assets/{asset_id}",
            delete(unlink_ticket_asset),
        )
}

fn map(e: CmdbError) -> ApiError {
    match e {
        CmdbError::NotFound => ApiError::not_found(),
        CmdbError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        CmdbError::VersionConflict => ApiError::conflict(
            "It was changed by someone else since you loaded it. Reload and try again.",
        ),
        CmdbError::Db(e) => ApiError::internal(&e),
        CmdbError::Sqlx(e) => ApiError::internal(&e),
    }
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, CmdbError>,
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

/// The module is on at `org_id` and the caller holds `permission` there:
/// the scope to work in.
async fn allow(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    org_id: Uuid,
) -> ApiResult<OrgScope> {
    require_module_at(state, MODULE, org_id).await?;
    authed.require_at(state, permission, org_id).await?;
    authed.scope(state).await
}

async fn asset_access(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<OrgScope> {
    let org = owner(state, "assets", id).await?;
    allow(state, authed, permission, org).await
}

/// Whether the caller holds `permission` at `org_id`.
async fn can_at(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    org_id: Uuid,
) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let path = huxley_authz::org_path(&mut tx, org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(authed.principal.can_at_path(permission, &path))
}

// ---- Types ----

async fn configurer(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    authed.require_instance(permissions::CMDB_CONFIGURE)
}

/// Asset types and their fields (anyone who may read assets somewhere).
#[utoipa::path(get, path = "/api/v1/asset-types", tag = "cmdb",
    responses((status = 200, body = Vec<AssetType>)))]
pub async fn list_asset_types(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<AssetType>>> {
    require_module(&state, MODULE).await?;
    if !authed
        .principal
        .granted_anywhere()
        .contains(&permissions::ASSET_READ)
    {
        return Err(ApiError::forbidden());
    }
    Ok(Json(scoped(&state, &OrgScope::System, types::list).await?))
}

/// Adds an asset type (`cmdb:configure`).
#[utoipa::path(post, path = "/api/v1/asset-types", tag = "cmdb", request_body = AssetTypeInput,
    responses((status = 201, body = AssetType), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_asset_type(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<AssetTypeInput>,
) -> ApiResult<(StatusCode, Json<AssetType>)> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let t = scoped(&state, &OrgScope::System, async |tx| {
        types::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

/// Changes an asset type's name, fields and position (`cmdb:configure`);
/// send back the `version` you read.
#[utoipa::path(put, path = "/api/v1/asset-types/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    request_body = AssetTypeInput,
    responses((status = 200, body = AssetType), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_asset_type(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AssetTypeInput>,
) -> ApiResult<Json<AssetType>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            types::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Archives a custom asset type: no new assets of it (`cmdb:configure`).
#[utoipa::path(delete, path = "/api/v1/asset-types/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn archive_asset_type(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        types::archive(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Assets ----

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct AssetParams {
    /// Words in the name, serial number, hostname, model or manufacturer.
    pub q: Option<String>,
    pub org_id: Option<Uuid>,
    pub type_id: Option<Uuid>,
    pub status: Option<String>,
    /// Leave out retired and disposed assets.
    #[serde(default)]
    pub in_use: bool,
    /// Only assets whose warranty ends within this many days (or has ended).
    pub warranty_within_days: Option<i32>,
    /// What to order by instead of the name, `-` first for descending: `name`,
    /// `assetTag`, `typeName`, `orgName`, `status`, `serialNumber`,
    /// `contactName`, `warrantyEndsOn` or `updatedAt`.
    pub sort: Option<String>,
    /// Default 100, at most 500.
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AssetPage {
    pub items: Vec<Asset>,
    pub total: i64,
}

/// Assets you can see, by name.
#[utoipa::path(get, path = "/api/v1/assets", tag = "cmdb", params(AssetParams),
    responses((status = 200, body = AssetPage)))]
pub async fn list_assets(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<AssetParams>,
) -> ApiResult<Json<AssetPage>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ASSET_READ, MODULE)
        .await?;
    let filter = Filter {
        q: params.q,
        org_id: params.org_id,
        type_id: params.type_id,
        status: params.status,
        in_use: params.in_use,
        warranty_within_days: params.warranty_within_days,
        sort: params.sort,
        limit: params.limit.unwrap_or(100),
        offset: params.offset.unwrap_or(0),
    };
    let (items, total) = scoped(&state, &scope, async |tx| assets::list(tx, &filter).await).await?;
    Ok(Json(AssetPage { items, total }))
}

/// An asset with its relationships, and whether you may change it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AssetView {
    #[serde(flatten)]
    pub asset: Asset,
    pub relationships: Vec<Relationship>,
    pub can_write: bool,
}

async fn view(
    state: &AppState,
    authed: &Authed,
    scope: &OrgScope,
    asset: Asset,
) -> ApiResult<AssetView> {
    let id = asset.id;
    let relationships = scoped(state, scope, async |tx| {
        relationships::for_asset(tx, id).await
    })
    .await?;
    let can_write = can_at(state, authed, permissions::ASSET_WRITE, asset.org_id).await?;
    Ok(AssetView {
        asset,
        relationships,
        can_write,
    })
}

/// Adds an asset at an organization (`asset:write` there).
#[utoipa::path(post, path = "/api/v1/assets", tag = "cmdb", request_body = AssetInput,
    responses((status = 201, body = AssetView), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_asset(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<AssetInput>,
) -> ApiResult<(StatusCode, Json<AssetView>)> {
    let org = body.org_id.ok_or_else(|| {
        ApiError::validation().with_field_error("/orgId", "which organization it belongs to")
    })?;
    let scope = allow(&state, &authed, permissions::ASSET_WRITE, org).await?;
    let ctx = authed.user.ctx.clone();
    let asset = scoped(&state, &scope, async |tx| {
        assets::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(view(&state, &authed, &scope, asset).await?),
    ))
}

/// An asset, with its relationships.
#[utoipa::path(get, path = "/api/v1/assets/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 200, body = AssetView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_asset(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AssetView>> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_READ).await?;
    let asset = scoped(&state, &scope, async |tx| assets::get(tx, id).await).await?;
    Ok(Json(view(&state, &authed, &scope, asset).await?))
}

/// Replaces an asset's fields (send them all, with the `version` you read).
#[utoipa::path(put, path = "/api/v1/assets/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    request_body = AssetInput,
    responses((status = 200, body = AssetView), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_asset(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AssetInput>,
) -> ApiResult<Json<AssetView>> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let asset = scoped(&state, &scope, async |tx| {
        assets::update(tx, &ctx, id, &body).await
    })
    .await?;
    Ok(Json(view(&state, &authed, &scope, asset).await?))
}

/// Deletes an asset and its relationships (for mistakes; retire it to
/// keep its history).
#[utoipa::path(delete, path = "/api/v1/assets/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 204)))]
pub async fn delete_asset(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        assets::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Relates this asset to another: this one `kind` it (`asset:write` here,
/// `asset:read` where the other is). Relating them again is fine.
#[utoipa::path(post, path = "/api/v1/assets/{id}/relationships", tag = "cmdb", params(("id" = Uuid, Path)),
    request_body = RelationshipInput,
    responses((status = 204), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn relate_asset(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RelationshipInput>,
) -> ApiResult<StatusCode> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_WRITE).await?;
    asset_access(&state, &authed, body.to_id, permissions::ASSET_READ).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        relationships::add(tx, &ctx, id, &body).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes a relationship (`asset:write` where it belongs).
#[utoipa::path(delete, path = "/api/v1/asset-relationships/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn unrelate_asset(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = owner(&state, "cmdb_relationships", id).await?;
    let scope = allow(&state, &authed, permissions::ASSET_WRITE, org).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        relationships::remove(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct ImpactParams {
    /// How many steps to follow (default 10, at most 20).
    pub depth: Option<i32>,
}

/// What breaks if this asset goes down: what (transitively) runs on it,
/// depends on it, is licensed by it, or is hosted by it, nearest first.
#[utoipa::path(get, path = "/api/v1/assets/{id}/impact", tag = "cmdb", params(("id" = Uuid, Path), ImpactParams),
    responses((status = 200, body = Vec<Impacted>)))]
pub async fn asset_impact(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<ImpactParams>,
) -> ApiResult<Json<Vec<Impacted>>> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_READ).await?;
    let depth = params.depth.unwrap_or(10);
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            relationships::impact(tx, id, depth).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct MapParams {
    /// How many relationships out to show (default 2, at most 4).
    pub depth: Option<i32>,
}

/// The assets around this one, either way, and the relationships between
/// them: its dependency map (at most 150 assets).
#[utoipa::path(get, path = "/api/v1/assets/{id}/map", tag = "cmdb", params(("id" = Uuid, Path), MapParams),
    responses((status = 200, body = DependencyMap)))]
pub async fn asset_map(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<MapParams>,
) -> ApiResult<Json<DependencyMap>> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_READ).await?;
    let depth = params.depth.unwrap_or(2);
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            relationships::map(tx, id, depth).await
        })
        .await?,
    ))
}

/// Whether the service desk is on, and the caller may read tickets.
async fn desk_readable(state: &AppState, authed: &Authed) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let on = huxley_modules::is_active(&mut tx, huxley_servicedesk::MODULE)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(on
        && authed
            .principal
            .granted_anywhere()
            .contains(&permissions::TICKET_READ))
}

/// The tickets an asset is linked to that you can see, newest first.
#[utoipa::path(get, path = "/api/v1/assets/{id}/tickets", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<AssetTicket>)))]
pub async fn asset_tickets(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<AssetTicket>>> {
    asset_access(&state, &authed, id, permissions::ASSET_READ).await?;
    if !desk_readable(&state, &authed).await? {
        return Ok(Json(Vec::new()));
    }
    let scope = authed
        .module_scope(&state, permissions::TICKET_READ, huxley_servicedesk::MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| tickets::for_asset(tx, id).await).await?,
    ))
}

/// A ticket's organization, checked: assets and the service desk are on
/// there, and the caller holds `permission` on the ticket.
async fn ticket_org(
    state: &AppState,
    authed: &Authed,
    ticket: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    require_module(state, MODULE).await?;
    let org = owner(state, "sd_tickets", ticket).await?;
    require_module_at(state, huxley_servicedesk::MODULE, org).await?;
    authed.require_at(state, permission, org).await?;
    Ok(org)
}

/// The assets on a ticket.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TicketAssets {
    /// Assets linked to it.
    pub linked: Vec<TicketAsset>,
    /// The requester's assets in use, not yet linked: the likely ones.
    pub requester_assets: Vec<TicketAsset>,
    /// You may link and unlink assets (`ticket:write` on the ticket).
    pub can_link: bool,
}

/// The assets linked to a ticket, and its requester's other assets
/// (`ticket:read` on the ticket; what you may read of assets).
#[utoipa::path(get, path = "/api/v1/tickets/{ticket_id}/assets", tag = "cmdb", params(("ticket_id" = Uuid, Path)),
    responses((status = 200, body = TicketAssets), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn ticket_assets(
    State(state): State<AppState>,
    authed: Authed,
    Path(ticket_id): Path<Uuid>,
) -> ApiResult<Json<TicketAssets>> {
    let org = ticket_org(&state, &authed, ticket_id, permissions::TICKET_READ).await?;
    let can_link = can_at(&state, &authed, permissions::TICKET_WRITE, org).await?;
    if !authed
        .principal
        .granted_anywhere()
        .contains(&permissions::ASSET_READ)
    {
        return Ok(Json(TicketAssets {
            linked: Vec::new(),
            requester_assets: Vec::new(),
            can_link: false,
        }));
    }
    let scope = authed
        .module_scope(&state, permissions::ASSET_READ, MODULE)
        .await?;
    let (linked, requester_assets) = scoped(&state, &scope, async |tx| {
        Ok((
            tickets::for_ticket(tx, ticket_id).await?,
            tickets::requester_assets(tx, ticket_id).await?,
        ))
    })
    .await?;
    Ok(Json(TicketAssets {
        linked,
        requester_assets,
        can_link,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkTicketAsset {
    pub asset_id: Uuid,
}

/// Links an asset to a ticket (`ticket:write` on the ticket, `asset:read`
/// where the asset is). It must be the ticket's client's, or the MSP's.
#[utoipa::path(post, path = "/api/v1/tickets/{ticket_id}/assets", tag = "cmdb", params(("ticket_id" = Uuid, Path)),
    request_body = LinkTicketAsset,
    responses((status = 204), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn link_ticket_asset(
    State(state): State<AppState>,
    authed: Authed,
    Path(ticket_id): Path<Uuid>,
    Json(body): Json<LinkTicketAsset>,
) -> ApiResult<StatusCode> {
    ticket_org(&state, &authed, ticket_id, permissions::TICKET_WRITE).await?;
    asset_access(&state, &authed, body.asset_id, permissions::ASSET_READ).await?;
    let scope = authed.scope(&state).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        tickets::link(tx, &ctx, body.asset_id, ticket_id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes an asset from a ticket (`ticket:write` on the ticket).
#[utoipa::path(delete, path = "/api/v1/tickets/{ticket_id}/assets/{asset_id}", tag = "cmdb",
    params(("ticket_id" = Uuid, Path), ("asset_id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn unlink_ticket_asset(
    State(state): State<AppState>,
    authed: Authed,
    Path((ticket_id, asset_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    ticket_org(&state, &authed, ticket_id, permissions::TICKET_WRITE).await?;
    let scope = authed.scope(&state).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        tickets::unlink(tx, &ctx, asset_id, ticket_id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Mappings ----

/// Dataset → asset mapping rules (`cmdb:configure`).
#[utoipa::path(get, path = "/api/v1/asset-mappings", tag = "cmdb",
    responses((status = 200, body = Vec<Mapping>)))]
pub async fn list_asset_mappings(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Mapping>>> {
    configurer(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, mappings::list).await?,
    ))
}

/// Adds a mapping rule: a dataset's rows become assets (`cmdb:configure`).
#[utoipa::path(post, path = "/api/v1/asset-mappings", tag = "cmdb", request_body = MappingInput,
    responses((status = 201, body = Mapping), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_asset_mapping(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<MappingInput>,
) -> ApiResult<(StatusCode, Json<Mapping>)> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let m = scoped(&state, &OrgScope::System, async |tx| {
        mappings::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(m)))
}

/// Changes a mapping rule (`cmdb:configure`); send back the `version` you read.
#[utoipa::path(put, path = "/api/v1/asset-mappings/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    request_body = MappingInput,
    responses((status = 200, body = Mapping), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_asset_mapping(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<MappingInput>,
) -> ApiResult<Json<Mapping>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            mappings::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes a mapping rule; the assets it made stay (`cmdb:configure`).
#[utoipa::path(delete, path = "/api/v1/asset-mappings/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 204)))]
pub async fn delete_asset_mapping(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        mappings::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct RunParams {
    /// Only show what would happen; nothing is kept.
    #[serde(default)]
    pub preview: bool,
}

/// Runs a mapping rule over its dataset now, or previews it
/// (`cmdb:configure`).
#[utoipa::path(post, path = "/api/v1/asset-mappings/{id}/run", tag = "cmdb", params(("id" = Uuid, Path), RunParams),
    responses((status = 200, body = SyncResult)))]
pub async fn run_asset_mapping(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<RunParams>,
) -> ApiResult<Json<SyncResult>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let result = mappings::run(&mut tx, &ctx, id, params.preview)
        .await
        .map_err(map)?;
    if params.preview {
        tx.rollback().await.map_err(db_err)?;
    } else {
        let m = mappings::get(&mut tx, id).await.map_err(map)?;
        mappings::announce(&mut tx, &m, &result)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(db_err)?;
    }
    Ok(Json(result))
}

// ---- Warranties ----

/// An asset's warranties, latest ending first.
#[utoipa::path(get, path = "/api/v1/assets/{id}/warranties", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<Warranty>)))]
pub async fn list_warranties(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Warranty>>> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_READ).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            warranties::for_asset(tx, id).await
        })
        .await?,
    ))
}

/// Adds a warranty to an asset (`asset:write`).
#[utoipa::path(post, path = "/api/v1/assets/{id}/warranties", tag = "cmdb", params(("id" = Uuid, Path)),
    request_body = WarrantyInput,
    responses((status = 201, body = Warranty), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_warranty(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<WarrantyInput>,
) -> ApiResult<(StatusCode, Json<Warranty>)> {
    let scope = asset_access(&state, &authed, id, permissions::ASSET_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let w = scoped(&state, &scope, async |tx| {
        warranties::add(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(w)))
}

/// Changes a warranty (`asset:write`). A new end date re-arms its
/// expiry announcements.
#[utoipa::path(put, path = "/api/v1/asset-warranties/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    request_body = WarrantyInput,
    responses((status = 200, body = Warranty), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_warranty(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<WarrantyInput>,
) -> ApiResult<Json<Warranty>> {
    let org = owner(&state, "cmdb_warranties", id).await?;
    let scope = allow(&state, &authed, permissions::ASSET_WRITE, org).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            warranties::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Removes a warranty (`asset:write`).
#[utoipa::path(delete, path = "/api/v1/asset-warranties/{id}", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 204)))]
pub async fn delete_warranty(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = owner(&state, "cmdb_warranties", id).await?;
    let scope = allow(&state, &authed, permissions::ASSET_WRITE, org).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        warranties::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Tags and labels ----

/// The asset tag prefix (`numbering.asset_tag_prefix`) at an organization.
async fn tag_prefix(state: &AppState, org_id: Uuid) -> ApiResult<String> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let prefix =
        huxley_orgs::settings::value(&mut tx, org_id, huxley_orgs::settings::ASSET_TAG_PREFIX)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(prefix.unwrap_or_else(|| "ASSET".into()))
}

/// Gives the asset the next tag of its organization's sequence (e.g.
/// `ACME-00042`), unless it already has one (`asset:write`).
#[utoipa::path(post, path = "/api/v1/assets/{id}/tag", tag = "cmdb", params(("id" = Uuid, Path)),
    responses((status = 200, body = AssetView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn assign_asset_tag(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AssetView>> {
    let org = owner(&state, "assets", id).await?;
    let scope = allow(&state, &authed, permissions::ASSET_WRITE, org).await?;
    let prefix = tag_prefix(&state, org).await?;
    let ctx = authed.user.ctx.clone();
    let asset = scoped(&state, &scope, async |tx| {
        huxley_cmdb::tags::assign(tx, &ctx, id, &prefix).await
    })
    .await?;
    Ok(Json(view(&state, &authed, &scope, asset).await?))
}

/// The built-in label formats: sheets for an office printer, and single
/// labels for label printers.
#[utoipa::path(get, path = "/api/v1/asset-labels/formats", tag = "cmdb",
    responses((status = 200, body = Vec<LabelFormat>)))]
pub async fn list_asset_label_formats(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<LabelFormat>>> {
    require_module(&state, MODULE).await?;
    if !authed
        .principal
        .granted_anywhere()
        .contains(&permissions::ASSET_READ)
    {
        return Err(ApiError::forbidden());
    }
    Ok(Json(labels::FORMATS.to_vec()))
}

/// Whose logo goes on the labels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AssetLabelLogo)]
pub enum LabelLogo {
    #[default]
    None,
    /// The provider's (the MSP's branding logo).
    Provider,
    /// The asset's organization's branding logo (the provider's if it has
    /// none of its own).
    Client,
}

/// A line on the label under the tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AssetLabelField)]
pub enum LabelField {
    Name,
    Client,
    Serial,
}

/// What to print.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetLabelsRequest {
    /// The assets, one label each, in this order (at most 1,000).
    pub asset_ids: Vec<Uuid>,
    /// A format's key, from `/api/v1/asset-labels/formats`.
    pub format: String,
    /// `qr` (the asset's page; the default), `code128` (its tag) or `none`.
    #[serde(default = "default_code")]
    pub code: CodeKind,
    #[serde(default)]
    pub logo: LabelLogo,
    /// The lines under the tag, in order.
    #[serde(default)]
    pub fields: Vec<LabelField>,
    /// On a sheet, the position to start at (1, the top left, by default),
    /// to use up a part-used sheet.
    #[serde(default)]
    pub start: Option<u32>,
    /// Give assets without a tag the next one of their organization's
    /// sequence first (`asset:write` there).
    #[serde(default)]
    pub generate_tags: bool,
}

fn default_code() -> CodeKind {
    CodeKind::Qr
}

/// The nearest provider organization at or above `org_id`.
async fn provider_of(tx: &mut sqlx::PgConnection, org_id: Uuid) -> ApiResult<Uuid> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT p.id FROM organizations o JOIN organizations p ON p.path @> o.path \
          WHERE o.id = $1 AND p.kind = 'provider' ORDER BY nlevel(p.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(tx)
    .await
    .map_err(db_err)?;
    Ok(found.unwrap_or(org_id))
}

/// Each organization's logo (`branding.logo`, its provider's or its own),
/// decoded once: the images, and which one each organization uses.
async fn label_logos(
    state: &AppState,
    orgs: &[Uuid],
    whose: LabelLogo,
) -> ApiResult<(Vec<Option<labels::Image>>, HashMap<Uuid, Option<usize>>)> {
    let mut logos: Vec<Option<labels::Image>> = Vec::new();
    let mut logo_at: HashMap<Uuid, Option<usize>> = HashMap::new();
    if whose == LabelLogo::None {
        return Ok((logos, logo_at));
    }
    let mut by_url: HashMap<String, usize> = HashMap::new();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    for org in orgs {
        let from = match whose {
            LabelLogo::Provider => provider_of(&mut tx, *org).await?,
            _ => *org,
        };
        let url = huxley_orgs::settings::value(&mut tx, from, huxley_orgs::settings::BRAND_LOGO)
            .await
            .map_err(db_err)?;
        let index = url.map(|url| {
            *by_url.entry(url).or_insert_with_key(|url| {
                logos.push(labels::decode_logo(url));
                logos.len() - 1
            })
        });
        logo_at.insert(*org, index);
    }
    tx.commit().await.map_err(db_err)?;
    Ok((logos, logo_at))
}

/// Asset tag labels as a PDF: a sheet for an office printer, or a page a
/// label for a label printer. Needs `asset:read` where each asset is, and
/// `asset:write` there to generate missing tags.
#[utoipa::path(post, path = "/api/v1/asset-labels", tag = "cmdb", request_body = AssetLabelsRequest,
    responses((status = 200, description = "The PDF", content_type = "application/pdf", body = Vec<u8>),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn asset_labels(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<AssetLabelsRequest>,
) -> ApiResult<Response> {
    require_module(&state, MODULE).await?;
    let format = labels::format(&body.format).ok_or_else(|| {
        ApiError::validation().with_field_error("/format", "there's no such label format")
    })?;
    if body.asset_ids.is_empty() || body.asset_ids.len() > labels::MAX_LABELS {
        return Err(ApiError::validation().with_field_error(
            "/assetIds",
            format!("choose 1 to {} assets", labels::MAX_LABELS),
        ));
    }
    let start = body.start.unwrap_or(1) as usize;
    if start < 1 || start > format.per_page() {
        return Err(ApiError::validation().with_field_error(
            "/start",
            format!("a position from 1 to {}", format.per_page()),
        ));
    }
    // Where each asset is; the caller may read (and tag) there.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let owners: Vec<(Uuid, Uuid, bool)> =
        sqlx::query_as("SELECT id, org_id, asset_tag = '' FROM assets WHERE id = ANY($1)")
            .bind(&body.asset_ids)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let wanted: HashSet<Uuid> = body.asset_ids.iter().copied().collect();
    if owners.len() != wanted.len() {
        return Err(ApiError::not_found());
    }
    let mut orgs: Vec<Uuid> = owners.iter().map(|(_, org, _)| *org).collect();
    orgs.sort_unstable();
    orgs.dedup();
    let mut scope = None;
    for org in &orgs {
        scope = Some(allow(&state, &authed, permissions::ASSET_READ, *org).await?);
    }
    let scope = scope.ok_or_else(ApiError::not_found)?;
    if body.generate_tags {
        let mut prefixes: HashMap<Uuid, String> = HashMap::new();
        for (_, org, untagged) in &owners {
            if *untagged && !prefixes.contains_key(org) {
                authed
                    .require_at(&state, permissions::ASSET_WRITE, *org)
                    .await?;
                prefixes.insert(*org, tag_prefix(&state, *org).await?);
            }
        }
        // In the order asked for, so the numbers follow the labels.
        let untagged: Vec<(Uuid, Uuid)> = body
            .asset_ids
            .iter()
            .filter_map(|id| owners.iter().find(|(o, _, u)| o == id && *u))
            .map(|(id, org, _)| (*id, *org))
            .collect();
        if !untagged.is_empty() {
            let ctx = authed.user.ctx.clone();
            scoped(&state, &scope, async |tx| {
                for (id, org) in &untagged {
                    huxley_cmdb::tags::assign(tx, &ctx, *id, &prefixes[org]).await?;
                }
                Ok(())
            })
            .await?;
        }
    }
    let ids = body.asset_ids.clone();
    let assets = scoped(&state, &scope, async |tx| assets::get_many(tx, &ids).await).await?;
    let (logos, logo_at) = label_logos(&state, &orgs, body.logo).await?;

    let origin = state
        .auth
        .public_url()
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_owned();
    let items = label_items(&origin, &assets, &body.fields, &logo_at);
    let bytes = labels::render(format, &items, body.code, start, &logos);
    // One tagged asset: its tag, in characters safe in a header.
    let name: String = match assets.as_slice() {
        [one] if !one.asset_tag.is_empty() => one
            .asset_tag
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect(),
        _ => "asset-tags".to_owned(),
    };
    Response::builder()
        .header(axum::http::header::CONTENT_TYPE, "application/pdf")
        .header(
            axum::http::header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}.pdf\""),
        )
        .body(axum::body::Body::from(bytes))
        .map_err(|e| ApiError::internal(&e))
}

/// Each asset's label: its tag, the fields asked for, its page for the QR
/// code, and its organization's logo.
fn label_items(
    origin: &str,
    assets: &[Asset],
    fields: &[LabelField],
    logo_at: &HashMap<Uuid, Option<usize>>,
) -> Vec<labels::Label> {
    assets
        .iter()
        .map(|a| labels::Label {
            tag: a.asset_tag.clone(),
            lines: fields
                .iter()
                .map(|f| match f {
                    LabelField::Name => a.name.clone(),
                    LabelField::Client => a.org_name.clone(),
                    LabelField::Serial if a.serial_number.is_empty() => String::new(),
                    LabelField::Serial => format!("S/N {}", a.serial_number),
                })
                .collect(),
            link: format!("{origin}/assets/{}", a.id),
            logo: logo_at.get(&a.org_id).copied().flatten(),
        })
        .collect()
}
