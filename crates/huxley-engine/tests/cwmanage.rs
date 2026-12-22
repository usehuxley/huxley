//! The `ConnectWise` Manage pack against a mock `ConnectWise` PSA server on
//! localhost: basic auth with an API member's keys plus the `clientId`
//! header on every call, and syncing configurations page by page
//! (`each_page` with page numbers) into its dataset.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::get;
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::store;
use serde_json::{Map, Value as Json, json};

const SPEC: &str = include_str!("../../../packs/cwmanage/integrations/cwmanage.yaml");
const OVERLAY: &str = include_str!("../../../packs/cwmanage/integrations/cwmanage.overlay.json");
const SYNC: &str =
    include_str!("../../../packs/cwmanage/workflows/cwmanage-sync-configurations.yaml");
const DATASET: &str = include_str!("../../../packs/cwmanage/datasets/cwmanage-configurations.json");

/// Each call: `(query, authorization, clientId)`.
type Calls = Arc<Mutex<Vec<(HashMap<String, String>, String, String)>>>;

fn header(h: &HeaderMap, name: &str) -> String {
    h.get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// Three configurations, a bare array a page, as `ConnectWise` answers.
async fn configurations(
    State(calls): State<Calls>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> axum::Json<Json> {
    let page: usize = q.get("page").map_or(1, |s| s.parse().unwrap());
    let size: usize = q.get("pageSize").map_or(25, |s| s.parse().unwrap());
    calls
        .lock()
        .unwrap()
        .push((q, header(&h, "authorization"), header(&h, "clientid")));
    let all = [
        json!({ "id": 1, "name": "ACME-PC", "type": { "id": 2, "name": "Managed Workstation" },
                "status": { "id": 1, "name": "Active" },
                "company": { "id": 19, "identifier": "Acme", "name": "Acme Ltd" },
                "serialNumber": "SN-1", "manufacturer": { "id": 4, "name": "Dell" },
                "activeFlag": true }),
        json!({ "id": 2, "name": "ACME-SRV", "type": { "id": 3, "name": "Managed Server" },
                "company": { "id": 19, "identifier": "Acme", "name": "Acme Ltd" },
                "serialNumber": "SN-2", "activeFlag": true }),
        json!({ "id": 5, "name": "GLOBEX-FW", "type": { "id": 7, "name": "Firewall" },
                "company": { "id": 20, "identifier": "Globex", "name": "Globex" },
                "ipAddress": "10.0.0.1", "activeFlag": true }),
    ];
    let rows: Vec<&Json> = all.iter().skip((page - 1) * size).take(size).collect();
    axum::Json(json!(rows))
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the setup, one run, and what it did
async fn configurations_sync_a_page_at_a_time_with_the_client_id() {
    let Some(db) = isolated("cwmanage").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let calls: Calls = Arc::default();
    let app = axum::Router::new()
        .route(
            "/v4_6_release/apis/3.0/company/configurations",
            get(configurations),
        )
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());

    let spec = SPEC.replace("https://{site}", &base);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let integration = store::create(&mut tx, &ctx, root, Some("cwmanage"), &spec)
        .await
        .unwrap();
    // The pack's paging, two a page so the sync takes two pages.
    let mut overlay: Json = serde_json::from_str(OVERLAY).unwrap();
    overlay["actions"]["getCompanyConfigurations"]["pagination"]["page_size"] = json!(2);
    store::set_overlay(
        &mut tx,
        &ctx,
        integration.summary.id,
        serde_json::from_value(overlay).unwrap(),
    )
    .await
    .unwrap();
    let mut definition: Json = serde_json::from_str(DATASET).unwrap();
    definition["key"] = json!("cwmanage-configurations");
    let input: huxley_datasets::DatasetInput = serde_json::from_value(definition).unwrap();
    let dataset = huxley_datasets::create(&mut tx, &ctx, root, &input)
        .await
        .unwrap();
    // Committed first: sealing the secret audits on its own connection.
    tx.commit().await.unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mut settings = Map::new();
    settings.insert("username".into(), json!("acme+pub"));
    settings.insert("client_id".into(), json!("cid-123"));
    connections::create(
        &mut tx,
        &crypto,
        &ctx,
        root,
        integration.summary.id,
        &ConnectionInput {
            name: "ConnectWise".into(),
            key: Some("cwmanage".into()),
            auth_scheme: Some("apiMember".into()),
            settings,
            secrets: [("password".to_owned(), "priv".to_owned())].into(),
            ..ConnectionInput::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);

    let document = serde_json::to_value(huxley_hwf::parse_yaml(SYNC).unwrap()).unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = engine
        .start_run(
            &mut tx,
            StartRun {
                org_id: root,
                workflow_id: None,
                version: None,
                document: Some(document),
                trigger_type: "manual".into(),
                trigger: json!({}),
                inputs: json!({}),
                actor_id: None,
            },
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) = loop {
        engine.drain("cwmanage", 50).await.unwrap();
        let row: (RunStatus, Option<Json>, Option<Json>) =
            sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                .bind(id)
                .fetch_one(&pools.owner)
                .await
                .unwrap();
        if row.0.is_finished() {
            break row;
        }
        assert!(Instant::now() < deadline, "run didn't finish");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(status, RunStatus::Succeeded, "{error:?}");
    assert_eq!(outputs.unwrap()["configurations"], 3);

    {
        let calls = calls.lock().unwrap();
        let pages: Vec<(&str, &str)> = calls
            .iter()
            .map(|(q, _, _)| (q["page"].as_str(), q["pageSize"].as_str()))
            .collect();
        // Stops at the short second page.
        assert_eq!(pages, [("1", "2"), ("2", "2")]);
        for (q, authorization, client_id) in calls.iter() {
            assert_eq!(q["conditions"], "activeFlag = true");
            assert_eq!(q["orderBy"], "id asc");
            // companyId+publicKey:privateKey, and the ClientID.
            assert_eq!(authorization, "Basic YWNtZStwdWI6cHJpdg==");
            assert_eq!(client_id, "cid-123");
        }
    }
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let query = huxley_datasets::Query {
        order_by: Some("name".into()),
        ..huxley_datasets::Query::default()
    };
    let rows = huxley_datasets::query(&mut tx, &dataset, &query)
        .await
        .unwrap()
        .rows;
    tx.commit().await.unwrap();
    let rows: Vec<(Json, Json, Json, Json)> = rows
        .iter()
        .map(|r| {
            (
                r["name"].clone(),
                r["company_id"].clone(),
                r["type"].clone(),
                r["manufacturer"].clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                json!("ACME-PC"),
                json!(19),
                json!("Managed Workstation"),
                json!("Dell")
            ),
            (
                json!("ACME-SRV"),
                json!(19),
                json!("Managed Server"),
                Json::Null
            ),
            (json!("GLOBEX-FW"), json!(20), json!("Firewall"), Json::Null),
        ]
    );
}
