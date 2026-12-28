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
//! ```
//!
//! It becomes a [`Definition`] with `source_format: graphql`, the URL as
//! its one server, the auth schemes, and no actions: connections, sign-in
//! and sharing then work as for any integration. A `graphql.request` step
//! with `api: <key>` sends its query there, with the connection's
//! credentials; the step never names the URL itself, so the credentials
//! can't be sent anywhere else.

use huxley_hwf::{Diagnostic, Step, Workflow};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::mcp::McpConnectionOption;
use crate::{Definition, ImportError, Imported};

/// The `source_format` of a GraphQL API's versions.
pub const SOURCE_FORMAT: &str = "graphql";

/// Whether a definition is a GraphQL API's.
pub fn is_graphql(definition: &Definition) -> bool {
    definition.source_format == SOURCE_FORMAT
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
    imported.definition.actions.clear();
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
}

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
        })
        .collect())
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
}
