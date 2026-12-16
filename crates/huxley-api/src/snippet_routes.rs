//! `/api/v1/snippets`: reusable, versioned text that workflows read with
//! `snippet('<key>')` (`snippet:read` to view, `snippet:manage` to change).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_snippets::{
    NewSnippet, Snippet, SnippetDetails, SnippetDraft, SnippetError, SnippetSummary, SnippetVersion,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::workflow_routes::PublishRequest;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_snippets).post(create_snippet))
        .route(
            "/{id}",
            get(get_snippet)
                .patch(update_snippet)
                .delete(delete_snippet),
        )
        .route("/{id}/draft", put(save_snippet_draft))
        .route("/{id}/publish", post(publish_snippet))
        .route("/{id}/versions", get(list_snippet_versions))
        .route("/{id}/versions/{version}", get(get_snippet_version))
        .route("/{id}/archive", post(archive_snippet))
        .route("/{id}/restore", post(restore_snippet))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn map_err(e: SnippetError) -> ApiError {
    match e {
        SnippetError::NotFound | SnippetError::VersionNotFound => ApiError::not_found(),
        SnippetError::KeyTaken(_) | SnippetError::Archived | SnippetError::Unchanged(_) => {
            ApiError::conflict(e.to_string())
        }
        SnippetError::RevisionConflict(_) => ApiError::new(
            StatusCode::CONFLICT,
            "revision-conflict",
            "The draft changed",
        )
        .with_detail(e.to_string()),
        SnippetError::Invalid(field, message) => {
            ApiError::validation().with_field_error(field, message)
        }
        SnippetError::Db(e) => ApiError::internal(&e),
    }
}

async fn authorize(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    id: Uuid,
) -> ApiResult<SnippetSummary> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let summary = huxley_snippets::summary(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed.require_at(state, permission, summary.org_id).await?;
    Ok(summary)
}

/// Snippets you can see.
#[utoipa::path(get, path = "/api/v1/snippets", operation_id = "list_snippets", tag = "snippets",
    responses((status = 200, body = Vec<SnippetSummary>)))]
pub async fn list_snippets(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<SnippetSummary>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = huxley_snippets::list(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let mut paths = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut visible = Vec::new();
    for snippet in all {
        let path: Option<String> =
            sqlx::query_scalar("SELECT path::text FROM organizations WHERE id = $1")
                .bind(snippet.org_id)
                .fetch_optional(&mut *paths)
                .await
                .map_err(db_err)?;
        if path.is_some_and(|p| authed.principal.can_at_path(permissions::SNIPPET_READ, &p)) {
            visible.push(snippet);
        }
    }
    paths.commit().await.map_err(db_err)?;
    Ok(Json(visible))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateSnippetRequest {
    pub org_id: Uuid,
    pub snippet: NewSnippet,
    /// Publish it as version 1 at once (default: it starts as a draft).
    #[serde(default)]
    pub publish: bool,
    /// An engine project to put it in at once: of the same organization,
    /// not archived, and the caller manages engine projects there.
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

#[utoipa::path(post, path = "/api/v1/snippets", operation_id = "create_snippet", tag = "snippets",
    request_body = CreateSnippetRequest,
    responses((status = 201, body = Snippet), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_snippet(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateSnippetRequest>,
) -> ApiResult<(StatusCode, Json<Snippet>)> {
    authed
        .require_at(&state, permissions::SNIPPET_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let mut snippet =
        huxley_snippets::create(&mut tx, &authed.user.ctx, body.org_id, &body.snippet)
            .await
            .map_err(map_err)?;
    if body.publish {
        snippet = huxley_snippets::publish(&mut tx, &authed.user.ctx, snippet.summary.id, None)
            .await
            .map_err(map_err)?;
    }
    if let Some(project) = body.project_id {
        crate::engine_project_routes::join_new(
            &state,
            &authed,
            &mut tx,
            huxley_db::folders::FolderKind::Snippet,
            body.org_id,
            snippet.summary.id,
            project,
        )
        .await?;
        snippet.summary.project_id = Some(project);
    }
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(snippet)))
}

/// A snippet with its published content and its draft.
#[utoipa::path(get, path = "/api/v1/snippets/{id}", operation_id = "get_snippet", tag = "snippets",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Snippet), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_snippet(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Snippet>> {
    authorize(&state, &authed, permissions::SNIPPET_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let snippet = huxley_snippets::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(snippet))
}

/// Renames a snippet, or changes its description or format (not a new
/// version: the content stays as it is).
#[utoipa::path(patch, path = "/api/v1/snippets/{id}", operation_id = "update_snippet", tag = "snippets",
    params(("id" = Uuid, Path)), request_body = SnippetDetails,
    responses((status = 200, body = Snippet), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_snippet(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SnippetDetails>,
) -> ApiResult<Json<Snippet>> {
    authorize(&state, &authed, permissions::SNIPPET_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let snippet = huxley_snippets::update_details(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(snippet))
}

/// Saves the draft (nothing is published). A draft saved meanwhile (another
/// `revision`) is a 409.
#[utoipa::path(put, path = "/api/v1/snippets/{id}/draft", operation_id = "save_snippet_draft", tag = "snippets",
    params(("id" = Uuid, Path)), request_body = SnippetDraft,
    responses((status = 200, body = Snippet), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn save_snippet_draft(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SnippetDraft>,
) -> ApiResult<Json<Snippet>> {
    authorize(&state, &authed, permissions::SNIPPET_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let snippet = huxley_snippets::save_draft(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(snippet))
}

/// Publishes the draft as the next version: `snippet()` reads it from then
/// on. A draft that is the published version is a 409.
#[utoipa::path(post, path = "/api/v1/snippets/{id}/publish", operation_id = "publish_snippet", tag = "snippets",
    params(("id" = Uuid, Path)), request_body = PublishRequest,
    responses((status = 200, body = Snippet), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn publish_snippet(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PublishRequest>,
) -> ApiResult<Json<Snippet>> {
    authorize(&state, &authed, permissions::SNIPPET_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let snippet = huxley_snippets::publish(&mut tx, &authed.user.ctx, id, body.notes.as_deref())
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(snippet))
}

/// Every version, newest first.
#[utoipa::path(get, path = "/api/v1/snippets/{id}/versions", operation_id = "list_snippet_versions", tag = "snippets",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<SnippetVersion>)))]
pub async fn list_snippet_versions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<SnippetVersion>>> {
    authorize(&state, &authed, permissions::SNIPPET_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let versions = huxley_snippets::versions(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(versions))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SnippetVersionContent {
    pub version: i32,
    pub content: String,
}

/// One version's content.
#[utoipa::path(get, path = "/api/v1/snippets/{id}/versions/{version}", operation_id = "get_snippet_version", tag = "snippets",
    params(("id" = Uuid, Path), ("version" = i32, Path)), responses((status = 200, body = SnippetVersionContent)))]
pub async fn get_snippet_version(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, version)): Path<(Uuid, i32)>,
) -> ApiResult<Json<SnippetVersionContent>> {
    authorize(&state, &authed, permissions::SNIPPET_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let content = huxley_snippets::version_content(&mut tx, id, version)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(SnippetVersionContent { version, content }))
}

async fn set_archived(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    archived: bool,
) -> ApiResult<Json<Snippet>> {
    authorize(state, authed, permissions::SNIPPET_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let snippet = huxley_snippets::set_archived(&mut tx, &authed.user.ctx, id, archived)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(snippet))
}

#[utoipa::path(post, path = "/api/v1/snippets/{id}/archive", operation_id = "archive_snippet", tag = "snippets",
    params(("id" = Uuid, Path)), responses((status = 200, body = Snippet)))]
pub async fn archive_snippet(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Snippet>> {
    set_archived(&state, &authed, id, true).await
}

/// Deletes a snippet with its versions. Refused (409, with `usedBy`) while
/// an active workflow or snippet reads it, and for built-in snippets.
#[utoipa::path(delete, path = "/api/v1/snippets/{id}", operation_id = "delete_snippet", tag = "snippets",
    params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_snippet(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let snippet = authorize(&state, &authed, permissions::SNIPPET_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let target = crate::item_delete::Target {
        kind: huxley_workflows::dependencies::Kind::Snippets,
        noun: "snippet",
        id,
        org_id: snippet.org_id,
        key: &snippet.key,
        system: snippet.system,
    };
    crate::item_delete::check(&mut tx, &target, Vec::new()).await?;
    huxley_snippets::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    crate::item_delete::forget(&mut tx, &target).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/api/v1/snippets/{id}/restore", operation_id = "restore_snippet", tag = "snippets",
    params(("id" = Uuid, Path)), responses((status = 200, body = Snippet)))]
pub async fn restore_snippet(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Snippet>> {
    set_archived(&state, &authed, id, false).await
}
