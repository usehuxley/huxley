//! The storefront in the client portal (ADR-147): what the company may ask
//! to have quoted, asking for it, and the requests made.
//!
//! - Anyone at a company with the storefront on can browse it. Approvers
//!   and admins may request; client users too unless the storefront says
//!   otherwise.
//! - Requesters see their own requests; approvers and admins (who see the
//!   company's quotes) see the company's.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::Perm;
use huxley_sales::storefront::{self, PortalStorefront, Request, RequestInput, Requester, Viewer};
use uuid::Uuid;

use crate::portal_routes::PortalAuthed;
use crate::sales_routes::scoped;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/storefront", get(get_storefront))
        .route("/storefront/items/{id}/image", get(item_image))
        .route(
            "/storefront/requests",
            get(list_requests).post(submit_request),
        )
        .route("/storefront/requests/{id}", get(get_request))
}

/// Whether the storefront is on for the account's company: the module is,
/// and the storefront is offered to it.
pub(crate) async fn is_on(state: &AppState, org_id: Uuid) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let on = huxley_modules::is_active_at(&mut tx, storefront::MODULE, org_id)
        .await
        .map_err(|e| ApiError::internal(&e))?
        && storefront::offered_to(&mut tx, org_id)
            .await
            .map_err(crate::sales_routes::map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(on)
}

async fn require_on(state: &AppState, authed: &PortalAuthed) -> ApiResult<()> {
    if is_on(state, authed.principal.org_id).await? {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "module-disabled",
            "The storefront is turned off",
        ))
    }
}

fn viewer(authed: &PortalAuthed) -> Viewer {
    Viewer {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        all: authed.principal.can(Perm::Quotes),
    }
}

/// What the company can ask to have quoted.
#[utoipa::path(get, path = "/api/portal/v1/storefront", operation_id = "portal_storefront", tag = "portal",
    responses((status = 200, body = PortalStorefront)))]
pub async fn get_storefront(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalStorefront>> {
    require_on(&state, &authed).await?;
    let org = authed.principal.org_id;
    let approver = authed.principal.can(Perm::StorefrontRequest);
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            let can = storefront::may_request(tx, approver).await?;
            storefront::portal(tx, org, can).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/portal/v1/storefront/items/{id}/image", operation_id = "portal_storefront_image",
    tag = "portal", params(("id" = Uuid, Path)), responses((status = 200, description = "The image")))]
pub async fn item_image(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    require_on(&state, &authed).await?;
    let org = authed.principal.org_id;
    let (key, kind) = scoped(&state, &OrgScope::System, async |tx| {
        storefront::portal_image(tx, org, id).await
    })
    .await?;
    crate::storefront_routes::image_response(&state, &key, kind).await
}

/// Asks for a quote: opens an opportunity for the company.
#[utoipa::path(post, path = "/api/portal/v1/storefront/requests", operation_id = "portal_storefront_request",
    tag = "portal", request_body = RequestInput,
    responses(
        (status = 201, body = Request),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn submit_request(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Json(body): Json<RequestInput>,
) -> ApiResult<(StatusCode, Json<Request>)> {
    require_on(&state, &authed).await?;
    let approver = authed.principal.can(Perm::StorefrontRequest);
    let who = Requester {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        name: authed.principal.name.clone(),
    };
    let ctx = authed.ctx.clone();
    let view = viewer(&authed);
    let made = scoped(&state, &OrgScope::System, async |tx| {
        if !storefront::may_request(tx, approver).await? {
            return Ok(None);
        }
        let r = storefront::submit(tx, &ctx, &who, &body).await?;
        Ok(Some(storefront::portal_request(tx, view, r.id).await?))
    })
    .await?;
    let r = made.ok_or_else(|| {
        ApiError::forbidden().with_detail("Ask an approver at your company to request this.")
    })?;
    Ok((StatusCode::CREATED, Json(r)))
}

/// Your requests (the company's, for approvers and admins), newest first.
#[utoipa::path(get, path = "/api/portal/v1/storefront/requests", operation_id = "portal_storefront_requests",
    tag = "portal", responses((status = 200, body = Vec<Request>)))]
pub async fn list_requests(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<Request>>> {
    require_on(&state, &authed).await?;
    let who = viewer(&authed);
    Ok(Json(
        scoped(&state, &authed.scope(), async |tx| {
            storefront::portal_requests(tx, who).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/portal/v1/storefront/requests/{id}", operation_id = "portal_storefront_request_get",
    tag = "portal", params(("id" = Uuid, Path)), responses((status = 200, body = Request)))]
pub async fn get_request(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Request>> {
    require_on(&state, &authed).await?;
    let who = viewer(&authed);
    Ok(Json(
        scoped(&state, &authed.scope(), async |tx| {
            storefront::portal_request(tx, who, id).await
        })
        .await?,
    ))
}
