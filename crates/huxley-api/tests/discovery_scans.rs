//! Scanning now through an agent (ADR-158, slice D3): a job is signed only
//! once every server-side gate is open (the device's own config, the MSP's
//! opt-in, the client's off switch, and the signed policy), and the device
//! can verify what it's sent.

use std::sync::Arc;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_agent_crypto::{DeviceKemKey, Signed};
use huxley_agent_gateway::{ca, registry};
use huxley_agent_proto::policy::Policy;
use huxley_agent_proto::scan;
use huxley_api::agent_routes::AgentsApi;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "discovery scan passphrase";

fn app(pools: &TestPools) -> axum::Router {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto.clone(),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState {
        agents: Some(Arc::new(AgentsApi {
            gateway_address: "agents.example.com:8444".into(),
            gateway_server_name: "agents.example.com".into(),
        })),
        ..AppState::new(pools.app.clone(), auth, crypto, config)
    };
    router(state)
}

async fn user(pools: &TestPools, role: &str, org: Option<Uuid>) -> String {
    let email = format!("{}@example.com", unique(role).replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Scan Tester", PASSWORD)
        .await
        .unwrap();
    match org {
        None => huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap(),
        Some(org) => {
            sqlx::query(
                "INSERT INTO role_assignments (id, user_id, role_id, org_id) \
                 SELECT $1, $2, id, $3 FROM roles WHERE key = $4 AND is_system",
            )
            .bind(Uuid::now_v7())
            .bind(u.id)
            .bind(org)
            .bind(role)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
    }
    tx.commit().await.unwrap();
    email
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: &str,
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
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn detail(body: &Value) -> &str {
    body["detail"].as_str().unwrap_or_default()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // each gate in turn, then the job
async fn scans_are_signed_only_once_every_gate_is_open() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
    for module in ["crm", "servicedesk", "cmdb"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let msp = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("MSP"),
    )
    .await
    .unwrap()
    .id;
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        msp,
        huxley_orgs::OrgKind::Client,
        &unique("Client"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let app = app(&pools);
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    let tech = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(client)).await,
        PASSWORD,
    )
    .await;

    // An active device of the client.
    let (_, token) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": client, "name": "Client", "expiresInDays": 1, "maxUses": 1 })),
    )
    .await;
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let device = registry::enroll(
        &mut tx,
        &registry::EnrollInput {
            token: token["secret"].as_str().unwrap().to_owned(),
            csr_pem: csr,
            kem_public: DeviceKemKey::generate()
                .unwrap()
                .public()
                .unwrap()
                .to_bytes(),
            hostname: "collector".into(),
            os: "linux".into(),
            hardware: [("board".to_owned(), Uuid::now_v7().to_string())].into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap()
    .device_id;
    tx.commit().await.unwrap();
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/devices/{device}/approve"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let scan = |body: Value| {
        let (app, owner) = (&app, &owner);
        async move { call(app, "POST", "/api/v1/discovery/scans", owner, Some(body)).await }
    };
    let ask = json!({ "deviceId": device, "ranges": ["192.168.10.0/24"], "tcpPorts": [80, 443] });

    // 1. The device's own config must turn discovery on.
    let (status, body) = scan(ask.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("[discovery]"), "{body}");
    sqlx::query(
        "INSERT INTO agent_discovery (device_id, org_id, enabled, allow_count, max_hosts) \
         VALUES ($1, $2, true, 1, 4096)",
    )
    .bind(device)
    .bind(client)
    .execute(&pools.owner)
    .await
    .unwrap();

    // 2. The MSP's opt-in for the client, off by default; a technician
    //    sees it but can't change it.
    let (status, body) = scan(ask.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("isn't turned on"), "{body}");
    let settings = format!("/api/v1/discovery/settings/{client}");
    let (status, body) = call(&app, "GET", &settings, &tech, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], false);
    let (status, _) = call(
        &app,
        "PUT",
        &settings,
        &tech,
        Some(json!({ "enabled": true })),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    let (status, body) = call(
        &app,
        "PUT",
        &settings,
        &owner,
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], true);

    // 3. The client hasn't switched it off.
    sqlx::query("INSERT INTO agent_client_controls (org_id, discovery_allowed) VALUES ($1, false)")
        .bind(client)
        .execute(&pools.owner)
        .await
        .unwrap();
    let (status, body) = scan(ask.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("switched"), "{body}");
    sqlx::query("UPDATE agent_client_controls SET discovery_allowed = true WHERE org_id = $1")
        .bind(client)
        .execute(&pools.owner)
        .await
        .unwrap();

    // 4. The signed policy turns discovery on: first none at all, then one
    //    with it off, then one with it on.
    let (status, body) = scan(ask.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("signed agent policy"), "{body}");
    let key = huxley_agent_crypto::SigningKey::generate(
        huxley_agent_crypto::SignatureSuite::Ed25519SlhDsaSha2_256s,
    )
    .unwrap();
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &owner,
        Some(json!({ "orgId": msp, "publicKey": key.public().to_text(), "custody": "offline" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sign_and_upload = |expect: bool| {
        let (app, owner, key) = (&app, &owner, &key);
        async move {
            let (_, state) = call(
                app,
                "GET",
                &format!("/api/v1/agents/policy?orgId={msp}"),
                owner,
                None,
            )
            .await;
            let draft: Policy = serde_json::from_value(state["draft"].clone()).unwrap();
            assert_eq!(draft.discovery.enabled, expect);
            let (status, body) = call(
                app,
                "POST",
                "/api/v1/agents/policy",
                owner,
                Some(json!({ "orgId": msp, "signed": draft.sign(&[key]).unwrap() })),
            )
            .await;
            assert!(status.is_success(), "{status}: {body}");
            draft
        }
    };
    sign_and_upload(false).await;
    let (status, body) = scan(ask.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        detail(&body).contains("doesn't allow network discovery"),
        "{body}"
    );
    let (status, body) = call(
        &app,
        "PUT",
        "/api/v1/agents/policy-rules",
        &owner,
        Some(json!({ "orgId": msp, "rules": { "adhocEnabled": false, "discoveryEnabled": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["discoveryEnabled"], true);
    let policy = sign_and_upload(true).await;

    // A technician may read scans but not start them; bad input is refused.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/discovery/scans",
        &tech,
        Some(ask.clone()),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    for bad in [
        json!({ "deviceId": device, "ranges": [] }),
        json!({ "deviceId": device, "ranges": ["not a range"] }),
        json!({ "deviceId": device, "ranges": ["10.0.0.0/24"], "methods": ["exploit"] }),
        json!({ "deviceId": device, "ranges": ["10.0.0.0/24"], "ratePps": 100_000 }),
    ] {
        let (status, body) = scan(bad.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
    }
    let (status, _) = scan(json!({ "deviceId": Uuid::now_v7(), "ranges": ["10.0.0.0/24"] })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Every gate open: a queued scan, and a job the device can verify.
    let (status, body) = scan(ask.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "queued");
    assert_eq!(body["ranges"], json!(["192.168.10.0/24"]));
    assert_eq!(
        body["methods"],
        json!([
            "neighbours",
            "nudge",
            "icmp",
            "tcp",
            "mdns",
            "ssdp",
            "netbios"
        ])
    );
    let id: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    let job: Signed = sqlx::query_scalar::<_, sqlx::types::Json<Signed>>(
        "SELECT job FROM discovery_scans WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&pools.owner)
    .await
    .unwrap()
    .0;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let checked = scan::verify_job(&job, &policy, device, client, now, |_| false).unwrap();
    assert_eq!(checked.scan_id, id);
    assert_eq!(checked.tcp_ports, [80, 443]);
    assert!(checked.expires_at - checked.not_before <= scan::MAX_VALIDITY_SECS);

    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/v1/discovery/scans/{id}"),
        &tech,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deviceId"], device.to_string());

    // One scan at a time per collector.
    let (status, body) = scan(ask).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("already"), "{body}");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'discovery.scan_requested' AND org_id = $1",
    )
    .bind(client)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(audited, 1);
}
