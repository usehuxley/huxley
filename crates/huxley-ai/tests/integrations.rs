//! AI provider integrations (ADR-140) against a real PostgreSQL and mock
//! provider APIs on localhost: choices resolved through connections down
//! the tree, keys, per-connection budgets, the call log, model lists.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use huxley_ai::choice::Fetch;
use huxley_ai::embed::InputType;
use huxley_ai::{Ai, AiError, Choice, Purpose, Request};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::connections::{self, ConnectionInput};
use serde_json::{Value, json};
use uuid::Uuid;

type Seen = Arc<Mutex<Vec<(String, HeaderMap, Value)>>>;

async fn messages(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push(("messages".into(), headers, body.clone()));
    let prompt = body["messages"][0]["content"].as_str().unwrap_or_default();
    Json(json!({ "model": body["model"], "stop_reason": "end_turn",
                 "content": [{ "type": "text", "text": format!("echo: {prompt}") }],
                 "usage": { "input_tokens": 40, "output_tokens": 10 } }))
}

async fn completions(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push(("completions".into(), headers, body.clone()));
    Json(
        json!({ "model": body["model"], "choices": [{ "finish_reason": "stop", "message": { "content": "hi" } }],
                 "usage": { "prompt_tokens": 7, "completion_tokens": 3 } }),
    )
}

async fn embeddings(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push(("embeddings".into(), headers, body.clone()));
    Json(
        json!({ "model": body["model"], "data": [{ "index": 0, "embedding": [0.5, 0.25, 0.125] }],
                 "usage": { "total_tokens": 2 } }),
    )
}

async fn anthropic_models(State(seen): State<Seen>, headers: HeaderMap) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push(("models".into(), headers, Value::Null));
    Json(json!({ "data": [
        { "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5", "type": "model" },
        { "id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5", "type": "model" }
    ], "has_more": false }))
}

async fn compatible_models() -> Json<Value> {
    Json(json!({ "data": [{ "id": "llama3.3" }, { "id": "nomic-embed-text" }] }))
}

/// Anthropic at `/v1/...`, an OpenAI-compatible server at `/compat/...`.
async fn mock() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let app = axum::Router::new()
        .route("/v1/messages", post(messages))
        .route("/v1/models", get(anthropic_models))
        .route("/compat/chat/completions", post(completions))
        .route("/compat/embeddings", post(embeddings))
        .route("/compat/models", get(compatible_models))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

struct Setup {
    msp: Uuid,
    client: Uuid,
    crypto: Crypto,
    url: String,
    seen: Seen,
    anthropic: Uuid,
    msp_connection: Uuid,
}

async fn org(pools: &TestPools, parent: Uuid, kind: huxley_orgs::OrgKind, name: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = huxley_orgs::create(&mut tx, &ctx, parent, kind, &unique(name))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    id
}

async fn integration(pools: &TestPools, org: Uuid, key: &str, document: &Value) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id =
        huxley_integrations::store::create(&mut tx, &ctx, org, Some(key), &document.to_string())
            .await
            .unwrap()
            .summary
            .id;
    tx.commit().await.unwrap();
    id
}

async fn connection(
    pools: &TestPools,
    crypto: &Crypto,
    org: Uuid,
    integration: Uuid,
    key: &str,
    secret: Option<(&str, &str)>,
    shared: bool,
) -> Uuid {
    // The org's first data key audits on its own: make it first.
    crypto
        .encrypt(
            org,
            huxley_crypto::Binding {
                purpose: "test",
                record: org,
            },
            b"x",
        )
        .await
        .unwrap();
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mut secrets = BTreeMap::new();
    if let Some((field, value)) = secret {
        secrets.insert(field.to_owned(), value.to_owned());
    }
    let input = ConnectionInput {
        name: key.into(),
        key: Some(key.into()),
        auth_scheme: secret.map(|_| "key".to_owned()),
        secrets,
        shared,
        ..ConnectionInput::default()
    };
    let id = connections::create(&mut tx, crypto, &ctx, org, integration, &input)
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    id
}

async fn setup(pools: &TestPools) -> Setup {
    let (url, seen) = mock().await;
    let root = ensure_root(pools).await;
    let msp = org(pools, root, huxley_orgs::OrgKind::Provider, "AI int MSP").await;
    let client = org(pools, msp, huxley_orgs::OrgKind::Client, "AI int client").await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let anthropic = integration(
        pools,
        msp,
        "anthropic",
        &json!({ "ai": { "provider": "anthropic", "url": url } }),
    )
    .await;
    let msp_connection = connection(
        pools,
        &crypto,
        msp,
        anthropic,
        "msp-key",
        Some(("key", "sk-ant-MSP")),
        true,
    )
    .await;
    Setup {
        msp,
        client,
        crypto,
        url,
        seen,
        anthropic,
        msp_connection,
    }
}

fn request(prompt: &str) -> Request {
    Request {
        system: None,
        prompt: prompt.into(),
        schema: None,
        max_tokens: 100,
        attachment: None,
    }
}

const PURPOSE: Purpose<'static> = Purpose {
    feature: "test",
    run_id: None,
};

fn choice(integration: &str, connection: Option<&str>, model: Option<&str>) -> Choice {
    Choice {
        integration: integration.into(),
        connection: connection.map(str::to_owned),
        model: model.map(str::to_owned),
    }
}

#[tokio::test]
async fn choices_go_through_connections_down_the_tree() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());

    // The client uses the MSP's shared connection, and the default model.
    let done = ai
        .complete_with(
            s.client,
            PURPOSE,
            &choice("anthropic", None, None),
            &request("hi"),
        )
        .await
        .unwrap();
    assert_eq!(done.text, "echo: hi");
    {
        let seen = s.seen.lock().unwrap();
        let (_, headers, body) = seen.last().unwrap();
        assert_eq!(headers["x-api-key"], "sk-ant-MSP");
        assert_eq!(body["model"], "claude-opus-5-5");
    }

    // Its own connection, once it has one, comes first.
    connection(
        &pools,
        &s.crypto,
        s.client,
        s.anthropic,
        "client-key",
        Some(("key", "sk-ant-CLIENT")),
        false,
    )
    .await;
    ai.complete_with(
        s.client,
        PURPOSE,
        &choice("anthropic", None, Some("claude-haiku-5-5")),
        &request("again"),
    )
    .await
    .unwrap();
    {
        let seen = s.seen.lock().unwrap();
        let (_, headers, body) = seen.last().unwrap();
        assert_eq!(headers["x-api-key"], "sk-ant-CLIENT");
        assert_eq!(body["model"], "claude-haiku-5-5");
    }
    // A named connection is that one.
    ai.complete_with(
        s.client,
        PURPOSE,
        &choice("anthropic", Some("msp-key"), None),
        &request("named"),
    )
    .await
    .unwrap();
    assert_eq!(
        s.seen.lock().unwrap().last().unwrap().1["x-api-key"],
        "sk-ant-MSP"
    );

    // The MSP can't use the client's connection.
    let e = ai
        .complete_with(
            s.msp,
            PURPOSE,
            &choice("anthropic", Some("client-key"), None),
            &request("x"),
        )
        .await
        .unwrap_err();
    assert!(matches!(e, AiError::Choice(_)), "{e:?}");

    // Each call is logged against its connection.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let rows: Vec<(Option<Uuid>, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT integration_id, connection_id, outcome FROM ai_calls WHERE org_id = $1 ORDER BY created_at",
    )
    .bind(s.client)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.0 == Some(s.anthropic) && r.2 == "ok"));
    assert_eq!(rows[0].1, Some(s.msp_connection));
}

#[tokio::test]
async fn budgets_are_per_connection() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO ai_budgets (connection_id, org_id, token_budget, stop_at_budget) \
         VALUES ($1, $2, 60, true)",
    )
    .bind(s.msp_connection)
    .bind(s.msp)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let anthropic = choice("anthropic", None, None);
    // 50 tokens: one call fits (from either organization), then it's spent.
    ai.complete_with(s.client, PURPOSE, &anthropic, &request("one"))
        .await
        .unwrap();
    ai.complete_with(s.msp, PURPOSE, &anthropic, &request("two"))
        .await
        .unwrap();
    let sent = s.seen.lock().unwrap().len();
    let over = ai
        .complete_with(s.msp, PURPOSE, &anthropic, &request("three"))
        .await
        .unwrap_err();
    assert_eq!(
        over,
        AiError::OverBudget {
            used: 100,
            budget: 60
        }
    );
    assert_eq!(s.seen.lock().unwrap().len(), sent, "not sent");
    // Each level alerted once: 50% and 80% after the first call, 100% and
    // exceeded after the second; one event each time, for the highest.
    assert_eq!(
        alerts(&pools, s.msp_connection).await,
        ["100", "50", "80", "exceeded"]
    );
    assert_eq!(
        alert_events(&pools, s.msp_connection).await,
        ["80", "exceeded"]
    );
}

async fn alerts(pools: &TestPools, connection: Uuid) -> Vec<String> {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let levels = sqlx::query_scalar(
        "SELECT level FROM ai_budget_alerts WHERE connection_id = $1 ORDER BY level",
    )
    .bind(connection)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    levels
}

async fn alert_events(pools: &TestPools, connection: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT payload->>'level' FROM events_outbox \
          WHERE event_type = 'ai.budget_alert' AND subject_id = $1 ORDER BY id",
    )
    .bind(connection)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
async fn budgets_can_alert_without_stopping() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO ai_budgets (connection_id, org_id, token_budget, alert_percents, alert_exceeded) \
         VALUES ($1, $2, 120, '{75}', true)",
    )
    .bind(s.msp_connection)
    .bind(s.msp)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let anthropic = choice("anthropic", None, None);
    // 50, 100, 150, 200 tokens: the budget only alerts.
    for text in ["one", "two", "three", "four"] {
        ai.complete_with(s.msp, PURPOSE, &anthropic, &request(text))
            .await
            .unwrap();
    }
    assert_eq!(alerts(&pools, s.msp_connection).await, ["75", "exceeded"]);
    assert_eq!(
        alert_events(&pools, s.msp_connection).await,
        ["75", "exceeded"]
    );
}

#[tokio::test]
async fn wrong_choices_say_why() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());
    let message = |e: AiError| match e {
        AiError::Choice(m) => m,
        other => panic!("{other:?}"),
    };
    let e = ai
        .complete_with(
            s.client,
            PURPOSE,
            &choice("nothing", None, None),
            &request("x"),
        )
        .await
        .unwrap_err();
    assert!(message(e).contains("no AI provider \"nothing\""));
    // Anthropic has no embeddings.
    let e = ai
        .embed_with(
            s.client,
            PURPOSE,
            &choice("anthropic", None, None),
            &["x".into()],
            InputType::Query,
        )
        .await
        .unwrap_err();
    assert!(message(e).contains("doesn't make embeddings"));
    // An ordinary API isn't an AI provider.
    let api = json!({ "openapi": "3.1.0", "info": { "title": "Plain", "version": "1" },
                      "servers": [{ "url": s.url }], "paths": {} });
    integration(&pools, s.msp, "plain", &api).await;
    let e = ai
        .complete_with(
            s.client,
            PURPOSE,
            &choice("plain", None, None),
            &request("x"),
        )
        .await
        .unwrap_err();
    assert!(message(e).contains("isn't an AI provider"));
    // A compatible server has no default model.
    let compat = integration(
        &pools,
        s.msp,
        "local",
        &json!({ "ai": { "provider": "openai_compatible", "url": format!("{}/compat", s.url) } }),
    )
    .await;
    let e = ai
        .complete_with(
            s.client,
            PURPOSE,
            &choice("local", None, None),
            &request("x"),
        )
        .await
        .unwrap_err();
    assert!(
        message(e).contains("no connection"),
        "nothing to connect with yet"
    );
    connection(&pools, &s.crypto, s.msp, compat, "ollama", None, true).await;
    let e = ai
        .complete_with(
            s.client,
            PURPOSE,
            &choice("local", None, None),
            &request("x"),
        )
        .await
        .unwrap_err();
    assert!(message(e).contains("choose a model"));
}

#[tokio::test]
async fn compatible_servers_without_a_key_chat_and_embed() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());
    let local = integration(
        &pools,
        s.msp,
        "local",
        &json!({ "ai": { "provider": "openai_compatible", "url": format!("{}/compat", s.url),
                         "default_embedding_model": "nomic-embed-text" } }),
    )
    .await;
    connection(&pools, &s.crypto, s.msp, local, "ollama", None, true).await;
    let done = ai
        .complete_with(
            s.client,
            PURPOSE,
            &choice("local", None, Some("llama3.3")),
            &request("x"),
        )
        .await
        .unwrap();
    assert_eq!(done.text, "hi");
    let embedded = ai
        .embed_with(
            s.client,
            PURPOSE,
            &choice("local", None, None),
            &["printer".into()],
            InputType::Document,
        )
        .await
        .unwrap();
    assert_eq!(embedded.vectors[0].len(), 3);
    let seen = s.seen.lock().unwrap();
    let (_, headers, body) = seen.iter().find(|(k, ..)| k == "embeddings").unwrap();
    assert!(headers.get("authorization").is_none(), "no key, no header");
    assert_eq!(body["model"], "nomic-embed-text");
}

#[tokio::test]
async fn model_lists_are_fetched_and_cached() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());
    // Never asked: nothing cached, and nothing fetched.
    let list = ai
        .models(s.client, "anthropic", None, Fetch::Never)
        .await
        .unwrap();
    assert!(list.models.is_empty() && list.fetched_at.is_none());
    assert_eq!(list.connection, "msp-key");
    let list = ai
        .models(s.client, "anthropic", None, Fetch::IfMissing)
        .await
        .unwrap();
    assert_eq!(list.models.len(), 2);
    assert_eq!(list.models[1].label.as_deref(), Some("Claude Opus 5.5"));
    assert!(list.fetched_at.is_some());
    {
        let seen = s.seen.lock().unwrap();
        let (_, headers, _) = seen.iter().find(|(k, ..)| k == "models").unwrap();
        assert_eq!(headers["x-api-key"], "sk-ant-MSP");
    }
    // Now from the cache.
    let before = s.seen.lock().unwrap().len();
    let cached = ai
        .models(s.msp, "anthropic", Some("msp-key"), Fetch::IfMissing)
        .await
        .unwrap();
    assert_eq!(cached.models, list.models);
    assert_eq!(s.seen.lock().unwrap().len(), before);

    // A document's own models come first; listing marks embeddings.
    let local = integration(
        &pools,
        s.msp,
        "local",
        &json!({ "ai": { "provider": "openai_compatible", "url": format!("{}/compat", s.url),
                         "models": [{ "id": "qwen3", "label": "Qwen 3" }] } }),
    )
    .await;
    connection(&pools, &s.crypto, s.msp, local, "ollama", None, true).await;
    let list = ai
        .models(s.client, "local", None, Fetch::Always)
        .await
        .unwrap();
    let ids: Vec<(&str, huxley_ai::Use)> = list
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.purpose))
        .collect();
    assert_eq!(
        ids,
        [
            ("qwen3", huxley_ai::Use::Chat),
            ("llama3.3", huxley_ai::Use::Chat),
            ("nomic-embed-text", huxley_ai::Use::Embeddings)
        ]
    );
}

/// Settings → AI's choices serve the organization and those below; chat
/// falls back to the `ai_model` variable, embeddings to nothing.
#[tokio::test]
async fn the_platform_uses_settings_then_the_workflow_default() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());
    let e = ai
        .complete(s.client, PURPOSE, None, &request("x"))
        .await
        .unwrap_err();
    assert_eq!(e, AiError::NotConfigured);
    let e = ai
        .embed(s.client, PURPOSE, &["x".into()], InputType::Query)
        .await
        .unwrap_err();
    assert_eq!(e, AiError::NoEmbeddings);

    // The workflow default serves chat when Settings has nothing.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_variables::set(
        &mut tx,
        &ctx,
        &s.crypto,
        s.msp,
        "ai_model",
        &huxley_variables::VariableInput {
            kind: huxley_variables::VariableType::AiModel,
            value: json!({ "integration": "anthropic", "model": "claude-haiku-5-5" }),
            description: None,
            locked: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let done = ai
        .complete(s.client, PURPOSE, None, &request("x"))
        .await
        .unwrap();
    assert_eq!(done.model, "claude-haiku-5-5");

    // Settings at the MSP win, with the default model filled in.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let set = huxley_ai::settings::set(
        &mut tx,
        &ctx,
        s.msp,
        huxley_ai::Use::Chat,
        &choice("anthropic", None, None),
    )
    .await
    .unwrap();
    assert_eq!(set.choice.model.as_deref(), Some("claude-opus-5-5"));
    // A choice that can't work isn't saved.
    let e = huxley_ai::settings::set(
        &mut tx,
        &ctx,
        s.msp,
        huxley_ai::Use::Embeddings,
        &choice("anthropic", None, None),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, AiError::Choice(_)));
    tx.commit().await.unwrap();
    let done = ai
        .complete(s.client, PURPOSE, None, &request("x"))
        .await
        .unwrap();
    assert_eq!(done.model, "claude-opus-5-5");
    // One call can ask for another model.
    let done = ai
        .complete(s.client, PURPOSE, Some("claude-sonnet-5-5"), &request("x"))
        .await
        .unwrap();
    assert_eq!(done.model, "claude-sonnet-5-5");
}

async fn azure(
    State(seen): State<Seen>,
    axum::extract::Path(deployment): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push((format!("azure:{deployment}"), headers, body.clone()));
    Json(
        json!({ "model": "gpt-4o", "choices": [{ "finish_reason": "stop", "message": { "content": "hi from azure" } }],
                 "usage": { "prompt_tokens": 7, "completion_tokens": 3 } }),
    )
}

async fn voyage(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push(("voyage".into(), headers, body.clone()));
    Json(
        json!({ "model": body["model"], "data": [{ "index": 0, "embedding": [1.0, 0.5] }],
                 "usage": { "total_tokens": 3 } }),
    )
}

/// Azure routes by deployment (the model), with its `api-key` header;
/// Voyage embeds with an input type; both come from provisioning.
#[tokio::test]
async fn azure_and_voyage_through_provisioned_integrations() {
    let Some(pools) = pools().await else { return };
    let seen: Seen = Arc::default();
    let app = axum::Router::new()
        .route("/openai/deployments/{d}/chat/completions", post(azure))
        .route("/v1/embeddings", post(voyage))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = ensure_root(&pools).await;
    let msp = org(&pools, root, huxley_orgs::OrgKind::Provider, "AI az MSP").await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    crypto
        .encrypt(
            msp,
            huxley_crypto::Binding {
                purpose: "test",
                record: msp,
            },
            b"x",
        )
        .await
        .unwrap();
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let az = huxley_ai::settings::provision(
        &mut tx,
        &crypto,
        &ctx,
        msp,
        &huxley_ai::settings::Provision {
            provider: huxley_ai::ProviderKind::AzureOpenai,
            key: "azure-openai",
            url: Some(&url),
            api_key: Some("az-key"),
            model: Some("prod-gpt"),
            monthly_token_budget: None,
            uses: &[huxley_ai::Use::Chat],
        },
    )
    .await
    .unwrap();
    assert_eq!(az.integration, "azure-openai");
    huxley_ai::settings::provision(
        &mut tx,
        &crypto,
        &ctx,
        msp,
        &huxley_ai::settings::Provision {
            provider: huxley_ai::ProviderKind::Voyage,
            key: "voyage",
            url: Some(&url),
            api_key: Some("pa-key"),
            model: None,
            monthly_token_budget: None,
            uses: &[huxley_ai::Use::Embeddings],
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let ai = Ai::new(pools.app.clone(), crypto.clone(), reqwest::Client::new());
    let done = ai
        .complete(msp, PURPOSE, None, &request("x"))
        .await
        .unwrap();
    assert_eq!(done.text, "hi from azure");
    let embedded = ai
        .embed(msp, PURPOSE, &["printer".into()], InputType::Document)
        .await
        .unwrap();
    assert_eq!(embedded.model, "voyage-3.5");
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].0, "azure:prod-gpt");
    assert_eq!(seen[0].1["api-key"], "az-key");
    assert_eq!(seen[1].1["authorization"], "Bearer pa-key");
    assert_eq!(seen[1].2["input_type"], "document");
}

/// A stand-in for Bedrock: Converse (with a forced `answer` tool for
/// structured output) and the control plane's lists, each request's path,
/// headers and body kept.
async fn bedrock_converse(
    State(seen): State<Seen>,
    axum::extract::Path(model): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push((format!("converse:{model}"), headers, body.clone()));
    let content = if body["toolConfig"]["toolChoice"]["tool"]["name"] == "answer" {
        json!([{ "toolUse": { "toolUseId": "t1", "name": "answer", "input": { "label": "billing" } } }])
    } else {
        json!([{ "text": "hi from bedrock" }])
    };
    Json(
        json!({ "output": { "message": { "role": "assistant", "content": content } },
                 "stopReason": "end_turn", "usage": { "inputTokens": 11, "outputTokens": 4, "totalTokens": 15 } }),
    )
}

async fn bedrock_models(
    State(seen): State<Seen>,
    axum::extract::Query(query): axum::extract::Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Json<Value> {
    seen.lock()
        .unwrap()
        .push(("foundation-models".into(), headers, Value::Null));
    if query.get("byOutputModality").map(String::as_str) == Some("EMBEDDING") {
        return Json(json!({ "modelSummaries": [
            { "modelId": "amazon.titan-embed-text-v2:0", "modelName": "Titan Text Embeddings V2",
              "outputModalities": ["EMBEDDING"], "inferenceTypesSupported": ["ON_DEMAND"] }
        ] }));
    }
    Json(json!({ "modelSummaries": [
        { "modelId": "amazon.nova-pro-v1:0", "modelName": "Nova Pro",
          "outputModalities": ["TEXT"], "inferenceTypesSupported": ["ON_DEMAND"] }
    ] }))
}

/// An AWS event stream message with string headers.
fn event_message(headers: &[(&str, &str)], payload: &[u8]) -> Vec<u8> {
    let mut head = Vec::new();
    for (name, value) in headers {
        head.push(u8::try_from(name.len()).unwrap());
        head.extend_from_slice(name.as_bytes());
        head.push(7);
        head.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
        head.extend_from_slice(value.as_bytes());
    }
    let total = u32::try_from(16 + head.len() + payload.len()).unwrap();
    let mut out = total.to_be_bytes().to_vec();
    out.extend_from_slice(&u32::try_from(head.len()).unwrap().to_be_bytes());
    out.extend_from_slice(&crc32fast::hash(&out).to_be_bytes());
    out.extend_from_slice(&head);
    out.extend_from_slice(payload);
    out.extend_from_slice(&crc32fast::hash(&out).to_be_bytes());
    out
}

/// `ConverseStream`: text in two pieces, then the stop and usage.
async fn bedrock_converse_stream(
    State(seen): State<Seen>,
    axum::extract::Path(model): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl axum::response::IntoResponse {
    seen.lock()
        .unwrap()
        .push((format!("converse-stream:{model}"), headers, body));
    let mut wire = Vec::new();
    for (kind, payload) in [
        ("messageStart", json!({ "role": "assistant" })),
        (
            "contentBlockDelta",
            json!({ "contentBlockIndex": 0, "delta": { "text": "streamed " } }),
        ),
        (
            "contentBlockDelta",
            json!({ "contentBlockIndex": 0, "delta": { "text": "from bedrock" } }),
        ),
        ("contentBlockStop", json!({ "contentBlockIndex": 0 })),
        ("messageStop", json!({ "stopReason": "end_turn" })),
        (
            "metadata",
            json!({ "usage": { "inputTokens": 21, "outputTokens": 6 } }),
        ),
    ] {
        wire.extend(event_message(
            &[
                (":event-type", kind),
                (":content-type", "application/json"),
                (":message-type", "event"),
            ],
            payload.to_string().as_bytes(),
        ));
    }
    (
        [("content-type", "application/vnd.amazon.eventstream")],
        wire,
    )
}

/// `InvokeModel` for Titan (one text) and Cohere (many) embeddings.
async fn bedrock_invoke(
    State(seen): State<Seen>,
    axum::extract::Path(model): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    seen.lock()
        .unwrap()
        .push((format!("invoke:{model}"), headers, body.clone()));
    if model.contains("cohere") {
        let n = body["texts"].as_array().map_or(0, Vec::len);
        let vectors: Vec<Value> = (0..n).map(|i| json!([i, 1.0])).collect();
        return (
            [("x-amzn-bedrock-input-token-count", "8")],
            Json(json!({ "id": "e1", "response_type": "embeddings_by_type",
                         "embeddings": { "float": vectors } })),
        )
            .into_response();
    }
    let len = body["inputText"].as_str().map_or(0, str::len);
    Json(json!({ "embedding": [len, 0.5], "inputTextTokenCount": 2 })).into_response()
}

async fn bedrock_profiles() -> Json<Value> {
    Json(json!({ "inferenceProfileSummaries": [
        { "inferenceProfileId": "us.anthropic.claude-opus-5-5-v1:0", "inferenceProfileName": "US Claude Opus 5.5" }
    ] }))
}

/// Bedrock (ADR-140): requests are signed with the connection's access key
/// for its region, prompts and structured answers go through Converse, and
/// models are listed from the control plane.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn bedrock_signs_converse_calls_and_lists_models() {
    let Some(pools) = pools().await else { return };
    let seen: Seen = Arc::default();
    let app = axum::Router::new()
        .route("/model/{model}/converse", post(bedrock_converse))
        .route(
            "/model/{model}/converse-stream",
            post(bedrock_converse_stream),
        )
        .route("/model/{model}/invoke", post(bedrock_invoke))
        .route("/foundation-models", get(bedrock_models))
        .route("/inference-profiles", get(bedrock_profiles))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = ensure_root(&pools).await;
    let msp = org(
        &pools,
        root,
        huxley_orgs::OrgKind::Provider,
        "AI bedrock MSP",
    )
    .await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let bedrock = integration(
        &pools,
        msp,
        "bedrock",
        &json!({ "ai": { "provider": "bedrock", "region": "us-west-2", "url": url } }),
    )
    .await;
    crypto
        .encrypt(
            msp,
            huxley_crypto::Binding {
                purpose: "test",
                record: msp,
            },
            b"x",
        )
        .await
        .unwrap();
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let (settings, secrets) = huxley_integrations::ai::key_fields(
        huxley_ai::ProviderKind::Bedrock,
        Some("AKIATESTBEDROCK"),
        "secret/test+key",
    );
    let input = ConnectionInput {
        name: "AWS".into(),
        key: Some("aws".into()),
        auth_scheme: Some("key".into()),
        settings,
        secrets,
        shared: true,
        ..ConnectionInput::default()
    };
    connections::create(&mut tx, &crypto, &ctx, msp, bedrock, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let ai = Ai::new(pools.app.clone(), crypto.clone(), reqwest::Client::new());
    let model = "us.anthropic.claude-opus-5-5-v1:0";

    let done = ai
        .complete_with(
            msp,
            PURPOSE,
            &choice("bedrock", None, Some(model)),
            &request("Hello"),
        )
        .await
        .unwrap();
    assert_eq!(done.text, "hi from bedrock");
    assert_eq!((done.input_tokens, done.output_tokens), (11, 4));
    let mut structured = request("Sort this");
    structured.schema =
        Some(json!({ "type": "object", "properties": { "label": { "type": "string" } } }));
    let sorted = ai
        .complete_with(
            msp,
            PURPOSE,
            &choice("bedrock", None, Some(model)),
            &structured,
        )
        .await
        .unwrap();
    assert_eq!(sorted.data, Some(json!({ "label": "billing" })));

    let listed = ai
        .models(msp, "bedrock", None, Fetch::Always)
        .await
        .unwrap();
    assert_eq!(listed.error, None);
    let ids: Vec<(&str, huxley_ai::Use)> = listed
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.purpose))
        .collect();
    assert_eq!(
        ids,
        [
            ("amazon.nova-pro-v1:0", huxley_ai::Use::Chat),
            ("amazon.titan-embed-text-v2:0", huxley_ai::Use::Embeddings),
            (model, huxley_ai::Use::Chat)
        ]
    );

    // Streamed turns come through ConverseStream, piece by piece.
    let pieces = Mutex::new(Vec::<String>::new());
    let on_text = |piece: &str| pieces.lock().unwrap().push(piece.to_owned());
    let turn = ai
        .turn_with(
            msp,
            PURPOSE,
            &choice("bedrock", None, Some(model)),
            Some("Help."),
            &[huxley_ai::chat::Message::User { text: "Hi".into() }],
            &[],
            Some(&on_text),
        )
        .await
        .unwrap();
    assert_eq!(*pieces.lock().unwrap(), ["streamed ", "from bedrock"]);
    assert!(matches!(&turn.message,
        huxley_ai::chat::Message::Assistant { text, .. } if text == "streamed from bedrock"));
    assert_eq!((turn.input_tokens, turn.output_tokens), (21, 6));

    // Embeddings through InvokeModel: Titan one text a call, Cohere all at once.
    let texts = vec!["printer".to_owned(), "vpn".to_owned()];
    let titan = ai
        .embed_with(
            msp,
            PURPOSE,
            &choice("bedrock", None, None),
            &texts,
            InputType::Document,
        )
        .await
        .unwrap();
    assert_eq!(titan.model, "amazon.titan-embed-text-v2:0");
    assert_eq!(titan.vectors, vec![vec![7.0, 0.5], vec![3.0, 0.5]]);
    assert_eq!(titan.tokens, 4);
    let cohere = ai
        .embed_with(
            msp,
            PURPOSE,
            &choice("bedrock", None, Some("cohere.embed-v4:0")),
            &texts,
            InputType::Query,
        )
        .await
        .unwrap();
    assert_eq!(cohere.vectors, vec![vec![0.0, 1.0], vec![1.0, 1.0]]);
    assert_eq!(cohere.tokens, 8);

    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].0, format!("converse:{model}"));
    assert_eq!(seen[0].2["messages"][0]["content"][0]["text"], "Hello");
    for (_, headers, _) in seen.iter() {
        let auth = headers["authorization"].to_str().unwrap();
        assert!(
            auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIATESTBEDROCK/")
                && auth.contains("/us-west-2/bedrock/aws4_request")
                && auth.contains("Signature="),
            "{auth}"
        );
        assert!(headers.contains_key("x-amz-date"));
        // The secret never travels.
        assert!(!format!("{headers:?}").contains("secret/test+key"));
    }
    assert!(
        seen[0].1["authorization"]
            .to_str()
            .unwrap()
            .contains("SignedHeaders=content-type;host;x-amz-date")
    );
    assert_eq!(seen[2].0, "foundation-models");
    let stream = seen
        .iter()
        .find(|(path, ..)| path.starts_with("converse-stream:"))
        .unwrap();
    assert_eq!(stream.2["system"][0]["text"], "Help.");
    let cohere = seen
        .iter()
        .find(|(path, ..)| path == "invoke:cohere.embed-v4:0")
        .unwrap();
    assert_eq!(cohere.2["input_type"], "search_query");
    assert_eq!(
        seen.iter()
            .filter(|(path, ..)| path == "invoke:amazon.titan-embed-text-v2:0")
            .count(),
        2
    );
}

/// A stand-in for STS `AssumeRole` and for EC2's instance metadata
/// (IMDSv2): each request kept, temporary credentials handed out.
async fn sts(State(seen): State<Seen>, headers: HeaderMap, body: String) -> String {
    let form: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    seen.lock()
        .unwrap()
        .push(("sts".into(), headers, json!(form)));
    "<AssumeRoleResponse><AssumeRoleResult><Credentials>\
       <AccessKeyId>ASIAASSUMEDROLE</AccessKeyId>\
       <SecretAccessKey>assumed/secret</SecretAccessKey>\
       <SessionToken>assumed-session-token</SessionToken>\
       <Expiration>2099-01-01T00:00:00Z</Expiration>\
     </Credentials></AssumeRoleResult></AssumeRoleResponse>"
        .into()
}

async fn imds_token(State(seen): State<Seen>, headers: HeaderMap) -> &'static str {
    seen.lock()
        .unwrap()
        .push(("imds-token".into(), headers, Value::Null));
    "imds-session"
}

async fn imds_roles(headers: HeaderMap) -> (axum::http::StatusCode, &'static str) {
    if headers
        .get("x-aws-ec2-metadata-token")
        .map(axum::http::HeaderValue::as_bytes)
        == Some(b"imds-session")
    {
        (axum::http::StatusCode::OK, "huxley-instance\n")
    } else {
        (axum::http::StatusCode::UNAUTHORIZED, "")
    }
}

async fn imds_credentials(axum::extract::Path(role): axum::extract::Path<String>) -> Json<Value> {
    assert_eq!(role, "huxley-instance");
    Json(
        json!({ "Code": "Success", "Type": "AWS-HMAC", "AccessKeyId": "ASIAINSTANCE",
                 "SecretAccessKey": "instance/secret", "Token": "instance-token",
                 "Expiration": "2099-01-01T00:00:00Z" }),
    )
}

async fn bedrock_connection(
    pools: &TestPools,
    crypto: &Crypto,
    org: Uuid,
    integration: Uuid,
    key: &str,
    (auth_scheme, settings, secrets): (
        Option<String>,
        serde_json::Map<String, Value>,
        BTreeMap<String, String>,
    ),
) {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let input = ConnectionInput {
        name: key.into(),
        key: Some(key.into()),
        auth_scheme,
        settings,
        secrets,
        shared: true,
        ..ConnectionInput::default()
    };
    connections::create(&mut tx, crypto, &ctx, org, integration, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// Bedrock credentials (sc-298): a Bedrock API key is sent as a bearer
/// token; a role is assumed with STS from the stored access key (once,
/// then cached) and calls are signed with its temporary key; the server's
/// own role (`IMDSv2`) only when the server allows it.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn bedrock_api_keys_assumed_roles_and_the_servers_role() {
    use huxley_integrations::ai::{BedrockCredentials, bedrock_fields};
    let Some(pools) = pools().await else { return };
    let seen: Seen = Arc::default();
    let app = axum::Router::new()
        .route("/model/{model}/converse", post(bedrock_converse))
        .route("/sts/", post(sts))
        .route("/latest/api/token", axum::routing::put(imds_token))
        .route(
            "/latest/meta-data/iam/security-credentials/",
            get(imds_roles),
        )
        .route(
            "/latest/meta-data/iam/security-credentials/{role}",
            get(imds_credentials),
        )
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let root = ensure_root(&pools).await;
    let msp = org(&pools, root, huxley_orgs::OrgKind::Provider, "AI AWS MSP").await;
    let client = org(&pools, msp, huxley_orgs::OrgKind::Client, "AI AWS client").await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    for at in [msp, client] {
        crypto
            .encrypt(
                at,
                huxley_crypto::Binding {
                    purpose: "test",
                    record: at,
                },
                b"x",
            )
            .await
            .unwrap();
    }
    let bedrock = integration(
        &pools,
        msp,
        "bedrock",
        &json!({ "ai": { "provider": "bedrock", "region": "eu-west-1", "url": url } }),
    )
    .await;
    let arn = "arn:aws:iam::123456789012:role/huxley-bedrock";
    bedrock_connection(
        &pools,
        &crypto,
        msp,
        bedrock,
        "api-key",
        bedrock_fields(
            BedrockCredentials::ApiKey,
            None,
            Some("ABSKbedrockapikey"),
            None,
            None,
        ),
    )
    .await;
    bedrock_connection(
        &pools,
        &crypto,
        msp,
        bedrock,
        "assumed",
        bedrock_fields(
            BedrockCredentials::AccessKey,
            Some("AKIALONGLIVED"),
            Some("long/lived"),
            Some(arn),
            Some("ext-42"),
        ),
    )
    .await;
    bedrock_connection(
        &pools,
        &crypto,
        msp,
        bedrock,
        "server",
        bedrock_fields(BedrockCredentials::ServerRole, None, None, None, None),
    )
    .await;
    bedrock_connection(
        &pools,
        &crypto,
        client,
        bedrock,
        "client-server",
        bedrock_fields(BedrockCredentials::ServerRole, None, None, None, None),
    )
    .await;
    // A role ARN must look like one.
    {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let (auth_scheme, settings, secrets) = bedrock_fields(
            BedrockCredentials::ServerRole,
            None,
            None,
            Some("not-an-arn"),
            None,
        );
        let input = ConnectionInput {
            name: "bad".into(),
            auth_scheme,
            settings,
            secrets,
            ..ConnectionInput::default()
        };
        assert!(
            connections::create(&mut tx, &crypto, &ctx, msp, bedrock, &input)
                .await
                .is_err()
        );
    }
    let model = "amazon.nova-pro-v1:0";
    let call = |ai: Ai, connection: &'static str, at: Uuid| async move {
        ai.complete_with(
            at,
            PURPOSE,
            &choice("bedrock", Some(connection), Some(model)),
            &request("Hi"),
        )
        .await
    };
    let plain = Ai::new(pools.app.clone(), crypto.clone(), reqwest::Client::new());
    let aws = Arc::new(huxley_ai::AwsConfig {
        server_role: true,
        sts_endpoint: Some(format!("{url}/sts")),
        imds_endpoint: Some(url.clone()),
    });
    let allowed = plain.clone().with_aws(aws.clone());

    call(plain.clone(), "api-key", msp).await.unwrap();
    let no_sts = Ai::new(pools.app.clone(), crypto.clone(), reqwest::Client::new()).with_aws(
        Arc::new(huxley_ai::AwsConfig {
            sts_endpoint: Some(format!("{url}/sts")),
            ..huxley_ai::AwsConfig::default()
        }),
    );
    call(no_sts.clone(), "assumed", msp).await.unwrap();
    call(no_sts, "assumed", msp).await.unwrap();
    let refused = call(plain, "server", msp).await.unwrap_err();
    assert!(refused.to_string().contains("SERVER_ROLE"), "{refused}");
    let client_refused = call(allowed.clone(), "client-server", client)
        .await
        .unwrap_err();
    assert!(
        client_refused.to_string().contains("MSP organization"),
        "{client_refused}"
    );
    // Without AWS_* in the environment, the server's role is the instance's.
    let has_aws_env = std::env::vars().any(|(k, _)| {
        k == "AWS_WEB_IDENTITY_TOKEN_FILE" || k.starts_with("AWS_CONTAINER_CREDENTIALS")
    });
    if !has_aws_env {
        call(allowed, "server", msp).await.unwrap();
    }

    let seen = seen.lock().unwrap();
    let converse: Vec<&HeaderMap> = seen
        .iter()
        .filter(|(path, ..)| path.starts_with("converse:"))
        .map(|(_, headers, _)| headers)
        .collect();
    // The API key, as a bearer token and unsigned.
    assert_eq!(converse[0]["authorization"], "Bearer ABSKbedrockapikey");
    assert!(!converse[0].contains_key("x-amz-date"));
    // The assumed role's temporary key, with its session token.
    for headers in &converse[1..3] {
        let auth = headers["authorization"].to_str().unwrap();
        assert!(
            auth.starts_with("AWS4-HMAC-SHA256 Credential=ASIAASSUMEDROLE/"),
            "{auth}"
        );
        assert_eq!(headers["x-amz-security-token"], "assumed-session-token");
    }
    let sts: Vec<_> = seen.iter().filter(|(path, ..)| path == "sts").collect();
    assert_eq!(sts.len(), 1, "the assumed role is cached");
    let (_, sts_headers, form) = sts[0];
    assert_eq!(form["Action"], "AssumeRole");
    assert_eq!(form["RoleArn"], arn);
    assert_eq!(form["ExternalId"], "ext-42");
    assert!(
        form["RoleSessionName"]
            .as_str()
            .unwrap()
            .starts_with("huxley-")
    );
    let auth = sts_headers["authorization"].to_str().unwrap();
    assert!(
        auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIALONGLIVED/")
            && auth.contains("/eu-west-1/sts/aws4_request"),
        "{auth}"
    );
    if !has_aws_env {
        assert_eq!(converse.len(), 4);
        assert!(
            converse[3]["authorization"]
                .to_str()
                .unwrap()
                .contains("Credential=ASIAINSTANCE/")
        );
        assert_eq!(converse[3]["x-amz-security-token"], "instance-token");
        let token = seen.iter().find(|(p, ..)| p == "imds-token").unwrap();
        assert_eq!(token.1["x-aws-ec2-metadata-token-ttl-seconds"], "300");
    }
    // No long-lived secret travelled.
    assert!(!format!("{seen:?}").contains("long/lived"));
}

/// A call logged at `at` through `connection`, of `tokens` tokens.
async fn logged_call(
    pools: &TestPools,
    org: Uuid,
    connection: Uuid,
    tokens: i64,
    at: time::OffsetDateTime,
) {
    sqlx::query(
        "INSERT INTO ai_calls (id, org_id, connection_id, feature, model, input_tokens, outcome, created_at) \
         VALUES ($1, $2, $3, 'test', 'm', $4, 'ok', $5)",
    )
    .bind(huxley_core::new_id())
    .bind(org)
    .bind(connection)
    .bind(tokens)
    .bind(at)
    .execute(&pools.owner)
    .await
    .unwrap();
}

#[tokio::test]
async fn daily_budgets_start_over_at_the_organizations_midnight() {
    use huxley_ai::budget::{Period, window};
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let ai = Ai::new(pools.app.clone(), s.crypto.clone(), reqwest::Client::new());
    // UTC+14: the organization's day is rarely UTC's.
    let zone = "Pacific/Kiritimati";
    sqlx::query(
        "INSERT INTO org_settings (org_id, key, value) VALUES ($1, 'general.timezone', $2)",
    )
    .bind(s.msp)
    .bind(json!(zone))
    .execute(&pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO ai_budgets (connection_id, org_id, token_budget, period, stop_at_budget) \
         VALUES ($1, $2, 60, 'day', true)",
    )
    .bind(s.msp_connection)
    .bind(s.msp)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let today = window(
        Period::Day,
        &jiff::tz::TimeZone::get(zone).unwrap(),
        time::OffsetDateTime::now_utc(),
    )
    .unwrap();
    // A big call just before the organization's midnight is yesterday's.
    logged_call(
        &pools,
        s.msp,
        s.msp_connection,
        1000,
        today.starts - time::Duration::seconds(1),
    )
    .await;
    let anthropic = choice("anthropic", None, None);
    ai.complete_with(s.msp, PURPOSE, &anthropic, &request("one"))
        .await
        .unwrap();
    // One just after it counts today: 50 + 20 is over 60.
    logged_call(
        &pools,
        s.msp,
        s.msp_connection,
        20,
        today.starts + time::Duration::seconds(1),
    )
    .await;
    let over = ai
        .complete_with(s.msp, PURPOSE, &anthropic, &request("two"))
        .await
        .unwrap_err();
    assert_eq!(
        over,
        AiError::OverBudget {
            used: 70,
            budget: 60
        }
    );
    // The alerts are today's, dated by the organization's day.
    let dated: Vec<(String, String)> = sqlx::query_as(
        "SELECT period, period_start::text FROM ai_budget_alerts WHERE connection_id = $1 LIMIT 1",
    )
    .bind(s.msp_connection)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(dated, [("day".to_owned(), today.first_day.to_string())]);
}
