//! `/api/v1/engine-projects/{id}/pages`: an engine project's knowledge
//! pages (ADR-127), markdown kept with the project as context for the
//! assistant that builds things in it. Checked at the project's
//! organization: `engine_project:read` to read them, `engine_project:manage`
//! to change them. An archived project's pages can't be changed (409).
//!
//! Saving a page sends the `revision` it was made on; a page saved
//! meanwhile is a 409 whose `currentRevision` says where it is now.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::begin_scoped;
use huxley_db::engine_project_pages::{
    self, MAX_BODY_BYTES, NewPage, Page, PageChanges, PageError, PageSummary,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::engine_project_routes::{authorize, db_err};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/{id}/pages", get(list_pages).post(create_page))
        .route("/{id}/pages/order", put(reorder_pages))
        .route(
            "/{id}/pages/{slug}",
            get(get_page).patch(update_page).delete(delete_page),
        )
        .route("/{id}/preview", post(preview_page))
}

fn map_err(e: PageError) -> ApiError {
    match e {
        PageError::ProjectNotFound | PageError::NotFound => ApiError::not_found(),
        PageError::SlugTaken(_) | PageError::Archived => ApiError::conflict(e.to_string()),
        PageError::RevisionConflict { current, .. } => ApiError::new(
            StatusCode::CONFLICT,
            "revision-conflict",
            "The page changed",
        )
        .with_detail(e.to_string())
        .with_current_revision(i64::from(current)),
        PageError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        PageError::Db(e) => ApiError::internal(&e),
    }
}

/// An engine project's knowledge pages in order, without their bodies.
#[utoipa::path(get, path = "/api/v1/engine-projects/{id}/pages", operation_id = "list_engine_project_pages",
    tag = "engine-projects", params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = Vec<PageSummary>),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn list_pages(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<PageSummary>>> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let pages = engine_project_pages::list(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(pages))
}

/// A knowledge page, with its markdown body.
#[utoipa::path(get, path = "/api/v1/engine-projects/{id}/pages/{slug}", operation_id = "get_engine_project_page",
    tag = "engine-projects", params(("id" = Uuid, Path), ("slug" = String, Path)),
    responses(
        (status = 200, body = Page),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn get_page(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, slug)): Path<(Uuid, String)>,
) -> ApiResult<Json<Page>> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let page = engine_project_pages::get(&mut tx, id, &slug)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(page))
}

/// Makes a knowledge page, last in the project's order.
#[utoipa::path(post, path = "/api/v1/engine-projects/{id}/pages", operation_id = "create_engine_project_page",
    tag = "engine-projects", params(("id" = Uuid, Path)), request_body = NewPage,
    responses(
        (status = 201, body = Page),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "The slug is taken in the project, or the project is archived", body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn create_page(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<NewPage>,
) -> ApiResult<(StatusCode, Json<Page>)> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let page = engine_project_pages::create(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(page)))
}

/// Changes a knowledge page's title, slug or body, made on `revision`.
/// Saving bumps the revision. A page saved meanwhile is a 409 with its
/// `currentRevision`.
#[utoipa::path(patch, path = "/api/v1/engine-projects/{id}/pages/{slug}", operation_id = "update_engine_project_page",
    tag = "engine-projects", params(("id" = Uuid, Path), ("slug" = String, Path)), request_body = PageChanges,
    responses(
        (status = 200, body = Page),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "The page was saved meanwhile (`currentRevision`), the slug is taken, or the project is archived", body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn update_page(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, slug)): Path<(Uuid, String)>,
    Json(body): Json<PageChanges>,
) -> ApiResult<Json<Page>> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let page = engine_project_pages::update(&mut tx, &authed.user.ctx, id, &slug, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(page))
}

/// Deletes a knowledge page.
#[utoipa::path(delete, path = "/api/v1/engine-projects/{id}/pages/{slug}", operation_id = "delete_engine_project_page",
    tag = "engine-projects", params(("id" = Uuid, Path), ("slug" = String, Path)),
    responses(
        (status = 204),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "The project is archived", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn delete_page(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, slug)): Path<(Uuid, String)>,
) -> ApiResult<StatusCode> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    engine_project_pages::delete(&mut tx, &authed.user.ctx, id, &slug)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReorderPagesRequest {
    /// Every page's slug once, in the order wanted.
    pub slugs: Vec<String>,
}

/// Puts the project's knowledge pages in order. `slugs` names each page
/// once. Revisions don't change.
#[utoipa::path(put, path = "/api/v1/engine-projects/{id}/pages/order", operation_id = "reorder_engine_project_pages",
    tag = "engine-projects", params(("id" = Uuid, Path)), request_body = ReorderPagesRequest,
    responses(
        (status = 200, body = Vec<PageSummary>),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "The project is archived", body = ApiError, content_type = "application/problem+json"),
        (status = 422, description = "The slugs aren't each of the project's pages once", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn reorder_pages(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ReorderPagesRequest>,
) -> ApiResult<Json<Vec<PageSummary>>> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let pages = engine_project_pages::reorder(&mut tx, &authed.user.ctx, id, &body.slugs)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(pages))
}

#[derive(Debug, Deserialize, ToSchema)]
#[schema(as = EngineProjectPreviewRequest)]
pub struct PreviewRequest {
    /// Markdown, at most 256 KB.
    pub body: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = EngineProjectPreviewResponse)]
pub struct PreviewResponse {
    /// The markdown as sanitized HTML (raw HTML escaped, only safe link
    /// addresses kept), as the knowledge base renders it.
    pub html: String,
}

/// Renders markdown as the project's knowledge pages show it (for the
/// editor's preview).
#[utoipa::path(post, path = "/api/v1/engine-projects/{id}/preview", operation_id = "preview_engine_project_page",
    tag = "engine-projects", params(("id" = Uuid, Path)), request_body = PreviewRequest,
    responses(
        (status = 200, body = PreviewResponse),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn preview_page(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PreviewRequest>,
) -> ApiResult<Json<PreviewResponse>> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_READ, id).await?;
    if body.body.len() > MAX_BODY_BYTES {
        return Err(ApiError::validation().with_field_error("/body", "a page is at most 256 KB"));
    }
    Ok(Json(PreviewResponse {
        html: huxley_knowledge::render(&body.body),
    }))
}
