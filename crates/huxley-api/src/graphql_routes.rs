//! GraphQL APIs as integrations (sc-356, ADR-159): adding one, the ones a
//! workflow can call, and an API's operations by introspection, for the
//! editor.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::graphql::{self, GraphqlApiOption, GraphqlAuth};
use huxley_integrations::store::{self, IntegrationDetail};
use serde::Deserialize;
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
/// connections it can use. For the workflow editor.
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
    let apis = graphql::available_apis(&mut tx, query.org_id)
        .await
        .map_err(db_err)?;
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
}

/// A GraphQL API's queries and mutations, introspected now through the
/// connection a workflow in the organization would use, each with a
/// template to start from. It calls the API with the connection's
/// credentials, so it needs `workflow:write` there, as a test run would.
/// Never cached: what a schema shows can depend on the connection.
#[utoipa::path(get, path = "/api/v1/integrations/graphql/schema", operation_id = "read_graphql_schema", tag = "integrations",
    params(GraphqlSchemaQuery),
    responses((status = 200, body = huxley_engine::GraphqlSchema),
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
