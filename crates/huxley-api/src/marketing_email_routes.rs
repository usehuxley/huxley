//! Campaign email (ADR-146).
//!
//! - `marketing:read` on the campaign: see its emails, their recipients and
//!   a preview.
//! - `marketing:manage` there: write, change, delete, test-send, schedule
//!   and cancel them.
//! - No sign-in, under `/hooks/marketing` (the token is the key, for one
//!   recipient of one email): the unsubscribe page (`GET` shows it and
//!   changes nothing; `POST` unsubscribes, or subscribes again), the
//!   one-click unsubscribe mail apps post (RFC 8058), and the open and click
//!   addresses when tracking is on.

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_marketing::consent::ConsentSource;
use huxley_marketing::email::{self, Email, EmailInput, Recipient};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::context::ClientInfo;
use crate::marketing_routes::{campaign_manager, campaign_reader, map, org_of, scoped};
use crate::{ApiError, ApiResult, AppState};

/// Under `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/marketing/campaigns/{id}/emails",
            get(list_emails).post(create_email),
        )
        .route(
            "/marketing/emails/{id}",
            get(get_email).put(update_email).delete(delete_email),
        )
        .route("/marketing/emails/{id}/recipients", get(email_recipients))
        .route("/marketing/emails/{id}/preview", get(preview_email))
        .route("/marketing/emails/{id}/test", post(test_email))
        .route("/marketing/emails/{id}/schedule", post(schedule_email))
        .route("/marketing/emails/{id}/cancel", post(cancel_email))
}

/// Outside the API: no sign-in or anti-forgery header.
pub fn hook_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/hooks/marketing/unsubscribe/{token}",
            get(unsubscribe_page).post(unsubscribe),
        )
        .route("/hooks/marketing/o/{token}", get(open_pixel))
        .route("/hooks/marketing/c/{token}/{n}", get(click))
}

async fn email_campaign(state: &AppState, id: Uuid) -> ApiResult<Uuid> {
    org_of(state, async |tx| email::campaign_of(tx, id).await).await
}

/// An email the caller can see: its scope.
async fn email_reader(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    let campaign = email_campaign(state, id).await?;
    campaign_reader(state, authed, campaign).await
}

async fn email_manager(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    let campaign = email_campaign(state, id).await?;
    campaign_manager(state, authed, campaign).await
}

/// A campaign's emails, newest first.
#[utoipa::path(get, path = "/api/v1/marketing/campaigns/{id}/emails", operation_id = "list_campaign_emails", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Email>)))]
pub async fn list_emails(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Email>>> {
    let scope = campaign_reader(&state, &authed, id).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| email::list(tx, id).await).await?,
    ))
}

/// A new draft.
#[utoipa::path(post, path = "/api/v1/marketing/campaigns/{id}/emails", operation_id = "create_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = EmailInput,
    responses((status = 201, body = Email), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EmailInput>,
) -> ApiResult<(StatusCode, Json<Email>)> {
    let scope = campaign_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    let e = scoped(&state, &scope, async |tx| {
        email::create(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(e)))
}

#[utoipa::path(get, path = "/api/v1/marketing/emails/{id}", operation_id = "get_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Email)))]
pub async fn get_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Email>> {
    let scope = email_reader(&state, &authed, id).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| email::get(tx, id).await).await?,
    ))
}

/// Changes a draft.
#[utoipa::path(put, path = "/api/v1/marketing/emails/{id}", operation_id = "update_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = EmailInput,
    responses((status = 200, body = Email), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EmailInput>,
) -> ApiResult<Json<Email>> {
    let scope = email_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            email::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes a draft or a cancelled email.
#[utoipa::path(delete, path = "/api/v1/marketing/emails/{id}", operation_id = "delete_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 204), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let scope = email_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| email::delete(tx, &ctx, id).await).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Who it went (or goes) to, and why any were skipped.
#[utoipa::path(get, path = "/api/v1/marketing/emails/{id}/recipients", operation_id = "list_campaign_email_recipients", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Recipient>)))]
pub async fn email_recipients(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Recipient>>> {
    let scope = email_reader(&state, &authed, id).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| email::recipients(tx, id).await).await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignEmailPreview {
    pub subject: String,
    /// The email as HTML, for the first member (or blank merge fields).
    pub html: String,
}

#[utoipa::path(get, path = "/api/v1/marketing/emails/{id}/preview", operation_id = "preview_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = CampaignEmailPreview)))]
pub async fn preview_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<CampaignEmailPreview>> {
    let scope = email_reader(&state, &authed, id).await?;
    let r = scoped(&state, &scope, async |tx| email::preview(tx, id).await).await?;
    Ok(Json(CampaignEmailPreview {
        subject: r.subject,
        html: r.html,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CampaignEmailTest {
    /// Where to send it; your own address if left out.
    #[serde(default)]
    pub to: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignEmailTestSent {
    pub to: String,
}

/// Sends it once to one address, marked [Test], with sample merge fields.
/// Unsubscribing from a test changes nothing.
#[utoipa::path(post, path = "/api/v1/marketing/emails/{id}/test", operation_id = "test_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = CampaignEmailTest,
    responses((status = 200, body = CampaignEmailTestSent), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn test_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CampaignEmailTest>,
) -> ApiResult<Json<CampaignEmailTestSent>> {
    let scope = email_manager(&state, &authed, id).await?;
    let to = match body.to.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(to) => to.to_owned(),
        None => authed.user.auth.user.email.clone(),
    };
    let Some(to) = huxley_marketing::normalize_email(&to) else {
        return Err(ApiError::validation().with_field_error("/to", "not an email address"));
    };
    let mailer = state.auth.marketing_mailer();
    let Some(public_url) = state.auth.public_url().map(str::to_owned) else {
        return Err(ApiError::validation()
            .with_detail("Set auth.public_url first: emails link back to Huxley."));
    };
    if !mailer.enabled() {
        return Err(ApiError::validation().with_detail("Set up email first (Settings → Email)."));
    }
    let message = scoped(&state, &scope, async |tx| {
        email::test_message(tx, id, &to, &public_url).await
    })
    .await?;
    mailer
        .send(message)
        .await
        .map_err(|e| ApiError::validation().with_detail(format!("The mail server said: {e}")))?;
    Ok(Json(CampaignEmailTestSent { to }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CampaignEmailSchedule {
    /// When to send it; now if left out.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub at: Option<OffsetDateTime>,
}

/// Sends it now or at a time. Recipients are worked out when it starts.
#[utoipa::path(post, path = "/api/v1/marketing/emails/{id}/schedule", operation_id = "schedule_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = CampaignEmailSchedule,
    responses((status = 200, body = Email), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn schedule_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CampaignEmailSchedule>,
) -> ApiResult<Json<Email>> {
    let scope = email_manager(&state, &authed, id).await?;
    if state.auth.public_url().is_none() {
        return Err(ApiError::validation()
            .with_detail("Set auth.public_url first: every email needs its unsubscribe link."));
    }
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            email::schedule(tx, &ctx, id, body.at).await
        })
        .await?,
    ))
}

/// Stops it; recipients not yet sent to are skipped.
#[utoipa::path(post, path = "/api/v1/marketing/emails/{id}/cancel", operation_id = "cancel_campaign_email", tag = "marketing",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Email), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn cancel_email(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Email>> {
    let scope = email_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| email::cancel(tx, &ctx, id).await).await?,
    ))
}

// ---------- the recipient's links (no sign-in) ----------

pub(crate) fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let esc = huxley_email::escape_html;
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <meta name=\"robots\" content=\"noindex\"><title>{t}</title>\
             <style>body{{font-family:system-ui,sans-serif;color:#1f2328;max-width:32rem;margin:4rem auto;padding:0 1rem;line-height:1.5}}\
             button{{font:inherit;padding:.5rem 1rem;border-radius:.5rem;border:1px solid #d0d7de;background:#1f6feb;color:#fff;cursor:pointer}}\
             button.secondary{{background:#fff;color:#1f2328}}</style></head>\
             <body><h1>{t}</h1>{body}</body></html>",
            t = esc(title)
        ),
    )
        .into_response()
}

fn gone() -> Response {
    page(
        StatusCode::NOT_FOUND,
        "Link Not Found",
        "<p>This link doesn't work any more. If you meant to unsubscribe, reply to the email and ask.</p>",
    )
}

/// The unsubscribe page. Opening it changes nothing (mail scanners open
/// links); the button posts.
pub async fn unsubscribe_page(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    crate::auth_routes::rate_limit(&state, &ctx).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let Ok(link) = email::by_token(&mut tx, &token).await else {
        return Ok(gone());
    };
    let out = email::unsubscribed(&mut tx, &link).await.map_err(map)?;
    let esc = huxley_email::escape_html;
    let who = esc(&link.masked());
    Ok(if out {
        page(
            StatusCode::OK,
            "You're Unsubscribed",
            &format!(
                "<p>{who} gets no more marketing email from us.</p>\
                 <form method=\"post\"><input type=\"hidden\" name=\"action\" value=\"resubscribe\">\
                 <button class=\"secondary\" type=\"submit\">Subscribe Again</button></form>"
            ),
        )
    } else {
        page(
            StatusCode::OK,
            "Unsubscribe",
            &format!(
                "<p>Stop marketing email to {who}? You'll still get email about your account and support.</p>\
                 <form method=\"post\"><input type=\"hidden\" name=\"action\" value=\"unsubscribe\">\
                 <button type=\"submit\">Unsubscribe</button></form>"
            ),
        )
    })
}

/// Unsubscribes (the page's button, or a mail app's one-click post with
/// `List-Unsubscribe=One-Click`), or subscribes again.
pub async fn unsubscribe(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
    body: axum::body::Bytes,
) -> ApiResult<Response> {
    crate::auth_routes::rate_limit(&state, &ctx).await?;
    let action = url::form_urlencoded::parse(&body)
        .find(|(k, _)| k == "action")
        .map(|(_, v)| v.into_owned());
    let again = action.as_deref() == Some("resubscribe");
    let one_click = action.is_none();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let Ok(link) = email::by_token(&mut tx, &token).await else {
        return Ok(gone());
    };
    if again {
        email::resubscribe(&mut tx, &link).await.map_err(map)?;
    } else {
        let source = if one_click {
            ConsentSource::OneClick
        } else {
            ConsentSource::EmailLink
        };
        email::unsubscribe(&mut tx, &link, source)
            .await
            .map_err(map)?;
    }
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    if one_click && !again {
        return Ok((
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "You're unsubscribed.\n",
        )
            .into_response());
    }
    let who = huxley_email::escape_html(&link.masked());
    Ok(if again {
        page(
            StatusCode::OK,
            "You're Subscribed",
            &format!("<p>{who} gets our marketing email again. Thanks.</p>"),
        )
    } else {
        page(
            StatusCode::OK,
            "You're Unsubscribed",
            &format!(
                "<p>{who} gets no more marketing email from us.</p>\
                 <form method=\"post\"><input type=\"hidden\" name=\"action\" value=\"resubscribe\">\
                 <button class=\"secondary\" type=\"submit\">Subscribe Again</button></form>"
            ),
        )
    })
}

/// A 1×1 transparent GIF.
const PIXEL: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

/// The open-tracking image: counts the first open, always answers the image.
pub async fn open_pixel(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    if let Ok(mut tx) = begin_scoped(&state.db, &OrgScope::System).await
        && email::opened(&mut tx, &token).await.is_ok()
    {
        let _ = tx.commit().await;
    }
    (
        [
            (header::CONTENT_TYPE, "image/gif"),
            (header::CACHE_CONTROL, "no-store, private"),
        ],
        PIXEL,
    )
        .into_response()
}

/// A tracked link: counts the first click and goes on to the link as it
/// was in the email.
pub async fn click(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path((token, n)): Path<(String, usize)>,
) -> ApiResult<Response> {
    crate::auth_routes::rate_limit(&state, &ctx).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let Ok(target) = email::clicked(&mut tx, &token, n).await else {
        return Ok(gone());
    };
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Redirect::to(&target).into_response())
}
