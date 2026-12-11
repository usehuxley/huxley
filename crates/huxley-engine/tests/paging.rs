//! Paging (ADR-128): `paginate` on `http.request` and `graphql.request`,
//! and `each_page`, against mock APIs that page as real ones do:
//! `ConnectWise` PSA (`page`/`pageSize`, a `Link` header, forward-only
//! `pageId`), `ImmyBot` (`skip`/`take` with a `count`), a search that takes
//! its cursor in a POST body, and a GraphQL API with relay `pageInfo`.

#![allow(clippy::cast_possible_truncation)] // small numbers in a mock server

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json as AxumJson;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use uuid::Uuid;

#[derive(Default)]
struct Mock {
    /// Every page asked for, as `<api> <where>`.
    calls: Vec<String>,
    /// Fail the next request for this page of `/flaky`.
    fail_page: Option<u64>,
}

type Shared = Arc<Mutex<Mock>>;

/// Five tickets, ids 1–5.
const TICKETS: u64 = 5;

fn port(headers: &HeaderMap) -> String {
    headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.rsplit(':').next())
        .unwrap_or_default()
        .to_owned()
}

fn number(q: &HashMap<String, String>, key: &str, default: u64) -> u64 {
    q.get(key).map_or(default, |v| v.parse().unwrap())
}

/// `ConnectWise` PSA's tickets: navigable paging (`page`, `pageSize`) with
/// a `Link` header, or forward-only (`pagination-type: forward-only`) by
/// `pageId`, the last id seen. The body is a bare array.
async fn cw_tickets(
    State(m): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let size = number(&q, "pageSize", 25);
    let base = format!("http://localhost:{}/cw/tickets", port(&headers));
    let forward = headers
        .get("pagination-type")
        .is_some_and(|v| v == "forward-only");
    let (ids, next) = if forward {
        let after = number(&q, "pageId", 0);
        m.lock().unwrap().calls.push(format!("cw pageId={after}"));
        let ids: Vec<u64> = (after + 1..=TICKETS).take(size as usize).collect();
        let last = ids.last().copied().unwrap_or(TICKETS);
        let next = (last < TICKETS).then(|| format!("{base}?pageSize={size}&pageId={last}"));
        (ids, next)
    } else {
        let page = number(&q, "page", 1);
        m.lock().unwrap().calls.push(format!("cw page={page}"));
        let ids: Vec<u64> = (1..=TICKETS)
            .skip(((page - 1) * size) as usize)
            .take(size as usize)
            .collect();
        let next =
            (page * size < TICKETS).then(|| format!("{base}?page={}&pageSize={size}", page + 1));
        (ids, next)
    };
    let body: Vec<Json> = ids.iter().map(|id| json!({ "id": id })).collect();
    let mut response = AxumJson(json!(body)).into_response();
    if let Some(next) = next {
        let link = format!("<{next}>; rel=\"next\", <{base}?page=99>; rel=\"last\"");
        response.headers_mut().insert("link", link.parse().unwrap());
    }
    response
}

/// `ImmyBot`'s computers: `skip` and `take`, with how many in all.
async fn immy_computers(
    State(m): State<Shared>,
    Query(q): Query<HashMap<String, String>>,
) -> AxumJson<Json> {
    let skip = number(&q, "skip", 0);
    let take = number(&q, "take", 50);
    m.lock()
        .unwrap()
        .calls
        .push(format!("immy skip={skip} take={take}"));
    let results: Vec<Json> = (1..=TICKETS)
        .skip(skip as usize)
        .take(take as usize)
        .map(|id| json!({ "id": id, "computerName": format!("PC-{id}") }))
        .collect();
    AxumJson(json!({ "count": TICKETS, "results": results }))
}

/// A search taking its cursor in the POST body; two hits a page.
async fn search(State(m): State<Shared>, AxumJson(body): AxumJson<Json>) -> AxumJson<Json> {
    assert_eq!(body["q"], "printer", "the request's own fields stay");
    let after: u64 = body["cursor"]
        .as_str()
        .map_or(0, |c| c.trim_start_matches('c').parse().unwrap());
    m.lock()
        .unwrap()
        .calls
        .push(format!("search after={after}"));
    let hits: Vec<u64> = (after + 1..=TICKETS).take(2).collect();
    let last = hits.last().copied().unwrap_or(TICKETS);
    AxumJson(json!({
        "hits": hits,
        "next_cursor": format!("c{last}"),
        "has_more": last < TICKETS,
    }))
}

/// A GraphQL connection with relay `pageInfo`; two nodes a page.
async fn graphql(State(m): State<Shared>, AxumJson(request): AxumJson<Json>) -> AxumJson<Json> {
    let after: u64 = request["variables"]["after"]
        .as_str()
        .map_or(0, |c| c.trim_start_matches('n').parse().unwrap());
    assert_eq!(request["variables"]["state"], "OPEN");
    m.lock()
        .unwrap()
        .calls
        .push(format!("graphql after={after}"));
    let nodes: Vec<u64> = (after + 1..=TICKETS).take(2).collect();
    let last = nodes.last().copied().unwrap_or(TICKETS);
    AxumJson(json!({ "data": { "repository": { "issues": {
        "nodes": nodes.iter().map(|n| json!({ "number": n })).collect::<Vec<_>>(),
        "pageInfo": { "endCursor": format!("n{last}"), "hasNextPage": last < TICKETS },
    } } } }))
}

/// Page numbers, two items a page, six in all; fails a page when told to.
async fn flaky(State(m): State<Shared>, Query(q): Query<HashMap<String, String>>) -> Response {
    let page = number(&q, "page", 1);
    let mut m = m.lock().unwrap();
    m.calls.push(format!("flaky page={page}"));
    if m.fail_page == Some(page) {
        m.fail_page = None;
        return (StatusCode::BAD_GATEWAY, "down for a moment").into_response();
    }
    let items: Vec<u64> = (1..=6).skip(((page - 1) * 2) as usize).take(2).collect();
    AxumJson(json!({ "items": items })).into_response()
}

/// A next page on another host.
async fn elsewhere(headers: HeaderMap) -> AxumJson<Json> {
    AxumJson(
        json!({ "value": [1], "next": format!("http://127.0.0.1:{}/elsewhere", port(&headers)) }),
    )
}

async fn mock_server() -> (u16, Shared) {
    let mock: Shared = Arc::default();
    let app = axum::Router::new()
        .route("/cw/tickets", get(cw_tickets))
        .route("/immy/computers/paged", get(immy_computers))
        .route("/search", post(search))
        .route("/graphql", post(graphql))
        .route("/flaky", get(flaky))
        .route("/elsewhere", get(elsewhere))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (port, mock)
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    org: Uuid,
    port: u16,
    mock: Shared,
}

fn engine(pools: &TestPools) -> Engine {
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    Engine::with_config(pools.app.clone(), crypto, &config)
}

async fn harness() -> Option<Harness> {
    let db = isolated("paging").await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let org = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) \
         VALUES ($1, $2, 'provider', $3, '')",
    )
    .bind(org)
    .bind(root)
    .bind(unique("paging"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (port, mock) = mock_server().await;
    Some(Harness {
        _db: db,
        pools,
        org,
        port,
        mock,
    })
}

impl Harness {
    async fn start(&self, engine: &Engine, steps: &str) -> Uuid {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{}\n  outputs:\n    out: \"{{{{ steps.list.output }}}}\"\n",
            steps.replace("PORT", &self.port.to_string())
        );
        let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: self.org,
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

    async fn finish(&self, engine: &Engine, id: Uuid) -> (RunStatus, Json) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            engine.drain("paging-test", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, outputs.or(error).unwrap_or_default());
            }
            assert!(Instant::now() < deadline, "run didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Runs `steps` (YAML, indented for `spec.steps`, `PORT` for the mock's
    /// port) and returns the status and `steps.list.output` (or the error).
    async fn run(&self, steps: &str) -> (RunStatus, Json) {
        let engine = engine(&self.pools);
        let id = self.start(&engine, steps).await;
        let (status, out) = self.finish(&engine, id).await;
        let out = if status == RunStatus::Succeeded {
            out["out"].clone()
        } else {
            out
        };
        (status, out)
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.mock.lock().unwrap().calls)
    }

    async fn output(&self, id: Uuid, key: &str) -> Option<Json> {
        sqlx::query_scalar(
            "SELECT output FROM step_runs WHERE run_id = $1 AND step_key = $2 AND NOT superseded",
        )
        .bind(id)
        .bind(key)
        .fetch_optional(&self.pools.owner)
        .await
        .unwrap()
        .flatten()
    }

    async fn attempts(&self, id: Uuid, key: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM step_runs WHERE run_id = $1 AND step_key = $2")
            .bind(id)
            .bind(key)
            .fetch_one(&self.pools.owner)
            .await
            .unwrap()
    }
}

fn ids(out: &Json) -> Vec<u64> {
    out["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_u64().or_else(|| i.as_u64()).unwrap())
        .collect()
}

#[tokio::test]
async fn connectwise_psa_pages_by_number_link_header_and_page_id() {
    let Some(h) = harness().await else { return };
    // Page numbers: stops at the short third page.
    let (status, out) = h
        .run(
            "    - id: list
      type: http.request
      with: { url: \"http://localhost:PORT/cw/tickets\", query: { conditions: \"closedFlag=false\" } }
      paginate: { style: page, param: page, page_size: 2, size_param: pageSize }",
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(ids(&out), vec![1, 2, 3, 4, 5]);
    assert_eq!(
        (out["pages"].clone(), out["truncated"].clone()),
        (json!(3), json!(false))
    );
    assert_eq!(h.calls(), ["cw page=1", "cw page=2", "cw page=3"]);

    // The Link header.
    let (status, out) = h
        .run(
            "    - id: list
      type: http.request
      with: { url: \"http://localhost:PORT/cw/tickets\", query: { pageSize: 2 } }
      paginate: { style: link_header }",
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(ids(&out), vec![1, 2, 3, 4, 5]);
    assert_eq!(h.calls().len(), 3);

    // Forward-only: a header on every request, and pageId in the next link.
    let (status, out) = h
        .run(
            "    - id: list
      type: http.request
      with: { url: \"http://localhost:PORT/cw/tickets\", query: { pageSize: 2 } }
      paginate: { style: link_header, headers: { pagination-type: forward-only } }",
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(ids(&out), vec![1, 2, 3, 4, 5]);
    assert_eq!(h.calls(), ["cw pageId=0", "cw pageId=2", "cw pageId=4"]);

    // At most max_pages: it says it stopped early.
    let (status, out) = h
        .run(
            "    - id: list
      type: http.request
      with: { url: \"http://localhost:PORT/cw/tickets\", query: { pageSize: 2 } }
      paginate: { style: link_header }
      max_pages: 2",
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(
        (out["pages"].clone(), out["truncated"].clone()),
        (json!(2), json!(true))
    );
    assert_eq!(ids(&out), vec![1, 2, 3, 4]);
    h.calls();
}

#[tokio::test]
async fn immybot_offsets_stop_at_the_count() {
    let Some(h) = harness().await else { return };
    let step = |size: u32| {
        format!(
            "    - id: list
      type: http.request
      with: {{ url: \"http://localhost:PORT/immy/computers/paged\" }}
      paginate: {{ style: offset, param: skip, limit_param: take, page_size: {size}, total: count, items: results }}"
        )
    };
    let (status, out) = h.run(&step(2)).await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(ids(&out), vec![1, 2, 3, 4, 5]);
    assert_eq!(
        h.calls(),
        [
            "immy skip=0 take=2",
            "immy skip=2 take=2",
            "immy skip=4 take=2"
        ]
    );
    // A full page that's all of them: no extra call for an empty page.
    let (status, out) = h.run(&step(5)).await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(out["pages"], 1);
    assert_eq!(h.calls(), ["immy skip=0 take=5"]);
}

#[tokio::test]
async fn cursors_in_a_post_body_and_graphql_relay() {
    let Some(h) = harness().await else { return };
    let (status, out) = h
        .run(
            "    - id: list
      type: http.request
      with: { method: POST, url: \"http://localhost:PORT/search\", body: { q: printer } }
      paginate: { style: cursor, cursor: next_cursor, body_field: cursor, items: hits, has_more: has_more }",
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(out["items"], json!([1, 2, 3, 4, 5]));
    assert_eq!(
        h.calls(),
        ["search after=0", "search after=2", "search after=4"]
    );

    let (status, out) = h
        .run(
            "    - id: list
      type: graphql.request
      with:
        url: \"http://localhost:PORT/graphql\"
        query: \"query($after: String, $state: String) { repository { issues(first: 2, after: $after, states: [$state]) { nodes { number } pageInfo { endCursor hasNextPage } } } }\"
        variables: { state: OPEN }
      paginate: { style: relay, page_info: data.repository.issues.pageInfo, items: data.repository.issues.nodes }",
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    let numbers: Vec<u64> = out["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, vec![1, 2, 3, 4, 5]);
    assert_eq!(
        h.calls(),
        ["graphql after=0", "graphql after=2", "graphql after=4"]
    );
}

#[tokio::test]
async fn next_pages_must_stay_on_the_first_requests_server() {
    let Some(h) = harness().await else { return };
    let (status, error) = h
        .run(
            "    - id: list
      type: http.request
      with: { url: \"http://localhost:PORT/elsewhere\" }
      paginate: { style: next_url, next: next, items: value }",
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(
        error
            .to_string()
            .contains("isn't on the connection's server"),
        "{error}"
    );
}

const EACH_PAGE: &str = "    - id: list
      type: http.request
      with: { url: \"http://localhost:PORT/cw/tickets\", query: { pageSize: 2 } }
      paginate: { style: link_header }
      each_page:
        - id: count
          type: transform
          output: \"{{ page.number }}:{{ page.items | length }}\"
        - id: first
          type: transform
          output: \"{{ page.items[0].id }}\"";

#[tokio::test]
async fn each_page_runs_its_steps_once_a_page_and_keeps_no_items() {
    let Some(h) = harness().await else { return };
    let engine = engine(&h.pools);
    let id = h.start(&engine, EACH_PAGE).await;
    let (status, out) = h.finish(&engine, id).await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(
        out["out"],
        json!({ "pages": 3, "items_seen": 5, "truncated": false })
    );
    assert_eq!(h.calls().len(), 3);
    for (page, expected) in [(0, "1:2"), (1, "2:2"), (2, "3:1")] {
        assert_eq!(
            h.output(id, &format!("count[{page}]")).await,
            Some(json!(expected))
        );
    }
    assert_eq!(h.output(id, "first[2]").await, Some(json!(5)));
    // Each page's fetch keeps where the next page is, not its items.
    let fetched = h.output(id, "list#page[0]").await.unwrap();
    assert!(fetched.get("items").is_none(), "{fetched}");
    assert_eq!(fetched["count"], 2);
    assert!(fetched["next"]["url"].as_str().unwrap().contains("page=2"));
    assert_eq!(
        h.output(id, "list#page[2]").await.unwrap()["next"],
        Json::Null
    );
}

#[tokio::test]
async fn each_page_carries_on_after_a_worker_restarts() {
    let Some(h) = harness().await else { return };
    // One worker takes the run part of the way: until the second page's
    // fetch is recorded.
    let first = engine(&h.pools);
    let id = h.start(&first, EACH_PAGE).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.output(id, "list#page[1]").await.is_none() {
        first.drain("worker-a", 1).await.unwrap();
        assert!(Instant::now() < deadline, "the second page never came");
    }
    drop(first);
    // Another (a restart: nothing in memory) finishes it from the journal.
    let second = engine(&h.pools);
    let (status, out) = h.finish(&second, id).await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    assert_eq!(
        out["out"],
        json!({ "pages": 3, "items_seen": 5, "truncated": false })
    );
    // No page was fetched twice, and no page's steps ran twice.
    assert_eq!(h.calls(), ["cw page=1", "cw page=2", "cw page=3"]);
    for page in 0..3 {
        assert_eq!(h.attempts(id, &format!("count[{page}]")).await, 1);
    }
}

#[tokio::test]
async fn a_failed_page_resumes_from_that_page() {
    let Some(h) = harness().await else { return };
    h.mock.lock().unwrap().fail_page = Some(3);
    let engine = engine(&h.pools);
    let id = h
        .start(
            &engine,
            "    - id: list
      type: http.request
      with: { url: \"http://localhost:PORT/flaky\" }
      paginate: { style: page, param: page, page_size: 2, items: items }
      max_pages: 5000
      each_page:
        - id: sum
          type: transform
          output: \"{{ page.items | sum }}\"",
        )
        .await;
    let (status, error) = h.finish(&engine, id).await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.to_string().contains("502"), "{error}");
    assert_eq!(h.calls(), ["flaky page=1", "flaky page=2", "flaky page=3"]);

    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(engine.resume_run(&mut tx, id).await.unwrap());
    tx.commit().await.unwrap();
    let (status, out) = h.finish(&engine, id).await;
    assert_eq!(status, RunStatus::Succeeded, "{out}");
    // Only the failed page was fetched again; the next page is empty.
    assert_eq!(h.calls(), ["flaky page=3", "flaky page=4"]);
    assert_eq!(
        out["out"],
        json!({ "pages": 4, "items_seen": 6, "truncated": false })
    );
    assert_eq!(h.attempts(id, "sum[0]").await, 1);
    assert_eq!(h.output(id, "sum[2]").await, Some(json!(11)));
}

#[test]
fn each_page_needs_paginate_and_keeps_its_steps_to_itself() {
    let doc = |steps: &str| {
        format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{steps}\n"
        )
    };
    let err = huxley_hwf::parse_yaml(&doc("    - id: list
      type: http.request
      with: { url: \"https://x\" }
      each_page: [{ id: a, type: transform, output: 1 }]"))
    .unwrap_err()
    .to_string();
    assert!(err.contains("needs paginate"), "{err}");
    let err = huxley_hwf::parse_yaml(&doc("    - id: list
      type: http.request
      with: { url: \"https://x\" }
      paginate: { style: link_header }
      max_pages: 500"))
    .unwrap_err()
    .to_string();
    assert!(err.contains("from 1 to 100"), "{err}");
    // With each_page, many more pages are fine.
    let ok = huxley_hwf::parse_yaml(&doc("    - id: list
      type: http.request
      with: { url: \"https://x\" }
      paginate: { style: link_header }
      max_pages: 10000
      each_page: [{ id: a, type: transform, output: \"{{ page.items }}\" }]"));
    assert!(ok.is_ok(), "{ok:?}");
    // Expressions: page is in scope inside, and the page's steps aren't
    // readable after it.
    let workflow = ok.unwrap();
    let problems = huxley_expr::check_workflow(&huxley_expr::Engine::new(), &workflow);
    assert!(problems.is_empty(), "{problems:?}");
    let later = huxley_hwf::parse_yaml(&doc("    - id: list
      type: http.request
      with: { url: \"https://x\" }
      paginate: { style: link_header }
      each_page: [{ id: a, type: transform, output: 1 }]
    - id: after
      type: transform
      output: \"{{ steps.a.output }}\""))
    .unwrap();
    let problems = huxley_expr::check_workflow(&huxley_expr::Engine::new(), &later);
    assert!(
        problems.iter().any(|p| p.message.contains("once per page")),
        "{problems:?}"
    );
}
