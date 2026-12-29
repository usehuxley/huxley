//! GraphQL APIs as integrations (sc-356, ADR-159).
//!
//! A GraphQL API is registered with a small document instead of an
//! OpenAPI spec, as an MCP server is (ADR-137):
//!
//! ```yaml
//! graphql:
//!   url: https://api.example.com/graphql
//!   title: Example
//!   description: Tickets and customers
//!   auth:                       # OpenAPI security schemes
//!     token: { type: http, scheme: bearer }
//!   persisted_queries: true     # automatic persisted queries (sc-375)
//!   operations:                 # optional: one action each (sc-375)
//!     - key: ticket
//!       query: "query Ticket($id: ID!) { ticket(id: $id) { id subject } }"
//!       variables: { id: "ID!" }
//! ```
//!
//! It becomes a [`Definition`] with `source_format: graphql`, the URL as
//! its one server, the auth schemes, and no actions: connections, sign-in
//! and sharing then work as for any integration. A `graphql.request` step
//! with `api: <key>` sends its query there, with the connection's
//! credentials; the step never names the URL itself, so the credentials
//! can't be sent anywhere else.

use std::collections::BTreeMap;

use huxley_hwf::{Diagnostic, Step, Workflow};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::connections::ConnectionStatus;
use crate::mcp::McpConnectionOption;
use crate::{Action, Definition, ImportError, Imported, Pagination};

/// The `source_format` of a GraphQL API's versions.
pub const SOURCE_FORMAT: &str = "graphql";

/// Whether a definition is a GraphQL API's.
pub fn is_graphql(definition: &Definition) -> bool {
    definition.source_format == SOURCE_FORMAT
}

/// `true` lets a GraphQL connection routed through a Huxley Agent (`via`,
/// ADR-162) use `http`/`ws`, for a lab or legacy server: the device on the
/// path could then read the credentials and the data. Off by default;
/// setting or clearing it is audited, and each tunnel records it.
pub const ALLOW_HTTP_SETTING: &str = "allow_http_over_tunnel";

/// A CA bundle (PEM) for a GraphQL server with a private CA (sc-418):
/// trusted for this connection's TLS beside the platform's roots, for
/// every call through it, direct or routed. Public, so a setting, not a
/// secret; checked with [`crate::database::check_ca`]. Same name as a
/// database connection's.
pub const TLS_CA_SETTING: &str = crate::database::TLS_CA_SETTING;

/// `true`: trust only [`TLS_CA_SETTING`]'s certificates, not the
/// platform's roots as well.
pub const TLS_CA_ONLY_SETTING: &str = "tls_ca_only";

/// Settings a GraphQL API's connections may have besides their scheme's:
/// the route and its opt-out, and the connection's own CA.
pub const ROUTE_SETTINGS: [&str; 4] = [
    crate::database::VIA_SETTING,
    ALLOW_HTTP_SETTING,
    TLS_CA_SETTING,
    TLS_CA_ONLY_SETTING,
];

/// Whether a setting is `true` (or the text `true` from a form).
fn is_true(settings: &Json, setting: &str) -> bool {
    match settings.get(setting) {
        Some(Json::Bool(b)) => *b,
        Some(Json::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// A connection's own CA bundle, if it has one, and whether it's the
/// only one trusted (sc-418).
pub fn tls_ca(settings: &Json) -> Option<(String, bool)> {
    let pem = settings
        .get(TLS_CA_SETTING)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())?;
    Some((pem.to_owned(), is_true(settings, TLS_CA_ONLY_SETTING)))
}

/// Whether the connection's settings opt in to `http`/`ws` over a tunnel
/// (`true`, or the text `true` from a form).
pub fn http_over_tunnel_allowed(settings: &Json) -> bool {
    is_true(settings, ALLOW_HTTP_SETTING)
}

/// A routed GraphQL connection's URL must be `https` (or `wss`), so the
/// engine checks the server's certificate and the device on the path
/// carries only TLS it can't read (ADR-162). `http`/`ws` only with
/// [`ALLOW_HTTP_SETTING`].
///
/// # Errors
/// Why the URL can't go through a tunnel.
pub fn check_routed_url(url: &str, settings: &Json) -> Result<(), String> {
    let parsed = url::Url::parse(url).map_err(|_| format!("{url:?} isn't a URL"))?;
    match parsed.scheme() {
        "https" | "wss" => Ok(()),
        "http" | "ws" if http_over_tunnel_allowed(settings) => Ok(()),
        "http" | "ws" => Err(format!(
            "a GraphQL API through a Huxley Agent needs an https URL: over {} a compromised \
             device on the path could read the credentials and the data (set \
             {ALLOW_HTTP_SETTING} to true to accept that, for a lab or legacy server)",
            parsed.scheme()
        )),
        other => Err(format!(
            "{other}: only https (or http with {ALLOW_HTTP_SETTING})"
        )),
    }
}

/// How a GraphQL API's requests are sent (`Definition::graphql`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GraphqlProfile)]
pub struct Profile {
    /// Automatic persisted queries (sc-375): each request first sends only
    /// the query's SHA-256 hash, and the query itself only when the server
    /// hasn't seen it yet (Apollo's `persistedQuery` extension).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persisted_queries: bool,
}

/// Whether an operation reads or changes things.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = GraphqlOperationKind)]
pub enum OperationKind {
    Query,
    Mutation,
}

/// What a GraphQL API's action sends (`Action::graphql`): the query, and
/// which operation in it. The action's inputs are its variables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GraphqlCall)]
pub struct Call {
    pub kind: OperationKind,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_name: Option<String>,
}

/// The most operations a document may make actions of.
pub const MAX_OPERATIONS: usize = 2000;

/// One of a document's `operations`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationDoc {
    /// The action's key; default from the operation's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// For grouping on the integration's page; default `Queries` or
    /// `Mutations`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// One query or mutation, in GraphQL.
    pub query: String,
    /// Which operation in `query`, when it has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_name: Option<String>,
    /// Its variables' GraphQL types, e.g. `{ id: "ID!" }`: the action's
    /// inputs. `!` (without a default in the query) makes one required.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, String>,
    /// A JSON schema of the response (`{ data: … }`), for autocomplete
    /// and typed SDK code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Json>,
    /// How to follow its pages, as `paginate` on a step (e.g. Relay).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paginate: Option<Pagination>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deprecated: bool,
}

/// A query's top-level words and braces: names, `{`, `}` and `(`/`)`,
/// with comments and strings left out.
fn top_tokens(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = query.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '#' => while chars.next_if(|c| *c != '\n').is_some() {},
            '"' => {
                let mut escaped = false;
                for c in chars.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        break;
                    }
                }
            }
            '{' | '}' | '(' | ')' => out.push(c.to_string()),
            c if c.is_ascii_alphabetic() || c == '_' => {
                let mut word = c.to_string();
                while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    word.push(c);
                }
                out.push(word);
            }
            _ => {}
        }
    }
    out
}

/// Whether every operation in a document is a subscription (and it has
/// at least one): a bare `{ … }`, a query or a mutation make it `false`.
/// For trying a subscription from the editor (sc-392), which must never
/// run anything else.
pub fn only_subscriptions(query: &str) -> bool {
    let mut depth = 0usize;
    // A `subscription` or `fragment` keyword whose body hasn't opened yet.
    let mut header = false;
    let mut found = false;
    for token in top_tokens(query) {
        match token.as_str() {
            "{" if depth == 0 => {
                if !header {
                    // A bare `{ … }`: a query.
                    return false;
                }
                header = false;
                depth += 1;
            }
            "{" | "(" => depth += 1,
            "}" | ")" => depth = depth.saturating_sub(1),
            "query" | "mutation" if depth == 0 && !header => return false,
            "subscription" if depth == 0 && !header => {
                found = true;
                header = true;
            }
            "fragment" if depth == 0 && !header => header = true,
            _ => {}
        }
    }
    found && depth == 0 && !header
}

/// The kind and name of the first operation in a query (or the one
/// named): `None` for a subscription, or text with no operation.
fn operation_of(query: &str, wanted: Option<&str>) -> Option<(OperationKind, Option<String>)> {
    let tokens = top_tokens(query);
    let mut depth = 0usize;
    let mut in_fragment = false;
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i].as_str();
        match token {
            "{" | "(" => {
                if depth == 0 && token == "{" && !in_fragment && wanted.is_none() {
                    // A bare `{ … }`: a query.
                    return Some((OperationKind::Query, None));
                }
                depth += 1;
            }
            "}" | ")" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    in_fragment = false;
                }
            }
            "query" | "mutation" | "subscription" if depth == 0 => {
                let name = tokens
                    .get(i + 1)
                    .filter(|n| n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))
                    .cloned();
                if wanted.is_none_or(|w| name.as_deref() == Some(w)) {
                    return match token {
                        "query" => Some((OperationKind::Query, name)),
                        "mutation" => Some((OperationKind::Mutation, name)),
                        _ => None,
                    };
                }
                // Not this one: skip past its header to its body.
                i += 1;
                continue;
            }
            // `fragment Name on Type { … }`: not an operation.
            "fragment" if depth == 0 => in_fragment = true,
            _ => {}
        }
        i += 1;
    }
    None
}

/// A GraphQL type's JSON schema, for an action's inputs: built-in scalars
/// by type, lists as arrays, anything else (enums, input objects, custom
/// scalars) as any value.
fn input_schema_of(notation: &str) -> Json {
    let inner = notation.trim().trim_end_matches('!');
    if let Some(item) = inner.strip_prefix('[').and_then(|i| i.strip_suffix(']')) {
        return json!({ "type": "array", "items": input_schema_of(item) });
    }
    match inner {
        "ID" | "String" => json!({ "type": "string" }),
        "Int" => json!({ "type": "integer" }),
        "Float" => json!({ "type": "number" }),
        "Boolean" => json!({ "type": "boolean" }),
        other => json!({ "description": other }),
    }
}

/// Whether the query gives variable `name` a default (`$name: Int = 10`).
fn has_default(query: &str, name: &str) -> bool {
    let marker = format!("${name}");
    query.match_indices(&marker).any(|(at, _)| {
        let rest = &query[at + marker.len()..];
        rest.starts_with(|c: char| c == ':' || c.is_whitespace())
            && rest
                .split([',', ')'])
                .next()
                .is_some_and(|declared| declared.contains('='))
    })
}

/// The actions of a document's `operations`.
fn operation_actions(operations: &Json, auth: &[String]) -> Result<Vec<Action>, ImportError> {
    let bad = |m: String| ImportError::NotGraphql(m);
    let list: Vec<OperationDoc> = match operations {
        Json::Null => return Ok(Vec::new()),
        Json::Array(_) => serde_json::from_value(operations.clone())
            .map_err(|e| bad(format!("graphql.operations: {e}")))?,
        _ => return Err(bad("graphql.operations is a list".into())),
    };
    if list.len() > MAX_OPERATIONS {
        return Err(bad(format!(
            "graphql.operations has {} operations: at most {MAX_OPERATIONS}",
            list.len()
        )));
    }
    let mut actions: Vec<Action> = Vec::with_capacity(list.len());
    for (i, op) in list.into_iter().enumerate() {
        let at = format!("graphql.operations[{i}]");
        let (kind, found_name) =
            operation_of(&op.query, op.operation_name.as_deref()).ok_or_else(|| {
                bad(format!(
                    "{at}.query must be a query or a mutation (subscriptions aren't actions)"
                ))
            })?;
        let name = op
            .name
            .clone()
            .or_else(|| op.operation_name.clone())
            .or(found_name)
            .unwrap_or_else(|| format!("Operation {}", i + 1));
        let key = crate::import::identifier(op.key.as_deref().unwrap_or(&name));
        if key.is_empty() {
            return Err(bad(format!("{at}.key: a key of letters, digits and _")));
        }
        if actions.iter().any(|a| a.key == key) {
            return Err(bad(format!("{at}.key: {key:?} is used twice")));
        }
        let properties: Map<String, Json> = op
            .variables
            .iter()
            .map(|(n, t)| (n.clone(), input_schema_of(t)))
            .collect();
        let required: Vec<&String> = op
            .variables
            .iter()
            .filter(|(n, t)| t.trim().ends_with('!') && !has_default(&op.query, n))
            .map(|(n, _)| n)
            .collect();
        actions.push(Action {
            key,
            name,
            description: op.description,
            group: Some(op.group.unwrap_or_else(|| {
                match kind {
                    OperationKind::Query => "Queries",
                    OperationKind::Mutation => "Mutations",
                }
                .to_owned()
            })),
            method: "POST".into(),
            path: String::new(),
            parameters: Vec::new(),
            body: None,
            input_schema: json!({ "type": "object", "properties": properties, "required": required }),
            output_schema: op.output,
            auth: auth.to_vec(),
            deprecated: op.deprecated,
            hidden: false,
            pagination: op.paginate,
            graphql: Some(Call {
                kind,
                query: op.query,
                operation_name: op.operation_name,
            }),
        });
    }
    Ok(actions)
}

/// An API's document with these operations as its actions (replacing any
/// it had; none takes them all away). `None` when it isn't a GraphQL API
/// document.
pub fn with_operations(document: &Json, operations: &[OperationDoc]) -> Option<Json> {
    if !is_document(document) {
        return None;
    }
    let mut document = document.clone();
    let graphql = document["graphql"].as_object_mut()?;
    if operations.is_empty() {
        graphql.remove("operations");
    } else {
        graphql.insert(
            "operations".into(),
            serde_json::to_value(operations).expect("operations always serialize"),
        );
    }
    Some(document)
}

/// Whether a parsed document is a GraphQL API document.
pub(crate) fn is_document(doc: &Json) -> bool {
    doc.get("graphql").is_some_and(Json::is_object) && doc.get("openapi").is_none()
}

/// Imports a GraphQL API document.
pub(crate) fn import(doc: &Json) -> Result<Imported, ImportError> {
    let graphql = &doc["graphql"];
    let url = graphql["url"]
        .as_str()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| ImportError::NotGraphql("graphql.url is required".into()))?;
    let parsed = url::Url::parse(url)
        .map_err(|_| ImportError::NotGraphql(format!("{url:?} isn't a URL")))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(ImportError::NotGraphql(
            "graphql.url must be an http or https URL".into(),
        ));
    }
    let title = graphql["title"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map_or_else(
            || parsed.host_str().unwrap_or("GraphQL API").to_owned(),
            str::to_owned,
        );
    let auth = match &graphql["auth"] {
        Json::Null => Json::Object(Map::new()),
        Json::Object(map) => Json::Object(map.clone()),
        _ => {
            return Err(ImportError::NotGraphql(
                "graphql.auth must be an object of security schemes".into(),
            ));
        }
    };
    // Through the OpenAPI importer, for its security scheme handling.
    let openapi = json!({
        "openapi": "3.1.0",
        "info": {
            "title": title,
            "version": graphql["version"].as_str().unwrap_or("1"),
            "description": graphql["description"],
        },
        "servers": [{ "url": url }],
        "components": { "securitySchemes": auth },
        "paths": {},
    });
    let persisted_queries = match &graphql["persisted_queries"] {
        Json::Null => false,
        Json::Bool(on) => *on,
        _ => {
            return Err(ImportError::NotGraphql(
                "graphql.persisted_queries is true or false".into(),
            ));
        }
    };
    let mut imported = crate::import::import_value(openapi)?;
    imported.definition.source_format = SOURCE_FORMAT.into();
    let auth: Vec<String> = imported
        .definition
        .auth_schemes
        .iter()
        .map(|s| s.key.clone())
        .collect();
    imported.definition.actions = operation_actions(&graphql["operations"], &auth)?;
    imported.definition.graphql = Some(Profile { persisted_queries });
    for warning in &mut imported.warnings {
        if let Some(rest) = warning.pointer.strip_prefix("/components/securitySchemes") {
            warning.pointer = format!("/graphql/auth{rest}");
        }
    }
    Ok(imported)
}

/// How a new GraphQL API's connections authenticate (Add GraphQL API).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum GraphqlAuth {
    /// No credentials.
    None,
    /// `Authorization: Bearer <token>`.
    Bearer,
    /// A key in a header, e.g. `X-API-Key`.
    #[serde(rename_all = "camelCase")]
    Header { name: String },
    /// HTTP Basic: a username and password.
    Basic,
    /// OAuth 2.0 client credentials: Huxley gets tokens itself.
    #[serde(rename_all = "camelCase", rename = "oauth2ClientCredentials")]
    OAuth2ClientCredentials {
        token_url: String,
        #[serde(default)]
        scopes: Vec<String>,
    },
    /// OAuth 2.0 authorization code with PKCE: someone signs in.
    #[serde(rename_all = "camelCase", rename = "oauth2")]
    OAuth2 {
        authorization_url: String,
        token_url: String,
        #[serde(default)]
        scopes: Vec<String>,
    },
}

fn scope_map(scopes: &[String]) -> Map<String, Json> {
    scopes
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| (s.to_owned(), Json::String(String::new())))
        .collect()
}

/// The document for a new GraphQL API.
pub fn document(
    url: &str,
    title: &str,
    description: Option<&str>,
    auth: &GraphqlAuth,
    persisted_queries: bool,
) -> Json {
    let schemes = match auth {
        GraphqlAuth::None => Json::Null,
        GraphqlAuth::Bearer => json!({ "token": { "type": "http", "scheme": "bearer" } }),
        GraphqlAuth::Basic => json!({ "basic": { "type": "http", "scheme": "basic" } }),
        GraphqlAuth::Header { name } => {
            json!({ "key": { "type": "apiKey", "in": "header", "name": name.trim() } })
        }
        GraphqlAuth::OAuth2ClientCredentials { token_url, scopes } => json!({
            "oauth": { "type": "oauth2", "flows": { "clientCredentials": {
                "tokenUrl": token_url.trim(),
                "scopes": scope_map(scopes),
            } } }
        }),
        GraphqlAuth::OAuth2 {
            authorization_url,
            token_url,
            scopes,
        } => json!({
            "oauth": { "type": "oauth2", "flows": { "authorizationCode": {
                "authorizationUrl": authorization_url.trim(),
                "tokenUrl": token_url.trim(),
                "scopes": scope_map(scopes),
            } } }
        }),
    };
    let mut graphql = json!({ "url": url.trim(), "title": title.trim() });
    if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty()) {
        graphql["description"] = json!(d);
    }
    if !schemes.is_null() {
        graphql["auth"] = schemes;
    }
    if persisted_queries {
        graphql["persisted_queries"] = json!(true);
    }
    json!({ "graphql": graphql })
}

/// An API's document with persisted queries turned on or off: the rest
/// is kept as it is. `None` when it isn't a GraphQL API document.
pub fn with_persisted_queries(document: &Json, on: bool) -> Option<Json> {
    if !is_document(document) {
        return None;
    }
    let mut document = document.clone();
    let graphql = document["graphql"].as_object_mut()?;
    if on {
        graphql.insert("persisted_queries".into(), json!(true));
    } else {
        graphql.remove("persisted_queries");
    }
    Some(document)
}

/// A GraphQL API a workflow in some organization can call: for pickers.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphqlApiOption {
    pub id: Uuid,
    pub org_id: Uuid,
    /// What a step's `api` says.
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    /// Its endpoint (connections may use another).
    pub url: Option<String>,
    /// The connections the organization can use: its own, then shared
    /// ones above it. The first is what a step without `connection` uses.
    pub connections: Vec<McpConnectionOption>,
    /// Organizations below this one with connections of their own (sc-392):
    /// a run for one of them uses its own, so its schema can differ. The
    /// editor reads the schema as one of them on request.
    pub clients: Vec<GraphqlClientOption>,
}

/// An organization below a workflow's with its own connections to an API.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphqlClientOption {
    pub org_id: Uuid,
    pub org_name: String,
    pub connections: Vec<McpConnectionOption>,
}

/// The most organizations below listed per API.
const MAX_CLIENTS: i64 = 200;

/// The GraphQL APIs workflows in `org_id` can call: the nearest
/// integration with each key, in this organization or above, when it's a
/// GraphQL API.
pub async fn available_apis(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> sqlx::Result<Vec<GraphqlApiOption>> {
    Ok(crate::mcp::nearest_of_format(conn, org_id, SOURCE_FORMAT)
        .await?
        .into_iter()
        .map(|s| GraphqlApiOption {
            id: s.id,
            org_id: s.org_id,
            key: s.key,
            name: s.name,
            description: s.description,
            url: s.url,
            connections: s.connections,
            clients: Vec::new(),
        })
        .collect())
}

/// The organizations below `org_id` with their own connections to the
/// integration `integration_id`, nearest first, as far as `conn`'s scope
/// lets it see (the caller's organizations).
pub async fn client_connections(
    conn: &mut PgConnection,
    integration_id: Uuid,
    org_id: Uuid,
) -> sqlx::Result<Vec<GraphqlClientOption>> {
    type Row = (Uuid, String, Uuid, String, String, bool, ConnectionStatus);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT o.id, o.name, c.id, c.key, c.name, c.shared, c.status \
           FROM connections c JOIN organizations o ON o.id = c.org_id \
          WHERE c.integration_id = $1 \
            AND o.path <@ (SELECT path FROM organizations WHERE id = $2) AND o.id <> $2 \
            AND o.id IN (SELECT o2.id FROM organizations o2 JOIN connections c2 ON c2.org_id = o2.id \
                          WHERE c2.integration_id = $1 \
                            AND o2.path <@ (SELECT path FROM organizations WHERE id = $2) AND o2.id <> $2 \
                          GROUP BY o2.id, o2.path, o2.name \
                          ORDER BY nlevel(o2.path), lower(o2.name) LIMIT $3) \
          ORDER BY nlevel(o.path), lower(o.name), o.id, c.id",
    )
    .bind(integration_id)
    .bind(org_id)
    .bind(MAX_CLIENTS)
    .fetch_all(&mut *conn)
    .await?;
    let mut out: Vec<GraphqlClientOption> = Vec::new();
    for (org, org_name, id, key, name, shared, status) in rows {
        let connection = McpConnectionOption {
            id,
            key,
            name,
            org_id: org,
            shared,
            status,
        };
        match out.last_mut() {
            Some(last) if last.org_id == org => last.connections.push(connection),
            _ => out.push(GraphqlClientOption {
                org_id: org,
                org_name,
                connections: vec![connection],
            }),
        }
    }
    Ok(out)
}

/// Every `graphql.request` step's path and API key, for those that name one.
pub fn api_uses(workflow: &Workflow) -> Vec<(String, String)> {
    fn visit(path: &str, steps: &[Step], out: &mut Vec<(String, String)>) {
        for (i, step) in steps.iter().enumerate() {
            let here = format!("{path}[{i}]");
            if let Step::GraphqlRequest(s) = step
                && let Some(api) = &s.api
            {
                out.push((here.clone(), api.clone()));
            }
            for (label, block) in step.blocks() {
                visit(&format!("{here}.{label}"), block, out);
            }
        }
    }
    let mut out = Vec::new();
    for (key, steps) in workflow.spec.blocks() {
        visit(&format!("spec.{key}"), steps, &mut out);
    }
    out
}

/// Problems with a workflow's `graphql.request` steps' `api`, as seen
/// from `org_id`: one that isn't there, or isn't a GraphQL API.
pub async fn check_apis(
    conn: &mut PgConnection,
    org_id: Uuid,
    workflow: &Workflow,
) -> sqlx::Result<Vec<Diagnostic>> {
    let mut problems = Vec::new();
    let mut cache = std::collections::BTreeMap::<String, Option<String>>::new();
    for (path, api) in api_uses(workflow) {
        if !cache.contains_key(&api) {
            let format: Option<String> = sqlx::query_scalar(
                "SELECT v.source_format FROM integrations i \
                   JOIN organizations o ON o.id = i.org_id \
                   JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
                  WHERE i.key = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
                  ORDER BY nlevel(o.path) DESC LIMIT 1",
            )
            .bind(&api)
            .bind(org_id)
            .fetch_optional(&mut *conn)
            .await?;
            cache.insert(api.clone(), format);
        }
        let path = format!("{path}.api");
        match cache[&api].as_deref() {
            None => problems.push(Diagnostic {
                path,
                message: format!("there is no GraphQL API {api:?} in this organization or above"),
            }),
            Some(SOURCE_FORMAT) => {}
            Some(_) => problems.push(Diagnostic {
                path,
                message: format!("{api:?} isn't a GraphQL API"),
            }),
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AuthKind;

    #[test]
    fn only_subscriptions_are_tried_as_subscriptions() {
        for yes in [
            "subscription { ticketAdded { id } }",
            "subscription Added($org: ID! = \"x\") { ticketAdded(org: $org) { ...T } }\nfragment T on Ticket { id query }",
            "# a comment with query {\nsubscription { a }",
        ] {
            assert!(only_subscriptions(yes), "{yes}");
        }
        for no in [
            "{ me { id } }",
            "query { me { id } }",
            "mutation { close(id: 1) { id } }",
            "subscription { a } mutation { b }",
            "subscription { a } { b }",
            "fragment T on Ticket { id }",
            "subscription",
            "",
        ] {
            assert!(!only_subscriptions(no), "{no}");
        }
    }

    #[test]
    fn a_document_imports_as_an_api_without_actions() {
        let doc = document(
            "https://api.example.com/graphql",
            "Example",
            Some("Tickets"),
            &GraphqlAuth::Bearer,
            false,
        );
        let imported = crate::import_value(doc).unwrap();
        let d = &imported.definition;
        assert!(is_graphql(d));
        assert_eq!(d.title, "Example");
        assert_eq!(d.description.as_deref(), Some("Tickets"));
        assert_eq!(d.servers[0].url, "https://api.example.com/graphql");
        assert!(d.actions.is_empty(), "{:?}", d.actions);
        assert!(matches!(d.auth_schemes[0].kind, AuthKind::Bearer { .. }));
        assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
        assert_eq!(d.graphql, Some(Profile::default()));
    }

    #[test]
    fn persisted_queries_are_a_setting_of_the_document() {
        let doc = document(
            "https://x.example/graphql",
            "X",
            None,
            &GraphqlAuth::None,
            true,
        );
        assert_eq!(doc["graphql"]["persisted_queries"], true);
        let on = crate::import_value(doc.clone()).unwrap().definition;
        assert!(on.graphql.unwrap().persisted_queries);
        let off = with_persisted_queries(&doc, false).unwrap();
        assert!(off["graphql"].get("persisted_queries").is_none());
        assert_eq!(off["graphql"]["url"], "https://x.example/graphql");
        assert!(
            !crate::import_value(off)
                .unwrap()
                .definition
                .graphql
                .unwrap()
                .persisted_queries
        );
        assert!(with_persisted_queries(&json!({ "openapi": "3.1.0" }), true).is_none());
        assert!(matches!(
            crate::import("graphql: { url: 'https://x.example', persisted_queries: 'yes' }"),
            Err(ImportError::NotGraphql(_))
        ));
    }

    #[test]
    fn every_auth_kind_imports() {
        let kind = |auth: GraphqlAuth| {
            crate::import_value(document(
                "https://x.example/graphql",
                "X",
                None,
                &auth,
                false,
            ))
            .unwrap()
            .definition
            .auth_schemes
            .into_iter()
            .map(|s| s.kind)
            .collect::<Vec<_>>()
        };
        let none = kind(GraphqlAuth::None);
        assert!(none.is_empty(), "{none:?}");
        assert!(matches!(kind(GraphqlAuth::Basic)[..], [AuthKind::Basic]));
        assert!(matches!(
            &kind(GraphqlAuth::Header { name: "X-API-Key".into() })[..],
            [AuthKind::ApiKey { name, location: crate::ParamLocation::Header }] if name == "X-API-Key"
        ));
        assert!(matches!(
            &kind(GraphqlAuth::OAuth2ClientCredentials {
                token_url: "https://auth.example/token".into(),
                scopes: vec!["read".into()],
            })[..],
            [AuthKind::OAuth2ClientCredentials { token_url, scopes }]
                if token_url == "https://auth.example/token" && scopes == &["read".to_owned()]
        ));
        assert!(matches!(
            &kind(GraphqlAuth::OAuth2 {
                authorization_url: "https://auth.example/authorize".into(),
                token_url: "https://auth.example/token".into(),
                scopes: vec![],
            })[..],
            [AuthKind::OAuth2AuthorizationCode { .. }]
        ));
    }

    #[test]
    fn yaml_text_and_bad_documents() {
        let imported = crate::import("graphql:\n  url: https://api.example.com/graphql\n").unwrap();
        assert_eq!(imported.definition.title, "api.example.com");
        for bad in [
            "graphql: {}",
            "graphql: { url: 'not a url' }",
            "graphql: { url: 'file:///etc/passwd' }",
            "graphql: { url: 'https://x.example', auth: [1] }",
        ] {
            assert!(
                matches!(crate::import(bad), Err(ImportError::NotGraphql(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn operations_become_actions() {
        let doc = json!({ "graphql": {
            "url": "https://x.example/graphql",
            "auth": { "token": { "type": "http", "scheme": "bearer" } },
            "operations": [
                {
                    "key": "ticket",
                    "description": "One ticket",
                    "query": "# a ticket\nquery Ticket($id: ID!, $first: Int = 5) { ticket(id: $id) { id } }",
                    "variables": { "id": "ID!", "first": "Int!" },
                    "output": { "type": "object" }
                },
                {
                    "query": "fragment F on Ticket { id } mutation CloseTicket($ids: [ID!]!) { close(ids: $ids) { ...F } }",
                    "variables": { "ids": "[ID!]!" },
                    "paginate": { "style": "relay", "page_info": "data.close.pageInfo" }
                },
                { "key": "bare", "query": "{ version }" }
            ]
        }});
        let d = crate::import_value(doc.clone()).unwrap().definition;
        let keys: Vec<_> = d.actions.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys, ["ticket", "CloseTicket", "bare"]);
        let ticket = &d.actions[0];
        assert_eq!(ticket.method, "POST");
        assert_eq!(ticket.group.as_deref(), Some("Queries"));
        assert_eq!(ticket.auth, ["token"]);
        let call = ticket.graphql.as_ref().unwrap();
        assert_eq!(call.kind, OperationKind::Query);
        // `first` has a default in the query: not required.
        assert_eq!(ticket.input_schema["required"], json!(["id"]));
        assert_eq!(
            ticket.input_schema["properties"]["first"]["type"],
            "integer"
        );
        assert_eq!(ticket.output_schema, Some(json!({ "type": "object" })));
        let close = &d.actions[1];
        assert_eq!(close.name, "CloseTicket");
        assert_eq!(close.group.as_deref(), Some("Mutations"));
        assert_eq!(
            close.graphql.as_ref().unwrap().kind,
            OperationKind::Mutation
        );
        assert_eq!(
            close.input_schema["properties"]["ids"],
            json!({ "type": "array", "items": { "type": "string" } })
        );
        assert!(close.pagination.is_some());
        assert_eq!(
            d.actions[2].graphql.as_ref().unwrap().kind,
            OperationKind::Query
        );

        // Written back and read again, the same actions.
        let ops: Vec<OperationDoc> =
            serde_json::from_value(doc["graphql"]["operations"].clone()).unwrap();
        let again = with_operations(&doc, &ops).unwrap();
        assert_eq!(
            crate::import_value(again).unwrap().definition.actions,
            d.actions
        );
        let none = with_operations(&doc, &[]).unwrap();
        assert!(none["graphql"].get("operations").is_none());
        assert_eq!(
            crate::import_value(none).unwrap().definition.actions,
            Vec::<Action>::new()
        );

        for bad in [
            json!([{ "query": "subscription { ticketAdded { id } }" }]),
            json!([{ "query": "not graphql" }]),
            json!([{ "key": "a", "query": "{ a }" }, { "key": "a", "query": "{ b }" }]),
            json!([{ "query": "{ a }", "nope": 1 }]),
            json!({ "a": 1 }),
        ] {
            let mut doc = doc.clone();
            doc["graphql"]["operations"] = bad.clone();
            assert!(
                matches!(crate::import_value(doc), Err(ImportError::NotGraphql(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_operation_named_is_found() {
        let q = "query A { a } mutation B { b }";
        assert_eq!(
            operation_of(q, Some("B")),
            Some((OperationKind::Mutation, Some("B".into())))
        );
        assert_eq!(
            operation_of(q, None),
            Some((OperationKind::Query, Some("A".into())))
        );
        assert_eq!(
            operation_of("fragment F on T { a } { b }", None).map(|o| o.0),
            Some(OperationKind::Query)
        );
        assert_eq!(operation_of(q, Some("C")), None);
    }
}
