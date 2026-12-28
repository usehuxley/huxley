//! `graphql.request` steps bound to a GraphQL API integration (sc-356,
//! ADR-159), and its schema by introspection, against a tiny GraphQL
//! server on localhost.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json as AxumJson;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::graphql::{GraphqlAuth, document};
use huxley_integrations::store;
use serde_json::{Value as Json, json};
use uuid::Uuid;

const TOKEN: &str = "Bearer gql-123";

/// What the server saw: each request's `Authorization` and query (`#`
/// and the hash for a persisted query sent without one).
type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// The persisted queries it has been sent, by hash.
type Persisted = Arc<Mutex<std::collections::BTreeMap<String, String>>>;

fn t(kind: &str, name: Option<&str>, of: Option<Json>) -> Json {
    let mut t = json!({ "kind": kind, "name": name });
    t["ofType"] = of.unwrap_or(Json::Null);
    t
}

fn schema() -> Json {
    let id = t("NON_NULL", None, Some(t("SCALAR", Some("ID"), None)));
    let string = t("SCALAR", Some("String"), None);
    json!({ "data": { "__schema": {
        "queryType": { "name": "Query" },
        "mutationType": null,
        "types": [
            { "kind": "OBJECT", "name": "Query", "fields": [
                { "name": "ticket", "description": "A ticket", "args": [
                    { "name": "id", "type": id, "defaultValue": null }
                ], "type": t("OBJECT", Some("Ticket"), None) },
                { "name": "tickets", "args": [
                    { "name": "after", "type": string, "defaultValue": null }
                ], "type": t("OBJECT", Some("TicketConnection"), None) }
            ]},
            { "kind": "OBJECT", "name": "Ticket", "fields": [
                { "name": "id", "args": [], "type": id },
                { "name": "subject", "args": [], "type": string }
            ]},
            { "kind": "OBJECT", "name": "TicketConnection", "fields": [
                { "name": "nodes", "args": [], "type": t("LIST", None, Some(t("OBJECT", Some("Ticket"), None))) },
                { "name": "pageInfo", "args": [], "type": t("OBJECT", Some("PageInfo"), None) }
            ]},
            { "kind": "OBJECT", "name": "PageInfo", "fields": [] }
        ]
    }}})
}

/// Wants the bearer token. Answers introspection, `ticket` (an error for
/// id 0, with partial data), and `tickets` in pages of two.
async fn graphql(
    State((seen, persisted)): State<(Seen, Persisted)>,
    headers: HeaderMap,
    AxumJson(request): AxumJson<Json>,
) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let hash = request["extensions"]["persistedQuery"]["sha256Hash"]
        .as_str()
        .map(str::to_owned);
    let mut query = request["query"].as_str().unwrap_or_default().to_owned();
    seen.lock().unwrap().push((
        auth.clone(),
        match (&hash, query.is_empty()) {
            (Some(hash), true) => format!("#{hash}"),
            _ => query.clone(),
        },
    ));
    if auth != TOKEN {
        return (StatusCode::UNAUTHORIZED, "sign in").into_response();
    }
    if let Some(hash) = hash {
        let mut known = persisted.lock().unwrap();
        if query.is_empty() {
            let Some(found) = known.get(&hash) else {
                return AxumJson(json!({ "errors": [{
                    "message": "PersistedQueryNotFound",
                    "extensions": { "code": "PERSISTED_QUERY_NOT_FOUND" }
                }] }))
                .into_response();
            };
            query.clone_from(found);
        } else {
            known.insert(hash, query.clone());
        }
    }
    if query == "{ __typename }" {
        return AxumJson(json!({ "data": { "__typename": "Query" } })).into_response();
    }
    if query.contains("__schema") {
        return AxumJson(schema()).into_response();
    }
    let vars = &request["variables"];
    if query.contains("tickets") {
        let after: usize = vars["after"]
            .as_str()
            .and_then(|a| a.parse().ok())
            .unwrap_or(0);
        let nodes: Vec<Json> = (after..(after + 2).min(5))
            .map(|i| json!({ "id": i.to_string(), "subject": format!("T{i}") }))
            .collect();
        let end = after + nodes.len();
        return AxumJson(json!({ "data": { "tickets": {
            "nodes": nodes,
            "pageInfo": { "endCursor": end.to_string(), "hasNextPage": end < 5 }
        } } }))
        .into_response();
    }
    if vars["id"] == "0" {
        return AxumJson(json!({
            "data": { "ticket": null },
            "errors": [{ "message": "no ticket 0", "path": ["ticket"] }]
        }))
        .into_response();
    }
    AxumJson(json!({ "data": { "ticket": { "id": vars["id"], "subject": "Printer" } } }))
        .into_response()
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    crypto: Crypto,
    msp: Uuid,
    client: Uuid,
    seen: Seen,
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
    let db = isolated("graphql_api").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let msp = org(&pools, root, "provider").await;
    let client = org(&pools, msp, "client").await;
    let seen: Seen = Arc::default();
    let app = axum::Router::new()
        .route("/graphql", post(graphql))
        .with_state((seen.clone(), Persisted::default()));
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
        seen,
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
    /// Adds a GraphQL API at `host` with a shared bearer-token connection.
    async fn add_api(&self, key: &str, host: &str, token: &str) {
        self.add_api_with(key, host, token, false).await;
    }

    /// [`Self::add_api`], with persisted queries on or off.
    async fn add_api_with(&self, key: &str, host: &str, token: &str, persisted: bool) {
        let ctx = RequestContext::system(Via::System);
        let doc = document(
            &format!("http://{host}:{}/graphql", self.port),
            "Helpdesk",
            None,
            &GraphqlAuth::Bearer,
            persisted,
        );
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.msp, Some(key), &doc.to_string())
            .await
            .unwrap();
        let input = ConnectionInput {
            name: "Main".into(),
            key: Some("main".into()),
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
                    trigger: json!({}),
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

    fn seen(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.seen.lock().unwrap())
    }
}

#[tokio::test]
async fn a_step_calls_the_api_with_its_connection() {
    let Some(h) = harness().await else { return };
    h.add_api("helpdesk", "localhost", "gql-123").await;
    let (_, run) = h
        .run(
            h.client,
            r#"    - id: get
      type: graphql.request
      api: helpdesk
      with:
        query: "query($id: ID!) { ticket(id: $id) { id subject } }"
        variables: { id: "7" }
  outputs:
    subject: "{{ steps.get.output.data.ticket.subject }}"
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap()["subject"], "Printer");
    let seen = h.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, TOKEN);
}

#[tokio::test]
async fn errors_fail_the_step_unless_partial_data_is_allowed() {
    let Some(h) = harness().await else { return };
    h.add_api("helpdesk", "localhost", "gql-123").await;
    let step = |allow: bool| {
        format!(
            "    - id: get\n      type: graphql.request\n      api: helpdesk\n      connection: main\n      with:\n        query: \"query($id: ID!) {{ ticket(id: $id) {{ id }} }}\"\n        variables: {{ id: \"0\" }}\n        allow_errors: {allow}\n  outputs:\n    errors: \"{{{{ steps.get.output.errors }}}}\"\n"
        )
    };
    let (id, run) = h.run(h.client, &step(false)).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let error = h.step_error(id, "get").await;
    assert_eq!(error["kind"], "graphql", "{error}");
    assert_eq!(error["errors"][0]["message"], "no ticket 0");
    // With allow_errors, the data (here null) and the errors come back.
    let (_, run) = h.run(h.client, &step(true)).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap()["errors"][0]["message"], "no ticket 0");
}

#[tokio::test]
async fn relay_pages_go_through_the_api() {
    let Some(h) = harness().await else { return };
    h.add_api("helpdesk", "localhost", "gql-123").await;
    let (_, run) = h
        .run(
            h.client,
            r#"    - id: all
      type: graphql.request
      api: helpdesk
      with:
        query: "query($after: String) { tickets(after: $after) { nodes { id subject } pageInfo { endCursor hasNextPage } } }"
      paginate: { style: relay, page_info: data.tickets.pageInfo, items: data.tickets.nodes }
  outputs:
    items: "{{ steps.all.output.items }}"
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap()["items"].as_array().map(Vec::len),
        Some(5)
    );
    let seen = h.seen();
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|(auth, _)| auth == TOKEN));
}

#[tokio::test]
async fn the_schema_lists_operations_through_the_connection() {
    let Some(h) = harness().await else { return };
    h.add_api("helpdesk", "localhost", "gql-123").await;
    let schema = h
        .engine
        .graphql_schema(h.client, "helpdesk", None)
        .await
        .unwrap()
        .unwrap();
    let names: Vec<_> = schema.queries.iter().map(|q| q.name.as_str()).collect();
    assert_eq!(names, ["ticket", "tickets"]);
    assert!(schema.mutations.is_empty(), "{:?}", schema.mutations);
    assert_eq!(
        schema.queries[0].template,
        "query Ticket($id: ID!) {\n  ticket(id: $id) {\n    id\n    subject\n  }\n}"
    );
    assert!(
        schema.queries[1].template.contains("pageInfo"),
        "{}",
        schema.queries[1].template
    );
    let seen = h.seen();
    assert_eq!(seen[0].0, TOKEN);
    assert!(seen[0].1.contains("__schema"));
    // Asked each time: nothing is cached.
    h.engine
        .graphql_schema(h.client, "helpdesk", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(h.seen().len(), 1);
}

#[tokio::test]
async fn the_egress_policy_and_the_kind_still_apply() {
    let Some(h) = harness().await else { return };
    // 127.0.0.1 isn't an allowed private host (only localhost is here).
    h.add_api("private", "127.0.0.1", "gql-123").await;
    let (id, run) = h
        .run(
            h.client,
            "    - { id: get, type: graphql.request, api: private, with: { query: \"{ a }\" } }\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    assert_eq!(h.step_error(id, "get").await["kind"], "egress");
    let blocked = h
        .engine
        .graphql_schema(h.client, "private", None)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(blocked["kind"], "egress", "{blocked}");
    let seen = h.seen();
    assert!(seen.is_empty(), "{seen:?}");
    // An API that isn't there, or isn't GraphQL.
    let (id, _) = h
        .run(
            h.client,
            "    - { id: get, type: graphql.request, api: nowhere, with: { query: \"{ a }\" } }\n",
        )
        .await;
    let error = h.step_error(id, "get").await;
    assert_eq!(error["kind"], "definition", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("no GraphQL API \"nowhere\""),
        "{error}"
    );
}

#[tokio::test]
async fn test_sends_typename_through_the_connection() {
    let Some(h) = harness().await else { return };
    h.add_api("helpdesk", "localhost", "gql-123").await;
    let ok = h
        .engine
        .test_graphql(h.client, "helpdesk", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ok["typename"], "Query", "{ok}");
    assert!(ok["millis"].is_u64());
    assert_eq!(h.seen(), [(TOKEN.to_owned(), "{ __typename }".to_owned())]);

    // Not there.
    let missing = h
        .engine
        .test_graphql(h.client, "nowhere", None)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(missing["kind"], "definition", "{missing}");

    // A wrong token: the API's answer is the failure.
    let Some(h) = harness().await else { return };
    h.add_api("wrong", "localhost", "nope").await;
    let failed = h
        .engine
        .test_graphql(h.client, "wrong", Some("main"))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(failed["kind"], "http", "{failed}");

    // The egress policy applies, and nothing is sent.
    let Some(h) = harness().await else { return };
    h.add_api("private", "127.0.0.1", "gql-123").await;
    let blocked = h
        .engine
        .test_graphql(h.client, "private", None)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(blocked["kind"], "egress", "{blocked}");
    let seen = h.seen();
    assert!(seen.is_empty(), "{seen:?}");
}

#[tokio::test]
async fn persisted_queries_send_the_hash_first() {
    let Some(h) = harness().await else { return };
    h.add_api_with("helpdesk", "localhost", "gql-123", true)
        .await;
    let step = r#"    - id: get
      type: graphql.request
      api: helpdesk
      with:
        query: "query($id: ID!) { ticket(id: $id) { id subject } }"
        variables: { id: "7" }
  outputs:
    subject: "{{ steps.get.output.data.ticket.subject }}"
"#;
    let (_, run) = h.run(h.client, step).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(run.outputs.unwrap()["subject"], "Printer");
    // The hash alone (not known yet), then the query with it.
    let seen = h.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].1.starts_with('#'), "{seen:?}");
    assert!(seen[1].1.contains("ticket(id: $id)"), "{seen:?}");
    assert!(seen.iter().all(|(auth, _)| auth == TOKEN));
    // Next time the hash is enough.
    let (_, run) = h.run(h.client, step).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let seen = h.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].1.starts_with('#'));

    // Relay pages: each page by its hash, with the cursor in variables.
    let (_, run) = h
        .run(
            h.client,
            r#"    - id: all
      type: graphql.request
      api: helpdesk
      with:
        query: "query($after: String) { tickets(after: $after) { nodes { id } pageInfo { endCursor hasNextPage } } }"
      paginate: { style: relay, page_info: data.tickets.pageInfo, items: data.tickets.nodes }
  outputs:
    items: "{{ steps.all.output.items }}"
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap()["items"].as_array().map(Vec::len),
        Some(5)
    );
    // The first page misses once; the other two pages are hashes only.
    let seen = h.seen();
    assert_eq!(seen.len(), 4, "{seen:?}");
    assert_eq!(seen.iter().filter(|(_, q)| q.starts_with('#')).count(), 3);
}

impl Harness {
    /// Makes the API's operations its actions, read through its connection.
    async fn generate_actions(&self, key: &str) {
        let schema = self
            .engine
            .graphql_schema(self.msp, key, None)
            .await
            .unwrap()
            .unwrap();
        let operations = schema.operation_docs(None);
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id: Uuid = sqlx::query_scalar("SELECT id FROM integrations WHERE key = $1")
            .bind(key)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let (_, spec) = store::current_spec(&mut tx, id).await.unwrap();
        let spec = huxley_integrations::graphql::with_operations(&spec, &operations).unwrap();
        store::update(&mut tx, &ctx, id, &spec.to_string(), None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        self.seen();
    }
}

#[tokio::test]
async fn operations_become_actions_workflows_call() {
    let Some(h) = harness().await else { return };
    h.add_api_with("helpdesk", "localhost", "gql-123", true)
        .await;
    h.generate_actions("helpdesk").await;
    let (_, run) = h
        .run(
            h.client,
            r#"    - id: get
      type: integration.action
      action: helpdesk/ticket
      with: { id: "7" }
    - id: all
      type: integration.action
      action: helpdesk/tickets
      all_pages: true
  outputs:
    subject: "{{ steps.get.output.data.ticket.subject }}"
    count: "{{ steps.all.output.items | length }}"
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let outputs = run.outputs.unwrap();
    assert_eq!(outputs["subject"], "Printer");
    assert_eq!(outputs["count"], 5, "{outputs}");
    // Through the connection, as persisted queries: each query is missed
    // once and then sent by its hash.
    let seen = h.seen();
    assert!(seen.iter().all(|(auth, _)| auth == TOKEN), "{seen:?}");
    assert_eq!(seen.iter().filter(|(_, q)| !q.starts_with('#')).count(), 2);

    // Errors fail the call, as they fail a GraphQL request step.
    let (id, run) = h
        .run(
            h.client,
            "    - { id: get, type: integration.action, action: helpdesk/ticket, with: { id: \"0\" } }\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let error = h.step_error(id, "get").await;
    assert_eq!(error["kind"], "graphql", "{error}");
    // The inputs are checked against the variables' types.
    let (id, _) = h
        .run(
            h.client,
            "    - { id: get, type: integration.action, action: helpdesk/ticket, with: {} }\n",
        )
        .await;
    assert_eq!(h.step_error(id, "get").await["kind"], "inputs");
    // A query looks things up (a form's choices); it's read-only.
    let looked = h
        .engine
        .lookup_action(
            h.client,
            &json!({ "action": "helpdesk/ticket", "inputs": { "id": "7" } }),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(looked["data"]["ticket"]["subject"], "Printer");
}

#[tokio::test]
async fn a_read_schema_is_kept_per_organization_and_connection() {
    let Some(h) = harness().await else { return };
    h.add_api("helpdesk", "localhost", "gql-123").await;
    assert!(
        h.engine
            .cached_graphql_schema(h.client, "helpdesk", None)
            .await
            .unwrap()
            .is_none()
    );
    let read = h
        .engine
        .graphql_schema(h.client, "helpdesk", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.query_type.as_deref(), Some("Query"));
    assert_eq!(read.types["Ticket"]["id"], "ID!");
    assert_eq!(read.types["TicketConnection"]["nodes"], "[Ticket]");
    assert_eq!(h.seen().len(), 1);
    let kept = h
        .engine
        .cached_graphql_schema(h.client, "helpdesk", Some("main"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.read_at, read.read_at);
    assert!(h.seen().is_empty(), "kept: the API isn't called");
    // The MSP uses the same shared connection, but the client's read
    // isn't the MSP's: nothing kept for it.
    assert!(
        h.engine
            .cached_graphql_schema(h.msp, "helpdesk", None)
            .await
            .unwrap()
            .is_none()
    );
    // Nor for a connection that isn't there.
    assert!(
        h.engine
            .cached_graphql_schema(h.client, "helpdesk", Some("other"))
            .await
            .unwrap()
            .is_none()
    );
}
