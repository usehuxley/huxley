//! `/api/v1/scripts`: the script library (design doc §6.9).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_scripts::{
    NewScript, Script, ScriptDetails, ScriptDraft, ScriptError, ScriptSummary, ScriptVersion,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::workflow_routes::PublishRequest;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", get(detail).patch(update).delete(remove))
        .route("/{id}/draft", put(save_draft))
        .route("/{id}/publish", post(publish))
        .route("/{id}/versions", get(versions))
        .route("/{id}/versions/{version}", get(version))
        .route("/{id}/archive", post(archive))
        .route("/{id}/restore", post(restore))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn map_err(e: ScriptError) -> ApiError {
    match e {
        ScriptError::NotFound | ScriptError::VersionNotFound => ApiError::not_found(),
        ScriptError::KeyTaken(_) | ScriptError::Archived | ScriptError::Unchanged(_) => {
            ApiError::conflict(e.to_string())
        }
        ScriptError::RevisionConflict(_) => ApiError::new(
            StatusCode::CONFLICT,
            "revision-conflict",
            "The draft changed",
        )
        .with_detail(e.to_string()),
        ScriptError::Invalid(field, message) => {
            ApiError::validation().with_field_error(field, message)
        }
        ScriptError::Db(e) => ApiError::internal(&e),
    }
}

async fn authorize(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    id: Uuid,
) -> ApiResult<ScriptSummary> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let summary = huxley_scripts::summary(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed.require_at(state, permission, summary.org_id).await?;
    Ok(summary)
}

/// Checks the vault items secret slots are limited to (`allowedItems`):
/// each exists and holds a secret, and each one this save adds (not in a
/// slot of the same name in `before`, the draft and published slots) is an
/// item the saver can see (`vault:read` where it is, with the vault module
/// on there). `field`: where the slots are in the request.
async fn check_allowed_items(
    state: &AppState,
    authed: &Authed,
    slots: &[huxley_scripts::SecretSlot],
    before: &[&huxley_scripts::SecretSlot],
    field: &str,
) -> ApiResult<()> {
    let mut ids: Vec<Uuid> = slots
        .iter()
        .flat_map(|s| s.allowed_items.iter().copied())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    ids.sort_unstable();
    ids.dedup();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let rows: Vec<(Uuid, Uuid, String, bool)> = sqlx::query_as(
        "SELECT id, org_id, name, secret_sealed IS NOT NULL FROM vault_items WHERE id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut items = std::collections::HashMap::new();
    for (id, org, name, has_secret) in rows {
        let path = huxley_authz::org_path(&mut tx, org).await.map_err(db_err)?;
        let visible = huxley_modules::is_active_at(&mut tx, huxley_vault::MODULE, org)
            .await
            .map_err(db_err)?
            && authed.principal.can_at_path(permissions::VAULT_READ, &path);
        items.insert(id, (name, has_secret, visible));
    }
    tx.commit().await.map_err(db_err)?;
    let refuse = |message: String| Err(ApiError::validation().with_field_error(field, message));
    for slot in slots {
        for id in &slot.allowed_items {
            let added = !before
                .iter()
                .any(|b| b.name == slot.name && b.allowed_items.contains(id));
            match items.get(id) {
                Some((_, _, false)) | None if added => {
                    return refuse(format!(
                        "Secret {:?}: vault item {id} wasn't found, or you can't see it. \
                         Pick the items from the list.",
                        slot.name
                    ));
                }
                None => {
                    return refuse(format!(
                        "Secret {:?}: vault item {id} no longer exists. Remove it from the allowed items.",
                        slot.name
                    ));
                }
                Some((name, false, visible)) => {
                    let which = if *visible {
                        format!("{name:?}")
                    } else {
                        id.to_string()
                    };
                    return refuse(format!(
                        "Secret {:?}: vault item {which} has no secret to fill it with.",
                        slot.name
                    ));
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

/// Scripts you can see.
#[utoipa::path(get, path = "/api/v1/scripts", operation_id = "list_scripts", tag = "scripts",
    responses((status = 200, body = Vec<ScriptSummary>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<ScriptSummary>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = huxley_scripts::list(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let mut paths = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut visible = Vec::new();
    for script in all {
        let path: Option<String> =
            sqlx::query_scalar("SELECT path::text FROM organizations WHERE id = $1")
                .bind(script.org_id)
                .fetch_optional(&mut *paths)
                .await
                .map_err(db_err)?;
        if path.is_some_and(|p| authed.principal.can_at_path(permissions::SCRIPT_READ, &p)) {
            visible.push(script);
        }
    }
    paths.commit().await.map_err(db_err)?;
    Ok(Json(visible))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateScriptRequest {
    pub org_id: Uuid,
    pub script: NewScript,
    /// Publish it as version 1 at once (default: it starts as a draft).
    #[serde(default)]
    pub publish: bool,
    /// An engine project to put it in at once: of the same organization,
    /// not archived, and the caller manages engine projects there.
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

#[utoipa::path(post, path = "/api/v1/scripts", operation_id = "create_script", tag = "scripts",
    request_body = CreateScriptRequest,
    responses((status = 201, body = Script), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateScriptRequest>,
) -> ApiResult<(StatusCode, Json<Script>)> {
    authed
        .require_at(&state, permissions::SCRIPT_MANAGE, body.org_id)
        .await?;
    check_allowed_items(
        &state,
        &authed,
        &body.script.secrets,
        &[],
        "/script/secrets",
    )
    .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let mut script = huxley_scripts::create(&mut tx, &authed.user.ctx, body.org_id, &body.script)
        .await
        .map_err(map_err)?;
    if body.publish {
        script = huxley_scripts::publish(&mut tx, &authed.user.ctx, script.summary.id, None)
            .await
            .map_err(map_err)?;
    }
    if let Some(project) = body.project_id {
        crate::engine_project_routes::join_new(
            &state,
            &authed,
            &mut tx,
            huxley_db::folders::FolderKind::Script,
            body.org_id,
            script.summary.id,
            project,
        )
        .await?;
        script.summary.project_id = Some(project);
    }
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(script)))
}

/// A script with its current version.
#[utoipa::path(get, path = "/api/v1/scripts/{id}", operation_id = "get_script", tag = "scripts",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Script), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn detail(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Script>> {
    authorize(&state, &authed, permissions::SCRIPT_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let script = huxley_scripts::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(script))
}

/// Saves the draft (nothing is published). A draft saved meanwhile (another
/// `revision`) is a 409.
#[utoipa::path(put, path = "/api/v1/scripts/{id}/draft", operation_id = "save_script_draft", tag = "scripts",
    params(("id" = Uuid, Path)), request_body = ScriptDraft,
    responses((status = 200, body = Script), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn save_draft(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ScriptDraft>,
) -> ApiResult<Json<Script>> {
    authorize(&state, &authed, permissions::SCRIPT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    if let Some(slots) = &body.secrets {
        let saved = huxley_scripts::get(&mut tx, id).await.map_err(map_err)?;
        let before: Vec<&huxley_scripts::SecretSlot> =
            saved.draft.secrets.iter().chain(&saved.secrets).collect();
        check_allowed_items(&state, &authed, slots, &before, "/secrets").await?;
    }
    let script = huxley_scripts::save_draft(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(script))
}

/// Publishes the draft as the next version: script steps run it from then
/// on. A draft that is the published version is a 409.
#[utoipa::path(post, path = "/api/v1/scripts/{id}/publish", operation_id = "publish_script", tag = "scripts",
    params(("id" = Uuid, Path)), request_body = PublishRequest,
    responses((status = 200, body = Script), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn publish(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PublishRequest>,
) -> ApiResult<Json<Script>> {
    authorize(&state, &authed, permissions::SCRIPT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let script = huxley_scripts::publish(&mut tx, &authed.user.ctx, id, body.notes.as_deref())
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(script))
}

/// Every version, newest first.
#[utoipa::path(get, path = "/api/v1/scripts/{id}/versions", operation_id = "list_script_versions", tag = "scripts",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<ScriptVersion>)))]
pub async fn versions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ScriptVersion>>> {
    authorize(&state, &authed, permissions::SCRIPT_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let versions = huxley_scripts::versions(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(versions))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VersionSource {
    pub version: i32,
    pub source: String,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub parameters: serde_json::Value,
    /// The secret slots it declares (part of what approving it approves).
    pub secrets: Vec<huxley_scripts::SecretSlot>,
}

/// One version's source, parameters and secret slots.
#[utoipa::path(get, path = "/api/v1/scripts/{id}/versions/{version}", operation_id = "get_script_version", tag = "scripts",
    params(("id" = Uuid, Path), ("version" = i32, Path)), responses((status = 200, body = VersionSource)))]
pub async fn version(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, version)): Path<(Uuid, i32)>,
) -> ApiResult<Json<VersionSource>> {
    authorize(&state, &authed, permissions::SCRIPT_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let (source, parameters) = huxley_scripts::version_source(&mut tx, id, version)
        .await
        .map_err(map_err)?;
    let secrets = huxley_scripts::version_secrets(&mut tx, id, version)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(VersionSource {
        version,
        source,
        parameters,
        secrets,
    }))
}

async fn set_archived(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    archived: bool,
) -> ApiResult<Json<Script>> {
    authorize(state, authed, permissions::SCRIPT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let script = huxley_scripts::set_archived(&mut tx, &authed.user.ctx, id, archived)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(script))
}

/// Deletes a script with its versions. Refused (409, with `usedBy`) while
/// an active workflow runs it, and for built-in scripts.
#[utoipa::path(delete, path = "/api/v1/scripts/{id}", operation_id = "delete_script", tag = "scripts",
    params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let script = authorize(&state, &authed, permissions::SCRIPT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let target = crate::item_delete::Target {
        kind: huxley_workflows::dependencies::Kind::Scripts,
        noun: "script",
        id,
        org_id: script.org_id,
        key: &script.key,
        system: script.system,
    };
    crate::item_delete::check(&mut tx, &target, Vec::new()).await?;
    huxley_scripts::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    crate::item_delete::forget(&mut tx, &target).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/api/v1/scripts/{id}/archive", operation_id = "archive_script", tag = "scripts",
    params(("id" = Uuid, Path)), responses((status = 200, body = Script)))]
pub async fn archive(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Script>> {
    set_archived(&state, &authed, id, true).await
}

#[utoipa::path(post, path = "/api/v1/scripts/{id}/restore", operation_id = "restore_script", tag = "scripts",
    params(("id" = Uuid, Path)), responses((status = 200, body = Script)))]
pub async fn restore(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Script>> {
    set_archived(&state, &authed, id, false).await
}

/// Renames a script, or changes its description (not a new version: the
/// source and parameters stay as they are).
#[utoipa::path(patch, path = "/api/v1/scripts/{id}", operation_id = "update_script", tag = "scripts",
    params(("id" = Uuid, Path)), request_body = ScriptDetails,
    responses((status = 200, body = Script), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ScriptDetails>,
) -> ApiResult<Json<Script>> {
    authorize(&state, &authed, permissions::SCRIPT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let script = huxley_scripts::update_details(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(script))
}
