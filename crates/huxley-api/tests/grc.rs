//! Governance, risk and compliance (ADR-096): frameworks installed and
//! imported, and the control set mapped across them.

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

const PASSWORD: &str = "compliance api passphrase";

struct Setup {
    app: axum::Router,
    pools: TestPools,
    provider: Uuid,
    client: Uuid,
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
    let client = huxley_orgs::create(
        &mut tx,
        &ctx,
        provider,
        huxley_orgs::OrgKind::Client,
        &unique("Clinic"),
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
        client,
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
    huxley_testkit::sign_in(app, email, PASSWORD).await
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

/// A small framework with a profile, two controls mapped into it, and a
/// program for the client on the profile.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one program from start to its SoA
async fn a_program_tracks_applicability_and_control_status() {
    let Some(s) = setup().await else { return };
    let key = unique("clinic-rules").to_lowercase().replace(' ', "-");
    let doc = json!({
        "format": "huxley.framework/v1", "key": key, "name": format!("Clinic rules {key}"), "version": "1",
        "profiles": [{ "key": "core", "name": "Core", "requirements": ["H-1", "H-2"] }],
        "requirements": [{ "ref": "H", "title": "Rules", "assessable": false, "children": [
            { "ref": "H-1", "statement": "Use MFA." },
            { "ref": "H-2", "statement": "Back up daily." },
            { "ref": "H-3", "statement": "Encrypt laptops." }
        ]}]
    });
    let (status, imported) = s.import("c.json", doc.to_string().as_bytes(), &[]).await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    let version = imported["versionId"].as_str().unwrap().to_owned();
    let framework = imported["frameworkId"].as_str().unwrap().to_owned();
    let info = s
        .ok(
            "GET",
            &format!("/api/v1/grc/frameworks/{framework}"),
            None,
            StatusCode::OK,
        )
        .await;
    let profile = info["versions"][0]["profiles"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reqs = s
        .ok(
            "GET",
            &format!("/api/v1/grc/framework-versions/{version}/requirements"),
            None,
            StatusCode::OK,
        )
        .await;
    let id_of = |r: &str| find(&reqs, "ref", r)["id"].as_str().unwrap().to_owned();
    let (h1, h2, h3) = (id_of("H-1"), id_of("H-2"), id_of("H-3"));

    let mut controls = Vec::new();
    for (name, maps) in [
        ("MFA", vec![h1.clone()]),
        ("Backups", vec![h1.clone(), h2.clone()]),
    ] {
        let c = s
            .ok(
                "POST",
                "/api/v1/grc/controls",
                Some(json!({ "ref": unique(name).replace(' ', "-"), "name": name })),
                StatusCode::CREATED,
            )
            .await;
        let id = c["id"].as_str().unwrap().to_owned();
        s.ok(
            "POST",
            &format!("/api/v1/grc/controls/{id}/mappings"),
            Some(json!({ "requirementIds": maps })),
            StatusCode::OK,
        )
        .await;
        controls.push(id);
    }
    let (c1, c2) = (controls[0].clone(), controls[1].clone());

    let program = s
        .ok(
            "POST",
            "/api/v1/grc/programs",
            Some(json!({
                "orgId": s.client, "name": "Clinic compliance",
                "frameworks": [{ "versionId": version, "profileId": profile }]
            })),
            StatusCode::CREATED,
        )
        .await;
    let p = program["id"].as_str().unwrap().to_owned();
    let posture = |v: &Value| v["frameworks"][0]["posture"].clone();
    assert_eq!(posture(&program)["applicable"], 2);
    assert_eq!(posture(&program)["notMet"], 2);
    assert_eq!(posture(&program)["notApplicable"], 1);

    let set = async |control: &str, status: &str, version: i64, want: StatusCode| {
        s.ok(
            "PUT",
            &format!("/api/v1/grc/programs/{p}/controls/{control}"),
            Some(json!({ "status": status, "responsibility": "shared", "version": version })),
            want,
        )
        .await
    };
    set(&c1, "implemented", 0, StatusCode::OK).await;
    let now = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(posture(&now)["partial"], 1, "{now}");
    let done = set(&c2, "implemented", 0, StatusCode::OK).await;
    assert_eq!(done["version"], 1);
    // The version read must match.
    set(&c2, "partial", 0, StatusCode::CONFLICT).await;
    let now = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(posture(&now)["met"], 2);
    assert_eq!(posture(&now)["score"], 100);

    // H-3 applies after all: nothing maps to it, so it's a gap.
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{p}/applicability"),
        Some(json!({ "requirementIds": [h3], "applicable": true })),
        StatusCode::OK,
    )
    .await;
    // Not applying needs a reason.
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/programs/{p}/applicability"),
            Some(json!({ "requirementIds": [h2], "applicable": false })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{p}/applicability"),
        Some(json!({ "requirementIds": [h2], "applicable": false, "justification": "No local data" })),
        StatusCode::OK,
    )
    .await;
    let rows = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}/requirements?versionId={version}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(find(&rows, "ref", "H-1")["status"], "met");
    assert_eq!(find(&rows, "ref", "H-2")["status"], "not_applicable");
    assert_eq!(find(&rows, "ref", "H-3")["status"], "gap");
    assert_eq!(find(&rows, "ref", "H")["status"], Value::Null);
    let gaps = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}/requirements?versionId={version}&status=gap"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(gaps.as_array().unwrap().len(), 1);

    // The matrix: both controls, shared; a third party needs a name.
    let matrix = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}/controls"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(matrix.as_array().unwrap().len(), 2);
    assert_eq!(find(&matrix, "controlId", &c1)["responsibility"], "shared");
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/programs/{p}/controls/{c1}"),
            Some(json!({ "status": "implemented", "responsibility": "third_party", "version": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The Statement of Applicability.
    let req = Request::get(format!(
        "/api/v1/grc/programs/{p}/statement-of-applicability?versionId={version}"
    ))
    .header("x-requested-with", "huxley")
    .header("cookie", &s.owner)
    .body(Body::empty())
    .unwrap();
    let response = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let csv = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(csv.starts_with("ref,title,applicable,justification,status,controls\n"));
    assert!(
        csv.contains("H-2,Back up daily.,no,No local data,not_applicable,"),
        "{csv}"
    );
    assert!(!csv.contains("\nH,"), "headings aren't in it: {csv}");

    // A framework in use can't be removed.
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/grc/frameworks/{framework}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'control.status_changed' AND subject_id = $1",
    )
    .bind(Uuid::parse_str(&p).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(events, 2);
}

#[tokio::test]
async fn programs_are_seen_where_grc_read_is_held() {
    let Some(s) = setup().await else { return };
    let program = s
        .ok(
            "POST",
            "/api/v1/grc/programs",
            Some(json!({ "orgId": s.client, "name": "Seen program" })),
            StatusCode::CREATED,
        )
        .await;
    let p = program["id"].as_str().unwrap();

    // A technician at the MSP sees and works its clients' programs.
    let tech = login(
        &s.app,
        &user(&s.pools, Some(("technician", s.provider))).await,
    )
    .await;
    let (status, _) = s
        .call(&tech, "GET", &format!("/api/v1/grc/programs/{p}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = s
        .call(
            &tech,
            "GET",
            &format!("/api/v1/grc/programs?orgId={}", s.client),
            None,
        )
        .await;
    assert!(listed.as_array().unwrap().iter().any(|x| x["id"] == p));
    let (status, _) = s
        .call(
            &tech,
            "PUT",
            &format!("/api/v1/grc/programs/{p}"),
            Some(json!({ "name": "Renamed", "status": "active", "version": program["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Read-only users can see but not change.
    let reader = login(&s.app, &user(&s.pools, Some(("read_only", s.client))).await).await;
    let (status, _) = s
        .call(&reader, "GET", &format!("/api/v1/grc/programs/{p}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &reader,
            "POST",
            "/api/v1/grc/programs",
            Some(json!({ "orgId": s.client, "name": "Nope" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Someone elsewhere doesn't learn it exists.
    let other_org = {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        let o = huxley_orgs::create(
            &mut tx,
            &ctx,
            s.provider,
            huxley_orgs::OrgKind::Client,
            &unique("Other"),
        )
        .await
        .unwrap()
        .id;
        tx.commit().await.unwrap();
        o
    };
    let outsider = login(
        &s.app,
        &user(&s.pools, Some(("technician", other_org))).await,
    )
    .await;
    let (status, _) = s
        .call(&outsider, "GET", &format!("/api/v1/grc/programs/{p}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, listed) = s.call(&outsider, "GET", "/api/v1/grc/programs", None).await;
    assert!(!listed.as_array().unwrap().iter().any(|x| x["id"] == p));
}

impl Setup {
    /// A client contact with portal access, signed in: their portal cookie.
    async fn portal_contact(&self, role: &str) -> String {
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        for module in ["crm", "portal"] {
            huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        let email = format!("{}@clinic.example", unique("pat").replace(' ', "."));
        let contact = self
            .ok(
                "POST",
                &format!("/api/v1/orgs/{}/contacts", self.client),
                Some(json!({ "firstName": "Pat", "lastName": "Client", "email": email })),
                StatusCode::CREATED,
            )
            .await;
        let invited = self
            .ok(
                "POST",
                &format!(
                    "/api/v1/contacts/{}/portal-access",
                    contact["id"].as_str().unwrap()
                ),
                Some(json!({ "role": role })),
                StatusCode::CREATED,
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
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // asked, read, signed, then changed
async fn clients_sign_off_the_responsibility_matrix_in_the_portal() {
    let Some(s) = setup().await else { return };
    let key = unique("signed-rules").to_lowercase().replace(' ', "-");
    let doc = json!({
        "format": "huxley.framework/v1", "key": key, "name": format!("Signed rules {key}"), "version": "1",
        "requirements": [{ "ref": "S-1", "statement": "Back up daily." }]
    });
    let (_, imported) = s.import("s.json", doc.to_string().as_bytes(), &[]).await;
    let version = imported["versionId"].as_str().unwrap().to_owned();
    let reqs = s
        .ok(
            "GET",
            &format!("/api/v1/grc/framework-versions/{version}/requirements"),
            None,
            StatusCode::OK,
        )
        .await;
    let control = s
        .ok(
            "POST",
            "/api/v1/grc/controls",
            Some(json!({ "ref": unique("BK").replace(' ', "-"), "name": "Daily backups" })),
            StatusCode::CREATED,
        )
        .await;
    let c = control["id"].as_str().unwrap().to_owned();
    s.ok(
        "POST",
        &format!("/api/v1/grc/controls/{c}/mappings"),
        Some(json!({ "requirementIds": [reqs[0]["id"]] })),
        StatusCode::OK,
    )
    .await;
    let program = s
        .ok(
            "POST",
            "/api/v1/grc/programs",
            Some(json!({ "orgId": s.client, "name": "Signed program", "frameworks": [{ "versionId": version }] })),
            StatusCode::CREATED,
        )
        .await;
    let p = program["id"].as_str().unwrap().to_owned();
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{p}/controls/{c}"),
        Some(json!({ "status": "planned", "responsibility": "client", "version": 0 })),
        StatusCode::OK,
    )
    .await;
    s.ok(
        "POST",
        &format!("/api/v1/grc/programs/{p}/signoff-request"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;

    // A plain client user doesn't see compliance; an approver does.
    let user_cookie = s.portal_contact("client_user").await;
    let (_, none) = s
        .call(&user_cookie, "GET", "/api/portal/v1/compliance", None)
        .await;
    assert_eq!(none, json!([]));
    let approver = s.portal_contact("client_approver").await;
    let (status, list) = s
        .call(&approver, "GET", "/api/portal/v1/compliance", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let mine = find(&list, "id", &p);
    assert!(mine["signoff"]["requestedAt"].is_string());
    let (status, detail) = s
        .call(
            &approver,
            "GET",
            &format!("/api/portal/v1/compliance/{p}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["matrix"][0]["responsibility"], "client");
    let digest = detail["signoff"]["digest"].as_str().unwrap().to_owned();

    // Signing what they read; a stale digest is refused.
    let (status, _) = s
        .call(
            &approver,
            "POST",
            &format!("/api/portal/v1/compliance/{p}/signoff"),
            Some(json!({ "name": "Pat Client", "digest": "stale", "agree": true })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, signed) = s
        .call(
            &approver,
            "POST",
            &format!("/api/portal/v1/compliance/{p}/signoff"),
            Some(json!({ "name": "Pat Client", "digest": digest, "agree": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{signed}");

    let state = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}/signoff"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(state["last"]["signerName"], "Pat Client");
    assert_eq!(state["last"]["current"], true);
    assert!(state["requestedAt"].is_null());

    // Finishing the control doesn't need signing again; moving it does.
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{p}/controls/{c}"),
        Some(json!({ "status": "implemented", "responsibility": "client", "version": 1 })),
        StatusCode::OK,
    )
    .await;
    let state = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}/signoff"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(state["last"]["current"], true);
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{p}/controls/{c}"),
        Some(json!({ "status": "implemented", "responsibility": "msp", "version": 2 })),
        StatusCode::OK,
    )
    .await;
    let state = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}/signoff"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(state["last"]["current"], false);

    // Another company's contact can't see it.
    let (status, _) = s
        .call(
            &approver,
            "GET",
            &format!("/api/portal/v1/compliance/{}", Uuid::now_v7()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

impl Setup {
    /// A program for the client with one framework requirement and one
    /// control mapped to it: `(program, control)`.
    async fn small_program(&self, name: &str) -> (String, String) {
        let key = unique(name).to_lowercase().replace(' ', "-");
        let doc = json!({
            "format": "huxley.framework/v1", "key": key, "name": format!("{name} {key}"), "version": "1",
            "requirements": [{ "ref": "E-1", "statement": "Use MFA." }]
        });
        let (_, imported) = self.import("e.json", doc.to_string().as_bytes(), &[]).await;
        let version = imported["versionId"].as_str().unwrap().to_owned();
        let reqs = self
            .ok(
                "GET",
                &format!("/api/v1/grc/framework-versions/{version}/requirements"),
                None,
                StatusCode::OK,
            )
            .await;
        let control = self
            .ok(
                "POST",
                "/api/v1/grc/controls",
                Some(json!({ "ref": unique("EV").replace(' ', "-"), "name": "MFA" })),
                StatusCode::CREATED,
            )
            .await;
        let c = control["id"].as_str().unwrap().to_owned();
        self.ok(
            "POST",
            &format!("/api/v1/grc/controls/{c}/mappings"),
            Some(json!({ "requirementIds": [reqs[0]["id"]] })),
            StatusCode::OK,
        )
        .await;
        let program = self
            .ok(
                "POST",
                "/api/v1/grc/programs",
                Some(json!({ "orgId": self.client, "name": name, "frameworks": [{ "versionId": version }] })),
                StatusCode::CREATED,
            )
            .await;
        (program["id"].as_str().unwrap().to_owned(), c)
    }

    async fn upload_evidence(
        &self,
        program: &str,
        control: &str,
        fields: &[(&str, &str)],
        data: &[u8],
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
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"policy.pdf\"\r\nContent-Type: application/pdf\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let req = Request::post(format!(
            "/api/v1/grc/programs/{program}/controls/{control}/evidence/file"
        ))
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

#[tokio::test]
#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // notes, links, files, tests and expiry
async fn evidence_is_kept_superseded_and_tested() {
    let Some(s) = setup().await else { return };
    let (p, c) = s.small_program("Evidence program").await;
    let evidence = format!("/api/v1/grc/programs/{p}/controls/{c}/evidence");

    // A note needs words; a link needs to be a link.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &evidence,
            Some(json!({ "kind": "note", "title": "Empty" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &evidence,
            Some(json!({ "kind": "link", "title": "Bad", "url": "javascript:alert(1)" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let note = s
        .ok(
            "POST",
            &evidence,
            Some(json!({ "kind": "note", "title": "Checked", "body": "Every account has MFA.", "validUntil": "2020-01-01" })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(note["current"], false, "past its date");

    // A file supersedes the note.
    let (status, file) = s
        .upload_evidence(
            &p,
            &c,
            &[
                ("title", "MFA policy"),
                ("supersedes", note["id"].as_str().unwrap()),
            ],
            b"%PDF-1.4 policy",
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{file}");
    assert_eq!(file["kind"], "file");
    let req = Request::get(format!(
        "/api/v1/grc/evidence/{}/file",
        file["id"].as_str().unwrap()
    ))
    .header("x-requested-with", "huxley")
    .header("cookie", &s.owner)
    .body(Body::empty())
    .unwrap();
    let response = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment")
    );
    let list = s.ok("GET", &evidence, None, StatusCode::OK).await;
    assert_eq!(
        find(&list, "id", note["id"].as_str().unwrap())["supersededBy"],
        file["id"]
    );

    // A control test, its failure, then a pass.
    let test = s
        .ok(
            "POST",
            &format!("/api/v1/grc/programs/{p}/tests"),
            Some(json!({ "controlId": c, "name": "MFA registered", "validityDays": 7 })),
            StatusCode::CREATED,
        )
        .await;
    let test_id: Uuid = test["id"].as_str().unwrap().parse().unwrap();
    let ctx = RequestContext::system(Via::Workflow);
    let record = async |passed: bool| {
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        let e = huxley_grc::evidence::record_test(
            &mut tx,
            &ctx,
            test_id,
            &huxley_grc::evidence::TestResult {
                passed,
                summary: Some(
                    if passed {
                        "0 without MFA"
                    } else {
                        "3 without MFA"
                    }
                    .into(),
                ),
                data: Some(json!({ "without": if passed { 0 } else { 3 } })),
                run_id: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        e
    };
    let failed = record(false).await;
    assert_eq!(failed.passed, Some(false));
    assert!(failed.valid_until.is_none());
    let passed = record(true).await;
    assert!(passed.valid_until.is_some());
    let list = s.ok("GET", &evidence, None, StatusCode::OK).await;
    assert_eq!(
        find(&list, "id", &failed.id.to_string())["supersededBy"],
        passed.id.to_string().as_str()
    );
    let matrix = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{p}/controls"),
            None,
            StatusCode::OK,
        )
        .await;
    let row = find(&matrix, "controlId", &c);
    assert_eq!(row["testsPassing"], true);
    assert_eq!(
        row["evidenceCount"], 2,
        "the file and the passing test: {row}"
    );
    let failures: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'control.failed' AND payload->>'testId' = $1",
    )
    .bind(test_id.to_string())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(failures, 1);

    // A paused test records nothing.
    s.ok(
        "PUT",
        &format!("/api/v1/grc/control-tests/{test_id}"),
        Some(
            json!({ "controlId": c, "name": "MFA registered", "validityDays": 7, "active": false }),
        ),
        StatusCode::OK,
    )
    .await;
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let while_paused = huxley_grc::evidence::record_test(
        &mut tx,
        &ctx,
        test_id,
        &huxley_grc::evidence::TestResult {
            passed: true,
            summary: None,
            data: None,
            run_id: None,
        },
    )
    .await;
    assert!(matches!(
        while_paused,
        Err(huxley_grc::GrcError::Conflict(_))
    ));
    drop(tx);

    // Expiring evidence is announced once.
    let soon = s
        .ok(
            "POST",
            &evidence,
            Some(json!({ "kind": "link", "title": "Pen test report", "url": "https://example.com/report",
                "validUntil": (time::OffsetDateTime::now_utc().date() + time::Duration::days(3)).to_string() })),
            StatusCode::CREATED,
        )
        .await;
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let first = huxley_grc::evidence::announce_expiring(&mut tx, 14)
        .await
        .unwrap();
    let again = huxley_grc::evidence::announce_expiring(&mut tx, 14)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(
        first
            .iter()
            .any(|e| e.evidence.id.to_string() == soon["id"].as_str().unwrap())
    );
    assert!(
        !again
            .iter()
            .any(|e| e.evidence.id.to_string() == soon["id"].as_str().unwrap())
    );

    // Read-only users see evidence but can't add it.
    let reader = login(&s.app, &user(&s.pools, Some(("read_only", s.client))).await).await;
    let (status, _) = s.call(&reader, "GET", &evidence, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &reader,
            "POST",
            &evidence,
            Some(json!({ "kind": "note", "title": "x", "body": "y" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

impl Setup {
    /// Sends a portal multipart answer to an evidence request.
    async fn portal_answer(
        &self,
        cookie: &str,
        id: &str,
        response: &str,
        file: Option<&[u8]>,
    ) -> (StatusCode, Value) {
        let boundary = "huxleyboundary";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"response\"\r\n\r\n{response}\r\n"
        )
        .into_bytes();
        if let Some(data) = file {
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"backups.pdf\"\r\nContent-Type: application/pdf\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(data);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        let req = Request::post(format!("/api/portal/v1/compliance-requests/{id}"))
            .header("x-requested-with", "huxley")
            .header("cookie", cookie)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap();
        self.send(req).await
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // asked, answered, returned, answered again, accepted
async fn clients_answer_evidence_requests_in_the_portal() {
    let Some(s) = setup().await else { return };
    let (program, control) = s.small_program("Requests program").await;
    let approver = s.portal_contact("client_approver").await;

    let asked = s
        .ok(
            "POST",
            &format!("/api/v1/grc/programs/{program}/evidence-requests"),
            Some(json!({ "controlId": control, "title": "Last month's backup report", "dueOn": "2030-01-31" })),
            StatusCode::CREATED,
        )
        .await;
    let id = asked["id"].as_str().unwrap().to_owned();
    assert_eq!(asked["status"], "open");

    let (_, open) = s
        .call(&approver, "GET", "/api/portal/v1/compliance-requests", None)
        .await;
    assert_eq!(find(&open, "id", &id)["status"], "open");

    // Nothing to send isn't an answer.
    let (status, _) = s.portal_answer(&approver, &id, "", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, answered) = s
        .portal_answer(&approver, &id, "Attached.", Some(b"%PDF-1.4 backups"))
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    assert_eq!(answered["status"], "submitted");
    assert_eq!(answered["fileName"], "backups.pdf");

    // Not evidence until accepted.
    let evidence = format!("/api/v1/grc/programs/{program}/controls/{control}/evidence");
    assert_eq!(
        s.ok("GET", &evidence, None, StatusCode::OK).await,
        json!([])
    );

    // Sent back needs a note; then answered again and accepted.
    let decision = format!("/api/v1/grc/evidence-requests/{id}/decision");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &decision,
            Some(json!({ "decision": "return" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let returned = s
        .ok(
            "POST",
            &decision,
            Some(json!({ "decision": "return", "note": "That's October's; we need November's." })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(returned["status"], "open");
    let (_, open) = s
        .call(&approver, "GET", "/api/portal/v1/compliance-requests", None)
        .await;
    assert_eq!(
        find(&open, "id", &id)["reviewNote"],
        "That's October's; we need November's."
    );
    let (status, _) = s
        .portal_answer(&approver, &id, "November's.", Some(b"%PDF-1.4 november"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let accepted = s
        .ok(
            "POST",
            &decision,
            Some(json!({ "decision": "accept", "validUntil": "2030-12-31" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(accepted["status"], "accepted");
    let kept = s.ok("GET", &evidence, None, StatusCode::OK).await;
    assert_eq!(kept[0]["source"], "portal");
    assert_eq!(kept[0]["fileName"], "backups.pdf");
    assert_eq!(kept[0]["validUntil"], "2030-12-31");
    let req = Request::get(format!(
        "/api/v1/grc/evidence/{}/file",
        kept[0]["id"].as_str().unwrap()
    ))
    .header("x-requested-with", "huxley")
    .header("cookie", &s.owner)
    .body(Body::empty())
    .unwrap();
    let response = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], b"%PDF-1.4 november");

    // Closed requests can't be answered, and leave the portal list.
    let (status, _) = s.portal_answer(&approver, &id, "More?", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, open) = s
        .call(&approver, "GET", "/api/portal/v1/compliance-requests", None)
        .await;
    assert!(
        !open
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id.as_str())
    );

    // A request addressed to someone else isn't theirs to see.
    let someone = s
        .ok(
            "POST",
            &format!("/api/v1/orgs/{}/contacts", s.client),
            Some(json!({ "firstName": "Kim", "lastName": "Elsewhere", "email": format!("{}@clinic.example", unique("kim").replace(' ', ".")) })),
            StatusCode::CREATED,
        )
        .await;
    let theirs = s
        .ok(
            "POST",
            &format!("/api/v1/grc/programs/{program}/evidence-requests"),
            Some(json!({ "controlId": control, "title": "Signed policy", "contactId": someone["id"] })),
            StatusCode::CREATED,
        )
        .await;
    let (_, open) = s
        .call(&approver, "GET", "/api/portal/v1/compliance-requests", None)
        .await;
    assert!(
        !open
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == theirs["id"])
    );
    let (status, _) = s
        .portal_answer(&approver, theirs["id"].as_str().unwrap(), "Not mine", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!(
                "/api/v1/grc/evidence-requests/{}/decision",
                theirs["id"].as_str().unwrap()
            ),
            Some(json!({ "decision": "cancel" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // scored, treated, accepted by the client, lapsed
async fn risks_are_scored_treated_and_accepted_by_the_client() {
    let Some(s) = setup().await else { return };
    let matrices = s
        .ok("GET", "/api/v1/grc/risk-matrices", None, StatusCode::OK)
        .await;
    assert_eq!(matrices[0]["isDefault"], true);
    assert_eq!(matrices[0]["name"], "5 × 5");
    let (program, control) = s.small_program("Risk program").await;

    // Out of range levels are refused.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/grc/risks",
            Some(json!({ "orgId": s.client, "title": "x", "inherentLikelihood": 6, "inherentImpact": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let risk = s
        .ok(
            "POST",
            "/api/v1/grc/risks",
            Some(json!({
                "orgId": s.client, "programId": program, "title": "Ransomware on the file server",
                "inherentLikelihood": 4, "inherentImpact": 5, "controlIds": [control],
            })),
            StatusCode::CREATED,
        )
        .await;
    let id = risk["id"].as_str().unwrap().to_owned();
    assert_eq!(risk["inherent"]["value"], 20);
    assert_eq!(risk["inherent"]["band"], "Critical");
    assert_eq!(risk["overAppetite"], true);
    assert_eq!(risk["controls"][0]["id"], control.as_str());

    // Residual needs both halves; transfer needs who to.
    let base = json!({ "orgId": s.client, "programId": program, "title": "Ransomware on the file server",
        "inherentLikelihood": 4, "inherentImpact": 5, "controlIds": [control] });
    let with = |extra: Value| {
        let mut b = base.clone();
        b.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        b
    };
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/risks/{id}"),
            Some(with(json!({ "residualLikelihood": 2 }))),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/risks/{id}"),
            Some(with(json!({ "treatment": "transfer" }))),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/risks/{id}"),
            Some(with(json!({ "status": "accepted" }))),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "only the client accepts"
    );
    let treated = s
        .ok(
            "PUT",
            &format!("/api/v1/grc/risks/{id}"),
            Some(with(
                json!({ "residualLikelihood": 2, "residualImpact": 4, "treatment": "mitigate",
                "status": "treating", "version": risk["version"] }),
            )),
            StatusCode::OK,
        )
        .await;
    assert_eq!(treated["current"]["value"], 8);
    assert_eq!(treated["overAppetite"], false);
    let changed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'risk.score_changed' AND subject_id = $1",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(changed, 1);

    let list = s
        .ok(
            "GET",
            &format!("/api/v1/grc/risks?orgId={}", s.client),
            None,
            StatusCode::OK,
        )
        .await;
    assert!(
        list["risks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id.as_str())
    );
    assert!(
        list["heatMap"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["likelihood"] == 2 && c["impact"] == 4)
    );

    // The client accepts it in the portal.
    let approver = s.portal_contact("client_approver").await;
    let (_, me) = s.call(&approver, "GET", "/api/portal/v1/me", None).await;
    let contact = me["contactId"].as_str().unwrap().to_owned();
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/risks/{id}/acceptances"),
            Some(json!({ "contactId": contact, "statement": "x", "expiresOn": "2000-01-01" })),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the date must be ahead"
    );
    let soon = (time::OffsetDateTime::now_utc().date() + time::Duration::days(3)).to_string();
    let asked = s
        .ok(
            "POST",
            &format!("/api/v1/grc/risks/{id}/acceptances"),
            Some(json!({ "contactId": contact, "expiresOn": soon,
                "statement": "Replacing the file server costs $12,000; until then a ransomware attack could stop work for days." })),
            StatusCode::CREATED,
        )
        .await;
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/risks/{id}/acceptances"),
            Some(json!({ "contactId": contact, "statement": "again", "expiresOn": soon })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "one at a time");
    let (_, waiting) = s
        .call(&approver, "GET", "/api/portal/v1/risk-acceptances", None)
        .await;
    assert_eq!(
        find(&waiting, "id", asked["id"].as_str().unwrap())["title"],
        "Ransomware on the file server"
    );
    let decide = format!(
        "/api/portal/v1/risk-acceptances/{}",
        asked["id"].as_str().unwrap()
    );
    let (status, _) = s
        .call(&approver, "POST", &decide, Some(json!({ "accept": true })))
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "accepting needs their name"
    );
    let (status, decided) = s
        .call(
            &approver,
            "POST",
            &decide,
            Some(json!({ "accept": true, "name": "Pat Client" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    let accepted = s
        .ok(
            "GET",
            &format!("/api/v1/grc/risks/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(accepted["status"], "accepted");
    assert_eq!(accepted["treatment"], "accept");

    // Reminders: the acceptance is expiring; once lapsed, the risk reopens.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let first = huxley_grc::risks::reminders(&mut tx, 7).await.unwrap();
    assert!(
        first
            .iter()
            .any(|r| r.risk_id.to_string() == id && r.kind == "acceptance_expiring")
    );
    let again = huxley_grc::risks::reminders(&mut tx, 7).await.unwrap();
    assert!(
        !again
            .iter()
            .any(|r| r.risk_id.to_string() == id && r.kind == "acceptance_expiring")
    );
    sqlx::query("UPDATE grc_risk_acceptances SET expires_on = current_date WHERE id = $1")
        .bind(Uuid::parse_str(asked["id"].as_str().unwrap()).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    let lapsed = huxley_grc::risks::reminders(&mut tx, 7).await.unwrap();
    assert!(
        lapsed
            .iter()
            .any(|r| r.risk_id.to_string() == id && r.kind == "acceptance_expired")
    );
    tx.commit().await.unwrap();
    let reopened = s
        .ok(
            "GET",
            &format!("/api/v1/grc/risks/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(reopened["status"], "identified");
    assert_eq!(reopened["reviewDue"], true);

    // Reviewing moves the next review on.
    let reviewed = s
        .ok(
            "POST",
            &format!("/api/v1/grc/risks/{id}/review"),
            Some(json!({ "note": "Still open." })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(reviewed["reviewDue"], false);

    // Read-only users see risks but can't change them.
    let reader = login(&s.app, &user(&s.pools, Some(("read_only", s.client))).await).await;
    let (status, _) = s
        .call(&reader, "GET", &format!("/api/v1/grc/risks/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &reader,
            "POST",
            &format!("/api/v1/grc/risks/{id}/review"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // assessed, completed, findings tracked and exported
async fn assessments_freeze_a_score_and_raise_findings() {
    let Some(s) = setup().await else { return };
    let (program, control) = s.small_program("Assessed program").await;
    let info = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{program}"),
            None,
            StatusCode::OK,
        )
        .await;
    let version = info["frameworks"][0]["versionId"]
        .as_str()
        .unwrap()
        .to_owned();
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{program}/controls/{control}"),
        Some(json!({ "status": "partial", "responsibility": "msp", "version": 0 })),
        StatusCode::OK,
    )
    .await;

    let a = s
        .ok(
            "POST",
            &format!("/api/v1/grc/programs/{program}/assessments"),
            Some(json!({ "versionId": version, "name": "Q4 self-assessment" })),
            StatusCode::CREATED,
        )
        .await;
    let id = a["id"].as_str().unwrap().to_owned();
    assert_eq!(a["counts"]["unanswered"], 1);
    let results = s
        .ok(
            "GET",
            &format!("/api/v1/grc/assessments/{id}/results"),
            None,
            StatusCode::OK,
        )
        .await;
    let e1 = find(&results, "ref", "E-1");
    assert_eq!(e1["suggested"], "partially_met", "from the partial control");

    // Completing needs every answer, unless the suggestions are taken.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/assessments/{id}/complete"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    s.ok(
        "PUT",
        &format!("/api/v1/grc/assessments/{id}/results"),
        Some(json!([{ "requirementId": e1["requirementId"], "result": "not_met", "notes": "Two admins without MFA." }])),
        StatusCode::OK,
    )
    .await;
    let done = s
        .ok(
            "POST",
            &format!("/api/v1/grc/assessments/{id}/complete"),
            Some(json!({})),
            StatusCode::OK,
        )
        .await;
    assert_eq!(done["status"], "completed");
    assert_eq!(done["score"], 0);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/assessments/{id}/results"),
            Some(json!([{ "requirementId": e1["requirementId"], "result": "met" }])),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "completed assessments are frozen"
    );

    // The finding it raised, tracked to resolution.
    let findings = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{program}/findings"),
            None,
            StatusCode::OK,
        )
        .await;
    let f = &findings[0];
    assert!(f["title"].as_str().unwrap().starts_with("E-1 not met"));
    assert_eq!(f["severity"], "high");
    assert_eq!(f["description"], "Two admins without MFA.");
    let fid = f["id"].as_str().unwrap().to_owned();
    let body = |extra: Value| {
        let mut b = json!({ "title": f["title"], "severity": "high", "dueOn": "2000-01-01",
            "milestones": [{ "title": "Enrol the admins", "dueOn": "2030-01-15" }] });
        b.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        b
    };
    let planned = s
        .ok(
            "PUT",
            &format!("/api/v1/grc/findings/{fid}"),
            Some(body(
                json!({ "status": "in_progress", "version": f["version"] }),
            )),
            StatusCode::OK,
        )
        .await;
    assert_eq!(planned["overdue"], true);
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &format!("/api/v1/grc/findings/{fid}"),
            Some(body(json!({ "status": "resolved" }))),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "resolving says how"
    );

    // A risk from the finding.
    let with_risk = s
        .ok(
            "POST",
            &format!("/api/v1/grc/findings/{fid}/risk"),
            None,
            StatusCode::OK,
        )
        .await;
    let risk = s
        .ok(
            "GET",
            &format!(
                "/api/v1/grc/risks/{}",
                with_risk["riskId"].as_str().unwrap()
            ),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(risk["source"], "finding");
    assert_eq!(risk["sourceRef"], fid.as_str());
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/findings/{fid}/risk"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let resolved = s
        .ok(
            "PUT",
            &format!("/api/v1/grc/findings/{fid}"),
            Some(body(
                json!({ "status": "resolved", "resolution": "Both enrolled." }),
            )),
            StatusCode::OK,
        )
        .await;
    assert!(resolved["resolvedAt"].is_string());

    // POA&M: resolved findings only with closed.
    let csv = |closed: bool| {
        Request::get(format!(
            "/api/v1/grc/programs/{program}/poam.csv?closed={closed}"
        ))
        .header("x-requested-with", "huxley")
        .header("cookie", &s.owner)
        .body(Body::empty())
        .unwrap()
    };
    let open = s.app.clone().oneshot(csv(false)).await.unwrap();
    let open = String::from_utf8(
        open.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(open.lines().count(), 1, "{open}");
    let all = s.app.clone().oneshot(csv(true)).await.unwrap();
    let all =
        String::from_utf8(all.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(all.contains("[ ] Enrol the admins (2030-01-15)"), "{all}");
    assert!(all.contains("Both enrolled."));
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // created, suggested, answered, submitted, exported
async fn questionnaires_are_prefilled_from_the_program() {
    let Some(s) = setup().await else { return };
    let (program, control) = s.small_program("Questioned program").await;
    s.ok(
        "PUT",
        &format!("/api/v1/grc/controls/{control}"),
        Some(json!({ "ref": unique("QMFA").replace(' ', "-"), "name": "Multi-factor authentication for remote access",
            "description": "MFA on email and VPN", "version": 1 })),
        StatusCode::OK,
    )
    .await;
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{program}/controls/{control}"),
        Some(json!({ "status": "implemented", "responsibility": "msp", "version": 0 })),
        StatusCode::OK,
    )
    .await;
    s.ok(
        "POST",
        &format!("/api/v1/grc/programs/{program}/controls/{control}/evidence"),
        Some(json!({ "kind": "note", "title": "Entra MFA report", "body": "All enrolled." })),
        StatusCode::CREATED,
    )
    .await;

    // Other runs' controls of the same name (the test database is shared)
    // would match too.
    sqlx::query("UPDATE grc_controls SET active = false WHERE name = 'Multi-factor authentication for remote access' AND id <> $1")
        .bind(Uuid::parse_str(&control).unwrap())
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let q = s
        .ok(
            "POST",
            "/api/v1/grc/questionnaires",
            Some(json!({ "orgId": s.client, "programId": program, "name": "Cyber insurance renewal",
                "requester": "Acme Mutual",
                "csv": "section,question\nAccess,Do you require multi-factor authentication for remote access?\nOther,Do you have a written business continuity plan?\n" })),
            StatusCode::CREATED,
        )
        .await;
    let id = q["id"].as_str().unwrap().to_owned();
    assert_eq!(q["questions"], 2);
    let suggested = s
        .ok(
            "POST",
            &format!("/api/v1/grc/questionnaires/{id}/suggest"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(suggested["suggested"], 1);
    let detail = s
        .ok(
            "GET",
            &format!("/api/v1/grc/questionnaires/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    let mfa = &detail["items"][0];
    assert!(
        mfa["suggested"].as_str().unwrap().starts_with("Yes."),
        "{mfa}"
    );
    assert!(
        mfa["suggested"]
            .as_str()
            .unwrap()
            .contains("Entra MFA report")
    );
    assert_eq!(mfa["controls"][0]["id"], control.as_str());
    assert_eq!(detail["items"][1]["status"], "unanswered");

    s.ok(
        "PUT",
        &format!("/api/v1/grc/questionnaires/{id}/answers"),
        Some(json!([
            { "questionId": mfa["id"], "acceptSuggestion": true },
            { "questionId": detail["items"][1]["id"], "answer": "Yes, reviewed every year." }
        ])),
        StatusCode::OK,
    )
    .await;
    let submitted = s
        .ok(
            "POST",
            &format!("/api/v1/grc/questionnaires/{id}/submit"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(submitted["answered"], 2);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/questionnaires/{id}/suggest"),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "submitted ones are kept as they are"
    );

    let req = Request::get(format!("/api/v1/grc/questionnaires/{id}/export.csv"))
        .header("x-requested-with", "huxley")
        .header("cookie", &s.owner)
        .body(Body::empty())
        .unwrap();
    let response = s.app.clone().oneshot(req).await.unwrap();
    let csv = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(
        csv.contains(
            "Other,Do you have a written business continuity plan?,\"Yes, reviewed every year.\","
        ),
        "{csv}"
    );
}

#[tokio::test]
async fn auditors_read_a_program_through_a_link_until_it_ends() {
    let Some(s) = setup().await else { return };
    let (program, control) = s.small_program("Audited program").await;
    s.ok(
        "PUT",
        &format!("/api/v1/grc/programs/{program}/controls/{control}"),
        Some(json!({ "status": "implemented", "responsibility": "shared", "version": 0 })),
        StatusCode::OK,
    )
    .await;
    let (_, file) = s
        .upload_evidence(
            &program,
            &control,
            &[("title", "MFA policy")],
            b"%PDF-1.4 policy",
        )
        .await;
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/programs/{program}/audit-links"),
            Some(json!({ "label": "Audit firm", "days": 365 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "at most 90 days");
    let link = s
        .ok(
            "POST",
            &format!("/api/v1/grc/programs/{program}/audit-links"),
            Some(json!({ "label": "Audit firm", "days": 14 })),
            StatusCode::CREATED,
        )
        .await;
    let token = link["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("hxau_"));

    // No session needed: the token is the credential.
    let public = |path: String| {
        Request::get(path)
            .header("x-forwarded-for", "203.0.113.9")
            .body(Body::empty())
            .unwrap()
    };
    let (status, view) = s.send(public(format!("/public/audit/{token}"))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["label"], "Audit firm");
    assert_eq!(view["frameworks"][0]["requirements"][0]["status"], "met");
    let shown = &view["controls"][0];
    assert_eq!(shown["responsibility"], "shared");
    assert_eq!(shown["evidence"][0]["title"], "MFA policy");
    let response = s
        .app
        .clone()
        .oneshot(public(format!(
            "/public/audit/{token}/evidence/{}",
            file["id"].as_str().unwrap()
        )))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let links = s
        .ok(
            "GET",
            &format!("/api/v1/grc/programs/{program}/audit-links"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(links[0]["views"], 1);
    assert!(links[0].get("token").is_none(), "the token is shown once");
    let viewed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action IN ('grc_audit_link.viewed', 'grc_audit_link.file_downloaded') \
           AND target_id = $1",
    )
    .bind(Uuid::parse_str(&program).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(viewed, 2);

    // Revoked, it's gone; so is a made-up one.
    s.ok(
        "POST",
        &format!(
            "/api/v1/grc/audit-links/{}/revoke",
            link["id"].as_str().unwrap()
        ),
        None,
        StatusCode::OK,
    )
    .await;
    let (status, _) = s.send(public(format!("/public/audit/{token}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s.send(public("/public/audit/hxau_nope".to_owned())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // drafted, approved, published, read, revised
async fn policies_are_published_and_attested() {
    let Some(s) = setup().await else { return };
    let templates = s
        .ok("GET", "/api/v1/grc/policy-templates", None, StatusCode::OK)
        .await;
    assert!(
        templates
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["key"] == "acceptable-use")
    );
    let policy = s
        .ok(
            "POST",
            "/api/v1/grc/policies",
            Some(json!({ "orgId": s.client, "title": "Acceptable use", "template": "acceptable-use" })),
            StatusCode::CREATED,
        )
        .await;
    let id = policy["id"].as_str().unwrap().to_owned();
    let detail = s
        .ok(
            "GET",
            &format!("/api/v1/grc/policies/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    let body = detail["versions"][0]["body"].as_str().unwrap();
    assert!(
        !body.contains("{organization}"),
        "the client's name is filled in"
    );
    assert!(
        detail["versions"][0]["html"]
            .as_str()
            .unwrap()
            .contains("<h1>")
    );

    // Publishing needs approval first; asking people needs it published.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/policies/{id}/publish"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/policies/{id}/attestations"),
            Some(json!({ "allPortalContacts": true })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    s.ok(
        "POST",
        &format!("/api/v1/grc/policies/{id}/approve"),
        None,
        StatusCode::OK,
    )
    .await;
    let published = s
        .ok(
            "POST",
            &format!("/api/v1/grc/policies/{id}/publish"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(published["status"], "published");
    assert_eq!(published["publishedVersion"], 1);

    // A client user (any portal role) and a staff member are asked to read it.
    let pat = s.portal_contact("client_user").await;
    let (_, me) = s.call(&pat, "GET", "/api/portal/v1/me", None).await;
    let tech_email = user(&s.pools, Some(("technician", s.provider))).await;
    let tech = login(&s.app, &tech_email).await;
    let (_, tech_me) = s.call(&tech, "GET", "/api/v1/auth/me", None).await;
    let tech_id = tech_me["user"]["id"]
        .as_str()
        .or(tech_me["id"].as_str())
        .unwrap()
        .to_owned();
    let asked = s
        .ok(
            "POST",
            &format!("/api/v1/grc/policies/{id}/attestations"),
            Some(json!({ "contactIds": [me["contactId"]], "userIds": [tech_id] })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(asked["asked"], 2);
    let again = s
        .ok(
            "POST",
            &format!("/api/v1/grc/policies/{id}/attestations"),
            Some(json!({ "contactIds": [me["contactId"]] })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(again["asked"], 0, "already asked");

    // A team: its members are asked (the tech already was), not its name.
    let lead_email = user(&s.pools, Some(("technician", s.provider))).await;
    let team = Uuid::now_v7();
    {
        let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
        sqlx::query("INSERT INTO teams (id, name) VALUES ($1, 'Policy readers')")
            .bind(team)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO team_members (team_id, user_id) \
             SELECT $1, id FROM users WHERE email IN ($2, $3)",
        )
        .bind(team)
        .bind(&lead_email)
        .bind(&tech_email)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let by_team = s
        .ok(
            "POST",
            &format!("/api/v1/grc/policies/{id}/attestations"),
            Some(json!({ "teamIds": [team] })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(by_team["asked"], 1, "only the lead is new");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/grc/policies/{id}/attestations"),
            Some(json!({ "teamIds": [Uuid::now_v7()] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (_, to_read) = s.call(&pat, "GET", "/api/portal/v1/policies", None).await;
    let mine = &to_read[0];
    assert!(
        mine["html"]
            .as_str()
            .unwrap()
            .contains("Acceptable use policy")
    );
    let (status, _) = s
        .call(
            &pat,
            "POST",
            &format!(
                "/api/portal/v1/policies/{}",
                mine["attestationId"].as_str().unwrap()
            ),
            Some(json!({ "name": "Pat Client" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = s
        .call(
            &pat,
            "POST",
            &format!(
                "/api/portal/v1/policies/{}",
                mine["attestationId"].as_str().unwrap()
            ),
            Some(json!({ "name": "Pat Client" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, staff) = s.call(&tech, "GET", "/api/v1/grc/my-policies", None).await;
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!(
                "/api/v1/grc/my-policies/{}",
                staff[0]["attestationId"].as_str().unwrap()
            ),
            Some(json!({ "name": "Tech" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let now = s
        .ok(
            "GET",
            &format!("/api/v1/grc/policies/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(
        (
            now["attestationsRequested"].as_i64(),
            now["attestationsDone"].as_i64()
        ),
        (Some(3), Some(2))
    );

    // A revision is a new draft; the published one stays until it's replaced.
    s.ok(
        "PUT",
        &format!("/api/v1/grc/policies/{id}/draft"),
        Some(json!({ "body": "# Acceptable use policy\n\nRevised.", "changes": "Shorter." })),
        StatusCode::OK,
    )
    .await;
    let revised = s
        .ok(
            "GET",
            &format!("/api/v1/grc/policies/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(revised["latestVersion"], 2);
    assert_eq!(revised["latestStatus"], "draft");
    assert_eq!(revised["publishedVersion"], 1);
    s.ok(
        "POST",
        &format!("/api/v1/grc/policies/{id}/approve"),
        None,
        StatusCode::OK,
    )
    .await;
    let v2 = s
        .ok(
            "POST",
            &format!("/api/v1/grc/policies/{id}/publish"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(v2["publishedVersion"], 2);
    assert_eq!(
        v2["attestationsRequested"], 0,
        "version 2 hasn't been asked yet"
    );
    let (_, to_read) = s.call(&pat, "GET", "/api/portal/v1/policies", None).await;
    assert_eq!(to_read, json!([]), "the old version isn't current any more");

    // Technicians can draft but not approve.
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("/api/v1/grc/policies/{id}/approve"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

impl Setup {
    /// Sends a multipart upload to `uri` as the owner.
    async fn upload(&self, uri: &str, fields: &[(&str, &str)], data: &[u8]) -> (StatusCode, Value) {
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
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"soc2.pdf\"\r\nContent-Type: application/pdf\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let req = Request::post(uri)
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

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn vendors_keep_documents_risks_and_reminders() {
    let Some(s) = setup().await else { return };
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/grc/vendors",
            Some(json!({ "orgId": s.client, "name": "Backups R Us", "criticality": "high", "website": "ftp://x" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let vendor = s
        .ok(
            "POST",
            "/api/v1/grc/vendors",
            Some(json!({
                "orgId": s.client, "name": "Backups R Us", "criticality": "high",
                "website": "https://backups.example", "service": "Offsite backup",
                "dataHandled": "Patient records (PHI)",
            })),
            StatusCode::CREATED,
        )
        .await;
    let id = vendor["id"].as_str().unwrap().to_owned();
    assert_eq!(vendor["criticality"], "high");
    assert_eq!(vendor["reviewDue"], false);

    // A document, with an expiry soon.
    let soon = (time::OffsetDateTime::now_utc().date() + time::Duration::days(10)).to_string();
    let (status, doc) = s
        .upload(
            &format!("/api/v1/grc/vendors/{id}/documents"),
            &[
                ("title", "SOC 2 Type II 2026"),
                ("kind", "soc2_report"),
                ("validUntil", &soon),
            ],
            b"%PDF-1.4 report",
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{doc}");
    assert_eq!(doc["kind"], "soc2_report");
    let (status, _) = s
        .upload(
            &format!("/api/v1/grc/vendors/{id}/documents"),
            &[("kind", "nonsense")],
            b"x",
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let docs = s
        .ok(
            "GET",
            &format!("/api/v1/grc/vendors/{id}/documents"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(docs.as_array().unwrap().len(), 1);
    let doc_id = doc["id"].as_str().unwrap();
    let req = Request::get(format!("/api/v1/grc/vendor-documents/{doc_id}/file"))
        .header("cookie", &s.owner)
        .body(Body::empty())
        .unwrap();
    let resp = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        &resp.into_body().collect().await.unwrap().to_bytes()[..],
        b"%PDF-1.4 report"
    );

    // A risk about the vendor counts on it; vendors of another org are refused.
    let risk = s
        .ok(
            "POST",
            "/api/v1/grc/risks",
            Some(
                json!({ "orgId": s.client, "vendorId": id, "title": "Backup vendor breach",
                "inherentLikelihood": 2, "inherentImpact": 5 }),
            ),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(risk["vendorName"], "Backups R Us");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/grc/risks",
            Some(json!({ "orgId": s.provider, "vendorId": id, "title": "x",
                "inherentLikelihood": 1, "inherentImpact": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let v = s
        .ok(
            "GET",
            &format!("/api/v1/grc/vendors/{id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(v["openRisks"], 1);
    assert_eq!(v["documents"], 1);
    let by_vendor = s
        .ok(
            "GET",
            &format!("/api/v1/grc/risks?vendorId={id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(by_vendor["risks"].as_array().unwrap().len(), 1);

    // Reminders: the document expiring, once.
    let vid = Uuid::parse_str(&id).unwrap();
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::Orgs(vec![s.client]))
        .await
        .unwrap();
    let found = huxley_grc::vendors::reminders(&mut tx, 30).await.unwrap();
    let mine: Vec<_> = found.iter().filter(|r| r.vendor_id == vid).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].kind, "document_expiring");
    let again = huxley_grc::vendors::reminders(&mut tx, 30).await.unwrap();
    assert!(again.iter().all(|r| r.vendor_id != vid));
    tx.commit().await.unwrap();

    // Reviewing; then a read-only user can see but not change.
    let reviewed = s
        .ok(
            "POST",
            &format!("/api/v1/grc/vendors/{id}/review"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(reviewed["reviewDue"], false);
    let reader = login(&s.app, &user(&s.pools, Some(("read_only", s.client))).await).await;
    let (status, _) = s
        .call(&reader, "GET", &format!("/api/v1/grc/vendors/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = s
        .call(
            &reader,
            "POST",
            &format!("/api/v1/grc/vendors/{id}/review"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .call(
            &reader,
            "DELETE",
            &format!("/api/v1/grc/vendor-documents/{doc_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    s.ok(
        "DELETE",
        &format!("/api/v1/grc/vendor-documents/{doc_id}"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
}

/// The compliance lists search by name or title (`?q=`, case and
/// wildcards ignored), alongside their other filters.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one search per list
async fn compliance_lists_search_by_q() {
    let Some(s) = setup().await else { return };
    let stamp = unique("Zebra").replace(' ', "-");
    let get = async |uri: String| s.ok("GET", &uri, None, StatusCode::OK).await;
    let ids = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].as_str().unwrap().to_owned())
            .collect()
    };

    // Controls: by ref, name or category, and by status.
    let mut controls = Vec::new();
    for (name, category) in [
        (format!("{stamp} MFA"), "Identity"),
        ("Backups".to_owned(), "Recovery"),
    ] {
        let c = s
            .ok(
                "POST",
                "/api/v1/grc/controls",
                Some(json!({ "ref": unique("Q").replace(' ', "-"), "name": name, "category": category })),
                StatusCode::CREATED,
            )
            .await;
        controls.push(c["id"].as_str().unwrap().to_owned());
    }
    let found = get(format!("/api/v1/grc/controls?q={}", stamp.to_lowercase())).await;
    assert_eq!(ids(&found), vec![controls[0].clone()]);
    let found = get(format!("/api/v1/grc/controls?q={stamp}&category=Recovery")).await;
    assert_eq!(ids(&found), Vec::<String>::new());
    let found = get(format!("/api/v1/grc/controls?q={stamp}&active=false")).await;
    assert_eq!(ids(&found), Vec::<String>::new());
    let found = get(format!("/api/v1/grc/controls?q={stamp}&unmapped=true")).await;
    assert_eq!(ids(&found), vec![controls[0].clone()]);
    // `%` and `_` are searched for, not wildcards.
    let found = get("/api/v1/grc/controls?q=%25".to_owned()).await;
    assert!(!ids(&found).contains(&controls[0]));

    // Programs, by their name or the organization's.
    let mut programs = Vec::new();
    for name in [format!("{stamp} program"), "Other program".to_owned()] {
        let p = s
            .ok(
                "POST",
                "/api/v1/grc/programs",
                Some(json!({ "orgId": s.client, "name": name })),
                StatusCode::CREATED,
            )
            .await;
        programs.push(p["id"].as_str().unwrap().to_owned());
    }
    let found = get(format!("/api/v1/grc/programs?orgId={}&q={stamp}", s.client)).await;
    assert_eq!(ids(&found), vec![programs[0].clone()]);
    let found = get(format!("/api/v1/grc/programs?q={stamp}")).await;
    assert_eq!(ids(&found), vec![programs[0].clone()]);

    // Risks.
    let mut risks = Vec::new();
    for title in [format!("{stamp} ransomware"), "Flood".to_owned()] {
        let r = s
            .ok(
                "POST",
                "/api/v1/grc/risks",
                Some(json!({
                    "orgId": s.client, "title": title, "inherentLikelihood": 2, "inherentImpact": 2,
                })),
                StatusCode::CREATED,
            )
            .await;
        risks.push(r["id"].as_str().unwrap().to_owned());
    }
    let found = get(format!("/api/v1/grc/risks?orgId={}&q={stamp}", s.client)).await;
    assert_eq!(ids(&found["risks"]), vec![risks[0].clone()]);
    let all = get(format!("/api/v1/grc/risks?orgId={}", s.client)).await;
    assert_eq!(all["risks"].as_array().unwrap().len(), 2);

    // Policies.
    let mut policies = Vec::new();
    for title in [format!("{stamp} acceptable use"), "Backup".to_owned()] {
        let p = s
            .ok(
                "POST",
                "/api/v1/grc/policies",
                Some(json!({ "orgId": s.client, "title": title })),
                StatusCode::CREATED,
            )
            .await;
        policies.push(p["id"].as_str().unwrap().to_owned());
    }
    let found = get(format!("/api/v1/grc/policies?orgId={}&q={stamp}", s.client)).await;
    assert_eq!(ids(&found), vec![policies[0].clone()]);

    // Vendors, by name or what they provide.
    let mut vendors = Vec::new();
    for (name, service) in [
        (format!("{stamp} Backups"), "Offsite backup"),
        (unique("Mailer"), "Email"),
    ] {
        let v = s
            .ok(
                "POST",
                "/api/v1/grc/vendors",
                Some(json!({ "orgId": s.client, "name": name, "criticality": "low", "service": service })),
                StatusCode::CREATED,
            )
            .await;
        vendors.push(v["id"].as_str().unwrap().to_owned());
    }
    let found = get(format!("/api/v1/grc/vendors?orgId={}&q={stamp}", s.client)).await;
    assert_eq!(ids(&found), vec![vendors[0].clone()]);
    let found = get(format!("/api/v1/grc/vendors?orgId={}&q=email", s.client)).await;
    assert_eq!(ids(&found), vec![vendors[1].clone()]);
}
