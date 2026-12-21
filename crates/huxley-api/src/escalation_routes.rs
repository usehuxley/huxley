//! Support tiers and ticket escalation (sc-183, docs/servicedesk.md):
//! keeping the tiers needs `servicedesk:configure`; escalating a ticket,
//! and approving or declining requests, `ticket:escalate` at its
//! organization; asking for escalation, `ticket:write` there.
//!
//! Tiers belong to the organizations above a ticket, so after the access
//! checks the escalation itself runs in system scope.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_servicedesk::MODULE;
use huxley_servicedesk::escalation::{
    self, EscalationRequest, EscalationState, SupportTier, SupportTierInput,
};
use huxley_servicedesk::tickets::Ticket;
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::desk_routes::{db_err, map, owner, scoped, ticket_access, ticket_reader};
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/servicedesk/tiers",
            get(list_desk_tiers).post(create_desk_tier),
        )
        .route("/servicedesk/tiers/order", put(reorder_desk_tiers))
        .route(
            "/servicedesk/tiers/{id}",
            put(update_desk_tier).delete(delete_desk_tier),
        )
        .route("/tickets/{id}/escalation", get(ticket_escalation))
        .route("/tickets/{id}/escalate", post(escalate_ticket))
        .route(
            "/tickets/{id}/escalation-request",
            post(request_escalation).delete(withdraw_escalation),
        )
        .route(
            "/tickets/{id}/escalation-request/approve",
            post(approve_escalation),
        )
        .route(
            "/tickets/{id}/escalation-request/decline",
            post(decline_escalation),
        )
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct TierListParams {
    /// Only this organization's tiers.
    pub org_id: Option<Uuid>,
}

/// Support tiers you can see, in order (lowest first) for each
/// organization.
#[utoipa::path(get, path = "/api/v1/servicedesk/tiers", tag = "servicedesk", params(TierListParams),
    responses((status = 200, body = Vec<SupportTier>)))]
pub async fn list_desk_tiers(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<TierListParams>,
) -> ApiResult<Json<Vec<SupportTier>>> {
    require_module(&state, MODULE).await?;
    ticket_reader(&state, &authed).await?;
    let scope = authed
        .module_scope(&state, permissions::TICKET_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            escalation::list(tx, params.org_id).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateSupportTier {
    /// The organization whose tiers it joins (usually your MSP). Tickets
    /// use the tiers of the nearest organization at or above theirs.
    pub org_id: Uuid,
    #[serde(flatten)]
    pub tier: SupportTierInput,
}

/// Adds a support tier above the organization's others. Needs
/// `servicedesk:configure`.
#[utoipa::path(post, path = "/api/v1/servicedesk/tiers", tag = "servicedesk", request_body = CreateSupportTier,
    responses((status = 201, body = SupportTier), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_desk_tier(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateSupportTier>,
) -> ApiResult<(StatusCode, Json<SupportTier>)> {
    authed.require_instance(permissions::SERVICEDESK_CONFIGURE)?;
    require_module_at(&state, MODULE, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let tier = scoped(&state, &OrgScope::System, async |tx| {
        escalation::create(tx, &ctx, body.org_id, &body.tier).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(tier)))
}

/// Changes a support tier. Needs `servicedesk:configure`.
#[utoipa::path(put, path = "/api/v1/servicedesk/tiers/{id}", tag = "servicedesk", params(("id" = Uuid, Path)),
    request_body = SupportTierInput,
    responses((status = 200, body = SupportTier), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_desk_tier(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SupportTierInput>,
) -> ApiResult<Json<SupportTier>> {
    authed.require_instance(permissions::SERVICEDESK_CONFIGURE)?;
    let org = owner(&state, "sd_support_tiers", id).await?;
    require_module_at(&state, MODULE, org).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            escalation::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes a support tier; tickets escalated to it follow their queue
/// again. Needs `servicedesk:configure`.
#[utoipa::path(delete, path = "/api/v1/servicedesk/tiers/{id}", tag = "servicedesk", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_desk_tier(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    authed.require_instance(permissions::SERVICEDESK_CONFIGURE)?;
    let org = owner(&state, "sd_support_tiers", id).await?;
    require_module_at(&state, MODULE, org).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        escalation::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SupportTierOrder {
    pub org_id: Uuid,
    /// Each of the organization's tiers once, lowest (Tier 1) first.
    pub ids: Vec<Uuid>,
}

/// Puts an organization's support tiers in order. Needs
/// `servicedesk:configure`.
#[utoipa::path(put, path = "/api/v1/servicedesk/tiers/order", tag = "servicedesk", request_body = SupportTierOrder,
    responses((status = 200, body = Vec<SupportTier>), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn reorder_desk_tiers(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SupportTierOrder>,
) -> ApiResult<Json<Vec<SupportTier>>> {
    authed.require_instance(permissions::SERVICEDESK_CONFIGURE)?;
    require_module_at(&state, MODULE, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            escalation::reorder(tx, &ctx, body.org_id, &body.ids).await
        })
        .await?,
    ))
}

/// Whether the caller holds `permission` at the ticket's organization.
async fn holds(state: &AppState, authed: &Authed, permission: &str, ticket: Uuid) -> bool {
    match owner(state, "sd_tickets", ticket).await {
        Ok(org) => authed.require_at(state, permission, org).await.is_ok(),
        Err(_) => false,
    }
}

/// A ticket's escalation: the tiers that apply to it, the one it's at and
/// the next, the request waiting on it, and what you may do.
#[utoipa::path(get, path = "/api/v1/tickets/{id}/escalation", tag = "servicedesk", params(("id" = Uuid, Path)),
    responses((status = 200, body = EscalationState), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn ticket_escalation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<EscalationState>> {
    ticket_access(&state, &authed, id, permissions::TICKET_READ).await?;
    let mut found = scoped(&state, &OrgScope::System, async |tx| {
        escalation::state(tx, id).await
    })
    .await?;
    found.can_escalate = holds(&state, &authed, permissions::TICKET_ESCALATE, id).await;
    found.can_request = holds(&state, &authed, permissions::TICKET_WRITE, id).await;
    Ok(Json(found))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EscalateInput {
    /// Why it needs escalating: recorded on its activity.
    pub reason: String,
}

fn needs_reason(reason: &str) -> ApiResult<()> {
    if reason.trim().is_empty() {
        Err(ApiError::validation().with_field_error("/reason", "say why it needs escalating"))
    } else {
        Ok(())
    }
}

/// Escalates a ticket to the next support tier: it takes that tier's queue
/// and team, and loses its assignee. A request waiting on it is approved.
/// Needs `ticket:escalate`.
#[utoipa::path(post, path = "/api/v1/tickets/{id}/escalate", tag = "servicedesk", params(("id" = Uuid, Path)),
    request_body = EscalateInput,
    responses((status = 200, body = Ticket), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn escalate_ticket(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EscalateInput>,
) -> ApiResult<Json<Ticket>> {
    ticket_access(&state, &authed, id, permissions::TICKET_ESCALATE).await?;
    needs_reason(&body.reason)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            escalation::escalate(tx, &ctx, id, Some(&body.reason), None).await
        })
        .await?,
    ))
}

/// Asks for a ticket to be escalated: those who may (`ticket:escalate`)
/// are told (those in the next tier's team or queue, or else those at the
/// ticket's provider), and approve or decline it. One request waits per
/// ticket.
/// Needs `ticket:write`.
#[utoipa::path(post, path = "/api/v1/tickets/{id}/escalation-request", tag = "servicedesk",
    params(("id" = Uuid, Path)), request_body = EscalateInput,
    responses((status = 201, body = EscalationRequest), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn request_escalation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EscalateInput>,
) -> ApiResult<(StatusCode, Json<EscalationRequest>)> {
    ticket_access(&state, &authed, id, permissions::TICKET_WRITE).await?;
    needs_reason(&body.reason)?;
    let org = owner(&state, "sd_tickets", id).await?;
    let ctx = authed.user.ctx.clone();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let provider = huxley_authz::provider_of(&mut tx, org)
        .await
        .map_err(db_err)?;
    let approvers = escalation::Approvers {
        all: huxley_authz::holders(&mut tx, permissions::TICKET_ESCALATE, org)
            .await
            .map_err(db_err)?,
        provider: huxley_authz::holders_within(
            &mut tx,
            permissions::TICKET_ESCALATE,
            org,
            provider,
        )
        .await
        .map_err(db_err)?,
    };
    let request = escalation::request(&mut tx, &ctx, id, &body.reason, &approvers)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(request)))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EscalationDecision {
    /// A note for whoever asked (needed to decline).
    #[serde(default)]
    pub note: Option<String>,
}

/// Approves the request waiting on a ticket, which escalates it. Needs
/// `ticket:escalate`.
#[utoipa::path(post, path = "/api/v1/tickets/{id}/escalation-request/approve", tag = "servicedesk",
    params(("id" = Uuid, Path)), request_body = EscalationDecision,
    responses((status = 200, body = Ticket), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn approve_escalation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EscalationDecision>,
) -> ApiResult<Json<Ticket>> {
    ticket_access(&state, &authed, id, permissions::TICKET_ESCALATE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            escalation::approve(tx, &ctx, id, body.note.as_deref()).await
        })
        .await?,
    ))
}

/// Declines the request waiting on a ticket, with a note for whoever
/// asked. Needs `ticket:escalate`.
#[utoipa::path(post, path = "/api/v1/tickets/{id}/escalation-request/decline", tag = "servicedesk",
    params(("id" = Uuid, Path)), request_body = EscalationDecision,
    responses((status = 200, body = EscalationRequest), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn decline_escalation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EscalationDecision>,
) -> ApiResult<Json<EscalationRequest>> {
    ticket_access(&state, &authed, id, permissions::TICKET_ESCALATE).await?;
    let ctx = authed.user.ctx.clone();
    let note = body.note.unwrap_or_default();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            escalation::decline(tx, &ctx, id, &note).await
        })
        .await?,
    ))
}

/// Withdraws your request waiting on a ticket. Needs `ticket:write`.
#[utoipa::path(delete, path = "/api/v1/tickets/{id}/escalation-request", tag = "servicedesk",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = EscalationRequest), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn withdraw_escalation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<EscalationRequest>> {
    ticket_access(&state, &authed, id, permissions::TICKET_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            escalation::withdraw(tx, &ctx, id).await
        })
        .await?,
    ))
}
