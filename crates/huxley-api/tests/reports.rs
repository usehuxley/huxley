//! Reports and report blocks over HTTP (ADR-133), against a real PostgreSQL.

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

const PASSWORD: &str = "report api passphrase";

fn crypto(pools: &TestPools) -> Crypto {
    Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring())
}

struct Setup {
    app: axum::Router,
    org: Uuid,
    owner: String,
}

async fn setup() -> Option<Setup> {
    let pools = pools().await?;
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
    Some(Setup { app, org, owner })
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

impl Setup {
    async fn raw(&self, method: &str, uri: &str, body: Value) -> (StatusCode, String, Vec<u8>) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", &self.owner)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let kind = res
            .headers()
            .get("content-type")
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, kind, bytes.to_vec())
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn reports_include_blocks_render_and_are_kept_while_used() {
    let Some(s) = setup().await else { return };
    // A report block: the company header.
    let (status, block) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/report-blocks",
            Some(json!({
                "orgId": s.org, "key": "company-header", "name": "Company header",
                "spec": { "blocks": [{ "type": "text", "text": "**{{ brand.name }}**" }] },
                "publish": true
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{block}");
    assert_eq!(block["currentVersion"], 1);
    let block_id = block["id"].as_str().unwrap().to_owned();

    // A data report with a parameter, a query and the block.
    let spec = json!({
        "parameters": [{ "key": "range", "type": "range", "default": "last_30_days" }],
        "data": { "runs": {
            "source": "runs", "measures": [{ "fn": "count" }], "dimensions": [{ "field": "status" }],
            "filters": [{ "field": "created_at", "op": "within", "value": "{{ params.range }}" }]
        } },
        "blocks": [
            { "type": "header", "blocks": [{ "type": "block", "key": "company-header" }] },
            { "type": "heading", "text": "Runs ({{ params.range }})" },
            { "type": "chart", "source": "data.runs", "label": "{{ row.status }}", "value": "{{ row.count }}" },
            { "type": "table", "source": "data.runs", "empty": "No runs",
              "columns": [{ "label": "Status", "value": "{{ row.status }}" }, { "label": "Runs", "value": "{{ row.count }}", "align": "right" }] }
        ]
    });
    let (status, report) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports",
            Some(json!({ "orgId": s.org, "key": "runs", "name": "Runs", "spec": spec })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{report}");
    assert!(report["currentVersion"].is_null());
    let id = report["id"].as_str().unwrap().to_owned();

    // The preview: SVG pages and the template the blocks compile to.
    let (status, preview) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports/preview",
            Some(json!({ "orgId": s.org, "spec": spec, "params": { "range": "this_year" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(
        preview["template"]
            .as_str()
            .unwrap()
            .contains("{% include \"block:company-header\" %}")
    );
    let page = preview["pages"][0].as_str().unwrap();
    assert!(
        page.starts_with("<svg") && page.contains("Runs (this_year)"),
        "{page}"
    );

    // Problems say where.
    let (status, bad) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports/preview",
            Some(json!({ "orgId": s.org, "spec": { "template": "<p>\n{% if %}</p>" } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    assert!(bad.to_string().contains("line 2"), "{bad}");
    let (status, bad) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports/preview",
            Some(json!({ "orgId": s.org, "spec": { "template": "<p><blink>x</blink></p>" } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    assert!(bad["detail"].as_str().unwrap().contains("<blink>"), "{bad}");
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports/preview",
            Some(json!({ "orgId": s.org, "spec": spec, "params": { "range": "someday" } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Unpublished: rendering it is a 409 (the draft renders).
    let render = format!("/api/v1/reports/{id}/render");
    let (status, _, _) = s.raw("POST", &render, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, kind, pdf) = s.raw("POST", &render, json!({ "draft": true })).await;
    assert_eq!((status, kind.as_str()), (StatusCode::OK, "application/pdf"));
    assert!(pdf.starts_with(b"%PDF-1.4"));
    let (status, published) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/reports/{id}/publish"),
            Some(json!({ "notes": "First" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    let (status, _, pdf) = s
        .raw(
            "POST",
            &render,
            json!({ "params": { "range": "last_year" }, "orgId": s.org }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(pdf.starts_with(b"%PDF-1.4"));

    // The block can't go while the report includes it.
    let (status, refused) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/report-blocks/{block_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["usedBy"][0]["key"], "runs", "{refused}");

    // Listing, archiving and deleting the report, then the block.
    let (_, list) = s.call(&s.owner, "GET", "/api/v1/reports", None).await;
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id.as_str())
    );
    let (status, _) = s
        .call(&s.owner, "DELETE", &format!("/api/v1/reports/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/report-blocks/{block_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_record_kind_renders_with_the_report_chosen_for_it() {
    let Some(s) = setup().await else { return };
    let (status, builtins) = s
        .call(&s.owner, "GET", "/api/v1/reports/builtins", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let invoice = builtins
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["record"] == "invoice")
        .unwrap()
        .clone();
    // A custom invoice, started from the built-in one.
    let (status, report) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports",
            Some(
                json!({ "orgId": s.org, "key": "our-invoice", "name": "Our invoice",
                         "spec": invoice["spec"], "publish": true }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{report}");
    assert_eq!(report["record"], "invoice");
    let id = report["id"].as_str().unwrap().to_owned();
    let (status, data_report) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports",
            Some(json!({ "orgId": s.org, "key": "plain", "name": "Plain",
                         "spec": { "blocks": [{ "type": "text", "text": "Hi" }] }, "publish": true })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    // Only an invoice report can be the invoice report.
    let (status, bad) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/reports/defaults/invoice",
            Some(json!({ "orgId": s.org, "reportId": data_report["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            "/api/v1/reports/defaults/invoice",
            Some(json!({ "orgId": s.org, "reportId": id })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, defaults) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/reports/defaults?orgId={}", s.org),
            None,
        )
        .await;
    let inv = defaults
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["record"] == "invoice")
        .unwrap();
    assert_eq!(
        (&inv["here"], &inv["chosen"]["reportKey"]),
        (&json!(true), &json!("our-invoice"))
    );

    // While it's the invoice report, it stays.
    let (status, refused) = s
        .call(&s.owner, "DELETE", &format!("/api/v1/reports/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/reports/defaults/invoice?orgId={}", s.org),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = s
        .call(&s.owner, "DELETE", &format!("/api/v1/reports/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // A record report previews with an empty record.
    let (status, preview) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/reports/preview",
            Some(json!({ "orgId": s.org, "spec": invoice["spec"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
}
