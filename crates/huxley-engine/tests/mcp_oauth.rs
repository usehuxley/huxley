//! OAuth for MCP servers (ADR-141): discovery from protected resource
//! metadata and authorization server metadata, dynamic client
//! registration, and signing in with the registered client, against a
//! fake server on localhost.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Json as AxumJson;
use axum::extract::{Form, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig};
use huxley_integrations::connections::{self, ConnectionInput, ConnectionStatus};
use huxley_integrations::mcp::{McpAuth, document};
use huxley_integrations::{oauth, store};
use serde_json::{Value as Json, json};
use uuid::Uuid;

#[derive(Default)]
struct Fake {
    port: u16,
    registrations: Vec<Json>,
    tokens: Vec<HashMap<String, String>>,
    /// Refuse confidential clients (`client_secret_post`).
    public_only: bool,
    /// Lie about the resource in the metadata.
    wrong_resource: bool,
    /// Accept client ID metadata documents.
    metadata_documents: bool,
    /// Clients deleted (RFC 7592): their id and the `Authorization` sent.
    deleted: Vec<(String, String)>,
    /// What a delete is answered with instead of `204`.
    refuse_deletes: Option<StatusCode>,
}

type Shared = Arc<Mutex<Fake>>;

fn base(f: &Shared) -> String {
    format!("http://localhost:{}", f.lock().unwrap().port)
}

async fn mcp(State(f): State<Shared>) -> impl IntoResponse {
    let challenge = format!(
        r#"Bearer error="invalid_token", resource_metadata="{}/.well-known/oauth-protected-resource/mcp", scope="tickets:read""#,
        base(&f)
    );
    (
        StatusCode::UNAUTHORIZED,
        [("www-authenticate", challenge)],
        "sign in",
    )
}

async fn resource(State(f): State<Shared>) -> AxumJson<Json> {
    let base = base(&f);
    let wrong = f.lock().unwrap().wrong_resource;
    AxumJson(json!({
        "resource": if wrong { "https://elsewhere.example.com/mcp".to_owned() } else { format!("{base}/mcp") },
        "resource_name": "Fake Tickets",
        "authorization_servers": [format!("{base}/auth")],
        "scopes_supported": ["tickets:read", "tickets:write"],
    }))
}

async fn issuer(State(f): State<Shared>) -> AxumJson<Json> {
    let base = base(&f);
    let documents = f.lock().unwrap().metadata_documents;
    AxumJson(json!({
        "client_id_metadata_document_supported": documents,
        "issuer": format!("{base}/auth"),
        "authorization_endpoint": format!("{base}/auth/authorize"),
        "token_endpoint": format!("{base}/auth/token"),
        "registration_endpoint": format!("{base}/auth/register"),
        "code_challenge_methods_supported": ["S256"],
        "response_types_supported": ["code"],
    }))
}

async fn register(State(f): State<Shared>, AxumJson(body): AxumJson<Json>) -> impl IntoResponse {
    let mut f = f.lock().unwrap();
    f.registrations.push(body.clone());
    let n = f.registrations.len();
    let method = body["token_endpoint_auth_method"]
        .as_str()
        .unwrap_or_default();
    if f.public_only && method != "none" {
        return (
            StatusCode::BAD_REQUEST,
            AxumJson(
                json!({ "error": "invalid_client_metadata", "error_description": "public clients only" }),
            ),
        );
    }
    let port = f.port;
    let mut answer = json!({
        "client_id": format!("dyn-{n}"),
        "registration_access_token": format!("rat-{n}"),
        "registration_client_uri": format!("http://localhost:{port}/auth/register/dyn-{n}"),
        "redirect_uris": body["redirect_uris"],
        "token_endpoint_auth_method": method,
        "client_secret_expires_at": 0,
    });
    if method != "none" {
        answer["client_secret"] = json!(format!("dyn-secret-{n}"));
    }
    (StatusCode::CREATED, AxumJson(answer))
}

async fn unregister(
    State(f): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
) -> StatusCode {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut f = f.lock().unwrap();
    if let Some(status) = f.refuse_deletes {
        return status;
    }
    f.deleted.push((id, auth));
    StatusCode::NO_CONTENT
}

async fn token(
    State(f): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> AxumJson<Json> {
    f.lock().unwrap().tokens.push(form);
    AxumJson(
        json!({ "access_token": "mcp-access", "refresh_token": "mcp-refresh", "expires_in": 3600 }),
    )
}

struct Harness {
    _db: IsolatedDb,
    pools: TestPools,
    engine: Engine,
    crypto: Crypto,
    org: Uuid,
    fake: Shared,
}

async fn harness() -> Option<Harness> {
    let db = isolated("mcp_oauth").await?;
    let pools = db.pools.clone();
    let org = ensure_root(&pools).await;
    let fake: Shared = Arc::default();
    let app = axum::Router::new()
        .route("/mcp", post(mcp))
        .route("/.well-known/oauth-protected-resource/mcp", get(resource))
        .route("/.well-known/oauth-authorization-server/auth", get(issuer))
        .route("/auth/register", post(register))
        .route("/auth/register/{id}", axum::routing::delete(unregister))
        .route("/auth/token", post(token))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    fake.lock().unwrap().port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(pools.app.clone(), crypto.clone(), &config);
    Some(Harness {
        _db: db,
        pools,
        engine,
        crypto,
        org,
        fake,
    })
}

impl Harness {
    /// Adds the server as discovery describes it, with a connection that
    /// has no client of its own.
    async fn server_and_connection(&self, key: &str) -> Uuid {
        let url = format!("{}/mcp", base(&self.fake));
        let found = self.engine.discover_mcp_auth(&url).await.unwrap();
        self.connection_for(
            key,
            &McpAuth::OAuth2 {
                authorization_url: found.authorization_url,
                token_url: found.token_url,
                scopes: found.scopes,
                registration_url: found.registration_url,
                client_id_metadata_document: found.client_id_metadata_document,
            },
        )
        .await
    }

    /// Adds the server signing in as `auth` says, with a connection that
    /// has no client of its own.
    async fn connection_for(&self, key: &str, auth: &McpAuth) -> Uuid {
        let url = format!("{}/mcp", base(&self.fake));
        let doc = document(&url, "Fake Tickets", None, auth);
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let integration = store::create(&mut tx, &ctx, self.org, Some(key), &doc.to_string())
            .await
            .unwrap();
        let input = ConnectionInput {
            name: "Main".into(),
            key: Some(key.into()),
            auth_scheme: Some("oauth".into()),
            ..ConnectionInput::default()
        };
        let view = connections::create(
            &mut tx,
            &self.crypto,
            &ctx,
            self.org,
            integration.summary.id,
            &input,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        view.id
    }

    async fn user(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, 'Signer')")
            .bind(id)
            .bind(format!("{}@example.com", id.simple()))
            .execute(&self.pools.owner)
            .await
            .unwrap();
        id
    }

    async fn begin(&self, id: Uuid, user: Uuid, redirect: &str) -> HashMap<String, String> {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let url = oauth::begin_sign_in(&mut tx, id, user, redirect)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        url::Url::parse(&url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect()
    }
}

const REDIRECT: &str = "https://huxley.example.com/integrations/oauth/callback";

#[tokio::test]
async fn discovery_finds_the_endpoints_from_the_servers_metadata() {
    let Some(h) = harness().await else { return };
    let base = base(&h.fake);
    let found = h
        .engine
        .discover_mcp_auth(&format!("{base}/mcp"))
        .await
        .unwrap();
    assert_eq!(found.resource, format!("{base}/mcp"));
    assert_eq!(found.resource_name.as_deref(), Some("Fake Tickets"));
    assert_eq!(found.issuer, format!("{base}/auth"));
    assert_eq!(found.authorization_url, format!("{base}/auth/authorize"));
    assert_eq!(found.token_url, format!("{base}/auth/token"));
    assert_eq!(
        found.registration_url,
        Some(format!("{base}/auth/register"))
    );
    // The 401's scope wins over the resource's list.
    assert_eq!(found.scopes, ["tickets:read"]);
    assert_eq!(found.notes, Vec::<String>::new());

    // Metadata about another resource isn't trusted.
    h.fake.lock().unwrap().wrong_resource = true;
    let err = h
        .engine
        .discover_mcp_auth(&format!("{base}/mcp"))
        .await
        .unwrap_err();
    assert!(err.contains("can't be trusted"), "{err}");

    // 127.0.0.1 isn't on this engine's private list: the egress policy
    // applies to discovery too.
    let port = h.fake.lock().unwrap().port;
    let err = h
        .engine
        .discover_mcp_auth(&format!("http://127.0.0.1:{port}/mcp"))
        .await
        .unwrap_err();
    assert!(err.contains("blocked"), "{err}");

    // Plain http to anywhere but this machine is refused before asking.
    let err = h
        .engine
        .discover_mcp_auth("http://mcp.example.com/mcp")
        .await
        .unwrap_err();
    assert!(err.contains("https"), "{err}");
}

#[tokio::test]
async fn each_connection_registers_its_own_client_and_signs_in_with_it() {
    let Some(h) = harness().await else { return };
    let ctx = RequestContext::system(Via::System);
    let id = h.server_and_connection("tickets").await;
    assert_eq!(
        connections::get(&mut h.pools.owner.acquire().await.unwrap(), id)
            .await
            .unwrap()
            .status,
        ConnectionStatus::NeedsAuth
    );

    assert!(
        h.engine
            .register_connection_client(&ctx, id, REDIRECT, None)
            .await
            .unwrap()
    );
    // Registered once: the next sign-in reuses it.
    assert!(
        !h.engine
            .register_connection_client(&ctx, id, REDIRECT, None)
            .await
            .unwrap()
    );
    {
        let f = h.fake.lock().unwrap();
        assert_eq!(f.registrations.len(), 1);
        let sent = &f.registrations[0];
        assert_eq!(sent["redirect_uris"], json!([REDIRECT]));
        assert_eq!(sent["token_endpoint_auth_method"], "client_secret_post");
        assert_eq!(
            sent["grant_types"],
            json!(["authorization_code", "refresh_token"])
        );
        assert_eq!(sent["scope"], "tickets:read");
    }
    // The secret is sealed, not stored as text.
    let (client_id, sealed): (String, Vec<u8>) = sqlx::query_as(
        "SELECT client_id, secrets_sealed FROM connection_client_registrations WHERE connection_id = $1",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(client_id, "dyn-1");
    assert!(
        !sealed.windows(12).any(|w| w == b"dyn-secret-1"),
        "the secret is stored in the clear"
    );

    let user = h.user().await;
    let query = h.begin(id, user, REDIRECT).await;
    assert_eq!(query["client_id"], "dyn-1");
    assert_eq!(query["resource"], format!("{}/mcp", base(&h.fake)));
    assert_eq!(query["scope"], "tickets:read");
    let view = h
        .engine
        .complete_sign_in(&ctx, &OrgScope::System, user, &query["state"], "the-code")
        .await
        .unwrap();
    assert_eq!(view.status, ConnectionStatus::Ready);
    {
        let resource = format!("{}/mcp", base(&h.fake));
        let f = h.fake.lock().unwrap();
        let exchange = f.tokens.last().unwrap();
        assert_eq!(exchange["client_id"], "dyn-1");
        assert_eq!(exchange["client_secret"], "dyn-secret-1");
        assert_eq!(exchange["resource"], resource);
    }

    // Another redirect URI (a new public URL) means registering again.
    assert!(
        h.engine
            .register_connection_client(
                &ctx,
                id,
                "https://new.example.com/integrations/oauth/callback",
                None
            )
            .await
            .unwrap()
    );
    // Another connection, even to the same server, gets a client of its own.
    let other = h.server_and_connection("tickets-two").await;
    h.engine
        .register_connection_client(&ctx, other, REDIRECT, None)
        .await
        .unwrap();
    assert_eq!(h.begin(other, user, REDIRECT).await["client_id"], "dyn-3");
    assert_eq!(h.fake.lock().unwrap().registrations.len(), 3);
    // Registering again deleted the client it replaced (RFC 7592), with
    // that client's registration access token.
    assert_eq!(
        h.fake.lock().unwrap().deleted,
        [("dyn-1".to_owned(), "Bearer rat-1".to_owned())]
    );
}

#[tokio::test]
async fn a_refused_client_delete_is_audited() {
    let Some(h) = harness().await else { return };
    let ctx = RequestContext::system(Via::System);
    let id = h.server_and_connection("refusing").await;
    h.engine
        .register_connection_client(&ctx, id, REDIRECT, None)
        .await
        .unwrap();
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let registered = huxley_integrations::client_registration::get(&mut tx, &h.crypto, id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    // Deleting a connection's client, with its registration access token.
    assert!(
        h.engine
            .delete_registered_client(&ctx, h.org, id, &registered)
            .await
    );
    assert_eq!(
        h.fake.lock().unwrap().deleted,
        [("dyn-1".to_owned(), "Bearer rat-1".to_owned())]
    );
    // A provider that refuses: nothing changes, but the audit log says so,
    // for an admin to clean up at the vendor (sc-307).
    h.fake.lock().unwrap().refuse_deletes = Some(StatusCode::FORBIDDEN);
    assert!(
        !h.engine
            .delete_registered_client(&ctx, h.org, id, &registered)
            .await
    );
    let (org_id, details): (Option<Uuid>, Json) = sqlx::query_as(
        "SELECT org_id, details FROM audit_events \
          WHERE action = 'connection.client_delete_failed' AND target_id = $1",
    )
    .bind(id)
    .fetch_one(&h.pools.owner)
    .await
    .unwrap();
    assert_eq!(org_id, Some(h.org));
    assert_eq!(details["clientId"], "dyn-1");
    assert!(
        details["registrationClientUri"]
            .as_str()
            .unwrap()
            .ends_with("/auth/register/dyn-1"),
        "{details}"
    );
    assert!(
        details["reason"].as_str().unwrap().contains("403"),
        "{details}"
    );
    assert!(
        !details.to_string().contains("rat-1"),
        "the token is audited"
    );
}

const DOCUMENT: &str = "https://huxley.example.com/api/v1/connections/oauth-client";

#[tokio::test]
async fn servers_that_take_metadata_documents_need_no_registration() {
    let Some(h) = harness().await else { return };
    h.fake.lock().unwrap().metadata_documents = true;
    let ctx = RequestContext::system(Via::System);
    let url = format!("{}/mcp", base(&h.fake));
    let found = h.engine.discover_mcp_auth(&url).await.unwrap();
    assert!(found.client_id_metadata_document);
    let id = h.server_and_connection("documents").await;

    // Without an https address of its own, Huxley registers as before.
    assert!(
        h.engine
            .register_connection_client(&ctx, id, REDIRECT, None)
            .await
            .unwrap()
    );
    assert_eq!(h.fake.lock().unwrap().registrations.len(), 1);

    // With one, its metadata document is the client ID; the registered
    // client is deleted at the provider.
    assert!(
        h.engine
            .register_connection_client(&ctx, id, REDIRECT, Some(DOCUMENT))
            .await
            .unwrap()
    );
    assert!(
        !h.engine
            .register_connection_client(&ctx, id, REDIRECT, Some(DOCUMENT))
            .await
            .unwrap()
    );
    {
        let f = h.fake.lock().unwrap();
        assert_eq!(f.registrations.len(), 1);
        assert_eq!(f.deleted, [("dyn-1".to_owned(), "Bearer rat-1".to_owned())]);
    }
    let user = h.user().await;
    let query = h.begin(id, user, REDIRECT).await;
    assert_eq!(query["client_id"], DOCUMENT);
    h.engine
        .complete_sign_in(&ctx, &OrgScope::System, user, &query["state"], "the-code")
        .await
        .unwrap();
    let f = h.fake.lock().unwrap();
    let exchange = f.tokens.last().unwrap();
    assert_eq!(exchange["client_id"], DOCUMENT);
    // A public client: no secret.
    assert!(!exchange.contains_key("client_secret"));
}

#[tokio::test]
async fn a_metadata_document_only_server_needs_an_https_address() {
    let Some(h) = harness().await else { return };
    let ctx = RequestContext::system(Via::System);
    let base = base(&h.fake);
    let id = h
        .connection_for(
            "documents-only",
            &McpAuth::OAuth2 {
                authorization_url: format!("{base}/auth/authorize"),
                token_url: format!("{base}/auth/token"),
                scopes: vec![],
                registration_url: None,
                client_id_metadata_document: true,
            },
        )
        .await;
    let err = h
        .engine
        .register_connection_client(&ctx, id, REDIRECT, None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("https"), "{err}");
    assert!(
        h.engine
            .register_connection_client(&ctx, id, REDIRECT, Some(DOCUMENT))
            .await
            .unwrap()
    );
    let user = h.user().await;
    assert_eq!(h.begin(id, user, REDIRECT).await["client_id"], DOCUMENT);
    assert_eq!(h.fake.lock().unwrap().registrations.len(), 0);
}

#[tokio::test]
async fn servers_that_only_take_public_clients_get_one() {
    let Some(h) = harness().await else { return };
    h.fake.lock().unwrap().public_only = true;
    let ctx = RequestContext::system(Via::System);
    let id = h.server_and_connection("public").await;
    assert!(
        h.engine
            .register_connection_client(&ctx, id, REDIRECT, None)
            .await
            .unwrap()
    );
    let user = h.user().await;
    let query = h.begin(id, user, REDIRECT).await;
    assert_eq!(query["client_id"], "dyn-2");
    h.engine
        .complete_sign_in(&ctx, &OrgScope::System, user, &query["state"], "the-code")
        .await
        .unwrap();
    let f = h.fake.lock().unwrap();
    assert_eq!(f.registrations[1]["token_endpoint_auth_method"], "none");
    // A public client sends no secret.
    assert!(!f.tokens.last().unwrap().contains_key("client_secret"));
}

#[tokio::test]
async fn a_client_id_of_its_own_skips_registration() {
    let Some(h) = harness().await else { return };
    let ctx = RequestContext::system(Via::System);
    let id = h.server_and_connection("own").await;
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE connections SET settings = '{\"client_id\": \"mine\"}' WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(
        !h.engine
            .register_connection_client(&ctx, id, REDIRECT, None)
            .await
            .unwrap()
    );
    assert_eq!(h.fake.lock().unwrap().registrations.len(), 0);
    let user = h.user().await;
    assert_eq!(h.begin(id, user, REDIRECT).await["client_id"], "mine");
}
