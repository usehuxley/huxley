//! Links (sc-113): bookmarks under Home. `link:read` sees the links of an
//! organization (and those below it) meant for your teams; `link:manage`
//! there adds, changes and deletes them, and sees them all.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_links::{self as links, Link, LinkError, LinkInput, Team, Viewer};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/links", get(list_links).post(create_link))
        .route(
            "/links/{id}",
            get(get_link).put(update_link).delete(delete_link),
        )
        .route("/link-teams", get(link_teams))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn map(e: LinkError) -> ApiError {
    match e {
        LinkError::Invalid(field, message) => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        LinkError::Db(e) => ApiError::internal(&e),
    }
}

fn nowhere(scope: &OrgScope) -> bool {
    matches!(scope, OrgScope::Orgs(orgs) if orgs.is_empty())
}

/// Where the caller can see links, and them as a viewer; 403 when nowhere.
async fn reader(state: &AppState, authed: &Authed) -> ApiResult<(OrgScope, Viewer)> {
    let scope = authed
        .permission_scope(state, permissions::LINK_READ, None)
        .await?;
    let manage = authed
        .permission_scope(state, permissions::LINK_MANAGE, None)
        .await?;
    // Managing links somewhere lets you see them there too.
    let scope = match (scope, &manage) {
        (s, _) if nowhere(&s) => manage.clone(),
        (OrgScope::Orgs(mut a), OrgScope::Orgs(b)) => {
            a.extend(b.iter().copied());
            a.sort_unstable();
            a.dedup();
            OrgScope::Orgs(a)
        }
        (s, _) => s,
    };
    if nowhere(&scope) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "You can't see links",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let (all, managed) = match manage {
        OrgScope::Orgs(orgs) => (false, orgs),
        OrgScope::System => (true, Vec::new()),
    };
    let viewer = Viewer::load(&mut tx, authed.user.auth.user.id, all, managed)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok((scope, viewer))
}

/// The links meant for you, by category then name.
#[utoipa::path(get, path = "/api/v1/links", operation_id = "list_home_links", tag = "links",
    responses((status = 200, body = Vec<Link>)))]
pub async fn list_links(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Link>>> {
    let (scope, viewer) = reader(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let all = links::list(&mut tx, &viewer).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(all))
}

#[utoipa::path(get, path = "/api/v1/links/{id}", operation_id = "get_link", tag = "links",
    params(("id" = Uuid, Path)), responses((status = 200, body = Link)))]
pub async fn get_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Link>> {
    let (scope, viewer) = reader(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let found = links::get(&mut tx, &viewer, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    found.map(Json).ok_or_else(ApiError::not_found)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = CreateHomeLink)]
pub struct CreateLink {
    /// Where it lives: seen there and below.
    pub org_id: Uuid,
    pub link: LinkInput,
}

#[utoipa::path(post, path = "/api/v1/links", operation_id = "create_link", tag = "links",
    request_body = CreateLink,
    responses((status = 201, body = Link), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_link(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateLink>,
) -> ApiResult<(StatusCode, Json<Link>)> {
    authed
        .require_at(&state, permissions::LINK_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![body.org_id]))
        .await
        .map_err(db_err)?;
    let created = links::create(&mut tx, &authed.user.ctx, body.org_id, &body.link)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// A link the caller may change: one they can see, at an organization where
/// they hold `link:manage`.
async fn manageable(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Link> {
    let (scope, viewer) = reader(state, authed).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let found = links::get(&mut tx, &viewer, id)
        .await
        .map_err(map)?
        .ok_or_else(ApiError::not_found)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(state, permissions::LINK_MANAGE, found.org_id)
        .await?;
    Ok(found)
}

/// Replaces a link (send the `version` you read to avoid overwriting
/// someone else's change).
#[utoipa::path(put, path = "/api/v1/links/{id}", operation_id = "update_link", tag = "links",
    params(("id" = Uuid, Path)), request_body = LinkInput,
    responses((status = 200, body = Link), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<LinkInput>,
) -> ApiResult<Json<Link>> {
    let found = manageable(&state, &authed, id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![found.org_id]))
        .await
        .map_err(db_err)?;
    let changed = links::update(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    changed.map(Json).ok_or_else(|| {
        ApiError::conflict("Someone changed this link meanwhile; reload it and try again.")
    })
}

#[utoipa::path(delete, path = "/api/v1/links/{id}", operation_id = "delete_link", tag = "links",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let found = manageable(&state, &authed, id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![found.org_id]))
        .await
        .map_err(db_err)?;
    let done = links::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    if done {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

/// The teams a link can be shown to (for those who manage links).
#[utoipa::path(get, path = "/api/v1/link-teams", operation_id = "list_link_teams", tag = "links",
    responses((status = 200, body = Vec<Team>)))]
pub async fn link_teams(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Team>>> {
    let manage = authed
        .permission_scope(&state, permissions::LINK_MANAGE, None)
        .await?;
    if nowhere(&manage) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "You can't manage links",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let all = links::teams(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(all))
}
