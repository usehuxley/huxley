//! Microsoft 365 mailboxes (ADR-038): `core.mail.fetch` reads a Graph
//! mailbox's unread mail through the `msgraph` integration (here pointed at
//! a mock Graph on localhost), keeps each message, and marks it read.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch, post};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::store;
use huxley_storage::Storage;
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

const MSGRAPH: &str = include_str!("../../huxley-packs/builtin/msgraph/integrations/msgraph.yaml");

/// The mock mailbox: messages by id (raw MIME, read), and the bearer
/// tokens it was called with.
#[derive(Default)]
struct Mailbox {
    messages: BTreeMap<String, (String, bool)>,
    tokens: Vec<String>,
    /// Drafts made from MIME: (user, the decoded message).
    drafts: Vec<(String, String)>,
    /// Drafts sent: (user, draft id, its Content-Length).
    sent: Vec<(String, String, Option<String>)>,
    /// Refuse to send (as if Mail.Send were missing).
    refuse_send: bool,
    /// Messages deleted, by id.
    deleted: Vec<String>,
}

type Shared = Arc<Mutex<Mailbox>>;

fn bearer(headers: &HeaderMap) -> String {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

async fn token() -> axum::Json<Json> {
    axum::Json(json!({ "access_token": "graph-token", "expires_in": 3600 }))
}

async fn list(
    State(state): State<Shared>,
    Path((user, folder)): Path<(String, String)>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> axum::Json<Json> {
    let mut mailbox = state.lock().unwrap();
    mailbox.tokens.push(bearer(&headers));
    assert_eq!(
        (user.as_str(), folder.as_str()),
        ("help@contoso.example", "inbox")
    );
    assert_eq!(
        query.get("$filter").map(String::as_str),
        Some("isRead eq false")
    );
    let unread: Vec<Json> = mailbox
        .messages
        .iter()
        .filter(|(_, (_, read))| !read)
        .map(|(id, _)| json!({ "id": id }))
        .collect();
    axum::Json(json!({ "value": unread }))
}

async fn mime(State(state): State<Shared>, Path((_, id)): Path<(String, String)>) -> String {
    state.lock().unwrap().messages[&id].0.clone()
}

async fn mark(
    State(state): State<Shared>,
    Path((_, id)): Path<(String, String)>,
    axum::Json(body): axum::Json<Json>,
) -> axum::Json<Json> {
    let mut mailbox = state.lock().unwrap();
    if let Some(m) = mailbox.messages.get_mut(&id) {
        m.1 = body["isRead"] == json!(true);
    }
    axum::Json(json!({ "id": id }))
}

fn message(id: &str, subject: &str) -> String {
    format!(
        "From: Ada <ada@acme.example>\r\nTo: help@contoso.example\r\nSubject: {subject}\r\nMessage-ID: <{id}@acme.example>\r\n\r\nHelp, please.\r\n"
    )
}

async fn draft(
    State(state): State<Shared>,
    Path(user): Path<String>,
    headers: HeaderMap,
    body: String,
) -> (axum::http::StatusCode, axum::Json<Json>) {
    let mut mailbox = state.lock().unwrap();
    mailbox.tokens.push(bearer(&headers));
    assert!(
        headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("text/plain")),
        "{headers:?}"
    );
    let mime = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, body.trim())
        .expect("the draft is base64");
    mailbox
        .drafts
        .push((user, String::from_utf8(mime).expect("MIME is text")));
    let id = format!("draft-{}", mailbox.drafts.len());
    (
        axum::http::StatusCode::CREATED,
        axum::Json(json!({ "id": id })),
    )
}

async fn send_draft(
    State(state): State<Shared>,
    Path((user, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> axum::http::StatusCode {
    let mut mailbox = state.lock().unwrap();
    mailbox.tokens.push(bearer(&headers));
    if mailbox.refuse_send {
        return axum::http::StatusCode::FORBIDDEN;
    }
    let length = headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    mailbox.sent.push((user, id, length));
    axum::http::StatusCode::ACCEPTED
}

async fn delete_message(
    State(state): State<Shared>,
    Path((_, id)): Path<(String, String)>,
) -> axum::http::StatusCode {
    state.lock().unwrap().deleted.push(id);
    axum::http::StatusCode::NO_CONTENT
}

/// Runs `core.mail.fetch` at `org` until it finishes: its output.
async fn fetch(engine: &Engine, pools: &huxley_db::testing::TestPools, org: Uuid) -> Json {
    step(engine, pools, org, "core.mail.fetch", json!({})).await
}

/// Runs one step at `org` until it finishes: its output.
async fn step(
    engine: &Engine,
    pools: &huxley_db::testing::TestPools,
    org: Uuid,
    kind: &str,
    input: Json,
) -> Json {
    match try_step(engine, pools, org, kind, input).await {
        Ok(output) => output,
        Err(error) => panic!("the run failed: {error}"),
    }
}

/// Runs one step at `org` until it finishes: its output, or its error.
async fn try_step(
    engine: &Engine,
    pools: &huxley_db::testing::TestPools,
    org: Uuid,
    kind: &str,
    input: Json,
) -> Result<Json, Json> {
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n    - id: it\n      type: {kind}\n      with: {input}\n  outputs:\n    result: \"{{{{ steps.it.output }}}}\"\n"
    );
    let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = engine
        .start_run(
            &mut tx,
            StartRun {
                org_id: org,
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
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        engine.drain("graph-mail", 50).await.unwrap();
        let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
            sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                .bind(id)
                .fetch_one(&pools.owner)
                .await
                .unwrap();
        if status.is_finished() {
            return if status == RunStatus::Succeeded {
                Ok(outputs.unwrap()["result"].clone())
            } else {
                Err(error.unwrap_or_default())
            };
        }
        assert!(Instant::now() < deadline, "run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Serves the mock Graph on a free port.
async fn mock_graph(state: Shared) -> u16 {
    let app = axum::Router::new()
        .route("/token", post(token))
        .route(
            "/v1.0/users/{user}/mailFolders/{folder}/messages",
            get(list),
        )
        .route("/v1.0/users/{user}/messages/{id}/$value", get(mime))
        .route(
            "/v1.0/users/{user}/messages/{id}",
            patch(mark).delete(delete_message),
        )
        .route("/v1.0/users/{user}/messages", post(draft))
        .route("/v1.0/users/{user}/messages/{id}/send", post(send_draft))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

/// The built-in Microsoft Graph integration at `root`, pointed at the mock
/// on `port`, a connection to it, and a Graph mailbox using that. Each in
/// its own transaction: sealing the connection's secret mustn't wait on an
/// audit lock the test holds.
async fn graph_mailbox(
    pools: &huxley_db::testing::TestPools,
    crypto: &Crypto,
    root: Uuid,
    port: u16,
) -> huxley_servicedesk::mail::Mailbox {
    let ctx = RequestContext::system(Via::System);
    let spec = MSGRAPH
        .replace(
            "https://graph.microsoft.com/v1.0",
            &format!("http://localhost:{port}/v1.0"),
        )
        .replace(
            "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token",
            &format!("http://localhost:{port}/token"),
        );
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let integration = store::create(&mut tx, &ctx, root, Some("msgraph"), &spec)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut settings = Map::new();
    settings.insert("client_id".into(), json!("huxley"));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    connections::create(
        &mut tx,
        crypto,
        &ctx,
        root,
        integration.summary.id,
        &ConnectionInput {
            name: "Contoso".into(),
            key: Some("contoso".into()),
            auth_scheme: Some("app".into()),
            settings,
            secrets: [("client_secret".to_owned(), "s3cret".to_owned())].into(),
            ..ConnectionInput::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let input: huxley_servicedesk::mail::MailboxInput = serde_json::from_value(json!({
        "name": "Help", "address": "help@contoso.example", "kind": "graph",
        "graph": { "connection": "contoso" },
    }))
    .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mailbox =
        huxley_servicedesk::mail::create(&mut tx, &ctx, root, Uuid::now_v7(), &input, None)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    mailbox
}

#[tokio::test]
async fn graph_mailboxes_fetch_unread_mail_and_mark_it_read() {
    let Some(db) = isolated("graph_mail").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "servicedesk"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    // A mock Graph with two unread messages.
    let state: Shared = Arc::default();
    {
        let mut m = state.lock().unwrap();
        m.messages
            .insert("AAA".into(), (message("one", "Printer jam"), false));
        m.messages
            .insert("BBB".into(), (message("two", "VPN down"), false));
    }
    let port = mock_graph(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mailbox = graph_mailbox(&pools, &crypto, root, port).await;
    let defaults = mailbox
        .graph
        .as_ref()
        .map(|g| (g.user.clone(), g.folder.clone()));
    assert_eq!(
        defaults,
        Some((Some("help@contoso.example".into()), Some("inbox".into())))
    );
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    let engine =
        Engine::with_config(pools.app.clone(), crypto, &config).with_storage(Storage::memory());

    // Both are fetched, kept and marked read, with the connection's token.
    let first = fetch(&engine, &pools, root).await;
    assert_eq!(
        (
            first["mailboxes"][0]["fetched"].as_u64(),
            first["mailboxes"][0]["new"].as_u64()
        ),
        (Some(2), Some(2)),
        "{first}"
    );
    {
        let m = state.lock().unwrap();
        assert!(m.messages.values().all(|(_, read)| *read));
        assert!(
            m.tokens.iter().all(|t| t == "Bearer graph-token"),
            "{:?}",
            m.tokens
        );
    }
    let subjects: Vec<String> = sqlx::query_scalar(
        "SELECT subject FROM sd_inbound_emails WHERE mailbox_id = $1 ORDER BY subject",
    )
    .bind(mailbox.id)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(subjects, ["Printer jam", "VPN down"]);

    // Nothing unread now; a new one is fetched on its own.
    state
        .lock()
        .unwrap()
        .messages
        .insert("CCC".into(), (message("three", "New laptop"), false));
    let second = fetch(&engine, &pools, root).await;
    assert_eq!(
        (
            second["mailboxes"][0]["fetched"].as_u64(),
            second["mailboxes"][0]["new"].as_u64()
        ),
        (Some(1), Some(1)),
        "{second}"
    );
}

/// Ada's company (with her as a contact) below `root`, and a technician.
async fn acme_and_tech(pools: &huxley_db::testing::TestPools, root: Uuid) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "servicedesk"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let client = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client', 'Acme', '')",
    )
    .bind(client)
    .bind(root)
    .execute(&mut *tx)
    .await
    .unwrap();
    let contact = huxley_crm::contacts::ContactInput {
        first_name: "Ada".into(),
        email: Some("ada@acme.example".into()),
        ..Default::default()
    };
    huxley_crm::contacts::create(&mut tx, &ctx, client, &contact)
        .await
        .unwrap();
    let tech = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, email, display_name) VALUES ($1, 'tess@msp.example', 'Tess Tech')",
    )
    .bind(tech)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    tech
}

/// A public note on `ticket` from `tech`.
async fn public_note(
    pools: &huxley_db::testing::TestPools,
    tech: Uuid,
    ticket: Uuid,
    body: &str,
) -> Uuid {
    let ctx = RequestContext::system(Via::Ui).with_actor(huxley_core::Actor::User(tech));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let note = huxley_servicedesk::tickets::add_note(
        &mut tx,
        &ctx,
        ticket,
        &huxley_servicedesk::tickets::NewNote {
            kind: "public".into(),
            body: body.into(),
        },
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    note
}

async fn scalar<T>(pools: &huxley_db::testing::TestPools, sql: &'static str, id: Uuid) -> T
where
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
{
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
}

/// An engine that may call the mock on localhost, without a mailer.
fn engine(pools: &huxley_db::testing::TestPools, crypto: Crypto) -> Engine {
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    Engine::with_config(pools.app.clone(), crypto, &config).with_storage(Storage::memory())
}

/// The reply to Ada's "Printer jam" as MIME: to her, from the mailbox, with
/// the ticket's token and threaded to her message.
fn assert_reply(mime: &str, number: i64, note: Uuid) {
    for header in [
        "To: ada@acme.example".to_owned(),
        format!("Subject: Re: Printer jam [HX#{number}]"),
        "In-Reply-To: <one@acme.example>".to_owned(),
        format!("Message-ID: <hx.{note}@contoso.example>"),
    ] {
        assert!(mime.contains(&header), "{header} not in:\n{mime}");
    }
    assert!(mime.contains("help@contoso.example>"), "{mime}");
    assert!(mime.contains("Clearing it now."), "{mime}");
}

/// A Microsoft 365 mailbox replies through Graph (no SMTP anywhere): the
/// whole message, with its threading headers, as a draft that's then sent.
#[tokio::test]
async fn graph_mailboxes_send_replies_through_graph() {
    let Some(db) = isolated("graph_reply").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let tech = acme_and_tech(&pools, root).await;
    let state: Shared = Arc::default();
    state
        .lock()
        .unwrap()
        .messages
        .insert("AAA".into(), (message("one", "Printer jam"), false));
    let port = mock_graph(state.clone()).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    graph_mailbox(&pools, &crypto, root, port).await;
    // No mailer: the instance can't send email at all.
    let engine = engine(&pools, crypto);

    // Ada's email becomes a ticket, and the technician answers it.
    fetch(&engine, &pools, root).await;
    let email: Uuid = sqlx::query_scalar("SELECT id FROM sd_inbound_emails")
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    let made = step(
        &engine,
        &pools,
        root,
        "core.ticket.from_email",
        json!({ "email_id": email }),
    )
    .await;
    let ticket = Uuid::parse_str(made["ticket_id"].as_str().unwrap()).unwrap();
    let ticket_org: Uuid = scalar(
        &pools,
        "SELECT org_id FROM sd_tickets WHERE id = $1",
        ticket,
    )
    .await;
    let number: i64 = scalar(
        &pools,
        "SELECT number FROM sd_tickets WHERE id = $1",
        ticket,
    )
    .await;
    let note = public_note(&pools, tech, ticket, "Clearing it now.").await;
    let reply = |note: Uuid| {
        try_step(
            &engine,
            &pools,
            ticket_org,
            "core.ticket.email_reply",
            json!({ "note_id": note }),
        )
    };
    let replied = reply(note).await.unwrap();
    assert_eq!(replied["sent"], true, "{replied}");

    let (drafts, sent, tokens) = {
        let m = state.lock().unwrap();
        (m.drafts.clone(), m.sent.clone(), m.tokens.clone())
    };
    assert_eq!(drafts.len(), 1, "{drafts:?}");
    let (user, mime) = &drafts[0];
    assert_eq!(user, "help@contoso.example");
    assert_reply(mime, number, note);
    assert_eq!(
        sent,
        [(
            "help@contoso.example".to_owned(),
            "draft-1".to_owned(),
            Some("0".to_owned())
        )]
    );
    assert!(tokens.iter().all(|t| t == "Bearer graph-token"));
    let emailed: Option<String> = scalar(
        &pools,
        "SELECT emailed_to FROM sd_ticket_notes WHERE id = $1",
        note,
    )
    .await;
    assert_eq!(emailed.as_deref(), Some("ada@acme.example"));

    // When Graph won't send it (no Mail.Send, say), the step fails, and the
    // draft isn't left behind.
    state.lock().unwrap().refuse_send = true;
    let second = public_note(&pools, tech, ticket, "Still on it.").await;
    let failed = reply(second).await.unwrap_err();
    assert!(
        failed["message"]
            .as_str()
            .is_some_and(|m| m.contains("Microsoft Graph")),
        "{failed}"
    );
    let deleted = state.lock().unwrap().deleted.clone();
    assert_eq!(deleted, ["draft-2"]);
    let error: Option<String> = scalar(
        &pools,
        "SELECT email_error FROM sd_ticket_notes WHERE id = $1",
        second,
    )
    .await;
    assert!(error.is_some_and(|e| e.contains("Microsoft Graph")));
}
