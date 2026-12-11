//! The MCP server over HTTP: an MCP client builds, tests and saves a
//! workflow draft with an API token, against a real PostgreSQL.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "mcp api passphrase";

fn crypto(pools: &TestPools) -> Crypto {
    Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring())
}

struct Setup {
    pools: TestPools,
    app: axum::Router,
    org: Uuid,
    owner: String,
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto(&pools),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState::new(pools.app.clone(), auth, crypto(&pools), config);
    let app = router(state);
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("Pk"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let owner = login(&app, &user(&pools, true).await).await;
    Some(Setup {
        pools,
        app,
        org,
        owner,
    })
}

async fn user(pools: &TestPools, owner: bool) -> String {
    user_with_id(pools, owner).await.1
}

async fn user_with_id(pools: &TestPools, owner: bool) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("pk").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Pack User", PASSWORD)
        .await
        .unwrap();
    if owner {
        huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    (u.id, email)
}

async fn login(app: &axum::Router, email: &str) -> String {
    huxley_testkit::sign_in(app, email, PASSWORD).await
}

impl Setup {
    async fn call(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", cookie);
        let req = match body {
            Some(b) => req
                .header("content-type", "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

impl Setup {
    async fn token(&self, scopes: &[&str]) -> String {
        let (status, created) = self
            .call(
                &self.owner,
                "POST",
                "/api/v1/auth/tokens",
                Some(json!({ "name": "mcp", "scopes": scopes, "expiresInDays": 1 })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        created["tokenSecret"].as_str().unwrap().to_owned()
    }

    async fn mcp(
        &self,
        token: Option<&str>,
        message: Value,
    ) -> (StatusCode, http::HeaderMap, Value) {
        let mut req = Request::post("/mcp")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream");
        if let Some(token) = token {
            req = req.header("authorization", format!("Bearer {token}"));
        }
        let res = self
            .app
            .clone()
            .oneshot(req.body(Body::from(message.to_string())).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Calls a tool; returns its result.
    async fn tool(&self, token: &str, name: &str, arguments: Value) -> Value {
        let (status, _, reply) = self
            .mcp(
                Some(token),
                json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                                       "params": { "name": name, "arguments": arguments } }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        reply["result"].clone()
    }
}

const WORKFLOW: &str = r#"
apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: mcp-greeter, name: MCP greeter }
spec:
  inputs: { type: object, properties: { name: { type: string } } }
  steps:
    - id: lookup
      type: http.request
      with: { method: GET, url: "https://directory.invalid/users" }
    - { id: greet, type: transform, output: "Hi {{ inputs.name }} ({{ steps.lookup.output.body.count }} users)" }
  outputs: { greeting: "{{ steps.greet.output }}" }
"#;

#[tokio::test]
async fn an_mcp_client_discovers_validates_and_tests_a_workflow() {
    let Some(s) = setup().await else { return };
    let token = s.token(&["*"]).await;

    let (status, _, init) = s
        .mcp(Some(&token), json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } }))
        .await;
    assert_eq!(status, StatusCode::OK, "{init}");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    let (status, _, _) = s
        .mcp(
            Some(&token),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (_, _, listed) = s
        .mcp(
            Some(&token),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"create_workflow_draft") && names.contains(&"test_workflow_document"),
        "{names:?}"
    );
    let (_, _, schema) = s
        .mcp(Some(&token), json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": { "uri": "huxley://schemas/hwf/v1.json" } }))
        .await;
    assert!(
        schema["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("dataset.query")
    );

    // Validate: a broken document's problems, then the good one's none.
    let broken = s
        .tool(
            &token,
            "validate_workflow",
            json!({ "document": WORKFLOW.replace("steps.lookup", "steps.nope") }),
        )
        .await;
    assert!(
        broken["structuredContent"]["diagnostics"]
            .to_string()
            .contains("nope"),
        "{broken}"
    );
    let ok = s
        .tool(&token, "validate_workflow", json!({ "document": WORKFLOW }))
        .await;
    assert_eq!(ok["structuredContent"]["diagnostics"], json!([]), "{ok}");

    // Test it without saving, mocking the step that would reach a real system.
    let started = s
        .tool(
            &token,
            "test_workflow_document",
            json!({
            "org_id": s.org, "document": WORKFLOW, "inputs": { "name": "Ada" },
            "mocks": { "lookup": { "status": 200, "body": { "count": 3 } } } }),
        )
        .await;
    assert_eq!(started["isError"], false, "{started}");
    let run_id = started["structuredContent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let crypto =
        huxley_crypto::Crypto::new(s.pools.app.clone(), huxley_crypto::testing::key_ring());
    let engine = huxley_engine::Engine::new(s.pools.app.clone(), crypto);
    let mut run = Value::Null;
    for _ in 0..100 {
        engine.drain("mcp-test", 50).await.unwrap();
        run = s.tool(&token, "get_run", json!({ "id": run_id })).await["structuredContent"].clone();
        if run["status"] == "succeeded" || run["status"] == "failed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["outputs"]["greeting"], "Hi Ada (3 users)");
}

#[tokio::test]
async fn an_mcp_client_saves_drafts_audited_as_mcp() {
    let Some(s) = setup().await else { return };
    let token = s.token(&["*"]).await;
    // Save it as a draft; a person publishes it.
    let created = s
        .tool(
            &token,
            "create_workflow_draft",
            json!({ "org_id": s.org, "document": WORKFLOW }),
        )
        .await;
    assert_eq!(created["isError"], false, "{created}");
    let workflow = created["structuredContent"].clone();
    assert_eq!(workflow["currentVersion"], Value::Null);
    let id = workflow["id"].as_str().unwrap();
    let updated = s
        .tool(
            &token,
            "update_workflow_draft",
            json!({ "id": id, "document": WORKFLOW.replace("Hi ", "Hello ") }),
        )
        .await;
    assert_eq!(updated["isError"], false, "{updated}");
    assert!(
        updated["structuredContent"]["draft"]
            .to_string()
            .contains("Hello")
    );

    // Audited as done through MCP.
    let via: String = sqlx::query_scalar(
        "SELECT via FROM audit_events WHERE action = 'workflow.created' AND target_id = $1",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(via, "mcp");
}

#[tokio::test]
async fn mcp_calls_get_the_users_own_permissions() {
    let Some(s) = setup().await else { return };
    // No token: 401, saying how to authenticate.
    let (status, headers, _) = s
        .mcp(
            None,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(headers.contains_key("www-authenticate"));
    // A token scoped to reading workflows can't create one.
    let token = s.token(&["workflow:read", "org:read"]).await;
    let refused = s
        .tool(
            &token,
            "create_workflow_draft",
            json!({ "org_id": s.org, "document": WORKFLOW }),
        )
        .await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("403"),
        "{refused}"
    );
    // Unknown tools and methods are JSON-RPC errors.
    let (_, _, unknown) = s
        .mcp(Some(&token), json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "publish_workflow" } }))
        .await;
    assert_eq!(unknown["error"]["code"], -32602);
    let (_, _, nope) = s
        .mcp(
            Some(&token),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "sampling/createMessage" }),
        )
        .await;
    assert_eq!(nope["error"]["code"], -32601);
}

async fn publish(s: &Setup, key: &str, triggers: Value) -> String {
    let document = json!({
        "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
        "metadata": { "key": key, "name": format!("Greet {key}"), "description": "Greets someone." },
        "spec": {
            "triggers": triggers,
            "inputs": { "type": "object", "required": ["name"], "properties": { "name": { "type": "string" } } },
            "steps": [{ "id": "greet", "type": "transform", "output": "Hello {{ inputs.name }}" }],
            "outputs": { "greeting": "{{ steps.greet.output }}" }
        }
    });
    let (status, created) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/workflows",
            Some(json!({ "orgId": s.org, "document": document })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();
    let (status, published) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/workflows/{id}/publish"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    id
}

#[tokio::test]
async fn published_workflows_with_an_mcp_tool_trigger_are_tools() {
    let Some(s) = setup().await else { return };
    let key = format!("greeter-{}", &Uuid::now_v7().simple().to_string()[24..]);
    publish(
        &s,
        &key,
        json!([{ "type": "mcp_tool", "description": "Says hello to someone by name." }]),
    )
    .await;
    let quiet = format!("quiet-{}", &Uuid::now_v7().simple().to_string()[24..]);
    publish(&s, &quiet, json!([{ "type": "manual" }])).await;
    let token = s.token(&["*"]).await;

    let (_, _, listed) = s
        .mcp(
            Some(&token),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    let name = format!("run_{}", key.replace('-', "_"));
    let tool = tools
        .iter()
        .find(|t| t["name"] == name.as_str())
        .unwrap_or_else(|| panic!("{listed}"));
    assert!(
        tool["description"]
            .as_str()
            .unwrap()
            .starts_with("Says hello")
    );
    assert_eq!(tool["inputSchema"]["required"], json!(["name"]));
    assert!(
        !listed.to_string().contains(&quiet.replace('-', "_")),
        "no mcp_tool trigger, no tool"
    );

    // Calling it runs the published workflow (a worker runs alongside).
    let crypto =
        huxley_crypto::Crypto::new(s.pools.app.clone(), huxley_crypto::testing::key_ring());
    let engine = huxley_engine::Engine::new(s.pools.app.clone(), crypto);
    let worker = tokio::spawn(async move {
        loop {
            let _ = engine.drain("mcp-worker", 50).await;
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
    let result = s.tool(&token, &name, json!({ "name": "Ada" })).await;
    worker.abort();
    assert_eq!(result["isError"], false, "{result}");
    assert_eq!(
        result["structuredContent"]["status"], "succeeded",
        "{result}"
    );
    assert_eq!(
        result["structuredContent"]["outputs"]["greeting"],
        "Hello Ada"
    );

    // Someone who may not run workflows doesn't get them as tools.
    let reader = s.token(&["workflow:read", "org:read"]).await;
    let (_, _, limited) = s
        .mcp(
            Some(&reader),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .await;
    assert!(!limited.to_string().contains(&name), "{limited}");
}

/// A tool's structured result, asserting it succeeded.
async fn ok(s: &Setup, token: &str, name: &str, arguments: Value) -> Value {
    let result = s.tool(token, name, arguments).await;
    assert_eq!(result["isError"], false, "{name}: {result}");
    result["structuredContent"].clone()
}

/// A tool's error text, asserting it failed.
async fn refused(s: &Setup, token: &str, name: &str, arguments: Value) -> String {
    let result = s.tool(token, name, arguments).await;
    assert_eq!(result["isError"], true, "{name}: {result}");
    result["content"][0]["text"].as_str().unwrap().to_owned()
}

const PARAMETERS: &str =
    r#"{ "type": "object", "required": ["upn"], "properties": { "upn": { "type": "string" } } }"#;

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn an_mcp_client_builds_drafts_in_an_engine_project() {
    let Some(s) = setup().await else { return };
    let token = s.token(&["*"]).await;

    // A project, its key made from its name.
    let project = ok(
        &s,
        &token,
        "create_engine_project",
        json!({ "org_id": s.org, "name": "New starters" }),
    )
    .await;
    assert_eq!(project["key"], "new-starters", "{project}");
    let pid = project["id"].as_str().unwrap().to_owned();
    let listed = ok(
        &s,
        &token,
        "list_engine_projects",
        json!({ "org_id": s.org }),
    )
    .await;
    assert!(listed["items"].to_string().contains(&pid), "{listed}");
    let changed = ok(
        &s,
        &token,
        "update_engine_project",
        json!({ "id": pid, "description": "Onboarding automation" }),
    )
    .await;
    assert_eq!(changed["description"], "Onboarding automation");
    assert_eq!(changed["name"], "New starters");

    // Each kind is made as a draft in the project.
    let workflow = ok(
        &s,
        &token,
        "create_workflow_draft",
        json!({ "org_id": s.org, "document": WORKFLOW, "project_id": pid }),
    )
    .await;
    assert_eq!(workflow["projectId"], pid.as_str(), "{workflow}");
    let parameters: Value = serde_json::from_str(PARAMETERS).unwrap();
    let script = ok(
        &s,
        &token,
        "create_script_draft",
        json!({ "org_id": s.org, "key": "make-mailbox", "name": "Make mailbox", "language": "python",
                "source": "print('hi')", "parameters": parameters, "project_id": pid }),
    )
    .await;
    assert_eq!(script["projectId"], pid.as_str(), "{script}");
    assert_eq!(
        script["currentVersion"],
        Value::Null,
        "a draft, not published"
    );
    let script_id = script["id"].as_str().unwrap().to_owned();
    let script = ok(
        &s,
        &token,
        "update_script_draft",
        json!({ "id": script_id, "source": "print('hello')" }),
    )
    .await;
    assert_eq!(script["draft"]["source"], "print('hello')");
    assert_eq!(
        script["draft"]["parameters"], parameters,
        "left out: the parameters stay"
    );
    assert_eq!(
        ok(&s, &token, "get_script", json!({ "id": script_id })).await["draft"]["source"],
        "print('hello')"
    );

    let snippet = ok(
        &s,
        &token,
        "create_snippet_draft",
        json!({ "org_id": s.org, "key": "welcome", "name": "Welcome", "format": "markdown",
                "content": "Hi {{ name }}", "project_id": pid }),
    )
    .await;
    assert_eq!(snippet["projectId"], pid.as_str(), "{snippet}");
    let snippet_id = snippet["id"].as_str().unwrap().to_owned();
    ok(
        &s,
        &token,
        "update_snippet_draft",
        json!({ "id": snippet_id, "content": "Welcome, {{ name }}" }),
    )
    .await;
    let snippet = ok(&s, &token, "get_snippet", json!({ "id": snippet_id })).await;
    assert_eq!(snippet["draft"], "Welcome, {{ name }}", "{snippet}");
    assert_eq!(snippet["currentVersion"], Value::Null);
    let snippets = ok(&s, &token, "list_snippets", json!({})).await;
    assert!(snippets.to_string().contains(&snippet_id));

    let schema = json!({ "type": "object", "required": ["email"],
        "properties": { "email": { "type": "string", "title": "Email" } } });
    let form = ok(
        &s,
        &token,
        "create_form_draft",
        json!({ "org_id": s.org, "key": "starter", "name": "New starter", "schema": schema,
                "ui": { "email": { "help": "Their work address" } }, "project_id": pid }),
    )
    .await;
    assert_eq!(form["projectId"], pid.as_str(), "{form}");
    let form_id = form["id"].as_str().unwrap().to_owned();
    let mut wider = schema.clone();
    wider["properties"]["manager"] = json!({ "type": "string", "title": "Manager" });
    let form = ok(
        &s,
        &token,
        "update_form_draft",
        json!({ "id": form_id, "schema": wider }),
    )
    .await;
    assert!(
        form["draftSchema"]["properties"]["manager"].is_object(),
        "{form}"
    );
    assert_eq!(
        form["draftUi"]["email"]["help"], "Their work address",
        "left out: the hints stay"
    );
    assert_eq!(form["currentVersion"], Value::Null);
    let got = ok(&s, &token, "get_form", json!({ "id": form_id })).await;
    assert!(got["draftSchema"]["properties"]["manager"].is_object());

    // A schema that doesn't fit comes back by field, readably.
    let bad = refused(
        &s,
        &token,
        "create_form_draft",
        json!({ "org_id": s.org, "key": "broken", "name": "Broken",
                "schema": { "type": "object", "properties": { "photo": { "type": "object" } } } }),
    )
    .await;
    assert!(
        bad.starts_with("422") && bad.contains("schema.properties.photo: fields are strings"),
        "{bad}"
    );
    let bad = refused(
        &s,
        &token,
        "update_form_draft",
        json!({ "id": form_id, "schema": { "type": "array" } }),
    )
    .await;
    assert!(bad.contains("schema.type:"), "{bad}");

    // Knowledge pages: made, not overwritten without a revision, and a
    // stale revision is a conflict that says where the page is.
    let page = ok(
        &s,
        &token,
        "write_project_page",
        json!({ "project_id": pid, "slug": "conventions", "title": "Conventions", "body": "# Keys\nkebab-case" }),
    )
    .await;
    let first = page["revision"].as_i64().unwrap();
    let exists = refused(
        &s,
        &token,
        "write_project_page",
        json!({ "project_id": pid, "slug": "conventions", "body": "overwritten" }),
    )
    .await;
    assert!(
        exists.contains("already exists") && exists.contains(&format!("revision {first}")),
        "{exists}"
    );
    let page = ok(
        &s,
        &token,
        "write_project_page",
        json!({ "project_id": pid, "slug": "conventions", "body": "# Keys\nkebab-case, always", "revision": first }),
    )
    .await;
    let second = page["revision"].as_i64().unwrap();
    assert!(second > first);
    assert_eq!(page["title"], "Conventions", "left out: the title stays");
    let stale = refused(
        &s,
        &token,
        "write_project_page",
        json!({ "project_id": pid, "slug": "conventions", "body": "lost", "revision": first }),
    )
    .await;
    assert!(
        stale.starts_with("409")
            && stale.contains(&format!("revision {second} now"))
            && stale.contains("Nothing was saved"),
        "{stale}"
    );
    let read = ok(
        &s,
        &token,
        "get_project_page",
        json!({ "project_id": pid, "slug": "conventions" }),
    )
    .await;
    assert_eq!(read["body"], "# Keys\nkebab-case, always");
    let pages = ok(
        &s,
        &token,
        "list_project_pages",
        json!({ "project_id": pid }),
    )
    .await;
    assert_eq!(pages["items"][0]["slug"], "conventions", "{pages}");

    // The project, with its items by kind and its pages.
    let got = ok(&s, &token, "get_engine_project", json!({ "id": pid })).await;
    for kind in ["workflows", "scripts", "snippets", "forms"] {
        assert_eq!(
            got["items"][kind].as_array().unwrap().len(),
            1,
            "{kind}: {got}"
        );
    }
    assert_eq!(got["pages"][0]["slug"], "conventions", "{got}");
    assert_eq!(got["pages"][0]["revision"], second);
    assert!(got["pages"][0].get("body").is_none(), "no bodies: {got}");

    // Items leave and rejoin; one not in the project isn't touched.
    ok(
        &s,
        &token,
        "remove_project_items",
        json!({ "project_id": pid, "kind": "script", "item_ids": [script_id] }),
    )
    .await;
    let got = ok(&s, &token, "get_engine_project", json!({ "id": pid })).await;
    assert_eq!(got["items"]["scripts"], json!([]), "{got}");
    let stray = refused(
        &s,
        &token,
        "remove_project_items",
        json!({ "project_id": pid, "kind": "script", "item_ids": [script_id] }),
    )
    .await;
    assert!(stray.contains("not scripts in this project"), "{stray}");
    ok(
        &s,
        &token,
        "add_project_items",
        json!({ "project_id": pid, "kind": "script", "item_ids": [script_id] }),
    )
    .await;
    let got = ok(&s, &token, "get_engine_project", json!({ "id": pid })).await;
    assert_eq!(got["items"]["scripts"][0]["id"], script_id.as_str());

    ok(
        &s,
        &token,
        "delete_project_page",
        json!({ "project_id": pid, "slug": "conventions" }),
    )
    .await;
    let pages = ok(
        &s,
        &token,
        "list_project_pages",
        json!({ "project_id": pid }),
    )
    .await;
    assert_eq!(pages["items"], json!([]));

    // Archived: hidden from the list unless asked for.
    ok(
        &s,
        &token,
        "update_engine_project",
        json!({ "id": pid, "archived": true }),
    )
    .await;
    let listed = ok(
        &s,
        &token,
        "list_engine_projects",
        json!({ "org_id": s.org }),
    )
    .await;
    assert!(!listed.to_string().contains(&pid), "{listed}");
    let listed = ok(
        &s,
        &token,
        "list_engine_projects",
        json!({ "org_id": s.org, "archived": true }),
    )
    .await;
    assert!(listed.to_string().contains(&pid), "{listed}");

    // Audited as done through MCP.
    let via: String = sqlx::query_scalar(
        "SELECT via FROM audit_events WHERE action = 'engine_project.created' AND target_id = $1",
    )
    .bind(Uuid::parse_str(&pid).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(via, "mcp");
}

#[tokio::test]
async fn engine_project_tools_get_the_users_own_permissions() {
    let Some(s) = setup().await else { return };
    let (status, project) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/engine-projects",
            Some(json!({ "orgId": s.org, "key": "perms", "name": "Perms" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let pid = project["id"].as_str().unwrap().to_owned();

    // Reading projects, and managing scripts, but not managing projects.
    let reader = s
        .token(&[
            "engine_project:read",
            "org:read",
            "script:read",
            "script:manage",
        ])
        .await;
    let got = ok(&s, &reader, "get_engine_project", json!({ "id": pid })).await;
    assert_eq!(got["key"], "perms");
    assert!(
        got["items"].get("scripts").is_some() && got["items"].get("forms").is_none(),
        "{got}"
    );
    for (name, arguments) in [
        (
            "create_engine_project",
            json!({ "org_id": s.org, "name": "Nope" }),
        ),
        (
            "update_engine_project",
            json!({ "id": pid, "name": "Renamed" }),
        ),
        (
            "write_project_page",
            json!({ "project_id": pid, "slug": "notes", "body": "x" }),
        ),
        (
            "create_script_draft",
            json!({ "org_id": s.org, "key": "in-project", "name": "In project", "language": "pwsh",
                    "source": "Write-Output 1", "project_id": pid }),
        ),
    ] {
        let text = refused(&s, &reader, name, arguments).await;
        assert!(text.starts_with("403"), "{name}: {text}");
    }
    // Nothing was made when the project was refused.
    let scripts = ok(&s, &reader, "list_scripts", json!({})).await;
    assert!(!scripts.to_string().contains("in-project"), "{scripts}");
    // Without the project, the script is made.
    ok(
        &s,
        &reader,
        "create_script_draft",
        json!({ "org_id": s.org, "key": "loose", "name": "Loose", "language": "pwsh", "source": "Write-Output 1" }),
    )
    .await;

    // Without engine_project:read, projects can't be read.
    let other = s.token(&["workflow:read", "org:read"]).await;
    let text = refused(&s, &other, "get_engine_project", json!({ "id": pid })).await;
    assert!(text.starts_with("403"), "{text}");
    let text = refused(
        &s,
        &other,
        "list_project_pages",
        json!({ "project_id": pid }),
    )
    .await;
    assert!(text.starts_with("403"), "{text}");
    // Without snippet:manage or form:manage, no drafts of them.
    for (name, arguments) in [
        (
            "create_snippet_draft",
            json!({ "org_id": s.org, "key": "s", "name": "S", "format": "text", "content": "x" }),
        ),
        (
            "create_form_draft",
            json!({ "org_id": s.org, "key": "f", "name": "F", "schema": { "type": "object", "properties": {} } }),
        ),
    ] {
        let text = refused(&s, &other, name, arguments).await;
        assert!(text.starts_with("403"), "{name}: {text}");
    }
}
