//! GraphQL APIs as integrations (sc-356, ADR-159): adding one, the ones a
//! workflow can call, and an API's operations by introspection, for the
//! editor; testing a connection and its settings (sc-375).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::graphql::{self, GraphqlApiOption, GraphqlAuth};
use huxley_integrations::store::{self, IntegrationDetail};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::integration_routes::map_store;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/graphql", post(create_graphql))
        .route("/graphql/apis", get(graphql_apis))
        .route("/graphql/schema", get(graphql_schema))
        .route("/graphql/test", post(test_graphql))
        .route("/graphql/subscription-try", post(try_subscription))
        .route("/{id}/graphql/settings", put(graphql_settings))
        .route("/{id}/graphql/operations", put(graphql_operations))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// A new GraphQL API: written as a GraphQL API document and imported like
/// a spec.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphqlApiRequest {
    pub org_id: Uuid,
    /// Defaults to one made from the name.
    pub key: Option<String>,
    pub name: String,
    pub description: Option<String>,
    /// The API's endpoint, e.g. `https://api.example.com/graphql`.
    pub url: String,
    /// How its connections authenticate.
    pub auth: GraphqlAuth,
    /// Send automatic persisted queries (a query's hash first).
    #[serde(default)]
    pub persisted_queries: bool,
}

fn check_request(body: &GraphqlApiRequest) -> ApiResult<()> {
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(
            ApiError::validation().with_field_error("name", "a name of 1 to 200 characters")
        );
    }
    let web = |field: &str, url: &str| -> ApiResult<()> {
        match url::Url::parse(url.trim()) {
            Ok(u) if matches!(u.scheme(), "https" | "http") && u.host_str().is_some() => Ok(()),
            _ => Err(ApiError::validation().with_field_error(field, "an http or https URL")),
        }
    };
    web("url", &body.url)?;
    match &body.auth {
        GraphqlAuth::None | GraphqlAuth::Bearer | GraphqlAuth::Basic => {}
        GraphqlAuth::Header { name } => {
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
        GraphqlAuth::OAuth2ClientCredentials { token_url, .. } => {
            web("auth.tokenUrl", token_url)?;
        }
        GraphqlAuth::OAuth2 {
            authorization_url,
            token_url,
            ..
        } => {
            web("auth.authorizationUrl", authorization_url)?;
            web("auth.tokenUrl", token_url)?;
        }
    }
    Ok(())
}

/// Adds a GraphQL API as an integration (`integration:manage` there). Its
/// connections then hold the credentials, as for any integration;
/// `graphql.request` steps call it with `api: <key>`.
#[utoipa::path(post, path = "/api/v1/integrations/graphql", operation_id = "create_graphql_api", tag = "integrations",
    request_body = GraphqlApiRequest,
    responses((status = 201, body = IntegrationDetail),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_graphql(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<GraphqlApiRequest>,
) -> ApiResult<(StatusCode, Json<IntegrationDetail>)> {
    authed
        .require_at(&state, permissions::INTEGRATION_MANAGE, body.org_id)
        .await?;
    check_request(&body)?;
    let document = graphql::document(
        &body.url,
        &body.name,
        body.description.as_deref(),
        &body.auth,
        body.persisted_queries,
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

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GraphqlApisQuery {
    /// The organization a workflow belongs to.
    pub org_id: Uuid,
}

/// The GraphQL APIs workflows in an organization can call (the nearest
/// integration with each key, when it's a GraphQL API), with the
/// connections it can use, and the organizations below it (that you can
/// see) with connections of their own, whose schema can differ. For the
/// workflow editor.
#[utoipa::path(get, path = "/api/v1/integrations/graphql/apis", operation_id = "list_available_graphql_apis", tag = "integrations",
    params(GraphqlApisQuery),
    responses((status = 200, body = Vec<GraphqlApiOption>)))]
pub async fn graphql_apis(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<GraphqlApisQuery>,
) -> ApiResult<Json<Vec<GraphqlApiOption>>> {
    authed
        .require_at(&state, permissions::WORKFLOW_READ, query.org_id)
        .await?;
    // APIs usually live above the workflow's organization.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut apis = graphql::available_apis(&mut tx, query.org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    // Clients' own connections (sc-392), only in organizations you can see.
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    for api in &mut apis {
        api.clients = graphql::client_connections(&mut tx, api.id, query.org_id)
            .await
            .map_err(db_err)?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Json(apis))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GraphqlSchemaQuery {
    /// The organization a workflow belongs to.
    pub org_id: Uuid,
    /// The GraphQL API's integration key.
    pub api: String,
    /// A connection key; default the nearest the organization can use.
    pub connection: Option<String>,
    /// Don't call the API: the schema last read for this organization
    /// through that connection, if it's still kept (404 otherwise).
    #[serde(default)]
    pub cached_only: bool,
}

/// A GraphQL API's queries and mutations, introspected now through the
/// connection a workflow in the organization would use, each with a
/// template to start from, and its types' fields for autocomplete. It
/// calls the API with the connection's credentials, so it needs
/// `workflow:write` there, as a test run would. What's read is kept in
/// memory for an hour for `cachedOnly`, for this organization and
/// connection only: what a schema shows can depend on both.
#[utoipa::path(get, path = "/api/v1/integrations/graphql/schema", operation_id = "read_graphql_schema", tag = "integrations",
    params(GraphqlSchemaQuery),
    responses((status = 200, body = huxley_engine::GraphqlSchema),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn graphql_schema(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<GraphqlSchemaQuery>,
) -> ApiResult<Json<huxley_engine::GraphqlSchema>> {
    authed
        .require_at(&state, permissions::WORKFLOW_WRITE, query.org_id)
        .await?;
    let connection = query.connection.as_deref().filter(|c| !c.is_empty());
    if query.cached_only {
        return state
            .engine
            .cached_graphql_schema(query.org_id, &query.api, connection)
            .await
            .map_err(|e| ApiError::internal(&e))?
            .map(Json)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "graphql-schema-not-read",
                    "The schema hasn't been read here lately",
                )
            });
    }
    let schema = state
        .engine
        .graphql_schema(query.org_id, &query.api, connection)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .map_err(|failure| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "graphql-schema-failed",
                "Couldn't read the API's schema",
            )
            .with_detail(
                failure["message"]
                    .as_str()
                    .unwrap_or("the API couldn't be reached")
                    .to_owned(),
            )
        })?;
    Ok(Json(schema))
}

/// Which connection to test.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = GraphqlTestRequest)]
pub struct TestRequest {
    /// The organization whose workflows would call it.
    pub org_id: Uuid,
    /// The GraphQL API's integration key.
    pub api: String,
    /// A connection key; default the nearest the organization can use.
    #[serde(default)]
    pub connection: Option<String>,
}

/// How a test went.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GraphqlTestResult)]
pub struct TestResult {
    pub ok: bool,
    /// The query type's name the API answered with, e.g. `Query`.
    pub typename: Option<String>,
    pub millis: Option<u64>,
    /// The connection it went through.
    pub connection_id: Option<Uuid>,
    /// Why not: the error's kind (`egress`, `auth`, `graphql`, …) and
    /// message.
    pub kind: Option<String>,
    pub message: Option<String>,
}

/// Sends `{ __typename }` through the connection a workflow in the
/// organization would use, as a GraphQL request step with `api` does
/// (credentials, egress policy, persisted queries). It calls the API with
/// the connection's credentials, as a test run could, so it needs
/// `workflow:write` or `connection:manage` there.
#[utoipa::path(post, path = "/api/v1/integrations/graphql/test", operation_id = "test_graphql_api", tag = "integrations",
    request_body = TestRequest,
    responses((status = 200, body = TestResult)))]
pub async fn test_graphql(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<TestRequest>,
) -> ApiResult<Json<TestResult>> {
    if !crate::database_routes::either(
        &state,
        &authed,
        permissions::WORKFLOW_WRITE,
        permissions::CONNECTION_MANAGE,
        body.org_id,
    )
    .await
    {
        return Err(ApiError::forbidden());
    }
    let outcome = state
        .engine
        .test_graphql(
            body.org_id,
            &body.api,
            crate::database_routes::trimmed(body.connection.as_deref()),
        )
        .await
        .map_err(db_err)?;
    let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
    Ok(Json(match outcome {
        Ok(ok) => TestResult {
            ok: true,
            typename: text(&ok["typename"]),
            millis: ok["millis"].as_u64(),
            connection_id: ok["connection_id"].as_str().and_then(|s| s.parse().ok()),
            kind: None,
            message: None,
        },
        Err(failure) => TestResult {
            ok: false,
            typename: None,
            millis: None,
            connection_id: None,
            kind: text(&failure["kind"]),
            message: text(&failure["message"]),
        },
    }))
}

/// A subscription to try from the editor (sc-392): a GraphQL request
/// step's fields, with literal values (the editor can't evaluate
/// expressions or secrets).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubscriptionTryRequest {
    /// The organization whose workflows would run it.
    pub org_id: Uuid,
    /// A GraphQL API's integration key: its connection's URL and
    /// credentials. Give this or `url`.
    #[serde(default)]
    pub api: Option<String>,
    /// A connection key; default the nearest the organization can use.
    #[serde(default)]
    pub connection: Option<String>,
    /// The endpoint, for a step without `api`.
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
    /// Only subscription operations.
    pub query: String,
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    pub variables: Option<serde_json::Value>,
    #[serde(default)]
    pub operation_name: Option<String>,
    /// The `connection_init` payload.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    pub init: Option<serde_json::Value>,
    /// Stop after this many events (default 1, at most 10 here).
    #[serde(default)]
    pub events: Option<u32>,
    /// Stop after this many seconds (default and at most 15 here).
    #[serde(default)]
    pub seconds: Option<u32>,
    #[serde(default)]
    pub allow_errors: bool,
}

/// What a tried subscription collected, or why it failed.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionTryResult {
    pub ok: bool,
    /// Each event's `data`.
    #[schema(value_type = Vec<Object>)]
    pub events: Vec<serde_json::Value>,
    /// Why it stopped: `events`, `time` or `complete`.
    pub ended: Option<String>,
    /// Errors in events, when `allowErrors`; the server's, when it failed.
    #[schema(value_type = Vec<Object>)]
    pub errors: Vec<serde_json::Value>,
    pub millis: Option<u64>,
    /// Why not: the error's kind (`egress`, `graphql`, `timeout`, …) and
    /// message.
    pub kind: Option<String>,
    pub message: Option<String>,
}

/// Runs a subscription as a GraphQL request step would, to try it from
/// the editor: through the connection a workflow in the organization
/// would use (or to `url`), under the egress policy, but for at most 10
/// events and 15 seconds. The query must hold only subscriptions, so a
/// try never runs a query or a mutation. It calls the API with the
/// connection's credentials, as a test run could, so it needs
/// `workflow:write` there.
#[utoipa::path(post, path = "/api/v1/integrations/graphql/subscription-try", operation_id = "try_graphql_subscription", tag = "integrations",
    request_body = SubscriptionTryRequest,
    responses((status = 200, body = SubscriptionTryResult),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn try_subscription(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SubscriptionTryRequest>,
) -> ApiResult<Json<SubscriptionTryResult>> {
    authed
        .require_at(&state, permissions::WORKFLOW_WRITE, body.org_id)
        .await?;
    let api = crate::database_routes::trimmed(body.api.as_deref());
    let url = crate::database_routes::trimmed(body.url.as_deref());
    match (api, url) {
        (Some(_), Some(_)) => {
            return Err(
                ApiError::validation().with_field_error("url", "give an api or a url, not both")
            );
        }
        (None, None) => {
            return Err(ApiError::validation().with_field_error("api", "give an api or a url"));
        }
        _ => {}
    }
    let mut subscription = serde_json::json!({});
    if let Some(events) = body.events {
        subscription["events"] = events.into();
    }
    if let Some(seconds) = body.seconds {
        subscription["seconds"] = seconds.into();
    }
    match body.init {
        None | Some(serde_json::Value::Null) => {}
        Some(init @ serde_json::Value::Object(_)) => subscription["init"] = init,
        Some(_) => {
            return Err(ApiError::validation().with_field_error("init", "an object"));
        }
    }
    let mut input = serde_json::json!({
        "query": body.query,
        "headers": body.headers,
        "allow_errors": body.allow_errors,
        "subscription": subscription,
    });
    if let Some(api) = api {
        input["api"] = api.into();
        if let Some(connection) = crate::database_routes::trimmed(body.connection.as_deref()) {
            input["connection"] = connection.into();
        }
    }
    if let Some(url) = url {
        input["url"] = url.into();
    }
    if let Some(variables) = body.variables.filter(|v| !v.is_null()) {
        input["variables"] = variables;
    }
    if let Some(name) = body.operation_name.filter(|n| !n.trim().is_empty()) {
        input["operation_name"] = name.into();
    }
    let outcome = state
        .engine
        .try_graphql_subscription(body.org_id, &input)
        .await
        .map_err(db_err)?;
    let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
    let list = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    Ok(Json(match outcome {
        Ok(ok) => SubscriptionTryResult {
            ok: true,
            events: list(&ok["events"]),
            ended: text(&ok["ended"]),
            errors: list(&ok["errors"]),
            millis: ok["millis"].as_u64(),
            kind: None,
            message: None,
        },
        Err(failure) => SubscriptionTryResult {
            ok: false,
            events: Vec::new(),
            ended: None,
            errors: list(&failure["errors"]),
            millis: None,
            kind: text(&failure["kind"]),
            message: text(&failure["message"]),
        },
    }))
}

/// A GraphQL API's settings.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphqlSettingsRequest {
    /// Send automatic persisted queries: a query's SHA-256 hash first,
    /// and the query itself only when the server hasn't seen it.
    pub persisted_queries: bool,
    /// The version the change was made against: if the integration has
    /// moved on since, nothing is applied (409).
    pub base_version: Option<i32>,
}

/// Changes a GraphQL API's settings (`integration:manage`): its document
/// is imported again with them, as the next version.
#[utoipa::path(put, path = "/api/v1/integrations/{id}/graphql/settings", operation_id = "set_graphql_settings", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = GraphqlSettingsRequest,
    responses((status = 200, body = IntegrationDetail),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn graphql_settings(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<GraphqlSettingsRequest>,
) -> ApiResult<Json<IntegrationDetail>> {
    crate::integration_routes::authorize(&state, &authed, permissions::INTEGRATION_MANAGE, id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let (version, spec) = store::current_spec(&mut tx, id).await.map_err(map_store)?;
    let Some(spec) = graphql::with_persisted_queries(&spec, body.persisted_queries) else {
        return Err(
            ApiError::validation().with_detail("this integration isn't a GraphQL API".to_owned())
        );
    };
    let detail = store::update(
        &mut tx,
        &authed.user.ctx,
        id,
        &spec.to_string(),
        Some(body.base_version.unwrap_or(version)),
    )
    .await
    .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail))
}

/// Which operations become actions.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GraphqlOperationsRequest {
    /// Read the schema through this connection (a key); default the
    /// nearest one the API's own organization can use.
    #[serde(default)]
    pub connection: Option<String>,
    /// Only these: a query's name, or `mutation.<name>`. Default all (up
    /// to 2,000).
    #[serde(default)]
    pub only: Option<Vec<String>>,
    /// Take every action away instead.
    #[serde(default)]
    pub remove: bool,
    /// The version the change was made against: if the integration has
    /// moved on since, nothing is applied (409).
    pub base_version: Option<i32>,
}

/// Makes a GraphQL API's queries and mutations its actions, one each, as
/// an OpenAPI integration's endpoints are (`integration:manage`): its
/// schema is read through a connection of the API's own organization, and
/// the operations are written into its document as the next version.
/// Workflows then call them with `integration.action`, with their
/// variables as inputs. `remove` takes them away again.
#[utoipa::path(put, path = "/api/v1/integrations/{id}/graphql/operations", operation_id = "set_graphql_operations", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = GraphqlOperationsRequest,
    responses((status = 200, body = IntegrationDetail),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn graphql_operations(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<GraphqlOperationsRequest>,
) -> ApiResult<Json<IntegrationDetail>> {
    let summary =
        crate::integration_routes::authorize(&state, &authed, permissions::INTEGRATION_MANAGE, id)
            .await?;
    let operations = if body.remove {
        Vec::new()
    } else {
        // Through the API's own organization's connection: never one of a
        // client's below it, whose schema could differ.
        let schema = state
            .engine
            .graphql_schema(
                summary.org_id,
                &summary.key,
                crate::database_routes::trimmed(body.connection.as_deref()),
            )
            .await
            .map_err(|e| ApiError::internal(&e))?
            .map_err(|failure| {
                ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "graphql-schema-failed",
                    "Couldn't read the API's schema",
                )
                .with_detail(
                    failure["message"]
                        .as_str()
                        .unwrap_or("the API couldn't be reached")
                        .to_owned(),
                )
            })?;
        let operations = schema.operation_docs(body.only.as_deref());
        if operations.is_empty() {
            return Err(ApiError::validation().with_detail(
                "the schema has no queries or mutations to make actions of".to_owned(),
            ));
        }
        operations
    };
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let (version, spec) = store::current_spec(&mut tx, id).await.map_err(map_store)?;
    let Some(spec) = graphql::with_operations(&spec, &operations) else {
        return Err(
            ApiError::validation().with_detail("this integration isn't a GraphQL API".to_owned())
        );
    };
    let detail = store::update(
        &mut tx,
        &authed.user.ctx,
        id,
        &spec.to_string(),
        Some(body.base_version.unwrap_or(version)),
    )
    .await
    .map_err(map_store)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(detail))
}
