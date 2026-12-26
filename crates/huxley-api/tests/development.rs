//! Development (ADR-131) over HTTP, against a real PostgreSQL: stories for
//! internal and client work, the board, epics, iterations, states and
//! labels, who may do what, and the events workflows see.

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

const PASSWORD: &str = "development api passphrase";

struct Setup {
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
    for module in ["crm", "development"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Dev MSP").await;
    let acme = org(&pools, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    Some(Setup {
        pools,
        app,
        provider,
        acme,
        owner,
    })
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("sales").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Sales User", PASSWORD)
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
}

impl Setup {
    async fn story(&self, cookie: &str, org: Uuid, story: Value) -> (StatusCode, Value) {
        self.call(
            cookie,
            "POST",
            "/api/v1/dev/stories",
            Some(json!({ "orgId": org, "story": story })),
        )
        .await
    }

    async fn states(&self) -> Vec<Value> {
        let (status, all) = self
            .call(&self.owner, "GET", "/api/v1/dev/states", None)
            .await;
        assert_eq!(status, StatusCode::OK, "{all}");
        all.as_array().unwrap().clone()
    }

    async fn state_named(&self, name: &str) -> String {
        self.states()
            .await
            .into_iter()
            .find(|s| s["name"] == name)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story's life, start to end
async fn stories_are_internal_or_for_a_client_and_move_on_the_board() {
    let Some(s) = setup().await else { return };
    let (tech_id, tech) = user(&s.pools, Some(("technician", s.provider))).await;
    let tech = login(&s.app, &tech).await;
    let ready = s.state_named("Ready").await;
    let done = s.state_named("Done").await;

    // Internal work isn't billable; a client's is by default.
    let (status, internal) = s
        .story(
            &tech,
            s.provider,
            json!({ "title": "Faster login", "ownerIds": [tech_id],
                                          "estimate": 3, "storyType": "bug" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{internal}");
    assert_eq!(internal["billable"], false);
    assert_eq!(internal["forClient"], false);
    assert_eq!(internal["stateName"], "Backlog");
    assert_eq!(internal["requesterUserId"], json!(tech_id));
    let reference = internal["reference"].as_str().unwrap();
    assert_eq!(reference, format!("DEV-{}", internal["number"]));
    let (status, _) = s
        .story(
            &tech,
            s.provider,
            json!({ "title": "Bill me", "billable": true }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, portal) = s
        .story(
            &tech,
            s.acme,
            json!({ "title": "Client portal", "description": "**Bold** plan",
                                      "stateId": ready }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{portal}");
    assert_eq!(portal["billable"], true);
    assert!(portal["orgName"].as_str().unwrap().starts_with("Acme"));

    // One story has its description as HTML.
    let uri = format!("/api/v1/dev/stories/{}", portal["id"].as_str().unwrap());
    let (_, got) = s.call(&tech, "GET", &uri, None).await;
    assert!(
        got["descriptionHtml"]
            .as_str()
            .unwrap()
            .contains("<strong>Bold</strong>")
    );

    // Searching by number or title; filtering by owner.
    let q = format!("/api/v1/dev/stories?search={reference}");
    let (_, found) = s.call(&tech, "GET", &q, None).await;
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    let (_, mine) = s
        .call(&tech, "GET", "/api/v1/dev/stories?ownerId=me", None)
        .await;
    assert_eq!(mine.as_array().unwrap().len(), 1);
    assert_eq!(mine[0]["id"], internal["id"]);

    // Moving onto the board above the client story, then to done.
    let move_uri = format!(
        "/api/v1/dev/stories/{}/move",
        internal["id"].as_str().unwrap()
    );
    let (status, moved) = s
        .call(
            &tech,
            "POST",
            &move_uri,
            Some(json!({ "stateId": ready, "beforeId": portal["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert!(moved["position"].as_f64().unwrap() < portal["position"].as_f64().unwrap());
    let q = format!("/api/v1/dev/stories?stateId={ready}&orgId={}", s.provider);
    let (_, column) = s.call(&tech, "GET", &q, None).await;
    assert_eq!(column[0]["id"], internal["id"]);
    let (_, finished) = s
        .call(&tech, "POST", &move_uri, Some(json!({ "stateId": done })))
        .await;
    assert!(finished["completedAt"].is_string());
    assert_eq!(finished["stateCategory"], "done");

    // Workflows see it: created, then moved (state_changed and updated).
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM events_outbox WHERE subject_id = $1 ORDER BY id",
    )
    .bind(Uuid::parse_str(internal["id"].as_str().unwrap()).unwrap())
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(events.first().map(String::as_str), Some("story.created"));
    assert!(events.iter().any(|e| e == "story.state_changed"));

    // Changing it: a stale version conflicts; archiving hides it.
    let change = json!({ "title": "Faster sign-in", "storyType": "bug", "ownerIds": [tech_id],
                         "estimate": 5, "version": finished["version"], "archived": true });
    let iuri = format!("/api/v1/dev/stories/{}", internal["id"].as_str().unwrap());
    let (status, changed) = s.call(&tech, "PUT", &iuri, Some(change.clone())).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["archived"], true);
    assert_eq!(changed["stateName"], "Done");
    let (status, _) = s.call(&tech, "PUT", &iuri, Some(change)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let q = format!("/api/v1/dev/stories?orgId={}", s.provider);
    let (_, left) = s.call(&tech, "GET", &q, None).await;
    assert_eq!(left.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn who_may_do_what() {
    let Some(s) = setup().await else { return };
    let (_, viewer) = user(&s.pools, Some(("read_only", s.provider))).await;
    let viewer = login(&s.app, &viewer).await;
    let (_, client_tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let client_tech = login(&s.app, &client_tech).await;
    let (_, ours) = s
        .story(&s.owner, s.provider, json!({ "title": "Ours" }))
        .await;

    // Read-only sees but can't write; a technician at the client can't see
    // the provider's internal work.
    let (status, _) = s.story(&viewer, s.provider, json!({ "title": "No" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let uri = format!("/api/v1/dev/stories/{}", ours["id"].as_str().unwrap());
    let (status, _) = s.call(&viewer, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(&viewer, "PUT", &uri, Some(json!({ "title": "Mine now" })))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s.call(&client_tech, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // States and labels are set up with dev:configure only.
    let (status, _) = s
        .call(
            &viewer,
            "POST",
            "/api/v1/dev/labels",
            Some(json!({ "name": "nope" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &client_tech,
            "POST",
            "/api/v1/dev/states",
            Some(json!({ "name": "QA", "category": "started" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Iterations: anyone who writes stories somewhere plans them.
    let (status, _) = s
        .call(
            &viewer,
            "POST",
            "/api/v1/dev/iterations",
            Some(json!({ "name": "Sprint", "startsOn": "2027-01-04", "endsOn": "2027-01-15" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, it) = s
        .call(&client_tech, "POST", "/api/v1/dev/iterations",
              Some(json!({ "name": unique("Sprint"), "startsOn": "2027-01-04", "endsOn": "2027-01-15" })))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{it}");
}

#[tokio::test]
async fn epics_iterations_states_and_labels() {
    let Some(s) = setup().await else { return };
    // A label and an iteration; a story with them in an epic.
    let (status, label) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/dev/labels",
            Some(json!({ "name": unique("ux"), "color": "violet" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{label}");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/dev/labels",
            Some(json!({ "name": "x", "color": "plaid" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, it) = s
        .call(&s.owner, "POST", "/api/v1/dev/iterations",
              Some(json!({ "name": unique("Sprint"), "startsOn": "2027-02-01", "endsOn": "2027-02-12" })))
        .await;
    let (status, bad) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/dev/iterations",
            Some(json!({ "name": "Backwards", "startsOn": "2027-02-12", "endsOn": "2027-02-01" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let (status, epic) = s
        .call(&s.owner, "POST", "/api/v1/dev/epics",
              Some(json!({ "orgId": s.acme, "epic": { "name": "Portal v2", "deadline": "2027-03-01" } })))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{epic}");
    let done = s.state_named("Done").await;
    for (title, state) in [("One", None), ("Two", Some(done.clone()))] {
        let (status, story) = s
            .story(
                &s.owner,
                s.acme,
                json!({ "title": title, "epicId": epic["id"],
                     "iterationId": it["id"], "labelIds": [label["id"]], "estimate": 2,
                     "stateId": state }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{story}");
        assert_eq!(story["epicName"], "Portal v2");
    }
    // An epic of another organization doesn't fit.
    let (status, _) = s
        .story(
            &s.owner,
            s.provider,
            json!({ "title": "Wrong", "epicId": epic["id"] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // The epic's progress.
    let uri = format!("/api/v1/dev/epics/{}", epic["id"].as_str().unwrap());
    let (_, got) = s.call(&s.owner, "GET", &uri, None).await;
    assert_eq!(got["stories"], 2);
    assert_eq!(got["storiesDone"], 1);
    assert_eq!(got["points"], 4);
    assert_eq!(got["pointsDone"], 2);
    let q = format!(
        "/api/v1/dev/stories?labelId={}",
        label["id"].as_str().unwrap()
    );
    let (_, labelled) = s.call(&s.owner, "GET", &q, None).await;
    assert_eq!(labelled.as_array().unwrap().len(), 2);

    // Deleting the label takes it off the stories.
    let luri = format!("/api/v1/dev/labels/{}", label["id"].as_str().unwrap());
    let (status, _) = s.call(&s.owner, "DELETE", &luri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, labelled) = s.call(&s.owner, "GET", &q, None).await;
    assert_eq!(labelled.as_array().unwrap().len(), 0);

    // A new state; one in use can't be deleted.
    let (status, qa) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/dev/states",
            Some(json!({ "name": unique("QA"), "category": "started" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{qa}");
    let suri = format!("/api/v1/dev/states/{done}");
    let (status, why) = s.call(&s.owner, "DELETE", &suri, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{why}");
    let quri = format!("/api/v1/dev/states/{}", qa["id"].as_str().unwrap());
    let (status, _) = s.call(&s.owner, "DELETE", &quri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Without the module, nothing.
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_for_org(&mut tx, &ctx, s.provider, "development", false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, _) = s.story(&s.owner, s.acme, json!({ "title": "Off" })).await;
    assert_ne!(status, StatusCode::CREATED);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story worked on, start to end
async fn comments_tasks_and_links() {
    let Some(s) = setup().await else { return };
    let (_, tech) = user(&s.pools, Some(("technician", s.provider))).await;
    let tech = login(&s.app, &tech).await;
    let (pat_id, pat) = user(&s.pools, Some(("technician", s.provider))).await;
    let pat = login(&s.app, &pat).await;
    let (_, viewer) = user(&s.pools, Some(("read_only", s.provider))).await;
    let viewer = login(&s.app, &viewer).await;
    let (_, first) = s.story(&tech, s.provider, json!({ "title": "API" })).await;
    let (_, second) = s.story(&tech, s.acme, json!({ "title": "Portal" })).await;
    let base = format!("/api/v1/dev/stories/{}", first["id"].as_str().unwrap());

    // A comment mentioning Pat tells Pat; a reply to it; not to a reply.
    let (status, comment) = s
        .call(
            &tech,
            "POST",
            &format!("{base}/comments"),
            Some(json!({ "body": "Can you **review**, @Pat?", "mentions": [pat_id] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{comment}");
    assert!(
        comment["bodyHtml"]
            .as_str()
            .unwrap()
            .contains("<strong>review</strong>")
    );
    let told: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notifications WHERE user_id = $1 AND kind = 'dev.mentioned'",
    )
    .bind(pat_id)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(told, 1);
    let (status, reply) = s
        .call(
            &pat,
            "POST",
            &format!("{base}/comments"),
            Some(json!({ "body": "On it", "parentId": comment["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    let (status, _) = s
        .call(
            &pat,
            "POST",
            &format!("{base}/comments"),
            Some(json!({ "body": "Deeper", "parentId": reply["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Read-only people read but don't comment; only the author deletes.
    let (status, all) = s
        .call(&viewer, "GET", &format!("{base}/comments"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all.as_array().unwrap().len(), 2);
    let (status, _) = s
        .call(
            &viewer,
            "POST",
            &format!("{base}/comments"),
            Some(json!({ "body": "Hi" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let curi = format!("{base}/comments/{}", comment["id"].as_str().unwrap());
    let (status, _) = s.call(&pat, "DELETE", &curi, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s.call(&tech, "DELETE", &curi, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, all) = s
        .call(&tech, "GET", &format!("{base}/comments"), None)
        .await;
    assert_eq!(all.as_array().unwrap().len(), 0, "replies go with it");

    // Tasks: added in order, ticked, deleted.
    for text in ["Write it", "Test it"] {
        let (status, _) = s
            .call(
                &tech,
                "POST",
                &format!("{base}/tasks"),
                Some(json!({ "text": text })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (_, tasks) = s.call(&tech, "GET", &format!("{base}/tasks"), None).await;
    assert_eq!(tasks[0]["text"], "Write it");
    let turi = format!("{base}/tasks/{}", tasks[0]["id"].as_str().unwrap());
    let (_, ticked) = s
        .call(
            &tech,
            "PUT",
            &turi,
            Some(json!({ "text": "Write it", "done": true })),
        )
        .await;
    assert_eq!(ticked["done"], true);
    let (status, _) = s.call(&tech, "DELETE", &turi, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Links: by reference, seen from both sides.
    let (status, links) = s
        .call(
            &tech,
            "POST",
            &format!("{base}/links"),
            Some(json!({ "verb": "blocks", "story": second["reference"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{links}");
    assert_eq!(links[0]["relation"], "blocks");
    assert_eq!(links[0]["reference"], second["reference"]);
    let buri = format!(
        "/api/v1/dev/stories/{}/links",
        second["id"].as_str().unwrap()
    );
    let (_, theirs) = s.call(&tech, "GET", &buri, None).await;
    assert_eq!(theirs[0]["relation"], "blocked_by");
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("{base}/links"),
            Some(json!({ "verb": "relates_to", "story": first["reference"] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "not to itself");
    let luri = format!("{buri}/{}", theirs[0]["id"].as_str().unwrap());
    let (status, _) = s.call(&tech, "DELETE", &luri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, links) = s.call(&tech, "GET", &format!("{base}/links"), None).await;
    assert_eq!(links.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn time_on_a_client_story_is_billed() {
    let Some(s) = setup().await else { return };
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    for module in ["servicedesk", "contracts", "billing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/billing/settings",
            Some(
                json!({ "orgId": s.provider, "hourlyRate": "120", "currency": "USD",
                           "paymentDays": 30, "approvedTimeOnly": false }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, kinds) = s
        .call(&s.owner, "GET", "/api/v1/dev/work-types", None)
        .await;
    let remote = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["name"] == "Remote support")
        .unwrap()["id"]
        .clone();
    let day: String = sqlx::query_scalar("SELECT (current_date - 1)::text")
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();

    // Client work, billable; client work marked not billable; internal work.
    let (_, billed) = s
        .story(&s.owner, s.acme, json!({ "title": "Portal SSO" }))
        .await;
    let (_, free) = s
        .story(
            &s.owner,
            s.acme,
            json!({ "title": "Goodwill fix", "billable": false }),
        )
        .await;
    let (_, internal) = s
        .story(&s.owner, s.provider, json!({ "title": "Refactor" }))
        .await;
    for (story, minutes) in [(&billed, 60), (&billed, 30), (&free, 45), (&internal, 120)] {
        let uri = format!("/api/v1/dev/stories/{}/time", story["id"].as_str().unwrap());
        let (status, entry) = s
            .call(
                &s.owner,
                "POST",
                &uri,
                Some(json!({ "workTypeId": remote, "workedOn": day, "minutes": minutes })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{entry}");
        assert_eq!(entry["storyReference"], story["reference"]);
        assert_eq!(entry["billable"], story["billable"]);
    }
    let uri = format!(
        "/api/v1/dev/stories/{}/time",
        billed["id"].as_str().unwrap()
    );
    let (_, logged) = s.call(&s.owner, "GET", &uri, None).await;
    assert_eq!(logged.as_array().unwrap().len(), 2);

    // A billing run for the client: one line for the billable story.
    let (status, run) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/billing/runs",
            Some(json!({ "orgId": s.provider, "from": day, "to": day, "clients": [s.acme] })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    let q = format!("/api/v1/invoices?runId={}", run["id"].as_str().unwrap());
    let (_, invoices) = s.call(&s.owner, "GET", &q, None).await;
    assert_eq!(invoices.as_array().unwrap().len(), 1, "{invoices}");
    let iuri = format!("/api/v1/invoices/{}", invoices[0]["id"].as_str().unwrap());
    let (_, invoice) = s.call(&s.owner, "GET", &iuri, None).await;
    let lines = invoice["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "{invoice}");
    assert_eq!(
        lines[0]["description"],
        format!("{} Portal SSO", billed["reference"].as_str().unwrap())
    );
    assert_eq!(lines[0]["quantity"], "1.5");

    // A story with time on it can't be deleted.
    let suri = format!("/api/v1/dev/stories/{}", billed["id"].as_str().unwrap());
    let (status, why) = s.call(&s.owner, "DELETE", &suri, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{why}");
}

fn github_signature(secret: &str, body: &[u8]) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    let tag = ring::hmac::sign(&key, body);
    let hex: String = tag.as_ref().iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    });
    format!("sha256={hex}")
}

impl Setup {
    async fn deliver(
        &self,
        path: &str,
        headers: &[(&str, String)],
        body: &Value,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json");
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        let res = self
            .app
            .clone()
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a source set up and delivered to, start to end
async fn git_deliveries_link_work_and_merges_finish_stories() {
    let Some(s) = setup().await else { return };
    let (_, story) = s.story(&s.owner, s.acme, json!({ "title": "SSO" })).await;
    let number = story["number"].as_i64().unwrap();

    // Only dev:configure sets up sources; the secret shows once.
    let (_, tech) = user(&s.pools, Some(("technician", s.provider))).await;
    let tech = login(&s.app, &tech).await;
    let (status, _) = s
        .call(
            &tech,
            "POST",
            "/api/v1/dev/git-sources",
            Some(json!({ "name": "Acme GitHub", "provider": "github" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, made) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/dev/git-sources",
            Some(json!({ "name": unique("Acme GitHub"), "provider": "github" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let secret = made["secret"].as_str().unwrap().to_owned();
    let hook = format!("/hooks/dev/{}", made["source"]["token"].as_str().unwrap());

    // A branch push with a commit.
    let push = json!({
        "ref": format!("refs/heads/dev-{number}/sso"),
        "repository": { "full_name": "acme/app", "html_url": "https://github.com/acme/app" },
        "pusher": { "name": "ada" },
        "commits": [{ "id": "abc123", "message": "Add SSO", "url": "https://github.com/acme/app/commit/abc123",
                      "author": { "name": "Ada" } }]
    });
    let sig = github_signature(&secret, push.to_string().as_bytes());
    let (status, done) = s
        .deliver(
            &hook,
            &[
                ("x-github-event", "push".into()),
                ("x-hub-signature-256", sig),
            ],
            &push,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["linked"], 2);

    // A wrong signature is refused and noted on the source.
    let (status, _) = s
        .deliver(
            &hook,
            &[
                ("x-github-event", "push".into()),
                ("x-hub-signature-256", github_signature("nope", b"x")),
            ],
            &push,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, sources) = s
        .call(&s.owner, "GET", "/api/v1/dev/git-sources", None)
        .await;
    let mine = sources
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == made["source"]["id"])
        .unwrap();
    assert!(mine["lastError"].as_str().unwrap().contains("didn't match"));

    // The pull request is merged: linked, and announced for workflows
    // (the Development Git pack moves the story; it isn't installed here,
    // so the story stays where it is).
    let pr = json!({
        "action": "closed",
        "pull_request": { "number": 7, "title": format!("SSO (DEV-{number})"), "body": "",
            "html_url": "https://github.com/acme/app/pull/7", "state": "closed", "merged": true,
            "head": { "ref": format!("dev-{number}/sso") }, "user": { "login": "ada" } },
        "repository": { "full_name": "acme/app" }
    });
    let sig = github_signature(&secret, pr.to_string().as_bytes());
    let (status, done) = s
        .deliver(
            &hook,
            &[
                ("x-github-event", "pull_request".into()),
                ("x-hub-signature-256", sig),
            ],
            &pr,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["linked"], 1);
    let uri = format!("/api/v1/dev/stories/{}", story["id"].as_str().unwrap());
    let (_, after) = s.call(&s.owner, "GET", &uri, None).await;
    assert_ne!(after["stateCategory"], "done");
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let changes: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT payload FROM events_outbox \
          WHERE subject_id = $1 AND event_type = 'story.git_link_changed' ORDER BY id",
    )
    .bind(Uuid::parse_str(story["id"].as_str().unwrap()).unwrap())
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    // The branch and commit (new), then the pull request (new, merged).
    let merged = changes.last().unwrap();
    assert_eq!(merged["kind"], "pull_request");
    assert_eq!(merged["state"], "merged");
    assert_eq!(merged["new"], true);
    assert_eq!(merged["ref"], "7");
    assert_ne!(merged["stateCategory"], "done");
    assert_eq!(changes.len(), 3, "{changes:?}");
    let (_, git) = s.call(&s.owner, "GET", &format!("{uri}/git"), None).await;
    let kinds: Vec<&str> = git
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["pull_request", "branch", "commit"]);
    assert_eq!(git[0]["state"], "merged");
    assert_eq!(git[0]["ref"], "7");

    // GitLab: the secret token header.
    let (_, lab) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/dev/git-sources",
            Some(json!({ "name": unique("Acme GitLab"), "provider": "gitlab" })),
        )
        .await;
    let lab_hook = format!("/hooks/dev/{}", lab["source"]["token"].as_str().unwrap());
    let mr = json!({
        "user": { "username": "ada" },
        "project": { "path_with_namespace": "acme/web" },
        "object_attributes": { "iid": 3, "title": format!("dev-{number}: login page"), "description": "",
            "url": "https://gitlab.com/acme/web/-/merge_requests/3", "state": "opened", "source_branch": "login" }
    });
    let (status, _) = s
        .deliver(
            &lab_hook,
            &[
                ("x-gitlab-event", "Merge Request Hook".into()),
                ("x-gitlab-token", "wrong".into()),
            ],
            &mr,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, done) = s
        .deliver(
            &lab_hook,
            &[
                ("x-gitlab-event", "Merge Request Hook".into()),
                ("x-gitlab-token", lab["secret"].as_str().unwrap().into()),
            ],
            &mr,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["linked"], 1);

    // Rotating the secret retires the old one.
    let rot = format!(
        "/api/v1/dev/git-sources/{}/secret",
        made["source"]["id"].as_str().unwrap()
    );
    let (status, rotated) = s.call(&s.owner, "POST", &rot, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(rotated["secret"], made["secret"]);
    let sig = github_signature(&secret, push.to_string().as_bytes());
    let (status, _) = s
        .deliver(
            &hook,
            &[
                ("x-github-event", "push".into()),
                ("x-hub-signature-256", sig),
            ],
            &push,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = s.deliver("/hooks/dev/nope", &[], &push).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn stories_are_found_by_search() {
    let Some(s) = setup().await else { return };
    let title = unique("Quantum widget");
    let (_, story) = s.story(&s.owner, s.acme, json!({ "title": title })).await;
    for q in [story["reference"].as_str().unwrap(), title.as_str()] {
        let uri = format!("/api/v1/search?q={}", q.replace(' ', "%20"));
        let (status, hits) = s.call(&s.owner, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{hits}");
        let hit = hits
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["kind"] == "story" && h["id"] == story["id"])
            .unwrap_or_else(|| panic!("{q}: {hits}"));
        assert!(
            hit["subtitle"]
                .as_str()
                .unwrap()
                .starts_with(story["reference"].as_str().unwrap())
        );
    }
}
