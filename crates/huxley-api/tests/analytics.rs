//! The semantic data layer's API (ADR-041) against a real PostgreSQL:
//! numbers cover only the organizations where you can read the source.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

mod support;

const PASSWORD: &str = "analytics api passphrase";

const APPROVE_DASHBOARD: &str = include_str!(
    "../../huxley-packs/builtin/dashboard-publishing/workflows/approve-dashboard.yaml"
);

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

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("analytics").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Analytics User", PASSWORD)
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

async fn call(
    app: &axum::Router,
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
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn app_for(pools: &TestPools) -> axum::Router {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    router(AppState::new(pools.app.clone(), auth, crypto(), config))
}

#[tokio::test]
async fn numbers_cover_only_what_you_can_read() {
    let Some(db) = isolated("analytics_api").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    for module in ["crm", "servicedesk"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let acme = org(&pools, root, huxley_orgs::OrgKind::Client, "Acme").await;
    let globex = org(&pools, root, huxley_orgs::OrgKind::Client, "Globex").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    for (org, n) in [(acme, 2), (globex, 3)] {
        for i in 0..n {
            let (status, t) = call(
                &app,
                &owner,
                "POST",
                "/api/v1/tickets",
                json!({ "orgId": org, "title": format!("Ticket {i}") }),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{t}");
        }
    }
    let by_client = json!({
        "source": "tickets", "measures": [{ "fn": "count" }], "dimensions": [{ "field": "client" }],
        "filters": [{ "field": "open", "op": "eq", "value": true }],
    });

    // The owner sees both clients, biggest first.
    let (status, answer) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/analytics/query",
        by_client.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let rows = answer["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{answer}");
    assert_eq!(rows[0][1], 3);

    // A read-only user at Acme sees Acme's numbers only.
    let reader = login(&app, &user(&pools, Some(("read_only", acme))).await.1).await;
    let (_, catalog) = call(
        &app,
        &reader,
        "GET",
        "/api/v1/analytics/sources",
        Value::Null,
    )
    .await;
    let keys: Vec<&str> = catalog["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect();
    assert!(keys.contains(&"tickets"), "{catalog}");
    assert!(
        catalog["ranges"]
            .as_array()
            .unwrap()
            .contains(&json!("last_30_days"))
    );
    let (status, answer) = call(&app, &reader, "POST", "/api/v1/analytics/query", by_client).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["rows"],
        json!([[answer["rows"][0][0], 2]]),
        "{answer}"
    );

    // Bad specs point at what's wrong.
    let (status, problem) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/analytics/query",
        json!({ "source": "tickets", "measures": [{ "fn": "sum", "field": "priority" }] }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        problem["errors"][0]["pointer"], "/measures/0/field",
        "{problem}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // prebuilt, then personal and shared
async fn dashboards_are_prebuilt_shared_or_personal() {
    let Some(db) = isolated("dashboards_api").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    let root = ensure_root(&pools).await;
    let acme = org(&pools, root, huxley_orgs::OrgKind::Client, "Acme").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    let reader = login(&app, &user(&pools, Some(("read_only", acme))).await.1).await;
    let widget = json!({ "id": "n", "x": 0, "y": 0, "w": 3, "h": 2, "title": "Runs",
                         "inline": { "query": { "source": "runs", "measures": [{ "fn": "count" }] },
                                     "visual": { "type": "number" } } });

    let (_, all) = call(&app, &reader, "GET", "/api/v1/dashboards", Value::Null).await;
    let builtin: Vec<&str> = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["builtin"] == true)
        .map(|d| d["builtinKey"].as_str().unwrap())
        .collect();
    // Stored at the root (ADR-134), by name; for a reader at a client too.
    assert_eq!(
        builtin.join(","),
        "clients,csat,home,nps,service-desk,sla,utilization,time"
    );
    let (status, sd) = call(
        &app,
        &reader,
        "GET",
        "/api/v1/dashboards/service-desk",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sd["spec"]["cells"][0]["id"], "open");
    assert_eq!(sd["spec"]["cells"][0]["widget"], "service-desk-open");
    assert_eq!(sd["library"]["service-desk-open"]["name"], "Open tickets");
    assert!(sd["draft"].is_null(), "a reader can't change it");

    // The owner's personal dashboard is theirs alone; a shared one at Acme is Acme's people's.
    let create = |org: Uuid, shared: bool, name: &str| json!({ "orgId": org, "shared": shared, "dashboard": { "name": name, "spec": { "cells": [widget] } } });
    let (status, mine) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/dashboards",
        create(root, false, "Mine"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{mine}");
    let (status, shared) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/dashboards",
        create(acme, true, "Acme board"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{shared}");
    let (_, seen) = call(&app, &reader, "GET", "/api/v1/dashboards", Value::Null).await;
    let names: Vec<&str> = seen
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["builtin"] == false)
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Acme board"]);
    let mine_uri = format!("/api/v1/dashboards/{}", mine["id"].as_str().unwrap());
    assert_eq!(
        call(&app, &reader, "GET", &mine_uri, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );

    // Readers keep personal dashboards but don't change shared ones.
    let shared_uri = format!("/api/v1/dashboards/{}", shared["id"].as_str().unwrap());
    let (status, _) = call(
        &app,
        &reader,
        "PATCH",
        &shared_uri,
        json!({ "name": "Renamed" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, seen) = call(&app, &reader, "GET", &shared_uri, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(seen["draft"].is_null(), "readers don't get the draft");
    assert_eq!(seen["currentVersion"], 1);
    let (status, _) = call(
        &app,
        &reader,
        "POST",
        "/api/v1/dashboards",
        create(acme, false, "My Acme"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &app,
        &reader,
        "POST",
        "/api/v1/dashboards",
        create(acme, true, "Not allowed"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    edits_and_refusals(&app, &owner, &shared_uri, &widget).await;
}

/// The owner saves a shared dashboard's draft (with its revision) and
/// publishes it; stale revisions, overlapping cells and bad widgets are
/// refused; it's deleted.
async fn edits_and_refusals(app: &axum::Router, owner: &str, shared_uri: &str, widget: &Value) {
    let draft_uri = format!("{shared_uri}/draft");
    let text = json!({ "id": "t", "x": 3, "y": 0, "w": 9, "h": 1, "text": { "heading": "Runs" } });
    let (status, saved) = call(
        app,
        owner,
        "PUT",
        &draft_uri,
        json!({ "revision": 1, "spec": { "range": "last_7_days", "cells": [widget, text] } }),
    )
    .await;
    assert_eq!(
        (status, &saved["revision"]),
        (StatusCode::OK, &json!(2)),
        "{saved}"
    );
    assert_eq!(saved["draftChanged"], true);
    assert_eq!(
        saved["spec"]["cells"].as_array().unwrap().len(),
        1,
        "still published v1"
    );
    let (status, _) = call(
        app,
        owner,
        "PUT",
        &draft_uri,
        json!({ "revision": 1, "spec": { "cells": [] } }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let pie = json!({ "id": "p", "x": 0, "y": 4, "w": 6, "h": 4, "title": "Pie",
                      "inline": { "query": { "source": "runs", "measures": [{ "fn": "count" }] },
                                  "visual": { "type": "pie" } } });
    let (status, problem) = call(
        app,
        owner,
        "PUT",
        &draft_uri,
        json!({ "revision": 2, "spec": { "cells": [widget, pie] } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        problem["errors"][0]["pointer"], "/cells/1/inline/visual/type",
        "{problem}"
    );
    let over = json!({ "id": "o", "x": 2, "y": 1, "w": 4, "h": 2, "text": { "body": "x" } });
    let (status, problem) = call(
        app,
        owner,
        "PUT",
        &draft_uri,
        json!({ "revision": 2, "spec": { "cells": [widget, over] } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["errors"][0]["pointer"], "/cells/1/x", "{problem}");
    let (status, published) = call(
        app,
        owner,
        "POST",
        &format!("{shared_uri}/publish"),
        json!({ "notes": "A heading" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["currentVersion"], 2);
    assert_eq!(published["spec"]["range"], "last_7_days");
    let (_, versions) = call(
        app,
        owner,
        "GET",
        &format!("{shared_uri}/versions"),
        Value::Null,
    )
    .await;
    assert_eq!(versions[0]["notes"], "A heading", "{versions}");
    // Its view runs each widget and passes the text through.
    let (status, view) = call(
        app,
        owner,
        "GET",
        &format!("{shared_uri}/view"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["range"], "last_7_days");
    assert_eq!(
        view["cells"][0]["result"]["answer"]["rows"],
        json!([[0]]),
        "{view}"
    );
    assert_eq!(view["cells"][1]["text"]["heading"], "Runs");
    assert_eq!(
        call(app, owner, "DELETE", shared_uri, Value::Null).await.0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn datasets_are_sources_too() {
    let Some(db) = isolated("analytics_datasets").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    let root = ensure_root(&pools).await;
    let acme = org(&pools, root, huxley_orgs::OrgKind::Client, "Acme").await;
    let globex = org(&pools, root, huxley_orgs::OrgKind::Client, "Globex").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    let (status, ds) = call(&app, &owner, "POST", "/api/v1/datasets", json!({ "orgId": root, "dataset": {
        "key": "computers", "name": "Computers",
        "columns": [{ "name": "hostname", "type": "text" }, { "name": "ram_gb", "type": "number" },
                    { "name": "last_seen", "type": "timestamp" }, { "name": "raw", "type": "json" }],
    } })).await;
    assert_eq!(status, StatusCode::CREATED, "{ds}");
    let rows = format!("/api/v1/datasets/{}/rows", ds["id"].as_str().unwrap());
    for (org, ram) in [(acme, [8, 16]), (globex, [32, 32])] {
        let (status, written) = call(
            &app,
            &owner,
            "POST",
            &rows,
            json!({ "orgId": org, "rows": [
            { "hostname": "a", "ram_gb": ram[0], "last_seen": "2026-11-20T10:00:00Z" },
            { "hostname": "b", "ram_gb": ram[1], "last_seen": "2026-11-21T10:00:00Z" },
        ] }),
        )
        .await;
        assert!(status.is_success(), "{written}");
    }

    // A read-only user at Acme sees the dataset as a source, and Acme's rows only.
    let reader = login(&app, &user(&pools, Some(("read_only", acme))).await.1).await;
    let (_, catalog) = call(
        &app,
        &reader,
        "GET",
        "/api/v1/analytics/sources",
        Value::Null,
    )
    .await;
    let computers = catalog["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "dataset:computers")
        .unwrap()
        .clone();
    let fields: Vec<&str> = computers["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        fields,
        [
            "_organization",
            "hostname",
            "ram_gb",
            "last_seen",
            "_synced_at"
        ]
    );
    assert_eq!(computers["timeField"], "last_seen");
    let by_org = json!({ "source": "dataset:computers", "measures": [{ "fn": "sum", "field": "ram_gb" }, { "fn": "count" }],
                         "dimensions": [{ "field": "_organization" }] });
    let (status, answer) = call(
        &app,
        &reader,
        "POST",
        "/api/v1/analytics/query",
        by_org.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["rows"][0][1], 24.0, "{answer}");
    assert_eq!(answer["rows"].as_array().unwrap().len(), 1);
    // The owner sees both.
    let (_, answer) = call(&app, &owner, "POST", "/api/v1/analytics/query", by_org).await;
    assert_eq!(answer["rows"].as_array().unwrap().len(), 2, "{answer}");
    refusals(&app, &owner).await;
}

/// Unknown datasets and columns are refused.
async fn refusals(app: &axum::Router, owner: &str) {
    let (status, _) = call(
        app,
        owner,
        "POST",
        "/api/v1/analytics/query",
        json!({ "source": "dataset:nope", "measures": [{ "fn": "count" }] }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, problem) = call(
        app,
        owner,
        "POST",
        "/api/v1/analytics/query",
        json!({ "source": "dataset:computers", "dimensions": [{ "field": "raw" }] }),
    )
    .await;
    assert_eq!(
        (status, &problem["errors"][0]["pointer"]),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!("/dimensions/0/field")
        )
    );
}

/// A submission's decision endpoint (`approve` or `reject`).
fn decide(sub: &Value, how: &str) -> String {
    format!(
        "/api/v1/dashboard-submissions/{}/{how}",
        sub["id"].as_str().unwrap()
    )
}

/// Names of the stored (not prebuilt) dashboards a caller sees.
async fn stored_names(app: &axum::Router, cookie: &str) -> Vec<String> {
    let (_, all) = call(app, cookie, "GET", "/api/v1/dashboards", Value::Null).await;
    all.as_array()
        .unwrap()
        .iter()
        .filter(|d| d["builtin"] == false)
        .map(|d| d["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn dashboards_are_submitted_approved_and_published_to_an_audience() {
    let Some(db) = isolated("dashboard_publishing").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    let (acme, team, [approver, author, mate, outsider]) = publishing_people(&app, &pools).await;
    let widget = json!({ "id": "open", "x": 0, "y": 0, "w": 3, "h": 2, "title": "Tickets",
                         "inline": { "query": { "source": "tickets", "measures": [{ "fn": "count" }] },
                                     "visual": { "type": "number" } } });
    let (status, board) = call(
        &app,
        &author,
        "POST",
        "/api/v1/dashboards",
        json!({ "orgId": acme, "dashboard": { "name": "Ops board", "spec": { "cells": [widget] } } }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{board}");
    let id = board["id"].as_str().unwrap().to_owned();
    let submit = format!("/api/v1/dashboards/{id}/submit");
    let ask = json!({ "teams": [team], "portal": true, "note": "For the ops team and Acme" });
    let (status, first) = call(&app, &author, "POST", &submit, ask.clone()).await;
    assert_eq!(
        (status, &first["status"]),
        (StatusCode::CREATED, &json!("pending")),
        "{first}"
    );
    assert_eq!(
        call(&app, &author, "POST", &submit, ask.clone()).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    first_is_sent_back(&app, &approver, &author, &mate, &first).await;
    // Resubmitted and approved: shared with the team and the portal, as submitted.
    let (_, second) = call(&app, &author, "POST", &submit, ask).await;
    lookups(&app, &author, &approver, &mate, &second, team).await;
    let (_, waiting) = call(
        &app,
        &approver,
        "GET",
        "/api/v1/dashboard-submissions",
        Value::Null,
    )
    .await;
    assert!(
        waiting
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == second["id"]),
        "{waiting}"
    );
    let (status, publication) = call(
        &app,
        &approver,
        "POST",
        &decide(&second, "approve"),
        json!({}),
    )
    .await;
    assert_eq!(
        (status, &publication["number"]),
        (StatusCode::OK, &json!(1)),
        "{publication}"
    );
    assert_eq!(
        call(
            &app,
            &approver,
            "POST",
            &decide(&second, "approve"),
            json!({})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    published(
        &app,
        &pools,
        &id,
        team,
        [&approver, &author, &mate, &outsider],
    )
    .await;

    copies(&app, &outsider, acme).await;
}

/// After approval: the team and its author see it, others don't; it's
/// shared, in the portal, with its history and events.
async fn published(app: &axum::Router, pools: &TestPools, id: &str, team: Uuid, who: [&String; 4]) {
    let [approver, author, mate, outsider] = who;
    let app = app.clone();
    let (approver, author, mate, outsider) = (
        approver.as_str(),
        author.as_str(),
        mate.as_str(),
        outsider.as_str(),
    );
    assert_eq!(stored_names(&app, mate).await, ["Ops board"]);
    assert_eq!(stored_names(&app, author).await, ["Ops board"]);
    assert_eq!(stored_names(&app, outsider).await, Vec::<String>::new());
    let (_, published) = call(
        &app,
        approver,
        "GET",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(
        (&published["ownerUserId"], &published["portal"]),
        (&Value::Null, &json!(true)),
        "{published}"
    );
    assert_eq!(published["audienceTeams"], json!([team]));
    let (_, history) = call(
        &app,
        author,
        "GET",
        &format!("/api/v1/dashboards/{id}/submissions"),
        Value::Null,
    )
    .await;
    let statuses: Vec<&str> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["approved", "rejected"]);
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM events_outbox WHERE subject_id = $1 ORDER BY occurred_at, id",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            "dashboard.submitted",
            "dashboard.rejected",
            "dashboard.submitted",
            "dashboard.published"
        ]
    );
}

/// Acme; an approver (root owner); three technicians at Acme (an author, a
/// teammate in the Ops team, an outsider); the team.
async fn publishing_people(app: &axum::Router, pools: &TestPools) -> (Uuid, Uuid, [String; 4]) {
    let (app, pools) = (app.clone(), pools.clone());
    let root = ensure_root(&pools).await;
    let acme = org(&pools, root, huxley_orgs::OrgKind::Client, "Acme").await;
    let approver = login(&app, &user(&pools, None).await.1).await;
    let (_, author_email) = user(&pools, Some(("technician", acme))).await;
    let author = login(&app, &author_email).await;
    let (mate_id, mate_email) = user(&pools, Some(("technician", acme))).await;
    let mate = login(&app, &mate_email).await;
    let outsider = login(&app, &user(&pools, Some(("technician", acme))).await.1).await;
    let team = Uuid::now_v7();
    sqlx::query("INSERT INTO teams (id, name) VALUES ($1, $2)")
        .bind(team)
        .bind(unique("Ops"))
        .execute(&pools.owner)
        .await
        .unwrap();
    sqlx::query("INSERT INTO team_members (team_id, user_id) VALUES ($1, $2)")
        .bind(team)
        .bind(mate_id)
        .execute(&pools.owner)
        .await
        .unwrap();

    (acme, team, [approver, author, mate, outsider])
}

/// Anyone copies what they can see into a personal dashboard.
async fn copies(app: &axum::Router, outsider: &str, acme: Uuid) {
    let (status, copy) = call(
        app,
        outsider,
        "POST",
        "/api/v1/dashboards/service-desk/copy",
        json!({ "orgId": acme }),
    )
    .await;
    assert_eq!(
        (status, &copy["name"]),
        (StatusCode::CREATED, &json!("Copy of Service desk overview")),
        "{copy}"
    );
    assert_eq!(
        stored_names(app, outsider).await,
        ["Copy of Service desk overview"]
    );
}

/// Only someone who manages dashboards there decides, and a rejection says
/// why; it stays personal.
async fn first_is_sent_back(
    app: &axum::Router,
    approver: &str,
    author: &str,
    mate: &str,
    first: &Value,
) {
    assert_eq!(
        call(app, author, "POST", &decide(first, "approve"), json!({}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(app, approver, "POST", &decide(first, "reject"), json!({}))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, rejected) = call(
        app,
        approver,
        "POST",
        &decide(first, "reject"),
        json!({ "comment": "Add a title that says it's Acme's" }),
    )
    .await;
    assert_eq!(
        (status, &rejected["status"]),
        (StatusCode::OK, &json!("rejected")),
        "{rejected}"
    );
    assert_eq!(stored_names(app, mate).await, Vec::<String>::new());
}

/// Authors see the audiences to pick from; a submission is its author's
/// and its approvers' to see.
async fn lookups(
    app: &axum::Router,
    author: &str,
    approver: &str,
    mate: &str,
    second: &Value,
    team: Uuid,
) {
    let (_, audiences) = call(
        app,
        author,
        "GET",
        "/api/v1/dashboard-audiences",
        Value::Null,
    )
    .await;
    assert!(
        audiences["teams"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == json!(team)),
        "{audiences}"
    );
    let one = format!(
        "/api/v1/dashboard-submissions/{}",
        second["id"].as_str().unwrap()
    );
    assert_eq!(
        call(app, approver, "GET", &one, Value::Null).await.1["snapshot"]["name"],
        "Ops board"
    );
    assert_eq!(
        call(app, mate, "GET", &one, Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
}

/// A raw GET: status, content type and body.
async fn download(app: &axum::Router, cookie: &str, uri: &str) -> (StatusCode, String, Vec<u8>) {
    let req = Request::get(uri)
        .header("x-requested-with", "huxley")
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let kind = res
        .headers()
        .get("content-type")
        .map_or_default(|v| v.to_str().unwrap().to_owned());
    (
        status,
        kind,
        res.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

#[tokio::test]
async fn dashboards_export_as_csv_xlsx_and_pdf() {
    let Some(db) = isolated("dashboard_export").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    ensure_root(&pools).await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    let base = "/api/v1/dashboards/service-desk/export";
    let (status, kind, body) = download(&app, &owner, &format!("{base}?format=csv")).await;
    assert_eq!(
        (status, kind.as_str()),
        (StatusCode::OK, "text/csv; charset=utf-8")
    );
    let text = String::from_utf8(body).unwrap();
    assert!(
        text.starts_with("Service desk overview (Last 30 days)"),
        "{text}"
    );
    assert!(text.contains("Open tickets"), "{text}");
    let (status, _, body) =
        download(&app, &owner, &format!("{base}?format=xlsx&range=this_year")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..2], b"PK");
    let (status, kind, body) = download(&app, &owner, &format!("{base}?format=pdf")).await;
    assert_eq!((status, kind.as_str()), (StatusCode::OK, "application/pdf"));
    assert!(body.starts_with(b"%PDF-1.4"));
    assert_eq!(
        download(&app, &owner, &format!("{base}?format=docx"))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // installed, edited, reset, kept
async fn built_in_dashboards_are_designer_dashboards_at_the_root() {
    let Some(db) = isolated("dashboards_builtin").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    let root = ensure_root(&pools).await;
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Msp").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    // Manages dashboards at a provider, not at the root.
    let lead = login(&app, &user(&pools, Some(("admin", provider))).await.1).await;

    // Listing installs them: shared at the root, made of built-in widgets.
    let (_, all) = call(&app, &owner, "GET", "/api/v1/dashboards", Value::Null).await;
    let sd = all
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["builtinKey"] == "service-desk")
        .unwrap_or_else(|| panic!("{all}"))
        .clone();
    let id = sd["id"].as_str().unwrap().to_owned();
    assert!(id.parse::<Uuid>().is_ok(), "{sd}");
    assert_eq!(sd["orgId"], root.to_string().as_str());
    assert_eq!(sd["ownerUserId"], Value::Null);
    assert_eq!(sd["builtinChanged"], false);
    let (_, widgets) = call(&app, &owner, "GET", "/api/v1/widgets", Value::Null).await;
    let open = widgets
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["key"] == "service-desk-open")
        .unwrap_or_else(|| panic!("{widgets}"))
        .clone();
    assert_eq!(open["system"], true, "in the System folder: {open}");
    assert_eq!(open["currentVersion"], 1);
    // Listing again adds nothing.
    call(&app, &owner, "GET", "/api/v1/dashboards", Value::Null).await;
    let (_, again) = call(&app, &owner, "GET", "/api/v1/dashboards", Value::Null).await;
    assert_eq!(
        again.as_array().unwrap().len(),
        all.as_array().unwrap().len()
    );

    // The owner (dashboard:manage at the root) edits it in the designer.
    let (_, full) = call(
        &app,
        &owner,
        "GET",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert!(full["draft"].is_object(), "{full}");
    let mut spec = full["spec"].clone();
    spec["cells"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c["id"] == "open");
    let (status, saved) = call(
        &app,
        &owner,
        "PUT",
        &format!("/api/v1/dashboards/{id}/draft"),
        json!({ "revision": full["revision"], "spec": spec }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, published) = call(
        &app,
        &owner,
        "POST",
        &format!("/api/v1/dashboards/{id}/publish"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["currentVersion"], 2);
    assert_eq!(published["builtinChanged"], true);
    // A key still finds it (workflows send `service-desk`), as changed.
    let (_, by_key) = call(
        &app,
        &lead,
        "GET",
        "/api/v1/dashboards/service-desk",
        Value::Null,
    )
    .await;
    assert_eq!(by_key["id"], id.as_str());
    assert_eq!(by_key["spec"]["cells"].as_array().unwrap().len(), 1);
    // Someone who manages dashboards only below can't change it: they copy it.
    let (status, _) = call(
        &app,
        &lead,
        "POST",
        &format!("/api/v1/dashboards/{id}/publish"),
        json!({}),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    assert!(by_key["draft"].is_null());
    let (status, copy) = call(
        &app,
        &lead,
        "POST",
        &format!("/api/v1/dashboards/{id}/copy"),
        json!({ "orgId": provider }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{copy}");
    assert_eq!(copy["builtin"], false);

    // It can't be deleted; resetting publishes what ships as version 3.
    let (status, refused) = call(
        &app,
        &owner,
        "DELETE",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let (status, reset) = call(
        &app,
        &owner,
        "POST",
        &format!("/api/v1/dashboards/{id}/reset"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reset}");
    assert_eq!(reset["currentVersion"], 3);
    assert_eq!(reset["builtinChanged"], false);
    assert_eq!(reset["spec"], sd["spec"]);
    let (status, _) = call(
        &app,
        &lead,
        "POST",
        &format!("/api/v1/dashboards/{}/reset", copy["id"].as_str().unwrap()),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "a copy isn't built in");

    // A built-in widget is reset the same way.
    let wid = open["id"].as_str().unwrap();
    let (status, renamed) = call(
        &app,
        &owner,
        "PATCH",
        &format!("/api/v1/widgets/{wid}"),
        json!({ "name": "Open now" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    let (status, reset) = call(
        &app,
        &owner,
        "POST",
        &format!("/api/v1/widgets/{wid}/reset"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reset}");
    assert_eq!(reset["name"], "Open tickets");

    // Huxley updates one nobody changed since it installed it, and
    // leaves a changed one alone. Here an older Huxley installed csat
    // without its last cell, and service desk before its last reset.
    let (_, csat) = call(&app, &owner, "GET", "/api/v1/dashboards/csat", Value::Null).await;
    let mut older = csat["spec"].clone();
    older["cells"].as_array_mut().unwrap().pop();
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query("UPDATE dashboards SET builtin_spec = $2, draft = $2 WHERE builtin = $1")
        .bind("csat")
        .bind(&older)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE dashboard_versions v SET spec = $2 FROM dashboards d \
          WHERE d.builtin = $1 AND v.dashboard_id = d.id AND v.version = d.current_version",
    )
    .bind("csat")
    .bind(&older)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE dashboards SET builtin_spec = '{}'::jsonb WHERE builtin = 'service-desk'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, sd_full) = call(
        &app,
        &owner,
        "GET",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    let mut spec = sd_full["spec"].clone();
    spec["range"] = json!("last_7_days");
    let (status, _) = call(
        &app,
        &owner,
        "PUT",
        &format!("/api/v1/dashboards/{id}/draft"),
        json!({ "revision": sd_full["revision"], "spec": spec }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    huxley_api::builtin_dashboards::ensure(&pools.app)
        .await
        .unwrap();
    let (_, sd_after) = call(
        &app,
        &owner,
        "GET",
        "/api/v1/dashboards/service-desk",
        Value::Null,
    )
    .await;
    assert_eq!(
        sd_after["currentVersion"], 3,
        "changed here: kept {sd_after}"
    );
    assert_eq!(sd_after["draft"]["range"], "last_7_days");
    let (_, csat_after) = call(&app, &owner, "GET", "/api/v1/dashboards/csat", Value::Null).await;
    assert_eq!(csat_after["currentVersion"], 2, "{csat_after}");
    assert_eq!(csat_after["spec"], csat["spec"]);
    assert_eq!(csat_after["builtinChanged"], false);
}

/// The id of the dashboard `cookie` gets for `uri`.
async fn id_at(app: &axum::Router, cookie: &str, uri: &str) -> String {
    let (status, got) = call(app, cookie, "GET", uri, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {got}");
    got["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // made, seen, kept apart, flagged, reset
async fn organizations_have_their_own_versions_of_built_in_dashboards() {
    let Some(db) = isolated("dashboards_overrides").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    let root = ensure_root(&pools).await;
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Msp").await;
    let acme = org(&pools, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let beta = org(&pools, provider, huxley_orgs::OrgKind::Client, "Beta").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    let lead = login(&app, &user(&pools, Some(("admin", provider))).await.1).await;
    let acme_admin = login(&app, &user(&pools, Some(("admin", acme))).await.1).await;
    let beta_tech = login(&app, &user(&pools, Some(("technician", beta))).await.1).await;

    let (_, all) = call(&app, &owner, "GET", "/api/v1/dashboards", Value::Null).await;
    let builtin = all
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["builtinKey"] == "service-desk")
        .unwrap_or_else(|| panic!("{all}"))["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // The provider's lead gives the provider its own version.
    let (status, made) = call(
        &app,
        &lead,
        "POST",
        "/api/v1/dashboards/service-desk/overrides",
        json!({ "orgId": provider }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let mine = made["id"].as_str().unwrap().to_owned();
    assert_ne!(mine, builtin);
    assert_eq!(made["customized"], true);
    assert_eq!(made["builtin"], false);
    assert_eq!(made["builtinKey"], "service-desk");
    assert_eq!(made["builtinUpdate"], false);
    assert_eq!(made["orgId"], provider.to_string().as_str());
    assert_eq!(made["system"], true, "kept with the built-ins: {made}");
    assert!(made["draft"].is_object(), "the lead changes it: {made}");
    // Not twice, not at the root, and not by those who don't manage there.
    for (who, at, expect) in [
        (&lead, provider, StatusCode::CONFLICT),
        (&owner, root, StatusCode::CONFLICT),
        (&beta_tech, beta, StatusCode::FORBIDDEN),
    ] {
        let (status, body) = call(
            &app,
            who,
            "POST",
            &format!("/api/v1/dashboards/{builtin}/overrides"),
            json!({ "orgId": at }),
        )
        .await;
        assert_eq!(status, expect, "{body}");
    }

    // The lead changes it: one cell, version 2.
    let mut spec = made["spec"].clone();
    spec["cells"].as_array_mut().unwrap().truncate(1);
    let (status, _) = call(
        &app,
        &lead,
        "PUT",
        &format!("/api/v1/dashboards/{mine}/draft"),
        json!({ "revision": made["revision"], "spec": spec }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, published) = call(
        &app,
        &lead,
        "POST",
        &format!("/api/v1/dashboards/{mine}/publish"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");

    // By key, each sees the nearest version at or above them.
    let sd = "/api/v1/dashboards/service-desk";
    assert_eq!(id_at(&app, &lead, sd).await, mine);
    assert_eq!(id_at(&app, &beta_tech, sd).await, mine);
    assert_eq!(id_at(&app, &owner, sd).await, builtin);
    assert_eq!(
        id_at(&app, &owner, &format!("{sd}?orgId={beta}")).await,
        mine
    );
    let (_, view) = call(&app, &beta_tech, "GET", &format!("{sd}/view"), Value::Null).await;
    assert_eq!(view["dashboard"]["id"], mine.as_str());
    assert_eq!(view["cells"].as_array().unwrap().len(), 1, "{view}");
    // The provider's version is the one listed below it; the root's own
    // list shows the built-in, and every version when asked.
    let listed = |all: &Value| -> Vec<String> {
        all.as_array()
            .unwrap()
            .iter()
            .filter(|d| d["builtinKey"] == "service-desk")
            .map(|d| d["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let (_, list) = call(&app, &beta_tech, "GET", "/api/v1/dashboards", Value::Null).await;
    assert_eq!(listed(&list), vec![mine.clone()]);
    let (_, list) = call(&app, &owner, "GET", "/api/v1/dashboards", Value::Null).await;
    assert_eq!(listed(&list), vec![builtin.clone()]);
    let (_, list) = call(
        &app,
        &owner,
        "GET",
        "/api/v1/dashboards?includeOverrides=true",
        Value::Null,
    )
    .await;
    assert_eq!(listed(&list).len(), 2, "{list}");
    // The beta technician can open it (it shows for them), not change it.
    let (status, theirs) = call(
        &app,
        &beta_tech,
        "GET",
        &format!("/api/v1/dashboards/{mine}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{theirs}");
    assert!(theirs["draft"].is_null());

    // Acme has its own too: Beta still sees the provider's.
    let (status, acme_own) = call(
        &app,
        &acme_admin,
        "POST",
        "/api/v1/dashboards/service-desk/overrides",
        json!({ "orgId": acme }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{acme_own}");
    assert_eq!(
        acme_own["spec"]["cells"].as_array().unwrap().len(),
        1,
        "copied from the provider's: {acme_own}"
    );
    let acme_id = acme_own["id"].as_str().unwrap().to_owned();
    assert_eq!(id_at(&app, &acme_admin, sd).await, acme_id);
    assert_eq!(id_at(&app, &beta_tech, sd).await, mine);
    // Beta's technician doesn't see Acme's (it isn't above them).
    let (status, _) = call(
        &app,
        &beta_tech,
        "GET",
        &format!("/api/v1/dashboards/{acme_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The built-in lists the versions you can see.
    let (_, full) = call(
        &app,
        &owner,
        "GET",
        &format!("/api/v1/dashboards/{builtin}"),
        Value::Null,
    )
    .await;
    assert_eq!(full["overrides"].as_array().unwrap().len(), 2, "{full}");

    // A workflow at Acme sending `service-desk` gets Acme's.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let found = huxley_analytics::builtin::effective(&mut tx, "service-desk", acme)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, acme_id);
    // In the portal, the nearest version decides: the root's is in the
    // portal, the provider's isn't, so Beta's portal doesn't show it.
    sqlx::query("UPDATE dashboards SET portal = true WHERE builtin = 'service-desk'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let shown = |all: Vec<huxley_analytics::dashboards::Dashboard>| {
        all.iter()
            .any(|d| d.builtin_key.as_deref() == Some("service-desk"))
    };
    let portal = huxley_analytics::dashboards::for_portal(&mut tx, beta)
        .await
        .unwrap();
    assert!(!shown(portal));
    // Huxley ships something newer than the provider's was made from.
    sqlx::query("UPDATE dashboards SET builtin_spec = '{}'::jsonb WHERE id = $1")
        .bind(mine.parse::<Uuid>().unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, flagged) = call(&app, &lead, "GET", sd, Value::Null).await;
    assert_eq!(flagged["builtinUpdate"], true, "{flagged}");
    // Huxley's updates leave versions alone.
    huxley_api::builtin_dashboards::ensure(&pools.app)
        .await
        .unwrap();
    let (_, kept) = call(&app, &lead, "GET", sd, Value::Null).await;
    assert_eq!(kept["currentVersion"], 2, "{kept}");

    // Not deleted: reset, and the one above shows again.
    let (status, _) = call(
        &app,
        &lead,
        "DELETE",
        &format!("/api/v1/dashboards/{mine}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, after) = call(
        &app,
        &lead,
        "POST",
        &format!("/api/v1/dashboards/{mine}/reset"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["id"], builtin.as_str());
    assert_eq!(id_at(&app, &beta_tech, sd).await, builtin);
    assert_eq!(id_at(&app, &acme_admin, sd).await, acme_id);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    assert!(shown(
        huxley_analytics::dashboards::for_portal(&mut tx, beta)
            .await
            .unwrap()
    ));
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE action LIKE 'dashboard.override%' ORDER BY id",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        actions,
        [
            "dashboard.override_created",
            "dashboard.override_created",
            "dashboard.override_reset"
        ]
    );
}

/// sc-373: a submission withdrawn while the approval workflow waits on it:
/// the approval is cancelled, and its run stops.
#[tokio::test]
async fn withdrawing_a_submission_cancels_its_approval() {
    let Some(db) = isolated("dashboard_withdraw").await else {
        return;
    };
    let pools = db.pools.clone();
    let app = app_for(&pools);
    let (acme, _, [approver, author, ..]) = publishing_people(&app, &pools).await;
    let widget = json!({ "id": "open", "x": 0, "y": 0, "w": 3, "h": 2, "title": "Tickets",
                         "inline": { "query": { "source": "tickets", "measures": [{ "fn": "count" }] },
                                     "visual": { "type": "number" } } });
    let (status, board) = call(
        &app,
        &author,
        "POST",
        "/api/v1/dashboards",
        json!({ "orgId": acme, "dashboard": { "name": "Ops board", "spec": { "cells": [widget] } } }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{board}");
    let dashboard: Uuid = board["id"].as_str().unwrap().parse().unwrap();
    let (status, sub) = call(
        &app,
        &author,
        "POST",
        &format!("/api/v1/dashboards/{dashboard}/submit"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sub}");
    let (engine, _) = support::engine(&pools);
    let run =
        support::start_on_latest_event(&engine, acme, APPROVE_DASHBOARD, dashboard, &pools.owner)
            .await
            .expect("dashboard.submitted");
    support::waiting(&engine, &pools.owner, run).await;
    let approval = async || -> String {
        sqlx::query_scalar("SELECT status::text FROM approvals WHERE run_id = $1")
            .bind(run)
            .fetch_one(&pools.owner)
            .await
            .unwrap()
    };
    assert_eq!(approval().await, "pending");

    // Only its author withdraws it.
    let withdraw = format!(
        "/api/v1/dashboard-submissions/{}/withdraw",
        sub["id"].as_str().unwrap()
    );
    let (status, _) = call(&app, &approver, "POST", &withdraw, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(approval().await, "pending");
    let (status, _) = call(&app, &author, "POST", &withdraw, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = support::settle(&engine, &pools.owner, run).await;
    assert_eq!(status, huxley_engine::RunStatus::Cancelled);
    assert_eq!(approval().await, "cancelled");
    let withdrawn: String =
        sqlx::query_scalar("SELECT status::text FROM dashboard_submissions WHERE id = $1")
            .bind(sub["id"].as_str().unwrap().parse::<Uuid>().unwrap())
            .fetch_one(&pools.owner)
            .await
            .unwrap();
    assert_eq!(withdrawn, "withdrawn");
}
