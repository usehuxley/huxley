//! Impersonating staff and client contacts (sc-318, ADR-144), through the
//! API on its own database.

#![allow(clippy::too_many_lines)] // each test walks one story end to end

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "impersonation passphrase";
const REASON: &str = "Ticket 4021: they can't see the Acme queue";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    /// The owner's session cookie and email.
    owner: String,
    owner_email: String,
    acme: Uuid,
    globex: Uuid,
}

struct Reply {
    status: StatusCode,
    body: Value,
    cookies: Vec<String>,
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
    let owner_email = format!("owner-{}@example.com", Uuid::now_v7().simple());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let owner = huxley_auth::create_user(&mut tx, &ctx, &owner_email, "Olive Owner", PASSWORD)
        .await
        .unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, owner.id)
        .await
        .unwrap();
    for module in ["crm", "portal", "servicedesk"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let acme = huxley_orgs::create(&mut tx, &ctx, root, huxley_orgs::OrgKind::Client, "Acme")
        .await
        .unwrap()
        .id;
    let globex = huxley_orgs::create(&mut tx, &ctx, root, huxley_orgs::OrgKind::Client, "Globex")
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let owner = huxley_testkit::sign_in(&app, &owner_email, PASSWORD).await;
    Setup {
        pools: pools.clone(),
        app,
        owner,
        owner_email,
        acme,
        globex,
    }
}

impl Setup {
    async fn call(&self, cookie: &str, method: &str, uri: &str, body: Value) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("content-type", "application/json");
        if !cookie.is_empty() {
            req = req.header("cookie", cookie);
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
        let cookies = res
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_owned())
            .collect();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            cookies,
        }
    }

    /// The actions in an audit export (JSON lines), oldest first.
    async fn exported(&self, cookie: &str, query: &str) -> Vec<String> {
        let req = Request::get(format!("/api/v1/audit/export?{query}"))
            .header("cookie", cookie)
            .body(Body::empty())
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec())
            .unwrap()
            .lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["action"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    /// A person with a custom role of `permissions` at `org`.
    async fn person(&self, name: &str, permissions: &[&str], org: Uuid, inherit: bool) -> Uuid {
        let email = format!(
            "{}-{}@example.com",
            name.to_lowercase(),
            Uuid::now_v7().simple()
        );
        let created = self
            .call(
                &self.owner,
                "POST",
                "/api/v1/users",
                json!({ "email": email, "displayName": name }),
            )
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
        let id: Uuid = created.body["user"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        // Known password, so they can sign in themselves.
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        sqlx::query("UPDATE user_passwords SET hash = $2 WHERE user_id = $1")
            .bind(id)
            .bind(huxley_auth::password::hash(PASSWORD))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        if !permissions.is_empty() {
            let role = self
                .call(
                    &self.owner,
                    "POST",
                    "/api/v1/roles",
                    json!({ "name": format!("{name} {}", Uuid::now_v7().simple()), "permissions": permissions }),
                )
                .await;
            assert_eq!(role.status, StatusCode::CREATED, "{}", role.body);
            let assigned = self
                .call(
                    &self.owner,
                    "POST",
                    "/api/v1/role-assignments",
                    json!({ "userId": id, "roleId": role.body["id"], "orgId": org, "inherit": inherit }),
                )
                .await;
            assert_eq!(assigned.status, StatusCode::CREATED, "{}", assigned.body);
        }
        id
    }

    async fn email_of(&self, id: Uuid) -> String {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        email
    }

    /// The passkey check and start, as `admin` (cookie, email) for `target`.
    async fn impersonate(
        &self,
        admin: &str,
        admin_email: &str,
        target: Value,
        reason: &str,
    ) -> Reply {
        let options = self
            .call(
                admin,
                "POST",
                "/api/v1/impersonation/options",
                target.clone(),
            )
            .await;
        if options.status != StatusCode::OK {
            return options;
        }
        let credential = huxley_testkit::device_for(admin_email)
            .lock()
            .await
            .sign(&options.body["options"])
            .await;
        let mut body = target;
        body["reason"] = json!(reason);
        body["ceremony"] = options.body["ceremony"].clone();
        body["credential"] = credential;
        self.call(admin, "POST", "/api/v1/impersonation", body)
            .await
    }

    async fn audit(&self, action: &str) -> Vec<(Option<Uuid>, Value)> {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let rows: Vec<(Option<Uuid>, Value)> = sqlx::query_as(
            "SELECT actor_id, details FROM audit_events WHERE action = $1 ORDER BY occurred_at",
        )
        .bind(action)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        rows
    }

    async fn owner_id(&self) -> Uuid {
        let me = self
            .call(&self.owner, "GET", "/api/v1/auth/me", Value::Null)
            .await;
        me.body["id"].as_str().unwrap().parse().unwrap()
    }
}

#[tokio::test]
async fn owner_impersonates_a_staff_member_and_comes_back() {
    let Some(db) = isolated("impersonation_staff").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let owner_id = s.owner_id().await;
    let tech = s
        .person(
            "Tess",
            &["org:read", "crm:read", "crm:manage"],
            s.acme,
            false,
        )
        .await;

    // A reason is required, and the passkey must verify.
    let bad = s
        .impersonate(&s.owner, &s.owner_email, json!({ "userId": tech }), "  no ")
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", bad.body);
    // An answer to another ceremony doesn't count.
    let first = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/impersonation/options",
            json!({ "userId": tech }),
        )
        .await;
    let second = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/impersonation/options",
            json!({ "userId": tech }),
        )
        .await;
    let credential = huxley_testkit::device_for(&s.owner_email)
        .lock()
        .await
        .sign(&second.body["options"])
        .await;
    let forged = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/impersonation",
            json!({
                "userId": tech, "reason": REASON, "ceremony": first.body["ceremony"],
                "credential": credential,
            }),
        )
        .await;
    assert_eq!(forged.status, StatusCode::UNAUTHORIZED, "{}", forged.body);
    assert_eq!(s.audit("impersonation.passkey_failed").await.len(), 1);

    // Yourself, and owners, never.
    let me = s
        .impersonate(
            &s.owner,
            &s.owner_email,
            json!({ "userId": owner_id }),
            REASON,
        )
        .await;
    assert_eq!(me.status, StatusCode::FORBIDDEN, "{}", me.body);

    let started = s
        .impersonate(&s.owner, &s.owner_email, json!({ "userId": tech }), REASON)
        .await;
    assert_eq!(started.status, StatusCode::CREATED, "{}", started.body);
    assert_eq!(started.body["name"], "Tess");
    let imp = started
        .cookies
        .iter()
        .find(|c| c.starts_with("hx_impersonation=hxi_"))
        .expect("the impersonation cookie")
        .clone();
    let both = format!("{}; {imp}", s.owner);

    // Requests with both cookies are Tess's.
    let me = s.call(&both, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.body["id"], json!(tech));
    assert_eq!(me.body["impersonation"]["adminName"], "Olive Owner");
    assert_eq!(me.body["impersonation"]["reason"], REASON);
    assert_eq!(me.body["isOwner"], false);
    assert!(
        !me.body["grantedPermissions"]
            .as_array()
            .unwrap()
            .contains(&json!("user:create")),
        "her permissions, not the owner's"
    );
    // The impersonation cookie alone is nobody.
    let alone = s.call(&imp, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(alone.status, StatusCode::UNAUTHORIZED);

    // Account security, secrets and nesting are blocked.
    for (method, path) in [
        ("POST", "/api/v1/auth/passkeys/options"),
        ("POST", "/api/v1/auth/tokens"),
        ("POST", "/api/v1/impersonation/options"),
    ] {
        let r = s
            .call(&both, method, path, json!({ "userId": owner_id }))
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}: {}", r.body);
        assert!(
            r.body["type"]
                .as_str()
                .unwrap()
                .ends_with("impersonation-blocked"),
            "{path}: {}",
            r.body
        );
    }

    // Work done as her is the owner's in the audit log, for her.
    let contact = s
        .call(
            &both,
            "POST",
            &format!("/api/v1/orgs/{}/contacts", s.acme),
            json!({ "firstName": "Pat", "lastName": "Client" }),
        )
        .await;
    assert_eq!(contact.status, StatusCode::CREATED, "{}", contact.body);
    let requests = s.audit("impersonation.request").await;
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].0, Some(owner_id));
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let (actor, details): (Option<Uuid>, Value) = sqlx::query_as(
        "SELECT actor_id, details FROM audit_events WHERE target_id = $1 ORDER BY occurred_at LIMIT 1",
    )
    .bind(Uuid::parse_str(contact.body["id"].as_str().unwrap()).unwrap())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(actor, Some(owner_id));
    assert_eq!(details["impersonation"]["onBehalfOf"]["id"], json!(tech));
    assert_eq!(details["impersonation"]["id"], started.body["id"]);

    let audited = s.audit("impersonation.started").await;
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].0, Some(owner_id));
    assert_eq!(audited[0].1["reason"], REASON);

    // Tess is told.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let told: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notifications WHERE user_id = $1 AND kind = 'security.impersonated'",
    )
    .bind(tech)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(told, 1);

    // Ending it: back to the owner, and the cookie no longer works.
    let ended = s
        .call(&both, "POST", "/api/v1/impersonation/end", Value::Null)
        .await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT);
    assert!(ended.cookies.contains(&"hx_impersonation=".to_owned()));
    let stale = s.call(&both, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(stale.status, StatusCode::UNAUTHORIZED);
    assert!(
        stale.body["type"]
            .as_str()
            .unwrap()
            .ends_with("impersonation-ended"),
        "{}",
        stale.body
    );
    let back = s
        .call(&s.owner, "GET", "/api/v1/auth/me", Value::Null)
        .await;
    assert_eq!(back.body["id"], json!(owner_id));
    assert!(back.body["impersonation"].is_null());
    let ends = s.audit("impersonation.ended").await;
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].0, Some(owner_id));
    assert_eq!(ends[0].1["reason"], "ended");
}

#[tokio::test]
async fn only_people_within_your_reach_and_privileges() {
    let Some(db) = isolated("impersonation_rules").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let base = ["org:read", "crm:read", "crm:manage"];
    let admin = s
        .person(
            "Avery",
            &["org:read", "crm:read", "crm:manage", "user:impersonate"],
            s.acme,
            true,
        )
        .await;
    let admin_email = s.email_of(admin).await;
    let admin_cookie = huxley_testkit::sign_in(&s.app, &admin_email, PASSWORD).await;

    let peer = s.person("Pia", &base, s.acme, false).await;
    let elsewhere = s.person("Gus", &base, s.globex, false).await;
    let stronger = s
        .person(
            "Vic",
            &["org:read", "crm:read", "vault:reveal"],
            s.acme,
            false,
        )
        .await;
    let nobody = s.person("Nell", &[], s.acme, false).await;
    let plain = s.person("Rae", &base, s.acme, false).await;
    let plain_email = s.email_of(plain).await;
    let plain_cookie = huxley_testkit::sign_in(&s.app, &plain_email, PASSWORD).await;

    for (target, why) in [
        (elsewhere, "roles at an organization out of reach"),
        (stronger, "a permission the admin doesn't hold"),
        (nobody, "no roles: needs it at the root"),
    ] {
        let r = s
            .impersonate(
                &admin_cookie,
                &admin_email,
                json!({ "userId": target }),
                REASON,
            )
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{why}: {}", r.body);
        assert!(
            r.body["type"]
                .as_str()
                .unwrap()
                .ends_with("impersonation-refused"),
            "{why}: {}",
            r.body
        );
    }
    // Without the permission at all.
    let r = s
        .impersonate(
            &plain_cookie,
            &plain_email,
            json!({ "userId": peer }),
            REASON,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.body);

    let ok = s
        .impersonate(
            &admin_cookie,
            &admin_email,
            json!({ "userId": peer }),
            REASON,
        )
        .await;
    assert_eq!(ok.status, StatusCode::CREATED, "{}", ok.body);
    let imp = ok.cookies[0].clone();
    let both = format!("{admin_cookie}; {imp}");
    assert_eq!(
        s.call(&both, "GET", "/api/v1/auth/me", Value::Null)
            .await
            .body["id"],
        json!(peer)
    );
    // Someone else's session can't use it.
    let theirs = format!("{plain_cookie}; {imp}");
    let r = s.call(&theirs, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // Pia gets a permission Avery lacks: the impersonation ends.
    let role = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/roles",
            json!({ "name": "Vault", "permissions": ["vault:read"] }),
        )
        .await;
    let granted = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/role-assignments",
            json!({ "userId": peer, "roleId": role.body["id"], "orgId": s.acme, "inherit": false }),
        )
        .await;
    assert_eq!(granted.status, StatusCode::CREATED, "{}", granted.body);
    let r = s.call(&both, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.body);
    let ends = s.audit("impersonation.ended").await;
    assert_eq!(ends.last().unwrap().1["reason"], "revoked");

    // Signing out while impersonating ends both.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("DELETE FROM role_assignments WHERE user_id = $1 AND role_id = $2")
        .bind(peer)
        .bind(Uuid::parse_str(role.body["id"].as_str().unwrap()).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let again = s
        .impersonate(
            &admin_cookie,
            &admin_email,
            json!({ "userId": peer }),
            REASON,
        )
        .await;
    assert_eq!(again.status, StatusCode::CREATED, "{}", again.body);
    let both = format!("{admin_cookie}; {}", again.cookies[0]);
    let out = s
        .call(&both, "POST", "/api/v1/auth/logout", Value::Null)
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert_eq!(
        s.audit("impersonation.ended").await.last().unwrap().1["reason"],
        "signed_out"
    );
    let r = s
        .call(&admin_cookie, "GET", "/api/v1/auth/me", Value::Null)
        .await;
    assert_eq!(
        r.status,
        StatusCode::UNAUTHORIZED,
        "the admin's session ended too"
    );
}

#[tokio::test]
async fn owner_opens_the_portal_as_a_contact_read_only() {
    let Some(db) = isolated("impersonation_portal").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let contact = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/orgs/{}/contacts", s.acme),
            json!({ "firstName": "Ada", "lastName": "Client", "email": "ada@acme.example" }),
        )
        .await;
    let invited = s
        .call(
            &s.owner,
            "POST",
            &format!(
                "/api/v1/contacts/{}/portal-access",
                contact.body["id"].as_str().unwrap()
            ),
            json!({ "role": "client_admin" }),
        )
        .await;
    assert_eq!(invited.status, StatusCode::CREATED, "{}", invited.body);
    let account = invited.body["account"]["id"].clone();

    // Not until they're active.
    let early = s
        .impersonate(
            &s.owner,
            &s.owner_email,
            json!({ "portalAccountId": account }),
            REASON,
        )
        .await;
    assert_eq!(early.status, StatusCode::FORBIDDEN, "{}", early.body);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE portal_accounts SET status = 'active' WHERE id = $1")
        .bind(Uuid::parse_str(account.as_str().unwrap()).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let started = s
        .impersonate(
            &s.owner,
            &s.owner_email,
            json!({ "portalAccountId": account }),
            REASON,
        )
        .await;
    assert_eq!(started.status, StatusCode::CREATED, "{}", started.body);
    assert!(started.cookies.is_empty(), "no staff cookie for the portal");
    let url = started.body["portalUrl"].as_str().unwrap();
    let token = url
        .strip_prefix("https://portal.example.com/auth/impersonate?token=")
        .expect("the portal's link");

    let opened = s
        .call(
            "",
            "POST",
            "/api/portal/v1/auth/impersonate",
            json!({ "token": token }),
        )
        .await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
    assert_eq!(opened.body["impersonatedBy"], "Olive Owner");
    assert_eq!(opened.body["mfaSetupRequired"], false);
    let portal = opened.cookies[0].clone();
    // Once only.
    let twice = s
        .call(
            "",
            "POST",
            "/api/portal/v1/auth/impersonate",
            json!({ "token": token }),
        )
        .await;
    assert_eq!(twice.status, StatusCode::UNAUTHORIZED);

    let me = s
        .call(&portal, "GET", "/api/portal/v1/me", Value::Null)
        .await;
    assert_eq!(me.status, StatusCode::OK, "{}", me.body);
    assert_eq!(me.body["name"], "Ada Client");
    assert_eq!(me.body["impersonatedBy"], "Olive Owner");
    // Read-only.
    let write = s
        .call(
            &portal,
            "POST",
            "/api/portal/v1/tickets",
            json!({ "subject": "As Ada", "description": "no" }),
        )
        .await;
    assert_eq!(write.status, StatusCode::FORBIDDEN, "{}", write.body);
    assert!(
        write.body["type"]
            .as_str()
            .unwrap()
            .ends_with("impersonation-blocked"),
        "{}",
        write.body
    );

    // Audited for Acme, as the owner's.
    let owner_id = s.owner_id().await;
    let opened_audit = s.audit("impersonation.portal_opened").await;
    assert_eq!(opened_audit.len(), 1);
    assert_eq!(opened_audit[0].0, Some(owner_id));

    // Signing out of the portal ends it.
    let out = s
        .call(&portal, "POST", "/api/portal/v1/auth/logout", Value::Null)
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    let ends = s.audit("impersonation.ended").await;
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].0, Some(owner_id));
    let gone = s
        .call(&portal, "GET", "/api/portal/v1/me", Value::Null)
        .await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED);

    // Losing portal:impersonate at Acme ends it on the next request.
    let open_portal = async || {
        let again = s
            .impersonate(
                &s.owner,
                &s.owner_email,
                json!({ "portalAccountId": account }),
                REASON,
            )
            .await;
        assert_eq!(again.status, StatusCode::CREATED, "{}", again.body);
        let token = again.body["portalUrl"]
            .as_str()
            .unwrap()
            .rsplit_once("token=")
            .unwrap()
            .1
            .to_owned();
        let opened = s
            .call(
                "",
                "POST",
                "/api/portal/v1/auth/impersonate",
                json!({ "token": token }),
            )
            .await;
        assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
        opened.cookies[0].clone()
    };
    let portal = open_portal().await;
    let set_inherit = async |on: bool| {
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        sqlx::query("UPDATE role_assignments SET inherit = $2 WHERE user_id = $1")
            .bind(owner_id)
            .bind(on)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    set_inherit(false).await;
    let revoked = s
        .call(&portal, "GET", "/api/portal/v1/me", Value::Null)
        .await;
    assert_eq!(revoked.status, StatusCode::UNAUTHORIZED, "{}", revoked.body);
    let ends = s.audit("impersonation.ended").await;
    assert_eq!(ends.len(), 2);
    assert_eq!(ends[1].1["reason"], "revoked", "{}", ends[1].1);
    set_inherit(true).await;

    // Ending the owner's staff session ends a portal impersonation too.
    let portal = open_portal().await;
    let out = s
        .call(&s.owner, "POST", "/api/v1/auth/logout", Value::Null)
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    let gone = s
        .call(&portal, "GET", "/api/portal/v1/me", Value::Null)
        .await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn picker_active_list_force_end_and_audit_filters() {
    let Some(db) = isolated("impersonation_followups").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let owner_id = s.owner_id().await;
    let base = ["org:read", "crm:read", "crm:manage"];
    // A scoped admin: `user:impersonate` without `user:read` (sc-329).
    let admin = s
        .person(
            "Avery",
            &["org:read", "crm:read", "crm:manage", "user:impersonate"],
            s.acme,
            true,
        )
        .await;
    let admin_email = s.email_of(admin).await;
    let admin_cookie = huxley_testkit::sign_in(&s.app, &admin_email, PASSWORD).await;
    let peer = s.person("Pia", &base, s.acme, false).await;
    let elsewhere = s.person("Gus", &base, s.globex, false).await;
    let stronger = s
        .person("Vic", &["org:read", "vault:reveal"], s.acme, false)
        .await;
    let plain = s.person("Rae", &base, s.acme, false).await;
    let plain_cookie = huxley_testkit::sign_in(&s.app, &s.email_of(plain).await, PASSWORD).await;

    // The users page needs `user:read`; the picker doesn't, and lists only
    // people within reach.
    let users = s
        .call(&admin_cookie, "GET", "/api/v1/users", Value::Null)
        .await;
    assert_eq!(users.status, StatusCode::FORBIDDEN, "{}", users.body);
    let picked = s
        .call(
            &admin_cookie,
            "GET",
            "/api/v1/impersonation/candidates",
            Value::Null,
        )
        .await;
    assert_eq!(picked.status, StatusCode::OK, "{}", picked.body);
    let ids: Vec<Value> = picked
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].clone())
        .collect();
    assert!(ids.contains(&json!(peer)), "{}", picked.body);
    assert!(ids.contains(&json!(plain)), "{}", picked.body);
    for out in [elsewhere, stronger, admin, owner_id] {
        assert!(!ids.contains(&json!(out)), "{out}: {}", picked.body);
    }
    let searched = s
        .call(
            &admin_cookie,
            "GET",
            "/api/v1/impersonation/candidates?q=pi",
            Value::Null,
        )
        .await;
    assert_eq!(
        searched.body.as_array().unwrap().len(),
        1,
        "{}",
        searched.body
    );
    let r = s
        .call(
            &plain_cookie,
            "GET",
            "/api/v1/impersonation/candidates",
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Start one; it's in the admin's list and the owner's.
    let started = s
        .impersonate(
            &admin_cookie,
            &admin_email,
            json!({ "userId": peer }),
            REASON,
        )
        .await;
    assert_eq!(started.status, StatusCode::CREATED, "{}", started.body);
    let imp_id = started.body["id"].as_str().unwrap().to_owned();
    let both = format!("{admin_cookie}; {}", started.cookies[0]);
    // A change made under it, for the audit filters.
    let contact = s
        .call(
            &both,
            "POST",
            &format!("/api/v1/orgs/{}/contacts", s.acme),
            json!({ "firstName": "Pat", "lastName": "Client" }),
        )
        .await;
    assert_eq!(contact.status, StatusCode::CREATED, "{}", contact.body);
    let mine = s
        .call(
            &admin_cookie,
            "GET",
            "/api/v1/impersonation/active",
            Value::Null,
        )
        .await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.body);
    assert_eq!(mine.body["everyone"], false);
    assert_eq!(mine.body["items"][0]["id"], json!(imp_id));
    assert_eq!(mine.body["items"][0]["targetName"], "Pia");
    let all = s
        .call(&s.owner, "GET", "/api/v1/impersonation/active", Value::Null)
        .await;
    assert_eq!(all.body["everyone"], true, "{}", all.body);
    assert_eq!(all.body["items"].as_array().unwrap().len(), 1);
    assert_eq!(all.body["items"][0]["adminName"], "Avery");
    // Nobody else sees or ends it.
    let r = s
        .call(
            &plain_cookie,
            "GET",
            "/api/v1/impersonation/active",
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = s
        .call(
            &plain_cookie,
            "POST",
            &format!("/api/v1/impersonation/{imp_id}/end"),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Not while impersonating.
    let r = s
        .call(&both, "GET", "/api/v1/impersonation/active", Value::Null)
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.body);

    // The owner forces it to end: the admin is back in their own session.
    let r = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/impersonation/{imp_id}/end"),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.body);
    let r = s.call(&both, "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{}", r.body);
    let (actor, details) = s.audit("impersonation.ended").await.pop().unwrap();
    assert_eq!(actor, Some(owner_id));
    assert_eq!(details["reason"], "forced");
    assert_eq!(details["adminId"], json!(admin));
    let gone = s
        .call(&s.owner, "GET", "/api/v1/impersonation/active", Value::Null)
        .await;
    assert_eq!(gone.body["items"], json!([]));
    // Again: nothing to do.
    let r = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/impersonation/{imp_id}/end"),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    // The audit log finds the impersonation's events by its id, and by
    // whom it was for.
    let actions = |body: &Value| -> Vec<String> {
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["action"].as_str().unwrap().to_owned())
            .collect()
    };
    let by_id = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/audit?impersonationId={imp_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(by_id.status, StatusCode::OK, "{}", by_id.body);
    let found = actions(&by_id.body);
    for action in [
        "impersonation.started",
        "impersonation.request",
        "impersonation.ended",
    ] {
        assert!(found.contains(&action.to_owned()), "{found:?}");
    }
    let for_peer = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/audit?onBehalfOf={peer}"),
            Value::Null,
        )
        .await;
    assert_eq!(actions(&for_peer.body), found, "{}", for_peer.body);
    let under = s
        .call(
            &s.owner,
            "GET",
            "/api/v1/audit?impersonated=true",
            Value::Null,
        )
        .await;
    for e in under.body["items"].as_array().unwrap() {
        assert_eq!(e["details"]["impersonation"]["id"], json!(imp_id), "{e}");
        assert_eq!(e["actorId"], json!(admin), "{e}");
        assert_eq!(e["onBehalfOfName"], "Pia", "{e}");
    }
    assert_ne!(under.body["items"], json!([]));
    let other = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/audit?onBehalfOf={elsewhere}"),
            Value::Null,
        )
        .await;
    assert_eq!(other.body["items"], json!([]));

    // The export takes the same filters, so it matches the filtered view
    // (sc-343). It lists oldest first; the export's own record (made before
    // it streams) isn't an impersonation's, so it's left out.
    let newest_first = |mut v: Vec<String>| {
        v.reverse();
        v
    };
    assert_eq!(
        newest_first(
            s.exported(&s.owner, &format!("impersonationId={imp_id}"))
                .await
        ),
        found
    );
    assert_eq!(
        newest_first(s.exported(&s.owner, &format!("onBehalfOf={peer}")).await),
        found
    );
    assert_eq!(
        newest_first(s.exported(&s.owner, "impersonated=true").await),
        actions(&under.body)
    );
    assert_eq!(
        s.exported(&s.owner, &format!("onBehalfOf={elsewhere}"))
            .await,
        Vec::<String>::new()
    );
    // Unfiltered, it has more than that.
    assert!(s.exported(&s.owner, "").await.len() > found.len());
    // And what was exported is recorded with the filters.
    let recorded = s.audit("audit.exported").await;
    assert!(
        recorded
            .iter()
            .any(|(_, d)| d["impersonationId"] == json!(imp_id)),
        "{recorded:?}"
    );
}
