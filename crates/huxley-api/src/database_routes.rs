//! `/api/v1/integrations/databases` (ADR-143): external databases as
//! integrations. Add one (with its first connection), list those an
//! organization's workflows can use, and test a connection.

use std::collections::BTreeMap;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_hwf::DatabaseFamily;
use huxley_integrations::connections::{self, ConnectionInput, ConnectionView};
use huxley_integrations::database::{self as db, DatabaseOption, DocumentInput};
use huxley_integrations::store::{self, IntegrationDetail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/databases", get(list).post(create))
        .route("/databases/test", post(test))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// Whether `authed` holds either permission at `org_id`.
pub(crate) async fn either(
    state: &AppState,
    authed: &Authed,
    first: &'static str,
    second: &'static str,
    org_id: Uuid,
) -> bool {
    authed.require_at(state, first, org_id).await.is_ok()
        || authed.require_at(state, second, org_id).await.is_ok()
}

/// A new database: its document and, optionally, its first connection.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DatabaseRequest)]
pub struct CreateRequest {
    pub org_id: Uuid,
    /// The integration's key. Default: one made from the title (or the
    /// host).
    #[serde(default)]
    pub key: Option<String>,
    #[serde(flatten)]
    pub document: DocumentInput,
    /// The first connection's user name (with `password`). Leave both out
    /// to add connections later.
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    /// How the first connection signs in (default: a cloud store's key, a
    /// server's password): `sas` (Table Storage: the password is the
    /// token), `entra` (the user name is the app's client ID, the password
    /// its secret) or `iam` (RDS and Aurora: the user name is an access key
    /// ID, the password its secret).
    #[serde(default)]
    pub auth: Option<db::Credential>,
    /// The Entra tenant (directory) ID, for `auth: entra`.
    #[serde(default)]
    pub tenant: Option<String>,
    /// The database user to sign in as, for `auth: iam`, and `auth:
    /// entra` on PostgreSQL, MySQL and Redis.
    #[serde(default)]
    pub db_user: Option<String>,
    /// An IAM role to assume with the access key (`DynamoDB`, `auth: iam`).
    #[serde(default)]
    pub role_arn: Option<String>,
    /// The first connection's settings (default: named after the database,
    /// shared).
    #[serde(default)]
    pub connection: Option<FirstConnection>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DatabaseFirstConnection)]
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
#[schema(as = DatabaseCreated)]
pub struct Created {
    pub integration: IntegrationDetail,
    pub connection: Option<ConnectionView>,
}

pub(crate) fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// Adds a database as an integration, and its first connection when a
/// login is given. Needs `integration:manage`, and `connection:manage` for
/// the connection.
#[utoipa::path(post, path = "/api/v1/integrations/databases", operation_id = "create_database", tag = "integrations",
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
    let username = trimmed(body.username.as_deref());
    let password = body.password.as_deref().filter(|p| !p.is_empty());
    let wants_connection = username.is_some() || password.is_some() || body.connection.is_some();
    if wants_connection {
        authed
            .require_at(&state, permissions::CONNECTION_MANAGE, body.org_id)
            .await?;
        let engine = body.document.engine;
        let auth = body.auth.unwrap_or(db::Credential::Key);
        if body.auth.is_some() && !auth.fits(engine) {
            return Err(ApiError::validation().with_field_error(
                "auth",
                format!(
                    "{} signs in with auth {}",
                    engine.label(),
                    db::Credential::allowed(engine)
                ),
            ));
        }
        if body.auth.is_some_and(|a| a.needs_db_user(engine))
            && trimmed(body.db_user.as_deref()).is_none()
        {
            return Err(ApiError::validation()
                .with_field_error("dbUser", "the database user to sign in as"));
        }
        if auth == db::Credential::Entra && trimmed(body.tenant.as_deref()).is_none() {
            return Err(
                ApiError::validation().with_field_error("tenant", "the tenant (directory) ID")
            );
        }
        // Redis may have no password, or a password without a user name
        // (the `default` user). Cosmos DB and Table Storage keys and SAS
        // tokens need no user name (the account is the host's).
        let redis = engine == db::Engine::Redis;
        let no_user = auth != db::Credential::Entra
            && (redis || matches!(engine, db::Engine::Cosmos | db::Engine::AzureTables));
        if username.is_none() && !no_user {
            return Err(ApiError::validation().with_field_error("username", "required"));
        }
        if password.is_none() && (!redis || username.is_some()) {
            return Err(ApiError::validation().with_field_error("password", "required"));
        }
    }
    let Some(url) = body.document.url() else {
        return Err(ApiError::validation().with_field_error("host", "the database's host"));
    };
    if let Err(message) = db::parse_url(body.document.engine, &url) {
        let field = if body.document.url.is_some() {
            "url"
        } else {
            "host"
        };
        return Err(ApiError::validation().with_field_error(field, message));
    }
    let document = db::document(&body.document);
    // Check the document before writing anything.
    huxley_integrations::import_value(document.clone()).map_err(|e| {
        let text = e.to_string();
        let field = if text.contains("tls") {
            "tlsCa"
        } else if text.contains("limits") {
            "maxRows"
        } else {
            "engine"
        };
        ApiError::validation().with_field_error(field, text)
    })?;
    if wants_connection {
        // The org's first data key audits in its own transaction: make it first.
        state
            .crypto
            .encrypt(
                body.org_id,
                huxley_crypto::Binding {
                    purpose: "database_probe",
                    record: body.org_id,
                },
                b"",
            )
            .await
            .map_err(db_err)?;
    }
    let key = trimmed(body.key.as_deref()).map(str::to_owned).or_else(|| {
        trimmed(body.document.title.as_deref())
            .or(trimmed(body.document.host.as_deref()))
            .map(store::key_from)
    });
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let integration = store::create(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        key.as_deref(),
        &document.to_string(),
    )
    .await
    .map_err(crate::integration_routes::map_store)?;
    let connection = if wants_connection {
        let first = body.connection.as_ref();
        // Cosmos DB and Table Storage: the account, from the URL.
        let account = db::parse_url(body.document.engine, &url)
            .ok()
            .map_or_default(|at| match (body.document.engine, at.database) {
                (db::Engine::AzureTables, Some(account)) => account,
                _ => at.host.split('.').next().unwrap_or_default().to_owned(),
            });
        let default_user = if body.document.engine.is_http() {
            account.as_str()
        } else {
            "default"
        };
        let (auth_scheme, mut settings, secrets) = match password {
            Some(password) => (
                Some(db::SCHEME_KEY.to_owned()),
                [(
                    "username".to_owned(),
                    json!(username.unwrap_or(default_user)),
                )]
                .into_iter()
                .collect::<serde_json::Map<_, _>>(),
                BTreeMap::from([("password".to_owned(), password.to_owned())]),
            ),
            None => (None, serde_json::Map::new(), BTreeMap::new()),
        };
        if let Some(auth) = body.auth.filter(|a| *a != db::Credential::Key) {
            settings.insert(db::AUTH_SETTING.into(), json!(auth));
        }
        for (setting, value) in [
            (db::TENANT_SETTING, &body.tenant),
            (db::DB_USER_SETTING, &body.db_user),
            (db::ROLE_ARN_SETTING, &body.role_arn),
        ] {
            if let Some(value) = trimmed(value.as_deref()) {
                settings.insert(setting.into(), json!(value));
            }
        }
        let name = first
            .and_then(|c| trimmed(c.name.as_deref()))
            .map_or_else(|| integration.summary.name.clone(), str::to_owned);
        let input = ConnectionInput {
            name,
            key: first
                .and_then(|c| trimmed(c.key.as_deref()))
                .map(str::to_owned),
            auth_scheme,
            settings,
            secrets,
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

/// Which kind of database steps use.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DatabaseFamilyName)]
pub enum Family {
    /// PostgreSQL, MySQL/MariaDB, SQL Server: `sql.*` steps.
    Sql,
    /// Redis and Valkey: `redis.command`.
    Redis,
    /// `MongoDB` and compatible, Cosmos DB, `DynamoDB`, Table Storage:
    /// `nosql.*` steps.
    Nosql,
}

impl From<Family> for DatabaseFamily {
    fn from(f: Family) -> Self {
        match f {
            Family::Sql => Self::Sql,
            Family::Redis => Self::Redis,
            Family::Nosql => Self::Nosql,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// The organization whose workflows would use them.
    pub org_id: Uuid,
    /// Only this kind of database.
    #[serde(default)]
    #[param(value_type = Option<Family>)]
    pub family: Option<Family>,
}

/// The databases an organization's workflows can use (the nearest
/// integration with each key, when it's a database), with their
/// connections. For pickers: needs `workflow:read` there.
#[utoipa::path(get, path = "/api/v1/integrations/databases", operation_id = "list_databases", tag = "integrations",
    params(ListQuery),
    responses((status = 200, body = Vec<DatabaseOption>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Vec<DatabaseOption>>> {
    authed
        .require_at(&state, permissions::WORKFLOW_READ, query.org_id)
        .await?;
    // Databases usually live above the organization.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = db::available(&mut tx, query.org_id, query.family.map(Into::into))
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// What to test.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DatabaseTestRequest)]
pub struct TestRequest {
    /// The organization whose workflows would connect.
    pub org_id: Uuid,
    /// The database's integration key.
    pub database: String,
    /// A connection key; default the nearest the organization can use.
    #[serde(default)]
    pub connection: Option<String>,
}

/// How a test went.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DatabaseTestResult)]
pub struct TestResult {
    pub ok: bool,
    /// The server's version, when it answered.
    pub server: Option<String>,
    pub millis: Option<u64>,
    /// Why not: the error's kind (`egress`, `auth`, `connection`, …) and
    /// message.
    pub kind: Option<String>,
    pub message: Option<String>,
}

/// Connects through the connection a workflow in the organization would
/// use and asks the server its version. It signs in with the
/// connection's credentials, as a test run could, so it needs
/// `workflow:write` or `connection:manage` there.
#[utoipa::path(post, path = "/api/v1/integrations/databases/test", operation_id = "test_database", tag = "integrations",
    request_body = TestRequest,
    responses((status = 200, body = TestResult)))]
pub async fn test(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<TestRequest>,
) -> ApiResult<Json<TestResult>> {
    if !either(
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
        .test_database(
            body.org_id,
            &body.database,
            trimmed(body.connection.as_deref()),
        )
        .await
        .map_err(db_err)?;
    let text = |v: &Value| v.as_str().map(str::to_owned);
    Ok(Json(match outcome {
        Ok(ok) => TestResult {
            ok: true,
            server: text(&ok["server"]),
            millis: ok["millis"].as_u64(),
            kind: None,
            message: None,
        },
        Err(failure) => TestResult {
            ok: false,
            server: None,
            millis: None,
            kind: text(&failure["kind"]),
            message: text(&failure["message"]),
        },
    }))
}
