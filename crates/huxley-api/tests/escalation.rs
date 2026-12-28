//! Support tiers and ticket escalation (sc-183) against a real PostgreSQL:
//! keeping tiers, escalating, requests with their approval or decline,
//! notifications, permissions and scoping. Each test has its own provider,
//! whose tiers its clients' tickets use.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{IsolatedDb, TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

mod support;

const PASSWORD: &str = "escalation api passphrase";
const NOTICES: &str = include_str!(
    "../../huxley-packs/builtin/servicedesk-escalations/workflows/notify-escalation.yaml"
);

struct Setup {
    _db: IsolatedDb,
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    acme: Uuid,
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
    let db = isolated("escalation").await?;
    let pools = db.pools.clone();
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
    for module in ["crm", "servicedesk"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Tier MSP").await;
    let acme = org(&pools, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    Some(Setup {
        _db: db,
        pools,
        app,
        provider,
        acme,
        owner,
    })
}

/// A user, optionally with a built-in role at an organization (else a
/// root owner).
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("tier").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Tier User", PASSWORD)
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

/// A technician (who works tickets) at `org`, signed in.
async fn technician(s: &Setup, org: Uuid) -> (Uuid, String) {
    let (id, email) = user(&s.pools, Some(("technician", org))).await;
    (id, login(&s.app, &email).await)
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

    async fn queue(&self, org: Uuid, name: &str) -> String {
        let q = self
            .ok(
                &self.owner,
                "POST",
                "/api/v1/queues",
                Some(json!({ "orgId": org, "name": unique(name) })),
            )
            .await;
        q["id"].as_str().unwrap().to_owned()
    }

    async fn team(&self, members: &[Uuid]) -> String {
        let team = self
            .ok(
                &self.owner,
                "POST",
                "/api/v1/teams",
                Some(json!({ "name": unique("Escalations") })),
            )
            .await;
        let id = team["id"].as_str().unwrap().to_owned();
        for member in members {
            self.ok(
                &self.owner,
                "PUT",
                &format!("/api/v1/teams/{id}/members/{member}"),
                None,
            )
            .await;
        }
        id
    }

    async fn tier(&self, org: Uuid, name: &str, queue: Option<&str>, team: Option<&str>) -> Value {
        let (status, tier) = self
            .call(
                &self.owner,
                "POST",
                "/api/v1/servicedesk/tiers",
                Some(json!({ "orgId": org, "name": name, "queueId": queue, "teamId": team })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{tier}");
        tier
    }

    async fn ticket(&self, body: Value) -> Value {
        let (status, ticket) = self
            .call(&self.owner, "POST", "/api/v1/tickets", Some(body))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{ticket}");
        ticket
    }

    /// Runs the Service desk escalations pack's workflow on the latest
    /// escalation event about `ticket`, as its trigger would.
    async fn notices(&self, ticket: &Value) {
        let (engine, _) = support::engine(&self.pools);
        let org: Uuid = ticket["orgId"].as_str().unwrap().parse().unwrap();
        let id: Uuid = ticket["id"].as_str().unwrap().parse().unwrap();
        support::on_latest_event(&engine, &self.pools.owner, org, NOTICES, id).await;
    }

    async fn notifications(&self, cookie: &str) -> Vec<Value> {
        let page = self.ok(cookie, "GET", "/api/v1/notifications", None).await;
        page["items"].as_array().cloned().unwrap_or_default()
    }
}

fn url(ticket: &Value) -> String {
    format!("/api/v1/tickets/{}", ticket["id"].as_str().unwrap())
}

fn field(problem: &Value) -> String {
    problem["errors"][0]["pointer"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // keeping tiers, end to end
async fn tiers_are_kept_in_order_by_those_who_configure_the_desk() {
    let Some(s) = setup().await else { return };
    let q1 = s.queue(s.provider, "Helpdesk").await;
    let q2 = s.queue(s.provider, "Engineers").await;
    let team = s.team(&[]).await;
    let t1 = s.tier(s.provider, "Tier 1", Some(&q1), None).await;
    let t2 = s.tier(s.provider, "Tier 2", Some(&q2), Some(&team)).await;
    let t3 = s.tier(s.provider, "Tier 3", None, Some(&team)).await;
    assert_eq!(t1["position"], 0);
    assert_eq!(t2["position"], 1);
    assert!(t2["queueName"].as_str().is_some());
    assert_eq!(t3["teamId"].as_str(), Some(team.as_str()));

    let listed = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/servicedesk/tiers?orgId={}", s.provider),
            None,
        )
        .await;
    let names: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Tier 1", "Tier 2", "Tier 3"]);

    // A tier needs a queue or a team, a name of its own, and a queue of its
    // organization or above.
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/servicedesk/tiers",
            Some(json!({ "orgId": s.provider, "name": "Tier 4" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&problem), "/queueId");
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/servicedesk/tiers",
            Some(json!({ "orgId": s.provider, "name": "tier 1", "teamId": team })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(field(&problem), "/name");
    let root = ensure_root(&s.pools).await;
    let other = org(&s.pools, root, huxley_orgs::OrgKind::Provider, "Other MSP").await;
    let theirs = s.queue(other, "Their desk").await;
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/servicedesk/tiers",
            Some(json!({ "orgId": s.provider, "name": "Tier 4", "queueId": theirs })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&problem), "/queueId");

    // Changing one needs the version read.
    let id = t3["id"].as_str().unwrap();
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/servicedesk/tiers/{id}"),
            Some(json!({ "name": "Tier 3", "teamId": team, "version": 99 })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let renamed = s
        .ok(
            &s.owner,
            "PUT",
            &format!("/api/v1/servicedesk/tiers/{id}"),
            Some(
                json!({ "name": "Specialists", "description": "Vendors and architects",
                         "queueId": q2, "teamId": team, "version": t3["version"] }),
            ),
        )
        .await;
    assert_eq!(renamed["name"], "Specialists");
    assert_eq!(renamed["queueId"].as_str(), Some(q2.as_str()));

    // Reordering names each tier once.
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/servicedesk/tiers/order",
            Some(json!({ "orgId": s.provider, "ids": [t1["id"], t2["id"]] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let order = s
        .ok(
            &s.owner,
            "PUT",
            "/api/v1/servicedesk/tiers/order",
            Some(json!({ "orgId": s.provider, "ids": [t1["id"], id, t2["id"]] })),
        )
        .await;
    let names: Vec<&str> = order
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Tier 1", "Specialists", "Tier 2"]);

    // Technicians read tiers but don't keep them.
    let (_, tech) = technician(&s, s.provider).await;
    let seen = s
        .ok(
            &tech,
            "GET",
            &format!("/api/v1/servicedesk/tiers?orgId={}", s.provider),
            None,
        )
        .await;
    assert_eq!(seen.as_array().unwrap().len(), 3);
    let (status, _) = s
        .call(
            &tech,
            "POST",
            "/api/v1/servicedesk/tiers",
            Some(json!({ "orgId": s.provider, "name": "Mine", "teamId": team })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &tech,
            "DELETE",
            &format!("/api/v1/servicedesk/tiers/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/servicedesk/tiers/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let left = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/servicedesk/tiers?orgId={}", s.provider),
            None,
        )
        .await;
    assert_eq!(left.as_array().unwrap().len(), 2);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a ticket's way up the tiers
async fn escalating_moves_a_ticket_up_a_tier_until_the_top() {
    let Some(s) = setup().await else { return };
    let (tech_id, _) = technician(&s, s.provider).await;
    let q1 = s.queue(s.provider, "Helpdesk").await;
    let q2 = s.queue(s.provider, "Engineers").await;
    let t2_team = s.team(&[]).await;
    let t3_team = s.team(&[]).await;
    s.tier(s.provider, "Tier 1", Some(&q1), None).await;
    s.tier(s.provider, "Tier 2", Some(&q2), Some(&t2_team))
        .await;
    s.tier(s.provider, "Tier 3", None, Some(&t3_team)).await;

    // In the Tier 1 queue, it's at Tier 1.
    let t = s
        .ticket(
            json!({ "orgId": s.acme, "title": "VPN drops", "queueId": q1,
                        "assigneeUserId": tech_id }),
        )
        .await;
    assert_eq!(t["tierName"], "Tier 1");
    let state = s
        .ok(&s.owner, "GET", &format!("{}/escalation", url(&t)), None)
        .await;
    assert_eq!(state["hasTiers"], true);
    assert_eq!(state["tier"]["name"], "Tier 1");
    assert_eq!(state["next"]["name"], "Tier 2");
    assert_eq!(state["canEscalate"], true);
    assert!(state["pending"].is_null());

    // Escalating needs a reason.
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            &format!("{}/escalate", url(&t)),
            Some(json!({ "reason": "  " })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&problem), "/reason");

    // Up to Tier 2: its queue and team, and nobody assigned.
    let up = s
        .ok(
            &s.owner,
            "POST",
            &format!("{}/escalate", url(&t)),
            Some(json!({ "reason": "Needs a network engineer" })),
        )
        .await;
    assert_eq!(up["tierName"], "Tier 2");
    assert_eq!(up["queueId"].as_str(), Some(q2.as_str()));
    assert_eq!(up["assigneeTeamId"].as_str(), Some(t2_team.as_str()));
    assert!(up["assigneeUserId"].is_null());
    let activity = s
        .ok(&s.owner, "GET", &format!("{}/activity", url(&t)), None)
        .await;
    let escalated = activity
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "escalated")
        .expect("an escalated activity");
    assert_eq!(escalated["details"]["from"], "Tier 1");
    assert_eq!(escalated["details"]["to"], "Tier 2");
    assert_eq!(escalated["details"]["reason"], "Needs a network engineer");

    // Tier 3 has no queue: the ticket keeps Tier 2's, with Tier 3's team.
    let top = s
        .ok(
            &s.owner,
            "POST",
            &format!("{}/escalate", url(&t)),
            Some(json!({ "reason": "Vendor bug" })),
        )
        .await;
    assert_eq!(top["tierName"], "Tier 3");
    assert_eq!(top["queueId"].as_str(), Some(q2.as_str()));
    assert_eq!(top["assigneeTeamId"].as_str(), Some(t3_team.as_str()));

    // Nothing is above the top.
    let state = s
        .ok(&s.owner, "GET", &format!("{}/escalation", url(&t)), None)
        .await;
    assert!(state["next"].is_null());
    let (status, problem) = s
        .call(
            &s.owner,
            "POST",
            &format!("{}/escalate", url(&t)),
            Some(json!({ "reason": "More" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&problem), "/tier");

    // Moved back to the Tier 1 queue by hand, it follows its queue again.
    let back = s
        .ok(
            &s.owner,
            "PATCH",
            &url(&t),
            Some(json!({ "version": top["version"], "queueId": q1 })),
        )
        .await;
    assert_eq!(back["tierName"], "Tier 1");

    // A ticket at no tier goes to the second.
    let loose = s
        .ticket(json!({ "orgId": s.acme, "title": "No queue" }))
        .await;
    assert!(loose["tierId"].is_null());
    let up = s
        .ok(
            &s.owner,
            "POST",
            &format!("{}/escalate", url(&loose)),
            Some(json!({ "reason": "Straight to engineers" })),
        )
        .await;
    assert_eq!(up["tierName"], "Tier 2");
    assert_eq!(up["queueId"].as_str(), Some(q2.as_str()));

    // Tickets where no tiers are set up can't be escalated.
    let root = ensure_root(&s.pools).await;
    let bare = org(&s.pools, root, huxley_orgs::OrgKind::Provider, "No tiers").await;
    let client = org(&s.pools, bare, huxley_orgs::OrgKind::Client, "Initech").await;
    let plain = s
        .ticket(json!({ "orgId": client, "title": "Printer" }))
        .await;
    let state = s
        .ok(
            &s.owner,
            "GET",
            &format!("{}/escalation", url(&plain)),
            None,
        )
        .await;
    assert_eq!(state["hasTiers"], false);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("{}/escalate", url(&plain)),
            Some(json!({ "reason": "Help" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a request's whole life
async fn technicians_ask_and_approvers_approve_or_decline() {
    let Some(s) = setup().await else { return };
    let (tech_id, tech) = technician(&s, s.provider).await;
    // The approver: an administrator at the provider, in Tier 2's team.
    let (lead_id, lead_email) = user(&s.pools, Some(("admin", s.provider))).await;
    let lead = login(&s.app, &lead_email).await;
    let q1 = s.queue(s.provider, "Helpdesk").await;
    let q2 = s.queue(s.provider, "Engineers").await;
    let team = s.team(&[lead_id]).await;
    s.tier(s.provider, "Tier 1", Some(&q1), None).await;
    s.tier(s.provider, "Tier 2", Some(&q2), Some(&team)).await;
    let t = s
        .ticket(
            json!({ "orgId": s.acme, "title": "Server down", "queueId": q1,
                        "assigneeUserId": tech_id }),
        )
        .await;

    // Technicians can't escalate, but can ask.
    let state = s
        .ok(&tech, "GET", &format!("{}/escalation", url(&t)), None)
        .await;
    assert_eq!(state["canEscalate"], false);
    assert_eq!(state["canRequest"], true);
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("{}/escalate", url(&t)),
            Some(json!({ "reason": "Please" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, problem) = s
        .call(
            &tech,
            "POST",
            &format!("{}/escalation-request", url(&t)),
            Some(json!({ "reason": "" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&problem), "/reason");
    let (status, request) = s
        .call(
            &tech,
            "POST",
            &format!("{}/escalation-request", url(&t)),
            Some(json!({ "reason": "RAID controller failed" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{request}");
    assert_eq!(request["status"], "pending");
    assert_eq!(
        request["requestedBy"].as_str(),
        Some(tech_id.to_string().as_str())
    );

    // One at a time.
    let (status, problem) = s
        .call(
            &tech,
            "POST",
            &format!("{}/escalation-request", url(&t)),
            Some(json!({ "reason": "Again" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");

    // The approver is told, and finds it among the requested tickets.
    Box::pin(s.notices(&t)).await;
    let told = s.notifications(&lead).await;
    assert!(
        told.iter()
            .any(|n| n["kind"] == "ticket.escalation_requested"
                && n["body"]
                    .as_str()
                    .unwrap()
                    .contains("RAID controller failed")),
        "{told:?}"
    );
    let requested = s
        .ok(
            &lead,
            "GET",
            &format!("/api/v1/tickets?escalation=requested&orgId={}", s.acme),
            None,
        )
        .await;
    let ids: Vec<&str> = requested["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [t["id"].as_str().unwrap()]);
    let state = s
        .ok(&lead, "GET", &format!("{}/escalation", url(&t)), None)
        .await;
    assert_eq!(state["pending"]["reason"], "RAID controller failed");
    assert_eq!(state["canEscalate"], true);

    // The asker can't decide; declining needs a note.
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("{}/escalation-request/approve", url(&t)),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, problem) = s
        .call(
            &lead,
            "POST",
            &format!("{}/escalation-request/decline", url(&t)),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&problem), "/note");
    let declined = s
        .ok(
            &lead,
            "POST",
            &format!("{}/escalation-request/decline", url(&t)),
            Some(json!({ "note": "Try the spare controller first" })),
        )
        .await;
    assert_eq!(declined["status"], "declined");
    assert_eq!(declined["decisionNote"], "Try the spare controller first");
    Box::pin(s.notices(&t)).await;
    let told = s.notifications(&tech).await;
    assert!(
        told.iter().any(|n| n["kind"] == "ticket.escalation_decided"
            && n["body"].as_str().unwrap().contains("spare controller")),
        "{told:?}"
    );
    let still = s.ok(&tech, "GET", &url(&t), None).await;
    assert_eq!(still["tierName"], "Tier 1");
    assert_eq!(
        still["assigneeUserId"].as_str(),
        Some(tech_id.to_string().as_str())
    );

    // Nothing waits now.
    let (status, _) = s
        .call(
            &lead,
            "POST",
            &format!("{}/escalation-request/approve", url(&t)),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Asked again, and approved: escalated.
    s.ok(
        &tech,
        "POST",
        &format!("{}/escalation-request", url(&t)),
        Some(json!({ "reason": "Spare failed too" })),
    )
    .await;
    let up = s
        .ok(
            &lead,
            "POST",
            &format!("{}/escalation-request/approve", url(&t)),
            Some(json!({ "note": "Taking it" })),
        )
        .await;
    assert_eq!(up["tierName"], "Tier 2");
    assert_eq!(up["queueId"].as_str(), Some(q2.as_str()));
    assert!(up["assigneeUserId"].is_null());
    let state = s
        .ok(&tech, "GET", &format!("{}/escalation", url(&t)), None)
        .await;
    assert!(state["pending"].is_null());
    Box::pin(s.notices(&t)).await;
    let told = s.notifications(&tech).await;
    assert!(
        told.iter().any(|n| n["kind"] == "ticket.escalation_decided"
            && n["title"].as_str().unwrap().contains("Tier 2")),
        "{told:?}"
    );
    let activity = s
        .ok(&tech, "GET", &format!("{}/activity", url(&t)), None)
        .await;
    let kinds: Vec<&str> = activity
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"].as_str().unwrap())
        .filter(|k| k.starts_with("escalat"))
        .collect();
    assert_eq!(
        kinds,
        [
            "escalation_requested",
            "escalation_declined",
            "escalation_requested",
            "escalated"
        ]
    );
    let escalated = activity
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "escalated")
        .unwrap();
    assert_eq!(escalated["details"]["reason"], "Spare failed too");
    assert_eq!(escalated["details"]["note"], "Taking it");

    // Only the asker withdraws a request.
    let other = s
        .ticket(json!({ "orgId": s.acme, "title": "Slow email", "queueId": q1 }))
        .await;
    s.ok(
        &tech,
        "POST",
        &format!("{}/escalation-request", url(&other)),
        Some(json!({ "reason": "Exchange expert needed" })),
    )
    .await;
    let (status, _) = s
        .call(
            &lead,
            "DELETE",
            &format!("{}/escalation-request", url(&other)),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let withdrawn = s
        .ok(
            &tech,
            "DELETE",
            &format!("{}/escalation-request", url(&other)),
            None,
        )
        .await;
    assert_eq!(withdrawn["status"], "withdrawn");

    // Escalating directly approves a request waiting.
    s.ok(
        &tech,
        "POST",
        &format!("{}/escalation-request", url(&other)),
        Some(json!({ "reason": "Still slow" })),
    )
    .await;
    s.ok(
        &lead,
        "POST",
        &format!("{}/escalate", url(&other)),
        Some(json!({ "reason": "On it" })),
    )
    .await;
    let state = s
        .ok(&lead, "GET", &format!("{}/escalation", url(&other)), None)
        .await;
    assert!(state["pending"].is_null());
}

#[tokio::test]
async fn other_providers_cannot_see_or_escalate_tickets() {
    let Some(s) = setup().await else { return };
    let q1 = s.queue(s.provider, "Helpdesk").await;
    let q2 = s.queue(s.provider, "Engineers").await;
    s.tier(s.provider, "Tier 1", Some(&q1), None).await;
    s.tier(s.provider, "Tier 2", Some(&q2), None).await;
    let t = s
        .ticket(json!({ "orgId": s.acme, "title": "Secret", "queueId": q1 }))
        .await;

    let root = ensure_root(&s.pools).await;
    let other = org(&s.pools, root, huxley_orgs::OrgKind::Provider, "Rival MSP").await;
    let (_, rival) = technician(&s, other).await;
    let (_, rival_admin_email) = user(&s.pools, Some(("admin", other))).await;
    let rival_admin = login(&s.app, &rival_admin_email).await;
    for (cookie, method, path, body) in [
        (&rival, "GET", "escalation", None),
        (
            &rival,
            "POST",
            "escalation-request",
            Some(json!({ "reason": "Mine now" })),
        ),
        (
            &rival_admin,
            "POST",
            "escalate",
            Some(json!({ "reason": "Mine now" })),
        ),
        (
            &rival_admin,
            "POST",
            "escalation-request/decline",
            Some(json!({ "note": "No" })),
        ),
    ] {
        let (status, _) = s
            .call(cookie, method, &format!("{}/{path}", url(&t)), body)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
    }
    // Their tier list doesn't show ours.
    let theirs = s
        .ok(&rival_admin, "GET", "/api/v1/servicedesk/tiers", None)
        .await;
    assert!(
        theirs
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["orgId"].as_str() != Some(s.provider.to_string().as_str()))
    );
    let untouched = s.ok(&s.owner, "GET", &url(&t), None).await;
    assert_eq!(untouched["tierName"], "Tier 1");
}

/// Whether `cookie`'s owner was told about an escalation request
/// mentioning `reason`.
async fn told_of(s: &Setup, cookie: &str, reason: &str) -> bool {
    s.notifications(cookie).await.iter().any(|n| {
        n["kind"] == "ticket.escalation_requested"
            && n["body"].as_str().is_some_and(|b| b.contains(reason))
    })
}

#[tokio::test]
async fn with_nobody_at_the_next_tier_requests_go_to_approvers_at_the_provider() {
    let Some(s) = setup().await else { return };
    let (tech_id, tech) = technician(&s, s.provider).await;
    // An administrator at the provider, in no tier's team or queue.
    let (_, admin_email) = user(&s.pools, Some(("admin", s.provider))).await;
    let admin = login(&s.app, &admin_email).await;
    let q1 = s.queue(s.provider, "Helpdesk").await;
    let q2 = s.queue(s.provider, "Engineers").await;
    s.tier(s.provider, "Tier 1", Some(&q1), None).await;
    s.tier(s.provider, "Tier 2", Some(&q2), None).await;

    // A client's ticket, and one of the provider's own.
    for (org, reason) in [
        (s.acme, unique("Client firewall")),
        (s.provider, unique("Internal VPN")),
    ] {
        let t = s
            .ticket(json!({ "orgId": org, "title": "Down", "queueId": q1,
                            "assigneeUserId": tech_id }))
            .await;
        s.ok(
            &tech,
            "POST",
            &format!("{}/escalation-request", url(&t)),
            Some(json!({ "reason": reason })),
        )
        .await;
        // The provider's approver hears of it; the root owner, who holds
        // `ticket:escalate` everywhere from above the provider, doesn't.
        Box::pin(s.notices(&t)).await;
        assert!(told_of(&s, &admin, &reason).await, "{reason}");
        assert!(!told_of(&s, &s.owner, &reason).await, "{reason}");
        assert!(!told_of(&s, &tech, &reason).await, "{reason}");
    }
}

#[tokio::test]
async fn escalating_needs_ticket_escalate_not_ticket_write() {
    let Some(s) = setup().await else { return };
    let q1 = s.queue(s.provider, "Helpdesk").await;
    let q2 = s.queue(s.provider, "Engineers").await;
    s.tier(s.provider, "Tier 1", Some(&q1), None).await;
    s.tier(s.provider, "Tier 2", Some(&q2), None).await;
    let t = s
        .ticket(json!({ "orgId": s.acme, "title": "Server down", "queueId": q1 }))
        .await;

    // Someone who reads tickets and escalates them, but doesn't edit them.
    let key = unique("escalator").replace([' ', '-'], "_").to_lowercase();
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO roles (id, key, name, permissions) \
         VALUES ($1, $2, 'Escalator', ARRAY['ticket:read', 'ticket:escalate'])",
    )
    .bind(Uuid::now_v7())
    .bind(&key)
    .execute(&mut *tx)
    .await
    .unwrap();
    let email = format!("{}@example.com", unique("escalator").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Escalator", PASSWORD)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) \
         SELECT $1, $2, id, $3 FROM roles WHERE key = $4",
    )
    .bind(Uuid::now_v7())
    .bind(u.id)
    .bind(s.provider)
    .bind(&key)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let escalator = login(&s.app, &email).await;

    let state = s
        .ok(&escalator, "GET", &format!("{}/escalation", url(&t)), None)
        .await;
    assert_eq!(state["canEscalate"], true);
    assert_eq!(state["canRequest"], false);
    let escalated = s
        .ok(
            &escalator,
            "POST",
            &format!("{}/escalate", url(&t)),
            Some(json!({ "reason": "Needs an engineer" })),
        )
        .await;
    assert_eq!(escalated["tierName"], "Tier 2");
    // Asking (rather than escalating) is for those who work the ticket.
    let (status, _) = s
        .call(
            &escalator,
            "POST",
            &format!("{}/escalation-request", url(&t)),
            Some(json!({ "reason": "Please" })),
        )
        .await;
    // (Not found: tickets you can't write are out of its scope.)
    assert_eq!(status, StatusCode::NOT_FOUND);
}
