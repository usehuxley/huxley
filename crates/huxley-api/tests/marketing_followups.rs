//! Marketing follow-ups (sc-330) over HTTP, against a real PostgreSQL: the
//! marketing sender and its domain check, bounce reports read from a
//! mailbox, and sign-up forms with their emailed confirmation.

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

const PASSWORD: &str = "marketing followups passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    acme: Uuid,
    owner: String,
    /// What the API sent (test sends).
    sent: Arc<Mutex<Vec<Email>>>,
    /// Runs workflows, with the API's storage (to read stored mail).
    engine: huxley_engine::Engine,
    crypto: Crypto,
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

async fn setup(pools: TestPools) -> Setup {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (mailer, sent) = Mailer::memory();
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto())
        .with_mailer(mailer);
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState::new(pools.app.clone(), auth, crypto(), config);
    let engine =
        huxley_engine::Engine::new(pools.app.clone(), crypto()).with_storage(state.storage.clone());
    let app = router(state);
    let test_crypto = crypto();
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "marketing", "servicedesk"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Mail MSP").await;
    let acme = org(&pools, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let (_, owner_email) = user(&pools, None).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    Setup {
        pools,
        app,
        provider,
        acme,
        owner,
        sent,
        engine,
        crypto: test_crypto,
    }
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

/// A response: status and body.
struct Answer {
    status: StatusCode,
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
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Answer {
            status,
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
        if !contacts.is_empty() {
            self.ok(
                "POST",
                &format!("/api/v1/marketing/campaigns/{id}/members"),
                Some(json!({ "contactIds": contacts })),
            )
            .await;
        }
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

fn dsn(to: &str, status: &str, action: &str) -> String {
    dsn_to("bounces@msp.example", to, status, action, None)
}

/// A report sent to `addressed` (a VERP return path, say), with the
/// returned message's headers when `returned_id` is given.
fn dsn_to(
    addressed: &str,
    to: &str,
    status: &str,
    action: &str,
    returned_id: Option<&str>,
) -> String {
    let returned = returned_id.map_or_else(String::new, |id| {
        format!(
            "--b\r\nContent-Type: text/rfc822-headers\r\n\r\n\
From: news@other.example\r\nTo: {to}\r\nMessage-ID: <{id}>\r\nSubject: News\r\n"
        )
    });
    format!(
        "From: Mail Delivery System <MAILER-DAEMON@mx.acme.example>\r\n\
To: {addressed}\r\n\
Subject: Undelivered Mail Returned to Sender\r\n\
Message-ID: <{id}@mx.acme.example>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/report; report-type=delivery-status; boundary=\"b\"\r\n\
\r\n\
--b\r\n\
Content-Type: text/plain\r\n\
\r\n\
Your message could not be delivered.\r\n\
--b\r\n\
Content-Type: message/delivery-status\r\n\
\r\n\
Reporting-MTA: dns; mx.acme.example\r\n\
\r\n\
Final-Recipient: rfc822; {to}\r\n\
Action: {action}\r\n\
Status: {status}\r\n\
Diagnostic-Code: smtp; 550 no such user\r\n\
{returned}\
--b--\r\n",
        id = Uuid::now_v7()
    )
}

/// A report whose returned headers carry only the bounce token header
/// (sc-376): the Message-ID was replaced on the way, as a server may.
fn dsn_header(addressed: &str, to: &str, token: &str) -> String {
    format!(
        "From: postmaster@outlook.example\r\n\
To: {addressed}\r\n\
Subject: Undeliverable: News\r\n\
Message-ID: <{id}@outlook.example>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/report; report-type=delivery-status; boundary=\"b\"\r\n\
\r\n\
--b\r\n\
Content-Type: message/delivery-status\r\n\
\r\n\
Reporting-MTA: dns; outlook.example\r\n\
\r\n\
Final-Recipient: rfc822; {to}\r\n\
Action: failed\r\n\
Status: 5.1.10\r\n\
--b\r\n\
Content-Type: text/rfc822-headers\r\n\
\r\n\
From: news@other.example\r\nTo: {to}\r\nMessage-ID: <rewritten.{id}@outlook.example>\r\n\
X-Huxley-Bounce-Token: {token}\r\nSubject: News\r\n\
--b--\r\n",
        id = Uuid::now_v7()
    )
}

impl Setup {
    /// Installs the Marketing bounces pack at the top organization, as
    /// turning Marketing on does.
    async fn bounce_pack(&self) {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        huxley_api::required_packs::install_at_root(
            &mut tx,
            &RequestContext::system(Via::System),
            self.engine.expr(),
            "huxley/marketing-bounces",
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    /// Starts the workflows events call for and runs them, as the event
    /// dispatcher and a worker would.
    async fn run_workflows(&self) {
        for _ in 0..50 {
            let started = huxley_triggers::events::dispatch(&self.engine, &self.crypto)
                .await
                .unwrap();
            let ran = self.engine.drain("mkt-test", 50).await.unwrap();
            if started == 0 && ran == 0 {
                return;
            }
        }
    }

    /// Posts a message to a mailbox, then runs what it starts (the bounce
    /// pack's workflow, for the bounce mailbox).
    async fn post_message(&self, mailbox: &str, raw: String) -> StatusCode {
        let status = self.post_raw_message(mailbox, raw).await;
        self.run_workflows().await;
        status
    }

    async fn post_raw_message(&self, mailbox: &str, raw: String) -> StatusCode {
        let req = Request::post(format!("/api/v1/mailboxes/{mailbox}/messages"))
            .header("x-requested-with", "huxley")
            .header("cookie", &self.owner)
            .header("content-type", "message/rfc822")
            .body(Body::from(raw))
            .unwrap();
        self.raw(req).await.status
    }

    async fn settings(&self, change: Value) -> Answer {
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

/// The sender and the bounce mailbox are instance settings, so this runs
/// in a database of its own.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn campaign_email_uses_the_sender_and_bounce_reports_suppress() {
    let Some(db) = isolated("mkt_sender").await else {
        return;
    };
    let s = setup(db.pools.clone()).await;
    let tag = unique("s").replace(' ', "");

    // The From must be on a domain Huxley sends or receives for.
    let a = s
        .settings(json!({ "fromName": "Acme News", "fromAddress": "news@other.example" }))
        .await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", a.body);
    assert!(a.body.contains("other.example"), "{}", a.body);
    let a = s
        .settings(
            json!({ "fromName": "Acme News", "fromAddress": "News@Other.example",
            "replyTo": "hello@other.example", "senderDomains": ["other.example"] }),
        )
        .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    assert_eq!(a.json()["fromAddress"], "news@other.example");

    // A mailbox for bounce reports, set as the bounce mailbox; the
    // Marketing bounces pack reads what it receives.
    s.bounce_pack().await;
    let address = format!("bounces.{tag}@msp.example");
    let mailbox = s
        .ok(
            "POST",
            "/api/v1/mailboxes",
            Some(
                json!({ "orgId": s.provider, "name": unique("Bounces"), "address": address,
                "purpose": "marketing_bounces" }),
            ),
        )
        .await;
    let mailbox_id = mailbox["id"].as_str().unwrap().to_owned();
    let a = s.settings(json!({ "bounceMailboxId": mailbox_id })).await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    assert_eq!(a.json()["bounceMailboxAddress"], address);

    let ada_address = format!("ada.{tag}@acme.example");
    let ada = s.contact("Ada", Some(&ada_address)).await;
    let bob_address = format!("bob.{tag}@acme.example");
    let bob = s.contact("Bob", Some(&bob_address)).await;
    let cy_address = format!("cy.{tag}@acme.example");
    let cy = s.contact("Cy", Some(&cy_address)).await;
    let dee_address = format!("dee.{tag}@acme.example");
    let dee = s.contact("Dee", Some(&dee_address)).await;
    let campaign = s.campaign(&[ada, bob, cy, dee]).await;
    let e = s.draft(&campaign, "Hello {{contact.firstName}}.").await;
    let id = e["id"].as_str().unwrap().to_owned();
    s.ok(
        "POST",
        &format!("/api/v1/marketing/emails/{id}/schedule"),
        Some(json!({})),
    )
    .await;
    let out = s.deliver(&id).await;
    let mail = out.iter().find(|m| m.to == ada_address).unwrap();
    let sender = mail.sender.as_ref().expect("the marketing sender");
    assert_eq!(sender.from, "\"Acme News\" <news@other.example>");
    assert_eq!(sender.reply_to.as_deref(), Some("hello@other.example"));
    // Its own VERP return path and Message-ID (sc-337).
    let path = sender.return_path.clone().unwrap();
    let (local, domain) = address.split_once('@').unwrap();
    assert!(path.starts_with(&format!("{local}+")), "{path}");
    assert!(path.ends_with(&format!("@{domain}")), "{path}");
    // The same token in a header, for servers that return headers (sc-376).
    let token = sender.bounce_token.clone().unwrap();
    assert!(path.contains(&format!("+{token}@")), "{path}");
    let message_id = mail.message_id.clone().unwrap();
    assert!(message_id.ends_with("@other.example"), "{message_id}");
    let bob_mail = out.iter().find(|m| m.to == bob_address).unwrap();
    assert_ne!(bob_mail.message_id.as_ref(), Some(&message_id));
    assert_ne!(
        bob_mail.sender.as_ref().unwrap().return_path,
        Some(path.clone())
    );

    // A delay changes nothing; a report for someone never emailed is ignored.
    assert_eq!(
        s.post_message(&mailbox_id, dsn(&ada_address, "4.4.1", "delayed"))
            .await,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        s.post_message(
            &mailbox_id,
            dsn(&format!("zed.{tag}@acme.example"), "5.1.1", "failed")
        )
        .await,
        StatusCode::ACCEPTED
    );
    // Nor is one that names Ada but not the send: her email went out
    // with a VERP token, so the address alone isn't enough.
    assert_eq!(
        s.post_message(&mailbox_id, dsn(&ada_address, "5.1.1", "failed"))
            .await,
        StatusCode::ACCEPTED
    );
    let consent = s
        .ok("GET", &format!("/api/v1/contacts/{ada}/marketing"), None)
        .await;
    assert!(consent["consent"]["suppressed"].is_null(), "{consent}");

    // A permanent failure sent to her return path suppresses the address
    // and marks Ada bounced.
    assert_eq!(
        s.post_message(
            &mailbox_id,
            dsn_to(
                &path.to_uppercase(),
                &ada_address.to_uppercase(),
                "5.1.1",
                "failed",
                None
            )
        )
        .await,
        StatusCode::ACCEPTED
    );
    // Bob's report reached the shared address, but returns his message's
    // headers: its Message-ID names the send.
    let bob_id = bob_mail.message_id.clone().unwrap();
    assert_eq!(
        s.post_message(
            &mailbox_id,
            dsn_to(&address, &bob_address, "5.1.1", "failed", Some(&bob_id))
        )
        .await,
        StatusCode::ACCEPTED
    );
    // Cy's and Dee's went out without a VERP return path, only the token
    // header (as through Microsoft Graph, sc-376): for such sends, an
    // address emailed in the last 30 days still counts.
    sqlx::query("UPDATE marketing_email_sends SET verp = false WHERE contact_id = ANY($1)")
        .bind(vec![cy, dee])
        .execute(&s.pools.owner)
        .await
        .unwrap();
    assert_eq!(
        s.post_message(&mailbox_id, dsn(&cy_address, "5.1.1", "failed"))
            .await,
        StatusCode::ACCEPTED
    );
    // Dee's report returns only the headers' token (its Message-ID was
    // replaced): the header names the send.
    let dee_token = out
        .iter()
        .find(|m| m.to == dee_address)
        .and_then(|m| m.sender.as_ref()?.bounce_token.clone())
        .unwrap();
    assert_eq!(
        s.post_message(
            &mailbox_id,
            dsn_header(&address, &dee_address, &dee_token.to_uppercase())
        )
        .await,
        StatusCode::ACCEPTED
    );
    let consent = s
        .ok("GET", &format!("/api/v1/contacts/{ada}/marketing"), None)
        .await;
    assert_eq!(consent["consent"]["suppressed"], "bounced", "{consent}");
    let bounced = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/campaigns/{campaign}/members?status=bounced"),
            None,
        )
        .await;
    let mut bounced: Vec<String> = bounced
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["contactId"].as_str().unwrap().to_owned())
        .collect();
    bounced.sort();
    let mut expected = vec![
        ada.to_string(),
        bob.to_string(),
        cy.to_string(),
        dee.to_string(),
    ];
    expected.sort();
    assert_eq!(bounced, expected);
    let outcomes: Vec<(String, Vec<String>)> = sqlx::query_as(
        "SELECT outcome, matched_by FROM marketing_bounce_reports ORDER BY processed_at",
    )
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    let as_str = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        outcomes,
        [
            ("delayed".to_owned(), vec![]),
            ("unmatched".to_owned(), vec![]),
            ("unmatched".to_owned(), vec![]),
            ("bounced".to_owned(), as_str(&["verp"])),
            ("bounced".to_owned(), as_str(&["message_id"])),
            ("bounced".to_owned(), as_str(&["recent_recipient"])),
            ("bounced".to_owned(), as_str(&["header"])),
        ]
    );
    let announced: Vec<Value> = sqlx::query_scalar(
        "SELECT payload FROM events_outbox WHERE event_type = 'marketing.email.bounced'",
    )
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(announced.len(), 4, "{announced:?}");
    assert!(
        announced
            .iter()
            .any(|a| a["contactIds"] == json!([ada]) && a["address"] == json!(ada_address)),
        "{announced:?}"
    );
    // Their sends are marked bounced.
    let still: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM marketing_email_sends WHERE status = 'sent' AND contact_id = ANY($1)",
    )
    .bind(vec![ada, bob, cy, dee])
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(still, 0);
    // None of them opened ticket work.
    let tickets: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT outcome FROM sd_inbound_emails WHERE mailbox_id = $1 AND outcome IS NOT NULL",
    )
    .bind(Uuid::parse_str(&mailbox_id).unwrap())
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    assert!(
        tickets.iter().all(|o| o.starts_with("ignored")),
        "{tickets:?}"
    );

    // The bounce mailbox must be one kept for bounce reports.
    let tickets_box = s
        .ok(
            "POST",
            "/api/v1/mailboxes",
            Some(json!({ "orgId": s.provider, "name": unique("Help"),
                "address": format!("help.{tag}@msp.example") })),
        )
        .await;
    let a = s
        .settings(json!({ "bounceMailboxId": tickets_box["id"] }))
        .await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", a.body);
}

/// The plus-addressing check (sc-376): a probe to the bounce mailbox's
/// plus address, and whether it arrived. Instance settings: a database of
/// its own.
#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn the_plus_addressing_check_watches_the_bounce_mailbox() {
    let Some(db) = isolated("mkt_plus").await else {
        return;
    };
    let s = setup(db.pools.clone()).await;
    let tag = unique("p").replace(' ', "");
    let check = "/api/v1/marketing/settings/plus-check";
    let a = s.call(&s.owner, "GET", check, None).await;
    assert_eq!(a.status, StatusCode::NOT_FOUND, "{}", a.body);
    // No bounce mailbox yet.
    let a = s.call(&s.owner, "POST", check, None).await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", a.body);
    assert!(a.body.contains("bounce mailbox"), "{}", a.body);

    let address = format!("bounces.{tag}@msp.example");
    let mailbox = s
        .ok(
            "POST",
            "/api/v1/mailboxes",
            Some(
                json!({ "orgId": s.provider, "name": unique("Bounces"), "address": address,
                "purpose": "marketing_bounces" }),
            ),
        )
        .await;
    let mailbox_id = mailbox["id"].as_str().unwrap().to_owned();
    let a = s.settings(json!({ "bounceMailboxId": mailbox_id })).await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);

    // A probe to a plus address goes out, through the marketing mailer.
    let started = s.ok("POST", check, None).await;
    assert_eq!(started["status"], "waiting", "{started}");
    assert_eq!(started["mailboxAddress"], address);
    let plus = started["address"].as_str().unwrap().to_owned();
    let (local, domain) = address.split_once('@').unwrap();
    assert!(plus.starts_with(&format!("{local}+")), "{plus}");
    assert!(plus.ends_with(&format!("@{domain}")), "{plus}");
    let probe = s
        .sent
        .lock()
        .unwrap()
        .iter()
        .rfind(|m| m.to == plus)
        .cloned()
        .expect("the probe");
    let probe_id = probe.message_id.clone().unwrap();
    assert_eq!(probe.subject, "Huxley Plus-Addressing Check");

    // It arrives in the bounce mailbox: passed.
    let raw = format!(
        "From: huxley@example.com\r\nTo: {plus}\r\nDelivered-To: {address}\r\n\
Subject: {}\r\nMessage-ID: <{probe_id}>\r\n\r\n{}\r\n",
        probe.subject, probe.text
    );
    assert_eq!(s.post_message(&mailbox_id, raw).await, StatusCode::ACCEPTED);
    let got = s.ok("GET", check, None).await;
    assert_eq!(got["status"], "passed", "{got}");
    assert_eq!(got["id"], started["id"]);
    assert!(got["settledAt"].is_string(), "{got}");
    assert!(
        got["advice"]
            .as_str()
            .unwrap()
            .contains("takes plus addresses"),
        "{got}"
    );

    // Another: the server refuses the plus address, and the report comes
    // back to the plain address.
    let second = s.ok("POST", check, None).await;
    assert_eq!(second["status"], "waiting", "{second}");
    assert_ne!(second["id"], started["id"]);
    let plus = second["address"].as_str().unwrap();
    let refusal = format!(
        "From: Mail Delivery System <MAILER-DAEMON@msp.example>\r\nTo: {address}\r\n\
Subject: Undelivered Mail Returned to Sender\r\nMessage-ID: <{}@msp.example>\r\n\r\n\
<{plus}>: 550 5.1.1 recipient address rejected: user unknown\r\n",
        Uuid::now_v7()
    );
    assert_eq!(
        s.post_message(&mailbox_id, refusal).await,
        StatusCode::ACCEPTED
    );
    let got = s.ok("GET", check, None).await;
    assert_eq!(got["status"], "failed", "{got}");
    assert!(
        got["advice"]
            .as_str()
            .unwrap()
            .contains("doesn't take plus addresses"),
        "{got}"
    );

    // A third that never arrives fails after 30 minutes.
    let third = s.ok("POST", check, None).await;
    assert_eq!(third["status"], "waiting", "{third}");
    // (All of them sent 31 minutes earlier, so it's still the latest.)
    sqlx::query("UPDATE marketing_bounce_probes SET sent_at = sent_at - interval '31 minutes'")
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let got = s.ok("GET", check, None).await;
    assert_eq!(got["id"], third["id"]);
    assert_eq!(got["status"], "failed", "{got}");
    assert!(
        got["advice"].as_str().unwrap().contains("didn't arrive"),
        "{got}"
    );

    // Three a minute per person.
    let a = s.call(&s.owner, "POST", check, None).await;
    assert_eq!(a.status, StatusCode::TOO_MANY_REQUESTS, "{}", a.body);

    // It needs Set up marketing.
    let (_, viewer) = user(&s.pools, Some(("technician", s.provider))).await;
    let viewer = huxley_testkit::sign_in(&s.app, &viewer, PASSWORD).await;
    let a = s.call(&viewer, "GET", check, None).await;
    assert_eq!(a.status, StatusCode::FORBIDDEN, "{}", a.body);
}

/// The confirmation link in a sent email.
fn confirm_link(email: &Email) -> String {
    let marker = "/hooks/marketing/confirm/";
    let at = email.text.find(marker).expect("a confirmation link");
    email.text[at..]
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_signup_form_records_consent_once_confirmed() {
    let Some(pools) = pools().await else { return };
    let s = setup(pools).await;
    let tag = unique("f").replace(' ', "");

    let list = s
        .ok(
            "POST",
            "/api/v1/marketing/lists",
            Some(json!({ "orgId": s.provider, "list": { "name": unique("Newsletter"), "kind": "static" } })),
        )
        .await;
    let campaign = s.campaign(&[]).await;
    let form = s
        .ok(
            "POST",
            "/api/v1/marketing/forms",
            Some(json!({ "orgId": s.provider, "form": {
                "name": unique("Webinar sign-up"), "title": "Join the Webinar",
                "intro": "Hear what's new.", "consentText": "Email me about events and news.",
                "listId": list["id"], "campaignId": campaign, "thanks": "See you there." } })),
        )
        .await;
    assert_eq!(form["confirm"], true);
    let slug = form["slug"].as_str().unwrap().to_owned();
    let form_id = form["id"].as_str().unwrap().to_owned();

    // The page shows the consent text; the box must be ticked.
    let page = s
        .hook("GET", &format!("/hooks/marketing/forms/{slug}"), None)
        .await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body.contains("Email me about events and news."),
        "{}",
        page.body
    );
    let email = format!("Kim.{tag}@Example.com");
    let lower = email.to_lowercase();
    let a = s
        .hook(
            "POST",
            &format!("/hooks/marketing/forms/{slug}"),
            Some(&format!(
                "email={email}&first_name=Kim&last_name=Lee&company=Kim+Co"
            )),
        )
        .await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", a.body);

    // A bot's filled-in honeypot keeps nothing.
    let a = s
        .hook(
            "POST",
            &format!("/hooks/marketing/forms/{slug}"),
            Some(&format!(
                "email=bot.{tag}%40example.com&consent=yes&website=spam"
            )),
        )
        .await;
    assert_eq!(a.status, StatusCode::OK);

    let a = s
        .hook(
            "POST",
            &format!("/hooks/marketing/forms/{slug}"),
            Some(&format!(
                "email={email}&first_name=Kim&last_name=Lee&company=Kim+Co&consent=yes"
            )),
        )
        .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    assert!(a.body.contains("Check Your Email"), "{}", a.body);
    // Nothing is recorded until it's confirmed.
    let signups = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/forms/{form_id}/signups"),
            None,
        )
        .await;
    let signups = signups.as_array().unwrap();
    assert_eq!(signups.len(), 1, "{signups:?}");
    assert_eq!(signups[0]["status"], "pending");
    assert_eq!(signups[0]["email"], lower);

    let mut mail = None;
    for _ in 0..100 {
        mail = s
            .sent
            .lock()
            .unwrap()
            .iter()
            .find(|m| m.to == lower)
            .cloned();
        if mail.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let mail = mail.expect("a confirmation email");
    let link = confirm_link(&mail);
    let path = &link[link.find("/hooks/").unwrap()..];
    // Opening it changes nothing; the button confirms.
    let a = s.hook("GET", path, None).await;
    assert_eq!(a.status, StatusCode::OK);
    assert!(a.body.contains("k•••@example.com"), "{}", a.body);
    let a = s.hook("POST", path, Some("")).await;
    assert_eq!(a.status, StatusCode::OK);
    assert!(a.body.contains("See you there."), "{}", a.body);
    let again = s.hook("POST", path, Some("")).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);

    let signups = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/forms/{form_id}/signups"),
            None,
        )
        .await;
    let signup = &signups.as_array().unwrap()[0];
    assert_eq!(signup["status"], "confirmed");
    assert_eq!(signup["consentText"], "Email me about events and news.");
    let contact = signup["contactIds"][0].as_str().unwrap().to_owned();
    let consent = s
        .ok(
            "GET",
            &format!("/api/v1/contacts/{contact}/marketing"),
            None,
        )
        .await;
    assert_eq!(consent["consent"]["status"], "opted_in", "{consent}");
    assert_eq!(consent["consent"]["source"], "form");
    let members = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/campaigns/{campaign}/members?status=registered"),
            None,
        )
        .await;
    assert_eq!(members.as_array().unwrap().len(), 1);
    let on_list = s
        .ok(
            "GET",
            &format!(
                "/api/v1/marketing/lists/{}/contacts",
                list["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(on_list.as_array().unwrap().len(), 1);

    // Turned off, the page is gone.
    let current = s
        .ok("GET", &format!("/api/v1/marketing/forms/{form_id}"), None)
        .await;
    s.ok(
        "PUT",
        &format!("/api/v1/marketing/forms/{form_id}"),
        Some(json!({ "name": current["name"], "title": current["title"],
            "consentText": current["consentText"], "active": false, "version": current["version"] })),
    )
    .await;
    let page = s
        .hook("GET", &format!("/hooks/marketing/forms/{slug}"), None)
        .await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
}
