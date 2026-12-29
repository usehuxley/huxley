//! Discovery profiles and their collectors (ADR-158, slice D4): only a
//! client's own agent devices collect for it, a profile's scan goes to its
//! first collector that's ready and on to the next when one doesn't take
//! it, and the client's off switch in the portal wins over all of it.

use std::sync::Arc;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_agent_crypto::DeviceKemKey;
use huxley_agent_gateway::{ca, registry};
use huxley_agent_proto::policy::Policy;
use huxley_api::agent_routes::AgentsApi;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "discovery profile passphrase";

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

/// An active device of `org` with `[discovery]` in its config, online.
async fn collector(
    app: &axum::Router,
    pools: &TestPools,
    owner: &str,
    org: Uuid,
    hostname: &str,
) -> Uuid {
    let (_, token) = call(
        app,
        "POST",
        "/api/v1/agents/tokens",
        owner,
        Some(json!({ "orgId": org, "name": hostname, "expiresInDays": 1, "maxUses": 1 })),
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
            hostname: hostname.into(),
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
        app,
        "POST",
        &format!("/api/v1/agents/devices/{device}/approve"),
        owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query(
        "INSERT INTO agent_discovery (device_id, org_id, enabled, allow_count, max_hosts) \
         VALUES ($1, $2, true, 1, 4096)",
    )
    .bind(device)
    .bind(org)
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query("UPDATE agent_devices SET last_seen_at = now() WHERE id = $1")
        .bind(device)
        .execute(&pools.owner)
        .await
        .unwrap();
    device
}

/// A portal account for a new contact at `org` with `role`, signed in.
async fn portal_user(
    app: &axum::Router,
    pools: &TestPools,
    staff: &str,
    org: Uuid,
    role: &str,
) -> String {
    let email = format!(
        "{}@{}.example",
        unique(role).replace(' ', "."),
        org.simple()
    );
    let (status, contact) = call(
        app,
        "POST",
        &format!("/api/v1/orgs/{org}/contacts"),
        staff,
        Some(json!({ "firstName": "Pat", "lastName": "Client", "email": email })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{contact}");
    let (status, invited) = call(
        app,
        "POST",
        &format!(
            "/api/v1/contacts/{}/portal-access",
            contact["id"].as_str().unwrap()
        ),
        staff,
        Some(json!({ "role": role })),
    )
    .await;
    assert!(status.is_success(), "{invited}");
    let account: Uuid = invited["account"]["id"].as_str().unwrap().parse().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let secret = huxley_portal::signin::issue_link(&mut tx, account)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    huxley_testkit::portal_redeem(app, &email, &secret).await
}

async fn scan_row(
    pools: &TestPools,
    id: &Value,
) -> (String, Option<Uuid>, Option<Uuid>, Option<Uuid>) {
    let id: Uuid = id.as_str().unwrap().parse().unwrap();
    sqlx::query_as(
        "SELECT status, reissued_as, chain_id, device_id FROM discovery_scans WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&pools.owner)
    .await
    .unwrap()
}

async fn hand_on(pools: &TestPools) -> usize {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let n = huxley_agent_gateway::scans::hand_on(&mut tx, &crypto)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    n
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a profile's whole life, in order
async fn profiles_scan_with_the_client_s_own_collectors_in_order() {
    let Some(db) = huxley_db::testing::isolated("discovery_profiles").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
    for module in ["crm", "servicedesk", "cmdb", "portal"] {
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
    // The client's own admin: discovery:manage at the client only.
    let client_admin =
        huxley_testkit::sign_in(&app, &user(&pools, "admin", Some(client)).await, PASSWORD).await;

    let first = collector(&app, &pools, &owner, client, "client-01").await;
    let second = collector(&app, &pools, &owner, client, "client-02").await;
    let msp_device = collector(&app, &pools, &owner, msp, "msp-01").await;

    // Every server-side gate open: the MSP's opt-in, and a signed policy
    // with discovery on.
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/discovery/settings/{client}"),
        &owner,
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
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
    let (status, body) = call(
        &app,
        "PUT",
        "/api/v1/agents/policy-rules",
        &owner,
        Some(json!({ "orgId": msp, "rules": { "adhocEnabled": false, "discoveryEnabled": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    let draft: Policy = serde_json::from_value(state["draft"].clone()).unwrap();
    assert!(draft.discovery.enabled);
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/policy",
        &owner,
        Some(json!({ "orgId": msp, "signed": draft.sign(&[&key]).unwrap() })),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");

    // Collectors to pick: the client's own devices only.
    let (status, picks) = call(
        &app,
        "GET",
        &format!("/api/v1/discovery/collectors?orgId={client}"),
        &tech,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{picks}");
    let picked: Vec<&str> = picks
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["hostname"].as_str().unwrap())
        .collect();
    assert_eq!(picked, ["client-01", "client-02"]);
    assert_eq!(picks[0]["discovery"], true);
    assert_eq!(picks[0]["online"], true);

    // A profile: technicians can't make one; nobody can make one that
    // collects with a provider's device, and the client's own admin can't
    // make one at the provider.
    let profile = json!({
        "orgId": client, "name": "Head office", "ranges": ["192.168.10.0/24"],
        "tcpPorts": [80, 443], "collectors": [first, second],
    });
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/discovery/profiles",
        &tech,
        Some(profile.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (cookie, bad) in [
        (
            &owner,
            json!({ "orgId": client, "name": "MSP's", "ranges": ["10.0.0.0/24"], "collectors": [msp_device] }),
        ),
        (
            &client_admin,
            json!({ "orgId": client, "name": "MSP's", "ranges": ["10.0.0.0/24"], "collectors": [msp_device] }),
        ),
        (
            &owner,
            json!({ "orgId": client, "name": "Nowhere", "ranges": ["nowhere"] }),
        ),
        (
            &owner,
            json!({ "orgId": client, "name": "SNMP", "ranges": ["10.0.0.0/24"], "methods": ["snmp"] }),
        ),
    ] {
        let (status, body) = call(
            &app,
            "POST",
            "/api/v1/discovery/profiles",
            cookie,
            Some(bad.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
    }
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/discovery/profiles",
        &client_admin,
        Some(json!({ "orgId": msp, "name": "MSP", "ranges": ["10.0.0.0/24"], "collectors": [msp_device] })),
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    // Nor can the client's admin scan with the provider's device directly.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/discovery/scans",
        &client_admin,
        Some(json!({ "deviceId": msp_device, "ranges": ["10.0.0.0/24"] })),
    )
    .await;
    assert!(
        status.is_client_error() && status != StatusCode::CREATED,
        "{status}"
    );

    let (status, made) = call(
        &app,
        "POST",
        "/api/v1/discovery/profiles",
        &owner,
        Some(profile.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(
        made["methods"],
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
    assert_eq!(made["createMissing"], "review");
    assert_eq!(made["pickupSecs"], 120);
    let id = made["id"].as_str().unwrap().to_owned();
    let (status, list) = call(&app, "GET", "/api/v1/discovery/profiles", &tech, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/discovery/profiles/{id}"),
        &tech,
        Some(profile.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Changes need the version read.
    let mut changed = profile.clone();
    changed["name"] = json!("Head office LAN");
    changed["version"] = json!(99);
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/discovery/profiles/{id}"),
        &owner,
        Some(changed.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    changed["version"] = json!(1);
    let (status, body) = call(
        &app,
        "PUT",
        &format!("/api/v1/discovery/profiles/{id}"),
        &owner,
        Some(changed),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["version"], 2);
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE org_id = $1 AND action LIKE 'discovery.profile_%' ORDER BY id",
    )
    .bind(client)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        audited,
        ["discovery.profile_created", "discovery.profile_updated"]
    );

    // Scan now: only the profile's ranges and methods.
    let scan_now = |body: Value| {
        let (app, owner, id) = (&app, &owner, &id);
        async move {
            call(
                app,
                "POST",
                &format!("/api/v1/discovery/profiles/{id}/scan"),
                owner,
                Some(body),
            )
            .await
        }
    };
    for bad in [
        json!({ "ranges": ["10.0.0.0/8"] }),
        json!({ "methods": ["snmp"] }),
        json!({ "collector": msp_device }),
    ] {
        let (status, body) = scan_now(bad.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
    }
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/discovery/profiles/{id}/scan"),
        &tech,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The first collector that's ready: the first, then (while it's busy)
    // the second, then none.
    let (status, a) = scan_now(json!({ "ranges": ["192.168.10.0/25"] })).await;
    assert_eq!(status, StatusCode::CREATED, "{a}");
    assert_eq!(a["deviceId"], first.to_string());
    assert_eq!(a["ranges"], json!(["192.168.10.0/25"]));
    assert_eq!(a["profileName"], "Head office LAN");
    let (status, b) = scan_now(json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{b}");
    assert_eq!(b["deviceId"], second.to_string());
    let (status, body) = scan_now(json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("no collector is ready"), "{body}");
    sqlx::query(
        "UPDATE discovery_scans SET status = 'failed', pickup_by = NULL WHERE profile_id = $1",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .execute(&pools.owner)
    .await
    .unwrap();

    // An offline collector is passed over.
    sqlx::query("UPDATE agent_devices SET last_seen_at = now() - interval '1 hour' WHERE id = $1")
        .bind(first)
        .execute(&pools.owner)
        .await
        .unwrap();
    let (status, c) = scan_now(json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{c}");
    assert_eq!(c["deviceId"], second.to_string());
    sqlx::query(
        "UPDATE discovery_scans SET status = 'failed', pickup_by = NULL WHERE profile_id = $1",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query("UPDATE agent_devices SET last_seen_at = now() WHERE id = $1")
        .bind(first)
        .execute(&pools.owner)
        .await
        .unwrap();

    // A collector that doesn't take the scan in time hands it on, once
    // per collector.
    let (status, d) = scan_now(json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{d}");
    assert_eq!(d["deviceId"], first.to_string());
    assert_eq!(hand_on(&pools).await, 0, "not due yet");
    sqlx::query("UPDATE discovery_scans SET pickup_by = now() - interval '1 second' WHERE id = $1")
        .bind(Uuid::parse_str(d["id"].as_str().unwrap()).unwrap())
        .execute(&pools.owner)
        .await
        .unwrap();
    assert_eq!(hand_on(&pools).await, 1);
    let (status, reissued, chain, _) = scan_row(&pools, &d["id"]).await;
    assert_eq!(status, "expired");
    let next = reissued.expect("handed on");
    let (status, _, next_chain, next_device) = scan_row(&pools, &json!(next.to_string())).await;
    assert_eq!(status, "queued");
    assert_eq!(next_device, Some(second));
    assert_eq!(next_chain, chain);
    sqlx::query("UPDATE discovery_scans SET pickup_by = now() - interval '1 second' WHERE id = $1")
        .bind(next)
        .execute(&pools.owner)
        .await
        .unwrap();
    assert_eq!(
        hand_on(&pools).await,
        0,
        "no collector left that hasn't had it"
    );
    let (status, _, _, _) = scan_row(&pools, &json!(next.to_string())).await;
    assert_eq!(status, "queued", "left to be taken or to expire");

    let (status, scans) = call(
        &app,
        "GET",
        &format!("/api/v1/discovery/scans?profileId={id}"),
        &tech,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{scans}");
    assert_eq!(scans.as_array().unwrap().len(), 5);
    assert_eq!(scans[0]["id"], next.to_string());
    assert_eq!(scans[0]["deviceHostname"], "client-02");
    assert_eq!(scans[1]["reissuedAs"], next.to_string());

    // The client's portal: its scans and collectors, and its off switch,
    // which wins over the MSP's setup.
    let admin = portal_user(&app, &pools, &owner, client, "client_admin").await;
    let viewer = portal_user(&app, &pools, &owner, client, "client_user").await;
    let (status, seen) = call(&app, "GET", "/api/portal/v1/agents/discovery", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(seen["providerEnabled"], true);
    assert_eq!(seen["allowed"], true);
    assert_eq!(seen["canManage"], true);
    assert_eq!(seen["collectors"].as_array().unwrap().len(), 2);
    assert_eq!(seen["scans"].as_array().unwrap().len(), 5);
    let (status, _) = call(
        &app,
        "PUT",
        "/api/portal/v1/agents/discovery",
        &viewer,
        Some(json!({ "allowed": false })),
    )
    .await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
        "{status}"
    );
    let (status, body) = call(
        &app,
        "PUT",
        "/api/portal/v1/agents/discovery",
        &admin,
        Some(json!({ "allowed": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["clientAllowed"], false);
    let (status, _, _, _) = scan_row(&pools, &json!(next.to_string())).await;
    assert_eq!(status, "rejected", "a scan not yet started is cancelled");
    let (status, body) = scan_now(json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("switched"), "{body}");
    let finished: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'discovery.scan_finished' AND subject_id = $1",
    )
    .bind(next)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(finished, 1);
    let (status, _) = call(
        &app,
        "PUT",
        "/api/portal/v1/agents/discovery",
        &admin,
        Some(json!({ "allowed": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = scan_now(json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // Deleting a profile keeps its scans.
    let (status, _) = call(
        &app,
        "DELETE",
        &format!("/api/v1/discovery/profiles/{id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM discovery_scans WHERE org_id = $1")
        .bind(client)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(kept, 6);
}
