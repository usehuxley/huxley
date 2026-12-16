//! A record's PDF runs its report's queries only over what the downloader
//! can see (ADR-133): staff at the organizations where they hold each
//! source's permission, a portal account at its own company; always within
//! the record's organization and those below it.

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

const PASSWORD: &str = "report scope passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    owner: String,
    /// The client the invoice is for.
    acme: Uuid,
    /// A site under Acme.
    acme_site: Uuid,
    /// Acme's sibling.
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
    for module in ["crm", "portal", "contracts", "billing"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let client = async |tx: &mut sqlx::PgConnection, parent: Uuid, name: &str| {
        huxley_orgs::create(tx, &ctx, parent, huxley_orgs::OrgKind::Client, name)
            .await
            .unwrap()
            .id
    };
    let acme = client(&mut tx, root, "Acme").await;
    let acme_site = client(&mut tx, acme, "Acme Leeds").await;
    let globex = client(&mut tx, root, "Globex").await;
    tx.commit().await.unwrap();
    let (_, owner) = user(pools, true).await;
    let owner = huxley_testkit::sign_in(&app, &owner, PASSWORD).await;
    Setup {
        pools: pools.clone(),
        app,
        owner,
        acme,
        acme_site,
        globex,
    }
}

async fn user(pools: &TestPools, owner: bool) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("rs").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Scope User", PASSWORD)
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

/// The number of pages in a PDF.
fn pages(pdf: &[u8]) -> usize {
    let text = String::from_utf8_lossy(pdf);
    let at = text.find("/Type /Pages").expect("a page tree");
    let rest = &text[at..];
    let count = &rest[rest.find("/Count ").unwrap() + 7..];
    count
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

impl Setup {
    async fn call(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let (status, bytes) = self.raw(cookie, method, uri, body).await;
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn raw(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Value,
    ) -> (StatusCode, Vec<u8>) {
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
        (status, bytes.to_vec())
    }

    /// A sent invoice for `org`.
    async fn invoice(&self, org: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO billing_invoices (id, org_id, status, issued_on) VALUES ($1, $2, 'sent', current_date)",
        )
        .bind(id)
        .bind(org)
        .execute(&self.pools.owner)
        .await
        .unwrap();
        id
    }

    /// Makes the invoice report one page, plus a page for each invoice its
    /// query returns, and chooses it for invoices everywhere.
    async fn page_per_invoice_report(&self) {
        let root = ensure_root(&self.pools).await;
        let spec = json!({
            "record": "invoice",
            "data": { "invoices": {
                "source": "invoices", "measures": [{ "fn": "count" }], "dimensions": [{ "field": "number" }]
            } },
            "blocks": [
                { "type": "text", "text": "Invoice {{ record.number }}" },
                { "type": "markup", "content": "{% for r in data.invoices %}<page-break/><p>{{ r.number }}</p>{% endfor %}" }
            ]
        });
        let (status, report) = self
            .call(
                &self.owner,
                "POST",
                "/api/v1/reports",
                json!({ "orgId": root, "key": "per-invoice", "name": "Per invoice",
                        "spec": spec, "publish": true }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{report}");
        let (status, chosen) = self
            .call(
                &self.owner,
                "PUT",
                "/api/v1/reports/defaults/invoice",
                json!({ "orgId": root, "reportId": report["id"] }),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{chosen}");
    }

    /// A user with `billing:read` at `org` only (not below it).
    async fn billing_reader_at(&self, org: Uuid) -> String {
        let (id, email) = user(&self.pools, false).await;
        let role = Uuid::now_v7();
        sqlx::query("INSERT INTO roles (id, key, name, permissions) VALUES ($1, $2, 'Billing reader', '{billing:read}')")
            .bind(role)
            .bind(format!("billing_reader_{}", role.simple()))
            .execute(&self.pools.owner)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO role_assignments (id, user_id, role_id, org_id, inherit) VALUES ($1, $2, $3, $4, false)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(role)
        .bind(org)
        .execute(&self.pools.owner)
        .await
        .unwrap();
        huxley_testkit::sign_in(&self.app, &email, PASSWORD).await
    }

    /// A portal admin at `org`: their portal cookie.
    async fn portal_admin(&self, org: Uuid) -> String {
        let email = format!("ada@{}.example", org.simple());
        let (status, contact) = self
            .call(
                &self.owner,
                "POST",
                &format!("/api/v1/orgs/{org}/contacts"),
                json!({ "firstName": "Ada", "lastName": "Client", "email": email }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{contact}");
        let (status, invited) = self
            .call(
                &self.owner,
                "POST",
                &format!(
                    "/api/v1/contacts/{}/portal-access",
                    contact["id"].as_str().unwrap()
                ),
                json!({ "role": "client_admin" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{invited}");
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
async fn a_record_pdf_shows_only_what_its_downloader_can_see() {
    let Some(db) = isolated("report_scope").await else {
        return;
    };
    let s = setup(&db.pools).await;
    s.page_per_invoice_report().await;
    let invoice = s.invoice(s.acme).await;
    s.invoice(s.acme_site).await;
    s.invoice(s.globex).await;
    let pdf = format!("/api/v1/invoices/{invoice}/pdf");

    // The owner sees Acme and the site below it; never Globex, the
    // invoice's sibling.
    let (status, bytes) = s.raw(&s.owner, "GET", &pdf, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pages(&bytes), 3, "the cover, Acme's and the site's");

    // Someone who reads invoices at Acme but not at the site below it gets
    // no rows from the site.
    let reader = s.billing_reader_at(s.acme).await;
    let (status, bytes) = s.raw(&reader, "GET", &pdf, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pages(&bytes), 2, "the cover and Acme's only");
    // And can't download the site's invoice at all.
    let site_invoice = s.invoice(s.acme_site).await;
    let (status, _) = s
        .raw(
            &reader,
            "GET",
            &format!("/api/v1/invoices/{site_invoice}/pdf"),
            Value::Null,
        )
        .await;
    assert!(
        matches!(status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "{status}"
    );

    // A portal account at Acme sees its own company's data only.
    let portal = s.portal_admin(s.acme).await;
    let (status, bytes) = s
        .raw(
            &portal,
            "GET",
            &format!("/api/portal/v1/invoices/{invoice}/pdf"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pages(&bytes), 2, "the cover and Acme's only");
    // Not another company's invoice.
    let globex_invoice = s.invoice(s.globex).await;
    let (status, _) = s
        .raw(
            &portal,
            "GET",
            &format!("/api/portal/v1/invoices/{globex_invoice}/pdf"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
