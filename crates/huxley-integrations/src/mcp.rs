//! MCP servers as integrations (ADR-137).
//!
//! An MCP server is registered with a small document instead of an
//! OpenAPI spec:
//!
//! ```yaml
//! mcp:
//!   url: https://mcp.example.com/mcp
//!   title: Example Docs
//!   description: Search the vendor's documentation
//!   auth:                       # OpenAPI security schemes
//!     token: { type: http, scheme: bearer }
//! ```
//!
//! It becomes a [`Definition`] with `source_format: mcp`, the URL as its
//! one server, the auth schemes, and no actions: connections, sign-in and
//! sharing then work as for any integration. The `mcp.call` step calls
//! its tools.

use huxley_hwf::{Diagnostic, Step, Workflow};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::connections::ConnectionStatus;
use crate::{Definition, ImportError, Imported};

/// The `source_format` of an MCP server's versions.
pub const SOURCE_FORMAT: &str = "mcp";

/// Whether a definition is an MCP server's.
pub fn is_mcp(definition: &Definition) -> bool {
    definition.source_format == SOURCE_FORMAT
}

/// Whether a parsed document is an MCP server document.
pub(crate) fn is_document(doc: &Json) -> bool {
    doc.get("mcp").is_some_and(Json::is_object) && doc.get("openapi").is_none()
}

/// Imports an MCP server document.
pub(crate) fn import(doc: &Json) -> Result<Imported, ImportError> {
    let mcp = &doc["mcp"];
    let url = mcp["url"]
        .as_str()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| ImportError::NotMcp("mcp.url is required".into()))?;
    let parsed =
        url::Url::parse(url).map_err(|_| ImportError::NotMcp(format!("{url:?} isn't a URL")))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(ImportError::NotMcp(
            "mcp.url must be an http or https URL (only Streamable HTTP servers are supported)"
                .into(),
        ));
    }
    let title = mcp["title"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map_or_else(
            || parsed.host_str().unwrap_or("MCP server").to_owned(),
            str::to_owned,
        );
    let auth = match &mcp["auth"] {
        Json::Null => Json::Object(Map::new()),
        Json::Object(map) => Json::Object(map.clone()),
        _ => {
            return Err(ImportError::NotMcp(
                "mcp.auth must be an object of security schemes".into(),
            ));
        }
    };
    // Through the OpenAPI importer, for its security scheme handling.
    let openapi = json!({
        "openapi": "3.1.0",
        "info": {
            "title": title,
            "version": mcp["version"].as_str().unwrap_or("1"),
            "description": mcp["description"],
        },
        "servers": [{ "url": url }],
        "components": { "securitySchemes": auth },
        "paths": {},
    });
    let mut imported = crate::import::import_value(openapi)?;
    imported.definition.source_format = SOURCE_FORMAT.into();
    imported.definition.actions.clear();
    for warning in &mut imported.warnings {
        if let Some(rest) = warning.pointer.strip_prefix("/components/securitySchemes") {
            warning.pointer = format!("/mcp/auth{rest}");
        }
    }
    Ok(imported)
}

/// How a new MCP server's connections authenticate (Add MCP Server).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum McpAuth {
    /// No credentials.
    None,
    /// `Authorization: Bearer <token>`.
    Bearer,
    /// A key in a header, e.g. `X-API-Key`.
    #[serde(rename_all = "camelCase")]
    Header { name: String },
    /// OAuth 2.0 authorization code with PKCE: someone signs in.
    #[serde(rename_all = "camelCase", rename = "oauth2")]
    OAuth2 {
        authorization_url: String,
        token_url: String,
        #[serde(default)]
        scopes: Vec<String>,
        /// Where Huxley registers itself as a client (RFC 7591), as
        /// discovered: connections then need no client ID (ADR-141).
        #[serde(default)]
        registration_url: Option<String>,
        /// The authorization server accepts a client ID metadata document
        /// (MCP 2025-11-25), as discovered: Huxley's client ID is then the
        /// URL of its own metadata (ADR-141).
        #[serde(default)]
        client_id_metadata_document: bool,
    },
}

/// The document for a new MCP server.
pub fn document(url: &str, title: &str, description: Option<&str>, auth: &McpAuth) -> Json {
    let schemes = match auth {
        McpAuth::None => Json::Null,
        McpAuth::Bearer => json!({ "token": { "type": "http", "scheme": "bearer" } }),
        McpAuth::Header { name } => {
            json!({ "key": { "type": "apiKey", "in": "header", "name": name.trim() } })
        }
        McpAuth::OAuth2 {
            authorization_url,
            token_url,
            scopes,
            registration_url,
            client_id_metadata_document,
        } => {
            let scopes: Map<String, Json> = scopes
                .iter()
                .map(|s| (s.clone(), Json::String(String::new())))
                .collect();
            let mut flow = json!({
                "authorizationUrl": authorization_url.trim(),
                "tokenUrl": token_url.trim(),
                "scopes": scopes,
            });
            if let Some(url) = registration_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                flow["x-huxley-registration-url"] = json!(url);
            }
            if *client_id_metadata_document {
                flow["x-huxley-client-id-metadata-document"] = json!(true);
            }
            json!({ "oauth": { "type": "oauth2", "flows": { "authorizationCode": flow } } })
        }
    };
    let mut mcp = json!({ "url": url.trim(), "title": title.trim() });
    if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty()) {
        mcp["description"] = json!(d);
    }
    if !schemes.is_null() {
        mcp["auth"] = schemes;
    }
    json!({ "mcp": mcp })
}

/// An MCP server a workflow in some organization can call: for pickers.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct McpServerOption {
    pub id: Uuid,
    pub org_id: Uuid,
    /// What a step's `server` says.
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    /// Its endpoint (connections may use another).
    pub url: Option<String>,
    /// The connections the organization can use: its own, then shared
    /// ones above it. The first is what a step without `connection` uses.
    pub connections: Vec<McpConnectionOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionOption {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub org_id: Uuid,
    pub shared: bool,
    pub status: ConnectionStatus,
}

/// A server row: id, owner, key, name, description, format, definition.
type ServerRow = (Uuid, Uuid, String, String, Option<String>, String, Json);

/// The MCP servers workflows in `org_id` can call: the nearest integration
/// with each key, in this organization or above, when it's an MCP server.
pub async fn available_servers(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> sqlx::Result<Vec<McpServerOption>> {
    nearest_of_format(conn, org_id, SOURCE_FORMAT).await
}

/// The nearest integration with each key that `org_id` can use, in this
/// organization or above, when its current version is of `format`; with
/// the connections the organization can use. Shared with GraphQL APIs.
pub(crate) async fn nearest_of_format(
    conn: &mut PgConnection,
    org_id: Uuid,
    format: &str,
) -> sqlx::Result<Vec<McpServerOption>> {
    let rows: Vec<ServerRow> = sqlx::query_as(
        "SELECT * FROM ( \
           SELECT DISTINCT ON (i.key) i.id, i.org_id, i.key, i.name, i.description, \
                  v.source_format, v.definition \
             FROM integrations i \
             JOIN organizations o ON o.id = i.org_id \
             JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
            WHERE o.path @> (SELECT path FROM organizations WHERE id = $1) \
            ORDER BY i.key, nlevel(o.path) DESC) nearest \
          WHERE source_format = $2 ORDER BY lower(name), key",
    )
    .bind(org_id)
    .bind(format)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::new();
    for (id, owner, key, name, description, _, definition) in rows {
        let connections: Vec<McpConnectionOption> = sqlx::query_as(
            "SELECT c.id, c.key, c.name, c.org_id, c.shared, c.status \
               FROM connections c JOIN organizations o ON o.id = c.org_id \
              WHERE c.integration_id = $1 \
                AND (c.org_id = $2 OR (c.shared AND \
                     o.path @> (SELECT path FROM organizations WHERE id = $2))) \
              ORDER BY nlevel(o.path) DESC, c.id",
        )
        .bind(id)
        .bind(org_id)
        .fetch_all(&mut *conn)
        .await?;
        out.push(McpServerOption {
            id,
            org_id: owner,
            key,
            name,
            description,
            url: definition["servers"][0]["url"].as_str().map(str::to_owned),
            connections,
        });
    }
    Ok(out)
}

/// Every `mcp.call` step's path and server key.
pub fn server_uses(workflow: &Workflow) -> Vec<(String, String)> {
    fn visit(path: &str, steps: &[Step], out: &mut Vec<(String, String)>) {
        for (i, step) in steps.iter().enumerate() {
            let here = format!("{path}[{i}]");
            if let Step::McpCall(s) = step {
                out.push((here.clone(), s.server.clone()));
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

/// Problems with a workflow's `mcp.call` steps, as seen from `org_id`: a
/// server that isn't there, or is an API rather than an MCP server.
pub async fn check_servers(
    conn: &mut PgConnection,
    org_id: Uuid,
    workflow: &Workflow,
) -> sqlx::Result<Vec<Diagnostic>> {
    let mut problems = Vec::new();
    let mut cache = std::collections::BTreeMap::<String, Option<String>>::new();
    for (path, server) in server_uses(workflow) {
        if !cache.contains_key(&server) {
            let format: Option<String> = sqlx::query_scalar(
                "SELECT v.source_format FROM integrations i \
                   JOIN organizations o ON o.id = i.org_id \
                   JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
                  WHERE i.key = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
                  ORDER BY nlevel(o.path) DESC LIMIT 1",
            )
            .bind(&server)
            .bind(org_id)
            .fetch_optional(&mut *conn)
            .await?;
            cache.insert(server.clone(), format);
        }
        let path = format!("{path}.server");
        match cache[&server].as_deref() {
            None => problems.push(Diagnostic {
                path,
                message: format!("there is no MCP server {server:?} in this organization or above"),
            }),
            Some(SOURCE_FORMAT) => {}
            Some(_) => problems.push(Diagnostic {
                path,
                message: format!(
                    "{server:?} is an API, not an MCP server: call it with integration.action"
                ),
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
    fn a_document_imports_as_a_server_without_actions() {
        let doc = document(
            "https://mcp.example.com/mcp",
            "Example Docs",
            Some("Search the docs"),
            &McpAuth::Bearer,
        );
        let imported = crate::import_value(doc).unwrap();
        let d = &imported.definition;
        assert!(is_mcp(d));
        assert_eq!(d.title, "Example Docs");
        assert_eq!(d.description.as_deref(), Some("Search the docs"));
        assert_eq!(d.servers[0].url, "https://mcp.example.com/mcp");
        assert_eq!(d.actions.len(), 0);
        assert_eq!(d.auth_schemes.len(), 1);
        assert!(matches!(d.auth_schemes[0].kind, AuthKind::Bearer { .. }));
        assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    }

    #[test]
    fn header_and_oauth_schemes() {
        let header = crate::import_value(document(
            "https://x.example/mcp",
            "X",
            None,
            &McpAuth::Header {
                name: "X-API-Key".into(),
            },
        ))
        .unwrap();
        assert!(matches!(
            &header.definition.auth_schemes[0].kind,
            AuthKind::ApiKey { name, location: crate::ParamLocation::Header } if name == "X-API-Key"
        ));
        let oauth = crate::import_value(document(
            "https://x.example/mcp",
            "X",
            None,
            &McpAuth::OAuth2 {
                authorization_url: "https://auth.example/authorize".into(),
                token_url: "https://auth.example/token".into(),
                scopes: vec!["read".into()],
                registration_url: Some("https://auth.example/register".into()),
                client_id_metadata_document: true,
            },
        ))
        .unwrap();
        let AuthKind::OAuth2AuthorizationCode {
            scopes,
            registration_url,
            client_id_metadata_document,
            ..
        } = &oauth.definition.auth_schemes[0].kind
        else {
            panic!("{:?}", oauth.definition.auth_schemes);
        };
        assert_eq!(scopes, &["read".to_owned()]);
        assert_eq!(
            registration_url.as_deref(),
            Some("https://auth.example/register")
        );
        assert!(client_id_metadata_document);
        // Registration makes the client ID and secret optional.
        let fields = crate::connections::fields(&oauth.definition.auth_schemes[0].kind);
        assert_eq!(fields.optional, ["client_id", "client_secret"]);
        let none =
            crate::import_value(document("https://x.example/mcp", "X", None, &McpAuth::None))
                .unwrap();
        assert_eq!(none.definition.auth_schemes.len(), 0);
    }

    #[test]
    fn yaml_text_and_bad_documents() {
        let imported = crate::import("mcp:\n  url: https://mcp.example.com/mcp\n").unwrap();
        assert_eq!(imported.definition.title, "mcp.example.com");
        for bad in [
            "mcp: {}",
            "mcp: { url: 'not a url' }",
            "mcp: { url: 'file:///etc/passwd' }",
            "mcp: { url: 'https://x.example', auth: [1] }",
        ] {
            assert!(
                matches!(crate::import(bad), Err(ImportError::NotMcp(_))),
                "{bad}"
            );
        }
    }
}
