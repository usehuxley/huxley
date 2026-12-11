//! Engine projects over HTTP, against a real PostgreSQL: making and
//! changing them, membership, and who may do what where.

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

const PASSWORD: &str = "engine project api passphrase";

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
    let (a, b) = (unique("Ep"), unique("Ep"));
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
    let email = format!("{}@example.com", unique("ep").replace(' ', "."));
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
    let key = format!("ep_{}", &Uuid::now_v7().simple().to_string()[20..]);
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

    async fn snippet(&self, org: Uuid, key: &str) -> String {
        let (status, made) = self
            .call(
                &self.owner,
                "POST",
                "/api/v1/snippets",
                Some(json!({ "orgId": org, "snippet": {
                    "key": key, "name": format!("Snippet {key}"), "format": "text", "content": "hi"
                } })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().unwrap().to_owned()
    }

    async fn set(
        &self,
        cookie: &str,
        kind: &str,
        ids: &[&str],
        project: Option<&str>,
    ) -> (StatusCode, Value) {
        self.call(
            cookie,
            "POST",
            "/api/v1/engine-projects/items",
            Some(json!({ "kind": kind, "itemIds": ids, "projectId": project })),
        )
        .await
    }

    async fn snippet_project(&self, id: &str) -> Value {
        let (status, all) = self
            .call(&self.owner, "GET", "/api/v1/snippets", None)
            .await;
        assert_eq!(status, StatusCode::OK, "{all}");
        all.as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .map(|s| s["projectId"].clone())
            .expect("the snippet is listed")
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn projects_are_made_changed_archived_and_deleted() {
    let Some(s) = setup().await else { return };
    let uri = "/api/v1/engine-projects";

    // Making: keys are checked and unique per organization.
    let id = s.project(s.org, "onboarding").await;
    for bad in ["Onboarding", "2fast", "", "under_score"] {
        let (status, _) = s
            .call(
                &s.owner,
                "POST",
                uri,
                Some(json!({ "orgId": s.org, "key": bad, "name": "X" })),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}");
    }
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            uri,
            Some(json!({ "orgId": s.org, "key": "onboarding", "name": "Again" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            uri,
            Some(json!({ "orgId": s.org, "key": "x", "name": "  " })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // The same key in another organization is fine.
    s.project(s.other, "onboarding").await;

    // Changing.
    let one = format!("{uri}/{id}");
    let (status, changed) = s
        .call(
            &s.owner,
            "PATCH",
            &one,
            Some(json!({ "name": "New starters", "description": "Accounts, laptops" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["name"], "New starters");
    assert_eq!(changed["description"], "Accounts, laptops");
    assert_eq!(changed["key"], "onboarding");

    // Items join beside their folder, and show it in their list.
    let a = s.snippet(s.org, "welcome").await;
    let b = s.snippet(s.org, "farewell").await;
    let (status, body) = s.set(&s.owner, "snippet", &[&a, &b], Some(&id)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(s.snippet_project(&a).await, json!(id));
    let (status, detail) = s.call(&s.owner, "GET", &one, None).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["counts"]["snippets"], 2);
    assert_eq!(detail["counts"]["workflows"], 0);
    let (_, items) = s.call(&s.owner, "GET", &format!("{one}/items"), None).await;
    let names: Vec<_> = items["snippets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["key"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["farewell", "welcome"]);
    assert_eq!(items["workflows"], json!([]));

    // Taking one out.
    let (status, _) = s.set(&s.owner, "snippet", &[&b], None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(s.snippet_project(&b).await, Value::Null);

    // Archived projects leave lists unless asked for, keep their items, and
    // take no more.
    let (status, _) = s
        .call(&s.owner, "PATCH", &one, Some(json!({ "archived": true })))
        .await;
    assert_eq!(status, StatusCode::OK);
    let listed = |all: &Value| {
        all.as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == id.as_str())
    };
    let (_, all) = s
        .call(&s.owner, "GET", &format!("{uri}?orgId={}", s.org), None)
        .await;
    assert!(!listed(&all), "{all}");
    let (_, all) = s
        .call(
            &s.owner,
            "GET",
            &format!("{uri}?orgId={}&archived=true", s.org),
            None,
        )
        .await;
    assert!(listed(&all), "{all}");
    assert_eq!(s.snippet_project(&a).await, json!(id));
    let (status, _) = s.set(&s.owner, "snippet", &[&b], Some(&id)).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Deleting one leaves its items, in no project.
    let (status, _) = s.call(&s.owner, "DELETE", &one, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(s.snippet_project(&a).await, Value::Null);
    let (status, _) = s.call(&s.owner, "GET", &one, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // So does deleting it in the database (the foreign key nulls only
    // project_id, not org_id).
    let id = s.project(s.org, "direct").await;
    s.set(&s.owner, "snippet", &[&a], Some(&id)).await;
    sqlx::query("DELETE FROM engine_projects WHERE id = $1::uuid")
        .bind(&id)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    assert_eq!(s.snippet_project(&a).await, Value::Null);

    // Audit records.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE org_id = $1 \
            AND (action LIKE 'engine_project.%' OR action = 'snippet.project_changed')",
    )
    .bind(s.org)
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    for action in [
        "engine_project.created",
        "engine_project.updated",
        "engine_project.archived",
        "engine_project.deleted",
        "snippet.project_changed",
    ] {
        assert!(actions.iter().any(|a| a == action), "{action}: {actions:?}");
    }
}

#[tokio::test]
async fn membership_stays_in_the_organization_and_out_of_built_ins() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "tickets").await;

    // Another organization's item can't join.
    let theirs = s.snippet(s.other, "theirs").await;
    let (status, body) = s.set(&s.owner, "snippet", &[&theirs], Some(&project)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // All or none.
    let ours = s.snippet(s.org, "ours").await;
    let (status, _) = s
        .set(&s.owner, "snippet", &[&ours, &theirs], Some(&project))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(s.snippet_project(&ours).await, Value::Null);
    // Nor can the database be talked into it.
    let crossed = sqlx::query("UPDATE snippets SET project_id = $1::uuid WHERE id = $2::uuid")
        .bind(&project)
        .bind(&theirs)
        .execute(&s.pools.owner)
        .await;
    assert!(crossed.is_err(), "the composite foreign key refuses it");

    // Built-in items can't join.
    let built_in = s.snippet(s.org, "built-in").await;
    sqlx::query("UPDATE snippets SET system = true WHERE id = $1::uuid")
        .bind(&built_in)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let (status, body) = s
        .set(&s.owner, "snippet", &[&built_in], Some(&project))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // Joining leaves the folder alone; workflows carry projectId too.
    let (status, folder) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/folders",
            Some(json!({ "kind": "snippet", "orgId": s.org, "folder": { "name": "Mail" } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{folder}");
    s.call(
        &s.owner,
        "POST",
        "/api/v1/folders/move",
        Some(json!({ "kind": "snippet", "itemIds": [ours], "folderId": folder["id"] })),
    )
    .await;
    let (status, _) = s.set(&s.owner, "snippet", &[&ours], Some(&project)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, all) = s.call(&s.owner, "GET", "/api/v1/snippets", None).await;
    let row = all
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == ours.as_str())
        .unwrap();
    assert_eq!(
        (&row["folderId"], &row["projectId"]),
        (&folder["id"], &json!(project))
    );

    let key = format!("ep-{}", &Uuid::now_v7().simple().to_string()[20..]);
    let (status, wf) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/workflows",
            Some(json!({ "orgId": s.org, "document": {
                "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
                "metadata": { "key": key, "name": "Greeter" },
                "spec": { "steps": [{ "id": "greet", "type": "transform", "output": "Hi" }] }
            } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{wf}");
    let wf = wf["id"].as_str().unwrap();
    let (status, _) = s.set(&s.owner, "workflow", &[wf], Some(&project)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, all) = s.call(&s.owner, "GET", "/api/v1/workflows", None).await;
    let row = all
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == wf)
        .unwrap();
    assert_eq!(row["projectId"], json!(project));
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the permission matrix
async fn permissions_and_organizations_are_checked() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "matrix").await;
    let item = s.snippet(s.org, "matrix").await;
    let one = format!("/api/v1/engine-projects/{project}");
    let new_project = json!({ "orgId": s.org, "key": "another", "name": "Another" });

    // Read-only (the built-in role, which now has engine_project:read): sees,
    // can't change.
    let email = user(&s.pools, Some(("read_only", s.org))).await;
    let reader = huxley_testkit::sign_in(&s.app, &email, PASSWORD).await;
    let (status, all) = s
        .call(&reader, "GET", "/api/v1/engine-projects", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        all.as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == project.as_str())
    );
    let (status, _) = s.call(&reader, "GET", &one, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &reader,
            "POST",
            "/api/v1/engine-projects",
            Some(new_project.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(&reader, "PATCH", &one, Some(json!({ "name": "Mine" })))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s.set(&reader, "snippet", &[&item], Some(&project)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Managing projects without changing snippets: can make projects, can't
    // put snippets in them; the items list leaves snippets out.
    let manager = s
        .sign_in_as(
            &["org:read", "engine_project:read", "engine_project:manage"],
            s.org,
        )
        .await;
    let (status, _) = s
        .call(
            &manager,
            "POST",
            "/api/v1/engine-projects",
            Some(new_project),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = s.set(&manager, "snippet", &[&item], Some(&project)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, items) = s.call(&manager, "GET", &format!("{one}/items"), None).await;
    assert!(items.get("snippets").is_none(), "{items}");

    // Changing snippets without managing projects: refused too.
    let writer = s
        .sign_in_as(
            &[
                "org:read",
                "engine_project:read",
                "snippet:read",
                "snippet:manage",
            ],
            s.org,
        )
        .await;
    let (status, _) = s.set(&writer, "snippet", &[&item], Some(&project)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Both: allowed, in and out.
    let both = s
        .sign_in_as(
            &[
                "org:read",
                "engine_project:read",
                "engine_project:manage",
                "snippet:read",
                "snippet:manage",
            ],
            s.org,
        )
        .await;
    let (status, body) = s.set(&both, "snippet", &[&item], Some(&project)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (_, items) = s.call(&both, "GET", &format!("{one}/items"), None).await;
    assert_eq!(items["snippets"].as_array().unwrap().len(), 1, "{items}");
    let (status, _) = s.set(&both, "snippet", &[&item], None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Someone in another organization (with every permission there) sees
    // none of this one's projects and can't put their items in them.
    let outsider = s
        .sign_in_as(
            &[
                "org:read",
                "engine_project:read",
                "engine_project:manage",
                "snippet:read",
                "snippet:manage",
            ],
            s.other,
        )
        .await;
    let (_, all) = s
        .call(&outsider, "GET", "/api/v1/engine-projects", None)
        .await;
    assert!(
        all.as_array()
            .unwrap()
            .iter()
            .all(|p| p["orgId"] == json!(s.other)),
        "{all}"
    );
    let (status, _) = s.call(&outsider, "GET", &one, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(&outsider, "GET", &format!("{one}/items"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(&outsider, "PATCH", &one, Some(json!({ "archived": true })))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let mine = {
        let (status, made) = s
            .call(
                &outsider,
                "POST",
                "/api/v1/snippets",
                Some(json!({ "orgId": s.other, "snippet": {
                    "key": "mine", "name": "Mine", "format": "text", "content": "x"
                } })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().unwrap().to_owned()
    };
    let (status, _) = s.set(&outsider, "snippet", &[&mine], Some(&project)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Nor take this organization's items out of their project.
    s.set(&s.owner, "snippet", &[&item], Some(&project)).await;
    let (status, _) = s.set(&outsider, "snippet", &[&item], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Nor make projects in it.
    let (status, _) = s
        .call(
            &outsider,
            "POST",
            "/api/v1/engine-projects",
            Some(json!({ "orgId": s.org, "key": "sneaky", "name": "Sneaky" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A new item of `kind` to POST: its list's address and the body.
fn new_item(kind: &str, org: Uuid, key: &str, project: Option<&str>) -> (&'static str, Value) {
    let (uri, mut body) = match kind {
        "workflow" => (
            "/api/v1/workflows",
            json!({ "orgId": org, "document": {
                "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
                "metadata": { "key": key, "name": "Greeter" },
                "spec": { "steps": [{ "id": "greet", "type": "transform", "output": "Hi" }] }
            } }),
        ),
        "form" => (
            "/api/v1/forms",
            json!({ "orgId": org, "form": {
                "key": key, "name": "Request", "schema": { "type": "object", "properties": {} }
            } }),
        ),
        "script" => (
            "/api/v1/scripts",
            json!({ "orgId": org, "script": {
                "key": key, "name": "Hello", "language": "pwsh", "source": "Write-Output hi"
            } }),
        ),
        "snippet" => (
            "/api/v1/snippets",
            json!({ "orgId": org, "snippet": {
                "key": key, "name": "Hello", "format": "text", "content": "hi"
            } }),
        ),
        "dataset" => (
            "/api/v1/datasets",
            json!({ "orgId": org, "dataset": {
                "key": key, "name": "Staff", "primaryKey": ["upn"],
                "columns": [{ "name": "upn", "type": "text" }]
            } }),
        ),
        _ => unreachable!(),
    };
    if let Some(p) = project {
        body["projectId"] = json!(p);
    }
    (uri, body)
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // each kind, each rule
async fn items_can_be_made_in_a_project() {
    let Some(s) = setup().await else { return };
    let project = s.project(s.org, "made-here").await;
    let theirs = s.project(s.other, "made-there").await;
    let shelved = s.project(s.org, "shelved").await;
    let (status, _) = s
        .call(
            &s.owner,
            "PATCH",
            &format!("/api/v1/engine-projects/{shelved}"),
            Some(json!({ "archived": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let kinds = [
        (
            "workflow",
            "workflows",
            &["workflow:read", "workflow:write"][..],
        ),
        ("form", "forms", &["form:submit", "form:manage"][..]),
        ("script", "scripts", &["script:read", "script:manage"][..]),
        (
            "snippet",
            "snippets",
            &["snippet:read", "snippet:manage"][..],
        ),
        (
            "dataset",
            "datasets",
            &["dataset:read", "dataset:manage"][..],
        ),
    ];
    for (kind, plural, perms) in kinds {
        let key = |n: &str| format!("{kind}-{n}");

        // Made in the project at once.
        let (uri, body) = new_item(kind, s.org, &key("joined"), Some(&project));
        let (status, made) = s.call(&s.owner, "POST", uri, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{kind}: {made}");
        assert_eq!(made["projectId"], json!(project), "{kind}");
        let (_, items) = s
            .call(
                &s.owner,
                "GET",
                &format!("/api/v1/engine-projects/{project}/items"),
                None,
            )
            .await;
        assert!(
            items[plural]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["id"] == made["id"]),
            "{kind}: {items}"
        );

        // Another organization's project, or an archived one: refused, and
        // nothing is made (the key stays free, below).
        for (refused, why) in [(&theirs, "another organization's"), (&shelved, "archived")] {
            let (uri, body) = new_item(kind, s.org, &key("refused"), Some(refused));
            let (status, problem) = s.call(&s.owner, "POST", uri, Some(body)).await;
            assert_eq!(status, StatusCode::CONFLICT, "{kind} in {why}: {problem}");
        }

        // Without engine_project:manage: refused; with it, made.
        let mut without = vec!["org:read", "engine_project:read"];
        without.extend_from_slice(perms);
        let writer = s.sign_in_as(&without, s.org).await;
        let (uri, body) = new_item(kind, s.org, &key("refused"), Some(&project));
        let (status, _) = s.call(&writer, "POST", uri, Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{kind}");
        let mut with = without.clone();
        with.push("engine_project:manage");
        let manager = s.sign_in_as(&with, s.org).await;
        let (uri, body) = new_item(kind, s.org, &key("managed"), Some(&project));
        let (status, made) = s.call(&manager, "POST", uri, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{kind}: {made}");
        assert_eq!(made["projectId"], json!(project), "{kind}");

        // The refused key was never taken.
        let (uri, body) = new_item(kind, s.org, &key("refused"), None);
        let (status, made) = s.call(&s.owner, "POST", uri, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{kind}: {made}");
        assert_eq!(made["projectId"], Value::Null, "{kind}");
    }

    // The list counts each project's items and gives its tags.
    let (status, all) = s
        .call(&s.owner, "GET", "/api/v1/engine-projects", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{all}");
    let row = all
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == project.as_str())
        .unwrap();
    assert_eq!(
        row["counts"],
        json!({ "workflows": 2, "forms": 2, "scripts": 2, "snippets": 2, "datasets": 2 })
    );
    assert_eq!(row["tagIds"], json!([]));
}
