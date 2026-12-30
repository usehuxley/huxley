//! `/api/v1/platform/backup` (ADR-145): settings are checked (public keys
//! only, a root storage integration, the schedule), Back Up Now queues one
//! at a time, and only `platform:backup:manage` sees any of it. Against a
//! PostgreSQL of its own (the settings are instance-wide).

#![allow(clippy::too_many_lines, clippy::needless_pass_by_value)]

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

const PASSWORD: &str = "backup api passphrase";

fn app(pools: &TestPools) -> axum::Router {
    app_with_owner(pools, None)
}

/// With the database owner's connection, as the API server has it.
fn app_with_owner(pools: &TestPools, owner: Option<sqlx::PgPool>) -> axum::Router {
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto.clone(),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState::new(pools.app.clone(), auth, crypto, config);
    router(match owner {
        Some(owner) => state.with_owner_db(owner),
        None => state,
    })
}

async fn sign_in(pools: &TestPools, app: &axum::Router, owner: bool) -> String {
    let ctx = RequestContext::system(Via::System);
    let email = format!("{}@example.com", unique("bak").replace(' ', "."));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let user = huxley_auth::create_user(&mut tx, &ctx, &email, "Bea Backup", PASSWORD)
        .await
        .unwrap();
    if owner {
        huxley_authz::grant_root_owner(&mut tx, &ctx, user.id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    huxley_testkit::sign_in(app, &email, PASSWORD).await
}

async fn call(
    app: &axum::Router,
    cookie: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "huxley")
        .header("cookie", cookie);
    let body = match body {
        Some(b) => {
            req = req.header("content-type", "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn settings(integration: &Value, connection: &Value, recipients: Value) -> Value {
    json!({
        "enabled": true,
        "destinations": [{ "integrationId": integration, "connectionId": connection,
                           "bucket": "", "prefix": "/backups/huxley" }],
        "recipients": recipients,
        "includeFiles": true, "fullEvery": 5, "schedule": "30  1 * * 0", "timezone": "Europe/Berlin",
        "keepCount": 7, "keepDays": 30
    })
}

async fn add_bucket(
    app: &axum::Router,
    owner: &str,
    root: uuid::Uuid,
    key: &str,
    title: &str,
) -> Value {
    let (status, created) = call(
        app,
        owner,
        "POST",
        "/api/v1/integrations/storage",
        Some(
            json!({ "orgId": root, "key": key, "provider": "s3", "title": title,
                     "url": "https://s3.eu-central-1.wasabisys.com", "region": "eu-central-1",
                     "bucket": format!("{key}-bucket"),
                     "credentials": { "type": "keys", "accessKeyId": "AKIA1",
                                      "secretAccessKey": "secret" } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created
}

#[tokio::test]
async fn owners_set_up_backups_and_back_up_now() {
    let Some(db) = isolated("backup_api").await else {
        return;
    };
    let pools = &db.pools;
    let root = ensure_root(pools).await;
    let app = app(pools);
    let owner = sign_in(pools, &app, true).await;

    // Off to start with, nowhere to go.
    let (status, state) = call(&app, &owner, "GET", "/api/v1/platform/backup", None).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["settings"]["enabled"], false);
    assert_eq!(state["settings"]["schedule"], "0 2 * * *");
    assert_eq!(state["settings"]["keepCount"], 14);
    assert_eq!(state["choices"], json!([]));
    assert_eq!(state["settings"]["destinations"], json!([]));
    assert_eq!(state["settings"]["fullEvery"], 7);
    let (status, _) = call(&app, &owner, "POST", "/api/v1/platform/backup/run", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, created) = call(
        &app,
        &owner,
        "POST",
        "/api/v1/integrations/storage",
        Some(
            json!({ "orgId": root, "key": "backup-bucket", "provider": "s3", "title": "Backups",
                     "url": "https://s3.eu-central-1.wasabisys.com", "region": "eu-central-1",
                     "bucket": "acme-backups",
                     "credentials": { "type": "keys", "accessKeyId": "AKIA1",
                                      "secretAccessKey": "secret" } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let integration = &created["integration"]["id"];
    let connection = &created["connection"]["id"];
    let (_, state) = call(&app, &owner, "GET", "/api/v1/platform/backup", None).await;
    assert_eq!(state["choices"][0]["name"], "Backups");
    assert_eq!(state["choices"][0]["provider"], "s3");
    assert_eq!(state["choices"][0]["defaultBucket"], "acme-backups");
    assert_eq!(state["choices"][0]["connections"][0]["id"], *connection);

    let pq = age::pq::Identity::generate();
    let public = pq.to_public().to_string();
    #[allow(deprecated)]
    let classic = age::x25519::Identity::generate().to_public().to_string();
    let secret = {
        use age::secrecy::ExposeSecret as _;
        pq.to_string().expose_secret().to_owned()
    };
    // Checked: private keys, mixed kinds, junk, the schedule, the zone.
    for (change, field) in [
        (json!({ "recipients": [secret] }), "/recipients"),
        (json!({ "recipients": [public, classic] }), "/recipients"),
        (json!({ "recipients": ["age1nope"] }), "/recipients"),
        (json!({ "recipients": [] }), "/recipients"),
        (json!({ "schedule": "every day" }), "/schedule"),
        (json!({ "timezone": "Mars/Olympus" }), "/timezone"),
        (json!({ "keepCount": 0 }), "/keepCount"),
        (json!({ "fullEvery": 0 }), "/fullEvery"),
        (
            json!({ "destinations": [{ "integrationId": connection, "connectionId": connection }] }),
            "/destinations/0/integrationId",
        ),
        (
            json!({ "destinations": [
                { "integrationId": integration, "connectionId": connection, "prefix": "a" },
                { "integrationId": integration, "connectionId": connection, "prefix": "a/" },
            ] }),
            "/destinations/1/prefix",
        ),
        (json!({ "destinations": [] }), "/destinations"),
    ] {
        let mut body = settings(integration, connection, json!([public]));
        for (k, v) in change.as_object().unwrap() {
            body[k] = v.clone();
        }
        let (status, problem) =
            call(&app, &owner, "PUT", "/api/v1/platform/backup", Some(body)).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{change}: {problem}"
        );
        assert_eq!(
            problem["errors"][0]["pointer"], field,
            "{change}: {problem}"
        );
    }

    let (status, state) = call(
        &app,
        &owner,
        "PUT",
        "/api/v1/platform/backup",
        Some(settings(
            integration,
            connection,
            json!([format!("  {public}  ")]),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{state}");
    let s = &state["settings"];
    assert_eq!(s["destinations"][0]["prefix"], "backups/huxley/");
    assert!(s["destinations"][0]["bucket"].is_null());
    assert!(s["destinations"][0]["id"].is_string());
    assert_eq!(s["fullEvery"], 5);
    assert_eq!(s["recipients"], json!([public]));
    assert_eq!(s["schedule"], "30 1 * * 0");
    assert!(state["nextRunAt"].is_string());

    // sc-328: a second destination; the first keeps its id.
    let first_id = s["destinations"][0]["id"].clone();
    let other = add_bucket(&app, &owner, root, "offsite", "Offsite").await;
    let mut body = settings(integration, connection, json!([public]));
    body["destinations"][0]["id"] = first_id.clone();
    body["destinations"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "integrationId": other["integration"]["id"],
                      "connectionId": other["connection"]["id"], "prefix": "huxley" }));
    let (status, state) = call(&app, &owner, "PUT", "/api/v1/platform/backup", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    let d = &state["settings"]["destinations"];
    assert_eq!(d.as_array().unwrap().len(), 2, "{state}");
    assert_eq!(d[0]["id"], first_id);
    assert_eq!(d[1]["prefix"], "huxley/");
    let mut six = settings(integration, connection, json!([public]));
    six["destinations"] = json!((0..6)
        .map(|i| json!({ "integrationId": integration, "connectionId": connection, "prefix": format!("p{i}") }))
        .collect::<Vec<_>>());
    let (status, problem) = call(&app, &owner, "PUT", "/api/v1/platform/backup", Some(six)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");

    // Back Up Now: one at a time.
    let (status, run) = call(&app, &owner, "POST", "/api/v1/platform/backup/run", None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{run}");
    assert_eq!(run["status"], "queued");
    assert_eq!(run["trigger"], "manual");
    let (status, _) = call(&app, &owner, "POST", "/api/v1/platform/backup/run", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, runs) = call(&app, &owner, "GET", "/api/v1/platform/backup/runs", None).await;
    assert_eq!(runs.as_array().unwrap().len(), 1);
    let (_, state) = call(&app, &owner, "GET", "/api/v1/platform/backup", None).await;
    assert_eq!(state["active"]["id"], run["id"]);

    // sc-328: test restores. Off, Test Restore Now says so; on, one at a time.
    assert_eq!(state["settings"]["testRestores"], false);
    assert_eq!(state["settings"]["testSchedule"], "0 4 * * 0");
    let (status, problem) = call(&app, &owner, "POST", "/api/v1/platform/backup/test", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    let mut on = settings(integration, connection, json!([public]));
    on["testRestores"] = json!(true);
    on["testSchedule"] = json!("bad");
    let (status, problem) = call(
        &app,
        &owner,
        "PUT",
        "/api/v1/platform/backup",
        Some(on.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
    assert!(problem.to_string().contains("/testSchedule"), "{problem}");
    on["testSchedule"] = json!("0  5 * * 6");
    // sc-428: without CREATEDB on the owner's login, turning them on and
    // Test Restore Now say so, and what to run.
    let login = format!("huxley_nocreatedb_{}", uuid::Uuid::now_v7().simple());
    let password = uuid::Uuid::now_v7().simple().to_string();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE ROLE {login} LOGIN NOCREATEDB PASSWORD '{password}'"
    )))
    .execute(&pools.owner)
    .await
    .unwrap();
    let limited = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pools
                .owner
                .connect_options()
                .as_ref()
                .clone()
                .username(&login)
                .password(&password),
        )
        .await
        .unwrap();
    let no_createdb = app_with_owner(pools, Some(limited.clone()));
    for (method, body) in [("PUT", Some(on.clone())), ("POST", None)] {
        let uri = if method == "PUT" {
            "/api/v1/platform/backup"
        } else {
            "/api/v1/platform/backup/test"
        };
        let (status, problem) = call(&no_createdb, &owner, method, uri, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
        let text = problem.to_string();
        assert!(text.contains("/testRestores"), "{problem}");
        assert!(
            text.contains(&format!("ALTER ROLE \\\"{login}\\\" CREATEDB")),
            "{problem}"
        );
    }
    limited.close().await;
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP ROLE {login}")))
        .execute(&pools.owner)
        .await
        .unwrap();
    // With it, they go on.
    let app = app_with_owner(pools, Some(pools.owner.clone()));
    on["includeKeys"] = json!(true);
    let (status, state) = call(&app, &owner, "PUT", "/api/v1/platform/backup", Some(on)).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["settings"]["testSchedule"], "0 5 * * 6");
    assert_eq!(state["settings"]["includeKeys"], true);
    assert!(state["testNextRunAt"].is_string(), "{state}");
    let (status, test) = call(&app, &owner, "POST", "/api/v1/platform/backup/test", None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{test}");
    assert_eq!(test["status"], "queued");
    let (status, _) = call(&app, &owner, "POST", "/api/v1/platform/backup/test", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, tests) = call(&app, &owner, "GET", "/api/v1/platform/backup/tests", None).await;
    assert_eq!(tests.as_array().unwrap().len(), 1, "{tests}");
    let (_, state) = call(&app, &owner, "GET", "/api/v1/platform/backup", None).await;
    assert_eq!(state["activeTest"]["id"], test["id"]);

    // Audited, with the public key and not a secret.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE action LIKE 'backup.%' ORDER BY seq",
    )
    .fetch_all(&pools.owner)
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "backup.settings_changed",
            "backup.settings_changed",
            "backup.requested",
            "backup.keys_inclusion_changed",
            "backup.settings_changed",
            "backup.test_requested"
        ]
    );

    // Nobody else sees any of it.
    let staff = sign_in(pools, &app, false).await;
    for (method, uri) in [
        ("GET", "/api/v1/platform/backup"),
        ("PUT", "/api/v1/platform/backup"),
        ("POST", "/api/v1/platform/backup/run"),
        ("GET", "/api/v1/platform/backup/runs"),
        ("POST", "/api/v1/platform/backup/test"),
        ("GET", "/api/v1/platform/backup/tests"),
    ] {
        let body = (method == "PUT").then(|| settings(integration, connection, json!([public])));
        let (status, _) = call(&app, &staff, method, uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
}
