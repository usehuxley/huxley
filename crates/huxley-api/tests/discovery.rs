//! Network discovery's API against a real PostgreSQL (ADR-158): who may
//! see found devices and decide on them, approve (new asset or merged),
//! ignore and restore, bulk decisions, and an asset's Network card.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "discovery api passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    owner: String,
}

async fn org(pools: &TestPools, parent: Uuid, kind: huxley_orgs::OrgKind, name: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = huxley_orgs::create(&mut tx, &ctx, parent, kind, &unique(name))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    id
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(&pools).await;
    // The module is instance-wide: switch it on (other tests may have too).
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "servicedesk", "cmdb"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(
        &pools,
        root,
        huxley_orgs::OrgKind::Provider,
        "Discovery MSP",
    )
    .await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    Some(Setup {
        pools,
        app,
        provider,
        owner,
    })
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("disc").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Desk User", PASSWORD)
        .await
        .unwrap();
    match role_at {
        None => huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap(),
        Some((role, org)) => {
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
    (u.id, email)
}

async fn login(app: &axum::Router, email: &str) -> String {
    huxley_testkit::sign_in(app, email, PASSWORD).await
}

impl Setup {
    async fn call(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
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
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ok(&self, cookie: &str, method: &str, uri: &str, body: Option<Value>) -> Value {
        let (status, value) = self.call(cookie, method, uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {value}");
        value
    }
}

/// A found device waiting for review at `org`.
async fn found(pools: &TestPools, org: Uuid, name: &str, ip: &str, mac: &str, ty: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO discovered_devices (id, org_id, display_name, ips, primary_mac, suggested_type, confidence, vendor) \
         VALUES ($1, $2, $3, ARRAY[$4::inet], $5::macaddr, $6, 85, 'Ubiquiti Inc')",
    )
    .bind(id)
    .bind(org)
    .bind(name)
    .bind(ip)
    .bind(mac)
    .bind(ty)
    .execute(&pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO discovered_device_macs (device_id, org_id, mac, universal, via) VALUES ($1, $2, $3::macaddr, true, 'neighbour')",
    )
    .bind(id)
    .bind(org)
    .bind(mac)
    .execute(&pools.owner)
    .await
    .unwrap();
    id
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, request by request
async fn found_devices_are_reviewed_by_the_people_who_may() {
    let Some(s) = setup().await else { return };
    let client = org(
        &s.pools,
        s.provider,
        huxley_orgs::OrgKind::Client,
        "Discovery client",
    )
    .await;
    let elsewhere = org(
        &s.pools,
        s.provider,
        huxley_orgs::OrgKind::Client,
        "Other client",
    )
    .await;
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let reader = login(
        &s.app,
        &user(&s.pools, Some(("read_only", s.provider))).await.1,
    )
    .await;
    let outsider = login(
        &s.app,
        &user(&s.pools, Some(("technician", elsewhere))).await.1,
    )
    .await;

    let ap = found(
        &s.pools,
        client,
        "U6-Pro",
        "10.9.0.10",
        "78:45:58:00:00:01",
        "access_point",
    )
    .await;
    let sw = found(
        &s.pools,
        client,
        "USW-24",
        "10.9.0.2",
        "78:45:58:00:00:02",
        "switch",
    )
    .await;
    let cam = found(
        &s.pools,
        client,
        "Camera",
        "10.9.0.40",
        "78:45:58:00:00:03",
        "camera",
    )
    .await;
    let tv = found(
        &s.pools,
        client,
        "Lobby TV",
        "10.9.0.50",
        "78:45:58:00:00:04",
        "unknown_device",
    )
    .await;

    // Readers see them; outsiders don't.
    let list = s
        .ok(
            &reader,
            "GET",
            &format!("/api/v1/discovery/devices?status=new&orgId={client}"),
            None,
        )
        .await;
    assert_eq!(list["items"].as_array().unwrap().len(), 4, "{list}");
    assert_eq!(list["counts"]["new"], 4);
    assert!(
        !list["items"][0]["ips"][0].as_str().unwrap().contains('/'),
        "{list}"
    );
    // The owner sees them too.
    let all = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/discovery/devices?orgId={client}"),
            None,
        )
        .await;
    assert_eq!(all["counts"]["new"], 4);
    let list = s
        .ok(
            &reader,
            "GET",
            &format!("/api/v1/discovery/devices?type=switch&orgId={client}"),
            None,
        )
        .await;
    assert_eq!(list["items"][0]["id"], json!(sw), "{list}");
    let list = s
        .ok(&outsider, "GET", "/api/v1/discovery/devices", None)
        .await;
    assert_eq!(list["items"], json!([]));
    let (status, _) = s
        .call(
            &outsider,
            "GET",
            &format!("/api/v1/discovery/devices/{ap}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(
            &outsider,
            "POST",
            &format!("/api/v1/discovery/devices/{ap}/approve"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Readers can't decide.
    let (status, _) = s
        .call(
            &reader,
            "POST",
            &format!("/api/v1/discovery/devices/{ap}/approve"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Approve as the suggested type: a new asset at the device's
    // organization.
    let device = s
        .ok(
            &tech,
            "GET",
            &format!("/api/v1/discovery/devices/{ap}"),
            None,
        )
        .await;
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("/api/v1/discovery/devices/{ap}/approve"),
            Some(json!({ "version": device["version"].as_i64().unwrap() + 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let approved = s
        .ok(
            &tech,
            "POST",
            &format!("/api/v1/discovery/devices/{ap}/approve"),
            Some(json!({ "version": device["version"] })),
        )
        .await;
    assert_eq!(approved["status"], "approved");
    let asset_id = approved["assetId"].as_str().unwrap().to_owned();
    let asset = s
        .ok(&tech, "GET", &format!("/api/v1/assets/{asset_id}"), None)
        .await;
    assert_eq!(asset["orgId"], json!(client));
    assert_eq!(asset["name"], "U6-Pro");
    assert_eq!(asset["attributes"]["ip_address"], "10.9.0.10");

    // Its Network card.
    let network = s
        .ok(
            &reader,
            "GET",
            &format!("/api/v1/assets/{asset_id}/network"),
            None,
        )
        .await;
    assert_eq!(network["devices"][0]["id"], json!(ap));
    assert_eq!(
        network["identifiers"][0]["value"], "78:45:58:00:00:01",
        "{network}"
    );
    let (status, _) = s
        .call(
            &outsider,
            "GET",
            &format!("/api/v1/assets/{asset_id}/network"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Merge into an existing asset; unknown types are refused.
    let existing = s
        .ok(&tech, "POST", "/api/v1/assets",
            Some(json!({ "orgId": client, "typeId": switch_type(&s.pools).await, "name": "Core switch" })))
        .await;
    let (status, problem) = s
        .call(
            &tech,
            "POST",
            &format!("/api/v1/discovery/devices/{sw}/approve"),
            Some(json!({ "typeKey": "spaceship" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let merged = s
        .ok(
            &tech,
            "POST",
            &format!("/api/v1/discovery/devices/{sw}/approve"),
            Some(json!({ "mergeInto": existing["id"] })),
        )
        .await;
    assert_eq!(merged["assetId"], existing["id"]);
    let asset = s
        .ok(
            &tech,
            "GET",
            &format!("/api/v1/assets/{}", existing["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(asset["name"], "Core switch");
    assert_eq!(asset["attributes"]["mac_address"], "78:45:58:00:00:02");

    // Ignore with a reason, restore.
    let ignored = s
        .ok(
            &tech,
            "POST",
            &format!("/api/v1/discovery/devices/{tv}/ignore"),
            Some(json!({ "reason": "Lobby TV" })),
        )
        .await;
    assert_eq!(ignored["status"], "ignored");
    assert_eq!(ignored["ignoredReason"], "Lobby TV");
    let restored = s
        .ok(
            &tech,
            "POST",
            &format!("/api/v1/discovery/devices/{tv}/restore"),
            None,
        )
        .await;
    assert_eq!(restored["status"], "new");

    // Bulk: what can be done is; the rest is listed.
    let bulk = s
        .ok(
            &tech,
            "POST",
            "/api/v1/discovery/devices/bulk",
            Some(json!({ "ids": [cam, tv, ap, Uuid::now_v7()], "action": "approve" })),
        )
        .await;
    assert_eq!(bulk["done"].as_array().unwrap().len(), 2, "{bulk}");
    assert_eq!(bulk["problems"].as_array().unwrap().len(), 2, "{bulk}");
    let (status, _) = s
        .call(
            &tech,
            "POST",
            "/api/v1/discovery/devices/bulk",
            Some(json!({ "ids": [cam], "action": "explode" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let list = s
        .ok(
            &reader,
            "GET",
            &format!("/api/v1/discovery/devices?orgId={client}"),
            None,
        )
        .await;
    assert_eq!(list["counts"]["new"], 0, "{list}");
    assert_eq!(list["counts"]["approved"], 4, "{list}");

    // Decisions are audited.
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE org_id = $1 AND action LIKE 'discovery.device_%'",
    )
    .bind(client)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert!(audits >= 6, "{audits}");
}

async fn switch_type(pools: &TestPools) -> Uuid {
    sqlx::query_scalar("SELECT id FROM cmdb_asset_types WHERE key = 'switch'")
        .fetch_one(&pools.owner)
        .await
        .unwrap()
}

/// The topology map: devices, links and ghosts for a client, for the people
/// who may read discovery there; an asset's Network card says what it's
/// connected to.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, request by request
async fn the_topology_map_is_read_by_the_people_who_may() {
    let Some(s) = setup().await else { return };
    let client = org(
        &s.pools,
        s.provider,
        huxley_orgs::OrgKind::Client,
        "Topology client",
    )
    .await;
    let elsewhere = org(
        &s.pools,
        s.provider,
        huxley_orgs::OrgKind::Client,
        "Other topology client",
    )
    .await;
    let reader = login(
        &s.app,
        &user(&s.pools, Some(("read_only", s.provider))).await.1,
    )
    .await;
    let outsider = login(
        &s.app,
        &user(&s.pools, Some(("technician", elsewhere))).await.1,
    )
    .await;
    let sw = found(
        &s.pools,
        client,
        "SW-D6",
        "10.7.0.2",
        "00:1b:2c:07:00:02",
        "switch",
    )
    .await;
    let ap = found(
        &s.pools,
        client,
        "AP-D6",
        "10.7.0.3",
        "78:45:58:07:00:03",
        "access_point",
    )
    .await;
    for (b, mac, port) in [
        (Some(ap), None, "Gi1/0/12"),
        (None, Some("00:80:77:07:00:99"), "Gi1/0/9"),
    ] {
        sqlx::query(
            "INSERT INTO network_links (id, org_id, a_device, a_port, b_device, b_mac, via, vlan) \
             VALUES ($1, $2, $3, $4, $5, $6::macaddr, 'fdb', 20)",
        )
        .bind(Uuid::now_v7())
        .bind(client)
        .bind(sw)
        .bind(port)
        .bind(b)
        .bind(mac)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    }

    let map = s
        .ok(
            &reader,
            "GET",
            &format!("/api/v1/discovery/topology?orgId={client}"),
            None,
        )
        .await;
    let nodes = map["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 3, "{map}");
    let ghost = nodes.iter().find(|n| n["status"] == "ghost").unwrap();
    assert_eq!(ghost["id"], "mac:00:80:77:07:00:99");
    assert_eq!(ghost["mac"], "00:80:77:07:00:99");
    let links = map["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    let to_ap = links
        .iter()
        .find(|l| l["target"] == json!(ap.to_string()))
        .unwrap();
    assert_eq!(
        (
            to_ap["source"].clone(),
            to_ap["sourcePort"].clone(),
            to_ap["vlan"].clone()
        ),
        (json!(sw.to_string()), json!("Gi1/0/12"), json!(20))
    );
    let (status, _) = s
        .call(
            &outsider,
            "GET",
            &format!("/api/v1/discovery/topology?orgId={client}"),
            None,
        )
        .await;
    assert!(!status.is_success(), "{status}");

    // Approved, the access point's Network card says where it's plugged in.
    let approved = s
        .ok(
            &s.owner,
            "POST",
            &format!("/api/v1/discovery/devices/{ap}/approve"),
            Some(json!({})),
        )
        .await;
    let asset_id = approved["assetId"].as_str().unwrap().to_owned();
    let network = s
        .ok(
            &reader,
            "GET",
            &format!("/api/v1/assets/{asset_id}/network"),
            None,
        )
        .await;
    let c = &network["connections"][0];
    assert_eq!(
        (
            c["name"].clone(),
            c["remotePort"].clone(),
            c["vlan"].clone(),
            c["via"].clone()
        ),
        (json!("SW-D6"), json!("Gi1/0/12"), json!(20), json!("fdb")),
        "{network}"
    );
    // With the switch approved too, discovery relates them. Someone deletes
    // that relationship: it stays deleted, and the map lists the block.
    s.ok(
        &s.owner,
        "POST",
        &format!("/api/v1/discovery/devices/{sw}/approve"),
        Some(json!({})),
    )
    .await;
    let rel: Uuid = sqlx::query_scalar(
        "SELECT id FROM cmdb_relationships WHERE org_id = $1 AND kind = 'connects_to' AND source = 'huxley_discovery'",
    )
    .bind(client)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/asset-relationships/{rel}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let map = s
        .ok(
            &reader,
            "GET",
            &format!("/api/v1/discovery/topology?orgId={client}"),
            None,
        )
        .await;
    let block = map["blocked"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(map["blocked"][0]["source"], "huxley_discovery");
    let to_ap = map["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["target"] == json!(ap.to_string()))
        .unwrap();
    assert_eq!(to_ap["blocked"], true);
    // Allowing it again takes asset:write there; then it's back at once.
    let uri = format!("/api/v1/discovery/topology/blocks/{block}");
    let (status, _) = s.call(&reader, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s.call(&outsider, "DELETE", &uri, None).await;
    assert!(!status.is_success(), "{status}");
    let (status, _) = s.call(&s.owner, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let back: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cmdb_relationships WHERE org_id = $1 AND kind = 'connects_to' AND source = 'huxley_discovery'",
    )
    .bind(client)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(back, 1);
    let (status, _) = s.call(&s.owner, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
