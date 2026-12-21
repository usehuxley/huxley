//! `integration.action` steps against a mock API on localhost.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json as AxumJson;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::store;
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

/// Requests the mock API saw: method, path, query, auth and body.
#[derive(Default)]
struct Api {
    seen: Vec<Json>,
}

type Shared = Arc<Mutex<Api>>;

fn auth(headers: &HeaderMap) -> String {
    headers
        .get("authorization")
        .or_else(|| headers.get("x-key"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

async fn list(
    State(api): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> AxumJson<Json> {
    api.lock().unwrap().seen.push(json!({
        "op": "list", "auth": auth(&headers), "query": query,
    }));
    AxumJson(json!([{ "id": 1, "subject": "Printer" }]))
}

/// Three items over two pages; `?to=elsewhere` points the next page at
/// another host.
async fn paged(Query(query): Query<HashMap<String, String>>, headers: HeaderMap) -> AxumJson<Json> {
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let port = host.rsplit(':').next().unwrap_or_default().to_owned();
    if query.get("page").map(String::as_str) == Some("2") {
        return AxumJson(json!({ "value": [{ "n": 3 }] }));
    }
    let next_host = if query.get("to").map(String::as_str) == Some("elsewhere") {
        "127.0.0.1"
    } else {
        "localhost"
    };
    AxumJson(json!({
        "value": [{ "n": 1 }, { "n": 2 }],
        "@odata.nextLink": format!("http://{next_host}:{port}/api/paged?page=2"),
    }))
}

async fn create(
    State(api): State<Shared>,
    headers: HeaderMap,
    AxumJson(body): AxumJson<Json>,
) -> (StatusCode, AxumJson<Json>) {
    api.lock().unwrap().seen.push(json!({
        "op": "create", "auth": auth(&headers), "body": body,
    }));
    (
        StatusCode::CREATED,
        AxumJson(json!({ "id": 42, "subject": body["subject"] })),
    )
}

async fn one(
    State(api): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> AxumJson<Json> {
    api.lock()
        .unwrap()
        .seen
        .push(json!({ "op": "one", "auth": auth(&headers), "id": id }));
    AxumJson(json!({ "id": id }))
}

async fn token() -> AxumJson<Json> {
    AxumJson(json!({ "access_token": "oauth-token", "expires_in": 3600 }))
}

/// A token endpoint per tenant (as Microsoft's): the token names it.
async fn tenant_token(Path(tenant): Path<String>) -> AxumJson<Json> {
    AxumJson(json!({ "access_token": format!("token-for-{tenant}"), "expires_in": 3600 }))
}

fn spec(port: u16, list_id: &str) -> String {
    format!(
        r#"
openapi: 3.0.3
info: {{ title: Tickets, version: "1" }}
servers: [{{ url: "http://localhost:{port}/api", variables: {{ tenant: {{ default: "" }} }} }}]
components:
  securitySchemes:
    key: {{ type: apiKey, in: header, name: X-Key }}
    app:
      type: oauth2
      flows:
        clientCredentials: {{ tokenUrl: "http://localhost:{port}/token", scopes: {{}} }}
    tenanted:
      type: oauth2
      flows:
        clientCredentials: {{ tokenUrl: "http://localhost:{port}/t/{{tenant}}/token", scopes: {{}} }}
paths:
  /paged:
    get:
      operationId: listPaged
      parameters: [ {{ name: to, in: query, schema: {{ type: string }} }} ]
      responses: {{ "200": {{ description: ok }} }}
  /tickets:
    get:
      operationId: {list_id}
      parameters: [ {{ name: status, in: query, schema: {{ type: string }} }} ]
      responses: {{ "200": {{ description: ok, content: {{ application/json: {{ schema: {{ type: array }} }} }} }} }}
    post:
      operationId: createTicket
      requestBody:
        required: true
        content:
          application/json:
            schema: {{ type: object, required: [subject], properties: {{ subject: {{ type: string }} }} }}
      responses: {{ "201": {{ description: made }} }}
  /tickets/{{id}}:
    get:
      operationId: getTicket
      parameters: [ {{ name: id, in: path, required: true, schema: {{ type: string }} }} ]
      responses: {{ "200": {{ description: ok }} }}
"#
    )
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    crypto: Crypto,
    msp: Uuid,
    client: Uuid,
    integration: Uuid,
    port: u16,
    api: Shared,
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
    let db = isolated("actions").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let msp = org(&pools, root, "provider").await;
    let client = org(&pools, msp, "client").await;

    let api: Shared = Arc::default();
    let app = axum::Router::new()
        .route("/api/tickets", get(list).post(create))
        .route("/api/tickets/{id}", get(one))
        .route("/api/paged", get(paged))
        .route("/token", post(token))
        .route("/t/{tenant}/token", post(tenant_token))
        .with_state(api.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let integration = store::create(
        &mut tx,
        &ctx,
        msp,
        Some("tickets"),
        &spec(port, "listTickets"),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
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
        integration: integration.summary.id,
        port,
        api,
    })
}

#[derive(Debug, sqlx::FromRow)]
struct RunRow {
    status: RunStatus,
    outputs: Option<Json>,
    // Shown when an assertion about the run fails.
    #[allow(dead_code)]
    error: Option<Json>,
}

impl Harness {
    async fn connect(&self, org: Uuid, key: &str, scheme: &str, secret: &str, shared: bool) {
        let (settings, secrets) = if scheme == "app" {
            (
                json!({ "client_id": "huxley" }),
                [("client_secret".to_owned(), secret.to_owned())],
            )
        } else {
            (json!({}), [("key".to_owned(), secret.to_owned())])
        };
        let input = ConnectionInput {
            name: key.into(),
            key: Some(key.into()),
            auth_scheme: Some(scheme.into()),
            settings: match settings {
                Json::Object(map) => map,
                _ => Map::new(),
            },
            secrets: secrets.into(),
            shared,
            ..ConnectionInput::default()
        };
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        connections::create(&mut tx, &self.crypto, &ctx, org, self.integration, &input)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    async fn start(&self, org: Uuid, steps: &str) -> Uuid {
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
                    trigger: json!({}),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }

    async fn finish(&self, id: Uuid) -> RunRow {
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
                return run;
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
        std::mem::take(&mut self.api.lock().unwrap().seen)
    }
}

#[tokio::test]
async fn actions_build_authenticated_requests() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k-123", false).await;
    let id = h
        .start(
            h.msp,
            r#"    - { id: open, type: integration.action, action: tickets/listTickets, with: { status: open } }
    - id: made
      type: integration.action
      action: tickets/createTicket
      with: { body: { subject: "{{ steps.open.output[0].subject }} jam" } }
    - { id: one, type: integration.action, action: tickets/getTicket, with: { id: "a b/c" } }
  outputs:
    made: "{{ steps.made.output.id }}"
    one: "{{ steps.one.output.id }}"
"#,
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap(), json!({ "made": 42, "one": "a b/c" }));
    let seen = h.seen();
    assert_eq!(seen[0]["auth"], "k-123");
    assert_eq!(seen[0]["query"], json!({ "status": "open" }));
    assert_eq!(seen[1]["body"], json!({ "subject": "Printer jam" }));
    assert_eq!(seen[2]["id"], "a b/c", "path parameters are encoded");
    // The connection notes that it was used (for the integrations list).
    let (used,): (Option<time::OffsetDateTime>,) =
        sqlx::query_as("SELECT last_used_at FROM connections WHERE org_id = $1 AND key = 'main'")
            .bind(h.msp)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert!(used.is_some());
}

#[tokio::test]
async fn oauth_connections_send_their_token() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "app", "app", "s3cret", false).await;
    let id = h
        .start(
            h.msp,
            "    - { id: open, type: integration.action, action: tickets/listTickets }\n",
        )
        .await;
    assert_eq!(h.finish(id).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen()[0]["auth"], "Bearer oauth-token");
}

#[tokio::test]
async fn connections_come_from_the_org_tree() {
    let Some(h) = harness().await else { return };
    let steps = "    - { id: open, type: integration.action, action: tickets/listTickets }\n";

    // The MSP's own connection isn't shared: the client can't use it.
    h.connect(h.msp, "private", "key", "msp-private", false)
        .await;
    let run = h.start(h.client, steps).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Failed);
    assert_eq!(h.step_error(run, "open").await["kind"], "connection");

    // Shared: the client uses it.
    h.connect(h.msp, "shared", "key", "msp-shared", true).await;
    let run = h.start(h.client, steps).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen()[0]["auth"], "msp-shared");

    // The client's own connection wins over the shared one.
    h.connect(h.client, "own", "key", "client-own", false).await;
    let run = h.start(h.client, steps).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen()[0]["auth"], "client-own");

    // Naming one picks it.
    let named = "    - { id: open, type: integration.action, action: tickets/listTickets, connection: shared }\n";
    let run = h.start(h.client, named).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen()[0]["auth"], "msp-shared");
}

/// Version 2 of the spec, without the list operation at all.
fn without_list(port: u16) -> String {
    let full = spec(port, "listTickets");
    let start = full
        .find("    get:\n      operationId: listTickets")
        .unwrap();
    let end = full.find("    post:").unwrap();
    format!("{}{}", &full[..start], &full[end..])
}

async fn update(h: &Harness, spec: &str) {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    store::update(&mut tx, &ctx, h.integration, spec, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn runs_keep_the_version_they_started_with() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k", false).await;
    let steps = r"    - { id: pause, type: wait, duration: 300ms }
    - { id: open, type: integration.action, action: tickets/listTickets }
";
    // Started on version 1, then the vendor drops the list operation.
    let pinned = h.start(h.msp, steps).await;
    h.engine.drain("test", 10).await.unwrap();
    update(&h, &without_list(h.port)).await;

    // The running run still calls version 1's listTickets.
    let run = h.finish(pinned).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let (pins,): (Json,) = sqlx::query_as("SELECT integration_pins FROM runs WHERE id = $1")
        .bind(pinned)
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(pins["tickets"]["version"], 1);

    // A run started now is on version 2, which has no such action.
    let later = h.start(h.msp, steps).await;
    assert_eq!(h.finish(later).await.status, RunStatus::Failed);
    assert_eq!(h.step_error(later, "open").await["kind"], "definition");
}

#[tokio::test]
async fn renamed_actions_keep_working() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k", false).await;
    // The vendor renames listTickets to searchTickets (same method and path).
    update(&h, &spec(h.port, "searchTickets")).await;
    for key in ["listTickets", "searchTickets"] {
        let run = h
            .start(
                h.msp,
                &format!("    - {{ id: open, type: integration.action, action: tickets/{key} }}\n"),
            )
            .await;
        let finished = h.finish(run).await;
        assert_eq!(finished.status, RunStatus::Succeeded, "{key}: {finished:?}");
    }
    // And again: an alias follows the next rename.
    update(&h, &spec(h.port, "findTickets")).await;
    let run = h
        .start(
            h.msp,
            "    - { id: open, type: integration.action, action: tickets/listTickets }\n",
        )
        .await;
    assert_eq!(h.finish(run).await.status, RunStatus::Succeeded);
}

#[tokio::test]
async fn inputs_and_missing_actions_fail_clearly() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k", false).await;
    let run = h
        .start(
            h.msp,
            r"    - { id: bad, type: integration.action, action: tickets/createTicket, with: { body: { subject: 7 } }, continue_on_error: true }
    - { id: gone, type: integration.action, action: tickets/nothingHere, continue_on_error: true }
    - { id: other, type: integration.action, action: nope/listTickets, continue_on_error: true }
",
        )
        .await;
    assert_eq!(h.finish(run).await.status, RunStatus::Succeeded);
    let bad = h.step_error(run, "bad").await;
    assert_eq!(bad["kind"], "inputs", "{bad}");
    assert!(
        bad["message"].as_str().unwrap().contains("/body/subject"),
        "{bad}"
    );
    assert_eq!(h.step_error(run, "gone").await["kind"], "definition");
    assert_eq!(h.step_error(run, "other").await["kind"], "definition");
    assert!(h.seen().is_empty(), "nothing was sent");
}

#[tokio::test]
async fn token_urls_take_the_connections_tenant() {
    let Some(h) = harness().await else { return };
    let input = ConnectionInput {
        name: "Contoso".into(),
        key: Some("contoso".into()),
        auth_scheme: Some("tenanted".into()),
        server_variables: [("tenant".to_owned(), json!("contoso.example"))]
            .into_iter()
            .collect(),
        settings: [("client_id".to_owned(), json!("huxley"))]
            .into_iter()
            .collect(),
        secrets: [("client_secret".to_owned(), "s3cret".to_owned())].into(),
        ..ConnectionInput::default()
    };
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    connections::create(&mut tx, &h.crypto, &ctx, h.msp, h.integration, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let id = h
        .start(
            h.msp,
            "    - { id: open, type: integration.action, action: tickets/listTickets }\n",
        )
        .await;
    assert_eq!(h.finish(id).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen()[0]["auth"], "Bearer token-for-contoso.example");
}

#[tokio::test]
async fn one_partner_connection_serves_each_clients_tenant() {
    let Some(h) = harness().await else { return };
    // A partner app at the MSP, shared down; the tenant comes from each
    // client organization's variable.
    let input = ConnectionInput {
        name: "Partner app".into(),
        key: Some("partner".into()),
        auth_scheme: Some("tenanted".into()),
        server_variables: [("tenant".to_owned(), json!("{{ vars.m365_tenant }}"))]
            .into_iter()
            .collect(),
        settings: [("client_id".to_owned(), json!("huxley"))]
            .into_iter()
            .collect(),
        secrets: [("client_secret".to_owned(), "s3cret".to_owned())].into(),
        shared: true,
        ..ConnectionInput::default()
    };
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    connections::create(&mut tx, &h.crypto, &ctx, h.msp, h.integration, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let other = org(&h.pools, h.msp, "client").await;
    let unset = org(&h.pools, h.msp, "client").await;
    for (org_id, tenant) in [(h.client, "client-a.example"), (other, "client-b.example")] {
        let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
        let value = huxley_variables::VariableInput {
            kind: huxley_variables::VariableType::String,
            value: json!(tenant),
            description: None,
            locked: false,
        };
        huxley_variables::set(&mut tx, &ctx, &h.crypto, org_id, "m365_tenant", &value)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let step = "    - { id: open, type: integration.action, action: tickets/listTickets, connection: partner }\n";
    for (org_id, expected) in [
        (h.client, "Bearer token-for-client-a.example"),
        (other, "Bearer token-for-client-b.example"),
        (h.client, "Bearer token-for-client-a.example"),
    ] {
        let id = h.start(org_id, step).await;
        assert_eq!(h.finish(id).await.status, RunStatus::Succeeded);
        assert_eq!(h.seen().last().unwrap()["auth"], expected);
    }
    // A token per tenant, cached.
    let cached: i64 = sqlx::query_scalar("SELECT count(*) FROM connection_tenant_tokens")
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(cached, 2);
    // A client without the variable gets a clear failure.
    let id = h.start(unset, step).await;
    assert_eq!(h.finish(id).await.status, RunStatus::Failed);
    let error = h.step_error(id, "open").await.to_string();
    assert!(error.contains("m365_tenant"), "{error}");
}

#[tokio::test]
async fn all_pages_follows_the_overlays_pagination() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k-123", false).await;
    let step = |extra: &str| {
        format!(
            "    - {{ id: list, type: integration.action, action: tickets/listPaged, all_pages: true{extra} }}\n"
        )
    };
    // Without pagination set, all_pages is refused clearly.
    let id = h.start(h.msp, &step("")).await;
    assert_eq!(h.finish(id).await.status, RunStatus::Failed);
    assert!(
        h.step_error(id, "list")
            .await
            .to_string()
            .contains("no pagination set")
    );

    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let overlay: huxley_integrations::overlay::Overlay = serde_json::from_value(json!({
        "actions": { "listPaged": { "pagination": {
            "style": "next_url", "next": "@odata.nextLink", "items": "value" } } }
    }))
    .unwrap();
    store::set_overlay(&mut tx, &ctx, h.integration, overlay)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let id = h.start(h.msp, &step("")).await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
    let output: Json =
        sqlx::query_scalar("SELECT output FROM step_runs WHERE run_id = $1 AND step_key = 'list'")
            .bind(id)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(
        output,
        json!({ "items": [{ "n": 1 }, { "n": 2 }, { "n": 3 }], "pages": 2, "truncated": false })
    );

    // Stopping early says so.
    let id = h.start(h.msp, &step(", max_pages: 1")).await;
    assert_eq!(h.finish(id).await.status, RunStatus::Succeeded);
    let output: Json =
        sqlx::query_scalar("SELECT output FROM step_runs WHERE run_id = $1 AND step_key = 'list'")
            .bind(id)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(output["pages"], 1);
    assert_eq!(output["truncated"], true);

    // A next page on another host is refused: the key would go with it.
    let id = h
        .start(
            h.msp,
            "    - { id: list, type: integration.action, action: tickets/listPaged, all_pages: true, with: { to: elsewhere } }\n",
        )
        .await;
    assert_eq!(h.finish(id).await.status, RunStatus::Failed);
    let error = h.step_error(id, "list").await.to_string();
    assert!(
        error.contains("isn't on the connection's server"),
        "{error}"
    );
}

#[tokio::test]
async fn each_page_runs_steps_once_per_page_of_an_action() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k-123", false).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let overlay: huxley_integrations::overlay::Overlay = serde_json::from_value(json!({
        "actions": { "listPaged": { "pagination": {
            "style": "next_url", "next": "@odata.nextLink", "items": "value" } } }
    }))
    .unwrap();
    store::set_overlay(&mut tx, &ctx, h.integration, overlay)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let id = h
        .start(
            h.msp,
            "    - id: list
      type: integration.action
      action: tickets/listPaged
      each_page:
        - id: numbers
          type: transform
          output: \"{{ page.items | map(attribute='n') | list }}\"
",
        )
        .await;
    let run = h.finish(id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
    let output = |key: &'static str| {
        let pools = h.pools.clone();
        async move {
            sqlx::query_scalar::<_, Json>(
                "SELECT output FROM step_runs WHERE run_id = $1 AND step_key = $2",
            )
            .bind(id)
            .bind(key)
            .fetch_one(&pools.owner)
            .await
            .unwrap()
        }
    };
    assert_eq!(
        output("list").await,
        json!({ "pages": 2, "items_seen": 3, "truncated": false })
    );
    assert_eq!(output("numbers[0]").await, json!([1, 2]));
    assert_eq!(output("numbers[1]").await, json!([3]));
}

#[tokio::test]
async fn calls_over_the_rate_limit_wait_for_the_next_window() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k-123", false).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let overlay: huxley_integrations::overlay::Overlay =
        serde_json::from_value(json!({ "rateLimit": { "requests": 1, "perSeconds": 3 } })).unwrap();
    store::set_overlay(&mut tx, &ctx, h.integration, overlay)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // Start in a fresh window, so both calls fall in the same one.
    loop {
        let into = time::OffsetDateTime::now_utc().unix_timestamp() % 3;
        if into == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let step = "    - { id: open, type: integration.action, action: tickets/listTickets }\n";
    let first = h.start(h.msp, step).await;
    assert_eq!(h.finish(first).await.status, RunStatus::Succeeded);
    let second = h.start(h.msp, step).await;
    h.engine.drain("test", 20).await.unwrap();
    // Over the limit: the step waits (it didn't call, and didn't fail).
    assert_eq!(h.seen().len(), 1);
    let status: String = sqlx::query_scalar(
        "SELECT status::text FROM step_runs WHERE run_id = $1 AND step_key = 'open'",
    )
    .bind(second)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(status, "running");
    // The next window: it goes through, on its first attempt.
    assert_eq!(h.finish(second).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen().len(), 1);
    let attempts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM step_runs WHERE run_id = $1 AND step_key = 'open'",
    )
    .bind(second)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(attempts, 1);

    // Out-of-range limits are refused.
    let bad: huxley_integrations::overlay::Overlay =
        serde_json::from_value(json!({ "rateLimit": { "requests": 0, "perSeconds": 3 } })).unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(
        store::set_overlay(&mut tx, &ctx, h.integration, bad)
            .await
            .is_err()
    );
}

/// Runs a dataset sync's generated workflow in `org`, as the scheduler does.
async fn run_sync(
    h: &Harness,
    org: Uuid,
    dataset: &huxley_datasets::Dataset,
    config: &huxley_datasets::sync::SyncConfig,
) -> RunRow {
    let document = huxley_datasets::sync::document(dataset, config);
    // It's a valid workflow.
    let parsed = huxley_hwf::from_value(document.clone()).map(|_| ());
    assert!(parsed.is_ok(), "{parsed:?}");
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let id = h
        .engine
        .start_run(
            &mut tx,
            StartRun {
                org_id: org,
                workflow_id: None,
                version: None,
                document: Some(document),
                trigger_type: "dataset_sync".into(),
                trigger: json!({ "dataset": dataset.id }),
                inputs: json!({}),
                actor_id: None,
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    h.finish(id).await
}

#[tokio::test]
async fn dataset_syncs_fetch_every_page_into_the_organizations_rows() {
    let Some(h) = harness().await else { return };
    h.connect(h.msp, "main", "key", "k-123", true).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let overlay: huxley_integrations::overlay::Overlay = serde_json::from_value(json!({
        "actions": { "listPaged": { "pagination": {
            "style": "next_url", "next": "@odata.nextLink", "items": "value" } } }
    }))
    .unwrap();
    store::set_overlay(&mut tx, &ctx, h.integration, overlay)
        .await
        .unwrap();
    let input: huxley_datasets::DatasetInput = serde_json::from_value(json!({
        "key": "numbers", "name": "Numbers",
        "columns": [{ "name": "n", "type": "integer" }], "primaryKey": ["n"]
    }))
    .unwrap();
    let dataset = huxley_datasets::create(&mut tx, &ctx, h.msp, &input)
        .await
        .unwrap();
    // A client's own dataset with the same key must not catch the writes.
    huxley_datasets::create(&mut tx, &ctx, h.client, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut config: huxley_datasets::sync::SyncConfig = serde_json::from_value(json!({
        "action": "tickets/listPaged", "map": { "n": "n" }, "orgs": "clients"
    }))
    .unwrap();
    huxley_datasets::sync::check(&dataset, &config).unwrap();

    let run = run_sync(&h, h.client, &dataset, &config).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
    assert_eq!(run.outputs.unwrap(), json!({ "fetched": 3, "written": 3 }));
    let count = |org: Uuid| {
        let table = format!("datasets.ds_{}", dataset.id.simple());
        let pools = h.pools.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
                "SELECT count(*) FROM {table} WHERE _org_id = $1"
            )))
            .bind(org)
            .fetch_one(&pools.owner)
            .await
            .unwrap()
        }
    };
    assert_eq!(count(h.client).await, 3);

    // A sync that can't fetch everything doesn't replace (and so delete).
    config.max_pages = Some(1);
    let run = run_sync(&h, h.client, &dataset, &config).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error.unwrap().to_string().contains("page limit"));
    assert_eq!(count(h.client).await, 3);
}

impl Harness {
    /// Publishes a workflow with these steps in `org` and returns its id.
    async fn publish(&self, org: Uuid, steps: &str) -> Uuid {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: pack-tickets, name: T }}\nspec:\n  steps:\n{steps}"
        );
        let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
        let ctx = RequestContext::system(Via::System);
        let expr = huxley_expr::Engine::new();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = huxley_workflows::create(&mut tx, &ctx, &expr, org, document)
            .await
            .unwrap()
            .summary
            .id;
        huxley_workflows::publish(&mut tx, &ctx, &expr, id, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }

    async fn start_published(&self, org: Uuid, workflow: Uuid) -> Uuid {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: Some(workflow),
                    version: Some(1),
                    document: None,
                    trigger_type: "manual".into(),
                    trigger: json!({}),
                    inputs: json!({}),
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }
}

/// sc-196: a pack's workflows name their connection by an alias the pack
/// declares; the install binds it to whichever connection the person
/// chose, whatever its key.
#[tokio::test]
async fn a_packs_connection_alias_resolves_through_its_binding() {
    let Some(h) = harness().await else { return };
    let steps = "    - { id: open, type: integration.action, action: tickets/listTickets, connection: tickets }\n";
    h.connect(h.msp, "tickets-online", "key", "bound", false)
        .await;
    let workflow = h.publish(h.msp, steps).await;
    let install = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO pack_installs (id, org_id, pack_key, name, version, trust, items) \
         VALUES ($1, $2, 'contoso/tickets', 'Tickets', '1.0.0', 'unsigned', $3)",
    )
    .bind(install)
    .bind(h.msp)
    .bind(json!({ "workflows": { "t": workflow } }))
    .execute(&h.pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pack_connection_bindings (install_id, org_id, alias, integration_key) \
         VALUES ($1, $2, 'tickets', 'tickets')",
    )
    .bind(install)
    .bind(h.msp)
    .execute(&h.pools.owner)
    .await
    .unwrap();

    // Nothing chosen, and only one connection: it's used.
    let run = h.start_published(h.msp, workflow).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen()[0]["auth"], "bound");

    // Two, nothing chosen: the run says to choose.
    h.connect(h.msp, "other", "key", "other", false).await;
    let run = h.start_published(h.msp, workflow).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Failed);
    let error = h.step_error(run, "open").await;
    assert_eq!(error["kind"], "connection");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("Settings → Packs"),
        "{error}"
    );

    // Bound: that one, though its key isn't the alias.
    sqlx::query(
        "UPDATE pack_connection_bindings SET connection_id = \
           (SELECT id FROM connections WHERE org_id = $2 AND key = 'tickets-online') \
          WHERE install_id = $1",
    )
    .bind(install)
    .bind(h.msp)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    let run = h.start_published(h.msp, workflow).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Succeeded);
    assert_eq!(h.seen()[0]["auth"], "bound");

    // A workflow the pack didn't install still names a connection by key.
    let run = h.start(h.msp, steps).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Failed);
    assert_eq!(h.step_error(run, "open").await["kind"], "connection");

    // A client can't use the MSP's unshared bound connection: said so.
    let run = h.start_published(h.client, workflow).await;
    assert_eq!(h.finish(run).await.status, RunStatus::Failed);
    let error = h.step_error(run, "open").await;
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("isn't one this organization can use"),
        "{error}"
    );
}
