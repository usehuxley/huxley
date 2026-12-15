//! Links (sc-113) over HTTP, against a real PostgreSQL: adding, changing
//! and deleting them, narrowing them to teams, and who may do what where.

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

const PASSWORD: &str = "links passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    org: Uuid,
    other: Uuid,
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
    let (a, b) = (unique("Lnk"), unique("Lnk"));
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
    Some(Setup {
        pools,
        app,
        org,
        other,
    })
}

/// A new user: the root owner, or holding `role` (a role key) at an org.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> String {
    let email = format!("{}@example.com", unique("lnk").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Link User", PASSWORD)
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
    let key = format!("lnk_{}", &Uuid::now_v7().simple().to_string()[20..]);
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
    /// A user holding these permissions at `org`: their cookie and id.
    async fn person(&self, permissions: &[&str], org: Uuid) -> (String, Uuid) {
        let key = role(&self.pools, permissions).await;
        let email = user(&self.pools, Some((&key, org))).await;
        let id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
            .bind(&email)
            .fetch_one(&self.pools.owner)
            .await
            .unwrap();
        (
            huxley_testkit::sign_in(&self.app, &email, PASSWORD).await,
            id,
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
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn names(&self, cookie: &str) -> Vec<String> {
        let (status, all) = self.call(cookie, "GET", "/api/v1/links", None).await;
        assert_eq!(status, StatusCode::OK, "{all}");
        all.as_array()
            .unwrap()
            .iter()
            .map(|l| l["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

async fn team_with(pools: &TestPools, member: Uuid) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let team = huxley_authz::teams::create(&mut tx, &ctx, &unique("Lnk team"), "")
        .await
        .unwrap();
    huxley_authz::teams::add_member(&mut tx, &ctx, team.id, member, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    team.id
}

const LOGO: &str = "data:image/png;base64,iVBORw0KGgo=";

#[tokio::test]
async fn links_are_managed_and_narrowed_to_teams() {
    let Some(s) = setup().await else { return };
    let (manager, _) = s
        .person(&["org:read", "link:read", "link:manage"], s.org)
        .await;
    let (reader, reader_id) = s.person(&["org:read", "link:read"], s.org).await;
    let (outsider, _) = s.person(&["org:read", "link:read"], s.other).await;
    let (nobody, _) = s.person(&["org:read"], s.org).await;
    let other_team = team_with(&s.pools, s.person(&["org:read"], s.org).await.1).await;
    let readers_team = team_with(&s.pools, reader_id).await;

    // Readers can't add links; checks on the input.
    let link = |name: &str, teams: &[Uuid]| {
        json!({ "orgId": s.org, "link": { "name": name, "url": "https://example.com/x",
                "category": "Tools", "logo": LOGO, "audienceTeams": teams } })
    };
    let (status, _) = s
        .call(&reader, "POST", "/api/v1/links", Some(link("No", &[])))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (bad, field) in [
        (json!({ "name": "X", "url": "javascript:alert(1)" }), "/url"),
        (
            json!({ "name": " ", "url": "https://example.com" }),
            "/name",
        ),
        (
            json!({ "name": "X", "url": "https://example.com", "logo": "https://evil.example/x.png" }),
            "/logo",
        ),
        (
            json!({ "name": "X", "url": "https://example.com", "audienceTeams": [Uuid::now_v7()] }),
            "/audienceTeams",
        ),
    ] {
        let (status, err) = s
            .call(
                &manager,
                "POST",
                "/api/v1/links",
                Some(json!({ "orgId": s.org, "link": bad })),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{err}");
        assert!(err.to_string().contains(field), "{err}");
    }

    // Everyone's, the reader's team's, and another team's.
    let (status, all) = s
        .call(
            &manager,
            "POST",
            "/api/v1/links",
            Some(link("Everyone", &[])),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{all}");
    assert_eq!(all["logo"], LOGO);
    let (_, mine) = s
        .call(
            &manager,
            "POST",
            "/api/v1/links",
            Some(link("Ours", &[readers_team])),
        )
        .await;
    let (_, theirs) = s
        .call(
            &manager,
            "POST",
            "/api/v1/links",
            Some(link("Theirs", &[other_team])),
        )
        .await;

    // The reader sees what's meant for them; the manager sees all.
    assert_eq!(s.names(&reader).await, ["Everyone", "Ours"]);
    assert_eq!(s.names(&manager).await, ["Everyone", "Ours", "Theirs"]);
    let uri = format!("/api/v1/links/{}", theirs["id"].as_str().unwrap());
    let (status, _) = s.call(&reader, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Another organization's people don't see them, and nor does someone
    // without link:read.
    assert_eq!(s.names(&outsider).await.len(), 0);
    let (status, _) = s.call(&nobody, "GET", "/api/v1/links", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Changing: readers can't; a stale version conflicts.
    let uri = format!("/api/v1/links/{}", mine["id"].as_str().unwrap());
    let change = json!({ "name": "Ours, renamed", "url": "https://example.com/y",
                         "audienceTeams": [], "version": mine["version"] });
    let (status, _) = s.call(&reader, "PUT", &uri, Some(change.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, changed) = s.call(&manager, "PUT", &uri, Some(change.clone())).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["category"], Value::Null);
    let (status, _) = s.call(&manager, "PUT", &uri, Some(change)).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Deleting.
    let (status, _) = s.call(&reader, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s.call(&manager, "DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(s.names(&reader).await, ["Everyone"]);
}

#[tokio::test]
async fn only_link_managers_list_the_teams() {
    let Some(s) = setup().await else { return };
    let (manager, _) = s
        .person(&["org:read", "link:read", "link:manage"], s.org)
        .await;
    let (reader, reader_id) = s.person(&["org:read", "link:read"], s.org).await;
    let readers_team = team_with(&s.pools, reader_id).await;
    let (status, teams) = s.call(&manager, "GET", "/api/v1/link-teams", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        teams
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == json!(readers_team))
    );
    let (status, _) = s.call(&reader, "GET", "/api/v1/link-teams", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
