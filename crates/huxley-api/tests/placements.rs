//! Widgets on other pages (ADR-134), against a real PostgreSQL: client
//! pages run each widget with the viewer's own access, limited to that
//! client; the portal's home page shows
//! only library widgets published for the portal, with the portal account's
//! own company's numbers, whatever a widget's query asks for.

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

const PASSWORD: &str = "placements api passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    staff: String,
    root: Uuid,
    acme: Uuid,
    globex: Uuid,
}

/// The portal and service desk on; Acme with 2 tickets, Globex with 5.
async fn setup(pools: &TestPools) -> Setup {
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
    for module in ["crm", "servicedesk", "portal"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let client = async |tx: &mut sqlx::PgConnection, name: &str| {
        huxley_orgs::create(tx, &ctx, root, huxley_orgs::OrgKind::Client, name)
            .await
            .unwrap()
            .id
    };
    let acme = client(&mut tx, "Acme").await;
    let globex = client(&mut tx, "Globex").await;
    tx.commit().await.unwrap();
    let staff = huxley_testkit::sign_in(&app, "staff@example.com", PASSWORD).await;
    let s = Setup {
        pools: pools.clone(),
        app,
        staff,
        root,
        acme,
        globex,
    };
    for (org, n) in [(acme, 2), (globex, 5)] {
        for i in 0..n {
            let (status, t) = s
                .call(
                    &s.staff,
                    "POST",
                    "/api/v1/tickets",
                    json!({ "orgId": org, "title": format!("T{i}") }),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{t}");
        }
    }
    s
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

    /// A portal account at `org` with `role`: its cookie.
    async fn portal_user(&self, org: Uuid, first: &str, role: &str) -> String {
        let email = format!("{}@{}.example", first.to_lowercase(), org.simple());
        let (status, contact) = self
            .call(
                &self.staff,
                "POST",
                &format!("/api/v1/orgs/{org}/contacts"),
                json!({ "firstName": first, "lastName": "Client", "email": email }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{contact}");
        let (_, invited) = self
            .call(
                &self.staff,
                "POST",
                &format!(
                    "/api/v1/contacts/{}/portal-access",
                    contact["id"].as_str().unwrap()
                ),
                json!({ "role": role }),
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

    /// A staff user with a built-in role at `org`: their cookie.
    async fn staff_user(&self, role: &str, org: Uuid) -> String {
        let email = format!("{}@example.com", unique("pl").replace(' ', "."));
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Placed", PASSWORD)
            .await
            .unwrap();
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
        tx.commit().await.unwrap();
        huxley_testkit::sign_in(&self.app, &email, PASSWORD).await
    }

    /// A published library widget at the root.
    async fn widget(&self, key: &str, spec: Value) -> (String, i64) {
        let (status, made) = self
            .call(
                &self.staff,
                "POST",
                "/api/v1/widgets",
                json!({ "orgId": self.root, "key": key, "name": key, "spec": spec, "publish": true }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        (
            made["id"].as_str().unwrap().to_owned(),
            made["revision"].as_i64().unwrap(),
        )
    }
}

fn count(source: &str, portal: bool) -> Value {
    json!({ "query": { "source": source, "measures": [{ "fn": "count" }] },
            "fixedRange": true, "visual": { "type": "number" }, "portal": portal })
}

fn cell(id: &str, x: u8, widget: &str) -> Value {
    json!({ "id": id, "x": x, "y": 0, "w": 3, "h": 2, "widget": widget })
}

/// Each cell's rows (or its problem), by cell id.
fn results(view: &Value) -> Vec<(String, Value)> {
    view["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let r = &c["result"];
            (
                c["id"].as_str().unwrap().to_owned(),
                if r["answer"].is_null() {
                    r["problem"].clone()
                } else {
                    r["answer"]["rows"].clone()
                },
            )
        })
        .collect()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // what may be placed, then what each company sees
async fn the_portal_shows_only_published_widgets_with_the_companys_own_numbers() {
    let Some(db) = isolated("placements_portal").await else {
        return;
    };
    let s = setup(&db.pools).await;
    s.widget("open", count("tickets", true)).await;
    s.widget("internal", count("tickets", false)).await;
    s.widget("runs", count("runs", false)).await;
    // A portal widget whose query names another company: it's ignored.
    let mut elsewhere = count("tickets", true);
    elsewhere["query"]["orgId"] = json!(s.globex);
    s.widget("elsewhere", elsewhere).await;
    let (later, later_revision) = s.widget("later", count("tickets", true)).await;

    // What the portal may not show is refused when it's placed.
    let put = |cells: Value| json!({ "orgId": s.root, "spec": { "cells": cells } });
    for (cells, pointer) in [
        (json!([cell("a", 0, "internal")]), "/cells/0/widget"),
        (json!([cell("a", 0, "runs")]), "/cells/0/widget"),
        (json!([cell("a", 0, "nowhere")]), "/cells/0/widget"),
        (
            json!([{ "id": "a", "x": 0, "y": 0, "w": 3, "h": 2, "title": "One-off",
                      "inline": count("tickets", true) }]),
            "/cells/0/inline",
        ),
    ] {
        let (status, problem) = s
            .call(&s.staff, "PUT", "/api/v1/widget-layouts/portal", put(cells))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
        assert_eq!(problem["errors"][0]["pointer"], pointer, "{problem}");
    }
    let (status, set) = s
        .call(
            &s.staff,
            "PUT",
            "/api/v1/widget-layouts/portal",
            put(json!([
                cell("open", 0, "open"),
                cell("elsewhere", 3, "elsewhere"),
                cell("later", 6, "later"),
                { "id": "note", "x": 0, "y": 2, "w": 12, "h": 1, "text": { "heading": "Your service" } }
            ])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["here"], true);

    // Later, a widget is taken out of the portal: it stops showing there.
    let (status, _) = s
        .call(
            &s.staff,
            "PUT",
            &format!("/api/v1/widgets/{later}/draft"),
            json!({ "revision": later_revision, "spec": count("tickets", false) }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &s.staff,
            "POST",
            &format!("/api/v1/widgets/{later}/publish"),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let bea = s.portal_user(s.acme, "Bea", "client_admin").await;
    let gil = s.portal_user(s.globex, "Gil", "client_admin").await;
    let ada = s.portal_user(s.acme, "Ada", "client_user").await;
    let (status, acme) = s
        .call(&bea, "GET", "/api/portal/v1/widgets", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{acme}");
    assert_eq!(
        results(&acme),
        [
            ("open".to_owned(), json!([[2]])),
            ("elsewhere".to_owned(), json!([[2]])),
            ("later".to_owned(), json!("Not available here.")),
            ("note".to_owned(), Value::Null),
        ],
        "Acme's own numbers only: {acme}"
    );
    assert_eq!(acme["cells"][3]["text"]["heading"], "Your service");
    let text = acme.to_string();
    assert!(
        !text.contains("\"query\"")
            && !text.contains("\"filters\"")
            && !text.contains(&s.globex.to_string()),
        "the portal never sees queries: {text}"
    );
    let (_, globex) = s
        .call(&gil, "GET", "/api/portal/v1/widgets", Value::Null)
        .await;
    assert_eq!(results(&globex)[0].1, json!([[5]]), "{globex}");
    assert_eq!(results(&globex)[1].1, json!([[5]]), "{globex}");
    // Client users don't see the widgets.
    let (status, none) = s
        .call(&ada, "GET", "/api/portal/v1/widgets", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(none["cells"], json!([]));
    // The portal can't reach the staff API's layouts or runs.
    for (method, uri, body) in [
        (
            "GET",
            format!("/api/v1/widget-layouts/portal/view?orgId={}", s.globex),
            Value::Null,
        ),
        (
            "POST",
            "/api/v1/widgets/run".to_owned(),
            json!({ "spec": count("tickets", true) }),
        ),
    ] {
        let (status, _) = s.call(&bea, method, &uri, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }

    // Acme gets its own layout; Globex keeps the root's.
    let (status, mine) = s
        .call(
            &s.staff,
            "PUT",
            "/api/v1/widget-layouts/portal",
            json!({ "orgId": s.acme, "spec": { "cells": [cell("mine", 0, "open")] } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let (_, acme) = s
        .call(&bea, "GET", "/api/portal/v1/widgets", Value::Null)
        .await;
    assert_eq!(results(&acme), [("mine".to_owned(), json!([[2]]))]);
    let (_, globex) = s
        .call(&gil, "GET", "/api/portal/v1/widgets", Value::Null)
        .await;
    assert_eq!(results(&globex).len(), 4);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // client pages, then who may change them
async fn staff_pages_run_widgets_with_the_viewers_own_access() {
    let Some(db) = isolated("placements_staff").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let (open, _) = s.widget("open", count("tickets", false)).await;
    let layout = json!({ "cells": [
        cell("open", 0, "open"),
        { "id": "one-off", "x": 3, "y": 0, "w": 3, "h": 2, "title": "Raised", "inline": count("tickets", false) }
    ] });
    let (status, set) = s
        .call(
            &s.staff,
            "PUT",
            "/api/v1/widget-layouts/company",
            json!({ "orgId": s.root, "spec": layout }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    // The home page is a Home dashboard now (sc-263), and panels go on
    // dashboards, not page layouts.
    let (status, _) = s
        .call(
            &s.staff,
            "PUT",
            "/api/v1/widget-layouts/home",
            json!({ "orgId": s.root, "spec": layout }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, problem) = s
        .call(
            &s.staff,
            "PUT",
            "/api/v1/widget-layouts/company",
            json!({ "orgId": s.root, "spec": { "cells": [
                { "id": "p", "x": 0, "y": 0, "w": 6, "h": 4, "panel": "needs-you" }
            ] } }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");

    // Acme's page, for someone at Acme: the root's layout, Acme's numbers.
    let reader = s.staff_user("read_only", s.acme).await;
    let (status, theirs) = s
        .call(
            &reader,
            "GET",
            &format!("/api/v1/widget-layouts/company/view?orgId={}", s.acme),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{theirs}");
    assert_eq!(
        results(&theirs),
        [
            ("open".to_owned(), json!([[2]])),
            ("one-off".to_owned(), json!([[2]]))
        ],
        "the root's layout, Acme's numbers: {theirs}"
    );

    // A client's page: that client's numbers.
    let (_, globex) = s
        .call(
            &s.staff,
            "GET",
            &format!("/api/v1/widget-layouts/company/view?orgId={}", s.globex),
            Value::Null,
        )
        .await;
    assert_eq!(results(&globex)[0].1, json!([[5]]), "{globex}");
    // Someone at Acme can't look at Globex's page (it isn't there for them).
    let (status, _) = s
        .call(
            &reader,
            "GET",
            &format!("/api/v1/widget-layouts/company/view?orgId={}", s.globex),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // …nor change Acme's.
    let (status, _) = s
        .call(
            &reader,
            "PUT",
            "/api/v1/widget-layouts/company",
            json!({ "orgId": s.acme, "spec": { "cells": [] } }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &s.staff,
            "GET",
            "/api/v1/widget-layouts/nowhere?orgId=00000000-0000-0000-0000-000000000000",
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The widget can't be deleted while a page places it.
    let (status, problem) = s
        .call(
            &s.staff,
            "DELETE",
            &format!("/api/v1/widgets/{open}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    assert_eq!(problem["usedBy"][0]["kind"], "page", "{problem}");

    // Cleared at the root: no layout anywhere.
    let (status, _) = s
        .call(
            &s.staff,
            "DELETE",
            &format!("/api/v1/widget-layouts/company?orgId={}", s.root),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, none) = s
        .call(
            &s.staff,
            "GET",
            &format!("/api/v1/widget-layouts/company?orgId={}", s.acme),
            Value::Null,
        )
        .await;
    assert!(none["layout"].is_null(), "{none}");
    let (status, _) = s
        .call(
            &s.staff,
            "DELETE",
            &format!("/api/v1/widgets/{open}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}
