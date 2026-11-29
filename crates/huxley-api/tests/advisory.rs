//! Advisory (ADR-107, ADR-108): tiers, profiles, standards, alignment
//! with checks and reviews, and the score feeding client health.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::{AuthConfig, AuthService};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "advisory api passphrase";

struct Setup {
    app: axum::Router,
    pools: TestPools,
    client: Uuid,
    owner: String,
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), AuthConfig::default(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for m in ["crm", "advisory"] {
        huxley_modules::set_enabled(&mut tx, &ctx, m, true, false)
            .await
            .unwrap();
    }
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("Advise MSP"),
    )
    .await
    .unwrap()
    .id;
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        &unique("Bakery"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let owner = login(&app, &user(&pools, None).await).await;
    Some(Setup {
        app,
        pools,
        client,
        owner,
    })
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> String {
    let email = format!("{}@example.com", unique("adv").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Adv User", PASSWORD)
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
    email
}

async fn login(app: &axum::Router, email: &str) -> String {
    let req = Request::post("/api/v1/auth/login")
        .header("x-requested-with", "huxley")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "email": email, "password": PASSWORD }).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cookie = res.headers()["set-cookie"].to_str().unwrap();
    cookie.split(';').next().unwrap().to_owned()
}

impl Setup {
    async fn send(&self, req: Request<Body>) -> (StatusCode, Value) {
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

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
        self.send(req).await
    }

    async fn ok(&self, method: &str, uri: &str, body: Option<Value>, want: StatusCode) -> Value {
        let (status, v) = self.call(&self.owner, method, uri, body).await;
        assert_eq!(status, want, "{method} {uri}: {v}");
        v
    }
}

fn find<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|v| v[key] == value)
        .unwrap_or_else(|| panic!("no {key} = {value} in {list}"))
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one client, start to finish
async fn clients_are_profiled_reviewed_and_scored() {
    let Some(s) = setup().await else { return };
    let stamp = unique("t").replace([' ', '-'], "").to_ascii_lowercase();

    // The shipped library reads, and installs once.
    let lib = huxley_advisory::standards::read(include_str!(
        "../../huxley-packs/builtin/advisory-standards/standards/msp-baseline.json"
    ))
    .unwrap();
    assert!(lib.standards.len() >= 30);

    // Tiers and standards: instance-wide, kept with advisory:manage.
    let gold = s
        .ok(
            "POST",
            "/api/v1/advisory/tiers",
            Some(json!({ "name": format!("Gold {stamp}") })),
            StatusCode::CREATED,
        )
        .await;
    let other = s
        .ok(
            "POST",
            "/api/v1/advisory/tiers",
            Some(json!({ "name": format!("Bronze {stamp}") })),
            StatusCode::CREATED,
        )
        .await;
    let mfa_key = format!("{stamp}.mfa");
    let mfa = s
        .ok(
            "POST",
            "/api/v1/advisory/standards",
            Some(
                json!({ "key": mfa_key, "category": format!("Identity {stamp}"),
                "question": "Does everyone use MFA?", "priority": "critical" }),
            ),
            StatusCode::CREATED,
        )
        .await;
    let backup = s
        .ok(
            "POST",
            "/api/v1/advisory/standards",
            Some(
                json!({ "key": format!("{stamp}.backup"), "category": format!("Backup {stamp}"),
                "question": "Are servers backed up?", "priority": "low", "tierIds": [gold["id"]] }),
            ),
            StatusCode::CREATED,
        )
        .await;
    let _bronze = s
        .ok(
            "POST",
            "/api/v1/advisory/standards",
            Some(
                json!({ "key": format!("{stamp}.bronze"), "category": format!("Backup {stamp}"),
                "question": "Bronze only?", "priority": "low", "tierIds": [other["id"]] }),
            ),
            StatusCode::CREATED,
        )
        .await;
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/advisory/standards",
            Some(json!({ "key": "Bad Key", "category": "x", "question": "x", "priority": "low" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The profile: a tier, advisors and a stakeholder.
    let client = s.client.to_string();
    let contact = {
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO crm_contacts (id, org_id, first_name, last_name, email) VALUES ($1, $2, 'Pat', 'Baker', 'pat@bakery.example')")
            .bind(id)
            .bind(s.client)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO crm_contact_companies (contact_id, org_id, job_title, is_primary) VALUES ($1, $2, 'Owner', true)")
            .bind(id)
            .bind(s.client)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    };
    let me = s.ok("GET", "/api/v1/auth/me", None, StatusCode::OK).await;
    let profile = s
        .ok(
            "PUT",
            &format!("/api/v1/advisory/clients/{client}/profile"),
            Some(
                json!({ "tierId": gold["id"], "vcioId": me["id"], "goals": "Open a second shop" }),
            ),
            StatusCode::OK,
        )
        .await;
    assert_eq!(profile["tierName"], format!("Gold {stamp}"));
    let profile = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/clients/{client}/stakeholders"),
            Some(json!({ "contactId": contact, "role": "decision_maker" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(profile["stakeholders"][0]["name"], "Pat Baker");
    assert_eq!(profile["stakeholders"][0]["title"], "Owner");

    // The gold standard applies, the bronze one doesn't.
    let a = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/clients/{client}/alignment"),
            None,
            StatusCode::OK,
        )
        .await;
    let keys: Vec<&str> = a["standards"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["key"].as_str())
        .collect();
    assert!(keys.contains(&mfa_key.as_str()));
    assert!(keys.contains(&format!("{stamp}.backup").as_str()));
    assert!(!keys.contains(&format!("{stamp}.bronze").as_str()));
    assert!(a["score"]["score"].is_null());

    // An automatic check aligns MFA; not applicable needs a reason.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let ctx = RequestContext::system(Via::Workflow);
    let checked = huxley_advisory::alignment::record_check(
        &mut tx,
        &ctx,
        s.client,
        &mfa_key,
        &huxley_advisory::alignment::CheckResult {
            aligned: true,
            summary: Some("12 of 12 users".into()),
            data: None,
        },
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(checked.status, huxley_advisory::alignment::Status::Aligned);
    tx.commit().await.unwrap();
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!(
                "/api/v1/advisory/clients/{client}/alignment/{}",
                backup["id"].as_str().unwrap()
            ),
            Some(json!({ "status": "not_applicable" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // A review of what's due: the backup standard, misaligned.
    let review = s
        .ok(
            "POST",
            "/api/v1/advisory/alignment-reviews",
            Some(json!({ "orgId": client, "title": "Q1 review", "assigneeId": me["id"], "runChecks": true })),
            StatusCode::CREATED,
        )
        .await;
    let rid = review["id"].as_str().unwrap().to_owned();
    let detail = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/alignment-reviews/{rid}"),
            None,
            StatusCode::OK,
        )
        .await;
    // MFA was checked: prefilled as aligned. (It's due: checks don't set a review date.)
    let mfa_item = find(&detail["answers"], "key", &mfa_key);
    assert_eq!(mfa_item["status"], "aligned");
    assert_eq!(mfa_item["prefilled"], true);
    assert_eq!(mfa_item["checkSummary"], "12 of 12 users");
    s.ok(
        "PUT",
        &format!(
            "/api/v1/advisory/alignment-reviews/{rid}/items/{}",
            backup["id"].as_str().unwrap()
        ),
        Some(json!({ "status": "misaligned", "notes": "Only the file server" })),
        StatusCode::OK,
    )
    .await;
    let done = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/alignment-reviews/{rid}/complete"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(done["status"], "completed");
    // Critical (4) aligned, low (1) misaligned: 80.
    assert_eq!(done["score"], 80.0);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/advisory/alignment-reviews/{rid}/complete"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let a = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/clients/{client}/alignment"),
            None,
            StatusCode::OK,
        )
        .await;
    let b = find(&a["standards"], "key", &format!("{stamp}.backup"));
    assert_eq!(b["status"], "misaligned");
    assert_eq!(b["due"], false);
    assert_eq!(a["score"]["score"], 80.0);
    assert_eq!(a["score"]["trend"].as_array().unwrap().len(), 1);
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'standard.misaligned' AND org_id = $1",
    )
    .bind(s.client)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(events, 1);

    // A check drifting to misaligned raises it too.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_advisory::alignment::record_check(
        &mut tx,
        &ctx,
        s.client,
        mfa["id"].as_str().unwrap(),
        &huxley_advisory::alignment::CheckResult {
            aligned: false,
            summary: Some("2 users without MFA".into()),
            data: None,
        },
        None,
        None,
    )
    .await
    .unwrap();
    // It feeds client health.
    let today = time::OffsetDateTime::now_utc().date();
    let factors = huxley_cx::health::factors(&mut tx, s.client, today)
        .await
        .unwrap();
    let f = factors.iter().find(|f| f.key == "alignment").unwrap();
    assert_eq!(f.score, Some(0.0));
    tx.commit().await.unwrap();
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'standard.misaligned' AND org_id = $1",
    )
    .bind(s.client)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(events, 2);

    // The client list.
    let mine = s
        .ok(
            "GET",
            "/api/v1/advisory/clients?mine=true",
            None,
            StatusCode::OK,
        )
        .await;
    let row = find(&mine, "orgId", &client);
    assert_eq!(row["misaligned"], 2);
    assert_eq!(row["tierName"], format!("Gold {stamp}"));

    // Read-only users see but don't change.
    let reader = login(&s.app, &user(&s.pools, Some(("read_only", s.client))).await).await;
    let (status, _) = s
        .call(
            &reader,
            "GET",
            &format!("/api/v1/advisory/clients/{client}/profile"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &reader,
            "PUT",
            &format!("/api/v1/advisory/clients/{client}/profile"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &reader,
            "POST",
            "/api/v1/advisory/tiers",
            Some(json!({ "name": "nope" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
