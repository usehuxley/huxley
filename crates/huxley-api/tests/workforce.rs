//! The `workforce` module's API against a real PostgreSQL (design doc
//! §8.15): the catalogs, people's skills and certifications, requirements,
//! who fits work, and certification expiry events.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

mod support;

const PASSWORD: &str = "workforce api passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    owner: String,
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
    Some(setup_with(pools().await?).await)
}

async fn setup_with(pools: TestPools) -> Setup {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(&pools).await;
    // The module is instance-wide: switch it on (other tests may have too).
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "servicedesk", "workforce"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Wf MSP").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    Setup {
        pools,
        app,
        provider,
        owner,
    }
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("desk").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Desk User", PASSWORD)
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

async fn login(app: &axum::Router, email: &str) -> String {
    huxley_testkit::sign_in(app, email, PASSWORD).await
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

    async fn ok(&self, cookie: &str, method: &str, uri: &str, body: Option<Value>) -> Value {
        let (status, value) = self.call(cookie, method, uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {value}");
        value
    }
}

fn field(problem: &Value) -> String {
    problem["errors"][0]["pointer"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The signed-in user's id.
async fn me(s: &Setup, cookie: &str) -> String {
    s.ok(cookie, "GET", "/api/v1/auth/me", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // who reads and who keeps them
async fn catalogs_are_kept_by_managers() {
    let Some(s) = setup().await else { return };
    let name = unique("Exchange Online");
    let skill = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/skills",
            Some(json!({ "name": name, "category": "Microsoft 365" })),
        )
        .await;
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/workforce/skills",
            Some(json!({ "name": name.to_uppercase() })),
        )
        .await;
    assert_eq!(
        (status, field(&problem)),
        (StatusCode::UNPROCESSABLE_ENTITY, "/name".into())
    );
    let url = format!("/api/v1/workforce/skills/{}", skill["id"].as_str().unwrap());
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &url,
            Some(json!({ "name": "x", "version": 99 })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let cert = s
        .ok(&s.owner, "POST", "/api/v1/workforce/certifications",
            Some(json!({ "vendor": "Microsoft", "name": unique("Azure Administrator"), "code": "AZ-104", "validityMonths": 12 })))
        .await;
    assert_eq!(
        (cert["validityMonths"].clone(), cert["holders"].clone()),
        (json!(12), json!(0))
    );
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/workforce/certifications",
            Some(json!({ "vendor": "X", "name": "Y", "validityMonths": 0 })),
        )
        .await;
    assert_eq!(
        (status, field(&problem)),
        (StatusCode::UNPROCESSABLE_ENTITY, "/validityMonths".into())
    );

    // A technician at a client doesn't: people are the MSP's staff.
    let client = org(
        &s.pools,
        s.provider,
        huxley_orgs::OrgKind::Client,
        "Wf client",
    )
    .await;
    let client_tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", client))).await.1,
    )
    .await;
    let (status, _) = s
        .call(&client_tech, "GET", "/api/v1/workforce/skills", None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A technician at a provider reads, but doesn't keep the catalogs.
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let skills = s.ok(&tech, "GET", "/api/v1/workforce/skills", None).await;
    assert!(
        skills
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["id"] == skill["id"])
    );
    let (status, _) = s
        .call(
            &tech,
            "POST",
            "/api/v1/workforce/skills",
            Some(json!({ "name": unique("Mine") })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A skill requirement needs a level.
    let target = format!(
        "/api/v1/workforce/requirements/ticket_type/{}",
        Uuid::now_v7()
    );
    let (status, problem) = s
        .call(
            &s.owner,
            "PUT",
            &target,
            Some(json!([{ "skillId": skill["id"] }])),
        )
        .await;
    assert_eq!(
        (status, field(&problem)),
        (StatusCode::UNPROCESSABLE_ENTITY, "/minLevel".into())
    );
    assert_eq!(
        s.call(&s.owner, "DELETE", &url, None).await.0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn people_assess_their_skills_and_managers_verify() {
    let Some(s) = setup().await else { return };
    let skill = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/skills",
            Some(json!({ "name": unique("Firewalls") })),
        )
        .await;
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let tech_id = me(&s, &tech).await;
    let other = user(&s.pools, Some(("technician", s.provider))).await.0;
    let skill_url = |who: &str| {
        format!(
            "/api/v1/workforce/people/{who}/skills/{}",
            skill["id"].as_str().unwrap()
        )
    };

    // My own level: self-assessed; I can't verify it, or change someone else's.
    let p = s
        .ok(
            &tech,
            "PUT",
            &skill_url(&tech_id),
            Some(json!({ "level": 3 })),
        )
        .await;
    assert_eq!(
        (
            p["skills"][0]["level"].clone(),
            p["skills"][0]["verifiedBy"].clone()
        ),
        (json!(3), Value::Null)
    );
    let (status, problem) = s
        .call(
            &tech,
            "PUT",
            &skill_url(&tech_id),
            Some(json!({ "level": 4, "verified": true })),
        )
        .await;
    assert_eq!(
        (status, field(&problem)),
        (StatusCode::UNPROCESSABLE_ENTITY, "/verified".into())
    );
    let (status, _) = s
        .call(
            &tech,
            "PUT",
            &skill_url(&other.to_string()),
            Some(json!({ "level": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, problem) = s
        .call(
            &tech,
            "PUT",
            &skill_url(&tech_id),
            Some(json!({ "level": 5 })),
        )
        .await;
    assert_eq!(
        (status, field(&problem)),
        (StatusCode::UNPROCESSABLE_ENTITY, "/level".into())
    );

    // A manager verifies it; my next change makes it self-assessed again.
    let p = s
        .ok(
            &s.owner,
            "PUT",
            &skill_url(&tech_id),
            Some(json!({ "level": 3, "verified": true })),
        )
        .await;
    assert_eq!(p["skills"][0]["verifiedBy"], "Desk User");
    assert!(p["skills"][0]["verifiedOn"].is_string());
    let p = s
        .ok(
            &tech,
            "PUT",
            &skill_url(&tech_id),
            Some(json!({ "level": 4 })),
        )
        .await;
    assert_eq!(p["skills"][0]["verifiedBy"], Value::Null);
}

#[tokio::test]
async fn people_keep_their_certifications() {
    let Some(s) = setup().await else { return };
    let cert = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/certifications",
            Some(json!({ "vendor": "Cisco", "name": unique("CCNA"), "validityMonths": 36 })),
        )
        .await;
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let tech_id = me(&s, &tech).await;
    // Certifications: expiry from the validity; dates are checked.
    let certs = format!("/api/v1/workforce/people/{tech_id}/certifications");
    let p = s
        .ok(&tech, "POST", &certs, Some(json!({ "certificationId": cert["id"], "earnedOn": "2025-03-01", "credentialId": "CSCO123" })))
        .await;
    let held = p["certifications"][0].clone();
    assert_eq!(
        (
            held["earnedOn"].as_str(),
            held["expiresOn"].as_str(),
            held["state"].as_str()
        ),
        (Some("2025-03-01"), Some("2028-03-01"), Some("valid"))
    );
    for (body, pointer) in [
        (
            json!({ "certificationId": cert["id"], "earnedOn": "March 2025" }),
            "/earnedOn",
        ),
        (
            json!({ "certificationId": cert["id"], "earnedOn": "2025-02-30" }),
            "/earnedOn",
        ),
        (
            json!({ "certificationId": cert["id"], "earnedOn": "2025-03-01", "expiresOn": "2024-01-01" }),
            "/expiresOn",
        ),
        (
            json!({ "certificationId": cert["id"], "earnedOn": "2025-03-01", "verifyUrl": "http://x" }),
            "/verifyUrl",
        ),
        (
            json!({ "certificationId": Uuid::now_v7(), "earnedOn": "2025-03-01" }),
            "/certificationId",
        ),
    ] {
        let (status, problem) = s.call(&tech, "POST", &certs, Some(body.clone())).await;
        assert_eq!(
            (status, field(&problem)),
            (StatusCode::UNPROCESSABLE_ENTITY, pointer.into()),
            "{body}"
        );
    }
    // An old one has expired; renewing it makes it valid.
    let p = s
        .ok(
            &tech,
            "PUT",
            &format!("{certs}/{}", held["id"].as_str().unwrap()),
            Some(json!({ "earnedOn": "2020-01-01", "expiresOn": "2021-01-01" })),
        )
        .await;
    assert_eq!(p["certifications"][0]["state"], "expired");
    let summary = s.ok(&tech, "GET", "/api/v1/workforce/people", None).await;
    let mine = summary
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["userId"] == json!(tech_id))
        .unwrap();
    // An expired certification isn't counted as held.
    assert_eq!(
        (mine["skills"].clone(), mine["certifications"].clone()),
        (json!(0), json!(0))
    );
}

#[tokio::test]
async fn requirements_rank_who_fits_the_work() {
    let Some(s) = setup().await else { return };
    let skill = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/skills",
            Some(json!({ "name": unique("Intune") })),
        )
        .await;
    let cert = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/certifications",
            Some(json!({ "vendor": "Microsoft", "name": unique("MD-102") })),
        )
        .await;
    let queue = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/queues",
            Some(json!({ "orgId": s.provider, "name": unique("Endpoints") })),
        )
        .await;
    let qid = queue["id"].as_str().unwrap();
    let url = format!("/api/v1/workforce/requirements/queue/{qid}");
    let reqs = s
        .ok(
            &s.owner,
            "PUT",
            &url,
            Some(json!([
                { "skillId": skill["id"], "minLevel": 3 },
                { "certificationId": cert["id"] }
            ])),
        )
        .await;
    assert_eq!(reqs.as_array().unwrap().len(), 2);
    assert_eq!(reqs[0]["certificationId"], cert["id"]);

    // Ana: certified, expert; Ben: not certified, working level; Cy: nothing.
    let (ana, ben, cy) = (
        user(&s.pools, Some(("technician", s.provider))).await.0,
        user(&s.pools, Some(("technician", s.provider))).await.0,
        user(&s.pools, Some(("technician", s.provider))).await.0,
    );
    let level = |who: Uuid, n: i64| {
        let s = &s;
        let path = format!(
            "/api/v1/workforce/people/{who}/skills/{}",
            skill["id"].as_str().unwrap()
        );
        async move {
            s.ok(&s.owner, "PUT", &path, Some(json!({ "level": n })))
                .await
        }
    };
    level(ana, 4).await;
    level(ben, 2).await;
    s.ok(
        &s.owner,
        "POST",
        &format!("/api/v1/workforce/people/{ana}/certifications"),
        Some(json!({ "certificationId": cert["id"], "earnedOn": "2026-01-01" })),
    )
    .await;
    let fits = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/workforce/fit?queueId={qid}"),
            None,
        )
        .await;
    let ours: Vec<&Value> = fits
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| [ana, ben, cy].iter().any(|u| f["userId"] == json!(u)))
        .collect();
    assert_eq!(
        ours.iter().map(|f| f["userId"].clone()).collect::<Vec<_>>(),
        [json!(ana), json!(ben), json!(cy)]
    );
    assert_eq!(
        (ours[0]["qualified"].clone(), ours[0]["skillMatch"].clone()),
        (json!(true), json!(1.0))
    );
    assert_eq!(ours[1]["qualified"], false);
    assert!((ours[1]["skillMatch"].as_f64().unwrap() - 2.0 / 3.0).abs() < 1e-9);
    assert_eq!(ours[2]["missing"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn expiring_and_expired_certifications_are_announced_once() {
    let Some(s) = setup().await else { return };
    let cert = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/certifications",
            Some(json!({ "vendor": "CompTIA", "name": unique("Security+") })),
        )
        .await;
    let who = user(&s.pools, Some(("technician", s.provider))).await.0;
    let soon = (time::OffsetDateTime::now_utc() + time::Duration::days(10))
        .date()
        .to_string();
    let p = s
        .ok(&s.owner, "POST", &format!("/api/v1/workforce/people/{who}/certifications"),
            Some(json!({ "certificationId": cert["id"], "earnedOn": "2023-01-01", "expiresOn": soon })))
        .await;
    assert_eq!(p["certifications"][0]["state"], "expiring");
    let held = Uuid::parse_str(p["certifications"][0]["id"].as_str().unwrap()).unwrap();

    let events = async |pools: &TestPools| -> Vec<String> {
        let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
        huxley_workforce::requirements::announce_expiring(&mut tx, 30)
            .await
            .unwrap();
        huxley_workforce::requirements::sweep(&mut tx)
            .await
            .unwrap();
        let found = sqlx::query_scalar(
            "SELECT event_type FROM events_outbox WHERE payload->>'held_id' = $1 ORDER BY occurred_at, id",
        )
        .bind(held.to_string())
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        found
    };
    // The sweep alone announces only expired ones: how far ahead to warn is
    // the reminder workflow's (`core.workforce.expiring_certifications`).
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_workforce::requirements::sweep(&mut tx)
        .await
        .unwrap();
    let none: i64 =
        sqlx::query_scalar("SELECT count(*) FROM events_outbox WHERE payload->>'held_id' = $1")
            .bind(held.to_string())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(none, 0);
    tx.commit().await.unwrap();
    assert_eq!(events(&s.pools).await, ["certification.expiring"]);
    assert_eq!(events(&s.pools).await, ["certification.expiring"]);
    // Past its expiry: announced as expired, once.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE wf_user_certifications SET expires_on = current_date - 1 WHERE id = $1")
        .bind(held)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        events(&s.pools).await,
        ["certification.expiring", "certification.expired"]
    );
    assert_eq!(events(&s.pools).await.len(), 2);
}

#[tokio::test]
async fn schedules_are_checked_and_kept_by_their_owner() {
    let Some(s) = setup().await else { return };
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let me_id = me(&s, &tech).await;
    let url = format!("/api/v1/workforce/people/{me_id}/schedule");
    assert_eq!(s.ok(&tech, "GET", &url, None).await, Value::Null);
    let set = s
        .ok(
            &tech,
            "PUT",
            &url,
            Some(json!({ "timezone": "Europe/London", "hours": { "mon": [["08:00", "16:00"]] } })),
        )
        .await;
    assert_eq!(set["hours"], json!({ "mon": [["08:00", "16:00"]] }));
    for (body, pointer) in [
        (
            json!({ "timezone": "Mars/Olympus", "hours": { "mon": [["08:00", "16:00"]] } }),
            "/timezone",
        ),
        (json!({ "timezone": "UTC", "hours": {} }), "/hours"),
    ] {
        let (status, problem) = s.call(&tech, "PUT", &url, Some(body.clone())).await;
        assert_eq!(
            (status, field(&problem)),
            (StatusCode::UNPROCESSABLE_ENTITY, pointer.into()),
            "{body}"
        );
    }
    // Someone else's: a manager's to set.
    let other = user(&s.pools, Some(("technician", s.provider))).await.0;
    let theirs = format!("/api/v1/workforce/people/{other}/schedule");
    let (status, _) = s
        .call(
            &tech,
            "PUT",
            &theirs,
            Some(json!({ "timezone": "UTC", "hours": { "tue": [["09:00", "17:00"]] } })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    s.ok(
        &s.owner,
        "PUT",
        &theirs,
        Some(json!({ "timezone": "UTC", "hours": { "tue": [["09:00", "17:00"]] } })),
    )
    .await;
    assert_eq!(
        s.ok(&tech, "PUT", &url, Some(Value::Null)).await,
        Value::Null
    );
}

#[tokio::test]
async fn time_off_requests_are_checked() {
    let Some(s) = setup().await else { return };
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let me_id = me(&s, &tech).await;
    let ask = format!("/api/v1/workforce/people/{me_id}/time-off");
    for (body, pointer) in [
        (
            json!({ "startsOn": "2026-12-24", "endsOn": "2026-12-20", "kind": "vacation" }),
            "/endsOn",
        ),
        (
            json!({ "startsOn": "2026-12-24", "endsOn": "2026-12-31", "kind": "nap" }),
            "/kind",
        ),
        (
            json!({ "startsOn": "24/12/2026", "endsOn": "2026-12-31", "kind": "vacation" }),
            "/startsOn",
        ),
    ] {
        let (status, problem) = s.call(&tech, "POST", &ask, Some(body.clone())).await;
        assert_eq!(
            (status, field(&problem)),
            (StatusCode::UNPROCESSABLE_ENTITY, pointer.into()),
            "{body}"
        );
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // requested, seen, decided, cancelled
async fn time_off_is_requested_decided_and_cancelled() {
    let Some(s) = setup().await else { return };
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let me_id = me(&s, &tech).await;
    let ask = format!("/api/v1/workforce/people/{me_id}/time-off");
    let t = s
        .ok(&tech, "POST", &ask, Some(json!({ "startsOn": "2099-12-24", "endsOn": "2099-12-31", "kind": "vacation", "note": "Family" })))
        .await;
    assert_eq!(t["status"], "requested");
    let id = t["id"].as_str().unwrap();
    // I can't decide my own; a manager can, once.
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("/api/v1/workforce/time-off/{id}/decision"),
            Some(json!({ "approve": true })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let t = s
        .ok(
            &s.owner,
            "POST",
            &format!("/api/v1/workforce/time-off/{id}/decision"),
            Some(json!({ "approve": true, "note": "Enjoy" })),
        )
        .await;
    assert_eq!(
        (t["status"].as_str(), t["decidedBy"].as_str()),
        (Some("approved"), Some("Desk User"))
    );
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/workforce/time-off/{id}/decision"),
            Some(json!({ "approve": false })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Why I'm away is mine and managers' to see: a colleague who reads the
    // workforce sees the dates, not the reason.
    let colleague = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let mine = format!("/api/v1/workforce/time-off?userId={me_id}");
    let theirs = s.ok(&colleague, "GET", &mine, None).await;
    assert_eq!(
        (
            theirs[0]["kind"].as_str(),
            theirs[0]["note"].as_str(),
            theirs[0]["decisionNote"].as_str()
        ),
        (Some("private"), Some(""), Some("")),
        "{theirs}"
    );
    assert_eq!(theirs[0]["startsOn"], "2099-12-24");
    let own = s.ok(&tech, "GET", &mine, None).await;
    assert_eq!(
        (own[0]["kind"].as_str(), own[0]["note"].as_str()),
        (Some("vacation"), Some("Family"))
    );
    let managed = s.ok(&s.owner, "GET", &mine, None).await;
    assert_eq!(managed[0]["kind"], "vacation");
    // Mine to cancel; then it's gone from the approved list.
    let t = s
        .ok(
            &tech,
            "POST",
            &format!("/api/v1/workforce/time-off/{id}/cancel"),
            None,
        )
        .await;
    assert_eq!(t["status"], "cancelled");
    let listed = s
        .ok(
            &tech,
            "GET",
            &format!("/api/v1/workforce/time-off?userId={me_id}&status=approved"),
            None,
        )
        .await;
    assert_eq!(listed, json!([]));

    // A manager booking someone's time off approves it at once; events follow.
    let booked = s
        .ok(
            &s.owner,
            "POST",
            &ask,
            Some(json!({ "startsOn": "2099-08-01", "endsOn": "2099-08-01", "kind": "training" })),
        )
        .await;
    assert_eq!(booked["status"], "approved");
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM events_outbox WHERE payload->>'time_off_id' = ANY($1) ORDER BY occurred_at, id",
    )
    .bind(vec![id.to_owned(), booked["id"].as_str().unwrap().to_owned()])
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        events,
        [
            "time_off.requested",
            "time_off.approved",
            "time_off.cancelled",
            "time_off.approved"
        ]
    );
}

/// sc-364: time off cancelled while a workflow waits on its approval:
/// the approval is cancelled, and its run stops.
#[tokio::test]
async fn cancelling_time_off_cancels_its_approval() {
    let Some(s) = setup().await else { return };
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await.1,
    )
    .await;
    let me_id = me(&s, &tech).await;
    let manager: Uuid = sqlx::query_scalar("SELECT id FROM users ORDER BY created_at LIMIT 1")
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    let t = s
        .ok(
            &tech,
            "POST",
            &format!("/api/v1/workforce/people/{me_id}/time-off"),
            Some(json!({ "startsOn": "2099-11-02", "endsOn": "2099-11-03", "kind": "vacation" })),
        )
        .await;
    let id: Uuid = t["id"].as_str().unwrap().parse().unwrap();
    let workflow = format!(
        "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: {{ key: decide-time-off, name: Decide time off }}\n\
         spec:\n  triggers:\n    - type: event\n      event: time_off.requested\n  steps:\n\
         \x20   - id: review\n      type: approval\n      title: Time off\n      approvers: [\"user:{manager}\"]\n\
         \x20   - id: decide\n      type: core.time_off.decide\n      with:\n\
         \x20       time_off_id: \"{{{{ inputs.time_off_id }}}}\"\n        approval: review\n"
    );
    let (engine, _) = support::engine(&s.pools);
    // The event is about the person.
    let person: Uuid = me_id.parse().unwrap();
    let run =
        support::start_on_latest_event(&engine, s.provider, &workflow, person, &s.pools.owner)
            .await
            .expect("time_off.requested");
    support::waiting(&engine, &s.pools.owner, run).await;
    let t = s
        .ok(
            &tech,
            "POST",
            &format!("/api/v1/workforce/time-off/{id}/cancel"),
            None,
        )
        .await;
    assert_eq!(t["status"], "cancelled");
    let (status, _) = support::settle(&engine, &s.pools.owner, run).await;
    assert_eq!(status, huxley_engine::RunStatus::Cancelled);
    let approval: String =
        sqlx::query_scalar("SELECT status::text FROM approvals WHERE run_id = $1")
            .bind(run)
            .fetch_one(&s.pools.owner)
            .await
            .unwrap();
    assert_eq!(approval, "cancelled");
}

#[tokio::test]
async fn fit_puts_available_people_first() {
    let Some(s) = setup().await else { return };
    let skill = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/skills",
            Some(json!({ "name": unique("Backups") })),
        )
        .await;
    let queue = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/queues",
            Some(json!({ "orgId": s.provider, "name": unique("Backups") })),
        )
        .await;
    let qid = queue["id"].as_str().unwrap();
    s.ok(
        &s.owner,
        "PUT",
        &format!("/api/v1/workforce/requirements/queue/{qid}"),
        Some(json!([{ "skillId": skill["id"], "minLevel": 2 }])),
    )
    .await;
    // All three know backups; the expert is away, the proficient one is off shift.
    let (away, off, here) = (
        user(&s.pools, Some(("technician", s.provider))).await.0,
        user(&s.pools, Some(("technician", s.provider))).await.0,
        user(&s.pools, Some(("technician", s.provider))).await.0,
    );
    for (who, level) in [(away, 4), (off, 3), (here, 2)] {
        s.ok(
            &s.owner,
            "PUT",
            &format!(
                "/api/v1/workforce/people/{who}/skills/{}",
                skill["id"].as_str().unwrap()
            ),
            Some(json!({ "level": level })),
        )
        .await;
    }
    // Monday 2026-11-30, 10:00 UTC.
    let at = "2026-11-30T10:00:00Z";
    s.ok(
        &s.owner,
        "POST",
        &format!("/api/v1/workforce/people/{away}/time-off"),
        Some(json!({ "startsOn": "2026-11-30", "endsOn": "2026-12-01", "kind": "sick" })),
    )
    .await;
    s.ok(
        &s.owner,
        "PUT",
        &format!("/api/v1/workforce/people/{off}/schedule"),
        Some(json!({ "timezone": "UTC", "hours": { "mon": [["13:00", "21:00"]] } })),
    )
    .await;
    let fits = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/workforce/fit?queueId={qid}&at={at}"),
            None,
        )
        .await;
    let ours: Vec<&Value> = fits
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| [away, off, here].iter().any(|u| f["userId"] == json!(u)))
        .collect();
    assert_eq!(ours[0]["userId"], json!(here));
    assert_eq!(ours[0]["available"], true);
    let reasons: Vec<(Value, Value)> = ours[1..]
        .iter()
        .map(|f| (f["userId"].clone(), f["unavailable"].clone()))
        .collect();
    assert!(
        reasons.contains(&(json!(away), json!("away"))),
        "{reasons:?}"
    );
    assert!(
        reasons.contains(&(json!(off), json!("off_hours"))),
        "{reasons:?}"
    );
    let (status, _) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/workforce/fit?queueId={qid}&at=noon"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn skill_gaps_show_thin_coverage_unqualified_work_and_expiring_certifications() {
    // Insights look at everything: a database of its own.
    let Some(db) = isolated("skill_gaps").await else {
        return;
    };
    let s = setup_with(db.pools.clone()).await;
    let cert = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/workforce/certifications",
            Some(json!({ "vendor": "Cisco", "name": "CCNA" })),
        )
        .await;
    let (ada, ada_email) = user(&s.pools, Some(("technician", s.provider))).await;
    let (bob, _) = user(&s.pools, Some(("technician", s.provider))).await;
    for (id, name) in [(ada, "Ada"), (bob, "Bob")] {
        sqlx::query("UPDATE users SET display_name = $2 WHERE id = $1")
            .bind(id)
            .bind(name)
            .execute(&s.pools.owner)
            .await
            .unwrap();
    }
    let queue = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/queues",
            Some(json!({ "orgId": s.provider, "name": "Network", "userIds": [ada, bob] })),
        )
        .await;
    let qid = queue["id"].as_str().unwrap();
    s.ok(
        &s.owner,
        "PUT",
        &format!("/api/v1/workforce/requirements/queue/{qid}"),
        Some(json!([{ "certificationId": cert["id"] }])),
    )
    .await;
    let soon = (time::OffsetDateTime::now_utc() + time::Duration::days(20))
        .date()
        .to_string();
    s.ok(
        &s.owner,
        "POST",
        &format!("/api/v1/workforce/people/{ada}/certifications"),
        Some(json!({ "certificationId": cert["id"], "earnedOn": "2024-01-01", "expiresOn": soon })),
    )
    .await;
    // Bob resolved one of the queue's tickets without the certification.
    let ticket = s
        .ok(&s.owner, "POST", "/api/v1/tickets", Some(json!({ "orgId": s.provider, "title": "Router", "queueId": qid, "assigneeUserId": bob })))
        .await;
    sqlx::query("UPDATE sd_tickets SET resolved_at = now() WHERE id = $1")
        .bind(Uuid::parse_str(ticket["id"].as_str().unwrap()).unwrap())
        .execute(&s.pools.owner)
        .await
        .unwrap();

    let tech = login(&s.app, &ada_email).await;
    assert_eq!(
        s.call(&tech, "GET", "/api/v1/workforce/insights", None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let found = s
        .ok(&s.owner, "GET", "/api/v1/workforce/insights", None)
        .await;
    assert_eq!(found["coverage"][0]["qualified"], json!(["Ada"]), "{found}");
    assert_eq!(found["coverage"][0]["pool"], 2);
    assert_eq!(
        (
            &found["unqualified"][0]["tickets"],
            &found["unqualified"][0]["people"]
        ),
        (&json!(1), &json!(["Bob"]))
    );
    assert_eq!(found["expiring"][0]["uncovers"], json!(["Network"]));
    assert_eq!(
        found["summary"],
        json!([
            format!("Ada's Cisco CCNA expires {soon}: nobody else is qualified for Network"),
            "Only Ada meets everything Network requires",
            "1 recent ticket was worked without Cisco CCNA (by Bob)",
        ])
    );
}

#[tokio::test]
async fn calendars_are_set_up_per_person_and_show_on_the_dispatch_board() {
    // Calendar settings are instance-wide: a database of its own.
    let Some(db) = huxley_db::testing::isolated("calendars_api").await else {
        return;
    };
    let s = setup_with(db.pools.clone()).await;
    let (tech, tech_email) = user(&s.pools, Some(("technician", s.provider))).await;
    let (other, _) = user(&s.pools, Some(("technician", s.provider))).await;
    let tech_cookie = login(&s.app, &tech_email).await;

    // Microsoft 365 needs a Graph connection that exists.
    let (status, problem) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/workforce/calendars/settings",
            Some(json!({ "provider": "m365", "orgId": s.provider, "connection": "nope" })),
        )
        .await;
    assert_eq!(
        (status, field(&problem)),
        (StatusCode::UNPROCESSABLE_ENTITY, "/connection".into())
    );

    // A feed of your own; it's sealed, and never shown again.
    let url = format!("/api/v1/workforce/calendars/people/{tech}");
    let (status, problem) = s
        .call(
            &tech_cookie,
            "PUT",
            &url,
            Some(json!({ "source": "ics", "icsUrl": "file:///etc/passwd" })),
        )
        .await;
    assert_eq!(
        (status, field(&problem)),
        (StatusCode::UNPROCESSABLE_ENTITY, "/icsUrl".into())
    );
    let mine = s
        .ok(&tech_cookie, "PUT", &url, Some(json!({ "source": "ics", "icsUrl": "https://calendar.example/private-abc/basic.ics" })))
        .await;
    assert_eq!(
        (&mine["source"], &mine["hasFeed"]),
        (&json!("ics"), &json!(true))
    );
    assert!(!mine.to_string().contains("private-abc"), "{mine}");
    let sealed: Vec<u8> =
        sqlx::query_scalar("SELECT ics_url FROM wf_calendar_people WHERE user_id = $1")
            .bind(tech)
            .fetch_one(&s.pools.owner)
            .await
            .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("private-abc"));
    // Not someone else's.
    let (status, _) = s
        .call(
            &tech_cookie,
            "PUT",
            &format!("/api/v1/workforce/calendars/people/{other}"),
            Some(json!({ "source": "none" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let overview = s
        .ok(&s.owner, "GET", "/api/v1/workforce/calendars", None)
        .await;
    assert_eq!(overview["settings"], Value::Null);
    let listed = overview["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["userId"] == json!(tech))
        .unwrap()
        .clone();
    assert_eq!(listed["hasFeed"], true);

    board_shows_busy(&s, tech).await;
}

/// A queue member's busy time is on the dispatch board.
async fn board_shows_busy(s: &Setup, tech: Uuid) {
    sqlx::query(
        "INSERT INTO wf_busy_blocks (id, user_id, starts_at, ends_at, status) \
         VALUES ($1, $2, '2030-01-07 15:00Z', '2030-01-07 16:00Z', 'busy')",
    )
    .bind(Uuid::now_v7())
    .bind(tech)
    .execute(&s.pools.owner)
    .await
    .unwrap();
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let input: huxley_servicedesk::queues::QueueInput =
        serde_json::from_value(json!({ "name": unique("Calendar queue") })).unwrap();
    let queue = huxley_servicedesk::queues::create(&mut tx, &ctx, s.provider, &input)
        .await
        .unwrap()
        .id;
    sqlx::query("INSERT INTO sd_queue_members (queue_id, org_id, user_id) VALUES ($1, $2, $3)")
        .bind(queue)
        .bind(s.provider)
        .bind(tech)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let board = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/dispatch/board?from=2030-01-07&days=1&queueId={queue}"),
            None,
        )
        .await;
    let row = board
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["userId"] == json!(tech))
        .unwrap();
    assert_eq!(
        (&row["busy"][0]["status"], &row["busy"][0]["startsAt"]),
        (&json!("busy"), &json!("2030-01-07T15:00:00Z")),
        "{row}"
    );
}
