//! Packs over HTTP (ADR-028): upload, review, install, upgrade, conflicts,
//! against a real PostgreSQL.

use std::collections::BTreeMap;

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_hwf::item::ItemKind;
use huxley_packs::{Contents, Manifest, SigningKey};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "pack api passphrase";

const SPEC: &str = r#"
openapi: 3.0.3
info: { title: Widget Service, version: "1.0" }
servers: [{ url: "https://widgets.example.com" }]
paths:
  /widgets:
    get:
      operationId: listWidgets
      responses: { "200": { description: ok } }
"#;

fn crypto(pools: &TestPools) -> Crypto {
    Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring())
}

struct Setup {
    pools: TestPools,
    app: axum::Router,
    org: Uuid,
    owner: String,
    key: SigningKey,
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
    let key = SigningKey::generate().unwrap();
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto(&pools),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState::new(pools.app.clone(), auth, crypto(&pools), config);
    let state = AppState {
        trusted_pack_keys: std::sync::Arc::new(vec![key.fingerprint()]),
        ..state
    };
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
    // Knowledge templates are read through the knowledge module's API (the
    // module is instance-wide: other tests may have it on too).
    huxley_modules::set_enabled(&mut tx, &ctx, "knowledge", true, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let owner = login(&app, &user(&pools, true).await).await;
    Some(Setup {
        pools,
        app,
        org,
        owner,
        key,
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
    huxley_testkit::sign_in(app, email, PASSWORD).await
}

impl Setup {
    async fn send(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", cookie)
            .header("content-type", content_type)
            .body(Body::from(body))
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned())),
        )
    }

    async fn export(&self, body: &Value) -> (StatusCode, Vec<u8>) {
        let req = Request::post("/api/v1/packs/export")
            .header("x-requested-with", "huxley")
            .header("cookie", &self.owner)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        (
            status,
            res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
    }

    async fn new_org(&self) -> Uuid {
        let root = ensure_root(&self.pools).await;
        let ctx = RequestContext::system(Via::System);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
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
        org
    }

    async fn upload(&self, cookie: &str, pack: Vec<u8>) -> (StatusCode, Value) {
        self.upload_to(cookie, self.org, pack).await
    }

    async fn upload_to(&self, cookie: &str, org: Uuid, pack: Vec<u8>) -> (StatusCode, Value) {
        let uri = format!("/api/v1/packs/uploads?orgId={org}");
        self.send(cookie, "POST", &uri, "application/octet-stream", pack)
            .await
    }

    async fn install(&self, cookie: &str, upload: &Value, version: &str) -> (StatusCode, Value) {
        self.install_with(cookie, upload, version, &[]).await
    }

    /// Installs, replacing the overlays of these integrations.
    async fn install_with(
        &self,
        cookie: &str,
        upload: &Value,
        version: &str,
        replace_overlays: &[&str],
    ) -> (StatusCode, Value) {
        let uri = format!(
            "/api/v1/packs/uploads/{}/install",
            upload["uploadId"].as_str().unwrap()
        );
        let body =
            json!({ "orgId": self.org, "version": version, "replaceOverlays": replace_overlays })
                .to_string()
                .into_bytes();
        self.send(cookie, "POST", &uri, "application/json", body)
            .await
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        self.send(&self.owner, "GET", uri, "application/json", Vec::new())
            .await
    }

    #[allow(clippy::too_many_lines)] // a file for each kind of content
    fn pack(&self, version: &str, greeting: &str, signed: bool) -> Vec<u8> {
        let mut manifest = Manifest {
            api_version: "usehuxley.io/v1".into(),
            kind: "Pack".into(),
            key: "contoso/widgets".into(),
            name: "Widgets".into(),
            version: version.into(),
            description: "Widgets, a form and a greeting".into(),
            publisher: "Contoso".into(),
            contents: Contents {
                integrations: vec!["widgets".into()],
                workflows: vec!["greet".into()],
                forms: vec!["greet".into()],
                scripts: vec!["hello".into()],
                templates: vec!["starter".into()],
                datasets: vec!["widget-counts".into()],
                frameworks: vec!["widget-rules".into()],
                standards: vec!["widget-standards".into()],
                snippets: vec!["greeting".into()],
                kb_templates: vec!["widget-fix".into()],
                reports: Vec::new(),
                report_blocks: Vec::new(),
                widgets: Vec::new(),
                dashboards: Vec::new(),
            },
            project: None,
            connections: Vec::new(),
            files: BTreeMap::new(),
        };
        let workflow = json!({
            "apiVersion": "usehuxley.io/v1",
            "kind": "Workflow",
            "metadata": { "key": "greet", "name": "Greet", "tags": ["Widgets"] },
            "spec": { "triggers": [
                { "type": "manual" },
                { "id": "nightly", "type": "schedule", "cron": "0 2 * * *" },
                { "id": "hook", "type": "webhook" }
            ], "steps": [
                { "id": "greet", "type": "transform", "output": greeting },
                { "id": "ping", "type": "http.request",
                  "with": { "method": "GET", "url": "https://hooks.example.net/ping" } }
            ] }
        });
        let template = json!({
            "template": { "key": "starter", "name": "Widget starter", "description": "", "category": "Widgets" },
            "workflow": workflow
        });
        let mut columns = vec![
            json!({ "name": "widget", "type": "text" }),
            json!({ "name": "count", "type": "number" }),
        ];
        if version != "1.0.0" {
            columns.push(json!({ "name": "colour", "type": "text" }));
        }
        let mut files: BTreeMap<String, Vec<u8>> = [
            ("integrations/widgets.yaml", SPEC.as_bytes().to_vec()),
            (
                "datasets/widget-counts.json",
                json!({
                    "name": "Widget counts",
                    "columns": columns,
                    "primaryKey": ["widget"],
                })
                .to_string()
                .into_bytes(),
            ),
            ("workflows/greet.yaml", workflow.to_string().into_bytes()),
            (
                "integrations/widgets.overlay.json",
                json!({ "actions": { "listWidgets": { "name": format!("Widgets ({version})") } } })
                    .to_string()
                    .into_bytes(),
            ),
            (
                "forms/greet.yaml",
                item_doc(
                    ItemKind::Form,
                    "greet",
                    json!({ "name": "Greet", "tags": ["Widgets", "Intake"],
                            "schema": { "type": "object", "properties": {} } }),
                ),
            ),
            (
                "scripts/hello.yaml",
                item_doc(
                    ItemKind::Script,
                    "hello",
                    json!({ "name": "Hello", "language": "python" }),
                ),
            ),
            (
                "scripts/hello.py",
                format!("result = {greeting:?}\n").into_bytes(),
            ),
            ("templates/starter.yaml", template.to_string().into_bytes()),
            (
                "snippets/greeting.yaml",
                item_doc(
                    ItemKind::Snippet,
                    "greeting",
                    json!({ "name": "Greeting", "tags": ["Widgets"], "format": "markdown",
                            "content": format!("# {greeting}\nHi {{{{ inputs.name }}}}\n") }),
                ),
            ),
            (
                "kb-templates/widget-fix.yaml",
                format!(
                    "name: Widget fix\ntitle: 'Widget fix: '\nvisibility: clients\ntags: [widgets]\nbody: |\n  ## {greeting}\n"
                )
                .into_bytes(),
            ),
            (
                "standards/widget-standards.json",
                json!({ "standards": [{
                    "key": "widgets.count-daily", "category": "Widgets",
                    "question": format!("Are widgets counted daily ({version})?"), "priority": "low",
                }] })
                .to_string()
                .into_bytes(),
            ),
            (
                "frameworks/widget-rules.json",
                json!({
                    "format": "huxley.framework/v1", "key": "ignored", "name": "Widget rules",
                    "version": version,
                    "requirements": [{ "ref": "W-1", "title": "Count widgets daily" }],
                })
                .to_string()
                .into_bytes(),
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        // 2.x drops the snippet, and the form's Intake tag.
        if version.starts_with("2.") {
            manifest.contents.snippets.clear();
            files.remove("snippets/greeting.yaml");
            files.insert(
                "forms/greet.yaml".into(),
                item_doc(
                    ItemKind::Form,
                    "greet",
                    json!({ "name": "Greet", "tags": ["Widgets"],
                            "schema": { "type": "object", "properties": {} } }),
                ),
            );
        }
        huxley_packs::build(manifest, &files, signed.then_some((&self.key, "Contoso"))).unwrap()
    }
}

/// A form's, script's or snippet's pack file (ADR-130).
#[allow(clippy::needless_pass_by_value)] // called with json!(…) literals
fn item_doc(kind: ItemKind, key: &str, flat: Value) -> Vec<u8> {
    huxley_hwf::item::to_file(kind, key, &flat)
        .unwrap()
        .into_bytes()
}

/// The pack with one file's contents replaced, as an attacker would.
fn rewrite(pack: &[u8], name: &str, content: &[u8]) -> Vec<u8> {
    use std::io::{Read as _, Write as _};
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(pack)).unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(&mut out);
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).unwrap();
        let entry = file.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        writer
            .start_file(&entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer
            .write_all(if entry == name { content } else { &bytes })
            .unwrap();
    }
    writer.finish().unwrap();
    out.into_inner()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn packs_are_reviewed_installed_and_upgraded() {
    let Some(s) = setup().await else { return };
    // The review: what it adds, where it connects, its scripts, its signer.
    let (status, review) = s.upload(&s.owner, s.pack("1.0.0", "hello", true)).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["trust"]["status"], "trusted");
    assert_eq!(review["installedVersion"], Value::Null);
    assert_eq!(
        review["egress"],
        json!(["hooks.example.net", "widgets.example.com"])
    );
    assert_eq!(
        review["scripts"],
        json!([{ "key": "hello", "language": "python" }])
    );
    // Each item's files can be read before installing.
    let item = |kind: &str, key: &str| {
        review["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == kind && i["key"] == key)
            .unwrap()
            .clone()
    };
    let workflow = item("workflows", "greet");
    assert_eq!(workflow["files"][0]["path"], "workflows/greet.yaml");
    assert_eq!(workflow["files"][0]["language"], "yaml");
    assert!(
        workflow["files"][0]["text"]
            .as_str()
            .unwrap()
            .contains("hooks.example.net/ping"),
        "{workflow}"
    );
    let script = item("scripts", "hello");
    let paths: Vec<&str> = script["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["scripts/hello.py", "scripts/hello.yaml"]);
    assert_eq!(script["files"][0]["language"], "python");
    let actions: Vec<&str> = review["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["add"; 10]);

    // Installing needs the version reviewed.
    let (status, _) = s.install(&s.owner, &review, "9.9.9").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, installed) = s.install(&s.owner, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let workflow_id = installed["items"]["workflows"]["greet"]
        .as_str()
        .unwrap()
        .to_owned();
    let script_id = installed["items"]["scripts"]["hello"]
        .as_str()
        .unwrap()
        .to_owned();
    // The upload is used up.
    let (status, _) = s.install(&s.owner, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Workflows arrive published, with their triggers (but manual) off.
    let (_, workflow) = s.get(&format!("/api/v1/workflows/{workflow_id}")).await;
    assert_eq!(workflow["currentVersion"], 1, "{workflow}");
    let off = |document: &Value| -> Vec<(String, bool)> {
        document["spec"]["triggers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                let id = t["id"].as_str().or(t["type"].as_str()).unwrap().to_owned();
                (id, t["disabled"] == true)
            })
            .collect()
    };
    let (_, v1) = s
        .get(&format!("/api/v1/workflows/{workflow_id}/versions/1"))
        .await;
    assert_eq!(
        off(&v1["document"]),
        [
            ("manual".to_owned(), false),
            ("nightly".to_owned(), true),
            ("hook".to_owned(), true)
        ],
        "{v1}"
    );
    assert_eq!(v1["notes"], "From pack contoso/widgets 1.0.0");

    // Someone switches the schedule on; an upgrade keeps it on.
    let mut document = workflow["draft"].clone();
    document["spec"]["triggers"][1]
        .as_object_mut()
        .unwrap()
        .remove("disabled");
    let body = json!({ "revision": workflow["revision"], "document": document });
    let (status, saved) = s
        .send(
            &s.owner,
            "PUT",
            &format!("/api/v1/workflows/{workflow_id}/draft"),
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, published) = s
        .send(
            &s.owner,
            "POST",
            &format!("/api/v1/workflows/{workflow_id}/publish"),
            "application/json",
            b"{}".to_vec(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    let (_, list) = s.get(&format!("/api/v1/packs?orgId={}", s.org)).await;
    assert_eq!(list[0]["key"], "contoso/widgets");
    assert_eq!(list[0]["trust"], "trusted");

    // An upgrade updates what it installed, in place.
    let (_, review) = s
        .upload(&s.owner, s.pack("1.1.0", "hello again", false))
        .await;
    assert_eq!(review["trust"]["status"], "unsigned");
    assert_eq!(review["installedVersion"], "1.0.0");
    assert!(
        review["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["action"] == "update"),
        "{review}"
    );
    // The pack's overlay differs from the one installed: the installer
    // chooses. Kept by default.
    let integration = review["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "integrations")
        .unwrap()
        .clone();
    assert!(
        integration["overlayChoice"]["installed"]
            .as_str()
            .unwrap()
            .contains("Widgets (1.0.0)"),
        "{integration}"
    );
    let (status, upgraded) = s.install(&s.owner, &review, "1.1.0").await;
    assert_eq!(status, StatusCode::CREATED, "{upgraded}");
    let integration_id = upgraded["items"]["integrations"]["widgets"]
        .as_str()
        .unwrap()
        .to_owned();
    let overlay_name = || async {
        let (_, detail) = s
            .get(&format!("/api/v1/integrations/{integration_id}"))
            .await;
        detail["overlay"]["actions"]["listWidgets"]["name"].clone()
    };
    assert_eq!(overlay_name().await, "Widgets (1.0.0)");
    // Chosen, the pack's overlay replaces it.
    let (_, again) = s
        .upload(&s.owner, s.pack("1.1.0", "hello again", false))
        .await;
    let (status, installed) = s
        .install_with(&s.owner, &again, "1.1.0", &["widgets"])
        .await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    assert_eq!(overlay_name().await, "Widgets (1.1.0)");
    assert_eq!(
        upgraded["items"]["workflows"]["greet"],
        workflow_id.as_str()
    );
    assert_eq!(upgraded["items"]["scripts"]["hello"], script_id.as_str());
    let (_, workflow) = s.get(&format!("/api/v1/workflows/{workflow_id}")).await;
    assert!(workflow.to_string().contains("hello again"), "{workflow}");
    assert_eq!(workflow["currentVersion"], 3, "{workflow}");
    let (_, v3) = s
        .get(&format!("/api/v1/workflows/{workflow_id}/versions/3"))
        .await;
    assert!(v3.to_string().contains("hello again"), "{v3}");
    assert_eq!(
        off(&v3["document"]),
        [
            ("manual".to_owned(), false),
            ("nightly".to_owned(), false),
            ("hook".to_owned(), true)
        ],
        "{v3}"
    );
    let (_, script) = s.get(&format!("/api/v1/scripts/{script_id}")).await;
    assert!(script.to_string().contains("hello again"), "{script}");
    // Its snippet got a new version.
    let snippet_id = upgraded["items"]["snippets"]["greeting"].as_str().unwrap();
    let (_, snippet) = s.get(&format!("/api/v1/snippets/{snippet_id}")).await;
    assert_eq!(
        snippet["content"], "# hello again\nHi {{ inputs.name }}\n",
        "{snippet}"
    );
    assert_eq!(snippet["currentVersion"], 2, "{snippet}");
    assert_eq!(snippet["format"], "markdown");
    // The dataset gained its new column, in place.
    // The pack's framework is imported for the instance, a version per pack version.
    assert!(
        upgraded["items"]["frameworks"]["widget-rules"].is_string(),
        "{upgraded}"
    );
    // And its standards, updated in place.
    assert!(
        upgraded["items"]["standards"]["widget-standards"].is_string(),
        "{upgraded}"
    );
    let dataset_id = upgraded["items"]["datasets"]["widget-counts"]
        .as_str()
        .unwrap();
    let (_, dataset) = s.get(&format!("/api/v1/datasets/{dataset_id}")).await;
    assert_eq!(
        dataset["columns"].as_array().map(Vec::len),
        Some(3),
        "{dataset}"
    );
    // The pack's template was replaced, not duplicated.
    let (_, templates) = s.get(&format!("/api/v1/templates?orgId={}", s.org)).await;
    let starters = templates
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["name"] == "Widget starter")
        .count();
    assert_eq!(starters, 1);

    // Audited.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'pack.installed' AND org_id = $1",
    )
    .bind(s.org)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    // 1.0.0, 1.1.0, and 1.1.0 again with the pack's overlay.
    assert_eq!(audited, 3);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one upgrade, start to finish
async fn upgrades_keep_what_was_changed_here_unless_chosen() {
    let Some(s) = setup().await else { return };
    let (_, review) = s.upload(&s.owner, s.pack("1.0.0", "hello", true)).await;
    assert_eq!(review["versionChange"], "new");
    let (status, installed) = s.install(&s.owner, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let id = |kind: &str, key: &str| installed["items"][kind][key].as_str().unwrap().to_owned();
    let (snippet, form) = (id("snippets", "greeting"), id("forms", "greet"));

    // Here: an unpublished draft of the script, the form renamed.
    let script = id("scripts", "hello");
    let (_, current) = s.get(&format!("/api/v1/scripts/{script}")).await;
    let body = json!({ "source": "result = 'mine'\n", "revision": current["revision"] });
    let (status, saved) = s
        .send(
            &s.owner,
            "PUT",
            &format!("/api/v1/scripts/{script}/draft"),
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let body = json!({ "name": "Our greeting form" });
    let (status, renamed) = s
        .send(
            &s.owner,
            "PUT",
            &format!("/api/v1/forms/{form}"),
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");

    // 2.0.0, unsigned: the review says what an upgrade would change here.
    let (_, review) = s
        .upload(&s.owner, s.pack("2.0.0", "hello two", false))
        .await;
    assert_eq!(review["versionChange"], "upgrade");
    assert!(
        review["trustChange"]
            .as_str()
            .unwrap()
            .contains("isn't signed"),
        "{review}"
    );
    let item = |kind: &str, key: &str| {
        review["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == kind && i["key"] == key)
            .unwrap()
            .clone()
    };
    assert_eq!(item("scripts", "hello")["draftChoice"], true);
    assert_eq!(item("workflows", "greet")["draftChoice"], false);
    let settings = &item("forms", "greet")["settingsChoice"];
    assert!(
        settings["installed"]
            .as_str()
            .unwrap()
            .contains("Our greeting form"),
        "{settings}"
    );
    assert_eq!(
        review["removed"],
        json!([{ "kind": "snippets", "key": "greeting", "archivable": true }])
    );
    // What would change, file by file: only real changes (the integration's
    // spec is the same, only its overlay differs).
    let changed = |kind: &str, key: &str| -> Vec<String> {
        item(kind, key)["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["path"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        changed("integrations", "widgets"),
        ["integrations/widgets.overlay.json"]
    );
    assert_eq!(changed("scripts", "hello"), ["scripts/hello.py"]);
    let script_change = &item("scripts", "hello")["changes"][0];
    assert!(
        script_change["installed"]
            .as_str()
            .unwrap()
            .contains(r#"= "hello""#),
        "{script_change}"
    );
    assert!(
        script_change["pack"]
            .as_str()
            .unwrap()
            .contains("hello two"),
        "{script_change}"
    );
    assert_eq!(changed("workflows", "greet"), ["workflows/greet.yaml"]);
    // Its inputs and outputs are the same: nothing breaks.
    let impact = &item("workflows", "greet")["workflowImpact"];
    assert_eq!(
        (&impact["breaking"], &impact["changes"]),
        (&json!(false), &json!([])),
        "{impact}"
    );
    assert!(item("integrations", "widgets")["integrationImpact"].is_null());

    // Upgraded with the defaults: the draft, the name and the snippet stay.
    let (status, upgraded) = s.install(&s.owner, &review, "2.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{upgraded}");
    let (_, kept) = s.get(&format!("/api/v1/scripts/{script}")).await;
    assert_eq!(kept["currentVersion"], 1, "{kept}");
    assert_eq!(kept["draft"]["source"], "result = 'mine'\n");
    let (_, form_now) = s.get(&format!("/api/v1/forms/{form}")).await;
    assert_eq!(form_now["name"], "Our greeting form");
    let (_, snippet_now) = s.get(&format!("/api/v1/snippets/{snippet}")).await;
    assert_eq!(snippet_now["archived"], false);
    // The tag 2.0.0 no longer gives the form came off; the other stayed.
    let (_, applied) = s.get("/api/v1/folders/tags?kind=form").await;
    let (_, tags) = s.get("/api/v1/tags").await;
    let names: Vec<String> = applied
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["itemId"] == json!(form))
        .filter_map(|t| {
            tags.as_array()?
                .iter()
                .find(|tag| tag["id"] == t["tagId"])
                .and_then(|tag| tag["name"].as_str().map(str::to_owned))
        })
        .collect();
    assert!(
        names.contains(&"Widgets".to_owned()) && !names.contains(&"Intake".to_owned()),
        "{tags}"
    );

    // Again, choosing the pack's: the script upgraded, the form renamed back,
    // the dropped snippet archived. Same version: the review says so.
    let (_, again) = s
        .upload(&s.owner, s.pack("2.0.0", "hello two", false))
        .await;
    assert_eq!(again["versionChange"], "same");
    let uri = format!(
        "/api/v1/packs/uploads/{}/install",
        again["uploadId"].as_str().unwrap()
    );
    let body = json!({ "orgId": s.org, "version": "2.0.0", "replaceDrafts": ["scripts/hello"],
                       "replaceSettings": ["forms/greet"], "archiveRemoved": ["snippets/greeting"] });
    let (status, done) = s
        .send(
            &s.owner,
            "POST",
            &uri,
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{done}");
    let (_, replaced) = s.get(&format!("/api/v1/scripts/{script}")).await;
    assert_eq!(replaced["currentVersion"], 2, "{replaced}");
    assert!(replaced["source"].as_str().unwrap().contains("hello two"));
    let (_, form_now) = s.get(&format!("/api/v1/forms/{form}")).await;
    assert_eq!(form_now["name"], "Greet");
    let (_, snippet_now) = s.get(&format!("/api/v1/snippets/{snippet}")).await;
    assert_eq!(snippet_now["archived"], true);

    // Each version installed is kept (once): roll back to 1.0.0 by
    // reviewing it from the history, a downgrade like any other.
    let (_, history) = s
        .get(&format!("/api/v1/packs/history?orgId={}", s.org))
        .await;
    let versions: Vec<&str> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["version"].as_str().unwrap())
        .collect();
    assert_eq!(versions, ["2.0.0", "1.0.0"], "{history}");
    let first = history[1]["id"].as_str().unwrap();
    let (status, older) = s
        .send(
            &s.owner,
            "POST",
            &format!("/api/v1/packs/history/{first}/review?orgId={}", s.org),
            "application/json",
            Vec::new(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{older}");
    assert_eq!(older["versionChange"], "downgrade");
    assert_eq!(older["version"], "1.0.0");
    // Signed again, as 1.0.0 was: no warning about who signed it.
    assert!(older["trustChange"].is_null(), "{older}");
    let (status, rolled) = s.install_with(&s.owner, &older, "1.0.0", &[]).await;
    assert_eq!(status, StatusCode::CREATED, "{rolled}");
    let (_, back) = s.get(&format!("/api/v1/scripts/{script}")).await;
    assert!(back["source"].as_str().unwrap().contains("hello"), "{back}");
    let (_, installed) = s.get(&format!("/api/v1/packs?orgId={}", s.org)).await;
    assert_eq!(installed[0]["version"], "1.0.0");
}

#[tokio::test]
async fn conflicts_tampering_and_access() {
    let Some(s) = setup().await else { return };
    // Something of the same key that the pack didn't install is never
    // overwritten.
    let body = json!({ "orgId": s.org,
        "form": { "key": "greet", "name": "Mine", "schema": { "type": "object", "properties": {} } } });
    let (status, created) = s
        .send(
            &s.owner,
            "POST",
            "/api/v1/forms",
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert!(status.is_success(), "{created}");
    let (_, review) = s.upload(&s.owner, s.pack("1.0.0", "hello", true)).await;
    let form = review["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "forms")
        .unwrap();
    assert_eq!(form["action"], "conflict");
    let (status, problem) = s.install(&s.owner, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    // Nothing was installed.
    let (_, list) = s.get(&format!("/api/v1/packs?orgId={}", s.org)).await;
    assert_eq!(list, json!([]));
    let (_, integrations) = s
        .get(&format!("/api/v1/integrations?orgId={}", s.org))
        .await;
    let org = s.org.to_string();
    assert!(
        !integrations
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["orgId"] == org.as_str() && i["key"] == "widgets"),
        "the integration wasn't added"
    );

    // A tampered pack is refused at upload.
    let bytes = rewrite(
        &s.pack("1.0.0", "hello", true),
        "scripts/hello.py",
        b"import os\n",
    );
    let (status, problem) = s.upload(&s.owner, bytes).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        problem["detail"]
            .as_str()
            .unwrap()
            .contains("scripts/hello.py"),
        "{problem}"
    );

    // Someone without access can't upload, and can't see others' uploads.
    let stranger = login(&s.app, &user(&s.pools, false).await).await;
    let (status, _) = s.upload(&stranger, s.pack("1.0.0", "hello", true)).await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    let (status, _) = s.install(&stranger, &review, "1.0.0").await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
}

#[tokio::test]
async fn installing_needs_the_permissions_for_what_it_adds() {
    let Some(s) = setup().await else { return };
    // A role that may install packs, but not manage integrations, forms,
    // scripts or workflows.
    let (owner_id, _) = user_with_id(&s.pools, true).await;
    let (installer_id, installer_email) = user_with_id(&s.pools, false).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let owner = huxley_authz::load_principal(&mut tx, owner_id)
        .await
        .unwrap();
    let role = huxley_authz::roles::create(
        &mut tx,
        &ctx,
        &owner,
        &huxley_authz::roles::RoleInput {
            key: None,
            name: unique("Pack installer"),
            description: String::new(),
            permissions: vec!["pack:install".into(), "org:read".into()],
        },
    )
    .await
    .unwrap();
    huxley_authz::assign(&mut tx, &ctx, &owner, installer_id, role.id, s.org, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let installer = login(&s.app, &installer_email).await;

    // They can upload and review it...
    let (status, review) = s.upload(&installer, s.pack("1.0.0", "hello", true)).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    // ...but not install what they couldn't add by hand.
    let (status, _) = s.install(&installer, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, list) = s.get(&format!("/api/v1/packs?orgId={}", s.org)).await;
    assert_eq!(list, json!([]));
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn exported_packs_install_elsewhere() {
    let Some(s) = setup().await else { return };
    let (_, review) = s.upload(&s.owner, s.pack("1.0.0", "hello", true)).await;
    let (_, installed) = s.install(&s.owner, &review, "1.0.0").await;
    let items = &installed["items"];
    let ids = |kind: &str| json!([items[kind].as_object().unwrap().values().next().unwrap()]);
    let first = |kind: &str| {
        items[kind]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    };

    // The pack's tags are added (made as needed); a workflow's aren't kept
    // in its document.
    let names = |tags: &Value| {
        let mut names: Vec<String> = tags
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    };
    let (_, on) = s
        .get(&format!("/api/v1/entities/form/{}/tags", first("forms")))
        .await;
    assert_eq!(names(&on), ["Intake", "Widgets"]);
    let workflow = first("workflows");
    let (_, on) = s
        .get(&format!("/api/v1/entities/workflow/{workflow}/tags"))
        .await;
    assert_eq!(names(&on), ["Widgets"]);
    let (_, detail) = s.get(&format!("/api/v1/workflows/{workflow}")).await;
    assert!(
        detail["draft"]["metadata"].get("tags").is_none(),
        "{detail}"
    );
    // A secret slot limited to this installation's vault items: the slot
    // travels, the items' IDs don't.
    sqlx::query("UPDATE script_versions SET secrets = $2 WHERE script_id = $1::text::uuid")
        .bind(first("scripts"))
        .bind(json!([{ "name": "api_key", "allowedItems": [Uuid::now_v7()] }]))
        .execute(&s.pools.owner)
        .await
        .unwrap();
    let request = json!({
        "orgId": s.org, "key": "contoso/exported", "name": "Exported", "version": "2.0.0",
        "publisher": "Contoso", "integrations": ids("integrations"), "workflows": ids("workflows"),
        "forms": ids("forms"), "scripts": ids("scripts"), "snippets": ids("snippets"),
        "kbTemplates": ids("kb_templates")
    });
    let (status, bytes) = s.export(&request).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let pack = huxley_packs::Pack::read(&bytes).unwrap();
    assert_eq!(pack.manifest.key, "contoso/exported");
    assert_eq!(pack.manifest.contents.scripts, ["hello"]);
    assert!(pack.signature.is_none());
    assert!(pack.text("scripts/hello.py").unwrap().contains("hello"));
    assert_eq!(pack.manifest.contents.snippets, ["greeting"]);
    assert!(
        pack.text("snippets/greeting.yaml")
            .unwrap()
            .contains("# hello")
    );

    let form: Value = serde_saphyr::from_str(pack.text("forms/greet.yaml").unwrap()).unwrap();
    assert_eq!(form["kind"], "Form");
    assert_eq!(form["metadata"]["tags"], json!(["Intake", "Widgets"]));
    let exported: Value =
        serde_saphyr::from_str(pack.text("workflows/greet.yaml").unwrap()).unwrap();
    assert_eq!(exported["metadata"]["tags"], json!(["Widgets"]));
    let script: Value = serde_saphyr::from_str(pack.text("scripts/hello.yaml").unwrap()).unwrap();
    assert_eq!(script["spec"]["language"], "python");
    assert_eq!(script["spec"]["secrets"], json!([{ "name": "api_key" }]));
    assert!(
        script["metadata"].get("tags").is_none(),
        "untagged: none written"
    );

    assert_eq!(pack.manifest.contents.kb_templates, ["widget-fix"]);
    let template = pack.text("kb-templates/widget-fix.yaml").unwrap();
    assert!(
        template.contains("## hello") && template.contains("clients"),
        "{template}"
    );

    // It installs in another organization, as new items.
    let other = s.new_org().await;
    let (status, review) = s.upload_to(&s.owner, other, bytes).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["trust"]["status"], "unsigned");
    assert!(
        review["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["action"] == "add"),
        "{review}"
    );
    let uri = format!(
        "/api/v1/packs/uploads/{}/install",
        review["uploadId"].as_str().unwrap()
    );
    let body = json!({ "orgId": other, "version": "2.0.0" })
        .to_string()
        .into_bytes();
    let (status, installed) = s
        .send(&s.owner, "POST", &uri, "application/json", body)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let there = installed["items"]["snippets"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    let (_, on) = s
        .get(&format!(
            "/api/v1/entities/snippet/{}/tags",
            there.as_str().unwrap()
        ))
        .await;
    assert_eq!(names(&on), ["Widgets"]);

    // Only this organization's items can be exported from it.
    let foreign = json!({ "orgId": other, "key": "contoso/x", "name": "X", "version": "1.0.0",
                          "scripts": ids("scripts") });
    let (status, _) = s.export(&foreign).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn integrations_are_packs_from_outside_the_binary() {
    let Some(s) = setup().await else { return };
    // None of the built-in packs adds an integration: they come from a
    // registry, or an upload.
    let (_, builtins) = s.get("/api/v1/packs/builtin").await;
    assert!(
        builtins
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["contents"]["integrations"].is_null()),
        "{builtins}"
    );
    let (status, _) = s.get("/api/v1/integrations/catalog").await;
    assert!(status.is_client_error(), "{status}");

    // Huxley's own Microsoft Graph pack, uploaded: unsigned here (the
    // registry signs it), with its default overlay.
    let (status, review) = s.upload(&s.owner, published("msgraph")).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["trust"], json!({ "status": "unsigned" }));
    let version = review["version"].as_str().unwrap().to_owned();
    let (status, installed) = s.install(&s.owner, &review, &version).await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let id = installed["items"]["integrations"]["msgraph"]
        .as_str()
        .unwrap();
    let (_, added) = s.get(&format!("/api/v1/integrations/{id}")).await;
    assert!(
        added["overlay"]["actions"]["listUsers"]["pagination"].is_object(),
        "{added}"
    );

    // The ConnectWise Manage pack: its events and paging come with it.
    let (status, review) = s.upload(&s.owner, published("cwmanage")).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    let version = review["version"].as_str().unwrap().to_owned();
    let (status, installed) = s.install(&s.owner, &review, &version).await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let id = installed["items"]["integrations"]["cwmanage"]
        .as_str()
        .unwrap();
    let (_, added) = s.get(&format!("/api/v1/integrations/{id}")).await;
    assert_eq!(
        added["overlay"]["events"]["subscription"]["subscribe"]["action"], "postSystemCallbacks",
        "{added}"
    );
    assert!(
        added["overlay"]["actions"]["getServiceTickets"]["pagination"].is_object(),
        "{added}"
    );
    assert!(
        installed["items"]["workflows"]["cwmanage-sync-configurations"].is_string(),
        "{installed}"
    );
}

/// One of the packs Huxley publishes (`packs/<name>` at the repository
/// root), built unsigned.
fn published(name: &str) -> Vec<u8> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packs")
        .join(name);
    huxley_packs::build_folder(&dir, None).unwrap()
}

impl Setup {
    async fn call(&self, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
        let body = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        self.send(&self.owner, method, uri, "application/json", body)
            .await
    }

    async fn folders(&self) -> Vec<Value> {
        self.folders_of("workflow").await
    }

    async fn folders_of(&self, kind: &str) -> Vec<Value> {
        let (_, all) = self.get(&format!("/api/v1/folders?kind={kind}")).await;
        all.as_array()
            .unwrap()
            .iter()
            .filter(|f| f["orgId"] == self.org.to_string())
            .cloned()
            .collect()
    }
}

/// The built-in pack the folder test installs (`csat`).
const PACK_NAME: &str = "Satisfaction surveys";

#[tokio::test]
async fn installed_workflows_are_filed_and_the_system_folder_stays() {
    let Some(s) = setup().await else { return };
    // A built-in pack's workflows go to the System folder.
    let uri = format!("/api/v1/packs/builtin/huxley/csat?orgId={}", s.org);
    let (status, review) = s.call("POST", &uri, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    let version = review["version"].as_str().unwrap().to_owned();
    let (status, installed) = s.install(&s.owner, &review, &version).await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let run_command = installed["items"]["workflows"]["csat-survey"]
        .as_str()
        .unwrap()
        .to_owned();
    // Another pack's go to a folder named after it.
    let (_, review) = s.upload(&s.owner, s.pack("1.0.0", "hello", true)).await;
    let (status, installed) = s.install(&s.owner, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let greet = installed["items"]["workflows"]["greet"]
        .as_str()
        .unwrap()
        .to_owned();

    // ...in a subfolder of System named after the pack.
    let folders = s.folders().await;
    let system = folders
        .iter()
        .find(|f| f["system"] == true && f["parentId"].is_null())
        .unwrap();
    assert_eq!(
        (&system["name"], &system["items"]),
        (&json!("System"), &json!(0))
    );
    let system_id = system["id"].as_str().unwrap().to_owned();
    let pack_folder = folders
        .iter()
        .find(|f| f["parentId"] == json!(system_id))
        .unwrap();
    assert_eq!(
        (
            &pack_folder["name"],
            &pack_folder["system"],
            &pack_folder["items"]
        ),
        (&json!(PACK_NAME), &json!(true), &json!(2))
    );
    let pack_folder_id = pack_folder["id"].as_str().unwrap().to_owned();
    // Another pack's: in Packs / <pack name>, not at the top level.
    let widgets = folders.iter().find(|f| f["name"] == "Widgets").unwrap();
    assert_eq!(widgets["items"], 1);
    let packs = folders
        .iter()
        .find(|f| f["name"] == "Packs" && f["parentId"].is_null())
        .unwrap();
    assert_eq!(widgets["parentId"], packs["id"], "{widgets}");
    let (_, workflow) = s.get(&format!("/api/v1/workflows/{run_command}")).await;
    assert_eq!(
        (&workflow["system"], &workflow["folderId"]),
        (&json!(true), &json!(pack_folder_id))
    );

    datasets_are_filed_too(&s, &greet).await;

    // Installing again keeps one folder per pack.
    let before = s.folders().await;
    let (_, review) = s.call("POST", &uri, Value::Null).await;
    let (status, installed) = s.install(&s.owner, &review, &version).await;
    assert!(status.is_success(), "{installed}");
    let again = s.folders().await;
    assert_eq!(again.len(), before.len(), "{again:?}");

    // System and its pack folders stay as they are, and hold only built-in
    // workflows.
    for id in [&system_id, &pack_folder_id] {
        let folder_uri = format!("/api/v1/folders/{id}");
        let (status, _) = s
            .call("PATCH", &folder_uri, json!({ "name": "Mine" }))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = s.call("DELETE", &folder_uri, Value::Null).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = s
            .call(
                "POST",
                "/api/v1/folders",
                json!({ "kind": "workflow", "orgId": s.org, "folder": { "name": "Inside", "parentId": id } }),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    let moving = |ids: Vec<&str>, folder: Value| json!({ "kind": "workflow", "itemIds": ids, "folderId": folder });
    let (status, _) = s
        .call(
            "POST",
            "/api/v1/folders/move",
            moving(vec![&run_command], Value::Null),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = s
        .call(
            "POST",
            "/api/v1/folders/move",
            moving(vec![&greet], json!(pack_folder_id)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    folder_rules(&s, &greet).await;
}

/// A pack's datasets are filed in a folder named after it, in the
/// datasets' own tree, and items only go into folders of their own kind.
async fn datasets_are_filed_too(s: &Setup, greet: &str) {
    let (_, review) = s.upload(&s.owner, published("cwautomate")).await;
    let version = review["version"].as_str().unwrap().to_owned();
    let (status, installed) = s.install(&s.owner, &review, &version).await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let dataset_id = installed["items"]["datasets"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    let dataset_folders = s.folders_of("dataset").await;
    let dataset_pack = dataset_folders
        .iter()
        .find(|f| f["name"] == "ConnectWise Automate")
        .unwrap();
    assert_eq!(
        (&dataset_pack["kind"], &dataset_pack["system"]),
        (&json!("dataset"), &json!(false))
    );
    let (_, dataset) = s.get(&format!("/api/v1/datasets/{dataset_id}")).await;
    assert_eq!(dataset["folderId"], dataset_pack["id"]);
    // A workflow can't go into a dataset folder.
    let (_, mine) = s
        .call(
            "POST",
            "/api/v1/folders",
            json!({ "kind": "dataset", "orgId": s.org, "folder": { "name": "Mine", "parentId": null } }),
        )
        .await;
    let (status, problem) = s
        .call(
            "POST",
            "/api/v1/folders/move",
            json!({ "kind": "workflow", "itemIds": [greet], "folderId": mine["id"] }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
    // ...nor a dataset be moved as a workflow.
    let (status, _) = s
        .call(
            "POST",
            "/api/v1/folders/move",
            json!({ "kind": "workflow", "itemIds": [dataset_id], "folderId": null }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(
            "DELETE",
            &format!("/api/v1/folders/{}", mine["id"].as_str().unwrap()),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// Making, nesting, moving into, renaming and deleting folders.
async fn folder_rules(s: &Setup, greet: &str) {
    let make = |name: &str, parent: Value| json!({ "kind": "workflow", "orgId": s.org, "folder": { "name": name, "parentId": parent } });
    let (status, ops) = s
        .call("POST", "/api/v1/folders", make("Ops", Value::Null))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{ops}");
    let ops = ops["id"].as_str().unwrap().to_owned();
    let (status, _) = s
        .call("POST", "/api/v1/folders", make("ops", Value::Null))
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "names are unique among siblings"
    );
    let (status, daily) = s
        .call("POST", "/api/v1/folders", make("Daily", json!(ops)))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{daily}");
    let daily = daily["id"].as_str().unwrap().to_owned();
    // A folder can't go inside itself.
    let (status, _) = s
        .call(
            "PATCH",
            &format!("/api/v1/folders/{ops}"),
            json!({ "name": "Ops", "parentId": daily }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = s
        .call(
            "POST",
            "/api/v1/folders/move",
            json!({ "kind": "workflow", "itemIds": [greet], "folderId": daily }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = s.get(&format!("/api/v1/workflows?folderId={daily}")).await;
    let ids: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [greet]);

    // Deleting a folder moves what was in it up a level.
    let (status, _) = s
        .call("DELETE", &format!("/api/v1/folders/{daily}"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, workflow) = s.get(&format!("/api/v1/workflows/{greet}")).await;
    assert_eq!(workflow["folderId"], json!(ops));
    let (status, _) = s
        .call("DELETE", &format!("/api/v1/folders/{ops}"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, workflow) = s.get(&format!("/api/v1/workflows/{greet}")).await;
    assert_eq!(workflow["folderId"], Value::Null);
    assert!(s.folders().await.iter().all(|f| f["name"] != "Ops"));
}

/// Forms, scripts and datasets have folders too: each kind its own tree,
/// with its own permissions.
#[tokio::test]
async fn forms_scripts_and_datasets_have_folders() {
    let Some(s) = setup().await else { return };
    // A pack's new form and script go into Packs / <pack name>, in their own
    // kind's tree.
    let (_, review) = s.upload(&s.owner, s.pack("1.0.0", "hello", true)).await;
    let (status, installed) = s.install(&s.owner, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let first = |kind: &str| {
        installed["items"][kind]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (form, script) = (first("forms"), first("scripts"));
    for (kind, uri) in [
        ("form", format!("/api/v1/forms/{form}")),
        ("script", format!("/api/v1/scripts/{script}")),
    ] {
        let folders = s.folders_of(kind).await;
        assert_eq!(folders.len(), 2, "{folders:?}");
        let packs = folders.iter().find(|f| f["name"] == "Packs").unwrap();
        assert!(packs["parentId"].is_null(), "{packs}");
        let widgets = folders.iter().find(|f| f["name"] == "Widgets").unwrap();
        assert_eq!(
            (&widgets["parentId"], &widgets["kind"], &widgets["items"]),
            (&packs["id"], &json!(kind), &json!(1))
        );
        let (_, item) = s.get(&uri).await;
        assert_eq!(item["folderId"], widgets["id"], "{item}");
    }

    // Making a script folder inside it and moving the script there.
    let widgets = s
        .folders_of("script")
        .await
        .into_iter()
        .find(|f| f["name"] == "Widgets")
        .unwrap()["id"]
        .clone();
    let (status, daily) = s
        .call(
            "POST",
            "/api/v1/folders",
            json!({ "kind": "script", "orgId": s.org, "folder": { "name": "Daily", "parentId": widgets } }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{daily}");
    let (status, _) = s
        .call(
            "POST",
            "/api/v1/folders/move",
            json!({ "kind": "script", "itemIds": [script], "folderId": daily["id"] }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, item) = s.get(&format!("/api/v1/scripts/{script}")).await;
    assert_eq!(item["folderId"], daily["id"]);
    // A form folder can't hold a script folder.
    let form_folder = s.folders_of("form").await[0]["id"].clone();
    let (status, _) = s
        .call(
            "PATCH",
            &format!("/api/v1/folders/{}", daily["id"].as_str().unwrap()),
            json!({ "name": "Daily", "parentId": form_folder }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    form_fillers_see_form_folders(&s, &form, &form_folder).await;
}

/// Someone who can fill forms in sees form folders but can't change them,
/// and sees no script folders.
async fn form_fillers_see_form_folders(s: &Setup, form: &str, form_folder: &Value) {
    let (owner_id, _) = user_with_id(&s.pools, true).await;
    let (member_id, member_email) = user_with_id(&s.pools, false).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let owner = huxley_authz::load_principal(&mut tx, owner_id)
        .await
        .unwrap();
    let role = huxley_authz::roles::create(
        &mut tx,
        &ctx,
        &owner,
        &huxley_authz::roles::RoleInput {
            key: None,
            name: unique("Form filler"),
            description: String::new(),
            permissions: vec!["form:submit".into(), "org:read".into()],
        },
    )
    .await
    .unwrap();
    huxley_authz::assign(&mut tx, &ctx, &owner, member_id, role.id, s.org, false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let member = login(&s.app, &member_email).await;
    let (status, seen) = s
        .send(
            &member,
            "GET",
            "/api/v1/folders?kind=form",
            "application/json",
            Vec::new(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        seen.as_array()
            .unwrap()
            .iter()
            .any(|f| f["id"] == *form_folder),
        "{seen}"
    );
    let (_, seen) = s
        .send(
            &member,
            "GET",
            "/api/v1/folders?kind=script",
            "application/json",
            Vec::new(),
        )
        .await;
    assert!(
        seen.as_array()
            .unwrap()
            .iter()
            .all(|f| f["orgId"] != s.org.to_string()),
        "{seen}"
    );
    let (status, _) = s
        .send(
            &member,
            "POST",
            "/api/v1/folders",
            "application/json",
            json!({ "kind": "form", "orgId": s.org, "folder": { "name": "Nope", "parentId": null } })
            .to_string()
            .into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = s
        .send(
            &member,
            "POST",
            "/api/v1/folders/move",
            "application/json",
            json!({ "kind": "form", "itemIds": [form], "folderId": null })
                .to_string()
                .into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn versions_record_the_pack_they_came_from() {
    let Some(s) = setup().await else { return };
    let (_, review) = s.upload(&s.owner, s.pack("1.0.0", "hello", true)).await;
    let (status, installed) = s.install(&s.owner, &review, "1.0.0").await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let id = |kind: &str, key: &str| installed["items"][kind][key].as_str().unwrap().to_owned();
    let (workflow, script, snippet, integration, template) = (
        id("workflows", "greet"),
        id("scripts", "hello"),
        id("snippets", "greeting"),
        id("integrations", "widgets"),
        id("kb_templates", "widget-fix"),
    );
    let from =
        |version: &str| json!({ "key": "contoso/widgets", "name": "Widgets", "version": version });

    // Each versioned item's version, and the workflow's draft, name the pack.
    let (_, detail) = s.get(&format!("/api/v1/workflows/{workflow}")).await;
    assert_eq!(detail["draftPack"], from("1.0.0"), "{detail}");
    for kind in ["scripts", "snippets", "integrations"] {
        let item = match kind {
            "scripts" => &script,
            "snippets" => &snippet,
            _ => &integration,
        };
        let (status, versions) = s.get(&format!("/api/v1/{kind}/{item}/versions")).await;
        assert_eq!(status, StatusCode::OK, "{versions}");
        assert_eq!(versions[0]["pack"], from("1.0.0"), "{kind}: {versions}");
    }

    // Publishing the untouched draft carries the pack over.
    let publish = format!("/api/v1/workflows/{workflow}/publish");
    let (status, published) = s
        .send(
            &s.owner,
            "POST",
            &publish,
            "application/json",
            b"{}".to_vec(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["pack"], from("1.0.0"));

    // Changes made here: a script version, and an edited draft, published.
    let (_, current) = s.get(&format!("/api/v1/scripts/{script}")).await;
    let body = json!({ "source": "result = 'mine'\n", "revision": current["revision"] });
    let (status, saved) = s
        .send(
            &s.owner,
            "PUT",
            &format!("/api/v1/scripts/{script}/draft"),
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert!(status.is_success(), "{saved}");
    let (status, saved) = s
        .send(
            &s.owner,
            "POST",
            &format!("/api/v1/scripts/{script}/publish"),
            "application/json",
            json!({ "notes": "ours" }).to_string().into_bytes(),
        )
        .await;
    assert!(status.is_success(), "{saved}");
    let mut document = detail["draft"].clone();
    document["spec"]["steps"][0]["output"] = json!("ours");
    let body = json!({ "revision": detail["revision"], "document": document });
    let (status, saved) = s
        .send(
            &s.owner,
            "PUT",
            &format!("/api/v1/workflows/{workflow}/draft"),
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["draftPack"]["edited"], true, "{saved}");
    let (_, published) = s
        .send(
            &s.owner,
            "POST",
            &publish,
            "application/json",
            b"{}".to_vec(),
        )
        .await;
    assert_eq!(published["pack"]["edited"], true, "{published}");
    let (_, versions) = s.get(&format!("/api/v1/scripts/{script}/versions")).await;
    assert_eq!(versions[0]["pack"], Value::Null);

    // The knowledge template names its pack until it's changed here.
    let tpl = format!("/api/v1/kb/templates/{template}");
    let (_, t) = s.get(&tpl).await;
    assert_eq!(t["pack"], from("1.0.0"), "{t}");
    assert_eq!(
        (t["key"].as_str(), t["visibility"].as_str()),
        (Some("widget-fix"), Some("clients"))
    );
    let body = json!({ "name": "Widget fix", "body": "Ours.", "version": t["version"] });
    let (status, t) = s
        .send(
            &s.owner,
            "PUT",
            &tpl,
            "application/json",
            body.to_string().into_bytes(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["pack"]["edited"], true, "{t}");

    // The upgrade's review says which items it would replace changes in.
    let (_, review) = s.upload(&s.owner, s.pack("1.1.0", "hello", false)).await;
    let changed: Vec<(&str, &str)> = review["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["changedHere"] == true)
        .map(|i| (i["kind"].as_str().unwrap(), i["key"].as_str().unwrap()))
        .collect();
    assert_eq!(
        changed,
        [
            ("workflows", "greet"),
            ("scripts", "hello"),
            ("kb_templates", "widget-fix")
        ],
        "{review}"
    );
    let (status, _) = s.install(&s.owner, &review, "1.1.0").await;
    assert_eq!(status, StatusCode::CREATED);
    // Afterwards: the script's new version and the new draft are the pack's.
    let (_, versions) = s.get(&format!("/api/v1/scripts/{script}/versions")).await;
    assert_eq!(versions[0]["pack"], from("1.1.0"), "{versions}");
    let (_, detail) = s.get(&format!("/api/v1/workflows/{workflow}")).await;
    assert_eq!(detail["draftPack"], from("1.1.0"), "{detail}");
    let (_, t) = s.get(&tpl).await;
    assert_eq!(t["pack"], from("1.1.0"), "{t}");
    assert_eq!(t["body"], "## hello", "the pack's text replaces ours");
    // Unchanged content saves no new version: the snippet's stays 1.0.0's.
    let (_, versions) = s.get(&format!("/api/v1/snippets/{snippet}/versions")).await;
    assert_eq!(versions.as_array().map(Vec::len), Some(1), "{versions}");
    assert_eq!(versions[0]["pack"], from("1.0.0"));
}

impl Setup {
    async fn json(&self, method: &str, uri: &str, body: &Value) -> (StatusCode, Value) {
        self.send(
            &self.owner,
            method,
            uri,
            "application/json",
            body.to_string().into_bytes(),
        )
        .await
    }

    /// Installs an uploaded pack's `version` in `org`.
    async fn install_in(&self, org: Uuid, review: &Value, version: &str) -> Value {
        let uri = format!(
            "/api/v1/packs/uploads/{}/install",
            review["uploadId"].as_str().unwrap()
        );
        let (status, installed) = self
            .json("POST", &uri, &json!({ "orgId": org, "version": version }))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{installed}");
        installed
    }

    /// Organization `org`'s project with `key`.
    async fn project_in(&self, org: Uuid, key: &str) -> Value {
        let (_, all) = self
            .get(&format!(
                "/api/v1/engine-projects?orgId={org}&archived=true"
            ))
            .await;
        all.as_array()
            .unwrap()
            .iter()
            .find(|p| p["key"] == key)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// A project's pages: slug, title and body, in order.
    async fn pages_of(&self, project: &Value) -> Vec<(String, String, String)> {
        let id = project["id"].as_str().unwrap();
        let (_, list) = self
            .get(&format!("/api/v1/engine-projects/{id}/pages"))
            .await;
        let mut out = Vec::new();
        for p in list.as_array().unwrap() {
            let slug = p["slug"].as_str().unwrap();
            let (_, page) = self
                .get(&format!("/api/v1/engine-projects/{id}/pages/{slug}"))
                .await;
            out.push((
                slug.to_owned(),
                page["title"].as_str().unwrap().to_owned(),
                page["body"].as_str().unwrap().to_owned(),
            ));
        }
        out
    }

    async fn write_page(&self, project: &Value, slug: &str, body: &str) {
        let id = project["id"].as_str().unwrap();
        let (_, page) = self
            .get(&format!("/api/v1/engine-projects/{id}/pages/{slug}"))
            .await;
        let (status, saved) = self
            .json(
                "PATCH",
                &format!("/api/v1/engine-projects/{id}/pages/{slug}"),
                &json!({ "revision": page["revision"], "body": body }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
}

/// The review's page actions, by slug.
fn page_actions(review: &Value) -> BTreeMap<String, String> {
    review["project"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["slug"].as_str().unwrap().to_owned(),
                p["action"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn actions(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn engine_projects_and_their_knowledge_travel_in_packs() {
    let Some(s) = setup().await else { return };
    // A project with a workflow and two knowledge pages.
    let (status, project) = s
        .json(
            "POST",
            "/api/v1/engine-projects",
            &json!({ "orgId": s.org, "key": "new-starters", "name": "New starters",
                     "description": "Onboarding" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, workflow) = s
        .json(
            "POST",
            "/api/v1/workflows",
            &json!({ "orgId": s.org, "projectId": project_id, "document": {
                "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
                "metadata": { "key": "onboard", "name": "Onboard" },
                "spec": { "steps": [{ "id": "hi", "type": "transform", "output": "hi" }] } } }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{workflow}");
    let pages = format!("/api/v1/engine-projects/{project_id}/pages");
    for (slug, title, body) in [
        ("overview", "Overview", "# What it's for\n\nNew starters.\n"),
        ("conventions", "Conventions", "- Keys are kebab-case\n"),
    ] {
        let (status, made) = s
            .json(
                "POST",
                &pages,
                &json!({ "slug": slug, "title": title, "body": body }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
    }
    let export = |version: &str| {
        json!({ "orgId": s.org, "key": "contoso/new-starters", "name": "New starters",
                "version": version, "workflows": [workflow["id"]], "projectId": project_id })
    };
    let (status, v1) = s.export(&export("1.0.0")).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&v1));
    let pack = huxley_packs::Pack::read(&v1).unwrap();
    let manifest = pack.manifest.project.as_ref().unwrap();
    assert_eq!(
        (manifest.key.as_str(), manifest.name.as_str()),
        ("new-starters", "New starters")
    );
    assert_eq!(manifest.description.as_deref(), Some("Onboarding"));
    assert_eq!(
        pack.text("knowledge/01-overview.md").unwrap(),
        "---\ntitle: Overview\n---\n# What it's for\n\nNew starters.\n"
    );
    assert!(pack.text("knowledge/02-conventions.md").is_some());

    // Into an organization without the project: it's made, with the
    // workflow in it and the pages written.
    let other = s.new_org().await;
    let (status, review) = s.upload_to(&s.owner, other, v1.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["project"]["action"], "add", "{review}");
    assert_eq!(
        page_actions(&review),
        actions(&[("conventions", "add"), ("overview", "add")])
    );
    let installed = s.install_in(other, &review, "1.0.0").await;
    let made = s.project_in(other, "new-starters").await;
    assert_eq!(made["name"], "New starters");
    assert_eq!(made["description"], "Onboarding");
    assert_eq!(made["counts"]["workflows"], 1);
    let (_, items) = s
        .get(&format!(
            "/api/v1/engine-projects/{}/items",
            made["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(
        items["workflows"][0]["id"], installed["items"]["workflows"]["onboard"],
        "{items}"
    );
    let written = s.pages_of(&made).await;
    assert_eq!(
        written
            .iter()
            .map(|(slug, title, _)| (slug.as_str(), title.as_str()))
            .collect::<Vec<_>>(),
        [("overview", "Overview"), ("conventions", "Conventions")]
    );
    assert_eq!(written[0].2, "# What it's for\n\nNew starters.\n");

    // Into an organization that has the project already: the items join
    // it, and its own page with the same slug isn't overwritten.
    let third = s.new_org().await;
    let (_, theirs) = s
        .json(
            "POST",
            "/api/v1/engine-projects",
            &json!({ "orgId": third, "key": "new-starters", "name": "Starters here" }),
        )
        .await;
    let (status, _) = s
        .json(
            "POST",
            &format!(
                "/api/v1/engine-projects/{}/pages",
                theirs["id"].as_str().unwrap()
            ),
            &json!({ "slug": "overview", "title": "Ours", "body": "Our own notes\n" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, review) = s.upload_to(&s.owner, third, v1.clone()).await;
    assert_eq!(review["project"]["action"], "join", "{review}");
    assert_eq!(review["project"]["existingName"], "Starters here");
    assert_eq!(
        page_actions(&review),
        actions(&[("conventions", "add"), ("overview", "kept_existing")])
    );
    s.install_in(third, &review, "1.0.0").await;
    let joined = s.project_in(third, "new-starters").await;
    assert_eq!(joined["id"], theirs["id"]);
    assert_eq!(joined["name"], "Starters here", "its name stays");
    assert_eq!(joined["counts"]["workflows"], 1);
    let written = s.pages_of(&joined).await;
    assert_eq!(
        written[0],
        ("overview".into(), "Ours".into(), "Our own notes\n".into())
    );
    assert_eq!(written[1].0, "conventions");

    // Version 2 changes both pages and adds one. In `other`, conventions
    // was edited since the install: it's kept; overview is updated.
    s.write_page(
        &project,
        "overview",
        "# What it's for\n\nNew starters, v2.\n",
    )
    .await;
    s.write_page(&project, "conventions", "- Keys are kebab-case\n- v2\n")
        .await;
    let (status, made_page) = s
        .json(
            "POST",
            &pages,
            &json!({ "slug": "glossary", "title": "Glossary", "body": "HR: people\n" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made_page}");
    let (_, v2) = s.export(&export("2.0.0")).await;
    s.write_page(&made, "conventions", "- Ours now\n").await;
    let (_, review) = s.upload_to(&s.owner, other, v2).await;
    assert_eq!(review["versionChange"], "upgrade");
    assert_eq!(review["project"]["action"], "join");
    assert_eq!(
        page_actions(&review),
        actions(&[
            ("conventions", "kept_edited"),
            ("glossary", "add"),
            ("overview", "update")
        ])
    );
    // The review shows what an update changes.
    let overview = review["project"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["slug"] == "overview")
        .unwrap();
    assert_eq!(overview["changes"][0]["path"], "knowledge/01-overview.md");
    assert!(
        overview["changes"][0]["installed"]
            .as_str()
            .unwrap()
            .contains("New starters.\n")
    );
    assert!(
        overview["changes"][0]["pack"]
            .as_str()
            .unwrap()
            .contains("New starters, v2.")
    );
    s.install_in(other, &review, "2.0.0").await;
    let written = s.pages_of(&made).await;
    let body = |slug: &str| {
        written
            .iter()
            .find(|(s, _, _)| s == slug)
            .map(|(_, _, b)| b.clone())
            .unwrap()
    };
    assert_eq!(body("overview"), "# What it's for\n\nNew starters, v2.\n");
    assert_eq!(body("conventions"), "- Ours now\n", "edited here: kept");
    assert_eq!(body("glossary"), "HR: people\n");

    // Rolling back to 1.0.0 puts the pack's unedited pages back; the page
    // only 2.0.0 had stays.
    let (_, history) = s.get(&format!("/api/v1/packs/history?orgId={other}")).await;
    let first = history
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["version"] == "1.0.0")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, review) = s
        .send(
            &s.owner,
            "POST",
            &format!("/api/v1/packs/history/{first}/review?orgId={other}"),
            "application/json",
            Vec::new(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["versionChange"], "downgrade");
    assert_eq!(
        page_actions(&review),
        actions(&[
            ("conventions", "kept_edited"),
            ("glossary", "removed"),
            ("overview", "update")
        ])
    );
    s.install_in(other, &review, "1.0.0").await;
    let written = s.pages_of(&made).await;
    assert_eq!(written[0].2, "# What it's for\n\nNew starters.\n");
    assert!(written.iter().any(|(slug, _, _)| slug == "glossary"));

    // An archived project refuses the install.
    let (status, _) = s
        .json(
            "PATCH",
            &format!("/api/v1/engine-projects/{}", joined["id"].as_str().unwrap()),
            &json!({ "archived": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, review) = s.upload_to(&s.owner, third, v1).await;
    assert_eq!(review["project"]["action"], "archived");
    let uri = format!(
        "/api/v1/packs/uploads/{}/install",
        review["uploadId"].as_str().unwrap()
    );
    let (status, refused) = s
        .json("POST", &uri, &json!({ "orgId": third, "version": "1.0.0" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
}

/// sc-196: a pack declares the connections its workflows need; installing
/// binds each to one of the organization's connections (the only one, or
/// the one chosen), the binding can be changed afterwards, and exporting
/// the workflows declares the connections they name again.
#[tokio::test]
#[allow(clippy::too_many_lines)] // install, rebind, reinstall and export, in order
async fn packs_bind_the_connections_they_need_per_install() {
    let Some(s) = setup().await else { return };
    let org = s.new_org().await;
    let ctx = RequestContext::system(Via::System);
    // The integration is here already, with a connection whose key isn't
    // the pack's alias.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let integration = huxley_integrations::store::create(&mut tx, &ctx, org, Some("widgets"), SPEC)
        .await
        .unwrap();
    let make = async |tx: &mut sqlx::PgConnection, name: &str| {
        huxley_integrations::connections::create(
            tx,
            &crypto(&s.pools),
            &ctx,
            org,
            integration.summary.id,
            &huxley_integrations::connections::ConnectionInput {
                name: name.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .id
    };
    let first = make(&mut tx, "Widget Service Online").await;
    tx.commit().await.unwrap();

    let workflow = "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: count-widgets, name: Count widgets }\nspec:\n  steps:\n    - { id: list, type: integration.action, action: widgets/listWidgets, connection: widgets }\n";
    let manifest = Manifest {
        api_version: "usehuxley.io/v1".into(),
        kind: "Pack".into(),
        key: "contoso/widget-counts".into(),
        name: "Widget counts".into(),
        version: "1.0.0".into(),
        description: String::new(),
        publisher: "Contoso".into(),
        contents: Contents {
            workflows: vec!["count-widgets".into()],
            ..Contents::default()
        },
        project: None,
        connections: vec![huxley_packs::ConnectionRequirement {
            alias: "widgets".into(),
            integration: "widgets".into(),
            description: "Where widgets are counted".into(),
        }],
        files: BTreeMap::new(),
    };
    let files: BTreeMap<String, Vec<u8>> = [(
        "workflows/count-widgets.yaml".to_owned(),
        workflow.as_bytes().to_vec(),
    )]
    .into();
    let bytes = huxley_packs::build(manifest, &files, None).unwrap();

    // The review offers the one connection there is.
    let (status, review) = s.upload_to(&s.owner, org, bytes.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    let need = &review["connections"][0];
    assert_eq!(need["alias"], "widgets");
    assert_eq!(need["integrationId"], json!(integration.summary.id));
    assert_eq!(need["options"].as_array().unwrap().len(), 1);
    assert_eq!(need["selected"], json!(first));

    // Choosing something that isn't a connection to it is refused.
    let uri = format!(
        "/api/v1/packs/uploads/{}/install",
        review["uploadId"].as_str().unwrap()
    );
    let body = |connections: Value| {
        json!({ "orgId": org, "version": "1.0.0", "connections": connections })
            .to_string()
            .into_bytes()
    };
    let (status, _) = s
        .send(
            &s.owner,
            "POST",
            &uri,
            "application/json",
            body(json!({ "widgets": Uuid::now_v7() })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, installed) = s
        .send(&s.owner, "POST", &uri, "application/json", body(json!({})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{installed}");
    let (_, listed) = s
        .get(&format!("/api/v1/packs/connections?orgId={org}"))
        .await;
    assert_eq!(listed[0]["packKey"], "contoso/widget-counts");
    assert_eq!(listed[0]["connections"][0]["selected"], json!(first));

    // Another connection; switching to it is audited.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let second = make(&mut tx, "Second").await;
    tx.commit().await.unwrap();
    let set = |connection: Value| {
        json!({ "orgId": org, "packKey": "contoso/widget-counts", "alias": "widgets",
                "connectionId": connection })
        .to_string()
        .into_bytes()
    };
    let (status, _) = s
        .send(
            &s.owner,
            "PUT",
            "/api/v1/packs/connections",
            "application/json",
            set(json!(second)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = s
        .get(&format!("/api/v1/packs/connections?orgId={org}"))
        .await;
    assert_eq!(listed[0]["connections"][0]["selected"], json!(second));
    assert_eq!(
        listed[0]["connections"][0]["options"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'pack.connection_bound' AND org_id = $1",
    )
    .bind(org)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(audited, 1);
    let (status, _) = s
        .send(
            &s.owner,
            "PUT",
            "/api/v1/packs/connections",
            "application/json",
            set(json!(Uuid::now_v7())),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Reinstalling keeps the binding (it's still usable).
    let (_, review) = s.upload_to(&s.owner, org, bytes).await;
    assert_eq!(review["connections"][0]["selected"], json!(second));

    // Exporting the workflow declares the connection it names, never the
    // binding.
    let workflow_id = installed["items"]["workflows"]["count-widgets"].clone();
    let (status, exported) = s
        .export(
            &json!({ "orgId": org, "key": "contoso/again", "name": "Again",
                         "version": "1.0.0", "workflows": [workflow_id] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let pack = huxley_packs::Pack::read(&exported).unwrap();
    assert_eq!(pack.manifest.connections.len(), 1);
    assert_eq!(pack.manifest.connections[0].alias, "widgets");
    assert_eq!(pack.manifest.connections[0].integration, "widgets");
}
