//! Home dashboards (sc-263), against a real PostgreSQL: the home page shows
//! the person's own Home dashboard, else a team's, else a role's, else the
//! nearest organization default, else the built-in Home dashboard; within
//! one kind the nearest organization wins, then the lower priority. Only
//! shared dashboards of the organization or above can be assigned, by
//! those who manage dashboards there, and assignments are kept to their
//! organization (RLS).

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "home dashboards api passphrase";

struct Setup {
    app: axum::Router,
    staff: String,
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

    /// A shared dashboard at `org` with one heading: its id.
    async fn board(&self, org: Uuid, name: &str) -> String {
        let (status, made) = self
            .call(
                &self.staff,
                "POST",
                "/api/v1/dashboards",
                json!({ "orgId": org, "shared": true, "dashboard": { "name": name, "spec": {
                    "cells": [{ "id": "h", "x": 0, "y": 0, "w": 12, "h": 1, "text": { "heading": name } }]
                } } }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().unwrap().to_owned()
    }

    /// Sets a Home dashboard: the response.
    async fn assign(&self, body: Value) -> (StatusCode, Value) {
        self.call(&self.staff, "POST", "/api/v1/home-dashboards", body)
            .await
    }

    /// The name of the Home dashboard `cookie` sees, and who it's for.
    async fn home(&self, cookie: &str) -> (String, Value) {
        let (status, home) = self.call(cookie, "GET", "/api/v1/home", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{home}");
        (
            home["dashboard"]["name"].as_str().unwrap().to_owned(),
            home["from"]["target"].clone(),
        )
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the whole order, then who may, then RLS
async fn the_home_page_shows_the_nearest_most_personal_assignment() {
    let Some(db) = isolated("home_dashboards").await else {
        return;
    };
    let pools = &db.pools;
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let owner = huxley_auth::create_user(&mut tx, &ctx, "staff@example.com", "Staff", PASSWORD)
        .await
        .unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, owner.id)
        .await
        .unwrap();
    let acme = huxley_orgs::create(&mut tx, &ctx, root, huxley_orgs::OrgKind::Client, "Acme")
        .await
        .unwrap()
        .id;
    // Tess: a technician at Acme, in two teams.
    let tess = huxley_auth::create_user(&mut tx, &ctx, "tess@example.com", "Tess", PASSWORD)
        .await
        .unwrap();
    let technician: Uuid =
        sqlx::query_scalar("SELECT id FROM roles WHERE key = 'technician' AND is_system")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(tess.id)
    .bind(technician)
    .bind(acme)
    .execute(&mut *tx)
    .await
    .unwrap();
    let mut teams = Vec::new();
    for name in ["Blue", "Green"] {
        let team = Uuid::now_v7();
        sqlx::query("INSERT INTO teams (id, name) VALUES ($1, $2)")
            .bind(team)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO team_members (team_id, user_id) VALUES ($1, $2)")
            .bind(team)
            .bind(tess.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        teams.push(team);
    }
    let root_name: String = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
        .bind(root)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let staff = huxley_testkit::sign_in(&app, "staff@example.com", PASSWORD).await;
    let tess_in = huxley_testkit::sign_in(&app, "tess@example.com", PASSWORD).await;
    let s = Setup { app, staff };

    // Nothing assigned: the built-in Home dashboard, made of panels.
    let (status, home) = s.call(&tess_in, "GET", "/api/v1/home", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{home}");
    assert_eq!(home["dashboard"]["key"], "home", "{home}");
    assert!(home["from"]["target"].is_null(), "{home}");
    assert_eq!(home["canEdit"], false);
    let panels: Vec<&str> = home["cells"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["panel"].as_str())
        .collect();
    assert_eq!(
        panels,
        [
            "work-summary",
            "needs-you",
            "my-runs",
            "approvals",
            "get-started"
        ],
        "{home}"
    );
    assert!(
        home["cells"][0]["result"].is_null(),
        "panels carry no result"
    );
    // The owner may change it (at the root).
    let (status, theirs) = s.call(&s.staff, "GET", "/api/v1/home", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(theirs["canEdit"], true, "{theirs}");

    let at_root = s.board(root, "Root default").await;
    let at_acme = s.board(acme, "Acme default").await;
    let for_role = s.board(root, "Technicians").await;
    let blue = s.board(root, "Blue team").await;
    let green = s.board(root, "Green team").await;
    let mine = s.board(acme, "Tess's own").await;

    // An organization default: the nearest wins.
    let (status, set) = s
        .assign(json!({ "orgId": root, "target": "org", "dashboardId": at_root }))
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(
        s.home(&tess_in).await,
        ("Root default".into(), json!("org"))
    );
    let (status, _) = s
        .assign(json!({ "orgId": acme, "target": "org", "dashboardId": at_acme }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.home(&tess_in).await.0, "Acme default");
    // …and the owner (at the root) still sees the root's.
    assert_eq!(s.home(&s.staff).await.0, "Root default");

    // A role's comes before the organization's, even from further up.
    let (status, _) = s
        .assign(json!({ "orgId": root, "target": "role", "targetId": technician, "dashboardId": for_role }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        s.home(&tess_in).await,
        ("Technicians".into(), json!("role"))
    );

    // A team's before a role's; of two teams, the lower priority.
    let (status, _) = s
        .assign(json!({ "orgId": root, "target": "team", "targetId": teams[0], "dashboardId": blue, "priority": 5 }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.home(&tess_in).await, ("Blue team".into(), json!("team")));
    let (status, _) = s
        .assign(json!({ "orgId": root, "target": "team", "targetId": teams[1], "dashboardId": green, "priority": 1 }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.home(&tess_in).await.0, "Green team");
    // Set nearer (at Acme), Blue's wins whatever its priority.
    let (status, _) = s
        .assign(json!({ "orgId": acme, "target": "team", "targetId": teams[0], "dashboardId": blue, "priority": 9 }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.home(&tess_in).await.0, "Blue team");

    // Tess's own beats them all.
    let (status, own) = s
        .assign(
            json!({ "orgId": acme, "target": "user", "targetId": tess.id, "dashboardId": mine }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert_eq!(own["targetName"], "Tess");
    let (status, home) = s.call(&tess_in, "GET", "/api/v1/home", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(home["dashboard"]["name"], "Tess's own");
    assert_eq!(home["from"]["target"], "user");
    assert_eq!(home["from"]["orgName"], "Acme");
    assert_eq!(home["cells"][0]["text"]["heading"], "Tess's own");
    // Setting it again replaces it (one per target and organization).
    let (_, again) = s
        .assign(
            json!({ "orgId": acme, "target": "user", "targetId": tess.id, "dashboardId": at_acme }),
        )
        .await;
    assert_eq!(again["id"], own["id"], "{again}");
    assert_eq!(s.home(&tess_in).await.0, "Acme default");
    // Removed: the team's again.
    let (status, _) = s
        .call(
            &s.staff,
            "DELETE",
            &format!("/api/v1/home-dashboards/{}", own["id"].as_str().unwrap()),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(s.home(&tess_in).await.0, "Blue team");

    // What applies at Acme: its own first, then the root's.
    let (status, list) = s
        .call(
            &s.staff,
            "GET",
            &format!("/api/v1/home-dashboards?orgId={acme}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let rows: Vec<(String, String, String)> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["orgName"].as_str().unwrap().to_owned(),
                a["target"].as_str().unwrap().to_owned(),
                a["dashboardName"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let row = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    assert_eq!(
        rows,
        [
            row("Acme", "team", "Blue team"),
            row("Acme", "org", "Acme default"),
            row(&root_name, "team", "Green team"),
            row(&root_name, "team", "Blue team"),
            row(&root_name, "role", "Technicians"),
            row(&root_name, "org", "Root default"),
        ],
        "{list}"
    );
    let (_, of_blue) = s
        .call(
            &s.staff,
            "GET",
            &format!("/api/v1/home-dashboards?dashboardId={blue}"),
            Value::Null,
        )
        .await;
    assert_eq!(of_blue.as_array().unwrap().len(), 2, "{of_blue}");

    // What can't be assigned: a personal dashboard, one from below, a
    // missing target; and only by those who manage dashboards there.
    let (status, personal) = s
        .call(
            &s.staff,
            "POST",
            "/api/v1/dashboards",
            json!({ "orgId": root, "dashboard": { "name": "Mine alone" } }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{personal}");
    for bad in [
        json!({ "orgId": root, "target": "org", "dashboardId": personal["id"] }),
        json!({ "orgId": root, "target": "org", "dashboardId": at_acme }),
        json!({ "orgId": root, "target": "role", "dashboardId": at_root }),
        json!({ "orgId": root, "target": "team", "targetId": Uuid::now_v7(), "dashboardId": at_root }),
        json!({ "orgId": root, "target": "org", "dashboardId": at_root, "priority": 5000 }),
    ] {
        let (status, problem) = s.assign(bad.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {problem}");
    }
    let (status, _) = s
        .call(
            &tess_in,
            "POST",
            "/api/v1/home-dashboards",
            json!({ "orgId": acme, "target": "user", "targetId": tess.id, "dashboardId": at_acme }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &tess_in,
            "GET",
            &format!("/api/v1/home-dashboards?orgId={acme}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A built-in dashboard, assigned through an organization's version of
    // it, is kept as the built-in, and each person sees their
    // organization's version.
    let (_, builtin) = s
        .call(
            &s.staff,
            "GET",
            "/api/v1/dashboards/service-desk",
            Value::Null,
        )
        .await;
    let (status, version) = s
        .call(
            &s.staff,
            "POST",
            &format!(
                "/api/v1/dashboards/{}/overrides",
                builtin["id"].as_str().unwrap()
            ),
            json!({ "orgId": acme }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{version}");
    let (status, set) = s
        .assign(json!({ "orgId": root, "target": "user", "targetId": tess.id, "dashboardId": version["id"] }))
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["dashboardId"], builtin["id"], "{set}");
    let (_, home) = s.call(&tess_in, "GET", "/api/v1/home", Value::Null).await;
    assert_eq!(
        home["dashboard"]["id"], version["id"],
        "Acme's version: {home}"
    );
    assert_eq!(home["dashboard"]["customized"], true);

    // RLS: a transaction scoped to Acme sees Acme's assignments only.
    let mut tx = begin_scoped(&pools.app, &OrgScope::Orgs(vec![acme]))
        .await
        .unwrap();
    let orgs: Vec<Uuid> = sqlx::query_scalar("SELECT DISTINCT org_id FROM home_dashboards")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(orgs, [acme]);
    let written = sqlx::query(
        "INSERT INTO home_dashboards (id, org_id, target, dashboard_id) VALUES ($1, $2, 'org', $3)",
    )
    .bind(Uuid::now_v7())
    .bind(root)
    .bind(at_root.parse::<Uuid>().unwrap())
    .execute(&mut *tx)
    .await;
    assert!(written.is_err(), "can't write another organization's");
    drop(tx);

    // Deleting a dashboard takes its assignments with it.
    let (status, _) = s
        .call(
            &s.staff,
            "DELETE",
            &format!("/api/v1/dashboards/{blue}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, of_blue) = s
        .call(
            &s.staff,
            "GET",
            &format!("/api/v1/home-dashboards?dashboardId={blue}"),
            Value::Null,
        )
        .await;
    assert_eq!(of_blue, json!([]));
}
