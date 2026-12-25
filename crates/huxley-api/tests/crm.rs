//! The `crm` module's API against a real PostgreSQL: company details,
//! sites, contacts and their companies, custom fields, permissions and the
//! module gate.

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

const PASSWORD: &str = "crm api passphrase";

struct Setup {
    pools: TestPools,
    app: axum::Router,
    provider: Uuid,
    acme: Uuid,
    globex: Uuid,
    owner: String,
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
    // The module is instance-wide: switch it on (other tests may have too).
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    // Service desk needs crm, so it's on too: narrowing crm off turns it off first.
    for module in ["crm", "servicedesk"] {
        huxley_modules::set_enabled(&mut tx, &ctx, module, true, false)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let provider = org(&pools, root, huxley_orgs::OrgKind::Provider, "Crm MSP").await;
    let acme = org(&pools, provider, huxley_orgs::OrgKind::Client, "Acme").await;
    let globex = org(&pools, provider, huxley_orgs::OrgKind::Client, "Globex").await;
    let owner = login(&app, &user(&pools, None).await.1).await;
    Some(Setup {
        pools,
        app,
        provider,
        acme,
        globex,
        owner,
    })
}

/// A user, optionally with a built-in role at an organization.
async fn user(pools: &TestPools, role_at: Option<(&str, Uuid)>) -> (Uuid, String) {
    let email = format!("{}@example.com", unique("crm").replace(' ', "."));
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let u = huxley_auth::create_user(&mut tx, &ctx, &email, "Crm User", PASSWORD)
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
    (u.id, email)
}

async fn login(app: &axum::Router, email: &str) -> String {
    huxley_testkit::sign_in(app, email, PASSWORD).await
}

/// Turns a module off for a provider, first turning off for it the
/// enabled modules that need it (other tests turn modules on instance-wide).
async fn narrow_off(tx: &mut sqlx::PgConnection, provider: Uuid, module: &'static str) {
    let ctx = RequestContext::system(Via::System);
    let mut pending = vec![module];
    while let Some(&key) = pending.last() {
        match huxley_modules::set_for_org(tx, &ctx, provider, key, false).await {
            Ok(_) => {
                pending.pop();
            }
            Err(huxley_modules::SetError::Module(huxley_modules::ModuleError::HasDependents(
                needing,
            ))) => pending.extend(needing),
            Err(e) => panic!("turning {key} off: {e}"),
        }
    }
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

    async fn contact(&self, cookie: &str, org: Uuid, body: Value) -> Value {
        let (status, contact) = self
            .call(
                cookie,
                "POST",
                &format!("/api/v1/orgs/{org}/contacts"),
                Some(body),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{contact}");
        contact
    }
}

#[tokio::test]
async fn company_details_and_sites() {
    let Some(s) = setup().await else { return };
    let company = format!("/api/v1/orgs/{}/company", s.acme);

    // Defaults until saved; saving needs the version read.
    let (status, details) = s.call(&s.owner, "GET", &company, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(details["relationship"], "client");
    assert_eq!(details["version"], 0);
    let save = |version: i64| {
        json!({ "relationship": "client", "status": "onboarding", "website": "https://acme.example",
                "phone": "+44 20 7946 0000", "version": version })
    };
    let (status, saved) = s.call(&s.owner, "PUT", &company, Some(save(0))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["status"], "onboarding");
    let (status, _) = s.call(&s.owner, "PUT", &company, Some(save(0))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, problem) = s
        .call(
            &s.owner,
            "PUT",
            &company,
            Some(json!({ "relationship": "friend", "status": "active", "version": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");

    // The first site is the primary one; a new primary takes over.
    let sites = format!("/api/v1/orgs/{}/sites", s.acme);
    let (status, hq) = s
        .call(
            &s.owner,
            "POST",
            &sites,
            Some(json!({ "name": "HQ", "city": "London", "country": "gb", "timezone": "Europe/London",
                         "hours": { "mon": [["09:00", "17:30"]], "tue": [["09:00", "17:30"]] } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{hq}");
    assert_eq!(hq["isPrimary"], true);
    assert_eq!(hq["country"], "GB");
    let (_, depot) = s
        .call(
            &s.owner,
            "POST",
            &sites,
            Some(json!({ "name": "Depot", "timezone": "America/New_York", "isPrimary": true })),
        )
        .await;
    assert_eq!(depot["isPrimary"], true);
    let (_, listed) = s.call(&s.owner, "GET", &sites, None).await;
    let names: Vec<(&str, bool)> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap(),
                s["isPrimary"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(names, [("Depot", true), ("HQ", false)]);

    for bad in [
        json!({ "name": "X", "timezone": "Mars/Base" }),
        json!({ "name": "X", "hours": { "mon": [["17:00", "09:00"]] } }),
        json!({ "name": "" }),
    ] {
        let (status, problem) = s.call(&s.owner, "POST", &sites, Some(bad.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad} {problem}");
    }

    // Updating needs the current version; archiving hides it.
    let site = format!("/api/v1/sites/{}", hq["id"].as_str().unwrap());
    let (status, moved) = s
        .call(
            &s.owner,
            "PUT",
            &site,
            Some(json!({ "name": "Head office", "timezone": "Europe/London", "version": hq["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["name"], "Head office");
    let (status, _) = s
        .call(
            &s.owner,
            "PUT",
            &site,
            Some(json!({ "name": "Stale", "version": hq["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        s.call(&s.owner, "DELETE", &site, None).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, listed) = s.call(&s.owner, "GET", &sites, None).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn contacts_belong_to_a_primary_company_and_can_link_to_more() {
    let Some(s) = setup().await else { return };
    let ada = s
        .contact(
            &s.owner,
            s.acme,
            json!({ "firstName": "Ada", "lastName": "Lovelace", "email": "Ada@Acme.example",
                    "jobTitle": "CTO", "externalIds": { "entra": "00000000-0000-0000-0000-000000000001" } }),
        )
        .await;
    assert_eq!(ada["name"], "Ada Lovelace");
    assert_eq!(ada["email"], "ada@acme.example");
    assert_eq!(ada["companies"][0]["isPrimary"], true);
    assert_eq!(ada["companies"][0]["jobTitle"], "CTO");
    s.contact(
        &s.owner,
        s.acme,
        json!({ "firstName": "Grace", "lastName": "Hopper" }),
    )
    .await;

    // Listed and searchable at its company.
    let list = |org: Uuid, search: &str| format!("/api/v1/orgs/{org}/contacts?search={search}");
    let (_, found) = s.call(&s.owner, "GET", &list(s.acme, "love"), None).await;
    assert_eq!(found["total"], 1);
    assert_eq!(found["items"][0]["name"], "Ada Lovelace");
    let (_, all) = s.call(&s.owner, "GET", &list(s.acme, ""), None).await;
    assert_eq!(all["total"], 2);

    // Linked to Globex too, then Globex becomes the primary company.
    let id = ada["id"].as_str().unwrap();
    let links = format!("/api/v1/contacts/{id}/companies");
    let (status, linked) = s
        .call(
            &s.owner,
            "PUT",
            &links,
            Some(json!({ "version": ada["version"], "companies": [
                { "orgId": s.acme, "jobTitle": "CTO", "isPrimary": true },
                { "orgId": s.globex, "jobTitle": "Advisor" } ] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    let (_, at_globex) = s.call(&s.owner, "GET", &list(s.globex, ""), None).await;
    assert_eq!(at_globex["total"], 1);
    let (status, problem) = s
        .call(
            &s.owner,
            "PUT",
            &links,
            Some(json!({ "version": linked["version"], "companies": [
                { "orgId": s.acme }, { "orgId": s.globex } ] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let (_, moved) = s
        .call(
            &s.owner,
            "PUT",
            &links,
            Some(json!({ "version": linked["version"], "companies": [
                { "orgId": s.acme, "jobTitle": "CTO" },
                { "orgId": s.globex, "jobTitle": "Advisor", "isPrimary": true } ] })),
        )
        .await;
    assert_eq!(moved["orgId"], json!(s.globex));
    assert_eq!(moved["companies"][0]["orgId"], json!(s.globex));

    // Details change with the version; archiving drops it from lists.
    let contact = format!("/api/v1/contacts/{id}");
    let (status, renamed) = s
        .call(
            &s.owner,
            "PUT",
            &contact,
            Some(json!({ "firstName": "Augusta Ada", "lastName": "King", "version": moved["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "Augusta Ada King");
    let (status, problem) = s
        .call(
            &s.owner,
            "PUT",
            &contact,
            Some(json!({ "firstName": "", "lastName": " ", "version": renamed["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(
        s.call(&s.owner, "DELETE", &contact, None).await.0,
        StatusCode::NO_CONTENT
    );
    let (_, after) = s.call(&s.owner, "GET", &list(s.acme, ""), None).await;
    assert_eq!(after["total"], 1);

    // Every change is audited and emitted as an event.
    let (events,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM events_outbox WHERE subject_id = $1 AND event_type LIKE 'contact.%'",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .fetch_one(&s.pools.owner)
    .await
    .unwrap();
    assert!(events >= 4, "{events}");
}

#[tokio::test]
async fn permissions_scope_and_the_module_gate() {
    let Some(s) = setup().await else { return };
    let (_, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;
    let (_, reader) = user(&s.pools, Some(("read_only", s.acme))).await;
    let reader = login(&s.app, &reader).await;
    let theirs = s
        .contact(&s.owner, s.globex, json!({ "firstName": "Hidden" }))
        .await;

    // A technician manages contacts at their client, not elsewhere.
    let mine = s
        .contact(&tech, s.acme, json!({ "firstName": "Tess" }))
        .await;
    let other = format!("/api/v1/contacts/{}", theirs["id"].as_str().unwrap());
    assert_eq!(
        s.call(&tech, "GET", &other, None).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("/api/v1/orgs/{}/contacts", s.globex),
            Some(json!({ "firstName": "X" })),
        )
        .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    // Nor move a contact to a company they can't manage.
    let (status, _) = s
        .call(
            &tech,
            "PUT",
            &format!("/api/v1/contacts/{}/companies", mine["id"].as_str().unwrap()),
            Some(json!({ "version": mine["version"], "companies": [{ "orgId": s.globex, "isPrimary": true }] })),
        )
        .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );

    // Read-only people read, but don't change anything.
    let acme_contacts = format!("/api/v1/orgs/{}/contacts", s.acme);
    assert_eq!(
        s.call(&reader, "GET", &acme_contacts, None).await.0,
        StatusCode::OK
    );
    let (status, _) = s
        .call(
            &reader,
            "POST",
            &acme_contacts,
            Some(json!({ "firstName": "Nope" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn custom_fields_and_the_module_gate() {
    let Some(s) = setup().await else { return };
    let (_, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;
    let (_, reader) = user(&s.pools, Some(("read_only", s.acme))).await;
    let reader = login(&s.app, &reader).await;
    let mine = s
        .contact(&tech, s.acme, json!({ "firstName": "Tess" }))
        .await;
    let acme_contacts = format!("/api/v1/orgs/{}/contacts", s.acme);

    // Contacts take custom fields, guarded by crm:manage.
    let key = format!("tier_{}", Uuid::now_v7().simple());
    let (status, field) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/custom-fields",
            Some(json!({ "entityType": "contact", "key": key, "label": "Tier", "fieldType": "text" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{field}");
    let fields = format!(
        "/api/v1/entities/contact/{}/fields",
        mine["id"].as_str().unwrap()
    );
    let (status, set) = s
        .call(
            &tech,
            "PATCH",
            &fields,
            Some(json!({ "values": { key.clone(): "gold" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let (status, _) = s
        .call(
            &reader,
            "PATCH",
            &fields,
            Some(json!({ "values": { key.clone(): "lead" } })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Off for this provider and its clients: the routes don't exist there.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    narrow_off(&mut tx, s.provider, "crm").await;
    tx.commit().await.unwrap();
    let (status, problem) = s.call(&s.owner, "GET", &acme_contacts, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        problem["type"],
        "https://usehuxley.io/problems/module-disabled"
    );
    assert_eq!(
        s.call(&s.owner, "GET", &fields, None).await.0,
        StatusCode::NOT_FOUND
    );
    let (status, _) = s
        .call(
            &s.owner,
            "GET",
            &format!("/api/v1/orgs/{}/company", s.acme),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_company_list_follows_permissions_and_the_module() {
    let Some(s) = setup().await else { return };
    let (_, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;
    s.contact(&tech, s.acme, json!({ "firstName": "Listed" }))
        .await;

    // A technician at Acme sees Acme only, with its counts.
    let (status, mine) = s.call(&tech, "GET", "/api/v1/companies", None).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let mine = mine.as_array().unwrap();
    assert_eq!(mine.len(), 1, "{mine:?}");
    assert_eq!(mine[0]["orgId"], json!(s.acme));
    assert_eq!(mine[0]["contacts"], 1);
    assert_eq!(mine[0]["relationship"], "client");

    // The owner finds it by name; providers only when asked.
    let (name,): (String,) = sqlx::query_as("SELECT name FROM organizations WHERE id = $1")
        .bind(s.acme)
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    let search = |extra: &str| {
        format!(
            "/api/v1/companies?search={}{extra}",
            name.replace(' ', "%20")
        )
    };
    let (_, found) = s.call(&s.owner, "GET", &search(""), None).await;
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    let (provider,): (String,) = sqlx::query_as("SELECT name FROM organizations WHERE id = $1")
        .bind(s.provider)
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    let providers = format!(
        "/api/v1/companies?providers=true&search={}",
        provider.replace(' ', "%20")
    );
    let (_, listed) = s.call(&s.owner, "GET", &providers, None).await;
    assert_eq!(listed[0]["kind"], "provider", "{listed}");

    // `kind` lists one kind: providers (with the root) or clients.
    let (status, only) = s
        .call(&s.owner, "GET", "/api/v1/companies?kind=provider", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{only}");
    let only = only.as_array().unwrap();
    assert!(only.iter().all(|c| c["kind"] == "provider"), "{only:?}");
    assert!(only.iter().any(|c| c["orgId"] == json!(s.provider)));
    assert!(
        only.iter().any(|c| c["parentId"].is_null()),
        "the root is listed"
    );
    let (_, clients) = s
        .call(
            &s.owner,
            "GET",
            &format!("{}&kind=client", search("")),
            None,
        )
        .await;
    assert_eq!(clients.as_array().unwrap().len(), 1, "{clients}");
    let (status, _) = s
        .call(&s.owner, "GET", "/api/v1/companies?kind=vendor", None)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // A technician at a client sees no providers.
    let (_, none) = s
        .call(&tech, "GET", "/api/v1/companies?kind=provider", None)
        .await;
    assert_eq!(none, json!([]));

    // Off for the provider: its clients leave the list.
    let mut tx = begin_scoped(&s.pools.app, &OrgScope::System).await.unwrap();
    narrow_off(&mut tx, s.provider, "crm").await;
    tx.commit().await.unwrap();
    let (_, gone) = s.call(&s.owner, "GET", &search(""), None).await;
    assert_eq!(gone, json!([]));
    let (_, tech_list) = s.call(&tech, "GET", "/api/v1/companies", None).await;
    assert_eq!(tech_list, json!([]));
}

#[tokio::test]
async fn an_organizations_users_are_its_role_assignments() {
    let Some(s) = setup().await else { return };
    let (tech_id, tech) = user(&s.pools, Some(("technician", s.provider))).await;
    let path = format!("/api/v1/orgs/{}/role-assignments", s.provider);
    let (status, listed) = s.call(&s.owner, "GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["userId"], json!(tech_id));
    assert_eq!(listed[0]["userName"], "Crm User");
    assert_eq!(listed[0]["userEmail"], json!(tech));
    assert_eq!(listed[0]["roleKey"], "technician");

    // Assignments above it aren't listed; nor is an org you can't see.
    let at_acme = format!("/api/v1/orgs/{}/role-assignments", s.acme);
    let (_, acme) = s.call(&s.owner, "GET", &at_acme, None).await;
    assert_eq!(acme, json!([]));
    let (_, other) = user(&s.pools, Some(("technician", s.globex))).await;
    let other = login(&s.app, &other).await;
    let (status, _) = s.call(&other, "GET", &at_acme, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn account_teams_put_people_on_clients_in_roles() {
    let Some(s) = setup().await else { return };
    let (tech_id, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;
    let (other_id, _) = user(&s.pools, Some(("technician", s.acme))).await;

    // The seeded roles, readable with crm:read; kept with crm:configure.
    let (status, roles) = s
        .call(&tech, "GET", "/api/v1/account-team-roles", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{roles}");
    let named = |name: &str| {
        roles
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {roles}"))["id"]
            .clone()
    };
    let manager = named("Account Manager");
    let primary = named("Primary Technician");
    named("Backup Technician");
    named("vCIO");
    let extra = new_team_role(&s, &tech).await;

    // One person in two roles, and a role with two people.
    let team = format!("/api/v1/orgs/{}/account-team", s.acme);
    let add = async |user: Uuid, role: &Value| {
        s.call(
            &tech,
            "POST",
            &team,
            Some(json!({ "userId": user, "roleId": role })),
        )
        .await
    };
    let (status, first) = add(tech_id, &manager).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    assert_eq!(first["roleName"], "Account Manager");
    assert_eq!(first["userName"], "Crm User");
    let (_, again) = add(tech_id, &manager).await;
    assert_eq!(again["id"], first["id"], "holding it already is fine");
    add(tech_id, &primary).await;
    add(other_id, &primary).await;
    let (status, listed) = s.call(&tech, "GET", &team, None).await;
    assert_eq!(status, StatusCode::OK);
    let roles_held: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["roleName"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles_held,
        [
            "Account Manager",
            "Primary Technician",
            "Primary Technician"
        ]
    );

    // Not a person, or not a client they can see.
    let (status, _) = add(Uuid::now_v7(), &manager).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = s
        .call(
            &tech,
            "POST",
            &format!("/api/v1/orgs/{}/account-team", s.globex),
            Some(json!({ "userId": tech_id, "roleId": manager })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Taken off one role; an archived role is no longer offered.
    let (status, _) = s
        .call(
            &tech,
            "DELETE",
            &format!("/api/v1/account-team/{}", first["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = s.call(&tech, "GET", &team, None).await;
    assert_eq!(listed.as_array().unwrap().len(), 2);
    let extra_path = format!(
        "/api/v1/account-team-roles/{}",
        extra["id"].as_str().unwrap()
    );
    let (status, _) = s.call(&s.owner, "DELETE", &extra_path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = add(tech_id, &extra["id"]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// A new account team role, made by the owner (`crm:configure`), not
/// `tech`; names are unique.
async fn new_team_role(s: &Setup, tech: &str) -> Value {
    let made = json!({ "name": unique("Escalations") });
    let (status, _) = s
        .call(
            tech,
            "POST",
            "/api/v1/account-team-roles",
            Some(made.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, extra) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/account-team-roles",
            Some(made.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{extra}");
    let (status, _) = s
        .call(&s.owner, "POST", "/api/v1/account-team-roles", Some(made))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "names are unique");
    extra
}

#[tokio::test]
async fn sites_have_locations_set_by_hand_or_from_the_address() {
    let Some(s) = setup().await else { return };
    let (_, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;

    // A location set by hand, kept when the address changes.
    let sites = format!("/api/v1/orgs/{}/sites", s.acme);
    let (status, site) = s
        .call(
            &tech,
            "POST",
            &sites,
            Some(json!({
                "name": unique("Mapped"), "city": "Leeds", "country": "GB",
                "locationSource": "manual", "latitude": 53.8, "longitude": -1.55
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{site}");
    assert_eq!(site["locationSource"], "manual");
    assert_eq!(site["latitude"], 53.8);
    assert_eq!(site["geocodeStatus"], Value::Null);
    let path = format!("/api/v1/sites/{}", site["id"].as_str().unwrap());
    let (status, moved) = s
        .call(
            &tech,
            "PUT",
            &path,
            Some(json!({ "name": site["name"], "city": "York", "version": site["version"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(moved["longitude"], -1.55);
    // Back to the address: the hand-set location goes.
    let (status, back) = s
        .call(
            &tech,
            "PUT",
            &path,
            Some(
                json!({ "name": site["name"], "city": "York", "locationSource": "address",
                         "version": moved["version"] }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert_eq!(back["latitude"], Value::Null);
    assert_eq!(back["locationSource"], "address");
    let (status, bad) = s
        .call(
            &tech,
            "PUT",
            &path,
            Some(
                json!({ "name": site["name"], "locationSource": "manual", "latitude": 95,
                         "longitude": 0, "version": back["version"] }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
}

#[tokio::test]
async fn maps_are_drawn_by_readers_and_set_up_with_crm_configure() {
    let Some(s) = setup().await else { return };
    let (_, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;

    // Anyone who sees companies can draw maps; only crm:configure sets them up.
    let (status, view) = s.call(&tech, "GET", "/api/v1/maps", None).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(view["tileUrl"].as_str().unwrap().contains("{z}"));
    assert!(view.get("geocoderUrl").is_none(), "{view}");
    let (status, _) = s.call(&tech, "GET", "/api/v1/maps/settings", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, settings) = s.call(&s.owner, "GET", "/api/v1/maps/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert!(settings["sites"]["manual"].as_i64().unwrap() >= 0);

    // Saved as they are (other tests share the database); a bad tile URL
    // isn't.
    let same = json!({
        "enabled": settings["enabled"], "tileUrl": settings["tileUrl"],
        "tileSubdomains": settings["tileSubdomains"], "attribution": settings["attribution"],
        "attributionUrl": settings["attributionUrl"],
        "geocodingEnabled": settings["geocodingEnabled"], "geocoderUrl": settings["geocoderUrl"],
        "directionsUrl": settings["directionsUrl"],
    });
    let (status, saved) = s
        .call(&s.owner, "PUT", "/api/v1/maps/settings", Some(same.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let mut bad = same.clone();
    bad["tileUrl"] = json!("https://tiles.example.com;script-src */{z}/{x}/{y}.png");
    let (status, problem) = s
        .call(&s.owner, "PUT", "/api/v1/maps/settings", Some(bad))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "/tileUrl");
    // A directions link needs {lat} and {lon} (sc-295).
    let mut bad = same.clone();
    bad["directionsUrl"] = json!("https://maps.example.com/?q={lat}");
    let (status, problem) = s
        .call(&s.owner, "PUT", "/api/v1/maps/settings", Some(bad))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "/directionsUrl");
    assert!(view.get("directionsUrl").is_some(), "{view}");
    let (status, _) = s
        .call(&tech, "PUT", "/api/v1/maps/settings", Some(same))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The tile origin is public, for the staff app's Content Security Policy.
    let res = s
        .app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/map-tiles")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let origin: Value = serde_json::from_slice(&bytes).unwrap();
    if settings["enabled"] == true {
        assert_eq!(origin["origin"], json!(settings["tileOrigin"]), "{origin}");
    }
}

/// sc-295: every client's located sites on one map, only where the caller
/// reads clients.
#[tokio::test]
async fn the_client_map_shows_located_sites_the_caller_can_read() {
    let Some(s) = setup().await else { return };
    let mut ids = Vec::new();
    for (org, name, at) in [
        (s.acme, "Acme HQ", Some((53.8, -1.55))),
        (s.acme, "Acme Depot", None),
        (s.globex, "Globex HQ", Some((51.5, -0.12))),
    ] {
        let mut body = json!({ "name": unique(name), "city": "Leeds" });
        if let Some((lat, lon)) = at {
            body["locationSource"] = json!("manual");
            body["latitude"] = json!(lat);
            body["longitude"] = json!(lon);
        }
        let (status, site) = s
            .call(
                &s.owner,
                "POST",
                &format!("/api/v1/orgs/{org}/sites"),
                Some(body),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{site}");
        ids.push(site["id"].clone());
    }
    let on_map = |found: &Value| -> Vec<Value> {
        found["sites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].clone())
            .collect()
    };
    let (status, all) = s
        .call(&s.owner, "GET", "/api/v1/companies/sites", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{all}");
    let seen = on_map(&all);
    assert!(seen.contains(&ids[0]) && seen.contains(&ids[2]), "{all}");
    // Without a location it isn't on the map, but it's counted.
    assert!(!seen.contains(&ids[1]), "{all}");
    assert!(all["unlocated"].as_i64().unwrap() >= 1, "{all}");
    let acme = all["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == ids[0])
        .unwrap();
    assert_eq!(acme["latitude"], 53.8);
    assert_eq!(acme["orgId"], json!(s.acme));
    assert_eq!(acme["directionsUrl"], Value::Null);

    // A client's own directions link comes with its sites (sc-308); it's
    // checked like the one in Settings → Maps.
    let company = format!("/api/v1/orgs/{}/company", s.acme);
    let (_, details) = s.call(&s.owner, "GET", &company, None).await;
    let link = "https://maps.apple.com/?daddr={lat},{lon}";
    let body = |url: &str| {
        json!({ "relationship": "client", "status": "active", "directionsUrl": url,
                "version": details["version"] })
    };
    let (status, problem) = s
        .call(
            &s.owner,
            "PUT",
            &company,
            Some(body("https://maps.example.com/?q={lat}")),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert_eq!(problem["errors"][0]["pointer"], "/directionsUrl");
    let (status, saved) = s.call(&s.owner, "PUT", &company, Some(body(link))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["directionsUrl"], link);
    let (_, all) = s
        .call(&s.owner, "GET", "/api/v1/companies/sites", None)
        .await;
    let link_of = |id: &Value| {
        all["sites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| &x["id"] == id)
            .unwrap()["directionsUrl"]
            .clone()
    };
    assert_eq!(link_of(&ids[0]), json!(link));
    assert_eq!(link_of(&ids[2]), Value::Null);

    // A technician at Acme sees only Acme's.
    let (_, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;
    let (status, mine) = s.call(&tech, "GET", "/api/v1/companies/sites", None).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let seen = on_map(&mine);
    assert!(seen.contains(&ids[0]), "{mine}");
    assert!(!seen.contains(&ids[2]), "{mine}");
}

/// sc-280: companies carry their open-ticket count, only for those who may
/// read tickets there.
#[tokio::test]
async fn open_ticket_counts_need_ticket_read() {
    let Some(s) = setup().await else { return };
    let (name,): (String,) = sqlx::query_as("SELECT name FROM organizations WHERE id = $1")
        .bind(s.acme)
        .fetch_one(&s.pools.owner)
        .await
        .unwrap();
    let url = format!("/api/v1/companies?search={}", name.replace(' ', "%20"));
    let (_, listed) = s.call(&s.owner, "GET", &url, None).await;
    assert_eq!(listed[0]["openTickets"], 0, "{listed}");
    for title in ["Printer", "VPN"] {
        let (status, t) = s
            .call(
                &s.owner,
                "POST",
                "/api/v1/tickets",
                Some(json!({ "orgId": s.acme, "title": title })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{t}");
    }
    let (_, listed) = s.call(&s.owner, "GET", &url, None).await;
    assert_eq!(listed[0]["openTickets"], 2, "{listed}");
    // A technician at Acme reads its tickets.
    let (_, tech) = user(&s.pools, Some(("technician", s.acme))).await;
    let tech = login(&s.app, &tech).await;
    let (_, mine) = s.call(&tech, "GET", "/api/v1/companies", None).await;
    assert_eq!(mine[0]["openTickets"], 2, "{mine}");

    // Someone who reads clients but not tickets gets no count at all.
    let (_, role) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/roles",
            Some(
                json!({ "name": unique("Client reader"), "permissions": ["crm:read", "org:read"] }),
            ),
        )
        .await;
    // (No built-in role: only the one below.)
    let (reader_id, reader) = user(&s.pools, Some(("none", s.provider))).await;
    let (status, _) = s
        .call(
            &s.owner,
            "POST",
            "/api/v1/role-assignments",
            Some(json!({ "userId": reader_id, "roleId": role["id"], "orgId": s.provider })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let reader = login(&s.app, &reader).await;
    let (status, seen) = s.call(&reader, "GET", &url, None).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(seen.as_array().unwrap().len(), 1, "{seen}");
    assert!(seen[0].get("openTickets").is_none(), "{seen}");
}
