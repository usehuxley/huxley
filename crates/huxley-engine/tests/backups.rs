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

/// One restore at a time: each locks every table in one transaction, and
/// two at once run out of PostgreSQL's shared lock table.
static RESTORES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    let name = backup::incremental::file_name(
        time::OffsetDateTime::now_utc(),
        backup::incremental::Kind::Full,
    );
    let plan = storage.map(|storage| backup::FilePlan {
        storage,
        previous: None,
    });
    archive_with(pools, plan, &name, recipient).await.0
}

/// An archive named `name`, with the files `plan` says, and its index.
async fn archive_with(
    pools: &TestPools,
    plan: Option<backup::FilePlan<'_>>,
    name: &str,
    recipient: String,
) -> (Vec<u8>, Option<Vec<backup::incremental::Indexed>>) {
    let (tx, mut rx) = mpsc::channel::<Result<Bytes, String>>(8);
    let collect = tokio::spawn(async move {
        let mut out = Vec::new();
        while let Some(chunk) = rx.recv().await {
            out.extend_from_slice(&chunk.expect("no archive error"));
        }
        out
    });
    let written = backup::write_archive(&pools.owner, plan, name, vec![recipient], None, tx)
        .await
        .unwrap();
    let bytes = collect.await.unwrap();
    let manifest = &written.manifest;
    assert_eq!(written.size as usize, bytes.len());
    assert!(
        written.summary.tables > 100,
        "{} tables",
        written.summary.tables
    );
    assert_eq!(
        manifest.migrations.len(),
        huxley_db::MIGRATOR.migrations.len()
    );
    assert_eq!(manifest.name, name);
    assert!(manifest.tables.iter().any(|t| t.schema == "datasets"));
    assert!(!manifest.tables.iter().any(|t| t.name == "_sqlx_migrations"));
    (bytes, written.index)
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

fn identities(key: &age::pq::Identity) -> backup::Identities {
    std::sync::Arc::new(vec![Box::new(key.clone())])
}

#[tokio::test]
async fn a_backup_restores_into_an_empty_database_exactly() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let _one = RESTORES.lock().await;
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
        None,
        None,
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
        None,
        None,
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
        None,
        None,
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
        None,
        None,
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
        None,
        None,
        &|_| {},
    )
    .await;
    assert!(wrong.is_err());
    target.drop_it().await;
}

/// What a file storage holds, by key.
async fn contents(storage: &Storage) -> Vec<(String, Bytes)> {
    let mut out = Vec::new();
    for f in storage.list_files().await.unwrap() {
        let bytes = storage.get(&f.key).await.unwrap();
        out.push((f.key, bytes));
    }
    out
}

/// sc-328: a full backup, then two incremental ones that hold only what
/// changed; restoring the newest reads the rest from the two before it
/// and rebuilds the whole file store (deleted files stay deleted).
#[tokio::test]
async fn an_incremental_chain_restores_every_file() {
    use backup::incremental::{Indexed, Kind, file_name};
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let _one = RESTORES.lock().await;
    let Some(source) = isolated("backup_chain").await else {
        return;
    };
    fill(&source.pools).await;
    let files = Storage::memory();
    for (key, body) in [
        ("a.txt", "gone later"),
        ("b.txt", "first b"),
        ("d.txt", "same d"),
    ] {
        files.put(key, Bytes::from(body)).await.unwrap();
    }
    let key = age::pq::Identity::generate();
    let public = key.to_public().to_string();
    let t0 = time::OffsetDateTime::now_utc();
    let names = [
        file_name(t0, Kind::Full),
        file_name(t0 + time::Duration::days(1), Kind::Incremental),
        file_name(t0 + time::Duration::days(2), Kind::Incremental),
    ];
    let previous = |index: &[Indexed]| -> backup::incremental::Previous {
        index.iter().map(|f| (f.key.clone(), f.clone())).collect()
    };
    let plan = |previous| backup::FilePlan {
        storage: &files,
        previous,
    };
    let (full, index) =
        archive_with(&source.pools, Some(plan(None)), &names[0], public.clone()).await;
    let index = index.unwrap();
    assert_eq!(index.len(), 3);
    assert!(index.iter().all(|f| f.held_in == names[0]));

    // b changes, c is new, a goes; d stays.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    files.put("b.txt", Bytes::from("second b")).await.unwrap();
    files.put("c.txt", Bytes::from("new c")).await.unwrap();
    files.delete("a.txt").await.unwrap();
    let before = previous(&index);
    let (first, index) = archive_with(
        &source.pools,
        Some(plan(Some(&before))),
        &names[1],
        public.clone(),
    )
    .await;
    let index = index.unwrap();
    let held: Vec<(&str, &str)> = index
        .iter()
        .map(|f| (f.key.as_str(), f.held_in.as_str()))
        .collect();
    assert_eq!(
        held,
        [
            ("b.txt", names[1].as_str()),
            ("c.txt", names[1].as_str()),
            ("d.txt", names[0].as_str())
        ]
    );
    // Only the changed files are in it.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    files
        .put("e.txt", Bytes::from(vec![9u8; 200_000]))
        .await
        .unwrap();
    let before = previous(&index);
    let (second, index) =
        archive_with(&source.pools, Some(plan(Some(&before))), &names[2], public).await;
    assert_eq!(
        index
            .unwrap()
            .iter()
            .filter(|f| f.held_in == names[2])
            .count(),
        1
    );

    let earlier_files: std::collections::HashMap<String, Vec<u8>> = [
        (names[0].clone(), full.clone()),
        (names[1].clone(), first.clone()),
    ]
    .into_iter()
    .collect();
    let opened = std::sync::Mutex::new(Vec::new());
    let earlier = |name: String| -> backup::Opening<'static> {
        opened.lock().unwrap().push(name.clone());
        let found = earlier_files.get(&name).cloned();
        Box::pin(async move {
            found
                .map(|b| Box::new(Cursor::new(b)) as backup::Source)
                .ok_or_else(|| "not found".to_owned())
        })
    };

    let target = empty().await;
    let restored_files = Storage::memory();
    let restored = backup::restore(
        &target.pool,
        Some(&restored_files),
        Box::new(Cursor::new(second.clone())),
        identities(&key),
        RestoreOptions::default(),
        Some(&earlier),
        None,
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(restored.summary.files, 4);
    assert_eq!(restored.earlier, [names[1].clone(), names[0].clone()]);
    assert_eq!(contents(&files).await, contents(&restored_files).await);
    assert_eq!(
        checksums(&source.pools.owner).await,
        checksums(&target.pool).await
    );
    assert_eq!(opened.lock().unwrap().len(), 2);

    // Without the earlier backups, only the database can be restored.
    let without = backup::restore(
        &target.pool,
        Some(&Storage::memory()),
        Box::new(Cursor::new(second.clone())),
        identities(&key),
        RestoreOptions {
            replace: true,
            files: true,
        },
        None,
        None,
        &|_| {},
    )
    .await;
    assert!(without.unwrap_err().contains("incremental"));
    backup::restore(
        &target.pool,
        None,
        Box::new(Cursor::new(second.clone())),
        identities(&key),
        RestoreOptions {
            replace: true,
            files: false,
        },
        None,
        None,
        &|_| {},
    )
    .await
    .unwrap();

    // A missing link fails the restore, and no rows change.
    let tables_before = checksums(&target.pool).await;
    let gone = |name: String| -> backup::Opening<'static> {
        let found = (name == names[1]).then(|| first.clone());
        Box::pin(async move {
            found
                .map(|b| Box::new(Cursor::new(b)) as backup::Source)
                .ok_or_else(|| "no such object".to_owned())
        })
    };
    let broken = backup::restore(
        &target.pool,
        Some(&Storage::memory()),
        Box::new(Cursor::new(second)),
        identities(&key),
        RestoreOptions {
            replace: true,
            files: true,
        },
        Some(&gone),
        None,
        &|_| {},
    )
    .await
    .unwrap_err();
    assert!(broken.contains(&names[0]), "{broken}");
    assert_eq!(tables_before, checksums(&target.pool).await);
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

/// sc-328: a backup with its encryption keys restores on an instance with
/// another key-encryption key, and the secrets read there; without the
/// keys they don't. The keys open only with the owners' key.
#[tokio::test]
async fn a_backup_with_its_keys_restores_under_another_kek() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let _one = RESTORES.lock().await;
    let Some(source) = isolated("backup_keys").await else {
        return;
    };
    let root = fill(&source.pools).await;
    let old =
        huxley_crypto::Crypto::new(source.pools.app.clone(), huxley_crypto::testing::key_ring());
    let binding = || huxley_crypto::Binding {
        purpose: "backup_test_secret",
        record: root,
    };
    let secret = old.encrypt(root, binding(), b"hunter2").await.unwrap();
    let key = age::pq::Identity::generate();
    let recipient = key.to_public().to_string();
    let (tx, mut rx) = mpsc::channel::<Result<Bytes, String>>(8);
    let collect = tokio::spawn(async move {
        let mut out = Vec::new();
        while let Some(chunk) = rx.recv().await {
            out.extend_from_slice(&chunk.unwrap());
        }
        out
    });
    let name = backup::incremental::file_name(
        time::OffsetDateTime::now_utc(),
        backup::incremental::Kind::Full,
    );
    let written = backup::write_archive(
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
    assert!(written.manifest.keys);
    let bytes = collect.await.unwrap();
    // The keys are encrypted inside the archive too: no key bytes show.
    let mut conn = source.pools.owner.acquire().await.unwrap();
    let plain = old.export_keys(&mut conn).await.unwrap();
    drop(conn);
    assert!(!plain.is_empty());
    for k in &plain {
        assert!(!bytes.windows(k.key.len()).any(|w| w == &k.key[..]));
    }

    // Restored without adopting: the new instance can't read the secret.
    let new_ring = || huxley_crypto::KeyRing::ephemeral();
    let target = empty().await;
    let restored = backup::restore(
        &target.pool,
        None,
        Box::new(Cursor::new(bytes.clone())),
        identities(&key),
        RestoreOptions::default(),
        None,
        None,
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(restored.keys, None);
    let unread = huxley_crypto::Crypto::new(target.pool.clone(), new_ring());
    assert!(unread.decrypt(binding(), &secret).await.is_err());
    target.drop_it().await;

    // Adopting: every key re-wrapped with the new KEK, and it reads.
    let target = empty().await;
    let new = huxley_crypto::Crypto::new(target.pool.clone(), new_ring());
    let restored = backup::restore(
        &target.pool,
        None,
        Box::new(Cursor::new(bytes.clone())),
        identities(&key),
        RestoreOptions::default(),
        None,
        Some(&new),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(restored.keys, Some((plain.len() as u64, 0)));
    let read = new.decrypt(binding(), &secret).await.unwrap();
    assert_eq!(&read[..], b"hunter2");
    let keks: Vec<String> = sqlx::query_scalar("SELECT DISTINCT kek_id FROM data_keys")
        .fetch_all(&target.pool)
        .await
        .unwrap();
    assert_eq!(keks, [new.active_kek_id()]);
    target.drop_it().await;

    // The keys open only with an owner's key: another fails the restore.
    let other = age::pq::Identity::generate();
    let both: backup::Identities =
        std::sync::Arc::new(vec![Box::new(other), Box::new(key.clone())]);
    let mut conn = source.pools.owner.acquire().await.unwrap();
    let sealed_for_other = backup::keys::open(
        &backup::keys::seal(
            &old,
            &mut conn,
            &[age::pq::Identity::generate().to_public().to_string()],
        )
        .await
        .unwrap(),
        &both,
    );
    assert!(sealed_for_other.is_err());
}

/// sc-428: the keys are read in the backup's own snapshot. A provider
/// organization made while the backup runs is in neither its rows nor its
/// keys, and every key its rows have is in the keys.
#[tokio::test]
async fn a_backups_keys_match_its_snapshot() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let Some(source) = isolated("backup_keys_snapshot").await else {
        return;
    };
    let pools = &source.pools;
    let root = ensure_root(pools).await;
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let binding = |record| huxley_crypto::Binding {
        purpose: "backup_test_secret",
        record,
    };
    crypto.encrypt(root, binding(root), b"root").await.unwrap();
    let key = age::pq::Identity::generate();
    let recipient = key.to_public().to_string();
    let manifest = backup::archive::Manifest {
        format: backup::archive::FORMAT,
        huxley_version: String::new(),
        created_at: String::new(),
        postgres_version: String::new(),
        migrations: Vec::new(),
        tables: Vec::new(),
        partitions: Vec::new(),
        sequences: Vec::new(),
        files: false,
        storage: String::new(),
        name: "snapshot".into(),
        kind: backup::incremental::Kind::Full,
        keys: true,
    };
    // One piece at a time: the export waits on this test between them.
    let (tx, mut rx) = mpsc::channel::<backup::archive::Piece>(1);
    let owner = pools.owner.clone();
    let recipients = vec![recipient];
    let exporting = tokio::spawn({
        let crypto = crypto.clone();
        async move {
            backup::dump::export(
                &owner,
                &tx,
                manifest,
                Some(backup::SealKeys {
                    crypto: &crypto,
                    recipients: &recipients,
                }),
            )
            .await
        }
    });
    // The manifest's header: the snapshot is taken. Now a new provider
    // organization, and its data key, while the export goes on.
    let first = rx.recv().await.unwrap();
    assert!(
        matches!(&first, backup::archive::Piece::File { path, .. } if path == backup::archive::MANIFEST)
    );
    let later = Uuid::now_v7();
    let mut org = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'provider', 'Made mid-backup', '')",
    )
    .bind(later)
    .bind(root)
    .execute(&mut *org)
    .await
    .unwrap();
    org.commit().await.unwrap();
    crypto
        .encrypt(later, binding(later), b"later")
        .await
        .unwrap();
    let (later_key,): (Uuid,) = sqlx::query_as("SELECT id FROM data_keys WHERE org_id = $1")
        .bind(later)
        .fetch_one(&pools.owner)
        .await
        .unwrap();

    // The rest, with the data_keys table's rows.
    let mut current = String::new();
    let mut rows = Vec::new();
    while let Some(piece) = rx.recv().await {
        match piece {
            backup::archive::Piece::File { path, .. } => current = path,
            backup::archive::Piece::Data(bytes) if current.starts_with("db/public.data_keys/") => {
                rows.extend_from_slice(&bytes);
            }
            backup::archive::Piece::Data(_) => {}
            backup::archive::Piece::Abort(e) => panic!("{e}"),
        }
    }
    let exported = exporting.await.unwrap().unwrap();
    let sealed = exported.sealed_keys.expect("the keys");
    let keys = backup::keys::open(&sealed, &identities(&key)).unwrap();
    let rows = String::from_utf8(rows).unwrap();
    let in_rows = rows.lines().count();
    assert!(in_rows >= 1, "the root's key is in the rows");
    assert_eq!(keys.len(), in_rows, "{rows}");
    for k in &keys {
        assert!(rows.contains(&k.id.to_string()), "{} in {rows}", k.id);
    }
    assert!(!keys.iter().any(|k| k.id == later_key || k.org_id == later));
    assert!(!rows.contains(&later_key.to_string()));
}

/// Scratch databases test restores left behind.
async fn scratch_databases(owner: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_database WHERE datname LIKE 'huxley\\_restore\\_test\\_%'",
    )
    .fetch_one(owner)
    .await
    .unwrap()
}

/// sc-328: a test restore goes into a scratch database of its own, which
/// is dropped afterwards whether it worked or not; the live database is
/// untouched. One with nothing to test alerts.
#[tokio::test]
async fn test_restores_use_a_scratch_database_and_alert_on_failure() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let _one = RESTORES.lock().await;
    let Some(source) = isolated("backup_test_restore").await else {
        return;
    };
    let pools = &source.pools;
    let root = fill(pools).await;
    let key = age::pq::Identity::generate();
    let bytes = archive(pools, None, key.to_public().to_string()).await;
    let live = checksums(&pools.owner).await;
    let before = scratch_databases(&pools.owner).await;

    let restored = backup::test_restore::restore_into_scratch(
        &pools.owner,
        Box::new(Cursor::new(bytes.clone())),
        identities(&key),
        None,
    )
    .await
    .unwrap();
    assert!(restored.summary.tables > 100);
    assert_eq!(scratch_databases(&pools.owner).await, before);
    assert_eq!(checksums(&pools.owner).await, live, "the live database");

    // A broken archive: an error, and the scratch database still goes.
    let mut cut = bytes.clone();
    cut.truncate(bytes.len() / 2);
    let err = backup::test_restore::restore_into_scratch(
        &pools.owner,
        Box::new(Cursor::new(cut)),
        identities(&key),
        None,
    )
    .await
    .unwrap_err();
    assert!(
        err.contains("archive") || err.contains("decrypt") || err.contains("end"),
        "{err}"
    );
    assert_eq!(scratch_databases(&pools.owner).await, before);
    assert_eq!(checksums(&pools.owner).await, live, "the live database");

    // Test restores on, but nothing backed up: the run fails and alerts.
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let (integration, connection) = add_storage(
        pools,
        &crypto,
        root,
        json!({ "storage": { "provider": "s3", "url": "http://127.0.0.1:9", "bucket": "backups" } }),
        "keys",
        json!({ "username": "k" }),
        &[("password", "s")],
    )
    .await;
    let engine = huxley_engine::Engine::new(pools.app.clone(), crypto);
    let ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
    let mut settings = backup::Settings {
        enabled: false,
        destinations: vec![backup::DestinationSetting {
            id: None,
            integration_id: integration,
            connection_id: connection,
            bucket: None,
            prefix: "huxley-backups/".into(),
        }],
        recipients: vec![key.to_public().to_string()],
        include_files: false,
        full_every: 7,
        schedule: "0 2 * * *".into(),
        timezone: "UTC".into(),
        keep_count: 14,
        keep_days: None,
        test_restores: false,
        test_schedule: "0 4 * * 0".into(),
        include_keys: false,
    };
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    backup::set(&mut tx, &ctx, &settings).await.unwrap();
    // Off: Test Restore Now says so.
    let off = backup::test_restore::request(&mut tx, &ctx)
        .await
        .unwrap_err();
    assert!(off.to_string().contains("testRestores"), "{off}");
    settings.test_restores = true;
    let state = backup::set(&mut tx, &ctx, &settings).await.unwrap();
    assert!(state.test_next_run_at.is_some());
    // Without a destination they can't be on.
    let mut none = settings.clone();
    none.destinations.clear();
    let err = backup::set(&mut tx, &ctx, &none).await.unwrap_err();
    assert!(err.to_string().starts_with("testRestores:"), "{err}");
    tx.commit().await.unwrap();

    let test = backup::test_restore::test_restore_now(&engine, &pools.owner)
        .await
        .unwrap();
    assert_eq!(test.status, "failed");
    assert!(
        test.error
            .as_deref()
            .unwrap()
            .contains("no backup can be tested yet"),
        "{test:?}"
    );
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'backup.test_failed' AND target_id = $1",
    )
    .bind(test.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(audited, 1);
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events_outbox WHERE event_type = 'backup.test_failed' AND subject_id = $1",
    )
    .bind(test.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(events, 1);
    let state = backup::get(&mut tx).await.unwrap();
    assert_eq!(state.last_test.unwrap().id, test.id);
    tx.commit().await.unwrap();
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
    // sc-328: two destinations (two folders of the bucket), a full backup
    // every second one.
    let place = |prefix: String, bucket: Option<&str>| backup::DestinationSetting {
        id: None,
        integration_id: integration,
        connection_id: connection,
        bucket: bucket.map(str::to_owned),
        prefix,
    };
    let mut settings = backup::Settings {
        enabled: false,
        destinations: vec![
            place(prefix.clone(), None),
            place(format!("{prefix}copy/"), None),
        ],
        recipients: vec![key.to_public().to_string()],
        include_files: true,
        full_every: 2,
        schedule: "0 2 * * *".into(),
        timezone: "UTC".into(),
        keep_count: 1,
        keep_days: None,
        test_restores: true,
        test_schedule: "0 4 * * 0".into(),
        include_keys: false,
    };
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    backup::set(&mut tx, &ctx, &settings).await.unwrap();
    tx.commit().await.unwrap();

    let first = backup::back_up_now(&engine, &pools.owner, &files)
        .await
        .unwrap();
    assert_eq!(first.status, "succeeded", "{first:?}");
    assert_eq!(first.kind.as_deref(), Some("full"));
    assert!(first.size_bytes.unwrap() > 40 * 1024 * 1024);
    assert_eq!(first.files, Some(1));
    assert_eq!(first.uploads.len(), 2, "{first:?}");
    assert!(first.uploads.iter().all(|u| u.status == "succeeded"));
    // Names are by the second.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    files
        .put("attachments/small.txt", Bytes::from_static(b"new"))
        .await
        .unwrap();
    let second = backup::back_up_now(&engine, &pools.owner, &files)
        .await
        .unwrap();
    assert_eq!(second.status, "succeeded", "{second:?}");
    // Only the new file: the big one is in the first.
    assert_eq!(second.kind.as_deref(), Some("incremental"));
    assert_eq!(second.files, Some(1));
    assert_eq!(second.files_unchanged, Some(1));
    assert!(second.size_bytes.unwrap() < 10 * 1024 * 1024, "{second:?}");
    // Keep 1, but the incremental needs the full one before it.
    assert_eq!(second.pruned, Some(0), "{second:?}");
    // sc-328: a test restore of the incremental one reads the full one
    // too, into a scratch database that's gone afterwards.
    {
        let _one = RESTORES.lock().await;
        let test = backup::test_restore::test_restore_now(&engine, &pools.owner)
            .await
            .unwrap();
        assert_eq!(test.status, "succeeded", "{test:?}");
        assert_eq!(test.backup_id, Some(second.id));
        assert_eq!(test.earlier, Some(1), "{test:?}");
        assert_eq!(test.files, Some(2), "{test:?}");
        assert!(test.tables.unwrap() > 100, "{test:?}");
        assert_eq!(scratch_databases(&pools.owner).await, 0);
    }
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let third = backup::back_up_now(&engine, &pools.owner, &files)
        .await
        .unwrap();
    assert_eq!(third.status, "succeeded", "{third:?}");
    assert_eq!(third.kind.as_deref(), Some("full"));
    assert_eq!(third.files, Some(2));
    // Now both earlier ones go, at each destination.
    assert_eq!(third.pruned, Some(4), "{third:?}");
    let second = third;

    // A destination that fails doesn't stop the others; the backup counts
    // as failed (and alerts), and the next one is full again.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    settings
        .destinations
        .push(place(prefix.clone(), Some("no-such-bucket-sc328")));
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    backup::set(&mut tx, &ctx, &settings).await.unwrap();
    tx.commit().await.unwrap();
    let partly = backup::back_up_now(&engine, &pools.owner, &files)
        .await
        .unwrap();
    assert_eq!(partly.status, "failed", "{partly:?}");
    assert_eq!(partly.kind.as_deref(), Some("full"));
    let ok: Vec<&str> = partly.uploads.iter().map(|u| u.status.as_str()).collect();
    assert_eq!(
        ok.iter().filter(|s| **s == "succeeded").count(),
        2,
        "{partly:?}"
    );
    assert!(
        partly.error.as_deref().unwrap().contains("uploading"),
        "{partly:?}"
    );

    let url = if s3.is_some() { "s3" } else { "az" };
    println!(
        "backup: {url}://backups/{}",
        second.object_key.clone().unwrap()
    );
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let runs = backup::runs(&mut tx, 10).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(runs.len(), 4);
}

/// sc-428: test restores need CREATEDB on the owner's login. Without it,
/// the check and the test restore say exactly that, and what to run.
#[tokio::test]
async fn test_restores_say_when_the_login_cant_create_databases() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let Some(source) = isolated("backup_createdb").await else {
        return;
    };
    let pools = &source.pools;
    backup::test_restore::check_can_create_databases(&pools.owner)
        .await
        .unwrap();
    let login = format!("huxley_nocreatedb_{}", Uuid::now_v7().simple());
    let password = Uuid::now_v7().simple().to_string();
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
    let err = backup::test_restore::check_can_create_databases(&limited)
        .await
        .unwrap_err();
    assert!(err.contains("CREATEDB"), "{err}");
    assert!(
        err.contains(&format!("ALTER ROLE \"{login}\" CREATEDB")),
        "{err}"
    );
    let key = age::pq::Identity::generate();
    let err = backup::test_restore::restore_into_scratch(
        &limited,
        Box::new(Cursor::new(Vec::new())),
        identities(&key),
        None,
    )
    .await
    .unwrap_err();
    assert!(err.contains("needs the CREATEDB privilege"), "{err}");
    limited.close().await;
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP ROLE {login}")))
        .execute(&pools.owner)
        .await
        .unwrap();
}

/// sc-428: after the setup wizard's restore, every process hears that the
/// database was replaced, but only when the owner recorded it: anyone can
/// NOTIFY.
#[tokio::test]
async fn processes_hear_when_the_database_is_replaced() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let Some(source) = isolated("backup_replaced").await else {
        return;
    };
    let (owner, app) = (source.pools.owner.clone(), source.pools.app.clone());
    let stop = tokio_util::sync::CancellationToken::new();
    // Checking rarely: only the NOTIFY can be heard in time.
    let hour = std::time::Duration::from_secs(3600);
    let watching = tokio::spawn({
        let (app, stop) = (app.clone(), stop.clone());
        async move { backup::replace::watch_for_replacement_every(&app, &stop, hour).await }
    });
    let wait = || tokio::time::sleep(std::time::Duration::from_millis(500));
    wait().await;
    // Anyone's NOTIFY, with no restore recorded: ignored.
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(backup::replace::REPLACED_CHANNEL)
        .execute(&app)
        .await
        .unwrap();
    wait().await;
    assert!(!watching.is_finished());
    // Nor can the app record one.
    let denied = sqlx::query("INSERT INTO database_replacements VALUES (1)")
        .execute(&app)
        .await;
    assert!(denied.is_err());

    // The tables made again, as the wizard's restore does, and announced.
    remake_instance_setup(&owner).await;
    backup::replace::announce_replaced(&owner).await.unwrap();
    let heard = tokio::time::timeout(std::time::Duration::from_secs(10), watching)
        .await
        .expect("heard in time")
        .unwrap();
    assert!(heard);

    // A process started after the restore isn't told of it again.
    let later = tokio::spawn({
        let (app, stop) = (app.clone(), stop.clone());
        async move { backup::replace::watch_for_replacement_every(&app, &stop, hour).await }
    });
    wait().await;
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(backup::replace::REPLACED_CHANNEL)
        .execute(&app)
        .await
        .unwrap();
    wait().await;
    assert!(!later.is_finished());
    // Stopping ends the watch, and says it wasn't replaced.
    stop.cancel();
    assert!(!later.await.unwrap());
}

/// Makes `instance_setup` again, so its OID is new, as the wizard's restore
/// does.
async fn remake_instance_setup(owner: &PgPool) {
    let unique = Uuid::new_v4().simple().to_string();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "ALTER TABLE instance_setup RENAME TO instance_setup_{unique}; \
         CREATE TABLE instance_setup (LIKE instance_setup_{unique} INCLUDING ALL)"
    )))
    .execute(owner)
    .await
    .unwrap();
}

/// sc-436: a process that missed the NOTIFY (its LISTEN connection was
/// down) still notices the restore: when it listens again, and on its
/// timer.
#[tokio::test]
async fn processes_notice_a_restore_they_did_not_hear() {
    if std::env::var("HUXLEY_TEST_DATABASE_URL").is_err() {
        return;
    }
    let Some(source) = isolated("backup_missed").await else {
        return;
    };
    let (owner, app) = (source.pools.owner.clone(), source.pools.app.clone());
    let stop = tokio_util::sync::CancellationToken::new();
    let wait = || tokio::time::sleep(std::time::Duration::from_millis(500));
    let in_time = std::time::Duration::from_secs(15);

    // On the timer: recorded, never announced.
    let polling = tokio::spawn({
        let (app, stop) = (app.clone(), stop.clone());
        async move {
            backup::replace::watch_for_replacement_every(
                &app,
                &stop,
                std::time::Duration::from_millis(300),
            )
            .await
        }
    });
    wait().await;
    assert!(!polling.is_finished());
    remake_instance_setup(&owner).await;
    backup::replace::mark_replaced(&owner).await.unwrap();
    let noticed = tokio::time::timeout(in_time, polling)
        .await
        .expect("noticed in time")
        .unwrap();
    assert!(noticed);

    // When the LISTEN connection comes back: checking rarely, recorded and
    // never announced, then the connection is cut.
    let listening = tokio::spawn({
        let (app, stop) = (app.clone(), stop.clone());
        async move {
            backup::replace::watch_for_replacement_every(
                &app,
                &stop,
                std::time::Duration::from_secs(3600),
            )
            .await
        }
    });
    wait().await;
    remake_instance_setup(&owner).await;
    backup::replace::mark_replaced(&owner).await.unwrap();
    wait().await;
    assert!(!listening.is_finished());
    let cut: Vec<bool> = sqlx::query_scalar(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
          WHERE datname = current_database() AND query ILIKE 'LISTEN %'",
    )
    .fetch_all(&owner)
    .await
    .unwrap();
    assert!(!cut.is_empty(), "the LISTEN connection is found");
    let noticed = tokio::time::timeout(in_time, listening)
        .await
        .expect("noticed in time")
        .unwrap();
    assert!(noticed);
    stop.cancel();
}
