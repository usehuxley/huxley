//! The company's sites in the client portal (sc-295): where its offices
//! are, on a map when maps are on, with directions. Any account of the
//! company sees them. Needs the `crm` module on for the company.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use huxley_crm::maps::{self, MapView};
use huxley_crm::sites;
use huxley_db::{OrgScope, begin_scoped};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::module_routes::require_module_at;
use crate::portal_routes::PortalAuthed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().route("/sites", get(list_sites))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// A site as the portal shows it: no custom fields or bookkeeping.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalSite {
    pub id: Uuid,
    pub name: String,
    pub address_line1: Option<String>,
    pub address_line2: Option<String>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
    pub phone: Option<String>,
    pub is_primary: bool,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalSites {
    pub sites: Vec<PortalSite>,
    /// How to draw maps; `null` when maps are off.
    pub map: Option<MapView>,
}

/// Your company's sites, the primary one first, and how to draw their map.
#[utoipa::path(get, path = "/api/portal/v1/sites", operation_id = "portal_sites", tag = "portal",
    responses((status = 200, body = PortalSites)))]
pub async fn list_sites(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalSites>> {
    let org = authed.principal.org_id;
    require_module_at(&state, huxley_crm::MODULE, org).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = sites::list(&mut tx, org, false).await.map_err(db_err)?;
    let settings = maps::settings(&mut tx).await.map_err(db_err)?;
    // The company's own directions link, if it has one (sc-308).
    let own = huxley_crm::companies::get(&mut tx, org)
        .await
        .map_err(db_err)?
        .directions_url;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalSites {
        map: settings.enabled.then(|| {
            let mut view = MapView::from(settings);
            if own.is_some() {
                view.directions_url = own;
            }
            view
        }),
        sites: found
            .into_iter()
            .map(|s| PortalSite {
                id: s.id,
                name: s.name,
                address_line1: s.address_line1,
                address_line2: s.address_line2,
                city: s.city,
                region: s.region,
                postal_code: s.postal_code,
                country: s.country,
                phone: s.phone,
                is_primary: s.is_primary,
                latitude: s.latitude,
                longitude: s.longitude,
            })
            .collect(),
    }))
}
