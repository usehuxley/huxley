//! The Huxley agent's API (ADR-123): enrolment tokens and devices, behind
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
    // Nothing about keys or enrolment secrets reaches the portal.
    let text = agents.to_string();
    for secret in ["kemFingerprint", "pollSecret", "identityKey", "hxae_"] {
        assert!(!text.contains(secret), "{secret} leaked to the portal");
    }

    // A client user can't see it; with agents off, it isn't there.
    let user_cookie = portal_user(&app, &pools, &owner, acme, "client_user").await;
    let (status, _) = call(&app, "GET", "/api/portal/v1/agents", &user_cookie, None).await;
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
