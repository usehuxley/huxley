//! `/api/v1/folders`: folders to organize workflows, forms, scripts,
//! datasets and snippets, and moving items between them. Each kind has its own tree and
//! its own permissions, checked at the folder's (or item's) organization:
//!
//! | kind | read | change |
//! |---|---|---|
//! | `workflow` | `workflow:read` | `workflow:write` |
//! | `form` | `form:submit` | `form:manage` |
//! | `script` | `script:read` | `script:manage` |
//! | `dataset` | `dataset:read` | `dataset:manage` |
//! | `snippet` | `snippet:read` | `snippet:manage` |
//!
//! Each organization's System folder of a kind holds its built-in items and
//! stays as it is.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::begin_scoped;
use huxley_db::folders::{self, Folder, FolderError, FolderInput, FolderKind};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::workflow_routes::org_paths;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_folders).post(create_folder))
        .route("/move", post(move_items))
        .route("/{id}", patch(update_folder).delete(delete_folder))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn map_folder(e: FolderError) -> ApiError {
    match e {
        FolderError::NotFound | FolderError::ItemNotFound => ApiError::not_found(),
        FolderError::Taken(_) | FolderError::Rule(_) => ApiError::conflict(e.to_string()),
        FolderError::Invalid(_) => ApiError::validation().with_field_error("name", e.to_string()),
        FolderError::Db(e) => ApiError::internal(&e),
    }
}

/// The permissions to see and to change folders of `kind` and their items.
fn read_permission(kind: FolderKind) -> &'static str {
    match kind {
        FolderKind::Workflow => permissions::WORKFLOW_READ,
        FolderKind::Form => permissions::FORM_SUBMIT,
        FolderKind::Script => permissions::SCRIPT_READ,
        FolderKind::Dataset => permissions::DATASET_READ,
        FolderKind::Snippet => permissions::SNIPPET_READ,
    }
}

fn write_permission(kind: FolderKind) -> &'static str {
    match kind {
        FolderKind::Workflow => permissions::WORKFLOW_WRITE,
        FolderKind::Form => permissions::FORM_MANAGE,
        FolderKind::Script => permissions::SCRIPT_MANAGE,
        FolderKind::Dataset => permissions::DATASET_MANAGE,
        FolderKind::Snippet => permissions::SNIPPET_MANAGE,
    }
}

/// The folder, checking that the caller may change folders of its kind at
/// its organization.
async fn authorize(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Folder> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let folder = folders::get(&mut tx, id).await.map_err(map_folder)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(state, write_permission(folder.kind), folder.org_id)
        .await?;
    Ok(folder)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListFoldersQuery {
    /// What the folders hold.
    pub kind: FolderKind,
}

/// Every folder of a kind the caller can view, with how many items each
/// holds.
#[utoipa::path(get, path = "/api/v1/folders", operation_id = "list_folders",
    tag = "folders", params(ListFoldersQuery), responses((status = 200, body = Vec<Folder>)))]
pub async fn list_folders(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ListFoldersQuery>,
) -> ApiResult<Json<Vec<Folder>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = folders::list(&mut tx, query.kind)
        .await
        .map_err(map_folder)?;
    tx.commit().await.map_err(db_err)?;
    let paths = org_paths(&state, all.iter().map(|f| f.org_id).collect()).await?;
    let permission = read_permission(query.kind);
    Ok(Json(
        all.into_iter()
            .filter(|f| {
                paths
                    .get(&f.org_id)
                    .is_some_and(|p| authed.principal.can_at_path(permission, p))
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateFolderRequest {
    pub kind: FolderKind,
    pub org_id: Uuid,
    pub folder: FolderInput,
}

/// Makes a folder.
#[utoipa::path(post, path = "/api/v1/folders", operation_id = "create_folder",
    tag = "folders", request_body = CreateFolderRequest,
    responses(
        (status = 201, body = Folder),
        (status = 409, description = "The name is taken there, or it's in a system folder", body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn create_folder(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateFolderRequest>,
) -> ApiResult<(StatusCode, Json<Folder>)> {
    authed
        .require_at(&state, write_permission(body.kind), body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let folder = folders::create(
        &mut tx,
        &authed.user.ctx,
        body.kind,
        body.org_id,
        &body.folder,
    )
    .await
    .map_err(map_folder)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(folder)))
}

/// Renames or moves a folder. System folders stay as they are.
#[utoipa::path(patch, path = "/api/v1/folders/{id}", operation_id = "update_folder",
    tag = "folders", params(("id" = Uuid, Path)), request_body = FolderInput,
    responses(
        (status = 200, body = Folder),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn update_folder(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<FolderInput>,
) -> ApiResult<Json<Folder>> {
    authorize(&state, &authed, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let folder = folders::update(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_folder)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(folder))
}

/// Deletes a folder; what was in it moves up to its parent. System folders
/// can't be deleted.
#[utoipa::path(delete, path = "/api/v1/folders/{id}", operation_id = "delete_folder",
    tag = "folders", params(("id" = Uuid, Path)),
    responses(
        (status = 204),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn delete_folder(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    authorize(&state, &authed, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    folders::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_folder)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveItemsRequest {
    /// What's being moved: workflows, forms, scripts, datasets or snippets.
    pub kind: FolderKind,
    /// 1 to 500 items of that kind, all moved or none.
    pub item_ids: Vec<Uuid>,
    /// Where to: a folder of that kind and each item's organization, or none
    /// (unfiled).
    #[serde(default)]
    pub folder_id: Option<Uuid>,
}

/// Moves items into a folder (or out of any). Built-in items stay in their
/// System folder, which holds nothing else.
#[utoipa::path(post, path = "/api/v1/folders/move", operation_id = "move_folder_items",
    tag = "folders", request_body = MoveItemsRequest,
    responses(
        (status = 204),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn move_items(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<MoveItemsRequest>,
) -> ApiResult<StatusCode> {
    if body.item_ids.is_empty() || body.item_ids.len() > 500 {
        return Err(ApiError::validation().with_field_error("itemIds", "1 to 500 items"));
    }
    let permission = write_permission(body.kind);
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    for id in &body.item_ids {
        let item = folders::placement(&mut tx, body.kind, *id)
            .await
            .map_err(map_folder)?;
        authed.require_at(&state, permission, item.org_id).await?;
        folders::move_item(&mut tx, &authed.user.ctx, body.kind, *id, body.folder_id)
            .await
            .map_err(map_folder)?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}
