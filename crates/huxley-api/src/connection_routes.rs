//! `/api/v1/connections`: credentials for calling integrations (design doc
//! §7.2). Secrets are write-only: responses say which are set, never what
//! they are.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::connections::{self, ConnectionError, ConnectionInput, ConnectionView};
use huxley_integrations::store::{self, StoreError};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", get(detail).put(update).delete(remove))
        .route("/{id}/sign-in", post(begin_sign_in))
        .route("/sign-in/complete", post(complete_sign_in))
        .route("/oauth-redirect", get(oauth_redirect))
        .route("/oauth-client", get(oauth_client))
        .route("/{id}/tenants", get(tenants))
        .route("/{id}/tenant", axum::routing::put(set_tenant))
        // Their integration events (ADR-129).
        .merge(crate::integration_event_routes::routes())
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub(crate) fn map_err(e: ConnectionError) -> ApiError {
    match e {
        ConnectionError::NotFound | ConnectionError::Store(StoreError::NotFound) => {
            ApiError::not_found()
        }
        ConnectionError::KeyTaken(_) => ApiError::conflict(e.to_string()),
        ConnectionError::Invalid(field, message) => {
            ApiError::validation().with_field_error(field, message)
        }
        other => ApiError::internal(&other),
    }
}

async fn org_path(state: &AppState, org: Uuid) -> ApiResult<Option<String>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let path: Option<String> =
        sqlx::query_scalar("SELECT path::text FROM organizations WHERE id = $1")
            .bind(org)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(path)
}

/// The connection, checking `permission` at its org (404 if not visible).
pub(crate) async fn authorize(
    state: &AppState,
    authed: &Authed,
    permission: &str,
    id: Uuid,
) -> ApiResult<ConnectionView> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let view = connections::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed.require_at(state, permission, view.org_id).await?;
    Ok(view)
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ConnectionQuery {
    /// Only connections to this integration.
    pub integration_id: Option<Uuid>,
}

/// Connections the caller can see.
#[utoipa::path(get, path = "/api/v1/connections", operation_id = "list_connections", tag = "integrations",
    params(ConnectionQuery), responses((status = 200, body = Vec<ConnectionView>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ConnectionQuery>,
) -> ApiResult<Json<Vec<ConnectionView>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = connections::list(&mut tx, query.integration_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let mut visible = Vec::new();
    for view in all {
        if let Some(path) = org_path(&state, view.org_id).await?
            && authed
                .principal
                .can_at_path(permissions::CONNECTION_READ, &path)
        {
            visible.push(view);
        }
    }
    Ok(Json(visible))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateConnectionRequest {
    pub org_id: Uuid,
    pub integration_id: Uuid,
    pub connection: ConnectionInput,
}

/// Creates a connection. The integration must belong to the connection's
/// organization or one above it.
#[utoipa::path(post, path = "/api/v1/connections", operation_id = "create_connection", tag = "integrations",
    request_body = CreateConnectionRequest,
    responses((status = 201, body = ConnectionView),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateConnectionRequest>,
) -> ApiResult<(StatusCode, Json<ConnectionView>)> {
    authed
        .require_at(&state, permissions::CONNECTION_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let integration = store::summary(&mut tx, body.integration_id)
        .await
        .map_err(|e| map_err(e.into()))?;
    tx.commit().await.map_err(db_err)?;
    let (Some(connection_path), Some(integration_path)) = (
        org_path(&state, body.org_id).await?,
        org_path(&state, integration.org_id).await?,
    ) else {
        return Err(ApiError::not_found());
    };
    let inherits = connection_path == integration_path
        || connection_path.starts_with(&format!("{integration_path}."));
    if !inherits {
        return Err(ApiError::validation().with_field_error(
            "integrationId",
            "the integration belongs to an organization outside this one's tree",
        ));
    }
    require_via(&state, &authed, &body.connection).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let view = connections::create(
        &mut tx,
        &state.crypto,
        &authed.user.ctx,
        body.org_id,
        body.integration_id,
        &body.connection,
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(view)))
}

#[utoipa::path(get, path = "/api/v1/connections/{id}", operation_id = "get_connection", tag = "integrations",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = ConnectionView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn detail(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ConnectionView>> {
    Ok(Json(
        authorize(&state, &authed, permissions::CONNECTION_READ, id).await?,
    ))
}

/// Changes a connection. Secret fields left out keep their value.
#[utoipa::path(put, path = "/api/v1/connections/{id}", operation_id = "update_connection", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = ConnectionInput,
    responses((status = 200, body = ConnectionView), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ConnectionInput>,
) -> ApiResult<Json<ConnectionView>> {
    authorize(&state, &authed, permissions::CONNECTION_MANAGE, id).await?;
    require_via(&state, &authed, &body).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let view = connections::update(&mut tx, &state.crypto, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

#[utoipa::path(delete, path = "/api/v1/connections/{id}", operation_id = "delete_connection", tag = "integrations",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn remove(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    authorize(&state, &authed, permissions::CONNECTION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    // The client Huxley registered for it, to delete at the provider too.
    let registered = huxley_integrations::client_registration::get(&mut tx, &state.crypto, id)
        .await
        .map_err(map_err)?;
    let org_id = connections::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    // Best effort (RFC 7592), after the connection is gone: a provider
    // that's down or refuses doesn't keep it (a refusal is audited).
    if let Some(registered) = registered {
        state
            .engine
            .delete_registered_client(&authed.user.ctx, org_id, id, &registered)
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Where providers send people back after signing in: the web app's
/// callback, under `auth.public_url`.
const CALLBACK_PATH: &str = "/integrations/oauth/callback";

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignInStart {
    /// Send the browser here; the provider returns it to the callback.
    pub authorize_url: String,
}

/// Starts signing in a connection that uses OAuth 2.0 authorization code.
/// The redirect URI is always the app's own callback, never the caller's
/// choice.
#[utoipa::path(post, path = "/api/v1/connections/{id}/sign-in", operation_id = "begin_connection_sign_in", tag = "integrations",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = SignInStart),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn begin_sign_in(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<SignInStart>> {
    authorize(&state, &authed, permissions::CONNECTION_MANAGE, id).await?;
    let Some(public_url) = state.auth.config().public_url.as_deref() else {
        return Err(ApiError::conflict(
            "set auth.public_url so providers can send people back after signing in",
        ));
    };
    let redirect_uri = format!("{}{CALLBACK_PATH}", public_url.trim_end_matches('/'));
    // Providers that allow it get a client first: Huxley's client ID
    // metadata document, or one registered for the connection (ADR-141).
    let metadata_url = huxley_integrations::client_registration::metadata_document_url(public_url);
    state
        .engine
        .register_connection_client(&authed.user.ctx, id, &redirect_uri, metadata_url.as_deref())
        .await
        .map_err(|e| match e {
            huxley_engine::oauth::TokenError::Connection(e) => map_err(e),
            huxley_engine::oauth::TokenError::Failed(message)
            | huxley_engine::oauth::TokenError::NeedsSignIn(message) => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "registration-failed",
                "The provider didn't register Huxley as a client",
            )
            .with_detail(message),
            huxley_engine::oauth::TokenError::Engine(e) => ApiError::internal(&e),
        })?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let authorize_url = huxley_integrations::oauth::begin_sign_in(
        &mut tx,
        id,
        authed.user.auth.user.id,
        &redirect_uri,
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(SignInStart { authorize_url }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignInComplete {
    /// The `state` the provider sent back.
    pub state: String,
    /// The `code` the provider sent back.
    pub code: String,
}

/// Finishes a sign-in the caller started: exchanges the provider's code
/// for tokens. Each `state` works once, for ten minutes, for the person
/// who started it.
#[utoipa::path(post, path = "/api/v1/connections/sign-in/complete", operation_id = "complete_connection_sign_in", tag = "integrations",
    request_body = SignInComplete,
    responses((status = 200, body = ConnectionView),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn complete_sign_in(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SignInComplete>,
) -> ApiResult<Json<ConnectionView>> {
    let scope = authed.scope(&state).await?;
    let view = state
        .engine
        .complete_sign_in(
            &authed.user.ctx,
            &scope,
            authed.user.auth.user.id,
            &body.state,
            &body.code,
        )
        .await
        .map_err(|e| match e {
            huxley_engine::oauth::TokenError::Connection(e) => map_err(e),
            huxley_engine::oauth::TokenError::Failed(message)
            | huxley_engine::oauth::TokenError::NeedsSignIn(message) => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "sign-in-failed",
                "The provider didn't complete the sign-in",
            )
            .with_detail(message),
            huxley_engine::oauth::TokenError::Engine(e) => ApiError::internal(&e),
        })?;
    Ok(Json(view))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OAuthRedirect {
    /// The URI to register with the provider (the app's OAuth callback),
    /// or null while `auth.public_url` isn't set.
    pub redirect_uri: Option<String>,
}

/// The redirect URI to register with a provider for connections that sign
/// in with OAuth: `<public_url>/integrations/oauth/callback`.
#[utoipa::path(get, path = "/api/v1/connections/oauth-redirect", operation_id = "connection_oauth_redirect", tag = "integrations",
    responses((status = 200, body = OAuthRedirect)))]
pub async fn oauth_redirect(State(state): State<AppState>, _authed: Authed) -> Json<OAuthRedirect> {
    Json(OAuthRedirect {
        redirect_uri: state
            .auth
            .config()
            .public_url
            .as_deref()
            .map(|url| format!("{}{CALLBACK_PATH}", url.trim_end_matches('/'))),
    })
}

/// Huxley's client ID metadata document (MCP 2025-11-25): providers that
/// accept these fetch it, at this URL, which is Huxley's client ID with
/// them. Public, since the provider fetches it without credentials. 404
/// until `auth.public_url` is an https address.
#[utoipa::path(get, path = "/api/v1/connections/oauth-client", operation_id = "connection_oauth_client_metadata", tag = "integrations",
    responses((status = 200, body = Object, content_type = "application/json"), (status = 404)))]
pub async fn oauth_client(State(state): State<AppState>) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let public_url = state.auth.config().public_url.as_deref();
    let Some((document_url, public_url)) = public_url.and_then(|p| {
        huxley_integrations::client_registration::metadata_document_url(p).map(|d| (d, p))
    }) else {
        return Err(ApiError::not_found());
    };
    let redirect_uri = format!("{}{CALLBACK_PATH}", public_url.trim_end_matches('/'));
    let document =
        huxley_integrations::client_registration::metadata_document(&document_url, &redirect_uri);
    Ok((
        [(axum::http::header::CACHE_CONTROL, "public, max-age=300")],
        Json(document),
    )
        .into_response())
}

/// A tenant a connection's sign-in reaches.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tenant {
    pub id: String,
    pub name: String,
}

/// The items of a tenant list: the response itself, or its first array.
fn tenant_items(body: &serde_json::Value) -> Vec<serde_json::Value> {
    match body {
        serde_json::Value::Array(items) => items.clone(),
        serde_json::Value::Object(map) => map
            .values()
            .find_map(|v| v.as_array().cloned())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn field_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The tenants the connection's sign-in reaches, from the vendor, for an
/// integration that declares how to list them (`x-huxley-tenant`).
#[utoipa::path(get, path = "/api/v1/connections/{id}/tenants", operation_id = "list_connection_tenants", tag = "integrations",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<Tenant>),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn tenants(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Tenant>>> {
    let view = authorize(&state, &authed, permissions::CONNECTION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let integration = store::get(&mut tx, view.integration_id)
        .await
        .map_err(|e| map_err(ConnectionError::Store(e)))?;
    tx.commit().await.map_err(db_err)?;
    let Some(choice) = integration.definition.tenant.clone() else {
        return Err(ApiError::conflict(
            "this integration doesn't say how to choose a tenant",
        ));
    };
    let input = serde_json::json!({
        "action": format!("{}/{}", integration.summary.key, choice.action),
        "connection": view.key,
        "inputs": {},
    });
    let body = state
        .engine
        .lookup_action(view.org_id, &input)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .map_err(|failure| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "tenants-failed",
                "Could not list the tenants",
            )
            .with_detail(
                failure["message"]
                    .as_str()
                    .unwrap_or("the call failed")
                    .to_owned(),
            )
        })?;
    let tenants = tenant_items(&body)
        .iter()
        .filter_map(|item| {
            let id = field_text(&item[&choice.value])?;
            let name = field_text(&item[&choice.label]).unwrap_or_else(|| id.clone());
            Some(Tenant { id, name })
        })
        .collect();
    Ok(Json(tenants))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetTenant {
    /// The tenant's id; null to clear it.
    pub tenant_id: Option<String>,
    #[serde(default)]
    pub tenant_name: Option<String>,
}

/// Sets the tenant a connection works in. Audited.
#[utoipa::path(put, path = "/api/v1/connections/{id}/tenant", operation_id = "set_connection_tenant", tag = "integrations",
    params(("id" = Uuid, Path)), request_body = SetTenant,
    responses((status = 200, body = ConnectionView),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_tenant(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SetTenant>,
) -> ApiResult<Json<ConnectionView>> {
    authorize(&state, &authed, permissions::CONNECTION_MANAGE, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let tenant_id = body.tenant_id.as_deref().map(str::trim);
    let view = connections::set_tenant(
        &mut tx,
        &authed.user.ctx,
        id,
        tenant_id.map(|t| (t, body.tenant_name.as_deref().unwrap_or("").trim())),
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

/// Routing a connection through a Huxley Agent device or site (ADR-151)
/// also needs `agent:read` where the device or site is.
async fn require_via(state: &AppState, authed: &Authed, input: &ConnectionInput) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let owner = connections::via_owner(&mut tx, input)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    if let Some(owner) = owner {
        authed
            .require_at(state, permissions::AGENT_READ, owner)
            .await?;
    }
    Ok(())
}
