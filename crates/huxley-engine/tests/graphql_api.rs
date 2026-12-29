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
        let url = format!("http://{host}:{}/graphql", self.port);
        self.add_api_url(key, &url, token, persisted).await;
    }

    /// [`Self::add_api`] at `url`.
    async fn add_api_url(&self, key: &str, url: &str, token: &str, persisted: bool) {
        let ctx = RequestContext::system(Via::System);
        let doc = document(url, "Helpdesk", None, &GraphqlAuth::Bearer, persisted);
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
async fn try_it_on_an_action_page_sends_a_query_as_a_step_would() {
    let Some(h) = harness().await else { return };
    h.add_api_with("helpdesk", "localhost", "gql-123", true)
        .await;
    h.generate_actions("helpdesk").await;
    // Try It on the action's page (sc-392): one real call, the whole
    // response, through the connection and with persisted queries.
    let input = json!({ "action": "helpdesk/tickets", "connection": "main", "inputs": {} });
    let response = h.engine.probe_action(h.msp, &input).await.unwrap().unwrap();
    assert_eq!(response["status"], 200, "{response}");
    let seen = h.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].1.starts_with('#'), "the hash first: {seen:?}");
    assert!(seen.iter().all(|(auth, _)| auth == TOKEN));
    // Next time the hash is enough.
    h.engine.probe_action(h.msp, &input).await.unwrap().unwrap();
    let seen = h.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].1.starts_with('#'));

    // What it answers shows the Relay paging.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let id: Uuid = sqlx::query_scalar("SELECT id FROM integrations WHERE key = 'helpdesk'")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let detail = store::get(&mut tx, id).await.unwrap();
    tx.commit().await.unwrap();
    let action = detail
        .definition
        .actions
        .iter()
        .find(|a| a.key == "tickets")
        .unwrap();
    let guess =
        huxley_integrations::detect::from_response(action, &response["body"], &response["headers"]);
    let pagination = guess.pagination.unwrap();
    assert_eq!(pagination.style, huxley_hwf::PageStyle::Relay);
    assert_eq!(
        pagination.page_info.as_deref(),
        Some("data.tickets.pageInfo")
    );
    assert_eq!(pagination.items.as_deref(), Some("data.tickets.nodes"));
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

// ------------------------------------------- subscriptions (sc-375)

/// What the WebSocket server saw: each connection's `Authorization`, its
/// `connection_init` payload, and the messages after.
type WsSeen = Arc<Mutex<Vec<Json>>>;

/// A graphql-transport-ws server on localhost: wants the bearer token,
/// acks, then by the query: `ticketCreated` sends three events (the
/// second with an error when it has `failing`), `once` one and then
/// `complete`, `refused` an `error`, `quiet` nothing.
#[allow(clippy::too_many_lines)]
async fn ws_server() -> (u16, WsSeen) {
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::Role;

    let seen: WsSeen = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let log = log.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    let mut byte = [0u8; 1];
                    if stream.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let header = |name: &str| {
                    head.lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
                        })
                        .unwrap_or_default()
                };
                let auth = header("authorization");
                if auth != TOKEN || !head.starts_with("GET ") {
                    log.lock().unwrap().push(json!({ "refused": auth }));
                    let _ = stream
                        .write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n")
                        .await;
                    return;
                }
                let accept = {
                    use base64::Engine as _;
                    let digest = <sha1::Sha1 as sha1::Digest>::digest(
                        format!(
                            "{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
                            header("sec-websocket-key")
                        )
                        .as_bytes(),
                    );
                    base64::engine::general_purpose::STANDARD.encode(digest)
                };
                let reply = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                     Sec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: graphql-transport-ws\r\n\r\n"
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
                let mut ws =
                    tokio_tungstenite::WebSocketStream::from_raw_socket(stream, Role::Server, None)
                        .await;
                let send = |m: Json| Message::text(m.to_string());
                while let Some(Ok(message)) = ws.next().await {
                    let Message::Text(text) = message else {
                        continue;
                    };
                    let message: Json = serde_json::from_str(text.as_str()).unwrap();
                    log.lock()
                        .unwrap()
                        .push(json!({ "auth": auth, "message": message }));
                    match message["type"].as_str() {
                        Some("connection_init") => {
                            ws.send(send(json!({ "type": "connection_ack" })))
                                .await
                                .unwrap();
                        }
                        Some("subscribe") => {
                            let id = message["id"].clone();
                            let query = message["payload"]["query"].as_str().unwrap_or_default();
                            let event = |n: u32| {
                                let mut payload = json!({ "data": { "ticketCreated": {
                                    "id": n.to_string(),
                                    "org": message["payload"]["variables"]["org"],
                                } } });
                                if n == 2 && query.contains("failing") {
                                    payload["errors"] = json!([{ "message": "no subject" }]);
                                }
                                json!({ "id": id, "type": "next", "payload": payload })
                            };
                            if query.contains("ticketCreated") {
                                for n in 1..=3 {
                                    // The client may have gone after it had enough.
                                    let _ = ws.send(send(event(n))).await;
                                }
                            } else if query.contains("once") {
                                ws.send(send(event(1))).await.unwrap();
                                ws.send(send(json!({ "id": id, "type": "complete" })))
                                    .await
                                    .unwrap();
                            } else if query.contains("refused") {
                                ws.send(send(json!({ "id": id, "type": "error",
                                    "payload": [{ "message": "not allowed" }] })))
                                    .await
                                    .unwrap();
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (port, seen)
}

#[tokio::test]
async fn a_subscription_collects_events_through_the_connection() {
    let Some(h) = harness().await else { return };
    let (port, seen) = ws_server().await;
    let url = format!("http://localhost:{port}/graphql");
    h.add_api_url("live", &url, "gql-123", true).await;
    // At most two events: the server's third isn't waited for.
    let (_, run) = h
        .run(
            h.client,
            r#"    - id: watch
      type: graphql.request
      api: live
      with:
        query: "subscription($org: ID!) { ticketCreated(org: $org) { id } }"
        variables: { org: "acme" }
        subscription: { events: 2, seconds: 10 }
  outputs:
    out: "{{ steps.watch.output }}"
"#,
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let out = &run.outputs.unwrap()["out"];
    assert_eq!(out["count"], 2, "{out}");
    assert_eq!(out["ended"], "events");
    assert_eq!(out["events"][1]["ticketCreated"]["id"], "2");
    assert_eq!(out["events"][0]["ticketCreated"]["org"], "acme");
    let log = std::mem::take(&mut *seen.lock().unwrap());
    // The connection's credentials, in the handshake; no persisted query.
    assert!(log.iter().all(|m| m["auth"] == TOKEN), "{log:?}");
    let types: Vec<_> = log.iter().map(|m| m["message"]["type"].clone()).collect();
    assert_eq!(
        types[..2],
        [json!("connection_init"), json!("subscribe")],
        "{log:?}"
    );
    assert!(log[1]["message"]["payload"].get("extensions").is_none());

    // The server ending it; the init payload; a URL of its own.
    let (_, run) = h
        .run(
            h.client,
            &format!(
                r#"    - id: watch
      type: graphql.request
      with:
        url: ws://localhost:{port}/graphql
        headers: {{ Authorization: "{TOKEN}" }}
        query: "subscription {{ once {{ id }} }}"
        subscription: {{ events: 5, init: {{ authToken: secret }} }}
  outputs:
    out: "{{{{ steps.watch.output }}}}"
"#
            ),
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let out = &run.outputs.unwrap()["out"];
    assert_eq!(
        (out["count"].clone(), out["ended"].clone()),
        (json!(1), json!("complete"))
    );
    let log = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(
        log[0]["message"]["payload"],
        json!({ "authToken": "secret" })
    );

    // Nothing comes: the events so far, when the time's up.
    let started = Instant::now();
    let (_, run) = h
        .run(
            h.client,
            "    - { id: watch, type: graphql.request, api: live, with: { query: \"subscription { quiet }\", subscription: { seconds: 1 } } }\n  outputs:\n    out: \"{{ steps.watch.output }}\"\n",
        )
        .await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let out = &run.outputs.unwrap()["out"];
    assert_eq!(
        (out["count"].clone(), out["ended"].clone()),
        (json!(0), json!("time"))
    );
    assert!(started.elapsed() < Duration::from_secs(8));
}

#[tokio::test]
async fn subscription_errors_and_the_egress_policy_fail_the_step() {
    let Some(h) = harness().await else { return };
    let (port, seen) = ws_server().await;
    h.add_api_url(
        "live",
        &format!("http://localhost:{port}/graphql"),
        "gql-123",
        false,
    )
    .await;
    let step = |query: &str, extra: &str| {
        format!(
            "    - {{ id: watch, type: graphql.request, api: live, with: {{ query: \"{query}\", subscription: {{ events: 3{extra} }} }} }}\n"
        )
    };
    // The server refusing it.
    let (id, run) = h.run(h.client, &step("subscription { refused }", "")).await;
    assert_eq!(run.status, RunStatus::Failed);
    let error = h.step_error(id, "watch").await;
    assert_eq!(error["kind"], "graphql", "{error}");
    assert_eq!(error["errors"][0]["message"], "not allowed");
    // An event with errors fails it, unless they're allowed.
    let failing = "subscription failing { ticketCreated { id } }";
    let (id, _) = h.run(h.client, &step(failing, "")).await;
    let error = h.step_error(id, "watch").await;
    assert_eq!(error["errors"][0]["message"], "no subject", "{error}");
    let allowed = format!(
        "    - {{ id: watch, type: graphql.request, api: live, with: {{ query: \"{failing}\", allow_errors: true, subscription: {{ events: 3 }} }} }}\n  outputs:\n    out: \"{{{{ steps.watch.output }}}}\"\n"
    );
    let (_, run) = h.run(h.client, &allowed).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert_eq!(
        run.outputs.unwrap()["out"]["errors"][0]["message"],
        "no subject"
    );
    // The wrong credentials: the handshake is refused.
    let (id, _) = h
        .run(
            h.client,
            &format!(
                "    - {{ id: watch, type: graphql.request, with: {{ url: \"ws://localhost:{port}/\", headers: {{ Authorization: nope }}, query: \"subscription {{ once }}\", subscription: {{}} }} }}\n"
            ),
        )
        .await;
    let error = h.step_error(id, "watch").await;
    assert_eq!(
        (error["kind"].clone(), error["status"].clone()),
        (json!("http"), json!(401)),
        "{error}"
    );
    // 127.0.0.1 isn't an allowed private host here: nothing is sent.
    seen.lock().unwrap().clear();
    let (id, _) = h
        .run(
            h.client,
            &format!(
                "    - {{ id: watch, type: graphql.request, with: {{ url: \"ws://127.0.0.1:{port}/\", query: \"subscription {{ once }}\", subscription: {{}} }} }}\n"
            ),
        )
        .await;
    assert_eq!(h.step_error(id, "watch").await["kind"], "egress");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_subscription_is_tried_from_the_editor_within_tighter_bounds() {
    let Some(h) = harness().await else { return };
    let (port, seen) = ws_server().await;
    let url = format!("http://localhost:{port}/graphql");
    h.add_api_url("live", &url, "gql-123", false).await;
    // Through the API's connection, as the step would run (sc-392).
    let tried = h
        .engine
        .try_graphql_subscription(
            h.client,
            &json!({ "api": "live",
                     "query": "subscription($org: ID!) { ticketCreated(org: $org) { id } }",
                     "variables": { "org": "acme" },
                     "subscription": { "events": 2, "seconds": 60 } }),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tried["count"], 2, "{tried}");
    assert_eq!(tried["ended"], "events");
    assert_eq!(tried["events"][0]["ticketCreated"]["org"], "acme");
    assert!(tried["millis"].is_u64());
    let log = std::mem::take(&mut *seen.lock().unwrap());
    assert!(log.iter().all(|m| m["auth"] == TOKEN), "{log:?}");

    // Bounds past a try's are cut down, not refused.
    let tried = h
        .engine
        .try_graphql_subscription(
            h.client,
            &json!({ "api": "live", "query": "subscription { once { id } }",
                     "subscription": { "events": 5000 } }),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tried["ended"], "complete", "{tried}");

    // Only subscriptions: a query or a mutation is never sent.
    seen.lock().unwrap().clear();
    for query in [
        "{ ticket(id: 1) { id } }",
        "mutation { close(id: 1) { id } }",
        "subscription { a } query { b }",
    ] {
        let refused = h
            .engine
            .try_graphql_subscription(
                h.client,
                &json!({ "api": "live", "query": query, "subscription": {} }),
            )
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(refused["kind"], "definition", "{refused}");
    }
    assert!(seen.lock().unwrap().is_empty());

    // Not a subscription step at all.
    let refused = h
        .engine
        .try_graphql_subscription(
            h.client,
            &json!({ "api": "live", "query": "subscription { a }" }),
        )
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(refused["kind"], "definition");

    // A URL of its own, under the egress policy: 127.0.0.1 isn't allowed.
    let blocked = h
        .engine
        .try_graphql_subscription(
            h.client,
            &json!({ "url": format!("ws://127.0.0.1:{port}/"), "query": "subscription { once }",
                     "subscription": {} }),
        )
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(blocked["kind"], "egress", "{blocked}");
    assert!(seen.lock().unwrap().is_empty());
}
