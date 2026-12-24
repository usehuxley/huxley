//! `/api/v1/integrations/ai` (ADR-140): AI providers as integrations. Add
//! one (with its first connection), list those an organization can use,
//! and the models a connection offers.

use std::collections::BTreeMap;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_ai::AiError;
use huxley_ai::choice::{Fetch, ModelList};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::ai::{self as ai_integration, AiProviderOption, DocumentInput, Use};
use huxley_integrations::connections::{self, ConnectionInput, ConnectionView};
use huxley_integrations::store::{self, IntegrationDetail};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/ai", post(create))
        .route("/ai/providers", get(providers))
        .route("/ai/models", get(models))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// Whether `authed` holds either permission at `org_id`.
async fn either(
    state: &AppState,
    authed: &Authed,
    first: &'static str,
    second: &'static str,
    org_id: Uuid,
) -> bool {
    authed.require_at(state, first, org_id).await.is_ok()
        || authed.require_at(state, second, org_id).await.is_ok()
}

/// A new AI provider: its document and, optionally, its first connection.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AiProviderRequest)]
pub struct CreateRequest {
    pub org_id: Uuid,
    /// The integration's key. Default: the provider's (`anthropic`,
    /// `openai`, …), or one made from the title.
    #[serde(default)]
    pub key: Option<String>,
    #[serde(flatten)]
    pub document: DocumentInput,
    /// The API key for a first connection, shared with the organizations
    /// below. Leave it out to add connections later. (OpenAI-compatible
    /// servers without a key: send `connection` without a key.)
    #[serde(default)]
    pub api_key: Option<String>,
    /// Amazon Bedrock: the IAM access key ID that goes with `apiKey`, the
    /// secret access key.
    #[serde(default)]
    pub access_key_id: Option<String>,
    /// Amazon Bedrock: how the first connection signs in (default an
    /// access key). `apiKey` is then the Bedrock API key, or nothing for
    /// the server's own role.
    #[serde(default)]
    pub aws_credentials: Option<ai_integration::BedrockCredentials>,
    /// Amazon Bedrock: an IAM role to assume with the credentials (STS
    /// `AssumeRole`), and the external ID its trust policy asks for.
    #[serde(default)]
    pub role_arn: Option<String>,
    #[serde(default)]
    pub external_id: Option<String>,
    /// The first connection's settings (default: named after the
    /// provider, shared).
    #[serde(default)]
    pub connection: Option<FirstConnection>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AiProviderFirstConnection)]
pub struct FirstConnection {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    /// Usable by the organizations below (default yes).
    #[serde(default)]
    pub shared: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiProviderCreated)]
pub struct Created {
    pub integration: IntegrationDetail,
    pub connection: Option<ConnectionView>,
}

/// Adds an AI provider as an integration, and its first connection when a
/// key (or a connection) is given. Needs `integration:manage`, and
/// `connection:manage` for the connection.
#[utoipa::path(post, path = "/api/v1/integrations/ai", operation_id = "create_ai_provider", tag = "integrations",
    request_body = CreateRequest,
    responses((status = 201, body = Created),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
#[allow(clippy::too_many_lines)]
pub async fn create(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateRequest>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    authed
        .require_at(&state, permissions::INTEGRATION_MANAGE, body.org_id)
        .await?;
    let api_key = body
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty());
    let provider = body.document.provider;
    let aws = provider
        .uses_aws_keys()
        .then(|| body.aws_credentials.unwrap_or_default());
    if aws.is_none()
        && (body.aws_credentials.is_some() || body.role_arn.is_some() || body.external_id.is_some())
    {
        return Err(ApiError::validation().with_field_error(
            "awsCredentials",
            "only Amazon Bedrock takes AWS credentials",
        ));
    }
    let server_role = aws == Some(ai_integration::BedrockCredentials::ServerRole);
    let wants_connection = api_key.is_some() || body.connection.is_some() || server_role;
    if wants_connection {
        authed
            .require_at(&state, permissions::CONNECTION_MANAGE, body.org_id)
            .await?;
    }
    if server_role && api_key.is_some() {
        return Err(
            ApiError::validation().with_field_error("apiKey", "the server's own role takes no key")
        );
    }
    if wants_connection && api_key.is_none() && !provider.key_optional() && !server_role {
        return Err(ApiError::validation().with_field_error("apiKey", "the provider's API key"));
    }
    let access_key_id = body
        .access_key_id
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty());
    if aws == Some(ai_integration::BedrockCredentials::AccessKey)
        && api_key.is_some()
        && access_key_id.is_none()
    {
        return Err(ApiError::validation().with_field_error(
            "accessKeyId",
            "the access key ID that goes with the secret access key",
        ));
    }
    let role_arn = body
        .role_arn
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    if let Some(arn) = role_arn {
        if aws == Some(ai_integration::BedrockCredentials::ApiKey) {
            return Err(ApiError::validation()
                .with_field_error("roleArn", "a Bedrock API key can't assume a role"));
        }
        if !ai_integration::valid_role_arn(arn) {
            return Err(ApiError::validation().with_field_error(
                "roleArn",
                "an IAM role's ARN, arn:aws:iam::<account>:role/<name>",
            ));
        }
    }
    let document = ai_integration::document(&body.document);
    // Check the document before writing anything.
    huxley_integrations::import_value(document.clone()).map_err(|e| {
        let field = if e.to_string().contains("ai.url") {
            "url"
        } else {
            "provider"
        };
        ApiError::validation().with_field_error(field, e.to_string())
    })?;
    if wants_connection {
        // The org's first data key audits in its own transaction: make it first.
        state
            .crypto
            .encrypt(
                body.org_id,
                huxley_crypto::Binding {
                    purpose: "ai_provider_probe",
                    record: body.org_id,
                },
                b"",
            )
            .await
            .map_err(db_err)?;
    }
    let key = body
        .key
        .clone()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| match body.document.title.as_deref().map(str::trim) {
            Some(t) if !t.is_empty() && t != provider.label() => store::key_from(t),
            _ => provider.key().to_owned(),
        });
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let integration = store::create(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        Some(&key),
        &document.to_string(),
    )
    .await
    .map_err(crate::integration_routes::map_store)?;
    let connection = if wants_connection {
        let first = body.connection.as_ref();
        let name = first
            .and_then(|c| c.name.clone())
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| integration.summary.name.clone());
        let (auth_scheme, settings, secrets) = if let Some(credentials) = aws {
            ai_integration::bedrock_fields(
                credentials,
                access_key_id,
                api_key,
                role_arn,
                body.external_id.as_deref(),
            )
        } else {
            let (settings, secrets) = api_key.map_or_else(
                || (serde_json::Map::new(), BTreeMap::new()),
                |k| ai_integration::key_fields(provider, access_key_id, k),
            );
            (
                api_key.map(|_| ai_integration::SCHEME_KEY.to_owned()),
                settings,
                secrets,
            )
        };
        let input = ConnectionInput {
            name,
            key: first
                .and_then(|c| c.key.clone())
                .filter(|k| !k.trim().is_empty()),
            auth_scheme,
            secrets,
            settings,
            shared: first.and_then(|c| c.shared).unwrap_or(true),
            ..ConnectionInput::default()
        };
        Some(
            connections::create(
                &mut tx,
                &state.crypto,
                &authed.user.ctx,
                body.org_id,
                integration.summary.id,
                &input,
            )
            .await
            .map_err(crate::connection_routes::map_err)?,
        )
    } else {
        None
    };
    tx.commit().await.map_err(db_err)?;
    Ok((
        StatusCode::CREATED,
        Json(Created {
            integration,
            connection,
        }),
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ProvidersQuery {
    /// The organization that would use them.
    pub org_id: Uuid,
    /// Only those that can do this: `chat` or `embeddings`.
    #[serde(default, rename = "use")]
    #[param(rename = "use", value_type = Option<Use>)]
    pub purpose: Option<Use>,
}

/// The AI providers an organization can use (the nearest integration with
/// each key, when it's an AI provider), with their connections. For
/// pickers: needs `workflow:read` or `ai:manage` there.
#[utoipa::path(get, path = "/api/v1/integrations/ai/providers", operation_id = "list_ai_providers", tag = "integrations",
    params(ProvidersQuery),
    responses((status = 200, body = Vec<AiProviderOption>)))]
pub async fn providers(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ProvidersQuery>,
) -> ApiResult<Json<Vec<AiProviderOption>>> {
    if !either(
        &state,
        &authed,
        permissions::WORKFLOW_READ,
        permissions::AI_MANAGE,
        query.org_id,
    )
    .await
    {
        return Err(ApiError::forbidden());
    }
    // Providers usually live above the organization.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = ai_integration::available(&mut tx, query.org_id, query.purpose)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ModelsQuery {
    /// The organization that would use them.
    pub org_id: Uuid,
    /// The AI provider's integration key.
    pub integration: String,
    /// A connection key; default the nearest the organization can use.
    pub connection: Option<String>,
    /// Ask the provider now (needs `workflow:write` or `ai:manage`).
    #[serde(default)]
    pub refresh: bool,
    /// Never ask the provider: only what was last listed.
    #[serde(default)]
    pub cached_only: bool,
}

/// The models offered through the connection an organization would use:
/// the integration's own list and the provider's (as last fetched, or
/// fetched now with `refresh`, or the first time for those who may).
/// Fetching calls the provider with the connection's key, so it needs
/// `workflow:write` or `ai:manage` there.
#[utoipa::path(get, path = "/api/v1/integrations/ai/models", operation_id = "list_ai_models", tag = "integrations",
    params(ModelsQuery),
    responses((status = 200, body = ModelList),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn models(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ModelsQuery>,
) -> ApiResult<Json<ModelList>> {
    if !either(
        &state,
        &authed,
        permissions::WORKFLOW_READ,
        permissions::AI_MANAGE,
        query.org_id,
    )
    .await
    {
        return Err(ApiError::forbidden());
    }
    let may_fetch = either(
        &state,
        &authed,
        permissions::WORKFLOW_WRITE,
        permissions::AI_MANAGE,
        query.org_id,
    )
    .await;
    let fetch = match (query.refresh, may_fetch) {
        (true, false) => return Err(ApiError::forbidden()),
        (true, true) => Fetch::Always,
        _ if query.cached_only => Fetch::Never,
        (false, true) => Fetch::IfMissing,
        (false, false) => Fetch::Never,
    };
    let connection = query.connection.as_deref().filter(|c| !c.is_empty());
    match state
        .engine
        .ai()
        .models(query.org_id, &query.integration, connection, fetch)
        .await
    {
        Ok(list) => Ok(Json(list)),
        Err(e @ AiError::Internal(_)) => Err(db_err(e)),
        Err(e) => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "ai-models",
            "Couldn't list the models",
        )
        .with_detail(e.to_string())),
    }
}
