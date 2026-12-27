//! Purchasing (ADR-068): purchase orders, part of the inventory module.
//! Orders go to vendors in the vendors directory (`vendor_routes`,
//! ADR-132).
//!
//! - `procurement:read` at an organization: its orders.
//! - `procurement:write`: draft, submit, send, cancel and
//!   close orders, and receive deliveries (which also needs nothing more in
//!   inventory: receiving is how stock arrives).
//! - `procurement:approve`: approve or send back orders over the
//!   threshold, and set it.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_inventory::orders::{
    self, Filter, OnOrder, OnOrderFilter, Order, OrderInput, Receipt, ReceiptInput, Step,
    StepInput, Suggestion,
};
use huxley_inventory::{InventoryError, MODULE};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use serde_json::Value;

use crate::authz::Authed;
use crate::costs::{CostView, costed_purchase};
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().nest(
        "/purchase-orders",
        Router::new()
            .route("/", get(list_orders).post(create_order))
            .route("/suggestions", get(reorder_suggestions))
            .route("/on-order", get(lines_on_order))
            .route("/reorder", post(draft_reorders))
            .route("/settings", get(get_settings).put(put_settings))
            .route(
                "/{id}",
                get(get_order).put(update_order).delete(delete_order),
            )
            .route("/{id}/step", post(step_order))
            .route("/{id}/receive", post(receive_order))
            .route("/{id}/receipts", get(order_receipts))
            .route("/{id}/pdf", get(order_pdf)),
    )
}

pub(crate) fn map(e: InventoryError) -> ApiError {
    match e {
        InventoryError::NotFound => ApiError::not_found(),
        InventoryError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        InventoryError::Conflict(message) => ApiError::conflict(message),
        InventoryError::Db(e) => ApiError::internal(&e),
        InventoryError::Sqlx(e) => ApiError::internal(&e),
    }
}

pub(crate) async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, InventoryError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(value)
}

async fn access_at(
    state: &AppState,
    authed: &Authed,
    org: Uuid,
    permission: &str,
) -> ApiResult<OrgScope> {
    require_module_at(state, MODULE, org).await?;
    authed.require_at(state, permission, org).await?;
    authed.scope(state).await
}

async fn access(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    find: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<Option<Uuid>, InventoryError>,
) -> ApiResult<(Uuid, OrgScope)> {
    let org = scoped(state, &OrgScope::System, find)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok((org, access_at(state, authed, org, permission).await?))
}

async fn reading(state: &AppState, authed: &Authed) -> ApiResult<OrgScope> {
    require_module(state, MODULE).await?;
    authed
        .module_scope(state, permissions::PROCUREMENT_READ, MODULE)
        .await
}

// ---- orders ----

/// Purchase orders you can see (without lines), newest first.
#[utoipa::path(get, path = "/api/v1/purchase-orders", operation_id = "list_purchase_orders", tag = "purchasing",
    params(Filter), responses((status = 200, body = Vec<Order>)))]
pub async fn list_orders(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<Filter>,
) -> ApiResult<Json<Value>> {
    let scope = reading(&state, &authed).await?;
    let out = scoped(&state, &scope, async |tx| orders::list(tx, &filter).await).await?;
    costed_purchase(&state, &authed, &out).await
}

/// What's on order for a ticket, project or sales order: lines bought for
/// it that are still to arrive, on orders you can see (no costs).
#[utoipa::path(get, path = "/api/v1/purchase-orders/on-order", operation_id = "purchase_order_lines_on_order",
    tag = "purchasing", params(OnOrderFilter), responses((status = 200, body = Vec<OnOrder>)))]
pub async fn lines_on_order(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<OnOrderFilter>,
) -> ApiResult<Json<Vec<OnOrder>>> {
    let scope = reading(&state, &authed).await?;
    let out = scoped(&state, &scope, async |tx| {
        orders::on_order(tx, &filter).await
    })
    .await?;
    Ok(Json(out))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateOrderRequest {
    /// The organization buying (usually the provider).
    pub org_id: Uuid,
    pub order: OrderInput,
}

/// A purchase order's lines are costs: writing them needs `cost:read` too.
async fn costs_needed(state: &AppState, authed: &Authed, org: Uuid) -> ApiResult<()> {
    if CostView::load(state, authed).await?.sees(org) {
        Ok(())
    } else {
        Err(ApiError::forbidden()
            .with_detail("Purchase order lines carry costs: writing them needs cost:read too."))
    }
}

/// Drafts a purchase order.
#[utoipa::path(post, path = "/api/v1/purchase-orders", operation_id = "create_purchase_order", tag = "purchasing",
    request_body = CreateOrderRequest,
    responses((status = 201, body = Order), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_order(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateOrderRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let scope = access_at(&state, &authed, body.org_id, permissions::PROCUREMENT_WRITE).await?;
    costs_needed(&state, &authed, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let o = scoped(&state, &scope, async |tx| {
        orders::create(tx, &ctx, body.org_id, &body.order).await
    })
    .await?;
    Ok((
        StatusCode::CREATED,
        costed_purchase(&state, &authed, &o).await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/purchase-orders/{id}", operation_id = "get_purchase_order", tag = "purchasing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Order)))]
pub async fn get_order(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let (_, scope) = access(&state, &authed, permissions::PROCUREMENT_READ, async |tx| {
        orders::org_of(tx, id).await
    })
    .await?;
    let out = scoped(&state, &scope, async |tx| orders::get(tx, id).await).await?;
    costed_purchase(&state, &authed, &out).await
}

/// Changes a draft (send the version you read).
#[utoipa::path(put, path = "/api/v1/purchase-orders/{id}", operation_id = "update_purchase_order", tag = "purchasing",
    params(("id" = Uuid, Path)), request_body = OrderInput,
    responses((status = 200, body = Order), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_order(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<OrderInput>,
) -> ApiResult<Json<Value>> {
    let (org, scope) = access(
        &state,
        &authed,
        permissions::PROCUREMENT_WRITE,
        async |tx| orders::org_of(tx, id).await,
    )
    .await?;
    costs_needed(&state, &authed, org).await?;
    let ctx = authed.user.ctx.clone();
    let out = scoped(&state, &scope, async |tx| {
        orders::update(tx, &ctx, id, &body).await
    })
    .await?;
    costed_purchase(&state, &authed, &out).await
}

#[utoipa::path(delete, path = "/api/v1/purchase-orders/{id}", operation_id = "delete_purchase_order",
    tag = "purchasing", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_order(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let (_, scope) = access(
        &state,
        &authed,
        permissions::PROCUREMENT_WRITE,
        async |tx| orders::org_of(tx, id).await,
    )
    .await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        orders::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes an order a step along: submit, approve, reject, order, cancel or
/// close. Approving and rejecting take `procurement:approve`; while the
/// Purchase approvals workflow asks for an approval of the order, they
/// decide that approval (for its approvers) and the workflow applies it,
/// so the order is returned still submitted.
#[utoipa::path(post, path = "/api/v1/purchase-orders/{id}/step", operation_id = "step_purchase_order",
    tag = "purchasing", params(("id" = Uuid, Path)), request_body = StepInput,
    responses((status = 200, body = Order), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn step_order(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<StepInput>,
) -> ApiResult<Json<Value>> {
    let permission = match body.step {
        Step::Approve | Step::Reject => permissions::PROCUREMENT_APPROVE,
        _ => permissions::PROCUREMENT_WRITE,
    };
    let (_, scope) = access(&state, &authed, permission, async |tx| {
        orders::org_of(tx, id).await
    })
    .await?;
    if matches!(body.step, Step::Approve | Step::Reject)
        && crate::approval_routes::through_open_approval(
            &state,
            &authed,
            "purchaseOrderId",
            id,
            body.step == Step::Approve,
            body.comment.as_deref(),
        )
        .await?
    {
        let out = scoped(&state, &scope, async |tx| orders::get(tx, id).await).await?;
        return costed_purchase(&state, &authed, &out).await;
    }
    let ctx = authed.user.ctx.clone();
    let out = scoped(&state, &scope, async |tx| {
        orders::step(tx, &ctx, id, &body).await
    })
    .await?;
    if matches!(body.step, Step::Recall | Step::Cancel) {
        // Nobody needs to approve it now (sc-364).
        crate::approval_routes::withdraw(&state, "purchaseOrderId", id).await?;
    }
    costed_purchase(&state, &authed, &out).await
}

/// Takes in a delivery, in part or in full.
#[utoipa::path(post, path = "/api/v1/purchase-orders/{id}/receive", operation_id = "receive_purchase_order",
    tag = "purchasing", params(("id" = Uuid, Path)), request_body = ReceiptInput,
    responses((status = 200, body = Order), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn receive_order(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ReceiptInput>,
) -> ApiResult<Json<Value>> {
    let (_, scope) = access(
        &state,
        &authed,
        permissions::PROCUREMENT_WRITE,
        async |tx| orders::org_of(tx, id).await,
    )
    .await?;
    let ctx = authed.user.ctx.clone();
    let out = scoped(&state, &scope, async |tx| {
        orders::receive(tx, &ctx, id, &body).await
    })
    .await?;
    costed_purchase(&state, &authed, &out).await
}

#[utoipa::path(get, path = "/api/v1/purchase-orders/{id}/receipts", operation_id = "purchase_order_receipts",
    tag = "purchasing", params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Receipt>)))]
pub async fn order_receipts(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Receipt>>> {
    let (_, scope) = access(&state, &authed, permissions::PROCUREMENT_READ, async |tx| {
        orders::org_of(tx, id).await
    })
    .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| orders::receipts(tx, id).await).await?,
    ))
}

/// The order as a PDF, to send to the vendor.
#[utoipa::path(get, path = "/api/v1/purchase-orders/{id}/pdf", operation_id = "purchase_order_pdf",
    tag = "purchasing", params(("id" = Uuid, Path)),
    responses((status = 200, content_type = "application/pdf", body = Vec<u8>)))]
pub async fn order_pdf(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<axum::response::Response> {
    let data = report_record(&state, &authed, id).await?;
    crate::report_render::render_record(
        &state,
        huxley_reports::RecordKind::PurchaseOrder,
        data,
        crate::report_render::Downloader::Staff(&authed),
    )
    .await
}

/// A purchase order for a report (ADR-133), after checking
/// `procurement:read`.
pub(crate) async fn report_record(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
) -> ApiResult<crate::report_render::RecordData> {
    let (_, scope) = access(state, authed, permissions::PROCUREMENT_READ, async |tx| {
        orders::org_of(tx, id).await
    })
    .await?;
    let o = scoped(state, &scope, async |tx| orders::get(tx, id).await).await?;
    Ok(huxley_reports::records::purchase_order(&o))
}

// ---- reordering and settings ----

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct OrgParams {
    /// The buying organization.
    pub org_id: Uuid,
}

/// What's running low at the organization's locations, and what to order.
#[utoipa::path(get, path = "/api/v1/purchase-orders/suggestions", operation_id = "reorder_suggestions",
    tag = "purchasing", params(OrgParams), responses((status = 200, body = Vec<Suggestion>)))]
pub async fn reorder_suggestions(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<OrgParams>,
) -> ApiResult<Json<Vec<Suggestion>>> {
    // Catalog products may be an ancestor's: read in system scope after checking access.
    access_at(
        &state,
        &authed,
        params.org_id,
        permissions::PROCUREMENT_READ,
    )
    .await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            orders::suggestions(tx, params.org_id).await
        })
        .await?,
    ))
}

/// Drafts an order per vendor for what's running low (by its catalog
/// product's vendor), and lists what couldn't be ordered and why.
#[utoipa::path(post, path = "/api/v1/purchase-orders/reorder", operation_id = "draft_reorders",
    tag = "purchasing", request_body = OrgBody, responses((status = 200, body = orders::Reordered)))]
pub async fn draft_reorders(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<OrgBody>,
) -> ApiResult<Json<Value>> {
    access_at(&state, &authed, body.org_id, permissions::PROCUREMENT_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let out = scoped(&state, &OrgScope::System, async |tx| {
        orders::draft_reorders(tx, &ctx, body.org_id).await
    })
    .await?;
    let Json(orders) = costed_purchase(&state, &authed, &out.orders).await?;
    Ok(Json(
        serde_json::json!({ "orders": orders, "noVendor": out.no_vendor }),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgBody {
    pub org_id: Uuid,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PurchasingSettings {
    pub org_id: Uuid,
    /// Orders over this total need approval; none: never.
    #[schema(value_type = Option<String>)]
    pub approval_above: Option<String>,
    /// Whoever submitted an order may approve it too (default yes). Left out
    /// when saving: unchanged.
    #[serde(default)]
    pub submitter_may_approve: Option<bool>,
}

#[utoipa::path(get, path = "/api/v1/purchase-orders/settings", operation_id = "get_purchasing_settings",
    tag = "purchasing", params(OrgParams), responses((status = 200, body = PurchasingSettings)))]
pub async fn get_settings(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<OrgParams>,
) -> ApiResult<Json<PurchasingSettings>> {
    let scope = access_at(
        &state,
        &authed,
        params.org_id,
        permissions::PROCUREMENT_READ,
    )
    .await?;
    let (above, self_approval) = scoped(&state, &scope, async |tx| {
        let above = orders::approval_above(tx, params.org_id).await?;
        Ok::<_, InventoryError>((
            above,
            orders::submitter_may_approve(tx, params.org_id).await?,
        ))
    })
    .await?;
    Ok(Json(PurchasingSettings {
        org_id: params.org_id,
        approval_above: above.map(|a| a.normalize().to_string()),
        submitter_may_approve: Some(self_approval),
    }))
}

#[utoipa::path(put, path = "/api/v1/purchase-orders/settings", operation_id = "put_purchasing_settings",
    tag = "purchasing", request_body = PurchasingSettings, responses((status = 200, body = PurchasingSettings)))]
pub async fn put_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<PurchasingSettings>,
) -> ApiResult<Json<PurchasingSettings>> {
    let scope = access_at(
        &state,
        &authed,
        body.org_id,
        permissions::PROCUREMENT_APPROVE,
    )
    .await?;
    let above = match body
        .approval_above
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => Some(s.parse::<Decimal>().map_err(|_| {
            ApiError::validation().with_field_error("/approvalAbove", "isn't a number")
        })?),
        None => None,
    };
    let ctx = authed.user.ctx.clone();
    let self_approval = scoped(&state, &scope, async |tx| {
        orders::set_approval_above(tx, &ctx, body.org_id, above).await?;
        if let Some(allowed) = body.submitter_may_approve {
            orders::set_submitter_may_approve(tx, &ctx, body.org_id, allowed).await?;
        }
        orders::submitter_may_approve(tx, body.org_id).await
    })
    .await?;
    Ok(Json(PurchasingSettings {
        org_id: body.org_id,
        approval_above: above.map(|a| a.normalize().to_string()),
        submitter_may_approve: Some(self_approval),
    }))
}
