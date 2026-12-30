//! AI provider settings over HTTP, against a real PostgreSQL and a mock
//! Anthropic API on localhost.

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

const PASSWORD: &str = "ai api passphrase";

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
    let mut state = AppState::new(pools.app.clone(), auth, crypto(&pools), config);
    state.engine = huxley_engine::Engine::with_config(
        pools.app.clone(),
        crypto(&pools),
        &huxley_engine::EngineConfig {
            egress: huxley_engine::EgressConfig {
                private_hosts: vec!["127.0.0.1".into()],
                ..huxley_engine::EgressConfig::default()
            },
            ..huxley_engine::EngineConfig::default()
        },
    );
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

async fn mock_anthropic() -> String {
    let app = axum::Router::new().route(
        "/v1/messages",
        axum::routing::post(
            |headers: http::HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(headers["x-api-key"], "sk-ant-api-test");
                axum::Json(json!({ "model": body["model"], "stop_reason": "end_turn",
                               "content": [{ "type": "text", "text": "ready" }],
                               "usage": { "input_tokens": 9, "output_tokens": 1 } }))
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn settings_choose_the_platforms_ai_and_are_inherited() {
    let Some(s) = setup().await else { return };
    let url = mock_anthropic().await;
    let uri = format!("/api/v1/ai/settings?orgId={}", s.org);
    let (status, none) = s.call(&s.owner, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{none}");
    assert_eq!(none["chat"]["effective"], Value::Null);
    assert_eq!(none["workflowDefault"], Value::Null);

    // Only a configured AI provider can be chosen.
    let choose = |choice: Value| json!({ "orgId": s.org, "use": "chat", "choice": choice });
    let (status, problem) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/settings",
            Some(choose(json!({ "integration": "anthropic" }))),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let (status, created) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(json!({ "orgId": s.org, "provider": "anthropic", "url": url,
                         "apiKey": "sk-ant-api-test" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, set) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/settings",
            Some(choose(json!({ "integration": "anthropic" }))),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    // The default model is kept as chosen.
    assert_eq!(set["chat"]["own"]["choice"]["model"], "claude-opus-5-5");
    assert_eq!(set["chat"]["effective"]["source"], "settings");
    // Anthropic has no embeddings.
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/settings",
            Some(json!({ "orgId": s.org, "use": "embeddings",
                         "choice": { "integration": "anthropic" } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, tested) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/ai/test",
            Some(json!({ "orgId": s.org, "choice": { "integration": "anthropic" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        tested,
        json!({ "ok": true, "message": "ready", "model": "claude-opus-5-5" })
    );
    let (_, calls) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/calls?orgId={}", s.org),
            None,
        )
        .await;
    assert_eq!(calls[0]["feature"], "provider_test");
    assert_eq!(calls[0]["inputTokens"], 9);
    assert_eq!(calls[0]["integration"], "anthropic");
    assert_eq!(calls[0]["connection"], "anthropic");

    // A client below uses it.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        s.org,
        huxley_orgs::OrgKind::Client,
        &unique("AI client"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let (_, inherited) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/settings?orgId={client}"),
            None,
        )
        .await;
    assert_eq!(inherited["chat"]["own"], Value::Null);
    assert_eq!(inherited["chat"]["effective"]["orgId"], json!(s.org));

    // Others can't see or change it.
    let stranger = login(&s.app, &user(&s.pools, false).await).await;
    let (status, _) = s.call(&stranger, "GET", &uri, None).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );

    // Without a chat choice, the platform uses the workflow default.
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/ai/settings?orgId={}&use=chat", s.org),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, gone) = s.call(&s.owner, "GET", &uri, None).await;
    assert_eq!(gone["chat"]["effective"], Value::Null);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/orgs/{}/variables/ai_model", s.org),
            Some(json!({ "type": "ai_model", "value": { "integration": "anthropic", "model": "claude-haiku-5-5" } })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, fallback) = s.call(&s.owner, "GET", &uri, None).await;
    assert_eq!(fallback["chat"]["effective"]["source"], "variable");
    assert_eq!(
        fallback["workflowDefault"]["choice"]["model"],
        "claude-haiku-5-5"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_failed_run_is_explained_from_its_failed_step() {
    let Some(s) = setup().await else { return };
    // The mock answers with an explanation and keeps the prompt it got.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let kept = seen.clone();
    let mock = axum::Router::new().route(
        "/v1/messages",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let kept = kept.clone();
            async move {
                *kept.lock().unwrap() = body.to_string();
                let answer = json!({
                    "summary": "The fail step stopped the run.",
                    "cause": "The name wasn't Ok.",
                    "fixes": ["Send Ok."],
                    "confidence": "high"
                });
                axum::Json(json!({ "model": body["model"], "stop_reason": "end_turn",
                    "content": [{ "type": "text", "text": answer.to_string() }],
                    "usage": { "input_tokens": 90, "output_tokens": 20 } }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });

    let document = json!({
        "apiVersion": "usehuxley.io/v1",
        "kind": "Workflow",
        "metadata": { "key": unique("explain").replace(' ', "-").to_lowercase(), "name": "Explained" },
        "spec": { "steps": [
            { "id": "greet", "type": "transform", "output": "Hi {{ inputs.name }}" },
            { "id": "boom", "type": "fail", "message": "quota {{ inputs.name }} exceeded" }
        ] }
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
    let id = created["id"].as_str().unwrap();
    s.call(
        &s.owner,
        "POST",
        &format!("/api/v1/workflows/{id}/publish"),
        Some(json!({})),
    )
    .await;
    let (_, run) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/workflows/{id}/runs"),
            Some(json!({ "inputs": { "name": "Zed" } })),
        )
        .await;
    let run = run["id"].as_str().unwrap().to_owned();
    let engine = huxley_engine::Engine::new(s.pools.app.clone(), crypto(&s.pools));
    for _ in 0..100 {
        engine.drain("ai-test", 50).await.unwrap();
        let (_, detail) = s
            .call(&s.owner, "GET", &format!("/api/v1/runs/{run}"), None)
            .await;
        if detail["status"] == "failed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let explain = format!("/api/v1/runs/{run}/explain");

    // No provider yet: it says so.
    let (status, problem) = s.call(&s.owner, "POST", &explain, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");

    let (status, set) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(json!({ "orgId": s.org, "provider": "anthropic", "url": url,
                         "apiKey": "sk-ant-api-test" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{set}");
    let (status, set) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/settings",
            Some(
                json!({ "orgId": s.org, "use": "chat", "choice": { "integration": "anthropic" } }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let (status, explained) = s.call(&s.owner, "POST", &explain, None).await;
    assert_eq!(status, StatusCode::OK, "{explained}");
    assert_eq!(explained["summary"], "The fail step stopped the run.");
    assert_eq!(explained["fixes"], json!(["Send Ok."]));
    assert_eq!(explained["model"], "claude-opus-5-5");
    let prompt = seen.lock().unwrap().clone();
    assert!(prompt.contains("quota Zed exceeded"), "the error: {prompt}");
    assert!(prompt.contains("boom (fail)"), "the failed step: {prompt}");
    assert!(prompt.contains("<data-"), "fenced as data");
}

async fn mock_anthropic_with_models() -> String {
    let app = axum::Router::new()
        .route(
            "/v1/messages",
            axum::routing::post(
                |headers: http::HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                    assert_eq!(headers["x-api-key"], "sk-ant-api-test");
                    axum::Json(json!({ "model": body["model"], "stop_reason": "end_turn",
                                   "content": [{ "type": "text", "text": "ready" }],
                                   "usage": { "input_tokens": 9, "output_tokens": 1 } }))
                },
            ),
        )
        .route(
            "/v1/models",
            axum::routing::get(|| async {
                axum::Json(json!({ "data": [{ "id": "claude-opus-5-5" }], "has_more": false }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// ADR-140: Add AI Provider, the pickers' lists, a test, budgets.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn ai_providers_are_added_as_integrations() {
    let Some(s) = setup().await else { return };
    let url = mock_anthropic_with_models().await;
    let (status, body) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(json!({ "orgId": s.org, "provider": "anthropic", "url": url,
                         "apiKey": "sk-ant-api-test" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["integration"]["key"], "anthropic");
    assert_eq!(body["connection"]["shared"], true);
    assert_eq!(body["connection"]["secretFields"], json!(["key"]));
    assert!(!body.to_string().contains("sk-ant-api-test"));
    let connection = body["connection"]["id"].as_str().unwrap().to_owned();

    // A key is required for Anthropic; Azure needs its URL.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(
                json!({ "orgId": s.org, "provider": "anthropic", "key": "other",
                         "connection": { "name": "No key" } }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, body) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(json!({ "orgId": s.org, "provider": "azure_openai" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.to_string().contains("url"), "{body}");

    let (status, list) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/integrations/ai/providers?orgId={}&use=chat", s.org),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["profile"]["provider"], "anthropic");
    assert_eq!(list[0]["connections"][0]["key"], "anthropic");
    let (_, none) = s
        .call(
            &s.owner,
            "GET",
            &format!(
                "/api/v1/integrations/ai/providers?orgId={}&use=embeddings",
                s.org
            ),
            None,
        )
        .await;
    assert_eq!(none, json!([]));

    let (status, models) = s
        .call(
            &s.owner,
            "GET",
            &format!(
                "/api/v1/integrations/ai/models?orgId={}&integration=anthropic",
                s.org
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert_eq!(models["models"][0]["id"], "claude-opus-5-5");

    let (status, test) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/ai/test",
            Some(json!({ "orgId": s.org, "choice": { "integration": "anthropic" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        test,
        json!({ "ok": true, "message": "ready", "model": "claude-opus-5-5" })
    );

    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/budgets",
            Some(json!({ "connectionId": connection, "tokenBudget": 10,
                         "alertPercents": [101] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/budgets",
            Some(json!({ "connectionId": connection, "tokenBudget": 10,
                         "alertPercents": [80, 50, 80], "stopAtBudget": true })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, budgets) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/budgets?orgId={}", s.org),
            None,
        )
        .await;
    assert_eq!(budgets[0]["tokenBudget"], 10);
    assert_eq!(budgets[0]["usedThisPeriod"], 10);
    assert_eq!(budgets[0]["alertPercents"], json!([50, 80]));
    assert_eq!(budgets[0]["alertExceeded"], true);
    assert_eq!(budgets[0]["stopAtBudget"], true);
    assert_eq!(budgets[0]["alertedThisPeriod"], json!([]));
    assert_eq!(budgets[0]["period"], "month");
    assert!(
        budgets[0]["periodStart"].as_str().unwrap().ends_with("-01"),
        "{budgets}"
    );
    // Spent: the next test fails without reaching the provider.
    let (_, test) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/ai/test",
            Some(json!({ "orgId": s.org, "choice": { "integration": "anthropic" } })),
        )
        .await;
    assert_eq!(test["ok"], false);
    assert!(test["message"].as_str().unwrap().contains("budget"));

    // sc-312: a budget that only alerts lets the call through, and the
    // call that crosses its levels tells the owner, once.
    for _ in 0..2 {
        let (status, _) = s
            .call(
                &s.owner,
                "PUT",
                "/api/v1/ai/budgets",
                Some(json!({ "connectionId": connection, "tokenBudget": 15 })),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, test) = s
            .call(
                &s.owner,
                "POST",
                "/api/v1/ai/test",
                Some(json!({ "orgId": s.org, "choice": { "integration": "anthropic" } })),
            )
            .await;
        assert_eq!(test["ok"], true, "{test}");
    }
    let (_, budgets) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/budgets?orgId={}", s.org),
            None,
        )
        .await;
    assert_eq!(budgets[0]["stopAtBudget"], false);
    assert_eq!(budgets[0]["usedThisPeriod"], 30);
    assert_eq!(
        budgets[0]["alertedThisPeriod"].as_array().unwrap().len(),
        4,
        "{budgets}"
    );
    let (_, feed) = s.call(&s.owner, "GET", "/api/v1/notifications", None).await;
    let alerts: Vec<&serde_json::Value> = feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "ai.budget_alert")
        .collect();
    assert_eq!(alerts.len(), 1, "{feed}");
    assert!(
        alerts[0]["title"]
            .as_str()
            .unwrap()
            .starts_with("AI budget exceeded"),
        "{feed}"
    );
    assert_eq!(alerts[0]["link"], format!("/settings/ai?org={}", s.org));

    // sc-328: a weekly budget counts from Monday and starts its alerts
    // over.
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/budgets",
            Some(json!({ "connectionId": connection, "tokenBudget": 15, "period": "week" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, budgets) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/budgets?orgId={}", s.org),
            None,
        )
        .await;
    assert_eq!(budgets[0]["period"], "week");
    assert_eq!(budgets[0]["usedThisPeriod"], 30, "this week's calls");
    assert_eq!(budgets[0]["alertedThisPeriod"], json!([]));
    let monday = time::Date::parse(
        budgets[0]["periodStart"].as_str().unwrap(),
        &time::format_description::well_known::Iso8601::DATE,
    )
    .unwrap();
    assert_eq!(monday.weekday(), time::Weekday::Monday);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/ai/budgets",
            Some(json!({ "connectionId": connection, "tokenBudget": 15, "period": "year" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Someone without ai:manage or workflow access sees none of it.
    let nobody = login(&s.app, &user(&s.pools, false).await).await;
    for uri in [
        format!("/api/v1/integrations/ai/providers?orgId={}", s.org),
        format!("/api/v1/ai/budgets?orgId={}", s.org),
    ] {
        let (status, _) = s.call(&nobody, "GET", &uri, None).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{uri}: {status}"
        );
    }
}

/// sc-298: Add AI Provider makes Bedrock connections with an access key
/// and a role to assume, a Bedrock API key, or the server's own role.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn bedrock_connections_take_each_kind_of_aws_credentials() {
    let Some(s) = setup().await else { return };
    let arn = "arn:aws:iam::123456789012:role/huxley";
    let add = |key: &str, extra: serde_json::Value| {
        let mut body = json!({ "orgId": s.org, "provider": "bedrock", "region": "us-east-1",
                                "key": key, "connection": { "key": key } });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    };
    let (status, body) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(add(
                "bedrock-assumed",
                json!({ "accessKeyId": "AKIA1", "apiKey": "secret", "roleArn": arn,
                        "externalId": "ext" }),
            )),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["connection"]["authScheme"], "key");
    assert_eq!(
        body["connection"]["settings"],
        json!({ "username": "AKIA1", "role_arn": arn, "external_id": "ext" })
    );
    let schemes: Vec<&str> = body["integration"]["definition"]["authSchemes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect();
    assert_eq!(schemes, ["key", "api_key"]);

    let (status, body) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(add(
                "bedrock-api-key",
                json!({ "awsCredentials": "api_key", "apiKey": "ABSKkey" }),
            )),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["connection"]["authScheme"], "api_key");
    assert_eq!(body["connection"]["secretFields"], json!(["token"]));

    let (status, body) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(add(
                "bedrock-server",
                json!({ "awsCredentials": "server_role", "roleArn": arn }),
            )),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["connection"]["authScheme"], Value::Null);
    assert_eq!(body["connection"]["settings"], json!({ "role_arn": arn }));

    for (extra, field) in [
        (
            json!({ "awsCredentials": "api_key", "apiKey": "k", "roleArn": arn }),
            "roleArn",
        ),
        (
            json!({ "accessKeyId": "AKIA1", "apiKey": "s", "roleArn": "role/x" }),
            "roleArn",
        ),
        (
            json!({ "awsCredentials": "server_role", "apiKey": "k" }),
            "apiKey",
        ),
        (
            json!({ "awsCredentials": "api_key" , "connection": {} }),
            "apiKey",
        ),
    ] {
        let (status, body) = s
            .call(
                &s.owner,
                "POST",
                "/api/v1/integrations/ai",
                Some(add("bedrock-bad", extra)),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(body.to_string().contains(field), "{field}: {body}");
    }
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/integrations/ai",
            Some(
                json!({ "orgId": s.org, "provider": "openai", "apiKey": "sk",
                         "awsCredentials": "access_key" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// ADR-140: an AI model variable must name an AI provider that chats.
#[tokio::test]
async fn ai_model_variables_name_ai_providers() {
    let Some(s) = setup().await else { return };
    let url = mock_anthropic_with_models().await;
    for body in [
        json!({ "orgId": s.org, "provider": "anthropic", "url": url, "apiKey": "sk-ant-api-test" }),
        json!({ "orgId": s.org, "provider": "voyage", "apiKey": "pa-test" }),
    ] {
        let (status, body) = s
            .call(&s.owner, "POST", "/api/v1/integrations/ai", Some(body))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let set = |value: Value| json!({ "type": "ai_model", "value": value, "description": null, "locked": false });
    let uri = format!("/api/v1/orgs/{}/variables/ai_model", s.org);
    for (value, expected) in [
        (
            json!({ "integration": "anthropic", "model": "claude-opus-5-5" }),
            StatusCode::NO_CONTENT,
        ),
        (
            json!({ "integration": "nowhere" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "integration": "voyage" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (json!("claude-opus-5-5"), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let (status, body) = s
            .call(&s.owner, "PUT", &uri, Some(set(value.clone())))
            .await;
        assert_eq!(status, expected, "{value}: {body}");
    }
}
