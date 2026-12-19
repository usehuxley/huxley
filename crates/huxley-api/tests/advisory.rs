//! Advisory (ADR-107, ADR-108): tiers, profiles, standards, alignment
//! with checks and reviews, and the score feeding client health.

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
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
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
    huxley_testkit::sign_in(app, email, PASSWORD).await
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

    /// Puts `user` on the client's account team in the role named `role`.
    async fn on_team(&self, user: &Value, role: &str) {
        let roles = self
            .ok("GET", "/api/v1/account-team-roles", None, StatusCode::OK)
            .await;
        let role = find(&roles, "name", role)["id"].clone();
        self.ok(
            "POST",
            &format!("/api/v1/orgs/{}/account-team", self.client),
            Some(json!({ "userId": user, "roleId": role })),
            StatusCode::CREATED,
        )
        .await;
    }
}

/// A user's id, by email.
async fn user_id(pools: &TestPools, email: &str) -> Value {
    let id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(email)
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    json!(id)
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
            Some(json!({ "tierId": gold["id"], "goals": "Open a second shop" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(profile["tierName"], format!("Gold {stamp}"));
    assert_eq!(profile["vcios"], json!([]));

    // Its advisors come from the account team: everyone in a role, first
    // added first. The profile no longer sets them.
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/advisory/clients/{client}/profile"),
            Some(json!({ "vcioId": me["id"] })),
        )
        .await;
    assert!(status.is_client_error(), "{status}");
    let second = user_id(
        &s.pools,
        &user(&s.pools, Some(("technician", s.client))).await,
    )
    .await;
    s.on_team(&me["id"], "vCIO").await;
    s.on_team(&second, "vCIO").await;
    s.on_team(&second, "vCISO").await;
    s.on_team(&me["id"], "Account Manager").await;
    s.on_team(&me["id"], "Primary Technician").await;
    let profile = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/clients/{client}/profile"),
            None,
            StatusCode::OK,
        )
        .await;
    let ids = |k: &str| -> Vec<Value> {
        profile[k]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["userId"].clone())
            .collect()
    };
    assert_eq!(ids("vcios"), [me["id"].clone(), second.clone()]);
    assert_eq!(ids("vcisos"), std::slice::from_ref(&second));
    assert_eq!(ids("accountManagers"), [me["id"].clone()]);
    assert_eq!(profile["goals"], "Open a second shop", "kept");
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
    assert_eq!(row["vcioNames"], json!(["Adv User", "Adv User"]));
    assert_eq!(row["vcisoNames"], json!(["Adv User"]));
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

impl Setup {
    /// A client contact with portal access, signed in: their portal cookie.
    async fn portal_contact(&self, role: &str) -> String {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        for module in ["crm", "portal"] {
            huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        let email = format!("{}@bakery.example", unique("pat").replace(' ', "."));
        let contact = self
            .ok(
                "POST",
                &format!("/api/v1/orgs/{}/contacts", self.client),
                Some(json!({ "firstName": "Pat", "lastName": "Client", "email": email })),
                StatusCode::CREATED,
            )
            .await;
        let invited = self
            .ok(
                "POST",
                &format!(
                    "/api/v1/contacts/{}/portal-access",
                    contact["id"].as_str().unwrap()
                ),
                Some(json!({ "role": role })),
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
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one plan, start to finish
async fn recommendations_are_planned_decided_and_turned_into_work() {
    let Some(s) = setup().await else { return };
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    for m in ["servicedesk", "grc"] {
        huxley_modules::set_enabled(&mut tx, &ctx, m, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let stamp = unique("p").replace([' ', '-'], "").to_ascii_lowercase();
    let client = s.client.to_string();

    // A misaligned standard becomes a draft, once.
    let standard = s
        .ok(
            "POST",
            "/api/v1/advisory/standards",
            Some(json!({ "key": format!("{stamp}.edr"), "category": "Endpoint",
                "question": "Does every computer run EDR?", "remedy": "Deploy the EDR agent everywhere.",
                "priority": "high" })),
            StatusCode::CREATED,
        )
        .await;
    s.ok(
        "PUT",
        &format!(
            "/api/v1/advisory/clients/{client}/alignment/{}",
            standard["id"].as_str().unwrap()
        ),
        Some(json!({ "status": "misaligned" })),
        StatusCode::OK,
    )
    .await;
    let suggested = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/clients/{client}/recommendations/suggest"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(suggested["drafted"], 1);
    let again = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/clients/{client}/recommendations/suggest"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(again["drafted"], 0);
    let recs = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/recommendations?orgId={client}"),
            None,
            StatusCode::OK,
        )
        .await;
    let edr = find(&recs, "source", "standard");
    assert_eq!(edr["description"], "Deploy the EDR agent everywhere.");
    assert_eq!(edr["status"], "draft");
    let edr_id = edr["id"].as_str().unwrap().to_owned();

    // An initiative over two quarters, with a costed recommendation.
    let (status, _) = s
        .call(&s.owner, "POST", "/api/v1/advisory/initiatives",
            Some(json!({ "orgId": client, "title": "x", "startQuarter": "2027-Q3", "endQuarter": "2027-Q1" })))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let init = s
        .ok(
            "POST",
            "/api/v1/advisory/initiatives",
            Some(json!({ "orgId": client, "title": "Server refresh", "startQuarter": "2027-Q1", "endQuarter": "2027-Q2" })),
            StatusCode::CREATED,
        )
        .await;
    let init_id = init["id"].as_str().unwrap().to_owned();
    let server = s
        .ok(
            "POST",
            "/api/v1/advisory/recommendations",
            Some(json!({ "orgId": client, "title": "Replace the 2017 file server", "priority": "high",
                "initiativeId": init_id, "oneTimeCost": "8500", "recurringCost": "120", "effort": "large",
                "status": "proposed" })),
            StatusCode::CREATED,
        )
        .await;
    let server_id = server["id"].as_str().unwrap().to_owned();
    let roadmap = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/clients/{client}/roadmap?from=2027-Q1&count=3"),
            None,
            StatusCode::OK,
        )
        .await;
    let qs = roadmap["quarters"].as_array().unwrap();
    assert_eq!(qs.len(), 3);
    assert_eq!(qs[0]["initiatives"][0], init_id.as_str());
    assert_eq!(qs[1]["initiatives"][0], init_id.as_str());
    assert_eq!(qs[2]["initiatives"], json!([]));
    assert_eq!(qs[0]["oneTimeCost"], "8500.00");
    assert_eq!(qs[1]["oneTimeCost"], "0");
    assert!(
        roadmap["unscheduled"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == edr_id.as_str())
    );

    // A draft can't be decided; the portal doesn't show it.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/advisory/recommendations/{edr_id}/decision"),
            Some(json!({ "decision": "approve" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let approver = s.portal_contact("client_approver").await;
    let (status, plan) = s
        .call(
            &approver,
            "GET",
            "/api/portal/v1/plan?from=2027-Q1&count=2",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let shown: Vec<&str> = plan["recommendations"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert!(shown.contains(&server_id.as_str()));
    assert!(!shown.contains(&edr_id.as_str()));
    let (status, _) = s
        .call(
            &approver,
            "POST",
            &format!("/api/portal/v1/recommendations/{edr_id}/decision"),
            Some(json!({ "decision": "approve" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let user = s.portal_contact("client_user").await;
    let (status, _) = s.call(&user, "GET", "/api/portal/v1/plan", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The client approves in the portal.
    let (status, decided) = s
        .call(
            &approver,
            "POST",
            &format!("/api/portal/v1/recommendations/{server_id}/decision"),
            Some(json!({ "decision": "approve", "note": "Budgeted for Q1" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["status"], "approved");
    assert_eq!(decided["decidedInPortal"], true);
    assert_eq!(decided["decidedByName"], "Pat Client");

    // Staff record a decline made in a meeting; it becomes a risk to accept.
    s.ok(
        "PUT",
        &format!("/api/v1/advisory/recommendations/{edr_id}"),
        Some(json!({ "orgId": client, "title": "Deploy EDR everywhere", "priority": "high", "status": "proposed" })),
        StatusCode::OK,
    )
    .await;
    let declined = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/recommendations/{edr_id}/decision"),
            Some(json!({ "decision": "decline", "onBehalfOf": "Pat Client", "note": "Not this year" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(declined["status"], "declined");
    assert!(
        declined["decidedByName"]
            .as_str()
            .unwrap()
            .starts_with("Pat Client (recorded by")
    );
    let risk = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/recommendations/{edr_id}/risk"),
            None,
            StatusCode::CREATED,
        )
        .await;
    let r = s
        .ok(
            "GET",
            &format!("/api/v1/grc/risks/{}", risk["id"].as_str().unwrap()),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(r["title"], "Not done: Deploy EDR everywhere");
    assert_eq!(r["source"], "recommendation");
    assert!(r["description"].as_str().unwrap().contains("Not this year"));
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/advisory/recommendations/{edr_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The approved one becomes a ticket, once.
    let made = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/recommendations/{server_id}/convert"),
            Some(json!({ "into": "ticket" })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(made["into"], "ticket");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/advisory/recommendations/{server_id}/convert"),
            Some(json!({ "into": "ticket" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let after = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/recommendations/{server_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert!(after["ticketReference"].as_str().is_some());
    assert_eq!(after["ticketStatus"], "new");
    let (status, _) = s
        .call(
            &approver,
            "POST",
            &format!("/api/portal/v1/recommendations/{server_id}/decision"),
            Some(json!({ "decision": "decline" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE org_id = $1 AND event_type IN ('recommendation.approved', 'recommendation.declined')",
    )
    .bind(s.client)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(events, 2);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one budget, start to finish
async fn budgets_add_up_agreements_roadmap_and_lifecycle() {
    let Some(s) = setup().await else { return };
    let client = s.client.to_string();
    let today = time::OffsetDateTime::now_utc().date();
    let this_q = huxley_advisory::plans::quarter_of(today);
    let next_q = huxley_advisory::plans::quarters(&this_q, 2)[1].clone();

    // A workstation bought six years ago (due), one bought last year (not),
    // and an active agreement at $1,000 a month.
    let ws: Uuid = sqlx::query_scalar("SELECT id FROM cmdb_asset_types WHERE key = 'workstation'")
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    s.ok(
        "PUT",
        &format!("/api/v1/advisory/lifecycle-rules/{ws}"),
        Some(json!({ "replaceAfterYears": 5, "atWarrantyEnd": true, "replacementCost": "1200" })),
        StatusCode::OK,
    )
    .await;
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/advisory/lifecycle-rules/{ws}"),
            Some(json!({ "replaceAfterYears": 40 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let six_years = today.replace_year(today.year() - 6).unwrap();
    let last_year = today.replace_year(today.year() - 1).unwrap();
    for (name, bought) in [("OLD-PC", six_years), ("NEW-PC", last_year)] {
        sqlx::query(
            "INSERT INTO assets (id, org_id, type_id, name, purchased_on) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(s.client)
        .bind(ws)
        .bind(name)
        .bind(bought)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    }
    let agreement = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO contract_agreements (id, org_id, name, kind, status, starts_on) VALUES ($1, $2, 'Managed IT', 'managed', 'active', $3)",
    )
    .bind(agreement)
    .bind(s.client)
    .bind(today.replace_year(today.year() - 1).unwrap())
    .execute(&s.pools.owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO contract_lines (id, agreement_id, org_id, description, quantity, unit_price, billing) \
         VALUES ($1, $2, $3, 'Per user', 20, 50, 'monthly')",
    )
    .bind(Uuid::now_v7())
    .bind(agreement)
    .bind(s.client)
    .execute(&s.pools.owner)
    .await
    .unwrap();

    let forecast = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/clients/{client}/lifecycle?years=1"),
            None,
            StatusCode::OK,
        )
        .await;
    let items = forecast.as_array().unwrap();
    assert_eq!(items.len(), 1, "{forecast}");
    assert_eq!(items[0]["name"], "OLD-PC");
    assert_eq!(items[0]["overdue"], true);
    assert_eq!(items[0]["because"], "age");
    assert_eq!(items[0]["quarter"], this_q.as_str());

    // A proposed recommendation next quarter, and a line kept by hand.
    s.ok(
        "POST",
        "/api/v1/advisory/recommendations",
        Some(json!({ "orgId": client, "title": "Firewall", "priority": "high", "oneTimeCost": "3000",
            "recurringCost": "100", "targetQuarter": next_q, "status": "proposed", "category": "Network" })),
        StatusCode::CREATED,
    )
    .await;
    s.ok(
        "POST",
        &format!("/api/v1/advisory/clients/{client}/budget-items"),
        Some(json!({ "category": "Licences", "title": "Copilot seats", "quarter": this_q, "oneTimeCost": "500" })),
        StatusCode::CREATED,
    )
    .await;

    let b = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/clients/{client}/budget?years=1"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(b["quarters"].as_array().unwrap().len(), 4);
    let num = |v: &Value| v.as_str().unwrap().parse::<f64>().unwrap();
    // This quarter: agreement 3,000 + replacement 1,200 + licences 500.
    assert_eq!(num(&b["minimum"][0]), 4700.0, "{b}");
    assert_eq!(num(&b["recommended"][0]), 4700.0);
    // Next quarter: agreement 3,000; recommended adds the firewall 3,000 + 300.
    assert_eq!(num(&b["minimum"][1]), 3000.0);
    assert_eq!(num(&b["recommended"][1]), 6300.0);
    assert_eq!(num(&b["recommended"][2]), 3300.0);
    let firewall = find(&b["lines"], "title", "Firewall");
    assert_eq!(firewall["scenario"], "recommended");
    assert_eq!(firewall["category"], "Network");

    let req = Request::get(format!(
        "/api/v1/advisory/clients/{client}/budget.csv?years=1"
    ))
    .header("cookie", &s.owner)
    .body(Body::empty())
    .unwrap();
    let response = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let csv = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(csv.starts_with("Category,Source,Item,Scenario,"), "{csv}");
    assert!(
        csv.contains("Managed services,Agreement,Managed IT,Minimum,3000"),
        "{csv}"
    );

    // An advisor who can read advisory but not agreements, assets or invoices
    // gets the budget without them, and no replacement forecast.
    let role = s
        .ok(
            "POST",
            "/api/v1/roles",
            Some(json!({ "name": format!("Advisor {client}"), "permissions": ["advisory:read", "org:read"] })),
            StatusCode::CREATED,
        )
        .await;
    let email = format!("advisor-{}@example.com", Uuid::now_v7());
    let advisor_id = {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Advisor", PASSWORD)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        u.id
    };
    s.ok(
        "POST",
        "/api/v1/role-assignments",
        Some(json!({ "userId": advisor_id, "roleId": role["id"], "orgId": client })),
        StatusCode::CREATED,
    )
    .await;
    let advisor = login(&s.app, &email).await;
    let (status, b) = s
        .call(
            &advisor,
            "GET",
            &format!("/api/v1/advisory/clients/{client}/budget?years=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{b}");
    // Only the licences kept by hand this quarter; nothing invoiced.
    assert_eq!(num(&b["minimum"][0]), 500.0, "{b}");
    assert!(
        b["invoiced"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| num(v) == 0.0)
    );
    let (status, _) = s
        .call(
            &advisor,
            "GET",
            &format!("/api/v1/advisory/clients/{client}/lifecycle"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Replacements become a recommendation, once; then the budget counts them there.
    let drafted = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/clients/{client}/lifecycle/recommend?years=1"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(drafted["drafted"], 1);
    let again = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/clients/{client}/lifecycle/recommend?years=1"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(again["drafted"], 0);
    let recs = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/recommendations?orgId={client}"),
            None,
            StatusCode::OK,
        )
        .await;
    let replace = find(&recs, "source", "asset");
    assert_eq!(replace["oneTimeCost"], "1200.00");
    assert_eq!(replace["priority"], "high");
    assert_eq!(replace["category"], "Hardware replacement");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one review, start to finish
async fn business_reviews_are_assembled_delivered_and_shared() {
    let Some(s) = setup().await else { return };
    let client = s.client.to_string();
    let stamp = unique("r").replace([' ', '-'], "").to_ascii_lowercase();
    let templates = s
        .ok(
            "GET",
            "/api/v1/advisory/review-templates",
            None,
            StatusCode::OK,
        )
        .await;
    let qbr = find(&templates, "key", "qbr");
    let qbr_id = qbr["id"].as_str().unwrap().to_owned();
    assert_eq!(qbr["sections"][0]["kind"], "summary");

    // A tier with a quarterly QBR; the cadence prepares the client's first.
    let tier = s
        .ok(
            "POST",
            "/api/v1/advisory/tiers",
            Some(json!({ "name": format!("Premium {stamp}") })),
            StatusCode::CREATED,
        )
        .await;
    let cadences = s
        .ok(
            "PUT",
            "/api/v1/advisory/cadences",
            Some(json!({ "tierId": tier["id"], "templateId": qbr_id, "everyMonths": 3 })),
            StatusCode::OK,
        )
        .await;
    assert!(
        cadences
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["tierId"] == tier["id"])
    );
    let me = s.ok("GET", "/api/v1/auth/me", None, StatusCode::OK).await;
    s.ok(
        "PUT",
        &format!("/api/v1/advisory/clients/{client}/profile"),
        Some(json!({ "tierId": tier["id"] })),
        StatusCode::OK,
    )
    .await;
    s.on_team(&me["id"], "vCIO").await;
    let ctx = RequestContext::system(Via::Workflow);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let found = huxley_advisory::reviews::reminders(&mut tx, &ctx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(found.iter().any(|r| r.kind == "review_due"
        && r.recipient.as_deref() == Some(&format!("user:{}", me["id"].as_str().unwrap()))));
    let list = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/business-reviews?orgId={client}"),
            None,
            StatusCode::OK,
        )
        .await;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["status"], "preparing");
    assert_eq!(list[0]["ownerId"], me["id"]);
    // Not again while one's being prepared.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let again = huxley_advisory::reviews::reminders(&mut tx, &ctx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(
        !again
            .iter()
            .any(|r| r.link.contains(list[0]["id"].as_str().unwrap()))
    );
    let rid = list[0]["id"].as_str().unwrap().to_owned();

    // Assembled: the template's sections, with data.
    let d = s
        .ok(
            "GET",
            &format!("/api/v1/advisory/business-reviews/{rid}"),
            None,
            StatusCode::OK,
        )
        .await;
    let kinds: Vec<&str> = d["snapshot"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["kind"].as_str())
        .collect();
    assert_eq!(
        kinds,
        [
            "summary",
            "service",
            "health",
            "alignment",
            "security",
            "roadmap",
            "recommendations",
            "actions"
        ]
    );
    // Started by the scheduler, with no one behind it: other modules' data
    // waits until someone who may read it assembles the review.
    assert_eq!(d["snapshot"]["sections"][1]["data"]["restricted"], true);
    assert!(
        d["snapshot"]["sections"][3]["data"]
            .get("restricted")
            .is_none()
    );
    let d = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/business-reviews/{rid}/assemble"),
            None,
            StatusCode::OK,
        )
        .await;
    let service = &d["snapshot"]["sections"][1]["data"];
    assert_eq!(service["opened"], 0);

    // A proposal shows for decision; it's decided in the review.
    let rec = s
        .ok(
            "POST",
            "/api/v1/advisory/recommendations",
            Some(json!({ "orgId": client, "title": "MFA for the bakery", "priority": "high", "status": "proposed", "oneTimeCost": "300" })),
            StatusCode::CREATED,
        )
        .await;
    let d = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/business-reviews/{rid}/assemble"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(
        d["snapshot"]["sections"][6]["data"]["items"][0]["title"],
        "MFA for the bakery"
    );
    let decided = s
        .ok(
            "POST",
            &format!(
                "/api/v1/advisory/recommendations/{}/decision",
                rec["id"].as_str().unwrap()
            ),
            Some(json!({ "decision": "approve", "reviewId": rid, "onBehalfOf": "Pat Client" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(decided["status"], "approved");

    // Attendees, notes and an action item, then delivered and frozen.
    let pat = s.portal_contact("client_approver").await;
    let contacts = s
        .ok(
            "GET",
            &format!("/api/v1/orgs/{client}/contacts"),
            None,
            StatusCode::OK,
        )
        .await;
    let contact = contacts["items"][0]["id"].as_str().unwrap().to_owned();
    let people = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/business-reviews/{rid}/attendees"),
            Some(json!({ "contactId": contact })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(people[0]["staff"], false);
    s.ok(
        "POST",
        &format!("/api/v1/advisory/business-reviews/{rid}/attendees"),
        Some(json!({ "userId": me["id"] })),
        StatusCode::OK,
    )
    .await;
    s.ok(
        "POST",
        "/api/v1/advisory/action-items",
        Some(json!({ "orgId": client, "reviewId": rid, "title": "Send the MFA rollout plan", "side": "msp", "ownerUserId": me["id"] })),
        StatusCode::CREATED,
    )
    .await;
    let mut changes = json!({ "title": "Q1 QBR", "periodStart": d["periodStart"], "periodEnd": d["periodEnd"],
        "summary": "A quiet quarter; MFA approved.", "talkingPoints": "Internal: push the firewall next time.",
        "notes": "Staff notes" });
    s.ok(
        "PUT",
        &format!("/api/v1/advisory/business-reviews/{rid}"),
        Some(changes.clone()),
        StatusCode::OK,
    )
    .await;
    let delivered = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/business-reviews/{rid}/deliver"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(delivered["status"], "delivered");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/advisory/business-reviews/{rid}/assemble"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // After delivery only notes change.
    changes["summary"] = json!("Changed");
    changes["notes"] = json!("Follow-up sent");
    let after = s
        .ok(
            "PUT",
            &format!("/api/v1/advisory/business-reviews/{rid}"),
            Some(changes),
            StatusCode::OK,
        )
        .await;
    assert_eq!(after["summary"], "A quiet quarter; MFA approved.");
    assert_eq!(after["notes"], "Follow-up sent");
    let event: Value = sqlx::query_scalar(
        "SELECT payload FROM events_outbox WHERE event_type = 'review.delivered' AND subject_id = $1",
    )
    .bind(Uuid::parse_str(&rid).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        event["actionItems"][0]["title"],
        "Send the MFA rollout plan"
    );
    assert_eq!(event["attendees"].as_array().unwrap().len(), 2);

    // The client sees it in the portal, without staff notes; and a PDF.
    let (status, mine) = s.call(&pat, "GET", "/api/portal/v1/reviews", None).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert_eq!(mine[0]["id"], rid.as_str());
    let (_, one) = s
        .call(&pat, "GET", &format!("/api/portal/v1/reviews/{rid}"), None)
        .await;
    assert!(one["notes"].is_null());
    assert!(one["talkingPoints"].is_null());
    assert_eq!(one["summary"], "A quiet quarter; MFA approved.");
    let req = Request::get(format!("/api/portal/v1/reviews/{rid}/pdf"))
        .header("x-requested-with", "huxley")
        .header("cookie", &pat)
        .body(Body::empty())
        .unwrap();
    let response = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let pdf = response.into_body().collect().await.unwrap().to_bytes();
    assert!(pdf.starts_with(b"%PDF"));

    // Overdue action items raise action_item.overdue once.
    let item = s
        .ok(
            "POST",
            "/api/v1/advisory/action-items",
            Some(json!({ "orgId": client, "title": "Sign the DPA", "side": "client", "dueOn": "2020-01-01" })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(item["overdue"], true);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let found = huxley_advisory::reviews::reminders(&mut tx, &ctx)
        .await
        .unwrap();
    let again = huxley_advisory::reviews::reminders(&mut tx, &ctx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(
        found
            .iter()
            .any(|r| r.kind == "action_item_overdue" && r.title == "Sign the DPA")
    );
    assert!(!again.iter().any(|r| r.title == "Sign the DPA"));
}

#[tokio::test]
#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // the dashboards and helpers together
async fn dashboards_report_sources_and_review_helpers() {
    let Some(s) = setup().await else { return };
    let client = s.client.to_string();
    let me = s.ok("GET", "/api/v1/auth/me", None, StatusCode::OK).await;
    s.on_team(&me["id"], "vCISO").await;

    // A stale proposal and an overdue action item show on the workload.
    let rec = s
        .ok(
            "POST",
            "/api/v1/advisory/recommendations",
            Some(json!({ "orgId": client, "title": "Old proposal", "priority": "medium", "status": "proposed", "oneTimeCost": "900" })),
            StatusCode::CREATED,
        )
        .await;
    sqlx::query(
        "UPDATE adv_recommendations SET updated_at = now() - interval '30 days' WHERE id = $1",
    )
    .bind(Uuid::parse_str(rec["id"].as_str().unwrap()).unwrap())
    .execute(&s.pools.owner)
    .await
    .unwrap();
    s.ok(
        "POST",
        "/api/v1/advisory/action-items",
        Some(json!({ "orgId": client, "title": "Overdue thing", "side": "msp", "dueOn": "2020-01-01" })),
        StatusCode::CREATED,
    )
    .await;
    let w = s
        .ok(
            "GET",
            "/api/v1/advisory/workload?mine=true",
            None,
            StatusCode::OK,
        )
        .await;
    let titles = |k: &str| -> Vec<String> {
        w[k].as_array()
            .unwrap()
            .iter()
            .filter(|i| i["orgName"].as_str().is_some())
            .map(|i| i["title"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(
        titles("waitingOnClients").contains(&"Old proposal".to_owned()),
        "{w}"
    );
    assert!(
        titles("overdueActions").contains(&"Overdue thing".to_owned()),
        "{w}"
    );

    // The compliance overview answers (grc on).
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "grc", true, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let o = s
        .ok("GET", "/api/v1/grc/overview", None, StatusCode::OK)
        .await;
    assert!(o["programs"].is_array() && o["vendors"].is_array(), "{o}");

    // Report-builder sources for both modules.
    let q = json!({ "source": "recommendations", "measures": [{ "fn": "sum", "field": "one_time_cost" }],
        "dimensions": [{ "field": "status" }], "filters": [{ "field": "client", "op": "eq", "value": s_name(&s).await }] });
    let (status, answer) = s
        .call(&s.owner, "POST", "/api/v1/analytics/query", Some(q))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["rows"][0][0], "proposed", "{answer}");
    for source in ["risks", "compliance_controls", "evidence", "alignment"] {
        let q = json!({ "source": source, "measures": [{ "fn": "count" }] });
        let (status, answer) = s
            .call(&s.owner, "POST", "/api/v1/analytics/query", Some(q))
            .await;
        assert_eq!(status, StatusCode::OK, "{source}: {answer}");
    }

    // Proposed times: weekday office hours (UTC) for staff without a schedule.
    let templates = s
        .ok(
            "GET",
            "/api/v1/advisory/review-templates",
            None,
            StatusCode::OK,
        )
        .await;
    let review = s
        .ok(
            "POST",
            "/api/v1/advisory/business-reviews",
            Some(json!({ "orgId": client, "templateId": find(&templates, "key", "qbr")["id"], "ownerId": me["id"] })),
            StatusCode::CREATED,
        )
        .await;
    let rid = review["id"].as_str().unwrap().to_owned();
    let proposed = s
        .ok(
            "POST",
            &format!("/api/v1/advisory/business-reviews/{rid}/propose-times"),
            Some(json!({ "minutes": 60 })),
            StatusCode::OK,
        )
        .await;
    let slots = proposed["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 5, "{proposed}");
    for slot in slots {
        let t = time::OffsetDateTime::parse(
            slot.as_str().unwrap(),
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        assert!(t.hour() >= 9 && t.hour() < 17, "{t}");
        assert!(
            !matches!(t.weekday(), time::Weekday::Saturday | time::Weekday::Sunday),
            "{t}"
        );
    }
    assert_eq!(proposed["people"][0], me["displayName"]);

    // Without an AI provider the draft says so.
    let (status, answer) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/advisory/business-reviews/{rid}/draft-summary"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
}

async fn s_name(s: &Setup) -> String {
    sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
        .bind(s.client)
        .fetch_one(&s.pools.owner)
        .await
        .unwrap()
}

/// Migration 240 moves the profile's vCIO, vCISO and account manager onto
/// the account team: matching roles by name whatever their case, adding a
/// missing one, and skipping anyone already holding the role.
#[tokio::test]
#[allow(clippy::too_many_lines)] // the old state, the migration, the new state
async fn profile_advisors_move_onto_the_account_team() {
    let Some(db) = isolated("adv_team").await else {
        return;
    };
    let pools = &db.pools;
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Client,
        "Migrated Bakery",
    )
    .await
    .unwrap()
    .id;
    let mut people = Vec::new();
    for name in ["am", "vcio", "vciso"] {
        let u = huxley_auth::create_user(
            &mut tx,
            &ctx,
            &format!("{name}@migrated.example"),
            name,
            PASSWORD,
        )
        .await
        .unwrap();
        people.push(u.id);
    }
    tx.commit().await.unwrap();
    let (am, advisor, security) = (people[0], people[1], people[2]);

    // As before the migration: the slots, a vCIO role kept as "VCIO"
    // already held by the same person, and no vCISO role in use.
    let owner = &pools.owner;
    sqlx::raw_sql(
        "ALTER TABLE adv_profiles ADD COLUMN vcio_id uuid, ADD COLUMN vciso_id uuid, \
            ADD COLUMN account_manager_id uuid; \
         CREATE INDEX adv_profiles_advisors ON adv_profiles (vcio_id, vciso_id, account_manager_id); \
         UPDATE crm_team_roles SET name = 'VCIO' WHERE name = 'vCIO'; \
         UPDATE crm_team_roles SET archived_at = now() WHERE name = 'vCISO';",
    )
    .execute(owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO adv_profiles (org_id, vcio_id, vciso_id, account_manager_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(client)
    .bind(advisor)
    .bind(security)
    .bind(am)
    .execute(owner)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO crm_account_team (id, org_id, user_id, role_id) \
         SELECT $1, $2, $3, id FROM crm_team_roles WHERE name = 'VCIO'",
    )
    .bind(Uuid::now_v7())
    .bind(client)
    .bind(advisor)
    .execute(owner)
    .await
    .unwrap();

    sqlx::raw_sql(include_str!(
        "../../../migrations/20270301000240_advisory_account_team.sql"
    ))
    .execute(owner)
    .await
    .unwrap();

    let mut team: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT r.name, m.user_id FROM crm_account_team m JOIN crm_team_roles r ON r.id = m.role_id \
         WHERE m.org_id = $1 AND r.archived_at IS NULL",
    )
    .bind(client)
    .fetch_all(owner)
    .await
    .unwrap();
    team.sort();
    assert_eq!(
        team,
        [
            ("Account Manager".to_owned(), am),
            ("VCIO".to_owned(), advisor),
            ("vCISO".to_owned(), security),
        ]
    );
    let vcio_roles: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM crm_team_roles WHERE lower(name) = 'vcio' AND archived_at IS NULL",
    )
    .fetch_one(owner)
    .await
    .unwrap();
    assert_eq!(vcio_roles, 1, "matched, not duplicated");
    let slots: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns \
         WHERE table_name = 'adv_profiles' AND column_name IN ('vcio_id', 'vciso_id', 'account_manager_id')",
    )
    .fetch_one(owner)
    .await
    .unwrap();
    assert_eq!(slots, 0);
}

/// The advisory lists search by name or title (`?q=`, case ignored).
#[tokio::test]
#[allow(clippy::too_many_lines)] // one search per list
async fn advisory_lists_search_by_q() {
    let Some(s) = setup().await else { return };
    let stamp = unique("zebra").replace(' ', "-").to_lowercase();
    let client = s.client.to_string();
    let name = s_name(&s).await;
    let get = async |uri: String| s.ok("GET", &uri, None, StatusCode::OK).await;
    let ids = |v: &Value, key: &str| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x[key].as_str().unwrap().to_owned())
            .collect()
    };

    // Standards: by question, key or category, alongside the category filter.
    let standard = s
        .ok(
            "POST",
            "/api/v1/advisory/standards",
            Some(
                json!({ "key": format!("{stamp}.mfa"), "category": "Identity",
                "question": "Does everyone use MFA?", "priority": "high" }),
            ),
            StatusCode::CREATED,
        )
        .await;
    let sid = standard["id"].as_str().unwrap().to_owned();
    let found = get(format!(
        "/api/v1/advisory/standards?q={}",
        stamp.to_uppercase()
    ))
    .await;
    assert_eq!(ids(&found, "id"), vec![sid.clone()]);
    let found = get(format!(
        "/api/v1/advisory/standards?q={stamp}&category=Backup"
    ))
    .await;
    assert_eq!(ids(&found, "id"), Vec::<String>::new());

    // Clients, by name.
    let found = get(format!(
        "/api/v1/advisory/clients?q={}",
        name.to_lowercase().replace(' ', "%20")
    ))
    .await;
    assert_eq!(ids(&found, "orgId"), vec![client.clone()]);
    let found = get(format!("/api/v1/advisory/clients?q={stamp}")).await;
    assert_eq!(ids(&found, "orgId"), Vec::<String>::new());

    // Alignment reviews, by title or the client's name.
    let review = s
        .ok(
            "POST",
            "/api/v1/advisory/alignment-reviews",
            Some(json!({ "orgId": client, "title": format!("{stamp} review"), "all": true })),
            StatusCode::CREATED,
        )
        .await;
    let rid = review["id"].as_str().unwrap().to_owned();
    let found = get(format!("/api/v1/advisory/alignment-reviews?q={stamp}")).await;
    assert_eq!(ids(&found, "id"), vec![rid.clone()]);
    let found = get(format!(
        "/api/v1/advisory/alignment-reviews?orgId={client}&q=no-such-{stamp}"
    ))
    .await;
    assert_eq!(ids(&found, "id"), Vec::<String>::new());

    // Business reviews.
    let templates = get("/api/v1/advisory/review-templates".to_owned()).await;
    let review = s
        .ok(
            "POST",
            "/api/v1/advisory/business-reviews",
            Some(
                json!({ "orgId": client, "templateId": find(&templates, "key", "qbr")["id"],
                "title": format!("{stamp} QBR") }),
            ),
            StatusCode::CREATED,
        )
        .await;
    let bid = review["id"].as_str().unwrap().to_owned();
    let found = get(format!("/api/v1/advisory/business-reviews?q={stamp}%20qbr")).await;
    assert_eq!(ids(&found, "id"), vec![bid]);
    let found = get(format!("/api/v1/advisory/business-reviews?q={stamp}%20ebr")).await;
    assert_eq!(ids(&found, "id"), Vec::<String>::new());
}
