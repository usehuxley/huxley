//! Reconciling scans against a real PostgreSQL: new devices wait for
//! review, stable identities link to existing assets (an agent's own one
//! makes the device `managed`), hostnames are only offered, people's and
//! the agent's values are kept, rescans find the same devices, and `auto`
//! makes assets only when it's sure.

use huxley_agent_proto::discovery::Host;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_discovery::reconcile::{self, CreateMissing, Reconciled, ScanRef};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use uuid::Uuid;

#[derive(Deserialize)]
struct Case {
    name: String,
    hosts: Vec<Host>,
}

fn fixture(name: &str) -> Vec<Host> {
    let cases: Vec<Case> = serde_json::from_str(include_str!("fixtures/devices.json")).unwrap();
    cases
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no fixture {name}"))
        .hosts
}

fn host(v: Json) -> Host {
    serde_json::from_value(v).unwrap()
}

async fn exec(pools: &TestPools, sql: &str, binds: &[Uuid]) {
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()));
    for b in binds {
        q = q.bind(*b);
    }
    q.execute(&pools.owner)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

async fn scan(pools: &TestPools, org: Uuid, hosts: &[Host], mode: CreateMissing) -> Reconciled {
    let id = Uuid::now_v7();
    exec(
        pools,
        "INSERT INTO discovery_scans (id, org_id, source, status) VALUES ($1, $2, 'agent', 'succeeded')",
        &[id, org],
    )
    .await;
    let ctx = RequestContext::system(Via::Workflow);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let r = reconcile::reconcile(
        &mut tx,
        &ctx,
        ScanRef {
            id,
            org_id: org,
            site_id: None,
        },
        hosts,
        mode,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    r
}

async fn device(
    pools: &TestPools,
    org: Uuid,
    name: &str,
) -> (Uuid, String, Option<Uuid>, Option<Uuid>) {
    sqlx::query_as(
        "SELECT id, status, asset_id, possible_asset_id FROM discovered_devices WHERE org_id = $1 AND display_name = $2",
    )
    .bind(org)
    .bind(name)
    .fetch_one(&pools.owner)
    .await
    .unwrap_or_else(|e| panic!("{name}: {e}"))
}

async fn events(pools: &TestPools, org: Uuid, kind: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM events_outbox WHERE org_id = $1 AND event_type = $2")
        .bind(org)
        .bind(kind)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
}

/// An asset of `type_key`, with the field sources given.
async fn asset(pools: &TestPools, org: Uuid, type_key: &str, fields: Json, sources: Json) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO assets (id, org_id, type_id, name, serial_number, hostname, field_sources) \
         SELECT $1, $2, t.id, $4 ->> 'name', coalesce($4 ->> 'serial_number', ''), coalesce($4 ->> 'hostname', ''), $5 \
           FROM cmdb_asset_types t WHERE t.key = $3",
    )
    .bind(id)
    .bind(org)
    .bind(type_key)
    .bind(&fields)
    .bind(&sources)
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, scan by scan
async fn scans_are_reconciled_into_devices_and_assets() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let org = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(org)
    .bind(root)
    .bind(unique("Discovery client"))
    .execute(&pools.owner)
    .await
    .unwrap();

    // An agent's workstation, known by its MAC (as core.agent.sync_inventory
    // leaves it) with its hostname from the agent.
    let pc = asset(
        &pools,
        org,
        "workstation",
        json!({ "name": "PC-01", "hostname": "pc-01" }),
        json!({ "name": "huxley_agent", "hostname": "huxley_agent" }),
    )
    .await;
    let agent = Uuid::now_v7();
    exec(
        &pools,
        "INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint, identity_key_hash, asset_id) \
         VALUES ($1, $2, 'active', 'pc-01', 'windows', '\\x00', 'kem', '\\x00', $3)",
        &[agent, org, pc],
    )
    .await;
    exec(
        &pools,
        "INSERT INTO cmdb_asset_identifiers (asset_id, org_id, kind, value, source) VALUES ($1, $2, 'mac', '00:1b:2c:aa:00:01', 'huxley_agent')",
        &[pc, org],
    )
    .await;
    // A printer someone added by hand, with its serial number.
    let printer = asset(
        &pools,
        org,
        "printer",
        json!({ "name": "Front Office Printer", "serial_number": "VNB3K12345" }),
        json!({ "name": "manual", "serial_number": "manual" }),
    )
    .await;
    // A NAS known only by its hostname.
    let nas = asset(
        &pools,
        org,
        "nas",
        json!({ "name": "File server", "hostname": "nas01.corp.example" }),
        json!({ "name": "manual", "hostname": "manual" }),
    )
    .await;

    let pc_host = host(json!({ "ip": "192.168.1.31", "hostname": "desktop-7f3k2",
        "macs": [{ "mac": "00:1b:2c:aa:00:01", "via": "neighbour" }], "l2_adjacent": true, "open_tcp": [3389, 445] }));
    let phone = fixture("Phone with a randomised MAC");
    let router: Vec<Host> = ["10.0.0.1", "10.0.1.1", "10.0.2.1"]
        .iter()
        .map(|ip| {
            host(json!({ "ip": ip, "snmp": { "engine_id": "80001f8880c71100000000", "sys_name": "gw-01",
                "sys_object_id": "1.3.6.1.4.1.14988.1", "sys_services": 78 } }))
        })
        .collect();
    let mut first: Vec<Host> = Vec::new();
    first.extend(fixture("Cisco Catalyst 9300"));
    first.extend(fixture("HP LaserJet"));
    first.extend(fixture("Synology DiskStation"));
    first.push(pc_host.clone());
    first.extend(phone.clone());
    first.extend(router.clone());

    let r = scan(&pools, org, &first, CreateMissing::Review).await;
    assert_eq!(r.found, 6, "{r:?}");
    assert_eq!(r.new, 6);
    assert_eq!(r.linked, 2, "the printer by serial, the PC by MAC");
    assert_eq!(r.created, 0);
    assert_eq!(r.review, 4);
    assert_eq!(events(&pools, org, "discovery.device_found").await, 6);
    assert_eq!(events(&pools, org, "discovery.review_needed").await, 1);

    let (_, status, asset_id, _) = device(&pools, org, "SW-CORE-01").await;
    assert_eq!((status.as_str(), asset_id), ("new", None));
    let (_, status, asset_id, _) = device(&pools, org, "NPI123456").await;
    assert_eq!((status.as_str(), asset_id), ("approved", Some(printer)));
    let (_, status, asset_id, _) = device(&pools, org, "desktop-7f3k2").await;
    assert_eq!((status.as_str(), asset_id), ("managed", Some(pc)));
    // A hostname is only offered, never merged.
    let (_, status, asset_id, possible) = device(&pools, org, "nas01").await;
    assert_eq!(
        (status.as_str(), asset_id, possible),
        ("new", None, Some(nas))
    );
    // Its web pages, one record per port (sc-427).
    let services: Json = sqlx::query_scalar(
        "SELECT services FROM discovered_devices WHERE org_id = $1 AND display_name = 'nas01'",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        services["http"],
        json!([{ "ip": "192.168.1.70", "port": 5000, "server": null,
                 "title": "Synology DiskStation - nas01", "url": null, "legacyTls": false }])
    );
    // Five addresses of one router are one device.
    let ips: Vec<String> = sqlx::query_scalar(
        "SELECT unnest(ips)::text FROM discovered_devices WHERE org_id = $1 AND display_name = 'gw-01'",
    )
    .bind(org)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(ips.len(), 3);

    // The printer's name stays as typed; what discovery reads is added.
    let (name, serial, attributes, sources): (String, String, Json, Json) = sqlx::query_as(
        "SELECT name, serial_number, attributes, field_sources FROM assets WHERE id = $1",
    )
    .bind(printer)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(name, "Front Office Printer");
    assert_eq!(serial, "VNB3K12345");
    assert_eq!(attributes["page_count"], 12034);
    assert_eq!(attributes["mac_address"], "00:01:e6:12:34:56");
    assert_eq!(sources["attributes.page_count"], "huxley_discovery");
    // The agent's values are never overwritten by discovery.
    let (name, hostname): (String, String) =
        sqlx::query_as("SELECT name, hostname FROM assets WHERE id = $1")
            .bind(pc)
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!((name.as_str(), hostname.as_str()), ("PC-01", "pc-01"));
    // The printer is now known by its MAC too.
    let known: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cmdb_asset_identifiers WHERE asset_id = $1 AND kind = 'mac' AND source = 'huxley_discovery'",
    )
    .bind(printer)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(known, 1);
    // A randomised MAC is kept but never identifies anything.
    let universal: bool = sqlx::query_scalar(
        "SELECT universal FROM discovered_device_macs WHERE org_id = $1 AND mac = 'da:a1:19:12:34:56'",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(!universal);

    // A rescan: the same devices, not new ones. The switch moved address
    // and upgraded.
    let mut second = first.clone();
    second[0].ip = "10.20.0.9".into();
    second[0].snmp.as_mut().unwrap().entity[0].firmware = Some("17.12.1".into());
    let r = scan(&pools, org, &second, CreateMissing::Review).await;
    assert_eq!((r.found, r.new, r.review), (6, 0, 0), "{r:?}");
    assert_eq!(r.changed, 1);
    assert_eq!(events(&pools, org, "discovery.device_changed").await, 1);
    assert_eq!(events(&pools, org, "discovery.review_needed").await, 1);
    let firmware: String = sqlx::query_scalar(
        "SELECT firmware FROM discovered_devices WHERE org_id = $1 AND display_name = 'SW-CORE-01'",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(firmware, "17.12.1");

    // Auto: a sure UPS with a real MAC becomes an asset; an unknown device
    // doesn't.
    let mut third = fixture("APC Smart-UPS");
    third.push(host(json!({ "ip": "192.168.1.99", "macs": [{ "mac": "00:1b:2c:aa:00:99", "via": "neighbour" }], "l2_adjacent": true })));
    let r = scan(&pools, org, &third, CreateMissing::Auto).await;
    assert_eq!((r.new, r.created, r.review), (2, 1, 1), "{r:?}");
    let (_, status, ups, _) = device(&pools, org, "ups-01").await;
    assert_eq!(status, "approved");
    let (type_key, attributes, external): (String, Json, Json) = sqlx::query_as(
        "SELECT t.key, a.attributes, a.external_ids FROM assets a JOIN cmdb_asset_types t ON t.id = a.type_id WHERE a.id = $1",
    )
    .bind(ups.unwrap())
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(type_key, "ups");
    assert_eq!(attributes["runtime_minutes"], 42);
    assert!(external["huxley_discovery"].is_string());
}

/// SNMP (slice D5): the credential that answered is remembered per device;
/// a later scan without SNMP doesn't downgrade what SNMP said it is; a
/// placeholder engine ID isn't an identity, so two devices sharing one
/// stay apart.
#[tokio::test]
#[allow(clippy::too_many_lines)] // three scans, one story
async fn snmp_answers_are_remembered_and_not_downgraded() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let org = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(org)
    .bind(root)
    .bind(unique("SNMP client"))
    .execute(&pools.owner)
    .await
    .unwrap();
    let item = Uuid::now_v7();
    let switch = || {
        host(json!({
            "ip": "10.1.0.2",
            "macs": [{ "mac": "00:1b:2c:00:00:02", "via": "neighbour" }],
            "l2_adjacent": true,
            "snmp": {
                "credential": "snmp-2",
                "engine_id": "800000090300001b2c000002",
                "sys_name": "sw-access-02",
                "sys_object_id": "1.3.6.1.4.1.9.1.2066",
                "sys_services": 6,
                "local_caps": ["bridge", "router"]
            }
        }))
    };
    let id = Uuid::now_v7();
    exec(
        &pools,
        "INSERT INTO discovery_scans (id, org_id, source, status, snmp_slots) \
         VALUES ($1, $2, 'agent', 'succeeded', jsonb_build_object('snmp-1', $3::uuid, 'snmp-2', $4::uuid))",
        &[id, org, Uuid::now_v7(), item],
    )
    .await;
    let ctx = RequestContext::system(Via::Workflow);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    reconcile::reconcile(
        &mut tx,
        &ctx,
        ScanRef {
            id,
            org_id: org,
            site_id: None,
        },
        &[switch()],
        CreateMissing::Review,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (remembered, kind, sure): (Option<Uuid>, String, i16) = sqlx::query_as(
        "SELECT snmp_item_id, suggested_type, confidence FROM discovered_devices WHERE org_id = $1",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(remembered, Some(item));
    assert_eq!(kind, "switch");

    // Seen again without SNMP: still a switch, as sure, and still matched
    // by its MAC.
    let mut quiet = switch();
    quiet.snmp = None;
    quiet.open_tcp = vec![22];
    let r = scan(&pools, org, &[quiet], CreateMissing::Review).await;
    assert_eq!(r.new, 0);
    let (kind2, sure2): (String, i16) = sqlx::query_as(
        "SELECT suggested_type, confidence FROM discovered_devices WHERE org_id = $1",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!((kind2.as_str(), sure2), ("switch", sure));

    // Two cheap devices with the all-zero engine ID stay two devices.
    let cheap = |ip: &str, mac: &str| {
        host(json!({
            "ip": ip,
            "macs": [{ "mac": mac, "via": "neighbour" }],
            "l2_adjacent": true,
            "snmp": { "engine_id": "0000000000", "sys_descr": "IP camera" }
        }))
    };
    let r = scan(
        &pools,
        org,
        &[
            cheap("10.1.0.50", "00:1b:2c:00:00:50"),
            cheap("10.1.0.51", "00:1b:2c:00:00:51"),
        ],
        CreateMissing::Review,
    )
    .await;
    assert_eq!(r.new, 2, "{r:?}");
    let engines: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM discovered_devices WHERE org_id = $1 AND snmp_engine_id = '0000000000'",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(engines, 0, "a placeholder engine ID isn't kept");
}
