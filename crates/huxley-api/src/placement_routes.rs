//! Widgets on other pages (ADR-134): client pages and the client portal
//! each show a page layout found from an organization up. `dashboard:read`
//! there to see one, `dashboard:manage` to set one. Staff run each widget
//! with their own access, limited to that client. The portal's layout
//! renders for the portal account's company only (`portal_routes`). The
//! staff home page shows a Home dashboard instead (sc-263, `home_routes`).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use huxley_analytics::dashboards::{self, DashboardSpec, LibraryWidget};
use huxley_analytics::placements::{self, Layout, Place};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::Perm;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::analytics_routes::map;
use crate::authz::Authed;
use crate::portal_routes::PortalAuthed;
use crate::widget_routes::{RenderedCell, RunAs, range_or_default, render_cells};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/widget-layouts/{place}",
            get(get_layout).put(set_layout).delete(clear_layout),
        )
        .route("/widget-layouts/{place}/view", get(view_layout))
}

pub fn portal_routes() -> Router<AppState> {
    Router::new().route("/widgets", get(portal_widgets))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn place_of(s: &str) -> ApiResult<Place> {
    Place::parse(s).ok_or_else(ApiError::not_found)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct LayoutParams {
    /// The organization the page is for (its layout, or the nearest above).
    pub org_id: Uuid,
    /// A named range (default: the layout's).
    pub range: Option<String>,
}

/// A place's layout for an organization, with the library widgets it places.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LayoutFound {
    /// None: no layout here or above.
    pub layout: Option<Layout>,
    /// Set at the organization asked about (not inherited).
    pub here: bool,
    pub library: BTreeMap<String, LibraryWidget>,
}

async fn found(state: &AppState, org: Uuid, place: Place) -> ApiResult<LayoutFound> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let layout = placements::find(&mut tx, org, place).await.map_err(map)?;
    let library = match &layout {
        Some(l) => dashboards::library(&mut tx, Some(l.org_id), &l.spec.widget_keys())
            .await
            .map_err(map)?,
        None => BTreeMap::new(),
    };
    tx.commit().await.map_err(db_err)?;
    Ok(LayoutFound {
        here: layout.as_ref().is_some_and(|l| l.org_id == org),
        layout,
        library,
    })
}

/// A place's layout (`company` or `portal`) for an organization:
/// its own, or the nearest above it.
#[utoipa::path(get, path = "/api/v1/widget-layouts/{place}", operation_id = "get_widget_layout", tag = "analytics",
    params(("place" = String, Path), LayoutParams), responses((status = 200, body = LayoutFound)))]
pub async fn get_layout(
    State(state): State<AppState>,
    authed: Authed,
    Path(place): Path<String>,
    Query(params): Query<LayoutParams>,
) -> ApiResult<Json<LayoutFound>> {
    let place = place_of(&place)?;
    authed
        .require_at(&state, permissions::DASHBOARD_READ, params.org_id)
        .await?;
    Ok(Json(found(&state, params.org_id, place).await?))
}

/// A page as it shows: the layout's cells, each widget run with your own
/// access (on a client's page or the portal's, limited to that company).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LayoutView {
    pub range: String,
    pub cells: Vec<RenderedCell>,
    /// Where the layout is set (none: no layout).
    pub org_id: Option<Uuid>,
}

/// A place's page for an organization, rendered for you.
#[utoipa::path(get, path = "/api/v1/widget-layouts/{place}/view", operation_id = "view_widget_layout", tag = "analytics",
    params(("place" = String, Path), LayoutParams), responses((status = 200, body = LayoutView)))]
pub async fn view_layout(
    State(state): State<AppState>,
    authed: Authed,
    Path(place): Path<String>,
    Query(params): Query<LayoutParams>,
) -> ApiResult<Json<LayoutView>> {
    let place = place_of(&place)?;
    authed
        .require_at(&state, permissions::DASHBOARD_READ, params.org_id)
        .await?;
    let f = found(&state, params.org_id, place).await?;
    let Some(layout) = f.layout else {
        return Ok(Json(LayoutView {
            range: range_or_default(params.range.as_deref()),
            cells: Vec::new(),
            org_id: None,
        }));
    };
    let range = params
        .range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == r))
        .unwrap_or_else(|| layout.spec.range.clone());
    // A company's page shows that company's numbers. Panels are for
    // dashboards (and the home page), not page layouts.
    let cells: Vec<_> = layout
        .spec
        .cells
        .iter()
        .filter(|c| c.panel.is_none())
        .cloned()
        .collect();
    let cells = render_cells(
        &state,
        &cells,
        &f.library,
        &range,
        RunAs::Staff(&authed, Some(params.org_id)),
    )
    .await;
    Ok(Json(LayoutView {
        range,
        cells,
        org_id: Some(layout.org_id),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetLayoutRequest {
    pub org_id: Uuid,
    pub spec: DashboardSpec,
}

/// Sets a place's layout at an organization (for it and those below that
/// set none). The portal's places only library widgets published for it.
#[utoipa::path(put, path = "/api/v1/widget-layouts/{place}", operation_id = "set_widget_layout", tag = "analytics",
    params(("place" = String, Path)), request_body = SetLayoutRequest,
    responses((status = 200, body = LayoutFound), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_layout(
    State(state): State<AppState>,
    authed: Authed,
    Path(place): Path<String>,
    Json(body): Json<SetLayoutRequest>,
) -> ApiResult<Json<LayoutFound>> {
    let place = place_of(&place)?;
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![body.org_id]))
        .await
        .map_err(db_err)?;
    placements::set(&mut tx, &authed.user.ctx, body.org_id, place, &body.spec)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(found(&state, body.org_id, place).await?))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct ClearParams {
    pub org_id: Uuid,
}

/// Takes a place's layout at an organization away: the one above applies.
#[utoipa::path(delete, path = "/api/v1/widget-layouts/{place}", operation_id = "clear_widget_layout", tag = "analytics",
    params(("place" = String, Path), ClearParams), responses((status = 204)))]
pub async fn clear_layout(
    State(state): State<AppState>,
    authed: Authed,
    Path(place): Path<String>,
    Query(params): Query<ClearParams>,
) -> ApiResult<StatusCode> {
    let place = place_of(&place)?;
    authed
        .require_at(&state, permissions::DASHBOARD_MANAGE, params.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![params.org_id]))
        .await
        .map_err(db_err)?;
    placements::clear(&mut tx, &authed.user.ctx, params.org_id, place)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PortalWidgetsParams {
    /// A named range, e.g. `last_30_days` (default: the layout's).
    pub range: Option<String>,
}

/// The widgets on your portal's home page, with your company's numbers
/// (client admins). Only library widgets published for the portal show,
/// over the portal's sources, for your company alone.
#[utoipa::path(get, path = "/api/portal/v1/widgets", operation_id = "portal_widgets", tag = "portal",
    params(PortalWidgetsParams), responses((status = 200, body = LayoutView)))]
pub async fn portal_widgets(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Query(params): Query<PortalWidgetsParams>,
) -> ApiResult<Json<LayoutView>> {
    let range = range_or_default(params.range.as_deref());
    let empty = || {
        Json(LayoutView {
            range: range.clone(),
            cells: Vec::new(),
            org_id: None,
        })
    };
    if !authed.principal.can(Perm::Dashboards) {
        return Ok(empty());
    }
    let company = authed.principal.org_id;
    let f = found(&state, company, Place::Portal).await?;
    let Some(layout) = f.layout else {
        return Ok(empty());
    };
    let range = params
        .range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == r))
        .unwrap_or_else(|| layout.spec.range.clone());
    // One-off widgets never show in the portal, whatever was saved.
    let cells: Vec<_> = layout
        .spec
        .cells
        .iter()
        .filter(|c| c.inline.is_none())
        .cloned()
        .collect();
    let cells = render_cells(&state, &cells, &f.library, &range, RunAs::Portal(company)).await;
    Ok(Json(LayoutView {
        range,
        cells,
        org_id: None,
    }))
}
