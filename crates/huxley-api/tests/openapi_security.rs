//! The OpenAPI document's security requirements match the API: every
//! operation it marks as needing credentials answers 401 without them, and
//! every one it marks public doesn't.

use axum::body::Body;
use http::{Request, StatusCode};
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_crypto::Crypto;
use huxley_db::testing::isolated;
use serde_json::Value;
use tower::ServiceExt as _;

/// A value for a path parameter of this schema.
fn sample(schema: &Value, doc: &Value) -> String {
    let schema = match schema["$ref"].as_str() {
        Some(r) => &doc["components"]["schemas"][r.trim_start_matches("#/components/schemas/")],
        None => schema,
    };
    match (schema["type"].as_str(), schema["format"].as_str()) {
        (Some("integer"), _) => "1".into(),
        (_, Some("uuid")) => "00000000-0000-7000-8000-00000000abcd".into(),
        _ => schema["enum"][0].as_str().unwrap_or("x").to_owned(),
    }
}

#[tokio::test]
async fn operations_needing_credentials_answer_401_without_them() {
    let Some(db) = isolated("openapisec").await else {
        return;
    };
    let pools = &db.pools;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto.clone(),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 100_000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto, config));
    let doc = serde_json::from_str::<Value>(&huxley_api::openapi::to_pretty_json()).unwrap();
    let global = doc["security"].clone();
    let mut wrong = Vec::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let mut uri = path.clone();
            for p in op["parameters"].as_array().into_iter().flatten() {
                if p["in"] == "path" {
                    let name = p["name"].as_str().unwrap();
                    uri = uri.replace(&format!("{{{name}}}"), &sample(&p["schema"], &doc));
                }
            }
            let req = Request::builder()
                .method(method.to_uppercase().as_str())
                .uri(&uri)
                .header("x-requested-with", "huxley")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap();
            let status = app.clone().oneshot(req).await.unwrap().status();
            let security = op.get("security").unwrap_or(&global);
            // Public: no requirements, or an empty one (credentials optional).
            let public = security
                .as_array()
                .is_none_or(|r| r.is_empty() || r.iter().any(|s| s == &serde_json::json!({})));
            let refused = status == StatusCode::UNAUTHORIZED;
            if public == refused {
                wrong.push(format!(
                    "{} {path} ({}): {status}, documented {}",
                    method.to_uppercase(),
                    op["operationId"].as_str().unwrap_or("?"),
                    if public {
                        "public"
                    } else {
                        "as needing credentials"
                    }
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} operations' security doesn't match:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
