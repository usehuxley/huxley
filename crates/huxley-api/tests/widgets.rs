//! Widgets over HTTP (ADR-134): the library (drafts, versions, who may
//! change it), running a widget with the reader's own access, code visuals
//! drawn and cleaned on the server, and widgets in packs.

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

const PASSWORD: &str = "widget api passphrase";

fn app_for(pools: &TestPools) -> axum::Router {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    router(AppState::new(pools.app.clone(), auth, crypto(), config))
}

async fn org(pools: &TestPools, parent: Uuid, kind: huxley_orgs::OrgKind, name: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = huxley_orgs::create(&mut tx, &ctx, parent, kind, name)
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    id
}

/// A user: the root owner, or a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> String {
    let email = format!("{}@example.com", unique("widgets").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Widget User", PASSWORD)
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

async fn call(
    app: &axum::Router,
    cookie: &str,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let (status, bytes) = raw(
        app,
        cookie,
        method,
        uri,
        "application/json",
        body.to_string(),
    )
    .await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn raw(
    app: &axum::Router,
    cookie: &str,
    method: &str,
    uri: &str,
    content_type: &str,
    body: impl Into<Body>,
) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "huxley")
        .header("cookie", cookie)
        .header("content-type", content_type)
        .body(body.into())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec())
}

struct World {
    pools: TestPools,
    app: axum::Router,
    root: Uuid,
    acme: Uuid,
    owner: String,
}

/// Service desk on, two clients (Acme with 2 open tickets, Globex with 3).
async fn world(pools: TestPools) -> World {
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
    let owner = huxley_testkit::sign_in(&app, &user(&pools, None).await, PASSWORD).await;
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
    World {
        pools,
        app,
        root,
        acme,
        owner,
    }
}

fn open_tickets() -> Value {
    json!({
        "query": { "source": "tickets", "measures": [{ "fn": "count" }],
                   "filters": [{ "field": "open", "op": "eq", "value": true }] },
        "fixedRange": true,
        "visual": { "type": "number", "thresholds": [{ "from": 3, "color": "#ef4444" }] },
        "portal": true
    })
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the library, then running, then code visuals
async fn widgets_are_library_items_that_run_with_your_own_access() {
    let Some(db) = isolated("widgets_api").await else {
        return;
    };
    let w = world(db.pools.clone()).await;
    let (app, owner) = (&w.app, &w.owner);

    // Made as a draft, then published.
    let (status, made) = call(
        app,
        owner,
        "POST",
        "/api/v1/widgets",
        json!({ "orgId": w.root, "key": "open-tickets", "name": "Open tickets", "spec": open_tickets() }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert!(made["currentVersion"].is_null());
    let id = made["id"].as_str().unwrap().to_owned();
    let (status, published) = call(
        app,
        owner,
        "POST",
        &format!("/api/v1/widgets/{id}/publish"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["currentVersion"], 1);
    assert_eq!(published["spec"]["visual"]["type"], "number");

    // A spec that's wrong says where.
    let (status, problem) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/widgets/{id}/draft"),
        json!({ "revision": published["revision"], "spec": {
            "query": { "source": "invoices", "measures": [{ "fn": "count" }] },
            "visual": { "type": "number" }, "portal": true } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "/spec/portal", "{problem}");
    let (status, problem) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/widgets/{id}/draft"),
        json!({ "revision": published["revision"], "spec": {
            "query": { "source": "tickets", "measures": [{ "fn": "count" }] },
            "visual": { "type": "code", "template": "<svg>{% if %}</svg>" } } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(
        problem["errors"][0]["pointer"], "/spec/visual/template",
        "{problem}"
    );

    // A read-only user at Acme sees dashboards, can't change widgets, and
    // runs widgets over Acme's tickets only.
    let reader = huxley_testkit::sign_in(
        app,
        &user(&w.pools, Some(("read_only", w.acme))).await,
        PASSWORD,
    )
    .await;
    let (status, _) = call(app, &reader, "GET", "/api/v1/widgets", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        app,
        &reader,
        "POST",
        "/api/v1/widgets",
        json!({ "orgId": w.acme, "key": "mine", "name": "Mine", "spec": open_tickets() }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        app,
        &reader,
        "POST",
        &format!("/api/v1/widgets/{id}/archive"),
        Value::Null,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "the root's widget isn't in reach"
    );

    let run = json!({ "spec": open_tickets(), "range": "last_7_days" });
    let (status, result) = call(app, owner, "POST", "/api/v1/widgets/run", run.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["answer"]["rows"], json!([[5]]), "{result}");
    let (_, result) = call(app, &reader, "POST", "/api/v1/widgets/run", run.clone()).await;
    assert_eq!(result["answer"]["rows"], json!([[2]]), "{result}");
    // Asking for another organization doesn't widen it.
    let mut elsewhere = run.clone();
    elsewhere["orgId"] = json!(w.root);
    let (_, result) = call(app, &reader, "POST", "/api/v1/widgets/run", elsewhere).await;
    assert_eq!(result["answer"]["rows"], json!([[2]]), "{result}");
    // A source the reader can't see is a problem, not an error.
    let (status, result) = call(
        app,
        &reader,
        "POST",
        "/api/v1/widgets/run",
        json!({ "spec": { "query": { "source": "invoices", "measures": [{ "fn": "count" }] },
                          "visual": { "type": "number" } } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["answer"].is_null());
    assert_eq!(result["problem"], "Not available to you.");

    // A code visual: drawn on the server, cleaned of anything but drawing.
    let code = |template: &str| {
        json!({ "spec": {
            "query": { "source": "tickets", "measures": [{ "fn": "count" }],
                       "dimensions": [{ "field": "client" }] },
            "visual": { "type": "code", "template": template } }, "title": "By client" })
    };
    let (status, result) = call(
        app,
        owner,
        "POST",
        "/api/v1/widgets/run",
        code(
            "<svg>{% for r in rows %}<rect x=\"{{ loop.index0 * 20 }}\" width=\"10\" \
             height=\"{{ r.count / maxima.count * height }}\" fill=\"{{ colors[0] }}\"/>\
             <text x=\"0\" y=\"10\">{{ r.client }}</text>{% endfor %}<title>{{ title }}</title></svg>",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let svg = result["svg"].as_str().expect("a drawing");
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
    assert!(
        svg.contains("Globex") && svg.contains("<title>By client</title>"),
        "{svg}"
    );
    assert!(
        svg.contains("height=\"240.0\""),
        "the biggest fills it: {svg}"
    );
    let (status, result) = call(
        app,
        owner,
        "POST",
        "/api/v1/widgets/run",
        code("<svg><script>alert('{{ rows[0].client }}')</script></svg>"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["svg"].is_null(), "{result}");
    assert!(
        result["problem"].as_str().unwrap().contains("<script>"),
        "{result}"
    );
    // Values can't break out of an attribute either.
    let (_, result) = call(
        app,
        owner,
        "POST",
        "/api/v1/widgets/run",
        code("<svg><text x=\"0\" y=\"1\" aria-label=\"{{ title }}\">a</text></svg>"),
    )
    .await;
    assert!(result["svg"].as_str().is_some(), "{result}");
    let mut evil = code("<svg><text x=\"0\" y=\"1\" aria-label=\"{{ title }}\">a</text></svg>");
    evil["title"] = json!("\" onload=\"alert(1)");
    let (_, result) = call(app, owner, "POST", "/api/v1/widgets/run", evil).await;
    let svg = result["svg"].as_str().unwrap();
    assert!(
        !svg.contains("onload=\"") && svg.contains("&quot; onload="),
        "{svg}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // export, then install elsewhere
async fn widgets_travel_in_packs() {
    let Some(db) = isolated("widgets_packs").await else {
        return;
    };
    let w = world(db.pools.clone()).await;
    let (app, owner) = (&w.app, &w.owner);
    let (status, made) = call(
        app,
        owner,
        "POST",
        "/api/v1/widgets",
        json!({ "orgId": w.root, "key": "open-tickets", "name": "Open tickets",
                "description": "Right now", "spec": open_tickets(), "publish": true }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    // A shared dashboard placing it travels with it; a personal one doesn't.
    let dashboard = |shared: bool, name: &str| {
        json!({ "orgId": w.root, "shared": shared, "key": name.to_lowercase(),
                "dashboard": { "name": name, "description": "The desk", "spec": { "range": "last_7_days", "cells": [
                    { "id": "a", "x": 0, "y": 0, "w": 3, "h": 2, "widget": "open-tickets" },
                    { "id": "t", "x": 3, "y": 0, "w": 9, "h": 1, "text": { "heading": "Hello" } }
                ] } } })
    };
    let (status, ops) = call(
        app,
        owner,
        "POST",
        "/api/v1/dashboards",
        dashboard(true, "Ops"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ops}");
    assert_eq!(ops["key"], "ops");
    let (_, mine) = call(
        app,
        owner,
        "POST",
        "/api/v1/dashboards",
        dashboard(false, "Mine"),
    )
    .await;
    let refused = json!({ "orgId": w.root, "key": "contoso/mine", "name": "Mine",
                          "version": "1.0.0", "publisher": "Contoso", "dashboards": [mine["id"]] });
    let (status, _) = raw(
        app,
        owner,
        "POST",
        "/api/v1/packs/export",
        "application/json",
        refused.to_string(),
    )
    .await;
    assert_ne!(
        status,
        StatusCode::OK,
        "personal dashboards stay out of packs"
    );
    let body = json!({ "orgId": w.root, "key": "contoso/widgets", "name": "Widgets",
                       "version": "1.0.0", "publisher": "Contoso", "widgets": [made["id"]],
                       "dashboards": [ops["id"]] });
    let (status, bytes) = raw(
        app,
        owner,
        "POST",
        "/api/v1/packs/export",
        "application/json",
        body.to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pack = huxley_packs::Pack::read(&bytes).unwrap();
    assert_eq!(pack.manifest.contents.widgets, ["open-tickets"]);
    let file: Value =
        serde_saphyr::from_str(pack.text("widgets/open-tickets.yaml").unwrap()).unwrap();
    assert_eq!(file["kind"], "Widget");
    assert_eq!(file["metadata"]["description"], "Right now");
    assert_eq!(file["spec"]["visual"]["type"], "number");
    assert_eq!(file["spec"]["fixedRange"], true);
    assert_eq!(pack.manifest.contents.dashboards, ["ops"]);
    let file: Value = serde_saphyr::from_str(pack.text("dashboards/ops.yaml").unwrap()).unwrap();
    assert_eq!(file["kind"], "Dashboard");
    assert_eq!(file["spec"]["range"], "last_7_days");
    assert_eq!(file["spec"]["cells"][0]["widget"], "open-tickets");

    // Installed at a provider: published there, from the pack.
    let other = org(
        &w.pools,
        w.root,
        huxley_orgs::OrgKind::Provider,
        &unique("Wp"),
    )
    .await;
    let (status, review) = raw(
        app,
        owner,
        "POST",
        &format!("/api/v1/packs/uploads?orgId={other}"),
        "application/octet-stream",
        bytes,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let review: Value = serde_json::from_slice(&review).unwrap();
    let (status, installed) = call(
        app,
        owner,
        "POST",
        &format!(
            "/api/v1/packs/uploads/{}/install",
            review["uploadId"].as_str().unwrap()
        ),
        json!({ "orgId": other, "version": "1.0.0" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let (_, list) = call(app, owner, "GET", "/api/v1/widgets", Value::Null).await;
    let here = list
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["orgId"] == other.to_string().as_str())
        .expect("installed");
    assert_eq!(here["currentVersion"], 1);
    let (_, versions) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/widgets/{}/versions", here["id"].as_str().unwrap()),
        Value::Null,
    )
    .await;
    assert_eq!(versions[0]["pack"]["key"], "contoso/widgets", "{versions}");
    // The dashboard came with its key, published, placing the widget that
    // came with it there.
    let (_, all) = call(app, owner, "GET", "/api/v1/dashboards", Value::Null).await;
    let installed = all
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["orgId"] == other.to_string().as_str() && d["key"] == "ops")
        .expect("installed");
    assert_eq!(installed["ownerUserId"], Value::Null);
    let id = installed["id"].as_str().unwrap().to_owned();
    let (_, installed) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(installed["currentVersion"], 1, "{installed}");
    assert_eq!(
        installed["library"]["open-tickets"]["id"], here["id"],
        "{installed}"
    );
    let (_, versions) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}/versions"),
        Value::Null,
    )
    .await;
    assert_eq!(versions[0]["pack"]["key"], "contoso/widgets", "{versions}");
}

/// Exports a pack of `dashboards` at `org` as `version`, uploads it at
/// `to` and installs it there.
async fn pack_round_trip(
    w: &World,
    org: Uuid,
    to: Uuid,
    dashboards: &[&Value],
    version: &str,
) -> (Vec<u8>, Value) {
    let body = json!({ "orgId": org, "key": "contoso/desk-board", "name": "Desk board",
                       "version": version, "publisher": "Contoso", "dashboards": dashboards });
    let (status, bytes) = raw(
        &w.app,
        &w.owner,
        "POST",
        "/api/v1/packs/export",
        "application/json",
        body.to_string(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let (status, review) = raw(
        &w.app,
        &w.owner,
        "POST",
        &format!("/api/v1/packs/uploads?orgId={to}"),
        "application/octet-stream",
        bytes.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let review: Value = serde_json::from_slice(&review).unwrap();
    let (status, installed) = call(
        &w.app,
        &w.owner,
        "POST",
        &format!(
            "/api/v1/packs/uploads/{}/install",
            review["uploadId"].as_str().unwrap()
        ),
        json!({ "orgId": to, "version": version }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    (bytes, installed)
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // export, install, upgrade, then roll back
async fn a_dashboard_brings_its_widgets_and_datasets_into_packs() {
    let Some(db) = isolated("widgets_dashboard_packs").await else {
        return;
    };
    let w = world(db.pools.clone()).await;
    let (app, owner) = (&w.app, &w.owner);
    let provider = org(
        &w.pools,
        w.root,
        huxley_orgs::OrgKind::Provider,
        &unique("Src"),
    )
    .await;
    let other = org(
        &w.pools,
        w.root,
        huxley_orgs::OrgKind::Provider,
        &unique("Dst"),
    )
    .await;
    // At the provider: a dataset, a widget over it, a widget of tickets,
    // and a dashboard placing both.
    let (status, dataset) = call(
        app,
        owner,
        "POST",
        "/api/v1/datasets",
        json!({ "orgId": provider, "dataset": {
            "key": "staff", "name": "Staff", "primaryKey": ["upn"],
            "columns": [{ "name": "upn", "type": "text" }] } }),
    )
    .await;
    assert!(status.is_success(), "{dataset}");
    let staff = json!({ "query": { "source": "dataset:staff", "measures": [{ "fn": "count" }] },
                        "visual": { "type": "number" } });
    for (key, name, spec) in [
        ("open-tickets", "Open tickets", open_tickets()),
        ("staff-count", "Staff", staff),
    ] {
        let (status, made) = call(
            app,
            owner,
            "POST",
            "/api/v1/widgets",
            json!({ "orgId": provider, "key": key, "name": name, "spec": spec, "publish": true }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
    }
    let cells = |extra: bool| {
        let mut cells = vec![
            json!({ "id": "a", "x": 0, "y": 0, "w": 3, "h": 2, "widget": "open-tickets" }),
            json!({ "id": "b", "x": 3, "y": 0, "w": 3, "h": 2, "widget": "staff-count" }),
        ];
        if extra {
            cells.push(json!({ "id": "t", "x": 0, "y": 2, "w": 12, "h": 1,
                               "text": { "heading": "Added in 1.1" } }));
        }
        json!({ "range": "last_7_days", "cells": cells })
    };
    let (status, board) = call(
        app,
        owner,
        "POST",
        "/api/v1/dashboards",
        json!({ "orgId": provider, "shared": true, "key": "desk",
                "dashboard": { "name": "Desk", "spec": cells(false) } }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{board}");
    let board_id = board["id"].as_str().unwrap().to_owned();

    // Only the dashboard is chosen: its widgets and their dataset come too.
    let (bytes, installed) = pack_round_trip(&w, provider, other, &[&board["id"]], "1.0.0").await;
    let pack = huxley_packs::Pack::read(&bytes).unwrap();
    let mut widgets = pack.manifest.contents.widgets.clone();
    widgets.sort();
    assert_eq!(widgets, ["open-tickets", "staff-count"]);
    assert_eq!(pack.manifest.contents.datasets, ["staff"]);
    assert_eq!(pack.manifest.contents.dashboards, ["desk"]);
    let id = installed["items"]["dashboards"]["desk"]
        .as_str()
        .unwrap_or_else(|| panic!("{installed}"))
        .to_owned();
    assert!(
        installed["items"]["datasets"]["staff"].is_string(),
        "{installed}"
    );
    let (_, there) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(there["orgId"], other.to_string().as_str());
    assert_eq!(
        there["library"]["staff-count"]["id"], installed["items"]["widgets"]["staff-count"],
        "the dashboard places the widget installed with it: {there}"
    );

    // 1.1.0 adds a heading: the upgrade publishes it as version 2 there.
    let (status, saved) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/dashboards/{board_id}/draft"),
        json!({ "revision": board["revision"], "spec": cells(true) }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, published) = call(
        app,
        owner,
        "POST",
        &format!("/api/v1/dashboards/{board_id}/publish"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    pack_round_trip(&w, provider, other, &[&board["id"]], "1.1.0").await;
    let (_, there) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(there["currentVersion"], 2, "{there}");
    assert_eq!(there["spec"], cells(true), "{there}");

    // Rolling back to 1.0.0 from the history publishes its layout again.
    let (_, history) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/packs/history?orgId={other}"),
        Value::Null,
    )
    .await;
    let first = history
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["version"] == "1.0.0")
        .unwrap_or_else(|| panic!("{history}"));
    let (status, older) = raw(
        app,
        owner,
        "POST",
        &format!(
            "/api/v1/packs/history/{}/review?orgId={other}",
            first["id"].as_str().unwrap()
        ),
        "application/json",
        Vec::new(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let older: Value = serde_json::from_slice(&older).unwrap();
    assert_eq!(older["versionChange"], "downgrade");
    let (status, rolled) = call(
        app,
        owner,
        "POST",
        &format!(
            "/api/v1/packs/uploads/{}/install",
            older["uploadId"].as_str().unwrap()
        ),
        json!({ "orgId": other, "version": "1.0.0" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{rolled}");
    let (_, there) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(there["currentVersion"], 3, "{there}");
    assert_eq!(there["spec"], cells(false), "{there}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // placing, viewing, changing, then deleting
async fn dashboards_place_library_widgets_by_key() {
    let Some(db) = isolated("widgets_dashboards").await else {
        return;
    };
    let w = world(db.pools.clone()).await;
    let (app, owner) = (&w.app, &w.owner);
    let (status, widget) = call(
        app,
        owner,
        "POST",
        "/api/v1/widgets",
        json!({ "orgId": w.root, "key": "open-tickets", "name": "Open tickets",
                "spec": open_tickets(), "publish": true }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{widget}");
    let widget_id = widget["id"].as_str().unwrap().to_owned();
    // Placeable at Acme: it's the root's, above it.
    let (status, available) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/widgets/available?orgId={}", w.acme),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(available[0]["key"], "open-tickets", "{available}");

    let (status, board) = call(
        app,
        owner,
        "POST",
        "/api/v1/dashboards",
        json!({ "orgId": w.acme, "shared": true, "dashboard": { "name": "Acme board", "spec": { "cells": [
            { "id": "a", "x": 0, "y": 0, "w": 3, "h": 2, "widget": "open-tickets" },
            { "id": "b", "x": 3, "y": 0, "w": 3, "h": 2, "widget": "open-tickets", "title": "Still open" },
            { "id": "c", "x": 6, "y": 0, "w": 3, "h": 2, "widget": "nowhere" }
        ] } } }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{board}");
    assert_eq!(board["library"]["open-tickets"]["version"], 1, "{board}");
    let id = board["id"].as_str().unwrap().to_owned();
    let (status, view) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}/view"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["cells"][0]["title"], "Open tickets");
    assert_eq!(view["cells"][0]["visual"]["type"], "number");
    assert_eq!(
        view["cells"][0]["result"]["answer"]["rows"],
        json!([[5]]),
        "the root's widget, with the viewer's own access: {view}"
    );
    let (_, narrowed) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}/view?orgId={}", w.acme),
        Value::Null,
    )
    .await;
    assert_eq!(
        narrowed["cells"][0]["result"]["answer"]["rows"],
        json!([[2]]),
        "numbers for Acme: {narrowed}"
    );
    assert_eq!(view["cells"][1]["title"], "Still open");
    assert_eq!(
        view["cells"][2]["result"]["problem"],
        "This widget isn't available here."
    );

    // Acme's people can't see the root's library, but Acme's dashboard
    // places its widgets: a portal widget lets it into the portal, once
    // the widget that isn't there is gone.
    let (status, problem) = call(
        app,
        owner,
        "PATCH",
        &format!("/api/v1/dashboards/{id}"),
        json!({ "name": "Acme board", "portal": true }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "/cells/2/widget");
    let (status, saved) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/dashboards/{id}/draft"),
        json!({ "revision": 1, "spec": { "cells": [
            { "id": "a", "x": 0, "y": 0, "w": 3, "h": 2, "widget": "open-tickets" },
            { "id": "b", "x": 3, "y": 0, "w": 3, "h": 2, "widget": "open-tickets", "title": "Still open" }
        ] } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, published) = call(
        app,
        owner,
        "POST",
        &format!("/api/v1/dashboards/{id}/publish"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    let (status, shown) = call(
        app,
        owner,
        "PATCH",
        &format!("/api/v1/dashboards/{id}"),
        json!({ "name": "Acme board", "portal": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert_eq!(shown["portal"], true);

    // A new version of the widget shows on the dashboard at once.
    let mut changed = open_tickets();
    changed["visual"]["type"] = json!("table");
    let (status, _) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/widgets/{widget_id}/draft"),
        json!({ "revision": widget["revision"], "spec": changed }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    call(
        app,
        owner,
        "POST",
        &format!("/api/v1/widgets/{widget_id}/publish"),
        json!({}),
    )
    .await;
    let (_, view) = call(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}/view"),
        Value::Null,
    )
    .await;
    assert_eq!(view["cells"][0]["visual"]["type"], "table", "{view}");

    // It can't be deleted while the dashboard places it.
    let (status, problem) = call(
        app,
        owner,
        "DELETE",
        &format!("/api/v1/widgets/{widget_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert_eq!(problem["usedBy"][0]["kind"], "dashboard", "{problem}");
    assert_eq!(problem["usedBy"][0]["name"], "Acme board");

    // Exports and emails run library widgets too.
    let (status, csv) = raw(
        app,
        owner,
        "GET",
        &format!("/api/v1/dashboards/{id}/export?format=csv"),
        "application/json",
        Body::empty(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let csv = String::from_utf8(csv).unwrap();
    assert!(csv.contains("Still open"), "{csv}");

    // Once the dashboard's gone, so is the use.
    let (status, _) = call(
        app,
        owner,
        "DELETE",
        &format!("/api/v1/dashboards/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        app,
        owner,
        "DELETE",
        &format!("/api/v1/widgets/{widget_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// Every content stream of a PDF with drawing in it, decompressed.
fn drawing(pdf: &[u8]) -> String {
    huxley_pdf_fonts::testing::objects(pdf)
        .values()
        .map(|(_, data)| String::from_utf8_lossy(data).into_owned())
        .filter(|s| s.contains(" re ") || s.contains(" m "))
        .collect()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // a board of each kind of cell, then its PDFs
async fn dashboard_pdfs_draw_the_grid_as_it_shows() {
    let Some(db) = isolated("widgets_dashboard_pdf").await else {
        return;
    };
    let w = world(db.pools.clone()).await;
    let (app, owner) = (&w.app, &w.owner);
    let by_client = json!({ "source": "tickets", "measures": [{ "fn": "count" }],
                            "dimensions": [{ "field": "client" }] });
    let (status, board) = call(
        app,
        owner,
        "POST",
        "/api/v1/dashboards",
        json!({ "orgId": w.root, "shared": true, "dashboard": { "name": "Desk – Łódź", "spec": { "cells": [
            { "id": "t", "x": 0, "y": 0, "w": 12, "h": 1, "text": { "heading": "Τιμολόγια", "body": "Open work by client." } },
            { "id": "n", "x": 0, "y": 1, "w": 3, "h": 2, "title": "Open", "inline": open_tickets() },
            { "id": "b", "x": 3, "y": 1, "w": 9, "h": 4, "title": "By client",
              "inline": { "query": by_client, "visual": { "type": "bar", "colors": ["#123456"] } } },
            { "id": "c", "x": 0, "y": 5, "w": 6, "h": 4, "title": "Drawn",
              "inline": { "query": by_client, "visual": { "type": "code", "template":
                "<svg viewBox=\"0 0 {{ width }} {{ height }}\">{% for r in rows %}<circle cx=\"{{ 40 + loop.index0 * 80 }}\" cy=\"100\" r=\"30\" fill=\"#abcdef\"/>\
                 <text x=\"{{ 40 + loop.index0 * 80 }}\" y=\"160\" text-anchor=\"middle\">{{ r.client }} drawn</text>{% endfor %}</svg>" } } },
            { "id": "s", "x": 6, "y": 5, "w": 6, "h": 4, "title": "Ledger",
              "inline": { "query": { "source": "dataset:nothing-here", "measures": [{ "fn": "count" }] },
                          "visual": { "type": "table" } } }
        ] } } }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{board}");
    let id = board["id"].as_str().unwrap().to_owned();
    let export = |query: String| {
        let uri = format!("/api/v1/dashboards/{id}/export?format=pdf{query}");
        async move {
            let (status, bytes) =
                raw(app, owner, "GET", &uri, "application/json", Body::empty()).await;
            (status, bytes)
        }
    };
    let (status, pdf) = export(String::new()).await;
    assert_eq!(status, StatusCode::OK);
    let (lines, _) = huxley_pdf_fonts::testing::extract(&pdf);
    let all = lines.join("\n");
    for want in [
        "Desk – Łódź",
        "Τιμολόγια",
        "Open work by client.",
        "Open",
        // All five open tickets, as the viewer sees them.
        "5",
        "By client",
        // Bars carry their labels and values.
        "Acme",
        "Globex",
        // The code visual's own text.
        "Acme drawn",
        "Globex drawn",
        "Ledger",
    ] {
        assert!(lines.iter().any(|l| l == want), "{want:?} not in {all}");
    }
    // Charts aren't tables: no column header.
    assert!(!lines.iter().any(|l| l == "Client"), "{all}");
    let ops = drawing(&pdf);
    // The bars in the widget's color, the code visual's circles in theirs.
    assert!(ops.contains("0.071 0.204 0.337 rg"), "{ops}");
    assert!(ops.contains("0.671 0.804 0.937 rg"), "{ops}");
    // The number past its threshold, in the threshold's color.
    assert!(ops.contains("BT 0.937 0.267 0.267 rg"), "{ops}");
    assert!(
        ops.contains(" re W n"),
        "widgets are clipped to their cards"
    );
    assert!(String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 842 595]"));

    // Narrowed to Acme, on Letter.
    let (status, pdf) = export(format!("&orgId={}&paper=letter", w.acme)).await;
    assert_eq!(status, StatusCode::OK);
    let (lines, _) = huxley_pdf_fonts::testing::extract(&pdf);
    assert!(lines.iter().any(|l| l == "Acme drawn"), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("Globex")), "{lines:?}");
    assert!(String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 792 612]"));
    let (status, _) = export("&paper=a3".into()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// The tag ids on `id` among a kind's listed tags.
fn tags_on(list: &Value, id: &str) -> Vec<String> {
    let mut out: Vec<String> = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["itemId"] == id)
        .map(|t| t["tagId"].as_str().unwrap().to_owned())
        .collect();
    out.sort();
    out
}

/// The names of the tags on a record, sorted.
async fn tag_names(w: &World, kind: &str, id: &str) -> Vec<String> {
    let (status, on) = call(
        &w.app,
        &w.owner,
        "GET",
        &format!("/api/v1/entities/{kind}/{id}/tags"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{on}");
    let mut names: Vec<String> = on
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario: tag, refuse personal, pack, install, delete
async fn shared_dashboards_take_tags_that_travel_in_packs() {
    let Some(db) = isolated("widgets_dashboard_tags").await else {
        return;
    };
    let w = world(db.pools.clone()).await;
    let (app, owner) = (&w.app, &w.owner);
    let board = |shared: bool, key: &str| {
        json!({ "orgId": w.root, "shared": shared, "key": key,
                "dashboard": { "name": key, "spec": { "cells": [
                    { "id": "t", "x": 0, "y": 0, "w": 9, "h": 1, "text": { "heading": "Hello" } }
                ] } } })
    };
    let (status, shared) = call(
        app,
        owner,
        "POST",
        "/api/v1/dashboards",
        board(true, "desk"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{shared}");
    let shared_id = shared["id"].as_str().unwrap().to_owned();
    let (status, personal) = call(
        app,
        owner,
        "POST",
        "/api/v1/dashboards",
        board(false, "mine"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{personal}");
    let personal_id = personal["id"].as_str().unwrap().to_owned();
    let (status, tag) = call(
        app,
        owner,
        "POST",
        "/api/v1/tags",
        json!({ "name": "Nightly", "color": "info" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{tag}");
    let nightly = tag["id"].as_str().unwrap().to_owned();

    // Tagged like the other library items, and listed for the Tag filter.
    let tag_body = |id: &str, remove: bool| json!({ "kind": "dashboard", "itemIds": [id], "tagId": nightly, "remove": remove });
    let (status, body) = call(
        app,
        owner,
        "POST",
        "/api/v1/folders/tags",
        tag_body(&shared_id, false),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (_, list) = call(
        app,
        owner,
        "GET",
        "/api/v1/folders/tags?kind=dashboard",
        Value::Null,
    )
    .await;
    assert_eq!(tags_on(&list, &shared_id), std::slice::from_ref(&nightly));
    assert_eq!(tag_names(&w, "dashboard", &shared_id).await, ["Nightly"]);

    // Personal dashboards take none, whichever way it's asked.
    let (status, problem) = call(
        app,
        owner,
        "POST",
        "/api/v1/folders/tags",
        tag_body(&personal_id, false),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert!(
        problem["detail"]
            .as_str()
            .is_some_and(|d| d.contains("personal dashboards")),
        "{problem}"
    );
    let (status, _) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/folders/tags/dashboard/{personal_id}"),
        json!({ "names": ["Nightly"] }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/entities/dashboard/{personal_id}/tags/{nightly}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Built-in ones take them, as built-in widgets do.
    let (_, all) = call(app, owner, "GET", "/api/v1/dashboards", Value::Null).await;
    let builtin = all
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["builtinKey"] == "service-desk")
        .expect("the built-in dashboards are installed");
    let builtin_id = builtin["id"].as_str().unwrap();
    let (status, body) = call(
        app,
        owner,
        "POST",
        "/api/v1/folders/tags",
        tag_body(builtin_id, false),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // Set by name (a new tag made on the way), and exported by name.
    let (status, body) = call(
        app,
        owner,
        "PUT",
        &format!("/api/v1/folders/tags/dashboard/{shared_id}"),
        json!({ "names": ["Nightly", "Desk"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let other = org(
        &w.pools,
        w.root,
        huxley_orgs::OrgKind::Provider,
        &unique("Dt"),
    )
    .await;
    let (bytes, _) = pack_round_trip(&w, w.root, other, &[&shared["id"]], "1.0.0").await;
    let pack = huxley_packs::Pack::read(&bytes).unwrap();
    let file: Value = serde_saphyr::from_str(pack.text("dashboards/desk.yaml").unwrap()).unwrap();
    let mut names: Vec<&str> = file["metadata"]["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Desk", "Nightly"], "{file}");

    // Installed elsewhere, it carries them.
    let (_, all) = call(app, owner, "GET", "/api/v1/dashboards", Value::Null).await;
    let installed = all
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["orgId"] == other.to_string().as_str() && d["key"] == "desk")
        .expect("installed")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        tag_names(&w, "dashboard", &installed).await,
        ["Desk", "Nightly"]
    );

    // Untagged here, and the installed one deleted: its tags go with it.
    let (status, body) = call(
        app,
        owner,
        "POST",
        "/api/v1/folders/tags",
        tag_body(&shared_id, true),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(tag_names(&w, "dashboard", &shared_id).await, ["Desk"]);
    let (status, body) = call(
        app,
        owner,
        "DELETE",
        &format!("/api/v1/dashboards/{installed}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (_, list) = call(
        app,
        owner,
        "GET",
        "/api/v1/folders/tags?kind=dashboard",
        Value::Null,
    )
    .await;
    assert!(tags_on(&list, &installed).is_empty(), "{list}");
}
