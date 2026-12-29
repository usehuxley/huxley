//! Secret requests (sc-325, ADR-148 amendment): the reverse of a secret
//! link. Staff send a client a link where they submit a password or a
//! small file, encrypted in their browser to the request's one-time key.
//!
//! Staff, under `/api/v1/secret-requests` (the `secret_links` module on at
//! the request's organization), with the same permissions as links:
//! - `secret_link:create` there: make requests, and see, reveal, close and
//!   delete your own;
//! - `secret_link:manage`: everyone's there;
//! - saving an answer to the vault also takes `vault:manage` there (and
//!   the `vault` module); naming a vault item when making one, `vault:read`.
//!
//! Public, under `/api/portal/v1/secret-requests/{token}` (no session; the
//! link is the credential, served by the portal's `/r/{token}` page):
//! reading what the page needs, and answering once. Unknown, answered and
//! ended requests all answer 404. Rate limited per client address, and
//! never cached.

use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_secret_links::requests::{self, Answer, Answered, NewRequest, RequestView};
use huxley_secret_links::{LinkError, MODULE};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::context::ClientInfo;
use crate::module_routes::{require_module, require_module_at};
use crate::portal_routes::PortalAuthed;
use crate::rate_limit::RateLimiter;
use crate::{ApiError, ApiResult, AppState};

/// Requests to request pages one client address may make a minute.
const PAGE_REQUESTS_PER_MINUTE: u32 = 30;
/// Answers one client address may send a minute.
const ANSWERS_PER_MINUTE: u32 = 10;
/// The largest answer: a file at the largest setting (10 MiB, base64
/// twice) and the rest.
const MAX_BODY: usize = 20 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_secret_requests).post(create_secret_request))
        .route(
            "/{id}",
            get(get_secret_request).delete(delete_secret_request),
        )
        .route("/{id}/reveal", post(reveal_secret_request))
        .route("/{id}/save", post(save_secret_request))
        .route("/{id}/close", post(close_secret_request))
}

pub fn portal_routes() -> Router<AppState> {
    Router::new().route(
        "/secret-requests/{token}",
        get(view_secret_request)
            .post(answer_secret_request)
            .layer(DefaultBodyLimit::max(MAX_BODY)),
    )
}

fn map(e: LinkError) -> ApiError {
    match e {
        LinkError::NotFound => ApiError::not_found(),
        LinkError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        LinkError::Crypto(e) => ApiError::internal(&e),
        LinkError::Db(e) => ApiError::internal(&e),
        LinkError::Sqlx(e) => ApiError::internal(&e),
    }
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, LinkError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope).await.map_err(db_err)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

/// Not cached, and no referrer from a page showing a secret.
fn private(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, private"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

async fn can(state: &AppState, authed: &Authed, permission: &str, org_id: Uuid) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let path = huxley_authz::org_path(&mut tx, org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(authed.principal.can_at_path(permission, &path))
}

/// A request the caller may act on: their own (with `secret_link:create`
/// there) or anyone's (with `secret_link:manage`). (its organization,
/// whether they manage there.)
async fn access(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<(Uuid, bool)> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let row: Option<(Uuid, Option<Uuid>)> =
        sqlx::query_as("SELECT org_id, created_by FROM secret_requests WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let (org_id, created_by) = row.ok_or_else(ApiError::not_found)?;
    require_module_at(state, MODULE, org_id).await?;
    let manage = can(state, authed, permissions::SECRET_LINK_MANAGE, org_id).await?;
    let mine = created_by.is_some() && created_by == authed.user.ctx.actor.id();
    let allowed =
        manage || (mine && can(state, authed, permissions::SECRET_LINK_CREATE, org_id).await?);
    if !allowed {
        return Err(ApiError::not_found());
    }
    Ok((org_id, manage))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestParams {
    /// Only this organization's requests.
    pub org_id: Option<Uuid>,
    /// Only requests made for this ticket.
    pub ticket_id: Option<Uuid>,
    /// Only requests made for this vault item.
    pub vault_item_id: Option<Uuid>,
    /// Only your own (even if you may see everyone's).
    #[serde(default)]
    pub mine: bool,
}

/// Your requests, and everyone's where you hold `secret_link:manage`,
/// newest first (at most 500). Never what was sent.
#[utoipa::path(get, path = "/api/v1/secret-requests", tag = "secret-links", params(SecretRequestParams),
    responses((status = 200, body = Vec<RequestView>)))]
pub async fn list_secret_requests(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<SecretRequestParams>,
) -> ApiResult<Json<Vec<RequestView>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::SECRET_LINK_CREATE, MODULE)
        .await?;
    let OrgScope::Orgs(managed) = authed
        .module_scope(&state, permissions::SECRET_LINK_MANAGE, MODULE)
        .await?
    else {
        return Err(ApiError::internal(&"unexpected scope"));
    };
    let scope = match scope {
        OrgScope::Orgs(mut ids) => {
            ids.extend(managed.iter().copied());
            ids.sort_unstable();
            ids.dedup();
            OrgScope::Orgs(ids)
        }
        system @ OrgScope::System => system,
    };
    let me = authed.user.ctx.actor.id();
    let filter = requests::Filter {
        org_id: params.org_id,
        ticket_id: params.ticket_id,
        vault_item_id: params.vault_item_id,
        created_by: if params.mine { me } else { None },
        limit: 500,
    };
    let all = scoped(&state, &scope, async |tx| requests::list(tx, &filter).await).await?;
    Ok(Json(
        all.into_iter()
            .filter(|r| managed.contains(&r.org_id) || (me.is_some() && r.created_by == me))
            .collect(),
    ))
}

/// A new request: send the client `url`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatedSecretRequest {
    pub request: RequestView,
    /// The link to the request's page. Shown once: only its hash is kept.
    pub url: String,
}

/// The portal address requests at `org_id` go to, or a 409 saying what to
/// set.
async fn request_base(state: &AppState, org_id: Uuid) -> ApiResult<String> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let base = huxley_secret_links::portal_base(
        &mut tx,
        org_id,
        state.config.portal_public_url.as_deref(),
    )
    .await;
    tx.commit().await.map_err(db_err)?;
    base.ok_or_else(|| {
        ApiError::conflict(
            "Secret requests open in the client portal: set its address (http.portal_public_url) or the organization's portal domain first.",
        )
    })
}

/// Makes a request (`secret_link:create` at its organization; naming a
/// vault item also takes `vault:read` there).
#[utoipa::path(post, path = "/api/v1/secret-requests", tag = "secret-links", request_body = NewRequest,
    responses((status = 201, body = CreatedSecretRequest),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_secret_request(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewRequest>,
) -> ApiResult<Response> {
    require_module_at(&state, MODULE, body.org_id).await?;
    authed
        .require_at(&state, permissions::SECRET_LINK_CREATE, body.org_id)
        .await?;
    if body.vault_item_id.is_some() {
        authed
            .require_at(&state, permissions::VAULT_READ, body.org_id)
            .await?;
    }
    let base = request_base(&state, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let crypto = state.crypto.clone();
    // The caller's scope: the contact may be at an organization below.
    let scope = authed.scope(&state).await?;
    let created = scoped(&state, &scope, async |tx| {
        requests::create(tx, &ctx, &crypto, &body).await
    })
    .await?;
    Ok(private(
        (
            StatusCode::CREATED,
            Json(CreatedSecretRequest {
                url: requests::url(&base, &created.token),
                request: created.request,
            }),
        )
            .into_response(),
    ))
}

/// A request, with what you may do with it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SecretRequestDetail {
    #[serde(flatten)]
    pub request: RequestView,
    /// Whether you hold `secret_link:manage` there.
    pub can_manage: bool,
    /// Whether you may save the answer to the vault (`vault:manage` there,
    /// the `vault` module on).
    pub can_save: bool,
    /// Whether you have revealed the answer (sc-378). Saving it to the
    /// vault takes your own reveal first.
    pub revealed_by_you: bool,
}

async fn can_save(state: &AppState, authed: &Authed, org_id: Uuid) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let on = huxley_modules::is_active_at(&mut tx, huxley_vault::MODULE, org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(on && can(state, authed, permissions::VAULT_MANAGE, org_id).await?)
}

/// A request (never what was sent).
#[utoipa::path(get, path = "/api/v1/secret-requests/{id}", tag = "secret-links", params(("id" = Uuid, Path)),
    responses((status = 200, body = SecretRequestDetail), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_secret_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<SecretRequestDetail>> {
    let (org_id, can_manage) = access(&state, &authed, id).await?;
    let user = authed.user.ctx.actor.id();
    let (request, revealed_by_you) = scoped(&state, &OrgScope::Orgs(vec![org_id]), async |tx| {
        let request = requests::get(&mut *tx, id).await?;
        let revealed = match user {
            Some(user) => requests::revealed_by(tx, id, user).await?,
            None => false,
        };
        Ok((request, revealed))
    })
    .await?;
    Ok(Json(SecretRequestDetail {
        request,
        can_manage,
        can_save: can_save(&state, &authed, org_id).await?,
        revealed_by_you,
    }))
}

/// A file in an answer.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevealedFile {
    pub name: String,
    #[serde(rename = "type")]
    pub content_type: String,
    /// Base64.
    pub data: String,
}

/// What the client sent.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevealedSecretRequest {
    pub text: Option<String>,
    pub file: Option<RevealedFile>,
}

/// Reveals what the client sent (audited as `secret_request.revealed`).
/// It stays until it's saved to the vault, the request is closed or
/// deleted, or the settings' `keepReceivedDays` pass (30 by default).
#[utoipa::path(post, path = "/api/v1/secret-requests/{id}/reveal", tag = "secret-links", params(("id" = Uuid, Path)),
    responses((status = 200, body = RevealedSecretRequest), (status = 404, description = "Not yours, or nothing to reveal", body = ApiError, content_type = "application/problem+json")))]
pub async fn reveal_secret_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    let (org_id, _) = access(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    let crypto = state.crypto.clone();
    let plain = scoped(&state, &OrgScope::Orgs(vec![org_id]), async |tx| {
        requests::reveal(tx, &ctx, &crypto, id).await
    })
    .await?;
    Ok(private(
        Json(RevealedSecretRequest {
            text: plain.text,
            file: plain.file.map(|f| RevealedFile {
                name: f.name,
                content_type: f.content_type,
                data: STANDARD.encode(&f.data),
            }),
        })
        .into_response(),
    ))
}

/// Where to save an answer.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveSecretRequest {
    /// A new item's name (a request not made for a vault item). Default:
    /// the request's label.
    #[serde(default)]
    pub name: Option<String>,
    /// A new item's kind (`login`, `api_key`, `wifi`, `note`, `other`).
    /// Default `other`.
    #[serde(default)]
    pub kind: Option<String>,
}

/// The vault item an answer was saved to.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SavedSecretRequest {
    pub vault_item_id: Uuid,
    pub request: RequestView,
}

/// Refuses (409) unless the acting person has revealed request `id`'s
/// answer themselves (sc-378): someone else's reveal doesn't count.
async fn require_revealed(
    conn: &mut sqlx::PgConnection,
    ctx: &huxley_core::RequestContext,
    id: Uuid,
) -> ApiResult<()> {
    let revealed = match ctx.actor.id() {
        Some(user) => requests::revealed_by(conn, id, user).await.map_err(map)?,
        None => false,
    };
    if revealed {
        Ok(())
    } else {
        Err(ApiError::conflict(
            "Reveal the answer first: you can save it to the vault only after you've revealed it yourself.",
        ))
    }
}

/// Why an ended request's answer can't be saved (409): it's deleted
/// when a request ends.
fn gone(reason: Option<&str>) -> ApiError {
    ApiError::conflict(match reason {
        Some("saved") => "It's already been saved to the vault.",
        Some("time") => "Nothing came before the request ran out, so there's nothing to save.",
        _ => {
            "The answer is gone: it was deleted when the request ended. Send a new request to get it again."
        }
    })
}

/// Saves what the client sent to the vault, then deletes it from the
/// request (which ends). Text becomes the item's secret; a file becomes
/// the item's file (sc-344), sealed the same way. A request made for a
/// vault item replaces what that item holds; any other makes a new item
/// at the request's organization. Takes `vault:manage` there, and a
/// person: workflows can't save answers. You must have revealed the answer
/// yourself first (sc-378); someone else's reveal doesn't count.
#[utoipa::path(post, path = "/api/v1/secret-requests/{id}/save", tag = "secret-links", params(("id" = Uuid, Path)),
    request_body = SaveSecretRequest,
    responses((status = 200, body = SavedSecretRequest),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, description = "You haven't revealed the answer, or the request has ended and its answer is gone", body = ApiError, content_type = "application/problem+json"),
              (status = 422, description = "Nothing to save", body = ApiError, content_type = "application/problem+json")))]
pub async fn save_secret_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    body: Option<Json<SaveSecretRequest>>,
) -> ApiResult<Json<SavedSecretRequest>> {
    let (org_id, _) = access(&state, &authed, id).await?;
    require_module_at(&state, huxley_vault::MODULE, org_id).await?;
    authed
        .require_at(&state, permissions::VAULT_MANAGE, org_id)
        .await?;
    let Json(body) = body.unwrap_or_default();
    let ctx = authed.user.ctx.clone();
    let crypto = state.crypto.clone();
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org_id]))
        .await
        .map_err(db_err)?;
    let request = requests::get(&mut tx, id).await.map_err(map)?;
    match request.state.as_str() {
        "received" => require_revealed(&mut tx, &ctx, id).await?,
        "closed" => return Err(gone(request.closed_reason.as_deref())),
        _ => {}
    }
    let plain = requests::take(&mut tx, &crypto, id).await.map_err(map)?;
    let text = plain.text.filter(|t| !t.is_empty());
    let file = plain.file;
    if text.is_none() && file.is_none() {
        return Err(
            ApiError::validation().with_field_error("/text", "They didn't send anything to save.")
        );
    }
    let vault_err = crate::vault_routes::map;
    let item = if let Some(item) = request.vault_item_id {
        let current = huxley_vault::get(&mut tx, item).await.map_err(vault_err)?;
        if text.is_some() {
            huxley_vault::update(
                &mut tx,
                &ctx,
                &crypto,
                item,
                &huxley_vault::ItemChanges {
                    version: current.version,
                    secret: text,
                    ..Default::default()
                },
            )
            .await
            .map_err(vault_err)?;
        }
        item
    } else {
        let name = body
            .name
            .filter(|n| !n.trim().is_empty())
            .or_else(|| Some(request.label.clone()).filter(|l| !l.is_empty()))
            .unwrap_or_else(|| "Sent by the client".to_owned());
        huxley_vault::create(
            &mut tx,
            &ctx,
            &crypto,
            &huxley_vault::ItemInput {
                org_id,
                name,
                kind: Some(body.kind.unwrap_or_else(|| "other".into())),
                notes: Some(format!(
                    "Sent by the client with a secret request{}.",
                    if request.message.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", request.message)
                    }
                )),
                secret: text,
                ..Default::default()
            },
        )
        .await
        .map_err(vault_err)?
        .id
    };
    if let Some(file) = &file {
        huxley_vault::set_file(
            &mut tx,
            &ctx,
            &crypto,
            item,
            huxley_vault::NewFile {
                name: &file.name,
                content_type: &file.content_type,
                data: &file.data,
            },
        )
        .await
        .map_err(vault_err)?;
    }
    requests::saved(&mut tx, &ctx, id, item)
        .await
        .map_err(map)?;
    let request = requests::get(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(SavedSecretRequest {
        vault_item_id: item,
        request,
    }))
}

/// Closes a request now: its link stops working and anything sent is
/// deleted.
#[utoipa::path(post, path = "/api/v1/secret-requests/{id}/close", tag = "secret-links", params(("id" = Uuid, Path)),
    responses((status = 200, body = RequestView)))]
pub async fn close_secret_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RequestView>> {
    let (org_id, _) = access(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::Orgs(vec![org_id]), async |tx| {
            requests::close(tx, &ctx, id).await
        })
        .await?,
    ))
}

/// Deletes a request and anything sent; the audit log keeps what
/// happened.
#[utoipa::path(delete, path = "/api/v1/secret-requests/{id}", tag = "secret-links", params(("id" = Uuid, Path)),
    responses((status = 204)))]
pub async fn delete_secret_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let (org_id, _) = access(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::Orgs(vec![org_id]), async |tx| {
        requests::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// The request's page (public)

async fn limited(
    state: &AppState,
    ctx: &huxley_core::RequestContext,
    scope: &'static str,
    per_minute: u32,
) -> ApiResult<()> {
    let limiter = RateLimiter::new(state.db.clone(), scope, per_minute, Duration::from_mins(1));
    if let Some(ip) = ctx.ip
        && !limiter.check(ip).await
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many requests",
        )
        .with_detail("Wait a minute and try again."));
    }
    Ok(())
}

/// The open request for `token`, with its module on.
async fn found(state: &AppState, token: &str) -> ApiResult<requests::Found> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = requests::lookup(&mut tx, token).await.map_err(map)?;
    let on = huxley_modules::is_active_at(&mut tx, MODULE, found.org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    if !on {
        return Err(ApiError::not_found());
    }
    Ok(found)
}

fn viewer(authed: Option<&PortalAuthed>) -> Option<huxley_secret_links::Viewer> {
    authed.map(|a| huxley_secret_links::Viewer {
        account_id: a.principal.account_id,
        contact_id: a.principal.contact_id,
    })
}

/// What a request's page shows: who's asking and for what, and the key
/// to encrypt the answer to.
#[utoipa::path(get, path = "/api/portal/v1/secret-requests/{token}", operation_id = "view_secret_request", tag = "secret-links",
    params(("token" = String, Path)),
    responses((status = 200, body = requests::PublicView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn view_secret_request(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    authed: Option<PortalAuthed>,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    limited(&state, &ctx, "secret_requests", PAGE_REQUESTS_PER_MINUTE).await?;
    let found = found(&state, &token).await?;
    let who = viewer(authed.as_ref());
    let view = scoped(&state, &OrgScope::System, async |tx| {
        requests::public_view(tx, found, who).await
    })
    .await?;
    Ok(private(Json(view).into_response()))
}

/// Answers a request, once: the answer must already be encrypted by the
/// browser to the request's key. 401 `sign-in-required` and 403
/// `wrong-contact` when it's for a particular contact.
#[utoipa::path(post, path = "/api/portal/v1/secret-requests/{token}", operation_id = "answer_secret_request", tag = "secret-links",
    params(("token" = String, Path)), request_body = Answer,
    responses((status = 204, description = "Received"),
              (status = 401, body = ApiError, content_type = "application/problem+json"),
              (status = 403, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn answer_secret_request(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    authed: Option<PortalAuthed>,
    Path(token): Path<String>,
    Json(body): Json<Answer>,
) -> ApiResult<Response> {
    limited(&state, &ctx, "secret_requests_answer", ANSWERS_PER_MINUTE).await?;
    let found = found(&state, &token).await?;
    let who = viewer(authed.as_ref());
    let crypto = state.crypto.clone();
    let answered = scoped(&state, &OrgScope::Orgs(vec![found.org_id]), async |tx| {
        requests::submit(tx, &ctx, &crypto, found, &body, who).await
    })
    .await?;
    match answered {
        Answered::Received => Ok(private(StatusCode::NO_CONTENT.into_response())),
        Answered::SignInRequired => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "sign-in-required",
            "Sign in to the portal to answer this request",
        )),
        Answered::WrongContact => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong-contact",
            "This request is for someone else",
        )
        .with_detail("Sign in to the portal as the person it was sent to.")),
    }
}
