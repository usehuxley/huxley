//! Integration definitions (design doc §7.1, ADR-023).
//!
//! [`import`] reads an OpenAPI 3.0 or 3.1 document, or a Swagger 2.0 one
//! (converted on the way), as JSON or YAML, and produces a [`Definition`]:
//! the API's servers, its auth schemes, and one [`Action`] per operation,
//! each with a single JSON Schema for its inputs (path, query, header and
//! cookie parameters plus the body) and one for its output.
//!
//! The importer works on the document as plain JSON rather than typed
//! OpenAPI structures, so the small mistakes common in published specs
//! (a missing `info.version`, a stray field, a dangling `$ref`) become
//! [`Warning`]s instead of failing the whole import.

pub mod ai;
pub mod client_registration;
pub mod connections;
pub mod database;
pub mod detect;
pub mod diff;
pub mod events;
pub mod graphql;
mod import;
pub mod mcp;
pub mod oauth;
pub mod overlay;
mod refs;
pub mod storage;
pub mod store;
mod swagger;
pub mod usage;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use utoipa::ToSchema;

/// How a list action pages through its results (ADR-128); shared with
/// the `paginate` block of `http.request` steps.
pub use huxley_hwf::{PageStyle, Pagination};
pub use import::{import, import_value, parse};

/// Largest spec accepted, in bytes.
pub const MAX_SPEC_BYTES: usize = 20 * 1024 * 1024;
/// Most operations imported from one spec.
pub const MAX_ACTIONS: usize = 5000;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("the spec is larger than {} MB", MAX_SPEC_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("the spec isn't valid JSON or YAML: {0}")]
    Parse(String),
    #[error("not an OpenAPI 3.x or Swagger 2.0 document: {0}")]
    NotOpenApi(String),
    #[error("the spec has more than {MAX_ACTIONS} operations")]
    TooManyActions,
    #[error("not a valid AI provider document: {0}")]
    NotAi(String),
    #[error("not a valid MCP server document: {0}")]
    NotMcp(String),
    #[error("not a valid GraphQL API document: {0}")]
    NotGraphql(String),
    #[error("not a valid database document: {0}")]
    NotDatabase(String),
    #[error("not a valid storage document: {0}")]
    NotStorage(String),
}

/// An API, as Huxley uses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    pub title: String,
    /// The API's own version (`info.version`).
    pub version: String,
    pub description: Option<String>,
    /// Which format it came from: `3.1.0`, `3.0.3`, `2.0`, …
    pub source_format: String,
    pub servers: Vec<Server>,
    pub auth_schemes: Vec<AuthScheme>,
    pub actions: Vec<Action>,
    /// Its callbacks (ADR-129): from the spec's `x-huxley-events`, or the
    /// overlay's `events`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub events: Option<events::Events>,
    /// How to choose the tenant a connection works in, for APIs where one
    /// sign-in reaches several (the spec's `x-huxley-tenant`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<TenantChoice>,
    /// For an AI provider (`source_format: ai`, ADR-140): which provider
    /// it is and its models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<ai::Profile>,
    /// For an external database (`source_format: database`, ADR-143): its
    /// engine, TLS and limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<database::Profile>,
    /// For a storage integration (`source_format: storage`, ADR-142): S3
    /// or Azure Blob, and how to reach it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<storage::Profile>,
    /// For a GraphQL API (`source_format: graphql`, ADR-159): how its
    /// requests are sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphql: Option<graphql::Profile>,
}

/// How a connection's tenant is chosen (`x-huxley-tenant`): a read-only
/// action lists the tenants the sign-in reaches, and calls through the
/// connection send the chosen one's `value` in `parameter` when the step
/// doesn't give it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TenantChoice {
    /// The GET action that lists them (an array, or an object with one).
    pub action: String,
    /// Each tenant's field with its id.
    pub value: String,
    /// Each tenant's field with its name.
    pub label: String,
    /// The parameter (header, query or path) that carries the id.
    pub parameter: String,
    /// What a tenant is called, e.g. `Xero organisation`.
    #[serde(default)]
    pub name: Option<String>,
}

/// A base URL, possibly with `{variables}` that connections fill in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub url: String,
    pub description: Option<String>,
    pub variables: Vec<ServerVariable>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerVariable {
    pub name: String,
    pub default: String,
    /// Allowed values, if the spec limits them.
    pub options: Vec<String>,
    pub description: Option<String>,
}

/// How a connection authenticates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthScheme {
    /// The spec's name for it (the `securitySchemes` key).
    pub key: String,
    pub description: Option<String>,
    #[serde(flatten)]
    pub kind: AuthKind,
    /// Headers sent with every call, each from a plain connection setting:
    /// `{ header: connection field }` (`x-huxley-headers` on the scheme),
    /// such as `ConnectWise` PSA's `clientId` beside basic auth.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub extra_headers: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AuthKind {
    /// A key sent in a header, query parameter or cookie.
    ApiKey {
        location: ParamLocation,
        name: String,
    },
    Basic,
    Bearer {
        format: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    OAuth2ClientCredentials {
        token_url: String,
        scopes: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    OAuth2AuthorizationCode {
        authorization_url: String,
        token_url: String,
        refresh_url: Option<String>,
        scopes: Vec<String>,
        /// Where Huxley registers itself as a client (RFC 7591), when the
        /// provider allows that (`x-huxley-registration-url` on the flow,
        /// ADR-141). Connections then need no client ID of their own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registration_url: Option<String>,
        /// The provider accepts a client ID metadata document (MCP
        /// 2025-11-25): Huxley's client ID is the URL of its own client
        /// metadata, so nothing is registered
        /// (`x-huxley-client-id-metadata-document` on the flow, ADR-141).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        client_id_metadata_document: bool,
    },
    #[serde(rename_all = "camelCase")]
    OpenIdConnect {
        discovery_url: String,
    },
    /// Credentials posted to a login endpoint for a bearer token
    /// (`x-huxley-token-exchange` on a security scheme), as APIs such as
    /// `ConnectWise` Automate's do.
    TokenExchange(TokenExchange),
}

/// How a token-exchange login works: the request, which connection fields
/// fill it, and where the token is in the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TokenExchange {
    /// The login URL: a path below the connection's base URL (e.g.
    /// `/apitoken`), or an absolute `https://` URL.
    pub path: String,
    /// JSON body fields: `{ field in the body: connection field }`.
    #[serde(default)]
    pub body: std::collections::BTreeMap<String, String>,
    /// Headers sent with the login and with every call:
    /// `{ header: connection field }`.
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
    /// Connection fields that are secrets (encrypted, never shown again).
    #[serde(default)]
    pub secrets: Vec<String>,
    /// Connection fields that may be left empty (then left out).
    #[serde(default)]
    pub optional: Vec<String>,
    /// The answer's field holding the token (matched ignoring case).
    pub token_field: String,
    /// The answer's field holding when the token expires (a date-time).
    #[serde(default)]
    pub expires_at_field: Option<String>,
    /// The answer's field holding seconds until the token expires.
    #[serde(default)]
    pub expires_in_field: Option<String>,
    /// How long a token lasts when the answer doesn't say (default 3600).
    #[serde(default)]
    pub lifetime_seconds: Option<i64>,
}

impl TokenExchange {
    /// The connection fields it uses, in order, each once.
    pub fn fields(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for f in self.body.values().chain(self.headers.values()) {
            if !out.contains(f) {
                out.push(f.clone());
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ParamLocation {
    Path,
    Query,
    Header,
    Cookie,
}

/// One operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    /// Unique in the definition: the `operationId` made safe, or
    /// `<method>_<path>` when there is none.
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    /// The first tag, for grouping.
    pub group: Option<String>,
    pub method: String,
    /// The path template, e.g. `/users/{id}`.
    pub path: String,
    pub parameters: Vec<Parameter>,
    pub body: Option<Body>,
    /// One object schema: each parameter by name, plus `body`.
    #[schema(value_type = Object)]
    pub input_schema: Json,
    /// The JSON schema of the first successful response, if it has one.
    #[schema(value_type = Option<Object>)]
    pub output_schema: Option<Json>,
    /// Auth scheme keys any one of which works; empty means none is needed
    /// (or the spec doesn't say).
    pub auth: Vec<String>,
    pub deprecated: bool,
    /// Hidden by the integration's overlay: not offered, still callable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// How it pages through results: from the overlay, or guessed from
    /// the spec when the guess is confident (see [`detect`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pagination: Option<Pagination>,
    /// A GraphQL API's operation (sc-375): what's sent, as a POST to the
    /// API's URL, with the inputs as its variables. `None` for HTTP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphql: Option<graphql::Call>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Parameter {
    pub name: String,
    pub location: ParamLocation,
    pub required: bool,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Body {
    /// e.g. `application/json`, `application/x-www-form-urlencoded`.
    pub content_type: String,
    pub required: bool,
}

/// Something the importer skipped or guessed, and where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Warning {
    /// A JSON pointer into the spec, e.g. `/paths/~1users/get`.
    pub pointer: String,
    pub message: String,
}

/// A definition and what came up while importing it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Imported {
    pub definition: Definition,
    pub warnings: Vec<Warning>,
}
