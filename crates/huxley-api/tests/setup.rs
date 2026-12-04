//! First-run setup over HTTP (ADR-119), against a real PostgreSQL, in a
//! database of its own: setup is instance-wide.

use axum::body::Body;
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

const GIVEN: &str = "the generated passphrase";
const CHOSEN: &str = "a passphrase of my own";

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

async fn login(app: &axum::Router, email: &str, password: &str) -> Option<String> {
    let req = Request::post("/api/v1/auth/login")
        .header("x-requested-with", "huxley")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "email": email, "password": password }).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    (res.status() == StatusCode::OK).then(|| {
        let cookie = res.headers()["set-cookie"].to_str().unwrap();
        cookie.split(';').next().unwrap().to_owned()
    })
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn the_first_owner_sets_up_the_instance() {
    let Some(db) = isolated("setup").await else {
        return;
    };
    let pools = &db.pools;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), AuthConfig::default(), crypto.clone());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto, config));
    ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let owner_email = format!("{}@example.com", unique("setup").replace(' ', "."));
    let member_email = format!("{}@example.com", unique("setup").replace(' ', "."));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let owner = huxley_auth::create_user(&mut tx, &ctx, &owner_email, "owner", GIVEN)
        .await
        .unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, owner.id)
        .await
        .unwrap();
    huxley_auth::create_user(&mut tx, &ctx, &member_email, "member", GIVEN)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let owner = login(&app, &owner_email, GIVEN).await.unwrap();
    let member = login(&app, &member_email, GIVEN).await.unwrap();

    // The owner is the one to do it; someone else isn't.
    let (_, status) = call(&app, &owner, "GET", "/api/v1/setup", Value::Null).await;
    assert_eq!(status["required"], true, "{status}");
    let (_, me) = call(&app, &owner, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(me["setupRequired"], true, "{me}");
    let (_, status) = call(&app, &member, "GET", "/api/v1/setup", Value::Null).await;
    assert_eq!(status["required"], false, "{status}");
    let account = |current: &str, new: &str| json!({ "displayName": "Dana Owner", "currentPassword": current, "newPassword": new });
    let (code, _) = call(
        &app,
        &member,
        "POST",
        "/api/v1/setup/account",
        account(GIVEN, CHOSEN),
    )
    .await;
    assert_eq!(code, StatusCode::FORBIDDEN);

    // Finishing needs the account step.
    let (code, _) = call(&app, &owner, "POST", "/api/v1/setup/complete", Value::Null).await;
    assert_eq!(code, StatusCode::CONFLICT);

    // The password must change, and the current one must be right.
    let (code, problem) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/setup/account",
        account(GIVEN, GIVEN),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let (code, _) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/setup/account",
        account("wrong", CHOSEN),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    let (code, problem) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/setup/account",
        account(GIVEN, CHOSEN),
    )
    .await;
    assert_eq!(code, StatusCode::NO_CONTENT, "{problem}");
    let (_, me) = call(&app, &owner, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(me["displayName"], "Dana Owner", "{me}");
    assert!(login(&app, &owner_email, GIVEN).await.is_none());
    assert!(login(&app, &owner_email, CHOSEN).await.is_some());

    // Finishing needs email set up too (ADR-121).
    let (code, problem) = call(&app, &owner, "POST", "/api/v1/setup/complete", Value::Null).await;
    assert_eq!(code, StatusCode::CONFLICT, "{problem}");
    let (code, saved) = call(
        &app,
        &owner,
        "PUT",
        "/api/v1/platform/email",
        json!({
            "transport": "smtp",
            "from": "Huxley <huxley@example.com>",
            "smtp": { "host": "127.0.0.1", "port": 1025, "security": "none" },
        }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{saved}");

    // Finished: no longer required, and its steps are closed.
    let (code, done) = call(&app, &owner, "POST", "/api/v1/setup/complete", Value::Null).await;
    assert_eq!(code, StatusCode::OK, "{done}");
    assert!(done["completedAt"].is_string(), "{done}");
    let (_, me) = call(&app, &owner, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(me["setupRequired"], false, "{me}");
    let (code, _) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/setup/account",
        account(CHOSEN, GIVEN),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
    let (code, _) = call(
        &app,
        &owner,
        "PUT",
        "/api/v1/setup/modules",
        json!({ "enabled": [] }),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
}
