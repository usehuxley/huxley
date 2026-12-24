//! `/api/v1/reports` and `/api/v1/report-blocks` (ADR-133): reports and the
//! report blocks they include, with drafts and published versions like
//! snippets (`report:read` to view and render, `report:manage` to change);
//! rendering, previews, the built-in reports and which report each record
//! kind's PDF uses.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::folders::FolderKind;
use huxley_db::{OrgScope, begin_scoped};
use huxley_reports::builtin::BuiltinReport;
use huxley_reports::store::{
    self, Item, ItemDetails, ItemDraft, ItemSummary, ItemVersion, Kind, NewItem, ReportDefault,
    StoreError,
};
use huxley_reports::{RecordKind, ReportBlockSpec, ReportSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as JsonValue};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::report_render::{self, QueryAs, RecordData};
use crate::workflow_routes::PublishRequest;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_reports).post(create_report))
        .route("/builtins", get(list_builtin_reports))
        .route("/defaults", get(list_report_defaults))
        .route(
            "/defaults/{record}",
            put(set_report_default).delete(clear_report_default),
        )
        .route(
            "/defaults/{record}/customize",
            post(customize_report_default),
        )
        .route("/preview", post(preview_report))
        .route(
            "/{id}",
            get(get_report).patch(update_report).delete(delete_report),
        )
        .route("/{id}/draft", put(save_report_draft))
        .route("/{id}/publish", post(publish_report))
        .route("/{id}/versions", get(list_report_versions))
        .route("/{id}/versions/{version}", get(get_report_version))
        .route("/{id}/archive", post(archive_report))
        .route("/{id}/restore", post(restore_report))
        .route("/{id}/render", post(render_report))
}

pub fn block_routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_report_blocks).post(create_report_block))
        .route(
            "/{id}",
            get(get_report_block)
                .patch(update_report_block)
                .delete(delete_report_block),
        )
        .route("/{id}/draft", put(save_report_block_draft))
        .route("/{id}/publish", post(publish_report_block))
        .route("/{id}/versions", get(list_report_block_versions))
        .route("/{id}/versions/{version}", get(get_report_block_version))
        .route("/{id}/archive", post(archive_report_block))
        .route("/{id}/restore", post(restore_report_block))
}

/// `/api/v1/widgets` (ADR-134): the widget library, and running widgets.
pub fn widget_routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_widgets).post(create_widget))
        .route("/run", post(crate::widget_routes::run_widget))
        .route("/available", get(crate::widget_routes::available_widgets))
        .route(
            "/{id}",
            get(get_widget).patch(update_widget).delete(delete_widget),
        )
        .route("/{id}/draft", put(save_widget_draft))
        .route("/{id}/publish", post(publish_widget))
        .route("/{id}/versions", get(list_widget_versions))
        .route("/{id}/versions/{version}", get(get_widget_version))
        .route("/{id}/archive", post(archive_widget))
        .route("/{id}/restore", post(restore_widget))
        .route("/{id}/reset", post(reset_widget))
}

/// Publishes what Huxley ships for a built-in widget (ADR-134) as its next
/// version, with the shipped name (`dashboard:manage` where it lives: the
/// root organization).
#[utoipa::path(post, path = "/api/v1/widgets/{id}/reset", operation_id = "reset_widget", tag = "analytics",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Item), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn reset_widget(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Item>> {
    let summary = authorize(
        &state,
        &authed,
        Kind::Widget,
        permissions::DASHBOARD_MANAGE,
        id,
    )
    .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![summary.org_id]))
        .await
        .map_err(db_err)?;
    let key: Option<String> = sqlx::query_scalar("SELECT builtin FROM widgets WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .flatten();
    let Some(key) = key else {
        return Err(ApiError::conflict("Only a built-in widget can be reset."));
    };
    let reset =
        huxley_reports::builtin_dashboards::reset_widget(&mut tx, &authed.user.ctx, id, &key)
            .await
            .map_err(db_err)?;
    if !reset {
        return Err(ApiError::conflict(
            "Huxley doesn't ship this widget any more.",
        ));
    }
    let item = store::get(&mut tx, Kind::Widget, id)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(item))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub(crate) fn map_store(e: StoreError) -> ApiError {
    match e {
        StoreError::NotFound | StoreError::VersionNotFound => ApiError::not_found(),
        StoreError::KeyTaken(_) | StoreError::Archived | StoreError::Unchanged(_) => {
            ApiError::conflict(e.to_string())
        }
        StoreError::RevisionConflict(_) => ApiError::new(
            StatusCode::CONFLICT,
            "revision-conflict",
            "The draft changed",
        )
        .with_detail(e.to_string()),
        StoreError::Invalid(at, message) => ApiError::validation().with_field_error(at, message),
        StoreError::Db(e) => ApiError::internal(&e),
    }
}

pub(crate) const fn folder_kind(kind: Kind) -> FolderKind {
    match kind {
        Kind::Report => FolderKind::Report,
        Kind::Block => FolderKind::ReportBlock,
        Kind::Widget => FolderKind::Widget,
    }
}

/// Who sees a kind's items (and renders them), and who changes them:
/// reports' own permissions, and dashboards' for widgets (ADR-134).
pub(crate) const fn read_permission(kind: Kind) -> &'static str {
    match kind {
        Kind::Report | Kind::Block => permissions::REPORT_READ,
        Kind::Widget => permissions::DASHBOARD_READ,
    }
}

pub(crate) const fn manage_permission(kind: Kind) -> &'static str {
    match kind {
        Kind::Report | Kind::Block => permissions::REPORT_MANAGE,
        Kind::Widget => permissions::DASHBOARD_MANAGE,
    }
}

async fn authorize(
    state: &AppState,
    authed: &Authed,
    kind: Kind,
    permission: &str,
    id: Uuid,
) -> ApiResult<ItemSummary> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let summary = store::summary(&mut tx, kind, id).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    authed.require_at(state, permission, summary.org_id).await?;
    Ok(summary)
}

async fn list(state: &AppState, authed: &Authed, kind: Kind) -> ApiResult<Vec<ItemSummary>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let all = store::list(&mut tx, kind).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    let mut paths = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut visible = Vec::new();
    for item in all {
        let path: Option<String> =
            sqlx::query_scalar("SELECT path::text FROM organizations WHERE id = $1")
                .bind(item.org_id)
                .fetch_optional(&mut *paths)
                .await
                .map_err(db_err)?;
        if path.is_some_and(|p| authed.principal.can_at_path(read_permission(kind), &p)) {
            visible.push(item);
        }
    }
    paths.commit().await.map_err(db_err)?;
    Ok(visible)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateReportItemRequest {
    pub org_id: Uuid,
    /// Lowercase letters, digits and hyphens: how reports include a block,
    /// and how packs and Git sync name it.
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The spec: a report's (`page`, `parameters`, `data`, `blocks` or
    /// `template`, `record`), or a block's (`blocks` or `template`).
    #[schema(value_type = Object)]
    pub spec: JsonValue,
    /// Publish it as version 1 at once (default: it starts as a draft).
    #[serde(default)]
    pub publish: bool,
    /// An engine project to put it in at once.
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

async fn create(
    state: &AppState,
    authed: &Authed,
    kind: Kind,
    body: CreateReportItemRequest,
) -> ApiResult<(StatusCode, Json<Item>)> {
    authed
        .require_at(state, manage_permission(kind), body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let input = NewItem {
        key: body.key,
        name: body.name,
        description: body.description,
        spec: body.spec,
    };
    let mut item = store::create(&mut tx, &authed.user.ctx, kind, body.org_id, &input)
        .await
        .map_err(map_store)?;
    if body.publish {
        item = store::publish(&mut tx, &authed.user.ctx, kind, item.summary.id, None)
            .await
            .map_err(map_store)?;
    }
    if let Some(project) = body.project_id {
        crate::engine_project_routes::join_new(
            state,
            authed,
            &mut tx,
            folder_kind(kind),
            body.org_id,
            item.summary.id,
            project,
        )
        .await?;
        item.summary.project_id = Some(project);
    }
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(item)))
}

async fn get_item(state: &AppState, authed: &Authed, kind: Kind, id: Uuid) -> ApiResult<Item> {
    authorize(state, authed, kind, read_permission(kind), id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let item = store::get(&mut tx, kind, id).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(item)
}

async fn change<F>(state: &AppState, authed: &Authed, kind: Kind, id: Uuid, f: F) -> ApiResult<Item>
where
    F: AsyncFnOnce(&mut sqlx::PgConnection) -> Result<Item, StoreError>,
{
    authorize(state, authed, kind, manage_permission(kind), id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let item = f(&mut tx).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(item)
}

async fn delete(state: &AppState, authed: &Authed, kind: Kind, id: Uuid) -> ApiResult<StatusCode> {
    let item = authorize(state, authed, kind, manage_permission(kind), id).await?;
    let noun = match kind {
        Kind::Report => "report",
        Kind::Block => "report block",
        Kind::Widget => "widget",
    };
    if item.system {
        return Err(ApiError::conflict(format!(
            "Built-in {noun}s can't be deleted: they come with a built-in pack."
        )));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let used = store::uses(&mut tx, kind, item.org_id, &item.key, item.id)
        .await
        .map_err(map_store)?;
    if !used.is_empty() {
        let used: Vec<huxley_workflows::usage::ItemUse> = used
            .into_iter()
            .map(|u| huxley_workflows::usage::ItemUse {
                kind: u.kind,
                id: u.id,
                key: u.key,
                name: u.name,
                org_name: u.org_name,
                how: u.how,
                draft: u.draft,
            })
            .collect();
        let detail = huxley_workflows::usage::describe(&used);
        return Err(ApiError::new(StatusCode::CONFLICT, "in-use", "In use")
            .with_detail(format!(
                "This {noun} can't be deleted while it's used. {detail}"
            ))
            .with_used_by(used));
    }
    store::delete(&mut tx, &authed.user.ctx, kind, id)
        .await
        .map_err(map_store)?;
    huxley_db::origin::forget_installed(
        &mut tx,
        item.org_id,
        match kind {
            Kind::Report => "reports",
            Kind::Block => "report_blocks",
            Kind::Widget => "widgets",
        },
        &item.key,
        item.id,
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReportVersionSpec {
    pub version: i32,
    #[schema(value_type = Object)]
    pub spec: JsonValue,
}

async fn version(
    state: &AppState,
    authed: &Authed,
    kind: Kind,
    id: Uuid,
    version: i32,
) -> ApiResult<ReportVersionSpec> {
    authorize(state, authed, kind, read_permission(kind), id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let spec = store::version_spec(&mut tx, kind, id, version)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(ReportVersionSpec { version, spec })
}

async fn versions(
    state: &AppState,
    authed: &Authed,
    kind: Kind,
    id: Uuid,
) -> ApiResult<Vec<ItemVersion>> {
    authorize(state, authed, kind, read_permission(kind), id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let out = store::versions(&mut tx, kind, id)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

macro_rules! item_handlers {
    ($kind:expr, $tag:literal, $base:literal,
     $list:ident, $create:ident, $get:ident, $update:ident, $delete:ident, $draft:ident,
     $publish:ident, $versions:ident, $version:ident, $archive:ident, $restore:ident) => {
        #[utoipa::path(get, path = $base, operation_id = stringify!($list), tag = $tag,
            responses((status = 200, body = Vec<ItemSummary>)))]
        pub async fn $list(
            State(state): State<AppState>,
            authed: Authed,
        ) -> ApiResult<Json<Vec<ItemSummary>>> {
            Ok(Json(list(&state, &authed, $kind).await?))
        }

        #[utoipa::path(post, path = $base, operation_id = stringify!($create), tag = $tag,
            request_body = CreateReportItemRequest,
            responses((status = 201, body = Item), (status = 409, body = ApiError, content_type = "application/problem+json"),
                      (status = 422, body = ApiError, content_type = "application/problem+json")))]
        pub async fn $create(
            State(state): State<AppState>,
            authed: Authed,
            Json(body): Json<CreateReportItemRequest>,
        ) -> ApiResult<(StatusCode, Json<Item>)> {
            create(&state, &authed, $kind, body).await
        }

        #[utoipa::path(get, path = concat!($base, "/{id}"), operation_id = stringify!($get), tag = $tag,
            params(("id" = Uuid, Path)),
            responses((status = 200, body = Item), (status = 404, body = ApiError, content_type = "application/problem+json")))]
        pub async fn $get(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
        ) -> ApiResult<Json<Item>> {
            Ok(Json(get_item(&state, &authed, $kind, id).await?))
        }

        /// Renames it or changes its description (not a new version).
        #[utoipa::path(patch, path = concat!($base, "/{id}"), operation_id = stringify!($update), tag = $tag,
            params(("id" = Uuid, Path)), request_body = ItemDetails,
            responses((status = 200, body = Item), (status = 422, body = ApiError, content_type = "application/problem+json")))]
        pub async fn $update(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
            Json(body): Json<ItemDetails>,
        ) -> ApiResult<Json<Item>> {
            let ctx = authed.user.ctx.clone();
            Ok(Json(
                change(&state, &authed, $kind, id, async |tx| {
                    store::update_details(tx, &ctx, $kind, id, &body).await
                })
                .await?,
            ))
        }

        /// Deletes it with its versions. Refused (409, with `usedBy`) while
        /// something uses it, and for built-in ones.
        #[utoipa::path(delete, path = concat!($base, "/{id}"), operation_id = stringify!($delete), tag = $tag,
            params(("id" = Uuid, Path)),
            responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json"),
                (status = 409, body = ApiError, content_type = "application/problem+json")))]
        pub async fn $delete(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
        ) -> ApiResult<StatusCode> {
            delete(&state, &authed, $kind, id).await
        }

        /// Saves the draft (nothing is published). A draft saved meanwhile
        /// (another `revision`) is a 409.
        #[utoipa::path(put, path = concat!($base, "/{id}/draft"), operation_id = stringify!($draft), tag = $tag,
            params(("id" = Uuid, Path)), request_body = ItemDraft,
            responses((status = 200, body = Item), (status = 409, body = ApiError, content_type = "application/problem+json"),
                      (status = 422, body = ApiError, content_type = "application/problem+json")))]
        pub async fn $draft(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
            Json(body): Json<ItemDraft>,
        ) -> ApiResult<Json<Item>> {
            let ctx = authed.user.ctx.clone();
            Ok(Json(
                change(&state, &authed, $kind, id, async |tx| {
                    store::save_draft(tx, &ctx, $kind, id, &body).await
                })
                .await?,
            ))
        }

        /// Publishes the draft as the next version.
        #[utoipa::path(post, path = concat!($base, "/{id}/publish"), operation_id = stringify!($publish), tag = $tag,
            params(("id" = Uuid, Path)), request_body = PublishRequest,
            responses((status = 200, body = Item), (status = 409, body = ApiError, content_type = "application/problem+json"),
                      (status = 422, body = ApiError, content_type = "application/problem+json")))]
        pub async fn $publish(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
            Json(body): Json<PublishRequest>,
        ) -> ApiResult<Json<Item>> {
            let ctx = authed.user.ctx.clone();
            Ok(Json(
                change(&state, &authed, $kind, id, async |tx| {
                    store::publish(tx, &ctx, $kind, id, body.notes.as_deref()).await
                })
                .await?,
            ))
        }

        /// Every version, newest first.
        #[utoipa::path(get, path = concat!($base, "/{id}/versions"), operation_id = stringify!($versions), tag = $tag,
            params(("id" = Uuid, Path)), responses((status = 200, body = Vec<ItemVersion>)))]
        pub async fn $versions(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
        ) -> ApiResult<Json<Vec<ItemVersion>>> {
            Ok(Json(versions(&state, &authed, $kind, id).await?))
        }

        /// One version's spec.
        #[utoipa::path(get, path = concat!($base, "/{id}/versions/{version}"), operation_id = stringify!($version), tag = $tag,
            params(("id" = Uuid, Path), ("version" = i32, Path)), responses((status = 200, body = ReportVersionSpec)))]
        pub async fn $version(
            State(state): State<AppState>,
            authed: Authed,
            Path((id, v)): Path<(Uuid, i32)>,
        ) -> ApiResult<Json<ReportVersionSpec>> {
            Ok(Json(version(&state, &authed, $kind, id, v).await?))
        }

        #[utoipa::path(post, path = concat!($base, "/{id}/archive"), operation_id = stringify!($archive), tag = $tag,
            params(("id" = Uuid, Path)), responses((status = 200, body = Item)))]
        pub async fn $archive(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
        ) -> ApiResult<Json<Item>> {
            let ctx = authed.user.ctx.clone();
            Ok(Json(
                change(&state, &authed, $kind, id, async |tx| {
                    store::set_archived(tx, &ctx, $kind, id, true).await
                })
                .await?,
            ))
        }

        #[utoipa::path(post, path = concat!($base, "/{id}/restore"), operation_id = stringify!($restore), tag = $tag,
            params(("id" = Uuid, Path)), responses((status = 200, body = Item)))]
        pub async fn $restore(
            State(state): State<AppState>,
            authed: Authed,
            Path(id): Path<Uuid>,
        ) -> ApiResult<Json<Item>> {
            let ctx = authed.user.ctx.clone();
            Ok(Json(
                change(&state, &authed, $kind, id, async |tx| {
                    store::set_archived(tx, &ctx, $kind, id, false).await
                })
                .await?,
            ))
        }
    };
}

item_handlers!(
    Kind::Report,
    "reports",
    "/api/v1/reports",
    list_reports,
    create_report,
    get_report,
    update_report,
    delete_report,
    save_report_draft,
    publish_report,
    list_report_versions,
    get_report_version,
    archive_report,
    restore_report
);

item_handlers!(
    Kind::Widget,
    "analytics",
    "/api/v1/widgets",
    list_widgets,
    create_widget,
    get_widget,
    update_widget,
    delete_widget,
    save_widget_draft,
    publish_widget,
    list_widget_versions,
    get_widget_version,
    archive_widget,
    restore_widget
);

item_handlers!(
    Kind::Block,
    "reports",
    "/api/v1/report-blocks",
    list_report_blocks,
    create_report_block,
    get_report_block,
    update_report_block,
    delete_report_block,
    save_report_block_draft,
    publish_report_block,
    list_report_block_versions,
    get_report_block_version,
    archive_report_block,
    restore_report_block
);

// ---- built-ins and defaults ----

/// The built-in reports: one per record kind, used for its PDFs until
/// another report is chosen. Duplicate one to start a custom report.
#[utoipa::path(get, path = "/api/v1/reports/builtins", operation_id = "list_builtin_reports", tag = "reports",
    responses((status = 200, body = Vec<BuiltinReport>)))]
pub async fn list_builtin_reports(authed: Authed) -> ApiResult<Json<Vec<BuiltinReport>>> {
    let _ = authed;
    Ok(Json(huxley_reports::builtin::all()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ReportOrgParams {
    pub org_id: Uuid,
}

/// The report a record kind renders with at an organization.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecordReport {
    pub record: RecordKind,
    pub label: String,
    /// The chosen report (none: the built-in one).
    pub chosen: Option<ReportDefault>,
    /// Chosen at this organization (not inherited from above).
    pub here: bool,
    /// You may change it here (`report:manage` at the organization).
    pub can_manage: bool,
}

/// Which report each record kind's PDFs use at an organization.
#[utoipa::path(get, path = "/api/v1/reports/defaults", operation_id = "list_report_defaults", tag = "reports",
    params(ReportOrgParams), responses((status = 200, body = Vec<RecordReport>)))]
pub async fn list_report_defaults(
    State(state): State<AppState>,
    authed: Authed,
    Query(p): Query<ReportOrgParams>,
) -> ApiResult<Json<Vec<RecordReport>>> {
    authed
        .require_at(&state, permissions::REPORT_READ, p.org_id)
        .await?;
    let can_manage = authed
        .require_at(&state, permissions::REPORT_MANAGE, p.org_id)
        .await
        .is_ok();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut out = Vec::new();
    for record in RecordKind::ALL {
        let chosen = store::default_for(&mut tx, p.org_id, record)
            .await
            .map_err(map_store)?;
        out.push(RecordReport {
            record,
            label: record.label().to_owned(),
            here: chosen.as_ref().is_some_and(|c| c.org_id == p.org_id),
            chosen,
            can_manage,
        });
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Json(out))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetReportDefaultRequest {
    pub org_id: Uuid,
    /// A published report for this record kind, of the organization or one
    /// above it.
    pub report_id: Uuid,
}

fn record_kind(s: &str) -> ApiResult<RecordKind> {
    RecordKind::parse(s).ok_or_else(|| {
        ApiError::validation().with_field_error(
            "/record",
            "invoice, quote, purchase_order, business_review, ticket, agreement or policy",
        )
    })
}

/// Chooses the report a record kind's PDFs use at an organization (and the
/// organizations below it that choose none).
#[utoipa::path(put, path = "/api/v1/reports/defaults/{record}", operation_id = "set_report_default", tag = "reports",
    params(("record" = String, Path)), request_body = SetReportDefaultRequest,
    responses((status = 204), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_report_default(
    State(state): State<AppState>,
    authed: Authed,
    Path(record): Path<String>,
    Json(body): Json<SetReportDefaultRequest>,
) -> ApiResult<StatusCode> {
    let record = record_kind(&record)?;
    authed
        .require_at(&state, permissions::REPORT_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    store::set_default(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        record,
        body.report_id,
    )
    .await
    .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Goes back to the report above (or the built-in one) for a record kind.
#[utoipa::path(delete, path = "/api/v1/reports/defaults/{record}", operation_id = "clear_report_default", tag = "reports",
    params(("record" = String, Path), ReportOrgParams), responses((status = 204)))]
pub async fn clear_report_default(
    State(state): State<AppState>,
    authed: Authed,
    Path(record): Path<String>,
    Query(p): Query<ReportOrgParams>,
) -> ApiResult<StatusCode> {
    let record = record_kind(&record)?;
    authed
        .require_at(&state, permissions::REPORT_MANAGE, p.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    store::clear_default(&mut tx, &authed.user.ctx, p.org_id, record)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomizeReportRequest {
    pub org_id: Uuid,
}

/// Starts a custom report for a record kind at an organization: a copy of
/// the one its PDFs use there now (the built-in one, or one chosen here or
/// above), published as version 1 and chosen for the kind's PDFs here, so
/// nothing changes until the copy is edited and published again.
#[utoipa::path(post, path = "/api/v1/reports/defaults/{record}/customize", operation_id = "customize_report_default", tag = "reports",
    params(("record" = String, Path)), request_body = CustomizeReportRequest,
    responses((status = 201, body = Item), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn customize_report_default(
    State(state): State<AppState>,
    authed: Authed,
    Path(record): Path<String>,
    Json(body): Json<CustomizeReportRequest>,
) -> ApiResult<(StatusCode, Json<Item>)> {
    let record = record_kind(&record)?;
    authed
        .require_at(&state, permissions::REPORT_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let chosen = store::default_for(&mut tx, body.org_id, record)
        .await
        .map_err(map_store)?;
    let (key, name, spec) = if let Some(chosen) = chosen {
        let item = store::get(&mut tx, Kind::Report, chosen.report_id)
            .await
            .map_err(map_store)?;
        let spec = item.spec.unwrap_or(item.draft);
        (item.summary.key, item.summary.name, spec)
    } else {
        let b = huxley_reports::builtin::of(record);
        let spec = serde_json::to_value(&b.spec).map_err(db_err)?;
        (b.key, b.name, spec)
    };
    let description = Some(format!(
        "How {} PDFs look. Publish a change to use it.",
        record.label().to_lowercase()
    ));
    let mut made = None;
    for n in 1..=50 {
        let input = NewItem {
            key: if n == 1 {
                key.clone()
            } else {
                format!("{key}-{n}")
            },
            name: name.clone(),
            description: description.clone(),
            spec: spec.clone(),
        };
        match store::create(&mut tx, &authed.user.ctx, Kind::Report, body.org_id, &input).await {
            Ok(item) => {
                made = Some(item);
                break;
            }
            Err(StoreError::KeyTaken(_)) => {}
            Err(e) => return Err(map_store(e)),
        }
    }
    let made = made.ok_or_else(|| {
        ApiError::conflict("There are too many reports with this key here: rename some.")
    })?;
    let id = made.summary.id;
    store::publish(&mut tx, &authed.user.ctx, Kind::Report, id, None)
        .await
        .map_err(map_store)?;
    store::set_default(&mut tx, &authed.user.ctx, body.org_id, record, id)
        .await
        .map_err(map_store)?;
    let item = store::get(&mut tx, Kind::Report, id)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(item)))
}

// ---- rendering ----

/// A record of `kind` for a report: its own read permission is checked.
async fn load_record(
    state: &AppState,
    authed: &Authed,
    kind: RecordKind,
    id: Uuid,
) -> ApiResult<RecordData> {
    match kind {
        RecordKind::Invoice => crate::billing_routes::report_record(state, authed, id).await,
        RecordKind::Quote => crate::quote_routes::report_record(state, authed, id).await,
        RecordKind::PurchaseOrder => {
            crate::purchasing_routes::report_record(state, authed, id).await
        }
        RecordKind::BusinessReview => {
            crate::advisory_review_routes::report_record(state, authed, id).await
        }
        RecordKind::Ticket => crate::desk_routes::report_record(state, authed, id).await,
        RecordKind::Agreement => crate::agreement_routes::report_record(state, authed, id).await,
        RecordKind::Policy => crate::grc_policy_routes::report_record(state, authed, id).await,
    }
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderReportRequest {
    /// Values for the report's parameters (defaults for the rest).
    #[serde(default)]
    #[schema(value_type = Object)]
    pub params: Map<String, JsonValue>,
    /// The organization it's for: its queries cover it and those below it
    /// (default: everything you can see).
    #[serde(default)]
    pub org_id: Option<Uuid>,
    /// For a record report: the record to render.
    #[serde(default)]
    pub record_id: Option<Uuid>,
    /// Render the draft instead of the published version.
    #[serde(default)]
    pub draft: bool,
}

/// Renders a report as a PDF: its published version (or draft), with
/// parameters, or a record. Its queries run with your own permissions.
#[utoipa::path(post, path = "/api/v1/reports/{id}/render", operation_id = "render_report", tag = "reports",
    params(("id" = Uuid, Path)), request_body = RenderReportRequest,
    responses((status = 200, description = "The PDF", content_type = "application/pdf", body = Vec<u8>),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn render_report(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RenderReportRequest>,
) -> ApiResult<Response> {
    let item = get_item(&state, &authed, Kind::Report, id).await?;
    let raw = if body.draft {
        authed
            .require_at(&state, permissions::REPORT_MANAGE, item.summary.org_id)
            .await?;
        item.draft.clone()
    } else {
        item.spec.clone().ok_or_else(|| {
            ApiError::conflict("The report isn't published yet: publish it, or render the draft.")
        })?
    };
    let spec: ReportSpec = serde_json::from_value(raw).map_err(db_err)?;
    let (doc, _) = render_spec(
        &state,
        &authed,
        &spec,
        &body,
        item.summary.org_id,
        &item.summary.name,
    )
    .await?;
    let file = format!("{}.pdf", item.summary.key);
    Ok(report_render::pdf_response(
        huxley_reports::pdf::write(&doc),
        &file,
    ))
}

async fn render_spec(
    state: &AppState,
    authed: &Authed,
    spec: &ReportSpec,
    body: &RenderReportRequest,
    report_org: Uuid,
    name: &str,
) -> ApiResult<(huxley_reports::pdf::Document, String)> {
    let params = huxley_reports::params::resolve(&spec.parameters, &body.params)
        .map_err(|(k, m)| ApiError::validation().with_field_error(format!("/params/{k}"), m))?;
    // Without a record: a made-up one for a made-up client.
    let mut sample_org = None;
    let (org_id, record, title) = match (spec.record, body.record_id) {
        (Some(kind), Some(rid)) => {
            let data = load_record(state, authed, kind, rid).await?;
            (data.org_id, Some(data.record), data.title)
        }
        (Some(kind), None) => {
            let sample = huxley_reports::records::sample(kind);
            if sample.is_some() {
                sample_org = Some(huxley_reports::records::sample_org());
            }
            (
                body.org_id.unwrap_or(report_org),
                Some(sample.map_or_else(|| JsonValue::Object(Map::new()), |s| s.record)),
                name.to_owned(),
            )
        }
        (None, Some(_)) => {
            return Err(ApiError::validation()
                .with_field_error("/recordId", "this report isn't for a record"));
        }
        (None, None) => (body.org_id.unwrap_or(report_org), None, name.to_owned()),
    };
    if let Some(org) = body.org_id {
        authed
            .require_at(state, permissions::REPORT_READ, org)
            .await?;
    }
    let mut ctx = report_render::context(state, org_id, params, record).await?;
    if let Some(org) = sample_org {
        ctx["org"] = org;
    }
    report_render::lay_out(
        state,
        spec,
        ctx,
        &QueryAs::Viewer(authed, body.org_id.or(spec.record.map(|_| org_id))),
        report_org,
        &title,
        0,
    )
    .await
}

#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PreviewFormat {
    #[default]
    Svg,
    Pdf,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewReportRequest {
    /// The organization the report (or block) belongs to: report blocks are
    /// found from there.
    pub org_id: Uuid,
    /// `true`: `spec` is a report block's.
    #[serde(default)]
    pub block: bool,
    #[schema(value_type = Object)]
    pub spec: JsonValue,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub params: Map<String, JsonValue>,
    /// For a record report: a record to show (default: a made-up invoice or
    /// quote for a made-up client; an empty record for the other kinds).
    #[serde(default)]
    pub record_id: Option<Uuid>,
    #[serde(default)]
    pub format: PreviewFormat,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReportPreview {
    /// The template the blocks compile to (the code view).
    pub template: String,
    /// Each page as SVG.
    pub pages: Vec<String>,
}

/// Renders a spec that isn't saved: the designer's preview, as SVG pages
/// (with the template the blocks compile to) or a PDF. Problems come back
/// as a 422 saying where.
#[utoipa::path(post, path = "/api/v1/reports/preview", operation_id = "preview_report", tag = "reports",
    request_body = PreviewReportRequest,
    responses((status = 200, body = ReportPreview),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn preview_report(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<PreviewReportRequest>,
) -> ApiResult<Response> {
    authed
        .require_at(&state, permissions::REPORT_MANAGE, body.org_id)
        .await?;
    store::check(
        if body.block {
            Kind::Block
        } else {
            Kind::Report
        },
        &body.spec,
    )
    .map_err(map_store)?;
    let spec: ReportSpec = if body.block {
        let b: ReportBlockSpec = serde_json::from_value(body.spec.clone()).map_err(db_err)?;
        ReportSpec {
            blocks: b.blocks,
            template: b.template,
            ..ReportSpec::default()
        }
    } else {
        serde_json::from_value(body.spec.clone()).map_err(db_err)?
    };
    let request = RenderReportRequest {
        params: body.params.clone(),
        org_id: Some(body.org_id),
        record_id: body.record_id,
        draft: true,
    };
    let (doc, template) =
        render_spec(&state, &authed, &spec, &request, body.org_id, "Preview").await?;
    match body.format {
        PreviewFormat::Pdf => Ok(report_render::pdf_response(
            huxley_reports::pdf::write(&doc),
            "preview.pdf",
        )),
        PreviewFormat::Svg => Ok(Json(ReportPreview {
            template,
            pages: huxley_reports::svg::pages(&doc),
        })
        .into_response()),
    }
}
