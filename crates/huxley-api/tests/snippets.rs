//! Snippets over HTTP, against a real PostgreSQL.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::{AuthConfig, AuthService};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "snippet api passphrase";

fn crypto(pools: &TestPools) -> Crypto {
    Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring())
}

struct Setup {
    pools: TestPools,
    app: axum::Router,
    org: Uuid,
    owner: String,
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
    let auth = AuthService::new(pools.app.clone(), AuthConfig::default(), crypto(&pools));
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState::new(pools.app.clone(), auth, crypto(&pools), config);
    let app = router(state);
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("Pk"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let owner = login(&app, &user(&pools, true).await).await;
    Some(Setup {
        pools,
        app,
        org,
        owner,
    })
}

async fn user(pools: &TestPools, owner: bool) -> String {
    user_with_id(pools, owner).await.1
}

async fn user_with_id(pools: &TestPools, owner: bool) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("pk").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Pack User", PASSWORD)
        .await
        .unwrap();
    if owner {
        huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    (u.id, email)
}

async fn login(app: &axum::Router, email: &str) -> String {
    let req = Request::post("/api/v1/auth/login")
        .header("x-requested-with", "huxley")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "email": email, "password": PASSWORD }).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cookie = res.headers()["set-cookie"].to_str().unwrap();
    cookie.split(';').next().unwrap().to_owned()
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

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn snippets_are_versioned_filed_and_checked() {
    let Some(s) = setup().await else { return };
    let new = |key: &str, format: &str, content: &str| {
        json!({ "orgId": s.org, "snippet": {
            "key": key, "name": "Welcome email", "format": format, "content": content
        } })
    };
    let (status, made) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/snippets",
            Some(new("welcome", "html", "<p>Hi {{ inputs.name }}</p>")),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    // A new snippet is a draft: nothing is published yet.
    assert!(made["currentVersion"].is_null());
    assert_eq!(made["draftChanged"], true);
    let id = made["id"].as_str().unwrap().to_owned();
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/snippets",
            Some(new("welcome", "text", "again")),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // JSON must parse (unless it's a template).
    let (status, bad) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/snippets",
            Some(new("broken", "json", "{nope")),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/snippets",
            Some(new("payload", "json", r#"{"n": {{ n }}}"#)),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    // Drafts and versions: publishing makes the draft the next version; a
    // stale draft is refused; a draft that is the published version isn't
    // published again.
    let draft = format!("/api/v1/snippets/{id}/draft");
    let publish = format!("/api/v1/snippets/{id}/publish");
    let (status, first) = s.call(&s.owner, "POST", &publish, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(
        (&first["currentVersion"], &first["draftChanged"]),
        (&json!(1), &json!(false))
    );
    let (status, saved) = s
        .call(
            &s.owner,
            "PUT",
            &draft,
            Some(json!({ "content": "<p>Hello {{ inputs.name }}</p>", "revision": first["revision"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        (
            &saved["currentVersion"],
            &saved["draftChanged"],
            &saved["content"]
        ),
        (
            &json!(1),
            &json!(true),
            &json!("<p>Hi {{ inputs.name }}</p>")
        )
    );
    let (status, stale) = s
        .call(
            &s.owner,
            "PUT",
            &draft,
            Some(json!({ "content": "<p>Stale</p>", "revision": first["revision"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        stale["type"]
            .as_str()
            .unwrap()
            .ends_with("/revision-conflict"),
        "{stale}"
    );
    let (status, published) = s
        .call(
            &s.owner,
            "POST",
            &publish,
            Some(json!({ "notes": "Warmer" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["currentVersion"], 2);
    assert_eq!(published["content"], "<p>Hello {{ inputs.name }}</p>");
    let (status, _) = s.call(&s.owner, "POST", &publish, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let uri = format!("/api/v1/snippets/{id}/versions");
    let (_, versions) = s.call(&s.owner, "GET", &uri, None).await;
    assert_eq!(versions[0]["version"], 2);
    assert_eq!(versions[0]["notes"], "Warmer");
    assert_eq!(versions.as_array().unwrap().len(), 2);
    let (_, first) = s.call(&s.owner, "GET", &format!("{uri}/1"), None).await;
    assert_eq!(first["content"], "<p>Hi {{ inputs.name }}</p>");

    // Details change without a version; a format must suit the content.
    let detail = format!("/api/v1/snippets/{id}");
    let (status, renamed) = s
        .call(
            &s.owner,
            "PATCH",
            &detail,
            Some(json!({ "name": "Welcome", "description": "Sent on day one", "format": "markdown" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(
        (
            &renamed["name"],
            &renamed["format"],
            &renamed["currentVersion"]
        ),
        (&json!("Welcome"), &json!("markdown"), &json!(2))
    );
    let (_, note) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/snippets",
            Some(new("note", "text", "plain words")),
        )
        .await;
    let (status, _) = s
        .call(
            &s.owner,
            "PATCH",
            &format!("/api/v1/snippets/{}", note["id"].as_str().unwrap()),
            Some(json!({ "name": "Note", "format": "json" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Folders of their own kind.
    let (status, folder) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/folders",
            Some(json!({ "kind": "snippet", "orgId": s.org, "folder": { "name": "Emails" } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{folder}");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/folders/move",
            Some(json!({ "kind": "snippet", "itemIds": [id], "folderId": folder["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, folders) = s
        .call(&s.owner, "GET", "/api/v1/folders?kind=snippet", None)
        .await;
    let emails = folders
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == folder["id"])
        .unwrap();
    assert_eq!(emails["items"], 1);

    // Archived snippets can't change until restored.
    let (status, archived) = s
        .call(&s.owner, "POST", &format!("{detail}/archive"), None)
        .await;
    assert_eq!(
        (status, &archived["archived"]),
        (StatusCode::OK, &json!(true))
    );
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &draft,
            Some(json!({ "content": "x", "revision": published["revision"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = s
        .call(&s.owner, "POST", &format!("{detail}/restore"), None)
        .await;
    assert_eq!(status, StatusCode::OK);

    // Someone without snippet:read sees none of it.
    let stranger = login(&s.app, &user(&s.pools, false).await).await;
    let (status, list) = s.call(&stranger, "GET", "/api/v1/snippets", None).await;
    assert_eq!((status, list), (StatusCode::OK, json!([])));
    let (status, _) = s.call(&stranger, "GET", &detail, None).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    let (status, _) = s
        .call(
            &stranger,
            "POST",
            "/api/v1/snippets",
            Some(new("theirs", "text", "x")),
        )
        .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn engine_items_take_shared_tags() {
    let Some(s) = setup().await else { return };
    let (status, made) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/snippets",
            Some(json!({ "orgId": s.org, "snippet": {
                "key": "tagged", "name": "Tagged", "format": "text", "content": "hi"
            } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = made["id"].as_str().unwrap().to_owned();
    let (status, tag) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/tags",
            Some(json!({ "name": unique("Onboarding"), "color": "info" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{tag}");
    let tag_id = tag["id"].as_str().unwrap().to_owned();
    let mine = |list: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .filter(|t| t["itemId"] == json!(id))
            .map(|t| t["tagId"].clone())
            .collect::<Vec<_>>()
    };

    // Tagged in bulk (twice: no change), and listed for the kind.
    let body = json!({ "kind": "snippet", "itemIds": [id], "tagId": tag_id });
    for _ in 0..2 {
        let (status, err) = s
            .call(&s.owner, "POST", "/api/v1/folders/tags", Some(body.clone()))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{err}");
    }
    let (_, list) = s
        .call(&s.owner, "GET", "/api/v1/folders/tags?kind=snippet", None)
        .await;
    assert_eq!(mine(&list), vec![json!(tag_id)]);
    let (_, list) = s
        .call(&s.owner, "GET", "/api/v1/folders/tags?kind=script", None)
        .await;
    assert_eq!(mine(&list), Vec::<Value>::new());
    // The record's own tags endpoint sees it too.
    let (status, on) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/entities/snippet/{id}/tags"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(on[0]["id"], json!(tag_id));

    // Someone without snippet access neither sees nor changes them.
    let stranger = login(&s.app, &user(&s.pools, false).await).await;
    let (_, list) = s
        .call(&stranger, "GET", "/api/v1/folders/tags?kind=snippet", None)
        .await;
    assert_eq!(mine(&list), Vec::<Value>::new());
    let (status, _) = s
        .call(
            &stranger,
            "POST",
            "/api/v1/folders/tags",
            Some(body.clone()),
        )
        .await;
    assert!(
        matches!(status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "{status}"
    );

    // An unknown tag is not found; taking the tag off leaves none.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/folders/tags",
            Some(json!({ "kind": "snippet", "itemIds": [id], "tagId": Uuid::now_v7() })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/folders/tags",
            Some(json!({ "kind": "snippet", "itemIds": [id], "tagId": tag_id, "remove": true })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, list) = s
        .call(&s.owner, "GET", "/api/v1/folders/tags?kind=snippet", None)
        .await;
    assert_eq!(mine(&list), Vec::<Value>::new());

    // By name, as files carry them: exactly these, new ones made.
    let fresh = unique("Brand new");
    let by_name = format!("/api/v1/folders/tags/snippet/{id}");
    let (status, err) = s
        .call(
            &s.owner,
            "PUT",
            &by_name,
            Some(json!({ "names": [tag["name"], fresh, fresh.to_uppercase()] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{err}");
    let (_, on) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/entities/snippet/{id}/tags"),
            None,
        )
        .await;
    let mut names: Vec<&str> = on
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    let mut expected = vec![tag["name"].as_str().unwrap(), fresh.as_str()];
    expected.sort_unstable();
    assert_eq!(names, expected);
    let (status, _) = s
        .call(&s.owner, "PUT", &by_name, Some(json!({ "names": [] })))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, on) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/entities/snippet/{id}/tags"),
            None,
        )
        .await;
    assert_eq!(on, json!([]));
    let (status, _) = s
        .call(&stranger, "PUT", &by_name, Some(json!({ "names": [] })))
        .await;
    assert!(
        matches!(status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "{status}"
    );

    // Custom fields stay off engine items.
    let (status, _) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/entities/snippet/{id}/fields"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
