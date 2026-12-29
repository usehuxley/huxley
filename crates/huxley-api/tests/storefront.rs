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
use huxley_engine::RunStatus;
use huxley_engine::approval::Verdict;
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

mod support;

const PASSWORD: &str = "storefront api passphrase";
const NOTIFY: &str =
    include_str!("../../huxley-packs/builtin/storefront/workflows/notify-storefront-request.yaml");
const EMAIL: &str =
    include_str!("../../huxley-packs/builtin/storefront/workflows/email-storefront-approvals.yaml");
const APPROVE: &str =
    include_str!("../../huxley-packs/builtin/storefront/workflows/approve-storefront-request.yaml");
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
    assert_eq!(events[0]["ownerId"], json!(s.staff_id));
    // The Storefront pack tells the owner (sc-333).
    let (engine, _) = support::engine(&s.pools);
    let request_uuid: Uuid = request_id.parse().unwrap();
    assert!(support::on_latest_event(&engine, &s.pools.owner, s.acme, NOTIFY, request_uuid).await);
    let told = support::told(&s.pools.owner, s.staff_id).await;
    let (kind, title, body, link) = told.last().unwrap();
    assert_eq!(kind, "sales.storefront_request");
    assert_eq!(title, "Acme asked for a quote");
    assert_eq!(
        body,
        &format!(
            "Ada Client sent storefront request {}: {}",
            req["number"],
            opp["name"].as_str().unwrap()
        )
    );
    assert_eq!(
        link.as_deref(),
        Some(format!("/sales/opportunities/{opportunity}").as_str())
    );
    // And whoever storefront_also_tell names (a team, here), but not the
    // owner twice.
    let tess = Uuid::now_v7();
    let team = Uuid::now_v7();
    for sql in [
        "INSERT INTO users (id, email, display_name) VALUES ($1, $1::text || '@example.com', 'Tess')",
        "INSERT INTO teams (id, name) VALUES ($2, 'Sales desk')",
        "INSERT INTO team_members (team_id, user_id) VALUES ($2, $1)",
        "INSERT INTO team_members (team_id, user_id) VALUES ($2, $3)",
    ] {
        sqlx::query(sql)
            .bind(tess)
            .bind(team)
            .bind(s.staff_id)
            .execute(&s.pools.owner)
            .await
            .unwrap();
    }
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    let crypto = Crypto::new(s.pools.app.clone(), huxley_crypto::testing::key_ring());
    huxley_variables::set(
        &mut tx,
        &RequestContext::system(Via::System),
        &crypto,
        s.root,
        "storefront_also_tell",
        &huxley_variables::VariableInput {
            kind: huxley_variables::VariableType::String,
            value: json!(format!("team:{team}")),
            description: None,
            locked: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let before = told.len();
    assert!(support::on_latest_event(&engine, &s.pools.owner, s.acme, NOTIFY, request_uuid).await);
    let tess_told = support::told(&s.pools.owner, tess).await;
    assert_eq!(tess_told.len(), 1, "{tess_told:?}");
    assert_eq!(tess_told[0].1, "Acme asked for a quote");
    assert_eq!(
        support::told(&s.pools.owner, s.staff_id).await.len(),
        before + 1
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

/// The approval workflow in front of a request (sc-350): whoever its
/// approval step names, only the company's client approvers can approve.
#[tokio::test]
#[allow(clippy::too_many_lines)] // each way of widening it, then an automatic approval
async fn a_workflow_cant_widen_who_approves_a_storefront_request() {
    let Some(db) = isolated("storefront_widen").await else {
        return;
    };
    let s = setup(&db.pools, false).await;
    s.settings(json!({ "approval": true })).await;
    let (ada, _) = s.portal_user(s.acme, "Ada", "client_user").await;
    let (bob, bob_contact) = s.portal_user(s.acme, "Bob", "client_approver").await;
    let (engine, mail) = support::engine(&s.pools);
    let owner = &s.pools.owner;
    let ask = async || -> Uuid {
        let (status, r) = s
            .call(
                &ada,
                "POST",
                "/api/portal/v1/storefront/requests",
                json!({ "customRequest": "A label printer" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{r}");
        assert_eq!(r["status"], "pending_approval", "{r}");
        r["id"].as_str().unwrap().parse().unwrap()
    };
    let seen = async |id: Uuid| {
        s.ok(
            "GET",
            &format!("/api/v1/storefront/requests/{id}"),
            Value::Null,
        )
        .await
    };
    let workflow = |steps: &str| {
        format!(
            "apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata:\n  key: widened\n  name: Widened\n\
             spec:\n  triggers:\n    - type: event\n      event: sales.storefront.approval_requested\n\
             \x20 steps:\n{steps}"
        )
    };
    let decide = "    - id: decide\n      type: core.storefront.decide\n      with:\n\
                  \x20       request_id: \"{{ inputs.requestId }}\"\n        approval: review\n";
    let failed = |(status, error): (RunStatus, Option<Value>), code: &str| {
        assert_eq!(status, RunStatus::Failed, "{error:?}");
        let error = error.unwrap().to_string();
        assert!(error.contains(code), "{error}");
    };
    let approval_of = async |run: Uuid| -> Uuid {
        sqlx::query_scalar("SELECT id FROM approvals WHERE run_id = $1")
            .bind(run)
            .fetch_one(owner)
            .await
            .unwrap()
    };

    // A workflow that asks staff too: staff can't approve for the client.
    let staffed = workflow(&format!(
        "    - id: review\n      type: approval\n      title: Approve it\n      \
         approvers: [\"user:{}\", client_approvers]\n      expires: 1d\n{decide}",
        s.staff_id
    ));
    let first = ask().await;
    let run = support::start_on_latest_event(&engine, s.acme, &staffed, first, owner)
        .await
        .unwrap();
    support::waiting(&engine, owner, run).await;
    engine
        .decide_approval_as(
            &RequestContext::system(Via::System),
            approval_of(run).await,
            s.staff_id,
            Verdict::Approve,
            None,
        )
        .await
        .unwrap();
    failed(support::settle(&engine, owner, run).await, "forbidden");
    assert_eq!(seen(first).await["status"], "pending_approval");
    // With no workflow waiting on it, Bob decides it in the portal himself.
    let (status, decided) = s
        .call(
            &bob,
            "POST",
            &format!("/api/portal/v1/storefront/requests/{first}/decision"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["status"], "requested");

    // Bob loses the approver role before the workflow applies his
    // decision: it's refused.
    let second = ask().await;
    let run = support::start_on_latest_event(&engine, s.acme, APPROVE, second, owner)
        .await
        .unwrap();
    support::waiting(&engine, owner, run).await;
    let uri = format!("/api/portal/v1/storefront/requests/{second}");
    // Ada isn't one of its approvers.
    let (status, _) = s
        .call(
            &ada,
            "POST",
            &format!("{uri}/decision"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, recorded) = s
        .call(
            &bob,
            "POST",
            &format!("{uri}/decision"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{recorded}");
    assert_eq!(recorded["status"], "pending_approval");
    // Until the workflow applies it, nobody decides around it.
    let (status, _) = s
        .call(
            &bob,
            "POST",
            &format!("{uri}/decision"),
            json!({ "approve": false }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let role = async |role: &str| {
        sqlx::query("UPDATE portal_accounts SET role = $2 WHERE contact_id = $1")
            .bind(bob_contact.parse::<Uuid>().unwrap())
            .bind(role)
            .execute(owner)
            .await
            .unwrap();
    };
    role("client_user").await;
    failed(support::settle(&engine, owner, run).await, "forbidden");
    role("client_approver").await;
    assert_eq!(seen(second).await["status"], "pending_approval");

    // A workflow at another company can't decide Acme's requests.
    let globex = workflow(
        "    - id: decide\n      type: core.storefront.decide\n      with:\n\
         \x20       request_id: \"{{ inputs.requestId }}\"\n        decision: approved\n",
    );
    let run = support::start_on_latest_event(&engine, s.globex, &globex, second, owner)
        .await
        .unwrap();
    failed(support::settle(&engine, owner, run).await, "not_found");

    // But a workflow may approve it by itself (a small request, say).
    let run = support::start_on_latest_event(&engine, s.acme, &globex, second, owner)
        .await
        .unwrap();
    support::finish(&engine, owner, run).await;
    let approved = seen(second).await;
    assert_eq!(approved["status"], "requested", "{approved}");
    assert_eq!(approved["approvalStatus"], "approved");
    assert_eq!(approved["decidedByName"], Value::Null);
    assert!(support::on_latest_event(&engine, owner, s.acme, EMAIL, second).await);
    {
        let sent = mail.lock().unwrap();
        let last = sent.last().unwrap();
        assert!(last.to.starts_with("ada@"), "{}", last.to);
        assert!(
            last.text.contains(
                "It was approved automatically, and it's gone to your IT provider for a quote."
            ),
            "{}",
            last.text
        );
    }

    // A cancelled request's approval closes, and its run stops.
    let third = ask().await;
    let run = support::start_on_latest_event(&engine, s.acme, APPROVE, third, owner)
        .await
        .unwrap();
    support::waiting(&engine, owner, run).await;
    let (status, _) = s
        .call(
            &ada,
            "POST",
            &format!("/api/portal/v1/storefront/requests/{third}/cancel"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = support::settle(&engine, owner, run).await;
    assert_eq!(status, RunStatus::Cancelled);
    let closed: String = sqlx::query_scalar("SELECT status::text FROM approvals WHERE run_id = $1")
        .bind(run)
        .fetch_one(owner)
        .await
        .unwrap();
    assert_eq!(closed, "cancelled");

    // Decided by another workflow while the approval waits: the approval
    // closes as cancelled, and its run stops, rather than waiting on a
    // decision already made (sc-373).
    let fourth = ask().await;
    let waits = support::start_on_latest_event(&engine, s.acme, APPROVE, fourth, owner)
        .await
        .unwrap();
    support::waiting(&engine, owner, waits).await;
    let auto = support::start_on_latest_event(&engine, s.acme, &globex, fourth, owner)
        .await
        .unwrap();
    support::finish(&engine, owner, auto).await;
    assert_eq!(seen(fourth).await["approvalStatus"], "approved");
    let (status, _) = support::settle(&engine, owner, waits).await;
    assert_eq!(status, RunStatus::Cancelled);
    let closed: String = sqlx::query_scalar("SELECT status::text FROM approvals WHERE run_id = $1")
        .bind(waits)
        .fetch_one(owner)
        .await
        .unwrap();
    assert_eq!(closed, "cancelled");

    // Past its expiry, before a worker expires it: deciding expires it
    // there and then, as its step job would (the run fails on the
    // timeout), and decides the request directly (sc-381).
    let fifth = ask().await;
    let lapsed = support::start_on_latest_event(&engine, s.acme, APPROVE, fifth, owner)
        .await
        .unwrap();
    support::waiting(&engine, owner, lapsed).await;
    sqlx::query("UPDATE approvals SET expires_at = now() - interval '1 second' WHERE run_id = $1")
        .bind(lapsed)
        .execute(owner)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE jobs SET run_at = now() - interval '1 second' WHERE run_id = $1 AND kind = 'step'",
    )
    .bind(lapsed)
    .execute(owner)
    .await
    .unwrap();
    let (status, decided) = s
        .call(
            &bob,
            "POST",
            &format!("/api/portal/v1/storefront/requests/{fifth}/decision"),
            json!({ "approve": false, "note": "Not this year" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["status"], "rejected", "{decided}");
    let expired: String =
        sqlx::query_scalar("SELECT status::text FROM approvals WHERE run_id = $1")
            .bind(lapsed)
            .fetch_one(owner)
            .await
            .unwrap();
    assert_eq!(expired, "expired");
    failed(support::settle(&engine, owner, lapsed).await, "timeout");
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
    let (bob, bob_contact) = s.portal_user(s.acme, "Bob", "client_approver").await;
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
    let asked = s.events("sales.storefront.approval_requested").await;
    assert_eq!(asked.len(), 1);
    // Bob, the company's approver, is who may approve it.
    assert_eq!(
        asked[0]["approvers"],
        json!([format!("contact:{bob_contact}")])
    );
    // The Storefront pack asks him on the approval step, by email too.
    let (engine, mail) = support::engine(&s.pools);
    let big_uuid: Uuid = big_id.parse().unwrap();
    let review = support::start_on_latest_event(&engine, s.acme, APPROVE, big_uuid, &s.pools.owner)
        .await
        .unwrap();
    support::waiting(&engine, &s.pools.owner, review).await;
    {
        let sent = mail.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].to.starts_with("bob@"), "{}", sent[0].to);
        assert_eq!(
            sent[0].subject,
            format!("Approval needed: Storefront request {}", big["number"])
        );
        assert!(
            sent[0].text.contains(
                "Ada Client asked for a quote from the storefront. It goes to your IT provider \
                 once someone approves it."
            ),
            "{}",
            sent[0].text
        );
        assert!(
            sent[0].text.contains("https://portal.example/approvals/"),
            "{}",
            sent[0].text
        );
    }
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
    // The workflow applies it.
    assert_eq!(approved["status"], "pending_approval");
    support::finish(&engine, &s.pools.owner, review).await;
    let (_, approved) = s.call(&bob, "GET", &uri, Value::Null).await;
    assert_eq!(approved["status"], "requested");
    assert_eq!(approved["approvalStatus"], "approved");
    assert_eq!(approved["decidedByName"], "Bob Client");
    let opportunity = approved["opportunityId"].as_str().unwrap().to_owned();
    let opp_uri = format!("/api/v1/opportunities/{opportunity}");
    let opp = s.ok("GET", &opp_uri, Value::Null).await;
    assert_eq!(opp["amount"], "1700");
    let decided = s.events("sales.storefront.approval_decided").await;
    assert_eq!(decided[0]["decision"], "approved");
    // Ada hears, by email.
    assert!(support::on_latest_event(&engine, &s.pools.owner, s.acme, EMAIL, big_uuid).await);
    {
        let sent = mail.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert!(sent[1].to.starts_with("ada@"), "{}", sent[1].to);
        assert_eq!(
            sent[1].subject,
            format!("Storefront request {} approved", big["number"])
        );
        assert!(
            sent[1].text.contains(
                "Bob Client approved it, and it's gone to your IT provider for a quote. They said: Go ahead"
            ),
            "{}",
            sent[1].text
        );
    }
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
    // Its owner is told (by the Storefront pack).
    assert!(support::on_latest_event(&engine, &s.pools.owner, s.acme, NOTIFY, big_uuid).await);
    let told = support::told(&s.pools.owner, s.staff_id).await;
    assert_eq!(told.last().unwrap().1, "Acme changed a storefront request");
    assert_eq!(
        told.last().unwrap().2,
        format!("Ada Client changed storefront request {}.", big["number"])
    );
    let (status, cancelled) = s
        .call(&ada, "POST", &format!("{uri}/cancel"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["cancelledByName"], "Ada Client");
    assert_eq!(cancelled["canEdit"], false);
    let opp = s.ok("GET", &opp_uri, Value::Null).await;
    assert_eq!(opp["status"], "lost");
    assert!(support::on_latest_event(&engine, &s.pools.owner, s.acme, NOTIFY, big_uuid).await);
    let told = support::told(&s.pools.owner, s.staff_id).await;
    assert_eq!(
        told.last().unwrap().1,
        "Acme cancelled a storefront request"
    );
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
    let other_uuid: Uuid = other["id"].as_str().unwrap().parse().unwrap();
    assert!(support::on_latest_event(&engine, &s.pools.owner, s.acme, EMAIL, other_uuid).await);
    {
        let sent = mail.lock().unwrap();
        let last = sent.last().unwrap();
        assert_eq!(
            last.subject,
            format!("Storefront request {} not approved", other["number"])
        );
        assert!(
            last.text
                .contains("Bob Client didn't approve it. They said: Not this quarter"),
            "{}",
            last.text
        );
    }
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
