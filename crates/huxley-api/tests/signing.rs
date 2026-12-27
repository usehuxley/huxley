//! Document signing (ADR-136), on its own database: upload a PDF, send it
//! to an outside signer and a member of staff in order, sign through the
//! emailed links, then check the sealed copy, its trail and Verify.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::Email;
use huxley_orgs::OrgKind::{Client, Provider};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

mod support;

const FINISHED: &str =
    include_str!("../../huxley-packs/builtin/signing/workflows/notify-envelope-finished.yaml");

const PASSWORD: &str = "signing api passphrase";
/// A 1×1 PNG.
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    outbox: Arc<Mutex<Vec<Email>>>,
    owner: String,
    bob: String,
    bob_id: Uuid,
    south_admin: String,
    acme: Uuid,
}

async fn setup(pools: &TestPools) -> Setup {
    let (mailer, outbox) = huxley_email::Mailer::memory();
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto())
        .with_mailer(mailer);
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        portal_public_url: Some("https://portal.example.com".into()),
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal", "signing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let north = huxley_orgs::create(&mut tx, &ctx, root, Provider, "North")
        .await
        .unwrap()
        .id;
    let south = huxley_orgs::create(&mut tx, &ctx, root, Provider, "South")
        .await
        .unwrap()
        .id;
    let acme = huxley_orgs::create(&mut tx, &ctx, north, Client, "Acme")
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let owner = staff_user(pools, "owner@example.com", "Owner").await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, owner)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let bob_id = staff_user(pools, "bob@example.com", "Bob Tech").await;
    grant(pools, bob_id, "technician", north).await;
    let south_admin = staff_user(pools, "south@example.com", "South Admin").await;
    grant(pools, south_admin, "admin", south).await;
    Setup {
        pools: pools.clone(),
        owner: huxley_testkit::sign_in(&app, "owner@example.com", PASSWORD).await,
        bob: huxley_testkit::sign_in(&app, "bob@example.com", PASSWORD).await,
        south_admin: huxley_testkit::sign_in(&app, "south@example.com", PASSWORD).await,
        app,
        outbox,
        bob_id,
        acme,
    }
}

async fn staff_user(pools: &TestPools, email: &str, name: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, email, name, PASSWORD)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    u.id
}

async fn grant(pools: &TestPools, user: Uuid, role: &str, org: Uuid) {
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) \
         SELECT $1, $2, id, $3 FROM roles WHERE key = $4",
    )
    .bind(Uuid::now_v7())
    .bind(user)
    .bind(org)
    .bind(role)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// A two-page PDF.
fn sample_pdf() -> Vec<u8> {
    let text = |t: &str| huxley_reports::pdf::Op::Text {
        x: 72.0,
        y: 72.0,
        font: huxley_pdf_fonts::Font::SANS,
        size: 14.0,
        color: huxley_reports::pdf::Rgb(0.0, 0.0, 0.0),
        text: t.into(),
    };
    huxley_reports::pdf::write(&huxley_reports::pdf::Document {
        title: "Agreement".into(),
        width: 595.0,
        height: 842.0,
        pages: vec![vec![text("Page one")], vec![text("Page two")]],
        images: Vec::new(),
    })
}

impl Setup {
    async fn raw(
        &self,
        cookie: Option<&str>,
        method: &str,
        uri: &str,
        body: Value,
    ) -> (StatusCode, bytes::Bytes) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("content-type", "application/json");
        if let Some(c) = cookie {
            req = req.header("cookie", c);
        }
        let req = req
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        // Let emails sent after the request land.
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        (status, bytes)
    }

    async fn call(
        &self,
        cookie: Option<&str>,
        method: &str,
        uri: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let (status, bytes) = self.raw(cookie, method, uri, body).await;
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ok(
        &self,
        cookie: Option<&str>,
        method: &str,
        uri: &str,
        body: Value,
        want: StatusCode,
    ) -> Value {
        let (status, v) = self.call(cookie, method, uri, body).await;
        assert_eq!(status, want, "{method} {uri}: {v}");
        v
    }

    async fn upload(&self, cookie: &str, org: Uuid, data: &[u8]) -> (StatusCode, Value) {
        let boundary = "huxleyboundary";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"orgId\"\r\n\r\n{org}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"Service Agreement.pdf\"\r\n\
             Content-Type: application/pdf\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let req = Request::post("/api/v1/sign/envelopes/upload")
            .header("x-requested-with", "huxley")
            .header("cookie", cookie)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// The signing token in the last email to `to`.
    fn token_for(&self, to: &str) -> String {
        let mail = self.outbox.lock().unwrap();
        let email = mail
            .iter()
            .rev()
            .find(|m| m.to == to)
            .unwrap_or_else(|| panic!("no email to {to}"));
        let at = email.text.find("/sign/hxd_").expect("a signing link") + "/sign/".len();
        email.text[at..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect()
    }

    fn sent_to(&self, to: &str) -> usize {
        self.outbox
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m.to == to)
            .count()
    }

    /// Opens, consents and signs as the holder of `token`.
    async fn sign(&self, token: &str) -> Value {
        let view = self
            .ok(
                None,
                "GET",
                &format!("/api/portal/v1/sign/{token}"),
                Value::Null,
                StatusCode::OK,
            )
            .await;
        assert_eq!(view["canSign"], true, "{view}");
        self.ok(
            None,
            "POST",
            &format!("/api/portal/v1/sign/{token}/consent"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let values: Vec<Value> = view["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["kind"] == "text")
            .map(|f| json!({ "fieldId": f["id"], "value": "Purchase order 42" }))
            .collect();
        self.ok(
            None,
            "POST",
            &format!("/api/portal/v1/sign/{token}/sign"),
            json!({ "values": values, "signature": PNG, "signatureKind": "drawn" }),
            StatusCode::OK,
        )
        .await
    }
}

/// A draft with Alice (outside, step 1) and Bob (staff, step 2).
async fn draft(s: &Setup) -> (String, Value) {
    let (status, env) = s.upload(&s.owner, s.acme, &sample_pdf()).await;
    assert_eq!(status, StatusCode::CREATED, "{env}");
    assert_eq!(env["status"], "draft");
    assert_eq!(env["pages"].as_array().unwrap().len(), 2);
    assert_eq!(env["title"], "Service Agreement");
    let id = env["id"].as_str().unwrap().to_owned();
    let env = s
        .ok(
            Some(&s.owner),
            "PUT",
            &format!("/api/v1/sign/envelopes/{id}/recipients"),
            json!([
                { "name": "Alice Client", "email": "alice@client.example", "step": 1 },
                { "userId": s.bob_id, "step": 2 },
            ]),
            StatusCode::OK,
        )
        .await;
    let alice = env["recipients"][0]["id"].clone();
    s.ok(
        Some(&s.owner),
        "PUT",
        &format!("/api/v1/sign/envelopes/{id}/fields"),
        json!([
            { "recipientId": alice, "kind": "signature", "page": 2, "x": 0.1, "y": 0.8, "width": 0.3, "height": 0.06 },
            { "recipientId": alice, "kind": "text", "page": 1, "x": 0.1, "y": 0.2, "width": 0.3, "height": 0.03, "label": "PO" },
            { "recipientId": alice, "kind": "date", "page": 2, "x": 0.5, "y": 0.8, "width": 0.2, "height": 0.03 },
        ]),
        StatusCode::OK,
    )
    .await;
    // Fields must sit on the page.
    let (status, _) = s
        .call(
            Some(&s.owner),
            "PUT",
            &format!("/api/v1/sign/envelopes/{id}/fields"),
            json!([{ "recipientId": alice, "kind": "signature", "page": 3, "x": 0.1, "y": 0.1, "width": 0.3, "height": 0.06 }]),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    (id, env)
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one envelope's whole life, step by step
async fn signed_in_order_sealed_and_verified() {
    let Some(db) = isolated("sign_flow").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let (id, _) = draft(&s).await;

    // Outside the sender's reach, it doesn't exist.
    s.ok(
        Some(&s.south_admin),
        "GET",
        &format!("/api/v1/sign/envelopes/{id}"),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    // Technicians can read but not send.
    s.ok(
        Some(&s.bob),
        "GET",
        &format!("/api/v1/sign/envelopes/{id}"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    s.ok(
        Some(&s.bob),
        "POST",
        &format!("/api/v1/sign/envelopes/{id}/send"),
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;

    let env = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/envelopes/{id}/send"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(env["status"], "sent");
    // Bob had no field: he gets a signature on the last page.
    let bob = env["recipients"][1]["id"].as_str().unwrap().to_owned();
    assert!(
        env["fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["recipientId"] == bob.as_str() && f["kind"] == "signature")
    );
    // Step 1 only.
    assert_eq!(s.sent_to("alice@client.example"), 1);
    assert_eq!(s.sent_to("bob@example.com"), 0);
    // Sent envelopes can't change.
    s.ok(
        Some(&s.owner),
        "PATCH",
        &format!("/api/v1/sign/envelopes/{id}"),
        json!({ "title": "Changed" }),
        StatusCode::CONFLICT,
    )
    .await;

    let alice = s.token_for("alice@client.example");
    s.ok(
        None,
        "GET",
        "/api/portal/v1/sign/hxd_nonsense",
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let (status, pdf) = s
        .raw(
            None,
            "GET",
            &format!("/api/portal/v1/sign/{alice}/document"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(pdf.starts_with(b"%PDF"));
    // Required fields first.
    let (status, _) = s
        .call(
            None,
            "POST",
            &format!("/api/portal/v1/sign/{alice}/sign"),
            json!({ "signature": PNG }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let done = s.sign(&alice).await;
    assert_eq!(done["completed"], false);
    // A signed link can't sign again.
    let view = s
        .ok(
            None,
            "GET",
            &format!("/api/portal/v1/sign/{alice}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(view["canSign"], false);

    // Bob's turn: from My Signatures.
    assert_eq!(s.sent_to("bob@example.com"), 1);
    let mine = s
        .ok(
            Some(&s.bob),
            "GET",
            "/api/v1/sign/mine",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(mine.as_array().unwrap().len(), 1, "{mine}");
    let open = s
        .ok(
            Some(&s.bob),
            "POST",
            &format!("/api/v1/sign/mine/{bob}/open"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    let url = open["url"].as_str().unwrap();
    assert!(
        url.starts_with("https://portal.example.com/sign/hxd_"),
        "{url}"
    );
    // Someone else's signature isn't theirs to open.
    s.ok(
        Some(&s.owner),
        "POST",
        &format!("/api/v1/sign/mine/{bob}/open"),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let done = s.sign(url.rsplit('/').next().unwrap()).await;
    assert_eq!(done["completed"], true);

    // Sealing runs in the background.
    let mut env = Value::Null;
    for _ in 0..100 {
        env = s
            .ok(
                Some(&s.owner),
                "GET",
                &format!("/api/v1/sign/envelopes/{id}"),
                Value::Null,
                StatusCode::OK,
            )
            .await;
        if !env["sealedAt"].is_null() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(env["status"], "completed");
    assert!(!env["sealedAt"].is_null(), "{env}");
    let (status, signed) = s
        .raw(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{id}/final"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let check = huxley_sign::seal::check(&signed).expect("a seal");
    assert!(check.valid);
    assert_eq!(
        huxley_sign::sha256_hex(&signed),
        env["finalSha256"].as_str().unwrap()
    );
    let (status, cert) = s
        .raw(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{id}/certificate"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(huxley_sign::seal::check(&cert).expect("a seal").valid);

    // Everyone gets the signed copy.
    for who in ["alice@client.example", "bob@example.com"] {
        let mail = s.outbox.lock().unwrap();
        assert!(
            mail.iter()
                .any(|m| m.to == who && m.subject.contains("Signed")),
            "{who}"
        );
    }

    let trail = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{id}/audit"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(trail["valid"], true);
    let kinds: Vec<&str> = trail["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    for k in [
        "created",
        "sent",
        "viewed",
        "consented",
        "signed",
        "completed",
        "sealed",
    ] {
        assert!(kinds.contains(&k), "{k} in {kinds:?}");
    }

    let found = s
        .ok(
            None,
            "POST",
            "/api/portal/v1/sign/verify",
            json!({ "sha256": huxley_sign::sha256_hex(&signed) }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(found["found"], true);
    assert_eq!(found["document"], "signed");
    assert_eq!(found["signers"].as_array().unwrap().len(), 2);
    let missing = s
        .ok(
            None,
            "POST",
            "/api/portal/v1/sign/verify",
            json!({ "sha256": "00".repeat(32) }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(missing["found"], false);

    // Alice can still download the signed copy.
    let (status, _) = s
        .raw(
            None,
            "GET",
            &format!("/api/portal/v1/sign/{alice}/final"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Save it as a template, and start another from it.
    let t = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/envelopes/{id}/save-template"),
            json!({ "name": "Service Agreement" }),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(t["roles"].as_array().unwrap().len(), 2, "{t}");
    let roles: Vec<Value> = t["roles"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, r)| json!({ "role": r["key"], "name": format!("Signer {i}"), "email": format!("s{i}@client.example") }))
        .collect();
    let next = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/templates/{}/use", t["id"].as_str().unwrap()),
            json!({ "orgId": s.acme, "roles": roles }),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(next["status"], "draft");
    assert_eq!(next["fields"].as_array().unwrap().len(), 4, "{next}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the ways an envelope stops
async fn declined_voided_and_deleted() {
    let Some(db) = isolated("sign_stop").await else {
        return;
    };
    let s = setup(&db.pools).await;

    let (id, _) = draft(&s).await;
    s.ok(
        Some(&s.owner),
        "POST",
        &format!("/api/v1/sign/envelopes/{id}/send"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let alice = s.token_for("alice@client.example");
    s.ok(
        None,
        "POST",
        &format!("/api/portal/v1/sign/{alice}/decline"),
        json!({ "reason": "Wrong price" }),
        StatusCode::NO_CONTENT,
    )
    .await;
    let env = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(env["status"], "declined");
    // The link stops working.
    s.ok(
        None,
        "GET",
        &format!("/api/portal/v1/sign/{alice}"),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    // A copy is a fresh draft.
    let copy = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/envelopes/{id}/copy"),
            Value::Null,
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(copy["status"], "draft");
    assert_eq!(copy["recipients"].as_array().unwrap().len(), 2);

    let (id, _) = draft(&s).await;
    s.ok(
        Some(&s.owner),
        "POST",
        &format!("/api/v1/sign/envelopes/{id}/send"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let before = s.sent_to("alice@client.example");
    // Reminders wait an hour after the last email.
    let r = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/envelopes/{id}/remind"),
            json!({}),
            StatusCode::OK,
        )
        .await;
    assert_eq!(r["reminded"], 0);
    let env = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/envelopes/{id}/void"),
            json!({ "reason": "Sent by mistake" }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(env["status"], "voided");
    assert_eq!(s.sent_to("alice@client.example"), before + 1);

    // Only drafts can be deleted.
    s.ok(
        Some(&s.owner),
        "DELETE",
        &format!("/api/v1/sign/envelopes/{id}"),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    let (status, draft) = s.upload(&s.owner, s.acme, &sample_pdf()).await;
    assert_eq!(status, StatusCode::CREATED);
    let did = draft["id"].as_str().unwrap();
    s.ok(
        Some(&s.owner),
        "DELETE",
        &format!("/api/v1/sign/envelopes/{did}"),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    s.ok(
        Some(&s.owner),
        "GET",
        &format!("/api/v1/sign/envelopes/{did}"),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;

    // Not a PDF.
    let (status, _) = s.upload(&s.owner, s.acme, b"hello").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Settings: the sealing certificate is made on first use.
    let settings = s
        .ok(
            Some(&s.owner),
            "GET",
            "/api/v1/sign/settings",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(settings["expiryDays"], 30);
    s.ok(
        Some(&s.bob),
        "GET",
        "/api/v1/sign/settings",
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let seal = s
        .ok(
            Some(&s.owner),
            "POST",
            "/api/v1/sign/settings/seal/generate",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(seal["source"], "generated");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // codes, then expiry
async fn codes_and_expiry() {
    let Some(db) = isolated("sign_code").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let (id, _) = draft(&s).await;
    s.ok(
        Some(&s.owner),
        "PATCH",
        &format!("/api/v1/sign/envelopes/{id}"),
        json!({ "requireCode": true }),
        StatusCode::OK,
    )
    .await;
    s.ok(
        Some(&s.owner),
        "POST",
        &format!("/api/v1/sign/envelopes/{id}/send"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let alice = s.token_for("alice@client.example");
    let view = s
        .ok(
            None,
            "GET",
            &format!("/api/portal/v1/sign/{alice}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(view["needsCode"], true);
    assert_eq!(view["canSign"], false);
    assert!(
        view["fields"].as_array().unwrap().is_empty(),
        "nothing shown before the code"
    );
    let (status, _) = s
        .raw(
            None,
            "GET",
            &format!("/api/portal/v1/sign/{alice}/document"),
            Value::Null,
        )
        .await;
    assert_ne!(status, StatusCode::OK);
    s.ok(
        None,
        "POST",
        &format!("/api/portal/v1/sign/{alice}/code"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let code: String = {
        let mail = s.outbox.lock().unwrap();
        let m = mail
            .iter()
            .rev()
            .find(|m| m.subject.starts_with("Your code"))
            .unwrap();
        m.subject.chars().filter(char::is_ascii_digit).collect()
    };
    assert_eq!(code.len(), 6);
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let (status, _) = s
        .call(
            None,
            "POST",
            &format!("/api/portal/v1/sign/{alice}/code/verify"),
            json!({ "code": wrong }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let view = s
        .ok(
            None,
            "POST",
            &format!("/api/portal/v1/sign/{alice}/code/verify"),
            json!({ "code": code }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(view["needsCode"], false);
    s.sign(&alice).await;
    let env = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(env["recipients"][0]["verifiedBy"], "email_code");

    // Past its expiry, the sweeper ends it.
    sqlx::query("UPDATE sign_envelopes SET expires_at = now() - interval '1 minute' WHERE id = $1")
        .bind(Uuid::parse_str(&id).unwrap())
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let (mailer, outbox) = huxley_email::Mailer::memory();
    let sweeper = huxley_sign::sweep::Sweeper {
        db: s.pools.app.clone(),
        storage: huxley_storage::Storage::memory(),
        crypto: Crypto::new(s.pools.app.clone(), huxley_crypto::testing::key_ring()),
        mailer,
        portal_url: Some("https://portal.example.com".into()),
    };
    huxley_sign::sweep::once(&sweeper).await.unwrap();
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    let env = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(env["status"], "expired");
    // Bob was waiting: he hears it stopped.
    assert!(
        outbox
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.to == "bob@example.com")
    );
    let trail = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{id}/audit"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(trail["valid"], true);
}

impl Setup {
    /// A contact at `org` with portal access, signed in to the portal.
    async fn portal_contact(&self, org: Uuid, first: &str) -> (String, String) {
        let email = format!("{}@{}.example", first.to_lowercase(), org.simple());
        let contact = self
            .ok(
                Some(&self.owner),
                "POST",
                &format!("/api/v1/orgs/{org}/contacts"),
                json!({ "firstName": first, "lastName": "Client", "email": email }),
                StatusCode::CREATED,
            )
            .await;
        let contact = contact["id"].as_str().unwrap().to_owned();
        let invited = self
            .ok(
                Some(&self.owner),
                "POST",
                &format!("/api/v1/contacts/{contact}/portal-access"),
                json!({ "role": "client_user" }),
                StatusCode::CREATED,
            )
            .await;
        let account: Uuid = invited["account"]["id"].as_str().unwrap().parse().unwrap();
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let secret = huxley_portal::signin::issue_link(&mut tx, account)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let cookie = huxley_testkit::portal_redeem(&self.app, &email, &secret).await;
        (cookie, contact)
    }

    /// A sent quote with a laptop line and an optional dock.
    async fn sent_quote(&self, org: Uuid, title: &str, contact: &str) -> Value {
        let q = self
            .ok(
                Some(&self.owner),
                "POST",
                "/api/v1/quotes",
                json!({ "orgId": org, "quote": { "title": title, "contactId": contact, "lines": [
                    { "name": "Laptop", "quantity": 2, "unitCost": "800", "unitPrice": "1000" },
                    { "name": "Dock", "optional": true, "unitCost": "120", "unitPrice": "200" }
                ] } }),
                StatusCode::CREATED,
            )
            .await;
        let id = q["id"].as_str().unwrap();
        self.ok(
            Some(&self.owner),
            "POST",
            &format!("/api/v1/quotes/{id}/send"),
            json!({ "version": q["version"] }),
            StatusCode::OK,
        )
        .await
    }
}

/// Settings → Signing asks clients to sign quotes to accept them: the
/// portal's Accept opens a quote PDF with a signature page, and signing it
/// accepts the quote with the options chosen. Staff can send a quote for
/// signature too; changing the quote drops its stale envelopes.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn quotes_are_accepted_by_signing_them() {
    let Some(db) = isolated("signing_quotes").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    for module in ["contracts", "sales"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let (ada, ada_contact) = s.portal_contact(s.acme, "Ada").await;
    let q = s.sent_quote(s.acme, "Laptops", &ada_contact).await;
    let id = q["id"].as_str().unwrap();
    let dock = q["lines"][1]["id"].clone();

    // Not required yet: the drawn signature is how it's accepted.
    let signing = s
        .ok(
            Some(&ada),
            "GET",
            &format!("/api/portal/v1/quotes/{id}/signing"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(signing["required"], false);
    let (status, _) = s
        .call(
            Some(&ada),
            "POST",
            &format!("/api/portal/v1/quotes/{id}/sign"),
            json!({ "revision": 1 }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    s.ok(
        Some(&s.owner),
        "PUT",
        "/api/v1/sign/settings",
        json!({ "expiryDays": 30, "requireCode": false, "quoteSignature": true }),
        StatusCode::OK,
    )
    .await;
    let signing = s
        .ok(
            Some(&ada),
            "GET",
            &format!("/api/portal/v1/quotes/{id}/signing"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(signing["required"], true);
    let (status, _) = s
        .call(
            Some(&ada),
            "POST",
            &format!("/api/portal/v1/quotes/{id}/answer"),
            json!({ "accept": true, "name": "Ada", "signature": PNG, "agree": true, "revision": 1 }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "accepting means signing now");

    // Opening it for signing twice with the same options: one envelope.
    let start = json!({ "revision": 1, "options": [dock] });
    let open = s
        .ok(
            Some(&ada),
            "POST",
            &format!("/api/portal/v1/quotes/{id}/sign"),
            start.clone(),
            StatusCode::OK,
        )
        .await;
    s.ok(
        Some(&ada),
        "POST",
        &format!("/api/portal/v1/quotes/{id}/sign"),
        start,
        StatusCode::OK,
    )
    .await;
    let list = s
        .ok(
            Some(&s.owner),
            "GET",
            "/api/v1/sign/envelopes?sourceKind=quote_acceptance",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    let envelopes = list.as_array().unwrap();
    assert_eq!(envelopes.len(), 1, "{list}");
    let env_id = envelopes[0]["id"].as_str().unwrap().to_owned();
    let env = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{env_id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(env["status"], "sent");
    assert_eq!(env["sourceKind"], "quote_acceptance");
    assert!(env["pages"].as_array().unwrap().len() >= 2);
    let kinds: Vec<&str> = env["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds.len(), 3, "{kinds:?}");
    for k in ["signature", "date", "name"] {
        assert!(kinds.contains(&k), "{kinds:?}");
    }

    // Signing accepts the quote, with the dock, and keeps the envelope.
    let token = open["token"].as_str().unwrap();
    let signed = s.sign(token).await;
    assert_eq!(signed["completed"], true);
    let quote = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/quotes/{id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(quote["status"], "accepted", "{quote}");
    assert_eq!(quote["totals"]["oneTime"], "2200");
    let sig = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/quotes/{id}/signature"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(sig["envelopeId"], env_id.as_str());
    assert_eq!(sig["hasImage"], true);

    // Staff send another quote for signature: a draft for its contact.
    let q2 = s.sent_quote(s.acme, "Printers", &ada_contact).await;
    let id2 = q2["id"].as_str().unwrap();
    let (status, _) = s
        .call(
            Some(&s.bob),
            "POST",
            &format!("/api/v1/sign/from-quote/{id2}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "technicians can't send");
    let draft = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/from-quote/{id2}"),
            Value::Null,
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(draft["status"], "draft");
    assert_eq!(draft["sourceKind"], "quote");
    assert_eq!(draft["recipients"][0]["contactId"], ada_contact.as_str());
    assert_eq!(draft["fields"].as_array().unwrap().len(), 3);
    let draft_id = draft["id"].as_str().unwrap();

    // Changing the quote (a new revision) drops the stale draft.
    let mut body =
        json!({ "version": q2["version"], "title": "Printers, two", "contactId": ada_contact });
    body["lines"] =
        json!([{ "name": "Printer", "quantity": 2, "unitCost": "100", "unitPrice": "150" }]);
    s.ok(
        Some(&s.owner),
        "PUT",
        &format!("/api/v1/quotes/{id2}"),
        body,
        StatusCode::OK,
    )
    .await;
    let (status, _) = s
        .call(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/sign/envelopes/{draft_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn agreements_are_sent_as_their_pdf() {
    let Some(db) = isolated("signing_agreements").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "contracts", true, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let a = s
        .ok(
            Some(&s.owner),
            "POST",
            "/api/v1/agreements",
            json!({ "orgId": s.acme, "agreement": {
                "name": "Managed services 2027", "kind": "managed", "status": "draft",
                "startsOn": "2027-01-01", "endsOn": "2027-12-31", "autoRenew": true,
                "monthlyMinutes": 600, "notes": "Thirty days' notice.",
                "rates": [{ "hourlyRate": "150" }],
            } }),
            StatusCode::CREATED,
        )
        .await;
    let id = a["id"].as_str().unwrap();
    let (status, _) = s
        .call(
            Some(&s.bob),
            "POST",
            &format!("/api/v1/sign/from-agreement/{id}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "technicians can't send");
    let draft = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/from-agreement/{id}"),
            Value::Null,
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(draft["status"], "draft");
    assert_eq!(draft["sourceKind"], "agreement");
    assert_eq!(draft["sourceId"], id);
    assert_eq!(draft["title"], "Managed services 2027");
    // Its page or more, and the signature page; signers are added after.
    assert!(draft["pages"].as_array().unwrap().len() >= 2);
    assert_eq!(draft["recipients"], json!([]));

    // Not without reading agreements there.
    let (status, _) = s
        .call(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/from-agreement/{}", Uuid::now_v7()),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

impl Setup {
    /// `envelope.finished` notifications, as (user, title).
    async fn finished_notices(&self) -> Vec<(Uuid, String)> {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let rows = sqlx::query_as(
            "SELECT user_id, title FROM notifications WHERE kind = 'envelope.finished' ORDER BY created_at",
        )
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        rows
    }

    /// Opens quote `id` for signing as the portal contact `cookie` and
    /// declines; the Signing pack's workflow tells whoever it tells.
    async fn open_and_decline(&self, cookie: &str, id: &str) {
        Box::pin(self.decline_quote(cookie, id)).await;
        let (envelope, org): (Uuid, Uuid) = sqlx::query_as(
            "SELECT id, org_id FROM sign_envelopes WHERE source_id = $1 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(id.parse::<Uuid>().unwrap())
        .fetch_one(&self.pools.owner)
        .await
        .unwrap();
        let (engine, _) = support::engine(&self.pools);
        assert!(
            support::on_latest_event(&engine, &self.pools.owner, org, FINISHED, envelope).await
        );
    }

    async fn decline_quote(&self, cookie: &str, id: &str) {
        let open = self
            .ok(
                Some(cookie),
                "POST",
                &format!("/api/portal/v1/quotes/{id}/sign"),
                json!({ "revision": 1 }),
                StatusCode::OK,
            )
            .await;
        let token = open["token"].as_str().unwrap();
        self.ok(
            None,
            "POST",
            &format!("/api/portal/v1/sign/{token}/consent"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let (status, body) = self
            .call(
                None,
                "POST",
                &format!("/api/portal/v1/sign/{token}/decline"),
                json!({ "reason": "Not this quarter" }),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
}

/// A client accepting a quote in the portal makes its envelope with no
/// sender: how it ends goes to the quote's owner, else the client's account
/// managers (here on the provider above it), else its administrators.
#[tokio::test]
async fn portal_acceptance_tells_the_quote_owner_or_account_team() {
    let Some(db) = isolated("signing_portal_senders").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    for module in ["contracts", "sales"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    s.ok(
        Some(&s.owner),
        "PUT",
        "/api/v1/sign/settings",
        json!({ "expiryDays": 30, "requireCode": false, "quoteSignature": true }),
        StatusCode::OK,
    )
    .await;
    let (ada, ada_contact) = s.portal_contact(s.acme, "Ada").await;
    let owner_id: Uuid = {
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        let id = sqlx::query_scalar("SELECT id FROM users WHERE email = 'owner@example.com'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    };

    // The quote's owner (whoever made it) hears it was declined.
    let q = s.sent_quote(s.acme, "Laptops", &ada_contact).await;
    Box::pin(s.open_and_decline(&ada, q["id"].as_str().unwrap())).await;
    let notices = s.finished_notices().await;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].0, owner_id);
    assert!(
        notices[0].1.starts_with("Declined: Quote Q-"),
        "{notices:?}"
    );

    // No owner: the account manager on North's team (above Acme).
    let north: Uuid = {
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        let north = sqlx::query_scalar("SELECT parent_id FROM organizations WHERE id = $1")
            .bind(s.acme)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        north
    };
    let q2 = s.sent_quote(s.acme, "Printers", &ada_contact).await;
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE sales_quotes SET owner_id = NULL WHERE id = $1")
        .bind(q2["id"].as_str().unwrap().parse::<Uuid>().unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO crm_account_team (id, org_id, user_id, role_id) \
         SELECT $1, $2, $3, id FROM crm_team_roles WHERE name = 'Account Manager'",
    )
    .bind(Uuid::now_v7())
    .bind(north)
    .bind(s.bob_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Box::pin(s.open_and_decline(&ada, q2["id"].as_str().unwrap())).await;
    let notices = s.finished_notices().await;
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert_eq!(notices[1].0, s.bob_id);

    // No account manager either: North's administrators.
    let north_admin = staff_user(&s.pools, "north@example.com", "North Admin").await;
    grant(&s.pools, north_admin, "admin", north).await;
    let q3 = s.sent_quote(s.acme, "Docks", &ada_contact).await;
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE sales_quotes SET owner_id = NULL WHERE id = $1")
        .bind(q3["id"].as_str().unwrap().parse::<Uuid>().unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM crm_account_team")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Box::pin(s.open_and_decline(&ada, q3["id"].as_str().unwrap())).await;
    let notices = s.finished_notices().await;
    let last: Vec<Uuid> = notices[2..].iter().map(|n| n.0).collect();
    assert_eq!(last, vec![north_admin], "{notices:?}");
}

/// A published policy is sent for signature to a client contact and a
/// member of staff; signing it records both attestations, by signature,
/// linked to the envelope. Its PDF downloads on its own too.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one policy, start to finish
async fn policies_signed_record_attestations() {
    let Some(db) = isolated("signing_policies").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "grc", true, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_ada, ada_contact) = s.portal_contact(s.acme, "Ada").await;
    let policy = s
        .ok(
            Some(&s.owner),
            "POST",
            "/api/v1/grc/policies",
            json!({ "orgId": s.acme, "title": "Acceptable use", "template": "acceptable-use" }),
            StatusCode::CREATED,
        )
        .await;
    let id = policy["id"].as_str().unwrap().to_owned();
    let who = json!({ "contactIds": [ada_contact], "userIds": [s.bob_id] });

    // Only a published version is signed.
    let (status, _) = s
        .call(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/from-policy/{id}"),
            who.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    for step in ["approve", "publish"] {
        s.ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/grc/policies/{id}/{step}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    }
    let (status, pdf) = s
        .raw(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/grc/policies/{id}/pdf"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(pdf.starts_with(b"%PDF-"));
    let (status, _) = s
        .call(
            Some(&s.bob),
            "POST",
            &format!("/api/v1/sign/from-policy/{id}"),
            who.clone(),
        )
        .await;
    assert!(
        status == StatusCode::NOT_FOUND || status == StatusCode::FORBIDDEN,
        "technicians can't send: {status}"
    );

    let draft = s
        .ok(
            Some(&s.owner),
            "POST",
            &format!("/api/v1/sign/from-policy/{id}"),
            who,
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(draft["status"], "draft");
    assert_eq!(draft["sourceKind"], "policy");
    assert_eq!(draft["sourceRevision"], 1);
    assert_eq!(draft["title"], "Acceptable use (version 1)");
    assert_eq!(draft["recipients"].as_array().unwrap().len(), 2);
    assert_eq!(draft["fields"].as_array().unwrap().len(), 6, "a block each");
    let env_id = draft["id"].as_str().unwrap().to_owned();
    s.ok(
        Some(&s.owner),
        "POST",
        &format!("/api/v1/sign/envelopes/{env_id}/send"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let ada_email = format!("ada@{}.example", s.acme.simple());
    let signed = s.sign(&s.token_for(&ada_email)).await;
    assert_eq!(signed["completed"], false);
    let signed = s.sign(&s.token_for("bob@example.com")).await;
    assert_eq!(signed["completed"], true);

    let attestations = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/grc/policies/{id}/attestations"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    let list = attestations.as_array().unwrap();
    assert_eq!(list.len(), 2, "{attestations}");
    for a in list {
        assert!(a["attestedAt"].is_string(), "{a}");
        assert_eq!(a["attestedVia"], "signature");
        assert_eq!(a["envelopeId"], env_id.as_str());
    }
    assert!(list.iter().any(|a| a["contactId"] == ada_contact.as_str()));
    assert!(
        list.iter()
            .any(|a| a["userId"] == s.bob_id.to_string().as_str())
    );
    let p = s
        .ok(
            Some(&s.owner),
            "GET",
            &format!("/api/v1/grc/policies/{id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(p["attestationsDone"], 2);
}
