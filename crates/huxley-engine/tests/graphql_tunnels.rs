//! GraphQL APIs through a Huxley Agent (sc-404, ADR-162), end to end: the
//! same gateway, broker and agent as the database tunnels (ADR-151), and
//! tiny GraphQL servers on 127.0.0.1 standing in for servers on the
//! client's network. The engine's egress policy allows public addresses
//! only, so whatever reaches them went through the agent.
//!
//! Queries (Test Connection, a step in a run, an action), a subscription,
//! and the refusals: `http` without the connection's opt-out, another
//! client's connection naming this client's agent (`forbidden`), a target
//! the allowlist doesn't have (`not_allowed`), and an `https` server whose
//! certificate the engine can't verify. And at save time: only `https`
//! unless opted out (audited), only the organization's own agents, and
//! never on other kinds of connection.
//!
//! A connection's own CA (sc-418): an `https` server whose certificate a
//! private CA signed fails without it and answers with it, beside the
//! platform's roots or alone; the bundle is checked when it's saved, and
//! changes to it are audited.

mod tunnel_world;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json as AxumJson;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{RunStatus, StartRun};
use huxley_integrations::connections::{self, ConnectionInput};
use huxley_integrations::graphql::{GraphqlAuth, document};
use huxley_integrations::store;
use serde_json::{Value as Json, json};
use tunnel_world::{World, world};
use uuid::Uuid;

const TOKEN: &str = "lan-t0ken";

/// Each request's `Authorization`, as the server saw it.
type Seen = Arc<Mutex<Vec<String>>>;

/// A GraphQL server over plain HTTP: wants the bearer token; answers
/// `__typename` and `me`.
async fn http_server() -> (u16, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let app = axum::Router::new().route(
        "/graphql",
        post(move |headers: HeaderMap, AxumJson(body): AxumJson<Json>| {
            let log = log.clone();
            async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                log.lock().unwrap().push(auth.clone());
                if auth != format!("Bearer {TOKEN}") {
                    return (StatusCode::UNAUTHORIZED, "sign in").into_response();
                }
                let query = body["query"].as_str().unwrap_or_default();
                let data = if query.contains("__typename") {
                    json!({ "__typename": "Query" })
                } else {
                    json!({ "me": { "id": "u1" } })
                };
                AxumJson(json!({ "data": data })).into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (port, seen)
}

/// A graphql-transport-ws server: wants the bearer token in the
/// handshake, acks, sends one event and `complete`.
async fn ws_server() -> (u16, Seen) {
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::Role;

    let seen: Seen = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let log = log.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    let mut byte = [0u8; 1];
                    if stream.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let header = |name: &str| {
                    head.lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
                        })
                        .unwrap_or_default()
                };
                let auth = header("authorization");
                log.lock().unwrap().push(auth.clone());
                if auth != format!("Bearer {TOKEN}") {
                    let _ = stream
                        .write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n")
                        .await;
                    return;
                }
                let accept = {
                    use base64::Engine as _;
                    let digest = <sha1::Sha1 as sha1::Digest>::digest(
                        format!(
                            "{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
                            header("sec-websocket-key")
                        )
                        .as_bytes(),
                    );
                    base64::engine::general_purpose::STANDARD.encode(digest)
                };
                let reply = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                     Sec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: graphql-transport-ws\r\n\r\n"
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
                let mut ws =
                    tokio_tungstenite::WebSocketStream::from_raw_socket(stream, Role::Server, None)
                        .await;
                let send = |m: Json| Message::text(m.to_string());
                while let Some(Ok(message)) = ws.next().await {
                    let Message::Text(text) = message else {
                        continue;
                    };
                    let message: Json = serde_json::from_str(text.as_str()).unwrap();
                    match message["type"].as_str() {
                        Some("connection_init") => {
                            ws.send(send(json!({ "type": "connection_ack" })))
                                .await
                                .unwrap();
                        }
                        Some("subscribe") => {
                            let id = message["id"].clone();
                            ws.send(send(json!({ "id": id, "type": "next",
                                "payload": { "data": { "once": { "id": "e1" } } } })))
                                .await
                                .unwrap();
                            ws.send(send(json!({ "id": id, "type": "complete" })))
                                .await
                                .unwrap();
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (port, seen)
}

/// A private CA's certificate (PEM) and its issuer, for test servers'
/// certificates (sc-418).
fn private_ca() -> (String, rcgen::CertifiedIssuer<'static, rcgen::KeyPair>) {
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca =
        rcgen::CertifiedIssuer::self_signed(params, rcgen::KeyPair::generate().unwrap()).unwrap();
    (ca.pem(), ca)
}

/// An HTTPS GraphQL server whose certificate a private CA signed: the
/// platform's roots don't have it, so the engine can't verify it unless
/// the connection trusts that CA (sc-418). Returns the port, each
/// request's `Authorization`, and the CA's PEM. Answers `__typename`.
async fn tls_server() -> (u16, Seen, String) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let seen: Seen = Arc::default();
    let (ca_pem, ca) = private_ca();
    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let leaf = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned(), "localhost".to_owned()])
        .unwrap()
        .signed_by(&leaf_key, &ca)
        .unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
        leaf_key.serialize_der(),
    ));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![leaf.der().clone()], key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (acceptor, log) = (acceptor.clone(), log.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(stream).await else {
                    return;
                };
                // A minimal HTTP/1.1 exchange: the head, then the body.
                let mut read = Vec::new();
                let mut buf = [0u8; 4096];
                let head_end = loop {
                    if let Some(at) = read.windows(4).position(|w| w == b"\r\n\r\n") {
                        break at + 4;
                    }
                    match tls.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => read.extend_from_slice(&buf[..n]),
                    }
                };
                let head = String::from_utf8_lossy(&read[..head_end]).to_ascii_lowercase();
                let header = |name: &str| {
                    head.lines()
                        .find_map(|l| l.strip_prefix(&format!("{name}:")))
                        .map(|v| v.trim().to_owned())
                };
                let length: usize = header("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                while read.len() < head_end + length {
                    match tls.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => read.extend_from_slice(&buf[..n]),
                    }
                }
                let auth = header("authorization").unwrap_or_default();
                let ok = auth == format!("bearer {}", TOKEN.to_ascii_lowercase());
                log.lock().unwrap().push(auth);
                let (status, body) = if ok {
                    ("200 OK", r#"{"data":{"__typename":"Query"}}"#)
                } else {
                    ("401 Unauthorized", r#"{"errors":[{"message":"sign in"}]}"#)
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = tls.write_all(reply.as_bytes()).await;
                let _ = tls.flush().await;
                // Like a keep-alive server, wait for the client to close:
                // the last bytes before a target's close can be lost in
                // the tunnel (a separate bug, found here).
                let _ = tokio::time::timeout(Duration::from_secs(5), tls.read(&mut buf)).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    (port, seen, ca_pem)
}

/// Changes the `key` connection's settings in `org` through the save-time
/// checks, keeping its token: `Err` is why they were refused.
async fn set_settings(w: &World, org: Uuid, key: &str, settings: &Json) -> Result<Uuid, String> {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let id: Uuid = sqlx::query_scalar("SELECT id FROM connections WHERE org_id = $1 AND key = $2")
        .bind(org)
        .bind(key)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let input = ConnectionInput {
        name: format!("Main {key}"),
        key: Some(key.to_owned()),
        auth_scheme: Some("token".into()),
        settings: settings.as_object().cloned().unwrap_or_default(),
        ..ConnectionInput::default()
    };
    let result = connections::update(&mut tx, &w.crypto, &ctx, id, &input).await;
    tx.commit().await.unwrap();
    result.map(|_| id).map_err(|e| e.to_string())
}

/// Adds a GraphQL API `key` at `url` in the provider (with one
/// operation, `me`), and a bearer-token connection to it in `org`, keyed
/// `key` too, with `settings`.
async fn add_api(w: &World, key: &str, url: &str, org: Uuid, settings: &Json) {
    let ctx = RequestContext::system(Via::System);
    let mut doc = document(url, key, None, &GraphqlAuth::Bearer, false);
    doc["graphql"]["operations"] = json!([{ "key": "me", "query": "query Me { me { id } }" }]);
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let existing: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM integrations WHERE org_id = $1 AND key = $2")
            .bind(w.provider)
            .bind(key)
            .fetch_optional(&mut *tx)
            .await
            .unwrap();
    let integration = match existing {
        Some(id) => id,
        None => {
            store::create(&mut tx, &ctx, w.provider, Some(key), &doc.to_string())
                .await
                .unwrap()
                .summary
                .id
        }
    };
    let input = ConnectionInput {
        name: format!("Main {key}"),
        key: Some(key.to_owned()),
        auth_scheme: Some("token".into()),
        settings: settings.as_object().cloned().unwrap_or_default(),
        secrets: [("token".to_owned(), TOKEN.to_owned())].into(),
        ..ConnectionInput::default()
    };
    connections::create(&mut tx, &w.crypto, &ctx, org, integration, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// Sets the `lan` connection's settings behind the save-time checks' back.
async fn force_settings(w: &World, org: Uuid, settings: &Json) {
    sqlx::query("UPDATE connections SET settings = $2 WHERE org_id = $1 AND key = 'lan'")
        .bind(org)
        .bind(settings)
        .execute(&w.pools.owner)
        .await
        .unwrap();
}

async fn tunnel_audits(w: &World) -> Vec<Json> {
    sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'tunnel.opened' \
          AND details->>'device' = $1 ORDER BY occurred_at",
    )
    .bind(w.device.to_string())
    .fetch_all(&w.pools.owner)
    .await
    .unwrap()
}

async fn run(w: &World, org: Uuid, steps: &str) -> (Uuid, Result<Json, Json>) {
    let yaml = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: t, name: T }}\nspec:\n  steps:\n{steps}"
    );
    let document = serde_json::to_value(huxley_hwf::parse_yaml(&yaml).unwrap()).unwrap();
    let mut tx = begin_scoped(&w.pools.app, &OrgScope::System).await.unwrap();
    let id = w
        .engine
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
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        w.engine.drain("test", 50).await.unwrap();
        let (status, outputs, error): (RunStatus, Option<Json>, Option<Json>) =
            sqlx::query_as("SELECT status, outputs, error FROM runs WHERE id = $1")
                .bind(id)
                .fetch_one(&w.pools.owner)
                .await
                .unwrap();
        if status.is_finished() {
            return if status == RunStatus::Succeeded {
                (id, Ok(outputs.unwrap_or(Json::Null)))
            } else {
                (id, Err(error.unwrap_or(Json::Null)))
            };
        }
        assert!(Instant::now() < deadline, "the run didn't finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn assert_route(result: &Result<Json, Json>, code: &str) {
    match result {
        Err(f) => assert_eq!(
            (f["kind"].as_str(), f["code"].as_str()),
            (Some("route"), Some(code)),
            "{f}"
        ),
        Ok(v) => panic!("answered, expected route/{code}: {v}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)] // each kind of call, then each refusal
async fn graphql_calls_go_through_the_agent_and_only_as_allowed() {
    let (http_port, http_seen) = http_server().await;
    let (ws_port, ws_seen) = ws_server().await;
    let (tls_port, tls_seen, tls_ca) = tls_server().await;
    let allow = [http_port, ws_port, tls_port].map(|p| format!("127.0.0.1:{p}"));
    let Some(w) = world("gql_tunnels", &allow).await else {
        return;
    };
    let via = format!("agent:{}", w.device);
    let lab = json!({ "via": via, "allow_http_over_tunnel": true });
    let http_url = format!("http://127.0.0.1:{http_port}/graphql");

    // Test Connection, through the agent, with the connection's token.
    add_api(&w, "lan", &http_url, w.client, &lab).await;
    let tested = w
        .engine
        .test_graphql(w.client, "lan", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tested["typename"], "Query");
    assert_eq!(
        http_seen.lock().unwrap().last().map(String::as_str),
        Some(format!("Bearer {TOKEN}").as_str())
    );

    // A step in a run: its run and step travel with the tunnel.
    let (run_id, out) = run(
        &w,
        w.client,
        "    - { id: q, type: graphql.request, api: lan, with: { query: \"{ me { id } }\" } }\n  outputs:\n    me: \"{{ steps.q.output.data.me.id }}\"\n",
    )
    .await;
    assert_eq!(out.unwrap()["me"], "u1");
    let audits = tunnel_audits(&w).await;
    let ran: Vec<&Json> = audits
        .iter()
        .filter(|d| d["run"] == json!(run_id))
        .collect();
    assert!(!ran.is_empty(), "{audits:?}");
    assert!(
        ran.iter().all(|d| d["for"] == "graphql"
            && d["step"] == "q"
            && d["outcome"] == "opened"
            && d["tls"] == "http"
            && d["unverifiedTlsOverTunnel"] == true
            && d["target"] == format!("127.0.0.1:{http_port}")),
        "{ran:?}"
    );

    // An action from the API's operations, through the same route.
    let looked = w
        .engine
        .lookup_action(w.client, &json!({ "action": "lan/me", "inputs": {} }))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(looked["data"]["me"]["id"], "u1", "{looked}");

    // A subscription, over a WebSocket through the agent (the upgrade
    // starts as the API's http URL).
    add_api(
        &w,
        "lan-ws",
        &format!("http://127.0.0.1:{ws_port}/"),
        w.client,
        &lab,
    )
    .await;
    let events = w
        .engine
        .try_graphql_subscription(
            w.client,
            &json!({ "api": "lan-ws", "query": "subscription { once { id } }",
                     "subscription": { "events": 3 } }),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(events["events"][0]["once"]["id"], "e1", "{events}");
    assert_eq!(events["ended"], "complete");
    assert_eq!(ws_seen.lock().unwrap().len(), 1);

    // Without a route, the same server is refused by the egress policy.
    add_api(&w, "lan", &http_url, w.other_client, &json!({})).await;
    let direct = w
        .engine
        .test_graphql(w.other_client, "lan", None)
        .await
        .unwrap();
    assert_eq!(
        direct.as_ref().err().map(|f| f["kind"].clone()),
        Some(json!("egress")),
        "{direct:?}"
    );
    // Nor may another client route through this client's agent, even if
    // its connection names it.
    force_settings(&w, w.other_client, &lab).await;
    assert_route(
        &w.engine
            .test_graphql(w.other_client, "lan", None)
            .await
            .unwrap(),
        "forbidden",
    );

    // Without the opt-out, http is refused when the call is made (and
    // when it's saved: see the other test), before anything is sent.
    let before = http_seen.lock().unwrap().len();
    force_settings(&w, w.client, &json!({ "via": via })).await;
    let refused = w.engine.test_graphql(w.client, "lan", None).await.unwrap();
    assert_route(&refused, "bad_request");
    assert!(
        refused.unwrap_err()["message"]
            .as_str()
            .unwrap()
            .contains("https")
    );
    let (_, out) = run(
        &w,
        w.client,
        "    - { id: q, type: graphql.request, api: lan, with: { query: \"{ me { id } }\" } }\n",
    )
    .await;
    assert!(out.unwrap_err().to_string().contains("bad_request"));
    assert_eq!(http_seen.lock().unwrap().len(), before, "nothing was sent");
    force_settings(&w, w.client, &lab).await;

    // https: the engine checks the server's certificate through the
    // tunnel, and one from a private CA fails. The tunnel opened (the
    // agent reached it), but the credentials never left the engine.
    add_api(
        &w,
        "lan-tls",
        &format!("https://127.0.0.1:{tls_port}/graphql"),
        w.client,
        &json!({ "via": via }),
    )
    .await;
    let untrusted = w
        .engine
        .test_graphql(w.client, "lan-tls", None)
        .await
        .unwrap();
    let failure = untrusted.unwrap_err();
    assert!(
        !matches!(failure["kind"].as_str(), Some("route" | "egress")),
        "{failure}"
    );
    assert!(tls_seen.lock().unwrap().is_empty(), "no handshake finished");
    let audits = tunnel_audits(&w).await;
    assert!(
        audits
            .iter()
            .any(|d| d["target"] == format!("127.0.0.1:{tls_port}")
                && d["tls"] == "https"
                && d["unverifiedTlsOverTunnel"] == false
                && d["outcome"] == "opened"),
        "{audits:?}"
    );

    // With the private CA as the connection's own (sc-418), beside the
    // platform's roots or alone, the same call goes through, verified.
    for only in [false, true] {
        set_settings(
            &w,
            w.client,
            "lan-tls",
            &json!({ "via": via, "tls_ca": tls_ca, "tls_ca_only": only }),
        )
        .await
        .unwrap();
        let trusted = w
            .engine
            .test_graphql(w.client, "lan-tls", None)
            .await
            .unwrap();
        assert_eq!(
            trusted.as_ref().map(|t| t["typename"].clone()),
            Ok(json!("Query")),
            "only: {only}: {trusted:?}"
        );
    }
    assert_eq!(
        tls_seen.lock().unwrap().clone(),
        vec![format!("bearer {}", TOKEN.to_ascii_lowercase()); 2],
        "the token went to the server, inside TLS the engine verified"
    );
    // So does a step in a run.
    let (_, out) = run(
        &w,
        w.client,
        "    - { id: q, type: graphql.request, api: lan-tls, with: { query: \"{ __typename }\" } }\n  outputs:\n    t: \"{{ steps.q.output.data.__typename }}\"\n",
    )
    .await;
    assert_eq!(out.unwrap()["t"], "Query");
    // Another CA, alone, doesn't vouch for this server.
    let (other_ca, _) = private_ca();
    set_settings(
        &w,
        w.client,
        "lan-tls",
        &json!({ "via": via, "tls_ca": other_ca, "tls_ca_only": true }),
    )
    .await
    .unwrap();
    let before = tls_seen.lock().unwrap().len();
    let wrong = w
        .engine
        .test_graphql(w.client, "lan-tls", None)
        .await
        .unwrap();
    assert!(
        wrong
            .as_ref()
            .is_err_and(|f| !matches!(f["kind"].as_str(), Some("route" | "egress"))),
        "{wrong:?}"
    );
    assert_eq!(tls_seen.lock().unwrap().len(), before, "nothing was sent");

    // A target the agent's allowlist doesn't have.
    add_api(
        &w,
        "elsewhere",
        "http://127.0.0.1:1/graphql",
        w.client,
        &lab,
    )
    .await;
    assert_route(
        &w.engine
            .test_graphql(w.client, "elsewhere", None)
            .await
            .unwrap(),
        "not_allowed",
    );
    w.stop.cancel();
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // each rule in turn
async fn graphql_connections_route_only_over_https_and_their_own_agents() {
    let Some(db) = isolated("gql_tunnel_via").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let msp = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("MSP"),
    )
    .await
    .unwrap()
    .id;
    let a = huxley_orgs::create(
        &mut tx,
        &ctx,
        msp,
        huxley_orgs::OrgKind::Client,
        &unique("A"),
    )
    .await
    .unwrap()
    .id;
    let b = huxley_orgs::create(
        &mut tx,
        &ctx,
        msp,
        huxley_orgs::OrgKind::Client,
        &unique("B"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let device = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO agent_devices (id, org_id, provider_org_id, status, hostname, os, \
                                    kem_public, kem_fingerprint, identity_key_hash) \
         VALUES ($1, $2, $3, 'active', 'gw-a', 'linux', '\\x00', $4, '\\x00')",
    )
    .bind(device)
    .bind(a)
    .bind(msp)
    .bind(Uuid::now_v7().to_string())
    .execute(&pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mut ids = Vec::new();
    for (key, doc) in [
        (
            "secure",
            document(
                "https://api.acme.local/graphql",
                "Secure",
                None,
                &GraphqlAuth::Bearer,
                false,
            ),
        ),
        (
            "plain",
            document(
                "http://api.acme.local/graphql",
                "Plain",
                None,
                &GraphqlAuth::Bearer,
                false,
            ),
        ),
        (
            "rest",
            json!({ "openapi": "3.0.0", "info": { "title": "Rest", "version": "1" },
                    "servers": [{ "url": "https://rest.acme.local" }], "paths": {} }),
        ),
    ] {
        let id = store::create(&mut tx, &ctx, msp, Some(key), &doc.to_string())
            .await
            .unwrap()
            .summary
            .id;
        ids.push(id);
    }
    let [secure, plain, openapi] = ids[..] else {
        unreachable!()
    };
    tx.commit().await.unwrap();
    let make = |org: Uuid, integration: Uuid, settings: Json, base_url: Option<&str>| {
        let (pools, crypto, ctx) = (pools.clone(), crypto.clone(), ctx.clone());
        let base_url = base_url.map(str::to_owned);
        async move {
            let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
            let r = connections::create(
                &mut tx,
                &crypto,
                &ctx,
                org,
                integration,
                &ConnectionInput {
                    name: unique("c"),
                    base_url,
                    settings: settings.as_object().cloned().unwrap_or_default(),
                    ..ConnectionInput::default()
                },
            )
            .await;
            tx.rollback().await.unwrap();
            r.map(|_| ()).map_err(|e| e.to_string())
        }
    };
    let via = json!({ "via": format!("agent:{device}") });
    // Over https, through the organization's own agent.
    assert_eq!(make(a, secure, via.clone(), None).await, Ok(()));
    // Not another client's, nor the MSP's above it.
    for org in [b, msp] {
        let theirs = make(org, secure, via.clone(), None).await;
        assert!(
            theirs
                .as_ref()
                .is_err_and(|e| e.contains("another organization")),
            "{theirs:?}"
        );
    }
    assert!(
        make(a, secure, json!({ "via": "agent:nope" }), None)
            .await
            .is_err()
    );
    // http needs the opt-out, whether from the integration or the
    // connection's own base URL.
    for (integration, base) in [(plain, None), (secure, Some("http://10.1.2.3/graphql"))] {
        let r = make(a, integration, via.clone(), base).await;
        assert!(r.as_ref().is_err_and(|e| e.contains("https")), "{r:?}");
        let mut opted = via.clone();
        opted["allow_http_over_tunnel"] = json!(true);
        assert_eq!(make(a, integration, opted, base).await, Ok(()));
    }
    assert!(
        make(
            a,
            plain,
            json!({ "via": format!("agent:{device}"), "allow_http_over_tunnel": "maybe" }),
            None
        )
        .await
        .is_err()
    );
    // Direct needs nothing.
    assert_eq!(make(a, plain, json!({}), None).await, Ok(()));
    // Not on an OpenAPI integration's connections (a later story).
    let r = make(a, openapi, via.clone(), None).await;
    assert!(
        r.as_ref()
            .is_err_and(|e| e.contains("only database and GraphQL API")),
        "{r:?}"
    );

    // Setting and clearing the opt-out is audited on its own.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let mut opted = via.clone();
    opted["allow_http_over_tunnel"] = json!(true);
    let input = ConnectionInput {
        name: "Lab".into(),
        settings: opted.as_object().cloned().unwrap(),
        ..ConnectionInput::default()
    };
    let created = connections::create(&mut tx, &crypto, &ctx, a, plain, &input)
        .await
        .unwrap();
    let mut again = input.clone();
    again.name = "Lab again".into();
    connections::update(&mut tx, &crypto, &ctx, created.id, &again)
        .await
        .unwrap();
    let mut cleared = input.clone();
    cleared.settings.remove("allow_http_over_tunnel");
    cleared.settings.remove("via");
    connections::update(&mut tx, &crypto, &ctx, created.id, &cleared)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let events: Vec<Json> = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'connection.tunnel_opt_out_set' \
          AND target_id = $1 ORDER BY seq",
    )
    .bind(created.id)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    let allowed: Vec<&Json> = events.iter().map(|e| &e["allowed"]).collect();
    assert_eq!(allowed, [&json!(true), &json!(false)], "{events:?}");
    assert!(
        events
            .iter()
            .all(|e| e["setting"] == "allow_http_over_tunnel")
    );

    // A connection's own CA (sc-418): PEM certificates only, and "only
    // this CA" needs one. Direct or routed alike.
    let (ca, _) = private_ca();
    for settings in [json!({ "tls_ca": ca }), {
        let mut routed = via.clone();
        routed["tls_ca"] = json!(ca);
        routed["tls_ca_only"] = json!("true");
        routed
    }] {
        assert_eq!(make(a, secure, settings, None).await, Ok(()));
    }
    let key = rcgen::KeyPair::generate().unwrap().serialize_pem();
    for (bad, says) in [
        (json!({ "tls_ca": "not a certificate" }), "PEM certificates"),
        (json!({ "tls_ca": key }), "only certificates"),
        (
            json!({ "tls_ca": "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n" }),
            "certificate 1",
        ),
        (json!({ "tls_ca": "x".repeat(70 * 1024) }), "KiB"),
        (json!({ "tls_ca": 5 }), "PEM certificates"),
        (json!({ "tls_ca_only": true }), "needs a CA bundle"),
        (
            json!({ "tls_ca": ca, "tls_ca_only": "maybe" }),
            "true or false",
        ),
    ] {
        let r = make(a, secure, bad.clone(), None).await;
        assert!(r.as_ref().is_err_and(|e| e.contains(says)), "{bad}: {r:?}");
    }
    // Setting, changing and removing it is audited, never the bundle.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let input = ConnectionInput {
        name: "Private CA".into(),
        settings: json!({ "tls_ca": ca }).as_object().cloned().unwrap(),
        ..ConnectionInput::default()
    };
    let created = connections::create(&mut tx, &crypto, &ctx, a, secure, &input)
        .await
        .unwrap();
    let mut renamed = input.clone();
    renamed.name = "Private CA again".into();
    let mut only = renamed.clone();
    only.settings.insert("tls_ca_only".into(), json!(true));
    let mut cleared = renamed.clone();
    cleared.settings.clear();
    for change in [&renamed, &only, &cleared] {
        connections::update(&mut tx, &crypto, &ctx, created.id, change)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let events: Vec<Json> = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'connection.tls_ca_set' \
          AND target_id = $1 ORDER BY seq",
    )
    .bind(created.id)
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    let fingerprint = huxley_integrations::database::ca_fingerprint(&ca);
    let shown: Vec<(&Json, &Json, &Json)> = events
        .iter()
        .map(|e| (&e["set"], &e["only"], &e["sha256"]))
        .collect();
    assert_eq!(
        shown,
        [
            (&json!(true), &json!(false), &json!(fingerprint)),
            (&json!(true), &json!(true), &json!(fingerprint)),
            (&json!(false), &json!(false), &Json::Null),
        ],
        "{events:?}"
    );
    assert_eq!(events[0]["certificates"], 1);
    assert!(!Json::Array(events).to_string().contains("BEGIN"));
}
