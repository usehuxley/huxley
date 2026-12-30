//! The database's part of a backup (ADR-145): every table's rows from
//! one snapshot, and putting them back.
//!
//! Huxley's migrations define the schema, so a backup carries rows, not
//! DDL: what the database made at runtime (dataset tables, months of run
//! partitions) and sequence positions are in the manifest. A restore
//! migrates an empty database to the backup's migration, recreates those,
//! and loads the rows with triggers off and foreign keys dropped (put back,
//! and so checked, at the end), in one transaction.

use std::collections::{BTreeMap, BTreeSet};

use bytes::{Bytes, BytesMut};
use futures_util::TryStreamExt as _;
use sqlx::{Executor as _, PgConnection, PgPool};
use tokio::sync::mpsc;

use super::archive::{Manifest, Partition, Piece, Sequence, Summary, Table};

/// Rows are sent on in parts of about this many bytes.
const PART_BYTES: usize = 32 * 1024 * 1024;
/// The schemas backed up: Huxley's tables, and datasets' managed tables.
const SCHEMAS: [&str; 2] = ["public", "datasets"];

fn sql(text: String) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(text)
}

/// `"name"`, quoted for SQL.
/// Rows in COPY text: one a line (newlines inside values are escaped).
#[allow(clippy::naive_bytecount)] // not worth a crate
fn lines(bytes: &[u8]) -> u64 {
    bytes.iter().filter(|b| **b == b'\n').count() as u64
}

pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn qualified(schema: &str, name: &str) -> String {
    format!("{}.{}", ident(schema), ident(name))
}

/// The tables backed up (partitions are read through their parent),
/// Huxley's own first.
async fn tables(conn: &mut PgConnection) -> sqlx::Result<Vec<Table>> {
    let rows: Vec<(String, String, sqlx::postgres::types::Oid)> = sqlx::query_as(
        "SELECT n.nspname::text, c.relname::text, c.oid FROM pg_class c \
           JOIN pg_namespace n ON n.oid = c.relnamespace \
          WHERE n.nspname = ANY($1) AND c.relkind IN ('r', 'p') AND NOT c.relispartition \
            AND NOT (n.nspname = 'public' AND c.relname = '_sqlx_migrations') \
          ORDER BY n.nspname = 'datasets', n.nspname, c.relname",
    )
    .bind(SCHEMAS)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (schema, name, oid) in rows {
        let columns: Vec<String> = sqlx::query_scalar(
            "SELECT attname::text FROM pg_attribute \
              WHERE attrelid = $1 AND attnum > 0 AND NOT attisdropped AND attgenerated::text = '' \
              ORDER BY attnum",
        )
        .bind(oid)
        .fetch_all(&mut *conn)
        .await?;
        out.push(Table {
            schema,
            name,
            columns,
        });
    }
    Ok(out)
}

async fn partitions(conn: &mut PgConnection) -> sqlx::Result<Vec<Partition>> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT n.nspname::text, c.relname::text, p.relname::text, pg_get_expr(c.relpartbound, c.oid) \
           FROM pg_inherits i JOIN pg_class c ON c.oid = i.inhrelid \
           JOIN pg_class p ON p.oid = i.inhparent \
           JOIN pg_namespace n ON n.oid = c.relnamespace \
          WHERE c.relispartition AND c.relkind IN ('r', 'p') AND n.nspname = ANY($1) ORDER BY 1, 2",
    )
    .bind(SCHEMAS)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(schema, name, parent, bound)| Partition {
            schema,
            name,
            parent,
            bound,
        })
        .collect())
}

async fn sequences(conn: &mut PgConnection) -> sqlx::Result<Vec<Sequence>> {
    let names: Vec<(String, String)> = sqlx::query_as(
        "SELECT n.nspname::text, c.relname::text FROM pg_class c \
           JOIN pg_namespace n ON n.oid = c.relnamespace \
          WHERE c.relkind = 'S' AND n.nspname = ANY($1) ORDER BY 1, 2",
    )
    .bind(SCHEMAS)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(names.len());
    for (schema, name) in names {
        let (value, called): (i64, bool) = sqlx::query_as(sql(format!(
            "SELECT last_value, is_called FROM {}",
            qualified(&schema, &name)
        )))
        .fetch_one(&mut *conn)
        .await?;
        out.push(Sequence {
            schema,
            name,
            value,
            called,
        });
    }
    Ok(out)
}

/// Sends an entry: its header, then its bytes.
pub async fn send_entry(
    pieces: &mpsc::Sender<Piece>,
    path: String,
    bytes: Bytes,
) -> Result<(), String> {
    let stopped = |_| "the archive stopped".to_owned();
    pieces
        .send(Piece::File {
            path,
            size: bytes.len() as u64,
        })
        .await
        .map_err(stopped)?;
    if !bytes.is_empty() {
        pieces.send(Piece::Data(bytes)).await.map_err(stopped)?;
    }
    Ok(())
}

/// What the database part of a backup had in it.
#[derive(Debug)]
pub struct Exported {
    pub manifest: Manifest,
    pub summary: Summary,
    /// The data keys, sealed (with [`SealKeys`]).
    pub sealed_keys: Option<Vec<u8>>,
}

/// Include the encryption keys (sc-328): every data key, read in the
/// backup's own snapshot and sealed to `recipients`.
#[derive(Clone, Copy)]
pub struct SealKeys<'a> {
    pub crypto: &'a huxley_crypto::Crypto,
    /// The owners' public keys (not the test-restore key).
    pub recipients: &'a [String],
}

impl std::fmt::Debug for SealKeys<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealKeys")
            .field("recipients", &self.recipients)
            .finish_non_exhaustive()
    }
}

/// Reads every table from one snapshot and sends the manifest and the
/// rows as pieces. `manifest` fills in what isn't the database's. With
/// `keys`, the data keys are read in the same snapshot (sc-428), so the
/// backup has the key of every organization in its data.
pub async fn export(
    owner: &PgPool,
    pieces: &mpsc::Sender<Piece>,
    mut manifest: Manifest,
    keys: Option<SealKeys<'_>>,
) -> Result<Exported, String> {
    let err = |e: sqlx::Error| format!("reading the database: {e}");
    let mut conn = owner.acquire().await.map_err(err)?;
    conn.execute("BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .await
        .map_err(err)?;
    let result = async {
        conn.execute(
            "SET LOCAL statement_timeout = 0; SET LOCAL idle_in_transaction_session_timeout = 0",
        )
        .await
        .map_err(err)?;
        manifest.postgres_version = sqlx::query_scalar("SHOW server_version")
            .fetch_one(&mut *conn)
            .await
            .map_err(err)?;
        manifest.migrations = sqlx::query_scalar(
            "SELECT version FROM _sqlx_migrations WHERE success ORDER BY version",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(err)?;
        manifest.tables = tables(&mut conn).await.map_err(err)?;
        manifest.partitions = partitions(&mut conn).await.map_err(err)?;
        manifest.sequences = sequences(&mut conn).await.map_err(err)?;
        // The snapshot is taken by now (the first query): the keys are the
        // ones its rows use, no more and no fewer.
        let sealed_keys = match keys {
            Some(k) => Some(super::keys::seal(k.crypto, &mut conn, k.recipients).await?),
            None => None,
        };
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        send_entry(pieces, super::archive::MANIFEST.into(), Bytes::from(json)).await?;
        let mut summary = Summary::default();
        for table in &manifest.tables {
            let columns = table
                .columns
                .iter()
                .map(|c| ident(c))
                .collect::<Vec<_>>()
                .join(", ");
            let statement = format!(
                "COPY (SELECT {columns} FROM {}) TO STDOUT",
                qualified(&table.schema, &table.name)
            );
            let mut stream = conn.copy_out_raw(&statement).await.map_err(err)?;
            let mut part = 0u32;
            let mut buf = BytesMut::new();
            while let Some(chunk) = stream.try_next().await.map_err(err)? {
                summary.rows += lines(&chunk);
                buf.extend_from_slice(&chunk);
                if buf.len() >= PART_BYTES {
                    part += 1;
                    let path = format!("db/{}/{part:06}.copy", table.label());
                    send_entry(pieces, path, buf.split().freeze()).await?;
                }
            }
            drop(stream);
            if !buf.is_empty() || part == 0 {
                part += 1;
                let path = format!("db/{}/{part:06}.copy", table.label());
                send_entry(pieces, path, buf.freeze()).await?;
            }
            summary.tables += 1;
        }
        Ok(Exported {
            manifest,
            summary,
            sealed_keys,
        })
    }
    .await;
    // Read only: ending it either way is the same.
    let _ = conn.execute("ROLLBACK").await;
    result
}

/// How a restore goes.
#[derive(Debug, Clone, Copy)]
pub struct RestoreOptions {
    /// Restore over a database that has Huxley's tables already (emptying
    /// them). Without it, the database must be empty.
    pub replace: bool,
    /// Restore stored files too (when the backup has them).
    pub files: bool,
}

impl Default for RestoreOptions {
    /// Into an empty database, with the files.
    fn default() -> Self {
        Self {
            replace: false,
            files: true,
        }
    }
}

/// Migrates the database to the backup's migration: checks first that
/// this binary has every migration the backup had and that the database
/// isn't past it.
pub async fn prepare(owner: &PgPool, manifest: &Manifest, replace: bool) -> Result<(), String> {
    if !(super::archive::OLDEST_FORMAT..=super::archive::FORMAT).contains(&manifest.format) {
        return Err(format!(
            "this backup's format is {}; this Huxley reads formats {} to {}",
            manifest.format,
            super::archive::OLDEST_FORMAT,
            super::archive::FORMAT
        ));
    }
    let known: BTreeSet<i64> = huxley_db::MIGRATOR
        .migrations
        .iter()
        .map(|m| m.version)
        .collect();
    if let Some(missing) = manifest.migrations.iter().find(|v| !known.contains(v)) {
        return Err(format!(
            "the backup has migration {missing}, which this Huxley doesn't: restore with Huxley {} or later",
            manifest.huxley_version
        ));
    }
    let Some(&target) = manifest.migrations.last() else {
        return Err("the backup lists no migrations".into());
    };
    let err = |e: sqlx::Error| e.to_string();
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
          WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')",
    )
    .fetch_one(owner)
    .await
    .map_err(err)?;
    if tables > 0 {
        if !replace {
            return Err(format!(
                "the database isn't empty ({tables} tables): restore into an empty database, or pass --replace to replace what's there"
            ));
        }
        let at: Option<i64> =
            sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations WHERE success")
                .fetch_one(owner)
                .await
                .map_err(|e| format!("the database has tables but no Huxley migrations: {e}"))?;
        if at.is_some_and(|v| v > target) {
            return Err(format!(
                "the database is at migration {}, after the backup's {target}: restore into an empty database",
                at.unwrap_or_default()
            ));
        }
    }
    let migrations: Vec<_> = huxley_db::MIGRATOR
        .migrations
        .iter()
        .filter(|m| m.version <= target)
        .cloned()
        .collect();
    let base = &huxley_db::MIGRATOR;
    let migrator = sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(migrations),
        ignore_missing: base.ignore_missing,
        locking: base.locking,
        no_tx: base.no_tx,
        table_name: base.table_name.clone(),
        create_schemas: base.create_schemas.clone(),
    };
    migrator
        .run(owner)
        .await
        .map_err(|e| format!("migrating to {target}: {e}"))
}

/// A foreign key, to put back after loading.
struct ForeignKey {
    table: String,
    name: String,
    definition: String,
}

/// Restores rows inside one transaction. Created by [`Loader::begin`]
/// (after [`prepare`]); fed entries in archive order; [`Loader::finish`]
/// puts constraints and triggers back and commits.
impl std::fmt::Debug for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loader")
            .field("tables", &self.tables.len())
            .finish_non_exhaustive()
    }
}

pub struct Loader {
    conn: sqlx::pool::PoolConnection<sqlx::Postgres>,
    manifest: Manifest,
    tables: BTreeMap<String, Table>,
    keys: Vec<ForeignKey>,
    disabled: Vec<String>,
    datasets_made: bool,
    pub summary: Summary,
    loaded: BTreeSet<String>,
}

impl Loader {
    pub async fn begin(owner: &PgPool, manifest: Manifest) -> Result<Self, String> {
        let err = |e: sqlx::Error| e.to_string();
        let mut conn = owner.acquire().await.map_err(err)?;
        conn.execute("BEGIN").await.map_err(err)?;
        conn.execute(
            "SET LOCAL statement_timeout = 0; SET LOCAL idle_in_transaction_session_timeout = 0; \
             SELECT set_config('huxley.org_scope', '*', true)",
        )
        .await
        .map_err(err)?;
        // Partitions the backup had that migrating didn't make.
        for p in &manifest.partitions {
            let exists: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
                .bind(qualified(&p.schema, &p.name))
                .fetch_one(&mut *conn)
                .await
                .map_err(err)?;
            if !exists {
                conn.execute(sql(format!(
                    "CREATE TABLE {} PARTITION OF {} {}",
                    qualified(&p.schema, &p.name),
                    qualified(&p.schema, &p.parent),
                    p.bound
                )))
                .await
                .map_err(|e| format!("making partition {}: {e}", p.name))?;
            }
        }
        // Dataset tables come back from their definitions, below.
        let stale: Vec<String> = sqlx::query_scalar(
            "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
              WHERE n.nspname = 'datasets' AND c.relkind IN ('r', 'p') AND NOT c.relispartition",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(err)?;
        for name in stale {
            conn.execute(sql(format!(
                "DROP TABLE {} CASCADE",
                qualified("datasets", &name)
            )))
            .await
            .map_err(err)?;
        }
        let keys: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT conrelid::regclass::text, conname::text, pg_get_constraintdef(oid) \
               FROM pg_constraint \
              WHERE contype = 'f' AND conparentid = 0 \
                AND connamespace IN (SELECT oid FROM pg_namespace WHERE nspname = ANY($1)) \
              ORDER BY 1, 2",
        )
        .bind(SCHEMAS)
        .fetch_all(&mut *conn)
        .await
        .map_err(err)?;
        let keys: Vec<ForeignKey> = keys
            .into_iter()
            .map(|(table, name, definition)| ForeignKey {
                table,
                name,
                definition,
            })
            .collect();
        for k in &keys {
            conn.execute(sql(format!(
                "ALTER TABLE {} DROP CONSTRAINT {}",
                k.table,
                ident(&k.name)
            )))
            .await
            .map_err(err)?;
        }
        let present = tables(&mut conn).await.map_err(err)?;
        let mut disabled = Vec::new();
        for t in &present {
            let name = qualified(&t.schema, &t.name);
            conn.execute(sql(format!("ALTER TABLE {name} DISABLE TRIGGER USER")))
                .await
                .map_err(err)?;
            disabled.push(name);
        }
        if !disabled.is_empty() {
            conn.execute(sql(format!("TRUNCATE {}", disabled.join(", "))))
                .await
                .map_err(err)?;
        }
        let tables = manifest
            .tables
            .iter()
            .map(|t| (t.label(), t.clone()))
            .collect();
        Ok(Self {
            conn,
            manifest,
            tables,
            keys,
            disabled,
            datasets_made: false,
            summary: Summary::default(),
            loaded: BTreeSet::new(),
        })
    }

    /// Makes the dataset tables, from the `datasets` rows just loaded.
    async fn make_datasets(&mut self) -> Result<(), String> {
        if self.datasets_made {
            return Ok(());
        }
        self.datasets_made = true;
        let ids: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM datasets ORDER BY id")
            .fetch_all(&mut *self.conn)
            .await
            .map_err(|e| e.to_string())?;
        for id in ids {
            sqlx::query("SELECT huxley_dataset_apply($1)")
                .bind(id)
                .execute(&mut *self.conn)
                .await
                .map_err(|e| format!("making dataset {id}'s table: {e}"))?;
            let name = format!("datasets.ds_{}", id.simple());
            if let Some(t) = self.tables.get(&name) {
                let q = qualified(&t.schema, &t.name);
                self.conn
                    .execute(sql(format!("ALTER TABLE {q} DISABLE TRIGGER USER")))
                    .await
                    .map_err(|e| e.to_string())?;
                self.disabled.push(q);
            }
        }
        Ok(())
    }

    /// Loads one table's rows: every part of it, from `parts`, starting
    /// with the part whose header was `first` (`db/<schema>.<table>/…`).
    /// Returns the piece after the table's last part, if any.
    pub async fn load_table(
        &mut self,
        label: &str,
        first_size: u64,
        pieces: &mut mpsc::Receiver<Piece>,
    ) -> Result<Option<Piece>, String> {
        let Some(table) = self.tables.get(label).cloned() else {
            return Err(format!("{label} isn't in the backup's manifest"));
        };
        if table.schema == "datasets" {
            self.make_datasets().await?;
        }
        if !self.loaded.insert(label.to_owned()) {
            return Err(format!("{label} appears twice"));
        }
        let present = tables(&mut self.conn)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|t| t.label() == label);
        let Some(present) = present else {
            return Err(format!(
                "{label} isn't in the database after migrating: was it made by hand?"
            ));
        };
        let want: BTreeSet<&String> = table.columns.iter().collect();
        let have: BTreeSet<&String> = present.columns.iter().collect();
        if !want.is_subset(&have) {
            return Err(format!(
                "{label}'s columns don't match the backup's: {:?}",
                want.difference(&have).collect::<Vec<_>>()
            ));
        }
        let columns = table
            .columns
            .iter()
            .map(|c| ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let statement = format!(
            "COPY {} ({columns}) FROM STDIN",
            qualified(&table.schema, &table.name)
        );
        let prefix = format!("db/{label}/");
        let mut copy = self
            .conn
            .copy_in_raw(&statement)
            .await
            .map_err(|e| format!("{label}: {e}"))?;
        let mut left = first_size;
        let next = loop {
            if left == 0 {
                match pieces.recv().await {
                    Some(Piece::File { path, size }) if path.starts_with(&prefix) => {
                        left = size;
                        continue;
                    }
                    other => break other,
                }
            }
            match pieces.recv().await {
                Some(Piece::Data(bytes)) => {
                    left = left.saturating_sub(bytes.len() as u64);
                    self.summary.rows += lines(&bytes);
                    copy.send(bytes)
                        .await
                        .map_err(|e| format!("{label}: {e}"))?;
                }
                Some(Piece::Abort(m)) => {
                    let _ = copy.abort(m.clone()).await;
                    return Err(m);
                }
                _ => {
                    let _ = copy.abort("the archive ended early").await;
                    return Err(format!("{label}: the archive ended early"));
                }
            }
        };
        copy.finish().await.map_err(|e| format!("{label}: {e}"))?;
        self.summary.tables += 1;
        Ok(next)
    }

    /// Puts sequences, foreign keys and triggers back, and commits.
    pub async fn finish(mut self) -> Result<Summary, String> {
        self.make_datasets().await?;
        let err = |e: sqlx::Error| e.to_string();
        for s in &self.manifest.sequences {
            sqlx::query("SELECT setval($1::regclass, $2, $3)")
                .bind(qualified(&s.schema, &s.name))
                .bind(s.value)
                .bind(s.called)
                .execute(&mut *self.conn)
                .await
                .map_err(|e| format!("sequence {}: {e}", s.name))?;
        }
        for k in &self.keys {
            self.conn
                .execute(sql(format!(
                    "ALTER TABLE {} ADD CONSTRAINT {} {}",
                    k.table,
                    ident(&k.name),
                    k.definition
                )))
                .await
                .map_err(|e| format!("checking {}'s {}: {e}", k.table, k.name))?;
        }
        for t in &self.disabled {
            self.conn
                .execute(sql(format!("ALTER TABLE {t} ENABLE TRIGGER USER")))
                .await
                .map_err(err)?;
        }
        self.conn.execute("COMMIT").await.map_err(err)?;
        Ok(self.summary)
    }

    /// The restore's transaction, for changes after the rows are loaded.
    pub fn conn(&mut self) -> &mut PgConnection {
        &mut self.conn
    }

    /// Gives up: nothing is kept.
    pub async fn abandon(mut self) {
        let _ = self.conn.execute("ROLLBACK").await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_quoted() {
        assert_eq!(ident("runs"), "\"runs\"");
        assert_eq!(ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(qualified("public", "x"), "\"public\".\"x\"");
    }
}
