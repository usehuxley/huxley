//! Site address lookup (sc-259): a saved site's address is looked up in the
//! background, with Huxley's User-Agent, at most once a second, and the
//! answer is kept on the site; not found, errors and lookup turned off.

use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use huxley_core::{RequestContext, Via};
use huxley_crm::maps::{self, MapSettingsInput};
use huxley_crm::sites::{self, SiteInput};
use huxley_db::testing::{ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{EgressConfig, Engine, EngineConfig, geocode_next};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

type Seen = Arc<Mutex<Vec<(HashMap<String, String>, String)>>>;

async fn search(
    State(seen): State<Seen>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Result<Json<Value>, axum::http::StatusCode> {
    let agent = headers
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    // Free-form `q`, or a structured query's `street`.
    let free = q.get("q").cloned();
    let text = free
        .clone()
        .or_else(|| q.get("street").cloned())
        .unwrap_or_default();
    seen.lock().unwrap().push((q, agent));
    if text.contains("Nowhere") {
        return Ok(Json(json!([])));
    }
    // Found only by parts.
    if text.contains("Parts") && free.is_some() {
        return Ok(Json(json!([])));
    }
    if text.contains("Broken") {
        return Err(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(Json(
        json!([{ "lat": "53.7997", "lon": "-1.5492", "display_name": "Leeds" }]),
    ))
}

async fn mock() -> (Seen, String) {
    let seen = Seen::default();
    let app = Router::new()
        .route("/search", get(search))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (seen, base)
}

fn engine(pools: &huxley_db::testing::TestPools) -> Engine {
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let config = EngineConfig {
        egress: EgressConfig {
            private_hosts: vec!["localhost".into()],
            ..EgressConfig::default()
        },
        ..EngineConfig::default()
    };
    Engine::with_config(pools.app.clone(), crypto, &config)
}

fn settings(geocoder: &str, geocoding: bool) -> MapSettingsInput {
    MapSettingsInput {
        enabled: true,
        tile_url: maps::DEFAULT_TILE_URL.into(),
        tile_subdomains: None,
        attribution: maps::DEFAULT_ATTRIBUTION.into(),
        attribution_url: Some(maps::DEFAULT_ATTRIBUTION_URL.into()),
        geocoding_enabled: geocoding,
        geocoder_url: format!("{geocoder}/search?key=k1"),
        directions_url: None,
    }
}

async fn site(pools: &huxley_db::testing::TestPools, org: Uuid, line1: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let site = sites::create(
        &mut tx,
        &ctx,
        org,
        &SiteInput {
            name: line1.into(),
            address_line1: Some(line1.into()),
            city: Some("Leeds".into()),
            country: Some("GB".into()),
            ..SiteInput::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    site.id
}

async fn state(pools: &huxley_db::testing::TestPools, id: Uuid) -> (Option<String>, Option<f64>) {
    sqlx::query_as("SELECT geocode_status, latitude FROM crm_sites WHERE id = $1")
        .bind(id)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
}

/// Lets the next request through the one-a-second limit.
async fn free_slot(pools: &huxley_db::testing::TestPools) {
    sqlx::query("UPDATE crm_map_settings SET last_geocode_at = NULL")
        .execute(&pools.owner)
        .await
        .unwrap();
}

#[tokio::test]
async fn saved_addresses_are_looked_up_once_a_second_at_most() {
    let Some(db) = isolated("geocode").await else {
        return;
    };
    let pools = db.pools.clone();
    let root = ensure_root(&pools).await;
    let (seen, base) = mock().await;
    let engine = engine(&pools);
    let ctx = RequestContext::system(Via::System);

    // Off: saved sites aren't queued, and nothing is sent.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    maps::update_settings(&mut tx, &ctx, &settings(&base, false))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let early = site(&pools, root, "1 Early Street").await;
    assert_eq!(state(&pools, early).await, (None, None));
    assert!(!geocode_next(&engine).await.unwrap());

    // On: the site saved while it was off is queued, and new ones too.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    maps::update_settings(&mut tx, &ctx, &settings(&base, true))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(state(&pools, early).await.0.as_deref(), Some("pending"));
    let nowhere = site(&pools, root, "Nowhere Lane").await;
    let broken = site(&pools, root, "Broken Road").await;

    assert!(geocode_next(&engine).await.unwrap());
    // Within the second: no second request.
    assert!(!geocode_next(&engine).await.unwrap());
    assert_eq!(seen.lock().unwrap().len(), 1);
    let (found, lat) = state(&pools, early).await;
    assert_eq!(found.as_deref(), Some("found"));
    assert!((lat.unwrap() - 53.7997).abs() < 1e-9);
    {
        let seen = seen.lock().unwrap();
        let (query, agent) = &seen[0];
        assert_eq!(query["q"], "1 Early Street, Leeds");
        assert_eq!(query["countrycodes"], "gb");
        // The geocoder URL's own query string is kept (a key).
        assert_eq!(query["key"], "k1");
        assert!(agent.starts_with("Huxley/"), "{agent}");
    }

    // Not found as one line, nor by parts (sc-295): asked twice.
    free_slot(&pools).await;
    let before = seen.lock().unwrap().len();
    assert!(geocode_next(&engine).await.unwrap());
    assert_eq!(state(&pools, nowhere).await.0.as_deref(), Some("not_found"));
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), before + 2);
        let (parts, _) = &seen[before + 1];
        assert_eq!(parts["street"], "Nowhere Lane");
        assert_eq!(parts["city"], "Leeds");
        assert!(!parts.contains_key("q"));
    }

    // An error waits and tries again later.
    free_slot(&pools).await;
    assert!(geocode_next(&engine).await.unwrap());
    assert_eq!(state(&pools, broken).await.0.as_deref(), Some("pending"));
    free_slot(&pools).await;
    assert!(!geocode_next(&engine).await.unwrap());
    let (attempts, waiting): (i32, bool) = sqlx::query_as(
        "SELECT geocode_attempts, geocode_after > now() FROM crm_sites WHERE id = $1",
    )
    .bind(broken)
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!((attempts, waiting), (1, true));

    // Found by parts when the line finds nothing.
    let parts = site(&pools, root, "3 Parts Street").await;
    free_slot(&pools).await;
    assert!(geocode_next(&engine).await.unwrap());
    assert_eq!(state(&pools, parts).await.0.as_deref(), Some("found"));

    // Retrying the unlocated queues the one not found again.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    assert_eq!(maps::retry_unlocated(&mut tx, &ctx).await.unwrap(), 1);
    tx.commit().await.unwrap();
    assert_eq!(state(&pools, nowhere).await.0.as_deref(), Some("pending"));

    // A change to the address while a lookup is out isn't overwritten by
    // its answer: the site's version moved on.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let now = sites::get(&mut tx, early).await.unwrap();
    sites::update(
        &mut tx,
        &ctx,
        early,
        &SiteInput {
            name: now.name.clone(),
            address_line1: Some("Nowhere Lane 2".into()),
            city: now.city.clone(),
            country: now.country.clone(),
            version: Some(now.version),
            ..SiteInput::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(state(&pools, early).await, (Some("pending".into()), None));
}
