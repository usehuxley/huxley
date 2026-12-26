//! System backups (ADR-145): a filled database and its files make an
//! encrypted archive that restores into an empty database exactly, table
//! for table; a cut-off archive or the wrong key restores nothing.

#![allow(clippy::too_many_lines, clippy::cast_possible_truncation)]

use std::io::Cursor;

use bytes::Bytes;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::backup::{self, RestoreOptions};
use huxley_storage::Storage;
use serde_json::json;
use sqlx::{Connection as _, PgPool};
use tokio::sync::mpsc;
use uuid::Uuid;

/// Some of everything the export has to handle: a dataset table and its
/// rows, a run (a partitioned table), an audit record (the hash chain's
/// triggers), a ticket (sequences, foreign keys).
async fn fill(pools: &TestPools) -> Uuid {
    let root = ensure_root(pools).await;
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let dataset = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO datasets (id, org_id, key, name, columns) VALUES ($1, $2, 'devices', 'Devices', $3)",
    )
    .bind(dataset)
    .bind(root)
    .bind(json!([{ "name": "host", "type": "text" }, { "name": "seen", "type": "number" }]))
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("SELECT huxley_dataset_apply($1)")
        .bind(dataset)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let table: String = sqlx::query_scalar(
        "SELECT format('%I.%I', schemaname, tablename) FROM pg_tables WHERE schemaname = 'datasets' LIMIT 1",
    )
    .fetch_one(&pools.owner)
    .await
    .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {table} (_org_id, host, seen) VALUES ($1, 'alpha', 1), ($1, 'beta, \"quoted\"\\ttab', 2.5), ($1, NULL, NULL)"
    )))
    .bind(root)
    .execute(&pools.owner)
    .await
    .unwrap();
    // This month's run partition, as the scheduler makes them.
    sqlx::query("SELECT huxley_ensure_run_partitions(2)")
        .execute(&pools.owner)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO runs (id, org_id, document, status, trigger_type) \
         VALUES (gen_random_uuid(), $1, '{\"a\": [1, 2]}', 'succeeded', 'manual'), \
                ((left(huxley_uuid7_floor(now())::text, 14) || substr(gen_random_uuid()::text, 15))::uuid, \
                 $1, '{}', 'failed', 'manual')",
    )
    .bind(root)
    .execute(&pools.owner)
    .await
    .unwrap();
    let mut conn = pools.app.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    sqlx::query("SELECT set_config('huxley.org_scope', '*', true)")
        .execute(&mut *tx)
        .await
        .unwrap();
    huxley_db::audit::record(
        &mut tx,
        &huxley_core::RequestContext::system(huxley_core::Via::System),
        huxley_db::audit::AuditRecord::new("backup.test").org(root),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    root
}

/// Every table's rows, as one checksum each.
async fn checksums(pool: &PgPool) -> Vec<(String, Option<String>)> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT format('%I.%I', n.nspname, c.relname) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
          WHERE n.nspname IN ('public', 'datasets') AND c.relkind IN ('r', 'p') AND NOT c.relispartition \
            AND c.relname <> '_sqlx_migrations' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut out = Vec::new();
    for t in tables {
        let sum: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT md5(string_agg(x::text, '|' ORDER BY x::text)) FROM {t} x"
        )))
        .fetch_one(pool)
        .await
        .unwrap();
        out.push((t, sum));
    }
    out
}

async fn archive(pools: &TestPools, storage: Option<&Storage>, recipient: String) -> Vec<u8> {
    let (tx, mut rx) = mpsc::channel::<Result<Bytes, String>>(8);
    let collect = tokio::spawn(async move {
        let mut out = Vec::new();
        while let Some(chunk) = rx.recv().await {
            out.extend_from_slice(&chunk.expect("no archive error"));
        }
        out
    });
    let (manifest, summary, size) =
        backup::write_archive(&pools.owner, storage, vec![recipient], tx)
            .await
            .unwrap();
    let bytes = collect.await.unwrap();
    assert_eq!(size as usize, bytes.len());
    assert!(summary.tables > 100, "{} tables", summary.tables);
    assert_eq!(
        manifest.migrations.len(),
        huxley_db::MIGRATOR.migrations.len()
    );
    assert!(manifest.tables.iter().any(|t| t.schema == "datasets"));
    assert!(!manifest.tables.iter().any(|t| t.name == "_sqlx_migrations"));
    bytes
}

/// An empty database next to the test database (not migrated: the
/// restore migrates it), as its owner.
struct Empty {
    admin: String,
    name: String,
    pool: PgPool,
}

async fn empty() -> Empty {
    let admin = std::env::var("HUXLEY_TEST_DATABASE_URL").unwrap();
    let name = format!("huxley_restore_{}", Uuid::now_v7().simple());
    let mut conn = sqlx::PgConnection::connect(&admin).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&mut conn)
        .await
        .unwrap();
    let (base, _) = admin.rsplit_once('/').unwrap();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&format!("{base}/{name}"))
        .await
        .unwrap();
    Empty { admin, name, pool }
}

impl Empty {
    async fn drop_it(self) {
        self.pool.close().await;
        let mut conn = sqlx::PgConnection::connect(&self.admin).await.unwrap();
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        )))
        .execute(&mut conn)
        .await;
    }
}

fn identities(key: &age::pq::Identity) -> Vec<Box<dyn age::Identity + Send + Sync>> {
    vec![Box::new(key.clone())]
}

#[tokio::test]
async fn a_backup_restores_into_an_empty_database_exactly() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let Some(source) = isolated("backup_src").await else {
        return;
    };
    fill(&source.pools).await;
    let files = Storage::memory();
    files
        .put("attachments/a/one.txt", Bytes::from_static(b"one"))
        .await
        .unwrap();
    files
        .put("receipts/b/two.bin", Bytes::from(vec![7u8; 300_000]))
        .await
        .unwrap();
    let key = age::pq::Identity::generate();
    let bytes = archive(&source.pools, Some(&files), key.to_public().to_string()).await;
    // It's encrypted: nothing of the rows or files shows.
    assert!(bytes.starts_with(b"age-encryption.org/v1"));
    assert!(!bytes.windows(5).any(|w| w == b"alpha"));

    let target = empty().await;
    let restored_files = Storage::memory();
    let restored = backup::restore(
        &target.pool,
        Some(&restored_files),
        Box::new(Cursor::new(bytes.clone())),
        identities(&key),
        RestoreOptions::default(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(restored.summary.files, 2);
    assert_eq!(
        checksums(&source.pools.owner).await,
        checksums(&target.pool).await
    );
    assert_eq!(
        restored_files.get("attachments/a/one.txt").await.unwrap(),
        Bytes::from_static(b"one")
    );
    assert_eq!(
        restored_files
            .get("receipts/b/two.bin")
            .await
            .unwrap()
            .len(),
        300_000
    );
    // Into a database with Huxley's tables only with --replace.
    let again = backup::restore(
        &target.pool,
        None,
        Box::new(Cursor::new(bytes.clone())),
        identities(&key),
        RestoreOptions::default(),
        &|_| {},
    )
    .await;
    assert!(again.unwrap_err().contains("--replace"));
    backup::restore(
        &target.pool,
        None,
        Box::new(Cursor::new(bytes.clone())),
        identities(&key),
        RestoreOptions {
            replace: true,
            files: false,
        },
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        checksums(&source.pools.owner).await,
        checksums(&target.pool).await
    );

    // A cut-off archive changes nothing.
    let before = checksums(&target.pool).await;
    let cut = bytes[..bytes.len() - bytes.len() / 10].to_vec();
    let failed = backup::restore(
        &target.pool,
        None,
        Box::new(Cursor::new(cut)),
        identities(&key),
        RestoreOptions {
            replace: true,
            files: false,
        },
        &|_| {},
    )
    .await;
    assert!(failed.is_err());
    assert_eq!(before, checksums(&target.pool).await);

    // And the wrong key reads nothing.
    let other = age::pq::Identity::generate();
    let wrong = backup::restore(
        &target.pool,
        None,
        Box::new(Cursor::new(bytes)),
        identities(&other),
        RestoreOptions {
            replace: true,
            files: false,
        },
        &|_| {},
    )
    .await;
    assert!(wrong.is_err());
    target.drop_it().await;
}

/// Adds a storage integration with one connection at the root.
async fn add_storage(
    pools: &TestPools,
    crypto: &huxley_crypto::Crypto,
    root: Uuid,
    document: serde_json::Value,
    scheme: &str,
    settings: serde_json::Value,
    secrets: &[(&str, &str)],
) -> (Uuid, Uuid) {
    use huxley_integrations::connections::{self, ConnectionInput};
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let integration = huxley_integrations::store::create(
        &mut tx,
        &ctx,
        root,
        Some("backups"),
        &document.to_string(),
    )
    .await
    .unwrap();
    let input = ConnectionInput {
        name: "Main".into(),
        key: Some("backups-main".into()),
        auth_scheme: Some(scheme.into()),
        settings: settings.as_object().cloned().unwrap_or_default(),
        secrets: secrets
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        ..ConnectionInput::default()
    };
    let connection =
        connections::create(&mut tx, crypto, &ctx, root, integration.summary.id, &input)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    (integration.summary.id, connection.id)
}

/// Backs up to a real bucket, twice, pruning to one: S3 with
/// `HUXLEY_TEST_S3` (such as `RustFS` or `MinIO` at `http://127.0.0.1:19000`,
/// keys `HUXLEY_TEST_S3_KEY`/`_SECRET`, a bucket `backups` that must exist)
/// or Azurite with `HUXLEY_TEST_AZURITE` (`http://127.0.0.1:10000/devstoreaccount1`,
/// a container `backups`). The second backup's key is printed: restore it
/// with `huxley backup restore` to check the CLI's side.
#[tokio::test]
async fn backs_up_to_a_real_bucket() {
    let s3 = std::env::var("HUXLEY_TEST_S3").ok();
    let azurite = std::env::var("HUXLEY_TEST_AZURITE").ok();
    if s3.is_none() && azurite.is_none() {
        return;
    }
    let Some(db) = isolated("backup_live").await else {
        return;
    };
    let pools = &db.pools;
    let root = fill(pools).await;
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let files = Storage::memory();
    // Bigger than a part (32 MiB) even gzipped, so the upload has parts.
    let mut big = vec![0u8; 40 * 1024 * 1024];
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    for b in &mut big {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    files
        .put("attachments/big.bin", Bytes::from(big))
        .await
        .unwrap();
    let (integration, connection) = if let Some(base) = &s3 {
        let key = std::env::var("HUXLEY_TEST_S3_KEY").unwrap_or_else(|_| "rustfsadmin".into());
        let secret =
            std::env::var("HUXLEY_TEST_S3_SECRET").unwrap_or_else(|_| "rustfsadmin".into());
        add_storage(
            pools,
            &crypto,
            root,
            json!({ "storage": { "provider": "s3", "url": base, "bucket": "backups" } }),
            "keys",
            json!({ "username": key }),
            &[("password", &secret)],
        )
        .await
    } else {
        add_storage(
            pools,
            &crypto,
            root,
            json!({ "storage": { "provider": "azure_blob", "url": azurite.as_deref().unwrap(),
                                 "account": "devstoreaccount1", "bucket": "backups" } }),
            "shared_key",
            json!({}),
            &[(
                "key",
                "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
            )],
        )
        .await
    };
    let engine = huxley_engine::Engine::with_config(
        pools.app.clone(),
        crypto,
        &huxley_engine::EngineConfig {
            egress: huxley_engine::EgressConfig {
                allow_private: true,
                ..huxley_engine::EgressConfig::default()
            },
            ..huxley_engine::EngineConfig::default()
        },
    )
    .with_storage(files.clone());
    let key = age::pq::Identity::generate();
    // HUXLEY_TEST_BACKUP_KEY: where to leave the private key, to restore
    // the backup with the CLI afterwards.
    if let Ok(path) = std::env::var("HUXLEY_TEST_BACKUP_KEY") {
        use age::secrecy::ExposeSecret as _;
        std::fs::write(path, format!("{}\n", key.to_string().expose_secret())).unwrap();
    }
    let prefix = format!("live-{}/", Uuid::now_v7().simple());
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    backup::set(
        &mut tx,
        &ctx,
        &backup::Settings {
            enabled: false,
            integration_id: Some(integration),
            connection_id: Some(connection),
            bucket: None,
            prefix: prefix.clone(),
            recipients: vec![key.to_public().to_string()],
            include_files: true,
            schedule: "0 2 * * *".into(),
            timezone: "UTC".into(),
            keep_count: 1,
            keep_days: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let first = backup::back_up_now(&engine, &pools.owner, &files)
        .await
        .unwrap();
    assert_eq!(first.status, "succeeded", "{first:?}");
    assert!(first.size_bytes.unwrap() > 40 * 1024 * 1024);
    assert_eq!(first.files, Some(1));
    // Names are by the second.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let second = backup::back_up_now(&engine, &pools.owner, &files)
        .await
        .unwrap();
    assert_eq!(second.status, "succeeded", "{second:?}");
    assert_eq!(second.pruned, Some(1), "{second:?}");

    let url = if s3.is_some() { "s3" } else { "az" };
    println!(
        "backup: {url}://backups/{}",
        second.object_key.clone().unwrap()
    );
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let runs = backup::runs(&mut tx, 10).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(runs.len(), 2);
}
