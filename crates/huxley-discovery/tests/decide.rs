//! The review queue's decisions against a real PostgreSQL: approve makes an
//! asset of the suggested (or chosen) type that later scans keep up to date,
//! merge keeps the asset's own values, ignore and restore, versions, and
//! RLS keeping other organizations' devices and assets out of reach.

use huxley_agent_proto::discovery::Host;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_discovery::DiscoveryError;
use huxley_discovery::decide::{self, ApproveInput, IgnoreInput};
use huxley_discovery::reconcile::{self, CreateMissing, ScanRef};
use serde_json::{Value as Json, json};
use uuid::Uuid;

fn host(v: Json) -> Host {
    serde_json::from_value(v).unwrap()
}

async fn client(pools: &TestPools) -> Uuid {
    let root = ensure_root(pools).await;
    let org = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
    )
    .bind(org)
    .bind(root)
    .bind(unique("Review client"))
    .execute(&pools.owner)
    .await
    .unwrap();
    org
}

async fn scan(pools: &TestPools, org: Uuid, hosts: &[Host]) {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO discovery_scans (id, org_id, source, status) VALUES ($1, $2, 'agent', 'succeeded')")
        .bind(id)
        .bind(org)
        .execute(&pools.owner)
        .await
        .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    reconcile::reconcile(
        &mut tx,
        &RequestContext::system(Via::Workflow),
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
}

async fn device_id(pools: &TestPools, org: Uuid, ip: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM discovered_devices WHERE org_id = $1 AND $2::inet = ANY(ips)",
    )
    .bind(org)
    .bind(ip)
    .fetch_one(&pools.owner)
    .await
    .unwrap()
}

async fn as_org<T>(
    pools: &TestPools,
    org: Uuid,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, DiscoveryError>,
) -> Result<T, DiscoveryError> {
    let mut tx = begin_scoped(&pools.app, &OrgScope::Orgs(vec![org]))
        .await
        .unwrap();
    let r = f(&mut tx).await;
    if r.is_ok() {
        tx.commit().await.unwrap();
    }
    r
}

async fn asset_row(pools: &TestPools, id: Uuid) -> (String, String, Json, Json) {
    sqlx::query_as(
        "SELECT a.name, t.key, a.attributes, a.field_sources FROM assets a JOIN cmdb_asset_types t ON t.id = a.type_id WHERE a.id = $1",
    )
    .bind(id)
    .fetch_one(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, decision by decision
async fn reviewing_found_devices() {
    let Some(pools) = pools().await else { return };
    let org = client(&pools).await;
    let other = client(&pools).await;
    let ctx = RequestContext::system(Via::Workflow);

    let ups_json = json!({ "ip": "10.1.0.20", "macs": [{ "mac": "00:c0:b7:11:22:33", "via": "neighbour" }],
        "l2_adjacent": true,
        "snmp": { "sys_descr": "APC Web/SNMP Management Card", "sys_object_id": "1.3.6.1.4.1.318.1.3.27",
                  "sys_name": "ups-01", "ups": { "model": "Smart-UPS 1500", "firmware": "UPS 09.3" } } });
    let ups = host(ups_json.clone());
    let switch = host(
        json!({ "ip": "10.1.0.2", "macs": [{ "mac": "70:10:6f:aa:bb:01", "via": "neighbour" }],
        "l2_adjacent": true,
        "snmp": { "sys_descr": "Aruba JL675A 6100 48G Switch", "sys_object_id": "1.3.6.1.4.1.47196.4.1.1.1.200",
                  "sys_name": "core-sw", "sys_services": 6 } }),
    );
    let phone = host(
        json!({ "ip": "10.1.0.77", "macs": [{ "mac": "da:a1:19:00:00:01", "via": "neighbour" }],
        "l2_adjacent": true }),
    );
    scan(&pools, org, &[ups, switch, phone.clone()]).await;
    let ups_dev = device_id(&pools, org, "10.1.0.20").await;
    let switch_dev = device_id(&pools, org, "10.1.0.2").await;
    let phone_dev = device_id(&pools, org, "10.1.0.77").await;

    // Another organization can't see or decide on these devices.
    let hidden = as_org(&pools, other, async |tx| {
        decide::approve(tx, &ctx, ups_dev, &ApproveInput::default()).await
    })
    .await;
    assert!(
        matches!(hidden, Err(DiscoveryError::NotFound)),
        "{hidden:?}"
    );

    // A stale version is refused.
    let stale = as_org(&pools, org, async |tx| {
        decide::approve(
            tx,
            &ctx,
            ups_dev,
            &ApproveInput {
                version: Some(99),
                ..ApproveInput::default()
            },
        )
        .await
    })
    .await;
    assert!(
        matches!(stale, Err(DiscoveryError::VersionConflict)),
        "{stale:?}"
    );

    // Approve: an asset of the suggested type, with discovery's values.
    let approved = as_org(&pools, org, async |tx| {
        decide::approve(tx, &ctx, ups_dev, &ApproveInput::default()).await
    })
    .await
    .unwrap();
    assert_eq!(approved.status, "approved");
    let ups_asset = approved.asset_id.unwrap();
    let (name, key, attrs, sources) = asset_row(&pools, ups_asset).await;
    assert_eq!(key, "ups");
    assert_eq!(name, "ups-01");
    assert_eq!(attrs["ip_address"], "10.1.0.20");
    assert_eq!(attrs["mac_address"], "00:c0:b7:11:22:33");
    assert_eq!(sources["attributes.ip_address"], "huxley_discovery");
    let ident: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cmdb_asset_identifiers WHERE asset_id = $1 AND kind = 'mac' AND value = '00:c0:b7:11:22:33'",
    )
    .bind(ups_asset)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(ident, 1);
    // Approving again is refused.
    let again = as_org(&pools, org, async |tx| {
        decide::approve(tx, &ctx, ups_dev, &ApproveInput::default()).await
    })
    .await;
    assert!(
        matches!(again, Err(DiscoveryError::Invalid(_))),
        "{again:?}"
    );

    // Merge: into an existing asset; its own values stay.
    let existing = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO assets (id, org_id, type_id, name, serial_number, hostname, attributes, field_sources) \
         SELECT $1, $2, t.id, 'Core Switch', '', '', '{\"ip_address\": \"10.1.0.2\"}', \
                '{\"name\": \"manual\", \"attributes.ip_address\": \"manual\"}' FROM cmdb_asset_types t WHERE t.key = 'switch'",
    )
    .bind(existing)
    .bind(org)
    .execute(&pools.owner)
    .await
    .unwrap();
    let foreign = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO assets (id, org_id, type_id, name, serial_number, hostname) \
         SELECT $1, $2, t.id, 'Theirs', '', '' FROM cmdb_asset_types t WHERE t.key = 'switch'",
    )
    .bind(foreign)
    .bind(other)
    .execute(&pools.owner)
    .await
    .unwrap();
    let cross = as_org(&pools, org, async |tx| {
        decide::approve(
            tx,
            &ctx,
            switch_dev,
            &ApproveInput {
                merge_into: Some(foreign),
                ..ApproveInput::default()
            },
        )
        .await
    })
    .await;
    assert!(
        matches!(cross, Err(DiscoveryError::Invalid(_))),
        "{cross:?}"
    );
    let merged = as_org(&pools, org, async |tx| {
        decide::approve(
            tx,
            &ctx,
            switch_dev,
            &ApproveInput {
                merge_into: Some(existing),
                ..ApproveInput::default()
            },
        )
        .await
    })
    .await
    .unwrap();
    assert_eq!(merged.asset_id, Some(existing));
    let (name, _, attrs, sources) = asset_row(&pools, existing).await;
    assert_eq!(name, "Core Switch");
    assert_eq!(sources["name"], "manual");
    assert_eq!(attrs["mac_address"], "70:10:6f:aa:bb:01");

    // Ignore, with a reason; then restore to review.
    let ignored = as_org(&pools, org, async |tx| {
        decide::ignore(
            tx,
            &ctx,
            phone_dev,
            &IgnoreInput {
                reason: Some("Guest phone".into()),
                version: None,
            },
        )
        .await
    })
    .await
    .unwrap();
    assert_eq!(ignored.status, "ignored");
    assert_eq!(ignored.ignored_reason.as_deref(), Some("Guest phone"));
    // A rescan leaves it ignored.
    scan(&pools, org, &[phone]).await;
    let status: String = sqlx::query_scalar("SELECT status FROM discovered_devices WHERE id = $1")
        .bind(phone_dev)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(status, "ignored");
    let restored = as_org(&pools, org, async |tx| {
        decide::restore(tx, &ctx, phone_dev).await
    })
    .await
    .unwrap();
    assert_eq!(restored.status, "new");
    // Approve as a chosen type.
    let chosen = as_org(&pools, org, async |tx| {
        decide::approve(
            tx,
            &ctx,
            phone_dev,
            &ApproveInput {
                type_key: Some("voip_phone".into()),
                ..ApproveInput::default()
            },
        )
        .await
    })
    .await
    .unwrap();
    let (_, key, _, _) = asset_row(&pools, chosen.asset_id.unwrap()).await;
    assert_eq!(key, "voip_phone");

    // An approved device's asset is updated by later scans.
    let mut newer = ups_json;
    newer["snmp"]["ups"]["firmware"] = json!("UPS 10.1");
    scan(&pools, org, &[host(newer)]).await;
    let (_, _, attrs, _) = asset_row(&pools, ups_asset).await;
    assert_eq!(attrs["firmware"], "UPS 10.1");

    // Ignoring an approved device keeps its asset; approving it again
    // brings it back as that asset.
    as_org(&pools, org, async |tx| {
        decide::ignore(tx, &ctx, ups_dev, &IgnoreInput::default()).await
    })
    .await
    .unwrap();
    let back = as_org(&pools, org, async |tx| {
        decide::approve(tx, &ctx, ups_dev, &ApproveInput::default()).await
    })
    .await
    .unwrap();
    assert_eq!(back.status, "approved");
    assert_eq!(back.asset_id, Some(ups_asset));

    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE org_id = $1 AND event_type = 'discovery.device_approved'",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(events, 3);
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE org_id = $1 AND action LIKE 'discovery.device_%'",
    )
    .bind(org)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(audits >= 6, "{audits}");
}
