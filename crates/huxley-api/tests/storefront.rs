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

async fn setup(pools: &TestPools, scanning: bool) -> Setup {
    let crypto = || Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(pools.app.clone(), huxley_testkit::auth_config(), crypto());
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let mut state = AppState::new(pools.app.clone(), auth, crypto(), config);
    if scanning {
        // Uploads queue for a scan; the test decides the verdicts.
        state = state.with_storage(huxley_storage::Storage::memory().with_scanning(true, true));
    }
    let app = router(state);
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
    let s = setup(&db.pools, false).await;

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

impl Setup {
    async fn product(&self, sku: &str, price: &str) -> String {
        self.ok(
            "POST",
            "/api/v1/catalog/products",
            json!({ "orgId": self.root, "product": {
                "sku": sku, "name": sku, "kind": "product", "price": price
            } }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn settings(&self, extra: Value) -> Value {
        let current = self
            .ok("GET", "/api/v1/storefront/settings", Value::Null)
            .await;
        let mut body = json!({ "showPrices": true, "currency": "USD", "everyoneRequests": true,
                               "allowCustom": true, "defaultOwnerId": self.staff_id,
                               "version": current["version"] });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.ok("PUT", "/api/v1/storefront/settings", body).await
    }

    async fn set_scan(&self, item: &str, status: &str) {
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let done = sqlx::query(
            "UPDATE file_scans SET status = $2 WHERE storage_key = \
               (SELECT image_key FROM storefront_items WHERE id = $1::uuid)",
        )
        .bind(item)
        .bind(status)
        .execute(&mut *tx)
        .await
        .unwrap();
        assert_eq!(done.rows_affected(), 1);
        tx.commit().await.unwrap();
    }
}

fn price_of<'a>(store: &'a Value, name: &str) -> &'a Value {
    &store["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == name)
        .unwrap()["price"]
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // price books, approval, changes and images, end to end
async fn price_books_approval_changes_and_scanned_images() {
    let Some(db) = isolated("storefront_followups").await else {
        return;
    };
    let s = setup(&db.pools, true).await;
    let laptop = s.product("LAP-14", "1000").await;
    let mouse = s.product("MOUSE", "50").await;
    s.settings(json!({})).await;
    let item = |product: &str| json!({ "productId": product });
    let laptop_item = s
        .ok("POST", "/api/v1/storefront/items", item(&laptop))
        .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mouse_item = s.ok("POST", "/api/v1/storefront/items", item(&mouse)).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // A price book for Acme: its own laptop price, 10% off the rest.
    let (status, problem) = s
        .call(
            &s.staff,
            "POST",
            "/api/v1/price-books",
            json!({ "name": "Bad", "discountPct": "120" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let book = s
        .ok(
            "POST",
            "/api/v1/price-books",
            json!({ "name": "Acme pricing", "discountPct": "10",
                    "prices": [{ "productId": laptop, "price": "850" }],
                    "clientIds": [s.acme] }),
        )
        .await;
    assert_eq!(book["prices"][0]["listPrice"], "1000");
    assert_eq!(book["clients"][0]["name"], "Acme");
    let listed = s.ok("GET", "/api/v1/price-books", Value::Null).await;
    assert_eq!(listed[0]["productCount"], 1);
    let pricing = s
        .ok(
            "GET",
            &format!("/api/v1/orgs/{}/pricing", s.acme),
            Value::Null,
        )
        .await;
    assert_eq!(pricing["book"]["name"], "Acme pricing");
    assert_eq!(pricing["discountPct"], "10");
    assert_eq!(pricing["prices"][&laptop], "850");
    let none = s
        .ok(
            "GET",
            &format!("/api/v1/orgs/{}/pricing", s.globex),
            Value::Null,
        )
        .await;
    assert_eq!(none["book"], Value::Null);

    // The storefront prices each client from its book.
    let (ada, _) = s.portal_user(s.acme, "Ada", "client_user").await;
    let (bob, _) = s.portal_user(s.acme, "Bob", "client_approver").await;
    let (gil, _) = s.portal_user(s.globex, "Gil", "client_user").await;
    let (_, store) = s
        .call(&ada, "GET", "/api/portal/v1/storefront", Value::Null)
        .await;
    assert_eq!(price_of(&store, "LAP-14"), "850");
    assert_eq!(price_of(&store, "MOUSE"), "45");
    let (_, store) = s
        .call(&gil, "GET", "/api/portal/v1/storefront", Value::Null)
        .await;
    assert_eq!(price_of(&store, "LAP-14"), "1000");

    // So do quotes, for lines given no price.
    let quote = s
        .ok(
            "POST",
            "/api/v1/quotes",
            json!({ "orgId": s.acme, "quote": { "title": "Kit", "currency": "USD", "lines": [
                { "kind": "item", "productId": laptop },
                { "kind": "item", "productId": mouse },
                { "kind": "item", "productId": mouse, "unitPrice": "60" }
            ] } }),
        )
        .await;
    assert_eq!(quote["lines"][0]["unitPrice"], "850");
    assert_eq!(quote["lines"][1]["unitPrice"], "45");
    assert_eq!(quote["lines"][2]["unitPrice"], "60");

    // Approval for requests of 500 or more.
    let settings = s
        .settings(json!({ "approval": true, "approvalThreshold": "500" }))
        .await;
    assert_eq!(settings["approval"], true);
    assert_eq!(settings["approvalThreshold"], "500");
    let post = async |who: &str, lines: Value| {
        s.call(
            who,
            "POST",
            "/api/portal/v1/storefront/requests",
            json!({ "lines": lines }),
        )
        .await
    };
    // Under the threshold: straight to sales.
    let (status, small) = post(&ada, json!([{ "itemId": mouse_item, "quantity": 2 }])).await;
    assert_eq!(status, StatusCode::CREATED, "{small}");
    assert_eq!(small["status"], "requested");
    assert_eq!(small["approvalStatus"], Value::Null);
    // Over it: waits for Bob, and sales sees no opportunity yet.
    let (_, big) = post(&ada, json!([{ "itemId": laptop_item, "quantity": 1 }])).await;
    assert_eq!(big["status"], "pending_approval", "{big}");
    assert_eq!(big["opportunityId"], Value::Null);
    assert_eq!(big["canEdit"], true);
    assert_eq!(big["canDecide"], false);
    let big_id = big["id"].as_str().unwrap().to_owned();
    assert_eq!(
        s.events("sales.storefront.approval_requested").await.len(),
        1
    );
    assert_eq!(s.events("sales.storefront.requested").await.len(), 1);
    let (status, _) = s
        .call(
            &s.staff,
            "POST",
            &format!("/api/v1/storefront/requests/{big_id}/quote"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // An approver's own request needs no approval.
    let (_, bobs) = post(&bob, json!([{ "itemId": laptop_item, "quantity": 1 }])).await;
    assert_eq!(bobs["status"], "requested", "{bobs}");

    // Ada changes it while it waits; Ada can't decide, Bob can.
    let uri = format!("/api/portal/v1/storefront/requests/{big_id}");
    let (status, changed) = s
        .call(
            &ada,
            "PUT",
            &uri,
            json!({ "lines": [{ "itemId": laptop_item, "quantity": 2 }], "note": "Two please",
                    "version": big["version"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["lines"][0]["quantity"], "2");
    let (status, _) = s
        .call(
            &ada,
            "PUT",
            &uri,
            json!({ "lines": [{ "itemId": laptop_item, "quantity": 3 }], "version": big["version"] }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = s
        .call(
            &ada,
            "POST",
            &format!("{uri}/decision"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, seen) = s.call(&bob, "GET", &uri, Value::Null).await;
    assert_eq!(seen["canDecide"], true);
    let (status, approved) = s
        .call(
            &bob,
            "POST",
            &format!("{uri}/decision"),
            json!({ "approve": true, "note": "Go ahead" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "requested");
    assert_eq!(approved["approvalStatus"], "approved");
    assert_eq!(approved["decidedByName"], "Bob Client");
    let opportunity = approved["opportunityId"].as_str().unwrap().to_owned();
    let opp_uri = format!("/api/v1/opportunities/{opportunity}");
    let opp = s.ok("GET", &opp_uri, Value::Null).await;
    assert_eq!(opp["amount"], "1700");
    let decided = s.events("sales.storefront.approval_decided").await;
    assert_eq!(decided[0]["decision"], "approved");
    let (status, _) = s
        .call(
            &bob,
            "POST",
            &format!("{uri}/decision"),
            json!({ "approve": false }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Until it's quoted, Ada can still change it (the opportunity follows)
    // and cancel it (the opportunity is lost).
    let (status, changed) = s
        .call(
            &ada,
            "PUT",
            &uri,
            json!({ "lines": [{ "itemId": laptop_item, "quantity": 3 }],
                    "version": approved["version"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let opp = s.ok("GET", &opp_uri, Value::Null).await;
    assert_eq!(opp["amount"], "2550");
    assert_eq!(s.events("sales.storefront.request_changed").await.len(), 2);
    let (status, cancelled) = s
        .call(&ada, "POST", &format!("{uri}/cancel"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["cancelledByName"], "Ada Client");
    assert_eq!(cancelled["canEdit"], false);
    let opp = s.ok("GET", &opp_uri, Value::Null).await;
    assert_eq!(opp["status"], "lost");
    let (status, _) = s
        .call(&ada, "POST", &format!("{uri}/cancel"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A rejected request never reaches sales, and can't be changed.
    let (_, other) = post(&ada, json!([{ "itemId": laptop_item, "quantity": 1 }])).await;
    let other_uri = format!(
        "/api/portal/v1/storefront/requests/{}",
        other["id"].as_str().unwrap()
    );
    let (_, rejected) = s
        .call(
            &bob,
            "POST",
            &format!("{other_uri}/decision"),
            json!({ "approve": false, "note": "Not this quarter" }),
        )
        .await;
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert_eq!(rejected["decisionNote"], "Not this quarter");
    assert_eq!(rejected["opportunityId"], Value::Null);
    let (status, _) = s
        .call(
            &ada,
            "PUT",
            &other_uri,
            json!({ "lines": [{ "itemId": laptop_item, "quantity": 1 }],
                    "version": rejected["version"] }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Images wait for their malware scan before clients see them, and an
    // infected one is never served.
    let image = format!("/api/v1/storefront/items/{laptop_item}/image");
    let (status, with_image) = s.upload(&image, "image/png", PNG).await;
    assert_eq!(status, StatusCode::OK, "{with_image}");
    assert_eq!(with_image["imageScan"], "pending");
    let portal_image = format!("/api/portal/v1/storefront/items/{laptop_item}/image");
    let has_image = async || {
        let (_, store) = s
            .call(&ada, "GET", "/api/portal/v1/storefront", Value::Null)
            .await;
        store["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == "LAP-14")
            .unwrap()["hasImage"]
            .clone()
    };
    assert_eq!(has_image().await, false);
    let (status, _) = s.call(&ada, "GET", &portal_image, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    s.set_scan(&laptop_item, "clean").await;
    assert_eq!(has_image().await, true);
    let (status, _) = s.call(&ada, "GET", &portal_image, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    s.set_scan(&laptop_item, "infected").await;
    let (status, _) = s.call(&ada, "GET", &portal_image, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s.call(&s.staff, "GET", &image, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Deleting the quarantined file takes it off the item.
    let scans = s
        .ok(
            "GET",
            "/api/v1/platform/file-scans?status=infected",
            Value::Null,
        )
        .await;
    let scan = scans
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["source"] == "storefront_image")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    s.ok(
        "DELETE",
        &format!("/api/v1/platform/file-scans/{scan}"),
        Value::Null,
    )
    .await;
    let after = s
        .ok(
            "GET",
            &format!("/api/v1/storefront/items/{laptop_item}"),
            Value::Null,
        )
        .await;
    assert_eq!(after["hasImage"], false);
}
