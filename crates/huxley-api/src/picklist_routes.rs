//! Picklists (sc-127, sc-122): instance-wide lists of choices kept in
//! Settings, such as lead and opportunity sources and risk categories.
//!
//! Each list belongs to a module and takes that module's permissions: anyone
//! who may read the module somewhere reads its lists, and its instance-wide
//! configure permission keeps them (`sales:configure`, `grc:manage`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_entity::picklists::{
    self, List, PicklistEntry, PicklistEntryInput, PicklistOrder, RISK_CATEGORIES, SALES_SOURCES,
};
use uuid::Uuid;

use crate::authz::Authed;
use crate::entity_routes::map_entity;
use crate::module_routes::require_module;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/picklists/{list}", get(list_entries).post(add_entry))
        .route("/picklists/{list}/order", put(reorder_entries))
        .route(
            "/picklists/{list}/{id}",
            put(rename_entry).delete(remove_entry),
        )
}

/// The permissions a list takes: (read somewhere, configure on the instance).
fn permissions_of(list: &List) -> (&'static str, &'static str) {
    match list.key {
        SALES_SOURCES => (permissions::SALES_READ, permissions::SALES_CONFIGURE),
        RISK_CATEGORIES => (permissions::GRC_READ, permissions::GRC_MANAGE),
        _ => unreachable!("every list has its permissions"),
    }
}

fn find(key: &str) -> ApiResult<&'static List> {
    picklists::list(key).map_err(map_entity)
}

async fn reader(state: &AppState, authed: &Authed, key: &str) -> ApiResult<&'static List> {
    let list = find(key)?;
    require_module(state, list.module).await?;
    let (read, configure) = permissions_of(list);
    if authed.principal.can_instance(configure) {
        return Ok(list);
    }
    match authed.module_scope(state, read, list.module).await? {
        OrgScope::Orgs(orgs) if orgs.is_empty() => Err(ApiError::forbidden()),
        _ => Ok(list),
    }
}

async fn configurer(state: &AppState, authed: &Authed, key: &str) -> ApiResult<&'static List> {
    let list = find(key)?;
    require_module(state, list.module).await?;
    authed.require_instance(permissions_of(list).1)?;
    Ok(list)
}

async fn system<T>(
    state: &AppState,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, huxley_entity::EntityError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let value = f(&mut tx).await.map_err(map_entity)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(value)
}

/// A list's choices, in order. Lists: `sales-sources`, `risk-categories`.
#[utoipa::path(get, path = "/api/v1/picklists/{list}", operation_id = "list_picklist_entries", tag = "picklists",
    params(("list" = String, Path)), responses((status = 200, body = Vec<PicklistEntry>)))]
pub async fn list_entries(
    State(state): State<AppState>,
    authed: Authed,
    Path(key): Path<String>,
) -> ApiResult<Json<Vec<PicklistEntry>>> {
    let list = reader(&state, &authed, &key).await?;
    Ok(Json(
        system(&state, async |tx| picklists::entries(tx, list).await).await?,
    ))
}

/// Adds a choice at the end of the list.
#[utoipa::path(post, path = "/api/v1/picklists/{list}", operation_id = "add_picklist_entry", tag = "picklists",
    params(("list" = String, Path)), request_body = PicklistEntryInput,
    responses((status = 201, body = PicklistEntry), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_entry(
    State(state): State<AppState>,
    authed: Authed,
    Path(key): Path<String>,
    Json(body): Json<PicklistEntryInput>,
) -> ApiResult<(StatusCode, Json<PicklistEntry>)> {
    let list = configurer(&state, &authed, &key).await?;
    let ctx = authed.user.ctx.clone();
    let entry = system(&state, async |tx| {
        picklists::add(tx, &ctx, list, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(entry)))
}

/// Renames a choice, and the records that use it.
#[utoipa::path(put, path = "/api/v1/picklists/{list}/{id}", operation_id = "rename_picklist_entry", tag = "picklists",
    params(("list" = String, Path), ("id" = Uuid, Path)), request_body = PicklistEntryInput,
    responses((status = 200, body = PicklistEntry), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn rename_entry(
    State(state): State<AppState>,
    authed: Authed,
    Path((key, id)): Path<(String, Uuid)>,
    Json(body): Json<PicklistEntryInput>,
) -> ApiResult<Json<PicklistEntry>> {
    let list = configurer(&state, &authed, &key).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        system(&state, async |tx| {
            picklists::rename(tx, &ctx, list, id, &body).await
        })
        .await?,
    ))
}

/// Removes a choice. Records that use it keep their value.
#[utoipa::path(delete, path = "/api/v1/picklists/{list}/{id}", operation_id = "remove_picklist_entry", tag = "picklists",
    params(("list" = String, Path), ("id" = Uuid, Path)), responses((status = 204)))]
pub async fn remove_entry(
    State(state): State<AppState>,
    authed: Authed,
    Path((key, id)): Path<(String, Uuid)>,
) -> ApiResult<StatusCode> {
    let list = configurer(&state, &authed, &key).await?;
    let ctx = authed.user.ctx.clone();
    system(&state, async |tx| {
        picklists::remove(tx, &ctx, list, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Puts the list's choices in a new order.
#[utoipa::path(put, path = "/api/v1/picklists/{list}/order", operation_id = "reorder_picklist_entries", tag = "picklists",
    params(("list" = String, Path)), request_body = PicklistOrder,
    responses((status = 200, body = Vec<PicklistEntry>)))]
pub async fn reorder_entries(
    State(state): State<AppState>,
    authed: Authed,
    Path(key): Path<String>,
    Json(body): Json<PicklistOrder>,
) -> ApiResult<Json<Vec<PicklistEntry>>> {
    let list = configurer(&state, &authed, &key).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        system(&state, async |tx| {
            picklists::reorder(tx, &ctx, list, &body).await
        })
        .await?,
    ))
}
