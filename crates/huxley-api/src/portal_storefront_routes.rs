//! The storefront in the client portal (ADR-147): what the company may ask
//! to have quoted, asking for it, and the requests made.
//!
//! - Anyone at a company with the storefront on can browse it. Approvers
//!   and admins may request; client users too unless the storefront says
//!   otherwise.
//! - Requesters see their own requests; approvers and admins (who see the
//!   company's quotes) see the company's.
//! - When the storefront asks for approval, a client user's request waits
//!   for one of the company's approvers (who are emailed), and the
//!   requester is emailed the decision (sc-327).
//! - Until it's quoted, a request can be changed or cancelled.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::Perm;
use huxley_sales::storefront::{
    self, Outcome, PortalStorefront, Recipient, Request, RequestInput, Requester, Viewer,
};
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

/// Emails the approvers a request waits for, and the requester a decision.
async fn tell(state: &AppState, outcome: &Outcome) {
    let mailer = state.auth.mailer();
    if !mailer.enabled() {
        return;
    }
    let r = &outcome.request;
    let send = async |to: &Recipient, subject: &str, body: &str, button: &str, footer: &str| {
        let Some(base) = crate::portal_routes::portal_url_for(state, to.account_id).await else {
            return;
        };
        let link = format!(
            "{}/storefront/requests/{}",
            base.trim_end_matches('/'),
            r.id
        );
        mailer.send_later(huxley_email::action_email(
            &to.email, subject, "Hello,", body, button, &link, footer,
        ));
    };
    for to in &outcome.approvers {
        send(
            to,
            &format!("Approval needed: storefront request {}", r.number),
            &format!(
                "{} asked for a quote from the storefront. It goes to your IT provider once someone approves it.",
                r.requester_name
            ),
            "Review It",
            "You're getting this because you approve requests for your organization.",
        )
        .await;
    }
    if let Some(to) = &outcome.requester {
        let approved = r.approval_status == Some(storefront::ApprovalStatus::Approved);
        let by = r.decided_by_name.as_deref().unwrap_or("An approver");
        let mut body = if approved {
            format!("{by} approved it, and it's gone to your IT provider for a quote.")
        } else {
            format!("{by} didn't approve it.")
        };
        if !r.decision_note.is_empty() {
            body.push_str(" They said: ");
            body.push_str(&r.decision_note);
        }
        send(
            to,
            &format!(
                "Storefront request {} {}",
                r.number,
                if approved { "approved" } else { "not approved" }
            ),
            &body,
            "View It",
            "You're getting this because you sent this request.",
        )
        .await;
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
    tell(&state, &out).await;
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
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            storefront::cancel(tx, &ctx, who, &by, id).await
        })
        .await?,
    ))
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
/// (approvers and admins).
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
    let out = scoped(&state, &OrgScope::System, async |tx| {
        let mut out = storefront::decide(tx, &ctx, &who, id, body.approve, &body.note).await?;
        out.request = storefront::portal_request(tx, view, id).await?;
        Ok(out)
    })
    .await?;
    tell(&state, &out).await;
    Ok(Json(out.request))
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
