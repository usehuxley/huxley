//! Discovery scans in the gateway (ADR-158, slice D3): jobs handed out
//! once, reports in order only, and results pieces stored as hostile
//! input, through the gateway's own database role.

use huxley_agent_crypto::DeviceKemKey;
use huxley_agent_gateway::ca;
use huxley_agent_gateway::registry::{self, DeviceIdentity, NewToken};
use huxley_agent_gateway::scans::{self, Chunk, DiscoveryReport, ScanReport};
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::json;
use sqlx::Executor as _;
use sqlx::postgres::PgPoolOptions;
use time::Duration;
use uuid::Uuid;

fn gateway_pool() -> sqlx::PgPool {
    let url = std::env::var("HUXLEY_TEST_DATABASE_URL").expect("checked by pools()");
    PgPoolOptions::new()
        .max_connections(2)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET ROLE huxley_agent_gateway").await?;
                Ok(())
            })
        })
        .connect_lazy(&url)
        .expect("valid URL")
}

/// A client of its own for each test run: discovery's opt-in and off
/// switch are kept per organization, so a shared one (the root) would
/// carry them over from earlier runs and other tests on a reused database.
async fn client(pools: &TestPools) -> Uuid {
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let msp = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("Scan MSP"),
    )
    .await
    .unwrap()
    .id;
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        msp,
        huxley_orgs::OrgKind::Client,
        &unique("Scan client"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    client
}

async fn device(pools: &TestPools, org: Uuid) -> DeviceIdentity {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let (_, secret) = registry::create_token(
        &mut tx,
        &ctx,
        org,
        &NewToken {
            name: "scan test".into(),
            expires_in: Duration::hours(1),
            max_uses: 1,
            auto_approve_max: Some(1),
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    let (_, csr) = ca::device_key_and_csr().unwrap();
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
            hostname: "collector".into(),
            os: "linux".into(),
            hardware: [("board".to_owned(), Uuid::now_v7().to_string())].into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    DeviceIdentity {
        id: enrolled.device_id,
        org_id: org,
        provider_org_id: None,
        identity_key_hash: Vec::new(),
        cert_expires_at: None,
    }
}

/// A scan queued for `device`, as the server makes it (the job's bytes
/// don't matter to the gateway, which only hands them over).
async fn queued(pools: &TestPools, device: &DeviceIdentity) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO discovery_scans (id, org_id, device_id, source, status, job, ranges, methods, \
                expires_at, max_duration_secs) \
         VALUES ($1, $2, $3, 'agent', 'queued', $4, '{192.168.10.0/24}', '{neighbours,tcp}', \
                now() + interval '10 minutes', 900)",
    )
    .bind(id)
    .bind(device.org_id)
    .bind(device.id)
    .bind(json!({ "label": "discovery v1", "scanId": id }))
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

async fn opt_in(pools: &TestPools, org: Uuid, on: bool) {
    sqlx::query(
        "INSERT INTO discovery_settings (org_id, enabled) VALUES ($1, $2) \
         ON CONFLICT (org_id) DO UPDATE SET enabled = EXCLUDED.enabled",
    )
    .bind(org)
    .bind(on)
    .execute(&pools.owner)
    .await
    .unwrap();
}

fn results(hosts: &[&str]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "version": 1,
        "hosts": hosts.iter().map(|ip| json!({ "ip": ip, "open_tcp": [80] })).collect::<Vec<_>>(),
    }))
    .unwrap()
}

async fn events(pools: &TestPools, kind: &str, scan: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = $1 AND subject_id = $2",
    )
    .bind(kind)
    .bind(scan)
    .fetch_one(&pools.owner)
    .await
    .unwrap()
}

struct Gw {
    db: sqlx::PgPool,
    device: DeviceIdentity,
}

impl Gw {
    async fn tx(&self) -> sqlx::Transaction<'static, sqlx::Postgres> {
        begin_scoped(&self.db, &OrgScope::Orgs(vec![self.device.org_id]))
            .await
            .unwrap()
    }

    async fn push(&self, scan: Uuid, seq: u32, last: bool, json: Vec<u8>) -> Result<bool, String> {
        let mut tx = self.tx().await;
        let out = scans::push_chunk(
            &mut tx,
            &self.device,
            &Chunk {
                scan_id: scan,
                seq,
                last,
                json,
            },
        )
        .await
        .map_err(|e| e.to_string());
        tx.commit().await.unwrap();
        out
    }

    async fn report(&self, scan: Uuid, status: &str) -> Result<(), String> {
        let mut tx = self.tx().await;
        let out = scans::report(
            &mut tx,
            &self.device,
            &ScanReport {
                scan_id: scan,
                status: status.into(),
                refused_ranges: vec!["192.168.11.0/24".into(), "not a range".into()],
                ..ScanReport::default()
            },
        )
        .await
        .map_err(|e| e.to_string());
        tx.commit().await.unwrap();
        out
    }

    async fn next(&self) -> Option<String> {
        let mut tx = self.tx().await;
        let job = scans::next_scan(&mut tx, &self.device).await.unwrap();
        tx.commit().await.unwrap();
        job.map(|j| {
            assert_eq!(j.secrets_json, None, "no SNMP here");
            j.job_json
        })
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scan's whole life, in order
async fn results_arrive_in_pieces_and_the_scan_is_announced_once() {
    let Some(pools) = pools().await else { return };
    let org = client(&pools).await;
    let gw = Gw {
        db: gateway_pool(),
        device: device(&pools, org).await,
    };

    // The heartbeat: discovery reported on, but the client isn't opted in.
    let report = DiscoveryReport {
        enabled: true,
        allow_count: 2,
        max_hosts: 4096,
        max_rate_pps: 50,
        icmp: true,
        methods: vec!["neighbours".into(), "tcp".into(), "nonsense".into()],
        scanner: true,
        ..DiscoveryReport::default()
    };
    let mut tx = gw.tx().await;
    assert!(
        !scans::record_discovery(&mut tx, &gw.device, &report)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    opt_in(&pools, org, true).await;
    let mut tx = gw.tx().await;
    assert!(
        scans::record_discovery(&mut tx, &gw.device, &report)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    let methods: Vec<String> =
        sqlx::query_scalar("SELECT methods FROM agent_discovery WHERE device_id = $1")
            .bind(gw.device.id)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(methods, ["neighbours", "tcp"], "unknown methods dropped");

    // The job is handed out once.
    let scan = queued(&pools, &gw.device).await;
    let job = gw.next().await.expect("a job");
    assert!(job.contains(&scan.to_string()));
    assert!(gw.next().await.is_none(), "only once");

    // Results before the device has accepted: refused.
    assert!(
        gw.push(scan, 0, false, results(&["192.168.10.1"]))
            .await
            .unwrap_err()
            .contains("delivered")
    );
    // Reports only move forward.
    assert!(gw.report(scan, "succeeded").await.is_err());
    gw.report(scan, "accepted").await.unwrap();
    gw.report(scan, "running").await.unwrap();
    assert_eq!(events(&pools, "discovery.scan_started", scan).await, 1);

    // Out of order: piece 2 (the last), then 0, with 1 still to come.
    assert!(
        !gw.push(scan, 2, true, results(&["192.168.10.3"]))
            .await
            .unwrap()
    );
    assert!(
        !gw.push(scan, 0, false, results(&["192.168.10.1"]))
            .await
            .unwrap()
    );
    // A repeat is acknowledged, and the first copy kept.
    assert!(
        gw.push(scan, 0, false, results(&["192.168.10.99"]))
            .await
            .unwrap()
    );
    // Past the last piece, or another last piece: refused.
    assert!(
        gw.push(scan, 3, false, results(&["192.168.10.4"]))
            .await
            .unwrap_err()
            .contains("after the last")
    );
    assert!(gw.push(scan, 1, true, results(&[])).await.is_err());
    // Too large, not in the schema, or too many pieces: refused.
    let huge = results(&[])
        .into_iter()
        .chain(vec![b' '; 600 * 1024])
        .collect();
    assert!(
        gw.push(scan, 1, false, huge)
            .await
            .unwrap_err()
            .contains("at most")
    );
    let odd = serde_json::to_vec(&json!({ "version": 1, "hosts": [{ "ip": "x" }] })).unwrap();
    assert!(gw.push(scan, 1, false, odd).await.is_err());
    let extra = serde_json::to_vec(&json!({ "version": 1, "exploit": true })).unwrap();
    assert!(gw.push(scan, 1, false, extra).await.is_err());
    assert!(gw.push(scan, 300, false, results(&[])).await.is_err());

    // Succeeded, but piece 1 is missing: not announced yet.
    gw.report(scan, "succeeded").await.unwrap();
    assert_eq!(events(&pools, "discovery.scan_finished", scan).await, 0);
    assert!(
        !gw.push(scan, 1, false, results(&["192.168.10.2"]))
            .await
            .unwrap()
    );
    assert_eq!(events(&pools, "discovery.scan_finished", scan).await, 1);
    let payload: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM events_outbox WHERE event_type = 'discovery.scan_finished' AND subject_id = $1",
    )
    .bind(scan)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(payload["found"], 3);
    assert_eq!(payload["status"], "succeeded");
    assert_eq!(payload["refusedRanges"], json!(["192.168.11.0/24"]));
    let kept: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT data FROM discovery_scan_chunks WHERE scan_id = $1 ORDER BY seq",
    )
    .bind(scan)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(kept.len(), 3);
    assert_eq!(kept[0]["hosts"][0]["ip"], "192.168.10.1", "first copy kept");

    // After it's finished: no more pieces, no more reports.
    assert!(
        gw.push(scan, 1, false, results(&["192.168.10.2"]))
            .await
            .unwrap_err()
            .contains("finished")
    );
    assert!(gw.report(scan, "failed").await.is_err());
    assert_eq!(events(&pools, "discovery.scan_finished", scan).await, 1);

    // Another device can't touch it.
    let other = Gw {
        db: gateway_pool(),
        device: device(&pools, org).await,
    };
    assert!(
        other
            .push(scan, 1, false, results(&[]))
            .await
            .unwrap_err()
            .contains("not found")
    );

    // The client switches discovery off: a queued job is rejected, not sent.
    let held = queued(&pools, &gw.device).await;
    opt_in(&pools, org, false).await;
    assert!(gw.next().await.is_none());
    let status: String = sqlx::query_scalar("SELECT status FROM discovery_scans WHERE id = $1")
        .bind(held)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(status, "rejected");
    assert_eq!(events(&pools, "discovery.scan_finished", held).await, 1);

    // A job nobody took expires (the server's upkeep).
    let stale = queued(&pools, &gw.device).await;
    sqlx::query(
        "UPDATE discovery_scans SET expires_at = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(stale)
    .execute(&pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    assert!(scans::expire(&mut tx).await.unwrap() >= 1);
    tx.commit().await.unwrap();
    let status: String = sqlx::query_scalar("SELECT status FROM discovery_scans WHERE id = $1")
        .bind(stale)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(status, "expired");
    assert_eq!(events(&pools, "discovery.scan_finished", stale).await, 1);
}

#[tokio::test]
async fn the_gateway_role_can_only_add_results() {
    let Some(pools) = pools().await else { return };
    let org = client(&pools).await;
    let gw = Gw {
        db: gateway_pool(),
        device: device(&pools, org).await,
    };
    let scan = queued(&pools, &gw.device).await;
    for query in [
        "UPDATE discovery_scan_chunks SET data = '{}'",
        "DELETE FROM discovery_scan_chunks",
        "SELECT data FROM discovery_scan_chunks",
        "UPDATE discovery_scans SET job = '{}'",
        "UPDATE discovery_scans SET ranges = '{0.0.0.0/0}'",
        "INSERT INTO discovery_scans (id, org_id, status) VALUES (gen_random_uuid(), gen_random_uuid(), 'queued')",
        "UPDATE discovery_settings SET enabled = true",
        "UPDATE agent_client_controls SET discovery_allowed = true",
        "SELECT * FROM discovered_devices",
    ] {
        let mut tx = gw.tx().await;
        let result = sqlx::query(query).execute(&mut *tx).await;
        assert!(result.is_err(), "the gateway role can: {query}");
    }
    let _ = scan;
}
