//! Poll triggers against a mock list API on localhost.

use std::sync::{Arc, Mutex};

use axum::Json as AxumJson;
use axum::extract::State;
use axum::routing::get;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, PollConfig};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::store;
use huxley_triggers::poll::poll_due;
use serde_json::{Value as Json, json};
use uuid::Uuid;

type Devices = Arc<Mutex<Vec<Json>>>;

async fn list(State(devices): State<Devices>) -> AxumJson<Json> {
    AxumJson(json!({ "value": *devices.lock().unwrap() }))
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    org: Uuid,
    devices: Devices,
}

async fn harness() -> Option<Harness> {
    harness_with(PollConfig::default()).await
}

async fn harness_with(limits: PollConfig) -> Option<Harness> {
    let db = isolated("poll").await?;
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let devices: Devices = Arc::new(Mutex::new(vec![
        json!({ "id": "d1", "name": "Laptop" }),
        json!({ "id": "d2", "name": "Desktop" }),
    ]));
    let app = axum::Router::new()
        .route("/devices", get(list))
        .with_state(devices.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let spec = format!(
        r#"
openapi: 3.0.3
info: {{ title: Devices, version: "1" }}
servers: [{{ url: "http://localhost:{port}" }}]
paths:
  /devices:
    get: {{ operationId: listDevices, responses: {{ "200": {{ description: ok }} }} }}
"#
    );
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let integration = store::create(&mut tx, &ctx, org, Some("devices"), &spec)
        .await
        .unwrap();
    let open = ConnectionInput {
        name: "Devices".into(),
        ..ConnectionInput::default()
    };
    connections::create(&mut tx, &crypto, &ctx, org, integration.summary.id, &open)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        polls: limits,
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    Some(Harness {
        _db: db,
        pools,
        engine,
        org,
        devices,
    })
}

impl Harness {
    /// Publishes a workflow polling the devices, and returns its id.
    async fn publish(&self, key: &str, on: &str, items: &str) -> Uuid {
        let document = serde_json::to_value(
            huxley_hwf::parse_yaml(&format!(
                r#"apiVersion: usehuxley.io/v1
kind: Workflow
metadata: {{ key: {key}, name: {key} }}
spec:
  triggers:
    - {{ type: poll, action: devices/listDevices, interval: 1m, items: {items}, on: {on} }}
  steps:
    - {{ id: seen, type: transform, output: "{{{{ trigger.item.name }}}}" }}
"#
            ))
            .unwrap(),
        )
        .unwrap();
        let ctx = RequestContext::system(Via::System);
        let expr = huxley_expr::Engine::new();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let created = huxley_workflows::create(&mut tx, &ctx, &expr, self.org, document)
            .await
            .unwrap();
        huxley_workflows::publish(&mut tx, &ctx, &expr, created.summary.id, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        created.summary.id
    }

    /// Makes every poll due and checks them.
    async fn poll(&self) -> usize {
        sqlx::query("UPDATE workflow_triggers SET next_run_at = now() WHERE type = 'poll'")
            .execute(&self.pools.owner)
            .await
            .unwrap();
        poll_due(&self.engine).await.unwrap()
    }

    async fn runs(&self, workflow: Uuid) -> Vec<Json> {
        sqlx::query_scalar("SELECT trigger FROM runs WHERE workflow_id = $1 ORDER BY id")
            .bind(workflow)
            .fetch_all(&self.pools.owner)
            .await
            .unwrap()
    }

    async fn last_error(&self, workflow: Uuid) -> Option<String> {
        sqlx::query_scalar("SELECT last_error FROM workflow_triggers WHERE workflow_id = $1")
            .bind(workflow)
            .fetch_one(&self.pools.owner)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn new_items_start_runs_after_a_baseline() {
    let Some(h) = harness().await else { return };
    let new_only = h.publish("new-only", "new", "value").await;
    let changes = h.publish("changes", "new_or_changed", "value").await;

    // The first check only records what's there.
    assert_eq!(h.poll().await, 0);
    assert_eq!(h.runs(new_only).await, Vec::<Json>::new());

    // A new device starts one run in each.
    h.devices
        .lock()
        .unwrap()
        .push(json!({ "id": "d3", "name": "Tablet" }));
    assert_eq!(h.poll().await, 2);
    let runs = h.runs(new_only).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["change"], "new");
    assert_eq!(runs[0]["item"]["name"], "Tablet");

    // Nothing new: nothing starts.
    assert_eq!(h.poll().await, 0);

    // A changed device only matters to the workflow that asked for changes.
    h.devices.lock().unwrap()[0]["name"] = json!("Laptop (renamed)");
    assert_eq!(h.poll().await, 1);
    assert_eq!(h.runs(new_only).await.len(), 1);
    let runs = h.runs(changes).await;
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[1]["change"], "changed");
    assert_eq!(runs[1]["item"]["id"], "d1");
}

#[tokio::test]
async fn a_bad_items_path_is_reported() {
    let Some(h) = harness().await else { return };
    let workflow = h.publish("wrong-path", "new", "items").await;
    assert_eq!(h.poll().await, 0);
    let error = h.last_error(workflow).await.unwrap();
    assert!(error.contains("no list at \"items\""), "{error}");

    // Fixed by publishing the right path: the error clears.
    let workflow = h.publish("right-path", "new", "value").await;
    h.poll().await;
    assert_eq!(h.last_error(workflow).await, None);
}

/// A feed server: its items (id, title), and the `If-None-Match` of each
/// request it got.
#[derive(Clone, Default)]
struct Feed {
    items: Arc<Mutex<Vec<(String, String)>>>,
    asked: Arc<Mutex<Vec<Option<String>>>>,
}

async fn rss(State(feed): State<Feed>, headers: axum::http::HeaderMap) -> axum::response::Response {
    use axum::response::IntoResponse;
    let items = feed.items.lock().unwrap().clone();
    let etag = format!("\"v{}\"", items.len());
    let asked = headers
        .get("if-none-match")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    feed.asked.lock().unwrap().push(asked.clone());
    if asked.as_deref() == Some(etag.as_str()) {
        return (axum::http::StatusCode::NOT_MODIFIED, [("etag", etag)]).into_response();
    }
    let body = items.iter().fold(String::new(), |mut body, (id, title)| {
        use std::fmt::Write as _;
        let _ = write!(body, "<item><guid>{id}</guid><title>{title}</title></item>");
        body
    });
    (
        [("content-type", "application/rss+xml".to_owned()), ("etag", etag)],
        format!(
            "<rss version=\"2.0\"><channel><title>Status</title><link>https://status.example/</link>{body}</channel></rss>"
        ),
    )
        .into_response()
}

#[tokio::test]
async fn a_feed_poll_starts_a_run_per_new_item_and_sends_its_etag() {
    let Some(h) = harness().await else { return };
    let feed = Feed::default();
    feed.items
        .lock()
        .unwrap()
        .push(("a1".into(), "Old news".into()));
    let app = axum::Router::new()
        .route("/feed.xml", get(rss))
        .with_state(feed.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let document = serde_json::to_value(
        huxley_hwf::parse_yaml(&format!(
            r#"apiVersion: usehuxley.io/v1
kind: Workflow
metadata: {{ key: feed, name: Feed }}
spec:
  triggers:
    - {{ type: poll, feed: "http://localhost:{port}/feed.xml", interval: 5m }}
  steps:
    - {{ id: seen, type: transform, output: "{{{{ trigger.item.title }}}}" }}
"#
        ))
        .unwrap(),
    )
    .unwrap();
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let created = huxley_workflows::create(&mut tx, &ctx, &expr, h.org, document)
        .await
        .unwrap();
    huxley_workflows::publish(&mut tx, &ctx, &expr, created.summary.id, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let workflow = created.summary.id;

    // The baseline: what's there already starts nothing.
    assert_eq!(h.poll().await, 0);
    assert_eq!(h.last_error(workflow).await, None);
    // Unchanged: the server answers 304 to the kept etag.
    assert_eq!(h.poll().await, 0);
    // Two new items: a run each, with the item and the feed.
    {
        let mut items = feed.items.lock().unwrap();
        items.insert(0, ("a3".into(), "Outage over".into()));
        items.insert(1, ("a2".into(), "Outage".into()));
    }
    assert_eq!(h.poll().await, 2);
    let runs = h.runs(workflow).await;
    let titles: Vec<_> = runs.iter().map(|r| r["item"]["title"].clone()).collect();
    assert_eq!(titles, [json!("Outage over"), json!("Outage")]);
    assert_eq!(runs[0]["change"], "new");
    assert_eq!(runs[0]["item"]["id"], "a3");
    assert_eq!(runs[0]["feed"]["title"], "Status");
    // Seen already: nothing more, even when the feed is sent again.
    assert_eq!(h.poll().await, 0);
    assert_eq!(h.runs(workflow).await.len(), 2);
    assert_eq!(
        *feed.asked.lock().unwrap(),
        [
            None,
            Some("\"v1\"".to_owned()),
            Some("\"v1\"".to_owned()),
            Some("\"v3\"".to_owned()),
        ]
    );
}

async fn item_keys(h: &Harness, workflow: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT p.item_key FROM poll_items p JOIN workflow_triggers t ON t.id = p.trigger_id \
          WHERE t.workflow_id = $1 ORDER BY p.item_key",
    )
    .bind(workflow)
    .fetch_all(&h.pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
async fn seen_items_are_pruned_but_never_those_still_listed() {
    // Smaller than the defaults (30 days, 5,000 items): engine.polls.
    let limits = PollConfig {
        forget_after_days: 7,
        keep_items: 100,
    };
    let Some(h) = harness_with(limits).await else {
        return;
    };
    let workflow = h.publish("pruned", "new", "value").await;
    assert_eq!(h.poll().await, 0);
    assert_eq!(item_keys(&h, workflow).await, ["d1", "d2"]);

    // d2 leaves the list; everything was last seen long ago.
    h.devices.lock().unwrap().retain(|d| d["id"] != "d2");
    sqlx::query("UPDATE poll_items SET last_seen = now() - interval '10 days'")
        .execute(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(h.poll().await, 0);
    // d1 is still listed, so it stays (and starts no run); d2 is forgotten.
    assert_eq!(item_keys(&h, workflow).await, ["d1"]);

    // Past the cap, the longest unseen go first; the listed one stays.
    sqlx::query(
        "INSERT INTO poll_items (trigger_id, item_key, hash, last_seen) \
         SELECT t.id, 'old-' || lpad(n::text, 5, '0'), '\\x00', \
                now() - make_interval(secs => n) \
           FROM workflow_triggers t, generate_series(1, $2::int + 10) n \
          WHERE t.workflow_id = $1",
    )
    .bind(workflow)
    .bind(i32::try_from(limits.keep_items).unwrap())
    .execute(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(h.poll().await, 0);
    let keys = item_keys(&h, workflow).await;
    assert_eq!(keys.len(), usize::try_from(limits.keep_items).unwrap());
    assert!(keys.contains(&"d1".to_owned()));
    assert!(keys.contains(&"old-00001".to_owned()));
    assert!(!keys.contains(&"old-00110".to_owned()));
    assert_eq!(h.runs(workflow).await.len(), 0);
}

/// A feed that wants `Authorization: Bearer feed-secret-123`, and echoes
/// the header back in its one item.
async fn private_rss(headers: axum::http::HeaderMap) -> axum::response::Response {
    use axum::response::IntoResponse;
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    if auth != "Bearer feed-secret-123" {
        return axum::http::StatusCode::UNAUTHORIZED.into_response();
    }
    (
        [("content-type", "application/rss+xml")],
        format!(
            "<rss version=\"2.0\"><channel><title>Private</title><item><guid>p1</guid><title>Got {auth}</title></item></channel></rss>"
        ),
    )
        .into_response()
}

#[tokio::test]
async fn a_feed_poll_sends_headers_from_secret_variables() {
    let Some(h) = harness().await else { return };
    let app = axum::Router::new().route("/private.xml", get(private_rss));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let publish = |key: &'static str, auth: &'static str| {
        let h = &h;
        async move {
            let document = serde_json::to_value(
                huxley_hwf::parse_yaml(&format!(
                    r#"apiVersion: usehuxley.io/v1
kind: Workflow
metadata: {{ key: {key}, name: {key} }}
spec:
  triggers:
    - type: poll
      feed: "http://localhost:{port}/private.xml"
      interval: 5m
      headers: {{ Authorization: "{auth}" }}
  steps:
    - {{ id: seen, type: transform, output: "{{{{ trigger.item.title }}}}" }}
"#
                ))
                .unwrap(),
            )
            .unwrap();
            let ctx = RequestContext::system(Via::System);
            let expr = huxley_expr::Engine::new();
            let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
            let created = huxley_workflows::create(&mut tx, &ctx, &expr, h.org, document)
                .await
                .unwrap();
            huxley_workflows::publish(&mut tx, &ctx, &expr, created.summary.id, None)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            created.summary.id
        }
    };
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    huxley_variables::set(
        &mut tx,
        &ctx,
        &crypto,
        h.org,
        "feed_token",
        &huxley_variables::VariableInput {
            kind: huxley_variables::VariableType::Secret,
            value: json!("feed-secret-123"),
            description: None,
            locked: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let good = publish("good", "Bearer {{ secrets.feed_token }}").await;
    let broken = publish("broken", "Bearer {{ secrets.feed_token ~ (1 // 0) }}").await;
    // The baseline, read with the header.
    assert_eq!(h.poll().await, 0);
    assert_eq!(h.last_error(good).await, None);
    let error = h.last_error(broken).await.unwrap();
    assert!(error.starts_with("headers.Authorization:"), "{error}");
    assert!(!error.contains("feed-secret-123"), "{error}");

    // A new item: its run never holds the secret, even when echoed back.
    sqlx::query("DELETE FROM poll_items")
        .execute(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(h.poll().await, 1);
    let runs = h.runs(good).await;
    assert_eq!(runs.len(), 1);
    let title = runs[0]["item"]["title"].as_str().unwrap();
    assert!(title.starts_with("Got Bearer "), "{title}");
    assert!(
        !runs[0].to_string().contains("feed-secret-123"),
        "{}",
        runs[0]
    );
}

/// A tiny MCP server (no sessions, no credentials) with one resource whose
/// text the test changes.
type Status = Arc<Mutex<String>>;

async fn mcp(
    State(status): State<Status>,
    AxumJson(message): AxumJson<Json>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let id = message["id"].clone();
    if id.is_null() {
        return axum::http::StatusCode::ACCEPTED.into_response();
    }
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": message["params"]["protocolVersion"],
            "capabilities": { "resources": {} },
            "serverInfo": { "name": "status", "version": "1" }
        }),
        "resources/read" if message["params"]["uri"] == "status://now" => json!({
            "contents": [{ "uri": "status://now", "mimeType": "text/plain",
                           "text": *status.lock().unwrap() }]
        }),
        _ => {
            return AxumJson(json!({ "jsonrpc": "2.0", "id": id,
                "error": { "code": -32002, "message": "Resource not found" } }))
            .into_response();
        }
    };
    AxumJson(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

#[tokio::test]
async fn an_mcp_resource_poll_starts_a_run_when_the_resource_changes() {
    let Some(h) = harness().await else { return };
    let status: Status = Arc::new(Mutex::new("all good".to_owned()));
    let app = axum::Router::new()
        .route("/mcp", axum::routing::post(mcp))
        .with_state(status.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring());
    let doc = huxley_integrations::mcp::document(
        &format!("http://localhost:{port}/mcp"),
        "Status",
        None,
        &huxley_integrations::mcp::McpAuth::None,
    );
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let integration = store::create(&mut tx, &ctx, h.org, Some("status"), &doc.to_string())
        .await
        .unwrap();
    let open = ConnectionInput {
        name: "Status".into(),
        key: Some("main".into()),
        ..ConnectionInput::default()
    };
    connections::create(&mut tx, &crypto, &ctx, h.org, integration.summary.id, &open)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let publish = |key: &'static str, uri: &'static str| {
        let (h, ctx) = (&h, &ctx);
        async move {
            let document = serde_json::to_value(
                huxley_hwf::parse_yaml(&format!(
                    "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: {key}, name: {key} }}\nspec:\n  triggers:\n    - {{ type: poll, server: status, resource: \"{uri}\", connection: main, interval: 1m }}\n  steps:\n    - {{ id: seen, type: transform, output: \"{{{{ trigger.item.text }}}}\" }}\n"
                ))
                .unwrap(),
            )
            .unwrap();
            let expr = huxley_expr::Engine::new();
            let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
            let created = huxley_workflows::create(&mut tx, ctx, &expr, h.org, document)
                .await
                .unwrap();
            huxley_workflows::publish(&mut tx, ctx, &expr, created.summary.id, None)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            created.summary.id
        }
    };
    let workflow = publish("watch", "status://now").await;

    // The first check is the baseline; the same content again starts nothing.
    assert_eq!(h.poll().await, 0);
    assert_eq!(h.poll().await, 0);
    assert_eq!(h.last_error(workflow).await, None);
    assert_eq!(h.runs(workflow).await.len(), 0);

    *status.lock().unwrap() = "degraded".to_owned();
    assert_eq!(h.poll().await, 1);
    let runs = h.runs(workflow).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["change"], "changed");
    assert_eq!(runs[0]["item"]["uri"], "status://now");
    assert_eq!(runs[0]["item"]["text"], "degraded");
    assert_eq!(runs[0]["item"]["contents"][0]["mimeType"], "text/plain");
    assert_eq!(h.poll().await, 0);

    // A resource the server doesn't have is the trigger's error.
    let missing = publish("missing", "status://gone").await;
    assert_eq!(h.poll().await, 0);
    let error = h.last_error(missing).await.unwrap();
    assert!(error.contains("Resource not found"), "{error}");
}
