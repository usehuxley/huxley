//! Sending through Microsoft Graph, against a stand-in for Entra's token
//! endpoint and Graph's `sendMail` (built from Microsoft's documentation:
//! client credentials, then the message as base64 MIME, `text/plain`,
//! answered `202 Accepted`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use huxley_email::{
    EmailConfig, EmailError, EmailTransport, GraphConfig, Mailer, Reply, Sender, action_email,
};
use secrecy::SecretString;
use serde_json::{Value, json};

#[derive(Default)]
struct Graph {
    token_requests: Vec<BTreeMap<String, String>>,
    /// (whose mailbox, authorization, content type, decoded MIME)
    sent: Vec<(String, String, String, String)>,
    refuse: bool,
}

type Shared = Arc<Mutex<Graph>>;

async fn token(
    State(state): State<Shared>,
    Path(tenant): Path<String>,
    Form(form): Form<BTreeMap<String, String>>,
) -> axum::Json<Value> {
    assert_eq!(tenant, "contoso.onmicrosoft.com");
    let mut graph = state.lock().unwrap();
    graph.token_requests.push(form);
    let n = graph.token_requests.len();
    axum::Json(
        json!({ "access_token": format!("token-{n}"), "expires_in": 3600, "token_type": "Bearer" }),
    )
}

async fn send_mail(
    State(state): State<Shared>,
    Path(user): Path<String>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, axum::Json<Value>) {
    let mut graph = state.lock().unwrap();
    if graph.refuse {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(
                json!({ "error": { "code": "ErrorAccessDenied", "message": "Access is denied." } }),
            ),
        );
    }
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let mime = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, body.trim())
        .expect("the message is base64");
    graph.sent.push((
        user,
        header("authorization"),
        header("content-type"),
        String::from_utf8(mime).unwrap(),
    ));
    (StatusCode::ACCEPTED, axum::Json(Value::Null))
}

async fn mock() -> (String, Shared) {
    let state: Shared = Arc::default();
    let app = axum::Router::new()
        .route("/login/{tenant}/oauth2/v2.0/token", post(token))
        .route("/v1.0/users/{user}/sendMail", post(send_mail))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, state)
}

fn mailer(base: &str) -> Mailer {
    Mailer::from_config(&EmailConfig {
        transport: EmailTransport::Graph(GraphConfig {
            tenant_id: "contoso.onmicrosoft.com".into(),
            client_id: "huxley-app".into(),
            client_secret: SecretString::from("s3cret"),
            url: Some(format!("{base}/v1.0")),
            login_url: Some(format!("{base}/login")),
        }),
        from: "Huxley <huxley@contoso.example>".into(),
    })
    .unwrap()
}

#[tokio::test]
async fn mail_goes_out_through_graph_as_the_from_mailbox() {
    let (base, state) = mock().await;
    let mailer = mailer(&base);
    let email = action_email(
        "ada@acme.example",
        "Sign in to Huxley",
        "Hello Ada,",
        "Use this link to sign in.",
        "Sign in",
        "https://huxley.example/link",
        "You can ignore this if you didn't ask for it.",
    );
    mailer.send(email.clone()).await.unwrap();
    mailer.send(email).await.unwrap();

    let graph = state.lock().unwrap();
    // One token (client credentials, for Graph's host), reused.
    assert_eq!(graph.token_requests.len(), 1);
    let form = &graph.token_requests[0];
    assert_eq!(form["grant_type"], "client_credentials");
    assert_eq!(form["client_id"], "huxley-app");
    assert_eq!(form["client_secret"], "s3cret");
    assert_eq!(form["scope"], format!("{base}/.default"));
    assert_eq!(graph.sent.len(), 2);
    let (user, auth, content_type, mime) = &graph.sent[0];
    assert_eq!(user, "huxley@contoso.example");
    assert_eq!(auth, "Bearer token-1");
    assert!(content_type.starts_with("text/plain"), "{content_type}");
    assert!(mime.contains("To: ada@acme.example"), "{mime}");
    assert!(mime.contains("Subject: Sign in to Huxley"), "{mime}");
    assert!(mime.contains("huxley@contoso.example>"), "{mime}");
}

/// Campaign email (sc-376): Graph can't take a return path, so it's
/// dropped, but the Message-ID and the bounce token header go in the MIME,
/// which Exchange Online sends on as it is.
#[tokio::test]
async fn a_campaign_send_keeps_its_message_id_and_bounce_token() {
    let (base, state) = mock().await;
    let mailer = mailer(&base);
    assert!(!mailer.keeps_return_path());
    let mut email = action_email(
        "ada@acme.example",
        "News",
        "Hi",
        "Body",
        "Go",
        "https://x/",
        "",
    );
    email.sender = Some(Sender {
        from: "News <news@contoso.example>".into(),
        reply_to: None,
        return_path: Some("bounces+00ff@contoso.example".into()),
        bounce_token: Some("00ff".into()),
    });
    email.message_id = Some("hxm.00ff@contoso.example".into());
    mailer.send(email).await.unwrap();
    let graph = state.lock().unwrap();
    let (user, _, _, mime) = &graph.sent[0];
    assert_eq!(user, "news@contoso.example");
    assert!(
        mime.contains("Message-ID: <hxm.00ff@contoso.example>"),
        "{mime}"
    );
    assert!(mime.contains("X-Huxley-Bounce-Token: 00ff"), "{mime}");
    assert!(!mime.contains("bounces+00ff"), "{mime}");
}

#[tokio::test]
async fn a_reply_goes_out_as_its_mailbox() {
    let (base, state) = mock().await;
    let mut email = action_email(
        "ada@acme.example",
        "Re: VPN",
        "Hi",
        "Fixed.",
        "Open",
        "https://x.example",
        "",
    );
    email.reply = Some(Reply {
        from_name: "Contoso Help".into(),
        from_address: "help@contoso.example".into(),
        message_id: "hx.1@contoso.example".into(),
        in_reply_to: vec!["vpn@acme.example".into()],
        references: vec!["vpn@acme.example".into()],
    });
    mailer(&base).send(email).await.unwrap();
    let graph = state.lock().unwrap();
    let (user, _, _, mime) = &graph.sent[0];
    assert_eq!(user, "help@contoso.example");
    assert!(mime.contains("In-Reply-To: <vpn@acme.example>"), "{mime}");
}

#[tokio::test]
async fn a_refusal_is_reported_with_graphs_reason() {
    let (base, state) = mock().await;
    state.lock().unwrap().refuse = true;
    let failed = mailer(&base)
        .send(action_email(
            "ada@acme.example",
            "S",
            "Hi",
            "x",
            "Open",
            "https://x.example",
            "",
        ))
        .await
        .unwrap_err();
    let EmailError::Send(message) = failed else {
        panic!("{failed:?}")
    };
    assert!(message.contains("Access is denied."), "{message}");
    assert!(message.contains("huxley@contoso.example"), "{message}");
    assert!(!message.contains("s3cret"));
}

#[tokio::test]
async fn check_signs_in_without_sending() {
    let (base, state) = mock().await;
    mailer(&base).check().await.unwrap();
    let graph = state.lock().unwrap();
    assert_eq!(graph.token_requests.len(), 1);
    assert_eq!(graph.sent.len(), 0);
}
