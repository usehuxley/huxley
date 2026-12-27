//! Dashboards (design doc §8.12, ADR-134): prebuilt ones, shared ones at an
//! organization (`dashboard:manage` there to change them), and personal ones
//! (`dashboard:read` is enough). A dashboard's draft and published versions
//! are grids of library widgets, one-off widgets and text; its view runs
//! each widget with the viewer's own access.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_analytics::dashboards::{
    self, Dashboard, DashboardDetails, DashboardDraft, DashboardInput, DashboardSpec,
    DashboardVersion, Viewer,
};
use huxley_analytics::publishing::{self, Submission, SubmitInput};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::analytics_routes::map;
use crate::authz::Authed;
use crate::widget_routes::{RenderedCell, RunAs, render_cells};
use crate::workflow_routes::PublishRequest;
use crate::{ApiError, ApiResult, AppState};
use huxley_reports::builtin_dashboards::OverrideMade;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/dashboards", get(list_dashboards).post(create_dashboard))
        .route(
            "/dashboards/{id}",
            get(get_dashboard)
                .patch(update_dashboard)
                .delete(delete_dashboard),
        )
        .route("/dashboards/preview", post(preview_dashboard))
        .route("/dashboards/{id}/view", get(view_dashboard))
        .route("/dashboards/{id}/draft", put(save_dashboard_draft))
        .route("/dashboards/{id}/publish", post(publish_dashboard))
        .route("/dashboards/{id}/versions", get(list_dashboard_versions))
        .route(
            "/dashboards/{id}/versions/{version}",
            get(get_dashboard_version),
        )
        .route("/dashboards/{id}/copy", post(copy_dashboard))
        .route("/dashboards/{id}/reset", post(reset_dashboard))
        .route("/dashboards/{id}/overrides", post(create_override))
        .route("/dashboards/{id}/export", get(export_dashboard))
        .route("/dashboards/{id}/submit", post(submit_dashboard))
        .route("/dashboards/{id}/submissions", get(dashboard_submissions))
        .route("/dashboard-submissions", get(pending_submissions))
        .route("/dashboard-submissions/{id}", get(get_submission))
        .route("/dashboard-audiences", get(list_audiences))
        .route(
            "/dashboard-submissions/{id}/approve",
            post(approve_submission),
        )
        .route(
            "/dashboard-submissions/{id}/reject",
            post(reject_submission),
        )
        .route(
            "/dashboard-submissions/{id}/withdraw",
            post(withdraw_submission),
        )
}

/// The caller as a dashboard viewer: their teams and roles, and whether
/// they manage dashboards anywhere.
async fn viewer(state: &AppState, authed: &Authed) -> ApiResult<Viewer> {
    let manage = authed
        .permission_scope(state, permissions::DASHBOARD_MANAGE, None)
        .await?;
    let manager = !matches!(&manage, OrgScope::Orgs(orgs) if orgs.is_empty());
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let v = Viewer::load(&mut tx, authed.user.auth.user.id, manager)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(v)
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// Where the caller can see dashboards; 403 when nowhere.
async fn read_scope(state: &AppState, authed: &Authed) -> ApiResult<OrgScope> {
    let scope = authed
        .permission_scope(state, permissions::DASHBOARD_READ, None)
        .await?;
    if matches!(&scope, OrgScope::Orgs(orgs) if orgs.is_empty()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "You can't see dashboards",
        ));
    }
    Ok(scope)
}

/// Whether the caller may change a stored dashboard: their own, or shared
/// where they hold `dashboard:manage`.
pub(crate) async fn can_change(state: &AppState, authed: &Authed, d: &Dashboard) -> bool {
    if d.owner_user_id.is_some() {
        return d.owner_user_id == Some(authed.user.auth.user.id);
    }
    match d.org_id {
        Some(org) => authed
            .require_at(state, permissions::DASHBOARD_MANAGE, org)
            .await
            .is_ok(),
        None => false,
    }
}

/// Finds its library widgets, and leaves out the draft for those who can't
/// change it. A built-in dashboard lists organizations' versions of it
/// that the caller can see.
async fn finish(state: &AppState, authed: &Authed, mut d: Dashboard) -> ApiResult<Dashboard> {
    if !can_change(state, authed, &d).await {
        d.draft = None;
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    dashboards::resolve(&mut tx, &mut d).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    if let Some(key) = d.builtin_key.clone() {
        let scope = read_scope(state, authed).await?;
        let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
        let found = huxley_analytics::builtin::overrides(&mut tx, &key)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(db_err)?;
        d.overrides = found
            .into_iter()
            .filter_map(|o| {
                Some(dashboards::DashboardOverride {
                    id: o.id.parse().ok()?,
                    org_id: o.org_id?,
                    org_name: o.org_name.unwrap_or_default(),
                })
            })
            .collect();
    }
    mark_changed(&mut d);
    Ok(d)
}

/// Says whether a built-in dashboard differs from what Huxley ships, or an
/// organization's version of one was made from an older built-in.
fn mark_changed(d: &mut Dashboard) {
    if d.builtin
        && let Some(key) = &d.builtin_key
    {
        d.builtin_changed = huxley_reports::builtin_dashboards::dashboard_changed(key, &d.spec);
    }
    d.builtin_update = huxley_reports::builtin_dashboards::update_available(d);
}

/// The organization the caller looks from when no organization is picked:
/// the deepest one at or above every organization they can see dashboards
/// in (the root when they see them everywhere).
async fn viewer_org(state: &AppState, scope: &OrgScope) -> ApiResult<Option<Uuid>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found: Option<Uuid> = match scope {
        OrgScope::System => {
            sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
                .fetch_optional(&mut *tx)
                .await
        }
        OrgScope::Orgs(ids) => {
            sqlx::query_scalar(
                "SELECT o.id FROM organizations o WHERE NOT EXISTS \
                   (SELECT 1 FROM organizations s WHERE s.id = ANY($1) AND NOT o.path @> s.path) \
                  ORDER BY nlevel(o.path) DESC LIMIT 1",
            )
            .bind(ids)
            .fetch_optional(&mut *tx)
            .await
        }
    }
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(found)
}

/// The organization whose version of a built-in dashboard the caller sees
/// (sc-170): the one they picked, if they can see dashboards there, else
/// [`viewer_org`].
async fn looking_from(
    state: &AppState,
    scope: &OrgScope,
    asked: Option<Uuid>,
) -> ApiResult<Option<Uuid>> {
    match (asked, scope) {
        (Some(org), OrgScope::System) => Ok(Some(org)),
        (Some(org), OrgScope::Orgs(ids)) if ids.contains(&org) => Ok(Some(org)),
        _ => viewer_org(state, scope).await,
    }
}

/// Whether an organization's version of a built-in dashboard is at or
/// above an organization in `scope` (so it's the version shown somewhere
/// the caller looks).
async fn above_scope(state: &AppState, scope: &OrgScope, org: Uuid) -> ApiResult<bool> {
    let OrgScope::Orgs(ids) = scope else {
        return Ok(true);
    };
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organizations s JOIN organizations o ON o.id = $1 \
          WHERE s.id = ANY($2) AND o.path @> s.path)",
    )
    .bind(org)
    .bind(ids)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(found)
}

/// Installs or updates the built-in dashboards, if they need it. A
/// failure is logged: the dashboards already there still show.
pub(crate) async fn ensure_builtins(state: &AppState) {
    if let Err(e) = huxley_reports::builtin_dashboards::ensure(&state.db).await {
        tracing::warn!(error = %e, "couldn't install the built-in dashboards");
    }
}

/// Whether a built-in dashboard's module is on (or it needs none).
pub(crate) async fn module_on(state: &AppState, d: &Dashboard) -> bool {
    match &d.module {
        Some(m) => crate::module_routes::require_module(state, m).await.is_ok(),
        None => true,
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ListDashboardsParams {
    /// Built-in dashboards as this organization sees them (its own version,
    /// or the nearest above). Default: the deepest organization at or above
    /// every one where you can see dashboards.
    pub org_id: Option<Uuid>,
    /// Also every organization's own version of a built-in dashboard that
    /// you can see (Engine → Dashboards).
    #[serde(default)]
    pub include_overrides: bool,
}

/// Built-in dashboards (each as your organization sees it), then shared
/// ones and your own.
#[utoipa::path(get, path = "/api/v1/dashboards", operation_id = "list_dashboards", tag = "analytics",
    params(ListDashboardsParams), responses((status = 200, body = Vec<Dashboard>)))]
pub async fn list_dashboards(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<ListDashboardsParams>,
) -> ApiResult<Json<Vec<Dashboard>>> {
    let scope = read_scope(&state, &authed).await?;
    let viewer = viewer(&state, &authed).await?;
    let from = looking_from(&state, &scope, params.org_id).await?;
    ensure_builtins(&state).await;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let stored = dashboards::list(&mut tx, &viewer).await.map_err(map)?;
    let mut builtins = match from {
        Some(org) => huxley_analytics::builtin::effective_all(&mut tx, org).await,
        None => huxley_analytics::builtin::stored(&mut tx).await,
    }
    .map_err(map)?;
    if params.include_overrides {
        for d in huxley_analytics::builtin::all_overrides(&mut tx)
            .await
            .map_err(map)?
        {
            if !builtins.iter().any(|b| b.id == d.id) {
                builtins.push(d);
            }
        }
    }
    tx.commit().await.map_err(db_err)?;
    let mut all = Vec::new();
    // A built-in dashboard for a module is listed only while it's on.
    for mut d in builtins {
        if module_on(&state, &d).await {
            mark_changed(&mut d);
            d.draft = None;
            all.push(d);
        }
    }
    // The list doesn't carry drafts.
    all.extend(stored.into_iter().map(|mut d| {
        d.draft = None;
        d
    }));
    Ok(Json(all))
}

/// A dashboard the caller can see: a uuid (that dashboard), or a built-in
/// one's key (e.g. `service-desk`): the version `org` sees (sc-170), its
/// own or the nearest above (default: the caller's organization). Built-in
/// dashboards are for every dashboard reader, and so are organizations'
/// versions of them where they show (at or above an organization the
/// caller can see).
pub(crate) async fn visible(
    state: &AppState,
    authed: &Authed,
    id: &str,
    org: Option<Uuid>,
) -> ApiResult<Dashboard> {
    let scope = read_scope(state, authed).await?;
    let found = if let Ok(uuid) = id.parse::<Uuid>() {
        let viewer = viewer(state, authed).await?;
        let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
        let mut found = dashboards::get(&mut tx, &viewer, uuid).await.map_err(map)?;
        tx.commit().await.map_err(db_err)?;
        if found.is_none() {
            // Not one of theirs: a built-in one, or an organization's
            // version of one that shows where they look.
            let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
            let family = huxley_analytics::builtin::by_id(&mut tx, uuid)
                .await
                .map_err(map)?;
            tx.commit().await.map_err(db_err)?;
            if let Some(d) = family {
                let shown = match (d.builtin, d.org_id) {
                    (true, _) => true,
                    (false, Some(at)) => above_scope(state, &scope, at).await?,
                    (false, None) => false,
                };
                found = shown.then_some(d);
            }
        }
        found
    } else {
        ensure_builtins(state).await;
        let from = looking_from(state, &scope, org).await?;
        let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
        let found = match from {
            Some(org) => huxley_analytics::builtin::effective(&mut tx, id, org).await,
            None => huxley_analytics::builtin::find(&mut tx, id).await,
        }
        .map_err(map)?;
        tx.commit().await.map_err(db_err)?;
        found
    };
    let found = found.ok_or_else(ApiError::not_found)?;
    if found.builtin_key.is_some() && !module_on(state, &found).await {
        return Err(ApiError::not_found());
    }
    finish(state, authed, found).await
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct GetDashboardParams {
    /// For a built-in dashboard's key: the version this organization sees
    /// (default: your organization's).
    pub org_id: Option<Uuid>,
}

/// One dashboard: a uuid, or a built-in one's key (e.g. `service-desk`, the
/// version your organization sees), with the library widgets it places,
/// and its draft for those who may change it.
#[utoipa::path(get, path = "/api/v1/dashboards/{id}", operation_id = "get_dashboard", tag = "analytics",
    params(("id" = String, Path), GetDashboardParams), responses((status = 200, body = Dashboard)))]
pub async fn get_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<String>,
    Query(params): Query<GetDashboardParams>,
) -> ApiResult<Json<Dashboard>> {
    Ok(Json(visible(&state, &authed, &id, params.org_id).await?))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct DashboardViewParams {
    /// A named range (default: the dashboard's).
    pub range: Option<String>,
    /// Only this organization and those below (and for a built-in
    /// dashboard's key, the version this organization sees).
    pub org_id: Option<Uuid>,
}

/// A dashboard as people see it: its published grid with each widget's
/// result, run with the viewer's own access.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardView {
    pub dashboard: Dashboard,
    pub range: String,
    /// In reading order.
    pub cells: Vec<RenderedCell>,
}

/// A dashboard's published grid, each widget run for the range (and
/// organization) with your own access.
#[utoipa::path(get, path = "/api/v1/dashboards/{id}/view", operation_id = "view_dashboard", tag = "analytics",
    params(("id" = String, Path), DashboardViewParams), responses((status = 200, body = DashboardView)))]
pub async fn view_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<String>,
    Query(params): Query<DashboardViewParams>,
) -> ApiResult<Json<DashboardView>> {
    let dashboard = visible(&state, &authed, &id, params.org_id).await?;
    let range = params
        .range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == r))
        .unwrap_or_else(|| dashboard.range().to_owned());
    let cells = render_cells(
        &state,
        &dashboard.spec.cells,
        &dashboard.library,
        &range,
        RunAs::Staff(&authed, params.org_id),
    )
    .await;
    Ok(Json(DashboardView {
        dashboard,
        range,
        cells,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewDashboardRequest {
    /// Where its library widgets are found from (and that organization's
    /// `dashboard:read` is needed).
    pub org_id: Uuid,
    pub spec: DashboardSpec,
    /// A named range (default: the spec's).
    #[serde(default)]
    pub range: Option<String>,
    /// Only this organization and those below.
    #[serde(default)]
    pub numbers_for: Option<Uuid>,
}

/// A grid that isn't published (a draft, a submission), rendered.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DashboardPreview {
    pub range: String,
    pub cells: Vec<RenderedCell>,
    /// The library widgets it places, by key.
    pub library: std::collections::BTreeMap<String, dashboards::LibraryWidget>,
}

/// Renders a grid as it would show (the designer's canvas, a submission's
/// review), each widget run with your own access. A spec that's wrong is a
/// 422 pointing at the cell.
#[utoipa::path(post, path = "/api/v1/dashboards/preview", operation_id = "preview_dashboard", tag = "analytics",
    request_body = PreviewDashboardRequest,
    responses((status = 200, body = DashboardPreview), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn preview_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<PreviewDashboardRequest>,
) -> ApiResult<Json<DashboardPreview>> {
    authed
        .require_at(&state, permissions::DASHBOARD_READ, body.org_id)
        .await?;
    dashboards::check(&body.spec).map_err(map)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let library = dashboards::library(&mut tx, Some(body.org_id), &body.spec.widget_keys())
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let range = body
        .range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == r))
        .unwrap_or_else(|| body.spec.range.clone());
    let cells = render_cells(
        &state,
        &body.spec.cells,
        &library,
        &range,
        RunAs::Staff(&authed, body.numbers_for),
    )
    .await;
    Ok(Json(DashboardPreview {
        range,
        cells,
        library,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateDashboard {
    /// Where it lives: shared there (and below), or personal.
    pub org_id: Uuid,
    /// Share it (needs `dashboard:manage` there); otherwise it's yours.
    #[serde(default)]
    pub shared: bool,
    /// Its key (default: made from its name), how packs and Git sync name it.
    #[serde(default)]
    pub key: Option<String>,
    /// An engine project to put it in at once (a shared dashboard only;
    /// needs `engine_project:manage` there).
    #[serde(default)]
    pub project_id: Option<Uuid>,
    pub dashboard: DashboardInput,
}

/// Adds a dashboard, published as version 1 (an empty grid unless a spec
/// is given).
#[utoipa::path(post, path = "/api/v1/dashboards", operation_id = "create_dashboard", tag = "analytics",
    request_body = CreateDashboard,
    responses((status = 201, body = Dashboard), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateDashboard>,
) -> ApiResult<(StatusCode, Json<Dashboard>)> {
    let permission = if body.shared {
        permissions::DASHBOARD_MANAGE
    } else {
        permissions::DASHBOARD_READ
    };
    authed.require_at(&state, permission, body.org_id).await?;
    if body.project_id.is_some() && !body.shared {
        return Err(ApiError::validation().with_field_error(
            "projectId",
            "Only a shared dashboard can be in an engine project.",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![body.org_id]))
        .await
        .map_err(db_err)?;
    let owner = (!body.shared).then_some(authed.user.auth.user.id);
    let mut created = dashboards::create(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        owner,
        body.key.as_deref(),
        &body.dashboard,
    )
    .await
    .map_err(map)?;
    if let Some(project) = body.project_id {
        let id = created.id.parse::<Uuid>().map_err(db_err)?;
        crate::engine_project_routes::join_new(
            &state,
            &authed,
            &mut tx,
            huxley_db::folders::FolderKind::Dashboard,
            body.org_id,
            id,
            project,
        )
        .await?;
        created.project_id = Some(project);
    }
    tx.commit().await.map_err(db_err)?;
    Ok((
        StatusCode::CREATED,
        Json(finish(&state, &authed, created).await?),
    ))
}

/// A stored dashboard the caller may change: their own, or shared where
/// they hold `dashboard:manage`.
async fn changeable(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Dashboard> {
    let scope = read_scope(state, authed).await?;
    let viewer = viewer(state, authed).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let found = dashboards::get(&mut tx, &viewer, id)
        .await
        .map_err(map)?
        .ok_or_else(ApiError::not_found)?;
    tx.commit().await.map_err(db_err)?;
    if found.owner_user_id.is_none() {
        let org = found.org_id.ok_or_else(ApiError::not_found)?;
        authed
            .require_at(state, permissions::DASHBOARD_MANAGE, org)
            .await?;
    } else if found.owner_user_id != Some(authed.user.auth.user.id) {
        return Err(ApiError::not_found());
    }
    Ok(found)
}

/// Runs `f` in a transaction at the dashboard's organization; `Ok(None)`
/// from it is a 409 (the draft changed meanwhile).
async fn in_org<F>(state: &AppState, authed: &Authed, org: Uuid, f: F) -> ApiResult<Dashboard>
where
    F: AsyncFnOnce(&mut sqlx::PgConnection) -> huxley_analytics::AnalyticsResult<Option<Dashboard>>,
{
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let done = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let done = done.ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "revision-conflict",
            "The draft changed",
        )
        .with_detail("It was changed by someone else since you loaded it. Reload and try again.")
    })?;
    finish(state, authed, done).await
}

/// Renames or describes it, shows it in the client portal or not, or
/// shares a personal dashboard (`shared`, with `dashboard:manage`).
#[utoipa::path(patch, path = "/api/v1/dashboards/{id}", operation_id = "update_dashboard", tag = "analytics",
    params(("id" = Uuid, Path)), request_body = DashboardDetails,
    responses((status = 200, body = Dashboard), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DashboardDetails>,
) -> ApiResult<Json<Dashboard>> {
    let current = changeable(&state, &authed, id).await?;
    let org = current.org_id.ok_or_else(ApiError::not_found)?;
    let sharing = body.shared == Some(true) && current.owner_user_id.is_some();
    if sharing {
        authed
            .require_at(&state, permissions::DASHBOARD_MANAGE, org)
            .await?;
    }
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        in_org(&state, &authed, org, async |tx| {
            if sharing {
                dashboards::share(&mut *tx, &ctx, id).await?;
            }
            dashboards::update_details(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Saves the draft (nothing is published). A draft saved meanwhile
/// (another `revision`) is a 409.
#[utoipa::path(put, path = "/api/v1/dashboards/{id}/draft", operation_id = "save_dashboard_draft", tag = "analytics",
    params(("id" = Uuid, Path)), request_body = DashboardDraft,
    responses((status = 200, body = Dashboard), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn save_dashboard_draft(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DashboardDraft>,
) -> ApiResult<Json<Dashboard>> {
    let current = changeable(&state, &authed, id).await?;
    let org = current.org_id.ok_or_else(ApiError::not_found)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        in_org(&state, &authed, org, async |tx| {
            dashboards::save_draft(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Publishes the draft as the next version: what people see from then on.
#[utoipa::path(post, path = "/api/v1/dashboards/{id}/publish", operation_id = "publish_dashboard", tag = "analytics",
    params(("id" = Uuid, Path)), request_body = PublishRequest,
    responses((status = 200, body = Dashboard), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn publish_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PublishRequest>,
) -> ApiResult<Json<Dashboard>> {
    let current = changeable(&state, &authed, id).await?;
    let org = current.org_id.ok_or_else(ApiError::not_found)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        in_org(&state, &authed, org, async |tx| {
            dashboards::publish(tx, &ctx, id, body.notes.as_deref()).await
        })
        .await?,
    ))
}

/// A stored dashboard's published versions, newest first.
#[utoipa::path(get, path = "/api/v1/dashboards/{id}/versions", operation_id = "list_dashboard_versions", tag = "analytics",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<DashboardVersion>)))]
pub async fn list_dashboard_versions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<DashboardVersion>>> {
    let d = visible(&state, &authed, &id.to_string(), None).await?;
    let org = d.org_id.ok_or_else(ApiError::not_found)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let all = dashboards::versions(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(all))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DashboardVersionSpec {
    pub version: i32,
    pub spec: DashboardSpec,
}

/// One published version's spec.
#[utoipa::path(get, path = "/api/v1/dashboards/{id}/versions/{version}", operation_id = "get_dashboard_version", tag = "analytics",
    params(("id" = Uuid, Path), ("version" = i32, Path)), responses((status = 200, body = DashboardVersionSpec)))]
pub async fn get_dashboard_version(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, version)): Path<(Uuid, i32)>,
) -> ApiResult<Json<DashboardVersionSpec>> {
    let d = visible(&state, &authed, &id.to_string(), None).await?;
    let org = d.org_id.ok_or_else(ApiError::not_found)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let spec = dashboards::version_spec(&mut tx, id, version)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(DashboardVersionSpec {
        version,
        spec: spec.ok_or_else(ApiError::not_found)?,
    }))
}

#[utoipa::path(delete, path = "/api/v1/dashboards/{id}", operation_id = "delete_dashboard", tag = "analytics",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let current = changeable(&state, &authed, id).await?;
    if current.builtin {
        return Err(ApiError::conflict(
            "A built-in dashboard can't be deleted. Reset it to what Huxley ships instead.",
        ));
    }
    if current.customized {
        return Err(ApiError::conflict(
            "An organization's version of a built-in dashboard isn't deleted: reset it to the built-in instead.",
        ));
    }
    let org = current.org_id.ok_or_else(ApiError::not_found)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    dashboards::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Resets a built-in dashboard. The built-in itself (`dashboard:manage` at
/// the root organization, where it lives): what Huxley ships is published
/// as its next version, with the shipped name and description; its widgets
/// are reset on their own. An organization's version of one
/// (`dashboard:manage` there): it's deleted, and the version above it
/// shows there again, which is returned.
#[utoipa::path(post, path = "/api/v1/dashboards/{id}/reset", operation_id = "reset_dashboard", tag = "analytics",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Dashboard), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn reset_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Dashboard>> {
    let current = changeable(&state, &authed, id).await?;
    let Some(key) = current.builtin_key.clone() else {
        return Err(ApiError::conflict(
            "Only a built-in dashboard can be reset.",
        ));
    };
    let org = current.org_id.ok_or_else(ApiError::not_found)?;
    if current.customized {
        let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
            .await
            .map_err(db_err)?;
        huxley_reports::builtin_dashboards::remove_override(&mut tx, &authed.user.ctx, id)
            .await
            .map_err(db_err)?
            .ok_or_else(ApiError::not_found)?;
        let now = huxley_analytics::builtin::effective(&mut tx, &key, org)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(db_err)?;
        return Ok(Json(
            finish(&state, &authed, now.ok_or_else(ApiError::not_found)?).await?,
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let reset =
        huxley_reports::builtin_dashboards::reset_dashboard(&mut tx, &authed.user.ctx, id, &key)
            .await
            .map_err(db_err)?;
    if !reset {
        return Err(ApiError::conflict(
            "Huxley doesn't ship this dashboard any more.",
        ));
    }
    tx.commit().await.map_err(db_err)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let now = dashboards::get_any(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(
        finish(&state, &authed, now.ok_or_else(ApiError::not_found)?).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateDashboardOverride {
    /// The organization that gets its own version (not the root: the
    /// built-in itself is changed there).
    pub org_id: Uuid,
}

/// Gives an organization its own version of a built-in dashboard (sc-170),
/// for it and the organizations below it: a copy of the version it sees now,
/// published as version 1, which the designer then changes. Needs
/// `dashboard:manage` there. `id` is the built-in's key or the id of any
/// version of it. 409 at the root, or when it has its own version already.
#[utoipa::path(post, path = "/api/v1/dashboards/{id}/overrides", operation_id = "create_dashboard_override", tag = "analytics",
    params(("id" = String, Path)), request_body = CreateDashboardOverride,
    responses((status = 201, body = Dashboard), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_override(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<String>,
    Json(body): Json<CreateDashboardOverride>,
) -> ApiResult<(StatusCode, Json<Dashboard>)> {
    let source = visible(&state, &authed, &id, Some(body.org_id)).await?;
    let Some(key) = source.builtin_key.clone() else {
        return Err(ApiError::conflict(
            "Only a built-in dashboard can have an organization's own version.",
        ));
    };
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![body.org_id]))
        .await
        .map_err(db_err)?;
    let made = huxley_reports::builtin_dashboards::create_override(
        &mut tx,
        &authed.user.ctx,
        &key,
        body.org_id,
    )
    .await
    .map_err(db_err)?;
    let made = match made {
        OverrideMade::Made(made) => made,
        OverrideMade::Root => {
            return Err(ApiError::conflict(
                "This is the top organization: change the built-in dashboard itself.",
            ));
        }
        OverrideMade::Exists(_) => {
            return Err(ApiError::conflict(
                "That organization has its own version of this dashboard already.",
            ));
        }
        OverrideMade::NotFound => return Err(ApiError::not_found()),
    };
    let now = dashboards::get_any(&mut tx, made).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok((
        StatusCode::CREATED,
        Json(finish(&state, &authed, now.ok_or_else(ApiError::not_found)?).await?),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyDashboard {
    /// Where the copy lives (yours, personal).
    pub org_id: Uuid,
    /// Its name (default: "Copy of …").
    #[serde(default)]
    pub name: Option<String>,
}

/// Copies a dashboard you can see (built-in, shared or yours), as
/// published, into a new personal one. Its library widgets stay placed by
/// key: they're found from the copy's organization up.
#[utoipa::path(post, path = "/api/v1/dashboards/{id}/copy", operation_id = "copy_dashboard", tag = "analytics",
    params(("id" = String, Path)), request_body = CopyDashboard,
    responses((status = 201, body = Dashboard)))]
pub async fn copy_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<String>,
    Json(body): Json<CopyDashboard>,
) -> ApiResult<(StatusCode, Json<Dashboard>)> {
    let source = visible(&state, &authed, &id, None).await?;
    authed
        .require_at(&state, permissions::DASHBOARD_READ, body.org_id)
        .await?;
    let name = body
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            format!("Copy of {}", source.name)
                .chars()
                .take(100)
                .collect()
        });
    let input = DashboardInput {
        name,
        description: source.description,
        spec: Some(source.spec),
    };
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![body.org_id]))
        .await
        .map_err(db_err)?;
    let created = dashboards::create(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        Some(authed.user.auth.user.id),
        None,
        &input,
    )
    .await
    .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok((
        StatusCode::CREATED,
        Json(finish(&state, &authed, created).await?),
    ))
}

/// Submits your personal dashboard for publishing to an audience (teams,
/// roles, the client portal), as it is now. Someone with
/// `dashboard:manage` there approves or rejects it.
#[utoipa::path(post, path = "/api/v1/dashboards/{id}/submit", operation_id = "submit_dashboard", tag = "analytics",
    params(("id" = Uuid, Path)), request_body = SubmitInput,
    responses((status = 201, body = Submission), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn submit_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SubmitInput>,
) -> ApiResult<(StatusCode, Json<Submission>)> {
    let current = visible(&state, &authed, &id.to_string(), None).await?;
    let org = current.org_id.ok_or_else(ApiError::not_found)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let submitted = publishing::submit(
        &mut tx,
        &authed.user.ctx,
        authed.user.auth.user.id,
        id,
        &body,
    )
    .await
    .map_err(map)?
    .ok_or_else(ApiError::not_found)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(submitted)))
}

/// A dashboard's submissions and publications, newest first (its author,
/// or those who manage dashboards there).
#[utoipa::path(get, path = "/api/v1/dashboards/{id}/submissions", operation_id = "list_dashboard_submissions", tag = "analytics",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Submission>)))]
pub async fn dashboard_submissions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Submission>>> {
    let current = visible(&state, &authed, &id.to_string(), None).await?;
    let org = current.org_id.ok_or_else(ApiError::not_found)?;
    let mine = current.owner_user_id == Some(authed.user.auth.user.id)
        || current.created_by == Some(authed.user.auth.user.id);
    if !mine {
        authed
            .require_at(&state, permissions::DASHBOARD_MANAGE, org)
            .await?;
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let all = publishing::for_dashboard(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(all))
}

/// Submissions waiting for you: pending where you manage dashboards,
/// oldest first.
#[utoipa::path(get, path = "/api/v1/dashboard-submissions", operation_id = "list_pending_dashboard_submissions", tag = "analytics",
    responses((status = 200, body = Vec<Submission>)))]
pub async fn pending_submissions(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Submission>>> {
    let scope = authed
        .permission_scope(&state, permissions::DASHBOARD_MANAGE, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let all = publishing::pending(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(all))
}

/// One submission: its author's, or for those who manage dashboards there.
#[utoipa::path(get, path = "/api/v1/dashboard-submissions/{id}", operation_id = "get_dashboard_submission", tag = "analytics",
    params(("id" = Uuid, Path)), responses((status = 200, body = Submission)))]
pub async fn get_submission(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Submission>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = publishing::get(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let found = found.ok_or_else(ApiError::not_found)?;
    if found.submitted_by != Some(authed.user.auth.user.id) {
        authed
            .require_at(&state, permissions::DASHBOARD_MANAGE, found.org_id)
            .await
            .map_err(|_| ApiError::not_found())?;
    }
    Ok(Json(found))
}

/// The teams and roles a dashboard can be published to.
#[utoipa::path(get, path = "/api/v1/dashboard-audiences", operation_id = "list_dashboard_audiences", tag = "analytics",
    responses((status = 200, body = publishing::Audiences)))]
pub async fn list_audiences(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<publishing::Audiences>> {
    read_scope(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let all = publishing::audiences(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(all))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecideSubmission {
    /// Required to reject: what to change.
    #[serde(default)]
    pub comment: Option<String>,
}

async fn decide(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    approve: bool,
    comment: Option<&str>,
) -> ApiResult<Json<Submission>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = publishing::get(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let found = found.ok_or_else(ApiError::not_found)?;
    authed
        .require_at(state, permissions::DASHBOARD_MANAGE, found.org_id)
        .await?;
    if found.submitted_by == Some(authed.user.auth.user.id) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Someone else has to decide your own submission",
        ));
    }
    // An approval workflow asking about it decides it (sc-333).
    if crate::approval_routes::through_open_approval(
        state,
        authed,
        "submission_id",
        id,
        approve,
        comment,
    )
    .await?
    {
        return Ok(Json(found));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![found.org_id]))
        .await
        .map_err(db_err)?;
    let decided = publishing::decide(&mut tx, &authed.user.ctx, id, approve, comment)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    decided
        .map(Json)
        .ok_or_else(|| ApiError::conflict("It has already been decided or withdrawn."))
}

/// Approves a submission: the dashboard is shared with the audience asked
/// for, as it was submitted.
#[utoipa::path(post, path = "/api/v1/dashboard-submissions/{id}/approve", operation_id = "approve_dashboard_submission", tag = "analytics",
    params(("id" = Uuid, Path)), request_body = DecideSubmission,
    responses((status = 200, body = Submission), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn approve_submission(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DecideSubmission>,
) -> ApiResult<Json<Submission>> {
    decide(&state, &authed, id, true, body.comment.as_deref()).await
}

/// Rejects a submission with a comment; the dashboard stays personal.
#[utoipa::path(post, path = "/api/v1/dashboard-submissions/{id}/reject", operation_id = "reject_dashboard_submission", tag = "analytics",
    params(("id" = Uuid, Path)), request_body = DecideSubmission,
    responses((status = 200, body = Submission), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn reject_submission(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DecideSubmission>,
) -> ApiResult<Json<Submission>> {
    decide(&state, &authed, id, false, body.comment.as_deref()).await
}

/// Withdraws your pending submission.
#[utoipa::path(post, path = "/api/v1/dashboard-submissions/{id}/withdraw", operation_id = "withdraw_dashboard_submission", tag = "analytics",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn withdraw_submission(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let done = publishing::withdraw(&mut tx, &authed.user.ctx, authed.user.auth.user.id, id)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    if done {
        // Nobody needs to approve it now (sc-364).
        crate::approval_routes::withdraw(&state, "submission_id", id).await?;
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ExportParams {
    /// `csv`, `xlsx` or `pdf`.
    pub format: String,
    /// A named range (default: the dashboard's).
    pub range: Option<String>,
    /// Only this organization and those below.
    pub org_id: Option<Uuid>,
    /// A PDF's paper, landscape: `a4` (the default) or `letter`.
    pub paper: Option<String>,
}

/// Downloads a dashboard, each widget as you may see it: a CSV or an XLSX
/// workbook (a sheet per widget) of their numbers, or a PDF of the grid as
/// it shows, charts and code visuals drawn.
#[utoipa::path(get, path = "/api/v1/dashboards/{id}/export", operation_id = "export_dashboard", tag = "analytics",
    params(("id" = String, Path), ExportParams),
    responses((status = 200, description = "The file", content_type = "application/octet-stream", body = Vec<u8>)))]
pub async fn export_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<String>,
    axum::extract::Query(params): axum::extract::Query<ExportParams>,
) -> ApiResult<axum::response::Response> {
    use huxley_analytics::export;
    let format = export::Format::parse(&params.format)
        .ok_or_else(|| ApiError::validation().with_field_error("/format", "csv, xlsx or pdf"))?;
    let paper = match params.paper.as_deref() {
        None | Some("") => huxley_reports::dashboard::Paper::default(),
        Some(p) => huxley_reports::dashboard::Paper::parse(p)
            .ok_or_else(|| ApiError::validation().with_field_error("/paper", "a4 or letter"))?,
    };
    let dashboard = visible(&state, &authed, &id, params.org_id).await?;
    let range = params
        .range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == r))
        .unwrap_or_else(|| dashboard.range().to_owned());
    let only: Option<Vec<Uuid>> = match params.org_id {
        Some(org) => {
            let mut tx = begin_scoped(&state.db, &OrgScope::System)
                .await
                .map_err(db_err)?;
            let ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT id FROM organizations WHERE path <@ (SELECT path FROM organizations WHERE id = $1)",
            )
            .bind(org)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
            tx.commit().await.map_err(db_err)?;
            Some(ids)
        }
        None => None,
    };
    let pool = state.read_db.as_ref().unwrap_or(&state.db).clone();
    let mut resolved = export::Resolved::new();
    for key in export::sources(&dashboard) {
        let found = match crate::analytics_routes::source_and_scope(&state, &authed, &key).await {
            Err(_) => Err("Not available to you.".to_owned()),
            Ok((source, scope)) => Ok((
                source,
                match (scope, &only) {
                    (scope, None) => scope,
                    (huxley_analytics::Scope::All, Some(ids)) => {
                        huxley_analytics::Scope::Orgs(ids.clone())
                    }
                    (huxley_analytics::Scope::Orgs(mine), Some(ids)) => {
                        huxley_analytics::Scope::Orgs(
                            mine.into_iter().filter(|o| ids.contains(o)).collect(),
                        )
                    }
                },
            )),
        };
        resolved.insert(key, found);
    }
    let bytes = huxley_reports::dashboard::export(
        &pool,
        &state.analytics,
        &dashboard,
        &range,
        &resolved,
        format,
        paper,
    )
    .await
    .map_err(db_err)?;
    let name = export::file_name(&dashboard.name, format);
    axum::response::Response::builder()
        .header(axum::http::header::CONTENT_TYPE, format.content_type())
        .header(
            axum::http::header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        )
        .body(axum::body::Body::from(bytes))
        .map_err(db_err)
}
