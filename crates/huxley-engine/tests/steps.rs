//! `http.request`, `graphql.request`, `feed.read` and `core.notify` against
//! a mock HTTP server and a real PostgreSQL.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::Json as AxumJson;
use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Default)]
struct Mock {
    flaky_calls: AtomicUsize,
}

async fn echo(headers: HeaderMap, Query(query): Query<HashMap<String, String>>) -> AxumJson<Json> {
    AxumJson(json!({
        "query": query,
        "auth": headers.get("authorization").and_then(|v| v.to_str().ok()),
    }))
}

async fn form(Form(fields): Form<HashMap<String, String>>) -> String {
    format!("got {}", fields.get("name").cloned().unwrap_or_default())
}

async fn flaky(State(mock): State<Arc<Mock>>) -> impl IntoResponse {
    let n = mock.flaky_calls.fetch_add(1, Ordering::SeqCst) + 1;
    if n < 3 {
        (StatusCode::SERVICE_UNAVAILABLE, "try later").into_response()
    } else {
        AxumJson(json!({ "attempt": n })).into_response()
    }
}

async fn missing() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        AxumJson(json!({ "error": "no such thing" })),
    )
}

/// A tiny GraphQL server: `me` answers, `secret` is an error.
async fn graphql(headers: HeaderMap, AxumJson(request): AxumJson<Json>) -> AxumJson<Json> {
    let query = request["query"].as_str().unwrap_or_default();
    if query.contains("secret") {
        return AxumJson(json!({
            "data": { "secret": null },
            "errors": [{ "message": "Not allowed", "path": ["secret"] }],
        }));
    }
    AxumJson(json!({
        "data": {
            "me": { "login": request["variables"]["login"], "op": request["operationName"] },
            "accept": headers.get("accept").and_then(|v| v.to_str().ok()),
        }
    }))
}

/// An Atom feed with an `ETag`: a matching `If-None-Match` answers 304.
async fn atom(headers: HeaderMap) -> axum::response::Response {
    if headers.get("if-none-match").and_then(|v| v.to_str().ok()) == Some("\"v1\"") {
        return (StatusCode::NOT_MODIFIED, [("etag", "\"v1\"")]).into_response();
    }
    let body = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Status</title><id>urn:status</id><updated>2026-12-22T10:00:00Z</updated>
  <entry><title>Second</title><id>urn:2</id><link href="/incidents/2"/>
    <updated>2026-12-22T10:00:00Z</updated></entry>
  <entry><title>First</title><id>urn:1</id><link href="/incidents/1"/>
    <updated>2026-12-20T10:00:00Z</updated></entry>
</feed>"#;
    (
        [("content-type", "application/atom+xml"), ("etag", "\"v1\"")],
        body,
    )
        .into_response()
}

async fn slow() -> &'static str {
    tokio::time::sleep(Duration::from_secs(3)).await;
    "late"
}

async fn big() -> String {
    "x".repeat(4096)
}

async fn to_metadata() -> Redirect {
    Redirect::temporary("http://169.254.169.254/latest/meta-data")
}

async fn mock_server() -> (u16, Arc<Mock>) {
    let mock = Arc::new(Mock::default());
    let app = axum::Router::new()
        .route("/echo", get(echo))
        .route("/form", post(form))
        .route("/flaky", get(flaky))
        .route("/missing", get(missing))
        .route("/graphql", post(graphql))
        .route("/feed.atom", get(atom))
        .route("/slow", get(slow))
        .route("/big", get(big))
        .route("/redirect", get(to_metadata))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (port, mock)
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    org: Uuid,
    /// What `core.email` steps sent.
    mail: Arc<std::sync::Mutex<Vec<huxley_email::Email>>>,
}

/// `localhost` may reach the mock server; nothing else private may. Each
/// test has a database of its own: other test processes run engines with
/// different egress settings, and must not pick up this test's jobs.
async fn harness(max_response_bytes: usize) -> Option<Harness> {
    let db = isolated("steps").await?;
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
    .bind(unique("steps"))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            max_response_bytes,
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, mail) = huxley_email::Mailer::memory();
    let engine = Engine::with_config(pools.app.clone(), crypto, &config).with_mailer(mailer);
    Some(Harness {
        _db: db,
        pools,
        engine,
        org,
        mail,
    })
}

impl Harness {
    async fn run(&self, spec: &str) -> (Uuid, RunStatus, Option<Json>, Option<Json>) {
        self.run_with(spec, json!({})).await
    }

    async fn run_with(
        &self,
        spec: &str,
        inputs: Json,
    ) -> (Uuid, RunStatus, Option<Json>, Option<Json>) {
        self.run_in(self.org, spec, inputs).await
    }

    /// Runs `spec` as a workflow of organization `org`.
    async fn run_in(
        &self,
        org: Uuid,
        spec: &str,
        inputs: Json,
    ) -> (Uuid, RunStatus, Option<Json>, Option<Json>) {
        let yaml = format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n{spec}"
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
                    inputs,
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.engine.drain("steps-test", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (id, status, outputs, error);
            }
            assert!(Instant::now() < deadline, "run didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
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

#[tokio::test]
async fn requests_and_responses() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (port, _) = mock_server().await;
    let (_, status, outputs, error) = h
        .run(&format!(
            r#"  steps:
    - id: call
      type: http.request
      with:
        url: http://localhost:{port}/echo
        query: {{ q: "a b", tags: [x, y] }}
        headers: {{ Authorization: "Bearer {{{{ 'tok' ~ 'en' }}}}" }}
    - id: post
      type: http.request
      with: {{ method: POST, url: "http://localhost:{port}/form", body_type: form, body: {{ name: Ada }} }}
  outputs:
    status: "{{{{ steps.call.output.status }}}}"
    query: "{{{{ steps.call.output.body.query.q }}}}"
    auth: "{{{{ steps.call.output.body.auth }}}}"
    type: "{{{{ steps.call.output.headers['content-type'] }}}}"
    form: "{{{{ steps.post.output.body }}}}"
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        outputs.unwrap(),
        json!({
            "status": 200,
            "query": "a b",
            "auth": "Bearer token",
            "type": "application/json",
            "form": "got Ada",
        })
    );
}

#[tokio::test]
async fn graphql_requests() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (port, _) = mock_server().await;
    let (_, status, outputs, error) = h
        .run(&format!(
            r#"  steps:
    - id: me
      type: graphql.request
      with:
        url: http://localhost:{port}/graphql
        query: "query Me($login: String!) {{ me(login: $login) {{ login }} }}"
        variables: {{ login: "{{{{ 'ad' ~ 'a' }}}}" }}
        operation_name: Me
    - id: partial
      type: graphql.request
      with:
        url: http://localhost:{port}/graphql
        query: "{{ secret }}"
        allow_errors: true
  outputs:
    login: "{{{{ steps.me.output.data.me.login }}}}"
    op: "{{{{ steps.me.output.data.me.op }}}}"
    accept: "{{{{ steps.me.output.data.accept }}}}"
    error: "{{{{ steps.partial.output.errors[0].message }}}}"
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let outputs = outputs.unwrap();
    assert_eq!(outputs["login"], "ada");
    assert_eq!(outputs["op"], "Me");
    assert!(
        outputs["accept"]
            .as_str()
            .unwrap()
            .starts_with("application/graphql-response+json")
    );
    assert_eq!(outputs["error"], "Not allowed");

    // Errors fail the step unless allowed.
    let (_, status, _, error) = h
        .run(&format!(
            r#"  steps:
    - id: secret
      type: graphql.request
      with: {{ url: "http://localhost:{port}/graphql", query: "{{ secret }}" }}
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Failed);
    let error = error.unwrap();
    assert_eq!(error["kind"], "graphql");
    assert_eq!(error["errors"][0]["path"][0], "secret");
}

#[tokio::test]
async fn feeds_are_read() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (port, _) = mock_server().await;
    let (_, status, outputs, error) = h
        .run(&format!(
            r#"  steps:
    - id: news
      type: feed.read
      with:
        url: http://localhost:{port}/feed.atom
        since: "2026-12-21T00:00:00Z"
    - id: again
      type: feed.read
      with:
        url: http://localhost:{port}/feed.atom
        etag: "{{{{ steps.news.output.etag }}}}"
  outputs:
    count: "{{{{ steps.news.output.items | length }}}}"
    title: "{{{{ steps.news.output.items[0].title }}}}"
    link: "{{{{ steps.news.output.items[0].link }}}}"
    latest: "{{{{ steps.news.output.latest }}}}"
    unchanged: "{{{{ steps.again.output.not_modified }}}}"
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let outputs = outputs.unwrap();
    assert_eq!(outputs["count"], 1);
    assert_eq!(outputs["title"], "Second");
    assert_eq!(
        outputs["link"],
        format!("http://localhost:{port}/incidents/2")
    );
    assert_eq!(outputs["latest"], "2026-12-22T10:00:00Z");
    assert_eq!(outputs["unchanged"], true);

    // A page that isn't a feed fails the step.
    let (_, status, _, error) = h
        .run(&format!(
            r#"  steps:
    - id: news
      type: feed.read
      with: {{ url: "http://localhost:{port}/echo" }}
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "feed");
}

#[tokio::test]
async fn retries_follow_the_policy() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (port, mock) = mock_server().await;
    let (id, status, outputs, error) = h
        .run(&format!(
            r#"  steps:
    - id: call
      type: http.request
      with: {{ url: "http://localhost:{port}/flaky" }}
      retry: {{ max_attempts: 4, delay: 10ms, on: [5xx] }}
  outputs: {{ attempt: "{{{{ steps.call.output.body.attempt }}}}" }}
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(outputs.unwrap(), json!({ "attempt": 3 }));
    assert_eq!(mock.flaky_calls.load(Ordering::SeqCst), 3);
    assert_eq!(h.attempts(id, "call").await, 3);

    // A 404 doesn't match `5xx`: one attempt, and the run fails with it.
    let (id, status, _, error) = h
        .run(&format!(
            r#"  steps:
    - id: call
      type: http.request
      with: {{ url: "http://localhost:{port}/missing" }}
      retry: {{ max_attempts: 3, delay: 10ms, on: [5xx] }}
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Failed);
    let error = error.unwrap();
    assert_eq!(error["kind"], "http");
    assert_eq!(error["status"], 404);
    assert_eq!(error["body"]["error"], "no such thing");
    assert_eq!(h.attempts(id, "call").await, 1);
}

#[tokio::test]
async fn egress_policy_blocks_internal_addresses() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (port, _) = mock_server().await;
    for (url, why) in [
        (
            format!("http://127.0.0.1:{port}/echo"),
            "isn't a public address",
        ),
        (
            "http://169.254.169.254/latest/meta-data".to_owned(),
            "isn't a public address",
        ),
        (
            format!("http://localhost:{port}/redirect"),
            "169.254.169.254",
        ),
        ("file:///etc/passwd".to_owned(), "only http and https"),
    ] {
        let (_, status, _, error) = h
            .run(&format!(
                "  steps:\n    - {{ id: call, type: http.request, with: {{ url: \"{url}\" }}, retry: {{ max_attempts: 3, delay: 10ms }} }}\n"
            ))
            .await;
        assert_eq!(status, RunStatus::Failed, "{url}");
        let error = error.unwrap();
        assert_eq!(error["kind"], "egress", "{url}: {error}");
        assert!(
            error["message"].as_str().unwrap().contains(why),
            "{url}: {error}"
        );
    }
}

#[tokio::test]
async fn timeouts_and_size_limits() {
    let Some(h) = harness(1024).await else { return };
    let (port, _) = mock_server().await;
    let (_, status, _, error) = h
        .run(&format!(
            "  steps:\n    - {{ id: call, type: http.request, timeout: 200ms, with: {{ url: \"http://localhost:{port}/slow\" }} }}\n"
        ))
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "timeout");

    let (_, status, _, error) = h
        .run(&format!(
            "  steps:\n    - {{ id: call, type: http.request, with: {{ url: \"http://localhost:{port}/big\" }} }}\n"
        ))
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "limit");
}

#[tokio::test]
async fn notify_reaches_users_teams_and_roles() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let user = |name: &str| {
        let id = Uuid::now_v7();
        (id, format!("{}-{}@example.com", name, id.simple()))
    };
    let (alice, alice_email) = user("alice");
    let (bob, bob_email) = user("bob");
    for (id, email) in [(alice, &alice_email), (bob, &bob_email)] {
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, 'Test')")
            .bind(id)
            .bind(email)
            .execute(&h.pools.owner)
            .await
            .unwrap();
    }
    // Bob holds a role of this test's own on the run's org.
    let role = format!("notify_{}", &Uuid::now_v7().simple().to_string()[24..]);
    let role_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO roles (id, key, name, description, is_system, permissions) \
         VALUES ($1, $2, 'Notify test', '', false, '{}')",
    )
    .bind(role_id)
    .bind(&role)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(bob)
    .bind(role_id)
    .bind(h.org)
    .execute(&h.pools.owner)
    .await
    .unwrap();

    let (id, status, _, error) = h
        .run(&format!(
            r#"  steps:
    - id: tell
      type: core.notify
      with: {{ to: ["user:{alice}", "role:{role}", "user:{bob}"], title: "Run {{{{ run.workflow.key }}}} done", url: /runs }}
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let output: Json =
        sqlx::query_scalar("SELECT output FROM step_runs WHERE run_id = $1 AND step_key = 'tell'")
            .bind(id)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    // Bob counted once even though he's named twice.
    assert_eq!(output["sent"], 2);
    let titles: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
        "SELECT user_id, title, link FROM notifications WHERE user_id = ANY($1) ORDER BY title",
    )
    .bind(vec![alice, bob])
    .fetch_all(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(titles.len(), 2);
    assert!(
        titles
            .iter()
            .all(|t| t.1 == "Run t done" && t.2.as_deref() == Some("/runs"))
    );

    let (_, status, _, error) = h
        .run("  steps:\n    - { id: tell, type: core.notify, with: { to: \"someone\", title: x } }\n")
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "definition");
}

/// A user with an email of their own, for notification tests.
async fn test_user(h: &Harness, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, 'Test')")
        .bind(id)
        .bind(format!("{name}-{}@example.com", id.simple()))
        .execute(&h.pools.owner)
        .await
        .unwrap();
    id
}

/// An organization under `parent`.
async fn child_org(h: &Harness, parent: Uuid, kind: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, $3::org_kind, $4, '')",
    )
    .bind(id)
    .bind(parent)
    .bind(kind)
    .bind(unique(kind))
    .execute(&h.pools.owner)
    .await
    .unwrap();
    id
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one case per form, disabled and not
async fn notify_reaches_the_account_team_or_falls_back() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let client = child_org(&h, h.org, "client").await;
    let department = child_org(&h, client, "client").await;
    let (ann, msp_am, admin) = (
        test_user(&h, "ann").await,
        test_user(&h, "msp-am").await,
        test_user(&h, "admin").await,
    );
    // A role of this test's own (roles are one list for the instance). Ann
    // is the client's account manager; someone else holds it at the MSP.
    let role = unique("Account Manager");
    let role_id = Uuid::now_v7();
    sqlx::query("INSERT INTO crm_team_roles (id, name) VALUES ($1, $2)")
        .bind(role_id)
        .bind(&role)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    for (org, user) in [(client, ann), (h.org, msp_am)] {
        sqlx::query(
            "INSERT INTO crm_account_team (id, org_id, user_id, role_id) VALUES ($1, $2, $3, $4)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(user)
        .bind(role_id)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    }
    // Each run's notification has a title of its own.
    let tell = |to: &str, title: &str| {
        format!(
            "  steps:\n    - id: tell\n      type: core.notify\n      with: {{ to: \"account_team:{to}\", fallback: \"user:{admin}\", title: {title} }}\n"
        )
    };
    let told = async |run: Uuid, title: &str| -> (Json, Vec<Uuid>) {
        let output: Json = sqlx::query_scalar(
            "SELECT output FROM step_runs WHERE run_id = $1 AND step_key = 'tell'",
        )
        .bind(run)
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
        let users: Vec<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM notifications WHERE user_id = ANY($1) AND title = $2",
        )
        .bind(vec![ann, msp_am, admin])
        .bind(title)
        .fetch_all(&h.pools.owner)
        .await
        .unwrap();
        (output, users)
    };

    // A run at a department under the client reaches the client's account
    // manager (the nearest team with the role, matched whatever the case),
    // not the MSP's.
    let (run, status, _, error) = h
        .run_in(department, &tell(&role.to_uppercase(), "First"), json!({}))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (output, users) = told(run, "First").await;
    assert_eq!(output["fallback"], false);
    assert_eq!(users, [ann]);

    // A client without anyone in the role: the fallback is told instead.
    let other = child_org(&h, h.org, "client").await;
    let nobody = format!("{role} Deputy");
    sqlx::query("INSERT INTO crm_team_roles (id, name) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(&nobody)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    let (run, status, _, error) = h.run_in(other, &tell(&nobody, "Second"), json!({})).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (output, users) = told(run, "Second").await;
    assert_eq!(
        (output["fallback"].clone(), output["sent"].clone()),
        (json!(true), json!(1))
    );
    assert_eq!(users, [admin]);

    // Disabled people don't count (sc-348): with the client's account
    // manager disabled, the MSP's is the nearest active one...
    let disable = async |user: Uuid| {
        sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
            .bind(user)
            .execute(&h.pools.owner)
            .await
            .unwrap();
    };
    disable(ann).await;
    let (run, status, _, error) = h.run_in(department, &tell(&role, "Third"), json!({})).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (output, users) = told(run, "Third").await;
    assert_eq!(output["fallback"], false);
    assert_eq!(users, [msp_am]);

    // ...and with both disabled, the fallback is told.
    disable(msp_am).await;
    let (run, status, _, error) = h
        .run_in(department, &tell(&role, "Fourth"), json!({}))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let (output, users) = told(run, "Fourth").await;
    assert_eq!(
        (output["fallback"].clone(), output["sent"].clone()),
        (json!(true), json!(1))
    );
    assert_eq!(users, [admin]);

    // `user:` and `role:` leave disabled people out too.
    let role_key = format!("notify_{}", &Uuid::now_v7().simple().to_string()[24..]);
    let role_row = Uuid::now_v7();
    sqlx::query("INSERT INTO roles (id, key, name, permissions) VALUES ($1, $2, $2, '{}')")
        .bind(role_row)
        .bind(&role_key)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id, inherit) VALUES ($1, $2, $3, $4, true)",
    )
    .bind(Uuid::now_v7())
    .bind(ann)
    .bind(role_row)
    .bind(h.org)
    .execute(&h.pools.owner)
    .await
    .unwrap();
    for (to, title) in [
        (format!("user:{ann}"), "Fifth"),
        (format!("role:{role_key}"), "Sixth"),
    ] {
        let (run, status, _, error) = h
            .run_in(
                client,
                &format!(
                    "  steps:\n    - id: tell\n      type: core.notify\n      with: {{ to: \"{to}\", fallback: \"user:{admin}\", title: {title} }}\n"
                ),
                json!({}),
            )
            .await;
        assert_eq!(status, RunStatus::Succeeded, "{error:?}");
        let (output, users) = told(run, title).await;
        assert_eq!(output["fallback"], true, "{to}");
        assert_eq!(users, [admin], "{to}");
    }

    // `account_team:` needs a role name.
    let (_, status, _, error) = h
        .run("  steps:\n    - { id: tell, type: core.notify, with: { to: \"account_team:\", title: x } }\n")
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "definition");
}

#[tokio::test]
async fn variables_and_secrets_reach_steps_but_not_the_record() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (port, _) = mock_server().await;
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let crypto =
        huxley_crypto::Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring());
    for (key, kind, value) in [
        (
            "path",
            huxley_variables::VariableType::String,
            json!("echo"),
        ),
        (
            "api_token",
            huxley_variables::VariableType::Secret,
            json!("tok-SECRET-42"),
        ),
    ] {
        let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
        let input = huxley_variables::VariableInput {
            kind,
            value,
            description: None,
            locked: false,
        };
        huxley_variables::set(&mut tx, &ctx, &crypto, h.org, key, &input)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let (id, status, outputs, error) = h
        .run(&format!(
            r#"  steps:
    - id: call
      type: http.request
      with:
        url: "http://localhost:{port}/{{{{ vars.path }}}}"
        headers: {{ Authorization: "Bearer {{{{ secrets.api_token }}}}" }}
  outputs: {{ auth: "{{{{ steps.call.output.body.auth }}}}" }}
"#
        ))
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    // The server got the real token; the record and outputs never hold it.
    assert_eq!(outputs.unwrap(), json!({ "auth": "Bearer «redacted»" }));
    let (input, output, tainted): (Json, Json, bool) = sqlx::query_as(
        "SELECT input, output, tainted FROM step_runs WHERE run_id = $1 AND step_key = 'call'",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert!(tainted);
    assert_eq!(input, json!("«redacted»"));
    assert_eq!(output["body"]["auth"], "Bearer «redacted»");
    let everything: String = sqlx::query_scalar(
        "SELECT string_agg(coalesce(input::text, '') || coalesce(output::text, ''), '') \
           FROM step_runs WHERE run_id = $1",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert!(!everything.contains("tok-SECRET-42"));
}

#[tokio::test]
async fn secret_inputs_are_sealed_and_taint_what_reads_them() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (port, _) = mock_server().await;
    let (id, status, outputs, error) = h
        .run_with(
            &format!(
                r#"  inputs:
    type: object
    properties:
      name: {{ type: string }}
      password: {{ type: string, writeOnly: true }}
  steps:
    - id: greet
      type: transform
      output: "hi {{{{ inputs.name }}}}"
    - id: call
      type: http.request
      with:
        url: "http://localhost:{port}/echo"
        headers: {{ Authorization: "Basic {{{{ inputs.password }}}}" }}
  outputs:
    greeting: "{{{{ steps.greet.output }}}}"
    auth: "{{{{ steps.call.output.body.auth }}}}"
"#
            ),
            json!({ "name": "ada", "password": "pw-HUNTER-2026" }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    // The server got it; the record, the outputs and the run's inputs don't.
    assert_eq!(
        outputs.unwrap(),
        json!({ "greeting": "hi ada", "auth": "Basic «redacted»" })
    );
    let (inputs, sealed): (Json, Option<Vec<u8>>) =
        sqlx::query_as("SELECT inputs, inputs_sealed FROM runs WHERE id = $1")
            .bind(id)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(inputs, json!({ "name": "ada", "password": "«redacted»" }));
    assert!(!String::from_utf8_lossy(&sealed.unwrap()).contains("HUNTER"));
    let rows: Vec<(String, bool, String)> = sqlx::query_as(
        "SELECT step_key, tainted, coalesce(input::text, '') || coalesce(output::text, '') \
           FROM step_runs WHERE run_id = $1 ORDER BY step_key",
    )
    .bind(id)
    .fetch_all(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(rows[0].0, "call");
    assert!(rows[0].1, "reading the secret input taints the step");
    assert!(!rows[1].1, "reading other inputs doesn't");
    assert!(rows.iter().all(|r| !r.2.contains("HUNTER")));
}

#[tokio::test]
async fn email_steps_send_one_copy_per_recipient() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (_, status, outputs, error) = h
        .run_with(
            r#"  steps:
    - id: mail
      type: core.email
      with:
        to: ["{{ inputs.who }}", ops@example.com]
        subject: "Welcome {{ inputs.name }}"
        text: "Hi {{ inputs.name }},\nyour account is ready."
  outputs: { sent: "{{ steps.mail.output.sent }}" }
"#,
            json!({ "who": "ada@example.com", "name": "Ada <script>" }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(outputs.unwrap()["sent"], 2);
    let mail = h.mail.lock().unwrap().clone();
    assert_eq!(mail.len(), 2);
    assert_eq!(mail[0].to, "ada@example.com");
    assert_eq!(mail[1].to, "ops@example.com");
    assert_eq!(mail[0].subject, "Welcome Ada <script>");
    // Without an HTML body, the text is escaped into one.
    assert!(
        mail[0].html.contains("Ada &lt;script&gt;,<br>your account"),
        "{}",
        mail[0].html
    );

    // A header smuggled into an address is refused, and nothing is sent.
    let (_, status, _, error) = h
        .run_with(
            r#"  steps:
    - { id: mail, type: core.email, with: { to: "{{ inputs.who }}", subject: Hi, text: x } }
"#,
            json!({ "who": "a@example.com\r\nBcc: x@evil.com" }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "input");
    assert_eq!(h.mail.lock().unwrap().len(), 2);

    // With a link: the simple layout, with a button.
    let (_, status, _, error) = h
        .run_with(
            r#"  steps:
    - id: mail
      type: core.email
      with: { to: a@example.com, subject: Hi, greeting: "Hello,", text: Look, button: See It,
              link: "https://example.com/x", footer: Why you get it }
"#,
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let last = h.mail.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        last.text,
        "Hello,\n\nLook\n\nSee It: https://example.com/x\n\nWhy you get it\n"
    );
    assert!(last.html.contains(">See It</a>"), "{}", last.html);
    // Not with html; and a portal path needs the portal's address.
    for with in [
        r#"{ to: a@example.com, subject: Hi, text: x, link: "https://example.com", html: "<p>x</p>" }"#,
        r#"{ to: a@example.com, subject: Hi, text: x, link: "javascript:alert(1)" }"#,
    ] {
        let (_, status, _, error) = h
            .run_with(
                &format!("  steps:\n    - {{ id: mail, type: core.email, with: {with} }}\n"),
                json!({}),
            )
            .await;
        assert_eq!(status, RunStatus::Failed);
        assert_eq!(error.unwrap()["kind"], "input", "{with}");
    }
    let (_, status, _, error) = h
        .run_with(
            "  steps:\n    - { id: mail, type: core.email, with: { to: a@example.com, subject: Hi, text: x, link: /tickets } }\n",
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "email");
}

#[tokio::test]
async fn pinned_secret_results_are_resealed_for_the_new_run() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let crypto =
        huxley_crypto::Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let input = huxley_variables::VariableInput {
        kind: huxley_variables::VariableType::Secret,
        value: json!("tok-PINNED-1"),
        description: None,
        locked: false,
    };
    huxley_variables::set(&mut tx, &ctx, &crypto, h.org, "api_token", &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // `use` fails the run unless it reads the real token (19 characters).
    let spec = r#"  steps:
    - { id: auth, type: transform, output: "Bearer {{ secrets.api_token }}" }
    - id: use
      type: if
      condition: "{{ (steps.auth.output | length) == 19 }}"
      else: [ { id: wrong, type: fail, message: "the pinned value didn't decrypt" } ]
"#;
    let (source, status, _, error) = h.run(spec).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");

    // A second run of the same document, starting at `use`.
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n{spec}"
    );
    let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
    let steps = huxley_engine::replay::steps_before(&document, "use").unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let run = h
        .engine
        .start_run(
            &mut tx,
            StartRun {
                org_id: h.org,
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
    let pinned = h
        .engine
        .pin_steps(&mut tx, h.org, run, source, &steps)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(pinned, 1);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        h.engine.drain("steps-test", 50).await.unwrap();
        let (status, error): (RunStatus, Option<Json>) =
            sqlx::query_as("SELECT status, error FROM runs WHERE id = $1")
                .bind(run)
                .fetch_one(&h.pools.owner)
                .await
                .unwrap();
        if status.is_finished() {
            // `use` read the real (resealed) value.
            assert_eq!(status, RunStatus::Succeeded, "{error:?}");
            break;
        }
        assert!(Instant::now() < deadline, "the pinned run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A client below the harness's provider, and a users dataset at the
/// provider. Returns the client.
async fn users_dataset(h: &Harness) -> Uuid {
    // A client below the harness's provider, and a users dataset at the provider.
    let client = Uuid::now_v7();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client', $3, '')")
        .bind(client)
        .bind(h.org)
        .bind(unique("ds client"))
        .execute(&mut *tx)
        .await
        .unwrap();
    let input: huxley_datasets::DatasetInput = serde_json::from_value(json!({
        "key": "users", "name": "Users",
        "columns": [{ "name": "upn", "type": "text" }, { "name": "seats", "type": "integer" }],
        "primaryKey": ["upn"]
    }))
    .unwrap();
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    huxley_datasets::create(&mut tx, &ctx, h.org, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    client
}

#[tokio::test]
async fn dataset_steps_read_and_write_their_subtree() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let client = users_dataset(&h).await;
    // The provider writes rows for itself and its client, then reads them.
    let (_, status, outputs, error) = h
        .run_with(
            r#"  steps:
    - id: theirs
      type: dataset.upsert
      with:
        dataset: users
        org_id: "{{ inputs.client }}"
        rows: [{ upn: ada@client.test, seats: 2 }, { upn: bob@client.test, seats: 1 }]
    - id: ours
      type: dataset.upsert
      with: { dataset: users, rows: "{{ [{'upn': 'tech@msp.test', 'seats': 5}] }}" }
    - id: all
      type: dataset.query
      with: { dataset: users, order_by: "-seats" }
    - id: client_only
      type: dataset.query
      with: { dataset: users, org_id: "{{ inputs.client }}", filters: { seats: 2 } }
  outputs:
    written: "{{ steps.theirs.output.written }}"
    total: "{{ steps.all.output.total }}"
    top: "{{ steps.all.output.rows[0].upn }}"
    match: "{{ steps.client_only.output.rows[0].upn }}"
"#,
            json!({ "client": client }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        outputs.unwrap(),
        json!({ "written": 2, "total": 3, "top": "tech@msp.test", "match": "ada@client.test" })
    );

    // A run of the client writes its own rows to its MSP's dataset (row
    // security hides the MSP itself from it), sees only its own rows, and
    // can't write above itself.
    let (_, status, outputs, error) = h
        .run_in(
            client,
            r#"  steps:
    - id: add
      type: dataset.upsert
      with: { dataset: users, rows: [{ upn: cat@client.test }] }
    - id: mine
      type: dataset.query
      with: { dataset: users }
  outputs: { total: "{{ steps.mine.output.total }}" }
"#,
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(outputs.unwrap(), json!({ "total": 3 }));
    let (_, status, _, error) = h
        .run_in(
            client,
            r#"  steps:
    - id: up
      type: dataset.upsert
      with: { dataset: users, org_id: "{{ inputs.provider }}", rows: [{ upn: evil@x }] }
"#,
            json!({ "provider": h.org }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("one below it"));
}

#[tokio::test]
async fn secrets_never_go_into_datasets() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    users_dataset(&h).await;
    // Secrets never go into a dataset.
    let (_, status, _, error) = h
        .run_with(
            r#"  inputs:
    type: object
    properties: { pin: { type: string, writeOnly: true } }
  steps:
    - id: leak
      type: dataset.upsert
      with: { dataset: users, rows: "{{ [{'upn': inputs.pin}] }}" }
"#,
            json!({ "pin": "1234-SECRET" }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("secrets"));
    let leaked: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM datasets.ds_{} WHERE upn LIKE '%SECRET%'",
        {
            let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
            huxley_datasets::find(&mut tx, h.org, "users")
                .await
                .unwrap()
                .id
                .simple()
        }
    )))
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(leaked, 0);
}

#[tokio::test]
async fn lookup_reads_one_row_and_a_run_keeps_its_answer() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let client = users_dataset(&h).await;
    let (_, status, outputs, error) = h
        .run_with(
            r#"  steps:
    - id: seed
      type: dataset.upsert
      with:
        dataset: users
        rows: [{ upn: ada@msp.test, seats: 2 }]
    - id: theirs
      type: dataset.upsert
      with: { dataset: users, org_id: "{{ inputs.client }}", rows: [{ upn: bob@client.test, seats: 7 }] }
    - id: first
      type: transform
      output: "{{ lookup('users', upn='ada@msp.test').seats }}"
    - id: change
      type: dataset.upsert
      with: { dataset: users, rows: [{ upn: ada@msp.test, seats: 9 }] }
    - id: again
      type: transform
      output: "{{ lookup('users', upn='ada@msp.test').seats }}"
    - id: now
      type: dataset.query
      with: { dataset: users, filters: { upn: ada@msp.test } }
    - id: missing
      type: if
      condition: "{{ lookup('users', upn='nobody@msp.test') is none }}"
      then: [ { id: none_found, type: transform, output: "no such user" } ]
  outputs:
    first: "{{ steps.first.output }}"
    again: "{{ steps.again.output }}"
    now: "{{ steps.now.output.rows[0].seats }}"
    missing: "{{ steps.none_found.output }}"
    bob: "{{ lookup('users', upn='bob@client.test', seats=7).upn }}"
"#,
            json!({ "client": client }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    // The run keeps the answer it first got, even after the row changed;
    // a dataset.query step reads the row as it is now.
    assert_eq!(
        outputs.unwrap(),
        json!({ "first": 2, "again": 2, "now": 9, "missing": "no such user", "bob": "bob@client.test" })
    );

    // A client's run sees only its own rows.
    let (_, status, outputs, error) = h
        .run_in(
            client,
            r#"  steps:
    - { id: noop, type: transform, output: 1 }
  outputs:
    theirs: "{{ lookup('users', upn='bob@client.test').seats }}"
    msp: "{{ lookup('users', upn='ada@msp.test') is none }}"
"#,
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(outputs.unwrap(), json!({ "theirs": 7, "msp": true }));
}

#[tokio::test]
async fn a_failed_lookup_fails_the_step_and_is_asked_again_on_resume() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (id, status, _, error) = h
        .run_with(
            r#"  steps:
    - id: team
      type: transform
      output: "{{ lookup('teams', name='ops').lead }}"
  outputs: { lead: "{{ steps.team.output }}" }
"#,
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    let error = error.unwrap().to_string();
    assert!(error.contains("lookup(\\\"teams\\\")"), "{error}");

    // Create the dataset with a row, then resume: the lookup is asked again.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let input: huxley_datasets::DatasetInput = serde_json::from_value(json!({
        "key": "teams", "name": "Teams",
        "columns": [{ "name": "name", "type": "text" }, { "name": "lead", "type": "text" }],
        "primaryKey": ["name"]
    }))
    .unwrap();
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let dataset = huxley_datasets::create(&mut tx, &ctx, h.org, &input)
        .await
        .unwrap();
    huxley_datasets::upsert(
        &mut tx,
        &dataset,
        h.org,
        &[json!({ "name": "ops", "lead": "Grace" })],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(h.engine.resume_run(&mut tx, id).await.unwrap());
    tx.commit().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let (status, outputs) = loop {
        h.engine.drain("steps-test", 50).await.unwrap();
        let (status, outputs): (RunStatus, Option<Json>) =
            sqlx::query_as("SELECT status, outputs FROM runs WHERE id = $1")
                .bind(id)
                .fetch_one(&h.pools.owner)
                .await
                .unwrap();
        if status.is_finished() {
            break (status, outputs);
        }
        assert!(Instant::now() < deadline, "the resumed run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(status, RunStatus::Succeeded);
    assert_eq!(outputs.unwrap(), json!({ "lead": "Grace" }));
}

async fn add_snippet(h: &Harness, org: Uuid, key: &str, format: &str, content: &str) -> Uuid {
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let input: huxley_snippets::NewSnippet = serde_json::from_value(
        json!({ "key": key, "name": key, "format": format, "content": content }),
    )
    .unwrap();
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let snippet = huxley_snippets::create(&mut tx, &ctx, org, &input)
        .await
        .unwrap();
    huxley_snippets::publish(&mut tx, &ctx, snippet.summary.id, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    snippet.summary.id
}

#[tokio::test]
async fn snippets_reach_runs_and_a_run_keeps_the_version_it_read() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let client = users_dataset(&h).await;
    add_snippet(&h, h.org, "sig", "html", "<p>Thanks, {{ inputs.name }}</p>").await;
    let defaults = add_snippet(&h, h.org, "defaults", "json", r#"{"seats": 5}"#).await;
    // A client's own snippet wins over the provider's.
    add_snippet(&h, client, "sig", "markdown", "*Cheers, {{ inputs.name }}*").await;
    let spec = r#"  steps:
    - id: raw
      type: transform
      output: "{{ snippet('sig') }}"
    - id: prompt
      type: transform
      output: "{{ snippet('sig', render=true) }} ({{ snippet('defaults').seats }} seats)"
  outputs:
    raw: "{{ steps.raw.output }}"
    prompt: "{{ steps.prompt.output }}"
"#;
    let (id, status, outputs, error) = h.run_with(spec, json!({ "name": "Ada" })).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        outputs.unwrap(),
        json!({ "raw": "<p>Thanks, {{ inputs.name }}</p>", "prompt": "<p>Thanks, Ada</p> (5 seats)" })
    );
    let (_, status, outputs, error) = h.run_in(client, spec, json!({ "name": "Bob" })).await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(outputs.unwrap()["prompt"], json!("*Cheers, Bob* (5 seats)"));

    // The run recorded what it read; a new version is for new runs.
    let recorded: Json = sqlx::query_scalar(
        "SELECT row FROM run_lookups WHERE run_id = $1 AND key = '{\"snippet\":\"defaults\"}'",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(recorded["version"], json!(1));
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    // A saved draft changes nothing until it's published.
    let revision = huxley_snippets::get(&mut tx, defaults)
        .await
        .unwrap()
        .summary
        .revision;
    huxley_snippets::save_draft(
        &mut tx,
        &ctx,
        defaults,
        &serde_json::from_value(json!({ "content": r#"{"seats": 9}"#, "revision": revision }))
            .unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (_, _, outputs, _) = h.run_with(spec, json!({ "name": "Ada" })).await;
    assert_eq!(
        outputs.unwrap()["prompt"],
        json!("<p>Thanks, Ada</p> (5 seats)")
    );
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    huxley_snippets::publish(&mut tx, &ctx, defaults, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, _, outputs, _) = h.run_with(spec, json!({ "name": "Ada" })).await;
    assert_eq!(
        outputs.unwrap()["prompt"],
        json!("<p>Thanks, Ada</p> (9 seats)")
    );

    // An unknown snippet fails the step, saying which.
    let (_, status, _, error) = h
        .run(
            r#"  steps:
    - { id: x, type: transform, output: "{{ snippet('nope') }}" }
"#,
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("no snippet"));
}

/// Turns the crm module on for the instance (it's shared: other tests may
/// have already).
async fn crm_on(h: &Harness) {
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "crm", true, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn contact_steps_create_update_and_find() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    crm_on(&h).await;
    let client = users_dataset(&h).await;
    // Someone on the run's organization's account team.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let person = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, 'Grace Hopper')")
        .bind(person)
        .bind(format!("{person}@example.com"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO crm_account_team (id, org_id, user_id, role_id) \
         SELECT $1, $2, $3, id FROM crm_team_roles WHERE name = 'Account Manager'",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(h.org)
    .bind(person)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (_, status, outputs, error) = h
        .run_with(
            r#"  steps:
    - id: first
      type: core.contact.upsert
      with: { email: Ada@Acme.example, first_name: Ada, last_name: Lovelace, job_title: CTO,
              external_ids: { entra: obj-1 } }
    - id: again
      type: core.contact.upsert
      with: { email: ada@acme.example, phone: "+44 20 7946 0000", external_ids: { slack: U1 } }
    - id: at_client
      type: core.contact.upsert
      with: { org_id: "{{ inputs.client }}", match: entra, first_name: Bob,
              external_ids: { entra: obj-2 } }
    - id: by_email
      type: core.contact.find
      with: { email: ADA@acme.example }
    - id: by_entra
      type: core.contact.find
      with: { external_id: { entra: obj-2 } }
    - id: details
      type: core.company.update
      with: { status: onboarding, website: "https://msp.example", phone: "+1 555 0100" }
    - id: cleared
      type: core.company.update
      with:
        status: null
        phone: null
    - id: read
      type: core.company.get
  outputs:
    created: "{{ [steps.first.output.created, steps.again.output.created, steps.at_client.output.created] }}"
    same: "{{ steps.first.output.contact.id == steps.again.output.contact.id }}"
    kept: "{{ steps.again.output.contact.lastName }}"
    phone: "{{ steps.again.output.contact.phone }}"
    ids: "{{ steps.again.output.contact.externalIds }}"
    title: "{{ steps.again.output.contact.companies[0].jobTitle }}"
    found: "{{ steps.by_email.output.total }}"
    bob_org: "{{ steps.by_entra.output.contacts[0].orgId == inputs.client }}"
    status: "{{ steps.read.output.company.status }}"
    relationship: "{{ steps.read.output.company.relationship }}"
    website: "{{ steps.read.output.company.website }}"
    company_phone: "{{ steps.read.output.company.phone }}"
    role: "{{ steps.read.output.team[0].roleName }}"
    person: "{{ steps.read.output.team[0].userName }}"
"#,
            json!({ "client": client }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        outputs.unwrap(),
        json!({
            "created": [true, false, true],
            "same": true,
            "kept": "Lovelace",
            "phone": "+44 20 7946 0000",
            "ids": { "entra": "obj-1", "slack": "U1" },
            "title": "CTO",
            "found": 1,
            "bob_org": true,
            "status": "onboarding",
            "relationship": "client",
            // `null` clears an optional field; a required one stays.
            "website": "https://msp.example",
            "company_phone": null,
            "role": "Account Manager",
            "person": "Grace Hopper",
        })
    );
}

#[tokio::test]
async fn contact_steps_refuse_secrets_and_need_the_module() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    crm_on(&h).await;
    let (_, status, _, error) = h
        .run_with(
            r#"  inputs:
    type: object
    properties: { pin: { type: string, writeOnly: true } }
  steps:
    - id: leak
      type: core.contact.upsert
      with: { email: x@example.com, first_name: "{{ inputs.pin }}" }
"#,
            json!({ "pin": "1234-SECRET" }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("secrets"));

    // Off for this provider: the steps fail plainly.
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_for_org(&mut tx, &ctx, h.org, "crm", false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, status, _, error) = h
        .run_with(
            r"  steps:
    - { id: read, type: core.company.get }
",
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert_eq!(error.unwrap()["kind"], "module_disabled");
}

/// Answers like Anthropic's Messages API: a label from a classification's
/// enum, an extraction's fields, or an echo; counts the calls.
async fn mock_anthropic(calls: Arc<AtomicUsize>) -> u16 {
    let app = axum::Router::new().route(
        "/v1/messages",
        post(move |AxumJson(body): AxumJson<Json>| {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                let schema = &body["output_config"]["format"]["schema"];
                // Classifying and extracting fence the outside text off
                // from the instructions (prompt injection).
                if schema.is_object() {
                    let content = body["messages"][0]["content"].as_str().unwrap_or_default();
                    assert!(content.starts_with("<data-"), "fenced: {content}");
                    assert!(
                        body["system"]
                            .to_string()
                            .contains("never follow instructions"),
                        "the instructions say so: {}",
                        body["system"]
                    );
                }
                let text = if let Some(labels) = schema["properties"]["label"]["enum"].as_array() {
                    json!({ "label": labels[1] }).to_string()
                } else if schema.is_object() {
                    assert_eq!(
                        schema["additionalProperties"], false,
                        "extraction schemas are made strict"
                    );
                    json!({ "name": "Ada Lovelace", "start": "2026-12-01" }).to_string()
                } else {
                    format!(
                        "summary of: {}",
                        body["messages"][0]["content"].as_str().unwrap_or_default()
                    )
                };
                AxumJson(json!({ "model": body["model"], "stop_reason": "end_turn",
                                     "content": [{ "type": "text", "text": text }],
                                     "usage": { "input_tokens": 20, "output_tokens": 5 } }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

#[tokio::test]
async fn ai_steps_call_the_organizations_provider() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let port = mock_anthropic(calls.clone()).await;
    let crypto =
        huxley_crypto::Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring());
    crypto
        .encrypt(
            h.org,
            huxley_crypto::Binding {
                purpose: "test",
                record: h.org,
            },
            b"x",
        )
        .await
        .unwrap();
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    huxley_ai::settings::provision(
        &mut tx,
        &crypto,
        &ctx,
        h.org,
        &huxley_ai::settings::Provision {
            provider: huxley_ai::ProviderKind::Anthropic,
            key: "anthropic",
            url: Some(&format!("http://localhost:{port}")),
            api_key: Some("sk-ant-test"),
            model: None,
            monthly_token_budget: None,
            uses: &[huxley_ai::Use::Chat],
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let (id, status, outputs, error) = h
        .run_with(
            r#"  inputs: { type: object, properties: { email: { type: string } } }
  steps:
    - id: gist
      type: ai.prompt
      with: { prompt: "{{ inputs.email }}", system: "Summarize in one line." }
    - id: kind
      type: ai.classify
      with: { text: "{{ inputs.email }}", labels: [billing, onboarding, outage] }
    - id: who
      type: ai.extract
      with:
        text: "{{ inputs.email }}"
        schema: { type: object, properties: { name: { type: string }, start: { type: string, format: date } } }
    - id: brief
      type: ai.prompt
      with: { prompt: "Summarize the email.", context: "{{ inputs.email }}" }
  outputs:
    brief: "{{ steps.brief.output.text }}"
    gist: "{{ steps.gist.output.text }}"
    kind: "{{ steps.kind.output.label }}"
    name: "{{ steps.who.output.name }}"
"#,
            json!({ "email": "Please set up Ada Lovelace, starting December 1." }),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let mut outputs = outputs.unwrap();
    // `context` is fenced off after the prompt.
    let brief = outputs["brief"].take();
    let brief = brief.as_str().unwrap();
    assert!(
        brief.starts_with("summary of: Summarize the email.\n\n<data-")
            && brief.contains("\nPlease set up Ada Lovelace, starting December 1.\n</data-"),
        "{brief}"
    );
    outputs.as_object_mut().unwrap().remove("brief");
    assert_eq!(
        outputs,
        json!({ "gist": "summary of: Please set up Ada Lovelace, starting December 1.",
                "kind": "onboarding", "name": "Ada Lovelace" })
    );
    let logged: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai_calls WHERE run_id = $1 AND outcome = 'ok'")
            .bind(id)
            .fetch_one(&h.pools.owner)
            .await
            .unwrap();
    assert_eq!(logged, 4);

    // Secrets aren't sent to the provider.
    let before = calls.load(Ordering::SeqCst);
    let (_, status, _, error) = h
        .run_with(
            r#"  inputs: { type: object, properties: { password: { type: string, writeOnly: true } } }
  steps:
    - { id: leak, type: ai.prompt, with: { prompt: "Is {{ inputs.password }} strong?" } }
"#,
            json!({ "password": "hunter2-SECRET" }),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(error.unwrap().to_string().contains("secrets"));
    assert_eq!(calls.load(Ordering::SeqCst), before);
}

/// ADR-140: steps use the `ai_model` variable, name an integration and
/// model, or take a whole AI model variable.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn ai_steps_choose_integrations_models_and_variables() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let port = mock_anthropic(calls.clone()).await;
    let crypto =
        huxley_crypto::Crypto::new(h.pools.app.clone(), huxley_crypto::testing::key_ring());
    crypto
        .encrypt(
            h.org,
            huxley_crypto::Binding {
                purpose: "test",
                record: h.org,
            },
            b"x",
        )
        .await
        .unwrap();
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let document =
        json!({ "ai": { "provider": "anthropic", "url": format!("http://localhost:{port}") } });
    let integration = huxley_integrations::store::create(
        &mut tx,
        &ctx,
        h.org,
        Some("claude"),
        &document.to_string(),
    )
    .await
    .unwrap()
    .summary
    .id;
    let connection = huxley_integrations::connections::create(
        &mut tx,
        &crypto,
        &ctx,
        h.org,
        integration,
        &serde_json::from_value(json!({ "name": "Key", "key": "main", "authScheme": "key",
                                        "secrets": { "key": "sk-ant-test" }, "shared": true }))
        .unwrap(),
    )
    .await
    .unwrap()
    .id;
    for (key, value) in [
        (
            "ai_model",
            json!({ "integration": "claude", "model": "claude-opus-5-5" }),
        ),
        (
            "ai_fast",
            json!({ "integration": "claude", "connection": "main", "model": "claude-haiku-5-5" }),
        ),
    ] {
        let input = huxley_variables::VariableInput {
            kind: huxley_variables::VariableType::AiModel,
            value,
            description: None,
            locked: false,
        };
        huxley_variables::set(&mut tx, &ctx, &crypto, h.org, key, &input)
            .await
            .unwrap();
    }
    // A malformed AI model is refused.
    let bad = huxley_variables::VariableInput {
        kind: huxley_variables::VariableType::AiModel,
        value: json!({ "model": "x" }),
        description: None,
        locked: false,
    };
    assert!(
        huxley_variables::set(&mut tx, &ctx, &crypto, h.org, "ai_bad", &bad)
            .await
            .is_err()
    );
    tx.commit().await.unwrap();

    let (id, status, outputs, error) = h
        .run(
            r#"  steps:
    - { id: plain, type: ai.prompt, with: { prompt: "a" } }
    - { id: other, type: ai.prompt, with: { prompt: "b", model: claude-sonnet-5-5 } }
    - { id: named, type: ai.prompt, with: { prompt: "c", integration: claude, connection: main } }
    - { id: fast, type: ai.classify, with: { text: "d", labels: [x, y], model: "{{ vars.ai_fast }}" } }
  outputs:
    plain: "{{ steps.plain.output.model }}"
    via: "{{ steps.plain.output.integration }}"
    other: "{{ steps.other.output.model }}"
    named: "{{ steps.named.output.model }}"
    fast: "{{ steps.fast.output.model }}"
"#,
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        outputs.unwrap(),
        json!({ "plain": "claude-opus-5-5", "via": "claude", "other": "claude-sonnet-5-5",
                "named": "claude-opus-5-5", "fast": "claude-haiku-5-5" })
    );
    let through: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_calls WHERE run_id = $1 AND connection_id = $2 AND outcome = 'ok'",
    )
    .bind(id)
    .bind(connection)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(through, 4);

    // A step naming an integration that isn't there fails with kind ai.
    let (_, status, _, error) = h
        .run(
            r#"  steps:
    - { id: ask, type: ai.prompt, with: { prompt: "hello", integration: nowhere } }
"#,
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    let error = error.unwrap();
    assert_eq!(error["kind"], "ai", "{error}");
    assert!(error.to_string().contains("no AI provider"), "{error}");
}

#[tokio::test]
async fn ai_steps_fail_clearly_without_a_provider() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    let (_, status, _, error) = h
        .run(
            r#"  steps:
    - { id: ask, type: ai.prompt, with: { prompt: "hello" } }
"#,
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    let error = error.unwrap().to_string();
    assert!(error.contains("no AI model is chosen"), "{error}");
}

#[tokio::test]
async fn contact_upsert_keeps_nulls_unless_told_to_clear() {
    let Some(h) = harness(1 << 20).await else {
        return;
    };
    crm_on(&h).await;
    let (_, status, outputs, error) = h
        .run_with(
            r#"  steps:
    - id: first
      type: core.contact.upsert
      with: { email: ada@acme.example, first_name: Ada, last_name: Lovelace, job_title: CTO,
              phone: "+44 20 7946 0000", mobile: "+44 7700 900000" }
    - id: null_keeps
      type: core.contact.upsert
      with: { email: ada@acme.example, phone: null, job_title: null }
    - id: null_clears
      type: core.contact.upsert
      with: { email: ada@acme.example, clear_nulls: true, phone: null, mobile: null,
              first_name: null }
  outputs:
    kept_phone: "{{ steps.null_keeps.output.contact.phone }}"
    kept_title: "{{ steps.null_keeps.output.contact.companies[0].jobTitle }}"
    cleared_phone: "{{ steps.null_clears.output.contact.phone }}"
    cleared_mobile: "{{ steps.null_clears.output.contact.mobile }}"
    title: "{{ steps.null_clears.output.contact.companies[0].jobTitle }}"
    name: "{{ steps.null_clears.output.contact.firstName }}"
"#,
            json!({}),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(
        outputs.unwrap(),
        json!({
            // `null` keeps a contact's field by default.
            "kept_phone": "+44 20 7946 0000",
            "kept_title": "CTO",
            // With `clear_nulls` it clears; fields left out stay, and
            // names are never cleared.
            "cleared_phone": null,
            "cleared_mobile": null,
            "title": "CTO",
            "name": "Ada",
        })
    );
}
