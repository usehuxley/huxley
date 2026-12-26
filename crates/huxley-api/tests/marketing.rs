//! Marketing (ADR-146) over HTTP, against a real PostgreSQL: campaigns,
//! members and their responses, static and dynamic lists, consent and
//! suppressions, attribution of leads and opportunities with the ROI, who
//! may do what, and the events workflows see.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "marketing api passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    acme: Uuid,
    globex: Uuid,
    other: Uuid,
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
    for module in ["crm", "contracts", "sales", "marketing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Mkt MSP").await;
    let acme = org(&pools, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let globex = org(&pools, provider, huxley_orgs::OrgKind::Client, "Globex").await;
    let rival = org(&pools, root, huxley_orgs::OrgKind::Provider, "Rival MSP").await;
    let other = org(&pools, rival, huxley_orgs::OrgKind::Client, "Elsewhere").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    Some(Setup {
        pools,
        app,
        provider,
        acme,
        globex,
        other,
        owner,
    })
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("mkt").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Marketing User", PASSWORD)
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

fn id(v: &Value) -> Uuid {
    Uuid::parse_str(v["id"].as_str().expect("an id")).unwrap()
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

    /// A contact at `org` (with `email`).
    async fn contact(&self, org: Uuid, first: &str, email: Option<&str>) -> Uuid {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let input: huxley_crm::contacts::ContactInput = serde_json::from_value(
            json!({ "firstName": first, "lastName": "Tester", "email": email, "jobTitle": "IT Manager" }),
        )
        .unwrap();
        let c = huxley_crm::contacts::create(&mut tx, &ctx, org, &input)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        c.id
    }

    async fn sql(&self, query: &str, a: Uuid, b: &str) {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(query.to_owned()))
            .bind(a)
            .bind(b)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    async fn campaign(&self, name: &str) -> Value {
        self.ok(
            "POST",
            "/api/v1/marketing/campaigns",
            Some(json!({ "orgId": self.provider, "campaign": {
                "name": name, "kind": "webinar", "startsOn": "2027-01-10", "endsOn": "2027-01-20",
                "budget": "1000", "actualCost": "800", "expectedRevenue": "5000" } })),
        )
        .await
    }

    async fn events(&self, subject: Uuid) -> Vec<(String, Value)> {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let events: Vec<(String, Value)> = sqlx::query_as(
            "SELECT event_type, payload FROM events_outbox WHERE subject_id = $1 ORDER BY id",
        )
        .bind(subject)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        events
    }
}

#[tokio::test]
async fn campaigns_are_created_found_changed_and_raise_events() {
    let Some(s) = setup().await else { return };
    let name = unique("Spring Security Webinar");
    let c = s.campaign(&name).await;
    assert_eq!(c["status"], "planned");
    assert_eq!(c["kind"], "webinar");
    assert_eq!(c["budget"], "1000");
    assert_eq!(c["members"], 0);
    let cid = id(&c);

    // Found by name and by number.
    let found = s
        .ok(
            "GET",
            &format!("/api/v1/marketing/campaigns?q=CMP-{}", c["number"]),
            None,
        )
        .await;
    // (Earlier runs' campaigns may match too: their names can hold the digits.)
    assert!(
        found.as_array().unwrap().iter().any(|f| f["id"] == c["id"]),
        "{found}"
    );
    let options = s
        .ok("GET", "/api/v1/marketing/campaign-options", None)
        .await;
    assert!(
        options
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["id"] == c["id"])
    );

    // Ends before it starts; at a client; stale version.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/marketing/campaigns",
            Some(json!({ "orgId": s.provider, "campaign": {
                "name": "Backwards", "startsOn": "2027-02-01", "endsOn": "2027-01-01" } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/marketing/campaigns",
            Some(json!({ "orgId": s.acme, "campaign": { "name": "At a client" } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let uri = format!("/api/v1/marketing/campaigns/{cid}");
    let changed = s
        .ok(
            "PUT",
            &uri,
            Some(json!({ "name": name, "kind": "webinar", "status": "active",
                         "actualCost": "900", "version": c["version"] })),
        )
        .await;
    assert_eq!(changed["status"], "active");
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &uri,
            Some(json!({ "name": name, "version": c["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let events: Vec<String> = s.events(cid).await.into_iter().map(|e| e.0).collect();
    assert_eq!(
        events,
        [
            "marketing.campaign.created",
            "marketing.campaign.updated",
            "marketing.campaign.status_changed"
        ]
    );

    s.ok("DELETE", &uri, None).await;
    let (status, _) = s.call(&s.owner, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a campaign's members from start to end
async fn members_come_from_contacts_and_lists_and_respond() {
    let Some(s) = setup().await else { return };
    let ada = s.contact(s.acme, "Ada", Some("ada@acme.example")).await;
    let bob = s.contact(s.acme, "Bob", None).await;
    let cy = s.contact(s.globex, "Cy", Some("cy@globex.example")).await;
    let stranger = s.contact(s.other, "Stranger", Some("s@else.example")).await;
    // Globex is a prospect with a tag; Cy opts in.
    s.sql(
        "INSERT INTO crm_companies (org_id, relationship) VALUES ($1, $2) \
         ON CONFLICT (org_id) DO UPDATE SET relationship = excluded.relationship",
        s.globex,
        "prospect",
    )
    .await;
    let tag = Uuid::now_v7();
    s.sql(
        "INSERT INTO tags (id, name) VALUES ($1, $2)",
        tag,
        &unique("Newsletter"),
    )
    .await;
    s.sql(
        "INSERT INTO entity_tags (tag_id, entity_type, entity_id, org_id) \
         SELECT $1, 'contact', id, org_id FROM crm_contacts WHERE email = $2",
        tag,
        "ada@acme.example",
    )
    .await;
    s.ok(
        "PUT",
        &format!("/api/v1/contacts/{cy}/marketing/consent"),
        Some(json!({ "status": "opted_in", "note": "Asked at the QBR" })),
    )
    .await;

    // A dynamic list: prospects' contacts.
    let preview = s
        .ok(
            "POST",
            "/api/v1/marketing/audience",
            Some(json!({ "orgId": s.provider, "filter": { "relationships": ["prospect"] } })),
        )
        .await;
    assert_eq!(preview["count"], 1, "{preview}");
    assert_eq!(preview["sample"][0]["contactId"], json!(cy));
    assert_eq!(preview["sample"][0]["consent"], "opted_in");
    let tagged = s
        .ok(
            "POST",
            "/api/v1/marketing/audience",
            Some(json!({ "orgId": s.provider, "filter": { "contactTagIds": [tag] } })),
        )
        .await;
    assert_eq!(tagged["count"], 1);
    let with_email = s
        .ok(
            "POST",
            "/api/v1/marketing/audience",
            Some(
                json!({ "orgId": s.provider, "filter": { "withEmail": true, "orgIds": [s.acme] } }),
            ),
        )
        .await;
    assert_eq!(with_email["count"], 1);
    let opted_in = s
        .ok(
            "POST",
            "/api/v1/marketing/audience",
            Some(json!({ "orgId": s.provider, "filter": { "optedInOnly": true } })),
        )
        .await;
    assert_eq!(opted_in["count"], 1);
    let dynamic = s
        .ok(
            "POST",
            "/api/v1/marketing/lists",
            Some(json!({ "orgId": s.provider, "list": {
                "name": unique("Prospects"), "kind": "dynamic",
                "filter": { "relationships": ["prospect"] } } })),
        )
        .await;
    assert!(dynamic["size"].is_null());

    // A static list: Ada and Bob; a stranger from another provider can't go on it.
    let stat = s
        .ok(
            "POST",
            "/api/v1/marketing/lists",
            Some(json!({ "orgId": s.provider, "list": { "name": unique("Acme people"), "kind": "static" } })),
        )
        .await;
    let list_uri = format!("/api/v1/marketing/lists/{}/contacts", id(&stat));
    let added = s
        .ok("POST", &list_uri, Some(json!({ "contactIds": [ada, bob] })))
        .await;
    assert_eq!(added["changed"], 2);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &list_uri,
            Some(json!({ "contactIds": [stranger] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let on = s.ok("GET", &list_uri, None).await;
    assert_eq!(on.as_array().unwrap().len(), 2);

    // Into the campaign: the static list, then the dynamic one, then Ada again.
    let c = s.campaign(&unique("Webinar")).await;
    let cid = id(&c);
    let members_uri = format!("/api/v1/marketing/campaigns/{cid}/members");
    let r = s
        .ok("POST", &members_uri, Some(json!({ "listId": stat["id"] })))
        .await;
    assert_eq!(r["added"], 2);
    let r = s
        .ok(
            "POST",
            &members_uri,
            Some(json!({ "listId": dynamic["id"] })),
        )
        .await;
    assert_eq!(r["added"], 1);
    let r = s
        .ok("POST", &members_uri, Some(json!({ "contactIds": [ada] })))
        .await;
    assert_eq!(
        (r["added"].as_u64(), r["already"].as_u64()),
        (Some(0), Some(1))
    );
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &members_uri,
            Some(json!({ "contactIds": [stranger] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Responses.
    s.ok(
        "POST",
        &format!("{members_uri}/status"),
        Some(json!({ "contactIds": [ada, cy], "status": "registered" })),
    )
    .await;
    s.ok(
        "POST",
        &format!("{members_uri}/status"),
        Some(json!({ "contactIds": [ada], "status": "attended", "note": "Asked about MFA" })),
    )
    .await;
    let members = s.ok("GET", &members_uri, None).await;
    let ada_row = members
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["contactId"] == json!(ada))
        .unwrap();
    assert_eq!(ada_row["status"], "attended");
    assert_eq!(ada_row["note"], "Asked about MFA");
    assert!(ada_row["respondedAt"].is_string());
    let attended = s
        .ok("GET", &format!("{members_uri}?status=attended"), None)
        .await;
    assert_eq!(attended.as_array().unwrap().len(), 1);
    let got = s
        .ok("GET", &format!("/api/v1/marketing/campaigns/{cid}"), None)
        .await;
    assert_eq!(
        (got["members"].as_i64(), got["responded"].as_i64()),
        (Some(3), Some(2))
    );

    // The contact's page shows it.
    let mine = s
        .ok("GET", &format!("/api/v1/contacts/{ada}/marketing"), None)
        .await;
    assert_eq!(mine["campaigns"][0]["status"], "attended");
    assert_eq!(mine["canManage"], true);

    // Workflows see members added and their status changes.
    let events = s.events(cid).await;
    let added = events
        .iter()
        .filter(|e| e.0 == "marketing.member.added")
        .count();
    assert_eq!(added, 3);
    let changes: Vec<_> = events
        .iter()
        .filter(|e| e.0 == "marketing.member.status_changed" && e.1["contactId"] == json!(ada))
        .map(|e| (e.1["previousStatus"].clone(), e.1["status"].clone()))
        .collect();
    assert_eq!(
        changes,
        [
            (json!("targeted"), json!("registered")),
            (json!("registered"), json!("attended"))
        ]
    );

    let r = s
        .ok(
            "POST",
            &format!("{members_uri}/remove"),
            Some(json!({ "contactIds": [bob] })),
        )
        .await;
    assert_eq!(r["changed"], 1);
}

#[tokio::test]
async fn an_unsubscribe_holds_for_the_address_and_only_the_person_can_undo_it() {
    let Some(s) = setup().await else { return };
    let email = format!("{}@acme.example", unique("dana").replace(' ', "."));
    let at_acme = s.contact(s.acme, "Dana", Some(&email)).await;
    let at_globex = s
        .contact(s.globex, "Dana", Some(&email.to_uppercase()))
        .await;
    s.ok(
        "PUT",
        &format!("/api/v1/contacts/{at_acme}/marketing/consent"),
        Some(json!({ "status": "opted_in", "source": "import" })),
    )
    .await;

    // The person unsubscribes (as the unsubscribe page does, in system scope).
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let opted_out = huxley_marketing::consent::suppress(
        &mut tx,
        &ctx,
        &email,
        huxley_marketing::consent::SuppressionReason::Unsubscribed,
        huxley_marketing::consent::ConsentSource::EmailLink,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(opted_out.len(), 2);

    for contact in [at_acme, at_globex] {
        let m = s
            .ok(
                "GET",
                &format!("/api/v1/contacts/{contact}/marketing"),
                None,
            )
            .await;
        assert_eq!(m["consent"]["status"], "opted_out");
        assert_eq!(m["consent"]["source"], "email_link");
        assert_eq!(m["consent"]["suppressed"], "unsubscribed");
    }
    let history = s
        .ok(
            "GET",
            &format!("/api/v1/contacts/{at_acme}/marketing"),
            None,
        )
        .await;
    assert_eq!(history["history"].as_array().unwrap().len(), 2);

    // Staff can't opt them back in, nor pretend to be them.
    let uri = format!("/api/v1/contacts/{at_globex}/marketing/consent");
    let (status, body) = s
        .call(&s.owner, "PUT", &uri, Some(json!({ "status": "opted_in" })))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &uri,
            Some(json!({ "status": "opted_in", "source": "email_link" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The person opting in again (a form) lifts it.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let input: huxley_marketing::consent::ConsentInput =
        serde_json::from_value(json!({ "status": "opted_in", "source": "form" })).unwrap();
    let back = huxley_marketing::consent::set(&mut tx, &ctx, at_globex, &input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(back.suppressed, None);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // leads, opportunities and the ROI
async fn leads_and_opportunities_name_their_campaign_and_add_up_to_its_roi() {
    let Some(s) = setup().await else { return };
    let c = s.campaign(&unique("Ads")).await;
    let cid = c["id"].clone();

    // An opportunity from the campaign, won.
    let o = s
        .ok(
            "POST",
            "/api/v1/opportunities",
            Some(json!({ "orgId": s.acme, "opportunity": {
                "name": "Firewalls", "amount": "1200", "recurring": "100", "campaignId": cid } })),
        )
        .await;
    assert_eq!(o["campaignId"], cid);
    assert_eq!(o["campaignName"], c["name"]);
    let stages = s.ok("GET", "/api/v1/sales/stages", None).await;
    let won = stages
        .as_array()
        .unwrap()
        .iter()
        .find(|st| st["kind"] == "won")
        .unwrap()["id"]
        .clone();
    s.ok(
        "POST",
        &format!("/api/v1/opportunities/{}/move", o["id"].as_str().unwrap()),
        Some(json!({ "stageId": won, "version": o["version"] })),
    )
    .await;

    // A lead from it converts, and the opportunity keeps the campaign.
    let lead = s
        .ok(
            "POST",
            "/api/v1/leads",
            Some(json!({ "orgId": s.provider, "lead": {
                "companyName": unique("Initech"), "firstName": "Peter", "campaignId": cid } })),
        )
        .await;
    assert_eq!(lead["campaignId"], cid);
    let converted = s
        .ok(
            "POST",
            &format!("/api/v1/leads/{}/convert", lead["id"].as_str().unwrap()),
            Some(
                json!({ "opportunity": { "name": "Managed services", "amount": "500" },
                         "version": lead["version"] }),
            ),
        )
        .await;
    assert_eq!(converted["opportunity"]["campaignId"], cid);
    let from = s
        .ok(
            "GET",
            &format!("/api/v1/opportunities?campaignId={}", cid.as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(from.as_array().unwrap().len(), 2);

    // A campaign that doesn't exist.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/opportunities",
            Some(json!({ "orgId": s.acme, "opportunity": { "name": "X", "campaignId": Uuid::now_v7() } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Won 1200 + 12 × 100 = 2400 against a cost of 800: ROI 200%.
    let results = s
        .ok(
            "GET",
            &format!(
                "/api/v1/marketing/campaigns/{}/results",
                cid.as_str().unwrap()
            ),
            None,
        )
        .await;
    let sales = &results["sales"];
    assert_eq!(sales["leads"], 1, "{results}");
    assert_eq!(sales["opportunities"], 2);
    assert_eq!(sales["won"], 1);
    assert_eq!(sales["open"], 1);
    assert_eq!(sales["wonValue"], "2400");
    assert_eq!(sales["pipelineValue"], "500");
    assert_eq!(sales["costPerLead"], "800");
    assert_eq!(sales["roiPercent"], "200");

    // Reports see the same, by campaign.
    let name = c["name"].as_str().unwrap();
    let won = json!({ "source": "campaigns", "measures": [{ "fn": "sum", "field": "won_value" }],
        "filters": [{ "field": "name", "op": "eq", "value": name }] });
    let answer = s.ok("POST", "/api/v1/analytics/query", Some(won)).await;
    assert_eq!(answer["rows"][0][0].as_f64(), Some(2400.0), "{answer}");
    let deals = json!({ "source": "opportunities", "measures": [{ "fn": "count" }],
        "dimensions": [{ "field": "campaign" }],
        "filters": [{ "field": "campaign", "op": "eq", "value": name }] });
    let answer = s.ok("POST", "/api/v1/analytics/query", Some(deals)).await;
    assert_eq!(answer["rows"][0][0], name, "{answer}");
    assert_eq!(answer["rows"][0][1], 2, "{answer}");

    // Someone in marketing without sales sees members only.
    let (_, email) = user(&s.pools, Some(("marketing", s.provider))).await;
    let marketer = login(&s.app, &email).await;
    let (status, results) = s
        .call(
            &marketer,
            "GET",
            &format!(
                "/api/v1/marketing/campaigns/{}/results",
                cid.as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(results["sales"].is_null(), "{results}");
}

#[tokio::test]
async fn who_may_do_what_and_the_module_gate() {
    let Some(s) = setup().await else { return };
    let c = s.campaign(&unique("Gated")).await;
    let ada = s
        .contact(s.acme, "Ada", Some("ada.gate@acme.example"))
        .await;

    // Read-only can look but not change.
    let (_, email) = user(&s.pools, Some(("read_only", s.provider))).await;
    let reader = login(&s.app, &email).await;
    let (status, _) = s
        .call(&reader, "GET", "/api/v1/marketing/campaigns", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &reader,
            "POST",
            &format!("/api/v1/marketing/campaigns/{}/members", id(&c)),
            Some(json!({ "contactIds": [ada] })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &reader,
            "PUT",
            &format!("/api/v1/contacts/{ada}/marketing/consent"),
            Some(json!({ "status": "opted_out" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Marketing at the provider manages; settings are for marketing:configure.
    let (_, email) = user(&s.pools, Some(("marketing", s.provider))).await;
    let marketer = login(&s.app, &email).await;
    let (status, _) = s
        .call(
            &marketer,
            "POST",
            &format!("/api/v1/marketing/campaigns/{}/members", id(&c)),
            Some(json!({ "contactIds": [ada] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let settings = s.ok("GET", "/api/v1/marketing/settings", None).await;
    assert_eq!(settings["consentMode"], "opt_out");
    let (status, _) = s
        .call(
            &marketer,
            "PUT",
            "/api/v1/marketing/settings",
            Some(
                json!({ "consentMode": "opt_in", "sendRate": 30, "version": settings["version"] }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Someone at another provider doesn't see it.
    let (_, email) = user(&s.pools, Some(("marketing", s.other))).await;
    let outsider = login(&s.app, &email).await;
    let (status, _) = s
        .call(
            &outsider,
            "GET",
            &format!("/api/v1/marketing/campaigns/{}", id(&c)),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Turned off at the provider, it's gone there.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_for_org(&mut tx, &ctx, s.provider, "marketing", false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/marketing/campaigns/{}", id(&c)),
            Some(json!({ "name": "Off", "version": c["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
