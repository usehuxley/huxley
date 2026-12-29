//! Topology against a real PostgreSQL (ADR-158 §6 step 6): scans store
//! links from LLDP and forwarding tables, approving devices mirrors the
//! links between assets into the CMDB (never touching a relationship
//! someone made by hand), a rescan moves and resolves links, and stale
//! links stop being mirrored. A relationship someone deletes stays
//! deleted until it's allowed again, and the changes are audited.

use huxley_agent_proto::discovery::Host;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_discovery::decide::{self, ApproveInput};
use huxley_discovery::reconcile::{self, CreateMissing, Reconciled, ScanRef};
use huxley_discovery::topology;
use serde_json::{Value as Json, json};
use uuid::Uuid;

const CORE: &str = "00:1b:2c:d6:00:02";
const ACCESS: &str = "00:1b:2c:d6:00:03";
const PC: &str = "00:50:56:d6:00:10";
const ROUTER: &str = "00:1b:2c:d6:00:01";
const PRINTER: &str = "00:80:77:d6:00:99";

fn host(v: Json) -> Host {
    serde_json::from_value(v).unwrap()
}

/// The network: a core and an access switch linked over LLDP, the router
/// on the core, the PC on `pc_port` of the access switch, and the printer
/// on Gi1/0/9 (answering itself only when `printer` is set).
fn network(pc_port: &str, printer: bool) -> Vec<Host> {
    let mut hosts = vec![
        host(
            json!({ "ip": "10.66.0.2", "macs": [{ "mac": CORE, "via": "neighbour" }], "l2_adjacent": true,
            "snmp": { "engine_id": "800000090300d6000002", "sys_name": "core-d6",
                "lldp": [{ "local_port": "Gi1/0/48", "chassis_id": ACCESS, "port_id": "Gi1/0/1", "caps": ["bridge"] }],
                "fdb": [{ "mac": ACCESS, "port": "Gi1/0/48" }, { "mac": PC, "port": "Gi1/0/48" },
                        { "mac": ROUTER, "port": "Gi1/0/1", "vlan": 1 }] } }),
        ),
        host(
            json!({ "ip": "10.66.0.3", "macs": [{ "mac": ACCESS, "via": "neighbour" }], "l2_adjacent": true,
            "snmp": { "engine_id": "800000090300d6000003", "sys_name": "access-d6",
                "lldp": [{ "local_port": "Gi1/0/1", "chassis_id": CORE, "port_id": "Gi1/0/48", "caps": ["bridge", "router"] }],
                "fdb": [{ "mac": CORE, "port": "Gi1/0/1" }, { "mac": PC, "port": pc_port, "vlan": 20 },
                        { "mac": PRINTER, "port": "Gi1/0/9", "vlan": 20 }] } }),
        ),
        host(
            json!({ "ip": "10.66.0.10", "hostname": "pc-d6", "macs": [{ "mac": PC, "via": "neighbour" }], "l2_adjacent": true }),
        ),
        host(
            json!({ "ip": "10.66.0.1", "hostname": "gw-d6", "macs": [{ "mac": ROUTER, "via": "neighbour" }], "l2_adjacent": true }),
        ),
    ];
    if printer {
        hosts.push(host(json!({ "ip": "10.66.0.99", "hostname": "prn-d6",
            "macs": [{ "mac": PRINTER, "via": "neighbour" }], "l2_adjacent": true, "open_tcp": [9100] })));
    }
    hosts
}

async fn scan(pools: &TestPools, org: Uuid, hosts: &[Host]) -> Reconciled {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO discovery_scans (id, org_id, source, status) VALUES ($1, $2, 'agent', 'succeeded')")
        .bind(id)
        .bind(org)
        .execute(&pools.owner)
        .await
        .unwrap();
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
        CreateMissing::Review,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    r
}

async fn device(pools: &TestPools, org: Uuid, mac: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT device_id FROM discovered_device_macs WHERE org_id = $1 AND mac = $2::macaddr",
    )
    .bind(org)
    .bind(mac)
    .fetch_one(&pools.owner)
    .await
    .unwrap()
}

async fn approve(pools: &TestPools, id: Uuid, merge_into: Option<Uuid>) -> Uuid {
    let ctx = RequestContext::system(Via::Workflow);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let d = decide::approve(
        &mut tx,
        &ctx,
        id,
        &ApproveInput {
            type_key: None,
            merge_into,
            version: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    d.asset_id.unwrap()
}

/// `(from, to, source, details)` of the org's `connects_to` relationships.
async fn relationships(
    pools: &TestPools,
    org: Uuid,
) -> Vec<(Uuid, Uuid, Option<String>, Option<Json>)> {
    sqlx::query_as(
        "SELECT from_id, to_id, source, details FROM cmdb_relationships \
          WHERE org_id = $1 AND kind = 'connects_to' ORDER BY created_at, id",
    )
    .bind(org)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

/// `(a, a_port, b, via)` of the org's links.
async fn links(pools: &TestPools, org: Uuid) -> Vec<(Uuid, Option<String>, Option<Uuid>, String)> {
    sqlx::query_as(
        "SELECT a_device, a_port, b_device, via FROM network_links WHERE org_id = $1 ORDER BY a_port, via",
    )
    .bind(org)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, scan by scan
async fn links_are_built_mirrored_and_kept_up_to_date() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let org = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(org)
    .bind(root)
    .bind(unique("Topology client"))
    .execute(&pools.owner)
    .await
    .unwrap();

    // The first scan: five links, one of them to a MAC no device has.
    let r = scan(&pools, org, &network("Gi1/0/5", false)).await;
    assert_eq!(r.found, 4, "{r:?}");
    assert_eq!(r.links, 5, "{:?}", links(&pools, org).await);
    let (core, access, pc, router) = (
        device(&pools, org, CORE).await,
        device(&pools, org, ACCESS).await,
        device(&pools, org, PC).await,
        device(&pools, org, ROUTER).await,
    );
    let all = links(&pools, org).await;
    assert!(all.contains(&(core, Some("Gi1/0/48".into()), Some(access), "lldp".into())));
    assert!(all.contains(&(access, Some("Gi1/0/1".into()), Some(core), "lldp".into())));
    assert!(all.contains(&(core, Some("Gi1/0/1".into()), Some(router), "fdb".into())));
    assert!(all.contains(&(access, Some("Gi1/0/5".into()), Some(pc), "fdb".into())));
    assert!(all.contains(&(access, Some("Gi1/0/9".into()), None, "fdb".into())));
    // Nothing is in the CMDB until devices are assets.
    assert_eq!(relationships(&pools, org).await, vec![]);

    // Approving the switches mirrors their link, once for both ways round.
    let core_asset = approve(&pools, core, None).await;
    let access_asset = approve(&pools, access, None).await;
    let rel = relationships(&pools, org).await;
    assert_eq!(rel.len(), 1, "{rel:?}");
    let (from, to, source, details) = &rel[0];
    assert_eq!((*from, *to), (core_asset, access_asset));
    assert_eq!(source.as_deref(), Some("huxley_discovery"));
    assert_eq!(
        details.as_ref().unwrap(),
        &json!({ "fromPort": "Gi1/0/48", "toPort": "Gi1/0/1", "vlan": null, "via": "lldp" })
    );

    // Someone relates the PC's asset to the access switch by hand first:
    // approving the PC into it leaves theirs as it is.
    let pc_asset = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO assets (id, org_id, type_id, name) SELECT $1, $2, t.id, 'PC D6' FROM cmdb_asset_types t WHERE t.key = 'workstation'",
    )
    .bind(pc_asset)
    .bind(org)
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmdb_relationships (id, org_id, from_id, to_id, kind) VALUES ($1, $2, $3, $4, 'connects_to')",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(pc_asset)
    .bind(access_asset)
    .execute(&pools.owner)
    .await
    .unwrap();
    approve(&pools, pc, Some(pc_asset)).await;
    let rel = relationships(&pools, org).await;
    assert_eq!(rel.len(), 2, "{rel:?}");
    assert_eq!(
        rel[1],
        (pc_asset, access_asset, None, None),
        "the manual one, untouched"
    );

    // The rescan: the PC moved to Gi1/0/7 and the printer answered itself.
    let r = scan(&pools, org, &network("Gi1/0/7", true)).await;
    assert_eq!(r.links, 5);
    let printer = device(&pools, org, PRINTER).await;
    let all = links(&pools, org).await;
    assert!(all.contains(&(access, Some("Gi1/0/7".into()), Some(pc), "fdb".into())));
    assert!(all.contains(&(access, Some("Gi1/0/9".into()), Some(printer), "fdb".into())));
    assert!(
        !all.iter().any(|l| l.1.as_deref() == Some("Gi1/0/5")),
        "the old port"
    );
    assert!(!all.iter().any(|l| l.2.is_none()), "the ghost resolved");

    // The map: every device, every link, no ghosts left.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let map = topology::map(&mut tx, org, None).await.unwrap();
    assert_eq!(map.nodes.len(), 5);
    assert_eq!(map.links.len(), 5);
    assert!(map.nodes.iter().all(|n| n.status != "ghost"));
    // The PC's asset: connected to the access switch's Gi1/0/7, VLAN 20.
    let c = topology::connections(&mut tx, pc_asset).await.unwrap();
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(
        (c[0].asset_id, c[0].remote_port.as_deref(), c[0].vlan),
        (Some(access_asset), Some("Gi1/0/7"), Some(20))
    );
    // The access switch's: the core, the PC and the printer.
    assert_eq!(
        topology::connections(&mut tx, access_asset)
            .await
            .unwrap()
            .len(),
        3
    );
    tx.commit().await.unwrap();

    // Links not seen for a week stop being mirrored.
    sqlx::query("UPDATE network_links SET last_seen = now() - interval '8 days' WHERE org_id = $1 AND via = 'lldp'")
        .bind(org)
        .execute(&pools.owner)
        .await
        .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    topology::mirror(&mut tx, &RequestContext::system(Via::Workflow), org, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let rel = relationships(&pools, org).await;
    assert_eq!(
        rel,
        vec![(pc_asset, access_asset, None, None)],
        "only the manual one"
    );
}

/// `(details)` of the org's `discovery.relationships_changed` records,
/// oldest first.
async fn changes(pools: &TestPools, org: Uuid) -> Vec<Json> {
    sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE org_id = $1 AND action = 'discovery.relationships_changed' \
          ORDER BY occurred_at, id",
    )
    .bind(org)
    .fetch_all(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, step by step
async fn deleted_relationships_stay_deleted_until_allowed_again() {
    let Some(pools) = pools().await else { return };
    let root = ensure_root(&pools).await;
    let org = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(org)
    .bind(root)
    .bind(unique("Topology blocks client"))
    .execute(&pools.owner)
    .await
    .unwrap();
    scan(&pools, org, &network("Gi1/0/5", false)).await;
    let core_asset = approve(&pools, device(&pools, org, CORE).await, None).await;
    let access_asset = approve(&pools, device(&pools, org, ACCESS).await, None).await;
    let rel = relationships(&pools, org).await;
    assert_eq!(rel.len(), 1, "{rel:?}");

    // The approval that related them is in the audit log, by name.
    let audited = changes(&pools, org).await;
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0]["added"], 1);
    assert_eq!(audited[0]["removed"], 0);
    assert_eq!(audited[0]["changes"][0]["change"], "added");
    assert_eq!(audited[0]["changes"][0]["fromId"], json!(core_asset));
    assert_eq!(audited[0]["changes"][0]["toId"], json!(access_asset));
    assert!(audited[0]["changes"][0]["toName"].is_string());

    // Someone deletes it: a block is kept, and a rescan that sees the same
    // link doesn't add it back (and audits nothing: nothing changed).
    let id: Uuid = sqlx::query_scalar(
        "SELECT id FROM cmdb_relationships WHERE org_id = $1 AND kind = 'connects_to'",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    let ctx = RequestContext::system(Via::Workflow);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_cmdb::relationships::remove(&mut tx, &ctx, id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let r = scan(&pools, org, &network("Gi1/0/5", false)).await;
    assert_eq!(r.links, 5);
    assert_eq!(relationships(&pools, org).await, vec![]);
    assert_eq!(changes(&pools, org).await.len(), 1);

    // The map still shows the link, marked, and lists the block.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let map = topology::map(&mut tx, org, None).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(map.blocked.len(), 1, "{:?}", map.blocked);
    let block = &map.blocked[0];
    assert_eq!(
        (block.a_id, block.b_id),
        (core_asset.min(access_asset), core_asset.max(access_asset))
    );
    assert_eq!(block.source, "huxley_discovery");
    assert_eq!(
        map.links.iter().filter(|l| l.blocked).count(),
        2,
        "the LLDP link, seen from both switches"
    );
    assert!(map.links.iter().any(|l| !l.blocked));

    // A manual relationship deleted leaves no block.
    let manual = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO cmdb_relationships (id, org_id, from_id, to_id, kind) VALUES ($1, $2, $3, $4, 'depends_on')",
    )
    .bind(manual)
    .bind(org)
    .bind(core_asset)
    .bind(access_asset)
    .execute(&pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_cmdb::relationships::remove(&mut tx, &ctx, manual)
        .await
        .unwrap();
    let blocks = huxley_cmdb::relationships::blocks(&mut tx, org, "huxley_discovery")
        .await
        .unwrap();
    assert_eq!(blocks.len(), 1);

    // Allowed again: the next mirror relates them, and says so.
    huxley_cmdb::relationships::unblock(&mut tx, &ctx, block.id)
        .await
        .unwrap();
    let m = topology::mirror(&mut tx, &ctx, org, None).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(m.added, vec![(core_asset, access_asset)]);
    assert_eq!(m.blocked, 0);
    assert_eq!(relationships(&pools, org).await.len(), 1);
    let audited = changes(&pools, org).await;
    assert_eq!(audited.len(), 2, "{audited:?}");
    assert_eq!(audited[1]["added"], 1);
}
