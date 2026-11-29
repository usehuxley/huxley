//! Vendor risk (ADR-106, the grc module).
//!
//! - `grc:read` at an organization sees its vendors and their documents.
//! - `risk:manage` there keeps them.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::MODULE;
use huxley_grc::vendors::{
    self, DocumentKind, DocumentUpload, Vendor, VendorDocument, VendorFilter, VendorInput,
};
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_evidence_routes::download;
use crate::grc_routes::scoped;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/grc/vendors",
            get(list_grc_vendors).post(create_grc_vendor),
        )
        .route(
            "/grc/vendors/{id}",
            get(get_grc_vendor).put(update_grc_vendor),
        )
        .route("/grc/vendors/{id}/review", post(review_grc_vendor))
        .route("/grc/vendors/{id}/documents", get(list_vendor_documents))
        .route("/grc/vendor-documents/{id}", delete(delete_vendor_document))
        .route("/grc/vendor-documents/{id}/file", get(vendor_document_file))
}

pub fn upload_routes(limit: usize) -> Router<AppState> {
    Router::new().route(
        "/grc/vendors/{id}/documents",
        post(upload_vendor_document).layer(axum::extract::DefaultBodyLimit::max(limit)),
    )
}

/// The vendor's organization, checking `permission` there (404 when it
/// can't be read).
async fn vendor_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        vendors::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    require_module_at(state, MODULE, org).await?;
    if authed
        .require_at(state, permissions::GRC_READ, org)
        .await
        .is_err()
    {
        return Err(ApiError::not_found());
    }
    if permission != permissions::GRC_READ {
        authed.require_at(state, permission, org).await?;
    }
    Ok(org)
}

/// Vendors where you have `grc:read`, most critical first.
#[utoipa::path(get, path = "/api/v1/grc/vendors", tag = "compliance",
    params(VendorFilter), responses((status = 200, body = Vec<Vendor>)))]
pub async fn list_grc_vendors(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<VendorFilter>,
) -> ApiResult<Json<Vec<Vendor>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::GRC_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| vendors::list(tx, &filter).await).await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/grc/vendors", tag = "compliance",
    request_body = VendorInput, responses((status = 201, body = Vendor)))]
pub async fn create_grc_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<VendorInput>,
) -> ApiResult<(StatusCode, Json<Vendor>)> {
    require_module_at(&state, MODULE, body.org_id).await?;
    authed
        .require_at(&state, permissions::RISK_MANAGE, body.org_id)
        .await?;
    let ctx = authed.user.ctx.clone();
    let v = scoped(&state, &OrgScope::System, async |tx| {
        vendors::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(v)))
}

#[utoipa::path(get, path = "/api/v1/grc/vendors/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vendor)))]
pub async fn get_grc_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vendor>> {
    vendor_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            vendors::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/grc/vendors/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = VendorInput, responses((status = 200, body = Vendor)))]
pub async fn update_grc_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<VendorInput>,
) -> ApiResult<Json<Vendor>> {
    vendor_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            vendors::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Records that the vendor was reviewed; the next review is due a review
/// interval from today.
#[utoipa::path(post, path = "/api/v1/grc/vendors/{id}/review", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vendor)))]
pub async fn review_grc_vendor(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vendor>> {
    vendor_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            vendors::reviewed(tx, &ctx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/vendors/{id}/documents", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<VendorDocument>)))]
pub async fn list_vendor_documents(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<VendorDocument>>> {
    vendor_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            vendors::documents(tx, id).await
        })
        .await?,
    ))
}

/// Keeps a document about the vendor (multipart: `file`, `title`, `kind`,
/// and optionally `validUntil` as YYYY-MM-DD).
#[utoipa::path(post, path = "/api/v1/grc/vendors/{id}/documents", tag = "compliance",
    params(("id" = Uuid, Path)),
    request_body(content_type = "multipart/form-data", description = "`file`, `title`, `kind`, `validUntil`"),
    responses((status = 201, body = VendorDocument)))]
pub async fn upload_vendor_document(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    mut multipart: axum::extract::Multipart,
) -> ApiResult<(StatusCode, Json<VendorDocument>)> {
    vendor_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let mut title = String::new();
    let mut kind = DocumentKind::Other;
    let mut valid_until = None;
    let mut file = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "file" {
            let file_name = field.file_name().unwrap_or("document").to_owned();
            let content_type = field
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_owned();
            let data = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(e.body_text()))?;
            file = Some((file_name, content_type, data));
            continue;
        }
        let value = field
            .text()
            .await
            .map_err(|e| ApiError::bad_request(e.body_text()))?;
        let value = value.trim();
        match name.as_str() {
            "title" => value.clone_into(&mut title),
            "kind" if !value.is_empty() => {
                kind = serde_json::from_value(serde_json::Value::String(value.to_owned()))
                    .map_err(|_| {
                        ApiError::validation().with_field_error("/kind", "no such document kind")
                    })?;
            }
            "validUntil" if !value.is_empty() => {
                let format = time::macros::format_description!("[year]-[month]-[day]");
                valid_until = Some(time::Date::parse(value, &format).map_err(|_| {
                    ApiError::validation().with_field_error("/validUntil", "a date, YYYY-MM-DD")
                })?);
            }
            _ => {}
        }
    }
    let (file_name, content_type, data) = file.ok_or_else(|| {
        ApiError::validation().with_field_error("/file", "Choose a file to keep.")
    })?;
    if title.is_empty() {
        title.clone_from(&file_name);
    }
    let ctx = authed.user.ctx.clone();
    let storage = state.storage.clone();
    let d = scoped(&state, &OrgScope::System, async |tx| {
        vendors::add_document(
            tx,
            &storage,
            &ctx,
            id,
            DocumentUpload {
                kind,
                title: &title,
                valid_until,
                file_name: &file_name,
                content_type: &content_type,
                data: data.clone(),
            },
        )
        .await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(d)))
}

async fn document_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<()> {
    let vendor = scoped(state, &OrgScope::System, async |tx| {
        vendors::document_vendor(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    vendor_at(state, authed, vendor, permission).await?;
    Ok(())
}

#[utoipa::path(get, path = "/api/v1/grc/vendor-documents/{id}/file", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, description = "The file")))]
pub async fn vendor_document_file(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    document_at(&state, &authed, id, permissions::GRC_READ).await?;
    let storage = state.storage.clone();
    let (name, data) = scoped(&state, &OrgScope::System, async |tx| {
        vendors::document_file(tx, &storage, id).await
    })
    .await?;
    Ok(download(&name, data))
}

#[utoipa::path(delete, path = "/api/v1/grc/vendor-documents/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_vendor_document(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    document_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    let storage = state.storage.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        vendors::delete_document(tx, &storage, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
