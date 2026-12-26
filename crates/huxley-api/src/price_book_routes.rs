//! Price books (ADR-147 addendum, sc-327): client-specific prices for
//! quotes and the storefront.
//!
//! - `sales:configure` (instance): create, change and delete books, and
//!   choose the clients using each.
//! - Anyone with `sales:read` somewhere can list and read them.
//! - `sales:read` at a client: how it's priced (`/orgs/{id}/pricing`),
//!   which the quote editor uses for new lines.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_sales::price_books::{self, PriceBook, PriceBookInput, Pricing};
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::require_module;
use crate::sales_routes::scoped;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/price-books", get(list).post(create))
        .route("/price-books/{id}", get(read).put(update).delete(remove))
        .route("/orgs/{id}/pricing", get(client_pricing))
}

async fn reader(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, huxley_sales::MODULE).await?;
    if authed.principal.can_instance(permissions::SALES_CONFIGURE) {
        return Ok(());
    }
    let scope = authed
        .module_scope(state, permissions::SALES_READ, huxley_sales::MODULE)
        .await?;
    match scope {
        OrgScope::Orgs(orgs) if orgs.is_empty() => Err(ApiError::forbidden()),
        _ => Ok(()),
    }
}

async fn configurer(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, huxley_sales::MODULE).await?;
    authed.require_instance(permissions::SALES_CONFIGURE)
}

/// Every price book, by name, with the clients using it.
#[utoipa::path(get, path = "/api/v1/price-books", operation_id = "list_price_books", tag = "sales",
    responses((status = 200, body = Vec<PriceBook>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<PriceBook>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            price_books::list(tx).await
        })
        .await?,
    ))
}

/// A price book with its prices and clients.
#[utoipa::path(get, path = "/api/v1/price-books/{id}", operation_id = "get_price_book", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 200, body = PriceBook)))]
pub async fn read(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PriceBook>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            price_books::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/price-books", operation_id = "create_price_book", tag = "sales",
    request_body = PriceBookInput,
    responses((status = 201, body = PriceBook), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<PriceBookInput>,
) -> ApiResult<(StatusCode, Json<PriceBook>)> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let b = scoped(&state, &OrgScope::System, async |tx| {
        price_books::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(b)))
}

/// Changes a price book; its prices and clients are replaced by those sent.
#[utoipa::path(put, path = "/api/v1/price-books/{id}", operation_id = "update_price_book", tag = "sales",
    params(("id" = Uuid, Path)), request_body = PriceBookInput,
    responses((status = 200, body = PriceBook), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PriceBookInput>,
) -> ApiResult<Json<PriceBook>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            price_books::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes a price book: its clients go back to list prices.
#[utoipa::path(delete, path = "/api/v1/price-books/{id}", operation_id = "delete_price_book", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn remove(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        price_books::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// How a client is priced: its price book (its own, else the nearest one
/// above it), the book's discount and its own prices.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/pricing", operation_id = "get_client_pricing", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 200, body = Pricing)))]
pub async fn client_pricing(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Pricing>> {
    crate::sales_routes::access_at(&state, &authed, id, permissions::SALES_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            price_books::for_client(tx, id).await
        })
        .await?,
    ))
}
