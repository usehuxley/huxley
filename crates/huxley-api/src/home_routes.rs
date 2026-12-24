//! Home dashboards (sc-263): the staff home page shows the dashboard
//! assigned to you (`GET /home`), found as `huxley_analytics::home` says:
//! yours, your teams', your roles', your organization's default, else the
//! built-in Home dashboard. Anyone signed in has a home page; its widgets
//! run with your own access and its panels show your own work.
//!
//! Assignments (`/home-dashboards`) are set at an organization with
//! `dashboard:manage` there, for a person, a team, a role or everyone
//! there.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use huxley_analytics::dashboards::{self, Dashboard};
use huxley_analytics::home::{self, Assignment, AssignmentInput, Target};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::analytics_routes::map;
use crate::authz::Authed;
use crate::dashboard_routes::{can_change, ensure_builtins, module_on};
use crate::widget_routes::{RenderedCell, RunAs, render_cells};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/home", get(view_home))
        .route(
            "/home-dashboards",
            get(list_home_dashboards).post(set_home_dashboard),
        )
        .route("/home-dashboards/{id}", delete(remove_home_dashboard))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HomeParams {
    /// A named range (default: the dashboard's).
    pub range: Option<String>,
}

/// Why this dashboard is your Home dashboard.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HomeFrom {
    /// Who the assignment is for (none: the built-in Home dashboard, as no
    /// assignment applies).
    pub target: Option<Target>,
    /// The role or team's name, or yours.
    pub target_name: Option<String>,
    pub assignment_id: Option<Uuid>,
    /// Where the assignment is set.
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
}

/// Your home page's dashboard, rendered for you.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HomeView {
    pub dashboard: Dashboard,
    pub range: String,
    /// In reading order. Panels carry no result: the page draws them with
    /// your own work.
    pub cells: Vec<RenderedCell>,
    pub from: HomeFrom,
    /// You may change this dashboard (open it in the designer).
    pub can_edit: bool,
}

/// The dashboard an assignment names, as `org` sees it: a built-in one (or
/// an organization's version of one) is the nearest version at or above
/// `org` (sc-170). None when it's gone, or its module is off.
async fn shown(state: &AppState, id: Uuid, org: Uuid) -> ApiResult<Option<Dashboard>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut found = dashboards::get_any(&mut tx, id).await.map_err(map)?;
    if let Some(key) = found.as_ref().and_then(|d| d.builtin_key.clone()) {
        found = huxley_analytics::builtin::effective(&mut tx, &key, org)
            .await
            .map_err(map)?;
    }
    tx.commit().await.map_err(db_err)?;
    match found {
        Some(d) if d.builtin_key.is_none() || module_on(state, &d).await => Ok(Some(d)),
        _ => Ok(None),
    }
}

/// The built-in Home dashboard as `org` sees it (an organization's own
/// version, else the built-in), for those no assignment applies to.
async fn builtin_home(state: &AppState, org: Option<Uuid>) -> ApiResult<(Dashboard, HomeFrom)> {
    let builtin = HomeFrom {
        target: None,
        target_name: None,
        assignment_id: None,
        org_id: None,
        org_name: None,
    };
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let stored = match org {
        Some(org) => huxley_analytics::builtin::effective(&mut tx, dashboards::HOME, org).await,
        None => huxley_analytics::builtin::find(&mut tx, dashboards::HOME).await,
    }
    .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    // Not installed (yet): what Huxley ships.
    let d = stored.or_else(|| {
        dashboards::builtin()
            .into_iter()
            .find(|d| d.key.as_deref() == Some(dashboards::HOME))
    });
    Ok((d.ok_or_else(ApiError::not_found)?, builtin))
}

/// Your Home dashboard: the one assigned to you, your teams, your roles or
/// your organization (in that order), else the built-in Home dashboard;
/// each widget run with your own access.
#[utoipa::path(get, path = "/api/v1/home", operation_id = "view_home", tag = "analytics",
    params(HomeParams), responses((status = 200, body = HomeView)))]
pub async fn view_home(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<HomeParams>,
) -> ApiResult<Json<HomeView>> {
    let user = authed.user.auth.user.id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org = home::home_org(&mut tx, user).await.map_err(map)?;
    let candidates = match org {
        Some(org) => home::candidates(&mut tx, user, org).await.map_err(map)?,
        None => Vec::new(),
    };
    tx.commit().await.map_err(db_err)?;
    ensure_builtins(&state).await;

    let mut chosen: Option<(Dashboard, HomeFrom)> = None;
    if let Some(org) = org {
        for a in candidates {
            if let Some(d) = shown(&state, a.dashboard_id, org).await? {
                chosen = Some((
                    d,
                    HomeFrom {
                        target: Some(a.target.0),
                        target_name: a.target_name,
                        assignment_id: Some(a.id),
                        org_id: Some(a.org_id),
                        org_name: Some(a.org_name),
                    },
                ));
                break;
            }
        }
    }
    let (mut dashboard, from) = if let Some(c) = chosen {
        c
    } else {
        builtin_home(&state, org).await?
    };
    let can_edit = dashboard.org_id.is_some() && can_change(&state, &authed, &dashboard).await;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    dashboards::resolve(&mut tx, &mut dashboard)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    dashboard.draft = None;
    let range = params
        .range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == r))
        .unwrap_or_else(|| dashboard.range().to_owned());
    let cells = render_cells(
        &state,
        &dashboard.spec.cells,
        &dashboard.library,
        &range,
        RunAs::Staff(&authed, None),
    )
    .await;
    Ok(Json(HomeView {
        dashboard,
        range,
        cells,
        from,
        can_edit,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct HomeDashboardsParams {
    /// The assignments that apply at this organization: its own and those
    /// above it (`dashboard:manage` there).
    pub org_id: Option<Uuid>,
    /// Or: the assignments naming this dashboard, where you manage
    /// dashboards.
    pub dashboard_id: Option<Uuid>,
}

/// Home dashboard assignments: those that apply at an organization (its
/// own, then those above it, nearest first), or those naming a dashboard.
#[utoipa::path(get, path = "/api/v1/home-dashboards", operation_id = "list_home_dashboards", tag = "analytics",
    params(HomeDashboardsParams), responses((status = 200, body = Vec<Assignment>)))]
pub async fn list_home_dashboards(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<HomeDashboardsParams>,
) -> ApiResult<Json<Vec<Assignment>>> {
    match (params.org_id, params.dashboard_id) {
        (Some(org), _) => {
            authed
                .require_at(&state, permissions::DASHBOARD_MANAGE, org)
                .await?;
            let mut tx = begin_scoped(&state.db, &OrgScope::System)
                .await
                .map_err(db_err)?;
            let found = home::list(&mut tx, org).await.map_err(map)?;
            tx.commit().await.map_err(db_err)?;
            Ok(Json(found))
        }
        (None, Some(dashboard)) => {
            let scope = authed
                .permission_scope(&state, permissions::DASHBOARD_MANAGE, None)
                .await?;
            let mut tx = begin_scoped(&state.db, &OrgScope::System)
                .await
                .map_err(db_err)?;
            let found = home::of_dashboard(&mut tx, dashboard).await.map_err(map)?;
            tx.commit().await.map_err(db_err)?;
            Ok(Json(
                found
                    .into_iter()
                    .filter(|a| match &scope {
                        OrgScope::System => true,
                        OrgScope::Orgs(ids) => ids.contains(&a.org_id),
                    })
                    .collect(),
            ))
        }
        (None, None) => Err(ApiError::validation()
            .with_field_error("/orgId", "give an organization or a dashboard")),
    }
}

/// Sets a Home dashboard for a person, a team, a role or everyone at an
/// organization (and those below it), replacing the one set there for the
/// same target. The dashboard is a shared one of that organization or
/// above it (or a built-in one).
#[utoipa::path(post, path = "/api/v1/home-dashboards", operation_id = "set_home_dashboard", tag = "analytics",
    request_body = AssignmentInput,
    responses((status = 200, body = Assignment), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_home_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<AssignmentInput>,
) -> ApiResult<Json<Assignment>> {
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![body.org_id]))
        .await
        .map_err(db_err)?;
    let set = home::set(&mut tx, &authed.user.ctx, &body)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(set))
}

/// Removes a Home dashboard assignment: the next one that applies shows
/// instead.
#[utoipa::path(delete, path = "/api/v1/home-dashboards/{id}", operation_id = "remove_home_dashboard", tag = "analytics",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn remove_home_dashboard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = home::get(&mut tx, id).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let found = found.ok_or_else(ApiError::not_found)?;
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, found.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![found.org_id]))
        .await
        .map_err(db_err)?;
    home::remove(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}
