//! Home dashboards (sc-263): the staff home page shows the dashboard
//! assigned to you (`GET /home`), found as `huxley_analytics::home` says:
//! yours, your teams', your roles', your organization's default, else the
//! built-in Home dashboard. Anyone signed in has a home page; its widgets
//! run with your own access and its panels show your own work.
//!
//! Assignments (`/home-dashboards`) are set at an organization with
//! `dashboard:manage` there, for a person, a team, a role or everyone
//! there.
//!
//! sc-284: where an admin allows it (`/home-dashboards/settings`), people
//! choose their own (`PUT /home/choice`) from the dashboards they can see;
//! their choice comes first. `/home-dashboards/preview` shows an admin
//! which dashboard one person gets, and why.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use huxley_analytics::dashboards::{self, Dashboard};
use huxley_analytics::home::{self, Assignment, AssignmentInput, ChoiceSetting, Target};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::analytics_routes::map;
use crate::authz::Authed;
use crate::dashboard_routes::{can_change, ensure_builtins, module_on, visible};
use crate::widget_routes::{RenderedCell, RunAs, render_cells};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/home", get(view_home))
        .route("/home/choice", put(choose_home))
        .route(
            "/home-dashboards/settings",
            get(home_choice_setting).put(set_home_choice_setting),
        )
        .route("/home-dashboards/preview", get(preview_home))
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
    /// You chose it yourself (sc-284): no assignment is used.
    pub chosen: bool,
    /// Who the assignment is for (none: your own choice, or the built-in
    /// Home dashboard, as no assignment applies).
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
    /// Whether you may choose your own, and what you chose.
    pub choice: HomeChoice,
}

/// A person's own choice of Home dashboard (sc-284).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HomeChoice {
    /// An admin lets people at their organization choose their own.
    pub allowed: bool,
    /// What they chose (kept, but not used, while choosing isn't allowed).
    pub dashboard_id: Option<Uuid>,
    pub dashboard_name: Option<String>,
}

/// An assignment that applies to a person, and what came of it.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HomeCandidate {
    pub assignment: Assignment,
    /// `won` (the one shown), `passed-over` (one before it won), or
    /// `unavailable` (its dashboard is gone, or its module is off).
    pub outcome: String,
}

/// How one person's Home dashboard is found: whom it's for, from where,
/// and what came first.
struct Resolved {
    org: Option<Uuid>,
    dashboard: Dashboard,
    from: HomeFrom,
    candidates: Vec<HomeCandidate>,
    choice: HomeChoice,
}

/// Finds `user`'s Home dashboard: their own choice (where allowed), else
/// the first assignment that applies whose dashboard can show, else the
/// built-in Home dashboard as their organization sees it.
async fn resolve(state: &AppState, user: Uuid) -> ApiResult<Resolved> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org = home::home_org(&mut tx, user).await.map_err(map)?;
    let (assigned, allowed) = match org {
        Some(org) => (
            home::candidates(&mut tx, user, org).await.map_err(map)?,
            home::choice_setting(&mut tx, org)
                .await
                .map_err(map)?
                .self_choice,
        ),
        None => (Vec::new(), false),
    };
    let chosen = home::choice(&mut tx, user).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    ensure_builtins(state).await;
    let choice = HomeChoice {
        allowed,
        dashboard_id: chosen.as_ref().map(|c| c.0),
        dashboard_name: chosen.map(|c| c.1),
    };

    let mut found: Option<(Dashboard, HomeFrom)> = None;
    if let (Some(org), true, Some(id)) = (org, allowed, choice.dashboard_id)
        && let Some(d) = shown(state, id, org).await?
    {
        found = Some((
            d,
            HomeFrom {
                chosen: true,
                target: None,
                target_name: None,
                assignment_id: None,
                org_id: None,
                org_name: None,
            },
        ));
    }
    let mut candidates = Vec::new();
    for a in assigned {
        if found.is_some() {
            candidates.push(HomeCandidate {
                assignment: a,
                outcome: "passed-over".into(),
            });
            continue;
        }
        let Some(org) = org else { break };
        if let Some(d) = shown(state, a.dashboard_id, org).await? {
            found = Some((
                d,
                HomeFrom {
                    chosen: false,
                    target: Some(a.target.0),
                    target_name: a.target_name.clone(),
                    assignment_id: Some(a.id),
                    org_id: Some(a.org_id),
                    org_name: Some(a.org_name.clone()),
                },
            ));
            candidates.push(HomeCandidate {
                assignment: a,
                outcome: "won".into(),
            });
        } else {
            candidates.push(HomeCandidate {
                assignment: a,
                outcome: "unavailable".into(),
            });
        }
    }
    let (dashboard, from) = match found {
        Some(f) => f,
        None => builtin_home(state, org).await?,
    };
    Ok(Resolved {
        org,
        dashboard,
        from,
        candidates,
        choice,
    })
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
        chosen: false,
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
    let Resolved {
        mut dashboard,
        from,
        choice,
        ..
    } = resolve(&state, authed.user.auth.user.id).await?;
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
        choice,
    }))
}

/// Your own Home dashboard: one you can see, or none to go back to the one
/// assigned to you.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HomeChoiceInput {
    #[serde(default)]
    pub dashboard_id: Option<Uuid>,
}

/// Chooses your own Home dashboard (sc-284), from the dashboards you can
/// see, where an admin lets people at your organization choose. Clearing
/// your choice is always allowed.
#[utoipa::path(put, path = "/api/v1/home/choice", operation_id = "choose_home", tag = "analytics",
    request_body = HomeChoiceInput,
    responses((status = 200, body = HomeChoice), (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn choose_home(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<HomeChoiceInput>,
) -> ApiResult<Json<HomeChoice>> {
    let user = authed.user.auth.user.id;
    let stored = match body.dashboard_id {
        None => None,
        Some(id) => {
            let mut tx = begin_scoped(&state.db, &OrgScope::System)
                .await
                .map_err(db_err)?;
            let org = home::home_org(&mut tx, user).await.map_err(map)?;
            let allowed = match org {
                Some(org) => {
                    home::choice_setting(&mut tx, org)
                        .await
                        .map_err(map)?
                        .self_choice
                }
                None => false,
            };
            tx.commit().await.map_err(db_err)?;
            if !allowed {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Your organization doesn't let people choose their own Home dashboard",
                ));
            }
            // One you can see (else it's not there, as far as you know).
            if visible(&state, &authed, &id.to_string(), None)
                .await
                .is_err()
            {
                return Err(ApiError::validation()
                    .with_field_error("/dashboardId", "pick a dashboard you can see"));
            }
            let mut tx = begin_scoped(&state.db, &OrgScope::System)
                .await
                .map_err(db_err)?;
            let stored = home::choosable(&mut tx, id).await.map_err(map)?;
            tx.commit().await.map_err(db_err)?;
            Some(stored)
        }
    };
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    home::set_choice(&mut tx, &authed.user.ctx, user, stored)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let r = resolve(&state, user).await?;
    Ok(Json(r.choice))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct HomeSettingParams {
    /// The organization (`dashboard:manage` there).
    pub org_id: Uuid,
}

/// Whether people at an organization may choose their own Home dashboard
/// (sc-284): the nearest setting at or above it.
#[utoipa::path(get, path = "/api/v1/home-dashboards/settings", operation_id = "home_choice_setting", tag = "analytics",
    params(HomeSettingParams), responses((status = 200, body = ChoiceSetting)))]
pub async fn home_choice_setting(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<HomeSettingParams>,
) -> ApiResult<Json<ChoiceSetting>> {
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, params.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = home::choice_setting(&mut tx, params.org_id)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(found))
}

/// Whether people at an organization (and below) may choose their own.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HomeChoiceSettingInput {
    pub org_id: Uuid,
    /// True or false; none to use the setting above (by default, no).
    #[serde(default)]
    pub self_choice: Option<bool>,
}

/// Lets people at an organization (and those below, unless one nearer says
/// otherwise) choose their own Home dashboard, or stops them.
#[utoipa::path(put, path = "/api/v1/home-dashboards/settings", operation_id = "set_home_choice_setting", tag = "analytics",
    request_body = HomeChoiceSettingInput, responses((status = 200, body = ChoiceSetting)))]
pub async fn set_home_choice_setting(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<HomeChoiceSettingInput>,
) -> ApiResult<Json<ChoiceSetting>> {
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![body.org_id]))
        .await
        .map_err(db_err)?;
    home::set_choice_setting(&mut tx, &authed.user.ctx, body.org_id, body.self_choice)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = home::choice_setting(&mut tx, body.org_id)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(found))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct HomePreviewParams {
    pub user_id: Uuid,
}

/// The dashboard a Home dashboard preview found.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HomePreviewDashboard {
    pub id: String,
    pub name: String,
    /// A built-in dashboard's key.
    pub key: Option<String>,
    /// The organization it's stored at (a built-in one's version).
    pub org_id: Option<Uuid>,
}

/// Which Home dashboard one person gets, and why (sc-284).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HomePreview {
    pub user_id: Uuid,
    pub user_name: String,
    /// Their organization: the deepest one at or above every one where they
    /// hold a role.
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
    pub dashboard: HomePreviewDashboard,
    pub from: HomeFrom,
    /// The assignments that apply to them, best first.
    pub candidates: Vec<HomeCandidate>,
    pub choice: HomeChoice,
}

/// Who sees what: which Home dashboard a person's home page shows, which
/// assignment won and what applied before and after it. For those who
/// manage dashboards at the person's organization; it names the dashboard,
/// it doesn't render it as them.
#[utoipa::path(get, path = "/api/v1/home-dashboards/preview", operation_id = "preview_home", tag = "analytics",
    params(HomePreviewParams), responses((status = 200, body = HomePreview),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn preview_home(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<HomePreviewParams>,
) -> ApiResult<Json<HomePreview>> {
    // Only those who manage dashboards somewhere get to ask at all.
    let manage = authed
        .permission_scope(&state, permissions::DASHBOARD_MANAGE, None)
        .await?;
    if matches!(&manage, OrgScope::Orgs(orgs) if orgs.is_empty()) {
        return Err(ApiError::forbidden());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let person = huxley_auth::find_user(&mut tx, params.user_id)
        .await
        .map_err(db_err)?;
    let org = home::home_org(&mut tx, params.user_id).await.map_err(map)?;
    let org_name: Option<String> = match org {
        Some(org) => sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
            .bind(org)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?,
        None => None,
    };
    tx.commit().await.map_err(db_err)?;
    let person = person.ok_or_else(ApiError::not_found)?;
    let org = org.ok_or_else(ApiError::not_found)?;
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, org)
        .await?;
    let r = resolve(&state, person.id).await?;
    Ok(Json(HomePreview {
        user_id: person.id,
        user_name: person.display_name,
        org_id: r.org,
        org_name,
        dashboard: HomePreviewDashboard {
            id: r.dashboard.id,
            name: r.dashboard.name,
            key: r.dashboard.builtin_key,
            org_id: r.dashboard.org_id,
        },
        from: r.from,
        candidates: r.candidates,
        choice: r.choice,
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
