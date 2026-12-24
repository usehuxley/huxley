//! `mcp.call` steps and tool lists against a tiny MCP server on localhost
//! (ADR-137).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json as AxumJson;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun, ToolsFetch};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::mcp::{McpAuth, document};
use huxley_integrations::store;
use serde_json::{Value as Json, json};
use uuid::Uuid;

/// What the server saw: each message's method, session and auth.
#[derive(Default)]
struct Server {
    seen: Vec<Json>,
    deleted: usize,
    /// Sessions it gave out and hasn't forgotten.
    live: std::collections::BTreeSet<String>,
    issued: usize,
}

type Shared = Arc<Mutex<Server>>;

const TOKEN: &str = "Bearer t-123";

fn rpc(id: &Json, result: &Json) -> Json {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn answer(message: &Json) -> Json {
    let id = &message["id"];
    match message["method"].as_str().unwrap_or_default() {
        "initialize" => rpc(
            id,
            &json!({
                "protocolVersion": message["params"]["protocolVersion"],
                "capabilities": { "tools": {}, "resources": {}, "prompts": {} },
                "serverInfo": { "name": "tiny", "version": "0.1" }
            }),
        ),
        "tools/list" if message["params"]["cursor"].is_null() => rpc(
            id,
            &json!({
                "tools": [{ "name": "echo", "description": "Echo it back",
                            "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] } }],
                "nextCursor": "p2"
            }),
        ),
        "tools/list" => rpc(
            id,
            &json!({ "tools": [{ "name": "fail", "inputSchema": { "type": "object" } }] }),
        ),
        "resources/list" => rpc(
            id,
            &json!({ "resources": [{ "uri": "docs://readme", "name": "readme", "mimeType": "text/markdown" }] }),
        ),
        "resources/templates/list" => rpc(
            id,
            &json!({ "resourceTemplates": [{ "uriTemplate": "docs://guides/{name}", "name": "guide" }] }),
        ),
        "resources/read" => rpc(
            id,
            &json!({ "contents": [
                { "uri": message["params"]["uri"], "mimeType": "text/plain",
                  "text": format!("contents of {}", message["params"]["uri"].as_str().unwrap_or_default()) },
                { "uri": "docs://logo", "mimeType": "image/png", "blob": "AAAA" }
            ] }),
        ),
        "prompts/list" => rpc(
            id,
            &json!({ "prompts": [{ "name": "triage", "description": "Triage a ticket",
                                   "arguments": [{ "name": "subject", "required": true }] }] }),
        ),
        "prompts/get" => {
            let args = &message["params"]["arguments"];
            rpc(
                id,
                &json!({ "description": "Triage a ticket", "messages": [
                    { "role": "user", "content": { "type": "text",
                      "text": format!("Triage: {} (count {})", args["subject"].as_str().unwrap_or_default(),
                                      args["count"].as_str().unwrap_or("none")) } }
                ] }),
            )
        }
        "tools/call" => {
            let args = &message["params"]["arguments"];
            match message["params"]["name"].as_str().unwrap_or_default() {
                "echo" => rpc(
                    id,
                    &json!({
                        "content": [{ "type": "text", "text": format!("you said {}", args["text"].as_str().unwrap_or_default()) }],
                        "structuredContent": { "echoed": args["text"] }
                    }),
                ),
                "fail" => rpc(
                    id,
                    &json!({ "content": [{ "type": "text", "text": "it broke" }], "isError": true }),
                ),
                _ => {
                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "Unknown tool" } })
                }
            }
        }
        _ => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } })
        }
    }
}

/// `/mcp` answers with JSON, `/sse` with an event stream (a notification
/// first). Both want the bearer token and, after initializing, the session.
fn handle(server: &Shared, headers: &HeaderMap, body: &Bytes, stream: bool) -> Response {
    let message: Json = serde_json::from_slice(body).unwrap_or(Json::Null);
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let session = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let method = message["method"].as_str().unwrap_or_default().to_owned();
    server.lock().unwrap().seen.push(json!({
        "method": method,
        "session": session,
        "version": headers.get("mcp-protocol-version").and_then(|v| v.to_str().ok()),
    }));
    if auth != TOKEN {
        return (StatusCode::UNAUTHORIZED, "sign in").into_response();
    }
    if method != "initialize" {
        match session.as_deref() {
            None => return (StatusCode::BAD_REQUEST, "no session").into_response(),
            Some(id) if !server.lock().unwrap().live.contains(id) => {
                return (StatusCode::NOT_FOUND, "no such session").into_response();
            }
            Some(_) => {}
        }
    }
    if message.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let reply = answer(&message);
    let mut response = if stream {
        let body = format!(
            "event: message\ndata: {}\n\nevent: message\ndata: {}\n\n",
            json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": { "progress": 1 } }),
            reply
        );
        ([("content-type", "text/event-stream")], body).into_response()
    } else {
        AxumJson(reply).into_response()
    };
    if method == "initialize" {
        let mut s = server.lock().unwrap();
        s.issued += 1;
        let id = format!("session-{}", s.issued);
        s.live.insert(id.clone());
        response
            .headers_mut()
            .insert("mcp-session-id", id.parse().unwrap());
    }
    response
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    crypto: Crypto,
    msp: Uuid,
    client: Uuid,
    server: Shared,
    port: u16,
}

async fn org(pools: &TestPools, parent: Uuid, kind: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, $3::org_kind, $4, '')",
    )
    .bind(id)
    .bind(parent)
    .bind(kind)
    .bind(unique("org"))
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

async fn harness() -> Option<Harness> {
    let db = isolated("mcp_steps").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let msp = org(&pools, root, "provider").await;
    let client = org(&pools, msp, "client").await;

    let server: Shared = Arc::default();
    let (a, b) = (server.clone(), server.clone());
    let deleted = server.clone();
    let app = axum::Router::new()
        .route(
            "/mcp",
            post(move |h: HeaderMap, body: Bytes| {
                let s = a.clone();
                async move { handle(&s, &h, &body, false) }
            })
            .delete(move |h: HeaderMap| {
                let d = deleted.clone();
                async move {
                    let mut d = d.lock().unwrap();
                    d.deleted += 1;
                    if let Some(id) = h.get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                        d.live.remove(id);
                    }
                    StatusCode::NO_CONTENT
                }
            }),
        )
        .route(
            "/sse",
            post(move |h: HeaderMap, body: Bytes| {
                let s = b.clone();
                async move { handle(&s, &h, &body, true) }
            }),
        )
        .with_state(());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto.clone(), &config);
    Some(Harness {
        _db: db,
        pools,
        engine,
        crypto,
        msp,
        client,
        server,
        port,
    })
}

#[derive(Debug, sqlx::FromRow)]
struct RunRow {
    status: RunStatus,
    outputs: Option<Json>,
    #[allow(dead_code)]
    error: Option<Json>,
}

impl Harness {
    /// Registers an MCP server at `path` with a bearer-token connection
    /// (keyed `main`; `locked`'s is `locked`, as both are in one org).
    async fn add_server(&self, key: &str, path: &str, token: &str) -> Uuid {
        let ctx = RequestContext::system(Via::System);
        let doc = document(
            &format!("http://localhost:{}{path}", self.port),
            "Tiny",
            None,
            &McpAuth::Bearer,
        );
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.msp, Some(key), &doc.to_string())
            .await
            .unwrap();
        let input = ConnectionInput {
            name: "Main".into(),
            key: Some(if key == "locked" { "locked" } else { "main" }.into()),
            auth_scheme: Some("token".into()),
            secrets: [("token".to_owned(), token.to_owned())].into(),
            shared: true,
            ..ConnectionInput::default()
        };
        connections::create(
            &mut tx,
            &self.crypto,
            &ctx,
            self.msp,
            integration.summary.id,
            &input,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        integration.summary.id
    }

    async fn run(&self, org: Uuid, steps: &str) -> (Uuid, RunRow) {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{steps}"
        );
        let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: None,
                    version: None,
                    document: Some(document),
                    trigger_type: "manual".into(),
                    trigger: json!({ "word": "hello" }),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.engine.drain("test", 50).await.unwrap();
            let run: RunRow =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if run.status.is_finished() {
                return (id, run);
            }
            assert!(Instant::now() < deadline, "run didn't finish: {run:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn step_error(&self, run: Uuid, key: &str) -> Json {
        sqlx::query_scalar(
            "SELECT error FROM step_runs WHERE run_id = $1 AND step_key = $2 ORDER BY attempt DESC LIMIT 1",
        )
        .bind(run)
        .bind(key)
        .fetch_one(&self.pools.owner)
        .await
        .unwrap()
    }

    fn seen(&self) -> Vec<Json> {
        std::mem::take(&mut self.server.lock().unwrap().seen)
    }
}

fn methods(seen: &[Json]) -> Vec<String> {
    seen.iter()
        .filter_map(|m| m["method"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn sessions_are_reused_but_never_across_organizations() {
    let Some(h) = harness().await else { return };
    h.add_server("tiny", "/mcp", "t-123").await;
    let step = "    - { id: say, type: mcp.call, server: tiny, tool: echo, with: { text: hi } }\n";
    let (_, run) = h.run(h.client, step).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        methods(&h.seen()),
        ["initialize", "notifications/initialized", "tools/call"]
    );
    // The next call for the same organization and connection reuses it.
    let (_, run) = h.run(h.client, step).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let seen = h.seen();
    assert_eq!(methods(&seen), ["tools/call"]);
    assert_eq!(seen[0]["session"], "session-1");
    // The connection is shared, but another organization gets its own session.
    let (_, run) = h.run(h.msp, step).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        methods(&h.seen()),
        ["initialize", "notifications/initialized", "tools/call"]
    );
    // Tool lists use the same sessions.
    h.engine
        .mcp_tools(h.client, "tiny", None, ToolsFetch::Always)
        .await
        .unwrap()
        .unwrap();
    let seen = h.seen();
    assert_eq!(
        methods(&seen),
        [
            "tools/list",
            "tools/list",
            "resources/list",
            "resources/templates/list",
            "prompts/list"
        ]
    );
    assert_eq!(seen[0]["session"], "session-1");
    assert_eq!(h.server.lock().unwrap().deleted, 0);
}

#[tokio::test]
async fn a_forgotten_session_is_opened_again() {
    let Some(h) = harness().await else { return };
    h.add_server("tiny", "/mcp", "t-123").await;
    let step = "    - { id: say, type: mcp.call, server: tiny, tool: echo, with: { text: hi } }\n  outputs:\n    text: \"{{ steps.say.output.text }}\"\n";
    h.run(h.client, step).await;
    h.seen();
    // The server restarts, say: it no longer knows the session.
    h.server.lock().unwrap().live.clear();
    let (_, run) = h.run(h.client, step).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap()["text"], "you said hi");
    let seen = h.seen();
    assert_eq!(
        methods(&seen),
        [
            "tools/call",
            "initialize",
            "notifications/initialized",
            "tools/call"
        ]
    );
    assert_eq!(seen[0]["session"], "session-1");
    assert_eq!(seen[3]["session"], "session-2");
}

#[tokio::test]
async fn a_tool_call_runs_a_whole_session() {
    let Some(h) = harness().await else { return };
    h.add_server("tiny", "/mcp", "t-123").await;
    let (_, run) = h
        .run(
            h.client,
            r#"    - id: say
      type: mcp.call
      server: tiny
      tool: echo
      with: { text: "{{ trigger.word }}" }
  outputs:
    text: "{{ steps.say.output.text }}"
    echoed: "{{ steps.say.output.structured.echoed }}"
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap(),
        json!({ "text": "you said hello", "echoed": "hello" })
    );
    let seen = h.seen();
    let methods: Vec<&str> = seen.iter().filter_map(|m| m["method"].as_str()).collect();
    assert_eq!(
        methods,
        ["initialize", "notifications/initialized", "tools/call"]
    );
    assert_eq!(seen[0]["session"], Json::Null);
    assert_eq!(seen[2]["session"], "session-1");
    assert_eq!(seen[2]["version"], "2025-06-18");
    // Kept open for the next call (ADR-141).
    assert_eq!(h.server.lock().unwrap().deleted, 0);
}

#[tokio::test]
async fn event_streams_are_read_too() {
    let Some(h) = harness().await else { return };
    h.add_server("streamed", "/sse", "t-123").await;
    let (_, run) = h
        .run(
            h.msp,
            "    - { id: say, type: mcp.call, server: streamed, connection: main, tool: echo, with: { text: hi } }\n  outputs:\n    text: \"{{ steps.say.output.text }}\"\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap()["text"], "you said hi");
}

#[tokio::test]
async fn failures_have_kinds() {
    let Some(h) = harness().await else { return };
    h.add_server("tiny", "/mcp", "t-123").await;
    h.add_server("locked", "/mcp", "wrong").await;

    // isError fails the step (kind tool); continue_on_error keeps going.
    let (id, run) = h
        .run(
            h.msp,
            "    - { id: broken, type: mcp.call, server: tiny, tool: fail, continue_on_error: true }\n    - { id: unknown, type: mcp.call, server: tiny, tool: nope }\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let broken = h.step_error(id, "broken").await;
    assert_eq!(broken["kind"], "tool");
    assert_eq!(broken["text"], "it broke");
    let unknown = h.step_error(id, "unknown").await;
    assert_eq!(unknown["kind"], "mcp");
    assert_eq!(unknown["code"], -32602);

    // A refused token is an HTTP failure with its status.
    let (id, run) = h
        .run(
            h.msp,
            "    - { id: call, type: mcp.call, server: locked, tool: echo }\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Failed);
    let refused = h.step_error(id, "call").await;
    assert_eq!(refused["kind"], "http");
    assert_eq!(refused["status"], 401);

    // No such server here or above.
    let (id, _) = h
        .run(
            h.msp,
            "    - { id: call, type: mcp.call, server: nowhere, tool: echo }\n",
        )
        .await;
    assert_eq!(h.step_error(id, "call").await["kind"], "definition");
}

#[tokio::test]
async fn the_egress_policy_applies() {
    let Some(h) = harness().await else { return };
    // 127.0.0.1 isn't on the private list (only localhost is).
    let ctx = RequestContext::system(Via::System);
    let doc = document(
        &format!("http://127.0.0.1:{}/mcp", h.port),
        "Direct",
        None,
        &McpAuth::None,
    );
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let integration = store::create(&mut tx, &ctx, h.msp, Some("direct"), &doc.to_string())
        .await
        .unwrap();
    let input = ConnectionInput {
        name: "Open".into(),
        ..ConnectionInput::default()
    };
    connections::create(
        &mut tx,
        &h.crypto,
        &ctx,
        h.msp,
        integration.summary.id,
        &input,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (id, run) = h
        .run(
            h.msp,
            "    - { id: call, type: mcp.call, server: direct, tool: echo }\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(h.step_error(id, "call").await["kind"], "egress");
    assert_eq!(h.seen().len(), 0);
}

#[tokio::test]
async fn tool_lists_follow_cursors_and_are_cached() {
    let Some(h) = harness().await else { return };
    h.add_server("tiny", "/mcp", "t-123").await;
    let first = h
        .engine
        .mcp_tools(h.client, "tiny", None, ToolsFetch::IfMissing)
        .await
        .unwrap()
        .unwrap();
    let names: Vec<&str> = first
        .tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(names, ["echo", "fail"]);
    assert_eq!(first.connection_key, "main");
    assert_eq!(first.server_info["name"], "tiny");
    assert_eq!(first.tools[0]["inputSchema"]["required"], json!(["text"]));
    h.seen();

    // Cached: the server isn't asked again unless refreshed.
    let cached = h
        .engine
        .mcp_tools(h.client, "tiny", Some("main"), ToolsFetch::IfMissing)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cached.tools.len(), 2);
    assert_eq!(h.seen().len(), 0);
    h.engine
        .mcp_tools(h.client, "tiny", None, ToolsFetch::Always)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(h.seen().len(), 0);

    let missing = h
        .engine
        .mcp_tools(h.client, "tiny", Some("other"), ToolsFetch::IfMissing)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(missing["kind"], "connection");
}

#[tokio::test]
async fn resources_are_read_and_prompts_got() {
    let Some(h) = harness().await else { return };
    h.add_server("tiny", "/mcp", "t-123").await;
    let (_, run) = h
        .run(
            h.client,
            r#"    - id: readme
      type: mcp.call
      server: tiny
      resource: "docs://guides/{{ trigger.word }}"
    - id: triage
      type: mcp.call
      server: tiny
      prompt: triage
      with: { subject: "{{ trigger.word }}", count: 3 }
  outputs:
    text: "{{ steps.readme.output.text }}"
    second: "{{ steps.readme.output.contents[1].mimeType }}"
    prompt: "{{ steps.triage.output.text }}"
    about: "{{ steps.triage.output.description }}"
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap(),
        json!({
            "text": "contents of docs://guides/hello",
            "second": "image/png",
            "prompt": "Triage: hello (count 3)",
            "about": "Triage a ticket"
        })
    );
}

#[tokio::test]
async fn listing_includes_resources_and_prompts() {
    let Some(h) = harness().await else { return };
    h.add_server("tiny", "/mcp", "t-123").await;
    let listed = h
        .engine
        .mcp_tools(h.client, "tiny", None, ToolsFetch::Always)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(listed.resources[0]["uri"], "docs://readme");
    assert_eq!(
        listed.resource_templates[0]["uriTemplate"],
        "docs://guides/{name}"
    );
    assert_eq!(listed.prompts[0]["arguments"][0]["name"], "subject");
    // Kept with the tools.
    let cached = h
        .engine
        .mcp_tools(h.client, "tiny", None, ToolsFetch::Never)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cached.prompts, listed.prompts);
    assert_eq!(cached.resources, listed.resources);
}
