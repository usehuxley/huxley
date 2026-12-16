//! Git sync (ADR-116): an organization's connection to the repository what
//! it publishes is committed to. Needs `git_sync:manage` at the
//! organization.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::EngineError;
use huxley_engine::git_sync::{self, ConnectionInput, GitConnection, LogEntry, RepoFile};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/git-sync", get(show).put(save).delete(remove))
        .route("/git-sync/test", post(test))
        .route("/git-sync/resync", post(resync))
        .route("/git-sync/files", get(files))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct OrgQuery {
    pub org_id: Uuid,
}

fn map(e: EngineError) -> ApiError {
    match e {
        EngineError::Invalid(m) => {
            let (field, message) = m.split_once(": ").unwrap_or(("", m.as_str()));
            ApiError::validation().with_field_error(format!("/{field}"), message.to_owned())
        }
        other => ApiError::internal(&other),
    }
}

/// The organization's connection (if it has one) and its latest commits.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GitSyncState {
    pub connection: Option<GitConnection>,
    /// Newest first.
    pub log: Vec<LogEntry>,
}

#[utoipa::path(get, path = "/api/v1/git-sync", operation_id = "get_git_sync", tag = "git_sync",
    params(OrgQuery), responses((status = 200, body = GitSyncState)))]
pub async fn show(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<GitSyncState>> {
    authed
        .require_at(&state, permissions::GIT_SYNC_MANAGE, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let connection = git_sync::get(&mut tx, query.org_id).await.map_err(map)?;
    let log = git_sync::log(&mut tx, query.org_id, 20)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(GitSyncState { connection, log }))
}

/// Connects the organization to a repository, or changes the connection.
/// Pointing it at another repository, branch or folder writes every item
/// there again.
#[utoipa::path(put, path = "/api/v1/git-sync", operation_id = "save_git_sync", tag = "git_sync",
    params(OrgQuery), request_body = ConnectionInput, responses((status = 200, body = GitConnection)))]
pub async fn save(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
    Json(body): Json<ConnectionInput>,
) -> ApiResult<Json<GitConnection>> {
    authed
        .require_at(&state, permissions::GIT_SYNC_MANAGE, query.org_id)
        .await?;
    Ok(Json(
        state
            .engine
            .save_git_connection(&authed.user.ctx, query.org_id, &body)
            .await
            .map_err(map)?,
    ))
}

/// Disconnects the organization. The repository keeps its files.
#[utoipa::path(delete, path = "/api/v1/git-sync", operation_id = "delete_git_sync", tag = "git_sync",
    params(OrgQuery), responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<StatusCode> {
    authed
        .require_at(&state, permissions::GIT_SYNC_MANAGE, query.org_id)
        .await?;
    if state
        .engine
        .delete_git_connection(&authed.user.ctx, query.org_id)
        .await
        .map_err(map)?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

/// How checking the connection went.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GitSyncTest {
    pub ok: bool,
    pub message: String,
}

/// Checks the token can read the repository and its branch.
#[utoipa::path(post, path = "/api/v1/git-sync/test", operation_id = "test_git_sync", tag = "git_sync",
    params(OrgQuery), responses((status = 200, body = GitSyncTest), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn test(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<GitSyncTest>> {
    authed
        .require_at(&state, permissions::GIT_SYNC_MANAGE, query.org_id)
        .await?;
    let outcome = state
        .engine
        .test_git_connection(query.org_id)
        .await
        .map_err(map)?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(match outcome {
        Ok(message) => GitSyncTest { ok: true, message },
        Err(message) => GitSyncTest { ok: false, message },
    }))
}

/// Writes every item again on the next pass, for a repository whose files
/// were changed or removed outside Huxley.
#[utoipa::path(post, path = "/api/v1/git-sync/resync", operation_id = "resync_git_sync", tag = "git_sync",
    params(OrgQuery), responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn resync(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<StatusCode> {
    authed
        .require_at(&state, permissions::GIT_SYNC_MANAGE, query.org_id)
        .await?;
    if state
        .engine
        .resync_git(&authed.user.ctx, query.org_id)
        .await
        .map_err(map)?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct FilesQuery {
    pub org_id: Uuid,
    /// Built-in items too (those in System folders, and integrations from
    /// built-in packs).
    #[serde(default)]
    pub include_system: bool,
}

/// What each kind needs to be read.
const READ: &[(&str, &str)] = &[
    ("workflow", permissions::WORKFLOW_READ),
    ("form", permissions::FORM_MANAGE),
    ("script", permissions::SCRIPT_READ),
    ("snippet", permissions::SNIPPET_READ),
    ("report", permissions::REPORT_READ),
    ("report_block", permissions::REPORT_READ),
    ("widget", permissions::DASHBOARD_READ),
    ("dashboard", permissions::DASHBOARD_READ),
    ("integration", permissions::INTEGRATION_READ),
    ("kb_template", permissions::KB_WRITE),
    ("engine_project", permissions::ENGINE_PROJECT_READ),
];

/// The organization's published items as the files Git sync writes,
/// laid out from the top (`workflows/…`, `forms/…`). Only the kinds the
/// caller can read are included. `huxley sync` pulls and compares these.
#[utoipa::path(get, path = "/api/v1/git-sync/files", operation_id = "git_sync_files", tag = "git_sync",
    params(FilesQuery), responses((status = 200, body = Vec<RepoFile>)))]
pub async fn files(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<FilesQuery>,
) -> ApiResult<Json<Vec<RepoFile>>> {
    let mut kinds = Vec::new();
    let mut refused = None;
    for (kind, permission) in READ {
        match authed.require_at(&state, permission, query.org_id).await {
            Ok(()) => kinds.push(*kind),
            Err(e) => refused = Some(e),
        }
    }
    if let (true, Some(e)) = (kinds.is_empty(), refused) {
        return Err(e);
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let files = git_sync::files(&mut tx, query.org_id, query.include_system, &kinds)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(files))
}
