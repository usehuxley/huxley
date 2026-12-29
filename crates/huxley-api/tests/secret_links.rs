//! Secret links' API (sc-319, ADR-148) against a real PostgreSQL: who may
//! make and see links, and the portal page opening one without sign-in.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_secret_links::{Plain, open_payload, seal_payload};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

mod support;

const PASSWORD: &str = "secret links api passphrase";
const ANSWERED: &str =
    include_str!("../../huxley-packs/builtin/secret-links/workflows/notify-secret-answered.yaml");

struct Setup {
    _db: IsolatedDb,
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
    let db = isolated("secret_links").await?;
    let pools = db.pools.clone();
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
        _db: db,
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

/// A request's token, from its URL.
fn request_token(url: &str) -> String {
    url.rsplit_once("/r/").unwrap().1.to_owned()
}

/// Answers request `token` as the portal page does: encrypted to its key.
async fn answer(s: &Setup, token: &str, plain: &Plain, has_file: bool) -> (StatusCode, Value) {
    use base64::Engine as _;
    let (status, _, page) = s
        .call(
            None,
            "GET",
            &format!("/api/portal/v1/secret-requests/{token}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let key = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(page["publicKey"].as_str().unwrap())
        .unwrap();
    let (ephemeral, payload) =
        huxley_secret_links::requests::seal_for_request(&key, plain).unwrap();
    let (status, _, body) = s
        .call(
            None,
            "POST",
            &format!("/api/portal/v1/secret-requests/{token}"),
            Some(json!({ "ephemeralKey": ephemeral, "payload": payload, "hasFile": has_file })),
        )
        .await;
    (status, body)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_technician_requests_a_secret_and_saves_it_to_the_vault() {
    let Some(s) = setup().await else { return };
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "vault", true, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let tech = s.user("technician", s.provider).await;
    let reader = s.user("read_only", s.provider).await;

    let (status, _, item) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/vault/items",
            Some(json!({ "orgId": s.client, "name": "Office Wi-Fi", "kind": "wifi", "secret": "old" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{item}");
    let item_id = item["id"].as_str().unwrap().to_owned();

    // A request for the vault item: the link goes to the portal's /r/ page.
    let (status, headers, made) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/secret-requests",
            Some(json!({
                "orgId": s.client, "label": "Front office Wi-Fi",
                "message": "The new Wi-Fi password, please", "vaultItemId": item_id,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(headers["cache-control"], "no-store, private");
    let url = made["url"].as_str().unwrap();
    assert!(
        url.starts_with("https://portal.example.test/r/hxr_"),
        "{url}"
    );
    let id = made["request"]["id"].as_str().unwrap().to_owned();
    assert_eq!(made["request"]["state"], "open");
    assert_eq!(made["request"]["vaultItemName"], "Office Wi-Fi");
    let token = request_token(url);

    // The page shows the message and who's asking; nothing staff-only.
    let (status, _, page) = s
        .call(
            None,
            "GET",
            &format!("/api/portal/v1/secret-requests/{token}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["message"], "The new Wi-Fi password, please");
    assert_eq!(page["allowFile"], false);
    assert!(page.get("label").is_none(), "{page}");

    // A file where none was asked for is refused; the answer is taken once.
    let wifi = Plain {
        text: Some("n3w-w1fi-pass".into()),
        file: None,
    };
    let (status, body) = answer(&s, &token, &wifi, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = answer(&s, &token, &wifi, false).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, _) = s
        .call(
            None,
            "GET",
            &format!("/api/portal/v1/secret-requests/{token}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "answered: the link is done");

    // Kept encrypted, never in the request's view; the asker is told.
    let (status, _, got) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["state"], "received");
    assert_eq!(got["canSave"], true);
    assert_eq!(got["revealedByYou"], false);
    assert!(!got.to_string().contains("n3w-w1fi"), "{got}");
    let (status, _, _) = s
        .call(
            Some(&reader),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "someone else's request");
    // The event says it came, never what came; the Secret links pack's
    // workflow tells the asker.
    let request_id: Uuid = id.parse().unwrap();
    let event: Value = sqlx::query_scalar(
        "SELECT payload FROM events_outbox WHERE event_type = 'secret_request.answered' \
          AND subject_id = $1",
    )
    .bind(request_id)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(event["label"], "Front office Wi-Fi");
    assert_eq!(event["hasFile"], false);
    assert!(!event.to_string().contains("n3w-w1fi"), "{event}");
    let (engine, _) = support::engine(&s.pools);
    assert!(
        support::on_latest_event(&engine, &s.pools.owner, s.client, ANSWERED, request_id).await
    );
    let told: Vec<(String, String)> = sqlx::query_as(
        "SELECT title, body FROM notifications WHERE kind = 'secret_request.answered' AND link = $1",
    )
    .bind(format!("/secret-links/requests/{id}"))
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        told,
        [(
            "A client sent “Front office Wi-Fi”".to_owned(),
            "Reveal it, or save it to the vault, from the request.".to_owned()
        )]
    );

    // Not saved before you've revealed it (sc-378).
    let (status, _, refused) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/save"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused["detail"]
            .as_str()
            .unwrap()
            .starts_with("Reveal the answer first"),
        "{refused}"
    );

    // Revealed (audited), then saved to the vault item, which ends it.
    let (status, headers, revealed) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/reveal"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revealed}");
    assert_eq!(headers["cache-control"], "no-store, private");
    assert_eq!(revealed["text"], "n3w-w1fi-pass");
    let (_, _, got) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    assert_eq!(got["revealedByYou"], true);
    let (status, _, saved) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/save"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["vaultItemId"], json!(item_id));
    assert_eq!(saved["request"]["state"], "closed");
    assert_eq!(saved["request"]["closedReason"], "saved");
    let (_, _, secret) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/vault/items/{item_id}/reveal"),
            Some(json!({})),
        )
        .await;
    assert_eq!(secret["secret"], "n3w-w1fi-pass");
    let (status, _, _) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/reveal"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "saved: nothing left here");
    let left: (Option<Vec<u8>>, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT private_key_sealed, payload_sealed FROM secret_requests WHERE id = $1::uuid",
    )
    .bind(&id)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(left, (None, None));
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE target_id = $1::uuid ORDER BY occurred_at",
    )
    .bind(&id)
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        audited,
        [
            "secret_request.created",
            "secret_request.received",
            "secret_request.revealed",
            "secret_request.closed"
        ]
    );

    // A file (sc-344): saved to a new vault item as its file, sealed like
    // a secret, and downloaded from there (logged as a reveal).
    let (_, _, made) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/secret-requests",
            Some(json!({ "orgId": s.client, "label": "Cert", "allowFile": true })),
        )
        .await;
    let id = made["request"]["id"].as_str().unwrap().to_owned();
    let cert = Plain {
        text: None,
        file: Some(huxley_secret_links::PlainFile {
            name: "cert.pfx".into(),
            content_type: "application/x-pkcs12".into(),
            data: vec![1, 2, 3],
        }),
    };
    let (status, body) = answer(
        &s,
        &request_token(made["url"].as_str().unwrap()),
        &cert,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // Kept for the settings' days (30 by default) unless saved first.
    let (_, _, got) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    let received = time::OffsetDateTime::parse(
        got["receivedAt"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let keep_until = time::OffsetDateTime::parse(
        got["keepUntil"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    assert_eq!(keep_until - received, time::Duration::days(30), "{got}");
    // Someone else's reveal doesn't count (sc-378): an administrator
    // reveals it, and the technician still can't save it until they do.
    let admin = s.user("admin", s.provider).await;
    let (status, _, by_admin) = s
        .call(
            Some(&admin),
            "POST",
            &format!("/api/v1/secret-requests/{id}/reveal"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{by_admin}");
    assert_eq!(by_admin["file"]["name"], "cert.pfx");
    let (_, _, got) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    assert_eq!(got["revealedByYou"], false);
    let (status, _, refused) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/save"),
            Some(json!({ "name": "Client certificate" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let (status, _, _) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/reveal"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    // The request keeps who revealed it (sc-380): audit retention pruning
    // the reveal doesn't undo it.
    let pruned = sqlx::query(
        "DELETE FROM audit_events WHERE target_id = $1::uuid AND action = 'secret_request.revealed'",
    )
    .bind(&id)
    .execute(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(pruned.rows_affected(), 2);
    // Revealed by them: the file goes to the vault.
    let (status, _, saved) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/save"),
            Some(json!({ "name": "Client certificate" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["request"]["closedReason"], "saved");
    assert_eq!(saved["request"]["keepUntil"], Value::Null);
    let cert_item = saved["vaultItemId"].as_str().unwrap().to_owned();
    let (_, _, item) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/vault/items/{cert_item}"),
            None,
        )
        .await;
    assert_eq!(item["name"], "Client certificate");
    assert_eq!(item["hasSecret"], false);
    assert_eq!(
        (
            &item["fileName"],
            &item["fileContentType"],
            &item["fileSize"]
        ),
        (
            &json!("cert.pfx"),
            &json!("application/x-pkcs12"),
            &json!(3)
        )
    );
    let (status, headers, file) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/vault/items/{cert_item}/file/reveal"),
            Some(json!({ "reason": "installing it" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    assert_eq!(headers["cache-control"], "no-store, private");
    assert_eq!(
        (&file["name"], &file["data"]),
        (&json!("cert.pfx"), &json!("AQID"))
    );
    let (_, _, reveals) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/vault/items/{cert_item}/reveals"),
            None,
        )
        .await;
    assert_eq!(reveals[0]["what"], "file");
    assert_eq!(reveals[0]["reason"], "installing it");
    // The file is sealed, and no record or event carries it.
    let sealed: Vec<u8> =
        sqlx::query_scalar("SELECT file_sealed FROM vault_items WHERE id = $1::uuid")
            .bind(&cert_item)
            .fetch_one(&s.pools.owner)
            .await
            .unwrap();
    assert!(!sealed.windows(3).any(|w| w == [1, 2, 3]));
    let trail: Vec<String> = sqlx::query_scalar(
        "SELECT details::text FROM audit_events WHERE target_id = ANY(ARRAY[$1::uuid, $2::uuid]) \
         UNION ALL SELECT payload::text FROM events_outbox WHERE subject_id = ANY(ARRAY[$1::uuid, $2::uuid])",
    )
    .bind(&id)
    .bind(&cert_item)
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    assert!(trail.iter().any(|t| t.contains("cert.pfx")), "{trail:?}");
    assert!(trail.iter().all(|t| !t.contains("AQID")), "{trail:?}");
    // Removing it from the item.
    let (status, _, cleared) = s
        .call(
            Some(&tech),
            "PATCH",
            &format!("/api/v1/vault/items/{cert_item}"),
            Some(json!({ "version": item["version"], "clearFile": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["fileName"], Value::Null);
    let (status, _, _) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/vault/items/{cert_item}/file/reveal"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The keep period is a setting (sc-344): an answer older than it is
    // purged by the sweeper.
    let (_, _, made) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/secret-requests",
            Some(json!({ "orgId": s.client, "label": "Old answer" })),
        )
        .await;
    let id = made["request"]["id"].as_str().unwrap().to_owned();
    let old = Plain {
        text: Some("kept too long".into()),
        file: None,
    };
    let (status, body) = answer(
        &s,
        &request_token(made["url"].as_str().unwrap()),
        &old,
        false,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    sqlx::query(
        "UPDATE secret_requests SET received_at = now() - interval '3 days' WHERE id = $1::uuid",
    )
    .bind(&id)
    .execute(&s.pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_secret_links::requests::sweep(&mut tx, 500)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, _, got) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    assert_eq!(got["state"], "received", "kept 30 days by default");
    let (status, _, _) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/reveal"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE secret_link_settings SET keep_received_days = 2")
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_secret_links::requests::sweep(&mut tx, 500)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    sqlx::query("UPDATE secret_link_settings SET keep_received_days = 30")
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let (_, _, got) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    assert_eq!(
        (got["state"].as_str(), got["closedReason"].as_str()),
        (Some("closed"), Some("purged"))
    );
    // Revealed, but purged since: it's gone, and saying so.
    let (status, _, refused) = s
        .call(
            Some(&tech),
            "POST",
            &format!("/api/v1/secret-requests/{id}/save"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused["detail"]
            .as_str()
            .unwrap()
            .contains("The answer is gone"),
        "{refused}"
    );

    // Unanswered in time: the sweeper ends it, key and all.
    let (_, _, made) = s
        .call(
            Some(&tech),
            "POST",
            "/api/v1/secret-requests",
            Some(json!({ "orgId": s.client, "expiresInHours": 1 })),
        )
        .await;
    let id = made["request"]["id"].as_str().unwrap().to_owned();
    sqlx::query(
        "UPDATE secret_requests SET expires_at = now() - interval '1 minute', \
                created_at = now() - interval '2 hours' WHERE id = $1::uuid",
    )
    .bind(&id)
    .execute(&s.pools.owner)
    .await
    .unwrap();
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    assert!(
        huxley_secret_links::requests::sweep(&mut tx, 500)
            .await
            .unwrap()
            >= 1
    );
    tx.commit().await.unwrap();
    let (_, _, got) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests/{id}"),
            None,
        )
        .await;
    assert_eq!(
        (got["state"].as_str(), got["closedReason"].as_str()),
        (Some("closed"), Some("time"))
    );
    let (status, _, listed) = s
        .call(
            Some(&tech),
            "GET",
            &format!("/api/v1/secret-requests?orgId={}", s.client),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(listed.as_array().unwrap().len() >= 3);
}
