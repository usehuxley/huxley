//! `/api/v1/integrations`: APIs imported from OpenAPI specs (design doc
//! §7.1, ADR-023).

use std::collections::HashMap;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::ImportError;
use huxley_integrations::store::{
    self, IntegrationDetail, IntegrationSummary, IntegrationVersion, StoreError, UpdatePreview,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

/// Largest request a spec import accepts: the spec plus JSON overhead.
pub const MAX_IMPORT_BYTES: usize = huxley_integrations::MAX_SPEC_BYTES + 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/actions", get(actions))
        .route("/mcp", post(create_mcp))
        .route("/mcp/discover", post(discover_mcp_auth))
        .route("/mcp/servers", get(mcp_servers))
        .route("/mcp/tools", get(mcp_tools))
        .route("/overview", get(overview))
        .route("/{id}", get(detail))
        .route("/{id}/spec", put(update))
        .route("/{id}/preview", post(preview))
        .route("/{id}/current", put(set_current))
        .route("/{id}/overlay", put(set_overlay))
        .route("/{id}/versions", get(versions))
        .route(
            "/{id}/actions/{key}/detect-pagination",
            post(detect_pagination),
        )
        .merge(crate::graphql_routes::routes())
        .merge(crate::ai_provider_routes::routes())
        .merge(crate::database_routes::routes())
        .merge(crate::storage_routes::routes())
        .layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub(crate) fn map_store(e: StoreError) -> ApiError {
    match e {
        StoreError::NotFound | StoreError::VersionNotFound(_) => ApiError::not_found(),
        StoreError::Stale(_) => ApiError::new(
            StatusCode::CONFLICT,
            "integration-changed",
            "The integration changed since the preview",
        )
        .with_detail(e.to_string()),
        StoreError::KeyTaken(_) => ApiError::conflict(e.to_string()),
        StoreError::InvalidKey => ApiError::validation().with_field_error("key", e.to_string()),
        StoreError::Invalid(at, message) => ApiError::validation().with_field_error(at, message),
        StoreError::Import(ImportError::TooLarge) => ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "spec-too-large",
            "The spec is too large",
        ),
        StoreError::Import(e) => ApiError::validation().with_field_error("spec", e.to_string()),
        StoreError::Db(e) => ApiError::internal(&e),
    }
}

async fn org_paths(state: &AppState, orgs: Vec<Uuid>) -> ApiResult<HashMap<Uuid, String>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, path::text FROM organizations WHERE id = ANY($1)")
            .bind(orgs)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(rows.into_iter().collect())
}

/// The integration, checking `permission` at its org (404 if not visible).
pub(crate) async fn authorize(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    id: Uuid,
) -> ApiResult<IntegrationSummary> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let summary = store::summary(&mut tx, id).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    authed.require_at(state, permission, summary.org_id).await?;
    Ok(summary)
}

/// Integrations the caller can view.
#[utoipa::path(get, path = "/api/v1/integrations", operation_id = "list_integrations", tag = "integrations",
    responses((status = 200, body = Vec<IntegrationSummary>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<IntegrationSummary>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = store::list(&mut tx).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    let paths = org_paths(&state, all.iter().map(|i| i.org_id).collect()).await?;
    Ok(Json(
        all.into_iter()
            .filter(|i| {
                paths.get(&i.org_id).is_some_and(|p| {
                    authed
                        .principal
                        .can_at_path(permissions::INTEGRATION_READ, p)
                })
            })
            .collect(),
    ))
}

/// An integration as the Integrations page lists it.
#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationListItem {
    #[serde(flatten)]
    pub overview: huxley_integrations::store::IntegrationOverview,
    /// Active workflows (that the caller can see) calling its actions.
    pub used_by: Vec<huxley_workflows::integration_usage::CallingWorkflow>,
}

/// Integrations the caller can view, with how many actions they add, how
/// they authenticate, and which workflows call them.
#[utoipa::path(get, path = "/api/v1/integrations/overview", operation_id = "integrations_overview", tag = "integrations",
    responses((status = 200, body = Vec<IntegrationListItem>)))]
pub async fn overview(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<IntegrationListItem>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = store::overview(&mut tx).await.map_err(map_store)?;
    let usage = huxley_workflows::integration_usage::list(&mut tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let mut orgs: Vec<Uuid> = all.iter().map(|i| i.summary.org_id).collect();
    orgs.extend(
        usage
            .iter()
            .flat_map(|u| u.workflows.iter().map(|w| w.org_id)),
    );
    orgs.sort_unstable();
    orgs.dedup();
    let paths = org_paths(&state, orgs).await?;
    let can = |org: Uuid, permission: &str| {
        paths
            .get(&org)
            .is_some_and(|p| authed.principal.can_at_path(permission, p))
    };
    // A step names an integration by key; it means the nearest one with that
    // key at or above the workflow's organization, as the engine finds it.
    let within =
        |inner: &str, outer: &str| inner == outer || inner.starts_with(&format!("{outer}."));
    let mut used_by: HashMap<Uuid, Vec<huxley_workflows::integration_usage::CallingWorkflow>> =
        HashMap::new();
    for u in usage {
        for w in u.workflows {
            if !can(w.org_id, permissions::WORKFLOW_READ) {
                continue;
            }
            let Some(wpath) = paths.get(&w.org_id) else {
                continue;
            };
            let nearest = all
                .iter()
                .filter(|i| i.summary.key == u.integration_key)
                .filter_map(|i| paths.get(&i.summary.org_id).map(|p| (i.summary.id, p)))
                .filter(|(_, p)| within(wpath, p))
                .max_by_key(|(_, p)| p.len());
            if let Some((id, _)) = nearest {
                used_by.entry(id).or_default().push(w);
            }
        }
    }
    Ok(Json(
        all.into_iter()
            .filter(|i| can(i.summary.org_id, permissions::INTEGRATION_READ))
            .map(|overview| IntegrationListItem {
                used_by: used_by.remove(&overview.summary.id).unwrap_or_default(),
                overview,
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportRequest {
    pub org_id: Uuid,
    /// Defaults to one made from the spec's title.
    pub key: Option<String>,
    /// The OpenAPI 3.x or Swagger 2.0 document, as JSON or YAML text.
    pub spec: String,
}

/// Imports a spec as a new integration. Problems the importer worked
/// around are returned as `warnings`; an unusable spec is a 422 on `spec`.
#[utoipa::path(post, path = "/api/v1/integrations", operation_id = "import_integration", tag = "integrations",
    request_body = ImportRequest,
    responses((status = 201, body = IntegrationDetail),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ImportRequest>,
) -> ApiResult<(StatusCode, Json<IntegrationDetail>)> {
    authed
        .require_at(&state, permissions::INTEGRATION_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let detail = store::create(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        body.key.as_deref(),
        &body.spec,
    )
    .await
    .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(detail)))
}

/// An integration with its current definition.
#[utoipa::path(get, path = "/api/v1/integrations/{id}", operation_id = "get_integration", tag = "integrations",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = IntegrationDetail), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn detail(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<IntegrationDetail>> {
    authorize(&state, &authed, permissions::INTEGRATION_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let detail = store::get(&mut tx, id).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateSpecRequest {
    pub spec: String,
    /// The version the update was previewed against: if the integration
    /// has moved on since, nothing is applied (409).
    pub base_version: Option<i32>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    pub spec: String,
}

/// What importing a newer spec would change, and whether any of it can
/// break workflows or connections. Nothing is saved.
#[utoipa::path(post, path = "/api/v1/integrations/{id}/preview", operation_id = "preview_integration_update", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = PreviewRequest,
    responses((status = 200, body = UpdatePreview), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn preview(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PreviewRequest>,
) -> ApiResult<Json<UpdatePreview>> {
    authorize(&state, &authed, permissions::INTEGRATION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let preview = store::preview(&mut tx, id, &body.spec)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(preview))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCurrentRequest {
    pub version: i32,
}

/// Makes an earlier imported version current again (a rollback), or a
/// later one after rolling back.
#[utoipa::path(put, path = "/api/v1/integrations/{id}/current", operation_id = "set_integration_version", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = SetCurrentRequest,
    responses((status = 200, body = IntegrationDetail), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_current(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SetCurrentRequest>,
) -> ApiResult<Json<IntegrationDetail>> {
    authorize(&state, &authed, permissions::INTEGRATION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let detail = store::set_current(&mut tx, &authed.user.ctx, id, body.version)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail))
}

/// Replaces the integration's overlay: your names, descriptions and groups
/// for its actions, and which are hidden. Kept across new versions.
#[utoipa::path(put, path = "/api/v1/integrations/{id}/overlay", operation_id = "set_integration_overlay", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = huxley_integrations::overlay::Overlay,
    responses((status = 200, body = IntegrationDetail),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_overlay(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<huxley_integrations::overlay::Overlay>,
) -> ApiResult<Json<IntegrationDetail>> {
    authorize(&state, &authed, permissions::INTEGRATION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let detail = store::set_overlay(&mut tx, &authed.user.ctx, id, body)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail))
}

/// Imports a newer spec as the integration's next version, and makes it
/// current. Preview it first to see what changes.
#[utoipa::path(put, path = "/api/v1/integrations/{id}/spec", operation_id = "update_integration_spec", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = UpdateSpecRequest,
    responses((status = 200, body = IntegrationDetail),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateSpecRequest>,
) -> ApiResult<Json<IntegrationDetail>> {
    authorize(&state, &authed, permissions::INTEGRATION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let detail = store::update(&mut tx, &authed.user.ctx, id, &body.spec, body.base_version)
        .await
        .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail))
}

/// Every imported version, newest first.
#[utoipa::path(get, path = "/api/v1/integrations/{id}/versions", operation_id = "list_integration_versions", tag = "integrations",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<IntegrationVersion>)))]
pub async fn versions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<IntegrationVersion>>> {
    authorize(&state, &authed, permissions::INTEGRATION_READ, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let versions = store::versions(&mut tx, id).await.map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(versions))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ActionsQuery {
    /// The organization a workflow belongs to.
    pub org_id: Uuid,
    /// Include each action's input and output JSON Schemas (for
    /// `huxley workflows codegen`).
    #[serde(default)]
    pub schemas: bool,
}

/// The actions workflows in an organization can call: those of the
/// nearest integration with each key, in the organization or above. For
/// the workflow editor's action picker.
#[utoipa::path(get, path = "/api/v1/integrations/actions", operation_id = "list_available_actions", tag = "integrations",
    params(ActionsQuery), responses((status = 200, body = Vec<huxley_integrations::usage::ActionOption>)))]
pub async fn actions(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ActionsQuery>,
) -> ApiResult<Json<Vec<huxley_integrations::usage::ActionOption>>> {
    authed
        .require_at(&state, permissions::WORKFLOW_READ, query.org_id)
        .await?;
    // Integrations usually live above the workflow's organization.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut options = huxley_integrations::usage::available_actions(&mut tx, query.org_id)
        .await
        .map_err(db_err)?;
    if !query.schemas {
        for o in &mut options {
            o.input_schema = None;
            o.output_schema = None;
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Json(options))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetectPaginationRequest {
    /// Make one call through this connection and read the response (Try
    /// It). Only for read-only actions (a GET or a GraphQL query); needs
    /// `connection:manage` where the connection is. Without it, the guess
    /// comes from the spec alone.
    #[serde(default)]
    pub connection_id: Option<Uuid>,
    /// The action's inputs for that call: its required parameters.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    pub inputs: Option<serde_json::Value>,
}

/// A guess at how an action pages, for a person to confirm or adjust.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaginationDetection {
    /// `None` when nothing suggests the action pages.
    pub pagination: Option<huxley_integrations::Pagination>,
    pub confidence: huxley_integrations::detect::Confidence,
    /// What the guess is based on.
    pub reasons: Vec<String>,
    /// `spec`, or `response` when a call was made.
    pub source: String,
    /// The call's HTTP status, when one was made.
    pub status: Option<u16>,
}

impl PaginationDetection {
    fn new(guess: huxley_integrations::detect::Guess, source: &str, status: Option<u16>) -> Self {
        Self {
            pagination: guess.pagination,
            confidence: guess.confidence,
            reasons: guess.reasons,
            source: source.into(),
            status,
        }
    }
}

/// Guesses how an action pages (ADR-128): from its parameters and response
/// schema, or, given a connection, from one real response (its body and
/// `Link` header). Nothing is saved.
#[utoipa::path(post, path = "/api/v1/integrations/{id}/actions/{key}/detect-pagination", operation_id = "detect_pagination", tag = "integrations",
    params(("id" = Uuid, Path), ("key" = String, Path)), request_body = DetectPaginationRequest,
    responses((status = 200, body = PaginationDetection),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn detect_pagination(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, key)): Path<(Uuid, String)>,
    Json(body): Json<DetectPaginationRequest>,
) -> ApiResult<Json<PaginationDetection>> {
    let summary = authorize(&state, &authed, permissions::INTEGRATION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let detail = store::get(&mut tx, id).await.map_err(map_store)?;
    let connection = match body.connection_id {
        Some(cid) => Some(
            huxley_integrations::connections::get(&mut tx, cid)
                .await
                .map_err(|_| ApiError::not_found())?,
        ),
        None => None,
    };
    tx.commit().await.map_err(db_err)?;
    let action = detail
        .definition
        .actions
        .into_iter()
        .find(|a| a.key == key)
        .ok_or_else(ApiError::not_found)?;
    let Some(connection) = connection else {
        let guess = huxley_integrations::detect::from_spec(&action, false);
        return Ok(Json(PaginationDetection::new(guess, "spec", None)));
    };
    if connection.integration_id != id {
        return Err(ApiError::not_found());
    }
    authed
        .require_at(&state, permissions::CONNECTION_MANAGE, connection.org_id)
        .await?;
    // A GraphQL query reads only, like a GET (sc-392): it's sent as a
    // step would send it, persisted queries included.
    let reads_only = match &action.graphql {
        Some(call) => call.kind == huxley_integrations::graphql::OperationKind::Query,
        None => action.method.eq_ignore_ascii_case("get"),
    };
    if !reads_only {
        return Err(ApiError::validation().with_field_error(
            "connectionId",
            "Try It only calls read-only actions (a GET or a GraphQL query); detect this one from the spec",
        ));
    }
    let input = serde_json::json!({
        "action": format!("{}/{}", summary.key, action.key),
        "connection": connection.key,
        "inputs": body.inputs.unwrap_or_else(|| serde_json::json!({})),
    });
    let response = state
        .engine
        .probe_action(connection.org_id, &input)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .map_err(|failure| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "call-failed",
                "The call didn't succeed",
            )
            .with_detail(
                failure["message"]
                    .as_str()
                    .unwrap_or("the call failed")
                    .to_owned(),
            )
        })?;
    let guess = huxley_integrations::detect::from_response(
        &action,
        &response["body"],
        &response["headers"],
    );
    let status = response["status"]
        .as_u64()
        .and_then(|s| u16::try_from(s).ok());
    Ok(Json(PaginationDetection::new(guess, "response", status)))
}

// ------------------------------------------------------------ MCP servers

/// A new MCP server (ADR-137): written as an MCP server document and
/// imported like a spec.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpServerRequest {
    pub org_id: Uuid,
    /// Defaults to one made from the name.
    pub key: Option<String>,
    pub name: String,
    pub description: Option<String>,
    /// The server's Streamable HTTP endpoint, e.g. `https://mcp.example.com/mcp`.
    pub url: String,
    /// How its connections authenticate.
    pub auth: huxley_integrations::mcp::McpAuth,
}

fn check_mcp_request(body: &McpServerRequest) -> ApiResult<()> {
    use huxley_integrations::mcp::McpAuth;
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(
            ApiError::validation().with_field_error("name", "a name of 1 to 200 characters")
        );
    }
    let https = |field: &str, url: &str| -> ApiResult<()> {
        match url::Url::parse(url.trim()) {
            Ok(u) if matches!(u.scheme(), "https" | "http") => Ok(()),
            _ => Err(ApiError::validation().with_field_error(field, "an http or https URL")),
        }
    };
    https("url", &body.url)?;
    match &body.auth {
        McpAuth::None | McpAuth::Bearer => {}
        McpAuth::Header { name } => {
            let name = name.trim();
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(ApiError::validation()
                    .with_field_error("auth.name", "a header name, e.g. X-API-Key"));
            }
        }
        McpAuth::OAuth2 {
            authorization_url,
            token_url,
            registration_url,
            ..
        } => {
            https("auth.authorizationUrl", authorization_url)?;
            https("auth.tokenUrl", token_url)?;
            // Registration sends Huxley's redirect URI: https only (ADR-141).
            if let Some(url) = registration_url.as_deref().filter(|u| !u.trim().is_empty())
                && !huxley_integrations::client_registration::is_secure_url(url.trim())
            {
                return Err(
                    ApiError::validation().with_field_error("auth.registrationUrl", "an https URL")
                );
            }
        }
    }
    Ok(())
}

/// Adds an MCP server as an integration. Its connections then hold the
/// credentials, as for any integration.
#[utoipa::path(post, path = "/api/v1/integrations/mcp", operation_id = "create_mcp_server", tag = "integrations",
    request_body = McpServerRequest,
    responses((status = 201, body = IntegrationDetail),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_mcp(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<McpServerRequest>,
) -> ApiResult<(StatusCode, Json<IntegrationDetail>)> {
    authed
        .require_at(&state, permissions::INTEGRATION_MANAGE, body.org_id)
        .await?;
    check_mcp_request(&body)?;
    let document = huxley_integrations::mcp::document(
        &body.url,
        &body.name,
        body.description.as_deref(),
        &body.auth,
    );
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let key = body
        .key
        .clone()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| store::key_from(&body.name));
    let detail = store::create(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        Some(&key),
        &document.to_string(),
    )
    .await
    .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(detail)))
}

/// An MCP server to find the OAuth sign-in of.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpDiscoverRequest {
    /// The organization the server would be added to.
    pub org_id: Uuid,
    /// The server's Streamable HTTP endpoint.
    pub url: String,
}

/// Finds how an MCP server's connections sign in (ADR-141): its protected
/// resource metadata (RFC 9728), its authorization server's metadata
/// (RFC 8414), and whether Huxley can register itself there (RFC 7591).
/// Asks the server, so it needs `integration:manage` where it would go.
#[utoipa::path(post, path = "/api/v1/integrations/mcp/discover", operation_id = "discover_mcp_auth", tag = "integrations",
    request_body = McpDiscoverRequest,
    responses((status = 200, body = huxley_engine::McpAuthDiscovery),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn discover_mcp_auth(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<McpDiscoverRequest>,
) -> ApiResult<Json<huxley_engine::McpAuthDiscovery>> {
    authed
        .require_at(&state, permissions::INTEGRATION_MANAGE, body.org_id)
        .await?;
    match url::Url::parse(body.url.trim()) {
        Ok(u) if matches!(u.scheme(), "https" | "http") => {}
        _ => {
            return Err(ApiError::validation().with_field_error("url", "an http or https URL"));
        }
    }
    let found = state
        .engine
        .discover_mcp_auth(&body.url)
        .await
        .map_err(|message| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "mcp-discovery-failed",
                "Couldn't find how the server signs in",
            )
            .with_detail(message)
        })?;
    Ok(Json(found))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct McpServersQuery {
    /// The organization a workflow belongs to.
    pub org_id: Uuid,
}

/// The MCP servers workflows in an organization can call (the nearest
/// integration with each key, when it's an MCP server), with the
/// connections it can use. For the workflow editor.
#[utoipa::path(get, path = "/api/v1/integrations/mcp/servers", operation_id = "list_available_mcp_servers", tag = "integrations",
    params(McpServersQuery),
    responses((status = 200, body = Vec<huxley_integrations::mcp::McpServerOption>)))]
pub async fn mcp_servers(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<McpServersQuery>,
) -> ApiResult<Json<Vec<huxley_integrations::mcp::McpServerOption>>> {
    authed
        .require_at(&state, permissions::WORKFLOW_READ, query.org_id)
        .await?;
    // MCP servers usually live above the workflow's organization.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let servers = huxley_integrations::mcp::available_servers(&mut tx, query.org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(servers))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct McpToolsQuery {
    /// The organization a workflow belongs to.
    pub org_id: Uuid,
    /// The MCP server's integration key.
    pub server: String,
    /// A connection key; default the nearest the organization can use.
    pub connection: Option<String>,
    /// List them from the server now (needs `workflow:write` there).
    #[serde(default)]
    pub refresh: bool,
    /// Only what was last listed: never call the server (an empty list
    /// when it never was).
    #[serde(default)]
    pub cached_only: bool,
}

/// An MCP server's tools, through the connection a workflow in the
/// organization would use: as last listed, or listed now with `refresh`
/// (or when they never were, for those who may). Listing calls the server
/// with the connection's credentials, so it needs `workflow:write` there,
/// as a test run would.
#[utoipa::path(get, path = "/api/v1/integrations/mcp/tools", operation_id = "list_mcp_tools", tag = "integrations",
    params(McpToolsQuery),
    responses((status = 200, body = huxley_engine::McpTools),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn mcp_tools(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<McpToolsQuery>,
) -> ApiResult<Json<huxley_engine::McpTools>> {
    use huxley_engine::ToolsFetch;
    authed
        .require_at(&state, permissions::WORKFLOW_READ, query.org_id)
        .await?;
    let may_fetch = authed
        .require_at(&state, permissions::WORKFLOW_WRITE, query.org_id)
        .await
        .is_ok();
    let fetch = match (query.refresh, may_fetch) {
        (true, false) => return Err(ApiError::forbidden()),
        (true, true) => ToolsFetch::Always,
        _ if query.cached_only => ToolsFetch::Never,
        (false, true) => ToolsFetch::IfMissing,
        (false, false) => ToolsFetch::Never,
    };
    let connection = query.connection.as_deref().filter(|c| !c.is_empty());
    let tools = state
        .engine
        .mcp_tools(query.org_id, &query.server, connection, fetch)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .map_err(|failure| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "mcp-failed",
                "Couldn't list the MCP server's tools",
            )
            .with_detail(
                failure["message"]
                    .as_str()
                    .unwrap_or("the server couldn't be reached")
                    .to_owned(),
            )
        })?;
    Ok(Json(tools))
}
