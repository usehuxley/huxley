//! Per-person UI preferences (sc-184) over HTTP, against a real PostgreSQL:
//! setting, reading and clearing your own, and that nobody reaches anyone
//! else's.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;

const PASSWORD: &str = "ui prefs passphrase";
const URI: &str = "/api/v1/me/ui-preferences/ticket.layout";

fn app(pools: &TestPools) -> axum::Router {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    router(AppState::new(pools.app.clone(), auth, crypto(), config))
}

/// A new user with no roles at all: their session cookie.
async fn person(pools: &TestPools, app: &axum::Router) -> String {
    let email = format!("{}@example.com", unique("uip").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_auth::create_user(&mut tx, &ctx, &email, "Prefs User", PASSWORD)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    huxley_testkit::sign_in(app, &email, PASSWORD).await
}

async fn call(
    app: &axum::Router,
    cookie: Option<&str>,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "huxley");
    if let Some(cookie) = cookie {
        req = req.header("cookie", cookie);
    }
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

#[tokio::test]
async fn people_keep_their_own_preferences() {
    let Some(pools) = pools().await else {
        return;
    };
    let app = app(&pools);
    let (ann, bob) = (person(&pools, &app).await, person(&pools, &app).await);

    // Nothing yet: a null value, not an error.
    let (status, got) = call(&app, Some(&ann), "GET", URI, None).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got, json!({ "key": "ticket.layout", "value": null }));

    let layout = json!({ "sidebar": { "order": ["time", "status"], "collapsed": ["sla"] } });
    let (status, body) = call(
        &app,
        Some(&ann),
        "PUT",
        URI,
        Some(json!({ "value": layout })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (_, got) = call(&app, Some(&ann), "GET", URI, None).await;
    assert_eq!(got["value"], layout);

    // Bob sees none of Ann's, and setting his own leaves hers alone.
    let (_, got) = call(&app, Some(&bob), "GET", URI, None).await;
    assert_eq!(got["value"], Value::Null);
    let (status, _) = call(&app, Some(&bob), "PUT", URI, Some(json!({ "value": [1] }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, got) = call(&app, Some(&ann), "GET", URI, None).await;
    assert_eq!(got["value"], layout);

    // Replacing, then clearing: back to nothing, and Bob's stays.
    let (status, _) = call(
        &app,
        Some(&ann),
        "PUT",
        URI,
        Some(json!({ "value": { "v": 2 } })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, got) = call(&app, Some(&ann), "GET", URI, None).await;
    assert_eq!(got["value"], json!({ "v": 2 }));
    let (status, _) = call(&app, Some(&ann), "DELETE", URI, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, got) = call(&app, Some(&ann), "GET", URI, None).await;
    assert_eq!(got["value"], Value::Null);
    let (_, got) = call(&app, Some(&bob), "GET", URI, None).await;
    assert_eq!(got["value"], json!([1]));

    // A user id in the body or query doesn't reach anyone else: the route
    // has no way to name another user.
    let (status, _) = call(
        &app,
        Some(&bob),
        "GET",
        "/api/v1/users/00000000-0000-7000-8000-00000000abcd/ui-preferences/ticket.layout",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn preferences_need_a_session_and_sane_input() {
    let Some(pools) = pools().await else {
        return;
    };
    let app = app(&pools);
    let (status, _) = call(&app, None, "GET", URI, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(&app, None, "PUT", URI, Some(json!({ "value": {} }))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let me = person(&pools, &app).await;
    let bad = "/api/v1/me/ui-preferences/Bad%20Key";
    let (status, _) = call(&app, Some(&me), "GET", bad, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(&app, Some(&me), "PUT", URI, Some(json!({ "value": null }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let huge = "x".repeat(40 * 1024);
    let (status, _) = call(&app, Some(&me), "PUT", URI, Some(json!({ "value": huge }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
