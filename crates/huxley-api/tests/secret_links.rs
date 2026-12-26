//! Secret links' API (sc-319, ADR-148) against a real PostgreSQL: who may
//! make and see links, and the portal page opening one without sign-in.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_secret_links::{Plain, open_payload, seal_payload};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "secret links api passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    client: Uuid,
}

async fn org(pools: &TestPools, parent: Uuid, kind: huxley_orgs::OrgKind, name: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = huxley_orgs::create(&mut tx, &ctx, parent, kind, &unique(name))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    id
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        portal_public_url: Some("https://portal.example.test".into()),
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "secret_links"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Links MSP").await;
    let client = org(
        &pools,
        provider,
        huxley_orgs::OrgKind::Client,
        "Links client",
    )
    .await;
    Some(Setup {
        pools,
        app,
        provider,
        client,
    })
}

impl Setup {
    /// Signs in a new user with a built-in role at an organization.
    async fn user(&self, role: &str, org: Uuid) -> String {
        let email = format!("{}@example.com", unique("links").replace(' ', "."));
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Desk User", PASSWORD)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO role_assignments (id, user_id, role_id, org_id) \
             SELECT $1, $2, id, $3 FROM roles WHERE key = $4 AND is_system",
        )
        .bind(Uuid::now_v7())
        .bind(u.id)
        .bind(org)
        .bind(role)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        huxley_testkit::sign_in(&self.app, &email, PASSWORD).await
    }

    async fn call(
        &self,
        cookie: Option<&str>,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, http::HeaderMap, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("x-forwarded-for", "203.0.113.9")
            .header("user-agent", "links-test");
        if let Some(c) = cookie {
            req = req.header("cookie", c);
        }
        let req = match body {
            Some(b) => req
                .header("content-type", "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_technician_makes_a_link_that_opens_once_on_the_portal() {
    let Some(s) = setup().await else { return };
    let tech = s.user("technician", s.provider).await;
    let reader = s.user("read_only", s.provider).await;
    let elsewhere = org(
        &s.pools,
        s.provider,
        huxley_orgs::OrgKind::Client,
        "Other client",
    )
    .await;
    let outsider = s.user("technician", elsewhere).await;
    let (payload, key) = seal_payload(&Plain {
        text: Some("hunter2".into()),
        file: None,
    })
    .unwrap();
    let new = json!({ "orgId": s.client, "payload": payload, "label": "VPN", "views": 1 });

    // Read-only can't make one; a technician can.
    let (status, _, _) = s
        .call(
            Some(&reader),
            "POST",
            "/api/v1/secret-links",
            Some(new.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, made) = s
        .call(Some(&tech), "POST", "/api/v1/secret-links", Some(new))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let url = made["url"].as_str().unwrap();
    assert!(
        url.starts_with("https://portal.example.test/s/hxl_"),
        "{url}"
    );
    assert!(!url.contains('#'));
    let token = url.rsplit('/').next().unwrap().to_owned();
    let id = made["link"]["id"].as_str().unwrap().to_owned();

    // Yours to see; not someone's at another client.
    let (_, _, mine) = s
        .call(Some(&tech), "GET", "/api/v1/secret-links?mine=true", None)
        .await;
    assert!(
        mine.as_array()
            .unwrap()
            .iter()
            .any(|l| l["id"] == id.as_str())
    );
    let (_, _, theirs) = s
        .call(Some(&outsider), "GET", "/api/v1/secret-links", None)
        .await;
    assert!(
        !theirs
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["id"] == id.as_str())
    );
    let (status, _, _) = s
        .call(
            Some(&outsider),
            "GET",
            &format!("/api/v1/secret-links/{id}"),
            None,
        )
        .await;
    assert!(
        status == StatusCode::NOT_FOUND || status == StatusCode::FORBIDDEN,
        "{status}"
    );

    // The portal page: no sign-in, not cached, no referrer.
    let page = format!("/api/portal/v1/secret-links/{token}");
    let (status, headers, view) = s.call(None, "GET", &page, None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(headers["cache-control"], "no-store, private");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert_eq!(view["viewsLeft"], 1);
    assert_eq!(view["needsPassphrase"], false);
    assert!(view["from"].as_str().unwrap().contains("Links MSP"));

    let (status, headers, opened) = s
        .call(None, "POST", &format!("{page}/open"), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert_eq!(headers["cache-control"], "no-store, private");
    let plain = open_payload(opened["payload"].as_str().unwrap(), key.as_str()).unwrap();
    assert_eq!(plain.text.as_deref(), Some("hunter2"));
    assert_eq!(opened["viewsLeft"], 0);

    // Used up: gone for the portal, and its page says what happened.
    let (status, _, _) = s.call(None, "GET", &page, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, _, detail) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-links/{id}"),
            None,
        )
        .await;
    assert_eq!(detail["live"], false);
    assert_eq!(detail["expiredReason"], "views");
    assert_eq!(detail["opened"][0]["outcome"], "opened");
    assert_eq!(detail["opened"][0]["userAgent"], "links-test");

    // A made-up token is the same 404 as a used one.
    let (status, _, _) = s
        .call(None, "GET", "/api/portal/v1/secret-links/hxl_nope", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn passphrases_and_limits_are_enforced() {
    let Some(s) = setup().await else { return };
    let tech = s.user("technician", s.provider).await;
    let (payload, _) = seal_payload(&Plain {
        text: Some("s3cret".into()),
        file: None,
    })
    .unwrap();
    // Beyond the settings' limits.
    let (status, _, body) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/secret-links",
            Some(json!({ "orgId": s.client, "payload": payload, "views": 1000 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, _, made) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/secret-links",
            Some(json!({ "orgId": s.client, "payload": payload, "passphrase": "open sesame" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let token = made["url"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_owned();
    let open = format!("/api/portal/v1/secret-links/{token}/open");
    let (status, _, body) = s.call(None, "POST", &open, Some(json!({}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, _, body) = s
        .call(None, "POST", &open, Some(json!({ "passphrase": "nope" })))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["detail"].as_str().unwrap().contains("tries left"),
        "{body}"
    );
    let (status, _, _) = s
        .call(
            None,
            "POST",
            &open,
            Some(json!({ "passphrase": "open sesame" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Expired by hand: the secret is deleted.
    let (_, _, again) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/secret-links",
            Some(json!({ "orgId": s.client, "payload": payload })),
        )
        .await;
    let id = again["link"]["id"].as_str().unwrap();
    let (status, _, _) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-links/{id}/expire"),
            None,
        )
        .await;
    assert!(status.is_success(), "{status}");
    let sealed: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT payload_sealed FROM secret_links WHERE id = $1::uuid")
            .bind(id)
            .fetch_one(&s.pools.owner)
            .await
            .unwrap();
    assert_eq!(sealed, None);
}
