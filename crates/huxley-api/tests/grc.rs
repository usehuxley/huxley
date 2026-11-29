//! Governance, risk and compliance (ADR-096): frameworks installed and
//! imported, and the control set mapped across them.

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

const PASSWORD: &str = "compliance api passphrase";

struct Setup {
    app: axum::Router,
    pools: TestPools,
    provider: Uuid,
    owner: String,
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), AuthConfig::default(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let app = router(AppState::new(pools.app.clone(), auth, crypto(), config));
    let root = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_modules::set_enabled(&mut tx, &ctx, "grc", true, false)
        .await
        .unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Provider,
        &unique("Comply MSP"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    let owner = login(&app, &user(&pools, None).await).await;
    Some(Setup {
        app,
        pools,
        provider,
        owner,
    })
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> String {
    let email = format!("{}@example.com", unique("grc").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Grc User", PASSWORD)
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
    async fn send(&self, req: Request<Body>) -> (StatusCode, Value) {
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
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
        self.send(req).await
    }

    async fn ok(&self, method: &str, uri: &str, body: Option<Value>, want: StatusCode) -> Value {
        let (status, v) = self.call(&self.owner, method, uri, body).await;
        assert_eq!(status, want, "{method} {uri}: {v}");
        v
    }

    /// Imports a file, with form fields, as the owner.
    async fn import(
        &self,
        name: &str,
        data: &[u8],
        fields: &[(&str, &str)],
    ) -> (StatusCode, Value) {
        let boundary = "huxleyboundary";
        let mut body = Vec::new();
        for (k, v) in fields {
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n"
                )
                .as_bytes(),
            );
        }
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let req = Request::post("/api/v1/grc/frameworks/import")
            .header("x-requested-with", "huxley")
            .header("cookie", &self.owner)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap();
        self.send(req).await
    }
}

fn find<'a>(list: &'a Value, key: &str, value: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|v| v[key] == value)
        .unwrap_or_else(|| panic!("no {key} = {value} in {list}"))
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one walk through the catalog
async fn built_in_frameworks_install_once_and_controls_map_across_them() {
    let Some(s) = setup().await else { return };

    let builtins = s
        .ok(
            "GET",
            "/api/v1/grc/frameworks/builtin",
            None,
            StatusCode::OK,
        )
        .await;
    assert!(builtins.as_array().unwrap().len() >= 4);

    for key in ["nist-csf", "hipaa-security"] {
        let first = s
            .ok(
                "POST",
                &format!("/api/v1/grc/frameworks/builtin/{key}"),
                None,
                StatusCode::OK,
            )
            .await;
        // Installing again changes nothing (other tests may have got there first).
        let again = s
            .ok(
                "POST",
                &format!("/api/v1/grc/frameworks/builtin/{key}"),
                None,
                StatusCode::OK,
            )
            .await;
        assert_eq!(again["created"], false);
        assert_eq!(first["versionId"], again["versionId"]);
    }
    let builtins = s
        .ok(
            "GET",
            "/api/v1/grc/frameworks/builtin",
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(find(&builtins, "key", "nist-csf")["installed"], true);

    let all = s
        .ok("GET", "/api/v1/grc/frameworks", None, StatusCode::OK)
        .await;
    let csf = find(&all, "key", "nist-csf");
    let csf_version = csf["versions"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(csf["versions"][0]["assessableCount"], 106);
    let hipaa = find(&all, "key", "hipaa-security");
    let hipaa_version = hipaa["versions"][0]["id"].as_str().unwrap().to_owned();

    // The requirement tree, in order; a search narrows it.
    let reqs = s
        .ok(
            "GET",
            &format!("/api/v1/grc/framework-versions/{csf_version}/requirements"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(reqs[0]["ref"], "GV");
    assert_eq!(reqs[0]["assessable"], false);
    let found = s
        .ok(
            "GET",
            &format!("/api/v1/grc/framework-versions/{csf_version}/requirements?q=PR.AA-03"),
            None,
            StatusCode::OK,
        )
        .await;
    let pr_aa_03 = found[0]["id"].as_str().unwrap().to_owned();
    let hits = s
        .ok(
            "GET",
            &format!("/api/v1/grc/requirements?q=164.312(d)&versionId={hipaa_version}"),
            None,
            StatusCode::OK,
        )
        .await;
    let hipaa_auth = hits[0]["id"].as_str().unwrap().to_owned();

    // One control, mapped to both frameworks.
    let reference = unique("IAM").replace(' ', "-");
    let control = s
        .ok(
            "POST",
            "/api/v1/grc/controls",
            Some(json!({ "ref": reference, "name": "MFA for all users", "category": "Identity" })),
            StatusCode::CREATED,
        )
        .await;
    let id = control["id"].as_str().unwrap().to_owned();
    let mapped = s
        .ok(
            "POST",
            &format!("/api/v1/grc/controls/{id}/mappings"),
            Some(json!({ "requirementIds": [pr_aa_03, hipaa_auth] })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(mapped["mappings"].as_array().unwrap().len(), 2);
    assert_eq!(mapped["frameworks"].as_array().unwrap().len(), 2);

    // Headings can't be mapped.
    let gv = reqs[0]["id"].as_str().unwrap();
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/controls/{id}/mappings"),
            Some(json!({ "requirementIds": [gv] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The requirement shows the control; unmapping removes it.
    let detail = s
        .ok(
            "GET",
            &format!("/api/v1/grc/requirements/{pr_aa_03}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert!(
        detail["controls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == id.as_str())
    );
    s.ok(
        "DELETE",
        &format!("/api/v1/grc/controls/{id}/mappings/{hipaa_auth}"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;

    // Changes need the version read.
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/controls/{id}"),
            Some(json!({ "ref": reference, "name": "MFA", "version": 99 })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let updated = s
        .ok(
            "PUT",
            &format!("/api/v1/grc/controls/{id}"),
            Some(json!({ "ref": reference, "name": "MFA everywhere", "version": control["version"] })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(updated["name"], "MFA everywhere");

    s.ok(
        "DELETE",
        &format!("/api/v1/grc/controls/{id}"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE target_id = $1 AND action LIKE 'grc_control.%'",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert!(
        audit >= 4,
        "created, mapped, unmapped, updated, deleted: {audit}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one framework through two versions
async fn imports_csv_and_oscal_and_new_versions_carry_mappings() {
    let Some(s) = setup().await else { return };
    let key = unique("house").to_lowercase().replace(' ', "-");
    let csv = "ref,title,statement,parent,assessable\n\
               A,Access,,,no\n\
               A.1,MFA,\"Use MFA, everywhere.\",A,\n\
               A.2,Reviews,Review access quarterly.,A,\n";

    // A CSV needs its identity.
    let (status, _) = s.import("h.csv", csv.as_bytes(), &[]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, v1) = s
        .import(
            "h.csv",
            csv.as_bytes(),
            &[("key", &key), ("name", "House rules"), ("version", "1")],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{v1}");
    let framework = v1["frameworkId"].as_str().unwrap().to_owned();
    let version1 = v1["versionId"].as_str().unwrap().to_owned();
    let reqs = s
        .ok(
            "GET",
            &format!("/api/v1/grc/framework-versions/{version1}/requirements"),
            None,
            StatusCode::OK,
        )
        .await;
    let a1 = find(&reqs, "ref", "A.1")["id"].as_str().unwrap().to_owned();
    assert_eq!(
        find(&reqs, "ref", "A.1")["statement"],
        "Use MFA, everywhere."
    );

    // The same version with other text is refused.
    let (status, _) = s
        .import(
            "h.csv",
            b"ref,title\nZ,Other\n",
            &[("key", &key), ("name", "House rules"), ("version", "1")],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let control = s
        .ok(
            "POST",
            "/api/v1/grc/controls",
            Some(json!({ "ref": unique("HR").replace(' ', "-"), "name": "MFA" })),
            StatusCode::CREATED,
        )
        .await;
    let id = control["id"].as_str().unwrap();
    s.ok(
        "POST",
        &format!("/api/v1/grc/controls/{id}/mappings"),
        Some(json!({ "requirementIds": [a1] })),
        StatusCode::OK,
    )
    .await;

    // Version 2 as OSCAL: A.1 is still there, so the mapping carries over.
    let oscal = json!({ "catalog": {
        "uuid": "00000000-0000-4000-8000-000000000001",
        "metadata": { "title": "House rules", "version": "2" },
        "groups": [{ "id": "A", "title": "Access", "props": [{ "name": "label", "value": "A" }],
            "controls": [{ "id": "a1", "title": "MFA", "props": [{ "name": "label", "value": "A.1" }],
                "parts": [{ "id": "a1_smt", "name": "statement", "prose": "Use MFA." }] }] }]
    }});
    let (status, v2) = s
        .import("h.json", oscal.to_string().as_bytes(), &[("key", &key)])
        .await;
    assert_eq!(status, StatusCode::OK, "{v2}");
    assert_eq!(v2["frameworkId"], framework.as_str());
    assert_eq!(v2["carriedMappings"], 1);
    let info = s
        .ok(
            "GET",
            &format!("/api/v1/grc/frameworks/{framework}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(info["versions"][0]["version"], "2");
    assert_eq!(info["versions"][0]["current"], true);
    assert_eq!(info["versions"][0]["mappedCount"], 1);

    // Back to version 1 as current, then remove the framework.
    s.ok(
        "POST",
        &format!("/api/v1/grc/framework-versions/{version1}/current"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    let info = s
        .ok(
            "GET",
            &format!("/api/v1/grc/frameworks/{framework}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(info["versions"][0]["version"], "1");
    s.ok(
        "DELETE",
        &format!("/api/v1/grc/frameworks/{framework}"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    let detail = s
        .ok(
            "GET",
            &format!("/api/v1/grc/controls/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(detail["mappings"], json!([]));
}

#[tokio::test]
async fn reading_needs_grc_read_and_changing_needs_grc_manage() {
    let Some(s) = setup().await else { return };
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await,
    )
    .await;
    let (status, _) = s.call(&tech, "GET", "/api/v1/grc/frameworks", None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &tech,
            "POST",
            "/api/v1/grc/controls",
            Some(json!({ "ref": "X-1", "name": "Nope" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &tech,
            "POST",
            "/api/v1/grc/frameworks/builtin/nist-csf",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Someone with no role anywhere can't read either.
    let nobody = {
        let email = format!("{}@example.com", unique("nobody").replace(' ', "."));
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        huxley_auth::create_user(&mut tx, &ctx, &email, "Nobody", PASSWORD)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        login(&s.app, &email).await
    };
    let (status, _) = s.call(&nobody, "GET", "/api/v1/grc/controls", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/grc/frameworks/builtin/no-such-framework",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
