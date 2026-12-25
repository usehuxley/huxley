//! `/api/v1/integrations/storage` (ADR-142): S3 and Azure Blob storage
//! as integrations. Add one (with its first connection), and list those
//! an organization's workflows can use.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::connections::{self, ConnectionInput, ConnectionView};
use huxley_integrations::storage::{self, Credentials, DocumentInput, StorageOption};
use huxley_integrations::store::{self, IntegrationDetail};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/storage", post(create))
        .route("/storage/available", get(available))
        .route("/storage/buckets", get(buckets))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// A new storage integration: its document and, optionally, its first
/// connection's credentials.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StorageRequest)]
pub struct CreateRequest {
    pub org_id: Uuid,
    /// The integration's key. Default: one made from the title, or the
    /// provider's (`s3`, `azure-blob`).
    #[serde(default)]
    pub key: Option<String>,
    #[serde(flatten)]
    pub document: DocumentInput,
    /// Credentials for a first connection, shared with the organizations
    /// below. Leave them out to add connections later (Entra ID
    /// connections are added on the integration's page).
    #[serde(default)]
    pub credentials: Option<Credentials>,
    /// The first connection's name (default: the integration's).
    #[serde(default)]
    pub connection_name: Option<String>,
    /// Whether the organizations below may use it (default yes).
    #[serde(default)]
    pub shared: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorageCreated)]
pub struct Created {
    pub integration: IntegrationDetail,
    pub connection: Option<ConnectionView>,
}

/// Adds S3 (or S3-compatible) or Azure Blob storage as an integration,
/// and its first connection when credentials are given. Needs
/// `integration:manage`, and `connection:manage` for the connection.
#[utoipa::path(post, path = "/api/v1/integrations/storage", operation_id = "create_storage_integration", tag = "integrations",
    request_body = CreateRequest,
    responses((status = 201, body = Created),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
#[allow(clippy::too_many_lines)] // checks, the integration, then the connection
pub async fn create(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateRequest>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    authed
        .require_at(&state, permissions::INTEGRATION_MANAGE, body.org_id)
        .await?;
    let provider = body.document.provider;
    let first = body
        .credentials
        .as_ref()
        .map(|c| c.fields(provider))
        .transpose()
        .map_err(|wanted| ApiError::validation().with_field_error("credentials", wanted))?;
    if first.is_some() {
        authed
            .require_at(&state, permissions::CONNECTION_MANAGE, body.org_id)
            .await?;
    }
    let document = storage::document(&body.document);
    // Check the document before writing anything.
    huxley_integrations::import_value(document.clone()).map_err(|e| {
        let message = e.to_string();
        let field = ["url", "region", "account", "bucket", "path_style"]
            .into_iter()
            // The field the message names first.
            .filter_map(|f| message.find(&format!("storage.{f}")).map(|at| (at, f)))
            .min()
            .map(|(_, f)| f)
            .map_or(
                "provider",
                |f| if f == "path_style" { "pathStyle" } else { f },
            );
        ApiError::validation().with_field_error(field, message)
    })?;
    if first.is_some() {
        // The org's first data key audits in its own transaction: make it first.
        state
            .crypto
            .encrypt(
                body.org_id,
                huxley_crypto::Binding {
                    purpose: "storage_probe",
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
    let connection = match first {
        Some((scheme, settings, secrets)) => {
            let name = body
                .connection_name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map_or_else(|| integration.summary.name.clone(), str::to_owned);
            let input = ConnectionInput {
                name,
                auth_scheme: Some(scheme.to_owned()),
                settings,
                secrets,
                shared: body.shared.unwrap_or(true),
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
        }
        None => None,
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
pub struct AvailableQuery {
    /// The organization whose workflows would use them.
    pub org_id: Uuid,
}

/// The storage integrations an organization's workflows can use (the
/// nearest integration with each key, when it's a storage integration),
/// with their usable connections. For pickers: needs `workflow:read`
/// there.
#[utoipa::path(get, path = "/api/v1/integrations/storage/available", operation_id = "list_storage_integrations", tag = "integrations",
    params(AvailableQuery),
    responses((status = 200, body = Vec<StorageOption>)))]
pub async fn available(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<AvailableQuery>,
) -> ApiResult<Json<Vec<StorageOption>>> {
    authed
        .require_at(&state, permissions::WORKFLOW_READ, query.org_id)
        .await?;
    // Integrations usually live above the organization.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = storage::available(&mut tx, query.org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct BucketsQuery {
    /// The organization whose workflow would use them.
    pub org_id: Uuid,
    /// The storage integration's key.
    pub storage: String,
    /// A connection key; default: the nearest usable one.
    #[serde(default)]
    pub connection: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StorageBuckets {
    /// Bucket (S3) or container (Azure) names, sorted; at most 1000.
    pub buckets: Vec<String>,
}

/// The buckets or containers a storage integration's connection can see
/// from an organization, for the workflow editor's picker (sc-306). Asks
/// the service with the connection's credentials, so it needs
/// `workflow:write` there. A refusal (a SAS token for one container, say)
/// is a 422 with the service's reason.
#[utoipa::path(get, path = "/api/v1/integrations/storage/buckets", operation_id = "list_storage_buckets", tag = "integrations",
    params(BucketsQuery),
    responses((status = 200, body = StorageBuckets), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn buckets(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<BucketsQuery>,
) -> ApiResult<Json<StorageBuckets>> {
    authed
        .require_at(&state, permissions::WORKFLOW_WRITE, query.org_id)
        .await?;
    let found = state
        .engine
        .storage_buckets(
            query.org_id,
            &query.storage,
            query.connection.as_deref().filter(|c| !c.is_empty()),
        )
        .await
        .map_err(|e| ApiError::internal(&e))?;
    match found {
        Ok(buckets) => Ok(Json(StorageBuckets { buckets })),
        Err(failure) => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "storage-unavailable",
            "Couldn't list them",
        )
        .with_detail(failure["message"].as_str().unwrap_or("the service refused"))),
    }
}
