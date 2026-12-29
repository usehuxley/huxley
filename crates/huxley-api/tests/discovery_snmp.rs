//! SNMP credentials for discovery (ADR-158 §5, slice D5): a profile names
//! SNMP vault items of the client or its provider (adding one needs
//! `vault:reveal` there), and each scan reveals them, audited, and seals
//! them to its collector's own key, bound to the scan, until the device
//! takes the job.

use std::sync::Arc;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_agent_crypto::{DeviceKemKey, Sealed, Signed};
use huxley_agent_gateway::{ca, registry};
use huxley_agent_proto::policy::Policy;
use huxley_agent_proto::scan::{self, DiscoveryJob};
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

const PASSWORD: &str = "discovery snmp passphrase";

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

/// An active, online device of `org` with `[discovery]`, and its key.
async fn collector(
    app: &axum::Router,
    pools: &TestPools,
    owner: &str,
    org: Uuid,
    hostname: &str,
) -> (Uuid, DeviceKemKey) {
    let (_, token) = call(
        app,
        "POST",
        "/api/v1/agents/tokens",
        owner,
        Some(json!({ "orgId": org, "name": hostname, "expiresInDays": 1, "maxUses": 1 })),
    )
    .await;
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let kem = DeviceKemKey::generate().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let device = registry::enroll(
        &mut tx,
        &registry::EnrollInput {
            token: token["secret"].as_str().unwrap().to_owned(),
            csr_pem: csr,
            kem_public: kem.public().unwrap().to_bytes(),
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
    (device, kem)
}

/// Someone with `permissions` at `org` only (a custom role).
async fn custom(pools: &TestPools, org: Uuid, permissions: &[&str]) -> String {
    let email = format!("{}@example.com", unique("custom").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Scan Setter", PASSWORD)
        .await
        .unwrap();
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO roles (id, key, name, permissions) VALUES ($1, $2, $2, $3)")
        .bind(role)
        .bind(format!("r{}", role.simple()))
        .bind(
            permissions
                .iter()
                .map(|p| (*p).to_owned())
                .collect::<Vec<_>>(),
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(u.id)
    .bind(role)
    .bind(org)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    email
}

/// A scan's signed job and its sealed secrets, as stored.
async fn stored(pools: &TestPools, id: &Value) -> (DiscoveryJob, Option<Sealed>, Value) {
    let id: Uuid = id.as_str().unwrap().parse().unwrap();
    let (job, secrets, slots): (Value, Option<Value>, Option<Value>) =
        sqlx::query_as("SELECT job, secrets, snmp_slots FROM discovery_scans WHERE id = $1")
            .bind(id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    let signed: Signed = serde_json::from_value(job).unwrap();
    let job: DiscoveryJob = serde_json::from_slice(&signed.unverified_payload().unwrap()).unwrap();
    (
        job,
        secrets.map(|s| serde_json::from_value(s).unwrap()),
        slots.unwrap_or(Value::Null),
    )
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // credentials to profile to sealed job, in order
async fn snmp_credentials_go_sealed_to_the_collector_only() {
    let Some(db) = huxley_db::testing::isolated("discovery_snmp").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
    for module in ["crm", "servicedesk", "cmdb", "vault"] {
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
    let other = huxley_orgs::create(
        &mut tx,
        &ctx,
        msp,
        huxley_orgs::OrgKind::Client,
        &unique("Other"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let app = app(&pools);
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    // Sets up discovery, but can't reveal vault secrets.
    let setter = huxley_testkit::sign_in(
        &app,
        &custom(
            &pools,
            client,
            &[
                "org:read",
                "discovery:read",
                "discovery:manage",
                "cmdb:read",
                "vault:read",
            ],
        )
        .await,
        PASSWORD,
    )
    .await;
    let (first, first_key) = collector(&app, &pools, &owner, client, "snmp-01").await;
    let (second, second_key) = collector(&app, &pools, &owner, client, "snmp-02").await;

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
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/policy",
        &owner,
        Some(json!({ "orgId": msp, "signed": draft.sign(&[&key]).unwrap() })),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");

    // The credentials: the client's v3, the provider's v2c, another
    // client's, and a login.
    let item = |org: Uuid, name: &str, extra: Value| {
        let mut body = json!({ "orgId": org, "name": name });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (app, owner) = (&app, &owner);
        async move {
            let (status, made) = call(app, "POST", "/api/v1/vault/items", owner, Some(body)).await;
            assert_eq!(status, StatusCode::CREATED, "{made}");
            made["id"].as_str().unwrap().to_owned()
        }
    };
    let v3 = item(
        client,
        "Switches",
        json!({ "kind": "snmp", "username": "huxley",
                "snmp": { "version": "v3", "authKey": "auth-secret-1", "privKey": "priv-secret-1" } }),
    )
    .await;
    let v2 = item(
        msp,
        "MSP printers",
        json!({ "kind": "snmp", "snmp": { "version": "v2c", "community": "c0mmunity-x" } }),
    )
    .await;
    let others = item(
        other,
        "Other's",
        json!({ "kind": "snmp", "snmp": { "version": "v2c", "community": "theirs" } }),
    )
    .await;
    let login = item(client, "Login", json!({ "kind": "login", "secret": "pw" })).await;
    let (status, listed) = call(
        &app,
        "GET",
        &format!("/api/v1/vault/items?orgId={client}&kind=snmp"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["snmp"]["securityLevel"], "authPriv");
    assert!(!listed.to_string().contains("auth-secret-1"));
    // What a profile of the client can pick: its own and its provider's.
    let (status, usable) = call(
        &app,
        "GET",
        &format!("/api/v1/discovery/snmp-credentials?orgId={client}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{usable}");
    let names: Vec<&str> = usable
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Switches", "MSP printers"]);

    let profile = |items: Vec<&str>| {
        json!({
            "orgId": client, "name": "Core", "ranges": ["192.168.10.0/24"],
            "methods": ["tcp", "snmp"], "snmpItems": items, "collectors": [first, second],
        })
    };
    for bad in [vec![others.as_str()], vec![login.as_str()], vec![]] {
        let (status, body) = call(
            &app,
            "POST",
            "/api/v1/discovery/profiles",
            &owner,
            Some(profile(bad.clone())),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}: {body}");
    }
    // Adding a credential needs vault:reveal where it is.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/discovery/profiles",
        &setter,
        Some(profile(vec![&v3])),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, made) = call(
        &app,
        "POST",
        "/api/v1/discovery/profiles",
        &owner,
        Some(profile(vec![&v3, &v2])),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["snmpItems"], json!([v3, v2]));
    let id = made["id"].as_str().unwrap().to_owned();
    // Changing anything else doesn't: the credentials were already there.
    let mut renamed = profile(vec![&v3, &v2]);
    renamed["name"] = json!("Core LAN");
    renamed["version"] = json!(1);
    let (status, body) = call(
        &app,
        "PUT",
        &format!("/api/v1/discovery/profiles/{id}"),
        &setter,
        Some(renamed),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A direct scan can't use SNMP without credentials of its own.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/discovery/scans",
        &owner,
        Some(json!({ "deviceId": first, "ranges": ["192.168.10.0/24"], "methods": ["snmp"] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // A device answered with the provider's credential before: it's
    // tried first there.
    sqlx::query(
        "INSERT INTO discovered_devices (id, org_id, display_name, ips, snmp_item_id) \
         VALUES ($1, $2, 'printer', '{192.168.10.9}', $3)",
    )
    .bind(Uuid::now_v7())
    .bind(client)
    .bind(v2.parse::<Uuid>().unwrap())
    .execute(&pools.owner)
    .await
    .unwrap();

    // Scan now: the credentials are revealed (audited) and sealed to the
    // first collector, bound to the scan.
    let (status, scan_view) = call(
        &app,
        "POST",
        &format!("/api/v1/discovery/profiles/{id}/scan"),
        &setter,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{scan_view}");
    let (job, sealed, slots) = stored(&pools, &scan_view["id"]).await;
    assert_eq!(
        job.snmp
            .iter()
            .map(|s| (s.slot.as_str(), s.version.as_str()))
            .collect::<Vec<_>>(),
        [("snmp-1", "v3"), ("snmp-2", "v2c")]
    );
    assert_eq!(slots, json!({ "snmp-1": v3, "snmp-2": v2 }));
    assert_eq!(
        job.snmp_known.get("192.168.10.9").map(String::as_str),
        Some("snmp-2")
    );
    let sealed = sealed.expect("sealed until the device takes it");
    let opened = scan::open_secrets(&job, Some(&sealed), |s| {
        first_key
            .open(s, job.scan_id.as_bytes())
            .map_err(|e| e.to_string())
    })
    .unwrap();
    assert_eq!(
        opened.snmp["snmp-1"].auth_key.as_deref(),
        Some("auth-secret-1")
    );
    assert_eq!(opened.snmp["snmp-1"].user.as_deref(), Some("huxley"));
    assert_eq!(
        opened.snmp["snmp-2"].community.as_deref(),
        Some("c0mmunity-x")
    );
    // Only that device's key opens them.
    assert!(
        scan::open_secrets(&job, Some(&sealed), |s| {
            second_key
                .open(s, job.scan_id.as_bytes())
                .map_err(|e| e.to_string())
        })
        .is_err()
    );
    // Never in the clear anywhere the server keeps.
    for sql in [
        "SELECT coalesce(string_agg(details::text, ' '), '') FROM audit_events",
        "SELECT coalesce(string_agg(payload::text, ' '), '') FROM events_outbox",
        "SELECT coalesce(string_agg(job::text || coalesce(secrets::text, '') || coalesce(request::text, ''), ' '), '') FROM discovery_scans",
    ] {
        let text: String = sqlx::query_scalar(sql)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
        for secret in ["auth-secret-1", "priv-secret-1", "c0mmunity-x"] {
            assert!(!text.contains(secret), "{secret} in {sql}");
        }
    }
    let reveals: Vec<String> = sqlx::query_scalar(
        "SELECT reason FROM vault_reveals WHERE item_id = ANY($1) ORDER BY revealed_at",
    )
    .bind(vec![
        v3.parse::<Uuid>().unwrap(),
        v2.parse::<Uuid>().unwrap(),
    ])
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(reveals.len(), 2);
    assert!(
        reveals
            .iter()
            .all(|r| r.contains("Network discovery scan") && r.contains("snmp-01"))
    );

    // Handed on: revealed again and sealed to the next collector.
    sqlx::query("UPDATE discovery_scans SET pickup_by = now() - interval '1 second' WHERE id = $1")
        .bind(scan_view["id"].as_str().unwrap().parse::<Uuid>().unwrap())
        .execute(&pools.owner)
        .await
        .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    assert_eq!(
        huxley_agent_gateway::scans::hand_on(&mut tx, &crypto)
            .await
            .unwrap(),
        1
    );
    tx.commit().await.unwrap();
    let next: Uuid = sqlx::query_scalar("SELECT reissued_as FROM discovery_scans WHERE id = $1")
        .bind(scan_view["id"].as_str().unwrap().parse::<Uuid>().unwrap())
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    let (job2, sealed2, _) = stored(&pools, &json!(next.to_string())).await;
    assert_eq!(job2.device_id, second);
    let opened = scan::open_secrets(&job2, sealed2.as_ref(), |s| {
        second_key
            .open(s, job2.scan_id.as_bytes())
            .map_err(|e| e.to_string())
    })
    .unwrap();
    assert_eq!(opened.snmp.len(), 2);

    // The device takes it with its secrets, which the server then forgets.
    let device = registry::DeviceIdentity {
        id: second,
        org_id: client,
        provider_org_id: Some(msp),
        identity_key_hash: Vec::new(),
        cert_expires_at: None,
    };
    // As the gateway's own database role, which sees only what it hands on.
    let mut tx = begin_scoped(&pools.owner, &OrgScope::System).await.unwrap();
    sqlx::query("SET LOCAL ROLE huxley_agent_gateway")
        .execute(&mut *tx)
        .await
        .unwrap();
    let taken = huxley_agent_gateway::scans::next_scan(&mut tx, &device)
        .await
        .unwrap()
        .expect("a job");
    tx.commit().await.unwrap();
    let given: Sealed = serde_json::from_str(taken.secrets_json.as_deref().unwrap()).unwrap();
    assert_eq!(
        Some(huxley_agent_proto::task::secrets_digest(&given)),
        job2.secrets_sha384
    );
    let (_, kept, _) = stored(&pools, &json!(next.to_string())).await;
    assert!(kept.is_none(), "forgotten once delivered");

    // A direct scan (no profile) names its own credentials, with the
    // same checks as a profile's.
    let direct = |items: Vec<&str>, methods: Vec<&str>| {
        json!({ "deviceId": first, "ranges": ["192.168.10.0/24"],
                "methods": methods, "snmpItems": items })
    };
    for (bad, methods) in [
        (vec![others.as_str()], vec!["snmp"]),
        (vec![login.as_str()], vec!["snmp"]),
        (vec![v2.as_str(), v2.as_str()], vec!["snmp"]),
        (vec![v2.as_str()], vec!["tcp"]),
    ] {
        let (status, body) = call(
            &app,
            "POST",
            "/api/v1/discovery/scans",
            &owner,
            Some(direct(bad.clone(), methods)),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}: {body}");
    }
    // Naming one needs vault:reveal where it is.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/discovery/scans",
        &setter,
        Some(direct(vec![&v3], vec!["snmp"])),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A profile's scan uses the profile's credentials only.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/discovery/scans",
        &owner,
        Some(
            json!({ "deviceId": first, "ranges": ["192.168.10.0/24"], "methods": ["snmp"],
                     "profileId": id, "snmpItems": [v2] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, scan_view) = call(
        &app,
        "POST",
        "/api/v1/discovery/scans",
        &owner,
        Some(direct(vec![&v2, &v3], vec!["tcp", "snmp"])),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{scan_view}");
    let (job, sealed, slots) = stored(&pools, &scan_view["id"]).await;
    assert_eq!(job.profile_id, None);
    assert_eq!(slots, json!({ "snmp-1": v2, "snmp-2": v3 }));
    let opened = scan::open_secrets(&job, sealed.as_ref(), |s| {
        first_key
            .open(s, job.scan_id.as_bytes())
            .map_err(|e| e.to_string())
    })
    .unwrap();
    assert_eq!(
        opened.snmp["snmp-1"].community.as_deref(),
        Some("c0mmunity-x")
    );
    let text: String = sqlx::query_scalar(
        "SELECT job::text || coalesce(request::text, '') FROM discovery_scans WHERE id = $1",
    )
    .bind(scan_view["id"].as_str().unwrap().parse::<Uuid>().unwrap())
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(!text.contains("c0mmunity-x") && !text.contains("auth-secret-1"));
}
