//! The Huxley Agent's API (ADR-123): enrolment tokens and devices, behind
//! `agent:read` / `agent:manage` at the devices' organizations, and absent
//! while agents are off.

use std::sync::Arc;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_agent_crypto::DeviceKemKey;
use huxley_agent_gateway::{ca, registry};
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

const PASSWORD: &str = "agent api passphrase";

fn app(pools: &TestPools, enabled: bool) -> axum::Router {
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
        agents: enabled.then(|| {
            Arc::new(AgentsApi {
                gateway_address: "agents.example.com:8444".into(),
                gateway_server_name: "agents.example.com".into(),
            })
        }),
        ..AppState::new(pools.app.clone(), auth, crypto, config)
    };
    router(state)
}

async fn ensure_ca(pools: &TestPools) {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
    tx.commit().await.unwrap();
}

async fn org(pools: &TestPools, parent: Uuid, name: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = huxley_orgs::create(
        &mut tx,
        &ctx,
        parent,
        huxley_orgs::OrgKind::Client,
        &unique(name),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    id
}

/// A user holding the system role `role` at `org` (or the root owner).
async fn user(pools: &TestPools, role: &str, org: Option<Uuid>) -> String {
    let email = format!("{}@example.com", unique(role).replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Agent Tester", PASSWORD)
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

/// A device enrolled with `secret`, as the gateway would record it.
async fn enrol(pools: &TestPools, secret: &str, hostname: &str) -> Uuid {
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let enrolled = registry::enroll(
        &mut tx,
        &registry::EnrollInput {
            token: secret.to_owned(),
            csr_pem: csr,
            kem_public: DeviceKemKey::generate()
                .unwrap()
                .public()
                .unwrap()
                .to_bytes(),
            hostname: hostname.to_owned(),
            os: "windows".into(),
            hardware: [("board".to_owned(), Uuid::now_v7().to_string())].into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    enrolled.device_id
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one token and device through every permission, in order
async fn tokens_and_devices_follow_agent_permissions() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let acme = org(&pools, root, "Acme").await;
    let globex = org(&pools, root, "Globex").await;

    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    let tech_acme = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(acme)).await,
        PASSWORD,
    )
    .await;
    let tech_globex = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(globex)).await,
        PASSWORD,
    )
    .await;

    // The owner makes a token for Acme; the install details come with it.
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": acme, "name": "Acme laptops", "expiresInDays": 7, "maxUses": 10 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let secret = created["secret"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("hxae_"));
    assert_eq!(created["gatewayAddress"], "agents.example.com:8444");
    assert!(
        created["caPem"]
            .as_str()
            .unwrap()
            .contains("BEGIN CERTIFICATE")
    );
    assert!(created["token"].get("tokenHash").is_none());

    // Technicians read (agent:read) but can't enrol (agent:manage).
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &tech_acme,
        Some(json!({ "orgId": acme, "name": "x", "expiresInDays": 1, "maxUses": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let token_id = created["token"]["id"].as_str().unwrap();
    let (_, tokens) = call(&app, "GET", "/api/v1/agents/tokens", &tech_acme, None).await;
    assert!(
        tokens
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == token_id)
    );
    let (_, tokens) = call(&app, "GET", "/api/v1/agents/tokens", &tech_globex, None).await;
    assert!(
        !tokens
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == token_id)
    );

    // A device enrols and waits; Acme's technician sees it, Globex's doesn't.
    let device = enrol(&pools, &secret, "ACME-LT01").await;
    let uri = format!("/api/v1/agents/devices/{device}");
    let (status, view) = call(&app, "GET", &uri, &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["status"], "pending");
    assert_eq!(view["os"], "windows");
    let (status, _) = call(&app, "GET", &uri, &tech_globex, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, list) = call(&app, "GET", "/api/v1/agents/devices", &tech_globex, None).await;
    assert!(
        !list
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["id"] == device.to_string())
    );

    // Only agent:manage approves and revokes.
    let (status, _) = call(&app, "POST", &format!("{uri}/approve"), &tech_acme, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, view) = call(&app, "POST", &format!("{uri}/approve"), &owner, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["status"], "active");
    let (status, view) = call(
        &app,
        "POST",
        &format!("{uri}/revoke"),
        &owner,
        Some(json!({ "reason": "lost" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["status"], "revoked");
    assert_eq!(view["statusReason"], "lost");
    let (status, _) = call(&app, "POST", &format!("{uri}/approve"), &owner, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Revoking the token stops further enrolments.
    let (status, view) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/tokens/{token_id}/revoke"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(view["revokedAt"].is_string());

    // Approvals, revocations and token changes are audited.
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE target_id = ANY($1) ORDER BY id")
            .bind(vec![device, token_id.parse::<Uuid>().unwrap()])
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    for expected in [
        "agent.enrollment_token_created",
        "agent.device_approved",
        "agent.device_revoked",
        "agent.enrollment_token_revoked",
    ] {
        assert!(
            actions.iter().any(|a| a == expected),
            "{expected} in {actions:?}"
        );
    }
}

#[tokio::test]
async fn bad_tokens_are_refused_and_everything_404s_while_off() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let on = app(&pools, true);
    let owner = huxley_testkit::sign_in(&on, &user(&pools, "owner", None).await, PASSWORD).await;
    let (status, _) = call(
        &on,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": root, "name": "x", "expiresInDays": 400, "maxUses": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(
        &on,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": root, "name": "x", "expiresInDays": 1, "maxUses": 1, "autoApproveMax": 5 })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let off = app(&pools, false);
    for (method, uri) in [
        ("GET", "/api/v1/agents/tokens".to_owned()),
        ("GET", "/api/v1/agents/devices".to_owned()),
        (
            "POST",
            format!("/api/v1/agents/devices/{}/approve", Uuid::now_v7()),
        ),
    ] {
        let (status, _) = call(&off, method, &uri, &owner, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
    }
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

#[tokio::test]
#[allow(clippy::too_many_lines)] // what a client admin sees and may change
async fn client_admins_see_their_company_s_agent_devices_in_the_portal() {
    let Some(db) = huxley_db::testing::isolated("agent_portal").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal", "cmdb"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let app = app(&pools, true);
    let acme = org(&pools, root, "Acme").await;
    let globex = org(&pools, root, "Globex").await;
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;

    let mut secrets = Vec::new();
    for org in [acme, globex] {
        let (_, created) = call(
            &app,
            "POST",
            "/api/v1/agents/tokens",
            &owner,
            Some(json!({ "orgId": org, "name": "t", "expiresInDays": 1, "maxUses": 5 })),
        )
        .await;
        secrets.push(created["secret"].as_str().unwrap().to_owned());
    }
    let acme_device = enrol(&pools, &secrets[0], "ACME-01").await;
    let globex_device = enrol(&pools, &secrets[1], "GLOBEX-01").await;
    // Each company has a relay (sc-250); Acme has a relay list (sc-249).
    for (device, org) in [(acme_device, acme), (globex_device, globex)] {
        sqlx::query(
            "INSERT INTO agent_relays (device_id, org_id, listen, max_connections, max_per_source, \
                    idle_timeout_secs) VALUES ($1, $2, '0.0.0.0:8445', 512, 16, 300)",
        )
        .bind(device)
        .bind(org)
        .execute(&pools.owner)
        .await
        .unwrap();
    }
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/agents/relay-lists/{acme}"),
        &owner,
        Some(json!({ "relays": ["10.1.0.5:8445"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let admin = portal_user(&app, &pools, &owner, acme, "client_admin").await;
    let (status, me) = call(&app, "GET", "/api/portal/v1/me", &admin, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        me["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "portal.agent:read")
    );
    assert!(
        me["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "agents")
    );

    let (status, agents) = call(&app, "GET", "/api/portal/v1/agents", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{agents}");
    let ids: Vec<&str> = agents["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [acme_device.to_string().as_str()]);
    assert_ne!(ids[0], globex_device.to_string());
    assert_eq!(agents["devices"][0]["status"], "pending");
    assert!(
        agents["caFingerprints"][0]
            .as_str()
            .unwrap()
            .starts_with("sha384:")
    );
    // Its own relay only, read-only, and the relays its devices are sent.
    let relays = agents["relays"].as_array().unwrap();
    assert_eq!(relays.len(), 1, "{relays:?}");
    assert_eq!(relays[0]["deviceId"], acme_device.to_string());
    assert_eq!(relays[0]["hostname"], "ACME-01");
    assert_eq!(relays[0]["agents"], 0);
    assert_eq!(relays[0]["listening"], true);
    assert!(relays[0]["lastSeenAt"].is_string());
    assert!(relays[0].get("refusedConnections").is_none());
    assert_eq!(agents["relayList"], json!(["10.1.0.5:8445"]));
    assert_eq!(agents["siteRelayLists"], json!([]));
    // Nothing about keys or enrolment secrets reaches the portal.
    let text = agents.to_string();
    for secret in ["kemFingerprint", "pollSecret", "identityKey", "hxae_"] {
        assert!(!text.contains(secret), "{secret} leaked to the portal");
    }

    // The client's controls: no limit yet, and admins may lower them.
    assert_eq!(agents["controls"]["ceiling"], "scripts+adhoc");
    assert_eq!(agents["canManage"], true);
    let (status, controls) = call(
        &app,
        "PUT",
        "/api/portal/v1/agents/controls",
        &admin,
        Some(json!({ "ceiling": "inventory", "adhocEnabled": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{controls}");
    assert_eq!(controls["ceiling"], "inventory");
    let (status, _) = call(
        &app,
        "PUT",
        "/api/portal/v1/agents/controls",
        &admin,
        Some(json!({ "ceiling": "everything", "adhocEnabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Run history (none yet), also as CSV.
    let (status, runs) = call(&app, "GET", "/api/portal/v1/agents/runs", &admin, None).await;
    assert_eq!((status, runs), (StatusCode::OK, json!([])));
    let (status, _) = call(
        &app,
        "GET",
        "/api/portal/v1/agents/runs?format=csv",
        &admin,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // A client user can't see it; with agents off, it isn't there.
    let user_cookie = portal_user(&app, &pools, &owner, acme, "client_user").await;
    let (status, _) = call(&app, "GET", "/api/portal/v1/agents", &user_cookie, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        "PUT",
        "/api/portal/v1/agents/controls",
        &user_cookie,
        Some(json!({ "ceiling": "scripts+adhoc", "adhocEnabled": true })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let off = self::app(&pools, false);
    let (status, _) = call(&off, "GET", "/api/portal/v1/agents", &admin, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, me) = call(&off, "GET", "/api/portal/v1/me", &admin, None).await;
    assert!(
        !me["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "agents")
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the root and policy flow, in order
async fn roots_and_policies_go_through_the_api() {
    use huxley_agent_crypto::{SignatureSuite, SigningKey};
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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
    tx.commit().await.unwrap();
    let client = org(&pools, msp, "Client").await;
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    let tech =
        huxley_testkit::sign_in(&app, &user(&pools, "technician", Some(msp)).await, PASSWORD).await;

    let key = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let register =
        json!({ "orgId": msp, "publicKey": key.public().to_text(), "custody": "offline" });
    // Technicians can't; a client organization has no root of its own.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &tech,
        Some(register.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &owner,
        Some(json!({ "orgId": client, "publicKey": key.public().to_text(), "custody": "offline" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // A dispatch-strength key isn't a root.
    let weak = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &owner,
        Some(json!({ "orgId": msp, "publicKey": weak.public().to_text(), "custody": "offline" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, view) = call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &owner,
        Some(register.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{view}");
    assert_eq!(view["fingerprint"], key.public().fingerprint().to_string());
    // Once only.
    let (status, _) = call(&app, "POST", "/api/v1/agents/root", &owner, Some(register)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The draft, signed offline, uploaded.
    let (status, policy) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{policy}");
    assert_eq!(policy["currentVersion"], serde_json::Value::Null);
    let draft: huxley_agent_proto::policy::Policy =
        serde_json::from_value(policy["draft"].clone()).unwrap();
    assert_eq!(draft.version, 1);
    assert!(draft.approvals.require_post_quantum);
    assert!(draft.approvals.origins.iter().any(|o| o == "huxley-cli:"));
    let signed = draft.sign(&[&key]).unwrap();
    let (status, after) = call(
        &app,
        "POST",
        "/api/v1/agents/policy",
        &owner,
        Some(json!({ "orgId": msp, "signed": signed })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["currentVersion"], 1);
    assert_eq!(after["draft"]["version"], 2);

    // Replays and policies signed by anything but the root are refused.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/policy",
        &owner,
        Some(json!({ "orgId": msp, "signed": signed })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut next = draft.clone();
    next.version = 2;
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/policy",
        &owner,
        Some(json!({ "orgId": msp, "signed": next.sign(&[&weak]).unwrap() })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // New tokens carry the root key for the install config.
    let (_, created) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": client, "name": "t", "expiresInDays": 1, "maxUses": 1 })),
    )
    .await;
    assert_eq!(created["rootKey"], key.public().to_text());

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE org_id = $1 AND action LIKE 'agent.%' ORDER BY id",
    )
    .bind(msp)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert!(
        actions.iter().any(|a| a == "agent.root_registered"),
        "{actions:?}"
    );
    assert!(
        actions.iter().any(|a| a == "agent.policy_uploaded"),
        "{actions:?}"
    );
}

/// The passkey on `email`'s test device asserts over `challenge`, shaped as
/// the agent's [`huxley_agent_crypto::webauthn::Assertion`].
async fn passkey_assertion(
    email: &str,
    credential_ids: &[Value],
    challenge: &[u8],
) -> huxley_agent_crypto::webauthn::Assertion {
    use base64::Engine as _;
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let options = json!({ "publicKey": {
        "challenge": b64(challenge),
        "rpId": "huxley.example.com",
        "allowCredentials": credential_ids.iter().map(|id| json!({ "type": "public-key", "id": id })).collect::<Vec<_>>(),
        "userVerification": "required",
    }});
    let signed = huxley_testkit::device_for(email)
        .lock()
        .await
        .sign(&options)
        .await;
    huxley_agent_crypto::webauthn::Assertion {
        credential_id: signed["id"].as_str().unwrap().to_owned(),
        authenticator_data: signed["response"]["authenticatorData"]
            .as_str()
            .unwrap()
            .to_owned(),
        client_data_json: signed["response"]["clientDataJSON"]
            .as_str()
            .unwrap()
            .to_owned(),
        signature: signed["response"]["signature"].as_str().unwrap().to_owned(),
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story: enrol, approve, refuse, revoke
async fn approvers_enrol_and_approve_scripts_with_both_signatures() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, ApproverPqKey, digest};
    use huxley_agent_crypto::wrap::{self, Purpose};
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let unb64 = |s: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s)
            .unwrap()
    };
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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
    tx.commit().await.unwrap();
    let client = org(&pools, msp, "Client").await;
    let owner_email = user(&pools, "owner", None).await;
    // The owner's security key prefers P-384, as passkey-authenticator does
    // when the server offers it (sc-321): agents verify ES384 too.
    huxley_testkit::use_device(
        &owner_email,
        huxley_testkit::Device::with_algorithms(
            huxley_testkit::ORIGIN,
            &[huxley_testkit::Algorithm::ES384],
        ),
    );
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    let tech_email = user(&pools, "technician", Some(msp)).await;
    let tech = huxley_testkit::sign_in(&app, &tech_email, PASSWORD).await;
    let id_of = |email: String| {
        let pools = &pools;
        async move {
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE email = $1")
                .bind(email)
                .fetch_one(&pools.app)
                .await
                .unwrap()
        }
    };
    let (owner_id, tech_id) = (
        id_of(owner_email.clone()).await,
        id_of(tech_email.clone()).await,
    );

    // A script in the client organization, version 1 by the technician,
    // version 2 by the owner.
    let script = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters) VALUES ($1, $2, $3, 'Clear temp', 'pwsh', '', '{\"type\":\"object\"}')")
        .bind(script).bind(client).bind(format!("clear-temp-{}", &script.simple().to_string()[..8]))
        .execute(&mut *tx).await.unwrap();
    for (version, author) in [(1, tech_id), (2, owner_id)] {
        sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters, created_by) VALUES ($1, $2, $3, $4, '{\"type\":\"object\"}', $5)")
            .bind(script).bind(version).bind(client).bind(format!("Remove-Item $env:TEMP\\* # v{version}")).bind(author)
            .execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();

    // Technicians can't enrol; clients have no approvers of their own.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/approvers/enrol",
        &tech,
        Some(json!({ "orgId": msp })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/approvers/enrol",
        &owner,
        Some(json!({ "orgId": client })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Enrol: a new ML-DSA-87 key, one passkey assertion over the statement,
    // the seed wrapped under the (here, made-up) PRF output.
    let (status, challenge) = call(
        &app,
        "POST",
        "/api/v1/agents/approvers/enrol",
        &owner,
        Some(json!({ "orgId": msp })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{challenge}");
    assert_eq!(
        challenge["prfSalt"],
        b64(&wrap::prf_salt(Purpose::ApproverKey))
    );
    let ids = challenge["credentialIds"].as_array().unwrap().clone();
    let (pq, seed) = ApproverPqKey::generate().unwrap();
    let statement = serde_json::to_vec(&json!({
        "kind": "approver-enrolment", "orgId": msp, "userId": owner_id,
        "nonce": challenge["nonce"], "mlDsa87": pq.public(),
    }))
    .unwrap();
    let approval = Approval {
        statement: b64(&statement),
        assertion: passkey_assertion(&owner_email, &ids, &digest(&statement)).await,
        ml_dsa_87: Some(pq.sign(&statement).unwrap()),
    };
    let cred = approval.assertion.credential_id.clone();
    let prf = [5u8; 32];
    let wrapped = wrap::wrap(&prf, Purpose::ApproverKey, &cred, &seed[..]).unwrap();
    let finish = json!({ "orgId": msp, "name": "Owner's laptop", "approval": approval, "wrappedSeed": wrapped });
    // Without the post-quantum half, refused.
    let mut classical = finish.clone();
    classical["approval"]
        .as_object_mut()
        .unwrap()
        .remove("mlDsa87");
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/approvers/enrol/finish",
        &owner,
        Some(classical),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, approver) = call(
        &app,
        "POST",
        "/api/v1/agents/approvers/enrol/finish",
        &owner,
        Some(finish.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{approver}");
    assert_eq!(approver["inPolicy"], false);
    // The nonce is single use.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/approvers/enrol/finish",
        &owner,
        Some(finish),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // The next policy draft lists the approver.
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
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(state["draft"]["approvers"][0]["name"], "Owner's laptop");
    assert_eq!(
        state["draft"]["approvers"][0]["key"]["mlDsa87"],
        pq.public()
    );
    assert_eq!(
        state["draft"]["approvers"][0]["key"]["passkey"]["algorithm"],
        "ES384"
    );

    // Approving version 1: the browser gets the statement and the wrapped
    // seed, unlocks the seed with the PRF, and signs twice.
    let path = format!("/api/v1/agents/approvals/scripts/{script}/versions/1");
    let (status, v1) = call(&app, "GET", &path, &owner, None).await;
    assert_eq!(status, StatusCode::OK, "{v1}");
    assert_eq!(v1["statement"]["providerOrgId"], json!(msp));
    assert_eq!(v1["required"], 1);
    let wrapped: wrap::Wrapped = serde_json::from_value(v1["me"]["wrappedSeed"].clone()).unwrap();
    let seed = wrap::unwrap(&prf, Purpose::ApproverKey, &wrapped).unwrap();
    let signer = ApproverPqKey::from_seed(&seed[..]).unwrap();
    let bytes = unb64(v1["statementBytes"].as_str().unwrap());
    assert_eq!(unb64(v1["digest"].as_str().unwrap()), digest(&bytes));
    let approve = |bytes: Vec<u8>| {
        let (owner_email, signer, cred) = (&owner_email, &signer, &cred);
        async move {
            json!({ "approval": Approval {
                statement: b64(&bytes),
                assertion: passkey_assertion(owner_email, &[json!(cred)], &digest(&bytes)).await,
                ml_dsa_87: Some(signer.sign(&bytes).unwrap()),
            }})
        }
    };
    // Technicians can see, not approve.
    let (status, _) = call(
        &app,
        "POST",
        &path,
        &tech,
        Some(approve(bytes.clone()).await),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A statement that isn't this version's is refused.
    let mut other = bytes.clone();
    other.extend_from_slice(b" ");
    let (status, _) = call(&app, "POST", &path, &owner, Some(approve(other).await)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, recorded) = call(
        &app,
        "POST",
        &path,
        &owner,
        Some(approve(bytes.clone()).await),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{recorded}");
    assert_eq!(recorded["postQuantum"], true);
    let (status, _) = call(
        &app,
        "POST",
        &path,
        &owner,
        Some(approve(bytes.clone()).await),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "already recorded");

    // The owner wrote version 2: by default authors can't approve their own.
    let path2 = format!("/api/v1/agents/approvals/scripts/{script}/versions/2");
    let (_, v2) = call(&app, "GET", &path2, &owner, None).await;
    let bytes2 = unb64(v2["statementBytes"].as_str().unwrap());
    assert_ne!(bytes2, bytes);
    let (status, body) = call(&app, "POST", &path2, &owner, Some(approve(bytes2).await)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Revoked: the approval shows as no longer counting.
    let approver_id = approver["id"].as_str().unwrap();
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/approvers/{approver_id}/revoke"),
        &tech,
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "someone else's needs agent:manage"
    );
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/approvers/{approver_id}/revoke"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, v1) = call(&app, "GET", &path, &owner, None).await;
    assert_eq!(v1["approvals"][0]["revoked"], true);
    assert!(v1["me"].is_null());
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(state["draft"]["approvers"], json!([]));
}

/// Enrols `email` as an approver at `provider` through the API, with a
/// made-up PRF output. Returns the approver's ML-DSA-87 key and credential.
async fn enrol_approver(
    app: &axum::Router,
    email: &str,
    cookie: &str,
    provider: Uuid,
) -> (huxley_agent_crypto::approval::ApproverPqKey, String) {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, ApproverPqKey, digest};
    use huxley_agent_crypto::wrap::{self, Purpose};
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let (status, challenge) = call(
        app,
        "POST",
        "/api/v1/agents/approvers/enrol",
        cookie,
        Some(json!({ "orgId": provider })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{challenge}");
    let ids = challenge["credentialIds"].as_array().unwrap().clone();
    let (pq, seed) = ApproverPqKey::generate().unwrap();
    let statement = serde_json::to_vec(&json!({
        "kind": "approver-enrolment", "orgId": provider, "userId": challenge["userId"],
        "nonce": challenge["nonce"], "mlDsa87": pq.public(),
    }))
    .unwrap();
    let approval = Approval {
        statement: b64(&statement),
        assertion: passkey_assertion(email, &ids, &digest(&statement)).await,
        ml_dsa_87: Some(pq.sign(&statement).unwrap()),
    };
    let cred = approval.assertion.credential_id.clone();
    let wrapped = wrap::wrap(&[5u8; 32], Purpose::ApproverKey, &cred, &seed[..]).unwrap();
    let (status, body) = call(app, "POST", "/api/v1/agents/approvers/enrol/finish", cookie,
        Some(json!({ "orgId": provider, "name": "Approver", "approval": approval, "wrappedSeed": wrapped })))
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    (pq, cred)
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one run, from approval to the device's report
async fn tasks_run_only_approved_scripts_on_listed_devices() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, digest};
    use huxley_agent_proto::policy::Policy;
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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
    tx.commit().await.unwrap();
    let client = org(&pools, msp, "Client").await;
    let owner_email = user(&pools, "owner", None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    let tech_email = user(&pools, "technician", Some(client)).await;
    let tech = huxley_testkit::sign_in(&app, &tech_email, PASSWORD).await;
    let tech_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(&tech_email)
        .fetch_one(&pools.app)
        .await
        .unwrap();

    // A script in the client, two versions by the technician.
    let script = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, $3, 'Disk report', 'pwsh', '', '{}', 1)")
        .bind(script).bind(client).bind(format!("disk-{}", &script.simple().to_string()[..8]))
        .execute(&mut *tx).await.unwrap();
    for version in [1, 2] {
        sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters, created_by) VALUES ($1, $2, $3, $4, '{\"type\":\"object\",\"properties\":{\"Drive\":{\"type\":\"string\"}},\"additionalProperties\":false}', $5)")
            .bind(script).bind(version).bind(client).bind(format!("Get-PSDrive # v{version}")).bind(tech_id)
            .execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();

    // The owner enrols as an approver and approves version 1.
    let (pq, cred) = enrol_approver(&app, &owner_email, &owner, msp).await;
    let (_, v1) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/1"),
        &owner,
        None,
    )
    .await;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(v1["statementBytes"].as_str().unwrap())
        .unwrap();
    let approval = Approval {
        statement: b64(&bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&bytes)).await,
        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
    };
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/1"),
        &owner,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // A device of the client, active, installed to allow scripts.
    let (_, token) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": client, "name": "Client", "expiresInDays": 1, "maxUses": 1 })),
    )
    .await;
    let device = enrol(&pools, token["secret"].as_str().unwrap(), "client-pc").await;
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/devices/{device}/approve"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE agent_devices SET ceiling = 'scripts' WHERE id = $1")
        .bind(device)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let run = json!({ "scriptId": script, "deviceIds": [device], "parameters": { "Drive": "C" } });

    // No root, no policy: nothing can run.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks",
        &owner,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // The root signs a policy listing the dispatch key and the approver.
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
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    let draft: Policy = serde_json::from_value(state["draft"].clone()).unwrap();
    assert_eq!(
        draft.dispatch_keys.len(),
        1,
        "the draft lists the dispatch key"
    );
    assert_eq!(draft.approvers.len(), 1);
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/policy",
        &owner,
        Some(json!({ "orgId": msp, "signed": draft.sign(&[&key]).unwrap() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Asking for the draft again doesn't make another key.
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(state["draft"]["dispatch_keys"].as_array().unwrap().len(), 1);

    // Technicians can see devices but not run scripts on them.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks",
        &tech,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Parameters outside the approved schema, or an unapproved version, are
    // refused here, before any device sees them.
    let mut bad = run.clone();
    bad["parameters"] = json!({ "Drive": "C", "Extra": "x" });
    let (status, body) = call(&app, "POST", "/api/v1/agents/tasks", &owner, Some(bad)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let mut v2 = run.clone();
    v2["version"] = json!(2);
    let (status, body) = call(&app, "POST", "/api/v1/agents/tasks", &owner, Some(v2)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("approvals"), "{body}");

    let (status, tasks) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks",
        &owner,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");
    let task_id: Uuid = tasks[0]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(tasks[0]["status"], "queued");

    // The gateway hands it to the device once; the agent's checks pass.
    let identity = registry::DeviceIdentity {
        id: device,
        org_id: client,
        provider_org_id: Some(msp),
        identity_key_hash: Vec::new(),
        cert_expires_at: None,
    };
    let mut tx = begin_scoped(&pools.app, &OrgScope::Orgs(vec![client]))
        .await
        .unwrap();
    let delivered = huxley_agent_gateway::tasks::next_task(&mut tx, &identity)
        .await
        .unwrap()
        .unwrap();
    assert!(
        huxley_agent_gateway::tasks::next_task(&mut tx, &identity)
            .await
            .unwrap()
            .is_none()
    );
    tx.commit().await.unwrap();
    let task: huxley_agent_proto::task::Task = serde_json::from_str(&delivered).unwrap();
    let verified = huxley_agent_proto::task::verify(
        &task,
        &draft,
        &huxley_agent_proto::task::Device {
            device_id: device,
            org_id: client,
            scripts_allowed: true,
            adhoc_allowed: false,
        },
        time::OffsetDateTime::now_utc().unix_timestamp(),
        |_| false,
    )
    .unwrap();
    assert_eq!(verified.envelope.parameters["Drive"], "C");

    // The device reports; it can't skip ahead.
    let mut tx = begin_scoped(&pools.app, &OrgScope::Orgs(vec![client]))
        .await
        .unwrap();
    let report = |status: &str| huxley_agent_gateway::tasks::Report {
        task_id,
        status: status.into(),
        ..Default::default()
    };
    assert!(
        huxley_agent_gateway::tasks::report(&mut tx, &identity, &report("succeeded"))
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::Orgs(vec![client]))
        .await
        .unwrap();
    huxley_agent_gateway::tasks::report(&mut tx, &identity, &report("accepted"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, got) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/tasks/{task_id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["status"], "accepted");
    let (_, listed) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/tasks?deviceId={device}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let (status, _) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/tasks/{task_id}"),
        &tech,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The client turns scripts off on its devices: Huxley stops at once,
    // and the next draft policy carries it to the devices.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_agent_gateway::controls::set(&mut tx, &ctx, client, "inventory", false, 0, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, body) = call(&app, "POST", "/api/v1/agents/tasks", &owner, Some(run)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("only inventory"), "{body}");
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(
        state["draft"]["ceilings"]["per_client"][client.to_string()],
        "inventory"
    );
    assert_eq!(
        state["draft"]["adhoc"]["per_client"][client.to_string()],
        false
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the whole chain, then the guard
async fn runs_on_several_clients_need_the_persons_passkey() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, digest};
    use huxley_agent_proto::policy::Policy;
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let unb64 = |s: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s)
            .unwrap()
    };
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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
    tx.commit().await.unwrap();
    let (acme, globex) = (
        org(&pools, msp, "Acme").await,
        org(&pools, msp, "Globex").await,
    );
    let owner_email = user(&pools, "owner", None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;

    // A provider script (so it may run on any client), approved, and a
    // policy listing the dispatch key and the approver.
    let script = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, $3, 'Inventory', 'pwsh', '', '{}', 1)")
        .bind(script).bind(msp).bind(format!("inv-{}", &script.simple().to_string()[..8]))
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters) VALUES ($1, 1, $2, 'Get-ComputerInfo', '{\"type\":\"object\"}')")
        .bind(script).bind(msp).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (pq, cred) = enrol_approver(&app, &owner_email, &owner, msp).await;
    let (_, v1) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/1"),
        &owner,
        None,
    )
    .await;
    let bytes = unb64(v1["statementBytes"].as_str().unwrap());
    let approval = Approval {
        statement: b64(&bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&bytes)).await,
        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
    };
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/1"),
        &owner,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let key = huxley_agent_crypto::SigningKey::generate(
        huxley_agent_crypto::SignatureSuite::Ed25519SlhDsaSha2_256s,
    )
    .unwrap();
    call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &owner,
        Some(json!({ "orgId": msp, "publicKey": key.public().to_text(), "custody": "offline" })),
    )
    .await;
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    let draft: Policy = serde_json::from_value(state["draft"].clone()).unwrap();
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/policy",
        &owner,
        Some(json!({ "orgId": msp, "signed": draft.sign(&[&key]).unwrap() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // One device in each client.
    let mut devices = Vec::new();
    for (client, name) in [(acme, "acme-pc"), (globex, "globex-pc")] {
        let (_, token) = call(
            &app,
            "POST",
            "/api/v1/agents/tokens",
            &owner,
            Some(json!({ "orgId": client, "name": name, "expiresInDays": 1, "maxUses": 1 })),
        )
        .await;
        let device = enrol(&pools, token["secret"].as_str().unwrap(), name).await;
        call(
            &app,
            "POST",
            &format!("/api/v1/agents/devices/{device}/approve"),
            &owner,
            None,
        )
        .await;
        devices.push(device);
    }
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE agent_devices SET ceiling = 'scripts' WHERE id = ANY($1)")
        .bind(&devices)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let run = json!({ "scriptId": script, "deviceIds": devices });

    // Two clients: a passkey confirmation is required.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks",
        &owner,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "{body}");
    assert!(
        body["type"]
            .as_str()
            .unwrap()
            .ends_with("passkey-confirmation-required")
    );
    // One device needs none.
    let (status, none) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks/confirm",
        &owner,
        Some(json!({ "scriptId": script, "deviceIds": [devices[0]] })),
    )
    .await;
    assert_eq!((status, none), (StatusCode::OK, Value::Null));

    let (status, challenge) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks/confirm",
        &owner,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{challenge}");
    assert!(challenge["reason"].as_str().unwrap().contains("2 clients"));
    let statement = challenge["statement"].as_str().unwrap().to_owned();
    let signed = passkey_assertion(
        &owner_email,
        &[json!(cred)],
        &unb64(challenge["challenge"].as_str().unwrap()),
    )
    .await;
    let confirmation = json!({ "statement": statement, "assertion": signed });

    // The confirmation covers exactly this run: not a different one.
    let mut other = run.clone();
    other["parameters"] = json!({ "x": 1 });
    other["confirmation"] = confirmation.clone();
    let (status, body) = call(&app, "POST", "/api/v1/agents/tasks", &owner, Some(other)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let mut confirmed = run.clone();
    confirmed["confirmation"] = confirmation;
    let (status, tasks) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks",
        &owner,
        Some(confirmed.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");
    assert_eq!(tasks.as_array().unwrap().len(), 2);
    // And once.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks",
        &owner,
        Some(confirmed),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("already used"), "{body}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the passkey flow, start to finish
async fn standing_approvals_take_the_persons_passkey_once() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let expr = huxley_expr::Engine::new();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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
    let workflow = huxley_workflows::create(
        &mut tx,
        &ctx,
        &expr,
        msp,
        json!({
            "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
            "metadata": { "key": "fleet", "name": "Fleet" },
            "spec": { "steps": [{ "id": "say", "type": "transform", "output": "hi" }] }
        }),
    )
    .await
    .unwrap()
    .summary
    .id;
    huxley_workflows::publish(&mut tx, &ctx, &expr, workflow, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let owner_email = user(&pools, "owner", None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    let tech =
        huxley_testkit::sign_in(&app, &user(&pools, "technician", Some(msp)).await, PASSWORD).await;

    let ask = json!({ "workflowId": workflow, "maxDevices": 200, "maxClients": 5 });
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/standing-approvals/confirm",
        &tech,
        Some(ask.clone()),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "technicians don't hold agent:run"
    );
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/standing-approvals",
        &owner,
        Some(ask.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "{body}");
    let (status, challenge) = call(
        &app,
        "POST",
        "/api/v1/agents/standing-approvals/confirm",
        &owner,
        Some(ask.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{challenge}");
    assert!(challenge["reason"].as_str().unwrap().contains("version 1"));
    let digest = base64::Engine::decode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        challenge["challenge"].as_str().unwrap(),
    )
    .unwrap();
    // Any of the owner's passkeys (none named).
    let assertion = passkey_assertion(&owner_email, &[], &digest).await;
    let confirmation = json!({ "statement": challenge["statement"], "assertion": assertion });
    // Other limits than signed: refused.
    let mut wider = ask.clone();
    wider["maxDevices"] = json!(1000);
    wider["confirmation"] = confirmation.clone();
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/standing-approvals",
        &owner,
        Some(wider),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut signed = ask.clone();
    signed["confirmation"] = confirmation;
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/agents/standing-approvals",
        &owner,
        Some(signed.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(
        (
            created["workflowVersion"].clone(),
            created["current"].clone()
        ),
        (json!(1), json!(true))
    );
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/standing-approvals",
        &owner,
        Some(signed),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "once");
    let (_, list) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/standing-approvals?workflowId={workflow}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let id = created["id"].as_str().unwrap();
    let (status, revoked) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/standing-approvals/{id}/revoke"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(revoked["revokedAt"].is_string());
}

const PORTAL_URL: &str = "https://portal.example.com";

/// The app with the portal's public URL (portal passkeys need it).
fn app_with_portal(pools: &TestPools) -> axum::Router {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto.clone(),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        portal_public_url: Some(PORTAL_URL.into()),
        ..ApiConfig::default()
    };
    router(AppState {
        agents: Some(Arc::new(AgentsApi {
            gateway_address: "agents.example.com:8444".into(),
            gateway_server_name: "agents.example.com".into(),
        })),
        ..AppState::new(pools.app.clone(), auth, crypto, config)
    })
}

/// An assertion by a passkey on `device` (at the portal) over `challenge`.
async fn device_assertion(
    device: &mut huxley_testkit::Device,
    rp_id: &str,
    challenge: &[u8],
) -> huxley_agent_crypto::webauthn::Assertion {
    use base64::Engine as _;
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let signed = device
        .sign(&json!({ "publicKey": {
            "challenge": b64(challenge),
            "rpId": rp_id,
            "allowCredentials": [],
            "userVerification": "required",
        }}))
        .await;
    huxley_agent_crypto::webauthn::Assertion {
        credential_id: signed["id"].as_str().unwrap().to_owned(),
        authenticator_data: signed["response"]["authenticatorData"]
            .as_str()
            .unwrap()
            .to_owned(),
        client_data_json: signed["response"]["clientDataJSON"]
            .as_str()
            .unwrap()
            .to_owned(),
        signature: signed["response"]["signature"].as_str().unwrap().to_owned(),
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // MSP approval, client co-approval, signed policy, run
async fn a_client_can_require_its_own_approval_from_the_portal() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, ApproverPqKey, digest};
    use huxley_agent_crypto::wrap::{self, Purpose};
    use huxley_agent_proto::policy::Policy;
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let unb64 = |s: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s)
            .unwrap()
    };
    let Some(db) = huxley_db::testing::isolated("agent_co_approval").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal", "cmdb"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let msp = huxley_orgs::create(&mut tx, &ctx, root, huxley_orgs::OrgKind::Provider, "MSP")
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let app = app_with_portal(&pools);
    let client = org(&pools, msp, "Client").await;
    let owner_email = user(&pools, "owner", None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;

    // A provider script, approved by the MSP; a policy; a client device.
    let script = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, 'patch', 'Patch', 'pwsh', '', '{}', 1)")
        .bind(script).bind(msp).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters) VALUES ($1, 1, $2, 'Install-Updates', '{\"type\":\"object\"}')")
        .bind(script).bind(msp).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (pq, cred) = enrol_approver(&app, &owner_email, &owner, msp).await;
    let path = format!("/api/v1/agents/approvals/scripts/{script}/versions/1");
    let (_, v1) = call(&app, "GET", &path, &owner, None).await;
    let bytes = unb64(v1["statementBytes"].as_str().unwrap());
    let msp_approval = Approval {
        statement: b64(&bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&bytes)).await,
        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
    };
    let (status, _) = call(
        &app,
        "POST",
        &path,
        &owner,
        Some(json!({ "approval": msp_approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let root_key = huxley_agent_crypto::SigningKey::generate(
        huxley_agent_crypto::SignatureSuite::Ed25519SlhDsaSha2_256s,
    )
    .unwrap();
    call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &owner,
        Some(
            json!({ "orgId": msp, "publicKey": root_key.public().to_text(), "custody": "offline" }),
        ),
    )
    .await;
    let sign_policy = async || {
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
            Some(json!({ "orgId": msp, "signed": draft.sign(&[&root_key]).unwrap() })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        draft
    };
    sign_policy().await;
    let (_, token) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": client, "name": "c", "expiresInDays": 1, "maxUses": 1 })),
    )
    .await;
    let device = enrol(&pools, token["secret"].as_str().unwrap(), "client-pc").await;
    call(
        &app,
        "POST",
        &format!("/api/v1/agents/devices/{device}/approve"),
        &owner,
        None,
    )
    .await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE agent_devices SET ceiling = 'scripts' WHERE id = $1")
        .bind(device)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let run = json!({ "scriptId": script, "deviceIds": [device] });

    // The client's admin, with a portal passkey, requires one co-approval.
    let admin = portal_user(&app, &pools, &owner, client, "client_admin").await;
    let mut portal_device = huxley_testkit::Device::at(PORTAL_URL);
    let (status, options) = call(
        &app,
        "POST",
        "/api/portal/v1/me/mfa/passkeys/options",
        &admin,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    let created = portal_device.register(&options["options"]).await;
    let (status, body) = call(
        &app,
        "POST",
        "/api/portal/v1/me/mfa/passkeys",
        &admin,
        Some(json!({ "ceremony": options["ceremony"], "name": "laptop", "credential": created })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, _) = call(
        &app,
        "PUT",
        "/api/portal/v1/agents/controls",
        &admin,
        Some(json!({ "ceiling": "scripts+adhoc", "adhocEnabled": true, "coApprovals": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Until the client approves, Huxley won't send it.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks",
        &owner,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("its own approvers"), "{body}");

    // The admin enrols as the company's approver, in the portal.
    let (status, challenge) = call(
        &app,
        "POST",
        "/api/portal/v1/agents/approvers/enrol",
        &admin,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{challenge}");
    assert_eq!(challenge["rpId"], "portal.example.com");
    let (contact_pq, contact_seed) = ApproverPqKey::generate().unwrap();
    let statement = serde_json::to_vec(&json!({
        "kind": "approver-enrolment", "orgId": challenge["orgId"], "userId": challenge["userId"],
        "nonce": challenge["nonce"], "mlDsa87": contact_pq.public(),
    }))
    .unwrap();
    let enrol_approval = Approval {
        statement: b64(&statement),
        assertion: device_assertion(
            &mut portal_device,
            "portal.example.com",
            &digest(&statement),
        )
        .await,
        ml_dsa_87: Some(contact_pq.sign(&statement).unwrap()),
    };
    let contact_cred = enrol_approval.assertion.credential_id.clone();
    let (status, approver) = call(
        &app,
        "POST",
        "/api/portal/v1/agents/approvers/enrol/finish",
        &admin,
        Some(json!({
            "name": "Client IT",
            "approval": enrol_approval,
            "wrappedSeed": wrap::wrap(&[3; 32], Purpose::ApproverKey, &contact_cred, &contact_seed[..]).unwrap(),
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{approver}");
    assert_eq!(approver["clientOrgId"], json!(client));

    // It sees the MSP-approved script and approves it for its devices.
    let (status, list) = call(&app, "GET", "/api/portal/v1/agents/approvals", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        (
            list["required"].clone(),
            list["scripts"][0]["mspApprovals"].clone()
        ),
        (json!(1), json!(1))
    );
    let contact_bytes = unb64(list["scripts"][0]["statementBytes"].as_str().unwrap());
    let client_approval = Approval {
        statement: b64(&contact_bytes),
        assertion: device_assertion(
            &mut portal_device,
            "portal.example.com",
            &digest(&contact_bytes),
        )
        .await,
        ml_dsa_87: Some(contact_pq.sign(&contact_bytes).unwrap()),
    };
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/portal/v1/agents/approvals/scripts/{script}/versions/1"),
        &admin,
        Some(json!({ "approval": client_approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // The next policy lists the client approver, its quorum and the portal.
    let policy = sign_policy().await;
    assert_eq!(policy.approvals.client_quorum.get(&client), Some(&1));
    assert_eq!(
        policy.approvals.client_rp.as_ref().unwrap().rp_id,
        "portal.example.com"
    );
    assert!(
        policy
            .approvers
            .iter()
            .any(|a| a.client_org_id == Some(client))
    );

    // Now it runs, and the device's own check passes with both approvals.
    let (status, tasks) = call(&app, "POST", "/api/v1/agents/tasks", &owner, Some(run)).await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");

    // An ad-hoc run on the client's device needs the client's approval too.
    let (status, _) = call(
        &app,
        "PUT",
        "/api/v1/agents/policy-rules",
        &owner,
        Some(json!({ "orgId": msp, "rules": { "adhocEnabled": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE agent_devices SET ceiling = 'scripts+adhoc' WHERE id = $1")
        .bind(device)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(sign_policy().await.adhoc.enabled);
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/agents/adhoc",
        &owner,
        Some(json!({
            "orgId": client, "title": "Clear the print queue", "language": "pwsh",
            "source": "Get-PrintJob | Remove-PrintJob", "deviceIds": [device],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap().to_owned();
    let adhoc_bytes = unb64(created["statement"].as_str().unwrap());
    let msp_adhoc = Approval {
        statement: b64(&adhoc_bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&adhoc_bytes)).await,
        ml_dsa_87: Some(pq.sign(&adhoc_bytes).unwrap()),
    };
    let (status, msp_done) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/adhoc/{id}/approve"),
        &owner,
        Some(json!({ "approval": msp_adhoc })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{msp_done}");
    assert_eq!(msp_done["run"]["status"], "awaiting_approval");
    assert_eq!(
        msp_done["tasks"],
        json!([]),
        "the client hasn't approved yet"
    );

    // The client's approver sees exactly what would run, and approves it:
    // that completes it, and it's sent.
    let (_, list) = call(&app, "GET", "/api/portal/v1/agents/approvals", &admin, None).await;
    let waiting = &list["adhoc"][0];
    assert_eq!(waiting["id"], id.as_str());
    assert_eq!(waiting["source"], "Get-PrintJob | Remove-PrintJob");
    assert_eq!(waiting["hostnames"], json!(["client-pc"]));
    assert_eq!(waiting["mspApprovals"], 1);
    let bytes = unb64(waiting["statementBytes"].as_str().unwrap());
    assert_eq!(bytes, adhoc_bytes);
    let client_adhoc = Approval {
        statement: b64(&bytes),
        assertion: device_assertion(&mut portal_device, "portal.example.com", &digest(&bytes))
            .await,
        ml_dsa_87: Some(contact_pq.sign(&bytes).unwrap()),
    };
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/portal/v1/agents/approvals/adhoc/{id}"),
        &admin,
        Some(json!({ "approval": client_adhoc })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["dispatched"], true);
    let (_, list) = call(&app, "GET", "/api/portal/v1/agents/approvals", &admin, None).await;
    assert_eq!(list["adhoc"], json!([]), "no longer waiting");
    // Its run history marks it as ad-hoc.
    let (_, runs) = call(&app, "GET", "/api/portal/v1/agents/runs", &admin, None).await;
    assert!(
        runs.as_array()
            .unwrap()
            .iter()
            .any(|r| r["adhoc"] == true && r["scriptName"] == "Clear the print queue"),
        "{runs}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the ad-hoc flow through the API, in order
async fn adhoc_runs_need_the_signed_policy_then_a_passkey_per_run() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, digest};
    use huxley_agent_proto::policy::Policy;
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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
    tx.commit().await.unwrap();
    let client = org(&pools, msp, "Client").await;
    let owner_email = user(&pools, "owner", None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    let tech_email = user(&pools, "technician", Some(client)).await;
    let tech = huxley_testkit::sign_in(&app, &tech_email, PASSWORD).await;
    let reader = huxley_testkit::sign_in(
        &app,
        &user(&pools, "read_only", Some(client)).await,
        PASSWORD,
    )
    .await;
    // The client's admin runs scripts there (`agent:run`).
    let writer =
        huxley_testkit::sign_in(&app, &user(&pools, "admin", Some(client)).await, PASSWORD).await;

    // The rules are the provider admins' to change: a client's technician
    // doesn't even see the provider.
    let rules = |on: bool| json!({ "orgId": msp, "rules": { "adhocEnabled": on } });
    let (status, _) = call(
        &app,
        "PUT",
        "/api/v1/agents/policy-rules",
        &tech,
        Some(rules(true)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/policy-rules?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["adhocEnabled"], false, "off by default");

    // An active device of the client, installed for ad-hoc scripts.
    let (_, token) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": client, "name": "Client", "expiresInDays": 1, "maxUses": 1 })),
    )
    .await;
    let device = enrol(&pools, token["secret"].as_str().unwrap(), "client-pc").await;
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/devices/{device}/approve"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE agent_devices SET ceiling = 'scripts+adhoc' WHERE id = $1")
        .bind(device)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // The owner approves; the root and a first policy, ad-hoc still off.
    let (pq, cred) = enrol_approver(&app, &owner_email, &owner, msp).await;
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
    let sign_and_upload = |expect_adhoc: bool| {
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
            assert_eq!(draft.adhoc.enabled, expect_adhoc);
            let (status, body) = call(
                app,
                "POST",
                "/api/v1/agents/policy",
                owner,
                Some(json!({ "orgId": msp, "signed": draft.sign(&[key]).unwrap() })),
            )
            .await;
            assert!(status.is_success(), "{status}: {body}");
        }
    };
    sign_and_upload(false).await;
    let run = json!({
        "orgId": client,
        "title": "Restart the spooler",
        "language": "pwsh",
        "source": "Restart-Service Spooler",
        "parameters": {},
        "deviceIds": [device],
    });
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/adhoc",
        &owner,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("signed policy"),
        "{body}"
    );

    // Turned on, and only once the root signs it does it take effect.
    let (status, _) = call(
        &app,
        "PUT",
        "/api/v1/agents/policy-rules",
        &owner,
        Some(rules(true)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/adhoc",
        &owner,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "not signed yet");
    sign_and_upload(true).await;

    // Technicians and read-only people can't write runs (`agent:run`).
    for who in [&reader, &tech] {
        let (status, _) = call(&app, "POST", "/api/v1/agents/adhoc", who, Some(run.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/agents/adhoc",
        &writer,
        Some(run.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["status"], "awaiting_approval");
    let id = created["id"].as_str().unwrap().to_owned();
    let (status, listed) = call(&app, "GET", "/api/v1/agents/adhoc", &writer, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id.as_str())
    );

    // The owner sees what approving takes, and approves with their passkey:
    // it's dispatched at once (a quorum of one).
    let (status, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/adhoc/{id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["required"], 1);
    assert!(state["me"].is_object(), "the owner is an approver");
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(state["run"]["statement"].as_str().unwrap())
        .unwrap();
    let approval = Approval {
        statement: b64(&bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&bytes)).await,
        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
    };
    // The technician can't approve.
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/adhoc/{id}/approve"),
        &tech,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, approved) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/adhoc/{id}/approve"),
        &owner,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{approved}");
    assert_eq!(approved["run"]["status"], "dispatched");
    assert_eq!(approved["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(approved["tasks"][0]["scriptName"], "Restart the spooler");
    assert_eq!(approved["tasks"][0]["adhocRunId"], id.as_str());
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/adhoc/{id}"),
        &writer,
        None,
    )
    .await;
    assert_eq!(state["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(state["approvals"].as_array().unwrap().len(), 1);

    // A waiting run can be cancelled; a dispatched one can't.
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/adhoc/{id}/cancel"),
        &writer,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, second) = call(&app, "POST", "/api/v1/agents/adhoc", &owner, Some(run)).await;
    let second = second["id"].as_str().unwrap();
    let (status, cancelled) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/adhoc/{second}/cancel"),
        &writer,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["status"], "cancelled");

    // A policy that needs ad-hoc runs approved in the CLI: the browser's
    // approval is refused, and the run's state says so.
    let (status, body) = call(
        &app,
        "PUT",
        "/api/v1/agents/policy-rules",
        &owner,
        Some(json!({ "orgId": msp, "rules": {
            "adhocEnabled": true, "cliOnlyAdhoc": true, "cliOnlyScripts": [Uuid::now_v7()],
        } })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an unknown script: {body}");
    let (status, saved) = call(
        &app,
        "PUT",
        "/api/v1/agents/policy-rules",
        &owner,
        Some(json!({ "orgId": msp, "rules": { "adhocEnabled": true, "cliOnlyAdhoc": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["cliOnlyAdhoc"], true);
    sign_and_upload(true).await;
    let (_, third) = call(
        &app,
        "POST",
        "/api/v1/agents/adhoc",
        &writer,
        Some(json!({
            "orgId": client, "title": "Needs the CLI", "language": "pwsh",
            "source": "Get-Date", "deviceIds": [device],
        })),
    )
    .await;
    let third = third["id"].as_str().unwrap().to_owned();
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/adhoc/{third}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(state["cliOnly"], true);
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(state["run"]["statement"].as_str().unwrap())
        .unwrap();
    let browser = Approval {
        statement: b64(&bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&bytes)).await,
        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
    };
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/adhoc/{third}/approve"),
        &owner,
        Some(json!({ "approval": browser })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("huxley agent approve")
    );

    // The client's evidence for audits: posture and what ran, readable
    // with agent:read at the client.
    let (status, evidence) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/evidence?orgId={client}&days=7"),
        &reader,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{evidence}");
    assert_eq!(evidence["providerOrgId"], json!(msp));
    assert_eq!(evidence["root"]["custody"], "offline");
    assert_eq!(evidence["policy"]["adhocAllowed"], true);
    assert_eq!(evidence["policy"]["cliOnlyAdhoc"], true);
    assert_eq!(evidence["policy"]["requirePostQuantum"], true);
    assert_eq!(evidence["approvers"]["provider"], 1);
    assert_eq!(evidence["approvers"]["providerPostQuantum"], 1);
    assert_eq!(evidence["devices"]["byCeiling"]["scripts+adhoc"], 1);
    assert_eq!(evidence["runs"]["adhoc"], 1);
    let spooler = evidence["runs"]["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Restart the spooler")
        .cloned()
        .unwrap();
    assert_eq!(spooler["runs"], 1);
    assert_eq!(spooler["approvers"].as_array().unwrap().len(), 1);
    assert!(
        evidence.to_string().find("Restart-Service").is_none(),
        "no sources"
    );

    // Everything is in the audit log.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE org_id = ANY($1) AND action LIKE 'agent.%' ORDER BY id",
    )
    .bind(vec![msp, client])
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    for action in [
        "agent.policy_rules_changed",
        "agent.adhoc_created",
        "agent.adhoc_approved",
        "agent.adhoc_dispatched",
        "agent.adhoc_cancelled",
    ] {
        assert!(actions.iter().any(|a| a == action), "{action}");
    }
}

/// A device enrolled with `secret`, and the KEM key its secrets are sealed
/// to.
async fn enrol_with_kem(pools: &TestPools, secret: &str, hostname: &str) -> (Uuid, DeviceKemKey) {
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let kem = DeviceKemKey::generate().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let enrolled = registry::enroll(
        &mut tx,
        &registry::EnrollInput {
            token: secret.to_owned(),
            csr_pem: csr,
            kem_public: kem.public().unwrap().to_bytes(),
            hostname: hostname.to_owned(),
            os: "windows".into(),
            hardware: [("board".to_owned(), Uuid::now_v7().to_string())].into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (enrolled.device_id, kem)
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story: declare, approve, refuse, seal, audit
async fn secrets_come_sealed_from_vault_items_the_caller_may_reveal() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, digest};
    use huxley_agent_proto::policy::Policy;
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "vault", true, false)
        .await
        .unwrap();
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
    tx.commit().await.unwrap();
    let client = org(&pools, msp, "Client").await;
    let other = org(&pools, msp, "Other client").await;
    let owner_email = user(&pools, "owner", None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;

    // Someone who may run scripts and see the vault, but not reveal it.
    let runner_role = format!("run_{}", &Uuid::now_v7().simple().to_string()[20..]);
    sqlx::query("INSERT INTO roles (id, key, name, permissions) VALUES ($1, $2, $2, $3)")
        .bind(Uuid::now_v7())
        .bind(&runner_role)
        .bind(vec!["org:read", "agent:read", "agent:run", "vault:read"])
        .execute(&pools.app)
        .await
        .unwrap();
    let runner_email = format!("{}@example.com", unique("runner").replace(' ', "."));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let runner_user = huxley_auth::create_user(&mut tx, &ctx, &runner_email, "Runner", PASSWORD)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) \
         SELECT $1, $2, id, $3 FROM roles WHERE key = $4",
    )
    .bind(Uuid::now_v7())
    .bind(runner_user.id)
    .bind(msp)
    .bind(&runner_role)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let runner = huxley_testkit::sign_in(&app, &runner_email, PASSWORD).await;

    // Vault items: the client's, another client's, and the provider's.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let item = |org_id: Uuid, name: &str, secret: &str| huxley_vault::ItemInput {
        org_id,
        name: name.into(),
        kind: Some("api_key".into()),
        username: None,
        url: None,
        notes: None,
        tags: None,
        secret: Some(secret.into()),
        snmp: None,
    };
    let ours = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &item(client, "Backup key", "s3cret-client-value"),
    )
    .await
    .unwrap()
    .id;
    let theirs = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &item(other, "Their key", "s3cret-other-value"),
    )
    .await
    .unwrap()
    .id;
    let shared = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &item(msp, "MSP key", "s3cret-msp-value"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    // A provider script whose version 1 declares one secret.
    let script = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, $3, 'Backup check', 'pwsh', '', '{}', 1)")
        .bind(script).bind(msp).bind(format!("backup-{}", &script.simple().to_string()[..8]))
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters, secrets) VALUES ($1, 1, $2, 'Get-Date', '{\"type\":\"object\"}', '[{\"name\":\"api_key\",\"description\":\"The backup API key\"}]')")
        .bind(script).bind(msp)
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    // The statement names the slot; the owner approves it.
    let (pq, cred) = enrol_approver(&app, &owner_email, &owner, msp).await;
    let (_, v1) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/1"),
        &owner,
        None,
    )
    .await;
    assert_eq!(v1["statement"]["secrets"], json!(["api_key"]), "{v1}");
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(v1["statementBytes"].as_str().unwrap())
        .unwrap();
    let approval = Approval {
        statement: b64(&bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&bytes)).await,
        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
    };
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/1"),
        &owner,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // A device in each client, active, allowing scripts.
    let mut device_in = Vec::new();
    for (org_id, host) in [(client, "client-pc"), (other, "other-pc")] {
        let (_, token) = call(
            &app,
            "POST",
            "/api/v1/agents/tokens",
            &owner,
            Some(json!({ "orgId": org_id, "name": "T", "expiresInDays": 1, "maxUses": 1 })),
        )
        .await;
        let (device, kem) = enrol_with_kem(&pools, token["secret"].as_str().unwrap(), host).await;
        let (status, _) = call(
            &app,
            "POST",
            &format!("/api/v1/agents/devices/{device}/approve"),
            &owner,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        sqlx::query("UPDATE agent_devices SET ceiling = 'scripts' WHERE id = $1")
            .bind(device)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        device_in.push((device, kem));
    }
    let (device, kem) = &device_in[0];
    let other_device = device_in[1].0;

    // The root signs a policy listing the dispatch key and the approver.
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
    assert_eq!(status, StatusCode::OK, "{body}");

    let run = |secrets: Value, devices: Vec<Uuid>| json!({ "scriptId": script, "deviceIds": devices, "secrets": secrets });
    let post = |cookie: &str, body: Value| {
        let app = app.clone();
        let cookie = cookie.to_owned();
        async move { call(&app, "POST", "/api/v1/agents/tasks", &cookie, Some(body)).await }
    };
    // Every declared slot needs an item, and only declared slots.
    let (status, body) = post(&owner, json!({ "scriptId": script, "deviceIds": [device] })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("api_key"), "{body}");
    let (status, body) = post(
        &owner,
        run(json!({ "api_key": ours, "admin": ours }), vec![*device]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("admin"), "{body}");
    // Someone without vault:reveal can't fill one.
    let (status, body) = post(&runner, run(json!({ "api_key": ours }), vec![*device])).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks/confirm",
        &runner,
        Some(run(json!({ "api_key": ours }), vec![*device])),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Another client's item doesn't go to this client's device, and a
    // client's item doesn't go to another client's device in the same run.
    let (status, body) = post(&owner, run(json!({ "api_key": theirs }), vec![*device])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("another client"), "{body}");
    // Refused before anyone is asked for a passkey, and when building.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks/confirm",
        &owner,
        Some(run(json!({ "api_key": ours }), vec![*device, other_device])),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("other-pc"), "{body}");
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let refused = huxley_agent_gateway::dispatch::create_tasks(
        &mut tx,
        &crypto,
        &ctx,
        &serde_json::from_value(run(json!({ "api_key": ours }), vec![*device, other_device]))
            .unwrap(),
        None,
        true,
    )
    .await
    .unwrap_err();
    assert!(refused.to_string().contains("other-pc"), "{refused}");
    tx.rollback().await.unwrap();
    // The provider's item fits both.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_agent_gateway::dispatch::create_tasks(
        &mut tx,
        &crypto,
        &ctx,
        &serde_json::from_value(run(
            json!({ "api_key": shared }),
            vec![*device, other_device],
        ))
        .unwrap(),
        None,
        true,
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();

    // The client's own item, on its device.
    let (status, tasks) = post(&owner, run(json!({ "api_key": ours }), vec![*device])).await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");
    let task_id: Uuid = tasks[0]["id"].as_str().unwrap().parse().unwrap();

    // Stored sealed, never in clear.
    let stored: Value = sqlx::query_scalar("SELECT task FROM agent_tasks WHERE id = $1")
        .bind(task_id)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert!(!stored.to_string().contains("s3cret-client-value"));

    // The device's checks pass, and only it can open them.
    let task: huxley_agent_proto::task::Task = serde_json::from_value(stored).unwrap();
    let verified = huxley_agent_proto::task::verify(
        &task,
        &draft,
        &huxley_agent_proto::task::Device {
            device_id: *device,
            org_id: client,
            scripts_allowed: true,
            adhoc_allowed: false,
        },
        time::OffsetDateTime::now_utc().unix_timestamp(),
        |_| false,
    )
    .unwrap();
    let opened = kem
        .open(verified.secrets.as_ref().unwrap(), task_id.as_bytes())
        .unwrap();
    let opened = std::str::from_utf8(&opened).unwrap();
    assert_eq!(opened, r#"{"api_key":"s3cret-client-value"}"#);
    huxley_agent_proto::task::check_secrets(
        opened,
        huxley_agent_proto::task::secret_slots(&verified.statement),
    )
    .unwrap();
    assert!(
        device_in[1]
            .1
            .open(verified.secrets.as_ref().unwrap(), task_id.as_bytes())
            .is_err(),
        "another device's key can't open them"
    );

    // The audit trail names the item, never the value; the vault logs the
    // reveal with the owner and the script as the reason.
    let details: Value = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'agent.task_created' AND details->>'taskId' = $1",
    )
    .bind(task_id.to_string())
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(details["secrets"]["api_key"], json!(ours), "{details}");
    let all: Vec<Value> = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE org_id = ANY($1) OR target_id = ANY($2)",
    )
    .bind(vec![client, other, msp])
    .bind(vec![ours, theirs, shared])
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert!(all.iter().all(|d| !d.to_string().contains("s3cret-")));
    let reason: String = sqlx::query_scalar(
        "SELECT reason FROM vault_reveals WHERE item_id = $1 ORDER BY revealed_at DESC LIMIT 1",
    )
    .bind(ours)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(reason.contains("Backup check"), "{reason}");

    // Ad-hoc runs never carry secrets.
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/adhoc",
        &owner,
        Some(
            json!({ "orgId": client, "title": "x", "language": "pwsh", "source": "Get-Date",
                     "deviceIds": [device], "secrets": { "api_key": ours } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("secrets"), "{body}");

    // Legacy: version 1 limits nothing, so its envelopes name no items.
    assert!(verified.envelope.secret_items.is_empty());

    // Version 2 limits the slot to the provider's item: approving it
    // approves that list.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters, secrets) VALUES ($1, 2, $2, 'Get-Date', '{\"type\":\"object\"}', $3)")
        .bind(script).bind(msp)
        .bind(json!([{ "name": "api_key", "allowedItems": [shared] }]))
        .execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE scripts SET current_version = 2 WHERE id = $1")
        .bind(script)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, v2) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/2"),
        &owner,
        None,
    )
    .await;
    assert_eq!(
        v2["statement"]["secretItems"],
        json!({ "api_key": [shared] }),
        "{v2}"
    );
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(v2["statementBytes"].as_str().unwrap())
        .unwrap();
    let approval = Approval {
        statement: b64(&bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(&bytes)).await,
        ml_dsa_87: Some(pq.sign(&bytes).unwrap()),
    };
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/approvals/scripts/{script}/versions/2"),
        &owner,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // An item the version doesn't allow is refused, on confirm and run,
    // though the caller may reveal it and it suits the device.
    let (status, body) = post(&owner, run(json!({ "api_key": ours }), vec![*device])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("allows"), "{body}");
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/tasks/confirm",
        &owner,
        Some(run(json!({ "api_key": ours }), vec![*device])),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // Version 1, still approved, still takes it.
    let (status, body) = post(
        &owner,
        json!({ "scriptId": script, "version": 1, "deviceIds": [device], "secrets": { "api_key": ours } }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // The allowed item runs, and the envelope names it for the device.
    let (status, tasks) = post(&owner, run(json!({ "api_key": shared }), vec![*device])).await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");
    let task_id: Uuid = tasks[0]["id"].as_str().unwrap().parse().unwrap();
    let stored: Value = sqlx::query_scalar("SELECT task FROM agent_tasks WHERE id = $1")
        .bind(task_id)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    let task: huxley_agent_proto::task::Task = serde_json::from_value(stored).unwrap();
    let this_device = huxley_agent_proto::task::Device {
        device_id: *device,
        org_id: client,
        scripts_allowed: true,
        adhoc_allowed: false,
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let verified =
        huxley_agent_proto::task::verify(&task, &draft, &this_device, now, |_| false).unwrap();
    assert_eq!(
        verified.envelope.secret_items,
        [("api_key".to_owned(), shared)].into()
    );
    let opened = kem
        .open(verified.secrets.as_ref().unwrap(), task_id.as_bytes())
        .unwrap();
    assert_eq!(&opened[..], br#"{"api_key":"s3cret-msp-value"}"#);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story: bind, approve, run per client, portal, revoke
async fn bound_secrets_take_each_clients_signed_binding() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, ApproverPqKey, digest};
    use huxley_agent_crypto::wrap::{self, Purpose};
    use huxley_agent_proto::policy::Policy;
    use huxley_agent_proto::task::{Device, Rejected, Task, verify};
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let unb64 = |s: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s)
            .unwrap()
    };
    let Some(db) = huxley_db::testing::isolated("agent_bindings").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal", "cmdb", "vault"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let msp = huxley_orgs::create(&mut tx, &ctx, root, huxley_orgs::OrgKind::Provider, "MSP")
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let app = app_with_portal(&pools);
    let a = org(&pools, msp, "Client A").await;
    let b = org(&pools, msp, "Client B").await;
    let owner_email = user(&pools, "owner", None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;

    // Each client's own credential, another of B's, and the MSP's.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mut item = async |org_id: Uuid, name: &str, secret: &str| {
        huxley_vault::create(
            &mut tx,
            &ctx,
            &crypto,
            &huxley_vault::ItemInput {
                org_id,
                name: name.into(),
                kind: Some("api_key".into()),
                username: None,
                url: None,
                notes: None,
                tags: None,
                secret: Some(secret.into()),
                snmp: None,
            },
        )
        .await
        .unwrap()
        .id
    };
    let a_key = item(a, "A backup key", "s3cret-a").await;
    let b_key = item(b, "B backup key", "s3cret-b").await;
    let b_new = item(b, "B new key", "s3cret-b2").await;
    let shared = item(msp, "MSP key", "s3cret-msp").await;
    tx.commit().await.unwrap();

    // A provider script whose secret is bound per client, falling back to
    // the MSP's key.
    let script = Uuid::now_v7();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, 'backup', 'Backup check', 'pwsh', '', '{}', 1)")
        .bind(script).bind(msp).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters, secrets) VALUES ($1, 1, $2, 'Get-Date', '{\"type\":\"object\"}', $3)")
        .bind(script).bind(msp)
        .bind(json!([{ "name": "api_key", "allowedItems": [shared], "bound": true }]))
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (pq, cred) = enrol_approver(&app, &owner_email, &owner, msp).await;
    let staff_sign = async |bytes: &[u8]| Approval {
        statement: b64(bytes),
        assertion: passkey_assertion(&owner_email, &[json!(cred)], &digest(bytes)).await,
        ml_dsa_87: Some(pq.sign(bytes).unwrap()),
    };
    let path = format!("/api/v1/agents/approvals/scripts/{script}/versions/1");
    let (_, v1) = call(&app, "GET", &path, &owner, None).await;
    assert_eq!(v1["statement"]["boundSecrets"], json!(["api_key"]), "{v1}");
    let approval = staff_sign(&unb64(v1["statementBytes"].as_str().unwrap())).await;
    let (status, _) = call(
        &app,
        "POST",
        &path,
        &owner,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // B's admin enrols as B's approver in the portal.
    let admin = portal_user(&app, &pools, &owner, b, "client_admin").await;
    let mut portal_device = huxley_testkit::Device::at(PORTAL_URL);
    let (_, options) = call(
        &app,
        "POST",
        "/api/portal/v1/me/mfa/passkeys/options",
        &admin,
        Some(json!({})),
    )
    .await;
    let created = portal_device.register(&options["options"]).await;
    let (status, _) = call(
        &app,
        "POST",
        "/api/portal/v1/me/mfa/passkeys",
        &admin,
        Some(json!({ "ceremony": options["ceremony"], "name": "laptop", "credential": created })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, challenge) = call(
        &app,
        "POST",
        "/api/portal/v1/agents/approvers/enrol",
        &admin,
        Some(json!({})),
    )
    .await;
    let (contact_pq, contact_seed) = ApproverPqKey::generate().unwrap();
    let statement = serde_json::to_vec(&json!({
        "kind": "approver-enrolment", "orgId": challenge["orgId"], "userId": challenge["userId"],
        "nonce": challenge["nonce"], "mlDsa87": contact_pq.public(),
    }))
    .unwrap();
    let enrolment = Approval {
        statement: b64(&statement),
        assertion: device_assertion(
            &mut portal_device,
            "portal.example.com",
            &digest(&statement),
        )
        .await,
        ml_dsa_87: Some(contact_pq.sign(&statement).unwrap()),
    };
    let contact_cred = enrolment.assertion.credential_id.clone();
    let (status, body) = call(&app, "POST", "/api/portal/v1/agents/approvers/enrol/finish", &admin,
        Some(json!({
            "name": "B IT", "approval": enrolment,
            "wrappedSeed": wrap::wrap(&[3; 32], Purpose::ApproverKey, &contact_cred, &contact_seed[..]).unwrap(),
        }))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // The root signs a policy with both approvers; a device per client.
    let root_key = huxley_agent_crypto::SigningKey::generate(
        huxley_agent_crypto::SignatureSuite::Ed25519SlhDsaSha2_256s,
    )
    .unwrap();
    call(
        &app,
        "POST",
        "/api/v1/agents/root",
        &owner,
        Some(
            json!({ "orgId": msp, "publicKey": root_key.public().to_text(), "custody": "offline" }),
        ),
    )
    .await;
    let sign_policy = async || {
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
            Some(json!({ "orgId": msp, "signed": draft.sign(&[&root_key]).unwrap() })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        draft
    };
    let policy = sign_policy().await;
    let mut devices = Vec::new();
    for (org_id, host) in [(a, "a-pc"), (b, "b-pc")] {
        let (_, token) = call(
            &app,
            "POST",
            "/api/v1/agents/tokens",
            &owner,
            Some(json!({ "orgId": org_id, "name": "T", "expiresInDays": 1, "maxUses": 1 })),
        )
        .await;
        let (device, kem) = enrol_with_kem(&pools, token["secret"].as_str().unwrap(), host).await;
        call(
            &app,
            "POST",
            &format!("/api/v1/agents/devices/{device}/approve"),
            &owner,
            None,
        )
        .await;
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        sqlx::query("UPDATE agent_devices SET ceiling = 'scripts' WHERE id = $1")
            .bind(device)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        devices.push((device, org_id, kem));
    }
    let (a_pc, b_pc) = (devices[0].0, devices[1].0);
    let post =
        async |body: Value| call(&app, "POST", "/api/v1/agents/tasks", &owner, Some(body)).await;
    let stored = async |id: &Value| -> Task {
        serde_json::from_value(
            sqlx::query_scalar::<_, Value>("SELECT task FROM agent_tasks WHERE id = $1")
                .bind(id.as_str().unwrap().parse::<Uuid>().unwrap())
                .fetch_one(&pools.owner)
                .await
                .unwrap(),
        )
        .unwrap()
    };
    let device_of = |i: usize| Device {
        device_id: devices[i].0,
        org_id: devices[i].1,
        scripts_allowed: true,
        adhoc_allowed: false,
    };
    let now = || time::OffsetDateTime::now_utc().unix_timestamp();

    // No binding yet: the run needs the fallback item, and only that one.
    let (status, body) = post(json!({ "scriptId": script, "deviceIds": [a_pc] })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.to_string()
            .contains("a-pc's organization has no approved binding"),
        "{body}"
    );
    let (status, body) =
        post(json!({ "scriptId": script, "deviceIds": [a_pc], "secrets": { "api_key": a_key } }))
            .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, tasks) =
        post(json!({ "scriptId": script, "deviceIds": [a_pc], "secrets": { "api_key": shared } }))
            .await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");
    let task = stored(&tasks[0]["id"]).await;
    assert_eq!(task.bindings.len(), 0);
    assert!(verify(&task, &policy, &device_of(0), now(), |_| false).is_ok());

    // Binding checks: the item must be the client's or the provider's.
    let bind = |org_id: Uuid, item_id: Uuid| json!({ "scriptId": script, "slot": "api_key", "orgId": org_id, "itemId": item_id });
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/bindings",
        &owner,
        Some(bind(a, b_key)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/agents/bindings",
        &owner,
        Some(json!({ "scriptId": script, "slot": "other", "orgId": a, "itemId": a_key })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // The MSP binds A's own key for A's devices; it waits for approval.
    let (status, a_binding) = call(
        &app,
        "POST",
        "/api/v1/agents/bindings",
        &owner,
        Some(bind(a, a_key)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{a_binding}");
    assert_eq!(a_binding["status"], "pending");
    let a_id = a_binding["id"].as_str().unwrap().to_owned();
    let (status, body) = post(json!({ "scriptId": script, "deviceIds": [a_pc] })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, binding_state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/bindings/{a_id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{binding_state}");
    assert!(binding_state["me"].is_object());
    let bytes = unb64(binding_state["binding"]["statementBytes"].as_str().unwrap());
    let approval = staff_sign(&bytes).await;
    let (status, approved) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/bindings/{a_id}/approve"),
        &owner,
        Some(json!({ "approval": approval })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{approved}");
    assert_eq!(approved["status"], "active");

    // Now A's devices get A's key, with the binding, and the device's own
    // check passes; B's still take the fallback.
    let (status, tasks) = post(json!({ "scriptId": script, "deviceIds": [a_pc] })).await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");
    let task = stored(&tasks[0]["id"]).await;
    assert_eq!(task.bindings.len(), 1);
    let verified = verify(&task, &policy, &device_of(0), now(), |_| false).unwrap();
    assert_eq!(
        verified.envelope.secret_items,
        [("api_key".to_owned(), a_key)].into()
    );
    let task_id: Uuid = tasks[0]["id"].as_str().unwrap().parse().unwrap();
    let opened = devices[0]
        .2
        .open(verified.secrets.as_ref().unwrap(), task_id.as_bytes())
        .unwrap();
    assert_eq!(&opened[..], br#"{"api_key":"s3cret-a"}"#);
    let details: Value = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'agent.task_created' AND details->>'taskId' = $1",
    )
    .bind(task_id.to_string())
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(details["bindings"]["api_key"], json!(a_id), "{details}");
    // One run across both clients (confirmed): each device its own item.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let both = huxley_agent_gateway::dispatch::create_tasks(
        &mut tx, &crypto, &ctx,
        &serde_json::from_value(json!({ "scriptId": script, "deviceIds": [a_pc, b_pc], "secrets": { "api_key": shared } })).unwrap(),
        None, true,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    for t in &both {
        let task = stored(&json!(t.id)).await;
        let i = usize::from(t.device_id == b_pc);
        let v = verify(&task, &policy, &device_of(i), now(), |_| false).unwrap();
        let want = if i == 0 { a_key } else { shared };
        assert_eq!(v.envelope.secret_items["api_key"], want);
    }
    // A's binding never reaches B's device: put on B's task, B refuses it.
    let mut b_task = stored(&json!(
        both.iter().find(|t| t.device_id == b_pc).unwrap().id
    ))
    .await;
    b_task.bindings = task.bindings.clone();
    assert!(matches!(
        verify(&b_task, &policy, &device_of(1), now(), |_| false),
        Err(Rejected::Binding(..))
    ));

    // B's own approver binds B's key in the portal, and approves it.
    let (status, list) = call(&app, "GET", "/api/portal/v1/agents/bindings", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["scripts"][0]["slots"], json!(["api_key"]), "{list}");
    let names: Vec<&str> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["B backup key", "B new key"], "only B's own items");
    assert!(
        list["bindings"].as_array().unwrap().is_empty(),
        "A's aren't shown to B"
    );
    let (status, body) = call(
        &app,
        "POST",
        "/api/portal/v1/agents/bindings",
        &admin,
        Some(json!({ "scriptId": script, "slot": "api_key", "itemId": shared })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the MSP's item isn't B's: {body}"
    );
    let (status, b_binding) = call(
        &app,
        "POST",
        "/api/portal/v1/agents/bindings",
        &admin,
        Some(json!({ "scriptId": script, "slot": "api_key", "itemId": b_key })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{b_binding}");
    let b_id = b_binding["id"].as_str().unwrap().to_owned();
    let portal_sign = async |device: &mut huxley_testkit::Device, bytes: &[u8]| Approval {
        statement: b64(bytes),
        assertion: device_assertion(device, "portal.example.com", &digest(bytes)).await,
        ml_dsa_87: Some(contact_pq.sign(bytes).unwrap()),
    };
    // B's approver can't approve A's binding.
    let a_bytes = unb64(a_binding["statementBytes"].as_str().unwrap());
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/portal/v1/agents/bindings/{a_id}/approve"),
        &admin,
        Some(json!({ "approval": portal_sign(&mut portal_device, &a_bytes).await })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/portal/v1/agents/bindings/{a_id}/revoke"),
        &admin,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let bytes = unb64(b_binding["statementBytes"].as_str().unwrap());
    let (status, approved) = call(
        &app,
        "POST",
        &format!("/api/portal/v1/agents/bindings/{b_id}/approve"),
        &admin,
        Some(json!({ "approval": portal_sign(&mut portal_device, &bytes).await })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{approved}");
    assert_eq!(approved["status"], "active");
    let (status, tasks) = post(json!({ "scriptId": script, "deviceIds": [b_pc] })).await;
    assert_eq!(status, StatusCode::CREATED, "{tasks}");
    let task = stored(&tasks[0]["id"]).await;
    let v = verify(&task, &policy, &device_of(1), now(), |_| false).unwrap();
    assert_eq!(v.envelope.secret_items["api_key"], b_key);

    // A new binding for B replaces the old one once approved.
    let (_, newer) = call(
        &app,
        "POST",
        "/api/portal/v1/agents/bindings",
        &admin,
        Some(json!({ "scriptId": script, "slot": "api_key", "itemId": b_new })),
    )
    .await;
    let new_id = newer["id"].as_str().unwrap().to_owned();
    let bytes = unb64(newer["statementBytes"].as_str().unwrap());
    call(
        &app,
        "POST",
        &format!("/api/portal/v1/agents/bindings/{new_id}/approve"),
        &admin,
        Some(json!({ "approval": portal_sign(&mut portal_device, &bytes).await })),
    )
    .await;
    let (_, list) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/bindings?orgId={b}&includeRevoked=true"),
        &owner,
        None,
    )
    .await;
    let status_of = |id: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()["status"]
            .clone()
    };
    assert_eq!(
        (status_of(&new_id), status_of(&b_id)),
        (json!("active"), json!("revoked")),
        "{list}"
    );

    // Revoking A's binding stops its queued tasks at once; A's runs fall
    // back again; and the next policy revokes it on devices too.
    let queued = tasks_for(&pools, a_pc).await;
    let (status, revoked) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/bindings/{a_id}/revoke"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    assert_eq!(revoked["status"], "revoked");
    for id in queued {
        let (status, reason): (String, Option<String>) =
            sqlx::query_as("SELECT status, reason FROM agent_tasks WHERE id = $1")
                .bind(id)
                .fetch_one(&pools.owner)
                .await
                .unwrap();
        let carried: Vec<Uuid> =
            sqlx::query_scalar("SELECT binding_ids FROM agent_tasks WHERE id = $1")
                .bind(id)
                .fetch_one(&pools.owner)
                .await
                .unwrap();
        if carried.is_empty() {
            assert_eq!(status, "queued");
        } else {
            assert_eq!(status, "expired", "{reason:?}");
        }
    }
    let (status, body) = post(json!({ "scriptId": script, "deviceIds": [a_pc] })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let next = sign_policy().await;
    assert_ne!(next.revoked_approvals.len(), 0);
    let old: Task = stored(&json!(task_id)).await;
    assert!(matches!(
        verify(&old, &next, &device_of(0), now(), |_| false),
        Err(Rejected::Binding(_, why)) if why.contains("0 of 1")
    ));

    // Every step is audited.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT action FROM audit_events WHERE action LIKE 'agent.secret_binding_%'",
    )
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    for want in ["created", "approved", "activated", "revoked"] {
        assert!(
            actions.contains(&format!("agent.secret_binding_{want}")),
            "{actions:?}"
        );
    }
}

/// A device's tasks, newest first.
async fn tasks_for(pools: &TestPools, device: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar("SELECT id FROM agent_tasks WHERE device_id = $1 ORDER BY created_at DESC")
        .bind(device)
        .fetch_all(&pools.owner)
        .await
        .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one relay through every permission, in order
async fn relays_are_listed_and_switched_off_with_agent_manage() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let acme = org(&pools, root, "Acme").await;
    let globex = org(&pools, root, "Globex").await;
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    let tech_acme = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(acme)).await,
        PASSWORD,
    )
    .await;
    let tech_globex = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(globex)).await,
        PASSWORD,
    )
    .await;
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": acme, "name": "Acme site", "expiresInDays": 7, "maxUses": 10 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let secret = created["secret"].as_str().unwrap().to_owned();
    let relay = enrol(&pools, &secret, "ACME-RELAY").await;
    let agent = enrol(&pools, &secret, "ACME-PLC01").await;
    // What the gateway records from the relay's and the agent's heartbeats.
    sqlx::query(
        "INSERT INTO agent_relays (device_id, org_id, listen, max_connections, max_per_source, \
                idle_timeout_secs, active_connections, accepted_connections, refused_connections) \
         VALUES ($1, $2, '0.0.0.0:8445', 512, 16, 300, 1, 7, 2)",
    )
    .bind(relay)
    .bind(acme)
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query("UPDATE agent_devices SET via_relay_id = $2, via_relay_at = now() WHERE id = $1")
        .bind(agent)
        .bind(relay)
        .execute(&pools.owner)
        .await
        .unwrap();

    // Acme's technician sees the relay and the device behind it.
    let (status, list) = call(&app, "GET", "/api/v1/agents/relays", &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK);
    let found = list
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["deviceId"] == relay.to_string())
        .expect("the relay is listed")
        .clone();
    assert_eq!(found["hostname"], "ACME-RELAY");
    assert_eq!(found["enabled"], true);
    assert_eq!(found["listen"], "0.0.0.0:8445");
    assert_eq!(found["agents"], 1);
    assert_eq!(found["acceptedConnections"], 7);
    assert_eq!(found["deviceStatus"], "pending");
    let (_, device) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/devices/{agent}"),
        &tech_acme,
        None,
    )
    .await;
    assert_eq!(device["viaRelayId"], relay.to_string());
    assert_eq!(device["viaRelayHostname"], "ACME-RELAY");
    // Globex's doesn't.
    let (_, list) = call(&app, "GET", "/api/v1/agents/relays", &tech_globex, None).await;
    assert!(
        !list
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["deviceId"] == relay.to_string())
    );
    let uri = format!("/api/v1/agents/relays/{relay}");
    let (status, _) = call(&app, "POST", &format!("{uri}/disable"), &tech_globex, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not even its existence");

    // Only agent:manage switches it off and on.
    let (status, _) = call(&app, "POST", &format!("{uri}/disable"), &tech_acme, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, view) = call(&app, "POST", &format!("{uri}/disable"), &owner, None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["enabled"], false);
    assert!(view["changedAt"].is_string());
    let (status, view) = call(&app, "POST", &format!("{uri}/enable"), &owner, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["enabled"], true);
    let (status, _) = call(
        &app,
        "POST",
        &format!("/api/v1/agents/relays/{}/disable", Uuid::now_v7()),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE target_id = $1 ORDER BY id")
            .bind(relay)
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    for expected in ["agent.relay_disabled", "agent.relay_enabled"] {
        assert!(
            actions.iter().any(|a| a == expected),
            "{expected} in {actions:?}"
        );
    }
}

#[tokio::test]
async fn relay_lists_are_set_per_client_with_agent_manage() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let acme = org(&pools, root, "Acme").await;
    let globex = org(&pools, root, "Globex").await;
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    let tech_acme = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(acme)).await,
        PASSWORD,
    )
    .await;
    let uri = format!("/api/v1/agents/relay-lists/{acme}");
    let body = json!({ "relays": ["10.0.0.5:8445", " relay.acme.lan:8445 ", "10.0.0.5:8445"] });

    // Only agent:manage sets one; it comes back tidied.
    let (status, _) = call(&app, "PUT", &uri, &tech_acme, Some(body.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, list) = call(&app, "PUT", &uri, &owner, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        list["relays"],
        json!(["10.0.0.5:8445", "relay.acme.lan:8445"])
    );
    for bad in [json!([]), json!(["10.0.0.5"]), json!(["a b:1"])] {
        let (status, _) = call(&app, "PUT", &uri, &owner, Some(json!({ "relays": bad }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }

    // Acme's technician sees Acme's list; the list isn't Globex's.
    let (status, lists) = call(&app, "GET", "/api/v1/agents/relay-lists", &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK);
    let lists = lists.as_array().unwrap();
    assert!(lists.iter().any(|l| l["orgId"] == acme.to_string()));
    assert!(!lists.iter().any(|l| l["orgId"] == globex.to_string()));

    // Removed: gone, and a second removal is a 404.
    let (status, _) = call(&app, "DELETE", &uri, &tech_acme, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&app, "DELETE", &uri, &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&app, "DELETE", &uri, &owner, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE target_id = $1 ORDER BY id")
            .bind(acme)
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    for expected in ["agent.relay_list_set", "agent.relay_list_removed"] {
        assert!(
            actions.iter().any(|a| a == expected),
            "{expected} in {actions:?}"
        );
    }
}

#[tokio::test]
async fn site_relay_lists_need_agent_manage_at_the_site() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let acme = org(&pools, root, "Acme").await;
    let globex = org(&pools, root, "Globex").await;
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    let tech_acme = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(acme)).await,
        PASSWORD,
    )
    .await;
    let site = |org: Uuid, name: &'static str| {
        let pools = pools.clone();
        async move {
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO crm_sites (id, org_id, name) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(org)
                .bind(name)
                .execute(&pools.owner)
                .await
                .unwrap();
            id
        }
    };
    let plant = site(acme, "Plant 2").await;
    let other = site(globex, "Globex HQ").await;
    let uri = format!("/api/v1/agents/site-relay-lists/{plant}");
    let body = json!({ "relays": ["10.2.0.9:8445"] });

    // Without agent:manage there, the site isn't found.
    let (status, _) = call(&app, "PUT", &uri, &tech_acme, Some(body.clone())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, list) = call(&app, "PUT", &uri, &owner, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["siteName"], "Plant 2");
    assert_eq!(list["orgId"], acme.to_string());
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/agents/site-relay-lists/{}", Uuid::now_v7()),
        &owner,
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, "PUT", &uri, &owner, Some(json!({ "relays": ["x"] }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/agents/site-relay-lists/{other}"),
        &owner,
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Acme's technician sees Acme's site list only.
    let (status, lists) = call(
        &app,
        "GET",
        "/api/v1/agents/site-relay-lists",
        &tech_acme,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{lists}");
    let sites: Vec<&str> = lists
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["siteName"].as_str().unwrap())
        .collect();
    assert_eq!(sites, ["Plant 2"]);
    let (status, sites) = call(&app, "GET", "/api/v1/agents/sites", &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sites, json!([]), "no devices at any site");

    let (status, _) = call(&app, "DELETE", &uri, &tech_acme, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, "DELETE", &uri, &owner, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&app, "DELETE", &uri, &owner, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE target_id = $1 ORDER BY id")
            .bind(plant)
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    assert_eq!(
        actions,
        ["agent.site_relay_list_set", "agent.site_relay_list_removed"]
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the switch, then the allowlists, through every permission
async fn tunnels_are_listed_switched_off_and_allowlists_drafted_with_agent_manage() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    ensure_ca(&pools).await;
    let app = app(&pools, true);
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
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
    tx.commit().await.unwrap();
    let acme = org(&pools, msp, "Acme").await;
    let globex = org(&pools, msp, "Globex").await;
    let owner = huxley_testkit::sign_in(&app, &user(&pools, "owner", None).await, PASSWORD).await;
    let tech_acme = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(acme)).await,
        PASSWORD,
    )
    .await;
    let tech_globex = huxley_testkit::sign_in(
        &app,
        &user(&pools, "technician", Some(globex)).await,
        PASSWORD,
    )
    .await;
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/agents/tokens",
        &owner,
        Some(json!({ "orgId": acme, "name": "Acme LAN", "expiresInDays": 7, "maxUses": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let device = enrol(&pools, created["secret"].as_str().unwrap(), "ACME-DBGW").await;
    // What the gateway records from the device's heartbeat.
    sqlx::query(
        "INSERT INTO agent_tunnels (device_id, org_id, allows_any, local_entries, max_tunnels, opened, refused) \
         VALUES ($1, $2, true, 3, 8, 5, 1)",
    )
    .bind(device)
    .bind(acme)
    .execute(&pools.owner)
    .await
    .unwrap();

    // Acme's technician sees it, with sizes but never entries; Globex's doesn't.
    let (status, list) = call(&app, "GET", "/api/v1/agents/tunnels", &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let found = list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["deviceId"] == device.to_string())
        .expect("the device is listed")
        .clone();
    assert_eq!(found["hostname"], "ACME-DBGW");
    assert_eq!(found["localEntries"], 3);
    assert_eq!(found["connected"], false);
    assert_eq!(found["enabled"], true);
    let (_, list) = call(&app, "GET", "/api/v1/agents/tunnels", &tech_globex, None).await;
    assert!(
        !list
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["deviceId"] == device.to_string())
    );
    let uri = format!("/api/v1/agents/devices/{device}/tunnels");
    let (status, view) = call(&app, "GET", &uri, &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["opened"], 5);
    let (status, _) = call(&app, "GET", &uri, &tech_globex, None).await;
    assert!(
        matches!(status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "{status}"
    );

    // Only agent:manage switches them off and on.
    let (status, _) = call(&app, "POST", &format!("{uri}/disable"), &tech_globex, None).await;
    assert!(matches!(
        status,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));
    let (status, _) = call(&app, "POST", &format!("{uri}/disable"), &tech_acme, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, view) = call(&app, "POST", &format!("{uri}/disable"), &owner, None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["enabled"], false);
    let (status, view) = call(&app, "POST", &format!("{uri}/enable"), &owner, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["enabled"], true);
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE target_id = $1 ORDER BY id")
            .bind(device)
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    for expected in ["agent.tunnels_disabled", "agent.tunnels_enabled"] {
        assert!(
            actions.iter().any(|a| a == expected),
            "{expected} in {actions:?}"
        );
    }

    // Sharing the device with an organization below its own, with
    // agent:manage at the device's organization; never a sibling.
    let shares = format!("/api/v1/agents/devices/{device}/tunnels/shares");
    let site = org(&pools, acme, "Acme site").await;
    let (status, _) = call(
        &app,
        "PUT",
        &shares,
        &tech_acme,
        Some(json!({ "orgIds": [site] })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &app,
        "PUT",
        &shares,
        &owner,
        Some(json!({ "orgIds": [globex] })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, set) = call(
        &app,
        "PUT",
        &shares,
        &owner,
        Some(json!({ "orgIds": [site] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let (status, got) = call(&app, "GET", &shares, &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["orgIds"], json!([site]));
    let (_, listed) = call(&app, "GET", "/api/v1/agents/tunnels", &owner, None).await;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["deviceId"] == device.to_string() && t["sharedWith"] == json!([site])),
        "{listed}"
    );
    let (status, _) = call(&app, "GET", &shares, &tech_globex, None).await;
    assert!(matches!(
        status,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));
    // The share is drafted into Acme's next allowlist for the root to sign.
    let (_, state) = call(
        &app,
        "GET",
        &format!("/api/v1/agents/tunnels/allowlists/{acme}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(state["draft"]["shares"][device.to_string()], json!([site]));
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'agent.tunnel_shares_set' AND target_id = $1",
    )
    .bind(device)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(n, 1);

    // Routing a connection through the device also needs agent:read at
    // the device's organization: connection:manage at the shared
    // organization isn't enough.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let doc = json!({ "database": { "engine": "postgres", "url": "postgres://db.lan:5432/x", "tls": "verify" } });
    let integration = huxley_integrations::store::create(
        &mut tx,
        &ctx,
        site,
        Some(&unique("erp").to_lowercase().replace(' ', "-")),
        &doc.to_string(),
    )
    .await
    .unwrap()
    .summary
    .id;
    tx.commit().await.unwrap();
    let role_key = format!("conn_{}", &Uuid::now_v7().simple().to_string()[20..]);
    let site_admin = user(&pools, "technician", Some(site)).await;
    sqlx::query(
        "WITH r AS (INSERT INTO roles (id, key, name, permissions) \
                    VALUES ($1, $2, $2, ARRAY['connection:manage', 'connection:read', \
                                              'integration:read', 'org:read', 'agent:read']) \
                    RETURNING id) \
         INSERT INTO role_assignments (id, user_id, role_id, org_id) \
         SELECT $3, u.id, r.id, $4 FROM r, users u WHERE u.email = $5",
    )
    .bind(Uuid::now_v7())
    .bind(&role_key)
    .bind(Uuid::now_v7())
    .bind(site)
    .bind(&site_admin)
    .execute(&pools.owner)
    .await
    .unwrap();
    let site_admin = huxley_testkit::sign_in(&app, &site_admin, PASSWORD).await;
    let routed = |org: Uuid| {
        json!({
            "orgId": org,
            "integrationId": integration,
            "connection": {
                "name": unique("routed"),
                "settings": { "via": format!("agent:{device}") },
            }
        })
    };
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &site_admin,
        Some(routed(site)),
    )
    .await;
    // Acme is outside their scope, so they don't even learn it's there.
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status} {body}"
    );
    // With agent:read at Acme as well, they may.
    sqlx::query(
        "WITH r AS (INSERT INTO roles (id, key, name, permissions) \
                    VALUES ($1, $2, $2, ARRAY['agent:read']) RETURNING id) \
         INSERT INTO role_assignments (id, user_id, role_id, org_id) \
         SELECT $3, a.user_id, r.id, $4 FROM r, role_assignments a \
          JOIN roles x ON x.id = a.role_id WHERE x.key = $5",
    )
    .bind(Uuid::now_v7())
    .bind(format!("{role_key}_r"))
    .bind(Uuid::now_v7())
    .bind(acme)
    .bind(&role_key)
    .execute(&pools.owner)
    .await
    .unwrap();
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &site_admin,
        Some(routed(site)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // A GraphQL API's connection may go through the device too (ADR-162),
    // with the same checks, over https unless it opts out (audited).
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let graphql = |url: &str| {
        huxley_integrations::graphql::document(
            url,
            "LAN API",
            None,
            &huxley_integrations::graphql::GraphqlAuth::Bearer,
            false,
        )
    };
    let mut apis = Vec::new();
    for url in [
        "https://api.acme.local/graphql",
        "http://api.acme.local/graphql",
    ] {
        let id = huxley_integrations::store::create(
            &mut tx,
            &ctx,
            site,
            Some(&unique("lan").to_lowercase().replace(' ', "-")),
            &graphql(url).to_string(),
        )
        .await
        .unwrap()
        .summary
        .id;
        apis.push(id);
    }
    tx.commit().await.unwrap();
    let routed_api = |api: Uuid, settings: Value| {
        json!({
            "orgId": site,
            "integrationId": api,
            "connection": {
                "name": unique("lan"),
                "authScheme": "token",
                "secrets": { "token": "t0ken" },
                "settings": settings,
            }
        })
    };
    let via = format!("agent:{device}");
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &site_admin,
        Some(routed_api(apis[0], json!({ "via": via }))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &site_admin,
        Some(routed_api(apis[1], json!({ "via": via }))),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("https"), "{body}");
    let (status, lab) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &site_admin,
        Some(routed_api(
            apis[1],
            json!({ "via": via, "allow_http_over_tunnel": "true" }),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{lab}");
    let opted: Value = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'connection.tunnel_opt_out_set' \
          AND target_id = $1",
    )
    .bind(Uuid::parse_str(lab["id"].as_str().unwrap()).unwrap())
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(opted["allowed"], true, "{opted}");
    // Someone with connection:manage at the site but not agent:read where
    // the device is can't route a GraphQL connection through it either.
    let no_agents = user(&pools, "technician", Some(site)).await;
    sqlx::query(
        "WITH r AS (INSERT INTO roles (id, key, name, permissions) \
                    VALUES ($1, $2, $2, ARRAY['connection:manage', 'connection:read', \
                                              'integration:read', 'org:read']) \
                    RETURNING id) \
         INSERT INTO role_assignments (id, user_id, role_id, org_id) \
         SELECT $3, u.id, r.id, $4 FROM r, users u WHERE u.email = $5",
    )
    .bind(Uuid::now_v7())
    .bind(format!("{role_key}_g"))
    .bind(Uuid::now_v7())
    .bind(site)
    .bind(&no_agents)
    .execute(&pools.owner)
    .await
    .unwrap();
    let no_agents = huxley_testkit::sign_in(&app, &no_agents, PASSWORD).await;
    let (status, body) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &no_agents,
        Some(routed_api(apis[0], json!({ "via": via }))),
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status} {body}"
    );

    // A pushed allowlist: drafted with agent:manage at the provider (a
    // client's technician can't), checked, never live until signed by the
    // root.
    let uri = format!("/api/v1/agents/tunnels/allowlists/{acme}");
    let body = json!({ "allow": ["sql.acme.local:1433", "10.1.2.0/24:5432"] });
    let (status, _) = call(&app, "PUT", &uri, &tech_acme, Some(body.clone())).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    for bad in [
        json!(["sql.acme.local"]),
        json!(["10.0.0.0/33:1"]),
        json!(["a b:1"]),
        // Only the device's own config may name loopback or metadata.
        json!(["127.0.0.1:5432"]),
        json!(["168.63.129.16:80"]),
    ] {
        let (status, _) = call(&app, "PUT", &uri, &owner, Some(json!({ "allow": bad }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let (status, state) = call(&app, "PUT", &uri, &owner, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["signedPresent"], false);
    assert_eq!(state["providerOrgId"], msp.to_string());
    assert!(
        state["orgName"]
            .as_str()
            .is_some_and(|n| n.starts_with("Acme"))
    );
    assert_eq!(state["draft"]["allow"][0], "sql.acme.local:1433");
    let (status, got) = call(&app, "GET", &uri, &tech_acme, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["draft"], state["draft"]);
    let (status, _) = call(&app, "GET", &uri, &tech_globex, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not even its existence");
    let (_, lists) = call(
        &app,
        "GET",
        "/api/v1/agents/tunnels/allowlists",
        &tech_globex,
        None,
    )
    .await;
    assert!(
        !lists
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["orgId"] == acme.to_string())
    );
    // Not signed by the root: refused.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/agents/tunnels/allowlists",
        &owner,
        Some(json!({ "signed": { "payload": "e30", "signatures": [] } })),
    )
    .await;
    assert!(
        status.is_client_error(),
        "an unsigned allowlist is refused: {status}"
    );
}
