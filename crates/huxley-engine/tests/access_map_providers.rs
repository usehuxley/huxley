//! The access map's identity-provider sync (sc-403, ADR-161): an Entra ID
//! tenant through the `msgraph` integration and a Google Workspace domain
//! through `googleworkspace`, both mocked on localhost. Their enterprise
//! apps and OAuth clients become `entra` and `google_workspace` nodes with
//! an edge to their tenant; a re-sync refreshes them and removes what's
//! gone, without touching what people added; only GETs are sent; and no
//! secret is kept.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, Request, State};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::{oauth, store};
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

const MSGRAPH: &str = include_str!("../../../packs/msgraph/integrations/msgraph.yaml");
const GOOGLE: &str =
    include_str!("../../../packs/googleworkspace/integrations/googleworkspace.yaml");
const GOOGLE_OVERLAY: &str =
    include_str!("../../../packs/googleworkspace/integrations/googleworkspace.overlay.json");
const MSGRAPH_OVERLAY: &str =
    include_str!("../../../packs/msgraph/integrations/msgraph.overlay.json");

const TENANT: &str = "11111111-1111-1111-1111-111111111111";
const VENDOR: &str = "99999999-9999-9999-9999-999999999999";
const MICROSOFT: &str = "f8cdef31-a31e-4b4a-93e4-5f571e91255a";

/// The mock providers' data, and every request (method and path) sent.
#[derive(Default)]
struct Mock {
    service_principals: Vec<Json>,
    grants: Vec<Json>,
    assignments: BTreeMap<String, Vec<Json>>,
    sign_ins_forbidden: bool,
    tokens: BTreeMap<String, Vec<Json>>,
    requests: Vec<(String, String)>,
}

type Shared = Arc<Mutex<Mock>>;

async fn record(State(state): State<Shared>, req: Request, next: Next) -> Response {
    state
        .lock()
        .unwrap()
        .requests
        .push((req.method().to_string(), req.uri().path().to_owned()));
    next.run(req).await
}

async fn token() -> axum::Json<Json> {
    axum::Json(json!({ "access_token": "graph-token", "expires_in": 3600 }))
}

async fn organization() -> axum::Json<Json> {
    axum::Json(json!({ "value": [{ "id": TENANT, "displayName": "Contoso",
        "verifiedDomains": [{ "name": "contoso.example", "isDefault": true }] }] }))
}

/// Two pages: Microsoft Graph first, the rest after `@odata.nextLink`.
async fn service_principals(
    State(state): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
    headers: axum::http::HeaderMap,
) -> axum::Json<Json> {
    let all = state.lock().unwrap().service_principals.clone();
    if q.get("page").map(String::as_str) == Some("2") {
        return axum::Json(json!({ "value": all[1..] }));
    }
    assert!(q["$select"].contains("passwordCredentials"), "{q:?}");
    let host = headers["host"].to_str().unwrap();
    axum::Json(json!({
        "value": all[..1],
        "@odata.nextLink": format!("http://{host}/v1.0/servicePrincipals?page=2"),
    }))
}

async fn assignments(State(state): State<Shared>, Path(id): Path<String>) -> axum::Json<Json> {
    let found = state
        .lock()
        .unwrap()
        .assignments
        .get(&id)
        .cloned()
        .unwrap_or_default();
    axum::Json(json!({ "value": found }))
}

async fn owners(Path(id): Path<String>) -> axum::Json<Json> {
    let found = if id == "sp-script" {
        json!([{ "@odata.type": "#microsoft.graph.user", "id": "u1", "displayName": "Ada",
                 "userPrincipalName": "ada@contoso.example" }])
    } else {
        json!([])
    };
    axum::Json(json!({ "value": found }))
}

async fn grants(State(state): State<Shared>) -> axum::Json<Json> {
    axum::Json(json!({ "value": state.lock().unwrap().grants.clone() }))
}

async fn applications() -> axum::Json<Json> {
    axum::Json(
        json!({ "value": [{ "id": "app-obj", "appId": "script-app", "displayName": "Our Script",
        "passwordCredentials": [{ "keyId": "k1", "displayName": "ci", "hint": "Qx1",
            "secretText": "TOP-SECRET-VALUE", "startDateTime": "2026-01-01T00:00:00Z",
            "endDateTime": "2027-03-01T00:00:00Z" }],
        "keyCredentials": [{ "keyId": "k2", "displayName": "CN=script", "type": "AsymmetricX509Cert",
            "usage": "Verify", "key": "MIIBASE64CERT", "customKeyIdentifier": "THUMBPRINT",
            "startDateTime": "2026-01-01T00:00:00Z", "endDateTime": "2028-01-01T00:00:00Z" }] }] }),
    )
}

async fn sign_ins(State(state): State<Shared>) -> Result<axum::Json<Json>, axum::http::StatusCode> {
    if state.lock().unwrap().sign_ins_forbidden {
        return Err(axum::http::StatusCode::FORBIDDEN);
    }
    Ok(axum::Json(json!({ "value": [{ "appId": "script-app",
        "lastSignInActivity": { "lastSignInDateTime": "2026-12-20T08:00:00Z" } }] })))
}

/// Two users, a page each.
async fn google_users(Query(q): Query<BTreeMap<String, String>>) -> axum::Json<Json> {
    assert_eq!(q.get("customer").map(String::as_str), Some("my_customer"));
    if q.get("pageToken").map(String::as_str) == Some("p2") {
        return axum::Json(json!({ "users": [{ "primaryEmail": "bob@acme.example" }] }));
    }
    axum::Json(json!({ "users": [{ "primaryEmail": "ada@acme.example" }], "nextPageToken": "p2" }))
}

async fn google_tokens(State(state): State<Shared>, Path(user): Path<String>) -> axum::Json<Json> {
    let found = state
        .lock()
        .unwrap()
        .tokens
        .get(&user)
        .cloned()
        .unwrap_or_default();
    axum::Json(json!({ "items": found }))
}

async fn google_activities(
    Path((user, app)): Path<(String, String)>,
    Query(q): Query<BTreeMap<String, String>>,
) -> axum::Json<Json> {
    assert_eq!(user, "all");
    let items = match (app.as_str(), q.get("eventName").map(String::as_str)) {
        ("admin", Some("AUTHORIZE_API_CLIENT_ACCESS")) => {
            json!([{ "id": { "time": "2026-11-01T00:00:00Z" },
            "events": [{ "name": "AUTHORIZE_API_CLIENT_ACCESS", "parameters": [
                { "name": "API_CLIENT_NAME", "value": "1029384756" },
                { "name": "API_SCOPES", "multiValue": ["https://www.googleapis.com/auth/admin.directory.user"] }] }] }])
        }
        ("token", Some("activity")) => json!([{ "id": { "time": "2026-12-27T10:00:00Z" },
            "events": [{ "name": "activity", "parameters": [
                { "name": "client_id", "value": "zoom.apps" }, { "name": "api_name", "value": "calendar" }] }] }]),
        _ => json!([]),
    };
    axum::Json(json!({ "items": items }))
}

async fn mock(state: Shared) -> u16 {
    let app = axum::Router::new()
        .route("/token", post(token))
        .route("/v1.0/organization", get(organization))
        .route("/v1.0/servicePrincipals", get(service_principals))
        .route(
            "/v1.0/servicePrincipals/{id}/appRoleAssignments",
            get(assignments),
        )
        .route("/v1.0/servicePrincipals/{id}/owners", get(owners))
        .route("/v1.0/oauth2PermissionGrants", get(grants))
        .route("/v1.0/applications", get(applications))
        .route(
            "/beta/reports/servicePrincipalSignInActivities",
            get(sign_ins),
        )
        .route("/admin/directory/v1/users", get(google_users))
        .route(
            "/admin/directory/v1/users/{user}/tokens",
            get(google_tokens),
        )
        .route(
            "/admin/reports/v1/activity/users/{user}/applications/{app}",
            get(google_activities),
        )
        .layer(middleware::from_fn_with_state(state.clone(), record))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

fn sp(id: &str, app_id: &str, name: &str, owner: &str) -> Json {
    json!({ "id": id, "appId": app_id, "displayName": name, "appOwnerOrganizationId": owner,
            "servicePrincipalType": "Application", "accountEnabled": true, "appRoles": [] })
}

fn seed(m: &mut Mock) {
    let mut graph = sp(
        "sp-graph",
        "00000003-0000-0000-c000-000000000000",
        "Microsoft Graph",
        MICROSOFT,
    );
    graph["appRoles"] = json!([{ "id": "r-users", "value": "User.Read.All" },
                               { "id": "r-dir", "value": "Directory.ReadWrite.All" }]);
    m.service_principals = vec![
        graph,
        sp("sp-teams", "teams-app", "Teams", MICROSOFT),
        sp("sp-script", "script-app", "Our Script", TENANT),
        sp("sp-backup", "backup-app", "Acme Backup", VENDOR),
        sp("sp-old", "old-app", "Old Tool", VENDOR),
        sp("sp-trial", "trial-app", "Trial App", VENDOR),
    ];
    m.grants = vec![
        json!({ "clientId": "sp-backup", "consentType": "AllPrincipals", "resourceId": "sp-graph",
                "scope": "Mail.Read Files.Read.All" }),
        json!({ "clientId": "sp-old", "consentType": "Principal", "principalId": "u2",
                "resourceId": "sp-graph", "scope": "User.Read" }),
    ];
    m.assignments.insert(
        "sp-script".into(),
        vec![json!({ "appRoleId": "r-users", "resourceId": "sp-graph" })],
    );
    m.tokens.insert(
        "ada@acme.example".into(),
        vec![json!({ "clientId": "zoom.apps", "displayText": "Zoom",
                     "scopes": ["https://www.googleapis.com/auth/calendar"] })],
    );
    m.tokens.insert(
        "bob@acme.example".into(),
        vec![
            json!({ "clientId": "zoom.apps", "displayText": "Zoom",
                    "scopes": ["https://www.googleapis.com/auth/calendar.readonly"] }),
            json!({ "clientId": "notes.apps", "displayText": "Notes App",
                    "scopes": ["https://www.googleapis.com/auth/drive"] }),
        ],
    );
}

/// The two integrations at `root`, pointed at the mock, and a connection to
/// each (Google's signed in).
async fn connect(pools: &TestPools, crypto: &Crypto, root: Uuid, port: u16) -> (Uuid, Uuid) {
    let ctx = RequestContext::system(Via::System);
    let base = format!("http://localhost:{port}");
    let graph = MSGRAPH
        .replace("https://graph.microsoft.com/v1.0", &format!("{base}/v1.0"))
        .replace(
            "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token",
            &format!("{base}/token"),
        );
    let google = GOOGLE
        .replace("https://admin.googleapis.com", &base)
        .replace(
            "https://oauth2.googleapis.com/token",
            &format!("{base}/token"),
        );
    let mut ids = Vec::new();
    for (key, spec, overlay, scheme, name) in [
        ("msgraph", graph, MSGRAPH_OVERLAY, "app", "Contoso Graph"),
        (
            "googleworkspace",
            google,
            GOOGLE_OVERLAY,
            "admin",
            "Acme Google",
        ),
    ] {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let integration = store::create(&mut tx, &ctx, root, Some(key), &spec)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        // The overlay's pagination, as the pack installs it.
        sqlx::query("UPDATE integrations SET overlay = $2 WHERE id = $1")
            .bind(integration.summary.id)
            .bind(serde_json::from_str::<Json>(overlay).unwrap())
            .execute(&pools.owner)
            .await
            .unwrap();
        let mut settings = Map::new();
        settings.insert("client_id".into(), json!("huxley"));
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        let c = connections::create(
            &mut tx,
            crypto,
            &ctx,
            root,
            integration.summary.id,
            &ConnectionInput {
                name: name.into(),
                key: Some(key.into()),
                auth_scheme: Some(scheme.into()),
                settings,
                secrets: [("client_secret".to_owned(), "s3cret".to_owned())].into(),
                ..ConnectionInput::default()
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        ids.push(c.id);
    }
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    oauth::store_tokens(
        &mut tx,
        crypto,
        ids[1],
        root,
        oauth::Tokens {
            access_token: "google-token".into(),
            refresh_token: Some("refresh".into()),
        },
        Some(3600),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (ids[0], ids[1])
}

#[derive(Debug, sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    source: String,
    external_id: Option<String>,
    status: String,
    granted_scopes: Vec<String>,
    admin_consent: bool,
    credential_expires_on: Option<time::Date>,
    last_used_at: Option<time::OffsetDateTime>,
    notes: Option<String>,
    provider_details: Option<Json>,
}

async fn nodes(pools: &TestPools, org: Uuid) -> BTreeMap<String, Row> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, name, source, external_id, status, granted_scopes, admin_consent, credential_expires_on, \
                last_used_at, notes, provider_details FROM grc_access_nodes WHERE org_id = $1",
    )
    .bind(org)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    rows.into_iter().map(|r| (r.name.clone(), r)).collect()
}

async fn edge_scopes(pools: &TestPools, from: Uuid) -> Option<(String, Vec<String>, bool)> {
    sqlx::query_as(
        "SELECT coalesce(privilege, ''), scopes, imported FROM grc_access_edges WHERE from_node = $1 AND kind = 'has_scope_on'",
    )
    .bind(from)
    .fetch_optional(&pools.owner)
    .await
    .unwrap()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // two syncs, checked in full
async fn identity_providers_sync_into_the_access_map() {
    let Some(db) = isolated("access_map_providers").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let state: Shared = Arc::default();
    seed(&mut state.lock().unwrap());
    let port = mock(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (graph, google) = connect(&pools, &crypto, root, port).await;
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    let ctx = RequestContext::system(Via::System);

    // A node added by hand.
    let manual = Uuid::now_v7();
    sqlx::query("INSERT INTO grc_access_nodes (id, org_id, kind, name, notes) VALUES ($1, $2, 'identity', 'Global admin', 'by hand')")
        .bind(manual)
        .bind(root)
        .execute(&pools.owner)
        .await
        .unwrap();

    let first = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert_eq!(first.len(), 2, "{first:?}");
    let (g, w) = (&first[0], &first[1]);
    assert_eq!(
        (g.provider.as_str(), g.synced),
        ("google_workspace", true),
        "{g:?}"
    );
    assert_eq!((w.provider.as_str(), w.synced), ("entra", true), "{w:?}");
    assert_eq!(w.connection_id, graph);
    assert_eq!(g.connection_id, google);
    // Graph (granted nothing) and Teams are Microsoft's own: left out.
    assert_eq!(w.apps, 4, "{w:?}");
    assert_eq!(w.nodes_added, 5); // and the tenant
    assert_eq!(w.warnings, Vec::<String>::new());
    assert_eq!(g.apps, 3, "{g:?}"); // Zoom, Notes App, the delegation client

    let n = nodes(&pools, root).await;
    let tenant = &n["Contoso (Entra ID)"];
    assert_eq!(tenant.external_id.as_deref(), Some("tenant"));
    assert_eq!(tenant.source, "entra");
    assert_eq!(
        tenant.provider_details.as_ref().unwrap()["domain"],
        "contoso.example"
    );
    let script = &n["Our Script"];
    assert_eq!(script.external_id.as_deref(), Some("sp:sp-script"));
    assert_eq!(script.granted_scopes, ["User.Read.All"]);
    assert!(script.admin_consent);
    assert_eq!(
        script.credential_expires_on,
        Some(time::macros::date!(2027 - 03 - 01))
    );
    assert_eq!(
        script.last_used_at,
        Some(time::macros::datetime!(2026-12-20 08:00 UTC))
    );
    let details = script.provider_details.as_ref().unwrap();
    assert_eq!(details["owners"][0]["principal"], "ada@contoso.example");
    assert_eq!(details["credentials"].as_array().unwrap().len(), 2);
    let backup = &n["Acme Backup"];
    assert_eq!(backup.granted_scopes, ["Files.Read.All", "Mail.Read"]);
    assert_eq!(
        edge_scopes(&pools, backup.id).await,
        Some((
            "read".into(),
            vec!["Files.Read.All".into(), "Mail.Read".into()],
            true
        ))
    );
    let zoom = &n["Zoom"];
    assert_eq!(zoom.source, "google_workspace");
    assert_eq!(zoom.granted_scopes.len(), 2);
    assert_eq!(zoom.provider_details.as_ref().unwrap()["users"], 2);
    assert_eq!(
        zoom.last_used_at,
        Some(time::macros::datetime!(2026-12-27 10:00 UTC))
    );
    assert_eq!(
        edge_scopes(&pools, zoom.id).await.map(|e| e.0),
        Some("write".into())
    );
    assert!(
        n.contains_key("1029384756 (domain-wide delegation)"),
        "{:?}",
        n.keys()
    );
    assert!(n.contains_key("acme.example (Google Workspace)"));

    // Never a secret: not the value, its hint, the certificate or its thumbprint.
    let all: Vec<Json> =
        sqlx::query_scalar("SELECT to_jsonb(n) FROM grc_access_nodes n WHERE org_id = $1")
            .bind(root)
            .fetch_all(&pools.owner)
            .await
            .unwrap();
    let text = serde_json::to_string(&all).unwrap();
    for secret in ["TOP-SECRET-VALUE", "Qx1", "MIIBASE64CERT", "THUMBPRINT"] {
        assert!(!text.contains(secret), "{secret} was kept");
    }
    // Only reads went to the providers.
    {
        let m = state.lock().unwrap();
        let calls: Vec<&(String, String)> =
            m.requests.iter().filter(|(_, p)| p != "/token").collect();
        assert!(calls.iter().all(|(method, _)| method == "GET"), "{calls:?}");
        assert!(
            calls
                .iter()
                .any(|(_, p)| p == "/beta/reports/servicePrincipalSignInActivities")
        );
    }

    // Huxley's own import leaves the providers' nodes and edges alone.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_grc::access::import::run(&mut tx, &ctx, root)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let after_import = nodes(&pools, root).await;
    assert_eq!(after_import["Our Script"].status, "active");
    assert!(edge_scopes(&pools, after_import["Zoom"].id).await.is_some());

    // People's own: notes on an imported node, and a hand-made edge to Old Tool.
    let old = n["Old Tool"].id;
    sqlx::query("UPDATE grc_access_nodes SET notes = 'reviewed' WHERE id = $1")
        .bind(script.id)
        .execute(&pools.owner)
        .await
        .unwrap();
    sqlx::query("INSERT INTO grc_access_edges (id, org_id, from_node, to_node, kind) VALUES ($1, $2, $3, $4, 'can_act_as')")
        .bind(Uuid::now_v7())
        .bind(root)
        .bind(manual)
        .bind(old)
        .execute(&pools.owner)
        .await
        .unwrap();

    // The tenant changes: Old Tool and Trial App are gone, the backup app
    // can write mail now, Notes App's token was revoked, sign-ins can't be
    // read.
    {
        let mut m = state.lock().unwrap();
        m.service_principals
            .retain(|s| s["id"] != "sp-old" && s["id"] != "sp-trial");
        m.grants.retain(|g| g["clientId"] != "sp-old");
        m.grants[0]["scope"] = json!("Mail.ReadWrite");
        m.sign_ins_forbidden = true;
        m.tokens.get_mut("bob@acme.example").unwrap().pop();
    }
    let second = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let (g, w) = (&second[0], &second[1]);
    assert_eq!(
        (w.nodes_added, w.nodes_removed, w.nodes_disabled),
        (0, 1, 1),
        "{w:?}"
    );
    assert_eq!(w.warnings.len(), 1, "{w:?}");
    assert_eq!((g.nodes_removed, g.nodes_disabled), (1, 0), "{g:?}");

    let n = nodes(&pools, root).await;
    assert!(!n.contains_key("Trial App"));
    assert!(!n.contains_key("Notes App"));
    // Kept, disabled: a person's edge points at it.
    assert_eq!(n["Old Tool"].status, "disabled");
    assert_eq!(edge_scopes(&pools, old).await, None);
    let manual_edges: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM grc_access_edges WHERE from_node = $1 AND NOT imported",
    )
    .bind(manual)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(manual_edges, 1);
    assert_eq!(n["Global admin"].notes.as_deref(), Some("by hand"));
    assert_eq!(n["Our Script"].notes.as_deref(), Some("reviewed"));
    // Last use kept while sign-ins can't be read.
    assert_eq!(
        n["Our Script"].last_used_at,
        Some(time::macros::datetime!(2026-12-20 08:00 UTC))
    );
    assert_eq!(
        edge_scopes(&pools, n["Acme Backup"].id).await,
        Some(("write".into(), vec!["Mail.ReadWrite".into()], true))
    );
    // Delegation is kept: the audit log only keeps six months.
    assert!(n.contains_key("1029384756 (domain-wide delegation)"));

    // A connection gone takes its nodes with it.
    sqlx::query("DELETE FROM connections WHERE id = $1")
        .bind(google)
        .execute(&pools.owner)
        .await
        .unwrap();
    let third = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    assert_eq!(third.len(), 1);
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM grc_access_nodes WHERE org_id = $1 AND source = 'google_workspace'",
    )
    .bind(root)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_provider_that_cant_be_read_changes_nothing() {
    let Some(db) = isolated("access_map_providers_fail").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let state: Shared = Arc::default();
    seed(&mut state.lock().unwrap());
    let port = mock(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (_, google) = connect(&pools, &crypto, root, port).await;
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto, &config);
    let ctx = RequestContext::system(Via::System);
    engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let before = nodes(&pools, root).await.len();
    // Google's sign-in is lost.
    sqlx::query("UPDATE connections SET status = 'needs_auth', tokens_sealed = NULL WHERE id = $1")
        .bind(google)
        .execute(&pools.owner)
        .await
        .unwrap();
    let again = engine.access_map_provider_sync(&ctx, root).await.unwrap();
    let g = again.iter().find(|s| s.connection_id == google).unwrap();
    assert!(!g.synced);
    assert_eq!(g.warnings.len(), 1, "{g:?}");
    assert_eq!(nodes(&pools, root).await.len(), before);
}
