//! Network discovery imports (ADR-158, D7) run as shipped against a real
//! PostgreSQL: the network discovery pack's Import DHCP leases workflow
//! with the agent steps mocked (the script's output recorded from a
//! Windows DHCP server), and the `UniFi` and Meraki packs against mock APIs
//! on localhost answering with recorded responses. Each feeds
//! `core.discovery.ingest`, so the devices, their types, MACs and links
//! are checked in the tables.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::IntoResponse;
use axum::routing::get;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::store;
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

const UNIFI_SPEC: &str = include_str!("../../../packs/unifi/integrations/unifi.yaml");
const UNIFI_OVERLAY: &str = include_str!("../../../packs/unifi/integrations/unifi.overlay.json");
const UNIFI_IMPORT: &str = include_str!("../../../packs/unifi/workflows/unifi-import-devices.yaml");
const MERAKI_SPEC: &str = include_str!("../../../packs/meraki/integrations/meraki.yaml");
const MERAKI_OVERLAY: &str = include_str!("../../../packs/meraki/integrations/meraki.overlay.json");
const MERAKI_IMPORT: &str =
    include_str!("../../../packs/meraki/workflows/meraki-import-devices.yaml");

fn fixture(name: &str) -> Json {
    let path = format!(
        "{}/tests/fixtures/discovery/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// A built-in pack's workflow, as shipped.
fn shipped(pack: &str, workflow: &str) -> Json {
    let bytes = huxley_packs::builtin::bytes(&format!("huxley/{pack}")).unwrap();
    let pack = huxley_packs::Pack::read(bytes).unwrap();
    document(pack.text(&format!("workflows/{workflow}.yaml")).unwrap())
}

/// A pack's workflow, which must be valid.
fn document(yaml: &str) -> Json {
    let workflow = huxley_hwf::parse_yaml(yaml).unwrap();
    let problems = huxley_hwf::validate(&workflow);
    assert!(problems.is_empty(), "{problems:?}");
    let problems = huxley_expr::check_workflow(&huxley_expr::Engine::new(), &workflow);
    assert!(problems.is_empty(), "{problems:?}");
    serde_json::to_value(workflow).unwrap()
}

/// A discovered device: name, type, vendor, model, serial, firmware and
/// where its MACs were seen.
type DeviceRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Vec<String>,
);

/// What the mock vendors were asked: (what, the credential header).
type Calls = Arc<Mutex<Vec<(String, String)>>>;

struct H {
    pools: TestPools,
    engine: Engine,
    root: Uuid,
    base: String,
    calls: Calls,
}

fn header_of(h: &HeaderMap, name: &str) -> String {
    h.get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn page(items: &[Json], q: &HashMap<String, String>) -> Json {
    let offset: usize = q.get("offset").map_or(0, |s| s.parse().unwrap());
    let limit: usize = q.get("limit").map_or(25, |s| s.parse().unwrap());
    let data: Vec<&Json> = items.iter().skip(offset).take(limit).collect();
    json!({ "offset": offset, "limit": limit, "count": data.len(), "totalCount": items.len(), "data": data })
}

async fn unifi_sites(
    State(c): State<Calls>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> axum::Json<Json> {
    c.lock()
        .unwrap()
        .push(("unifi sites".into(), header_of(&h, "x-api-key")));
    let all = fixture("unifi-sites.json")["data"]
        .as_array()
        .unwrap()
        .clone();
    axum::Json(page(&all, &q))
}

async fn unifi_devices(
    State(c): State<Calls>,
    Path(site): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> axum::Json<Json> {
    c.lock().unwrap().push((
        format!(
            "unifi devices {site} offset={}",
            q.get("offset").map_or("0", String::as_str)
        ),
        header_of(&h, "x-api-key"),
    ));
    let all = fixture("unifi-devices.json").as_array().unwrap().clone();
    axum::Json(page(&all, &q))
}

async fn unifi_device(
    State(c): State<Calls>,
    Path((_, id)): Path<(String, String)>,
    h: HeaderMap,
) -> axum::Json<Json> {
    c.lock()
        .unwrap()
        .push((format!("unifi device {id}"), header_of(&h, "x-api-key")));
    axum::Json(fixture("unifi-details.json")[&id].clone())
}

async fn unifi_clients(
    State(c): State<Calls>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> axum::Json<Json> {
    c.lock()
        .unwrap()
        .push(("unifi clients".into(), header_of(&h, "x-api-key")));
    let all = fixture("unifi-clients.json")["data"]
        .as_array()
        .unwrap()
        .clone();
    axum::Json(page(&all, &q))
}

async fn meraki_devices(
    State(c): State<Calls>,
    Path(network): Path<String>,
    h: HeaderMap,
) -> axum::Json<Json> {
    c.lock().unwrap().push((
        format!("meraki devices {network}"),
        header_of(&h, "authorization"),
    ));
    axum::Json(fixture("meraki-devices.json"))
}

/// Two clients a page, the next page in the `Link` header as Meraki does.
async fn meraki_clients(
    State(c): State<Calls>,
    Path(network): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> impl IntoResponse {
    c.lock().unwrap().push((
        format!(
            "meraki clients {network} timespan={} after={}",
            q["timespan"],
            q.get("startingAfter").map_or("", String::as_str)
        ),
        header_of(&h, "authorization"),
    ));
    let all = fixture("meraki-clients.json").as_array().unwrap().clone();
    let start: usize = q.get("startingAfter").map_or(0, |s| s.parse().unwrap());
    let items: Vec<Json> = all.iter().skip(start).take(2).cloned().collect();
    let mut headers = HeaderMap::new();
    if start + 2 < all.len() {
        let host = header_of(&h, "host");
        let next = format!(
            "<http://{host}/api/v1/networks/{network}/clients?perPage=2&startingAfter={}&timespan={}>; rel=next",
            start + 2,
            q["timespan"]
        );
        headers.insert(header::LINK, HeaderValue::from_str(&next).unwrap());
    }
    (headers, axum::Json(Json::Array(items)))
}

async fn harness(name: &str) -> Option<(huxley_db::testing::IsolatedDb, H)> {
    let db = isolated(name).await?;
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "cmdb", true, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let calls: Calls = Arc::default();
    let app = axum::Router::new()
        .route("/proxy/network/integration/v1/sites", get(unifi_sites))
        .route(
            "/proxy/network/integration/v1/sites/{site}/devices",
            get(unifi_devices),
        )
        .route(
            "/proxy/network/integration/v1/sites/{site}/devices/{id}",
            get(unifi_device),
        )
        .route(
            "/proxy/network/integration/v1/sites/{site}/clients",
            get(unifi_clients),
        )
        .route("/api/v1/networks/{network}/devices", get(meraki_devices))
        .route("/api/v1/networks/{network}/clients", get(meraki_clients))
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    Some((
        db,
        H {
            pools,
            engine,
            root,
            base,
            calls,
        },
    ))
}

impl H {
    async fn client(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client'::org_kind, $3, '')",
        )
        .bind(id)
        .bind(self.root)
        .bind(unique("client"))
        .execute(&self.pools.owner)
        .await
        .unwrap();
        id
    }

    /// An integration from a pack's spec (its server pointed at the mock)
    /// and overlay, and a connection to it at `org`.
    async fn integration(
        &self,
        org: Uuid,
        key: &str,
        spec: &str,
        server: &str,
        overlay: Json,
        secret: (&str, &str),
    ) {
        let ctx = RequestContext::system(Via::System);
        let spec = spec.replace(server, &self.base);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.root, Some(key), &spec)
            .await
            .unwrap();
        store::set_overlay(
            &mut tx,
            &ctx,
            integration.summary.id,
            serde_json::from_value(overlay).unwrap(),
        )
        .await
        .unwrap();
        // Committed first: sealing the secret audits on its own connection.
        tx.commit().await.unwrap();
        let crypto =
            huxley_crypto::Crypto::new(self.pools.app.clone(), huxley_crypto::testing::key_ring());
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        connections::create(
            &mut tx,
            &crypto,
            &ctx,
            org,
            integration.summary.id,
            &ConnectionInput {
                name: key.into(),
                key: Some(key.into()),
                auth_scheme: Some("apiKey".into()),
                server_variables: Map::new(),
                settings: Map::new(),
                secrets: [(secret.0.to_owned(), secret.1.to_owned())].into(),
                ..ConnectionInput::default()
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    /// Runs `document` at `org` with `mocks` standing in for its steps:
    /// its status, outputs and error.
    async fn run(
        &self,
        org: Uuid,
        document: Json,
        inputs: Json,
        mocks: BTreeMap<String, Json>,
    ) -> (RunStatus, Json, Option<Json>) {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let id = self
            .engine
            .start_run(
                &mut tx,
                StartRun {
                    org_id: org,
                    workflow_id: None,
                    version: None,
                    document: Some(document.clone()),
                    trigger_type: "manual".into(),
                    trigger: json!({}),
                    inputs,
                    actor_id: None,
                },
            )
            .await
            .unwrap();
        self.engine
            .mock_steps(&mut tx, org, id, &document, &mocks)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            self.engine.drain("discovery-imports", 50).await.unwrap();
            let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
                sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.pools.owner)
                    .await
                    .unwrap();
            if status.is_finished() {
                return (status, outputs.unwrap_or_default(), error);
            }
            assert!(Instant::now() < deadline, "the run didn't finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// `org`'s discovered devices by name: (suggested type, vendor, model,
    /// serial, firmware, MAC sources).
    async fn devices(&self, org: Uuid) -> BTreeMap<String, Json> {
        let rows: Vec<DeviceRow> =
            sqlx::query_as(
                "SELECT d.display_name, d.suggested_type, d.vendor, d.model, d.serial, d.firmware, \
                        COALESCE(array_agg(DISTINCT m.via) FILTER (WHERE m.via IS NOT NULL), '{}') \
                 FROM discovered_devices d LEFT JOIN discovered_device_macs m ON m.device_id = d.id \
                 WHERE d.org_id = $1 GROUP BY d.id",
            )
            .bind(org)
            .fetch_all(&self.pools.owner)
            .await
            .unwrap();
        rows.into_iter()
            .map(|(name, ty, vendor, model, serial, firmware, via)| {
                (
                    name,
                    json!({ "type": ty, "vendor": vendor, "model": model, "serial": serial,
                            "firmware": firmware, "via": via }),
                )
            })
            .collect()
    }

    /// `org`'s links: (from, its port, to, via).
    async fn links(&self, org: Uuid) -> Vec<(String, Option<String>, Option<String>, String)> {
        let mut rows: Vec<(String, Option<String>, Option<String>, String)> = sqlx::query_as(
            "SELECT a.display_name, l.a_port, b.display_name, l.via FROM network_links l \
             JOIN discovered_devices a ON a.id = l.a_device \
             LEFT JOIN discovered_devices b ON b.id = l.b_device WHERE l.org_id = $1",
        )
        .bind(org)
        .fetch_all(&self.pools.owner)
        .await
        .unwrap();
        rows.sort();
        rows
    }

    async fn scan_source(&self, scan: &Json) -> String {
        sqlx::query_scalar("SELECT source FROM discovery_scans WHERE id = $1::text::uuid")
            .bind(scan.as_str().unwrap())
            .fetch_one(&self.pools.owner)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn dhcp_leases_are_read_through_the_agent_and_ingested_for_the_servers_client() {
    let Some((_db, h)) = harness("discovery_dhcp").await else {
        return;
    };
    let client = h.client().await;
    let device = Uuid::now_v7();
    let workflow = shipped("network-discovery", "import-dhcp-leases");
    let stdout = serde_json::to_string(&fixture("dhcp-leases.json")).unwrap();
    let devices = json!({ "devices": [
        { "id": Uuid::now_v7(), "orgId": client, "hostname": "WS01", "os": "windows" },
        { "id": device, "orgId": client, "hostname": "DC01", "os": "windows" },
    ] });
    let mocks = |read: Json| {
        BTreeMap::from([
            ("devices".to_owned(), devices.clone()),
            ("read".to_owned(), read),
        ])
    };

    // At the MSP: the leases land at the DHCP server's client.
    let read = json!({ "allSucceeded": true, "tasks": [
        { "id": Uuid::now_v7(), "deviceId": device, "hostname": "DC01", "status": "succeeded",
          "exitCode": 0, "stdout": stdout, "stderr": "" },
    ] });
    let (status, out, error) = h
        .run(
            h.root,
            workflow.clone(),
            json!({ "device_id": device }),
            mocks(read),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(out["leases"], 5, "{out}");
    assert_eq!(out["notes"].as_array().unwrap().len(), 1, "{out}");
    // The PC's IPv4 and IPv6 leases are one device.
    assert_eq!(out["found"], 4, "{out}");
    assert_eq!(out["new"], 4, "{out}");
    assert_eq!(h.scan_source(&out["scan"]).await, "dhcp");
    let found = h.devices(client).await;
    assert_eq!(found.len(), 4, "{found:?}");
    assert_eq!(found["ACME-PC15.acme.local"]["via"], json!(["dhcp"]));
    assert!(found.contains_key("BRN001BA9123456"), "{found:?}");
    assert_eq!(h.devices(h.root).await.len(), 0);

    // A server that isn't one of the run's devices, and a script that
    // failed, end the run without importing anything.
    let (status, _, error) = h
        .run(
            h.root,
            workflow.clone(),
            json!({ "device_id": Uuid::now_v7() }),
            mocks(json!({ "allSucceeded": true, "tasks": [] })),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(
        error.unwrap()["message"]
            .as_str()
            .unwrap()
            .contains("no Windows Huxley Agent device")
    );
    let failed = json!({ "allSucceeded": false, "tasks": [
        { "id": Uuid::now_v7(), "deviceId": device, "hostname": "DC01", "status": "failed",
          "exitCode": 1, "stdout": "", "stderr": "Import-Module : The specified module 'DhcpServer' was not loaded", "reason": null },
    ] });
    let (status, _, error) = h
        .run(
            h.root,
            workflow,
            json!({ "device_id": device }),
            mocks(failed),
        )
        .await;
    assert_eq!(status, RunStatus::Failed);
    let message = error.unwrap()["message"].as_str().unwrap().to_owned();
    assert!(
        message.contains("DC01") && message.contains("DhcpServer"),
        "{message}"
    );
    let scans: i64 = sqlx::query_scalar("SELECT count(*) FROM discovery_scans")
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_eq!(scans, 1);
}

#[tokio::test]
async fn unifi_devices_and_clients_are_imported_with_their_uplinks() {
    let Some((_db, h)) = harness("discovery_unifi").await else {
        return;
    };
    let client = h.client().await;
    // Two devices a page, so the device list takes two.
    let mut overlay: Json = serde_json::from_str(UNIFI_OVERLAY).unwrap();
    overlay["actions"]["listDevices"]["pagination"]["page_size"] = json!(2);
    h.integration(
        h.root,
        "unifi",
        UNIFI_SPEC,
        "https://{console}",
        overlay,
        ("key", "unifi-key"),
    )
    .await;

    // Run at the MSP for the client, every site on the console.
    let (status, out, error) = h
        .run(
            h.root,
            document(UNIFI_IMPORT),
            json!({ "org_id": client }),
            BTreeMap::new(),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let site = &out["sites"][0];
    assert_eq!(site["site"], "Head Office", "{out}");
    // Three devices and three clients (the VPN client has no MAC).
    assert_eq!(site["found"], 6, "{out}");
    assert_eq!(site["links"], 2, "{out}");
    assert_eq!(h.scan_source(&site["scan"]).await, "unifi");

    let calls = h.calls.lock().unwrap().clone();
    assert!(calls.iter().all(|(_, key)| key == "unifi-key"), "{calls:?}");
    let site_id = "8c1f0f5e-1d5c-4f3e-9a51-6c0b1b0e0a01";
    let what: Vec<&str> = calls.iter().map(|(w, _)| w.as_str()).collect();
    assert!(
        what.contains(&format!("unifi devices {site_id} offset=2").as_str()),
        "{what:?}"
    );
    assert_eq!(
        what.iter()
            .filter(|w| w.starts_with("unifi device "))
            .count(),
        3
    );

    let found = h.devices(client).await;
    assert_eq!(found.len(), 6, "{found:?}");
    assert_eq!(found["Gateway"]["type"], "router", "{found:?}");
    assert_eq!(found["Core Switch"]["type"], "switch", "{found:?}");
    assert_eq!(found["Core Switch"]["model"], "USW-24-PoE");
    assert_eq!(found["Core Switch"]["vendor"], "Ubiquiti");
    assert_eq!(found["Core Switch"]["firmware"], "7.1.26");
    assert_eq!(found["Lobby AP"]["type"], "access_point", "{found:?}");
    assert_eq!(found["ACME-PC7"]["via"], json!(["api"]));
    // Control characters are taken out of names.
    assert!(found.contains_key("Printer Room"), "{found:?}");
    assert_eq!(
        h.links(client).await,
        [
            (
                "Core Switch".to_owned(),
                None,
                Some("Gateway".to_owned()),
                "lldp".to_owned()
            ),
            (
                "Lobby AP".to_owned(),
                None,
                Some("Core Switch".to_owned()),
                "lldp".to_owned()
            ),
        ]
    );
}

#[tokio::test]
async fn meraki_devices_and_clients_are_imported_with_their_switch_ports() {
    let Some((_db, h)) = harness("discovery_meraki").await else {
        return;
    };
    let client = h.client().await;
    // The client's own connection.
    h.integration(
        client,
        "meraki",
        MERAKI_SPEC,
        "https://{host}",
        serde_json::from_str(MERAKI_OVERLAY).unwrap(),
        ("token", "meraki-key"),
    )
    .await;

    // Neither a network nor an organization: nothing to import.
    let (status, _, error) = h
        .run(client, document(MERAKI_IMPORT), json!({}), BTreeMap::new())
        .await;
    assert_eq!(status, RunStatus::Failed);
    assert!(
        error.unwrap()["message"]
            .as_str()
            .unwrap()
            .contains("Meraki network ID")
    );

    let (status, out, error) = h
        .run(
            client,
            document(MERAKI_IMPORT),
            json!({ "network_id": "L_100", "days": 7 }),
            BTreeMap::new(),
        )
        .await;
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    let network = &out["networks"][0];
    // Four devices with an address, three clients with one.
    assert_eq!(network["found"], 7, "{out}");
    assert_eq!(network["links"], 2, "{out}");
    assert_eq!(h.scan_source(&network["scan"]).await, "meraki");

    let calls = h.calls.lock().unwrap().clone();
    assert!(
        calls.iter().all(|(_, auth)| auth == "Bearer meraki-key"),
        "{calls:?}"
    );
    let what: Vec<&str> = calls.iter().map(|(w, _)| w.as_str()).collect();
    assert_eq!(
        what,
        [
            "meraki devices L_100",
            "meraki clients L_100 timespan=604800 after=",
            "meraki clients L_100 timespan=604800 after=2",
        ]
    );

    let found = h.devices(client).await;
    assert_eq!(found.len(), 7, "{found:?}");
    assert_eq!(found["Acme Core MS"]["type"], "switch", "{found:?}");
    assert_eq!(found["Acme Core MS"]["serial"], "Q2XX-AAAA-0002");
    assert_eq!(found["Acme Core MS"]["vendor"], "Cisco Meraki");
    assert_eq!(found["Acme MR Lobby"]["type"], "access_point", "{found:?}");
    assert_eq!(found["Acme MX"]["type"], "router", "{found:?}");
    assert_eq!(found["Door Cam"]["type"], "camera", "{found:?}");
    assert_eq!(found["Door Cam"]["model"], "MV12W");
    assert!(found.contains_key("ACME-PC1"), "{found:?}");
    assert!(found.contains_key("HP LaserJet M404"), "{found:?}");
    assert!(found.contains_key("Janes-MacBook"), "{found:?}");
    assert_eq!(
        h.links(client).await,
        [
            (
                "Acme Core MS".to_owned(),
                Some("7".to_owned()),
                Some("ACME-PC1".to_owned()),
                "fdb".to_owned()
            ),
            (
                "Acme Core MS".to_owned(),
                Some("9".to_owned()),
                Some("HP LaserJet M404".to_owned()),
                "fdb".to_owned()
            ),
        ]
    );
}
