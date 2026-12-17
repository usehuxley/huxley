//! Announcements (ADR-135), on their own database: staff send them to
//! teams, role holders, people or everyone, and to client contacts in the
//! portal; a sender reaches only the clients in their scope.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_orgs::OrgKind::{Client, Provider};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "announcements api passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    owner: String,
    /// Administrator of the North provider only.
    north_admin: String,
    /// North's clients; `acme_site` sits under Acme.
    acme: Uuid,
    acme_site: Uuid,
    globex: Uuid,
    /// The South provider's client.
    initech: Uuid,
}

async fn setup(pools: &TestPools) -> Setup {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        portal_public_url: Some("https://portal.example.com".into()),
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "portal"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let org = async |tx: &mut sqlx::PgConnection, parent: Uuid, kind, name: &str| {
        huxley_orgs::create(tx, &ctx, parent, kind, name)
            .await
            .unwrap()
            .id
    };
    let north = org(&mut tx, root, Provider, "North").await;
    let south = org(&mut tx, root, Provider, "South").await;
    let acme = org(&mut tx, north, Client, "Acme").await;
    let acme_site = org(&mut tx, acme, Client, "Acme Leeds").await;
    let globex = org(&mut tx, north, Client, "Globex").await;
    let initech = org(&mut tx, south, Client, "Initech").await;
    tx.commit().await.unwrap();
    let owner_id = staff_user(pools, "owner@example.com", "Owner").await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, owner_id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let admin = staff_user(pools, "north@example.com", "North Admin").await;
    grant(pools, admin, "admin", north).await;
    Setup {
        pools: pools.clone(),
        owner: huxley_testkit::sign_in(&app, "owner@example.com", PASSWORD).await,
        north_admin: huxley_testkit::sign_in(&app, "north@example.com", PASSWORD).await,
        app,
        acme,
        acme_site,
        globex,
        initech,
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

async fn role_id(pools: &TestPools, key: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM roles WHERE key = $1")
        .bind(key)
        .fetch_one(&pools.owner)
        .await
        .unwrap()
}

impl Setup {
    async fn call(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", cookie)
            .header("content-type", "application/json")
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ok(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Value,
        want: StatusCode,
    ) -> Value {
        let (status, v) = self.call(cookie, method, uri, body).await;
        assert_eq!(status, want, "{method} {uri}: {v}");
        v
    }

    async fn send(&self, cookie: &str, body: Value) -> Value {
        self.ok(
            cookie,
            "POST",
            "/api/v1/announcements",
            body,
            StatusCode::CREATED,
        )
        .await
    }

    async fn unread(&self, cookie: &str) -> i64 {
        self.ok(
            cookie,
            "GET",
            "/api/v1/notifications/unread-count",
            Value::Null,
            StatusCode::OK,
        )
        .await["unreadCount"]
            .as_i64()
            .unwrap()
    }

    /// A contact at `org` with portal access and a role, signed in: their
    /// portal cookie.
    async fn portal_user(&self, org: Uuid, first: &str, role: &str) -> String {
        let email = format!("{}@{}.example", first.to_lowercase(), org.simple());
        let contact = self
            .ok(
                &self.owner,
                "POST",
                &format!("/api/v1/orgs/{org}/contacts"),
                json!({ "firstName": first, "lastName": "Client", "email": email }),
                StatusCode::CREATED,
            )
            .await;
        let invited = self
            .ok(
                &self.owner,
                "POST",
                &format!(
                    "/api/v1/contacts/{}/portal-access",
                    contact["id"].as_str().unwrap()
                ),
                json!({ "role": role }),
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
        huxley_testkit::portal_redeem(&self.app, &email, &secret).await
    }

    /// The titles of a portal user's notifications, and which show a banner.
    async fn portal_titles(&self, cookie: &str) -> Vec<(String, bool)> {
        let v = self
            .ok(
                cookie,
                "GET",
                "/api/portal/v1/notifications",
                Value::Null,
                StatusCode::OK,
            )
            .await;
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| {
                (
                    n["title"].as_str().unwrap().to_owned(),
                    n["banner"].as_bool().unwrap(),
                )
            })
            .collect()
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn staff_announcements_reach_teams_role_holders_people_and_everyone() {
    let Some(db) = isolated("announce_staff").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let ana = staff_user(&s.pools, "ana@example.com", "Ana").await;
    let ben = staff_user(&s.pools, "ben@example.com", "Ben").await;
    let cy = staff_user(&s.pools, "cy@example.com", "Cy").await;
    // Ana is on the Network team; Ben is a technician at Acme.
    let team = Uuid::now_v7();
    sqlx::query("INSERT INTO teams (id, name) VALUES ($1, 'Network')")
        .bind(team)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    sqlx::query("INSERT INTO team_members (team_id, user_id) VALUES ($1, $2)")
        .bind(team)
        .bind(ana)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    grant(&s.pools, ben, "technician", s.acme).await;
    let technician = role_id(&s.pools, "technician").await;
    let ana_c = huxley_testkit::sign_in(&s.app, "ana@example.com", PASSWORD).await;
    let ben_c = huxley_testkit::sign_in(&s.app, "ben@example.com", PASSWORD).await;
    let cy_c = huxley_testkit::sign_in(&s.app, "cy@example.com", PASSWORD).await;
    // Setting up sign-in left security notices: start from none unread.
    for cookie in [&ana_c, &ben_c, &cy_c] {
        s.ok(
            cookie,
            "POST",
            "/api/v1/notifications/read-all",
            Value::Null,
            StatusCode::NO_CONTENT,
        )
        .await;
    }

    // The composer's choices and counts.
    let options = s
        .ok(
            &s.owner,
            "GET",
            "/api/v1/announcements/options",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(options["staff"], true);
    assert!(
        options["teams"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "Network")
    );
    let count = |audience: Value| {
        let s = &s;
        async move {
            s.ok(
                &s.owner,
                "POST",
                "/api/v1/announcements/audience",
                audience,
                StatusCode::OK,
            )
            .await
        }
    };
    assert_eq!(
        count(json!({ "staff": { "teams": [team] } })).await["staff"],
        1
    );
    assert_eq!(
        count(json!({ "staff": { "roles": [technician] } })).await["staff"],
        1
    );
    assert_eq!(
        count(json!({ "staff": { "teams": [team], "users": [cy, ana] } })).await["staff"],
        2
    );
    // Everyone: the owner, North's admin, Ana, Ben and Cy.
    assert_eq!(
        count(json!({ "staff": { "everyone": true } })).await["staff"],
        5
    );

    // To the team: only Ana hears about it.
    let sent = s
        .send(
            &s.owner,
            json!({
                "title": "Core switch maintenance",
                "body": "Expect **5 minutes** of downtime.",
                "severity": "warning",
                "audience": { "staff": { "teams": [team] } }
            }),
        )
        .await;
    let id = sent["id"].as_str().unwrap().to_owned();
    assert_eq!(sent["staffRecipients"], 1);
    assert_eq!(sent["clientRecipients"], 0);
    assert_eq!(s.unread(&ana_c).await, 1);
    assert_eq!(s.unread(&ben_c).await, 0);
    let feed = s
        .ok(
            &ana_c,
            "GET",
            "/api/v1/notifications",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(feed["items"][0]["kind"], "announcement.message");
    assert_eq!(feed["items"][0]["title"], "Core switch maintenance");
    assert_eq!(
        feed["items"][0]["link"],
        format!("/notifications/announcements/{id}")
    );

    // Ana reads it (marking it read); Cy, who wasn't sent it, can't.
    let read = s
        .ok(
            &ana_c,
            "GET",
            &format!("/api/v1/announcements/{id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(read["canManage"], false);
    assert!(read["audience"].is_null());
    assert!(
        read["bodyHtml"]
            .as_str()
            .unwrap()
            .contains("<strong>5 minutes</strong>")
    );
    assert_eq!(s.unread(&ana_c).await, 0);
    s.ok(
        &cy_c,
        "GET",
        &format!("/api/v1/announcements/{id}"),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    // Cy can't send or see the history either.
    s.ok(
        &cy_c,
        "GET",
        "/api/v1/announcements",
        Value::Null,
        StatusCode::FORBIDDEN,
    )
    .await;
    let (status, _) = s
        .call(
            &cy_c,
            "POST",
            "/api/v1/announcements",
            json!({ "title": "Hi", "audience": { "staff": { "everyone": true } } }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The sender sees it with its counts.
    let history = s
        .ok(
            &s.owner,
            "GET",
            "/api/v1/announcements",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(history["items"][0]["id"], id.as_str());
    assert_eq!(history["items"][0]["staffRecipients"], 1);
    assert_eq!(history["items"][0]["staffReads"], 1);

    // Cy turns announcements off: an ordinary one skips him, a critical
    // one still arrives (and is emailed, as asked).
    s.ok(
        &cy_c,
        "PUT",
        "/api/v1/notifications/preferences/announcement.message",
        json!({ "inApp": false, "email": false }),
        StatusCode::NO_CONTENT,
    )
    .await;
    let quiet = s
        .send(
            &s.owner,
            json!({ "title": "Lunch on Friday", "email": true,
                    "audience": { "staff": { "users": [cy, ben] } } }),
        )
        .await;
    assert_eq!(quiet["staffRecipients"], 1);
    assert_eq!(s.unread(&cy_c).await, 0);
    let loud = s
        .send(
            &s.owner,
            json!({ "title": "Phishing campaign", "severity": "critical", "email": true,
                    "audience": { "staff": { "users": [cy] } } }),
        )
        .await;
    assert_eq!(loud["staffRecipients"], 1);
    assert_eq!(s.unread(&cy_c).await, 1);
    let (status,): (String,) = sqlx::query_as(
        "SELECT email_status::text FROM notifications WHERE announcement_id = $1 AND user_id = $2",
    )
    .bind(Uuid::parse_str(loud["id"].as_str().unwrap()).unwrap())
    .bind(cy)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(status, "pending");

    // Nonsense is refused.
    let (status, v) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/announcements",
            json!({ "title": "  ", "audience": {} }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    let (status, v) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/announcements",
            json!({ "title": "Bad link", "link": "javascript:alert(1)",
                    "audience": { "staff": { "everyone": true } } }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn client_announcements_stay_within_the_senders_scope() {
    let Some(db) = isolated("announce_clients").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let acme_admin = s.portal_user(s.acme, "Ada", "client_admin").await;
    let acme_user = s.portal_user(s.acme, "Bo", "client_user").await;
    let leeds_user = s.portal_user(s.acme_site, "Lee", "client_user").await;
    let globex_user = s.portal_user(s.globex, "Gil", "client_user").await;
    let initech_user = s.portal_user(s.initech, "Ivy", "client_user").await;

    // North's admin may only reach North's clients, and not staff.
    let options = s
        .ok(
            &s.north_admin,
            "GET",
            "/api/v1/announcements/options",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(options["staff"], false);
    let names: Vec<&str> = options["clients"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Acme", "Acme Leeds", "Globex"]);
    let (status, _) = s
        .call(
            &s.north_admin,
            "POST",
            "/api/v1/announcements",
            json!({ "title": "Hi team", "audience": { "staff": { "everyone": true } } }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // South's client is out of reach, even named alongside North's.
    let (status, _) = s
        .call(
            &s.north_admin,
            "POST",
            "/api/v1/announcements",
            json!({ "title": "Hello", "audience": { "clients": { "orgs": [s.acme, s.initech] } } }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(s.portal_titles(&initech_user).await, []);

    // "All clients" from North reaches North's contacts only.
    let all = s
        .send(
            &s.north_admin,
            json!({
                "title": "Office move",
                "body": "We're moving on **Monday**.",
                "link": "https://example.com/move",
                "email": true,
                "audience": { "clients": { "all": true } }
            }),
        )
        .await;
    assert_eq!(all["clientRecipients"], 4);
    for cookie in [&acme_admin, &acme_user, &leeds_user, &globex_user] {
        assert_eq!(
            s.portal_titles(cookie).await,
            [("Office move".to_owned(), true)]
        );
    }
    assert_eq!(s.portal_titles(&initech_user).await, []);

    // Acme (with its site), admins only.
    let admins = s
        .send(
            &s.north_admin,
            json!({ "title": "Renewal due", "severity": "critical",
                    "audience": { "clients": { "orgs": [s.acme], "adminsOnly": true } } }),
        )
        .await;
    assert_eq!(admins["clientRecipients"], 1);
    let acme_wide = s
        .send(
            &s.north_admin,
            json!({ "title": "Acme newsletter",
                    "audience": { "clients": { "orgs": [s.acme] } } }),
        )
        .await;
    assert_eq!(acme_wide["clientRecipients"], 3);
    assert_eq!(s.portal_titles(&globex_user).await.len(), 1);

    // The owner reaches everyone, South's client too.
    let everyone = s
        .send(
            &s.owner,
            json!({ "title": "Holiday hours", "audience": { "clients": { "all": true } } }),
        )
        .await;
    assert_eq!(everyone["clientRecipients"], 5);
    assert_eq!(
        s.portal_titles(&initech_user).await,
        [("Holiday hours".to_owned(), true)]
    );

    // North's admin doesn't see the owner's announcement, which reached
    // South's client; the owner sees all four.
    let north_history = s
        .ok(
            &s.north_admin,
            "GET",
            "/api/v1/announcements",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    let titles = |v: &Value| -> Vec<String> {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["title"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        titles(&north_history),
        ["Acme newsletter", "Renewal due", "Office move"]
    );
    s.ok(
        &s.north_admin,
        "GET",
        &format!("/api/v1/announcements/{}", everyone["id"].as_str().unwrap()),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let owner_history = s
        .ok(
            &s.owner,
            "GET",
            "/api/v1/announcements",
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(titles(&owner_history).len(), 4);

    // A contact reads one: the banner goes, the read is counted. Another
    // company's contact can't read it.
    let all_id = all["id"].as_str().unwrap();
    let one = s
        .ok(
            &acme_user,
            "GET",
            &format!("/api/portal/v1/notifications/{all_id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert!(
        one["bodyHtml"]
            .as_str()
            .unwrap()
            .contains("<strong>Monday</strong>")
    );
    assert_eq!(one["link"], "https://example.com/move");
    s.ok(
        &acme_user,
        "POST",
        &format!("/api/portal/v1/notifications/{all_id}/read"),
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    s.ok(
        &initech_user,
        "POST",
        &format!("/api/portal/v1/notifications/{all_id}/read"),
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let mine = s.portal_titles(&acme_user).await;
    assert!(
        mine.contains(&("Office move".to_owned(), false)),
        "{mine:?}"
    );
    let detail = s
        .ok(
            &s.north_admin,
            "GET",
            &format!("/api/v1/announcements/{all_id}"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["clientReads"], 1);
    assert_eq!(detail["canManage"], true);

    // Ending it takes the banner down for everyone else.
    s.ok(
        &s.north_admin,
        "POST",
        &format!("/api/v1/announcements/{all_id}/expire"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let gil = s.portal_titles(&globex_user).await;
    assert!(gil.contains(&("Office move".to_owned(), false)), "{gil:?}");

    // Read all clears the rest.
    s.ok(
        &acme_admin,
        "POST",
        "/api/portal/v1/notifications/read-all",
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    assert!(
        s.portal_titles(&acme_admin)
            .await
            .iter()
            .all(|(_, banner)| !banner)
    );

    // Emails go to the active contacts of "Office move", linking into the
    // portal.
    let (mailer, outbox) = huxley_email::Mailer::memory();
    let sent = huxley_notify::announcements::send_portal_batch(
        &s.pools.app,
        &mailer,
        Some("https://portal.example.com"),
        None,
    )
    .await
    .unwrap();
    assert_eq!(sent, 4);
    let mails = outbox.lock().unwrap().clone();
    assert!(mails.iter().all(|m| m.subject == "Office move"));
    assert!(
        mails[0].text.contains(&format!(
            "https://portal.example.com/notifications/{all_id}"
        )),
        "{}",
        mails[0].text
    );
    // Without the API's public address, List-Unsubscribe is the manage
    // page (no one-click).
    let token = manage_token(&mails[0]);
    assert_eq!(
        mails[0].list_unsubscribe,
        Some(huxley_email::ListUnsubscribe {
            url: format!("https://portal.example.com/email-preferences/{token}"),
            one_click: false,
        })
    );
}

/// Sends queued portal emails; returns them.
async fn send_portal_emails(s: &Setup) -> Vec<huxley_email::Email> {
    let (mailer, outbox) = huxley_email::Mailer::memory();
    huxley_notify::announcements::send_portal_batch(
        &s.pools.app,
        &mailer,
        Some("https://portal.example.com"),
        Some("https://huxley.example.com/"),
    )
    .await
    .unwrap();
    outbox.lock().unwrap().clone()
}

/// The manage link's token in a portal email.
fn manage_token(mail: &huxley_email::Email) -> String {
    let marker = "https://portal.example.com/email-preferences/";
    let start = mail.text.find(marker).unwrap() + marker.len();
    mail.text[start..]
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

/// The address `portal_user` gives a contact.
fn contact_email(org: Uuid, first: &str) -> String {
    format!("{}@{}.example", first.to_lowercase(), org.simple())
}

impl Setup {
    /// Whom an announcement's portal copies are queued to email, and whom
    /// not.
    async fn email_statuses(&self, id: &str) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT pa.email, p.email_status::text FROM portal_announcements p \
               JOIN portal_accounts pa ON pa.id = p.account_id \
              WHERE p.announcement_id = $1 ORDER BY pa.email",
        )
        .bind(id.parse::<Uuid>().unwrap())
        .fetch_all(&self.pools.owner)
        .await
        .unwrap()
    }

    async fn wants_announcements(&self, cookie: &str) -> bool {
        let v = self
            .ok(
                cookie,
                "GET",
                "/api/portal/v1/me/email-preferences",
                Value::Null,
                StatusCode::OK,
            )
            .await;
        let item = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["key"] == "announcement")
            .unwrap()
            .clone();
        assert_eq!(item["label"], "Announcements");
        item["email"].as_bool().unwrap()
    }

    async fn set_announcements(&self, cookie: &str, email: bool) {
        self.ok(
            cookie,
            "PUT",
            "/api/portal/v1/me/email-preferences",
            json!({ "preferences": [{ "kind": "announcement", "email": email }] }),
            StatusCode::OK,
        )
        .await;
    }

    /// A request with no session or anti-forgery header, as a mail
    /// provider sends it.
    async fn bare(&self, method: &str, uri: &str) -> (StatusCode, Option<String>) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("List-Unsubscribe=One-Click"))
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let location = res
            .headers()
            .get("location")
            .map(|l| l.to_str().unwrap().to_owned());
        (res.status(), location)
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn client_contacts_can_opt_out_of_announcement_emails() {
    let Some(db) = isolated("announce_optout").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let ada = s.portal_user(s.acme, "Ada", "client_user").await;
    let bo = s.portal_user(s.acme, "Bo", "client_user").await;
    let ada_email = contact_email(s.acme, "Ada");
    let bo_email = contact_email(s.acme, "Bo");

    // Emails are on by default; Bo turns announcement emails off. An
    // unknown kind is refused.
    assert!(s.wants_announcements(&bo).await);
    s.set_announcements(&bo, false).await;
    assert!(!s.wants_announcements(&bo).await);
    assert!(s.wants_announcements(&ada).await);
    s.ok(
        &bo,
        "PUT",
        "/api/portal/v1/me/email-preferences",
        json!({ "preferences": [{ "kind": "nope", "email": false }] }),
        StatusCode::NOT_FOUND,
    )
    .await;

    // An emailed announcement skips Bo's email, but Bo still gets the
    // banner.
    let routine = s
        .send(
            &s.owner,
            json!({ "title": "Patch night", "email": true,
                    "audience": { "clients": { "orgs": [s.acme] } } }),
        )
        .await;
    assert_eq!(
        s.email_statuses(routine["id"].as_str().unwrap()).await,
        [
            (ada_email.clone(), "pending".to_owned()),
            (bo_email.clone(), "skipped".to_owned())
        ]
    );
    assert_eq!(
        s.portal_titles(&bo).await,
        [("Patch night".to_owned(), true)]
    );
    let mails = send_portal_emails(&s).await;
    assert_eq!(mails.len(), 1);
    let mail = &mails[0];
    assert_eq!(mail.to, ada_email);
    // A manage link, and a one-click List-Unsubscribe on the API.
    let token = manage_token(mail);
    assert!(mail.html.contains(&format!(
        "https://portal.example.com/email-preferences/{token}"
    )));
    assert_eq!(
        mail.list_unsubscribe,
        Some(huxley_email::ListUnsubscribe {
            url: format!("https://huxley.example.com/hooks/email/unsubscribe/{token}"),
            one_click: true,
        })
    );

    // A critical announcement emails Bo regardless.
    let critical = s
        .send(
            &s.owner,
            json!({ "title": "Outage", "email": true, "severity": "critical",
                    "audience": { "clients": { "orgs": [s.acme] } } }),
        )
        .await;
    assert_eq!(
        s.email_statuses(critical["id"].as_str().unwrap()).await,
        [
            (ada_email.clone(), "pending".to_owned()),
            (bo_email.clone(), "pending".to_owned())
        ]
    );
    let mails = send_portal_emails(&s).await;
    assert_eq!(mails.len(), 2);
    assert!(mails.iter().all(|m| m.text.contains("always emailed")));

    // Ada's manage link works without signing in, for Ada and announcements
    // only: Bo turned emails back on, and Ada's link leaves Bo's alone.
    s.set_announcements(&bo, true).await;
    let uri = format!("/api/portal/v1/email-preferences/{token}");
    let page = s.ok("", "GET", &uri, Value::Null, StatusCode::OK).await;
    assert_eq!(page["preference"]["key"], "announcement");
    assert_eq!(page["preference"]["email"], true);
    assert_eq!(page["company"], "Acme");
    let masked = page["maskedEmail"].as_str().unwrap();
    assert!(masked.starts_with("a•••@"), "{masked}");
    let off = s
        .ok("", "PUT", &uri, json!({ "email": false }), StatusCode::OK)
        .await;
    assert_eq!(off["preference"]["email"], false);
    assert!(!s.wants_announcements(&ada).await);
    assert!(s.wants_announcements(&bo).await);
    // And back on.
    s.ok("", "PUT", &uri, json!({ "email": true }), StatusCode::OK)
        .await;
    assert!(s.wants_announcements(&ada).await);

    // A tampered or made-up token is not found.
    let mut tampered = token.clone();
    let last = tampered.pop().unwrap();
    tampered.push(if last == 'A' { 'B' } else { 'A' });
    let other_prefix = format!("hxs_{}", &token[4..]);
    for bad in [tampered.as_str(), "hxu_short", other_prefix.as_str()] {
        s.ok(
            "",
            "GET",
            &format!("/api/portal/v1/email-preferences/{bad}"),
            Value::Null,
            StatusCode::NOT_FOUND,
        )
        .await;
        let (status, _) = s
            .bare("POST", &format!("/hooks/email/unsubscribe/{bad}"))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    // So is a link for another kind of email (one that's since been
    // retired), or one that's expired.
    let ada_account: Uuid = sqlx::query_scalar("SELECT id FROM portal_accounts WHERE email = $1")
        .bind(&ada_email)
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let retired = huxley_notify::portal_email::issue_link(&mut tx, ada_account, "announcement")
        .await
        .unwrap();
    let expired = huxley_notify::portal_email::issue_link(&mut tx, ada_account, "announcement")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    for (secret, change) in [
        (&retired, "kind = 'ticket.reply'"),
        (&expired, "expires_at = now() - interval '1 second'"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE portal_email_links SET {change} WHERE token_hash = sha256(convert_to($1, 'UTF8'))"
        )))
        .bind(secret)
        .execute(&s.pools.owner)
        .await
        .unwrap();
        s.ok(
            "",
            "PUT",
            &format!("/api/portal/v1/email-preferences/{secret}"),
            json!({ "email": false }),
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    assert!(s.wants_announcements(&ada).await);

    // One-click unsubscribe from the header: no session or anti-forgery
    // header. Opening it instead goes to the manage page.
    let (status, location) = s
        .bare("GET", &format!("/hooks/email/unsubscribe/{token}"))
        .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(
        location,
        Some(format!(
            "https://portal.example.com/email-preferences/{token}"
        ))
    );
    assert!(s.wants_announcements(&ada).await);
    let (status, _) = s
        .bare("POST", &format!("/hooks/email/unsubscribe/{token}"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!s.wants_announcements(&ada).await);
    assert!(s.wants_announcements(&bo).await);

    // Opting out after it was queued still stops the email.
    let queued = s
        .send(
            &s.owner,
            json!({ "title": "Newsletter", "email": true,
                    "audience": { "clients": { "orgs": [s.acme] } } }),
        )
        .await;
    s.set_announcements(&bo, false).await;
    assert_eq!(send_portal_emails(&s).await, []);
    assert_eq!(
        s.email_statuses(queued["id"].as_str().unwrap()).await,
        [
            (ada_email, "skipped".to_owned()),
            (bo_email, "skipped".to_owned())
        ]
    );

    // Every change is audited.
    let changes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'portal.email_preferences_changed'",
    )
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(changes, 6);
}
