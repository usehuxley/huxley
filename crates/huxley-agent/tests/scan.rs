//! Network discovery through an agent (ADR-158), end to end: a real
//! gateway, an agent's core, network and scan processes with `[discovery]`
//! in its config, and a scan asked for the way the API does it. The job
//! goes signed from the server to the network process, is verified and cut
//! down by the core, run by the scan process, and its results come back in
//! pieces through the network process, until the gateway announces the
//! scan finished.
//!
//! The scan here reads the neighbour tables only, so the test sends nothing
//! on the network; the probes themselves are tested on their own and in
//! the lab (`scripts/discovery-lab.sh`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use huxley_agent::config::AgentConfig;
use huxley_agent::core::{self, Core};
use huxley_agent::ipc::{Request, Response};
use huxley_agent::net::{self, Timing};
use huxley_agent_crypto::{SignatureSuite, SigningKey};
use huxley_agent_gateway::registry::{self, NewToken};
use huxley_agent_gateway::{adhoc, dispatch, policy, scans, service, tls};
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
        .max_connections(6)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET ROLE huxley_agent_gateway").await?;
                Ok(())
            })
        })
        .connect_lazy(&url)
        .unwrap()
}

async fn gateway(pools: &TestPools, stop: &CancellationToken) -> (String, String) {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::ensure_ca(&mut tx, &crypto).await.unwrap();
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
        service::Gateway::new(db, cas),
        listener,
        config,
        stop.clone(),
    ));
    std::mem::forget(config_tx);
    (address, material.ca_bundle_pem)
}

fn fast() -> Timing {
    Timing {
        poll: Duration::from_millis(150),
        heartbeat: Duration::from_millis(150),
        renew_before: Duration::ZERO,
        backoff_min: Duration::from_millis(100),
        backoff_max: Duration::from_millis(500),
        inventory_check: Duration::from_secs(3600),
        inventory_resend: Duration::from_secs(3600),
        policy_check: Duration::from_millis(150),
        update_check: Duration::from_secs(3600),
    }
}

async fn wait_for<F, Fut, T>(what: &str, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    for _ in 0..400 {
        if let Some(v) = check().await {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

fn test_device() -> core::FactSource {
    let id = Uuid::now_v7().to_string();
    Box::new(move || huxley_agent::facts::Facts {
        hostname: format!("scan-{}", &id[24..]),
        os: "linux".into(),
        os_version: "Test Linux".into(),
        arch: "x86_64".into(),
        serial: String::new(),
        hardware: [("machine_id".to_owned(), id.clone())].into(),
    })
}

fn test_inventory() -> core::InventorySource {
    use huxley_agent_proto::inventory::{Hardware, Inventory, Os};
    let serial = Uuid::now_v7().to_string();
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
            ..Hardware::default()
        },
        ..Inventory::default()
    })
}

fn config(
    dir: &Path,
    gateway: &str,
    ca_pem: &str,
    token: &str,
    root: &huxley_agent_crypto::PublicKey,
) -> AgentConfig {
    let text = format!(
        "gateway = \"{gateway}\"\nserver_name = \"localhost\"\nenrollment_token = \"{token}\"\n\
         root_key = \"{}\"\nstate_dir = \"{}\"\nsocket = \"{}\"\nscan_socket = \"{}\"\n\
         scan_results_socket = \"{}\"\nca_pem = \"\"\"\n{ca_pem}\"\"\"\n\
         [discovery]\nallow = [\"10.99.0.0/24\"]\nexclude = [\"10.99.0.128/25\"]\n",
        root.to_text(),
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
        dir.join("run/scan.sock").display(),
        dir.join("scan/results.sock").display(),
    );
    AgentConfig::parse(&text).unwrap()
}

/// Signs the provider's current draft policy with `root` and uploads it.
async fn sign_policy(pools: &TestPools, provider: Uuid, root: &SigningKey) {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let draft = policy::draft(
        &mut tx,
        provider,
        "huxley.example.com",
        vec!["https://huxley.example.com".into()],
        None,
    )
    .await
    .unwrap();
    policy::upload_policy(&mut tx, &ctx, provider, &draft.sign(&[root]).unwrap())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // one scan's whole trip, in order
async fn a_scan_goes_signed_to_the_device_and_its_results_come_back() {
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
        &huxley_db::testing::unique("Scan MSP"),
    )
    .await
    .unwrap()
    .id;
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        &huxley_db::testing::unique("Scan client"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    policy::register_root(&mut tx, &ctx, provider, &root.public().to_text(), "offline")
        .await
        .unwrap();
    dispatch::ensure_key(&mut tx, &crypto, &ctx, provider)
        .await
        .unwrap();
    adhoc::set_rules(
        &mut tx,
        &ctx,
        provider,
        adhoc::PolicyRules {
            discovery_enabled: true,
            ..adhoc::PolicyRules::default()
        },
    )
    .await
    .unwrap();
    scans::set_settings(&mut tx, &ctx, client, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    sign_policy(&pools, provider, &root).await;

    let stop = CancellationToken::new();
    let _stop_guard = stop.clone().drop_guard();
    let (address, ca_pem) = gateway(&pools, &stop).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let (token, secret) = registry::create_token(
        &mut tx,
        &ctx,
        client,
        &NewToken {
            name: "scan e2e".into(),
            expires_in: time::Duration::hours(1),
            max_uses: 1,
            auto_approve_max: None,
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), &address, &ca_pem, &secret, &root.public());
    let (socket, scan_socket) = (config.socket.clone(), config.scan_socket.clone());
    let core = Arc::new(
        Core::open(config)
            .unwrap()
            .with_facts(test_device())
            .with_inventory(test_inventory()),
    );
    let listener = core::bind(&socket, core.net_uid(), core.net_gid()).unwrap();
    tokio::spawn(core::serve(core.clone(), listener, stop.clone()));
    let scan_listener =
        huxley_agent::transport::bind_scan(&core.scan_socket().unwrap(), core.scan_uid()).unwrap();
    tokio::spawn(core::serve_scan(core.clone(), scan_listener, stop.clone()));
    tokio::spawn(net::run(socket, fast(), stop.clone()));
    tokio::spawn(huxley_agent::scan::run(scan_socket, stop.clone()));
    let device: Uuid = wait_for("enrolment", || async {
        sqlx::query_scalar("SELECT id FROM agent_devices WHERE enrollment_token_id = $1")
            .bind(token.id)
            .fetch_optional(&pools.owner)
            .await
            .unwrap()
    })
    .await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    registry::approve_device(&mut tx, &ctx, device)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // The heartbeat says discovery is on, with the list's size only, and
    // the scan process is there.
    let (allow_count, exclude_count): (i32, i32) =
        wait_for("the device's discovery status", || async {
            sqlx::query_as(
                "SELECT allow_count, exclude_count FROM agent_discovery \
                 WHERE device_id = $1 AND enabled AND scanner",
            )
            .bind(device)
            .fetch_optional(&pools.owner)
            .await
            .unwrap()
        })
        .await;
    assert_eq!((allow_count, exclude_count), (1, 1));

    // Scan now: one range the device allows (half of it excluded), one it
    // doesn't. The device has the policy that allows it by now.
    wait_for("the signed policy on the device", || async {
        let Response::Hello { policy_version, .. } = core.handle(Request::Hello).await else {
            return None;
        };
        (policy_version > 0).then_some(())
    })
    .await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let scan = scans::create(
        &mut tx,
        &crypto,
        &ctx,
        &serde_json::from_value(serde_json::json!({
            "deviceId": device,
            "ranges": ["10.99.0.0/24", "10.99.1.0/24"],
            "methods": ["neighbours"],
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let (status, refused, chunks): (String, Vec<String>, i32) =
        wait_for("the scan to finish and be announced", || async {
            sqlx::query_as(
                "SELECT status, refused_ranges, chunks FROM discovery_scans \
                 WHERE id = $1 AND announced_at IS NOT NULL",
            )
            .bind(scan.id)
            .fetch_optional(&pools.owner)
            .await
            .unwrap()
        })
        .await;
    assert_eq!(status, "succeeded");
    assert_eq!(
        refused,
        ["10.99.1.0/24"],
        "the range the config doesn't allow"
    );
    assert_eq!(chunks, 1);
    let finished: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'discovery.scan_finished' AND subject_id = $1",
    )
    .bind(scan.id)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(finished, 1);
    let scan_stats: serde_json::Value =
        sqlx::query_scalar("SELECT stats FROM discovery_scans WHERE id = $1")
            .bind(scan.id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(
        scan_stats["methods"],
        serde_json::json!(["neighbours"]),
        "{scan_stats}"
    );

    // The core logged what it accepted: the ranges cut down to the config.
    let log = std::fs::read_to_string(dir.path().join("state/audit.log")).unwrap();
    let accepted = log
        .lines()
        .find(|l| l.contains("discovery.accepted"))
        .expect("the job in the local audit log");
    assert!(accepted.contains("10.99.0.0/25"), "{accepted}");
    assert!(!accepted.contains("10.99.0.128"), "{accepted}");
    assert!(log.contains("discovery.finished"));

    // SNMP, from a profile with a credential in the client's vault: the
    // core opens it with the device's key and runs SNMP with it, and the
    // community never reaches the local log or the results.
    let community = format!("lab-{}", Uuid::now_v7().simple());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let item = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &serde_json::from_value(serde_json::json!({
            "orgId": client, "name": "Switches", "kind": "snmp",
            "snmp": { "version": "v2c", "community": community },
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    let profile = huxley_discovery::profiles::create(
        &mut tx,
        &ctx,
        &serde_json::from_value(serde_json::json!({
            "orgId": client, "name": "Office", "ranges": ["10.99.0.0/24"],
            "methods": ["neighbours", "snmp"], "collectors": [device],
            "snmpItems": [item.id],
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    let snmp_scan = scans::start_profile(
        &mut tx,
        &crypto,
        &ctx,
        profile.id,
        &scans::ProfileScan::default(),
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let snmp_stats: serde_json::Value = wait_for("the SNMP scan to finish", || async {
        sqlx::query_scalar(
            "SELECT stats FROM discovery_scans WHERE id = $1 AND announced_at IS NOT NULL",
        )
        .bind(snmp_scan.id)
        .fetch_optional(&pools.owner)
        .await
        .unwrap()
    })
    .await;
    assert_eq!(
        snmp_stats["methods"],
        serde_json::json!(["neighbours", "snmp"]),
        "the core opened the credential: {snmp_stats}"
    );
    let log = std::fs::read_to_string(dir.path().join("state/audit.log")).unwrap();
    let accepted = log
        .lines()
        .rfind(|l| l.contains("discovery.accepted"))
        .unwrap();
    assert!(accepted.contains(r#""snmpSlots":["snmp-1"]"#), "{accepted}");
    assert!(
        !log.contains(&community),
        "the community stays out of the log"
    );
    let kept: Option<String> =
        sqlx::query_scalar("SELECT secrets::text FROM discovery_scans WHERE id = $1")
            .bind(snmp_scan.id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(kept, None, "the server forgot the sealed credential");

    // The same job again is refused: its nonce was used.
    let job: String = sqlx::query_scalar("SELECT job::text FROM discovery_scans WHERE id = $1")
        .bind(scan.id)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    let Response::ScanRefused { scan_id, reason } = core
        .handle(Request::ScanJob {
            job_json: job,
            secrets_json: None,
        })
        .await
    else {
        panic!("a replayed job was accepted");
    };
    assert_eq!(scan_id, Some(scan.id));
    assert!(reason.contains("replay"), "{reason}");

    // Discovery off in the policy: once the device has the new policy, the
    // server won't sign a job, and the device wouldn't take one signed
    // before.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    adhoc::set_rules(&mut tx, &ctx, provider, adhoc::PolicyRules::default())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    sign_policy(&pools, provider, &root).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let refused = scans::create(
        &mut tx,
        &crypto,
        &ctx,
        &serde_json::from_value(serde_json::json!({
            "deviceId": device, "ranges": ["10.99.0.0/24"], "methods": ["neighbours"],
        }))
        .unwrap(),
    )
    .await
    .unwrap_err();
    assert!(refused.to_string().contains("policy"), "{refused}");
    drop(dir);
}
