//! Campaign email (ADR-146) over HTTP, against a real PostgreSQL: drafts,
//! previews and test sends, scheduling, who it goes to and why some are
//! skipped, the sending worker, the unsubscribe page and one-click
//! unsubscribe, and open and click counts.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::{Email, Mailer};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "marketing email passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    acme: Uuid,
    owner: String,
    owner_email: String,
    /// What the API sent (test sends).
    sent: Arc<Mutex<Vec<Email>>>,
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
    let (mailer, sent) = Mailer::memory();
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto())
        .with_mailer(mailer);
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "marketing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Mail MSP").await;
    let acme = org(&pools, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let (_, owner_email) = user(&pools, None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    Some(Setup {
        pools,
        app,
        provider,
        acme,
        owner,
        owner_email,
        sent,
    })
}

async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("mkm").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Mail User", PASSWORD)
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

/// A response: status, content type and body.
struct Answer {
    status: StatusCode,
    kind: String,
    location: String,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

impl Setup {
    async fn raw(&self, req: Request<Body>) -> Answer {
        let res = self.app.clone().oneshot(req).await.unwrap();
        let header = |name: http::HeaderName| {
            res.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        };
        let (kind, location) = (
            header(http::header::CONTENT_TYPE),
            header(http::header::LOCATION),
        );
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Answer {
            status,
            kind,
            location,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    async fn call(&self, cookie: &str, method: &str, uri: &str, body: Option<Value>) -> Answer {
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
        self.raw(req).await
    }

    async fn ok(&self, method: &str, uri: &str, body: Option<Value>) -> Value {
        let a = self.call(&self.owner, method, uri, body).await;
        assert!(
            a.status.is_success(),
            "{method} {uri}: {} {}",
            a.status,
            a.body
        );
        a.json()
    }

    /// What someone with no session sees at `uri` (a hook).
    async fn hook(&self, method: &str, uri: &str, form: Option<&str>) -> Answer {
        let req = Request::builder().method(method).uri(uri);
        let req = match form {
            Some(f) => req
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(f.to_owned())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        self.raw(req).await
    }

    async fn contact(&self, first: &str, email: Option<&str>) -> Uuid {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let input: huxley_crm::contacts::ContactInput = serde_json::from_value(
            json!({ "firstName": first, "lastName": "Reader", "email": email }),
        )
        .unwrap();
        let c = huxley_crm::contacts::create(&mut tx, &ctx, self.acme, &input)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        c.id
    }

    /// A campaign with these contacts in it.
    async fn campaign(&self, contacts: &[Uuid]) -> String {
        let c = self
            .ok(
                "POST",
                "/api/v1/marketing/campaigns",
                Some(json!({ "orgId": self.provider, "campaign": {
                    "name": unique("Newsletter"), "kind": "email" } })),
            )
            .await;
        let id = c["id"].as_str().unwrap().to_owned();
        self.ok(
            "POST",
            &format!("/api/v1/marketing/campaigns/{id}/members"),
            Some(json!({ "contactIds": contacts })),
        )
        .await;
        id
    }

    async fn draft(&self, campaign: &str, body: &str) -> Value {
        self.ok(
            "POST",
            &format!("/api/v1/marketing/campaigns/{campaign}/emails"),
            Some(json!({ "subject": "News for {{company.name}}", "body": body })),
        )
        .await
    }

    /// Runs the worker until nothing of `email` is pending; what it sent.
    async fn deliver(&self, email: &str) -> Vec<Email> {
        let (mailer, outbox) = Mailer::memory();
        let id = Uuid::parse_str(email).unwrap();
        huxley_marketing::email::start_due(&self.pools.app)
            .await
            .unwrap();
        for _ in 0..50 {
            // Only this email's sends: other tests share the database.
            huxley_marketing::email::send_batch_of(
                &self.pools.app,
                &mailer,
                huxley_testkit::ORIGIN,
                60,
                Some(id),
            )
            .await
            .unwrap();
            let e = self
                .ok("GET", &format!("/api/v1/marketing/emails/{email}"), None)
                .await;
            if e["pending"] == 0 {
                break;
            }
        }
        huxley_marketing::email::finish(&self.pools.app)
            .await
            .unwrap();
        outbox.lock().unwrap().clone()
    }
}

/// The recipient's token, from the unsubscribe link in their email.
fn token(email: &Email) -> String {
    let marker = "/hooks/marketing/unsubscribe/";
    let at = email.text.find(marker).expect("an unsubscribe link") + marker.len();
    email.text[at..]
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn a_draft_is_changed_previewed_and_tested() {
    let Some(s) = setup().await else { return };
    let tag = unique("x").replace(' ', "");
    let ada = s
        .contact(
            "Ada [Lovelace](https://evil.example)",
            Some(&format!("ada.{tag}@acme.example")),
        )
        .await;
    let bob = s
        .contact("Bob", Some(&format!("bob.{tag}@acme.example")))
        .await;
    let cy = s.contact("Cy", None).await;
    let dee = s
        .contact("Dee", Some(&format!("dee.{tag}@acme.example")))
        .await;
    let campaign = s.campaign(&[ada, bob, cy, dee]).await;

    let e = s
        .draft(
            &campaign,
            "Hi {{contact.firstName}},\n\nSee [the agenda](https://example.com/agenda).",
        )
        .await;
    assert_eq!(e["status"], "draft");
    let id = e["id"].as_str().unwrap().to_owned();

    // A draft changes; the preview fills in the first member, escaped.
    s.ok(
            "PUT",
            &format!("/api/v1/marketing/emails/{id}"),
            Some(json!({ "subject": "News for {{company.name}}",
                "body": "Hello {{contact.firstName}},\n\nSee [the agenda](https://example.com/agenda).",
                "version": e["version"] })),
        )
        .await;
    let preview = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/emails/{id}/preview"),
            None,
        )
        .await;
    let html = preview["html"].as_str().unwrap();
    assert!(html.contains("Hello Ada"), "{html}");
    assert!(
        !html.contains("evil.example\""),
        "merge fields can't add links: {html}"
    );
    assert!(html.contains("https://example.com/agenda"));

    // A test goes to the sender, marked.
    let sent = s
        .ok(
            "POST",
            &format!("/api/v1/marketing/emails/{id}/test"),
            Some(json!({})),
        )
        .await;
    assert_eq!(sent["to"], s.owner_email);
    let test = s.sent.lock().unwrap().last().cloned().unwrap();
    assert!(
        test.subject.starts_with("[Test] News for Acme"),
        "{}",
        test.subject
    );
    assert!(test.text.contains("/hooks/marketing/unsubscribe/"));
}

#[tokio::test]
async fn an_email_goes_only_to_those_it_may_go_to() {
    let Some(s) = setup().await else { return };
    let tag = unique("y").replace(' ', "");
    let ada = s
        .contact("Ada", Some(&format!("ada.{tag}@acme.example")))
        .await;
    let bob = s
        .contact("Bob", Some(&format!("bob.{tag}@acme.example")))
        .await;
    let cy = s.contact("Cy", None).await;
    let dee = s
        .contact("Dee", Some(&format!("dee.{tag}@acme.example")))
        .await;
    let campaign = s.campaign(&[ada, bob, cy, dee]).await;
    let e = s.draft(&campaign, "Hello {{contact.firstName}}.").await;
    let id = e["id"].as_str().unwrap().to_owned();

    // Dee opted out; Bob's address unsubscribed elsewhere.
    s.ok(
        "PUT",
        &format!("/api/v1/contacts/{dee}/marketing/consent"),
        Some(json!({ "status": "opted_out", "source": "manual" })),
    )
    .await;
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_marketing::consent::suppress(
        &mut tx,
        &RequestContext::system(Via::System),
        &format!("bob.{tag}@acme.example"),
        huxley_marketing::consent::SuppressionReason::Unsubscribed,
        huxley_marketing::consent::ConsentSource::Api,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Sent now: only Ada gets it.
    let e = s
        .ok(
            "POST",
            &format!("/api/v1/marketing/emails/{id}/schedule"),
            Some(json!({})),
        )
        .await;
    assert_eq!(e["status"], "scheduled");
    let out = s.deliver(&id).await;
    let mine: Vec<&Email> = out.iter().filter(|m| m.to.contains(&tag)).collect();
    assert_eq!(mine.len(), 1, "{mine:?}");
    assert_eq!(mine[0].to, format!("ada.{tag}@acme.example"));
    assert!(mine[0].subject.starts_with("News for Acme"));
    assert!(mine[0].list_unsubscribe.as_ref().unwrap().one_click);

    let e = s
        .ok("GET", &format!("/api/v1/marketing/emails/{id}"), None)
        .await;
    assert_eq!(e["status"], "sent", "{e}");
    assert_eq!(
        (e["sent"].as_i64(), e["skipped"].as_i64()),
        (Some(1), Some(3))
    );
    let recipients = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/emails/{id}/recipients"),
            None,
        )
        .await;
    let why = |c: Uuid| {
        recipients
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["contactId"] == c.to_string())
            .map(|r| (r["status"].clone(), r["skipReason"].clone()))
            .unwrap()
    };
    assert_eq!(why(ada), (json!("sent"), Value::Null));
    assert_eq!(why(bob).1, "suppressed");
    assert_eq!(why(cy).1, "no_address");
    assert_eq!(why(dee).1, "opted_out");

    // Ada's membership says sent.
    let members = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/campaigns/{campaign}/members?status=sent"),
            None,
        )
        .await;
    assert_eq!(members.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn the_unsubscribe_link_asks_first_and_holds_for_the_address() {
    let Some(s) = setup().await else { return };
    let tag = unique("u").replace(' ', "");
    let address = format!("eve.{tag}@acme.example");
    let eve = s.contact("Eve", Some(&address)).await;
    let campaign = s.campaign(&[eve]).await;
    let e = s.draft(&campaign, "Hello {{contact.firstName}}.").await;
    let id = e["id"].as_str().unwrap().to_owned();
    s.ok(
        "POST",
        &format!("/api/v1/marketing/emails/{id}/schedule"),
        Some(json!({})),
    )
    .await;
    let out = s.deliver(&id).await;
    let mail = out.iter().find(|m| m.to == address).unwrap();
    let t = token(mail);
    let page = format!("/hooks/marketing/unsubscribe/{t}");

    // Opening the link changes nothing.
    let a = s.hook("GET", &page, None).await;
    assert_eq!(a.status, StatusCode::OK);
    assert!(a.kind.starts_with("text/html"));
    assert!(a.body.contains("Unsubscribe"), "{}", a.body);
    assert!(!a.body.contains(&address), "the address is masked");
    let consent = s
        .ok("GET", &format!("/api/v1/contacts/{eve}/marketing"), None)
        .await;
    assert!(consent["consent"]["suppressed"].is_null(), "{consent}");

    // The button unsubscribes them.
    let a = s.hook("POST", &page, Some("action=unsubscribe")).await;
    assert!(a.body.contains("Unsubscribed</h1>"), "{}", a.body);
    let consent = s
        .ok("GET", &format!("/api/v1/contacts/{eve}/marketing"), None)
        .await;
    assert_eq!(consent["consent"]["status"], "opted_out");
    assert_eq!(consent["consent"]["source"], "email_link");
    assert_eq!(consent["consent"]["suppressed"], "unsubscribed");
    assert_eq!(consent["campaigns"][0]["status"], "unsubscribed");

    // Staff can't undo it; they can, from the page.
    let a = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/contacts/{eve}/marketing/consent"),
            Some(json!({ "status": "opted_in", "source": "manual" })),
        )
        .await;
    assert_eq!(a.status, StatusCode::CONFLICT, "{}", a.body);
    let a = s.hook("POST", &page, Some("action=resubscribe")).await;
    assert!(a.body.contains("re Subscribed</h1>"), "{}", a.body);
    let consent = s
        .ok("GET", &format!("/api/v1/contacts/{eve}/marketing"), None)
        .await;
    assert_eq!(consent["consent"]["status"], "opted_in");
    assert!(consent["consent"]["suppressed"].is_null());

    // A mail app's one-click post (RFC 8058).
    let a = s
        .hook("POST", &page, Some("List-Unsubscribe=One-Click"))
        .await;
    assert_eq!(a.status, StatusCode::OK);
    assert_eq!(a.body, "You're unsubscribed.\n");
    let consent = s
        .ok("GET", &format!("/api/v1/contacts/{eve}/marketing"), None)
        .await;
    assert_eq!(consent["consent"]["source"], "one_click");

    // Made-up tokens find nothing.
    let a = s
        .hook(
            "GET",
            &format!("/hooks/marketing/unsubscribe/hxm_{}", "a".repeat(43)),
            None,
        )
        .await;
    assert_eq!(a.status, StatusCode::NOT_FOUND);
    let a = s
        .hook(
            "POST",
            "/hooks/marketing/unsubscribe/nonsense",
            Some("action=unsubscribe"),
        )
        .await;
    assert_eq!(a.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn opens_and_clicks_count_only_when_tracking_is_on() {
    let Some(s) = setup().await else { return };
    let tag = unique("t").replace(' ', "");
    let address = format!("fay.{tag}@acme.example");
    let fay = s.contact("Fay", Some(&address)).await;
    let campaign = s.campaign(&[fay]).await;
    let e = s
        .draft(
            &campaign,
            "Read [the report](https://example.com/r?a=1&b=2).",
        )
        .await;
    let id = e["id"].as_str().unwrap().to_owned();
    s.ok(
        "POST",
        &format!("/api/v1/marketing/emails/{id}/schedule"),
        Some(json!({})),
    )
    .await;
    // Tracking is copied from the settings when it's scheduled; on for this one.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "UPDATE marketing_emails SET track_opens = true, track_clicks = true WHERE id = $1",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let out = s.deliver(&id).await;
    let mail = out.iter().find(|m| m.to == address).unwrap();
    let t = token(mail);
    assert!(
        mail.html.contains(&format!("/hooks/marketing/o/{t}")),
        "{}",
        mail.html
    );
    assert!(mail.html.contains(&format!("/hooks/marketing/c/{t}/0")));
    assert!(
        !mail.html.contains("https://example.com/r"),
        "links go through Huxley"
    );

    let a = s
        .hook("GET", &format!("/hooks/marketing/o/{t}"), None)
        .await;
    assert_eq!(a.kind, "image/gif");
    let a = s
        .hook("GET", &format!("/hooks/marketing/c/{t}/0"), None)
        .await;
    assert!(a.status.is_redirection(), "{}", a.status);
    assert_eq!(a.location, "https://example.com/r?a=1&b=2");
    let a = s
        .hook("GET", &format!("/hooks/marketing/c/{t}/5"), None)
        .await;
    assert_eq!(a.status, StatusCode::NOT_FOUND);

    let e = s
        .ok("GET", &format!("/api/v1/marketing/emails/{id}"), None)
        .await;
    assert_eq!(
        (e["opened"].as_i64(), e["clicked"].as_i64()),
        (Some(1), Some(1))
    );
}

#[tokio::test]
async fn a_scheduled_email_can_be_cancelled_and_readers_only_look() {
    let Some(s) = setup().await else { return };
    let gus = s
        .contact(
            "Gus",
            Some(&format!("{}@acme.example", unique("gus").replace(' ', ""))),
        )
        .await;
    let campaign = s.campaign(&[gus]).await;
    let e = s.draft(&campaign, "Later.").await;
    let id = e["id"].as_str().unwrap().to_owned();

    // Read-only sees it but can't change or send it.
    let (_, email) = user(&s.pools, Some(("read_only", s.provider))).await;
    let reader = huxley_testkit::sign_in(&s.app, &email, PASSWORD).await;
    let a = s
        .call(
            &reader,
            "GET",
            &format!("/api/v1/marketing/campaigns/{campaign}/emails"),
            None,
        )
        .await;
    assert_eq!(a.status, StatusCode::OK);
    assert_eq!(a.json().as_array().unwrap().len(), 1);
    let a = s
        .call(
            &reader,
            "POST",
            &format!("/api/v1/marketing/emails/{id}/schedule"),
            Some(json!({})),
        )
        .await;
    assert_eq!(a.status, StatusCode::FORBIDDEN);

    // Scheduled for next week, then cancelled: nothing goes.
    let next_week = (time::OffsetDateTime::now_utc() + time::Duration::days(7))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let e = s
        .ok(
            "POST",
            &format!("/api/v1/marketing/emails/{id}/schedule"),
            Some(json!({ "at": next_week })),
        )
        .await;
    assert_eq!(e["status"], "scheduled");
    // Once scheduled it can't be changed.
    let a = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/marketing/emails/{id}"),
            Some(json!({ "subject": "Too late", "version": e["version"] })),
        )
        .await;
    assert_eq!(a.status, StatusCode::CONFLICT);
    huxley_marketing::email::start_due(&s.pools.app)
        .await
        .unwrap();
    let e = s
        .ok("GET", &format!("/api/v1/marketing/emails/{id}"), None)
        .await;
    assert_eq!(e["recipients"], 0, "not due yet");
    let a = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/marketing/emails/{id}"),
            None,
        )
        .await;
    assert_eq!(a.status, StatusCode::CONFLICT);
    let e = s
        .ok(
            "POST",
            &format!("/api/v1/marketing/emails/{id}/cancel"),
            None,
        )
        .await;
    assert_eq!(e["status"], "cancelled");
    let a = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/marketing/emails/{id}"),
            None,
        )
        .await;
    assert_eq!(a.status, StatusCode::NO_CONTENT);

    // An empty email can't be sent.
    let e = s.draft(&campaign, "").await;
    let a = s
        .call(
            &s.owner,
            "POST",
            &format!(
                "/api/v1/marketing/emails/{}/schedule",
                e["id"].as_str().unwrap()
            ),
            Some(json!({})),
        )
        .await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", a.body);
}
