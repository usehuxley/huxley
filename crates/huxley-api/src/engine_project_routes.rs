//! `/api/v1/engine-projects`: engine projects (ADR-127), groups of
//! workflows, forms, scripts, snippets and datasets worked on together (not
//! the PSA's `/projects`). Checked at the project's organization:
//! `engine_project:read` to see them, `engine_project:manage` to make and
//! change them. Putting items in a project (or taking them out) needs
//! `engine_project:manage` and the items' own permission to change them
//! (as for moving them between folders, see `folder_routes`).

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::begin_scoped;
use huxley_db::engine_projects::{
    self, EngineProject, EngineProjectChanges, EngineProjectError, ItemCounts, NewEngineProject,
    ProjectItem,
};
use huxley_db::folders::FolderKind;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::folder_routes::{read_permission, write_permission};
use crate::workflow_routes::org_paths;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_projects).post(create_project))
        .route("/items", post(set_project_items))
        .route(
            "/{id}",
            get(get_project)
                .patch(update_project)
                .delete(delete_project),
        )
        .route("/{id}/items", get(list_project_items))
        .route("/{id}/tags", axum::routing::put(set_project_tags))
        .merge(crate::engine_project_page_routes::routes())
        .merge(crate::engine_project_pack_routes::routes())
}

pub(crate) fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn map_err(e: EngineProjectError) -> ApiError {
    match e {
        EngineProjectError::NotFound | EngineProjectError::ItemNotFound => ApiError::not_found(),
        EngineProjectError::KeyTaken(_) | EngineProjectError::Rule(_) => {
            ApiError::conflict(e.to_string())
        }
        EngineProjectError::Invalid { field, message } => {
            ApiError::validation().with_field_error(field, message)
        }
        EngineProjectError::Db(e) => ApiError::internal(&e),
    }
}

/// The project, checking `permission` at its organization.
pub(crate) async fn authorize(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    id: Uuid,
) -> ApiResult<EngineProject> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let project = engine_projects::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed.require_at(state, permission, project.org_id).await?;
    Ok(project)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ListProjectsQuery {
    /// Only this organization's projects.
    #[serde(default)]
    pub org_id: Option<Uuid>,
    /// Include archived projects.
    #[serde(default)]
    pub archived: bool,
}

/// A project in the list: with how many items of each kind it holds and
/// its tags.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EngineProjectSummary {
    #[serde(flatten)]
    pub project: EngineProject,
    pub counts: ItemCounts,
    /// The ids of its tags (names and colors are at `/api/v1/tags`).
    pub tag_ids: Vec<Uuid>,
}

/// The engine projects the caller can see, by organization and name, with
/// their item counts and tags. Archived ones only with `?archived=true`.
#[utoipa::path(get, path = "/api/v1/engine-projects", operation_id = "list_engine_projects",
    tag = "engine-projects", params(ListProjectsQuery),
    responses((status = 200, body = Vec<EngineProjectSummary>)))]
pub async fn list_projects(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ListProjectsQuery>,
) -> ApiResult<Json<Vec<EngineProjectSummary>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = engine_projects::list(&mut tx, query.org_id, query.archived)
        .await
        .map_err(map_err)?;
    let paths = org_paths(&state, all.iter().map(|p| p.org_id).collect()).await?;
    let visible: Vec<EngineProject> = all
        .into_iter()
        .filter(|p| {
            paths.get(&p.org_id).is_some_and(|path| {
                authed
                    .principal
                    .can_at_path(permissions::ENGINE_PROJECT_READ, path)
            })
        })
        .collect();
    let ids: Vec<Uuid> = visible.iter().map(|p| p.id).collect();
    let mut counts = engine_projects::counts_of(&mut tx, &ids)
        .await
        .map_err(map_err)?;
    let mut tags: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for applied in huxley_entity::tags::applied(&mut tx, huxley_entity::ENGINE_PROJECT)
        .await
        .map_err(crate::entity_routes::map_entity)?
    {
        tags.entry(applied.entity_id)
            .or_default()
            .push(applied.tag_id);
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Json(
        visible
            .into_iter()
            .map(|project| EngineProjectSummary {
                counts: counts.remove(&project.id).unwrap_or_default(),
                tag_ids: tags.remove(&project.id).unwrap_or_default(),
                project,
            })
            .collect(),
    ))
}

/// Puts a newly made item of `kind` (in organization `org_id`) in
/// `project`, for the create endpoints' `projectId`, in their transaction.
/// Checked as `POST /engine-projects/items` checks it (the caller has
/// already been checked for the kind's own permission): the caller manages
/// engine projects at the organization, and the project is of the same
/// organization and not archived.
pub(crate) async fn join_new(
    state: &AppState,
    authed: &Authed,
    conn: &mut sqlx::PgConnection,
    kind: FolderKind,
    org_id: Uuid,
    item_id: Uuid,
    project: Uuid,
) -> ApiResult<()> {
    authed
        .require_at(state, permissions::ENGINE_PROJECT_MANAGE, org_id)
        .await?;
    engine_projects::set_items(conn, &authed.user.ctx, kind, &[item_id], Some(project))
        .await
        .map_err(map_err)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateEngineProjectRequest {
    pub org_id: Uuid,
    /// `^[a-z][a-z0-9-]{0,63}$`, unique in the organization.
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Makes an engine project.
#[utoipa::path(post, path = "/api/v1/engine-projects", operation_id = "create_engine_project",
    tag = "engine-projects", request_body = CreateEngineProjectRequest,
    responses(
        (status = 201, body = EngineProject),
        (status = 409, description = "The key is taken in the organization", body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn create_project(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateEngineProjectRequest>,
) -> ApiResult<(StatusCode, Json<EngineProject>)> {
    authed
        .require_at(&state, permissions::ENGINE_PROJECT_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let input = NewEngineProject {
        key: body.key,
        name: body.name,
        description: body.description,
    };
    let project = engine_projects::create(&mut tx, &authed.user.ctx, body.org_id, &input)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(project)))
}

/// A project with how many items of each kind it holds.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EngineProjectDetail {
    #[serde(flatten)]
    pub project: EngineProject,
    pub counts: ItemCounts,
}

/// An engine project, with how many items of each kind are in it.
#[utoipa::path(get, path = "/api/v1/engine-projects/{id}", operation_id = "get_engine_project",
    tag = "engine-projects", params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = EngineProjectDetail),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn get_project(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<EngineProjectDetail>> {
    let project = authorize(&state, &authed, permissions::ENGINE_PROJECT_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let counts = engine_projects::counts(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(EngineProjectDetail { project, counts }))
}

/// Renames a project, changes its description, or archives (or restores)
/// it. Archiving hides it from lists and pickers; its items stay in it.
#[utoipa::path(patch, path = "/api/v1/engine-projects/{id}", operation_id = "update_engine_project",
    tag = "engine-projects", params(("id" = Uuid, Path)), request_body = EngineProjectChanges,
    responses(
        (status = 200, body = EngineProject),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn update_project(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EngineProjectChanges>,
) -> ApiResult<Json<EngineProject>> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let project = engine_projects::update(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(project))
}

/// Deletes a project. Its items stay where they are, in no project.
#[utoipa::path(delete, path = "/api/v1/engine-projects/{id}", operation_id = "delete_engine_project",
    tag = "engine-projects", params(("id" = Uuid, Path)),
    responses(
        (status = 204),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn delete_project(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    engine_projects::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// A project's items, by kind. A kind the caller can't view at the
/// project's organization is left out.
#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EngineProjectItems {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflows: Option<Vec<ProjectItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forms: Option<Vec<ProjectItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scripts: Option<Vec<ProjectItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippets: Option<Vec<ProjectItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub datasets: Option<Vec<ProjectItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reports: Option<Vec<ProjectItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_blocks: Option<Vec<ProjectItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widgets: Option<Vec<ProjectItem>>,
    /// Shared dashboards (personal ones don't join projects).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dashboards: Option<Vec<ProjectItem>>,
}

/// What's in a project, grouped by kind: only the kinds the caller can view.
#[utoipa::path(get, path = "/api/v1/engine-projects/{id}/items", operation_id = "list_engine_project_items",
    tag = "engine-projects", params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = EngineProjectItems),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn list_project_items(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<EngineProjectItems>> {
    let project = authorize(&state, &authed, permissions::ENGINE_PROJECT_READ, id).await?;
    let paths = org_paths(&state, vec![project.org_id]).await?;
    let path = paths.get(&project.org_id).ok_or_else(ApiError::not_found)?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let mut out = EngineProjectItems::default();
    for kind in FolderKind::ALL {
        if !authed.principal.can_at_path(read_permission(kind), path) {
            continue;
        }
        let items = Some(
            engine_projects::items(&mut tx, id, kind)
                .await
                .map_err(map_err)?,
        );
        match kind {
            FolderKind::Workflow => out.workflows = items,
            FolderKind::Form => out.forms = items,
            FolderKind::Script => out.scripts = items,
            FolderKind::Snippet => out.snippets = items,
            FolderKind::Dataset => out.datasets = items,
            FolderKind::Report => out.reports = items,
            FolderKind::ReportBlock => out.report_blocks = items,
            FolderKind::Widget => out.widgets = items,
            FolderKind::Dashboard => out.dashboards = items,
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Json(out))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetProjectItemsRequest {
    /// What's being added or taken out: workflows, forms, scripts, datasets
    /// or snippets.
    pub kind: FolderKind,
    /// 1 to 500 items of that kind, all changed or none.
    pub item_ids: Vec<Uuid>,
    /// The project (of the items' organization) to put them in, or none to
    /// take them out of theirs.
    pub project_id: Option<Uuid>,
}

/// Puts items in an engine project, or takes them out of theirs. Their
/// folders stay as they are. Built-in items can't join (409), nor personal
/// dashboards, nor items of another organization, nor an archived project.
#[utoipa::path(post, path = "/api/v1/engine-projects/items", operation_id = "set_engine_project_items",
    tag = "engine-projects", request_body = SetProjectItemsRequest,
    responses(
        (status = 204),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "A built-in item, a personal dashboard, an item of another organization, or an archived project", body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn set_project_items(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetProjectItemsRequest>,
) -> ApiResult<StatusCode> {
    if body.item_ids.is_empty() || body.item_ids.len() > 500 {
        return Err(ApiError::validation().with_field_error("itemIds", "1 to 500 items"));
    }
    if let Some(project) = body.project_id {
        authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, project).await?;
    }
    let write = write_permission(body.kind);
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    for id in &body.item_ids {
        let item = engine_projects::membership(&mut tx, body.kind, *id)
            .await
            .map_err(map_err)?;
        authed.require_at(&state, write, item.org_id).await?;
        authed
            .require_at(&state, permissions::ENGINE_PROJECT_MANAGE, item.org_id)
            .await?;
    }
    engine_projects::set_items(
        &mut tx,
        &authed.user.ctx,
        body.kind,
        &body.item_ids,
        body.project_id,
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetEngineProjectTagsRequest {
    /// Tag names (matched ignoring case). Up to 50.
    pub names: Vec<String>,
}

/// Sets a project's tags by name: the ones listed, and no others. As Git
/// sync files carry them (`huxley sync push` uses it). Names no tag has yet
/// become new tags for callers with `tag:manage`, and are refused (422)
/// otherwise.
#[utoipa::path(put, path = "/api/v1/engine-projects/{id}/tags", operation_id = "set_engine_project_tags",
    tag = "engine-projects", params(("id" = Uuid, Path)), request_body = SetEngineProjectTagsRequest,
    responses(
        (status = 204),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 422, description = "No tag has a name, and the caller can't make tags", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn set_project_tags(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SetEngineProjectTagsRequest>,
) -> ApiResult<StatusCode> {
    if body.names.len() > 50 {
        return Err(ApiError::validation().with_field_error("names", "Up to 50 tags."));
    }
    authorize(&state, &authed, permissions::ENGINE_PROJECT_MANAGE, id).await?;
    let create = authed.require_instance(permissions::TAG_MANAGE).is_ok();
    let mut tx = begin_scoped(&state.db, &huxley_db::OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_entity::tags::set_names(
        &mut tx,
        &authed.user.ctx,
        huxley_entity::ENGINE_PROJECT,
        id,
        &body.names,
        create,
    )
    .await
    .map_err(crate::entity_routes::map_entity)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}
