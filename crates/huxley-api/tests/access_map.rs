//! The access map (ADR-160): nodes and edges per organization, scores,
//! hubs, escalation paths, simulation, and the import from Huxley's own
//! connections, agent devices and vendors.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "access map api passphrase";

struct Setup {
    app: axum::Router,
    pools: TestPools,
    provider: Uuid,
    client: Uuid,
    other: Uuid,
    owner: String,
    tech: String,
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
    setup_with(pools().await?).await
}

/// In a database of its own, for tests that change instance-wide settings
/// (the scoring weights) the other tests' scores depend on.
async fn setup_isolated(name: &str) -> Option<(IsolatedDb, Setup)> {
    let db = isolated(name).await?;
    let s = setup_with(db.pools.clone()).await?;
    Some((db, s))
}

async fn setup_with(pools: TestPools) -> Option<Setup> {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(huxley_api::AppState::new(
        pools.app.clone(),
        auth,
        crypto(),
        config,
    ));
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "servicedesk", "contracts", "inventory", "grc"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Access MSP").await;
    let client = org(&pools, provider, huxley_orgs::OrgKind::Client, "Dental").await;
    let other = org(&pools, provider, huxley_orgs::OrgKind::Client, "Garage").await;
    let owner = login(&app, &user(&pools, None).await).await;
    let tech = login(&app, &user(&pools, Some(("technician", client))).await).await;
    Some(Setup {
        app,
        pools,
        provider,
        client,
        other,
        owner,
        tech,
    })
}

async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> String {
    let email = format!("{}@example.com", unique("access").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Access User", PASSWORD)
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
    email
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

    async fn ok(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Option<Value>,
        want: StatusCode,
    ) -> Value {
        let (status, v) = self.call(cookie, method, uri, body).await;
        assert_eq!(status, want, "{method} {uri}: {v}");
        v
    }

    async fn node(&self, org: Uuid, body: Value) -> String {
        let mut body = body;
        body["orgId"] = json!(org);
        let v = self
            .ok(
                &self.tech,
                "POST",
                "/api/v1/grc/access-nodes",
                Some(body),
                StatusCode::CREATED,
            )
            .await;
        v["id"].as_str().unwrap().to_owned()
    }

    async fn edge(&self, from: &str, to: &str, kind: &str, privilege: Option<&str>) -> String {
        let v = self
            .ok(
                &self.tech,
                "POST",
                "/api/v1/grc/access-edges",
                Some(
                    json!({ "orgId": self.client, "fromNode": from, "toNode": to, "kind": kind,
                    "privilege": privilege }),
                ),
                StatusCode::CREATED,
            )
            .await;
        v["id"].as_str().unwrap().to_owned()
    }

    async fn exec(&self, sql: &str, binds: &[Uuid]) {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()));
        for b in binds {
            q = q.bind(*b);
        }
        q.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

fn find<'a>(list: &'a Value, id: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id || v["nodeId"] == id)
        .unwrap_or_else(|| panic!("{id} not in {list}"))
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn a_map_is_scored_analysed_and_simulated() {
    let Some(s) = setup().await else { return };
    let helpdesk = s
        .node(
            s.client,
            json!({ "kind": "identity", "name": "Helpdesk account", "authMechanism": "password",
                "privilege": "read", "mfa": "not_enforced" }),
        )
        .await;
    let psa = s
        .node(
            s.client,
            json!({ "kind": "connection", "name": "PSA API key", "authMechanism": "api_key",
                "privilege": "write", "tenancy": "msp_wide", "credentialStorage": "local_device", "internetExposed": true,
                "grantedScopes": ["tickets.write", "users.write", "billing.read"],
                "usedScopes": ["tickets.write"] }),
        )
        .await;
    let tenant = s
        .node(
            s.client,
            json!({ "kind": "tenant", "name": "Dental M365", "privilege": "owner",
                "criticality": "critical" }),
        )
        .await;
    let mail = s
        .node(
            s.client,
            json!({ "kind": "data_store", "name": "Patient mail", "dataClassification": "restricted" }),
        )
        .await;
    s.edge(&helpdesk, &psa, "stores_credential_for", None).await;
    s.edge(&psa, &tenant, "has_scope_on", Some("admin")).await;
    s.edge(&tenant, &mail, "has_scope_on", Some("owner")).await;

    // Duplicates, self-edges and nodes of other organizations are refused.
    let (status, _) = s
        .call(
            &s.tech,
            "POST",
            "/api/v1/grc/access-edges",
            Some(json!({ "orgId": s.client, "fromNode": psa, "toNode": tenant, "kind": "has_scope_on" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = s
        .call(
            &s.tech,
            "POST",
            "/api/v1/grc/access-edges",
            Some(
                json!({ "orgId": s.client, "fromNode": psa, "toNode": psa, "kind": "can_act_as" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let elsewhere = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/grc/access-nodes",
            Some(json!({ "orgId": s.other, "kind": "system", "name": "Garage NAS" })),
            StatusCode::CREATED,
        )
        .await;
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/grc/access-edges",
            Some(json!({ "orgId": s.client, "fromNode": psa, "toNode": elsewhere["id"], "kind": "can_act_as" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let map = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-map?orgId={}", s.client),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(map["summary"]["nodes"], 4);
    assert_eq!(map["summary"]["edges"], 3);
    // Highest score first: the PSA key (static secret, MSP-wide, on a
    // device, over-granted).
    assert_eq!(map["nodes"][0]["id"], psa.as_str());
    let top = &map["nodes"][0];
    assert!(top["score"]["value"].as_u64().unwrap() >= 75, "{top}");
    assert_eq!(top["score"]["band"], "critical");
    let over = top["score"]["factors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "over_privilege")
        .unwrap();
    assert_eq!(over["points"], 4);
    assert_eq!(top["hub"]["outDegree"], 1);
    assert_eq!(top["hub"]["controlled"], 2);
    // The biggest hub: the helpdesk account reaches everything.
    assert_eq!(map["hubs"][0]["nodeId"], helpdesk.as_str());
    assert_eq!(map["hubs"][0]["controlled"], 3);
    // Helpdesk (read) → … → the tenant's owner.
    let esc = &map["escalations"][0];
    assert_eq!(esc["from"], helpdesk.as_str());
    assert_eq!(esc["to"], tenant.as_str());
    assert_eq!(esc["toPrivilege"], "owner");
    assert_eq!(esc["path"].as_array().unwrap().len(), 2);
    let psa_edge = map["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["fromNode"] == psa.as_str())
        .unwrap();
    assert!(psa_edge["score"]["value"].as_u64().unwrap() > 0);

    // What the PSA key's compromise reaches.
    let sim = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/access-map/simulate",
            Some(json!({ "orgId": s.client, "compromised": [psa] })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(sim["controlled"], 2);
    let reached_mail = find(&sim["reached"], &mail);
    assert_eq!(reached_mail["gained"], "control");
    assert_eq!(reached_mail["depth"], 2);
    assert_eq!(reached_mail["path"][0]["to"], tenant.as_str());
    assert_eq!(sim["names"].as_array().unwrap().len(), 4);
    let (status, _) = s
        .call(
            &s.tech,
            "POST",
            "/api/v1/grc/access-map/simulate",
            Some(json!({ "orgId": s.client, "compromised": [elsewhere["id"]] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // A node's detail: its edges, its simulation and its escalations.
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{psa}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["node"]["name"], "PSA API key");
    assert_eq!(detail["outgoing"].as_array().unwrap().len(), 1);
    assert_eq!(detail["incoming"].as_array().unwrap().len(), 1);
    assert_eq!(detail["simulation"]["controlled"], 2);
    assert_eq!(detail["escalations"].as_array().unwrap().len(), 1);

    // Disabling the key cuts the path.
    let mut body = detail["node"].clone();
    for k in [
        "id",
        "ownerName",
        "source",
        "sourceRef",
        "updatedAt",
        "score",
        "hub",
        "lastUsedAt",
        "disabledByImport",
        "externalId",
        "providerDetails",
    ] {
        body.as_object_mut().unwrap().remove(k);
    }
    body["status"] = json!("disabled");
    s.ok(
        &s.tech,
        "PUT",
        &format!("/api/v1/grc/access-nodes/{psa}"),
        Some(body),
        StatusCode::OK,
    )
    .await;
    let map = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-map?orgId={}", s.client),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(map["escalations"].as_array().unwrap().len(), 0);

    // The technician works at the client only.
    let (status, _) = s
        .call(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-map?orgId={}", s.other),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(
            &s.tech,
            "DELETE",
            &format!(
                "/api/v1/grc/access-nodes/{}",
                elsewhere["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    s.ok(
        &s.tech,
        "DELETE",
        &format!("/api/v1/grc/access-nodes/{mail}"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn the_import_seeds_connections_agents_and_vendors_and_can_run_again() {
    let Some(s) = setup().await else { return };
    let integration = Uuid::now_v7();
    let shared = Uuid::now_v7();
    let own = Uuid::now_v7();
    let device = Uuid::now_v7();
    let definition = json!({ "title": "Graph", "version": "1", "sourceFormat": "3.0.0", "servers": [],
        "actions": [], "authSchemes": [
            { "key": "app", "type": "oAuth2ClientCredentials", "tokenUrl": "https://login.example/token",
              "scopes": ["Directory.ReadWrite.All"] },
            { "key": "key", "type": "apiKey", "location": "header", "name": "X-Key" }
        ] });
    s.exec(
        "INSERT INTO integrations (id, org_id, key, name, current_version) VALUES ($1, $2, 'g' || md5(random()::text), 'Microsoft Graph', 1)",
        &[integration, s.provider],
    )
    .await;
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO integration_versions (integration_id, version, org_id, source_format, spec, definition) \
         VALUES ($1, 1, $2, 'openapi3', '{}', $3)",
    )
    .bind(integration)
    .bind(s.provider)
    .bind(&definition)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // The MSP's partner connection, shared with every client, and the
    // client's own API-key connection.
    s.exec(
        "INSERT INTO connections (id, org_id, integration_id, key, name, auth_scheme, shared) \
         VALUES ($1, $2, $3, 'partner', 'Partner app', 'app', true)",
        &[shared, s.provider, integration],
    )
    .await;
    s.exec(
        "INSERT INTO connections (id, org_id, integration_id, key, name, auth_scheme) \
         VALUES ($1, $2, $3, 'own', 'Own key', 'key')",
        &[own, s.client, integration],
    )
    .await;
    s.exec(
        "INSERT INTO agent_devices (id, org_id, status, hostname, os, kem_public, kem_fingerprint, identity_key_hash, \
            ceiling, tpm_ek_hash) VALUES ($1, $2, 'active', 'front-desk', 'windows', '\\x00', 'kem', '\\x00', 'scripts', '\\x01')",
        &[device, s.client],
    )
    .await;
    s.ok(
        &s.owner,
        "POST",
        "/api/v1/grc/vendors",
        Some(json!({ "orgId": s.client, "name": unique("Dentrix"), "criticality": "critical" })),
        StatusCode::CREATED,
    )
    .await;

    let sum = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/access-map/import",
            Some(json!({ "orgId": s.client })),
            StatusCode::OK,
        )
        .await;
    // Huxley, 2 connections, the Graph system, the agent, its device, the vendor.
    assert_eq!(sum["nodesAdded"], 7, "{sum}");
    // Huxley → 2 connections, 2 connections → Graph, agent → device, Huxley → agent.
    assert_eq!(sum["edgesAdded"], 6, "{sum}");
    let map = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-map?orgId={}", s.client),
            None,
            StatusCode::OK,
        )
        .await;
    let nodes = map["nodes"].as_array().unwrap();
    let by_ref = |r: Uuid| {
        nodes
            .iter()
            .find(|n| n["sourceRef"] == r.to_string())
            .unwrap_or_else(|| panic!("{r} not imported: {map}"))
    };
    let partner = by_ref(shared);
    assert_eq!(partner["authMechanism"], "oauth_app_only");
    assert_eq!(partner["tenancy"], "msp_wide");
    assert_eq!(partner["privilege"], "owner");
    assert_eq!(partner["credentialStorage"], "huxley_connection");
    let own_node = by_ref(own);
    assert_eq!(own_node["authMechanism"], "api_key");
    assert_eq!(own_node["tenancy"], "single_client");
    let agent = by_ref(device);
    assert_eq!(agent["kind"], "agent");
    assert_eq!(agent["privilege"], "admin");
    assert_eq!(agent["credentialStorage"], "hardware_backed");
    let huxley = nodes.iter().find(|n| n["source"] == "huxley").unwrap();
    // Huxley holds both connections' credentials, but only reads the agent.
    let hub = find(&map["hubs"], huxley["id"].as_str().unwrap());
    assert_eq!(hub["outDegree"], 3);
    assert_eq!(hub["controlled"], 3); // 2 connections and Graph

    // People's changes survive a re-import; nothing new is added.
    let agent_id = agent["id"].as_str().unwrap().to_owned();
    let mut body = agent.clone();
    for k in [
        "id",
        "ownerName",
        "source",
        "sourceRef",
        "updatedAt",
        "score",
        "hub",
        "lastUsedAt",
        "disabledByImport",
        "externalId",
        "providerDetails",
    ] {
        body.as_object_mut().unwrap().remove(k);
    }
    body["dataClassification"] = json!("restricted");
    body["privilege"] = json!("read");
    s.ok(
        &s.tech,
        "PUT",
        &format!("/api/v1/grc/access-nodes/{agent_id}"),
        Some(body),
        StatusCode::OK,
    )
    .await;
    // Someone keeps the vendor out of the analysis; the import leaves it so.
    let vendor = nodes.iter().find(|n| n["source"] == "vendor").unwrap();
    let vendor_id = vendor["id"].as_str().unwrap().to_owned();
    let mut body = vendor.clone();
    for k in [
        "id",
        "ownerName",
        "source",
        "sourceRef",
        "updatedAt",
        "score",
        "hub",
        "lastUsedAt",
        "disabledByImport",
        "externalId",
        "providerDetails",
    ] {
        body.as_object_mut().unwrap().remove(k);
    }
    body["status"] = json!("disabled");
    s.ok(
        &s.tech,
        "PUT",
        &format!("/api/v1/grc/access-nodes/{vendor_id}"),
        Some(body),
        StatusCode::OK,
    )
    .await;
    s.exec("DELETE FROM connections WHERE id = $1", &[own])
        .await;
    let sum = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/access-map/import",
            Some(json!({ "orgId": s.client })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(sum["nodesAdded"], 0, "{sum}");
    assert_eq!(sum["edgesAdded"], 0, "{sum}");
    assert_eq!(sum["nodesDisabled"], 1, "{sum}");
    assert_eq!(sum["edgesRemoved"], 2, "{sum}");
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{agent_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["node"]["dataClassification"], "restricted");
    // The ceiling is Huxley's to know.
    assert_eq!(detail["node"]["privilege"], "admin");
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{vendor_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["node"]["status"], "disabled");
    assert_eq!(detail["node"]["disabledByImport"], false);
    let own_id = by_ref(own)["id"].as_str().unwrap().to_owned();
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{own_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["node"]["status"], "disabled");
    assert_eq!(detail["node"]["disabledByImport"], true);

    // The connection comes back: the import enables its node again, and
    // leaves the vendor someone disabled as it is.
    s.exec(
        "INSERT INTO connections (id, org_id, integration_id, key, name, auth_scheme) \
         VALUES ($1, $2, $3, 'own', 'Own key', 'key')",
        &[own, s.client, integration],
    )
    .await;
    let sum = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/access-map/import",
            Some(json!({ "orgId": s.client })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(sum["nodesEnabled"], 1, "{sum}");
    assert_eq!(sum["nodesDisabled"], 0, "{sum}");
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{own_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["node"]["status"], "active");
    assert_eq!(detail["node"]["disabledByImport"], false);
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{vendor_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["node"]["status"], "disabled");

    // Only risk managers import.
    let viewer = login(&s.app, &user(&s.pools, Some(("viewer", s.client))).await).await;
    let (status, _) = s
        .call(
            &viewer,
            "POST",
            "/api/v1/grc/access-map/import",
            Some(json!({ "orgId": s.client })),
        )
        .await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
        "{status}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn risks_are_raised_from_nodes_and_scoring_is_tuned_per_instance() {
    let Some((_db, s)) = setup_isolated("access_scoring").await else {
        return;
    };
    let key = s
        .node(
            s.client,
            json!({ "kind": "connection", "name": "PSA API key", "authMechanism": "api_key",
                    "privilege": "admin", "tenancy": "msp_wide", "credentialStorage": "huxley_connection" }),
        )
        .await;
    let tenant = s
        .node(
            s.client,
            json!({ "kind": "tenant", "name": "M365", "criticality": "critical", "privilege": "owner" }),
        )
        .await;
    s.edge(&key, &tenant, "has_scope_on", Some("owner")).await;
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{key}"),
            None,
            StatusCode::OK,
        )
        .await;
    let draft = &detail["riskDraft"];
    assert_eq!(draft["title"], "Compromise of PSA API key");
    let text = draft["description"].as_str().unwrap();
    for part in [
        "risk score",
        "Static secret (API key) (+15)",
        "reaches 1 nodes and controls 1",
        "Controlled: M365.",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert!((1..=5).contains(&draft["likelihood"].as_u64().unwrap()));
    assert!((1..=5).contains(&draft["impact"].as_u64().unwrap()));
    assert_eq!(detail["risks"], json!([]));

    // Add a Risk: a register entry linked to the node.
    let risk = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/risks",
            Some(json!({ "orgId": s.client, "title": draft["title"], "description": draft["description"],
                    "inherentLikelihood": 4, "inherentImpact": 5, "source": "access_map", "sourceRef": key })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(risk["source"], "access_map");
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{key}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["risks"][0]["id"], risk["id"]);
    assert_eq!(detail["risks"][0]["score"], 20);
    // Linked to a node of another organization's map: refused.
    let mut body = json!({ "kind": "app", "name": "Elsewhere", "orgId": s.other });
    body["orgId"] = json!(s.other);
    let elsewhere = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/grc/access-nodes",
            Some(body),
            StatusCode::CREATED,
        )
        .await["id"]
        .clone();
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/grc/risks",
            Some(json!({ "orgId": s.client, "title": "Nope", "inherentLikelihood": 1, "inherentImpact": 1,
                    "source": "access_map", "sourceRef": elsewhere })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Scoring weights: the defaults, tuned by a compliance admin.
    let scoring = s
        .ok(
            &s.tech,
            "GET",
            "/api/v1/grc/access-map/scoring",
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(scoring["changed"], 0);
    let secret = scoring["weights"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["key"] == "auth_static_secret")
        .unwrap()
        .clone();
    assert_eq!(secret["points"], 15);
    assert_eq!(secret["default"], 15);
    let score = async |id: &str| {
        s.ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{id}"),
            None,
            StatusCode::OK,
        )
        .await["node"]["score"]["value"]
            .as_u64()
            .unwrap()
    };
    let before = score(&key).await;
    // Only grc:manage keeps them.
    let (status, _) = s
        .call(
            &s.tech,
            "PUT",
            "/api/v1/grc/access-map/scoring",
            Some(json!({ "weights": { "auth_static_secret": 30 } })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/grc/access-map/scoring",
            Some(json!({ "weights": { "nope": 3 } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let saved = s
        .ok(
            &s.owner,
            "PUT",
            "/api/v1/grc/access-map/scoring",
            Some(json!({ "weights": { "auth_static_secret": 30, "no_owner": 5 } })),
            StatusCode::OK,
        )
        .await;
    // no_owner is its default: only one override is kept.
    assert_eq!(saved["changed"], 1);
    assert_eq!(score(&key).await, (before + 15).min(100));
    // Back to the defaults.
    let reset = s
        .ok(
            &s.owner,
            "PUT",
            "/api/v1/grc/access-map/scoring",
            Some(json!({ "weights": {} })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(reset["changed"], 0);
    assert_eq!(score(&key).await, before);
}

/// A Google Workspace delegation client older than the audit log, added by
/// hand to the tenant a sync made (sc-415).
#[tokio::test]
async fn delegation_clients_are_added_to_a_google_tenant() {
    let Some((_db, s)) = setup_isolated("access_map_dwd").await else {
        return;
    };
    let tenant = Uuid::now_v7();
    let connection = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO grc_access_nodes (id, org_id, kind, name, source, source_ref, external_id) \
         VALUES ($1, $2, 'tenant', 'acme.example (Google Workspace)', 'google_workspace', $3, 'tenant')",
    )
    .bind(tenant)
    .bind(s.client)
    .bind(connection)
    .execute(&s.pools.owner)
    .await
    .unwrap();
    let manual = s
        .node(s.client, json!({ "kind": "tenant", "name": "By hand" }))
        .await;
    let body = json!({ "clientId": "1122334455", "name": "Legacy Sync",
                       "scopes": ["https://www.googleapis.com/auth/admin.directory.user"] });
    // Not to a tenant no sync made.
    let (status, _) = s
        .call(
            &s.tech,
            "POST",
            &format!("/api/v1/grc/access-nodes/{manual}/delegation-clients"),
            Some(body.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let n = s
        .ok(
            &s.tech,
            "POST",
            &format!("/api/v1/grc/access-nodes/{tenant}/delegation-clients"),
            Some(body),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(n["name"], "Legacy Sync (domain-wide delegation)");
    assert_eq!(n["externalId"], "dwd:1122334455");
    assert_eq!(n["source"], "google_workspace");
    assert_eq!(n["privilege"], "owner");
    assert_eq!(n["authMechanism"], "service_account");
    assert_eq!(n["providerDetails"]["addedByHand"], true);
    let detail = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/access-nodes/{tenant}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(
        detail["incoming"].as_array().map(Vec::len),
        Some(1),
        "{detail}"
    );
    // Someone else's organization: not found.
    let outsider = login(&s.app, &user(&s.pools, Some(("technician", s.other))).await).await;
    let (status, _) = s
        .call(
            &outsider,
            "POST",
            &format!("/api/v1/grc/access-nodes/{tenant}/delegation-clients"),
            Some(json!({ "clientId": "1", "scopes": ["x"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
