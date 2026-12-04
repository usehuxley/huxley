//! The instance's own email over HTTP (ADR-121): settings saved in the
//! database with the secret sealed, test messages, the live mailer, and
//! password resets sent by an administrator. Sends through a stand-in for
//! Microsoft Graph, so nothing leaves the machine.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::routing::post;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::{AuthConfig, AuthService};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;

const PASSWORD: &str = "a passphrase for the test";

/// (mailbox it was sent as, decoded MIME)
type Sent = Arc<Mutex<Vec<(String, String)>>>;

/// Entra's token endpoint and Graph's sendMail, accepting everything.
async fn graph() -> (String, Sent) {
    let sent: Sent = Arc::default();
    let app = axum::Router::new()
        .route(
            "/login/{tenant}/oauth2/v2.0/token",
            post(|| async {
                axum::Json(
                    json!({ "access_token": "t", "expires_in": 3600, "token_type": "Bearer" }),
                )
            }),
        )
        .route(
            "/v1.0/users/{user}/sendMail",
            post(
                |State(sent): State<Sent>, Path(user): Path<String>, body: String| async move {
                    let mime = base64::Engine::decode(
                        &base64::engine::general_purpose::STANDARD,
                        body.trim(),
                    )
                    .unwrap();
                    sent.lock()
                        .unwrap()
                        .push((user, String::from_utf8(mime).unwrap()));
                    StatusCode::ACCEPTED
                },
            ),
        )
        .with_state(sent.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, sent)
}

async fn call(
    app: &axum::Router,
    cookie: &str,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "huxley")
        .header("cookie", cookie)
        .header("content-type", "application/json")
        .body(if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        })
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
    let req = Request::post("/api/v1/auth/login")
        .header("x-requested-with", "huxley")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "email": email, "password": PASSWORD }).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cookie = res.headers()["set-cookie"].to_str().unwrap();
    cookie.split(';').next().unwrap().to_owned()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn email_is_set_up_tested_and_used_for_admin_password_resets() {
    let Some(db) = isolated("sysemail").await else {
        return;
    };
    let pools = &db.pools;
    let (base, sent) = graph().await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, live) = huxley_email::Mailer::live();
    let auth = AuthService::new(
        pools.app.clone(),
        AuthConfig {
            public_url: Some("https://huxley.example".into()),
            ..AuthConfig::default()
        },
        crypto.clone(),
    )
    .with_live_mailer(mailer.clone(), live);
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(
        pools.app.clone(),
        auth,
        crypto.clone(),
        config,
    ));
    ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let email = |who: &str| format!("{}@example.com", unique(who).replace(' ', "."));
    let (owner_email, member_email, ada_email) = (email("owner"), email("member"), email("ada"));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let owner = huxley_auth::create_user(&mut tx, &ctx, &owner_email, "Olive Owner", PASSWORD)
        .await
        .unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, owner.id)
        .await
        .unwrap();
    huxley_auth::create_user(&mut tx, &ctx, &member_email, "member", PASSWORD)
        .await
        .unwrap();
    let ada = huxley_auth::create_user(&mut tx, &ctx, &ada_email, "Ada", PASSWORD)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let owner = login(&app, &owner_email).await;
    let member = login(&app, &member_email).await;
    let reset = format!("/api/v1/users/{}/password-reset", ada.id);

    // Nothing set up yet: no email, and resets can't be sent.
    let (code, view) = call(&app, &owner, "GET", "/api/v1/platform/email", Value::Null).await;
    assert_eq!(code, StatusCode::OK, "{view}");
    assert_eq!(view["configured"], false, "{view}");
    assert!(!mailer.enabled());
    let (code, _) = call(&app, &owner, "POST", &reset, Value::Null).await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);

    // Only those allowed to.
    let (code, _) = call(&app, &member, "GET", "/api/v1/platform/email", Value::Null).await;
    assert_eq!(code, StatusCode::FORBIDDEN);

    let graph_settings = |secret: Option<&str>| {
        let mut body = json!({
            "transport": "graph",
            "from": "Huxley <huxley@contoso.example>",
            "graph": {
                "tenantId": "contoso.onmicrosoft.com",
                "clientId": "huxley-app",
                "url": format!("{base}/v1.0"),
                "loginUrl": format!("{base}/login"),
            },
        });
        if let Some(secret) = secret {
            body["secret"] = json!(secret);
        }
        body
    };

    // A test needs the secret (none is saved yet), then sends without saving.
    let mut test = graph_settings(None);
    test["to"] = json!("ops@example.com");
    let (code, problem) = call(&app, &owner, "POST", "/api/v1/platform/email/test", test).await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let mut test = graph_settings(Some("s3cret-value"));
    test["to"] = json!("ops@example.com");
    let (code, result) = call(&app, &owner, "POST", "/api/v1/platform/email/test", test).await;
    assert_eq!(code, StatusCode::OK, "{result}");
    assert_eq!(result["sentTo"], "ops@example.com");
    {
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "huxley@contoso.example");
        assert!(sent[0].1.contains("To: ops@example.com"), "{}", sent[0].1);
        assert!(sent[0].1.contains("Huxley test email"));
    }
    assert!(!mailer.enabled(), "a test doesn't save");

    // A server that isn't there: the reason comes back.
    let smtp_nowhere = json!({
        "transport": "smtp",
        "from": "huxley@example.com",
        "smtp": { "host": "127.0.0.1", "port": 1, "security": "none" },
        "to": "ops@example.com",
    });
    let (code, problem) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/platform/email/test",
        smtp_nowhere,
    )
    .await;
    assert_eq!(code, StatusCode::BAD_GATEWAY, "{problem}");
    assert!(problem["detail"].is_string(), "{problem}");

    // Invalid settings aren't saved.
    let mut bad = graph_settings(Some("s3cret-value"));
    bad["from"] = json!("not an address");
    let (code, _) = call(&app, &owner, "PUT", "/api/v1/platform/email", bad).await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);

    // Saved: used at once, the secret sealed and never shown.
    let (code, view) = call(
        &app,
        &owner,
        "PUT",
        "/api/v1/platform/email",
        graph_settings(Some("s3cret-value")),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{view}");
    assert_eq!(view["configured"], true);
    assert_eq!(view["enabled"], true);
    assert_eq!(view["transport"], "graph");
    assert_eq!(view["hasSecret"], true);
    assert!(!view.to_string().contains("s3cret-value"));
    assert!(mailer.enabled());
    let (sealed, settings): (Vec<u8>, Value) =
        sqlx::query_as("SELECT secret_sealed, settings FROM system_email")
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert!(
        !sealed.windows(12).any(|w| w == b"s3cret-value"),
        "the secret is encrypted"
    );
    assert!(!settings.to_string().contains("s3cret"));
    // Another process loads the same settings.
    let (at, loaded) = huxley_auth::system_email::load(&pools.app, &crypto)
        .await
        .unwrap();
    assert!(at.is_some() && loaded.enabled());

    // Saving again without the secret keeps it; changing transport doesn't.
    let (code, view) = call(
        &app,
        &owner,
        "PUT",
        "/api/v1/platform/email",
        graph_settings(None),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{view}");
    assert_eq!(view["hasSecret"], true);
    let smtp_login = json!({
        "transport": "smtp",
        "from": "huxley@example.com",
        "smtp": { "host": "smtp.example.com", "port": 587, "security": "start_tls", "username": "huxley" },
    });
    let (code, _) = call(&app, &owner, "PUT", "/api/v1/platform/email", smtp_login).await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);

    // An administrator sends Ada a reset link.
    let (code, _) = call(&app, &member, "POST", &reset, Value::Null).await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    let me = format!("/api/v1/users/{}/password-reset", {
        let (_, me) = call(&app, &owner, "GET", "/api/v1/auth/me", Value::Null).await;
        me["id"].as_str().unwrap().to_owned()
    });
    let (code, _) = call(&app, &owner, "POST", &me, Value::Null).await;
    assert_eq!(code, StatusCode::CONFLICT, "not yourself");
    let (code, problem) = call(&app, &owner, "POST", &reset, Value::Null).await;
    assert_eq!(code, StatusCode::ACCEPTED, "{problem}");
    {
        let sent = sent.lock().unwrap();
        let (_, mime) = sent.last().unwrap();
        assert!(mime.contains(&format!("To: {ada_email}")), "{mime}");
        assert!(mime.contains("Olive Owner"), "{mime}");
        assert!(
            mime.contains("https://huxley.example/reset-password?token="),
            "{mime}"
        );
    }
    let (code, _) = call(&app, &owner, "POST", &reset, Value::Null).await;
    assert_eq!(code, StatusCode::TOO_MANY_REQUESTS, "throttled");
    let (sent_by,): (Option<uuid::Uuid>,) = sqlx::query_as(
        "SELECT actor_id FROM audit_events WHERE action = 'user.password_reset_sent' \
          AND target_id = $1",
    )
    .bind(ada.id)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert!(sent_by.is_some());
}
