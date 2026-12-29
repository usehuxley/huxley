//! The storefront in the client portal (ADR-147): what the company may ask
//! to have quoted, asking for it, and the requests made.
//!
//! - Anyone at a company with the storefront on can browse it. Approvers
//!   and admins may request; client users too unless the storefront says
//!   otherwise.
//! - Requesters see their own requests; approvers and admins (who see the
//!   company's quotes) see the company's.
//! - When the storefront asks for approval, a client user's request waits
//!   for one of the company's approvers, and the requester hears the
//!   decision (sc-327). The Storefront pack asks the approvers on the
//!   engine's approval step (`approve-storefront-request`, sc-350) and
//!   emails the requester (`email-storefront-approvals`, sc-333).
//! - Until it's quoted, a request can be changed or cancelled.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::approval::{self, Verdict};
use huxley_portal::Perm;
use huxley_sales::storefront::{self, PortalStorefront, Request, RequestInput, Requester, Viewer};
use serde::Deserialize;
use utoipa::ToSchema;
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
        .route(
            "/storefront/requests/{id}",
            get(get_request).put(edit_request),
        )
        .route("/storefront/requests/{id}/cancel", post(cancel_request))
        .route("/storefront/requests/{id}/decision", post(decide_request))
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
        approver: authed.principal.can(Perm::StorefrontApprove),
    }
}

fn requester(authed: &PortalAuthed) -> Requester {
    Requester {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        name: authed.principal.name.clone(),
        approver: authed.principal.can(Perm::StorefrontApprove),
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
    crate::storefront_routes::image_response(
        &state,
        &key,
        kind,
        crate::storefront_routes::ImageFor::Client,
    )
    .await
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
    let who = requester(&authed);
    let ctx = authed.ctx.clone();
    let view = viewer(&authed);
    let made = scoped(&state, &OrgScope::System, async |tx| {
        if !storefront::may_request(tx, approver).await? {
            return Ok(None);
        }
        let mut out = storefront::submit(tx, &ctx, &who, &body).await?;
        out.request = storefront::portal_request(tx, view, out.request.id).await?;
        Ok(Some(out))
    })
    .await?;
    let out = made.ok_or_else(|| {
        ApiError::forbidden().with_detail("Ask an approver at your company to request this.")
    })?;
    Ok((StatusCode::CREATED, Json(out.request)))
}

/// Changes a request that hasn't been quoted yet: its lines, anything not
/// listed, and the note (send `version`).
#[utoipa::path(put, path = "/api/portal/v1/storefront/requests/{id}", operation_id = "portal_storefront_request_edit",
    tag = "portal", params(("id" = Uuid, Path)), request_body = RequestInput,
    responses(
        (status = 200, body = Request),
        (status = 409, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn edit_request(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    Json(body): Json<RequestInput>,
) -> ApiResult<Json<Request>> {
    require_on(&state, &authed).await?;
    let who = viewer(&authed);
    let by = authed.principal.name.clone();
    let ctx = authed.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::edit(tx, &ctx, who, &by, id, &body).await
        })
        .await?,
    ))
}

/// Cancels a request that hasn't been quoted yet.
#[utoipa::path(post, path = "/api/portal/v1/storefront/requests/{id}/cancel", operation_id = "portal_storefront_request_cancel",
    tag = "portal", params(("id" = Uuid, Path)),
    responses((status = 200, body = Request), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn cancel_request(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Request>> {
    require_on(&state, &authed).await?;
    let who = viewer(&authed);
    let by = authed.principal.name.clone();
    let ctx = authed.ctx.clone();
    let out = scoped(&state, &OrgScope::System, async |tx| {
        storefront::cancel(tx, &ctx, who, &by, id).await
    })
    .await?;
    // Nobody needs to approve it now.
    crate::approval_routes::withdraw(&state, "requestId", id).await?;
    Ok(Json(out))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StorefrontDecision {
    /// Approve (send it to sales) or reject it.
    pub approve: bool,
    /// Why, for the requester.
    #[serde(default)]
    pub note: String,
}

/// Approves or rejects a colleague's request waiting for approval
/// (approvers and admins). When the Storefront pack's approval workflow is
/// waiting on it, this decides that approval (the caller must be one of
/// its approvers) and the workflow applies it: the request comes back
/// still waiting, and changes moments later. Otherwise it's decided here.
#[utoipa::path(post, path = "/api/portal/v1/storefront/requests/{id}/decision", operation_id = "portal_storefront_request_decide",
    tag = "portal", params(("id" = Uuid, Path)), request_body = StorefrontDecision,
    responses((status = 200, body = Request), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn decide_request(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    Json(body): Json<StorefrontDecision>,
) -> ApiResult<Json<Request>> {
    require_on(&state, &authed).await?;
    if !authed.principal.can(Perm::StorefrontApprove) {
        return Err(ApiError::forbidden());
    }
    let who = requester(&authed);
    let view = viewer(&authed);
    let ctx = authed.ctx.clone();
    if through_open_approval(&state, &authed, id, body.approve, &body.note).await? {
        return Ok(Json(
            scoped(&state, &OrgScope::System, async |tx| {
                storefront::portal_request(tx, view, id).await
            })
            .await?,
        ));
    }
    let out = scoped(&state, &OrgScope::System, async |tx| {
        let mut out = storefront::decide(tx, &ctx, &who, id, body.approve, &body.note).await?;
        out.request = storefront::portal_request(tx, view, id).await?;
        Ok(out)
    })
    .await?;
    // Decided here: an approval workflow that started meanwhile has
    // nothing left to decide (sc-373).
    crate::approval_routes::withdraw(&state, "requestId", id).await?;
    Ok(Json(out.request))
}

/// Decides the open approval of the approval workflow waiting on request
/// `id`, as the caller. False when no workflow run for it is going; a
/// conflict while the run applies a decision.
async fn through_open_approval(
    state: &AppState,
    authed: &PortalAuthed,
    id: Uuid,
    approve: bool,
    note: &str,
) -> ApiResult<bool> {
    let account = authed.principal.account_id;
    let lookup = async || {
        let mut tx = begin_scoped(&state.db, &OrgScope::System)
            .await
            .map_err(|e| ApiError::internal(&e))?;
        let open = approval::open_for_portal(&mut tx, "requestId", id, account)
            .await
            .map_err(|e| ApiError::internal(&e))?;
        tx.commit().await.map_err(|e| ApiError::internal(&e))?;
        Ok::<_, ApiError>(open)
    };
    let mut open = lookup().await?;
    if let Some(overdue) = open.filter(|o| o.overdue) {
        // Past its expiry: expire it now, as its step job would, rather
        // than wait for a worker to (sc-381).
        crate::approval_routes::expire_overdue(state, overdue.id).await?;
        open = lookup().await?;
    }
    let Some(open) = open else {
        return Ok(false);
    };
    let approval = open.id;
    if !open.pending {
        return Err(crate::approval_routes::applying());
    }
    if !open.mine {
        return Err(crate::approval_routes::not_an_approver());
    }
    state
        .engine
        .decide_portal_approval(
            &authed.ctx,
            approval,
            account,
            if approve {
                Verdict::Approve
            } else {
                Verdict::Reject
            },
            Some(note),
        )
        .await
        .map_err(crate::approval_routes::open_decision_error)?;
    Ok(true)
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
