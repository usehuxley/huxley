//! The vendors directory (ADR-132): provider-owned vendors, the clients
//! that use them, and the purchase orders and vendor risk assessments that
//! point at them.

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

const PASSWORD: &str = "vendors api passphrase";

struct Setup {
    app: axum::Router,
    pools: TestPools,
    root: Uuid,
    provider: Uuid,
    client: Uuid,
    other: Uuid,
    owner: String,
    tech: String,
}

async fn org(pools: &TestPools, parent: Uuid, kind: huxley_orgs::OrgKind, name: &str) -> Uuid {
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let id = huxley_orgs::create(&mut tx, &ctx, parent, kind, &unique(name))
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();
    id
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
    for module in ["crm", "servicedesk", "contracts", "inventory", "grc"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(
        &pools,
        root,
        huxley_orgs::OrgKind::Provider,
        "Directory MSP",
    )
    .await;
    let client = org(&pools, provider, huxley_orgs::OrgKind::Client, "Clinic").await;
    let other = org(&pools, provider, huxley_orgs::OrgKind::Client, "Bakery").await;
    let owner = login(&app, &user(&pools, None).await).await;
    let tech = login(&app, &user(&pools, Some(("technician", client))).await).await;
    Some(Setup {
        app,
        pools,
        root,
        provider,
        client,
        other,
        owner,
        tech,
    })
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> String {
    let email = format!("{}@example.com", unique("vendors").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Vendor User", PASSWORD)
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

    async fn ok(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Option<Value>,
        want: StatusCode,
    ) -> Value {
        let (status, v) = self.call(cookie, method, uri, body).await;
        assert_eq!(status, want, "{method} {uri}: {v}");
        v
    }

    async fn vendor(&self, name: &str) -> String {
        let v = self
            .ok(
                &self.owner,
                "POST",
                "/api/v1/vendors",
                Some(json!({ "orgId": self.provider, "vendor": { "name": name } })),
                StatusCode::CREATED,
            )
            .await;
        v["id"].as_str().unwrap().to_owned()
    }

    async fn names(&self, cookie: &str, uri: &str) -> Vec<String> {
        let list = self.ok(cookie, "GET", uri, None, StatusCode::OK).await;
        list.as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one story, start to finish
async fn clients_see_the_vendors_they_use_and_pick_them_for_vendor_risk() {
    let Some(s) = setup().await else { return };
    let backups = unique("Backups R Us");
    let microsoft = unique("Microsoft");
    let backups_id = s.vendor(&backups).await;
    let ms_id = s.vendor(&microsoft).await;

    // The directory is the provider's: not a client's, and one name each.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/vendors",
            Some(json!({ "orgId": s.client, "vendor": { "name": "Elsewhere" } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/vendors",
            Some(json!({ "orgId": s.provider, "vendor": { "name": backups.to_uppercase() } })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // A technician at the client sees none of it until the client uses a vendor.
    assert_eq!(
        s.names(&s.tech, "/api/v1/vendors").await,
        Vec::<String>::new()
    );
    let clients = s
        .ok(
            &s.owner,
            "POST",
            &format!("/api/v1/vendors/{backups_id}/clients"),
            Some(json!({ "orgId": s.client })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(clients[0]["orgId"], s.client.to_string());
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/vendors/{backups_id}/clients"),
            Some(json!({ "orgId": s.provider })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        s.names(&s.tech, "/api/v1/vendors").await,
        vec![backups.clone()]
    );
    let (status, _) = s
        .call(&s.tech, "GET", &format!("/api/v1/vendors/{ms_id}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .call(
            &s.tech,
            "PUT",
            &format!("/api/v1/vendors/{backups_id}"),
            Some(json!({ "name": "Renamed" })),
        )
        .await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(
        s.names(&s.owner, &format!("/api/v1/vendors?clientId={}", s.client))
            .await,
        vec![backups.clone()]
    );

    // The client's register picks from the directory: what it can see, or a name.
    let (status, _) = s
        .call(
            &s.tech,
            "POST",
            "/api/v1/grc/vendors",
            Some(json!({ "orgId": s.client, "vendorId": ms_id, "criticality": "high" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let assessed = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/vendors",
            Some(
                json!({ "orgId": s.client, "vendorId": backups_id, "criticality": "critical",
                "service": "Offsite backup" }),
            ),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(assessed["name"], backups.as_str());
    assert_eq!(assessed["vendorId"], backups_id.as_str());
    let (status, _) = s
        .call(
            &s.tech,
            "POST",
            "/api/v1/grc/vendors",
            Some(json!({ "orgId": s.client, "vendorId": backups_id, "criticality": "low" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let by_name = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/vendors",
            Some(json!({ "orgId": s.client, "name": microsoft.to_lowercase(),
                "criticality": "medium" })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(by_name["vendorId"], ms_id.as_str());
    assert_eq!(by_name["name"], microsoft.as_str());
    let mut seen = s.names(&s.tech, "/api/v1/vendors").await;
    seen.sort();
    let mut want = vec![backups.clone(), microsoft.clone()];
    want.sort();
    assert_eq!(seen, want);
    let directory = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/vendors/{backups_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(directory["criticality"], "critical");
    assert_eq!(directory["assessments"], 1);
    assert_eq!(directory["clients"], 1);

    // A new name joins the directory, used by the client.
    let fresh = unique("Payroll Co");
    let added = s
        .ok(
            &s.tech,
            "POST",
            "/api/v1/grc/vendors",
            Some(
                json!({ "orgId": s.client, "name": fresh, "website": "https://payroll.example",
                "criticality": "low" }),
            ),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(added["website"], "https://payroll.example");
    let fresh_id = added["vendorId"].as_str().unwrap().to_owned();
    let v = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/vendors/{fresh_id}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(v["orgId"], s.provider.to_string());

    // Names live in the directory: renaming there shows in the register.
    s.ok(
        &s.owner,
        "PUT",
        &format!("/api/v1/vendors/{backups_id}"),
        Some(json!({ "name": format!("{backups} Ltd"), "email": "help@backups.example" })),
        StatusCode::OK,
    )
    .await;
    let register = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/grc/vendors?orgId={}", s.client),
            None,
            StatusCode::OK,
        )
        .await;
    assert!(
        register
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == format!("{backups} Ltd")),
        "{register}"
    );
    let (status, _) = s
        .call(
            &s.tech,
            "PUT",
            &format!("/api/v1/grc/vendors/{}", assessed["id"].as_str().unwrap()),
            Some(json!({ "orgId": s.client, "name": "Other", "criticality": "low" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Usage stays while the client has an assessment; vendors with one aren't removed.
    let clients = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/vendors/{backups_id}/clients"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(clients[0]["assessmentId"], assessed["id"]);
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/vendors/{backups_id}/clients/{}", s.client),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/vendors/{backups_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // An order at another client marks the vendor as used there.
    let parts_id = s.vendor(&unique("Parts Direct")).await;
    s.ok(
        &s.owner,
        "POST",
        "/api/v1/purchase-orders",
        Some(json!({ "orgId": s.other, "order": { "vendorId": parts_id } })),
        StatusCode::CREATED,
    )
    .await;
    let clients = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/vendors/{parts_id}/clients"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(clients[0]["orgId"], s.other.to_string());
    assert_eq!(clients[0]["orders"], 1);
    let (status, _) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/vendors/{parts_id}/clients/{}", s.other),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A vendor nobody uses is unmarked and removed.
    let short_id = s.vendor(&unique("Short Lived")).await;
    s.ok(
        &s.owner,
        "POST",
        &format!("/api/v1/vendors/{short_id}/clients"),
        Some(json!({ "orgId": s.other })),
        StatusCode::OK,
    )
    .await;
    s.ok(
        &s.owner,
        "DELETE",
        &format!("/api/v1/vendors/{short_id}/clients/{}", s.other),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    s.ok(
        &s.owner,
        "DELETE",
        &format!("/api/v1/vendors/{short_id}"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
}

/// Linking a client to a vendor is what lets the client read it, so the
/// database refuses links to another provider's vendor, even from a
/// session scoped to the client (or to everything).
#[tokio::test]
async fn clients_cannot_be_linked_to_another_providers_vendors() {
    let Some(s) = setup().await else { return };
    let elsewhere = org(
        &s.pools,
        s.root,
        huxley_orgs::OrgKind::Provider,
        "Other MSP",
    )
    .await;
    let theirs = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/vendors",
            Some(json!({ "orgId": elsewhere, "vendor": { "name": unique("Their Supplier") } })),
            StatusCode::CREATED,
        )
        .await;
    let theirs = Uuid::parse_str(theirs["id"].as_str().unwrap()).unwrap();
    let ours = Uuid::parse_str(&s.vendor(&unique("Our Supplier")).await).unwrap();

    let link = async |scope: OrgScope, vendor: Uuid| {
        let mut tx = begin_scoped(&s.pools.app, &scope).await.unwrap();
        let done = sqlx::query("INSERT INTO vendor_clients (vendor_id, org_id) VALUES ($1, $2)")
            .bind(vendor)
            .bind(s.client)
            .execute(&mut *tx)
            .await;
        if done.is_ok() {
            tx.commit().await.unwrap();
        }
        done
    };
    let refused = link(OrgScope::Orgs(vec![s.client]), theirs).await;
    let err = refused.expect_err("a cross-provider link from client scope");
    assert_eq!(
        err.as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .as_deref(),
        Some("23514"),
        "{err}"
    );
    assert!(link(OrgScope::System, theirs).await.is_err());
    // The client still can't read the other provider's vendor.
    let tech_sees = s.names(&s.tech, "/api/v1/vendors").await;
    assert!(tech_sees.iter().all(|n| !n.starts_with("Their Supplier")));
    // Its own provider's vendor links fine from the same scope.
    link(OrgScope::Orgs(vec![s.client]), ours).await.unwrap();
    // A client-scoped API call can't do it either.
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            &format!("/api/v1/vendors/{theirs}/clients"),
            Some(json!({ "orgId": s.client })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn vendor_edits_are_audited_and_vendors_products_use_stay() {
    let Some(s) = setup().await else { return };
    let name = unique("Ingram");
    let id = s.vendor(&name).await;
    let vendor: Uuid = id.parse().unwrap();
    s.ok(
        &s.owner,
        "PUT",
        &format!("/api/v1/vendors/{id}"),
        Some(json!({ "name": name, "email": "orders@example.com", "active": false })),
        StatusCode::OK,
    )
    .await;
    let details: Value = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'vendor.updated' AND target_id = $1",
    )
    .bind(vendor)
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(
        details["changes"],
        json!([
            { "field": "email", "from": null, "to": "orders@example.com" },
            { "field": "active", "from": true, "to": false },
        ])
    );

    // A catalog product bought from it keeps it from being deleted.
    sqlx::query(
        "INSERT INTO catalog_products (id, org_id, sku, name, kind, vendor_id) \
         VALUES ($1, $2, $3, 'Toner', 'product', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(s.provider)
    .bind(unique("TONER").replace(' ', "-"))
    .bind(vendor)
    .execute(&s.pools.owner)
    .await
    .unwrap();
    let (status, problem) = s
        .call(&s.owner, "DELETE", &format!("/api/v1/vendors/{id}"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
}

#[tokio::test]
async fn a_clients_catalog_product_marks_it_as_using_the_vendor() {
    let Some(s) = setup().await else { return };
    let name = unique("Pax8");
    let id = s.vendor(&name).await;
    let vendor: Uuid = id.parse().unwrap();
    let product = |org: Uuid, sku: &str| {
        json!({ "orgId": org, "product": { "sku": unique(sku).replace(' ', "-"),
            "name": format!("{sku} licence"), "kind": "product", "vendorId": id } })
    };

    // The provider's own product doesn't mark anyone.
    s.ok(
        &s.owner,
        "POST",
        "/api/v1/catalog/products",
        Some(product(s.provider, "MSP")),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(
        s.names(&s.tech, "/api/v1/vendors").await,
        Vec::<String>::new()
    );

    // The client's does, once, audited as automatic.
    let made = s
        .ok(
            &s.owner,
            "POST",
            "/api/v1/catalog/products",
            Some(product(s.client, "CLINIC")),
            StatusCode::CREATED,
        )
        .await;
    let pid = made["id"].as_str().unwrap();
    s.ok(
        &s.owner,
        "PUT",
        &format!("/api/v1/catalog/products/{pid}"),
        Some(
            json!({ "sku": made["sku"], "name": "Clinic licence (annual)", "kind": "product",
            "vendorId": id, "version": made["version"] }),
        ),
        StatusCode::OK,
    )
    .await;
    let audits: Vec<Value> = sqlx::query_scalar(
        "SELECT details FROM audit_events WHERE action = 'vendor.client_added' AND target_id = $1",
    )
    .bind(vendor)
    .fetch_all(&s.pools.owner)
    .await
    .unwrap();
    assert_eq!(audits.len(), 1, "{audits:?}");
    assert_eq!(audits[0]["clientId"], s.client.to_string());
    assert_eq!(audits[0]["automatic"], true);

    // The client's technician now sees the vendor, its name on the product,
    // and only the client's products on the vendor.
    assert_eq!(
        s.names(&s.tech, "/api/v1/vendors").await,
        vec![name.clone()]
    );
    let seen = s
        .ok(
            &s.tech,
            "GET",
            &format!("/api/v1/catalog/products/{pid}"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(seen["vendorName"], name.as_str());
    let tech_list = s
        .names(&s.tech, &format!("/api/v1/catalog/products?vendorId={id}"))
        .await;
    assert_eq!(tech_list, vec!["Clinic licence (annual)".to_owned()]);
    let owner_list = s
        .names(&s.owner, &format!("/api/v1/catalog/products?vendorId={id}"))
        .await;
    assert_eq!(owner_list.len(), 2, "{owner_list:?}");

    // The client stays marked while it has the product.
    let clients = s
        .ok(
            &s.owner,
            "GET",
            &format!("/api/v1/vendors/{id}/clients"),
            None,
            StatusCode::OK,
        )
        .await;
    assert_eq!(clients[0]["products"], 1);
    let (status, problem) = s
        .call(
            &s.owner,
            "DELETE",
            &format!("/api/v1/vendors/{id}/clients/{}", s.client),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{problem}");
}
