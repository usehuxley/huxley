//! The `graphql.request` step: a GraphQL query or mutation, sent as JSON
//! through the `http.request` machinery (egress policy, size limits, error
//! kinds), with the response's `errors` failing the step. With `api`, it
//! goes to a GraphQL API added under Integrations, with its connection's
//! credentials (sc-356, ADR-159); the editor lists the API's operations
//! by introspection ([`Engine::graphql_schema`]).

use huxley_hwf::GraphqlRequest;
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

use crate::egress::Egress;
use crate::mcp::{Endpoint, EndpointKind};
use crate::walk::error;
use crate::{Engine, EngineResult};

/// What GraphQL servers answer with, newest first (GraphQL over HTTP).
const ACCEPT: &str = "application/graphql-response+json, application/json;q=0.9";

/// Longest list of errors kept in a failure, for diagnosis.
const MAX_ERRORS: usize = 20;

/// Sends the request. `Ok` holds `{data, errors, extensions, status,
/// headers}`; `Err` a step error: `graphql` (with `errors` and `status`)
/// when the response has errors, else as `http.request` fails.
pub(crate) async fn request(egress: &Egress, input: &Json, persisted: bool) -> Result<Json, Json> {
    let spec: GraphqlRequest = serde_json::from_value(input.clone())
        .map_err(|e| error("definition", format!("invalid request: {e}")))?;
    let http = http_request(spec.clone())?;
    let response = send(egress, &http, persisted).await?;
    interpret(&response, spec.allow_errors)
}

/// The query's hash for automatic persisted queries: SHA-256, as hex.
fn query_hash(query: &str) -> String {
    use std::fmt::Write as _;
    let digest = <sha2::Sha256 as sha2::Digest>::digest(query.as_bytes());
    digest.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Whether a response says the server doesn't have the persisted query
/// (or doesn't do persisted queries): send the query itself.
fn persisted_query_missing(response: &Json) -> bool {
    response["body"]["errors"].as_array().is_some_and(|errors| {
        errors.iter().any(|e| {
            matches!(
                e["message"].as_str(),
                Some("PersistedQueryNotFound" | "PersistedQueryNotSupported")
            ) || matches!(
                e["extensions"]["code"].as_str(),
                Some("PERSISTED_QUERY_NOT_FOUND" | "PERSISTED_QUERY_NOT_SUPPORTED")
            )
        })
    })
}

/// Sends a GraphQL `http.request` input. With `persisted` (automatic
/// persisted queries, sc-375), the first request carries only the query's
/// hash in `extensions.persistedQuery`; if the server hasn't seen it, the
/// second carries the query and the hash, so it's kept for next time.
/// Both go to the same URL through the same egress policy.
pub(crate) async fn send(egress: &Egress, http: &Json, persisted: bool) -> Result<Json, Json> {
    let Some(query) = http["body"]["query"].as_str().filter(|_| persisted) else {
        return crate::http::request(egress, http).await;
    };
    let extension = json!({ "version": 1, "sha256Hash": query_hash(query) });
    let mut with_hash = http.clone();
    if let Some(body) = with_hash["body"].as_object_mut() {
        body.remove("query");
        body.insert(
            "extensions".into(),
            json!({ "persistedQuery": extension.clone() }),
        );
    }
    let response = crate::http::request(egress, &with_hash).await?;
    if !persisted_query_missing(&response) {
        return Ok(response);
    }
    let mut full = http.clone();
    full["body"]["extensions"] = json!({ "persistedQuery": extension });
    crate::http::request(egress, &full).await
}

/// The `http.request` input that carries it.
pub(crate) fn http_request(spec: GraphqlRequest) -> Result<Json, Json> {
    if spec.query.trim().is_empty() {
        return Err(error("definition", "the query is empty"));
    }
    let mut body = json!({ "query": spec.query });
    match spec.variables {
        None | Some(Json::Null) => {}
        Some(Json::Object(variables)) => body["variables"] = Json::Object(variables),
        Some(_) => return Err(error("definition", "variables must be an object")),
    }
    if let Some(name) = spec.operation_name.filter(|n| !n.is_empty()) {
        body["operationName"] = Json::String(name);
    }
    let mut headers = spec.headers;
    if !headers.keys().any(|k| k.eq_ignore_ascii_case("accept")) {
        headers.insert("Accept".into(), ACCEPT.into());
    }
    Ok(json!({
        "method": "POST",
        "url": spec.url,
        "headers": headers,
        "body": body,
        // GraphQL servers may answer errors with 4xx: read them either way.
        "allow_error_status": true,
    }))
}

/// The step's output from an `http.request` result, or its failure.
pub(crate) fn interpret(response: &Json, allow_errors: bool) -> Result<Json, Json> {
    let status = response["status"].as_u64().unwrap_or_default();
    let body = &response["body"];
    let graphql = body
        .as_object()
        .filter(|o| o.contains_key("data") || o.contains_key("errors"));
    let Some(graphql) = graphql else {
        let mut failure = if status >= 400 {
            error("http", format!("the server responded {status}"))
        } else {
            error(
                "graphql",
                "the response isn't GraphQL: it has no data or errors",
            )
        };
        failure["status"] = json!(status);
        return Err(failure);
    };
    let errors = graphql
        .get("errors")
        .and_then(Json::as_array)
        .filter(|e| !e.is_empty());
    if let Some(errors) = errors
        && !allow_errors
    {
        let first = errors[0]["message"].as_str().unwrap_or("an error");
        let message = match errors.len() {
            1 => format!("the server returned an error: {first}"),
            n => format!("the server returned {n} errors, the first: {first}"),
        };
        let mut failure = error("graphql", message);
        failure["status"] = json!(status);
        failure["errors"] = Json::Array(errors.iter().take(MAX_ERRORS).cloned().collect());
        return Err(failure);
    }
    if status >= 400 && !allow_errors {
        let mut failure = error("http", format!("the server responded {status}"));
        failure["status"] = json!(status);
        return Err(failure);
    }
    Ok(json!({
        "data": graphql.get("data").cloned().unwrap_or(Json::Null),
        "errors": errors.cloned().unwrap_or_default(),
        "extensions": graphql.get("extensions").cloned().unwrap_or(Json::Null),
        "status": status,
        "headers": response["headers"],
    }))
}

// ------------------------------------------------- GraphQL APIs (sc-356)

/// The most a schema's introspection may be: larger than a step's
/// response limit, since big APIs' schemas run to megabytes.
const MAX_SCHEMA_BYTES: usize = 8 * 1024 * 1024;

/// The most operations of each kind kept from a schema.
const MAX_OPERATIONS: usize = 2000;

/// The most fields picked for a template's selection.
const MAX_SELECTED: usize = 12;

impl Engine {
    /// Runs a `graphql.request` step: to `with.url`, or, with `api` (an
    /// integration key, sc-356), to that GraphQL API's endpoint with the
    /// connection's credentials. The step can't also name a URL, so the
    /// credentials go only to the API's own endpoint, through the same
    /// egress policy as any request.
    pub(crate) async fn graphql_step(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let target = target_of(input);
        let Some(api) = target.0 else {
            let wire = crate::pages::Wire::Graphql { persisted: false };
            return Ok(crate::pages::request_step(&self.egress, input, wire).await);
        };
        let endpoint = match self
            .integration_endpoint(
                Some(run_id),
                None,
                org_id,
                &api,
                target.1.as_deref(),
                EndpointKind::Graphql,
            )
            .await?
        {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        self.touch_connection(endpoint.connection_id).await?;
        let input = match bind(input, &endpoint) {
            Ok(input) => input,
            Err(failure) => return Ok(Err(failure)),
        };
        let wire = crate::pages::Wire::Graphql {
            persisted: endpoint.persisted_queries,
        };
        Ok(crate::pages::request_step(&self.egress, &input, wire).await)
    }

    /// Tests a GraphQL API's connection (sc-375): sends `{ __typename }`
    /// through the connection a workflow in `org_id` would use, as a
    /// `graphql.request` step with `api` would (credentials, egress
    /// policy, persisted queries). `Ok` holds `{typename, millis,
    /// connection_id}`; `Err` inside is why it failed (a step error).
    pub async fn test_graphql(
        &self,
        org_id: Uuid,
        api: &str,
        connection: Option<&str>,
    ) -> EngineResult<Result<Json, Json>> {
        let endpoint = match self
            .integration_endpoint(None, None, org_id, api, connection, EndpointKind::Graphql)
            .await?
        {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        let request = match http_request(GraphqlRequest {
            url: endpoint.url.to_string(),
            query: TEST_QUERY.to_owned(),
            variables: None,
            operation_name: None,
            headers: endpoint.headers.iter().cloned().collect(),
            allow_errors: false,
        }) {
            Ok(request) => request,
            Err(failure) => return Ok(Err(failure)),
        };
        let started = std::time::Instant::now();
        let outcome = match send(&self.egress, &request, endpoint.persisted_queries).await {
            Ok(response) => interpret(&response, false),
            Err(failure) => Err(failure),
        };
        let millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(
            outcome.and_then(|output| match output["data"]["__typename"].as_str() {
                Some(typename) => Ok(json!({
                    "typename": typename,
                    "millis": millis,
                    "connection_id": endpoint.connection_id,
                })),
                None => Err(error(
                    "graphql",
                    "the API answered, but without data.__typename: is this a GraphQL endpoint?",
                )),
            }),
        )
    }

    /// The queries and mutations of the GraphQL API `api`, introspected
    /// through the connection a workflow in `org_id` would use
    /// (`connection`, or the nearest), for the editor. Asked for each time
    /// and never cached: a schema can differ by connection (and so by
    /// organization), and introspection may be turned off. `Err` inside is
    /// why it couldn't be read (a step error).
    pub async fn graphql_schema(
        &self,
        org_id: Uuid,
        api: &str,
        connection: Option<&str>,
    ) -> EngineResult<Result<GraphqlSchema, Json>> {
        let endpoint = match self
            .integration_endpoint(None, None, org_id, api, connection, EndpointKind::Graphql)
            .await?
        {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        let request = match http_request(GraphqlRequest {
            url: endpoint.url.to_string(),
            query: INTROSPECTION.to_owned(),
            variables: None,
            operation_name: None,
            headers: endpoint.headers.iter().cloned().collect(),
            allow_errors: false,
        }) {
            Ok(request) => request,
            Err(failure) => return Ok(Err(failure)),
        };
        let limit = self.egress.max_response_bytes().max(MAX_SCHEMA_BYTES);
        let response = match crate::http::request_up_to(&self.egress, &request, limit).await {
            Ok(response) => response,
            Err(failure) => return Ok(Err(failure)),
        };
        let data = match interpret(&response, false) {
            Ok(output) => output["data"].clone(),
            Err(mut failure) => {
                if failure["kind"] == "graphql" {
                    failure["message"] = json!(format!(
                        "the API didn't answer the introspection query ({}); it may have \
                         introspection turned off: write the query by hand",
                        failure["message"].as_str().unwrap_or_default()
                    ));
                }
                return Ok(Err(failure));
            }
        };
        Ok(summarize(&data, endpoint.connection_id))
    }
}

/// The step's `api` and `connection`: in its input, or in its paged
/// input's `request`.
fn target_of(input: &Json) -> (Option<String>, Option<String>) {
    let request = if input.get("paginate").is_some_and(Json::is_object) {
        &input["request"]
    } else {
        input
    };
    let text = |v: &Json| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    (text(&request["api"]), text(&request["connection"]))
}

/// The input with the API's endpoint as its URL and the connection's
/// credentials as headers, over any of the step's own with the same
/// names; `api` and `connection` taken out.
pub(crate) fn bind(input: &Json, endpoint: &Endpoint) -> Result<Json, Json> {
    let mut input = input.clone();
    let paged = input.get("paginate").is_some_and(Json::is_object);
    let request = if paged {
        &mut input["request"]
    } else {
        &mut input
    };
    let Json::Object(request) = request else {
        return Err(error("definition", "invalid request"));
    };
    request.remove("api");
    request.remove("connection");
    if request
        .get("url")
        .and_then(Json::as_str)
        .is_some_and(|u| !u.trim().is_empty())
    {
        return Err(error(
            "definition",
            "give the step an api or a url, not both: the API's connection gives its URL",
        ));
    }
    request.insert("url".into(), json!(endpoint.url.as_str()));
    let mut headers = match request.remove("headers") {
        Some(Json::Object(headers)) => headers,
        None | Some(Json::Null) => Map::new(),
        Some(_) => return Err(error("definition", "headers must be an object")),
    };
    for (name, value) in &endpoint.headers {
        headers.retain(|k, _| !k.eq_ignore_ascii_case(name));
        headers.insert(name.clone(), json!(value));
    }
    request.insert("headers".into(), Json::Object(headers));
    Ok(input)
}

/// What Test sends: every GraphQL server answers it with its query
/// type's name, with no schema to know.
const TEST_QUERY: &str = "{ __typename }";

/// The introspection query: the types' fields and their arguments, enough
/// to list operations and write templates.
const INTROSPECTION: &str = "query HuxleyIntrospection { __schema { \
    queryType { name } mutationType { name } \
    types { kind name fields(includeDeprecated: false) { name description \
      args { name description type { ...T } defaultValue } type { ...T } } } } } \
  fragment T on __Type { kind name ofType { kind name ofType { kind name ofType { kind name \
    ofType { kind name ofType { kind name } } } } } }";

/// A schema's operations, for the editor.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphqlSchema {
    /// The connection it was read through.
    pub connection_id: Uuid,
    pub queries: Vec<GraphqlOperation>,
    pub mutations: Vec<GraphqlOperation>,
    /// More operations than were kept.
    pub truncated: bool,
}

/// One root field: a query or a mutation.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphqlOperation {
    pub name: String,
    pub description: Option<String>,
    pub args: Vec<GraphqlArgument>,
    /// What it returns, in GraphQL notation, e.g. `[Issue!]!`.
    pub returns: String,
    /// A query (or mutation) that calls it, with a variable per argument
    /// and a selection of the returned type's simple fields.
    pub template: String,
    /// The template's variables: each argument, `null` to fill in.
    #[schema(value_type = Object)]
    pub variables: Json,
}

#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphqlArgument {
    pub name: String,
    /// In GraphQL notation, e.g. `ID!`.
    #[serde(rename = "type")]
    pub kind: String,
    pub description: Option<String>,
    pub required: bool,
}

/// A type reference in GraphQL notation: `[Issue!]!`.
fn notation(t: &Json) -> String {
    match t["kind"].as_str() {
        Some("NON_NULL") => format!("{}!", notation(&t["ofType"])),
        Some("LIST") => format!("[{}]", notation(&t["ofType"])),
        _ => t["name"].as_str().unwrap_or("?").to_owned(),
    }
}

/// The named type under any lists and non-nulls.
fn named(t: &Json) -> &Json {
    match t["kind"].as_str() {
        Some("NON_NULL" | "LIST") => named(&t["ofType"]),
        _ => t,
    }
}

/// Whether a field can be selected without arguments or a sub-selection.
fn is_leaf(field: &Json) -> bool {
    let required_args = field["args"]
        .as_array()
        .is_some_and(|a| a.iter().any(|a| a["type"]["kind"] == "NON_NULL"));
    !required_args
        && matches!(
            named(&field["type"])["kind"].as_str(),
            Some("SCALAR" | "ENUM")
        )
}

/// The selection for a returned type: its simple fields; for a Relay
/// connection, its nodes' simple fields and `pageInfo`.
fn selection(types: &Map<String, Json>, t: &Json, indent: &str) -> String {
    let t = named(t);
    let Some(name) = t["name"].as_str() else {
        return String::new();
    };
    let Some(ty) = types.get(name) else {
        return String::new();
    };
    match ty["kind"].as_str() {
        Some("OBJECT" | "INTERFACE") => {}
        Some("UNION") => return format!(" {{\n{indent}  __typename\n{indent}}}"),
        _ => return String::new(),
    }
    let fields = ty["fields"].as_array().cloned().unwrap_or_default();
    let field = |n: &str| fields.iter().find(|f| f["name"] == n);
    let leaves = |fields: &[Json]| -> Vec<String> {
        let mut out: Vec<String> = fields
            .iter()
            .filter(|f| is_leaf(f))
            .filter_map(|f| f["name"].as_str().map(str::to_owned))
            .collect();
        // `id` first, when there is one.
        if let Some(i) = out.iter().position(|n| n == "id") {
            let id = out.remove(i);
            out.insert(0, id);
        }
        out.truncate(MAX_SELECTED);
        out
    };
    let inner = format!("{indent}  ");
    let mut lines = Vec::new();
    if let (Some(nodes), Some(_)) = (field("nodes").or_else(|| field("edges")), field("pageInfo")) {
        // A Relay connection.
        let node_type = if nodes["name"] == "edges" {
            types
                .get(named(&nodes["type"])["name"].as_str().unwrap_or_default())
                .and_then(|edge| {
                    edge["fields"]
                        .as_array()?
                        .iter()
                        .find(|f| f["name"] == "node")
                        .map(|n| n["type"].clone())
                })
                .unwrap_or(Json::Null)
        } else {
            nodes["type"].clone()
        };
        let node_fields = types
            .get(named(&node_type)["name"].as_str().unwrap_or_default())
            .and_then(|t| t["fields"].as_array().cloned())
            .unwrap_or_default();
        let picked = leaves(&node_fields);
        let picked = if picked.is_empty() {
            vec!["__typename".to_owned()]
        } else {
            picked
        };
        let deeper = format!("{inner}  ");
        let body = picked
            .iter()
            .map(|f| format!("{deeper}  {f}"))
            .collect::<Vec<_>>()
            .join("\n");
        if nodes["name"] == "edges" {
            lines.push(format!(
                "{inner}edges {{\n{deeper}node {{\n{body}\n{deeper}}}\n{inner}}}"
            ));
        } else {
            let body = picked
                .iter()
                .map(|f| format!("{deeper}{f}"))
                .collect::<Vec<_>>()
                .join("\n");
            lines.push(format!("{inner}nodes {{\n{body}\n{inner}}}"));
        }
        lines.push(format!(
            "{inner}pageInfo {{\n{inner}  endCursor\n{inner}  hasNextPage\n{inner}}}"
        ));
    } else {
        let picked = leaves(&fields);
        if picked.is_empty() {
            lines.push(format!("{inner}__typename"));
        }
        lines.extend(picked.into_iter().map(|f| format!("{inner}{f}")));
    }
    format!(" {{\n{}\n{indent}}}", lines.join("\n"))
}

/// An operation name from a field's: `createIssue` → `CreateIssue`.
fn operation_name(field: &str) -> String {
    let mut chars = field.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().collect::<String>() + chars.as_str()
    })
}

fn operations(
    types: &Map<String, Json>,
    root: Option<&str>,
    keyword: &str,
    truncated: &mut bool,
) -> Vec<GraphqlOperation> {
    let Some(fields) = root
        .and_then(|r| types.get(r))
        .and_then(|t| t["fields"].as_array())
    else {
        return Vec::new();
    };
    if fields.len() > MAX_OPERATIONS {
        *truncated = true;
    }
    let mut out: Vec<GraphqlOperation> = fields
        .iter()
        .take(MAX_OPERATIONS)
        .filter_map(|f| {
            let name = f["name"].as_str()?.to_owned();
            let args: Vec<GraphqlArgument> = f["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| {
                    Some(GraphqlArgument {
                        name: a["name"].as_str()?.to_owned(),
                        kind: notation(&a["type"]),
                        description: a["description"].as_str().map(str::to_owned),
                        required: a["type"]["kind"] == "NON_NULL" && a["defaultValue"].is_null(),
                    })
                })
                .collect();
            let declared = args
                .iter()
                .map(|a| format!("${}: {}", a.name, a.kind))
                .collect::<Vec<_>>()
                .join(", ");
            let passed = args
                .iter()
                .map(|a| format!("{0}: ${0}", a.name))
                .collect::<Vec<_>>()
                .join(", ");
            let (declared, passed) = if args.is_empty() {
                (String::new(), String::new())
            } else {
                (format!("({declared})"), format!("({passed})"))
            };
            let template = format!(
                "{keyword} {}{declared} {{\n  {name}{passed}{}\n}}",
                operation_name(&name),
                selection(types, &f["type"], "  ")
            );
            let variables: Map<String, Json> =
                args.iter().map(|a| (a.name.clone(), Json::Null)).collect();
            Some(GraphqlOperation {
                description: f["description"].as_str().map(str::to_owned),
                returns: notation(&f["type"]),
                name,
                args,
                template,
                variables: Json::Object(variables),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The operations of an introspection result's `data`.
fn summarize(data: &Json, connection_id: Uuid) -> Result<GraphqlSchema, Json> {
    let schema = &data["__schema"];
    let Some(list) = schema["types"].as_array() else {
        return Err(error(
            "graphql",
            "the API's introspection answer has no types: write the query by hand",
        ));
    };
    let types: Map<String, Json> = list
        .iter()
        .filter_map(|t| Some((t["name"].as_str()?.to_owned(), t.clone())))
        .collect();
    let mut truncated = false;
    let queries = operations(
        &types,
        schema["queryType"]["name"].as_str(),
        "query",
        &mut truncated,
    );
    let mutations = operations(
        &types,
        schema["mutationType"]["name"].as_str(),
        "mutation",
        &mut truncated,
    );
    Ok(GraphqlSchema {
        connection_id,
        queries,
        mutations,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(extra: &Json) -> GraphqlRequest {
        let mut value =
            json!({ "url": "https://api.example.com/graphql", "query": "{ me { id } }" });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    fn reply(status: u64, body: &Json) -> Json {
        json!({ "status": status, "headers": { "content-type": "application/json" }, "body": body })
    }

    #[test]
    fn the_request_is_a_json_post() {
        let http = http_request(spec(&json!({
            "variables": { "owner": "usehuxley" },
            "operation_name": "Me",
            "headers": { "Authorization": "Bearer t" }
        })))
        .unwrap();
        assert_eq!(http["method"], "POST");
        assert_eq!(http["body"]["query"], "{ me { id } }");
        assert_eq!(http["body"]["variables"]["owner"], "usehuxley");
        assert_eq!(http["body"]["operationName"], "Me");
        assert_eq!(http["headers"]["Authorization"], "Bearer t");
        assert_eq!(http["headers"]["Accept"], ACCEPT);
        assert_eq!(http["allow_error_status"], true);

        // No variables or operation: neither is sent; a given Accept stays.
        let plain = http_request(spec(
            &json!({ "headers": { "accept": "application/json" } }),
        ))
        .unwrap();
        assert!(plain["body"].get("variables").is_none());
        assert!(plain["body"].get("operationName").is_none());
        assert_eq!(plain["headers"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn mistakes_in_the_step_are_definition_errors() {
        let empty = http_request(spec(&json!({ "query": "  " }))).unwrap_err();
        assert_eq!(empty["kind"], "definition");
        let list = http_request(spec(&json!({ "variables": [1, 2] }))).unwrap_err();
        assert_eq!(list["kind"], "definition");
    }

    #[test]
    fn data_is_the_output() {
        let out = interpret(
            &reply(200, &json!({ "data": { "me": { "id": 7 } } })),
            false,
        )
        .unwrap();
        assert_eq!(out["data"]["me"]["id"], 7);
        assert_eq!(out["errors"], json!([]));
        assert_eq!(out["status"], 200);
        assert_eq!(out["headers"]["content-type"], "application/json");
    }

    #[test]
    fn errors_fail_the_step_unless_allowed() {
        let body = json!({
            "data": { "me": null },
            "errors": [{ "message": "Not signed in" }, { "message": "Also this" }]
        });
        let failure = interpret(&reply(200, &body), false).unwrap_err();
        assert_eq!(failure["kind"], "graphql");
        assert_eq!(failure["status"], 200);
        assert_eq!(failure["errors"].as_array().unwrap().len(), 2);
        assert!(
            failure["message"]
                .as_str()
                .unwrap()
                .contains("2 errors, the first: Not signed in")
        );

        let out = interpret(&reply(200, &body), true).unwrap();
        assert_eq!(out["errors"][0]["message"], "Not signed in");
        assert_eq!(out["data"]["me"], Json::Null);

        // A 4xx with GraphQL errors is a GraphQL failure, with its status.
        let bad = interpret(
            &reply(400, &json!({ "errors": [{ "message": "Syntax" }] })),
            false,
        )
        .unwrap_err();
        assert_eq!(bad["kind"], "graphql");
        assert_eq!(bad["status"], 400);
    }

    #[test]
    fn a_response_that_isnt_graphql_fails() {
        let html = interpret(&reply(502, &json!("<html>Bad gateway</html>")), true).unwrap_err();
        assert_eq!(html["kind"], "http");
        assert_eq!(html["status"], 502);
        let odd = interpret(&reply(200, &json!({ "ok": true })), false).unwrap_err();
        assert_eq!(odd["kind"], "graphql");
    }

    #[test]
    fn persisted_queries_hash_the_query_and_spot_a_miss() {
        // Apollo's example: the SHA-256 of `{__typename}`.
        assert_eq!(
            query_hash("{__typename}"),
            "ecf4edb46db40b5132295c0291d62fb65d6759a9eedfa4d5d612dd5ec54a6b38"
        );
        let miss = |e: Json| persisted_query_missing(&reply(200, &json!({ "errors": [e] })));
        assert!(miss(json!({ "message": "PersistedQueryNotFound" })));
        assert!(miss(json!({ "message": "PersistedQueryNotSupported" })));
        assert!(miss(
            json!({ "message": "x", "extensions": { "code": "PERSISTED_QUERY_NOT_FOUND" } })
        ));
        assert!(!miss(json!({ "message": "Not signed in" })));
        assert!(!persisted_query_missing(&reply(
            200,
            &json!({ "data": { "a": 1 } })
        )));
    }

    fn endpoint() -> Endpoint {
        Endpoint {
            url: reqwest::Url::parse("https://api.example.com/graphql?key=k").unwrap(),
            headers: vec![("Authorization".into(), "Bearer secret".into())],
            connection_id: Uuid::nil(),
            org_id: Uuid::nil(),
            for_org: Uuid::nil(),
            persisted_queries: false,
        }
    }

    #[test]
    fn an_api_gives_the_url_and_credentials_over_the_steps_own() {
        let input = json!({
            "api": "github", "connection": "acme", "query": "{ a }",
            "headers": { "authorization": "Bearer mine", "X-Trace": "1" },
        });
        assert_eq!(
            target_of(&input),
            (Some("github".into()), Some("acme".into()))
        );
        let bound = bind(&input, &endpoint()).unwrap();
        assert_eq!(bound["url"], "https://api.example.com/graphql?key=k");
        assert_eq!(
            bound["headers"],
            json!({ "Authorization": "Bearer secret", "X-Trace": "1" })
        );
        assert!(bound.get("api").is_none() && bound.get("connection").is_none());
        // It still makes a valid request.
        let spec: GraphqlRequest = serde_json::from_value(bound).unwrap();
        assert_eq!(http_request(spec).unwrap()["method"], "POST");

        // Paged: inside `request`.
        let paged = json!({ "request": { "api": "github", "query": "{ a }" }, "paginate": { "style": "relay" } });
        assert_eq!(target_of(&paged).0.as_deref(), Some("github"));
        let bound = bind(&paged, &endpoint()).unwrap();
        assert_eq!(
            bound["request"]["url"],
            "https://api.example.com/graphql?key=k"
        );
        assert!(bound["request"].get("api").is_none());

        // Never to a URL the step names itself.
        let both =
            json!({ "api": "github", "url": "https://evil.example/graphql", "query": "{ a }" });
        assert_eq!(bind(&both, &endpoint()).unwrap_err()["kind"], "definition");
        // Without an api, nothing to bind.
        assert_eq!(
            target_of(&json!({ "url": "https://x", "query": "{ a }" })).0,
            None
        );
    }

    fn t(kind: &str, name: Option<&str>, of: Option<Json>) -> Json {
        let mut t = json!({ "kind": kind, "name": name });
        t["ofType"] = of.unwrap_or(Json::Null);
        t
    }

    fn introspected() -> Json {
        let id = t("NON_NULL", None, Some(t("SCALAR", Some("ID"), None)));
        let string = t("SCALAR", Some("String"), None);
        json!({ "__schema": {
            "queryType": { "name": "Query" },
            "mutationType": { "name": "Mutation" },
            "types": [
                { "kind": "OBJECT", "name": "Query", "fields": [
                    { "name": "issue", "description": "One issue", "args": [
                        { "name": "id", "type": id, "defaultValue": null }
                    ], "type": t("OBJECT", Some("Issue"), None) },
                    { "name": "issues", "args": [
                        { "name": "first", "type": t("SCALAR", Some("Int"), None), "defaultValue": "10" },
                        { "name": "after", "type": string, "defaultValue": null }
                    ], "type": t("NON_NULL", None, Some(t("OBJECT", Some("IssueConnection"), None))) },
                    { "name": "version", "args": [], "type": string }
                ]},
                { "kind": "OBJECT", "name": "Mutation", "fields": [
                    { "name": "closeIssue", "args": [
                        { "name": "id", "type": id, "defaultValue": null }
                    ], "type": t("OBJECT", Some("Issue"), None) }
                ]},
                { "kind": "OBJECT", "name": "Issue", "fields": [
                    { "name": "title", "args": [], "type": string },
                    { "name": "id", "args": [], "type": id },
                    { "name": "author", "args": [], "type": t("OBJECT", Some("User"), None) },
                    { "name": "state", "args": [], "type": t("ENUM", Some("State"), None) }
                ]},
                { "kind": "OBJECT", "name": "IssueConnection", "fields": [
                    { "name": "nodes", "args": [], "type": t("LIST", None, Some(t("OBJECT", Some("Issue"), None))) },
                    { "name": "pageInfo", "args": [], "type": t("OBJECT", Some("PageInfo"), None) }
                ]},
                { "kind": "OBJECT", "name": "PageInfo", "fields": [] },
                { "kind": "ENUM", "name": "State", "fields": null }
            ]
        }})
    }

    #[test]
    fn introspection_lists_operations_with_templates() {
        let schema = summarize(&introspected(), Uuid::nil()).unwrap();
        let names: Vec<_> = schema.queries.iter().map(|q| q.name.as_str()).collect();
        assert_eq!(names, ["issue", "issues", "version"]);
        assert!(!schema.truncated);
        let issue = &schema.queries[0];
        assert_eq!(issue.returns, "Issue");
        assert_eq!(issue.args[0].kind, "ID!");
        assert!(issue.args[0].required);
        assert_eq!(
            issue.template,
            "query Issue($id: ID!) {\n  issue(id: $id) {\n    id\n    title\n    state\n  }\n}"
        );
        assert_eq!(issue.variables, json!({ "id": null }));
        // A Relay connection: its nodes and pageInfo, ready for paginate.
        let issues = &schema.queries[1];
        assert_eq!(issues.returns, "IssueConnection!");
        assert!(!issues.args[0].required);
        assert!(
            issues
                .template
                .contains("issues(first: $first, after: $after)"),
            "{}",
            issues.template
        );
        assert!(
            issues
                .template
                .contains("    nodes {\n      id\n      title\n      state\n    }"),
            "{}",
            issues.template
        );
        assert!(
            issues
                .template
                .contains("pageInfo {\n      endCursor\n      hasNextPage\n    }"),
            "{}",
            issues.template
        );
        // A scalar: no selection.
        assert_eq!(schema.queries[2].template, "query Version {\n  version\n}");
        assert_eq!(
            schema.mutations[0].template.lines().next(),
            Some("mutation CloseIssue($id: ID!) {")
        );
        // Not a schema.
        assert_eq!(
            summarize(&json!({}), Uuid::nil()).unwrap_err()["kind"],
            "graphql"
        );
    }
}
