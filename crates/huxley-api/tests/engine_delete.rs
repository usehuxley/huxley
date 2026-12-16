//! Deleting workflows, forms, scripts and snippets over HTTP, against a
//! real PostgreSQL: what uses an item stops it going, and naming what.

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

const PASSWORD: &str = "engine delete passphrase";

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
    let app = router(AppState::new(
        pools.app.clone(),
        auth,
        crypto(&pools),
        config,
    ));
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("Del"),
    )
    .await
    .unwrap()
    .id;
    let email = format!("{}@example.com", unique("del").replace(' ', "."));
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Delete User", PASSWORD)
        .await
        .unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let owner = huxley_testkit::sign_in(&app, &email, PASSWORD).await;
    Some(Setup {
        pools,
        app,
        org,
        owner,
    })
}

impl Setup {
    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", &self.owner);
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

    /// Makes a workflow from its steps (and triggers); publishes it unless
    /// `draft_only`. Returns its id.
    async fn workflow(&self, key: &str, steps: Value, triggers: Value, draft_only: bool) -> String {
        let doc = json!({
            "apiVersion": "usehuxley.io/v1",
            "kind": "Workflow",
            "metadata": { "key": key, "name": format!("Flow {key}") },
            "spec": { "triggers": triggers, "steps": steps }
        });
        let (status, made) = self
            .call(
                "POST",
                "/api/v1/workflows",
                Some(json!({ "orgId": self.org, "document": doc })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        let id = made["id"].as_str().unwrap().to_owned();
        if !draft_only {
            let (status, body) = self
                .call(
                    "POST",
                    &format!("/api/v1/workflows/{id}/publish"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        id
    }

    async fn make(&self, uri: &str, body: Value) -> String {
        let (status, made) = self.call("POST", uri, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().unwrap().to_owned()
    }

    async fn delete(&self, kind: &str, id: &str) -> (StatusCode, Value) {
        self.call("DELETE", &format!("/api/v1/{kind}/{id}"), None)
            .await
    }

    async fn archive(&self, kind: &str, id: &str) {
        let (status, body) = self
            .call("POST", &format!("/api/v1/{kind}/{id}/archive"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn audited(&self, action: &str, id: &str) -> bool {
        let id: Uuid = id.parse().unwrap();
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM audit_events WHERE action = $1 AND target_id = $2)",
        )
        .bind(action)
        .bind(id)
        .fetch_one(&self.pools.owner)
        .await
        .unwrap()
    }
}

fn transform() -> Value {
    json!([{ "id": "hi", "type": "transform", "output": "hi" }])
}

/// What a refusal says uses the item: (kind, name, draft).
fn used_by(problem: &Value) -> Vec<(String, String, bool)> {
    problem["usedBy"]
        .as_array()
        .unwrap_or_else(|| panic!("no usedBy: {problem}"))
        .iter()
        .map(|u| {
            (
                u["kind"].as_str().unwrap().to_owned(),
                u["name"].as_str().unwrap().to_owned(),
                u["draft"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn workflows_called_as_sub_workflows_stay() {
    let Some(s) = setup().await else { return };
    let child = s.workflow("child", transform(), json!([]), false).await;
    let parent = s
        .workflow(
            "parent",
            json!([{ "id": "sub", "type": "subworkflow", "workflow": "child" }]),
            json!([]),
            false,
        )
        .await;
    let (status, problem) = s.delete("workflows", &child).await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert!(problem["type"].as_str().unwrap().ends_with("/in-use"));
    assert_eq!(
        used_by(&problem),
        [("workflow".into(), "Flow parent".into(), false)]
    );
    assert!(
        problem["detail"]
            .as_str()
            .unwrap()
            .contains("workflow Flow parent (calls it as a sub-workflow)"),
        "{problem}"
    );

    // Only a draft calling it still counts, and says so.
    let other = s.workflow("other", transform(), json!([]), false).await;
    let drafter = s
        .workflow(
            "drafter",
            json!([{ "id": "sub", "type": "subworkflow", "workflow": "other" }]),
            json!([]),
            true,
        )
        .await;
    let (status, problem) = s.delete("workflows", &other).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        used_by(&problem),
        [("workflow".into(), "Flow drafter".into(), true)]
    );

    // Archived callers don't count; a workflow calling itself doesn't stop it.
    s.archive("workflows", &parent).await;
    assert_eq!(
        s.delete("workflows", &child).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        s.delete("workflows", &drafter).await.0,
        StatusCode::NO_CONTENT
    );
    let looping = s
        .workflow(
            "looping",
            json!([{ "id": "again", "type": "subworkflow", "workflow": "looping" }]),
            json!([]),
            true,
        )
        .await;
    assert_eq!(
        s.delete("workflows", &looping).await.0,
        StatusCode::NO_CONTENT
    );

    // Gone, and audited.
    let (status, _) = s
        .call("GET", &format!("/api/v1/workflows/{child}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(s.delete("workflows", &child).await.0, StatusCode::NOT_FOUND);
    assert!(s.audited("workflow.deleted", &child).await);
}

#[tokio::test]
async fn form_triggers_keep_both_the_form_and_its_workflow() {
    let Some(s) = setup().await else { return };
    let form = s
        .make(
            "/api/v1/forms",
            json!({ "orgId": s.org, "publish": true, "form": {
                "key": "new-user", "name": "New user",
                "schema": { "type": "object", "properties": { "name": { "type": "string" } } } } }),
        )
        .await;
    let workflow = s
        .workflow(
            "onboard",
            transform(),
            json!([{ "type": "form", "form": "new-user" }]),
            false,
        )
        .await;

    // The workflow has an active form trigger: it stays.
    let (status, problem) = s.delete("workflows", &workflow).await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert_eq!(
        used_by(&problem),
        [("form".into(), "New user".into(), false)]
    );
    // The form starts a workflow: it stays.
    let (status, problem) = s.delete("forms", &form).await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert_eq!(
        used_by(&problem),
        [("workflow".into(), "Flow onboard".into(), false)]
    );

    // Archiving the workflow switches its trigger off: both can go.
    s.archive("workflows", &workflow).await;
    assert_eq!(s.delete("forms", &form).await.0, StatusCode::NO_CONTENT);
    assert_eq!(
        s.delete("workflows", &workflow).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(s.audited("form.deleted", &form).await);
}

#[tokio::test]
async fn workflows_with_runs_going_stay() {
    let Some(s) = setup().await else { return };
    let id = s.workflow("busy", transform(), json!([]), false).await;
    // Queued: nothing drains the engine here.
    let (status, run) = s
        .call(
            "POST",
            &format!("/api/v1/workflows/{id}/runs"),
            Some(json!({ "inputs": {} })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    let (status, problem) = s.delete("workflows", &id).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        problem["detail"]
            .as_str()
            .unwrap()
            .contains("1 run still going"),
        "{problem}"
    );
}

#[tokio::test]
async fn scripts_workflows_run_stay() {
    let Some(s) = setup().await else { return };
    let script = s
        .make(
            "/api/v1/scripts",
            json!({ "orgId": s.org, "publish": true, "script": {
                "key": "hello", "name": "Hello", "language": "python", "source": "result = 1" } }),
        )
        .await;
    let workflow = s
        .workflow(
            "runner",
            json!([{ "id": "go", "type": "script", "script": "hello" }]),
            json!([]),
            false,
        )
        .await;
    let (status, problem) = s.delete("scripts", &script).await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert_eq!(
        used_by(&problem),
        [("workflow".into(), "Flow runner".into(), false)]
    );

    // Built-in scripts stay whatever uses them.
    let builtin = s
        .make(
            "/api/v1/scripts",
            json!({ "orgId": s.org, "script": {
                "key": "builtin", "name": "Built in", "language": "python", "source": "x = 1" } }),
        )
        .await;
    sqlx::query("UPDATE scripts SET system = true WHERE id = $1::uuid")
        .bind(&builtin)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let (status, problem) = s.delete("scripts", &builtin).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(problem["detail"].as_str().unwrap().contains("Built-in"));

    // A pack that installed it forgets it once it's gone.
    sqlx::query(
        "INSERT INTO pack_installs (id, org_id, pack_key, name, version, trust, items, item_tags) \
         VALUES ($1, $2, 'acme/hello', 'Hello', '1.0.0', 'unsigned', $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(s.org)
    .bind(json!({ "scripts": { "hello": script }, "workflows": { "runner": workflow } }))
    .bind(json!({ "scripts/hello": ["ops"] }))
    .execute(&s.pools.owner)
    .await
    .unwrap();
    s.archive("workflows", &workflow).await;
    assert_eq!(s.delete("scripts", &script).await.0, StatusCode::NO_CONTENT);
    let (items, tags): (Value, Value) = sqlx::query_as(
        "SELECT items, item_tags FROM pack_installs WHERE org_id = $1 AND pack_key = 'acme/hello'",
    )
    .bind(s.org)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        items,
        json!({ "scripts": {}, "workflows": { "runner": workflow } })
    );
    assert_eq!(tags, json!({}));
    assert!(s.audited("script.deleted", &script).await);
}

#[tokio::test]
async fn snippets_read_by_workflows_or_snippets_stay() {
    let Some(s) = setup().await else { return };
    let snippet = |key: &str, content: &str| {
        json!({ "orgId": s.org, "publish": true, "snippet": {
            "key": key, "name": format!("Snippet {key}"), "format": "text", "content": content } })
    };
    let footer = s
        .make("/api/v1/snippets", snippet("footer", "Thanks"))
        .await;
    let email = s
        .make(
            "/api/v1/snippets",
            snippet("email", "Hello\n{{ snippet('footer') }}"),
        )
        .await;
    let workflow = s
        .workflow(
            "mailer",
            json!([{ "id": "body", "type": "transform", "output": "{{ snippet('footer') }}" }]),
            json!([]),
            false,
        )
        .await;
    let (status, problem) = s.delete("snippets", &footer).await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert_eq!(
        used_by(&problem),
        [
            ("workflow".into(), "Flow mailer".into(), false),
            ("snippet".into(), "Snippet email".into(), false)
        ]
    );
    assert_eq!(
        s.delete("workflows", &workflow).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(s.delete("snippets", &email).await.0, StatusCode::NO_CONTENT);
    // A snippet that only mentions the key isn't reading it.
    let mention = s
        .make("/api/v1/snippets", snippet("mention", "see footer"))
        .await;
    assert_eq!(
        s.delete("snippets", &footer).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        s.delete("snippets", &mention).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(s.audited("snippet.deleted", &footer).await);
}
