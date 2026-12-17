//! Portal email preferences (ADR-135 addendum, sc-166).
//!
//! - A signed-in contact reads and sets them:
//!   `/api/portal/v1/me/email-preferences`.
//! - The manage link in each email (no sign-in; the token is the key, for
//!   one account and one kind of email): `/api/portal/v1/email-preferences/{token}`.
//! - Mail apps' one-click unsubscribe (RFC 8058) from the
//!   `List-Unsubscribe` header: `POST /hooks/email/unsubscribe/{token}`,
//!   outside the portal API because mail providers send no anti-forgery
//!   header. A `GET` there goes to the manage page in the portal.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use huxley_notify::portal_email::{self, Link, Preference};
use huxley_portal::branding::Branding;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::context::ClientInfo;
use crate::notification_routes::map_notify;
use crate::portal_routes::PortalAuthed;
use crate::portal_routes::map as portal_error;
use crate::{ApiError, ApiResult, AppState};

/// Under `/api/portal/v1`.
pub fn portal_routes() -> axum::Router<AppState> {
    axum::Router::new()
        .route(
            "/me/email-preferences",
            get(my_preferences).put(set_my_preferences),
        )
        .route(
            "/email-preferences/{token}",
            get(link_preference).put(set_link_preference),
        )
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalEmailPreferences {
    pub items: Vec<Preference>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortalEmailChoice {
    pub kind: String,
    pub email: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetPortalEmailPreferences {
    /// The kinds to change; others stay as they are.
    pub preferences: Vec<PortalEmailChoice>,
}

/// Records a change in the audit log.
async fn audit_change(
    conn: &mut sqlx::PgConnection,
    ctx: &RequestContext,
    account_id: Uuid,
    org_id: Uuid,
    changes: &[(String, bool)],
    via: &str,
) -> ApiResult<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let details: serde_json::Map<String, serde_json::Value> = changes
        .iter()
        .map(|(kind, email)| (kind.clone(), json!(email)))
        .collect();
    audit::record(
        conn,
        ctx,
        AuditRecord::new("portal.email_preferences_changed")
            .org(org_id)
            .target("portal_account", account_id)
            .details(json!({ "email": details, "via": via })),
    )
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Which kinds of portal email you get. Turning one off doesn't hide
/// anything in the portal.
#[utoipa::path(get, path = "/api/portal/v1/me/email-preferences", operation_id = "portal_email_preferences",
    tag = "portal", responses((status = 200, body = PortalEmailPreferences)))]
pub async fn my_preferences(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalEmailPreferences>> {
    let mut tx = begin_scoped(&state.db, &authed.scope())
        .await
        .map_err(db_err)?;
    let items = portal_email::preferences(&mut tx, authed.principal.account_id)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalEmailPreferences { items }))
}

/// Turns kinds of portal email on or off.
#[utoipa::path(put, path = "/api/portal/v1/me/email-preferences", operation_id = "portal_set_email_preferences",
    tag = "portal", request_body = SetPortalEmailPreferences,
    responses((status = 200, body = PortalEmailPreferences),
        (status = 404, description = "An unknown kind", body = ApiError, content_type = "application/problem+json")))]
pub async fn set_my_preferences(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Json(body): Json<SetPortalEmailPreferences>,
) -> ApiResult<Json<PortalEmailPreferences>> {
    let account = authed.principal.account_id;
    let mut tx = begin_scoped(&state.db, &authed.scope())
        .await
        .map_err(db_err)?;
    let before = portal_email::preferences(&mut tx, account)
        .await
        .map_err(map_notify)?;
    let mut changes = Vec::new();
    for choice in &body.preferences {
        portal_email::set(&mut tx, account, &choice.kind, choice.email)
            .await
            .map_err(map_notify)?;
        if before
            .iter()
            .any(|p| p.kind.key == choice.kind && p.email != choice.email)
        {
            changes.push((choice.kind.clone(), choice.email));
        }
    }
    audit_change(
        &mut tx,
        &authed.ctx,
        account,
        authed.principal.org_id,
        &changes,
        "portal",
    )
    .await?;
    let items = portal_email::preferences(&mut tx, account)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalEmailPreferences { items }))
}

/// A manage link's page: the one kind of email it's for, and whether its
/// recipient gets it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalEmailLink {
    pub preference: Preference,
    /// The recipient's address, mostly hidden.
    pub masked_email: String,
    pub company: String,
    pub branding: Branding,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetPortalEmailLink {
    pub email: bool,
}

async fn link_by_token(state: &AppState, token: &str) -> ApiResult<Link> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let link = portal_email::by_token(&mut tx, token)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(link)
}

async fn link_view(state: &AppState, link: &Link) -> ApiResult<PortalEmailLink> {
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![link.org_id]))
        .await
        .map_err(db_err)?;
    let preference = portal_email::preferences(&mut tx, link.account_id)
        .await
        .map_err(map_notify)?
        .into_iter()
        .find(|p| p.kind.key == link.kind)
        .ok_or_else(ApiError::not_found)?;
    tx.commit().await.map_err(db_err)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let branding = huxley_portal::branding::at(&mut tx, link.org_id)
        .await
        .map_err(portal_error)?;
    tx.commit().await.map_err(db_err)?;
    Ok(PortalEmailLink {
        preference,
        masked_email: link.masked_email(),
        company: branding.name.clone(),
        branding,
    })
}

/// Sets the link's kind of email on or off for its recipient, recording
/// a change.
async fn set_by_link(
    state: &AppState,
    ctx: &RequestContext,
    link: &Link,
    email: bool,
    via: &str,
) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![link.org_id]))
        .await
        .map_err(db_err)?;
    let was = portal_email::wants(&mut tx, link.account_id, &link.kind)
        .await
        .map_err(map_notify)?;
    portal_email::set(&mut tx, link.account_id, &link.kind, email)
        .await
        .map_err(map_notify)?;
    if was != email {
        audit_change(
            &mut tx,
            ctx,
            link.account_id,
            link.org_id,
            &[(link.kind.clone(), email)],
            via,
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// The kind of email a manage link is for (no sign-in: the link is the
/// key). Any link that isn't valid, or has expired, is not found.
#[utoipa::path(get, path = "/api/portal/v1/email-preferences/{token}", operation_id = "get_email_link",
    tag = "portal", params(("token" = String, Path)),
    responses((status = 200, body = PortalEmailLink), (status = 404)))]
pub async fn link_preference(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Json<PortalEmailLink>> {
    crate::auth_routes::rate_limit(&state, &ctx).await?;
    let link = link_by_token(&state, &token).await?;
    Ok(Json(link_view(&state, &link).await?))
}

/// Turns a manage link's kind of email off (or back on) for its recipient.
#[utoipa::path(put, path = "/api/portal/v1/email-preferences/{token}", operation_id = "set_email_link",
    tag = "portal", params(("token" = String, Path)), request_body = SetPortalEmailLink,
    responses((status = 200, body = PortalEmailLink), (status = 404)))]
pub async fn set_link_preference(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
    Json(body): Json<SetPortalEmailLink>,
) -> ApiResult<Json<PortalEmailLink>> {
    crate::auth_routes::rate_limit(&state, &ctx).await?;
    let link = link_by_token(&state, &token).await?;
    set_by_link(&state, &ctx, &link, body.email, "email_link").await?;
    Ok(Json(link_view(&state, &link).await?))
}

/// One-click unsubscribe (RFC 8058) from an email's `List-Unsubscribe`
/// header: turns that kind of email off for its recipient. No sign-in or
/// anti-forgery header: the link is the key, and it can only turn email
/// off.
#[utoipa::path(post, path = "/hooks/email/unsubscribe/{token}", operation_id = "email_one_click_unsubscribe",
    tag = "portal", params(("token" = String, Path)),
    responses((status = 200, description = "Unsubscribed"), (status = 404)))]
pub async fn one_click(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    crate::auth_routes::rate_limit(&state, &ctx).await?;
    let link = link_by_token(&state, &token).await?;
    set_by_link(&state, &ctx, &link, false, "one_click").await?;
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "You're unsubscribed.\n",
    )
        .into_response())
}

/// A mail app that opens the `List-Unsubscribe` address instead of posting
/// to it: on to the manage page in the portal.
pub async fn one_click_page(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    crate::auth_routes::rate_limit(&state, &ctx).await?;
    let link = link_by_token(&state, &token).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let base = huxley_notify::announcements::portal_base(
        &mut tx,
        link.org_id,
        state.config.portal_public_url.as_deref(),
    )
    .await;
    tx.commit().await.map_err(db_err)?;
    let Some(base) = base else {
        return Err(ApiError::not_found());
    };
    Ok((
        StatusCode::SEE_OTHER,
        [(
            header::LOCATION,
            format!("{base}/email-preferences/{token}"),
        )],
    )
        .into_response())
}
