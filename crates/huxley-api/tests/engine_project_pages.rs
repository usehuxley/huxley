//! Knowledge pages of engine projects over HTTP, against a real
//! PostgreSQL: making, saving (with revisions), ordering and deleting them,
//! and who may do what where.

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

const PASSWORD: &str = "engine project pages passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    org: Uuid,
    other: Uuid,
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
    let (a, b) = (unique("Epp"), unique("Epp"));
    let kind = huxley_orgs::OrgKind::Provider;
    let org = huxley_orgs::create(&mut tx, &ctx, root, kind, &a)
        .await
        .unwrap()
        .id;
    let other = huxley_orgs::create(&mut tx, &ctx, root, kind, &b)
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    let owner = huxley_testkit::sign_in(&app, &user(&pools, None).await, PASSWORD).await;
    Some(Setup {
        pools,
        app,
        org,
        other,
        owner,
    })
}

/// A new user: the root owner, or holding `role` (a role key) at an org.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> String {
    let email = format!("{}@example.com", unique("epp").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Project User", PASSWORD)
        .await
        .unwrap();
    match role_at {
        None => huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap(),
        Some((role, org)) => {
            sqlx::query(
                "INSERT INTO role_assignments (id, user_id, role_id, org_id) \
                 SELECT $1, $2, id, $3 FROM roles WHERE key = $4",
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

/// A custom role with these permissions; its key.
async fn role(pools: &TestPools, permissions: &[&str]) -> String {
    let key = format!("epp_{}", &Uuid::now_v7().simple().to_string()[20..]);
    sqlx::query("INSERT INTO roles (id, key, name, permissions) VALUES ($1, $2, $2, $3)")
        .bind(Uuid::now_v7())
        .bind(&key)
        .bind(
            permissions
                .iter()
                .map(|p| (*p).to_owned())
                .collect::<Vec<_>>(),
        )
        .execute(&pools.owner)
        .await
        .unwrap();
    key
}

impl Setup {
    async fn sign_in_as(&self, permissions: &[&str], org: Uuid) -> String {
        let key = role(&self.pools, permissions).await;
        let email = user(&self.pools, Some((&key, org))).await;
        huxley_testkit::sign_in(&self.app, &email, PASSWORD).await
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
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn project(&self, org: Uuid, key: &str) -> String {
        let (status, made) = self
            .call(
                &self.owner,
                "POST",
                "/api/v1/engine-projects",
                Some(json!({ "orgId": org, "key": key, "name": format!("Project {key}") })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().unwrap().to_owned()
    }

    async fn page(&self, project: &str, slug: &str, body: &str) -> Value {
        let (status, made) = self
            .call(
                &self.owner,
                "POST",
                &format!("/api/v1/engine-projects/{project}/pages"),
                Some(json!({ "slug": slug, "title": format!("Page {slug}"), "body": body })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made
    }

    async fn slugs(&self, cookie: &str, project: &str) -> Vec<String> {
        let (status, all) = self
            .call(
                cookie,
                "GET",
                &format!("/api/v1/engine-projects/{project}/pages"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{all}");
        all.as_array()
            .unwrap()
            .iter()
            .map(|p| p["slug"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the whole life of a page
async fn pages_are_made_saved_reordered_and_deleted() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "knowledge").await;
    let pages = format!("/api/v1/engine-projects/{project}/pages");

    let first = s
        .page(&project, "conventions", "# Conventions\n\nUse dashes.")
        .await;
    assert_eq!(first["revision"], 1);
    assert_eq!(first["position"], 0);
    assert_eq!(first["body"], "# Conventions\n\nUse dashes.");
    assert_eq!(first["orgId"], s.org.to_string());
    let second = s.page(&project, "glossary", "").await;
    assert_eq!(second["position"], 1);

    // The list has no bodies.
    let (status, all) = s.call(&s.owner, "GET", &pages, None).await;
    assert_eq!(status, StatusCode::OK);
    let all = all.as_array().unwrap();
    assert_eq!(all.len(), 2);
    assert!(all[0].get("body").is_none(), "{:?}", all[0]);
    assert_eq!(all[0]["slug"], "conventions");
    assert_eq!(all[0]["size"], 26);
    assert!(all[0]["updatedByName"].is_string());

    // A slug that's taken, badly formed or reserved.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &pages,
            Some(json!({ "slug": "glossary", "title": "Again" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    for bad in ["Glossary", "2nd", "order", ""] {
        let (status, body) = s
            .call(
                &s.owner,
                "POST",
                &pages,
                Some(json!({ "slug": bad, "title": "Bad" })),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
    }
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &pages,
            Some(json!({ "slug": "untitled", "title": "  " })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Get by slug.
    let one = format!("{pages}/conventions");
    let (status, got) = s.call(&s.owner, "GET", &one, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["title"], "Page conventions");
    let (status, _) = s
        .call(&s.owner, "GET", &format!("{pages}/missing"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Saving bumps the revision.
    let (status, saved) = s
        .call(
            &s.owner,
            "PATCH",
            &one,
            Some(json!({ "revision": 1, "body": "# Conventions\n\nUse dashes, always." })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["title"], "Page conventions");

    // A save on an older revision is refused, with the current one.
    let (status, conflict) = s
        .call(
            &s.owner,
            "PATCH",
            &one,
            Some(json!({ "revision": 1, "body": "stale" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["currentRevision"], 2);
    assert!(
        conflict["type"]
            .as_str()
            .unwrap()
            .ends_with("revision-conflict")
    );
    let (_, got) = s.call(&s.owner, "GET", &one, None).await;
    assert_eq!(got["body"], "# Conventions\n\nUse dashes, always.");

    // Saving nothing new leaves the revision.
    let (status, same) = s
        .call(
            &s.owner,
            "PATCH",
            &one,
            Some(json!({ "revision": 2, "body": "# Conventions\n\nUse dashes, always." })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(same["revision"], 2);

    // Renaming: a new title and slug.
    let (status, renamed) = s
        .call(
            &s.owner,
            "PATCH",
            &one,
            Some(json!({ "revision": 2, "title": "House style", "slug": "house-style" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["slug"], "house-style");
    assert_eq!(renamed["revision"], 3);
    let (status, _) = s.call(&s.owner, "GET", &one, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Onto a taken slug: refused.
    let (status, _) = s
        .call(
            &s.owner,
            "PATCH",
            &format!("{pages}/house-style"),
            Some(json!({ "revision": 3, "slug": "glossary" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Reordering: each page once.
    let order = format!("{pages}/order");
    let (status, ordered) = s
        .call(
            &s.owner,
            "PUT",
            &order,
            Some(json!({ "slugs": ["glossary", "house-style"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{ordered}");
    assert_eq!(
        s.slugs(&s.owner, &project).await,
        ["glossary", "house-style"]
    );
    let (_, got) = s
        .call(&s.owner, "GET", &format!("{pages}/house-style"), None)
        .await;
    assert_eq!(got["revision"], 3, "reordering keeps revisions");
    for wrong in [
        json!(["glossary"]),
        json!(["glossary", "house-style", "extra"]),
        json!(["glossary", "glossary"]),
    ] {
        let (status, _) = s
            .call(&s.owner, "PUT", &order, Some(json!({ "slugs": wrong })))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{wrong}");
    }

    // A new page goes last.
    let third = s.page(&project, "runbook", "").await;
    assert_eq!(third["position"], 2);

    // Deleting.
    let (status, _) = s
        .call(&s.owner, "DELETE", &format!("{pages}/glossary"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        s.slugs(&s.owner, &project).await,
        ["house-style", "runbook"]
    );

    // Preview: sanitized HTML.
    let (status, preview) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/engine-projects/{project}/preview"),
            Some(json!({ "body": "# Hi\n\n<script>alert(1)</script>" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let html = preview["html"].as_str().unwrap();
    assert!(html.contains("<h1"), "{html}");
    assert!(!html.contains("<script>"), "{html}");

    // Audited, without the bodies.
    let details: Vec<(String, Value)> = sqlx::query_as(
        "SELECT action, details FROM audit_events \
          WHERE target_id = $1::uuid AND action LIKE 'engine_project.page%'",
    )
    .bind(&project)
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    for action in [
        "engine_project.page_created",
        "engine_project.page_updated",
        "engine_project.pages_reordered",
        "engine_project.page_deleted",
    ] {
        assert!(details.iter().any(|(a, _)| a == action), "{action}");
    }
    for (_, d) in &details {
        assert!(!d.to_string().contains("Use dashes"), "{d}");
    }
}

#[tokio::test]
async fn bodies_are_at_most_256_kb() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "big").await;
    let pages = format!("/api/v1/engine-projects/{project}/pages");
    let most = "a".repeat(256 * 1024);
    s.page(&project, "most", &most).await;
    let (status, body) = s
        .call(
            &s.owner,
            "POST",
            &pages,
            Some(json!({ "slug": "too-big", "title": "Too big", "body": format!("{most}b") })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, _) = s
        .call(
            &s.owner,
            "PATCH",
            &format!("{pages}/most"),
            Some(json!({ "revision": 1, "body": format!("{most}b") })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn an_archived_project_refuses_changes() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "shelved").await;
    let pages = format!("/api/v1/engine-projects/{project}/pages");
    s.page(&project, "notes", "kept").await;
    let (status, _) = s
        .call(
            &s.owner,
            "PATCH",
            &format!("/api/v1/engine-projects/{project}"),
            Some(json!({ "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Still readable.
    let (status, got) = s
        .call(&s.owner, "GET", &format!("{pages}/notes"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["body"], "kept");
    // Not changeable.
    for (method, uri, body) in [
        (
            "POST",
            pages.clone(),
            Some(json!({ "slug": "more", "title": "More" })),
        ),
        (
            "PATCH",
            format!("{pages}/notes"),
            Some(json!({ "revision": 1, "body": "changed" })),
        ),
        ("DELETE", format!("{pages}/notes"), None),
        (
            "PUT",
            format!("{pages}/order"),
            Some(json!({ "slugs": ["notes"] })),
        ),
    ] {
        let (status, problem) = s.call(&s.owner, method, &uri, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {uri}: {problem}");
    }
}

#[tokio::test]
async fn pages_go_with_their_project() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "goes").await;
    s.page(&project, "one", "1").await;
    s.page(&project, "two", "2").await;
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/engine-projects/{project}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM engine_project_pages WHERE project_id = $1::uuid")
            .bind(&project)
            .fetch_one(&s.pools.owner)
            .await
            .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the permission matrix
async fn permissions_and_organizations_are_checked() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "guarded").await;
    let pages = format!("/api/v1/engine-projects/{project}/pages");
    s.page(&project, "secret", "for org members").await;

    // Read-only (the built-in role, with engine_project:read): reads, can't
    // write.
    let email = user(&s.pools, Some(("read_only", s.org))).await;
    let reader = huxley_testkit::sign_in(&s.app, &email, PASSWORD).await;
    assert_eq!(s.slugs(&reader, &project).await, ["secret"]);
    let (status, got) = s
        .call(&reader, "GET", &format!("{pages}/secret"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["body"], "for org members");
    for (method, uri, body) in [
        (
            "POST",
            pages.clone(),
            Some(json!({ "slug": "mine", "title": "Mine" })),
        ),
        (
            "PATCH",
            format!("{pages}/secret"),
            Some(json!({ "revision": 1, "body": "changed" })),
        ),
        ("DELETE", format!("{pages}/secret"), None),
        (
            "PUT",
            format!("{pages}/order"),
            Some(json!({ "slugs": ["secret"] })),
        ),
    ] {
        let (status, _) = s.call(&reader, method, &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }

    // Managing: may write.
    let manager = s
        .sign_in_as(&["engine_project:read", "engine_project:manage"], s.org)
        .await;
    let (status, _) = s
        .call(
            &manager,
            "PATCH",
            &format!("{pages}/secret"),
            Some(json!({ "revision": 1, "body": "changed" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Nothing to read without engine_project:read.
    let none = s.sign_in_as(&["workflow:read"], s.org).await;
    let (status, _) = s.call(&none, "GET", &pages, None).await;
    assert!(
        [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND].contains(&status),
        "{status}"
    );

    // Another organization's people don't see it at all.
    let outsider = s
        .sign_in_as(&["engine_project:read", "engine_project:manage"], s.other)
        .await;
    let (status, _) = s.call(&outsider, "GET", &pages, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(&outsider, "GET", &format!("{pages}/secret"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(
            &outsider,
            "PATCH",
            &format!("{pages}/secret"),
            Some(json!({ "revision": 2, "body": "mine now" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Row-level security: scoped to the other organization, no rows.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::Orgs(vec![s.other]))
        .await
        .unwrap();
    let seen: i64 =
        sqlx::query_scalar("SELECT count(*) FROM engine_project_pages WHERE project_id = $1::uuid")
            .bind(&project)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(seen, 0);
    // Nor can it put a page in another organization's project.
    let wrote = sqlx::query(
        "INSERT INTO engine_project_pages (id, project_id, org_id, slug, title) \
         VALUES ($1, $2::uuid, $3, 'sneaky', 'Sneaky')",
    )
    .bind(Uuid::now_v7())
    .bind(&project)
    .bind(s.org)
    .execute(&mut *tx)
    .await;
    assert!(wrote.is_err());
    tx.rollback().await.unwrap();
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::Orgs(vec![s.org]))
        .await
        .unwrap();
    let seen: i64 =
        sqlx::query_scalar("SELECT count(*) FROM engine_project_pages WHERE project_id = $1::uuid")
            .bind(&project)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(seen, 1);
    tx.rollback().await.unwrap();
}
