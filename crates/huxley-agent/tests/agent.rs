//! The agent end to end: a real gateway (as its own database role) and the
//! agent's core and network process, talking over a Unix socket, through
//! enrolment, approval, check-ins, renewal and revocation.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use huxley_agent::config::AgentConfig;
use huxley_agent::core::{self, Core};
use huxley_agent::ipc::{Request, Response};
use huxley_agent::net::{self, Timing};
use huxley_agent_gateway::registry::{self, NewToken};
use huxley_agent_gateway::{service, tls};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools};
use huxley_db::{OrgScope, begin_scoped};
use sqlx::Executor as _;
use sqlx::postgres::PgPoolOptions;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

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
        .unwrap()
}

/// Starts a gateway; returns its address and CA bundle.
async fn gateway(pools: &TestPools, stop: &CancellationToken) -> (String, String) {
    gateway_with_updates(pools, stop, None).await
}

/// A gateway serving the release repository in `updates`.
async fn gateway_with_updates(
    pools: &TestPools,
    stop: &CancellationToken,
    updates: Option<std::path::PathBuf>,
) -> (String, String) {
    let app_crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &app_crypto).await.unwrap();
    tx.commit().await.unwrap();
    let db = gateway_pool();
    let crypto = Crypto::new(db.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&db, &OrgScope::System).await.unwrap();
    let cas = registry::cas(&mut tx, &crypto).await.unwrap();
    tx.commit().await.unwrap();
    let material = tls::gateway_tls(&cas, &["localhost".to_owned()]).unwrap();
    let (config_tx, config) = tokio::sync::watch::channel(tls::server_config(&material).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(service::serve(
        service::Gateway::new(db, cas).with_updates(updates),
        listener,
        config,
        stop.clone(),
    ));
    // Keep the sender for the test's life: dropping it is harmless, but
    // this gateway never refreshes anyway.
    std::mem::forget(config_tx);
    (address, material.ca_bundle_pem)
}

async fn token(pools: &TestPools, org: Uuid) -> (Uuid, String) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let (view, secret) = registry::create_token(
        &mut tx,
        &RequestContext::system(Via::System),
        org,
        &NewToken {
            name: "agent e2e".into(),
            expires_in: time::Duration::hours(1),
            max_uses: 2,
            auto_approve_max: None,
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (view.id, secret)
}

fn config(dir: &Path, gateway: &str, ca_pem: &str, token: &str) -> AgentConfig {
    config_with_root(dir, gateway, ca_pem, token, None)
}

fn config_with_root(
    dir: &Path,
    gateway: &str,
    ca_pem: &str,
    token: &str,
    root: Option<&huxley_agent_crypto::PublicKey>,
) -> AgentConfig {
    config_full(dir, gateway, ca_pem, token, root, "inventory")
}

fn config_full(
    dir: &Path,
    gateway: &str,
    ca_pem: &str,
    token: &str,
    root: Option<&huxley_agent_crypto::PublicKey>,
    ceiling: &str,
) -> AgentConfig {
    let root = root.map_or(String::new(), |r| {
        format!("root_key = \"{}\"\n", r.to_text())
    });
    let text = format!(
        "gateway = \"{gateway}\"\nserver_name = \"localhost\"\nenrollment_token = \"{token}\"\n\
         ceiling = \"{ceiling}\"\n{root}state_dir = \"{}\"\nsocket = \"{}\"\nca_pem = \"\"\"\n{ca_pem}\"\"\"\n",
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
    );
    AgentConfig::parse(&text).unwrap()
}

fn fast(renew_before: Duration) -> Timing {
    Timing {
        poll: Duration::from_millis(150),
        heartbeat: Duration::from_millis(150),
        renew_before,
        backoff_min: Duration::from_millis(100),
        backoff_max: Duration::from_millis(500),
        inventory_check: Duration::from_millis(150),
        inventory_resend: Duration::from_secs(3600),
        policy_check: Duration::from_millis(150),
        update_check: Duration::from_millis(150),
    }
}

async fn wait_for<F, Fut, T>(what: &str, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    for _ in 0..200 {
        if let Some(v) = check().await {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

/// A device of its own, so test runs on one host don't look like clones.
fn test_device() -> core::FactSource {
    let id = Uuid::now_v7().to_string();
    Box::new(move || huxley_agent::facts::Facts {
        hostname: format!("test-{}", &id[24..]),
        os: "linux".into(),
        os_version: "Test Linux".into(),
        arch: "x86_64".into(),
        serial: String::new(),
        hardware: [("machine_id".to_owned(), id.clone())].into(),
    })
}

/// An inventory of its own, with a serial nobody else has.
fn test_inventory(serial: String) -> core::InventorySource {
    use huxley_agent_proto::inventory::{Hardware, Inventory, Os};
    Box::new(move |hostname| Inventory {
        version: 1,
        role: "server".into(),
        hostname: hostname.to_owned(),
        os: Os {
            family: "linux".into(),
            name: "Test Linux 1.0".into(),
            arch: "x86_64".into(),
            ..Os::default()
        },
        hardware: Hardware {
            serial: Some(serial.clone()),
            memory_bytes: Some(16 << 30),
            virtual_machine: Some(true),
            ..Hardware::default()
        },
        ..Inventory::default()
    })
}

async fn device_of(pools: &TestPools, token_id: Uuid) -> Option<(Uuid, String, Option<String>)> {
    sqlx::query_as(
        "SELECT id, status::text, cert_serial FROM agent_devices WHERE enrollment_token_id = $1",
    )
    .bind(token_id)
    .fetch_optional(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // one device's whole life, in order
async fn enrol_approve_check_in_renew_revoke() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let stop = CancellationToken::new();
    let (address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, org).await;
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), &address, &ca_pem, &secret);
    let socket = config.socket.clone();
    let state_dir = config.state_dir.clone();

    let serial = format!("SN-{}", &Uuid::now_v7().simple().to_string()[20..]);
    // A TPM endorsement key of its own, which reaches the gateway.
    let ek = Uuid::now_v7().as_bytes().repeat(4);
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(test_device())
            .with_endorsement_key({
                let ek = ek.clone();
                Box::new(move || Some(ek.clone()))
            })
            .with_inventory(test_inventory(serial.clone())),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    let net_stop = stop.child_token();
    tokio::spawn(net::run(
        socket.clone(),
        fast(Duration::ZERO),
        net_stop.clone(),
    ));

    // It enrols and waits for approval.
    let (device, status, _) =
        wait_for("enrolment", || async { device_of(&pools, token_id).await }).await;
    assert_eq!(status, "pending");
    let ek_hash: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT tpm_ek_hash FROM agent_devices WHERE id = $1")
            .bind(device)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(
        ek_hash.as_deref(),
        Some(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &ek).as_ref())
    );

    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &RequestContext::system(Via::System), device)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // It picks up its certificate, which the core checked, and checks in.
    let first_serial = wait_for("the certificate", || async {
        let (_, _, serial) = device_of(&pools, token_id).await?;
        serial
    })
    .await;
    // The core checked and stored it...
    wait_for("the core to store the certificate", || async {
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).ok()?).ok()?;
        (state["status"] == "active").then_some(())
    })
    .await;
    // ...and the device checks in with it (after the time issuing it set).
    let last_seen = || async {
        sqlx::query_scalar::<_, Option<time::OffsetDateTime>>(
            "SELECT last_seen_at FROM agent_devices WHERE id = $1",
        )
        .bind(device)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
    };
    let issued_at = last_seen().await;
    wait_for("a heartbeat", || async {
        (last_seen().await > issued_at).then_some(())
    })
    .await;
    let state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).unwrap()).unwrap();
    assert_eq!(state["status"], "active");
    assert_eq!(state["deviceId"], serde_json::Value::Null); // snake_case on disk
    assert_eq!(state["device_id"], device.to_string());
    assert_eq!(state["org_id"], org.to_string());
    assert_eq!(state["poll_secret"], serde_json::Value::Null);

    // Its inventory reaches the gateway, and the server makes it an asset.
    wait_for("the inventory", || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_inventory WHERE device_id = $1")
            .bind(device)
            .fetch_one(&pools.owner)
            .await
            .ok()
            .filter(|n| *n == 1)
    })
    .await;
    // What the Agent inventory pack's workflow does on agent.inventory_changed.
    let sync = |pools: &TestPools| {
        let app = pools.app.clone();
        async move {
            let mut tx = begin_scoped(&app, &OrgScope::System).await.unwrap();
            let synced = huxley_agent_gateway::cmdb_sync::sync_device(
                &mut tx,
                &RequestContext::system(Via::System),
                device,
                &huxley_agent_gateway::cmdb_sync::SyncOptions::default(),
            )
            .await
            .unwrap()
            .unwrap();
            tx.commit().await.unwrap();
            synced.outcome
        }
    };
    assert_eq!(sync(&pools).await, "created");
    let (asset, name, sn, external, os, memory): (
        Uuid,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<serde_json::Value>,
    ) = sqlx::query_as(
        "SELECT a.id, a.name, a.serial_number, a.external_ids ->> 'huxley_agent', \
                a.attributes ->> 'os', a.attributes -> 'memory_gb' \
           FROM agent_devices d JOIN assets a ON a.id = d.asset_id WHERE d.id = $1",
    )
    .bind(device)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(external.as_deref(), Some(device.to_string().as_str()));
    assert_eq!(sn.as_deref(), Some(serial.as_str()));
    assert!(name.starts_with("test-"));
    assert_eq!(os.as_deref(), Some("Test Linux 1.0"));
    assert_eq!(memory, Some(serde_json::json!(16)));
    // Nothing changed: the next sync leaves it alone.
    assert_eq!(sync(&pools).await, "unchanged");
    let kind: String = sqlx::query_scalar(
        "SELECT t.key FROM assets a JOIN cmdb_asset_types t ON t.id = a.type_id WHERE a.id = $1",
    )
    .bind(asset)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(kind, "server");

    // Renewal: a network process told to renew early gets a new serial,
    // for the same key.
    net_stop.cancel();
    let renew_stop = stop.child_token();
    tokio::spawn(net::run(
        socket.clone(),
        fast(Duration::from_hours(720)),
        renew_stop.clone(),
    ));
    wait_for("a renewed certificate", || async {
        let (_, _, serial) = device_of(&pools, token_id).await?;
        serial.filter(|s| *s != first_serial)
    })
    .await;
    renew_stop.cancel();

    // Revoked: the next check-in is refused and the core records it.
    let net_stop = stop.child_token();
    tokio::spawn(net::run(
        socket.clone(),
        fast(Duration::ZERO),
        net_stop.clone(),
    ));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::revoke_device(
        &mut tx,
        &RequestContext::system(Via::System),
        device,
        Some("test"),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // The core appends to the audit log, then saves state.json (sc-411), so
    // the state's status means the line is there; check both anyway.
    wait_for("the core to record the refusal", || async {
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).ok()?).ok()?;
        let log = std::fs::read_to_string(state_dir.join("audit.log")).ok()?;
        (state["status"] == "rejected" && log.contains("\"to\":\"rejected\"")).then_some(())
    })
    .await;
    net_stop.cancel();

    // Everything is in the local audit log, and its chain holds.
    let log = std::fs::read_to_string(state_dir.join("audit.log")).unwrap();
    for kind in [
        "core.started",
        "enrolment.sent",
        "certificate.stored",
        "status.changed",
    ] {
        assert!(
            log.contains(&format!("\"kind\":\"{kind}\"")),
            "{kind} in the log"
        );
    }
    assert!(huxley_agent::audit::verify(&state_dir.join("audit.log")).unwrap() >= 5);
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(clippy::too_many_lines)] // each forged input in turn
async fn the_core_refuses_what_the_network_process_cannot_prove() {
    let Some(pools) = pools().await else { return };
    let org = ensure_root(&pools).await;
    let stop = CancellationToken::new();
    let (address, ca_pem) = gateway(&pools, &stop).await;
    let (_, secret) = token(&pools, org).await;
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), &address, &ca_pem, &secret))
        .unwrap()
        .with_facts(test_device());
    let device = Uuid::now_v7();
    assert!(matches!(
        core.handle(Request::Enrolled {
            device_id: device,
            poll_secret: "hxap_x".into(),
            status: "pending".into(),
        })
        .await,
        Response::Ok
    ));

    // A certificate from the real CA, but for another key: refused.
    let app_crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let cas = registry::cas(&mut tx, &app_crypto).await.unwrap();
    tx.commit().await.unwrap();
    let (_, other_csr) = huxley_agent_gateway::ca::device_key_and_csr().unwrap();
    let foreign = cas
        .issuer
        .issue_device(
            huxley_agent_gateway::ca::parse_csr(&other_csr).unwrap(),
            org,
            device,
        )
        .unwrap();
    let refused = core
        .handle(Request::Certificate {
            cert_pem: foreign.cert_pem,
            ca_pem: String::new(),
            org_id: None,
        })
        .await;
    assert!(
        matches!(&refused, Response::Error { message } if message.contains("identity key")),
        "{refused:?}"
    );

    // The core's own key, but a certificate naming another device: refused.
    let key_pem = std::fs::read_to_string(dir.path().join("state/identity.key")).unwrap();
    let csr = huxley_agent_gateway::ca::csr_for_key(&key_pem).unwrap();
    let wrong = cas
        .issuer
        .issue_device(
            huxley_agent_gateway::ca::parse_csr(&csr).unwrap(),
            org,
            Uuid::now_v7(),
        )
        .unwrap();
    let refused = core
        .handle(Request::Certificate {
            cert_pem: wrong.cert_pem,
            ca_pem: String::new(),
            org_id: None,
        })
        .await;
    assert!(
        matches!(&refused, Response::Error { message } if message.contains("another device")),
        "{refused:?}"
    );

    // A certificate from a CA the device never pinned: refused, even when
    // the network process offers that CA as the new bundle.
    let fake_key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::default();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let fake = params.self_signed(&fake_key).unwrap();
    let refused = core
        .handle(Request::Certificate {
            cert_pem: fake.pem(),
            ca_pem: fake.pem(),
            org_id: None,
        })
        .await;
    assert!(
        matches!(&refused, Response::Error { message } if message.contains("trusted CA")),
        "{refused:?}"
    );

    // The right certificate is accepted.
    let right = cas
        .issuer
        .issue_device(
            huxley_agent_gateway::ca::parse_csr(&csr).unwrap(),
            org,
            device,
        )
        .unwrap();
    let accepted = core
        .handle(Request::Certificate {
            cert_pem: right.cert_pem,
            ca_pem: String::new(),
            org_id: Some(org),
        })
        .await;
    assert!(matches!(accepted, Response::Ok), "{accepted:?}");

    // It won't enrol twice, and signs nothing but a CertificateVerify.
    assert!(matches!(
        core.handle(Request::EnrollRequest).await,
        Response::Error { .. }
    ));
    assert!(matches!(
        core.handle(Request::Sign {
            message: "aGVsbG8".into()
        })
        .await,
        Response::Error { .. }
    ));

    let log = std::fs::read_to_string(dir.path().join("state/audit.log")).unwrap();
    assert!(log.contains("certificate.refused"));
    assert!(log.contains("signature.refused"));
    assert!(log.contains("certificate.stored"));
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // the policy's whole path, in order
async fn the_agent_takes_policy_only_from_its_pinned_root() {
    use huxley_agent_crypto::{SignatureSuite, SigningKey};
    let Some(pools) = pools().await else { return };
    let root_org = ensure_root(&pools).await;
    // A provider of its own, so its root and policies don't meet other tests'.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root_org,
        huxley_orgs::OrgKind::Provider,
        &huxley_db::testing::unique("Policy MSP"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    let stop = CancellationToken::new();
    let (address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, provider).await;

    // The MSP's root: registered on the server, pinned in the device's config.
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_agent_gateway::policy::register_root(
        &mut tx,
        &ctx,
        provider,
        &root.public().to_text(),
        "offline",
    )
    .await
    .unwrap();
    let draft = huxley_agent_gateway::policy::draft(
        &mut tx,
        provider,
        "huxley.example.com",
        vec!["https://huxley.example.com".into()],
        None,
    )
    .await
    .unwrap();
    huxley_agent_gateway::policy::upload_policy(
        &mut tx,
        &ctx,
        provider,
        &draft.sign(&[&root]).unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let config = config_with_root(dir.path(), &address, &ca_pem, &secret, Some(&root.public()));
    let socket = config.socket.clone();
    let state_dir = config.state_dir.clone();
    let core = Arc::new(Core::open(config).unwrap().with_facts(test_device()));
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    tokio::spawn(net::run(
        socket.clone(),
        fast(Duration::ZERO),
        stop.child_token(),
    ));
    let (device, _, _) =
        wait_for("enrolment", || async { device_of(&pools, token_id).await }).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &ctx, device)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let policy_version = |dir: std::path::PathBuf| async move {
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("state.json")).ok()?).ok()?;
        state["policy_version"].as_u64()
    };
    // Version 1 arrives through the gateway and the core keeps it.
    wait_for("policy 1", || async {
        policy_version(state_dir.clone()).await.filter(|v| *v == 1)
    })
    .await;

    // A new version reaches it too.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let next =
        huxley_agent_gateway::policy::draft(&mut tx, provider, "huxley.example.com", vec![], None)
            .await
            .unwrap();
    assert_eq!(next.version, 2);
    huxley_agent_gateway::policy::upload_policy(
        &mut tx,
        &ctx,
        provider,
        &next.sign(&[&root]).unwrap(),
    )
    .await
    .unwrap();
    // The server refuses a replay of version 1.
    let replay = huxley_agent_gateway::policy::upload_policy(
        &mut tx,
        &ctx,
        provider,
        &draft.sign(&[&root]).unwrap(),
    )
    .await;
    assert!(replay.is_err());
    tx.commit().await.unwrap();
    wait_for("policy 2", || async {
        policy_version(state_dir.clone()).await.filter(|v| *v == 2)
    })
    .await;

    // Straight to the core: a policy from another root, or an old version,
    // is refused (a compromised server or gateway can't make one).
    let other = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let mut forged = next.clone();
    forged.version = 99;
    forged.root = other.public();
    let refused = core
        .handle(Request::Policy {
            signed_json: serde_json::to_string(&forged.sign(&[&other]).unwrap()).unwrap(),
        })
        .await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    let refused = core
        .handle(Request::Policy {
            signed_json: serde_json::to_string(&draft.sign(&[&root]).unwrap()).unwrap(),
        })
        .await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    let log = std::fs::read_to_string(state_dir.join("audit.log")).unwrap();
    assert!(log.contains("policy.accepted"));
    assert!(log.contains("policy.refused"));
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // one task, from approval to the device's verdict
async fn a_dispatched_task_reaches_the_core_which_checks_it() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, ApproverPqKey, Check, digest};
    use huxley_agent_crypto::webauthn::testing::{SoftPasskey, UP_UV};
    use huxley_agent_crypto::wrap::{self, Purpose};
    use huxley_agent_crypto::{SignatureSuite, SigningKey};
    use huxley_agent_gateway::{approvals, dispatch, policy};
    const RP: &str = "huxley.example.com";
    const ORIGIN: &str = "https://huxley.example.com";
    const SOURCE: &str = "import os, json\nprint('ran', os.environ['HUXLEY_TASK_ID'], json.load(open(os.environ['HUXLEY_PARAMETERS'])))";
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let check = Check {
        rp_id: RP,
        origins: &[ORIGIN],
        user_verification: true,
        require_post_quantum: true,
    };
    let Some(pools) = pools().await else { return };
    let root_org = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root_org,
        huxley_orgs::OrgKind::Provider,
        &huxley_db::testing::unique("Task MSP"),
    )
    .await
    .unwrap()
    .id;
    let approver_user = huxley_auth::create_user(
        &mut tx,
        &ctx,
        &format!("{}@example.com", Uuid::now_v7().simple()),
        "Approver",
        "correct horse battery staple 1",
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    // An approver, enrolled with a passkey and an ML-DSA-87 key.
    let passkey = SoftPasskey::new();
    let (pq, seed) = ApproverPqKey::generate().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let nonce = approvals::begin_enrolment(&mut tx, provider, approvals::Who::User(approver_user))
        .await
        .unwrap();
    let statement = serde_json::to_vec(&serde_json::json!({
        "kind": "approver-enrolment", "orgId": provider, "userId": approver_user,
        "nonce": nonce, "mlDsa87": pq.public(),
    }))
    .unwrap();
    let credential = passkey.credential();
    let enrolment = Approval {
        statement: b64(&statement),
        assertion: passkey.assert(RP, ORIGIN, &digest(&statement), UP_UV),
        ml_dsa_87: Some(pq.sign(&statement).unwrap()),
    };
    approvals::finish_enrolment(
        &mut tx,
        &ctx,
        approvals::Enrolment {
            org_id: provider,
            who: approvals::Who::User(approver_user),
            name: "Approver",
            passkey: credential.clone(),
            approval: &enrolment,
            wrapped_seed: wrap::wrap(
                &[1; 32],
                Purpose::ApproverKey,
                &credential.credential_id,
                &seed[..],
            )
            .unwrap(),
        },
        &check,
    )
    .await
    .unwrap();

    // A script in the provider, approved.
    let script = Uuid::now_v7();
    sqlx::query("INSERT INTO scripts (id, org_id, key, name, language, draft_source, draft_parameters, current_version) VALUES ($1, $2, $3, 'Uptime', 'python', '', '{}', 1)")
        .bind(script).bind(provider).bind(format!("uptime-{}", &script.simple().to_string()[..8]))
        .execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO script_versions (script_id, version, org_id, source, parameters) VALUES ($1, 1, $2, $3, '{\"type\":\"object\"}')")
        .bind(script).bind(provider).bind(SOURCE).execute(&mut *tx).await.unwrap();
    let target = approvals::script_version(&mut tx, script, 1).await.unwrap();
    let approval = Approval {
        statement: b64(&target.bytes),
        assertion: passkey.assert(RP, ORIGIN, &digest(&target.bytes), UP_UV),
        ml_dsa_87: Some(pq.sign(&target.bytes).unwrap()),
    };
    approvals::approve_script(
        &mut tx,
        &ctx,
        script,
        1,
        approvals::Who::User(approver_user),
        &approval,
        &check,
    )
    .await
    .unwrap();

    // The root signs a policy listing the dispatch key and the approver.
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    policy::register_root(&mut tx, &ctx, provider, &root.public().to_text(), "offline")
        .await
        .unwrap();
    dispatch::ensure_key(&mut tx, &crypto, &ctx, provider)
        .await
        .unwrap();
    let draft = policy::draft(&mut tx, provider, RP, vec![ORIGIN.into()], None)
        .await
        .unwrap();
    assert_eq!((draft.dispatch_keys.len(), draft.approvers.len()), (1, 1));
    policy::upload_policy(&mut tx, &ctx, provider, &draft.sign(&[&root]).unwrap())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // A device installed to allow scripts, enrolled and approved.
    let stop = CancellationToken::new();
    let (address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, provider).await;
    let dir = tempfile::tempdir().unwrap();
    let config = config_full(
        dir.path(),
        &address,
        &ca_pem,
        &secret,
        Some(&root.public()),
        "scripts",
    );
    let socket = config.socket.clone();
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(test_device())
            .with_inventory(test_inventory(Uuid::now_v7().to_string())),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    // The exec process, on the core's root-only exec socket.
    let exec_listener = huxley_agent::transport::bind_exec(&core.exec_socket()).unwrap();
    tokio::spawn(core::serve_exec(core.clone(), exec_listener, stop.clone()));
    let work = tempfile::tempdir().unwrap();
    tokio::spawn(huxley_agent::exec::run(
        core.exec_socket(),
        work.path().to_path_buf(),
        stop.child_token(),
    ));
    tokio::spawn(net::run(
        socket.clone(),
        fast(Duration::ZERO),
        stop.child_token(),
    ));
    let (device, _, _) =
        wait_for("enrolment", || async { device_of(&pools, token_id).await }).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &ctx, device)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // Checked in with its policy and its ceiling.
    wait_for("check-in with the scripts ceiling", || async {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let ceiling: Option<String> =
            sqlx::query_scalar("SELECT ceiling FROM agent_devices WHERE id = $1")
                .bind(device)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        tx.commit().await.unwrap();
        ceiling.filter(|c| c == "scripts")
    })
    .await;
    let task_status = |id: Uuid| {
        let pools = &pools;
        async move {
            let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
            let row: (String, Option<String>, Option<String>, Option<i32>) = sqlx::query_as(
                "SELECT status, reason, stdout, exit_code FROM agent_tasks WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
            row
        }
    };
    // A task stops moving once it's rejected, succeeded, failed or timed out.
    let finished = |id: Uuid| {
        let task_status = &task_status;
        async move {
            Some(task_status(id).await).filter(|(s, ..)| {
                !matches!(s.as_str(), "queued" | "delivered" | "accepted" | "running")
            })
        }
    };
    // Dispatches the script to the device. `tamper` alters the signed task
    // in the same transaction, before the device can see it: once it's
    // committed, the device may fetch the task at its next check-in.
    let run = |pools: &TestPools, tamper: bool| {
        let (pools, crypto, ctx) = (pools.app.clone(), crypto.clone(), ctx.clone());
        async move {
            let mut tx = begin_scoped(&pools, &OrgScope::System).await.unwrap();
            let tasks = dispatch::create_tasks(
                &mut tx,
                &crypto,
                &ctx,
                &dispatch::NewTasks {
                    script_id: script,
                    version: None,
                    device_ids: vec![device],
                    parameters: serde_json::json!({}),
                    timeout_secs: None,
                    expires_in_minutes: None,
                    secrets: std::collections::BTreeMap::new(),
                    confirmation: None,
                },
                None,
                false,
            )
            .await
            .unwrap();
            if tamper {
                sqlx::query("UPDATE agent_tasks SET task = jsonb_set(task, '{source}', '\"Remove-Item C:\\\\ -Recurse\"') WHERE id = $1")
                    .bind(tasks[0].id).execute(&mut *tx).await.unwrap();
            }
            tx.commit().await.unwrap();
            tasks[0].id
        }
    };

    // A task the core accepts, and the exec process runs: its output and
    // exit code come back through the core, the network process and the
    // gateway.
    let accepted = run(&pools, false).await;
    let (status, reason, stdout, exit_code) =
        wait_for("the task to finish", || finished(accepted)).await;
    assert_eq!(status, "succeeded", "{reason:?}");
    assert_eq!(exit_code, Some(0));
    assert!(
        stdout
            .unwrap_or_default()
            .contains(&format!("ran {accepted}"))
    );

    // A task altered after it was signed (as a compromised server or queue
    // might): the core refuses it, and says why.
    let tampered = run(&pools, true).await;
    let (status, reason, ..) =
        wait_for("the core to answer the altered task", || finished(tampered)).await;
    assert_eq!(status, "rejected", "the core refuses the altered task");
    assert!(
        reason.unwrap_or_default().contains("source"),
        "the reason names the source"
    );
    stop.cancel();
}

/// A release repository (TUF) with one release for `platform`; returns
/// the pinned root's JSON, the release's name and its bytes.
fn release_repo(
    dir: &Path,
    version: &str,
    platform: &str,
    file_name: &str,
) -> (String, String, Vec<u8>) {
    use huxley_agent_crypto::{SignatureSuite, SigningKey};
    use huxley_agent_proto::update::sign;
    use huxley_agent_release::{OnlineKeys, Repo, keygen, load_key};
    let repo = Repo::new(dir.join("repo"));
    let key = |r: &str| dir.join(format!("{r}.key"));
    let online: Vec<_> = ["timestamp", "snapshot", "targets"]
        .iter()
        .map(|r| (*r, keygen(&key(r)).unwrap()))
        .collect();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let draft = repo.root_draft(&[root.public()], 1, &online, 365).unwrap();
    let signed_root = sign::root(&draft, &[&root]);
    repo.root_add(&signed_root).unwrap();
    // Three pieces' worth (the gateway sends 512 KiB at a time).
    let body: Vec<u8> = (0..1_300_000u32).map(|i| (i % 253) as u8).collect();
    let file = dir.join(file_name);
    std::fs::write(&file, &body).unwrap();
    let keys = OnlineKeys {
        timestamp: load_key(&key("timestamp")).unwrap(),
        snapshot: load_key(&key("snapshot")).unwrap(),
        targets: load_key(&key("targets")).unwrap(),
    };
    let name = repo.add(&file, version, platform, &keys).unwrap();
    (serde_json::to_string(&signed_root).unwrap(), name, body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // an update's whole path, then the refusals
async fn an_update_is_verified_by_the_core_and_handed_to_the_installer() {
    use base64::Engine as _;
    use huxley_agent::ipc::{ExecRequest, ExecResponse};
    const PLATFORM: &str = "linux-x86_64-deb";
    let Some(pools) = pools().await else { return };
    let root_org = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root_org,
        huxley_orgs::OrgKind::Provider,
        &huxley_db::testing::unique("Update MSP"),
    )
    .await
    .unwrap()
    .id;
    // Every device of this provider is a canary: it moves at once.
    huxley_agent_gateway::updates::set_settings(
        &mut tx,
        provider,
        &huxley_agent_gateway::updates::Settings {
            canary_percent: 100,
            ..huxley_agent_gateway::updates::Settings::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let dir = tempfile::tempdir().unwrap();
    let version = "99.0.0";
    let file_name = "huxley-agent_99.0.0_amd64.deb";
    let (pinned, name, body) = release_repo(dir.path(), version, PLATFORM, file_name);
    let stop = CancellationToken::new();
    let (address, ca_pem) =
        gateway_with_updates(&pools, &stop, Some(dir.path().join("repo"))).await;
    let (token_id, secret) = token(&pools, provider).await;

    // The device: its update root pinned at install, next to the config.
    let agent_dir = dir.path().join("agent");
    let mut config = config(&agent_dir, &address, &ca_pem, &secret);
    std::fs::create_dir_all(&agent_dir).unwrap();
    config.update_root = agent_dir.join("update-root.json");
    std::fs::write(&config.update_root, &pinned).unwrap();
    let socket = config.socket.clone();
    let state_dir = config.state_dir.clone();
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(test_device())
            .with_inventory(test_inventory(format!("UPD-{}", Uuid::now_v7().simple())))
            .with_platform(PLATFORM),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    tokio::spawn(net::run(
        socket.clone(),
        fast(Duration::ZERO),
        stop.child_token(),
    ));
    let (device, _, _) =
        wait_for("enrolment", || async { device_of(&pools, token_id).await }).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &ctx, device)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // The network process fetches the metadata and the file; the core
    // checks both and queues the install.
    let pending = wait_for("the verified release", || async {
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).ok()?).ok()?;
        let p = state.get("pending_install")?;
        (!p.is_null()).then(|| p.clone())
    })
    .await;
    assert_eq!(pending["version"], version);
    assert_eq!(pending["format"], "deb");
    let path = std::path::PathBuf::from(pending["path"].as_str().unwrap());
    assert_eq!(path.file_name().unwrap().to_str().unwrap(), name);
    assert_eq!(std::fs::read(&path).unwrap(), body, "exactly the release");

    // The exec process is handed it before any run.
    match core.handle_exec(ExecRequest::NextRun).await {
        ExecResponse::Install {
            path: p,
            format,
            version: v,
        } => {
            assert_eq!(p, path);
            assert_eq!(format, "deb");
            assert_eq!(v, version);
        }
        other => panic!("expected an install, got {other:?}"),
    }
    let ok = core
        .handle_exec(ExecRequest::Installing {
            version: version.into(),
            error: None,
        })
        .await;
    assert!(matches!(ok, ExecResponse::Ok), "{ok:?}");
    stop.cancel();

    // Straight to the core: what a compromised network process or gateway
    // might try.
    let repo = huxley_agent_gateway::updates::Repository::new(dir.path().join("repo"));
    // Root 1 is held already: only the online metadata comes now.
    let metadata = repo.metadata(1).unwrap();
    let as_json = |b: &Vec<u8>| String::from_utf8(b.clone()).unwrap();
    let offer = |target: &str| Request::UpdateMetadata {
        roots: metadata.roots.iter().map(as_json).collect(),
        timestamp: as_json(&metadata.timestamp),
        snapshot: as_json(&metadata.snapshot),
        targets: as_json(&metadata.targets_json),
        target: target.into(),
    };
    // A file whose bytes aren't the release's is refused, and not queued.
    let fetch = core.handle(offer(&name)).await;
    assert!(
        matches!(&fetch, Response::UpdateFetch { offset: 0, .. }),
        "{fetch:?}"
    );
    let mut tampered = body.clone();
    tampered[1000] ^= 1;
    let mut offset = 0u64;
    let mut last = Response::Ok;
    for piece in tampered.chunks(512 * 1024) {
        last = core
            .handle(Request::UpdateChunk {
                target: name.clone(),
                offset,
                data: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(piece),
            })
            .await;
        offset += piece.len() as u64;
    }
    assert!(matches!(last, Response::Error { .. }), "{last:?}");
    let state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).unwrap()).unwrap();
    assert!(state["pending_install"].is_null());
    // A name the signed targets don't list is not fetched.
    let unknown = core.handle(offer("huxley-agent_100.0.0_amd64.deb")).await;
    assert!(matches!(unknown, Response::Ok), "{unknown:?}");
    // Metadata signed by keys the pinned root doesn't name is refused, and
    // so is another repository's root.
    let other_dir = tempfile::tempdir().unwrap();
    let (_, other_name, _) = release_repo(other_dir.path(), "100.0.0", PLATFORM, file_name);
    let other_repo = huxley_agent_gateway::updates::Repository::new(other_dir.path().join("repo"));
    let other = other_repo.metadata(1).unwrap();
    let forged_root = other_repo.metadata(0).unwrap().roots;
    let refused = core
        .handle(Request::UpdateMetadata {
            roots: forged_root.iter().map(as_json).collect(),
            timestamp: as_json(&other.timestamp),
            snapshot: as_json(&other.snapshot),
            targets: as_json(&other.targets_json),
            target: other_name.clone(),
        })
        .await;
    assert!(matches!(refused, Response::Error { .. }), "{refused:?}");
    let forged = core
        .handle(Request::UpdateMetadata {
            roots: other.roots.iter().map(as_json).collect(),
            timestamp: as_json(&other.timestamp),
            snapshot: as_json(&other.snapshot),
            targets: as_json(&other.targets_json),
            target: other_name,
        })
        .await;
    assert!(matches!(forged, Response::Error { .. }), "{forged:?}");
    let log = std::fs::read_to_string(state_dir.join("audit.log")).unwrap();
    for kind in [
        "update.verified",
        "update.installing",
        "update.install_started",
        "update.refused",
    ] {
        assert!(log.contains(kind), "{kind} not in the local log");
    }
}

#[tokio::test]
async fn a_device_ignores_releases_for_other_platforms_and_older_versions() {
    let ca_pem = huxley_agent_gateway::ca::create().unwrap().cert_pem;
    let dir = tempfile::tempdir().unwrap();
    for (version, platform, file_name, why) in [
        (
            "99.0.0",
            "linux-x86_64-rpm",
            "huxley-agent-99.0.0.rpm",
            "another platform",
        ),
        (
            "0.0.1",
            "linux-x86_64-deb",
            "huxley-agent_0.0.1_amd64.deb",
            "older",
        ),
    ] {
        let case = dir.path().join(why.replace(' ', "-"));
        std::fs::create_dir_all(&case).unwrap();
        let (pinned, name, _) = release_repo(&case, version, platform, file_name);
        let mut config = config(&case.join("agent"), "localhost:1", &ca_pem, "hxae_x");
        std::fs::create_dir_all(case.join("agent")).unwrap();
        config.update_root = case.join("agent/update-root.json");
        std::fs::write(&config.update_root, &pinned).unwrap();
        let core = Core::open(config)
            .unwrap()
            .with_platform("linux-x86_64-deb");
        let check = core.handle(Request::UpdateCheck).await;
        assert!(
            matches!(
                &check,
                Response::UpdateCheck {
                    enabled: true,
                    root_version: 1,
                    ..
                }
            ),
            "{check:?}"
        );
        let m = huxley_agent_gateway::updates::Repository::new(case.join("repo"))
            .metadata(1)
            .unwrap();
        let as_json = |b: &Vec<u8>| String::from_utf8(b.clone()).unwrap();
        let answer = core
            .handle(Request::UpdateMetadata {
                roots: m.roots.iter().map(as_json).collect(),
                timestamp: as_json(&m.timestamp),
                snapshot: as_json(&m.snapshot),
                targets: as_json(&m.targets_json),
                target: name,
            })
            .await;
        // The metadata is fine; the release just isn't for this device.
        assert!(matches!(answer, Response::Ok), "{why}: {answer:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // one ad-hoc run, from writing it to its output
async fn an_adhoc_run_is_approved_with_a_passkey_and_runs() {
    use base64::Engine as _;
    use huxley_agent_crypto::approval::{Approval, ApproverPqKey, Check, digest};
    use huxley_agent_crypto::webauthn::testing::{SoftPasskey, UP_UV};
    use huxley_agent_crypto::wrap::{self, Purpose};
    use huxley_agent_crypto::{SignatureSuite, SigningKey};
    use huxley_agent_gateway::{adhoc, approvals, dispatch, policy};
    const RP: &str = "huxley.example.com";
    const ORIGIN: &str = "https://huxley.example.com";
    const SOURCE: &str =
        "import os, json\nprint('adhoc', json.load(open(os.environ['HUXLEY_PARAMETERS']))['who'])";
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let unb64 = |s: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(s)
            .unwrap()
    };
    let check = Check {
        rp_id: RP,
        origins: &[ORIGIN],
        user_verification: true,
        require_post_quantum: true,
    };
    let Some(pools) = pools().await else { return };
    let root_org = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root_org,
        huxley_orgs::OrgKind::Provider,
        &huxley_db::testing::unique("Ad-hoc MSP"),
    )
    .await
    .unwrap()
    .id;
    let approver_user = huxley_auth::create_user(
        &mut tx,
        &ctx,
        &format!("{}@example.com", Uuid::now_v7().simple()),
        "Approver",
        "correct horse battery staple 1",
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    // An approver, enrolled with a passkey and an ML-DSA-87 key.
    let passkey = SoftPasskey::new();
    let (pq, seed) = ApproverPqKey::generate().unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let nonce = approvals::begin_enrolment(&mut tx, provider, approvals::Who::User(approver_user))
        .await
        .unwrap();
    let statement = serde_json::to_vec(&serde_json::json!({
        "kind": "approver-enrolment", "orgId": provider, "userId": approver_user,
        "nonce": nonce, "mlDsa87": pq.public(),
    }))
    .unwrap();
    let credential = passkey.credential();
    approvals::finish_enrolment(
        &mut tx,
        &ctx,
        approvals::Enrolment {
            org_id: provider,
            who: approvals::Who::User(approver_user),
            name: "Approver",
            passkey: credential.clone(),
            approval: &Approval {
                statement: b64(&statement),
                assertion: passkey.assert(RP, ORIGIN, &digest(&statement), UP_UV),
                ml_dsa_87: Some(pq.sign(&statement).unwrap()),
            },
            wrapped_seed: wrap::wrap(
                &[1; 32],
                Purpose::ApproverKey,
                &credential.credential_id,
                &seed[..],
            )
            .unwrap(),
        },
        &check,
    )
    .await
    .unwrap();

    // Ad-hoc scripts on, and the root signs a policy that says so.
    adhoc::set_rules(
        &mut tx,
        &ctx,
        provider,
        adhoc::PolicyRules {
            adhoc_enabled: true,
            ..adhoc::PolicyRules::default()
        },
    )
    .await
    .unwrap();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    policy::register_root(&mut tx, &ctx, provider, &root.public().to_text(), "offline")
        .await
        .unwrap();
    dispatch::ensure_key(&mut tx, &crypto, &ctx, provider)
        .await
        .unwrap();
    let draft = policy::draft(&mut tx, provider, RP, vec![ORIGIN.into()], None)
        .await
        .unwrap();
    assert!(draft.adhoc.enabled, "the draft carries the rule");
    policy::upload_policy(&mut tx, &ctx, provider, &draft.sign(&[&root]).unwrap())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // A device installed to allow ad-hoc scripts, enrolled and approved.
    let stop = CancellationToken::new();
    let (address, ca_pem) = gateway(&pools, &stop).await;
    let (token_id, secret) = token(&pools, provider).await;
    let dir = tempfile::tempdir().unwrap();
    let config = config_full(
        dir.path(),
        &address,
        &ca_pem,
        &secret,
        Some(&root.public()),
        "scripts+adhoc",
    );
    let socket = config.socket.clone();
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(test_device())
            .with_inventory(test_inventory(Uuid::now_v7().to_string())),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    let exec_listener = huxley_agent::transport::bind_exec(&core.exec_socket()).unwrap();
    tokio::spawn(core::serve_exec(core.clone(), exec_listener, stop.clone()));
    let work = tempfile::tempdir().unwrap();
    tokio::spawn(huxley_agent::exec::run(
        core.exec_socket(),
        work.path().to_path_buf(),
        stop.child_token(),
    ));
    tokio::spawn(net::run(
        socket.clone(),
        fast(Duration::ZERO),
        stop.child_token(),
    ));
    let (device, _, _) =
        wait_for("enrolment", || async { device_of(&pools, token_id).await }).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &ctx, device)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    wait_for("check-in with the scripts+adhoc ceiling", || async {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let ceiling: Option<String> =
            sqlx::query_scalar("SELECT ceiling FROM agent_devices WHERE id = $1")
                .bind(device)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        tx.commit().await.unwrap();
        ceiling.filter(|c| c == "scripts+adhoc")
    })
    .await;

    // Someone writes a run; it waits for approval.
    let new_run = |title: &str| adhoc::NewAdHoc {
        org_id: provider,
        title: title.into(),
        language: "python".into(),
        source: SOURCE.into(),
        parameters: serde_json::json!({ "who": "the approver" }),
        device_ids: vec![device],
        timeout_secs: None,
        expires_in_minutes: None,
        secrets: None,
    };
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let run = adhoc::create(&mut tx, &ctx, &new_run("Say who approved"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(run.status, "awaiting_approval");
    let statement = unb64(&run.statement);
    let parsed: huxley_agent_proto::task::AdHocStatement =
        serde_json::from_slice(&statement).unwrap();
    assert_eq!(parsed.device_ids, vec![device]);
    assert_eq!(parsed.run_id, run.id);
    assert_eq!(run.challenge, b64(&digest(&statement)));

    // An approval of something else doesn't count.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let other = b"{\"kind\":\"adhoc\"}".to_vec();
    let wrong = adhoc::approve(
        &mut tx,
        &crypto,
        &ctx,
        run.id,
        approvals::Who::User(approver_user),
        &Approval {
            statement: b64(&other),
            assertion: passkey.assert(RP, ORIGIN, &digest(&other), UP_UV),
            ml_dsa_87: Some(pq.sign(&other).unwrap()),
        },
        &check,
    )
    .await;
    assert!(wrong.is_err());
    tx.rollback().await.unwrap();

    // The approver taps their passkey over exactly this run: that meets the
    // quorum of one, so it's dispatched at once.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let approved = adhoc::approve(
        &mut tx,
        &crypto,
        &ctx,
        run.id,
        approvals::Who::User(approver_user),
        &Approval {
            statement: run.statement.clone(),
            assertion: passkey.assert(RP, ORIGIN, &digest(&statement), UP_UV),
            ml_dsa_87: Some(pq.sign(&statement).unwrap()),
        },
        &check,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(approved.run.status, "dispatched");
    assert_eq!(approved.tasks.len(), 1);
    let task = &approved.tasks[0];
    assert_eq!(task.adhoc_run_id, Some(run.id));
    assert_eq!(task.script_id, None);
    assert_eq!(task.script_name, "Say who approved");

    // The device runs it, with the approved parameters.
    let task_id = task.id;
    let (stdout, exit_code) = wait_for("the ad-hoc run succeeds", || async {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let row: (String, Option<String>, Option<i32>) =
            sqlx::query_as("SELECT status, stdout, exit_code FROM agent_tasks WHERE id = $1")
                .bind(task_id)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        tx.commit().await.unwrap();
        (row.0 == "succeeded").then_some((row.1, row.2))
    })
    .await;
    assert_eq!(exit_code, Some(0));
    assert!(stdout.unwrap_or_default().contains("adhoc the approver"));

    // A dispatched run can't be approved or cancelled again; a waiting one
    // can be cancelled, and then not approved.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    assert!(adhoc::cancel(&mut tx, &ctx, run.id).await.is_err());
    let second = adhoc::create(&mut tx, &ctx, &new_run("Never mind"))
        .await
        .unwrap();
    let cancelled = adhoc::cancel(&mut tx, &ctx, second.id).await.unwrap();
    assert_eq!(cancelled.status, "cancelled");
    let second_bytes = unb64(&second.statement);
    let late = adhoc::approve(
        &mut tx,
        &crypto,
        &ctx,
        second.id,
        approvals::Who::User(approver_user),
        &Approval {
            statement: second.statement.clone(),
            assertion: passkey.assert(RP, ORIGIN, &digest(&second_bytes), UP_UV),
            ml_dsa_87: Some(pq.sign(&second_bytes).unwrap()),
        },
        &check,
    )
    .await;
    assert!(late.is_err(), "a cancelled run can't be approved");
    tx.commit().await.unwrap();
    stop.cancel();
}
