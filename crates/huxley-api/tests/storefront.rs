//! The storefront (ADR-147) through the API, on its own database: staff
//! set it up, clients browse it in the portal and ask for quotes, and each
//! request becomes an opportunity.

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

const PASSWORD: &str = "storefront api passphrase";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    staff: String,
    staff_id: Uuid,
    root: Uuid,
    acme: Uuid,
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
    let owner = huxley_auth::create_user(&mut tx, &ctx, "staff@example.com", "Staff", PASSWORD)
        .await
        .unwrap();
    huxley_authz::grant_root_owner(&mut tx, &ctx, owner.id)
        .await
        .unwrap();
    for module in ["crm", "portal", "contracts", "sales", "storefront"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    let client = async |tx: &mut sqlx::PgConnection, name: &str| {
        huxley_orgs::create(tx, &ctx, root, huxley_orgs::OrgKind::Client, name)
            .await
            .unwrap()
            .id
    };
    let acme = client(&mut tx, "Acme").await;
    let globex = client(&mut tx, "Globex").await;
    tx.commit().await.unwrap();
    let staff = huxley_testkit::sign_in(&app, "staff@example.com", PASSWORD).await;
    Setup {
        pools: pools.clone(),
        app,
        staff,
        staff_id: owner.id,
        root,
        acme,
        globex,
    }
}

impl Setup {
    async fn call(
        &self,
        cookie: &str,
        method: &str,
        uri: &str,
        body: Value,
    ) -> (StatusCode, Value) {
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
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ok(&self, method: &str, uri: &str, body: Value) -> Value {
        let (status, out) = self.call(&self.staff, method, uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {out}");
        out
    }

    async fn portal_user(&self, org: Uuid, first: &str, role: &str) -> (String, String) {
        let email = format!("{}@{}.example", first.to_lowercase(), org.simple());
        let contact = self
            .ok(
                "POST",
                &format!("/api/v1/orgs/{org}/contacts"),
                json!({ "firstName": first, "lastName": "Client", "email": email }),
            )
            .await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let invited = self
            .ok(
                "POST",
                &format!("/api/v1/contacts/{contact}/portal-access"),
                json!({ "role": role }),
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
        let cookie = huxley_testkit::portal_redeem(&self.app, &email, &secret).await;
        (cookie, contact)
    }

    async fn upload(&self, uri: &str, kind: &str, data: &[u8]) -> (StatusCode, Value) {
        let boundary = "storefront-boundary";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"x\"\r\nContent-Type: {kind}\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let req = Request::builder()
            .method("PUT")
            .uri(uri)
            .header("x-requested-with", "huxley")
            .header("cookie", &self.staff)
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn events(&self, event: &str) -> Vec<Value> {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let rows: Vec<Value> = sqlx::query_scalar(
            "SELECT payload FROM events_outbox WHERE event_type = $1 ORDER BY occurred_at, id",
        )
        .bind(event)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        rows
    }
}

fn names(items: &Value) -> Vec<&str> {
    let mut out: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    out.sort_unstable();
    out
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one storefront, set up then used, end to end
async fn clients_request_quotes_from_the_storefront() {
    let Some(db) = isolated("storefront").await else {
        return;
    };
    let s = setup(&db.pools).await;

    // A product in the catalog, with a cost clients must never see.
    let product = s
        .ok(
            "POST",
            "/api/v1/catalog/products",
            json!({ "orgId": s.root, "product": {
                "sku": "LAP-14", "name": "Laptop 14", "description": "A light laptop",
                "kind": "product", "cost": "700", "price": "1000"
            } }),
        )
        .await;
    let product_id = product["id"].as_str().unwrap();

    // Settings: the staff user owns requests from clients without an
    // account manager.
    let settings = s
        .ok("GET", "/api/v1/storefront/settings", Value::Null)
        .await;
    assert_eq!(settings["showPrices"], true);
    let settings = s
        .ok(
            "PUT",
            "/api/v1/storefront/settings",
            json!({ "showPrices": true, "currency": "usd", "everyoneRequests": true,
                    "allowCustom": true, "intro": "Ask us for anything.",
                    "defaultOwnerId": s.staff_id, "version": settings["version"] }),
        )
        .await;
    assert_eq!(settings["currency"], "USD");
    assert_eq!(settings["defaultOwnerName"], "Staff");

    // Categories two levels deep, no deeper.
    let hardware = s
        .ok(
            "POST",
            "/api/v1/storefront/categories",
            json!({ "name": "Hardware" }),
        )
        .await["id"]
        .clone();
    let laptops = s
        .ok(
            "POST",
            "/api/v1/storefront/categories",
            json!({ "name": "Laptops", "parentId": hardware }),
        )
        .await["id"]
        .clone();
    let (status, problem) = s
        .call(
            &s.staff,
            "POST",
            "/api/v1/storefront/categories",
            json!({ "name": "Too deep", "parentId": laptops }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let services = s
        .ok(
            "POST",
            "/api/v1/storefront/categories",
            json!({ "name": "Services" }),
        )
        .await["id"]
        .clone();
    let empty = s
        .ok(
            "POST",
            "/api/v1/storefront/categories",
            json!({ "name": "Empty" }),
        )
        .await["id"]
        .clone();

    // Items: the product (its price), a generic range, a generic with its
    // price hidden, and one only Globex sees.
    let laptop = s
        .ok(
            "POST",
            "/api/v1/storefront/items",
            json!({ "categoryId": laptops, "productId": product_id }),
        )
        .await;
    assert_eq!(laptop["display"]["name"], "Laptop 14");
    assert_eq!(laptop["display"]["price"], "1000");
    assert!(!laptop.to_string().contains("\"700"), "{laptop}"); // the cost
    let laptop_id = laptop["id"].as_str().unwrap().to_owned();
    let setup_svc = s
        .ok(
            "POST",
            "/api/v1/storefront/items",
            json!({ "categoryId": services, "name": "Office move", "price": "500",
                    "priceMax": "1500", "billing": "one_time" }),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let backup = s
        .ok(
            "POST",
            "/api/v1/storefront/items",
            json!({ "categoryId": services, "name": "Cloud backup", "price": "20",
                    "billing": "monthly", "unit": "user", "showPrice": "hide" }),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    s.ok(
        "POST",
        "/api/v1/storefront/items",
        json!({ "categoryId": services, "name": "Globex special", "orgIds": [s.globex] }),
    )
    .await;
    let (status, _) = s
        .call(
            &s.staff,
            "POST",
            "/api/v1/storefront/items",
            json!({ "description": "no name and no product" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &s.staff,
            "DELETE",
            &format!(
                "/api/v1/storefront/categories/{}",
                services.as_str().unwrap()
            ),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // An image: sniffed, not taken on trust.
    let image = format!("/api/v1/storefront/items/{laptop_id}/image");
    let (status, _) = s.upload(&image, "image/png", b"<svg/>").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, with_image) = s.upload(&image, "image/png", PNG).await;
    assert_eq!(status, StatusCode::OK, "{with_image}");
    assert_eq!(with_image["hasImage"], true);

    // Ada (a client user) browses: what Acme may see, the hidden price
    // left out, the empty category not shown, no costs anywhere.
    let (ada, ada_contact) = s.portal_user(s.acme, "Ada", "client_user").await;
    let (bob, _) = s.portal_user(s.acme, "Bob", "client_approver").await;
    let (gil, _) = s.portal_user(s.globex, "Gil", "client_user").await;
    let (_, me) = s.call(&ada, "GET", "/api/portal/v1/me", Value::Null).await;
    assert!(
        me["modules"]
            .as_array()
            .unwrap()
            .contains(&json!("storefront")),
        "{me}"
    );
    let (status, store) = s
        .call(&ada, "GET", "/api/portal/v1/storefront", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{store}");
    assert_eq!(store["intro"], "Ask us for anything.");
    assert_eq!(store["canRequest"], true);
    assert_eq!(
        names(&store["items"]),
        ["Cloud backup", "Laptop 14", "Office move"]
    );
    assert!(!store.to_string().contains("\"700"), "{store}"); // the cost
    assert!(store.to_string().find("cost").is_none());
    let category_ids: Vec<&Value> = store["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["id"])
        .collect();
    assert!(category_ids.contains(&&hardware) && category_ids.contains(&&laptops));
    assert!(!category_ids.contains(&&empty));
    let item = |name: &str| {
        store["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(item("Office move")["priceMax"], "1500");
    assert_eq!(item("Cloud backup")["price"], Value::Null);
    assert_eq!(item("Laptop 14")["sku"], "LAP-14");
    let (_, globex_store) = s
        .call(&gil, "GET", "/api/portal/v1/storefront", Value::Null)
        .await;
    assert!(names(&globex_store["items"]).contains(&"Globex special"));
    let (status, _) = s
        .call(
            &ada,
            "GET",
            &format!("/api/portal/v1/storefront/items/{laptop_id}/image"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Ada asks for two laptops and backup, plus something unlisted.
    let (status, problem) = s
        .call(
            &ada,
            "POST",
            "/api/portal/v1/storefront/requests",
            json!({ "lines": [] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let globex_only = globex_store["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "Globex special")
        .unwrap()["id"]
        .clone();
    let (status, _) = s
        .call(
            &ada,
            "POST",
            "/api/portal/v1/storefront/requests",
            json!({ "lines": [{ "itemId": globex_only, "quantity": 1 }] }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, req) = s
        .call(
            &ada,
            "POST",
            "/api/portal/v1/storefront/requests",
            json!({ "lines": [
                { "itemId": laptop_id, "quantity": 2, "note": "For the new starters" },
                { "itemId": backup, "quantity": "10" },
                { "itemId": setup_svc, "quantity": 1 }
            ], "customRequest": "A label printer", "note": "Before March" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{req}");
    assert_eq!(req["status"], "requested");
    assert_eq!(req["requesterName"], "Ada Client");
    assert_eq!(req["lines"].as_array().unwrap().len(), 3);
    // The hidden estimate stays hidden on the request too.
    assert_eq!(req["lines"][1]["price"], Value::Null);
    assert_eq!(req["lines"][0]["price"], "1000");
    let request_id = req["id"].as_str().unwrap().to_owned();
    let opportunity = req["opportunityId"].as_str().unwrap().to_owned();

    // The opportunity: for Acme, from the storefront, Ada as contact,
    // owned by the default owner, worth the estimate.
    let opp = s
        .ok(
            "GET",
            &format!("/api/v1/opportunities/{opportunity}"),
            Value::Null,
        )
        .await;
    assert_eq!(opp["orgId"], json!(s.acme));
    assert_eq!(opp["source"], "Storefront");
    assert_eq!(opp["contactId"], json!(ada_contact));
    assert_eq!(opp["ownerId"], json!(s.staff_id));
    // 2 × 1000 + 1 × 500 one-time; 10 × 20 a month.
    assert_eq!(opp["amount"], "2500");
    assert_eq!(opp["recurring"], "200");
    assert!(
        opp["description"]
            .as_str()
            .unwrap()
            .contains("A label printer")
    );
    let events = s.events("sales.storefront.requested").await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["opportunityId"], json!(opportunity));
    assert_eq!(events[0]["lines"][0]["quantity"], "2");
    let (_, notes) = s
        .call(&s.staff, "GET", "/api/v1/notifications", Value::Null)
        .await;
    assert!(
        notes.to_string().contains("Acme asked for a quote"),
        "{notes}"
    );

    // Staff see it, and draft a quote from it.
    let listed = s
        .ok(
            "GET",
            &format!("/api/v1/storefront/requests?opportunityId={opportunity}"),
            Value::Null,
        )
        .await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["lines"][1]["price"], "20");
    let quote = s
        .ok(
            "POST",
            &format!("/api/v1/storefront/requests/{request_id}/quote"),
            Value::Null,
        )
        .await;
    assert_eq!(quote["opportunityId"], json!(opportunity));
    assert_eq!(quote["contactId"], json!(ada_contact));
    let lines = quote["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["productId"], json!(product_id));
    assert_eq!(lines[0]["unitPrice"], "1000");
    assert_eq!(lines[1]["billing"], "monthly");
    assert_eq!(lines[3]["description"], "A label printer");

    // A draft isn't shown to the client; once sent, the request is quoted
    // and links to it.
    let (_, mine) = s
        .call(
            &ada,
            "GET",
            &format!("/api/portal/v1/storefront/requests/{request_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(mine["quotes"], json!([]));
    s.ok(
        "POST",
        &format!("/api/v1/quotes/{}/send", quote["id"].as_str().unwrap()),
        json!({ "version": quote["version"] }),
    )
    .await;
    let (_, mine) = s
        .call(
            &ada,
            "GET",
            "/api/portal/v1/storefront/requests",
            Value::Null,
        )
        .await;
    assert_eq!(mine[0]["status"], "quoted");
    assert_eq!(mine[0]["quotes"][0]["id"], quote["id"]);

    // Bob (an approver) sees the company's requests; Gil sees none of them.
    let (_, company) = s
        .call(
            &bob,
            "GET",
            "/api/portal/v1/storefront/requests",
            Value::Null,
        )
        .await;
    assert_eq!(company.as_array().unwrap().len(), 1);
    let (status, _) = s
        .call(
            &gil,
            "GET",
            &format!("/api/portal/v1/storefront/requests/{request_id}"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Only approvers may request once the storefront says so.
    let settings = s
        .ok("GET", "/api/v1/storefront/settings", Value::Null)
        .await;
    let mut changed = json!({ "showPrices": false, "currency": "USD", "everyoneRequests": false,
                              "allowCustom": false, "version": settings["version"] });
    s.ok("PUT", "/api/v1/storefront/settings", changed.clone())
        .await;
    let one = json!({ "lines": [{ "itemId": laptop_id, "quantity": 1 }] });
    let (status, _) = s
        .call(
            &ada,
            "POST",
            "/api/portal/v1/storefront/requests",
            one.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, bobs) = s
        .call(&bob, "POST", "/api/portal/v1/storefront/requests", one)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{bobs}");
    // Prices are off now: nothing was shown, nothing comes back.
    assert_eq!(bobs["lines"][0]["price"], Value::Null);
    let (status, _) = s
        .call(
            &bob,
            "POST",
            "/api/portal/v1/storefront/requests",
            json!({ "customRequest": "Something unlisted" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, store) = s
        .call(&ada, "GET", "/api/portal/v1/storefront", Value::Null)
        .await;
    assert_eq!(store["canRequest"], false);
    assert!(
        store["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["price"].is_null())
    );

    // Staff without `sales:configure` can't change it.
    changed["version"] = json!(0);
    let (status, _) = s
        .call(&ada, "PUT", "/api/v1/storefront/settings", changed)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Offered to Acme only: Globex's portal has no storefront.
    let settings = s
        .ok("GET", "/api/v1/storefront/settings", Value::Null)
        .await;
    let settings = s
        .ok(
            "PUT",
            "/api/v1/storefront/settings",
            json!({ "showPrices": false, "currency": "USD", "everyoneRequests": false,
                    "allowCustom": false, "allClients": false, "clientIds": [s.acme],
                    "version": settings["version"] }),
        )
        .await;
    assert_eq!(settings["clients"][0]["name"], "Acme");
    let (status, _) = s
        .call(&gil, "GET", "/api/portal/v1/storefront", Value::Null)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, me) = s.call(&gil, "GET", "/api/portal/v1/me", Value::Null).await;
    assert!(
        !me["modules"]
            .as_array()
            .unwrap()
            .contains(&json!("storefront"))
    );
    let (status, _) = s
        .call(&ada, "GET", "/api/portal/v1/storefront", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
}
