//! `/api/v1/platform/updates` (ADR-126): what the last check found, and a
//! check now against a release endpoint served from this test. Against a
//! PostgreSQL of its own (the `update_check` row is instance-wide).

use std::sync::Arc;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_updates::{Checker, UpdatesConfig};
use serde_json::Value;
use tower::ServiceExt as _;

const PASSWORD: &str = "updates api passphrase";

async fn release_server() -> String {
    let app = axum::Router::new().route(
        "/latest",
        axum::routing::get(|| async {
            r#"{"tag_name":"v99.0.0","html_url":"https://example.com/r/99","name":"Huxley 99","published_at":"2027-01-05T10:00:00Z"}"#
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/latest", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

fn app(pools: &TestPools, updates: Checker) -> axum::Router {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto.clone(),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState::new(pools.app.clone(), auth, crypto, config);
    router(AppState {
        updates: Arc::new(updates),
        ..state
    })
}

/// A signed-in user, an owner or nobody in particular.
async fn sign_in(pools: &TestPools, app: &axum::Router, owner: bool) -> String {
    let ctx = RequestContext::system(Via::System);
    let email = format!("{}@example.com", unique("upd").replace(' ', "."));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let user = huxley_auth::create_user(&mut tx, &ctx, &email, "Una Update", PASSWORD)
        .await
        .unwrap();
    if owner {
        huxley_authz::grant_root_owner(&mut tx, &ctx, user.id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    huxley_testkit::sign_in(app, &email, PASSWORD).await
}

async fn call(app: &axum::Router, cookie: &str, method: &str, uri: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "huxley")
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn owners_see_and_run_update_checks() {
    let Some(db) = isolated("update_api").await else {
        return;
    };
    let pools = &db.pools;
    ensure_root(pools).await;

    // Off: nothing known, and no checking on demand.
    let off = app(pools, Checker::off());
    let owner = sign_in(pools, &off, true).await;
    let (status, body) = call(&off, &owner, "GET", "/api/v1/platform/updates").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["current"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["newer"], false);
    assert!(body["latest"].is_null() && body["checkedAt"].is_null());
    let (status, _) = call(&off, &owner, "POST", "/api/v1/platform/updates/check").await;
    assert_eq!(status, StatusCode::CONFLICT);

    // On: a check finds the newer release.
    let url = release_server().await;
    let on = app(
        pools,
        Checker::new(&UpdatesConfig { check: true, url }).with_running("1.0.0"),
    );
    let (status, body) = call(&on, &owner, "POST", "/api/v1/platform/updates/check").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["latest"], "99.0.0");
    assert_eq!(body["newer"], true);
    assert_eq!(body["releaseUrl"], "https://example.com/r/99");
    assert_eq!(body["releaseName"], "Huxley 99");
    assert!(body["checkedAt"].is_string() && body["lastError"].is_null());
    let (_, body) = call(&on, &owner, "GET", "/api/v1/platform/updates").await;
    assert_eq!(body["latest"], "99.0.0");

    // Someone without the permission sees neither.
    let staff = sign_in(pools, &on, false).await;
    for (method, uri) in [
        ("GET", "/api/v1/platform/updates"),
        ("POST", "/api/v1/platform/updates/check"),
    ] {
        let (status, _) = call(&on, &staff, method, uri).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
}
