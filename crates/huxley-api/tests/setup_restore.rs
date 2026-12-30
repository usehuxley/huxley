//! The setup wizard's Restore From Backup (sc-328): only the root owner,
//! with a passkey and their own password, while setup isn't complete; and
//! with a real bucket (`HUXLEY_TEST_S3`), a new instance becomes the one in
//! a backup, its encryption keys adopted under the new instance's KEK.

#![allow(clippy::too_many_lines)]

use axum::body::Body;
use bytes::Bytes;
use http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use huxley_api::{ApiConfig, AppState, router};
use huxley_auth::AuthService;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::backup;
use serde_json::{Value, json};
use tower::ServiceExt as _;

const GIVEN: &str = "the generated passphrase";
const CHOSEN: &str = "a passphrase of my own";

async fn call(
    app: &axum::Router,
    cookie: Option<&str>,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "huxley")
        .header("content-type", "application/json");
    if let Some(cookie) = cookie {
        req = req.header("cookie", cookie);
    }
    let req = req
        .body(if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        })
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn app(pools: &TestPools, crypto: &Crypto, owner_db: bool) -> axum::Router {
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto.clone(),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let state = AppState::new(pools.app.clone(), auth, crypto.clone(), config);
    router(if owner_db {
        state.with_owner_db(pools.owner.clone())
    } else {
        state
    })
}

/// A user (a root owner, or not) with `password`.
async fn user(pools: &TestPools, owner: bool, password: &str) -> String {
    let ctx = RequestContext::system(Via::System);
    let email = format!("{}@example.com", unique("restore").replace(' ', "."));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let user = huxley_auth::create_user(&mut tx, &ctx, &email, "Someone", password)
        .await
        .unwrap();
    if owner {
        huxley_authz::grant_root_owner(&mut tx, &ctx, user.id)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    email
}

fn request(url: &str, key: &str) -> Value {
    json!({ "url": url, "privateKey": key })
}

#[tokio::test]
async fn only_the_root_owner_restores_during_setup() {
    let Some(db) = isolated("setup_restore_guard").await else {
        return;
    };
    let pools = &db.pools;
    ensure_root(pools).await;
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let app = app(pools, &crypto, true);
    let owner_email = user(pools, true, GIVEN).await;
    let member_email = user(pools, false, GIVEN).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, GIVEN).await;
    let member = huxley_testkit::sign_in(&app, &member_email, GIVEN).await;
    let key = age::pq::Identity::generate();
    let good_key = {
        use age::secrecy::ExposeSecret as _;
        key.to_string().expose_secret().to_owned()
    };
    let body = request(
        "s3://backups/huxley-backup-20261224T020000Z.tar.gz.age",
        &good_key,
    );

    // Nobody signed in, and someone who isn't an owner: no.
    let (code, _) = call(&app, None, "POST", "/api/v1/setup/restore", body.clone()).await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
    let (code, _) = call(
        &app,
        Some(&member),
        "POST",
        "/api/v1/setup/restore",
        body.clone(),
    )
    .await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    let (code, _) = call(
        &app,
        Some(&member),
        "GET",
        "/api/v1/setup/restore",
        Value::Null,
    )
    .await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    // The owner, before replacing the password they were given: not yet.
    let (code, problem) = call(
        &app,
        Some(&owner),
        "POST",
        "/api/v1/setup/restore",
        body.clone(),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT, "{problem}");

    let (code, problem) = call(
        &app,
        Some(&owner),
        "POST",
        "/api/v1/setup/account",
        json!({ "displayName": "Dana Owner", "currentPassword": GIVEN, "newPassword": CHOSEN }),
    )
    .await;
    assert_eq!(code, StatusCode::NO_CONTENT, "{problem}");

    // What it's given is checked first.
    for (url, key, field) in [
        ("https://example.com/backup.age", good_key.as_str(), "/url"),
        ("/etc/passwd", good_key.as_str(), "/url"),
        ("s3://backups/folder/", good_key.as_str(), "/url"),
        (
            "s3://backups/huxley-backup-20261224T020000Z.tar.gz.age",
            "AGE-SECRET-KEY-NOT-A-KEY",
            "/privateKey",
        ),
        (
            "s3://backups/huxley-backup-20261224T020000Z.tar.gz.age",
            "",
            "/privateKey",
        ),
    ] {
        let (code, problem) = call(
            &app,
            Some(&owner),
            "POST",
            "/api/v1/setup/restore",
            request(url, key),
        )
        .await;
        assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY, "{url}: {problem}");
        assert!(problem.to_string().contains(field), "{url}: {problem}");
    }
    // Without the owner's database connection, it says to use the CLI.
    let without = self::app(pools, &crypto, false);
    let (code, problem) = call(
        &without,
        Some(&owner),
        "POST",
        "/api/v1/setup/restore",
        body.clone(),
    )
    .await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE, "{problem}");
    // A login without CREATEDB can't make the scratch database the backup
    // is checked in: it says so before anything starts (sc-428).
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
    let auth = AuthService::new(
        pools.app.clone(),
        huxley_testkit::auth_config(),
        crypto.clone(),
    );
    let config = ApiConfig {
        login_attempts_per_minute: 1000,
        ..ApiConfig::default()
    };
    let no_createdb = router(
        AppState::new(pools.app.clone(), auth, crypto.clone(), config)
            .with_owner_db(limited.clone()),
    );
    let (code, problem) = call(
        &no_createdb,
        Some(&owner),
        "POST",
        "/api/v1/setup/restore",
        body.clone(),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT, "{problem}");
    assert!(
        problem["detail"]
            .as_str()
            .is_some_and(|d| d.contains("needs the CREATEDB privilege")),
        "{problem}"
    );
    limited.close().await;
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP ROLE {login}")))
        .execute(&pools.owner)
        .await
        .unwrap();
    // Anyone can see whether one is running, and nothing more.
    let (code, state) = call(
        &app,
        None,
        "GET",
        "/api/v1/setup/restore/state",
        Value::Null,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert!(state["status"].is_string(), "{state}");
    assert_eq!(state["lines"], json!([]));

    // Once setup is complete, never.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_orgs::setup::complete(&mut tx, &RequestContext::system(Via::System), None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (code, problem) = call(&app, Some(&owner), "POST", "/api/v1/setup/restore", body).await;
    assert_eq!(code, StatusCode::CONFLICT, "{problem}");
    let (code, _) = call(
        &app,
        Some(&owner),
        "GET",
        "/api/v1/setup/restore",
        Value::Null,
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
}

/// With `HUXLEY_TEST_S3` (`RustFS` or `MinIO`, a bucket `backups`): a
/// backup of one instance, with its encryption keys, restored by a new
/// instance's wizard; the new instance has another KEK.
#[tokio::test]
async fn the_wizard_makes_a_new_instance_the_backups() {
    let Ok(endpoint) = std::env::var("HUXLEY_TEST_S3") else {
        return;
    };
    let access = std::env::var("HUXLEY_TEST_S3_KEY").unwrap_or_else(|_| "rustfsadmin".into());
    let secret = std::env::var("HUXLEY_TEST_S3_SECRET").unwrap_or_else(|_| "rustfsadmin".into());
    let Some(source) = isolated("setup_restore_src").await else {
        return;
    };
    // The old instance: its owner, setup done, a secret under its KEK.
    let root = ensure_root(&source.pools).await;
    let restored_email = user(&source.pools, true, CHOSEN).await;
    let mut tx = begin_scoped(&source.pools.app, &OrgScope::System)
        .await
        .unwrap();
    huxley_orgs::setup::complete(&mut tx, &RequestContext::system(Via::System), None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let old = Crypto::new(source.pools.app.clone(), huxley_crypto::testing::key_ring());
    let binding = || huxley_crypto::Binding {
        purpose: "setup_restore_test",
        record: root,
    };
    let sealed_secret = old.encrypt(root, binding(), b"hunter2").await.unwrap();
    let key = age::pq::Identity::generate();
    let recipient = key.to_public().to_string();
    let name = backup::incremental::file_name(
        time::OffsetDateTime::now_utc(),
        backup::incremental::Kind::Full,
    );
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Bytes, String>>(8);
    let collect = tokio::spawn(async move {
        let mut out = Vec::new();
        while let Some(chunk) = rx.recv().await {
            out.extend_from_slice(&chunk.unwrap());
        }
        out
    });
    backup::write_archive(
        &source.pools.owner,
        None,
        &name,
        vec![recipient.clone()],
        Some(backup::SealKeys {
            crypto: &old,
            recipients: std::slice::from_ref(&recipient),
        }),
        tx,
    )
    .await
    .unwrap();
    let bytes = collect.await.unwrap();
    let folder = format!("setup-{}", uuid::Uuid::now_v7().simple());
    let options = [
        ("aws_access_key_id", access.as_str()),
        ("aws_secret_access_key", secret.as_str()),
        ("aws_endpoint", endpoint.as_str()),
        ("aws_region", "us-east-1"),
        ("aws_allow_http", "true"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), secrecy::SecretString::from(v.to_owned())))
    .collect();
    let bucket = huxley_storage::Storage::from_config(&huxley_storage::StorageConfig {
        url: "s3://backups/".into(),
        options,
        ..huxley_storage::StorageConfig::default()
    })
    .unwrap();
    bucket
        .put(&format!("{folder}/{name}"), Bytes::from(bytes))
        .await
        .unwrap();

    // The new instance, with a KEK of its own, its first owner signed in.
    let Some(target) = isolated("setup_restore_dst").await else {
        return;
    };
    let pools = &target.pools;
    ensure_root(pools).await;
    let new = Crypto::new(pools.app.clone(), huxley_crypto::KeyRing::ephemeral());
    let app = app(pools, &new, true);
    let owner_email = user(pools, true, GIVEN).await;
    let owner = huxley_testkit::sign_in(&app, &owner_email, GIVEN).await;
    let (code, _) = call(
        &app,
        Some(&owner),
        "POST",
        "/api/v1/setup/account",
        json!({ "displayName": "New Owner", "currentPassword": GIVEN, "newPassword": CHOSEN }),
    )
    .await;
    assert_eq!(code, StatusCode::NO_CONTENT);
    let private = {
        use age::secrecy::ExposeSecret as _;
        key.to_string().expose_secret().to_owned()
    };
    // What every server process does (sc-428): hear that the database was
    // replaced, and stop to be started again.
    let stop = tokio_util::sync::CancellationToken::new();
    let watching = tokio::spawn({
        let (pool, stop) = (pools.owner.clone(), stop.clone());
        async move { backup::replace::watch_for_replacement(&pool, &stop).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let (code, started) = call(
        &app,
        Some(&owner),
        "POST",
        "/api/v1/setup/restore",
        json!({
            "url": format!("s3://backups/{folder}/{name}"),
            "accessKeyId": access,
            "secretAccessKey": secret,
            "region": "us-east-1",
            "endpoint": endpoint,
            "privateKey": private,
        }),
    )
    .await;
    assert_eq!(code, StatusCode::ACCEPTED, "{started}");
    assert_eq!(started["status"], "running");
    let mut status = String::new();
    for _ in 0..240 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let (_, state) = call(
            &app,
            None,
            "GET",
            "/api/v1/setup/restore/state",
            Value::Null,
        )
        .await;
        status = state["status"].as_str().unwrap_or_default().to_owned();
        if status != "running" {
            break;
        }
    }
    if status != "succeeded" {
        let (_, progress) = call(
            &app,
            Some(&owner),
            "GET",
            "/api/v1/setup/restore",
            Value::Null,
        )
        .await;
        panic!("{status}: {progress}");
    }

    // It's the old instance now: its owner, setup done, the secret readable
    // under the new KEK; the session that started it is gone.
    let (code, _) = call(&app, Some(&owner), "GET", "/api/v1/auth/me", Value::Null).await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
    let emails: Vec<String> = sqlx::query_scalar("SELECT email FROM users")
        .fetch_all(&pools.owner)
        .await
        .unwrap();
    assert!(emails.contains(&restored_email), "{emails:?}");
    assert!(!emails.contains(&owner_email), "{emails:?}");
    let done: bool = sqlx::query_scalar("SELECT completed_at IS NOT NULL FROM instance_setup")
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert!(done);
    let read = new.decrypt(binding(), &sealed_secret).await.unwrap();
    assert_eq!(&read[..], b"hunter2");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'setup.restored_from_backup'",
    )
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(audited, 1);
    let scratch: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_database WHERE datname LIKE 'huxley\\_restore\\_test\\_%'",
    )
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    assert_eq!(scratch, 0);
    let latest: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&pools.owner)
        .await
        .unwrap();
    assert_eq!(
        latest,
        huxley_db::MIGRATOR.migrations.last().unwrap().version
    );
    // Every process is told to restart, and this one heard it.
    let heard = tokio::time::timeout(std::time::Duration::from_secs(30), watching)
        .await
        .expect("told to restart")
        .unwrap();
    assert!(heard);
    let (_, progress) = call(
        &app,
        None,
        "GET",
        "/api/v1/setup/restore/state",
        Value::Null,
    )
    .await;
    assert_eq!(progress["status"], "succeeded");
    // Setup is complete there: the wizard can't run it again. (In a
    // restarted server: these connections cached statements for the
    // tables that were dropped.)
    let fresh = TestPools {
        owner: sqlx::PgPool::connect_with(pools.owner.connect_options().as_ref().clone())
            .await
            .unwrap(),
        app: sqlx::PgPool::connect_with(pools.app.connect_options().as_ref().clone())
            .await
            .unwrap(),
    };
    let new = Crypto::new(fresh.app.clone(), huxley_crypto::KeyRing::ephemeral());
    let app = self::app(&fresh, &new, true);
    let restored = huxley_testkit::sign_in(&app, &restored_email, CHOSEN).await;
    let (code, _) = call(
        &app,
        Some(&restored),
        "POST",
        "/api/v1/setup/restore",
        request(&format!("s3://backups/{folder}/{name}"), &private),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
}
