//! Settings → Marketing → Sender (sc-337) over HTTP, against a real
//! PostgreSQL: marketing email's own mailer account, the sending-domain
//! DNS check, and public form links that are also sign-ups.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::{Email, Mailer};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "marketing sender passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    owner: String,
    /// What the system mailer sent.
    sent: Arc<Mutex<Vec<Email>>>,
    /// What the marketing mailer's own account sent.
    marketing_sent: Arc<Mutex<Vec<Email>>>,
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

/// The API with a system mailer and a marketing mailer whose own account
/// is a memory one (as if set up), and fixed DNS answers.
async fn setup(pools: TestPools) -> Setup {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, sent) = Mailer::memory();
    let (own, own_live) = Mailer::live();
    let (marketing, marketing_sent) = Mailer::memory();
    own_live.set(marketing);
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto())
        .with_mailer(mailer.clone())
        .with_marketing_mailer(own.or(mailer), own_live);
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let mut state = AppState::new(pools.app.clone(), auth, crypto(), config);
    let fixed = huxley_marketing::dns::Dns::Fixed(Arc::new(HashMap::from([
        (
            "mail.example".to_owned(),
            vec![
                "google-site-verification=abc".to_owned(),
                "v=spf1 include:spf.provider.example ~all".to_owned(),
            ],
        ),
        (
            "spf.provider.example".to_owned(),
            vec!["v=spf1 ip4:192.0.2.0/24 include:more.provider.example -all".to_owned()],
        ),
        (
            "more.provider.example".to_owned(),
            vec!["v=spf1 ip6:2001:db8::/32 -all".to_owned()],
        ),
        (
            "s1._domainkey.mail.example".to_owned(),
            vec![format!(
                "v=DKIM1; k=rsa; p={}",
                include_str!("../../huxley-marketing/testdata/dkim/rsa1536.b64").trim()
            )],
        ),
    ])));
    state.dns_check = Arc::new(huxley_api::marketing_sender_routes::DnsCheck::new(
        pools.app.clone(),
        fixed,
    ));
    let app = router(state);
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "marketing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Sender MSP").await;
    let (_, owner_email) = user(&pools, None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    Setup {
        pools,
        app,
        provider,
        owner,
        sent,
        marketing_sent,
    }
}

async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("mks").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Sender User", PASSWORD)
        .await
        .unwrap();
    match role_at {
        None => huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap(),
        Some((role, org)) => {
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
        }
    }
    tx.commit().await.unwrap();
    (u.id, email)
}

impl Setup {
    async fn call(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", cookie);
        let req = match body {
            Some(b) => req
                .header("content-type", "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ok(&self, method: &str, uri: &str, body: Option<Value>) -> Value {
        let (status, v) = self.call(&self.owner, method, uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {v}");
        v
    }

    async fn settings(&self, change: Value) -> (StatusCode, Value) {
        let mut current = self.ok("GET", "/api/v1/marketing/settings", None).await;
        for (k, v) in change.as_object().unwrap() {
            current[k] = v.clone();
        }
        let body = json!({
            "consentMode": current["consentMode"], "sendRate": current["sendRate"],
            "trackOpens": current["trackOpens"], "trackClicks": current["trackClicks"],
            "footer": current["footer"], "fromName": current["fromName"],
            "fromAddress": current["fromAddress"], "replyTo": current["replyTo"],
            "senderDomains": current["senderDomains"], "bounceMailboxId": current["bounceMailboxId"],
            "version": current["version"],
        });
        self.call(&self.owner, "PUT", "/api/v1/marketing/settings", Some(body))
            .await
    }
}

/// The marketing mailer and the sender are instance settings, so this
/// runs in a database of its own.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn the_marketing_mailer_and_the_dns_check() {
    let Some(db) = isolated("mkt_mailer").await else {
        return;
    };
    let s = setup(db.pools.clone()).await;
    let (_, tech_email) = user(&s.pools, Some(("technician", s.provider))).await;
    let tech = huxley_testkit::sign_in(&s.app, &tech_email, PASSWORD).await;

    // Not set up: marketing email goes through the system mailer.
    let got = s.ok("GET", "/api/v1/marketing/mailer", None).await;
    assert_eq!(got["configured"], false, "{got}");
    assert_eq!(got["enabled"], true, "{got}");
    // Only for people who set up marketing.
    let (status, _) = s.call(&tech, "GET", "/api/v1/marketing/mailer", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // An SMTP account of its own, with its password sealed.
    let smtp = json!({
        "transport": "smtp", "from": "Acme News <news@mail.example>",
        "smtp": { "host": "127.0.0.1", "port": 1, "security": "none", "username": "news" },
    });
    let mut with_secret = smtp.clone();
    with_secret["secret"] = json!("smtp-secret-pw");
    let (status, _) = s
        .call(
            &tech,
            "PUT",
            "/api/v1/marketing/mailer",
            Some(with_secret.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let saved = s
        .ok("PUT", "/api/v1/marketing/mailer", Some(with_secret))
        .await;
    assert_eq!(saved["configured"], true, "{saved}");
    assert_eq!(saved["hasSecret"], true, "{saved}");
    assert_eq!(saved["smtp"]["host"], "127.0.0.1");
    assert!(!saved.to_string().contains("smtp-secret-pw"));
    let (sealed, transport): (Vec<u8>, String) =
        sqlx::query_as("SELECT secret_sealed, transport FROM marketing_mailer")
            .fetch_one(&s.pools.owner)
            .await
            .unwrap();
    assert_eq!(transport, "smtp");
    assert!(
        !String::from_utf8_lossy(&sealed).contains("smtp-secret-pw"),
        "sealed"
    );
    // The system mailer is as it was.
    let system: i64 = sqlx::query_scalar("SELECT count(*) FROM system_email")
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    assert_eq!(system, 0);
    // Saving again without a secret keeps it.
    let kept = s
        .ok("PUT", "/api/v1/marketing/mailer", Some(smtp.clone()))
        .await;
    assert_eq!(kept["hasSecret"], true, "{kept}");

    // A test send tries the server: nothing listens there.
    let mut test = smtp.clone();
    test["to"] = json!("someone@example.com");
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/marketing/mailer/test",
            Some(test),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{problem}");

    // Its From's domain may be the marketing sender's, like the system
    // mailer's.
    let (status, body) = s
        .settings(json!({ "fromName": "Acme News", "fromAddress": "hello@mail.example" }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The DNS check: the From's domain by default.
    let check = s
        .ok(
            "POST",
            "/api/v1/marketing/settings/dns-check",
            Some(json!({})),
        )
        .await;
    assert_eq!(check["domain"], "mail.example", "{check}");
    assert_eq!(check["spf"]["status"], "ok", "{check}");
    assert_eq!(
        check["spf"]["found"],
        json!(["v=spf1 include:spf.provider.example ~all"])
    );
    // The include chain is followed and counted (sc-376).
    assert_eq!(check["spf"]["lookups"], 2, "{check}");
    assert_eq!(
        check["spf"]["followed"][1], "more.provider.example: v=spf1 ip6:2001:db8::/32 -all",
        "{check}"
    );
    assert!(check["dkim"].is_null(), "{check}");
    assert_eq!(check["dmarc"]["status"], "missing", "{check}");
    assert_eq!(check["dmarc"]["name"], "_dmarc.mail.example");
    assert!(
        check["dmarc"]["advice"]
            .as_str()
            .unwrap()
            .contains("v=DMARC1"),
        "{check}"
    );
    let check = s
        .ok(
            "POST",
            "/api/v1/marketing/settings/dns-check",
            Some(json!({ "dkimSelector": "S1" })),
        )
        .await;
    // A 1536-bit key: a warning (sc-376).
    assert_eq!(check["dkim"]["status"], "warning", "{check}");
    assert_eq!(check["dkim"]["keyBits"], 1536, "{check}");
    assert_eq!(check["dkim"]["keyType"], "rsa", "{check}");
    assert_eq!(check["dkim"]["name"], "s1._domainkey.mail.example");
    // Only TXT records of a domain Huxley sends or receives for, with a
    // plain selector.
    for body in [
        json!({ "domain": "internal.corp.example" }),
        json!({ "domain": "169.254.169.254" }),
        json!({ "dkimSelector": "x/../y" }),
        json!({ "dkimSelector": "a b" }),
    ] {
        let (status, problem) = s
            .call(
                &s.owner,
                "POST",
                "/api/v1/marketing/settings/dns-check",
                Some(body.clone()),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {problem}"
        );
    }
    let (status, _) = s
        .call(
            &tech,
            "POST",
            "/api/v1/marketing/settings/dns-check",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Ten a minute each.
    let mut limited = false;
    for _ in 0..12 {
        let (status, _) = s
            .call(
                &s.owner,
                "POST",
                "/api/v1/marketing/settings/dns-check",
                Some(json!({})),
            )
            .await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            limited = true;
            break;
        }
        assert_eq!(status, StatusCode::OK);
    }
    assert!(limited, "rate limited");

    // Removed: back to the system mailer.
    let (status, _) = s
        .call(&s.owner, "DELETE", "/api/v1/marketing/mailer", None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = s
        .call(&s.owner, "DELETE", "/api/v1/marketing/mailer", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let got = s.ok("GET", "/api/v1/marketing/mailer", None).await;
    assert_eq!(got["configured"], false, "{got}");
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE action LIKE 'marketing.mailer_%' ORDER BY id",
    )
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        audit,
        [
            "marketing.mailer_updated",
            "marketing.mailer_updated",
            "marketing.mailer_removed"
        ]
    );
}

/// The confirmation link in a sent email.
fn confirm_path(email: &Email) -> String {
    let marker = "/hooks/marketing/confirm/";
    let at = email.text.find(marker).expect("a confirmation link");
    email.text[at..]
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

async fn public(s: &Setup, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    s.call("", method, uri, body).await
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_form_link_can_also_sign_people_up() {
    let Some(pools) = pools().await else { return };
    let s = setup(pools).await;
    let tag = unique("l").replace(' ', "");

    let signup = s
        .ok(
            "POST",
            "/api/v1/marketing/forms",
            Some(json!({ "orgId": s.provider, "form": {
                "name": unique("Event sign-up"), "title": "Our Events",
                "consentText": "Email me about events.", "thanks": "Thanks." } })),
        )
        .await;
    let signup_id = signup["id"].as_str().unwrap().to_owned();
    let key = format!("register-{}", &Uuid::now_v7().simple().to_string()[20..]);
    let form = s
        .ok(
            "POST",
            "/api/v1/forms",
            Some(json!({ "orgId": s.provider, "publish": true, "form": {
                "key": key, "name": "Register",
                "schema": { "type": "object", "required": ["email"], "properties": {
                    "email": { "type": "string" }, "first": { "type": "string" },
                    "seats": { "type": "integer" } } } } })),
        )
        .await;
    let form_id = form["id"].as_str().unwrap().to_owned();
    let links = format!("/api/v1/forms/{form_id}/links");

    // The fields must be the form's own text fields; the form must be a
    // sign-up form.
    for (fields, form) in [
        (json!({ "email": "seats" }), signup_id.clone()),
        (json!({ "email": "nope" }), signup_id.clone()),
        (json!({ "email": "email" }), Uuid::now_v7().to_string()),
    ] {
        let (status, problem) = s
            .call(
                &s.owner,
                "POST",
                &links,
                Some(json!({ "name": "Website", "signup": { "formId": form, "fields": fields } })),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    }
    let created = s
        .ok(
            "POST",
            &links,
            Some(json!({ "name": "Website", "signup": { "formId": signup_id,
                "fields": { "email": "email", "firstName": "first" } } })),
        )
        .await;
    assert_eq!(created["link"]["signupFormId"], signup_id.as_str());
    let token = created["token"].as_str().unwrap().to_owned();
    let listed = s.ok("GET", &links, None).await;
    assert_eq!(listed[0]["signupFields"]["email"], "email", "{listed}");

    // The page offers the sign-up with its consent text.
    let page = format!("/public/forms/{token}");
    let (status, shown) = public(&s, "GET", &page, None).await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert_eq!(shown["signup"]["consentText"], "Email me about events.");
    assert_eq!(shown["signup"]["emailField"], "email");

    let signups = async |s: &Setup| -> Value {
        let uri = format!("/api/v1/marketing/forms/{signup_id}/signups");
        s.call(&s.owner, "GET", &uri, None).await.1
    };
    let submissions = async |s: &Setup| -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM form_submissions WHERE form_id = $1")
            .bind(Uuid::parse_str(&form_id).unwrap())
            .fetch_one(&s.pools.owner)
            .await
            .unwrap()
    };

    // Not ticked: only the answers.
    let email = format!("pat.{tag}@example.com");
    let (status, received) = public(
        &s,
        "POST",
        &page,
        Some(json!({ "answers": { "email": email, "first": "Pat" } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{received}");
    assert_eq!(received, json!({ "received": true }));
    assert_eq!(signups(&s).await, json!([]));
    assert_eq!(submissions(&s).await, 1);

    // Ticked with an address that isn't one: neither is kept.
    let (status, problem) = public(
        &s,
        "POST",
        &page,
        Some(json!({ "answers": { "email": "not an address" }, "consent": true })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(problem.to_string().contains("answers/email"), "{problem}");
    assert_eq!(submissions(&s).await, 1);

    // Ticked: a sign-up waiting for its confirmation (double opt-in),
    // emailed through the marketing mailer.
    let (status, received) = public(
        &s,
        "POST",
        &page,
        Some(json!({ "answers": { "email": email.to_uppercase(), "first": "Pat" }, "consent": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{received}");
    assert_eq!(received, json!({ "received": true, "confirmEmail": true }));
    assert_eq!(submissions(&s).await, 2);
    let list = signups(&s).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list[0]["status"], "pending");
    assert_eq!(list[0]["email"], email.as_str());
    assert_eq!(list[0]["firstName"], "Pat");
    assert_eq!(list[0]["consentText"], "Email me about events.");
    let mut mail = None;
    for _ in 0..100 {
        mail = s
            .marketing_sent
            .lock()
            .unwrap()
            .iter()
            .find(|m| m.to == email)
            .cloned();
        if mail.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let mail = mail.expect("a confirmation email through the marketing mailer");
    assert!(
        !s.sent.lock().unwrap().iter().any(|m| m.to == email),
        "not through the system mailer"
    );
    let link = confirm_path(&mail);
    let req = Request::post(&link[link.find("/hooks/").unwrap()..])
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::empty())
        .unwrap();
    let res = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let list = signups(&s).await;
    assert_eq!(list[0]["status"], "confirmed", "{list}");
    assert_eq!(list[0]["contactIds"].as_array().unwrap().len(), 1, "{list}");

    // A link without a sign-up offers none, and a ticked box does nothing.
    let plain = s.ok("POST", &links, Some(json!({ "name": "Staff" }))).await;
    let page = format!("/public/forms/{}", plain["token"].as_str().unwrap());
    let (_, shown) = public(&s, "GET", &page, None).await;
    assert!(shown.get("signup").is_none(), "{shown}");
    let (status, received) = public(
        &s,
        "POST",
        &page,
        Some(json!({ "answers": { "email": format!("sam.{tag}@example.com") }, "consent": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(received, json!({ "received": true }));
    assert_eq!(signups(&s).await.as_array().unwrap().len(), 1);
}
