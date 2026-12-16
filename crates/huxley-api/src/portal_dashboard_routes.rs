//! Dashboards in the client portal (ADR-040, ADR-041, ADR-134): shared
//! dashboards published to the portal, for client admins, with their
//! company's numbers only. A library widget shows only when it's published
//! for the portal; widgets over other sources (or modules that are off)
//! show as unavailable. The portal gets each cell's result, never the
//! queries behind them.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use huxley_analytics::dashboards::{self, Dashboard};
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::Perm;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::analytics_routes::map;
use crate::portal_routes::PortalAuthed;
use crate::widget_routes::{RenderedCell, RunAs, render_cells};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/dashboards", get(list_dashboards))
        .route("/dashboards/{id}", get(view_dashboard))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn allowed(authed: &PortalAuthed) -> ApiResult<()> {
    if authed.principal.can(Perm::Dashboards) {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Dashboards are for your organization's admins",
        ))
    }
}

async fn published(state: &AppState, org: Uuid) -> ApiResult<Vec<Dashboard>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let all = dashboards::for_portal(&mut tx, org).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(all)
}

/// A dashboard in the portal: what it's called.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalDashboard {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

impl From<&Dashboard> for PortalDashboard {
    fn from(d: &Dashboard) -> Self {
        Self {
            id: d.id.clone(),
            name: d.name.clone(),
            description: d.description.clone(),
        }
    }
}

/// The dashboards published to your company's portal.
#[utoipa::path(get, path = "/api/portal/v1/dashboards", operation_id = "portal_dashboards", tag = "portal",
    responses((status = 200, body = Vec<PortalDashboard>)))]
pub async fn list_dashboards(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<PortalDashboard>>> {
    allowed(&authed)?;
    Ok(Json(
        published(&state, authed.principal.org_id)
            .await?
            .iter()
            .map(PortalDashboard::from)
            .collect(),
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PortalDashboardParams {
    /// A named range, e.g. `last_30_days` (default: the dashboard's).
    pub range: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalDashboardView {
    pub dashboard: PortalDashboard,
    pub range: String,
    /// Its grid, in reading order, each widget with your company's numbers.
    pub cells: Vec<RenderedCell>,
}

/// A published dashboard with your company's numbers.
#[utoipa::path(get, path = "/api/portal/v1/dashboards/{id}", operation_id = "portal_dashboard", tag = "portal",
    params(("id" = Uuid, Path), PortalDashboardParams), responses((status = 200, body = PortalDashboardView)))]
pub async fn view_dashboard(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    Query(params): Query<PortalDashboardParams>,
) -> ApiResult<Json<PortalDashboardView>> {
    allowed(&authed)?;
    let org = authed.principal.org_id;
    let mut dashboard = published(&state, org)
        .await?
        .into_iter()
        .find(|d| d.id == id.to_string())
        .ok_or_else(ApiError::not_found)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    dashboards::resolve(&mut tx, &mut dashboard)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    let range = params
        .range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == r))
        .unwrap_or_else(|| dashboard.range().to_owned());
    let cells = render_cells(
        &state,
        &dashboard.spec.cells,
        &dashboard.library,
        &range,
        RunAs::Portal(org),
    )
    .await;
    Ok(Json(PortalDashboardView {
        dashboard: PortalDashboard::from(&dashboard),
        range,
        cells,
    }))
}
