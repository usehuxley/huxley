//! The storefront, staff side (ADR-147).
//!
//! - `sales:configure` (instance): settings, categories and items, and
//!   their images.
//! - Anyone with `sales:read` somewhere can list categories and items.
//! - `sales:read` at the client: its requests. `sales:write` there: draft
//!   a quote from one.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_sales::quotes::Quote;
use huxley_sales::storefront::{
    self, Category, CategoryInput, Item, ItemFilter, ItemInput, Request, RequestFilter, Settings,
    SettingsInput,
};
use serde_json::Value;
use uuid::Uuid;

use crate::authz::Authed;
use crate::costs::CostView;
use crate::module_routes::{require_module, require_module_at};
use crate::sales_routes::{org_of, scoped};
use crate::{ApiError, ApiResult, AppState};

/// Largest item image.
pub(crate) const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings", get(get_settings).put(put_settings))
        .route("/categories", get(list_categories).post(create_category))
        .route(
            "/categories/{id}",
            axum::routing::put(update_category).delete(delete_category),
        )
        .route("/items", get(list_items).post(create_item))
        .route(
            "/items/{id}",
            get(get_item).put(update_item).delete(delete_item),
        )
        .route(
            "/items/{id}/image",
            get(item_image)
                .put(put_item_image)
                .delete(delete_item_image)
                .layer(axum::extract::DefaultBodyLimit::max(
                    MAX_IMAGE_BYTES + 64 * 1024,
                )),
        )
        .route("/requests", get(list_requests))
        .route("/requests/{id}", get(get_request))
        .route("/requests/{id}/quote", post(draft_quote))
}

/// Someone who works with sales somewhere, with the storefront on.
async fn reader(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, storefront::MODULE).await?;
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
    require_module(state, storefront::MODULE).await?;
    authed.require_instance(permissions::SALES_CONFIGURE)
}

/// The storefront's settings.
#[utoipa::path(get, path = "/api/v1/storefront/settings", operation_id = "get_storefront_settings",
    tag = "sales", responses((status = 200, body = Settings)))]
pub async fn get_settings(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Settings>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::settings(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/storefront/settings", operation_id = "update_storefront_settings",
    tag = "sales", request_body = SettingsInput,
    responses((status = 200, body = Settings), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn put_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SettingsInput>,
) -> ApiResult<Json<Settings>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::set_settings(tx, &ctx, &body).await
        })
        .await?,
    ))
}

/// Categories and subcategories (build the tree from `parentId`).
#[utoipa::path(get, path = "/api/v1/storefront/categories", operation_id = "list_storefront_categories",
    tag = "sales", responses((status = 200, body = Vec<Category>)))]
pub async fn list_categories(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Category>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::categories(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/storefront/categories", operation_id = "create_storefront_category",
    tag = "sales", request_body = CategoryInput,
    responses((status = 201, body = Category), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_category(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CategoryInput>,
) -> ApiResult<(StatusCode, Json<Category>)> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let c = scoped(&state, &OrgScope::System, async |tx| {
        storefront::create_category(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(c)))
}

#[utoipa::path(put, path = "/api/v1/storefront/categories/{id}", operation_id = "update_storefront_category",
    tag = "sales", params(("id" = Uuid, Path)), request_body = CategoryInput,
    responses((status = 200, body = Category)))]
pub async fn update_category(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CategoryInput>,
) -> ApiResult<Json<Category>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::update_category(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes an empty category.
#[utoipa::path(delete, path = "/api/v1/storefront/categories/{id}", operation_id = "delete_storefront_category",
    tag = "sales", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_category(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        storefront::delete_category(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every item, in category order.
#[utoipa::path(get, path = "/api/v1/storefront/items", operation_id = "list_storefront_items",
    tag = "sales", params(ItemFilter), responses((status = 200, body = Vec<Item>)))]
pub async fn list_items(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<ItemFilter>,
) -> ApiResult<Json<Vec<Item>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::items(tx, &filter).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/storefront/items/{id}", operation_id = "get_storefront_item",
    tag = "sales", params(("id" = Uuid, Path)), responses((status = 200, body = Item)))]
pub async fn get_item(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Item>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::item(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/storefront/items", operation_id = "create_storefront_item",
    tag = "sales", request_body = ItemInput,
    responses((status = 201, body = Item), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_item(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ItemInput>,
) -> ApiResult<(StatusCode, Json<Item>)> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let i = scoped(&state, &OrgScope::System, async |tx| {
        storefront::create_item(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(i)))
}

#[utoipa::path(put, path = "/api/v1/storefront/items/{id}", operation_id = "update_storefront_item",
    tag = "sales", params(("id" = Uuid, Path)), request_body = ItemInput,
    responses((status = 200, body = Item), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_item(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ItemInput>,
) -> ApiResult<Json<Item>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::update_item(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes an item (requests keep their lines).
#[utoipa::path(delete, path = "/api/v1/storefront/items/{id}", operation_id = "delete_storefront_item",
    tag = "sales", params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_item(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let key = scoped(&state, &OrgScope::System, async |tx| {
        storefront::delete_item(tx, &ctx, id).await
    })
    .await?;
    if let Some(key) = key {
        let _ = state.storage.delete(&key).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Who an image is served to: staff see it unless the scan holds it back;
/// clients only once it's scanned clean (or was uploaded with scanning off).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageFor {
    Staff,
    Client,
}

/// The bytes of an image, for a response, if its malware scan lets it out
/// (ADR-094).
pub(crate) async fn image_response(
    state: &AppState,
    key: &str,
    kind: String,
    to: ImageFor,
) -> ApiResult<impl IntoResponse + use<>> {
    let mut tx = huxley_db::begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let scan = huxley_db::scans::status(&mut tx, key)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    let ok = match to {
        ImageFor::Staff => scan.servable(state.storage.holds_unscanned()),
        ImageFor::Client => matches!(
            scan,
            huxley_db::scans::Status::Unscanned | huxley_db::scans::Status::Clean
        ),
    };
    if !ok {
        return Err(ApiError::not_found());
    }
    let data = state
        .storage
        .get(key)
        .await
        .map_err(|_| ApiError::not_found())?;
    Ok((
        [
            (header::CONTENT_TYPE, kind),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
            (header::CACHE_CONTROL, "private, max-age=300".to_owned()),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; sandbox".to_owned(),
            ),
        ],
        data,
    ))
}

#[utoipa::path(get, path = "/api/v1/storefront/items/{id}/image", operation_id = "get_storefront_item_image",
    tag = "sales", params(("id" = Uuid, Path)), responses((status = 200, description = "The image")))]
pub async fn item_image(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    reader(&state, &authed).await?;
    let (key, kind) = scoped(&state, &OrgScope::System, async |tx| {
        storefront::image_of(tx, id).await
    })
    .await?;
    image_response(&state, &key, kind, ImageFor::Staff).await
}

/// Sets the item's image (multipart field `file`: PNG, JPEG, WebP or GIF,
/// at most 5 MB). With upload scanning on, clients see it once it's
/// scanned clean.
#[utoipa::path(put, path = "/api/v1/storefront/items/{id}/image", operation_id = "put_storefront_item_image",
    tag = "sales", params(("id" = Uuid, Path)),
    request_body(content_type = "multipart/form-data", description = "A `file` part"),
    responses((status = 200, body = Item), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn put_item_image(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    mut multipart: axum::extract::Multipart,
) -> ApiResult<Json<Item>> {
    configurer(&state, &authed).await?;
    let mut file = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        if field.name() == Some("file") {
            let kind = field.content_type().unwrap_or("").to_owned();
            let data = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(e.body_text()))?;
            file = Some((kind, data));
            break;
        }
    }
    let bad = |m: &str| ApiError::validation().with_field_error("/file", m.to_owned());
    let (claimed, data) = file.ok_or_else(|| bad("Choose an image."))?;
    let max = MAX_IMAGE_BYTES
        .min(usize::try_from(state.storage.max_upload_bytes()).unwrap_or(usize::MAX));
    if data.len() > max {
        return Err(bad(&format!("At most {} MB.", max / (1024 * 1024))));
    }
    let kind = storefront::image_type(&claimed, &data)
        .ok_or_else(|| bad("A PNG, JPEG, WebP or GIF image."))?;
    // It must exist before the bytes are kept.
    scoped(&state, &OrgScope::System, async |tx| {
        storefront::item(tx, id).await
    })
    .await?;
    let key = format!("storefront/{id}/{}", huxley_core::new_id());
    let data_len = data.len();
    state
        .storage
        .put(&key, data)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let ctx = authed.user.ctx.clone();
    let scan = state.storage.scans_uploads();
    let size = i64::try_from(data_len).unwrap_or(i64::MAX);
    let saved = scoped(&state, &OrgScope::System, async |tx| {
        let old = storefront::set_image(tx, &ctx, id, Some(&key), Some(kind)).await?;
        if scan {
            // Instance-wide items: the scan row sits at the root organization.
            let root: Uuid =
                sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
                    .fetch_one(&mut *tx)
                    .await?;
            huxley_db::scans::queue(
                tx,
                huxley_db::scans::NewScan {
                    storage_key: &key,
                    org_id: root,
                    source: huxley_db::scans::Source::StorefrontImage,
                    record_id: id,
                    filename: "image",
                    size_bytes: size,
                },
            )
            .await?;
        }
        Ok((old, storefront::item(tx, id).await?))
    })
    .await;
    let (old, item) = match saved {
        Ok(v) => v,
        Err(e) => {
            let _ = state.storage.delete(&key).await;
            return Err(e);
        }
    };
    if let Some(old) = old {
        let _ = state.storage.delete(&old).await;
    }
    Ok(Json(item))
}

#[utoipa::path(delete, path = "/api/v1/storefront/items/{id}/image", operation_id = "delete_storefront_item_image",
    tag = "sales", params(("id" = Uuid, Path)), responses((status = 200, body = Item)))]
pub async fn delete_item_image(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Item>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let (old, item) = scoped(&state, &OrgScope::System, async |tx| {
        let old = storefront::set_image(tx, &ctx, id, None, None).await?;
        Ok((old, storefront::item(tx, id).await?))
    })
    .await?;
    if let Some(old) = old {
        let _ = state.storage.delete(&old).await;
    }
    Ok(Json(item))
}

/// Requests you can see, newest first.
#[utoipa::path(get, path = "/api/v1/storefront/requests", operation_id = "list_storefront_requests",
    tag = "sales", params(RequestFilter), responses((status = 200, body = Vec<Request>)))]
pub async fn list_requests(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<RequestFilter>,
) -> ApiResult<Json<Vec<Request>>> {
    require_module(&state, storefront::MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::SALES_READ, huxley_sales::MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            storefront::requests(tx, &filter).await
        })
        .await?,
    ))
}

async fn request_access(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<OrgScope> {
    let org = org_of(state, async |tx| storefront::request_org(tx, id).await).await?;
    require_module_at(state, storefront::MODULE, org).await?;
    crate::sales_routes::access_at(state, authed, org, permission).await
}

#[utoipa::path(get, path = "/api/v1/storefront/requests/{id}", operation_id = "get_storefront_request",
    tag = "sales", params(("id" = Uuid, Path)), responses((status = 200, body = Request)))]
pub async fn get_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Request>> {
    let scope = request_access(&state, &authed, id, permissions::SALES_READ).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| storefront::request(tx, id).await).await?,
    ))
}

/// Drafts a quote from the request: its lines, at catalog prices for
/// products and the estimate for the rest.
#[utoipa::path(post, path = "/api/v1/storefront/requests/{id}/quote", operation_id = "quote_storefront_request",
    tag = "sales", params(("id" = Uuid, Path)), responses((status = 201, body = Quote)))]
pub async fn draft_quote(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let scope = request_access(&state, &authed, id, permissions::SALES_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let q = scoped(&state, &scope, async |tx| {
        storefront::draft_quote(tx, &ctx, id).await
    })
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(CostView::load(&state, &authed).await?.one(q.org_id, &q)?),
    ))
}
