//! The access map (ADR-160, the grc module): an organization's `SaaS`
//! connections, apps, identities and agents as a graph, scored, with hubs,
//! privilege-escalation paths and compromise simulation.
//!
//! - `grc:read` at the organization reads its map and runs simulations.
//! - `risk:manage` there keeps nodes and edges and imports from Huxley.
//! - `grc:manage` (instance) keeps the scoring weights; anyone who reads
//!   compliance somewhere may see them.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::MODULE;
use huxley_grc::access::idp::{self, DelegationClientInput};
use huxley_grc::access::import::{self, ImportSummary};
use huxley_grc::access::{
    self, AccessEdge, AccessMap, AccessNode, EdgeInput, NodeDetail, NodeInput, Scoring,
    ScoringInput, SimulationInput, SimulationResult,
};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_routes::{reader, scoped};
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/grc/access-map", get(get_access_map))
        .route("/grc/access-map/simulate", post(simulate_access_map))
        .route("/grc/access-map/import", post(import_access_map))
        .route(
            "/grc/access-map/scoring",
            get(get_access_scoring).put(update_access_scoring),
        )
        .route("/grc/access-nodes", post(create_access_node))
        .route(
            "/grc/access-nodes/{id}",
            get(get_access_node)
                .put(update_access_node)
                .delete(delete_access_node),
        )
        .route(
            "/grc/access-nodes/{id}/delegation-clients",
            post(add_delegation_client),
        )
        .route("/grc/access-edges", post(create_access_edge))
        .route(
            "/grc/access-edges/{id}",
            put(update_access_edge).delete(delete_access_edge),
        )
}

/// Checks the module and `permission` at `org`; without `grc:read` there
/// it's not found.
async fn at(state: &AppState, authed: &Authed, org: Uuid, permission: &str) -> ApiResult<()> {
    require_module_at(state, MODULE, org).await?;
    if authed
        .require_at(state, permissions::GRC_READ, org)
        .await
        .is_err()
    {
        return Err(ApiError::not_found());
    }
    if permission != permissions::GRC_READ {
        authed.require_at(state, permission, org).await?;
    }
    Ok(())
}

async fn node_at(state: &AppState, authed: &Authed, id: Uuid, permission: &str) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        access::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    at(state, authed, org, permission).await?;
    Ok(org)
}

async fn edge_at(state: &AppState, authed: &Authed, id: Uuid, permission: &str) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        access::edge_org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    at(state, authed, org, permission).await?;
    Ok(org)
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct MapQuery {
    pub org_id: Uuid,
}

/// The organization's access map: nodes (highest score first) and edges,
/// each with its score and reasons, the biggest hubs, and
/// privilege-escalation paths.
#[utoipa::path(get, path = "/api/v1/grc/access-map", tag = "compliance",
    params(MapQuery), responses((status = 200, body = AccessMap)))]
pub async fn get_access_map(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<MapQuery>,
) -> ApiResult<Json<AccessMap>> {
    at(&state, &authed, q.org_id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            access::map(tx, q.org_id).await
        })
        .await?,
    ))
}

/// What a compromise of the given nodes reaches, with the cheapest path
/// to each. Changes nothing.
#[utoipa::path(post, path = "/api/v1/grc/access-map/simulate", tag = "compliance",
    request_body = SimulationInput, responses((status = 200, body = SimulationResult)))]
pub async fn simulate_access_map(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SimulationInput>,
) -> ApiResult<Json<SimulationResult>> {
    at(&state, &authed, body.org_id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            access::simulate(tx, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AccessImportInput)]
pub struct ImportInput {
    pub org_id: Uuid,
}

/// Adds or refreshes nodes and edges from Huxley's own records: Huxley
/// itself, the connections the organization uses, its agent devices, its
/// vendor-risk register and its `SaaS` tenant and application assets. Then
/// reads the organization's Entra ID (`msgraph`) and Google Workspace
/// (`googleworkspace`) connections: enterprise apps and OAuth clients,
/// their grants, owners, credentials' expiry and last use (ADR-161).
#[utoipa::path(post, path = "/api/v1/grc/access-map/import", tag = "compliance",
    request_body = ImportInput, responses((status = 200, body = ImportSummary)))]
pub async fn import_access_map(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ImportInput>,
) -> ApiResult<Json<ImportSummary>> {
    at(&state, &authed, body.org_id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    let mut summary = scoped(&state, &OrgScope::System, async |tx| {
        import::run(tx, &ctx, body.org_id).await
    })
    .await?;
    summary.providers = state
        .engine
        .access_map_provider_sync(&ctx, body.org_id)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    Ok(Json(summary))
}

#[utoipa::path(post, path = "/api/v1/grc/access-nodes", tag = "compliance",
    request_body = NodeInput, responses((status = 201, body = AccessNode)))]
pub async fn create_access_node(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NodeInput>,
) -> ApiResult<(StatusCode, Json<AccessNode>)> {
    at(&state, &authed, body.org_id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    let n = scoped(&state, &OrgScope::System, async |tx| {
        access::create_node(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(n)))
}

/// A node with its edges, what its compromise reaches, and the escalation
/// paths through it.
#[utoipa::path(get, path = "/api/v1/grc/access-nodes/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = NodeDetail)))]
pub async fn get_access_node(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<NodeDetail>> {
    node_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            access::detail(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/grc/access-nodes/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = NodeInput, responses((status = 200, body = AccessNode)))]
pub async fn update_access_node(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<NodeInput>,
) -> ApiResult<Json<AccessNode>> {
    node_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            access::update_node(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Removes a node and its edges. An imported node comes back on the next
/// import; disable it instead to keep it out of the analysis.
#[utoipa::path(delete, path = "/api/v1/grc/access-nodes/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_access_node(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    node_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        access::delete_node(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Adds a Google Workspace domain-wide delegation client by hand to the
/// tenant `id` (a `google_workspace` tenant node): one authorized before
/// the admin audit log's six months, which the sync can't find. The sync
/// keeps it until the log shows it removed (ADR-161, sc-415).
#[utoipa::path(post, path = "/api/v1/grc/access-nodes/{id}/delegation-clients", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = DelegationClientInput,
    responses((status = 201, body = AccessNode)))]
pub async fn add_delegation_client(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DelegationClientInput>,
) -> ApiResult<(StatusCode, Json<AccessNode>)> {
    node_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    let n = scoped(&state, &OrgScope::System, async |tx| {
        idp::add_delegation_client(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(n)))
}

#[utoipa::path(post, path = "/api/v1/grc/access-edges", tag = "compliance",
    request_body = EdgeInput, responses((status = 201, body = AccessEdge)))]
pub async fn create_access_edge(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<EdgeInput>,
) -> ApiResult<(StatusCode, Json<AccessEdge>)> {
    at(&state, &authed, body.org_id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    let e = scoped(&state, &OrgScope::System, async |tx| {
        access::create_edge(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(e)))
}

/// Changes an edge. An imported edge changed by hand is no longer
/// refreshed by imports.
#[utoipa::path(put, path = "/api/v1/grc/access-edges/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = EdgeInput, responses((status = 200, body = AccessEdge)))]
pub async fn update_access_edge(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EdgeInput>,
) -> ApiResult<Json<AccessEdge>> {
    edge_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            access::update_edge(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/grc/access-edges/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_access_edge(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    edge_at(&state, &authed, id, permissions::RISK_MANAGE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        access::delete_edge(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The instance's scoring weights: each factor's points, and its default.
#[utoipa::path(get, path = "/api/v1/grc/access-map/scoring", tag = "compliance",
    responses((status = 200, body = Scoring)))]
pub async fn get_access_scoring(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Scoring>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            access::scoring(tx).await
        })
        .await?,
    ))
}

/// Keeps the instance's scoring weights (those left out get their
/// defaults). Every map is rescored when next read.
#[utoipa::path(put, path = "/api/v1/grc/access-map/scoring", tag = "compliance",
    request_body = ScoringInput, responses((status = 200, body = Scoring)))]
pub async fn update_access_scoring(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ScoringInput>,
) -> ApiResult<Json<Scoring>> {
    require_module(&state, MODULE).await?;
    authed.require_instance(permissions::GRC_MANAGE)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            access::save_scoring(tx, &ctx, &body).await
        })
        .await?,
    ))
}
