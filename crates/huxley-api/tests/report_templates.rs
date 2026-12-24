//! Invoice and quote PDF templates (sc-253, sc-254): customizing the one a
//! record kind uses at an organization, editing it, and which one each
//! organization's PDFs use (nearest up the tree), against a real
//! PostgreSQL. The PDFs' text is read back through their fonts'
//! `ToUnicode` maps.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_orgs::OrgKind::{Client, Provider};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "report templates passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    owner: String,
    /// The MSP.
    provider: Uuid,
    /// A client of it, with an address.
    acme: Uuid,
    /// A client with its own invoice template.
    globex: Uuid,
}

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
    for module in ["crm", "contracts", "billing", "sales"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let org = async |tx: &mut sqlx::PgConnection, parent, kind, name: &str| {
        huxley_orgs::create(tx, &ctx, parent, kind, name)
            .await
            .unwrap()
            .id
    };
    let provider = org(&mut tx, root, Provider, "Acme IT").await;
    let acme = org(&mut tx, provider, Client, "Acme Widgets").await;
    let globex = org(&mut tx, provider, Client, "Globex").await;
    tx.commit().await.unwrap();
    let email = format!("{}@example.com", unique("rt").replace(' ', "."));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Template User", PASSWORD)
        .await
        .unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, u.id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let owner = huxley_testkit::sign_in(&app, &email, PASSWORD).await;
    Setup {
        pools: pools.clone(),
        app,
        owner,
        provider,
        acme,
        globex,
    }
}

impl Setup {
    async fn raw(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Vec<u8>) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", &self.owner)
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, bytes.to_vec())
    }

    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (status, bytes) = self.raw(method, uri, body).await;
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// The text of a record's PDF, a line per string shown.
    async fn pdf_text(&self, path: &str) -> String {
        let (status, pdf) = self.raw("GET", path, None).await;
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&pdf));
        huxley_pdf_fonts::testing::extract(&pdf).0.join("\n")
    }

    /// An approved invoice for `org` with one line.
    async fn invoice(&self, org: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO billing_invoices (id, org_id, status, issued_on, due_on) \
             VALUES ($1, $2, 'approved', current_date, current_date + 30)",
        )
        .bind(id)
        .bind(org)
        .execute(&self.pools.owner)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO billing_invoice_lines (id, invoice_id, org_id, position, kind, description, quantity, unit, unit_price) \
             VALUES ($1, $2, $3, 1, 'manual', 'Server rebuild', 2, 'hour', 150)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(org)
        .execute(&self.pools.owner)
        .await
        .unwrap();
        id
    }

    /// Customizes `record`'s template at `org`: the new report.
    async fn customize(&self, record: &str, org: Uuid) -> Value {
        let (status, report) = self
            .call(
                "POST",
                &format!("/api/v1/reports/defaults/{record}/customize"),
                Some(json!({ "orgId": org })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{report}");
        report
    }

    /// Replaces the report's first heading's text and publishes it.
    async fn retitle(&self, report: &Value, heading: &str) {
        let id = report["id"].as_str().unwrap();
        let (_, item) = self
            .call("GET", &format!("/api/v1/reports/{id}"), None)
            .await;
        let mut spec = item["draft"].clone();
        let first = spec["blocks"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|b| b["type"] == "heading")
            .unwrap();
        first["text"] = json!(heading);
        let (status, saved) = self
            .call(
                "PUT",
                &format!("/api/v1/reports/{id}/draft"),
                Some(json!({ "spec": spec, "revision": item["revision"] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let (status, published) = self
            .call(
                "POST",
                &format!("/api/v1/reports/{id}/publish"),
                Some(json!({})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{published}");
    }

    async fn chosen(&self, org: Uuid, record: &str) -> Value {
        let (status, defaults) = self
            .call(
                "GET",
                &format!("/api/v1/reports/defaults?orgId={org}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{defaults}");
        defaults
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["record"] == record)
            .unwrap()
            .clone()
    }
}

/// Every key a real record has (and, for lists, its first item's) is in
/// the sample too: the designer lists fields from the sample.
fn assert_covers(sample: &Value, real: &Value, at: &str) {
    match (sample, real) {
        (Value::Object(s), Value::Object(r)) => {
            for (k, v) in r {
                let here = format!("{at}.{k}");
                let Some(sv) = s.get(k) else {
                    panic!("the sample has no {here}");
                };
                assert_covers(sv, v, &here);
            }
        }
        (Value::Array(s), Value::Array(r)) => {
            if let (Some(sv), Some(rv)) = (s.first(), r.first()) {
                assert_covers(sv, rv, &format!("{at}[]"));
            }
        }
        _ => {}
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, start to finish
async fn invoice_templates_are_customized_and_chosen_per_organization() {
    let Some(db) = isolated("report_templates").await else {
        return;
    };
    let s = setup(&db.pools).await;
    // Acme has an address (its primary site); the provider too.
    for (org, line1, city) in [
        (s.acme, "9 Mill Lane", "Leeds"),
        (s.provider, "1 Main Street", "York"),
    ] {
        sqlx::query(
            "INSERT INTO crm_sites (id, org_id, name, address_line1, city, is_primary) VALUES ($1, $2, 'HQ', $3, $4, true)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(line1)
        .bind(city)
        .execute(&s.pools.owner)
        .await
        .unwrap();
    }
    let acme_invoice = s.invoice(s.acme).await;
    let globex_invoice = s.invoice(s.globex).await;
    let acme_pdf = format!("/api/v1/invoices/{acme_invoice}/pdf");
    let globex_pdf = format!("/api/v1/invoices/{globex_invoice}/pdf");

    // The built-in invoice, with who it's from and to.
    let text = s.pdf_text(&acme_pdf).await;
    for want in [
        "Invoice INV-",
        "Bill to",
        "Acme Widgets",
        "9 Mill Lane",
        "Leeds",
        "From",
        "1 Main Street",
        "Server rebuild",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert_eq!(s.chosen(s.acme, "invoice").await["chosen"], Value::Null);

    // The sample invoice has every field a real one has.
    let (_, real) = s
        .call("GET", &format!("/api/v1/invoices/{acme_invoice}"), None)
        .await;
    let (_, builtins) = s.call("GET", "/api/v1/reports/builtins", None).await;
    let sample = |record: &str| {
        builtins
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["record"] == record)
            .unwrap()["sample"]
            .clone()
    };
    assert_covers(&sample("invoice"), &real, "record");
    // Every other kind has one too (sc-285), with what its template adds.
    for (record, key) in [
        ("ticket", "comments"),
        ("purchase_order", "lines"),
        ("agreement", "facts"),
        ("policy", "paragraphs"),
        ("business_review", "sections"),
    ] {
        assert!(
            sample(record)[key].is_array(),
            "{record}: {}",
            sample(record)
        );
    }

    // Customized at the provider: a published copy, chosen there, so
    // nothing changes until it's edited.
    let ours = s.customize("invoice", s.provider).await;
    assert_eq!(
        (&ours["key"], &ours["record"], &ours["currentVersion"]),
        (&json!("invoice"), &json!("invoice"), &json!(1))
    );
    let chosen = s.chosen(s.provider, "invoice").await;
    assert_eq!(
        (&chosen["here"], &chosen["chosen"]["reportId"]),
        (&json!(true), &ours["id"])
    );
    let inherited = s.chosen(s.acme, "invoice").await;
    assert_eq!(
        (&inherited["here"], &inherited["chosen"]["orgId"]),
        (&json!(false), &json!(s.provider))
    );
    assert!(s.pdf_text(&acme_pdf).await.contains("Invoice INV-"));

    // Edited and published: every client's invoices change.
    s.retitle(&ours, "Tax invoice {{ record.number }} for {{ org.name }}")
        .await;
    let text = s.pdf_text(&acme_pdf).await;
    assert!(text.contains("Tax invoice"), "{text}");
    assert!(text.contains("for Acme Widgets"), "{text}");
    assert!(s.pdf_text(&globex_pdf).await.contains("Tax invoice"));

    // Globex gets its own, started from the provider's.
    let theirs = s.customize("invoice", s.globex).await;
    assert_eq!(theirs["key"], "invoice");
    s.retitle(&theirs, "Globex bill {{ record.number }}").await;
    let text = s.pdf_text(&globex_pdf).await;
    assert!(text.contains("Globex bill"), "{text}");
    assert!(!text.contains("Tax invoice"), "{text}");
    assert!(s.pdf_text(&acme_pdf).await.contains("Tax invoice"));

    // Customizing again at the provider makes another copy with a free key.
    let again = s.customize("invoice", s.provider).await;
    assert_eq!(again["key"], "invoice-2");

    // Back to the provider's at Globex, and to the built-in at the provider.
    let (status, _) = s
        .call(
            "DELETE",
            &format!("/api/v1/reports/defaults/invoice?orgId={}", s.globex),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(s.pdf_text(&globex_pdf).await.contains("Tax invoice"));
    let (status, _) = s
        .call(
            "DELETE",
            &format!("/api/v1/reports/defaults/invoice?orgId={}", s.provider),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let text = s.pdf_text(&acme_pdf).await;
    assert!(
        text.contains("Invoice INV-") && !text.contains("Tax invoice"),
        "{text}"
    );

    // Without report:manage there, it can't be customized (an organization
    // they can't see isn't found).
    let ctx = RequestContext::system(Via::System);
    let email = format!("{}@example.com", unique("rt").replace(' ', "."));
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    huxley_auth::create_user(&mut tx, &ctx, &email, "Nobody", PASSWORD)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let nobody = huxley_testkit::sign_in(&s.app, &email, PASSWORD).await;
    let req = Request::post("/api/v1/reports/defaults/invoice/customize")
        .header("x-requested-with", "huxley")
        .header("cookie", nobody)
        .header("content-type", "application/json")
        .body(Body::from(json!({ "orgId": s.acme }).to_string()))
        .unwrap();
    let res = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // The client page's card (sc-285) shows its actions only to those who
    // may manage reports at that client: the API says so per organization.
    assert!(
        s.chosen(s.acme, "invoice").await["canManage"]
            .as_bool()
            .unwrap()
    );
    let email = format!("{}@example.com", unique("rt").replace(' ', "."));
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let reader = huxley_auth::create_user(&mut tx, &ctx, &email, "Reader", PASSWORD)
        .await
        .unwrap();
    let role = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO roles (id, key, name, permissions) VALUES ($1, $2, 'Report reader', $3)",
    )
    .bind(role)
    .bind(format!("report_reader_{}", role.simple()))
    .bind(vec!["report:read"])
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::now_v7())
    .bind(reader.id)
    .bind(role)
    .bind(s.acme)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let reader = huxley_testkit::sign_in(&s.app, &email, PASSWORD).await;
    let req = Request::get(format!("/api/v1/reports/defaults?orgId={}", s.acme))
        .header("x-requested-with", "huxley")
        .header("cookie", reader)
        .body(Body::empty())
        .unwrap();
    let res = s.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let defaults: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        defaults
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["canManage"] == false),
        "{defaults}"
    );
}

#[tokio::test]
async fn quote_templates_are_customized_and_previewed_with_a_sample() {
    let Some(db) = isolated("report_templates").await else {
        return;
    };
    let s = setup(&db.pools).await;
    let (status, quote) = s
        .call(
            "POST",
            "/api/v1/quotes",
            Some(json!({ "orgId": s.acme, "quote": {
                "title": "Network refresh", "terms": "Net 30",
                "lines": [
                    { "kind": "heading", "name": "Hardware" },
                    { "name": "Switch", "quantity": 2, "unitCost": "500", "unitPrice": "900" },
                    { "name": "Spare unit", "optional": true, "selected": false, "unitPrice": "900" }
                ] } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{quote}");
    let pdf = format!("/api/v1/quotes/{}/pdf", quote["id"].as_str().unwrap());
    let text = s.pdf_text(&pdf).await;
    assert!(text.contains("Quote Q-"), "{text}");
    // No address or contact: no From and Prepared for.
    assert!(!text.contains("Prepared for"), "{text}");
    assert!(text.contains("Spare unit"), "{text}");

    // The sample quote has every field a real one has (but no costs).
    let (_, real) = s
        .call(
            "GET",
            &format!("/api/v1/quotes/{}", quote["id"].as_str().unwrap()),
            None,
        )
        .await;
    let (_, builtins) = s.call("GET", "/api/v1/reports/builtins", None).await;
    let builtin = builtins
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["record"] == "quote")
        .unwrap()
        .clone();
    let mut real = real.clone();
    for line in real["lines"].as_array_mut().unwrap() {
        line.as_object_mut().unwrap().remove("unitCost");
    }
    for k in ["firstYearCost", "marginPct"] {
        real["totals"].as_object_mut().unwrap().remove(k);
    }
    assert_covers(&builtin["sample"], &real, "record");

    // Previewed without a quote: the sample, for a made-up client.
    let (status, preview) = s
        .raw(
            "POST",
            "/api/v1/reports/preview",
            Some(json!({ "orgId": s.provider, "spec": builtin["spec"], "format": "pdf" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let text = huxley_pdf_fonts::testing::extract(&preview).0.join("\n");
    assert!(text.contains("Northwind Traders"), "{text}");
    assert!(text.contains("Office network refresh"), "{text}");

    // Customized at the provider and edited: the client's quote changes,
    // and still lists its lines.
    let ours = s.customize("quote", s.provider).await;
    assert_eq!(ours["record"], "quote");
    s.retitle(&ours, "Proposal {{ record.number }}: {{ record.title }}")
        .await;
    let text = s.pdf_text(&pdf).await;
    assert!(text.contains("Proposal "), "{text}");
    assert!(text.contains("Network refresh"), "{text}");
    assert!(text.contains("Switch"), "{text}");
}
