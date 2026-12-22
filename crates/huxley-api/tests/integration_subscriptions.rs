//! Vendor subscriptions for integration events (ADR-129), against a real
//! PostgreSQL and a mock vendor shaped like Microsoft Graph's
//! `/subscriptions`: subscribe on publish, renew before expiry and on
//! lifecycle events, unsubscribe when the last workflow stops needing it.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, State};
use http::{Request, StatusCode};
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_orgs::OrgKind;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tower::ServiceExt as _;
use uuid::Uuid;

fn crypto(pools: &TestPools) -> Crypto {
    Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring())
}

const PUBLIC_URL: &str = "https://huxley.example.com";

fn engine(pools: &TestPools) -> huxley_engine::Engine {
    let config = huxley_engine::EngineConfig {
        egress: huxley_engine::EgressConfig {
            private_hosts: vec!["127.0.0.1".into()],
            ..huxley_engine::EgressConfig::default()
        },
        ..huxley_engine::EngineConfig::default()
    };
    huxley_engine::Engine::with_config(pools.app.clone(), crypto(pools), &config)
        .with_public_url(Some(PUBLIC_URL.into()))
}

/// What the mock vendor was asked: `(method, path, body)`.
type Calls = Arc<Mutex<Vec<(String, String, Value)>>>;

fn expires_in(hours: i64) -> String {
    (OffsetDateTime::now_utc() + time::Duration::hours(hours))
        .format(&Rfc3339)
        .unwrap()
}

/// A Graph-like `/subscriptions` API. Its subscriptions last 48 hours.
async fn vendor() -> (u16, Calls) {
    let calls: Calls = Arc::default();
    let app = axum::Router::new()
        .route(
            "/v1/subscriptions",
            axum::routing::post(
                |State(calls): State<Calls>, axum::Json(body): axum::Json<Value>| async move {
                    let mut calls = calls.lock().unwrap();
                    calls.push(("POST".into(), "/subscriptions".into(), body));
                    let id = format!("sub-{}", calls.len());
                    (
                        StatusCode::CREATED,
                        axum::Json(json!({ "id": id, "expirationDateTime": expires_in(48) })),
                    )
                },
            ),
        )
        .route(
            "/v1/subscriptions/{id}",
            axum::routing::patch(
                |State(calls): State<Calls>,
                 Path(id): Path<String>,
                 axum::Json(body): axum::Json<Value>| async move {
                    calls.lock().unwrap().push((
                        "PATCH".into(),
                        format!("/subscriptions/{id}"),
                        body,
                    ));
                    axum::Json(json!({ "id": id, "expirationDateTime": expires_in(48) }))
                },
            )
            .delete(
                |State(calls): State<Calls>, Path(id): Path<String>| async move {
                    calls.lock().unwrap().push((
                        "DELETE".into(),
                        format!("/subscriptions/{id}"),
                        Value::Null,
                    ));
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (port, calls)
}

fn spec(port: u16) -> String {
    format!(
        "openapi: 3.0.3\ninfo: {{ title: Graph, version: '1' }}\n\
         servers: [ {{ url: 'http://127.0.0.1:{port}/v1' }} ]\n\
         paths:\n  /subscriptions:\n    post:\n      operationId: createSubscription\n      \
         requestBody: {{ content: {{ application/json: {{ schema: {{ type: object }} }} }} }}\n      \
         responses: {{ '201': {{ description: ok }} }}\n  \
         /subscriptions/{{id}}:\n    parameters: [ {{ name: id, in: path, required: true, schema: {{ type: string }} }} ]\n    \
         patch:\n      operationId: updateSubscription\n      \
         requestBody: {{ content: {{ application/json: {{ schema: {{ type: object }} }} }} }}\n      \
         responses: {{ '200': {{ description: ok }} }}\n    \
         delete:\n      operationId: deleteSubscription\n      responses: {{ '204': {{ description: gone }} }}\n"
    )
}

fn declaration() -> Value {
    json!({
        "verify": { "type": "client_state", "path": "item.clientState", "secret": "generated" },
        "handshake": { "query": "validationToken" },
        "items": "body.value",
        "type": "{{ item.lifecycleEvent or item.changeType }}",
        "dedupe": "item.id",
        "types": [
            { "name": "updated" },
            { "name": "deleted" },
            { "name": "reauthorizationRequired" },
            { "name": "subscriptionRemoved" }
        ],
        "subscription": {
            "subscribe": {
                "action": "createSubscription",
                "with": { "body": {
                    "changeType": "{{ events | join(',') }}",
                    "notificationUrl": "{{ url }}",
                    "lifecycleNotificationUrl": "{{ url }}",
                    "resource": "users",
                    "expirationDateTime": "{{ expires_at }}",
                    "clientState": "{{ secret }}"
                } },
                "id": "id",
                "expiresAt": "expirationDateTime"
            },
            "renew": {
                "action": "updateSubscription",
                "with": { "id": "{{ subscription.id }}", "body": { "expirationDateTime": "{{ expires_at }}" } },
                "expiresAt": "expirationDateTime"
            },
            "unsubscribe": { "action": "deleteSubscription", "with": { "id": "{{ subscription.id }}" } },
            "lifetime": "2d",
            "renewOn": ["reauthorizationRequired"],
            "resubscribeOn": ["subscriptionRemoved"]
        }
    })
}

struct Setup {
    org: Uuid,
    integration: String,
    connection: Uuid,
}

async fn setup(pools: &TestPools, port: u16) -> Setup {
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(&mut tx, &ctx, root, OrgKind::Provider, &unique("Subs"))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    crypto(pools)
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
    let integration = format!("graph-{}", &Uuid::now_v7().simple().to_string()[20..]);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let created =
        huxley_integrations::store::create(&mut tx, &ctx, org, Some(&integration), &spec(port))
            .await
            .unwrap();
    let overlay: huxley_integrations::overlay::Overlay =
        serde_json::from_value(json!({ "events": declaration() })).unwrap();
    huxley_integrations::store::set_overlay(&mut tx, &ctx, created.summary.id, overlay)
        .await
        .unwrap();
    let input = huxley_integrations::connections::ConnectionInput {
        name: "Tenant".into(),
        key: Some("tenant".into()),
        ..huxley_integrations::connections::ConnectionInput::default()
    };
    let connection = huxley_integrations::connections::create(
        &mut tx,
        &crypto(pools),
        &ctx,
        org,
        created.summary.id,
        &input,
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    Setup {
        org,
        integration,
        connection,
    }
}

fn document(key: &str, integration: &str, event: &Value, disabled: bool) -> Value {
    let mut trigger =
        json!({ "type": "integration_event", "integration": integration, "event": event });
    if disabled {
        trigger["disabled"] = json!(true);
    }
    json!({
        "apiVersion": "usehuxley.io/v1",
        "kind": "Workflow",
        "metadata": { "key": key, "name": key },
        "spec": {
            "triggers": [trigger],
            "steps": [{ "id": "a", "type": "transform", "output": 1 }]
        }
    })
}

async fn publish(pools: &TestPools, org: Uuid, document: Value) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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

async fn republish(pools: &TestPools, id: Uuid, document: Value) {
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let revision = huxley_workflows::summary(&mut tx, id)
        .await
        .unwrap()
        .revision;
    huxley_workflows::save_draft(&mut tx, &ctx, &expr, id, revision, document)
        .await
        .unwrap();
    huxley_workflows::publish(&mut tx, &ctx, &expr, id, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn archive(pools: &TestPools, id: Uuid) {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_workflows::set_archived(&mut tx, &ctx, id, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// Reconciles and works until nothing for this connection is due.
/// Works only on this connection's rows: tests run in parallel processes
/// (nextest) on one database, and a row claimed by another test's worker
/// would look "not due" here while its calls are still being made.
async fn keep(pools: &TestPools, connection: Uuid) {
    let engine = engine(pools);
    for _ in 0..5 {
        huxley_triggers::subscriptions::reconcile(&engine)
            .await
            .unwrap();
        huxley_triggers::subscriptions::work_connection(&engine, &crypto(pools), connection)
            .await
            .unwrap();
        let due: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM integration_subscriptions \
              WHERE connection_id = $1 AND next_check_at <= now()",
        )
        .bind(connection)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
        if due == 0 {
            return;
        }
    }
}

#[derive(Debug, sqlx::FromRow)]
struct Row {
    event_types: Vec<String>,
    vendor_id: Option<String>,
    expires_at: Option<OffsetDateTime>,
    status: String,
    last_error: Option<String>,
}

async fn rows(pools: &TestPools, connection: Uuid) -> Vec<Row> {
    sqlx::query_as(
        "SELECT event_types, vendor_id, expires_at, status, last_error \
           FROM integration_subscriptions WHERE connection_id = $1",
    )
    .bind(connection)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one subscription's whole life, step by step
async fn subscriptions_follow_the_published_workflows() {
    let Some(pools) = pools().await else { return };
    let (port, calls) = vendor().await;
    let s = setup(&pools, port).await;

    // Nothing published: nothing subscribed.
    keep(&pools, s.connection).await;
    assert_eq!(rows(&pools, s.connection).await.len(), 0);
    assert_eq!(calls.lock().unwrap().len(), 0);

    // Publishing a workflow that wants `updated` subscribes.
    let first_key = format!("first-{}", &Uuid::now_v7().simple().to_string()[20..]);
    let first = publish(
        &pools,
        s.org,
        document(&first_key, &s.integration, &json!("updated"), false),
    )
    .await;
    keep(&pools, s.connection).await;
    let row = &rows(&pools, s.connection).await[0];
    assert_eq!(row.status, "active", "{:?}", row.last_error);
    assert_eq!(row.vendor_id.as_deref(), Some("sub-1"));
    assert_eq!(row.event_types, ["updated"]);
    let expires = row.expires_at.unwrap();
    assert!(expires > OffsetDateTime::now_utc() + time::Duration::hours(47));
    let subscribed = calls.lock().unwrap()[0].clone();
    assert_eq!(subscribed.0, "POST");
    assert_eq!(subscribed.2["changeType"], "updated");
    assert_eq!(subscribed.2["resource"], "users");
    // The connection's own URL and generated secret.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let endpoint =
        huxley_integrations::connections::event_endpoint(&mut tx, &crypto(&pools), s.connection)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        subscribed.2["notificationUrl"],
        json!(format!(
            "{PUBLIC_URL}/hooks/c/{}/{}",
            s.connection, endpoint.token
        ))
    );
    assert_eq!(subscribed.2["clientState"], json!(endpoint.secret.as_str()));
    assert!(
        subscribed.2["expirationDateTime"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );

    // A second workflow wanting `deleted` too: subscribed again for both.
    let second_key = format!("second-{}", &Uuid::now_v7().simple().to_string()[20..]);
    let second = publish(
        &pools,
        s.org,
        document(
            &second_key,
            &s.integration,
            &json!(["deleted", "updated"]),
            false,
        ),
    )
    .await;
    keep(&pools, s.connection).await;
    let row = &rows(&pools, s.connection).await[0];
    assert_eq!(row.event_types, ["deleted", "updated"]);
    assert_eq!(row.vendor_id.as_deref(), Some("sub-3"));
    {
        let calls = calls.lock().unwrap();
        // The stale subscription went first.
        assert_eq!(calls[1].0, "DELETE");
        assert_eq!(calls[1].1, "/subscriptions/sub-1");
        assert_eq!(calls[2].2["changeType"], "deleted,updated");
    }

    // Renewed before it expires.
    sqlx::query(
        "UPDATE integration_subscriptions SET expires_at = now() + interval '1 hour', \
                next_check_at = now() WHERE connection_id = $1",
    )
    .bind(s.connection)
    .execute(&pools.owner)
    .await
    .unwrap();
    keep(&pools, s.connection).await;
    let row = &rows(&pools, s.connection).await[0];
    assert_eq!(row.status, "active");
    assert!(row.expires_at.unwrap() > OffsetDateTime::now_utc() + time::Duration::hours(47));
    {
        let calls = calls.lock().unwrap();
        let renew = calls.last().unwrap();
        assert_eq!(
            (renew.0.as_str(), renew.1.as_str()),
            ("PATCH", "/subscriptions/sub-3")
        );
        assert!(renew.2["expirationDateTime"].is_string());
    }

    // A lifecycle event renews at once.
    let app = router(AppState {
        engine: engine(&pools),
        ..AppState::new(
            pools.app.clone(),
            AuthService::new(
                pools.app.clone(),
                huxley_testkit::auth_config(),
                crypto(&pools),
            ),
            crypto(&pools),
            ApiConfig::default(),
        )
    });
    let lifecycle = json!({ "value": [{
        "subscriptionId": "sub-3",
        "clientState": endpoint.secret.as_str(),
        "lifecycleEvent": "reauthorizationRequired"
    }]});
    let res = app
        .clone()
        .oneshot(
            Request::post(format!("/hooks/c/{}/{}", s.connection, endpoint.token))
                .header("content-type", "application/json")
                .body(Body::from(lifecycle.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let patches_before = calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.0 == "PATCH")
        .count();
    keep(&pools, s.connection).await;
    let patches_after = calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.0 == "PATCH")
        .count();
    assert_eq!(patches_after, patches_before + 1);

    // Switching the second workflow's trigger off narrows it back;
    // archiving the first leaves nothing wanting it: unsubscribed.
    republish(
        &pools,
        second,
        document(
            &second_key,
            &s.integration,
            &json!(["deleted", "updated"]),
            true,
        ),
    )
    .await;
    keep(&pools, s.connection).await;
    let row = &rows(&pools, s.connection).await[0];
    assert_eq!(row.event_types, ["updated"]);
    assert_eq!(row.status, "active");
    let vendor_id = row.vendor_id.clone().unwrap();
    archive(&pools, first).await;
    keep(&pools, s.connection).await;
    assert_eq!(rows(&pools, s.connection).await.len(), 0);
    let calls = calls.lock().unwrap();
    let last = calls.last().unwrap();
    assert_eq!(
        (last.0.as_str(), last.1.clone()),
        ("DELETE", format!("/subscriptions/{vendor_id}"))
    );
}

#[tokio::test]
async fn failed_calls_are_kept_and_tried_again() {
    let Some(pools) = pools().await else { return };
    // The vendor is down: nothing listens on port 1 (binding it needs
    // root), unlike a freed ephemeral port another test could take.
    let s = setup(&pools, 1).await;
    let key = format!("down-{}", &Uuid::now_v7().simple().to_string()[20..]);
    publish(
        &pools,
        s.org,
        document(&key, &s.integration, &json!("*"), false),
    )
    .await;
    keep(&pools, s.connection).await;
    let rows = rows(&pools, s.connection).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "error");
    assert!(rows[0].last_error.is_some());
    // `*` wants every declared type.
    assert_eq!(rows[0].event_types.len(), 4);
    let (attempts, later): (i32, bool) = sqlx::query_as(
        "SELECT attempts, next_check_at > now() FROM integration_subscriptions \
          WHERE connection_id = $1",
    )
    .bind(s.connection)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(attempts, 1);
    assert!(later, "backs off before trying again");
}

/// What the mock `ConnectWise` server was asked: `(method, path, body,
/// authorization, clientId)`.
type CwCalls = Arc<Mutex<Vec<(String, String, Value, String, String)>>>;

/// A `ConnectWise` PSA server's `/system/callbacks`.
async fn connectwise() -> (u16, CwCalls) {
    fn header(h: &http::HeaderMap, name: &str) -> String {
        h.get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    }
    let calls: CwCalls = Arc::default();
    let app = axum::Router::new()
        .route(
            "/v4_6_release/apis/3.0/system/callbacks",
            axum::routing::post(
                |State(calls): State<CwCalls>,
                 h: http::HeaderMap,
                 axum::Json(body): axum::Json<Value>| async move {
                    let mut calls = calls.lock().unwrap();
                    let id = 100 + calls.len();
                    calls.push((
                        "POST".into(),
                        "/system/callbacks".into(),
                        body.clone(),
                        header(&h, "authorization"),
                        header(&h, "clientid"),
                    ));
                    let mut answer = body;
                    answer["id"] = json!(id);
                    (StatusCode::CREATED, axum::Json(answer))
                },
            ),
        )
        .route(
            "/v4_6_release/apis/3.0/system/callbacks/{id}",
            axum::routing::delete(
                |State(calls): State<CwCalls>, h: http::HeaderMap, Path(id): Path<String>| async move {
                    calls.lock().unwrap().push((
                        "DELETE".into(),
                        format!("/system/callbacks/{id}"),
                        Value::Null,
                        header(&h, "authorization"),
                        header(&h, "clientid"),
                    ));
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (port, calls)
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the pack set up, subscribed and unsubscribed
async fn the_connectwise_manage_pack_registers_one_callback_per_record_type() {
    let Some(pools) = pools().await else { return };
    let (port, calls) = connectwise().await;
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(&mut tx, &ctx, root, OrgKind::Provider, &unique("CW"))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    crypto(&pools)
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
    // The pack's own spec and overlay, pointed at the mock.
    let spec = include_str!("../../../packs/cwmanage/integrations/cwmanage.yaml")
        .replace("https://{site}/", &format!("http://127.0.0.1:{port}/"));
    let overlay: huxley_integrations::overlay::Overlay = serde_json::from_str(include_str!(
        "../../../packs/cwmanage/integrations/cwmanage.overlay.json"
    ))
    .unwrap();
    let integration = format!("cwmanage-{}", &Uuid::now_v7().simple().to_string()[20..]);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let created = huxley_integrations::store::create(&mut tx, &ctx, org, Some(&integration), &spec)
        .await
        .unwrap();
    huxley_integrations::store::set_overlay(&mut tx, &ctx, created.summary.id, overlay)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut input = huxley_integrations::connections::ConnectionInput {
        name: "Manage".into(),
        key: Some("manage".into()),
        auth_scheme: Some("apiMember".into()),
        settings: serde_json::from_value(json!({ "username": "acme+pub" })).unwrap(),
        secrets: [("password".to_owned(), "priv".to_owned())].into(),
        ..huxley_integrations::connections::ConnectionInput::default()
    };
    // The ClientID is required: it's sent with every call.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let refused = huxley_integrations::connections::create(
        &mut tx,
        &crypto(&pools),
        &ctx,
        org,
        created.summary.id,
        &input,
    )
    .await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| format!("{e:?}").contains("settings.client_id")),
        "{refused:?}"
    );
    drop(tx);
    input.settings.insert("client_id".into(), json!("cid-123"));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let connection = huxley_integrations::connections::create(
        &mut tx,
        &crypto(&pools),
        &ctx,
        org,
        created.summary.id,
        &input,
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    // Two ticket events share one callback; a company event has its own.
    let tickets = format!("tickets-{}", &Uuid::now_v7().simple().to_string()[20..]);
    publish(
        &pools,
        org,
        document(
            &tickets,
            &integration,
            &json!(["ticket.added", "ticket.updated"]),
            false,
        ),
    )
    .await;
    let companies = format!("companies-{}", &Uuid::now_v7().simple().to_string()[20..]);
    let companies = publish(
        &pools,
        org,
        document(&companies, &integration, &json!("company.updated"), false),
    )
    .await;
    keep(&pools, connection).await;
    let active = rows(&pools, connection).await;
    assert_eq!(active.len(), 2, "{active:?}");
    assert!(active.iter().all(|r| r.status == "active"), "{active:?}");
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let endpoint =
        huxley_integrations::connections::event_endpoint(&mut tx, &crypto(&pools), connection)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "{calls:?}");
        let mut types: Vec<&str> = calls
            .iter()
            .map(|c| c.2["type"].as_str().unwrap())
            .collect();
        types.sort_unstable();
        assert_eq!(types, ["Company", "Ticket"]);
        for (method, _, body, authorization, client_id) in calls.iter() {
            assert_eq!(method, "POST");
            // Every record of the type (sc-80), not changes Huxley makes.
            assert_eq!(body["level"], "Owner");
            assert_eq!(body["objectId"], 1);
            assert_eq!(body["isSelfSuppressedFlag"], true);
            assert_eq!(body["inactiveFlag"], false);
            assert_eq!(
                body["url"],
                json!(format!(
                    "{PUBLIC_URL}/hooks/c/{connection}/{}",
                    endpoint.token
                ))
            );
            // companyId+publicKey:privateKey, and the ClientID.
            assert_eq!(authorization, "Basic YWNtZStwdWI6cHJpdg==");
            assert_eq!(client_id, "cid-123");
        }
    }

    // The last company workflow gone: its callback is removed.
    archive(&pools, companies).await;
    keep(&pools, connection).await;
    let left = rows(&pools, connection).await;
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].event_types, ["ticket.added", "ticket.updated"]);
    let calls = calls.lock().unwrap();
    let removed = calls.last().unwrap();
    assert_eq!(removed.0, "DELETE");
    assert!(removed.1.starts_with("/system/callbacks/10"), "{removed:?}");
    assert_eq!(removed.4, "cid-123");
}
