//! Connection endpoints over HTTP, against a real PostgreSQL.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::{AuthConfig, AuthService};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "connection api passphrase";

const SPEC: &str = r#"
openapi: 3.0.3
info: { title: Billing, version: "1" }
servers: [{ url: "https://billing.example.com" }]
components:
  securitySchemes:
    basic: { type: http, scheme: basic }
paths:
  /invoices:
    get: { responses: { "200": { description: ok } } }
"#;

fn crypto(pools: &TestPools) -> Crypto {
    Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring())
}

fn app(pools: &TestPools) -> axum::Router {
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto(pools),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    router(AppState::new(
        pools.app.clone(),
        auth,
        crypto(pools),
        config,
    ))
}

async fn user(pools: &TestPools, owner: bool) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("int").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Integration User", PASSWORD)
        .await
        .unwrap();
    if owner {
        huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    (u.id, email)
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: &str,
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
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn login(app: &axum::Router, email: &str) -> String {
    huxley_testkit::sign_in(app, email, PASSWORD).await
}

async fn provider_org(pools: &TestPools) -> Uuid {
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("Int"),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    org.id
}

async fn child_org(pools: &TestPools, parent: Uuid, kind: huxley_orgs::OrgKind) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(&mut tx, &ctx, parent, kind, &unique("Child"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    org.id
}

#[tokio::test]
async fn connections_keep_secrets_write_only() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let client = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let (_, integration) = call(
        &app,
        "POST",
        "/api/v1/integrations",
        &owner,
        Some(json!({ "orgId": msp, "spec": SPEC })),
    )
    .await;
    let integration_id = integration["id"].as_str().unwrap().to_owned();

    // A client org uses its MSP's integration with its own credentials.
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": client,
            "integrationId": integration_id,
            "connection": {
                "name": "Client billing",
                "authScheme": "basic",
                "settings": { "username": "client-svc" },
                "secrets": { "password": "s3cret-pass" }
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["secretFields"], json!(["password"]));
    assert_eq!(created["settings"], json!({ "username": "client-svc" }));
    assert!(!created.to_string().contains("s3cret-pass"));
    let id = created["id"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/connections/{id}");

    // Changing the name without secrets keeps the password.
    let (status, updated) = call(
        &app,
        "PUT",
        &uri,
        &owner,
        Some(json!({
            "name": "Billing",
            "authScheme": "basic",
            "settings": { "username": "client-svc" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["secretFields"], json!(["password"]));

    let (_, listed) = call(
        &app,
        "GET",
        &format!("/api/v1/connections?integrationId={integration_id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(listed.as_array().unwrap().len(), 1);

    // Technicians see connections but can't change them.
    let (tech, email) = user(&pools, false).await;
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) \
         SELECT $1, $2, id, $3 FROM roles WHERE key = 'technician'",
    )
    .bind(Uuid::now_v7())
    .bind(tech)
    .bind(msp)
    .execute(&pools.owner)
    .await
    .unwrap();
    let tech = login(&app, &email).await;
    assert_eq!(call(&app, "GET", &uri, &tech, None).await.0, StatusCode::OK);
    assert_eq!(
        call(&app, "DELETE", &uri, &tech, None).await.0,
        StatusCode::FORBIDDEN
    );

    assert_eq!(
        call(&app, "DELETE", &uri, &owner, None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, "GET", &uri, &owner, None).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn connections_are_checked_before_saving() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let (_, integration) = call(
        &app,
        "POST",
        "/api/v1/integrations",
        &owner,
        Some(json!({ "orgId": msp, "spec": SPEC })),
    )
    .await;
    let integration_id = integration["id"].as_str().unwrap().to_owned();

    // A missing secret is a 422 on that field.
    let (status, problem) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": integration_id,
            "connection": { "name": "No password", "authScheme": "basic", "settings": { "username": "u" } }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "secrets.password");

    // An org outside the integration's tree can't use it.
    let other = provider_org(&pools).await;
    let (status, problem) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": other,
            "integrationId": integration_id,
            "connection": { "name": "Elsewhere", "authScheme": "basic",
                            "settings": { "username": "u" }, "secrets": { "password": "p" } }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "integrationId");
}

const OAUTH_SPEC: &str = r#"
openapi: 3.0.3
info: { title: Signed API, version: "1" }
servers: [{ url: "https://signed.example.com" }]
components:
  securitySchemes:
    user:
      type: oauth2
      flows:
        authorizationCode:
          authorizationUrl: https://login.example.com/authorize
          tokenUrl: https://login.example.com/token
          scopes: { read: Read }
paths:
  /me:
    get: { responses: { "200": { description: ok } } }
"#;

#[tokio::test]
async fn sign_in_redirects_to_the_provider_and_back_to_the_app() {
    let Some(pools) = pools().await else { return };
    // Without a public URL, providers couldn't send anyone back.
    let plain = router(AppState::new(
        pools.app.clone(),
        AuthService::new(pools.app.clone(), AuthConfig::default(), crypto(&pools)),
        crypto(&pools),
        ApiConfig::default(),
    ));
    let app = app_with_public_url(&pools);
    let msp = provider_org(&pools).await;
    let email = user(&pools, true).await.1;
    let owner = login(&app, &email).await;
    let (_, integration) = call(
        &app,
        "POST",
        "/api/v1/integrations",
        &owner,
        Some(json!({ "orgId": msp, "spec": OAUTH_SPEC })),
    )
    .await;
    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": integration["id"],
            "connection": { "name": "Me", "authScheme": "user",
                            "settings": { "client_id": "huxley-app" },
                            "secrets": { "client_secret": "s" } }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    assert_eq!(connection["status"], "needs_auth");
    let start = format!(
        "/api/v1/connections/{}/sign-in",
        connection["id"].as_str().unwrap()
    );

    // Sessions live in the database, so the same session works on both.
    let (status, _) = call(&plain, "POST", &start, &owner, None).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, started) = call(&app, "POST", &start, &owner, None).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = started["authorizeUrl"].as_str().unwrap();
    assert!(
        url.starts_with("https://login.example.com/authorize?"),
        "{url}"
    );
    assert!(url.contains("client_id=huxley-app"));
    assert!(
        url.contains(
            "redirect_uri=https%3A%2F%2Fhuxley.example.com%2Fintegrations%2Foauth%2Fcallback"
        ),
        "{url}"
    );
    assert!(url.contains("code_challenge_method=S256"));

    // A made-up state is refused before any provider is called.
    let (status, problem) = call(
        &app,
        "POST",
        "/api/v1/connections/sign-in/complete",
        &owner,
        Some(json!({ "state": "made-up", "code": "c" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "state");
}

fn app_with_public_url(pools: &TestPools) -> axum::Router {
    let config = AuthConfig {
        public_url: Some("https://huxley.example.com/".into()),
        ..huxley_testkit::auth_config()
    };
    let auth = AuthService::new(pools.app.clone(), config, crypto(pools));
    router(AppState::new(
        pools.app.clone(),
        auth,
        crypto(pools),
        ApiConfig {
            login_attempts_per_minute: 1000,
            ..ApiConfig::default()
        },
    ))
}

#[tokio::test]
async fn only_sign_in_connections_start_a_sign_in() {
    let Some(pools) = pools().await else { return };
    let app = app_with_public_url(&pools);
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    // Connections that don't sign in can't start one.
    let (_, basic) = call(
        &app,
        "POST",
        "/api/v1/integrations",
        &owner,
        Some(json!({ "orgId": msp, "spec": SPEC })),
    )
    .await;
    let (_, other) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": basic["id"],
            "connection": { "name": "Basic", "authScheme": "basic",
                            "settings": { "username": "u" }, "secrets": { "password": "p" } }
        })),
    )
    .await;
    let (status, _) = call(
        &app,
        "POST",
        &format!(
            "/api/v1/connections/{}/sign-in",
            other["id"].as_str().unwrap()
        ),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn microsoft_graph_connections_check_their_tenant() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    // Huxley's Microsoft Graph pack's spec (packs/msgraph), imported.
    let spec = include_str!("../../../packs/msgraph/integrations/msgraph.yaml");
    let (status, added) = call(
        &app,
        "POST",
        "/api/v1/integrations",
        &owner,
        Some(json!({ "orgId": msp, "key": "msgraph", "spec": spec })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["key"], "msgraph");
    let id = added["id"].as_str().unwrap().to_owned();

    // Its token URL takes the tenant, which must be safe.
    let connection = |tenant: &str| {
        json!({ "orgId": msp, "integrationId": id, "connection": {
            "name": "Contoso", "authScheme": "app", "serverVariables": { "tenant": tenant },
            "settings": { "client_id": "abc" }, "secrets": { "client_secret": "s3cret" } } })
    };
    let (status, problem) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(connection("evil.com/x")),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "serverVariables.tenant");
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(connection("contoso.onmicrosoft.com")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    // A partner connection: the tenant comes from each organization's variable.
    let mut partner = connection("{{ vars.m365_tenant }}");
    partner["connection"]["name"] = json!("Partner");
    let (status, created) = call(&app, "POST", "/api/v1/connections", &owner, Some(partner)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mcp_servers_are_integrations_with_connections() {
    let Some(pools) = pools().await else { return };
    let app = app_with_public_url(&pools);
    let msp = provider_org(&pools).await;
    let client = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let key = format!("docs-{}", &Uuid::now_v7().simple().to_string()[24..]);

    // Checked before anything is saved.
    for (body, field) in [
        (
            json!({ "url": "ftp://x.example/mcp", "auth": { "type": "none" } }),
            "url",
        ),
        (
            json!({ "url": "https://x.example/mcp", "auth": { "type": "header", "name": "two words" } }),
            "auth.name",
        ),
    ] {
        let mut body = body;
        body["orgId"] = json!(msp);
        body["name"] = json!("Docs");
        let (status, problem) =
            call(&app, "POST", "/api/v1/integrations/mcp", &owner, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
        assert_eq!(problem["errors"][0]["pointer"], field, "{problem}");
    }

    let (status, server) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp",
        &owner,
        Some(json!({ "orgId": msp, "key": key, "name": "Vendor Docs",
                     "description": "Search the docs",
                     "url": "https://127.0.0.1/mcp", "auth": { "type": "bearer" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{server}");
    assert_eq!(server["definition"]["sourceFormat"], "mcp");
    assert_eq!(server["definition"]["actions"], json!([]));
    assert_eq!(server["definition"]["authSchemes"][0]["key"], "token");

    let (_, overview) = call(&app, "GET", "/api/v1/integrations/overview", &owner, None).await;
    let listed = overview
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["key"] == key.as_str())
        .unwrap();
    assert_eq!(listed["kind"], "mcp");

    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": server["id"],
            "connection": { "name": "Main", "key": "main", "authScheme": "token",
                            "secrets": { "token": "t-1" }, "shared": true }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");

    // The client's workflows can call it through the shared connection.
    let (status, servers) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/mcp/servers?orgId={client}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{servers}");
    let found = servers
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key.as_str())
        .unwrap();
    assert_eq!(found["url"], "https://127.0.0.1/mcp");
    assert_eq!(found["connections"][0]["key"], "main");

    // Listing tools goes through the egress policy: 127.0.0.1 isn't public.
    let (status, problem) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/mcp/tools?orgId={client}&server={key}&refresh=true"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(
        problem["type"].as_str().map(|t| t.ends_with("mcp-failed")),
        Some(true),
        "{problem}"
    );

    // Workflows naming a server that isn't there, or isn't MCP, get problems.
    let doc = json!({
        "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
        "metadata": { "key": format!("ask-{key}"), "name": "Ask" },
        "spec": { "steps": [
            { "id": "ok", "type": "mcp.call", "server": key, "tool": "search" },
            { "id": "missing", "type": "mcp.call", "server": "nowhere-at-all", "tool": "search" }
        ] }
    });
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/workflows",
        &owner,
        Some(json!({ "orgId": client, "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let problems: Vec<&str> = created["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["path"].as_str())
        .collect();
    assert_eq!(problems, ["spec.steps[1].server"], "{created}");
}

#[tokio::test]
async fn mcp_sign_ins_send_the_resource() {
    let Some(pools) = pools().await else { return };
    let app = app_with_public_url(&pools);
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let (status, server) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp",
        &owner,
        Some(json!({ "orgId": msp, "name": unique("Signed"),
                     "url": "https://mcp.example.com/mcp",
                     "auth": { "type": "oauth2", "authorizationUrl": "https://auth.example.com/authorize",
                               "tokenUrl": "https://auth.example.com/token", "scopes": ["tools"] } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{server}");
    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": server["id"],
            "connection": { "name": "Me", "authScheme": "oauth",
                            "settings": { "client_id": "huxley-app" },
                            "secrets": { "client_secret": "s" } }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    let start = format!(
        "/api/v1/connections/{}/sign-in",
        connection["id"].as_str().unwrap()
    );
    let (status, started) = call(&app, "POST", &start, &owner, None).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = started["authorizeUrl"].as_str().unwrap();
    assert!(
        url.starts_with("https://auth.example.com/authorize?"),
        "{url}"
    );
    assert!(url.contains("scope=tools"), "{url}");
    assert!(
        url.contains("resource=https%3A%2F%2Fmcp.example.com%2Fmcp"),
        "{url}"
    );
}

#[tokio::test]
async fn mcp_sign_in_discovery_and_registration_urls_are_checked() {
    let Some(pools) = pools().await else { return };
    let app = app_with_public_url(&pools);
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let nobody = login(&app, &user(&pools, false).await.1).await;
    let discover = |url: &str| json!({ "orgId": msp, "url": url });

    // Discovery asks the server, so it needs integration:manage (without
    // access to the organization it isn't there at all).
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp/discover",
        &nobody,
        Some(discover("https://mcp.example.com/mcp")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, problem) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp/discover",
        &owner,
        Some(discover("ftp://mcp.example.com/mcp")),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "url", "{problem}");
    // Plain http to another host is refused before asking it.
    let (status, problem) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp/discover",
        &owner,
        Some(discover("http://mcp.example.com/mcp")),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|t| t.ends_with("mcp-discovery-failed")),
        "{problem}"
    );

    let oauth = |registration: &str| {
        json!({ "orgId": msp, "name": unique("Registered"), "url": "https://mcp.example.com/mcp",
                "auth": { "type": "oauth2", "authorizationUrl": "https://auth.example.com/authorize",
                          "tokenUrl": "https://auth.example.com/token", "scopes": [],
                          "registrationUrl": registration } })
    };
    let (status, problem) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp",
        &owner,
        Some(oauth("http://auth.example.com/register")),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(
        problem["errors"][0]["pointer"], "auth.registrationUrl",
        "{problem}"
    );
    let (status, server) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp",
        &owner,
        Some(oauth("https://auth.example.com/register")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{server}");
    assert_eq!(
        server["definition"]["authSchemes"][0]["registrationUrl"],
        "https://auth.example.com/register"
    );
    // With a registration URL, a connection needs no client of its own.
    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": server["id"],
            "connection": { "name": "Registered", "authScheme": "oauth" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    assert_eq!(connection["status"], "needs_auth");
}

#[tokio::test]
async fn huxley_serves_its_client_metadata_document_and_signs_in_with_it() {
    let Some(pools) = pools().await else { return };
    let app = app_with_public_url(&pools);
    let document = "https://huxley.example.com/api/v1/connections/oauth-client";
    // Public: the provider fetches it without credentials.
    let (status, doc) = call(&app, "GET", "/api/v1/connections/oauth-client", "", None).await;
    assert_eq!(status, StatusCode::OK, "{doc}");
    assert_eq!(doc["client_id"], document);
    assert_eq!(
        doc["redirect_uris"],
        json!(["https://huxley.example.com/integrations/oauth/callback"])
    );
    assert_eq!(doc["token_endpoint_auth_method"], "none");
    // Not without an https address: the provider couldn't fetch it.
    let plain = router(AppState::new(
        pools.app.clone(),
        AuthService::new(
            pools.app.clone(),
            AuthConfig {
                public_url: Some("http://localhost:5173".into()),
                ..huxley_testkit::auth_config()
            },
            crypto(&pools),
        ),
        crypto(&pools),
        ApiConfig::default(),
    ));
    let (status, _) = call(&plain, "GET", "/api/v1/connections/oauth-client", "", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A server whose sign-in takes the document: no client ID needed.
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let (status, server) = call(
        &app,
        "POST",
        "/api/v1/integrations/mcp",
        &owner,
        Some(json!({ "orgId": msp, "name": unique("Documents"), "url": "https://mcp.example.com/mcp",
                     "auth": { "type": "oauth2", "authorizationUrl": "https://auth.example.com/authorize",
                               "tokenUrl": "https://auth.example.com/token", "scopes": [],
                               "clientIdMetadataDocument": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{server}");
    assert_eq!(
        server["definition"]["authSchemes"][0]["clientIdMetadataDocument"],
        true
    );
    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": server["id"],
            "connection": { "name": "Documents", "authScheme": "oauth" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    let id = connection["id"].as_str().unwrap();
    let (status, started) = call(
        &app,
        "POST",
        &format!("/api/v1/connections/{id}/sign-in"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = started["authorizeUrl"].as_str().unwrap();
    assert!(
        url.contains(
            "client_id=https%3A%2F%2Fhuxley.example.com%2Fapi%2Fv1%2Fconnections%2Foauth-client"
        ),
        "{url}"
    );
    // Deleting it is fine with nothing to delete at the provider.
    let (status, _) = call(
        &app,
        "DELETE",
        &format!("/api/v1/connections/{id}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn storage_integrations_come_with_their_first_connection() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let client = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let key = format!("files-{}", &Uuid::now_v7().simple().to_string()[24..]);

    // Checked before anything is saved.
    for (body, field) in [
        (json!({ "provider": "s3" }), "region"),
        (json!({ "provider": "s3", "url": "ftp://x" }), "url"),
        (json!({ "provider": "azure_blob" }), "account"),
        (
            json!({ "provider": "azure_blob", "account": "contoso",
                    "credentials": { "type": "keys", "accessKeyId": "a", "secretAccessKey": "b" } }),
            "credentials",
        ),
    ] {
        let mut body = body;
        body["orgId"] = json!(msp);
        let (status, problem) = call(
            &app,
            "POST",
            "/api/v1/integrations/storage",
            &owner,
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
        assert_eq!(problem["errors"][0]["pointer"], field, "{problem}");
    }

    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/integrations/storage",
        &owner,
        Some(
            json!({ "orgId": msp, "key": key, "provider": "s3", "title": "Wasabi",
                     "url": "https://s3.eu-central-1.wasabisys.com", "region": "eu-central-1",
                     "bucket": "acme",
                     "credentials": { "type": "keys", "accessKeyId": "AKIA1",
                                      "secretAccessKey": "never-shown" } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let definition = &created["integration"]["definition"];
    assert_eq!(definition["sourceFormat"], "storage");
    assert_eq!(definition["storage"]["provider"], "s3");
    assert_eq!(definition["storage"]["pathStyle"], true);
    assert_eq!(definition["storage"]["bucket"], "acme");
    assert_eq!(created["connection"]["authScheme"], "keys");
    assert_eq!(created["connection"]["settings"]["username"], "AKIA1");
    assert_eq!(created["connection"]["shared"], true);
    assert!(!created.to_string().contains("never-shown"));

    let (_, overview) = call(&app, "GET", "/api/v1/integrations/overview", &owner, None).await;
    let listed = overview
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["key"] == key.as_str())
        .unwrap();
    assert_eq!(listed["kind"], "storage");

    // The client's workflows can use it through the shared connection.
    let (status, available) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/storage/available?orgId={client}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{available}");
    let found = available
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key.as_str())
        .unwrap();
    assert_eq!(found["profile"]["region"], "eu-central-1");
    assert_eq!(found["connections"][0]["authScheme"], "keys");

    // Azure with a SAS token.
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/integrations/storage",
        &owner,
        Some(
            json!({ "orgId": msp, "key": format!("{key}-az"), "provider": "azure_blob",
                     "account": "contoso",
                     "credentials": { "type": "sas", "token": "?sv=2022-11-02&sig=x" } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(
        created["integration"]["definition"]["servers"][0]["url"],
        "https://contoso.blob.core.windows.net"
    );
    assert_eq!(created["connection"]["authScheme"], "sas");

    // Workflows naming one that isn't there, or isn't storage, get problems.
    let doc = json!({
        "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
        "metadata": { "key": format!("put-{key}"), "name": "Put" },
        "spec": { "steps": [
            { "id": "ok", "type": "storage.put", "storage": key,
              "with": { "key": "a.txt", "text": "hi" } },
            { "id": "missing", "type": "storage.list", "storage": "nowhere-at-all" }
        ] }
    });
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/workflows",
        &owner,
        Some(json!({ "orgId": client, "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let problems: Vec<&str> = created["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["path"].as_str())
        .collect();
    assert_eq!(problems, ["spec.steps[1].storage"], "{created}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // validation, add, connect, list, schema, problems
async fn graphql_apis_are_integrations_with_connections() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let client = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let key = format!("gql-{}", &Uuid::now_v7().simple().to_string()[24..]);

    // Checked before anything is saved.
    for (body, field) in [
        (
            json!({ "url": "ftp://x.example/graphql", "auth": { "type": "none" } }),
            "url",
        ),
        (
            json!({ "url": "https://x.example/graphql", "auth": { "type": "header", "name": "two words" } }),
            "auth.name",
        ),
        (
            json!({ "url": "https://x.example/graphql", "auth": { "type": "oauth2ClientCredentials", "tokenUrl": "nope" } }),
            "auth.tokenUrl",
        ),
    ] {
        let mut body = body;
        body["orgId"] = json!(msp);
        body["name"] = json!("Helpdesk");
        let (status, problem) = call(
            &app,
            "POST",
            "/api/v1/integrations/graphql",
            &owner,
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
        assert_eq!(problem["errors"][0]["pointer"], field, "{problem}");
    }
    // Only for those who manage integrations (this user has no role).
    let nobody = login(&app, &user(&pools, false).await.1).await;
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql",
        &nobody,
        Some(json!({ "orgId": msp, "name": "X", "url": "https://x.example/graphql", "auth": { "type": "none" } })),
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );

    let (status, api) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql",
        &owner,
        Some(json!({ "orgId": msp, "key": key, "name": "Helpdesk",
                     "url": "https://127.0.0.1/graphql", "auth": { "type": "bearer" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{api}");
    assert_eq!(api["definition"]["sourceFormat"], "graphql");
    assert_eq!(api["definition"]["actions"], json!([]));

    let (_, overview) = call(&app, "GET", "/api/v1/integrations/overview", &owner, None).await;
    let listed = overview
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["key"] == key.as_str())
        .unwrap();
    assert_eq!(listed["kind"], "graphql");

    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": api["id"],
            "connection": { "name": "Main", "key": "main", "authScheme": "token",
                            "secrets": { "token": "t-1" }, "shared": true }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");

    // The client's workflows can call it through the shared connection.
    let (status, apis) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/apis?orgId={client}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{apis}");
    let found = apis
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key.as_str())
        .unwrap();
    assert_eq!(found["url"], "https://127.0.0.1/graphql");
    assert_eq!(found["connections"][0]["key"], "main");
    assert!(!apis.to_string().contains("t-1"));

    // Introspection goes through the egress policy: 127.0.0.1 isn't public.
    let (status, problem) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/schema?orgId={client}&api={key}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(
        problem["type"]
            .as_str()
            .map(|t| t.ends_with("graphql-schema-failed")),
        Some(true),
        "{problem}"
    );
    // It calls the API with the connection's credentials: workflow:write
    // (this user has none).
    let (status, _) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/schema?orgId={client}&api={key}"),
        &nobody,
        None,
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );

    // Workflows naming an API that isn't there get problems.
    let doc = json!({
        "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
        "metadata": { "key": format!("q-{key}"), "name": "Query" },
        "spec": { "steps": [
            { "id": "ok", "type": "graphql.request", "api": key, "with": { "query": "{ a }" } },
            { "id": "missing", "type": "graphql.request", "api": "nowhere-at-all", "with": { "query": "{ a }" } }
        ] }
    });
    let (status, created) = call(
        &app,
        "POST",
        "/api/v1/workflows",
        &owner,
        Some(json!({ "orgId": client, "document": doc })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let problems: Vec<&str> = created["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["path"].as_str())
        .collect();
    assert_eq!(problems, ["spec.steps[1].api"], "{created}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // test, connect, permissions, settings
async fn a_graphql_api_is_tested_and_its_settings_changed() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let client = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let nobody = login(&app, &user(&pools, false).await.1).await;
    let key = format!("gqt-{}", &Uuid::now_v7().simple().to_string()[24..]);
    let (status, api) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql",
        &owner,
        Some(json!({ "orgId": msp, "key": key, "name": "Helpdesk",
                     "url": "https://127.0.0.1/graphql", "auth": { "type": "bearer" },
                     "persistedQueries": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{api}");
    assert_eq!(api["definition"]["graphql"]["persistedQueries"], true);
    let id = api["id"].as_str().unwrap().to_owned();

    // No connection yet: the test says so.
    let test = json!({ "orgId": client, "api": key });
    let (status, result) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql/test",
        &owner,
        Some(test.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], false);
    assert_eq!(result["kind"], "connection", "{result}");
    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({
            "orgId": msp,
            "integrationId": id,
            "connection": { "name": "Main", "key": "main", "authScheme": "token",
                            "secrets": { "token": "t-1" }, "shared": true }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    // Through the egress policy, like a run: 127.0.0.1 isn't public.
    let (_, result) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql/test",
        &owner,
        Some(test.clone()),
    )
    .await;
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["kind"], "egress", "{result}");
    // It uses the connection's credentials: workflow:write or
    // connection:manage there.
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql/test",
        &nobody,
        Some(test),
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );

    // Persisted queries off: the next version, the rest of the document kept.
    let path = format!("/api/v1/integrations/{id}/graphql/settings");
    let (status, updated) = call(
        &app,
        "PUT",
        &path,
        &owner,
        Some(json!({ "persistedQueries": false, "baseVersion": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["currentVersion"], 2, "{updated}");
    assert!(
        updated["definition"]["graphql"]
            .get("persistedQueries")
            .is_none()
    );
    assert_eq!(
        updated["definition"]["servers"][0]["url"],
        "https://127.0.0.1/graphql"
    );
    assert_eq!(updated["definition"]["authSchemes"][0]["key"], "token");
    // Against an old version: nothing applied.
    let (status, _) = call(
        &app,
        "PUT",
        &path,
        &owner,
        Some(json!({ "persistedQueries": true, "baseVersion": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        &app,
        "PUT",
        &path,
        &nobody,
        Some(json!({ "persistedQueries": true })),
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
}

#[tokio::test]
async fn a_graphql_apis_operations_become_actions_by_its_managers() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let client = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let nobody = login(&app, &user(&pools, false).await.1).await;
    let key = format!("gqo-{}", &Uuid::now_v7().simple().to_string()[24..]);
    let (status, api) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql",
        &owner,
        Some(json!({ "orgId": msp, "key": key, "name": "Helpdesk",
                     "url": "https://127.0.0.1/graphql", "auth": { "type": "none" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{api}");
    let path = format!(
        "/api/v1/integrations/{}/graphql/operations",
        api["id"].as_str().unwrap()
    );
    let (status, _) = call(&app, "PUT", &path, &nobody, Some(json!({}))).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    // The schema is read through the egress policy: 127.0.0.1 isn't public.
    let (status, problem) = call(&app, "PUT", &path, &owner, Some(json!({}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|t| t.ends_with("graphql-schema-failed")),
        "{problem}"
    );
    // Taking them away needs no schema: a new version without actions.
    let (status, updated) = call(
        &app,
        "PUT",
        &path,
        &owner,
        Some(json!({ "remove": true, "baseVersion": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["currentVersion"], 2);
    assert_eq!(updated["definition"]["actions"], json!([]));

    // Nothing read for the client yet: cachedOnly doesn't call the API.
    let (status, problem) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/schema?orgId={client}&api={key}&cachedOnly=true"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{problem}");
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|t| t.ends_with("graphql-schema-not-read")),
        "{problem}"
    );
    // A kept schema is still the connection's credentials' view: workflow:write.
    let (status, _) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/schema?orgId={client}&api={key}&cachedOnly=true"),
        &nobody,
        None,
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
}

#[tokio::test]
async fn try_it_calls_a_graphql_query_action_but_not_a_mutation() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let key = format!("gqp-{}", &Uuid::now_v7().simple().to_string()[24..]);
    let spec = r#"graphql:
  url: https://127.0.0.1/graphql
  title: Helpdesk
  operations:
    - key: tickets
      query: "query($after: String) { tickets(after: $after) { nodes { id } pageInfo { endCursor hasNextPage } } }"
      variables: { after: String }
    - key: close
      query: "mutation($id: ID!) { close(id: $id) { id } }"
      variables: { id: "ID!" }
"#;
    let (status, api) = call(
        &app,
        "POST",
        "/api/v1/integrations",
        &owner,
        Some(json!({ "orgId": msp, "key": key, "spec": spec })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{api}");
    let id = api["id"].as_str().unwrap().to_owned();
    let (status, connection) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({ "orgId": msp, "integrationId": id,
                     "connection": { "name": "Main", "key": "main" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    let body = json!({ "connectionId": connection["id"] });

    // A query reads only: Try It calls it (sc-392), through the egress
    // policy like a run, so 127.0.0.1 fails here as a call.
    let (status, problem) = call(
        &app,
        "POST",
        &format!("/api/v1/integrations/{id}/actions/tickets/detect-pagination"),
        &owner,
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|t| t.ends_with("call-failed")),
        "{problem}"
    );
    // A mutation doesn't: refused before anything is sent.
    let (status, problem) = call(
        &app,
        "POST",
        &format!("/api/v1/integrations/{id}/actions/close/detect-pagination"),
        &owner,
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "connectionId", "{problem}");
    // From the document alone: the operation's pageInfo.
    let (status, guess) = call(
        &app,
        "POST",
        &format!("/api/v1/integrations/{id}/actions/tickets/detect-pagination"),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{guess}");
    assert_eq!(guess["source"], "spec");
}

#[tokio::test]
async fn a_graphql_api_lists_clients_with_their_own_connections() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let client = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let other = child_org(&pools, msp, huxley_orgs::OrgKind::Client).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let nobody = login(&app, &user(&pools, false).await.1).await;
    let key = format!("gqc-{}", &Uuid::now_v7().simple().to_string()[24..]);
    let (status, api) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql",
        &owner,
        Some(json!({ "orgId": msp, "key": key, "name": "Helpdesk",
                     "url": "https://127.0.0.1/graphql", "auth": { "type": "bearer" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{api}");
    for (org, name, key) in [(msp, "Main", "main"), (client, "Acme", "acme")] {
        let (status, connection) = call(
            &app,
            "POST",
            "/api/v1/connections",
            &owner,
            Some(json!({
                "orgId": org,
                "integrationId": api["id"],
                "connection": { "name": name, "key": key, "authScheme": "token",
                                "secrets": { "token": "t-1" }, "shared": org == msp }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{connection}");
    }

    // From the MSP: its own connection, and the one client with its own.
    let (status, apis) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/apis?orgId={msp}"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{apis}");
    let found = apis
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key.as_str())
        .unwrap();
    assert_eq!(found["connections"][0]["key"], "main");
    let clients = found["clients"].as_array().unwrap();
    assert_eq!(clients.len(), 1, "{found}");
    assert_eq!(clients[0]["orgId"], client.to_string());
    assert_eq!(clients[0]["connections"][0]["key"], "acme");
    assert!(!found.to_string().contains(&other.to_string()));
    // From the client itself: nothing below it.
    let (_, apis) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/apis?orgId={client}"),
        &owner,
        None,
    )
    .await;
    let found = apis
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key.as_str())
        .unwrap();
    assert_eq!(found["clients"], json!([]));
    assert_eq!(found["connections"][0]["key"], "acme", "its own first");

    // Reading the schema as the client goes through the client's own
    // connection, under the egress policy (127.0.0.1 isn't public), and
    // needs workflow:write there.
    let path =
        format!("/api/v1/integrations/graphql/schema?orgId={client}&api={key}&connection=acme");
    let (status, problem) = call(&app, "GET", &path, &owner, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|t| t.ends_with("graphql-schema-failed")),
        "{problem}"
    );
    let (status, _) = call(&app, "GET", &path, &nobody, None).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    // The client's connection isn't the MSP's to use.
    let (status, problem) = call(
        &app,
        "GET",
        &format!("/api/v1/integrations/graphql/schema?orgId={msp}&api={key}&connection=acme"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(
        !problem.to_string().contains("egress"),
        "never sent: {problem}"
    );
}

#[tokio::test]
async fn a_subscription_is_tried_only_by_workflow_writers_and_only_as_one() {
    let Some(pools) = pools().await else { return };
    let app = app(&pools);
    let msp = provider_org(&pools).await;
    let owner = login(&app, &user(&pools, true).await.1).await;
    let nobody = login(&app, &user(&pools, false).await.1).await;
    let key = format!("gqs-{}", &Uuid::now_v7().simple().to_string()[24..]);
    let (status, api) = call(
        &app,
        "POST",
        "/api/v1/integrations/graphql",
        &owner,
        Some(json!({ "orgId": msp, "key": key, "name": "Live",
                     "url": "https://127.0.0.1/graphql", "auth": { "type": "none" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{api}");
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/connections",
        &owner,
        Some(json!({ "orgId": msp, "integrationId": api["id"],
                     "connection": { "name": "Main", "key": "main" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let path = "/api/v1/integrations/graphql/subscription-try";
    let body = json!({ "orgId": msp, "api": key, "query": "subscription { ticketCreated { id } }",
                       "seconds": 1 });

    // Through the connection and the egress policy: 127.0.0.1 isn't public.
    let (status, result) = call(&app, "POST", path, &owner, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], false);
    assert_eq!(result["kind"], "egress", "{result}");
    // A query isn't a subscription: refused before anything is sent.
    let mut query = body.clone();
    query["query"] = json!("{ tickets { id } }");
    let (_, result) = call(&app, "POST", path, &owner, Some(query)).await;
    assert_eq!(result["kind"], "definition", "{result}");
    // An api or a url, not both.
    let mut both = body.clone();
    both["url"] = json!("https://elsewhere.example/graphql");
    let (status, problem) = call(&app, "POST", path, &owner, Some(both)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "url");
    // It calls the API with the connection's credentials: workflow:write.
    let (status, _) = call(&app, "POST", path, &nobody, Some(body)).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
}
