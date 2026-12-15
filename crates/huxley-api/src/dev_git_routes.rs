//! Git linking for development stories (ADR-131): Git sources (GitHub or
//! GitLab webhooks, set up with `dev:configure`), a story's branches, pull
//! requests and commits, and the public receiver `/hooks/dev/<token>`.
//!
//! A source's secret is generated here, kept encrypted, and shown when the
//! source is made or its secret rotated. GitHub deliveries are checked with
//! `X-Hub-Signature-256` (HMAC-SHA256 of the body), GitLab ones by
//! comparing `X-Gitlab-Token`, in constant time.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Binding;
use huxley_db::{OrgScope, begin_scoped};
use huxley_dev::git::{self, Delivered, GitLink, Provider, Source, SourceInput};
use huxley_dev::{DevError, MODULE, stories};
use serde::Serialize;
use subtle::ConstantTimeEq as _;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::dev_routes::{map, reader};
use crate::module_routes::require_module;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/dev/git-sources", get(list_sources).post(create_source))
        .route(
            "/dev/git-sources/{id}",
            put(update_source).delete(delete_source),
        )
        .route("/dev/git-sources/{id}/secret", post(rotate_secret))
        .route("/dev/stories/{id}/git", get(story_git))
}

const PURPOSE: &str = "dev_git_secret";

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn random_hex(bytes: usize) -> ApiResult<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| ApiError::internal(&e))?;
    let mut out = String::with_capacity(bytes * 2);
    for b in buf {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

/// Secrets are encrypted with the root organization's key: sources are
/// instance-wide.
async fn root(state: &AppState) -> ApiResult<Uuid> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(id)
}

async fn seal(state: &AppState, id: Uuid, secret: &str) -> ApiResult<Vec<u8>> {
    let org = root(state).await?;
    state
        .crypto
        .encrypt(
            org,
            Binding {
                purpose: PURPOSE,
                record: id,
            },
            secret.as_bytes(),
        )
        .await
        .map_err(|e| ApiError::internal(&e))
}

async fn configurer(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    authed.require_instance(huxley_authz::permissions::DEV_CONFIGURE)
}

async fn system<T>(
    state: &AppState,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, DevError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

#[utoipa::path(get, path = "/api/v1/dev/git-sources", operation_id = "list_dev_git_sources", tag = "development",
    responses((status = 200, body = Vec<Source>)))]
pub async fn list_sources(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Source>>> {
    configurer(&state, &authed).await?;
    Ok(Json(
        system(&state, async |tx| git::sources(tx).await).await?,
    ))
}

/// A source, with its secret (shown once: rotate it to see a new one).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DevGitSourceSecret {
    pub source: Source,
    /// Paste into the webhook's secret (GitHub) or secret token (GitLab).
    pub secret: String,
}

/// Adds a Git source; its URL is `/hooks/dev/<token>`.
#[utoipa::path(post, path = "/api/v1/dev/git-sources", operation_id = "create_dev_git_source", tag = "development",
    request_body = SourceInput,
    responses((status = 201, body = DevGitSourceSecret), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_source(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SourceInput>,
) -> ApiResult<(StatusCode, Json<DevGitSourceSecret>)> {
    configurer(&state, &authed).await?;
    let id = Uuid::now_v7();
    let token = random_hex(24)?;
    let secret = random_hex(32)?;
    let sealed = seal(&state, id, &secret).await?;
    let ctx = authed.user.ctx.clone();
    let source = system(&state, async |tx| {
        git::create_source(tx, &ctx, id, &body, &token, &sealed).await
    })
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(DevGitSourceSecret { source, secret }),
    ))
}

#[utoipa::path(put, path = "/api/v1/dev/git-sources/{id}", operation_id = "update_dev_git_source", tag = "development",
    params(("id" = Uuid, Path)), request_body = SourceInput, responses((status = 200, body = Source)))]
pub async fn update_source(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SourceInput>,
) -> ApiResult<Json<Source>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        system(&state, async |tx| {
            git::update_source(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Gives the source a new secret (the old one stops working).
#[utoipa::path(post, path = "/api/v1/dev/git-sources/{id}/secret", operation_id = "rotate_dev_git_secret", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 200, body = DevGitSourceSecret)))]
pub async fn rotate_secret(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<DevGitSourceSecret>> {
    configurer(&state, &authed).await?;
    let secret = random_hex(32)?;
    let sealed = seal(&state, id, &secret).await?;
    let ctx = authed.user.ctx.clone();
    let source = system(&state, async |tx| {
        git::rotate_secret(tx, &ctx, id, &sealed).await?;
        git::source(tx, id).await
    })
    .await?;
    Ok(Json(DevGitSourceSecret { source, secret }))
}

/// Deletes a source; the links it made stay.
#[utoipa::path(delete, path = "/api/v1/dev/git-sources/{id}", operation_id = "delete_dev_git_source", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_source(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    system(&state, async |tx| git::delete_source(tx, &ctx, id).await).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The story's branches, pull requests and commits.
#[utoipa::path(get, path = "/api/v1/dev/stories/{id}/git", operation_id = "list_dev_story_git", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<GitLink>)))]
pub async fn story_git(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<GitLink>>> {
    let scope = reader(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    stories::get(&mut tx, id).await.map_err(map)?;
    let all = git::links(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(all))
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Whether the delivery carries the source's secret.
fn verified(provider: Provider, headers: &HeaderMap, body: &[u8], secret: &[u8]) -> bool {
    match provider {
        Provider::Github => {
            let Some(sig) = header(headers, "x-hub-signature-256")
                .and_then(|v| v.strip_prefix("sha256="))
                .and_then(unhex)
            else {
                return false;
            };
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret);
            ring::hmac::verify(&key, body, &sig).is_ok()
        }
        Provider::Gitlab => header(headers, "x-gitlab-token")
            .is_some_and(|t| bool::from(t.as_bytes().ct_eq(secret))),
    }
}

/// Receives a delivery from a Git source: verifies it, then links what it
/// mentions. Unknown events are acknowledged and ignored.
pub async fn receive(
    State(state): State<AppState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Delivered>> {
    require_module(&state, MODULE).await?;
    let found = system(&state, async |tx| git::by_token(tx, &token).await).await?;
    let Some((source, sealed)) = found else {
        return Err(ApiError::not_found());
    };
    if !state
        .event_limiter
        .check_key(&format!("dev:{}", source.id))
        .await
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many deliveries for this source; try again in a minute",
        ));
    }
    let secret = state
        .crypto
        .decrypt(
            Binding {
                purpose: PURPOSE,
                record: source.id,
            },
            &sealed,
        )
        .await
        .map_err(|e| ApiError::internal(&e))?;
    if !verified(source.provider, &headers, &body, &secret) {
        system(&state, async |tx| {
            git::delivered(
                tx,
                source.id,
                Some("The delivery's signature or token didn't match the secret."),
            )
            .await
        })
        .await?;
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "The signature or token doesn't match",
        ));
    }
    let event = match source.provider {
        Provider::Github => header(&headers, "x-github-event"),
        Provider::Gitlab => header(&headers, "x-gitlab-event"),
    }
    .unwrap_or_default()
    .to_owned();
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&body) else {
        system(&state, async |tx| {
            git::delivered(tx, source.id, Some("The delivery wasn't JSON.")).await
        })
        .await?;
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "bad-request",
            "Send JSON (content type application/json)",
        ));
    };
    let items = git::parse(source.provider, &event, &payload);
    let ctx = RequestContext::system(Via::System);
    let done = system(&state, async |tx| {
        let done = git::record(tx, &ctx, &source, &items).await?;
        git::delivered(tx, source.id, None).await?;
        Ok(done)
    })
    .await?;
    Ok(Json(done))
}
