//! Secret links (sc-319, ADR-148): one-time links for a password or a
//! small file.
//!
//! Staff, under `/api/v1/secret-links` (the `secret_links` module on at
//! the link's organization):
//! - `secret_link:create` there: make links, and see, expire and delete
//!   your own. The browser encrypts the payload; the key never reaches
//!   Huxley, so the response's `url` has no `#key`: the browser adds it.
//! - `secret_link:manage`: everyone's links there.
//! - `secret_link:configure` (instance): Settings → Secret Links.
//!
//! Public, under `/api/portal/v1/secret-links/{token}` (no session; the
//! link is the credential, served by the portal's `/s/{token}` page):
//! reading what the page needs uses no view; `open` checks the passphrase
//! and the contact and hands out the encrypted payload. Unknown, used up
//! and expired links all answer 404. Rate limited per client address, and
//! never cached.

use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_secret_links::{self as links, LinkError, LinkView, MODULE, NewLink, Opened, Settings};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::context::ClientInfo;
use crate::module_routes::{require_module, require_module_at};
use crate::portal_routes::PortalAuthed;
use crate::rate_limit::RateLimiter;
use crate::{ApiError, ApiResult, AppState};

/// Requests to secret link pages one client address may make a minute.
const PAGE_REQUESTS_PER_MINUTE: u32 = 30;
/// Tries at opening (passphrases included) one client address may make a
/// minute.
const OPENS_PER_MINUTE: u32 = 10;
/// The largest request: a payload at the largest file setting (10 MiB,
/// base64 twice) and the rest.
const MAX_BODY: usize = 20 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/",
            get(list_secret_links)
                .post(create_secret_link)
                .layer(DefaultBodyLimit::max(MAX_BODY)),
        )
        .route(
            "/settings",
            get(get_secret_link_settings).put(update_secret_link_settings),
        )
        .route("/{id}", get(get_secret_link).delete(delete_secret_link))
        .route("/{id}/expire", post(expire_secret_link))
}

pub fn portal_routes() -> Router<AppState> {
    Router::new()
        .route("/secret-links/{token}", get(view_secret_link))
        .route("/secret-links/{token}/open", post(open_secret_link))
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

/// A link the caller may act on: their own (with `secret_link:create`
/// there) or anyone's (with `secret_link:manage`). The scope to work in.
async fn access(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<(OrgScope, bool)> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let row: Option<(Uuid, Option<Uuid>)> =
        sqlx::query_as("SELECT org_id, created_by FROM secret_links WHERE id = $1")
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
    Ok((OrgScope::Orgs(vec![org_id]), manage))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct SecretLinkParams {
    /// Only this organization's links.
    pub org_id: Option<Uuid>,
    /// Only links made for this ticket.
    pub ticket_id: Option<Uuid>,
    /// Only links that can still be opened.
    #[serde(default)]
    pub live: bool,
    /// Only your own (even if you may see everyone's).
    #[serde(default)]
    pub mine: bool,
}

/// Your links, and everyone's where you hold `secret_link:manage`, newest
/// first (at most 500).
#[utoipa::path(get, path = "/api/v1/secret-links", tag = "secret-links", params(SecretLinkParams),
    responses((status = 200, body = Vec<LinkView>)))]
pub async fn list_secret_links(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<SecretLinkParams>,
) -> ApiResult<Json<Vec<LinkView>>> {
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
    // Where you manage links, but don't make them: still yours to see.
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
    let filter = links::Filter {
        org_id: params.org_id,
        ticket_id: params.ticket_id,
        created_by: if params.mine { me } else { None },
        live: params.live,
        limit: 500,
    };
    let all = scoped(&state, &scope, async |tx| links::list(tx, &filter).await).await?;
    Ok(Json(
        all.into_iter()
            .filter(|l| managed.contains(&l.org_id) || (me.is_some() && l.created_by == me))
            .collect(),
    ))
}

/// A new link: give it to the person with the key the browser kept, as
/// `{url}#{key}`.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatedSecretLink {
    pub link: LinkView,
    /// The link without its key. Shown once: only its hash is kept.
    pub url: String,
}

/// The portal address links at `org_id` go to, or a 409 saying what to set.
async fn link_base(state: &AppState, org_id: Uuid) -> ApiResult<String> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let base = links::portal_base(&mut tx, org_id, state.config.portal_public_url.as_deref()).await;
    tx.commit().await.map_err(db_err)?;
    base.ok_or_else(|| {
        ApiError::conflict(
            "Secret links open in the client portal: set its address (http.portal_public_url) or the organization's portal domain first.",
        )
    })
}

/// Makes a link (`secret_link:create` at its organization). The payload
/// must already be encrypted by the browser.
#[utoipa::path(post, path = "/api/v1/secret-links", tag = "secret-links", request_body = NewLink,
    responses((status = 201, body = CreatedSecretLink),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_secret_link(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewLink>,
) -> ApiResult<Response> {
    require_module_at(&state, MODULE, body.org_id).await?;
    authed
        .require_at(&state, permissions::SECRET_LINK_CREATE, body.org_id)
        .await?;
    if body.vault_item_id.is_some() {
        authed
            .require_at(&state, permissions::VAULT_REVEAL, body.org_id)
            .await?;
    }
    let base = link_base(&state, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let crypto = state.crypto.clone();
    // The caller's scope: the contact may be at an organization below.
    let scope = authed.scope(&state).await?;
    let created = scoped(&state, &scope, async |tx| {
        links::create(tx, &ctx, &crypto, &body, None).await
    })
    .await?;
    Ok(private(
        (
            StatusCode::CREATED,
            Json(CreatedSecretLink {
                url: links::url(&base, &created.token, None),
                link: created.link,
            }),
        )
            .into_response(),
    ))
}

/// A link with who opened it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SecretLinkDetail {
    #[serde(flatten)]
    pub link: LinkView,
    pub live: bool,
    /// Openings and refused tries, oldest first.
    pub opened: Vec<links::View>,
    /// Whether you hold `secret_link:manage` there.
    pub can_manage: bool,
}

/// A link, with each time it was opened (or a try was refused).
#[utoipa::path(get, path = "/api/v1/secret-links/{id}", tag = "secret-links", params(("id" = Uuid, Path)),
    responses((status = 200, body = SecretLinkDetail), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_secret_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<SecretLinkDetail>> {
    let (scope, can_manage) = access(&state, &authed, id).await?;
    let (link, opened) = scoped(&state, &scope, async |tx| {
        Ok((links::get(tx, id).await?, links::views(tx, id).await?))
    })
    .await?;
    Ok(Json(SecretLinkDetail {
        live: link.is_live(),
        link,
        opened,
        can_manage,
    }))
}

/// Expires a link now: its payload is deleted and it can't be opened.
#[utoipa::path(post, path = "/api/v1/secret-links/{id}/expire", tag = "secret-links", params(("id" = Uuid, Path)),
    responses((status = 200, body = LinkView)))]
pub async fn expire_secret_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<LinkView>> {
    let (scope, _) = access(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| links::expire(tx, &ctx, id).await).await?,
    ))
}

/// Deletes a link and its record of openings; the audit log keeps what
/// happened.
#[utoipa::path(delete, path = "/api/v1/secret-links/{id}", tag = "secret-links", params(("id" = Uuid, Path)),
    responses((status = 204)))]
pub async fn delete_secret_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let (scope, _) = access(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| links::delete(tx, &ctx, id).await).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The defaults and limits for new links.
#[utoipa::path(get, path = "/api/v1/secret-links/settings", tag = "secret-links",
    responses((status = 200, body = Settings)))]
pub async fn get_secret_link_settings(
    State(state): State<AppState>,
    _authed: Authed,
) -> ApiResult<Json<Settings>> {
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            links::settings(tx).await
        })
        .await?,
    ))
}

/// Changes the defaults and limits (`secret_link:configure`). Links
/// already made keep theirs.
#[utoipa::path(put, path = "/api/v1/secret-links/settings", tag = "secret-links", request_body = Settings,
    responses((status = 200, body = Settings), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_secret_link_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<Settings>,
) -> ApiResult<Json<Settings>> {
    authed.require_instance(permissions::SECRET_LINK_CONFIGURE)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            links::update_settings(tx, &ctx, &body).await
        })
        .await?,
    ))
}

// ---------------------------------------------------------------------------
// The link's page (public)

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

/// The live link for `token`, with its module on.
async fn found(state: &AppState, token: &str) -> ApiResult<links::Found> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = links::lookup(&mut tx, token).await.map_err(map)?;
    let on = huxley_modules::is_active_at(&mut tx, MODULE, found.org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    if !on {
        return Err(ApiError::not_found());
    }
    Ok(found)
}

fn viewer(authed: Option<&PortalAuthed>) -> Option<links::Viewer> {
    authed.map(|a| links::Viewer {
        account_id: a.principal.account_id,
        contact_id: a.principal.contact_id,
    })
}

/// What a link's page shows before anything is revealed. Uses no view.
#[utoipa::path(get, path = "/api/portal/v1/secret-links/{token}", operation_id = "view_secret_link", tag = "secret-links",
    params(("token" = String, Path)),
    responses((status = 200, body = links::PublicView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn view_secret_link(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    authed: Option<PortalAuthed>,
    Path(token): Path<String>,
) -> ApiResult<Response> {
    limited(&state, &ctx, "secret_links", PAGE_REQUESTS_PER_MINUTE).await?;
    let found = found(&state, &token).await?;
    let who = viewer(authed.as_ref());
    // Reads only this link, and the name of its provider above it.
    let view = scoped(&state, &OrgScope::System, async |tx| {
        links::public_view(tx, found, who).await
    })
    .await?;
    Ok(private(Json(view).into_response()))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenSecretLink {
    #[serde(default)]
    pub passphrase: Option<String>,
}

/// The encrypted payload: decrypt it with the key in the link's fragment.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OpenedSecretLink {
    /// Base64: the 12-byte nonce, then the AES-256-GCM ciphertext and tag.
    pub payload: String,
    pub views_left: i32,
}

/// Opens a link: uses a view and hands out the encrypted payload, after
/// the contact (401 `sign-in-required`, 403 `wrong-contact`) and
/// passphrase (422 `passphrase-required` or `wrong-passphrase`) checks.
#[utoipa::path(post, path = "/api/portal/v1/secret-links/{token}/open", operation_id = "open_secret_link", tag = "secret-links",
    params(("token" = String, Path)), request_body = OpenSecretLink,
    responses((status = 200, body = OpenedSecretLink),
              (status = 401, body = ApiError, content_type = "application/problem+json"),
              (status = 403, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn open_secret_link(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    authed: Option<PortalAuthed>,
    Path(token): Path<String>,
    body: Option<Json<OpenSecretLink>>,
) -> ApiResult<Response> {
    limited(&state, &ctx, "secret_links_open", OPENS_PER_MINUTE).await?;
    let found = found(&state, &token).await?;
    let who = viewer(authed.as_ref());
    let passphrase = body.and_then(|Json(b)| b.passphrase);
    let crypto = state.crypto.clone();
    let opened = scoped(&state, &OrgScope::Orgs(vec![found.org_id]), async |tx| {
        links::open(tx, &ctx, &crypto, found, passphrase.as_deref(), who).await
    })
    .await?;
    match opened {
        Opened::Payload {
            payload,
            views_left,
        } => Ok(private(
            Json(OpenedSecretLink {
                payload: payload.to_string(),
                views_left,
            })
            .into_response(),
        )),
        Opened::SignInRequired => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "sign-in-required",
            "Sign in to the portal to open this link",
        )),
        Opened::WrongContact => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong-contact",
            "This link is for someone else",
        )
        .with_detail("Sign in to the portal as the person it was sent to.")),
        Opened::PassphraseRequired => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "passphrase-required",
            "Enter the passphrase",
        )),
        Opened::WrongPassphrase { tries_left } => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "wrong-passphrase",
            "That passphrase isn't right",
        )
        .with_detail(if tries_left == 0 {
            "The link has expired after too many wrong tries.".to_owned()
        } else {
            format!("{tries_left} tries left before the link expires.")
        })),
    }
}
