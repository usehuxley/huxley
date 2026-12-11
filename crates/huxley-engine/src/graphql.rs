//! The `graphql.request` step: a GraphQL query or mutation, sent as JSON
//! through the `http.request` machinery (egress policy, size limits, error
//! kinds), with the response's `errors` failing the step.

use huxley_hwf::GraphqlRequest;
use serde_json::{Value as Json, json};

use crate::egress::Egress;
use crate::walk::error;

/// What GraphQL servers answer with, newest first (GraphQL over HTTP).
const ACCEPT: &str = "application/graphql-response+json, application/json;q=0.9";

/// Longest list of errors kept in a failure, for diagnosis.
const MAX_ERRORS: usize = 20;

/// Sends the request. `Ok` holds `{data, errors, extensions, status,
/// headers}`; `Err` a step error: `graphql` (with `errors` and `status`)
/// when the response has errors, else as `http.request` fails.
pub(crate) async fn request(egress: &Egress, input: &Json) -> Result<Json, Json> {
    let spec: GraphqlRequest = serde_json::from_value(input.clone())
        .map_err(|e| error("definition", format!("invalid request: {e}")))?;
    let http = http_request(spec.clone())?;
    let response = crate::http::request(egress, &http).await?;
    interpret(&response, spec.allow_errors)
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
}
