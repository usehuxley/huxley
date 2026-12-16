//! The vendors directory (ADR-132), there while the inventory or grc
//! module is on.
//!
//! - `vendor:read` sees vendors: at a provider, its directory; at a client,
//!   the vendors it uses (row-level security).
//! - `vendor:manage` at the vendor's provider keeps it and marks which
//!   clients use it.
//!
//! Purchase orders (`purchasing_routes`) and vendor risk assessments
//! (`grc_vendor_routes`) point at directory vendors.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_inventory::vendors::{self, Vendor, VendorClient, VendorFilter, VendorInput};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::purchasing_routes::scoped;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/vendors", get(list_vendors).post(create_vendor))
        .route(
            "/vendors/{id}",
            get(get_vendor).put(update_vendor).delete(delete_vendor),
        )
        .route(
            "/vendors/{id}/clients",
            get(list_vendor_clients).post(add_vendor_client),
        )
        .route(
            "/vendors/{id}/clients/{org_id}",
            delete(remove_vendor_client),
        )
}

/// The directory is there while purchasing (inventory) or vendor risk
/// (grc) is.
async fn module_on(state: &AppState) -> ApiResult<()> {
    match require_module(state, huxley_inventory::MODULE).await {
        Ok(()) => Ok(()),
        Err(_) => require_module(state, huxley_grc::MODULE).await,
    }
}

async fn module_on_at(state: &AppState, org: Uuid) -> ApiResult<()> {
    match require_module_at(state, huxley_inventory::MODULE, org).await {
        Ok(()) => Ok(()),
        Err(_) => require_module_at(state, huxley_grc::MODULE, org).await,
    }
}

/// Where the caller reads vendors from (row-level security does the rest).
async fn reading(state: &AppState, authed: &Authed) -> ApiResult<OrgScope> {
    module_on(state).await?;
    authed
        .permission_scope(state, permissions::VENDOR_READ, None)
        .await
}

/// The vendor (if the caller can read it), checking `vendor:manage` at its
/// provider; returns the caller's scope to change it in.
async fn managing(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    let read = reading(state, authed).await?;
    let org = scoped(state, &read, async |tx| vendors::org_of(tx, id).await)
        .await?
        .ok_or_else(ApiError::not_found)?;
    module_on_at(state, org).await?;
    authed
        .require_at(state, permissions::VENDOR_MANAGE, org)
        .await?;
    authed.scope(state).await
}

/// Vendors you can see, by name.
#[utoipa::path(get, path = "/api/v1/vendors", operation_id = "list_vendors", tag = "vendors",
    params(VendorFilter), responses((status = 200, body = Vec<Vendor>)))]
pub async fn list_vendors(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<VendorFilter>,
) -> ApiResult<Json<Vec<Vendor>>> {
    let scope = reading(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| vendors::list(tx, &filter).await).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateVendorRequest {
    /// The provider organization whose directory it joins.
    pub org_id: Uuid,
    pub vendor: VendorInput,
}

#[utoipa::path(post, path = "/api/v1/vendors", operation_id = "create_vendor", tag = "vendors",
    request_body = CreateVendorRequest,
    responses((status = 201, body = Vendor), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateVendorRequest>,
) -> ApiResult<(StatusCode, Json<Vendor>)> {
    module_on_at(&state, body.org_id).await?;
    authed
        .require_at(&state, permissions::VENDOR_MANAGE, body.org_id)
        .await?;
    let scope = authed.scope(&state).await?;
    let ctx = authed.user.ctx.clone();
    let v = scoped(&state, &scope, async |tx| {
        vendors::create(tx, &ctx, body.org_id, &body.vendor).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(v)))
}

#[utoipa::path(get, path = "/api/v1/vendors/{id}", operation_id = "get_vendor", tag = "vendors",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vendor)))]
pub async fn get_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vendor>> {
    let scope = reading(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| vendors::get(tx, id).await).await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/vendors/{id}", operation_id = "update_vendor", tag = "vendors",
    params(("id" = Uuid, Path)), request_body = VendorInput, responses((status = 200, body = Vendor)))]
pub async fn update_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<VendorInput>,
) -> ApiResult<Json<Vendor>> {
    let scope = managing(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            vendors::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Removes a vendor with no purchase orders or risk assessments; turn
/// others off instead.
#[utoipa::path(delete, path = "/api/v1/vendors/{id}", operation_id = "delete_vendor", tag = "vendors",
    params(("id" = Uuid, Path)),
    responses((status = 204), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    managing(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    // Orders and assessments anywhere count, not just the ones the
    // caller sees.
    scoped(&state, &OrgScope::System, async |tx| {
        vendors::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The clients using a vendor (that you can see).
#[utoipa::path(get, path = "/api/v1/vendors/{id}/clients", operation_id = "list_vendor_clients", tag = "vendors",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<VendorClient>)))]
pub async fn list_vendor_clients(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<VendorClient>>> {
    let scope = reading(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            vendors::get(&mut *tx, id).await?;
            vendors::clients(tx, id).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddVendorClient {
    /// A client below the vendor's provider.
    pub org_id: Uuid,
}

/// Marks a client as using the vendor. Returns the vendor's clients.
#[utoipa::path(post, path = "/api/v1/vendors/{id}/clients", operation_id = "add_vendor_client", tag = "vendors",
    params(("id" = Uuid, Path)), request_body = AddVendorClient,
    responses((status = 200, body = Vec<VendorClient>), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_vendor_client(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AddVendorClient>,
) -> ApiResult<Json<Vec<VendorClient>>> {
    let scope = managing(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            vendors::add_client(tx, &ctx, id, body.org_id).await
        })
        .await?,
    ))
}

/// No longer marks a client as using the vendor; refused while the client
/// has a risk assessment of it or purchase orders to it.
#[utoipa::path(delete, path = "/api/v1/vendors/{id}/clients/{org_id}", operation_id = "remove_vendor_client", tag = "vendors",
    params(("id" = Uuid, Path), ("org_id" = Uuid, Path)),
    responses((status = 204), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove_vendor_client(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, org_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    managing(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    // Assessments and orders the caller can't see still count.
    scoped(&state, &OrgScope::System, async |tx| {
        vendors::remove_client(tx, &ctx, id, org_id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
