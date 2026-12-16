//! Announcements (ADR-135): staff send notifications by hand to other staff
//! and to client contacts in the portal.
//!
//! `notification:send` held at the top sends to staff; held at client
//! organizations (with the portal on there), to their contacts. A sender
//! sees the announcements whose client organizations are all in their
//! scope; a staff recipient can read the ones sent to them.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_core::{Cursor, PageRequest};
use huxley_db::{OrgScope, begin_scoped};
use huxley_notify::announcements::{self, Announcement, Audience, NewAnnouncement, PortalNotice};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::notification_routes::map_notify;
use crate::portal_routes::PortalAuthed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/announcements", get(list).post(send))
        .route("/announcements/options", get(options))
        .route("/announcements/audience", post(audience))
        .route("/announcements/{id}", get(get_one))
        .route("/announcements/{id}/expire", post(expire))
}

pub fn portal_routes() -> Router<AppState> {
    Router::new()
        .route("/notifications", get(portal_list))
        .route("/notifications/read-all", post(portal_read_all))
        .route("/notifications/{id}", get(portal_get))
        .route("/notifications/{id}/read", post(portal_read))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// The client organizations the caller may send to: where they hold
/// `notification:send` and the portal is on.
async fn client_orgs(state: &AppState, authed: &Authed) -> ApiResult<Vec<Uuid>> {
    match authed
        .module_scope(state, permissions::NOTIFICATION_SEND, huxley_portal::MODULE)
        .await?
    {
        OrgScope::Orgs(ids) => Ok(ids),
        OrgScope::System => Ok(Vec::new()),
    }
}

fn may_send_anywhere(authed: &Authed) -> bool {
    authed
        .principal
        .granted_anywhere()
        .contains(&permissions::NOTIFICATION_SEND)
}

/// Who may be chosen, as `send` checks it.
async fn check_audience(state: &AppState, authed: &Authed, a: &Audience) -> ApiResult<Vec<Uuid>> {
    if !may_send_anywhere(authed) {
        return Err(ApiError::forbidden());
    }
    if a.staff().is_some() {
        authed.require_instance(permissions::NOTIFICATION_SEND)?;
    }
    let allowed = if a.clients().is_some() {
        client_orgs(state, authed).await?
    } else {
        Vec::new()
    };
    Ok(allowed)
}

/// A sent announcement with its text as HTML.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementDetail {
    #[serde(flatten)]
    pub announcement: Announcement,
    /// The body rendered from markdown, safe to show.
    pub body_html: String,
    /// Whether the caller may see who it went to and end it (they could
    /// send it), rather than only being a recipient.
    pub can_manage: bool,
}

fn detail(mut announcement: Announcement, can_manage: bool) -> AnnouncementDetail {
    let body_html = huxley_knowledge::markdown::render(&announcement.body);
    if !can_manage {
        announcement.audience = serde_json::Value::Null;
    }
    AnnouncementDetail {
        announcement,
        body_html,
        can_manage,
    }
}

/// Sends an announcement to staff, client contacts in the portal, or both.
#[utoipa::path(post, path = "/api/v1/announcements", operation_id = "send_announcement",
    tag = "notifications", request_body = NewAnnouncement,
    responses(
        (status = 201, body = AnnouncementDetail),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn send(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewAnnouncement>,
) -> ApiResult<(StatusCode, Json<AnnouncementDetail>)> {
    let allowed = check_audience(&state, &authed, &body.audience).await?;
    let scope = authed.scope(&state).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let sent = announcements::send(&mut tx, &authed.user.ctx, &body, &allowed)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(detail(sent, true))))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AudienceCount {
    pub staff: usize,
    pub clients: usize,
}

/// How many people an audience reaches now, without sending anything.
#[utoipa::path(post, path = "/api/v1/announcements/audience", operation_id = "count_announcement_audience",
    tag = "notifications", request_body = Audience,
    responses((status = 200, body = AudienceCount), (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn audience(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<Audience>,
) -> ApiResult<Json<AudienceCount>> {
    let allowed = check_audience(&state, &authed, &body).await?;
    let scope = authed.scope(&state).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let staff = match body.staff() {
        Some(a) => announcements::staff_recipients(&mut tx, a)
            .await
            .map_err(map_notify)?
            .len(),
        None => 0,
    };
    let clients = match body.clients() {
        Some(a) => announcements::client_recipients(&mut tx, a, &allowed)
            .await
            .map_err(map_notify)?
            .len(),
        None => 0,
    };
    tx.commit().await.map_err(db_err)?;
    Ok(Json(AudienceCount { staff, clients }))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AnnouncementOption)]
pub struct AudienceOption {
    pub id: Uuid,
    pub name: String,
    /// An email address (people) or the parent's name (organizations).
    pub detail: Option<String>,
}

/// What the composer offers: staff choices only to those who may send to
/// staff, and the client organizations the caller may send to.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementOptions {
    pub staff: bool,
    pub teams: Vec<AudienceOption>,
    pub roles: Vec<AudienceOption>,
    pub users: Vec<AudienceOption>,
    pub clients: Vec<AudienceOption>,
}

#[utoipa::path(get, path = "/api/v1/announcements/options", operation_id = "announcement_options",
    tag = "notifications", responses((status = 200, body = AnnouncementOptions), (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn options(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<AnnouncementOptions>> {
    if !may_send_anywhere(&authed) {
        return Err(ApiError::forbidden());
    }
    let staff = authed
        .principal
        .can_instance(permissions::NOTIFICATION_SEND);
    let allowed = client_orgs(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let (teams, roles, users) = if staff {
        let teams =
            sqlx::query_as("SELECT id, name, NULL::text AS detail FROM teams ORDER BY lower(name)")
                .fetch_all(&mut *tx)
                .await
                .map_err(db_err)?;
        let roles =
            sqlx::query_as("SELECT id, name, NULL::text AS detail FROM roles ORDER BY lower(name)")
                .fetch_all(&mut *tx)
                .await
                .map_err(db_err)?;
        let users = sqlx::query_as(
            "SELECT id, display_name AS name, email AS detail FROM users \
              WHERE status = 'active' AND kind = 'human' ORDER BY lower(display_name)",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        (teams, roles, users)
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };
    let clients = sqlx::query_as(
        "SELECT o.id, o.name, p.name AS detail FROM organizations o \
           LEFT JOIN organizations p ON p.id = o.parent_id \
          WHERE o.id = ANY($1) AND o.kind = 'client' AND o.status = 'active' \
          ORDER BY lower(o.name)",
    )
    .bind(&allowed)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(AnnouncementOptions {
        staff,
        teams,
        roles,
        users,
        clients,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementParams {
    /// Page size, 1 to 200 (default 50).
    pub limit: Option<u32>,
    /// Opaque cursor from the previous page's `nextCursor`.
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementPage {
    pub items: Vec<Announcement>,
    pub next_cursor: Option<String>,
}

/// Sent announcements, newest first, with how many they reached and how
/// many have read them.
#[utoipa::path(get, path = "/api/v1/announcements", operation_id = "list_announcements",
    tag = "notifications", params(AnnouncementParams),
    responses((status = 200, body = AnnouncementPage), (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<AnnouncementParams>,
) -> ApiResult<Json<AnnouncementPage>> {
    if !may_send_anywhere(&authed) {
        return Err(ApiError::forbidden());
    }
    let page = PageRequest {
        limit: params.limit,
        cursor: params.cursor.map(Cursor::from),
    };
    let before: Option<Uuid> = page.cursor.as_ref().map(Cursor::decode).transpose()?;
    let limit = page.limit();
    let scope = authed.scope(&state).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let items = announcements::list(&mut tx, before, limit)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    let page = huxley_core::Page::from_overfetch(items, limit, |a| a.id);
    Ok(Json(AnnouncementPage {
        items: page.items,
        next_cursor: page.next_cursor.map(|c| c.as_str().to_owned()),
    }))
}

/// One announcement: for those who could send it (with who it went to), or
/// for a staff recipient (reading it marks their notification read).
#[utoipa::path(get, path = "/api/v1/announcements/{id}", operation_id = "get_announcement",
    tag = "notifications", params(("id" = Uuid, Path)),
    responses((status = 200, body = AnnouncementDetail), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_one(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AnnouncementDetail>> {
    let me = authed.user.auth.user.id;
    if may_send_anywhere(&authed) {
        let scope = authed.scope(&state).await?;
        let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
        let found = announcements::get(&mut tx, id).await;
        if let Ok(a) = found {
            announcements::mark_read_by(&mut tx, id, me)
                .await
                .map_err(map_notify)?;
            tx.commit().await.map_err(db_err)?;
            return Ok(Json(detail(a, true)));
        }
    }
    // A recipient: what was sent to them, whatever their scope.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    if !announcements::was_sent_to(&mut tx, id, me)
        .await
        .map_err(map_notify)?
    {
        return Err(ApiError::not_found());
    }
    let a = announcements::get(&mut tx, id).await.map_err(map_notify)?;
    announcements::mark_read_by(&mut tx, id, me)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail(a, false)))
}

/// Ends an announcement's portal banner now.
#[utoipa::path(post, path = "/api/v1/announcements/{id}/expire", operation_id = "expire_announcement",
    tag = "notifications", params(("id" = Uuid, Path)),
    responses((status = 200, body = AnnouncementDetail), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn expire(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AnnouncementDetail>> {
    if !may_send_anywhere(&authed) {
        return Err(ApiError::not_found());
    }
    let scope = authed.scope(&state).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let a = announcements::get(&mut tx, id).await.map_err(map_notify)?;
    // Staff-only announcements need the right to send to staff.
    if a.client_recipients == 0 {
        authed.require_instance(permissions::NOTIFICATION_SEND)?;
    }
    let a = announcements::expire(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail(a, true)))
}

/// An announcement in the portal, with its text as HTML.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalNotification {
    #[serde(flatten)]
    pub notice: PortalNotice,
    /// The body rendered from markdown, safe to show.
    pub body_html: String,
    /// Shown as a banner: unread and not expired.
    pub banner: bool,
}

impl From<PortalNotice> for PortalNotification {
    fn from(notice: PortalNotice) -> Self {
        let banner = notice.read_at.is_none()
            && notice
                .expires_at
                .is_none_or(|at| at > time::OffsetDateTime::now_utc());
        Self {
            body_html: huxley_knowledge::markdown::render(&notice.body),
            banner,
            notice,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalNotifications {
    pub items: Vec<PortalNotification>,
    pub unread_count: i64,
}

/// Announcements sent to the signed-in contact, newest first (the latest
/// 50).
#[utoipa::path(get, path = "/api/portal/v1/notifications", operation_id = "portal_notifications",
    tag = "portal", responses((status = 200, body = PortalNotifications)))]
pub async fn portal_list(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalNotifications>> {
    // Announcements also name other companies: only this account's copies
    // are read, in system scope.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let items = announcements::portal_list(&mut tx, authed.principal.account_id, 50)
        .await
        .map_err(map_notify)?;
    let unread_count = announcements::portal_unread(&mut tx, authed.principal.account_id)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalNotifications {
        items: items.into_iter().map(PortalNotification::from).collect(),
        unread_count,
    }))
}

#[utoipa::path(get, path = "/api/portal/v1/notifications/{id}", operation_id = "portal_notification",
    tag = "portal", params(("id" = Uuid, Path)),
    responses((status = 200, body = PortalNotification), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn portal_get(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PortalNotification>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let notice = announcements::portal_get(&mut tx, authed.principal.account_id, id)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(notice.into()))
}

/// Marks one read, which also dismisses its banner.
#[utoipa::path(post, path = "/api/portal/v1/notifications/{id}/read", operation_id = "portal_read_notification",
    tag = "portal", params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn portal_read(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = begin_scoped(&state.db, &authed.scope())
        .await
        .map_err(db_err)?;
    announcements::portal_mark_read(&mut tx, authed.principal.account_id, Some(id))
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Marks them all read.
#[utoipa::path(post, path = "/api/portal/v1/notifications/read-all", operation_id = "portal_read_all_notifications",
    tag = "portal", responses((status = 204)))]
pub async fn portal_read_all(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<StatusCode> {
    let mut tx = begin_scoped(&state.db, &authed.scope())
        .await
        .map_err(db_err)?;
    announcements::portal_mark_read(&mut tx, authed.principal.account_id, None)
        .await
        .map_err(map_notify)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}
