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
            Some(json!({ "connectionId": connection, "monthlyTokenBudget": 10 })),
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
    assert_eq!(budgets[0]["monthlyTokenBudget"], 10);
    assert_eq!(budgets[0]["usedThisMonth"], 10);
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

/// ADR-140: providers set up before AI provider integrations are converted
/// once: integration, shared connection with the key, budget, Settings →
/// AI's choice and the `ai_model` variable; and the call log follows.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn old_ai_providers_are_converted_once() {
    let Some(s) = setup().await else { return };
    let url = mock_anthropic().await;
    let crypto = crypto(&s.pools);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        s.org,
        huxley_orgs::OrgKind::Client,
        &unique("AI old client"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let mut legacy = Vec::new();
    for (org, kind, purpose, key) in [
        (s.org, "anthropic", "chat", "sk-ant-api-test"),
        (s.org, "voyage", "embeddings", "pa-old"),
        (client, "anthropic", "chat", "sk-ant-client"),
    ] {
        let id = Uuid::now_v7();
        let sealed = crypto
            .encrypt(
                org,
                huxley_crypto::Binding {
                    purpose: huxley_ai::store::LEGACY_KEY_PURPOSE,
                    record: id,
                },
                key.as_bytes(),
            )
            .await
            .unwrap();
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        sqlx::query(
            "INSERT INTO ai_providers (id, org_id, kind, model, base_url, key_sealed, monthly_token_budget, purpose) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(id)
        .bind(org)
        .bind(kind)
        .bind(if kind == "voyage" { "voyage-3.5" } else { "claude-opus-5-5" })
        .bind((kind == "anthropic").then(|| url.clone()))
        .bind(sealed)
        .bind((purpose == "chat" && org == s.org).then_some(500_000_i64))
        .bind(purpose)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO ai_calls (id, org_id, provider_id, feature, model, input_tokens, output_tokens, outcome) \
             VALUES ($1, $2, $3, 'old', 'm', 5, 5, 'ok')",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        legacy.push(id);
    }
    // Other tests' rows may be converted too: count only ours.
    huxley_api::ai_upgrade::convert(&s.pools.app, &crypto).await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM ai_providers WHERE id = ANY($1)")
        .bind(&legacy)
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    assert_eq!(left, 0);

    // The MSP: Anthropic for chat (and the workflow default), Voyage for embeddings.
    let (_, at_msp) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/settings?orgId={}", s.org),
            None,
        )
        .await;
    assert_eq!(
        at_msp["chat"]["own"]["choice"],
        json!({ "integration": "anthropic", "connection": "anthropic", "model": "claude-opus-5-5" })
    );
    assert_eq!(
        at_msp["embeddings"]["own"]["choice"]["integration"],
        "voyage"
    );
    assert_eq!(
        at_msp["workflowDefault"]["choice"]["connection"],
        "anthropic"
    );
    let (_, budgets) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/budgets?orgId={}", s.org),
            None,
        )
        .await;
    let anthropic = budgets
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["integration"] == "anthropic")
        .unwrap();
    assert_eq!(anthropic["monthlyTokenBudget"], 500_000);
    assert_eq!(anthropic["shared"], true);
    assert_eq!(anthropic["usedThisMonth"], 10, "old calls still count");

    // The client keeps its own key: the same integration, its own connection.
    let (_, at_client) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/settings?orgId={client}"),
            None,
        )
        .await;
    assert_eq!(
        at_client["chat"]["own"]["choice"]["integration"],
        "anthropic"
    );
    assert_eq!(
        at_client["chat"]["own"]["choice"]["connection"],
        "anthropic"
    );
    assert_eq!(at_client["embeddings"]["effective"]["orgId"], json!(s.org));
    let (_, test) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/ai/test",
            Some(json!({ "orgId": s.org, "choice": { "integration": "anthropic" } })),
        )
        .await;
    assert_eq!(test["ok"], true, "{test}");
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let integrations: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integrations WHERE org_id IN ($1, $2) AND key = 'anthropic'",
    )
    .bind(s.org)
    .bind(client)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(integrations, 1, "the client reuses the MSP's integration");
    drop(tx);

    // Again: nothing more happens.
    huxley_api::ai_upgrade::convert(&s.pools.app, &crypto).await;
    let (_, again) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/ai/budgets?orgId={}", s.org),
            None,
        )
        .await;
    assert_eq!(
        again.as_array().unwrap().len(),
        budgets.as_array().unwrap().len()
    );
}
