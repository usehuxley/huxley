//! The agent gateway end to end: a real PostgreSQL, the gateway running as
//! its own database role, and agents connecting over post-quantum TLS.

use std::sync::Arc;

use huxley_agent_crypto::DeviceKemKey;
use huxley_agent_gateway::proto::agent_gateway_client::AgentGatewayClient;
use huxley_agent_gateway::proto::{
    EnrollRequest, EnrollmentStatusRequest, HeartbeatRequest, InventoryRequest, RenewRequest,
};
use huxley_agent_gateway::registry::{self, NewToken};
use huxley_agent_gateway::{ca, client, service, tls};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools};
use huxley_db::{OrgScope, begin_scoped};
use rustls::pki_types::pem::PemObject as _;
use sqlx::Executor as _;
use sqlx::postgres::PgPoolOptions;
use time::Duration;
use tokio_util::sync::CancellationToken;
use tonic::Code;
use tonic::transport::Channel;
use uuid::Uuid;

/// A pool that runs as the gateway's role, like the real gateway's login.
fn gateway_pool() -> sqlx::PgPool {
    let url = std::env::var("HUXLEY_TEST_DATABASE_URL").expect("checked by pools()");
    PgPoolOptions::new()
        .max_connections(4)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET ROLE huxley_agent_gateway").await?;
                Ok(())
            })
        })
        .connect_lazy(&url)
        .expect("valid URL")
}

struct Running {
    address: String,
    ca_pem: String,
    stop: CancellationToken,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn start(pools: &TestPools) -> Running {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(
        &mut tx,
        &Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Everything from here runs as the gateway's role, decrypting the CA
    // key with only what that role can read.
    let db = gateway_pool();
    let crypto = Crypto::new(db.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&db, &OrgScope::System).await.unwrap();
    let cas = registry::cas(&mut tx, &crypto).await.unwrap();
    tx.commit().await.unwrap();
    let material = tls::gateway_tls(&cas, &["localhost".to_owned()]).unwrap();
    let config = tls::server_config(&material).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let stop = CancellationToken::new();
    let (_config_tx, config_rx) = tokio::sync::watch::channel(config);
    tokio::spawn(service::serve(
        service::Gateway::new(db, cas),
        listener,
        config_rx,
        stop.clone(),
    ));
    Running {
        address,
        ca_pem: material.ca_bundle_pem,
        stop,
    }
}

async fn anonymous(gw: &Running) -> AgentGatewayClient<Channel> {
    client::connect(
        &gw.address,
        "localhost",
        tls::client_config(&gw.ca_pem, None).unwrap(),
    )
    .await
    .unwrap()
}

async fn as_device(gw: &Running, cert: &str, key: &str) -> AgentGatewayClient<Channel> {
    client::connect(
        &gw.address,
        "localhost",
        tls::client_config(&gw.ca_pem, Some((cert, key))).unwrap(),
    )
    .await
    .unwrap()
}

fn admin() -> RequestContext {
    RequestContext::system(Via::System)
}

async fn token(pools: &TestPools, org: Uuid, new: NewToken) -> String {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let (_, secret) = registry::create_token(&mut tx, &admin(), org, &new)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    secret
}

fn new_token(max_uses: i32, auto: Option<i32>, pattern: Option<&str>) -> NewToken {
    NewToken {
        name: "test token".into(),
        expires_in: Duration::hours(1),
        max_uses,
        auto_approve_max: auto,
        hostname_pattern: pattern.map(str::to_owned),
    }
}

fn enroll_request(token: &str, csr: &str, hostname: &str, board: &str) -> EnrollRequest {
    EnrollRequest {
        token: token.to_owned(),
        csr_pem: csr.to_owned(),
        kem_public: DeviceKemKey::generate()
            .unwrap()
            .public()
            .unwrap()
            .to_bytes(),
        hostname: hostname.to_owned(),
        os: "linux".into(),
        os_version: "Debian 13".into(),
        arch: "x86_64".into(),
        serial: String::new(),
        hardware: [("board".to_owned(), board.to_owned())].into(),
        tpm_ek: Vec::new(),
        agent_version: "0.1.0".into(),
        ceiling: "inventory".into(),
        suites: vec!["ed25519+ml-dsa-87".into()],
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one device's whole life, in order
async fn enrol_approve_certificate_heartbeat_renew_revoke() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let gw = start(&pools).await;
    let token = token(&pools, org, new_token(5, None, None)).await;

    let (key, csr) = ca::device_key_and_csr().unwrap();
    let mut anon = anonymous(&gw).await;
    let board = Uuid::now_v7().to_string();
    let enrolled = anon
        .enroll(enroll_request(&token, &csr, "ws-01", &board))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(enrolled.status, "pending");
    let device_id: Uuid = enrolled.device_id.parse().unwrap();

    // Pending: no certificate yet; a wrong poll secret is refused.
    let poll = |secret: &str| EnrollmentStatusRequest {
        device_id: enrolled.device_id.clone(),
        poll_secret: secret.to_owned(),
    };
    let pending = anon
        .enrollment_status(poll(&enrolled.poll_secret))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(pending.status, "pending");
    assert_eq!(pending.certificate_pem, "");
    let wrong = anon
        .enrollment_status(poll("hxap_wrong"))
        .await
        .unwrap_err();
    assert_eq!(wrong.code(), Code::PermissionDenied);

    // An admin approves it (as the app, audited).
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &admin(), device_id)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let active = anon
        .enrollment_status(poll(&enrolled.poll_secret))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(active.status, "active");
    assert!(active.certificate_pem.contains("BEGIN CERTIFICATE"));
    assert_eq!(active.org_id, org.to_string());
    // The certificate is handed out once; the poll secret is spent.
    let again = anon
        .enrollment_status(poll(&enrolled.poll_secret))
        .await
        .unwrap_err();
    assert_eq!(again.code(), Code::PermissionDenied);

    // Without a certificate, device calls are refused.
    let unauth = anon
        .heartbeat(HeartbeatRequest::default())
        .await
        .unwrap_err();
    assert_eq!(unauth.code(), Code::Unauthenticated);

    let mut dev = as_device(&gw, &active.certificate_pem, &key).await;
    let beat = dev
        .heartbeat(HeartbeatRequest {
            agent_version: "0.1.1".into(),
            ceiling: "scripts".into(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(beat.device_id, enrolled.device_id);
    assert_eq!(beat.org_id, org.to_string());

    // Inventory: stored once, the same one again changes nothing, a
    // hostile one is refused, and a device can't flood the gateway.
    let inventory = serde_json::json!({
        "version": 1, "role": "workstation", "hostname": "ws-01",
        "os": { "family": "linux", "name": "Debian 13", "arch": "x86_64" },
        "hardware": { "serial": "SN-GW-1" },
    });
    let push = |json: serde_json::Value| InventoryRequest {
        inventory_json: serde_json::to_vec(&json).unwrap(),
        collected_at: time::OffsetDateTime::now_utc().unix_timestamp(),
    };
    assert!(
        dev.push_inventory(push(inventory.clone()))
            .await
            .unwrap()
            .into_inner()
            .changed
    );
    assert!(
        !dev.push_inventory(push(inventory.clone()))
            .await
            .unwrap()
            .into_inner()
            .changed
    );
    let mut hostile = inventory.clone();
    hostile["exploit"] = serde_json::json!("<script>");
    assert_eq!(
        dev.push_inventory(push(hostile)).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    let mut flooded = false;
    for _ in 0..20 {
        if let Err(e) = dev.push_inventory(push(inventory.clone())).await {
            assert_eq!(e.code(), Code::ResourceExhausted);
            flooded = true;
            break;
        }
    }
    assert!(flooded, "inventory pushes are limited");
    let stored: String =
        sqlx::query_scalar("SELECT data ->> 'hostname' FROM agent_inventory WHERE device_id = $1")
            .bind(device_id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(stored, "ws-01");

    // Renewal must use the same identity key.
    let (_, other_csr) = ca::device_key_and_csr().unwrap();
    let refused = dev
        .renew(RenewRequest { csr_pem: other_csr })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument);
    let renewed = dev
        .renew(RenewRequest {
            csr_pem: ca::csr_for_key(&key).unwrap(),
        })
        .await
        .unwrap()
        .into_inner();
    // The old certificate stops working; the new one works.
    let stale = as_device(&gw, &active.certificate_pem, &key)
        .await
        .heartbeat(HeartbeatRequest::default())
        .await
        .unwrap_err();
    assert_eq!(stale.code(), Code::PermissionDenied);
    let mut dev = as_device(&gw, &renewed.certificate_pem, &key).await;
    dev.heartbeat(HeartbeatRequest::default()).await.unwrap();

    // Revoked: refused on the next call.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::revoke_device(&mut tx, &admin(), device_id, Some("lost laptop"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let revoked = dev
        .heartbeat(HeartbeatRequest::default())
        .await
        .unwrap_err();
    assert_eq!(revoked.code(), Code::PermissionDenied);

    // The gateway recorded what happened for the audit log.
    let kinds: Vec<String> = sqlx::query_scalar(
        "SELECT kind FROM agent_device_events WHERE device_id = $1 ORDER BY created_at",
    )
    .bind(device_id)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(kinds, ["agent.device_enrolled", "agent.certificate_issued"]);
}

#[tokio::test]
async fn auto_approval_token_limits_and_clones() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let gw = start(&pools).await;
    let token = token(&pools, org, new_token(3, Some(2), Some("acme-*"))).await;
    let mut anon = anonymous(&gw).await;

    // Matches the pattern, within the auto-approval count: active at once.
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let board = Uuid::now_v7().to_string();
    let first = anon
        .enroll(enroll_request(&token, &csr, "ACME-WS01", &board))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(first.status, "active");

    // Same hardware again (a clone or a re-image): quarantined.
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let clone = anon
        .enroll(enroll_request(&token, &csr, "acme-ws02", &board))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(clone.status, "quarantined");

    // Doesn't match the pattern: pending.
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let other = anon
        .enroll(enroll_request(
            &token,
            &csr,
            "evil-01",
            &Uuid::now_v7().to_string(),
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(other.status, "pending");

    // Three uses spent: the token stops working, and says nothing more.
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let spent = anon
        .enroll(enroll_request(
            &token,
            &csr,
            "acme-ws03",
            &Uuid::now_v7().to_string(),
        ))
        .await
        .unwrap_err();
    assert_eq!(spent.code(), Code::PermissionDenied);
    let unknown = anon
        .enroll(enroll_request("hxae_nope", &csr, "acme-ws03", "x"))
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Code::PermissionDenied);
    assert_eq!(spent.message(), unknown.message());
}

/// Clone detection by TPM endorsement key (§6.10.4.4): a second device
/// with the same EK is quarantined even when everything else differs; a
/// device without one (no TPM, or macOS) never matches another without one.
#[tokio::test]
async fn the_same_tpm_twice_is_quarantined_and_no_tpm_matches_nothing() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let gw = start(&pools).await;
    let token = token(&pools, org, new_token(10, Some(10), None)).await;
    let mut anon = anonymous(&gw).await;
    let ek = Uuid::now_v7().as_bytes().repeat(4);
    let enrol = |ek: Vec<u8>| {
        let (_, csr) = ca::device_key_and_csr().unwrap();
        let board = Uuid::now_v7().to_string();
        let mut request = enroll_request(&token, &csr, &format!("ws-{}", &board[24..]), &board);
        request.tpm_ek = ek;
        request
    };

    let first = anon.enroll(enrol(ek.clone())).await.unwrap().into_inner();
    assert_eq!(first.status, "active");
    // Another TPM: a different device.
    let other_tpm = anon
        .enroll(enrol(Uuid::now_v7().as_bytes().repeat(4)))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(other_tpm.status, "active");
    // The same TPM, with new keys and hardware facts: a clone.
    let clone = anon.enroll(enrol(ek.clone())).await.unwrap().into_inner();
    assert_eq!(clone.status, "quarantined");
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let reason: Option<String> =
        sqlx::query_scalar("SELECT status_reason FROM agent_devices WHERE id = $1")
            .bind(clone.device_id.parse::<Uuid>().unwrap())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        reason.as_deref(),
        Some(format!("same TPM (endorsement key) as device {}", first.device_id).as_str())
    );

    // No endorsement key twice: "not known", not a match.
    let without = anon.enroll(enrol(Vec::new())).await.unwrap().into_inner();
    assert_eq!(without.status, "active");
    let without_again = anon.enroll(enrol(Vec::new())).await.unwrap().into_inner();
    assert_eq!(without_again.status, "active");

    // An oversized one is refused.
    let too_big = anon.enroll(enrol(vec![7; 4097])).await.unwrap_err();
    assert_eq!(too_big.code(), Code::InvalidArgument);
}

#[tokio::test]
async fn bad_input_is_refused_before_the_token_is_spent() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let gw = start(&pools).await;
    let token = token(&pools, org, new_token(1, None, None)).await;
    let mut anon = anonymous(&gw).await;
    let (_, csr) = ca::device_key_and_csr().unwrap();

    let mut bad_kem = enroll_request(&token, &csr, "ws", "b");
    bad_kem.kem_public = vec![0; 10];
    assert_eq!(
        anon.enroll(bad_kem).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    let mut bad_os = enroll_request(&token, &csr, "ws", "b");
    bad_os.os = "plan9".into();
    assert_eq!(
        anon.enroll(bad_os).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    let mut bad_csr = enroll_request(&token, "garbage", "ws", "b");
    bad_csr.csr_pem = "garbage".into();
    assert_eq!(
        anon.enroll(bad_csr).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    // Oversized requests never reach the handler.
    let mut huge = enroll_request(&token, &csr, "ws", "b");
    huge.serial = "x".repeat(service::MAX_MESSAGE_BYTES);
    let refused = anon
        .clone()
        .max_encoding_message_size(4 << 20)
        .enroll(huge)
        .await
        .unwrap_err();
    assert!(
        matches!(refused.code(), Code::OutOfRange | Code::ResourceExhausted),
        "{refused:?}"
    );

    // The single use is still there.
    let ok = anon
        .enroll(enroll_request(
            &token,
            &csr,
            "ws",
            &Uuid::now_v7().to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(ok.into_inner().status, "pending");
}

#[tokio::test]
async fn classical_only_clients_cannot_connect() {
    let Some(pools) = pools().await else { return };
    let gw = start(&pools).await;
    // A client offering only X25519 (no ML-KEM) fails the handshake.
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls::pki_types::CertificateDer::pem_slice_iter(gw.ca_pem.as_bytes()) {
        roots.add(cert.unwrap()).unwrap();
    }
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let tcp = tokio::net::TcpStream::connect(&gw.address).await.unwrap();
    let handshake = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect("localhost".try_into().unwrap(), tcp)
        .await;
    assert!(handshake.is_err(), "a classical-only handshake must fail");

    // And the post-quantum client negotiates X25519MLKEM768.
    let tcp = tokio::net::TcpStream::connect(&gw.address).await.unwrap();
    let tls = tokio_rustls::TlsConnector::from(tls::client_config(&gw.ca_pem, None).unwrap())
        .connect("localhost".try_into().unwrap(), tcp)
        .await
        .unwrap();
    assert_eq!(
        tls.get_ref()
            .1
            .negotiated_key_exchange_group()
            .unwrap()
            .name(),
        rustls::NamedGroup::X25519MLKEM768
    );
}

#[tokio::test]
async fn the_gateway_role_reaches_only_agent_tables() {
    let Some(pools) = pools().await else { return };
    ensure_root(&pools).await;
    let db = gateway_pool();
    let mut tx = begin_scoped(&db, &OrgScope::System).await.unwrap();
    for table in [
        "users",
        "organizations",
        "vault_items",
        "workflows",
        "api_tokens",
        "audit_events",
        "runner_ca",
        "agent_tunnel_shares",
    ] {
        let mut sp = sqlx::Connection::begin(&mut *tx).await.unwrap();
        let denied = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT 1 FROM {table} LIMIT 1"
        )))
        .execute(&mut *sp)
        .await;
        assert!(denied.is_err(), "the gateway role can read {table}");
        sp.rollback().await.unwrap();
    }
    // Of assets, only which site each is at (sc-288: site relay lists);
    // of shares, only whether a device is shared with an organization
    // below its own (ADR-151).
    for (query, allowed) in [
        (
            "SELECT huxley_tunnel_shared(gen_random_uuid(), gen_random_uuid())",
            true,
        ),
        (
            "SELECT huxley_org_within(gen_random_uuid(), gen_random_uuid())",
            false,
        ),
        ("SELECT id, org_id, site_id FROM assets LIMIT 1", true),
        ("SELECT name FROM assets LIMIT 1", false),
        ("SELECT notes FROM assets LIMIT 1", false),
    ] {
        let mut sp = sqlx::Connection::begin(&mut *tx).await.unwrap();
        let result = sqlx::query(query).execute(&mut *sp).await;
        assert_eq!(result.is_ok(), allowed, "{query}");
        sp.rollback().await.unwrap();
    }
    // It can't approve devices or edit tokens beyond counting uses.
    let mut sp = sqlx::Connection::begin(&mut *tx).await.unwrap();
    let approve = sqlx::query("UPDATE agent_devices SET status = 'active'")
        .execute(&mut *sp)
        .await;
    assert!(approve.is_err(), "the gateway role can approve devices");
    sp.rollback().await.unwrap();
    let mut sp = sqlx::Connection::begin(&mut *tx).await.unwrap();
    let extend = sqlx::query("UPDATE agent_enrollment_tokens SET max_uses = 100000")
        .execute(&mut *sp)
        .await;
    assert!(extend.is_err());
    sp.rollback().await.unwrap();
}

#[tokio::test]
async fn the_gateway_process_serves_and_events_reach_the_audit_log() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let app_crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &app_crypto).await.unwrap();
    tx.commit().await.unwrap();
    let token = token(&pools, org, new_token(1, None, None)).await;

    // The whole process, as `huxley agent-gateway` runs it.
    let db = gateway_pool();
    let crypto = Crypto::new(db.clone(), huxley_crypto::testing::key_ring());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let stop = CancellationToken::new();
    tokio::spawn(huxley_agent_gateway::run::run(
        db.clone(),
        crypto.clone(),
        vec!["localhost".into()],
        None,
        listener,
        None,
        stop.clone(),
    ));
    let mut tx = begin_scoped(&db, &OrgScope::System).await.unwrap();
    let bundle = registry::cas(&mut tx, &crypto).await.unwrap().bundle_pem;
    tx.commit().await.unwrap();
    let mut anon = None;
    for _ in 0..50 {
        if let Ok(c) = client::connect(
            &address,
            "localhost",
            tls::client_config(&bundle, None).unwrap(),
        )
        .await
        {
            anon = Some(c);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let enrolled = anon
        .expect("the gateway came up")
        .enroll(enroll_request(
            &token,
            &csr,
            "ws-audit",
            &Uuid::now_v7().to_string(),
        ))
        .await
        .unwrap()
        .into_inner();
    stop.cancel();

    // The server's upkeep forwards the gateway's event to the audit log.
    loop {
        if huxley_agent_gateway::run::forward_events(&pools.app)
            .await
            .unwrap()
            == 0
        {
            break;
        }
    }
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE target_id = $1 ORDER BY id")
            .bind(enrolled.device_id.parse::<Uuid>().unwrap())
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    assert_eq!(actions, ["agent.device_enrolled"]);
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_device_events WHERE device_id = $1 AND forwarded_at IS NULL",
    )
    .bind(enrolled.device_id.parse::<Uuid>().unwrap())
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one device through offline, online and a relay list
async fn quiet_devices_are_announced_offline_once_and_online_again() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let secret = token(&pools, org, new_token(1, Some(1), None)).await;
    let (_, csr) = ca::device_key_and_csr().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let enrolled = registry::enroll(
        &mut tx,
        &registry::EnrollInput {
            token: secret,
            csr_pem: csr,
            kem_public: DeviceKemKey::generate()
                .unwrap()
                .public()
                .unwrap()
                .to_bytes(),
            hostname: "quiet-pc".into(),
            os: "linux".into(),
            hardware: [("board".to_owned(), Uuid::now_v7().to_string())].into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    let device = enrolled.device_id;
    // Active (auto-approved), last seen 20 minutes ago.
    sqlx::query(
        "UPDATE agent_devices SET last_seen_at = now() - interval '20 minutes' WHERE id = $1",
    )
    .bind(device)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let events = |kind: &'static str| {
        let pools = &pools;
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM events_outbox WHERE event_type = $1 AND subject_id = $2",
            )
            .bind(kind)
            .bind(device)
            .fetch_one(&pools.owner)
            .await
            .unwrap()
        }
    };
    for _ in 0..2 {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        registry::mark_offline(&mut tx).await.unwrap();
        tx.commit().await.unwrap();
    }
    assert_eq!(events("agent.device_offline").await, 1, "announced once");

    // It checks in (through the gateway's own role): back online.
    let db = gateway_pool();
    let mut tx = begin_scoped(&db, &OrgScope::Orgs(vec![org])).await.unwrap();
    registry::heartbeat(
        &mut tx,
        &registry::DeviceIdentity {
            id: device,
            org_id: org,
            provider_org_id: None,
            identity_key_hash: Vec::new(),
            cert_expires_at: None,
        },
        &registry::Heartbeat {
            agent_version: "0.0.0".into(),
            ceiling: "inventory".into(),
            suites: Vec::new(),
            hostname: "quiet-pc".into(),
            os_version: String::new(),
            relay: None,
            via_relay: String::new(),
            tunnels: None,
            discovery: None,
        },
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(events("agent.device_online").await, 1);
    let offline: Option<time::OffsetDateTime> =
        sqlx::query_scalar("SELECT offline_since FROM agent_devices WHERE id = $1")
            .bind(device)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert!(offline.is_none());

    // A relay list for its client comes back in the heartbeat answer
    // (sc-249), and goes away when removed.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let list = registry::set_relay_list(
        &mut tx,
        &ctx,
        org,
        &["10.0.0.5:8445".into(), "10.0.0.6:8445".into()],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(list.relays, ["10.0.0.5:8445", "10.0.0.6:8445"]);
    let identity = registry::DeviceIdentity {
        id: device,
        org_id: org,
        provider_org_id: None,
        identity_key_hash: Vec::new(),
        cert_expires_at: None,
    };
    let beat = registry::Heartbeat {
        agent_version: "0.0.0".into(),
        ceiling: "inventory".into(),
        hostname: "quiet-pc".into(),
        ..registry::Heartbeat::default()
    };
    let mut tx = begin_scoped(&db, &OrgScope::Orgs(vec![org])).await.unwrap();
    let outcome = registry::heartbeat(&mut tx, &identity, &beat, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(outcome.relays, ["10.0.0.5:8445", "10.0.0.6:8445"]);
    assert!(!outcome.relay_enabled);

    // A device at a site with its own list (sc-288), through its CRM
    // asset, gets that list instead; removing it brings the client's back.
    let site = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO crm_sites (id, org_id, name) VALUES ($1, $2, 'Plant 2')")
        .bind(site)
        .bind(org)
        .execute(&pools.owner)
        .await
        .unwrap();
    let asset = uuid::Uuid::now_v7();
    sqlx::query(
        "INSERT INTO assets (id, org_id, type_id, name, site_id) \
         SELECT $1, $2, id, 'quiet-pc', $3 FROM cmdb_asset_types ORDER BY position LIMIT 1",
    )
    .bind(asset)
    .bind(org)
    .bind(site)
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query("UPDATE agent_devices SET asset_id = $2 WHERE id = $1")
        .bind(device)
        .bind(asset)
        .execute(&pools.owner)
        .await
        .unwrap();
    let beat_relays = async || {
        let mut tx = begin_scoped(&db, &OrgScope::Orgs(vec![org])).await.unwrap();
        let outcome = registry::heartbeat(&mut tx, &identity, &beat, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        outcome.relays
    };
    assert_eq!(
        beat_relays().await,
        ["10.0.0.5:8445", "10.0.0.6:8445"],
        "no site list yet"
    );
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let site_list = registry::set_site_relay_list(&mut tx, &ctx, site, &["10.2.0.9:8445".into()])
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        (site_list.org_id, site_list.site_name.as_str()),
        (org, "Plant 2")
    );
    assert_eq!(beat_relays().await, ["10.2.0.9:8445"]);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let sites = registry::list_agent_sites(&mut tx).await.unwrap();
    assert_eq!(sites.len(), 1);
    assert_eq!((sites[0].site_id, sites[0].devices), (site, 1));
    registry::remove_site_relay_list(&mut tx, &ctx, site)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(beat_relays().await, ["10.0.0.5:8445", "10.0.0.6:8445"]);

    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::remove_relay_list(&mut tx, &ctx, org)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut tx = begin_scoped(&db, &OrgScope::Orgs(vec![org])).await.unwrap();
    let outcome = registry::heartbeat(&mut tx, &identity, &beat, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(outcome.relays, Vec::<String>::new());
}
