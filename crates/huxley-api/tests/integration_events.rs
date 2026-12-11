//! Integration events (ADR-129) over HTTP, against a real PostgreSQL:
//! callbacks on a connection's URL are verified, deduped, recorded in the
//! inbox and dispatched to `integration_event` triggers in the
//! connection's organization.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_orgs::OrgKind;
use ring::hmac;
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

fn crypto(pools: &TestPools) -> Crypto {
    Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring())
}

fn app(pools: &TestPools) -> axum::Router {
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto(pools),
    );
    router(AppState::new(
        pools.app.clone(),
        auth,
        crypto(pools),
        ApiConfig::default(),
    ))
}

fn engine(pools: &TestPools) -> huxley_engine::Engine {
    huxley_engine::Engine::new(pools.app.clone(), crypto(pools))
}

/// An MSP with two clients, an integration with events at the MSP, and a
/// connection in each client.
struct Setup {
    msp: Uuid,
    client_a: Uuid,
    client_b: Uuid,
    integration: String,
    conn_a: Uuid,
    conn_b: Uuid,
}

fn suffix() -> String {
    Uuid::now_v7().simple().to_string()[20..].to_owned()
}

async fn setup(pools: &TestPools) -> Setup {
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let msp = huxley_orgs::create(&mut tx, &ctx, root, OrgKind::Provider, &unique("MSP"))
        .await
        .unwrap()
        .id;
    let client_a = huxley_orgs::create(&mut tx, &ctx, msp, OrgKind::Client, &unique("A"))
        .await
        .unwrap()
        .id;
    let client_b = huxley_orgs::create(&mut tx, &ctx, msp, OrgKind::Client, &unique("B"))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    // The org's first data key audits on its own: make it first.
    crypto(pools)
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
    let integration = format!("rmm-{}", suffix());
    let spec = "openapi: 3.0.3\ninfo: { title: RMM, version: '1' }\n\
                servers: [ { url: 'https://rmm.example.com' } ]\n\
                paths:\n  /devices:\n    get: { operationId: listDevices, responses: { '200': { description: ok } } }\n";
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let created = huxley_integrations::store::create(&mut tx, &ctx, msp, Some(&integration), spec)
        .await
        .unwrap();
    let overlay: huxley_integrations::overlay::Overlay = serde_json::from_value(json!({
        "events": {
            "verify": {
                "type": "hmac", "header": "x-signature", "prefix": "sha256=", "secret": "generated"
            },
            "handshake": { "query": "validationToken" },
            "type": "body.event",
            "dedupe": "body.id",
            "types": [
                { "name": "device.offline", "description": "A device stopped checking in." },
                { "name": "device.online" }
            ]
        }
    }))
    .unwrap();
    huxley_integrations::store::set_overlay(&mut tx, &ctx, created.summary.id, overlay)
        .await
        .unwrap();
    let mut ids = Vec::new();
    for (org, key) in [(client_a, "rmm-a"), (client_b, "rmm-b")] {
        let input = huxley_integrations::connections::ConnectionInput {
            name: key.into(),
            key: Some(key.into()),
            ..huxley_integrations::connections::ConnectionInput::default()
        };
        let view = huxley_integrations::connections::create(
            &mut tx,
            &crypto(pools),
            &ctx,
            org,
            created.summary.id,
            &input,
        )
        .await
        .unwrap();
        ids.push(view.id);
    }
    tx.commit().await.unwrap();
    Setup {
        msp,
        client_a,
        client_b,
        integration,
        conn_a: ids[0],
        conn_b: ids[1],
    }
}

/// Publishes a workflow at `org` with `trigger`; returns its id.
async fn workflow(pools: &TestPools, org: Uuid, trigger: Value) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let document = json!({
        "apiVersion": "usehuxley.io/v1",
        "kind": "Workflow",
        "metadata": { "key": format!("on-event-{}", suffix()), "name": "On event" },
        "spec": {
            "triggers": [trigger],
            "steps": [{ "id": "seen", "type": "transform", "output": "{{ trigger.type }}" }]
        }
    });
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let created = huxley_workflows::create(&mut tx, &ctx, &expr, org, document)
        .await
        .unwrap();
    huxley_workflows::publish(&mut tx, &ctx, &expr, created.summary.id, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    created.summary.id
}

/// The connection's inbound path and generated secret.
async fn endpoint(pools: &TestPools, connection: Uuid) -> (String, String) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let e = huxley_integrations::connections::event_endpoint(&mut tx, &crypto(pools), connection)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (
        format!("/hooks/c/{connection}/{}", e.token),
        e.secret.to_string(),
    )
}

fn sign(secret: &str, body: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let tag = hmac::sign(&key, body.as_bytes());
    format!(
        "sha256={}",
        tag.as_ref().iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
    )
}

async fn post(
    app: &axum::Router,
    uri: &str,
    headers: &[(&str, String)],
    body: &str,
) -> (StatusCode, String) {
    let mut req = Request::post(uri).header("content-type", "application/json");
    for (name, value) in headers {
        req = req.header(*name, value);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn send(app: &axum::Router, path: &str, secret: &str, body: &Value) -> (StatusCode, Value) {
    let body = body.to_string();
    let (status, text) = post(app, path, &[("x-signature", sign(secret, &body))], &body).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// `(org, trigger_type, trigger)` of each run of `workflow`.
async fn runs(pools: &TestPools, workflow: Uuid) -> Vec<(Uuid, String, Value)> {
    sqlx::query_as(
        "SELECT org_id, trigger_type, trigger FROM runs WHERE workflow_id = $1 ORDER BY id",
    )
    .bind(workflow)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

async fn dispatch_all(pools: &TestPools) {
    let engine = engine(pools);
    // Other tests' events may be pending too: drain until none are.
    for _ in 0..20 {
        huxley_triggers::integration_events::dispatch(&engine, &crypto(pools))
            .await
            .unwrap();
        let pending: i64 =
            sqlx::query_scalar("SELECT count(*) FROM integration_events WHERE status = 'pending'")
                .fetch_one(&pools.owner)
                .await
                .unwrap();
        if pending == 0 {
            break;
        }
    }
}

#[tokio::test]
async fn handshakes_verification_and_dedupe() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let app = app(&pools);
    let (path, secret) = endpoint(&pools, s.conn_a).await;

    // Graph-style handshake: the token comes back as plain text.
    let (status, text) = post(&app, &format!("{path}?validationToken=abc%20123"), &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(text, "abc 123");

    // Wrong token, unknown connection: not found, alike.
    let wrong = format!("/hooks/c/{}/nope", s.conn_a);
    assert_eq!(post(&app, &wrong, &[], "{}").await.0, StatusCode::NOT_FOUND);
    let unknown = format!("/hooks/c/{}/nope", Uuid::now_v7());
    assert_eq!(
        post(&app, &unknown, &[], "{}").await.0,
        StatusCode::NOT_FOUND
    );

    // Unsigned or wrongly signed: refused, recorded without the payload.
    let event = json!({ "id": "e1", "event": "device.offline", "severity": "high" });
    let (status, _) = post(&app, &path, &[], &event.to_string()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        send(&app, &path, "not-the-secret", &event).await.0,
        StatusCode::UNAUTHORIZED
    );
    let refused: Vec<(bool, String, Option<Value>, String)> = sqlx::query_as(
        "SELECT verified, verification, payload, status::text FROM integration_events \
          WHERE connection_id = $1 ORDER BY id",
    )
    .bind(s.conn_a)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(refused.len(), 2);
    assert!(
        refused
            .iter()
            .all(|(verified, _, payload, status)| !verified
                && payload.is_none()
                && status == "rejected")
    );
    assert_eq!(refused[0].1, "missing signature");

    // Signed: recorded once, however often it's sent.
    let (status, body) = send(&app, &path, &secret, &event).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body, json!({ "received": 1, "duplicates": 0 }));
    let (status, body) = send(&app, &path, &secret, &event).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(body, json!({ "received": 0, "duplicates": 1 }));
    let recorded: Vec<(String, String, Value, Value)> = sqlx::query_as(
        "SELECT event_type, verification, payload, headers FROM integration_events \
          WHERE connection_id = $1 AND verified",
    )
    .bind(s.conn_a)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, "device.offline");
    assert_eq!(recorded[0].1, "hmac");
    assert_eq!(recorded[0].2, event);
    assert_eq!(
        recorded[0].3["x-signature"],
        json!(huxley_expr::REDACTED),
        "signatures aren't kept"
    );
}

#[tokio::test]
async fn events_start_runs_in_the_connections_org() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let app = app(&pools);
    // At the MSP: any connection, offline events of high severity.
    let any = workflow(
        &pools,
        s.msp,
        json!({
            "type": "integration_event",
            "integration": s.integration,
            "event": "device.*",
            "filter": "{{ event.payload.severity == 'high' and event.connection.key is defined }}"
        }),
    )
    .await;
    // Only client B's connection, a list of types.
    let only_b = workflow(
        &pools,
        s.msp,
        json!({
            "type": "integration_event",
            "integration": s.integration,
            "event": ["device.online", "device.offline"],
            "connection": "rmm-b"
        }),
    )
    .await;
    // Switched off: never starts.
    let off = workflow(
        &pools,
        s.msp,
        json!({
            "type": "integration_event", "integration": s.integration, "event": "*", "disabled": true
        }),
    )
    .await;
    // In client A: doesn't see client B's events.
    let in_a = workflow(
        &pools,
        s.client_a,
        json!({ "type": "integration_event", "integration": s.integration, "event": "*" }),
    )
    .await;

    let (path_a, secret_a) = endpoint(&pools, s.conn_a).await;
    let (path_b, secret_b) = endpoint(&pools, s.conn_b).await;
    let high = json!({ "id": "1", "event": "device.offline", "severity": "high" });
    let low = json!({ "id": "2", "event": "device.offline", "severity": "low" });
    assert_eq!(
        send(&app, &path_a, &secret_a, &high).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        send(&app, &path_a, &secret_a, &low).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        send(&app, &path_b, &secret_b, &high).await.0,
        StatusCode::ACCEPTED
    );
    // B's secret doesn't work on A's URL.
    let other = json!({ "id": "3", "event": "device.offline" });
    assert_eq!(
        send(&app, &path_a, &secret_b, &other).await.0,
        StatusCode::UNAUTHORIZED
    );
    dispatch_all(&pools).await;

    let any_runs = runs(&pools, any).await;
    assert_eq!(any_runs.len(), 2, "the high events, from both clients");
    let orgs: Vec<Uuid> = any_runs.iter().map(|r| r.0).collect();
    assert!(orgs.contains(&s.client_a) && orgs.contains(&s.client_b));
    let (_, trigger_type, trigger) = &any_runs[0];
    assert_eq!(trigger_type, "integration_event");
    assert_eq!(trigger["type"], "device.offline");
    assert_eq!(trigger["integration"], json!(s.integration));
    assert_eq!(trigger["payload"]["severity"], "high");
    assert!(trigger["received_at"].is_string());
    assert_eq!(trigger["trigger_id"], "integration_event");

    let b_runs = runs(&pools, only_b).await;
    assert_eq!(b_runs.len(), 1);
    assert_eq!(b_runs[0].0, s.client_b);
    assert_eq!(b_runs[0].2["connection"]["key"], "rmm-b");
    assert_eq!(runs(&pools, off).await.len(), 0);
    let a_runs = runs(&pools, in_a).await;
    assert_eq!(a_runs.len(), 2, "both of A's events, none of B's");
    assert!(a_runs.iter().all(|r| r.0 == s.client_a));

    // The low event started only in_a's run; it isn't unhandled.
    let statuses: Vec<(String, i32)> = sqlx::query_as(
        "SELECT status::text, cardinality(run_ids) FROM integration_events \
          WHERE connection_id = $1 AND verified ORDER BY received_at",
    )
    .bind(s.conn_a)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        statuses,
        [("dispatched".to_owned(), 2), ("dispatched".to_owned(), 1)]
    );
}

#[tokio::test]
async fn replays_start_runs_again_and_unhandled_events_show() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let app = app(&pools);
    let (path, secret) = endpoint(&pools, s.conn_a).await;
    let event = json!({ "id": "r1", "event": "device.online" });
    assert_eq!(
        send(&app, &path, &secret, &event).await.0,
        StatusCode::ACCEPTED
    );
    dispatch_all(&pools).await;
    let (id, runs_before, unhandled): (Uuid, Vec<Uuid>, bool) = sqlx::query_as(
        "SELECT id, run_ids, status = 'dispatched' AND cardinality(run_ids) = 0 \
           FROM integration_events WHERE connection_id = $1 AND verified",
    )
    .bind(s.conn_a)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(runs_before, [] as [Uuid; 0]);
    assert!(unhandled, "no workflow wanted it");

    // A workflow published afterwards gets it on replay.
    let later = workflow(
        &pools,
        s.client_a,
        json!({ "type": "integration_event", "integration": s.integration, "event": "device.online" }),
    )
    .await;
    let engine = engine(&pools);
    let started = huxley_triggers::integration_events::replay(&engine, &crypto(&pools), id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(started.len(), 1);
    let again = huxley_triggers::integration_events::replay(&engine, &crypto(&pools), id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.len(), 1);
    let (run_ids, replays): (Vec<Uuid>, i32) =
        sqlx::query_as("SELECT run_ids, replays FROM integration_events WHERE id = $1")
            .bind(id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(run_ids, [started[0], again[0]]);
    assert_eq!(replays, 2);
    assert_eq!(runs(&pools, later).await.len(), 2);

    // Refused callbacks can't be replayed.
    let (status, _) = post(&app, &path, &[], "{}").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let refused: Uuid = sqlx::query_scalar(
        "SELECT id FROM integration_events WHERE connection_id = $1 AND NOT verified",
    )
    .bind(s.conn_a)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        huxley_triggers::integration_events::replay(&engine, &crypto(&pools), refused)
            .await
            .unwrap(),
        Err(huxley_triggers::integration_events::NotReplayable::Refused)
    );
}

#[tokio::test]
async fn another_org_cannot_see_the_inbox() {
    let Some(pools) = pools().await else { return };
    let s = setup(&pools).await;
    let app = app(&pools);
    let (path, secret) = endpoint(&pools, s.conn_a).await;
    let event = json!({ "id": "x1", "event": "device.offline" });
    assert_eq!(
        send(&app, &path, &secret, &event).await.0,
        StatusCode::ACCEPTED
    );

    let count = |scope: OrgScope| {
        let pools = &pools;
        let conn = s.conn_a;
        async move {
            let mut tx = begin_scoped(&pools.app, &scope).await.unwrap();
            let n: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM integration_events WHERE connection_id = $1",
            )
            .bind(conn)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
            n
        }
    };
    assert_eq!(count(OrgScope::Orgs(vec![s.client_a])).await, 1);
    assert_eq!(count(OrgScope::Orgs(vec![s.client_b])).await, 0);
    // Nor write into it.
    let mut tx = begin_scoped(&pools.app, &OrgScope::Orgs(vec![s.client_b]))
        .await
        .unwrap();
    let forged = sqlx::query(
        "INSERT INTO integration_events (id, org_id, connection_id, integration_key, verified, \
                verification, status) VALUES ($1, $2, $3, 'x', true, 'hmac', 'pending')",
    )
    .bind(Uuid::now_v7())
    .bind(s.client_a)
    .bind(s.conn_a)
    .execute(&mut *tx)
    .await;
    assert!(forged.is_err(), "row-level security refuses it");
}
