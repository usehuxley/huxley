//! A development story's comments, checklist tasks and links (ADR-131).
//! Reading them needs `dev:read`; adding and changing them needs
//! `dev:write` where the story is.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use huxley_db::begin_scoped;
use huxley_dev::DevError;
use huxley_dev::collab::{self, Comment, CommentInput, Link, LinkInput, Task, TaskInput};
use huxley_dev::stories;
use uuid::Uuid;

use crate::authz::Authed;
use crate::dev_routes::{map, reader, story_writer};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/dev/stories/{id}/comments",
            get(list_comments).post(add_comment),
        )
        .route(
            "/dev/stories/{id}/comments/{comment_id}",
            delete(delete_comment),
        )
        .route("/dev/stories/{id}/tasks", get(list_tasks).post(add_task))
        .route(
            "/dev/stories/{id}/tasks/{task_id}",
            put(update_task).delete(delete_task),
        )
        .route("/dev/stories/{id}/links", get(list_links).post(add_link))
        .route("/dev/stories/{id}/links/{link_id}", delete(delete_link))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// Runs `f` in the caller's read scope, the story being visible.
async fn reading<T>(
    state: &AppState,
    authed: &Authed,
    story: Uuid,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, DevError>,
) -> ApiResult<T> {
    let scope = reader(state, authed).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    stories::get(&mut tx, story).await.map_err(map)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

/// Runs `f` for someone who may work the story.
async fn writing<T>(
    state: &AppState,
    authed: &Authed,
    story: Uuid,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, DevError>,
) -> ApiResult<T> {
    story_writer(state, authed, story).await?;
    reading(state, authed, story, f).await
}

#[utoipa::path(get, path = "/api/v1/dev/stories/{id}/comments", operation_id = "list_dev_comments", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Comment>)))]
pub async fn list_comments(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Comment>>> {
    Ok(Json(
        reading(&state, &authed, id, async |tx| {
            collab::comments(tx, id).await
        })
        .await?,
    ))
}

/// Comments on a story; those in `mentions` are notified (`dev.mentioned`).
#[utoipa::path(post, path = "/api/v1/dev/stories/{id}/comments", operation_id = "add_dev_comment", tag = "development",
    params(("id" = Uuid, Path)), request_body = CommentInput,
    responses((status = 201, body = Comment), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_comment(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CommentInput>,
) -> ApiResult<(StatusCode, Json<Comment>)> {
    let ctx = authed.user.ctx.clone();
    let c = writing(&state, &authed, id, async |tx| {
        collab::comment(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(c)))
}

/// Deletes your own comment (and its replies).
#[utoipa::path(delete, path = "/api/v1/dev/stories/{id}/comments/{comment_id}", operation_id = "delete_dev_comment", tag = "development",
    params(("id" = Uuid, Path), ("comment_id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_comment(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, comment_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let ctx = authed.user.ctx.clone();
    reading(&state, &authed, id, async |tx| {
        collab::delete_comment(tx, &ctx, id, comment_id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/dev/stories/{id}/tasks", operation_id = "list_dev_tasks", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Task>)))]
pub async fn list_tasks(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Task>>> {
    Ok(Json(
        reading(&state, &authed, id, async |tx| collab::tasks(tx, id).await).await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/dev/stories/{id}/tasks", operation_id = "add_dev_task", tag = "development",
    params(("id" = Uuid, Path)), request_body = TaskInput, responses((status = 201, body = Task)))]
pub async fn add_task(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<TaskInput>,
) -> ApiResult<(StatusCode, Json<Task>)> {
    let t = writing(&state, &authed, id, async |tx| {
        collab::add_task(tx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

#[utoipa::path(put, path = "/api/v1/dev/stories/{id}/tasks/{task_id}", operation_id = "update_dev_task", tag = "development",
    params(("id" = Uuid, Path), ("task_id" = Uuid, Path)), request_body = TaskInput,
    responses((status = 200, body = Task)))]
pub async fn update_task(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, task_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<TaskInput>,
) -> ApiResult<Json<Task>> {
    Ok(Json(
        writing(&state, &authed, id, async |tx| {
            collab::update_task(tx, id, task_id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/dev/stories/{id}/tasks/{task_id}", operation_id = "delete_dev_task", tag = "development",
    params(("id" = Uuid, Path), ("task_id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_task(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, task_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    writing(&state, &authed, id, async |tx| {
        collab::delete_task(tx, id, task_id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The story's links, each from this story's side.
#[utoipa::path(get, path = "/api/v1/dev/stories/{id}/links", operation_id = "list_dev_story_links", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Link>)))]
pub async fn list_links(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Link>>> {
    Ok(Json(
        reading(&state, &authed, id, async |tx| collab::links(tx, id).await).await?,
    ))
}

/// Links this story to another (`this <verb> other`); returns its links.
#[utoipa::path(post, path = "/api/v1/dev/stories/{id}/links", operation_id = "add_dev_story_link", tag = "development",
    params(("id" = Uuid, Path)), request_body = LinkInput,
    responses((status = 200, body = Vec<Link>), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<LinkInput>,
) -> ApiResult<Json<Vec<Link>>> {
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        writing(&state, &authed, id, async |tx| {
            collab::link(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/dev/stories/{id}/links/{link_id}", operation_id = "delete_dev_story_link", tag = "development",
    params(("id" = Uuid, Path), ("link_id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_link(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, link_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    writing(&state, &authed, id, async |tx| {
        collab::unlink(tx, id, link_id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
