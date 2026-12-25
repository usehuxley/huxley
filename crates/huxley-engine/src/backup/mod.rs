//! System backups (sc-311, ADR-145): the database and stored files,
//! encrypted on the server with age to public keys the owners hold, and
//! uploaded to a storage integration's bucket on a schedule.
//!
//! - **Settings** are one row (`system_backup_settings`), changed with
//!   `platform:backup:manage`.
//! - **Runs** (`system_backups`) are queued by the schedule or by Back Up
//!   Now, and run one at a time by a scheduler process ([`run_scheduler`]).
//!   A running backup's heartbeat stops if its process dies; another then
//!   marks it failed.
//! - **The file** ([`archive`]) is a gzipped tar, encrypted as it's
//!   written and uploaded in parts ([`upload`]), so a backup never sits in
//!   memory or on disk. Old backups past the retention are deleted after
//!   a successful one.
//! - **Restoring** ([`restore`]) is `huxley backup restore`.

pub mod archive;
pub mod dump;
mod upload;

use std::io::Read;
use std::time::Duration;

use bytes::Bytes;
use huxley_core::{RequestContext, Via};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use huxley_db::{OrgScope, begin_scoped};
use huxley_storage::Storage;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{Engine, EngineError, EngineResult};
use archive::{Manifest, Piece, Summary};
pub use dump::RestoreOptions;

/// The event a finished backup emits, for workflows.
pub const SUCCEEDED_EVENT: &str = "backup.succeeded";
pub const FAILED_EVENT: &str = "backup.failed";
/// How often the scheduler looks for due backups.
const TICK: Duration = Duration::from_secs(20);
/// A running backup whose heartbeat is older than this has stopped.
const STALE_SECS: f64 = 180.0;
const HEARTBEAT: Duration = Duration::from_secs(30);
/// Public keys at most.
const MAX_RECIPIENTS: usize = 10;
/// Files are read in chunks of this.
const FILE_CHUNK: usize = 4 * 1024 * 1024;

/// Backup settings (Settings → Backups).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupSettings)]
pub struct Settings {
    /// Back up on the schedule.
    pub enabled: bool,
    /// The storage integration (ADR-142) backups go to, at the root
    /// organization.
    pub integration_id: Option<Uuid>,
    /// Its connection: the root organization's own.
    pub connection_id: Option<Uuid>,
    /// The bucket or container; none: the integration's default.
    #[serde(default)]
    pub bucket: Option<String>,
    /// Key prefix, such as `huxley-backups/`.
    #[serde(default)]
    pub prefix: String,
    /// age public keys (`age1pq1…` post-quantum, or `age1…`): anyone with
    /// one of the matching private keys can restore. Huxley never has them.
    #[serde(default)]
    pub recipients: Vec<String>,
    /// Back up stored files (attachments, receipts, inbound email, large
    /// workflow data) too.
    pub include_files: bool,
    /// Five-field cron, such as `0 2 * * *` (02:00 every day).
    pub schedule: String,
    /// IANA time zone the schedule is in.
    pub timezone: String,
    /// Keep this many backups.
    pub keep_count: i32,
    /// And none older than this many days (none: no age limit).
    #[serde(default)]
    pub keep_days: Option<i32>,
}

/// A backup, queued, running or finished.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupRun)]
pub struct Run {
    pub id: Uuid,
    /// `schedule` or `manual`.
    pub trigger: String,
    pub requested_by: Option<Uuid>,
    /// `queued`, `running`, `succeeded` or `failed`.
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub queued_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    pub bucket: Option<String>,
    pub object_key: Option<String>,
    /// Bytes uploaded (compressed and encrypted).
    pub size_bytes: Option<i64>,
    pub tables: Option<i32>,
    pub rows: Option<i64>,
    pub files: Option<i32>,
    pub file_bytes: Option<i64>,
    /// Old backups deleted after this one.
    pub pruned: Option<i32>,
    pub error: Option<String>,
}

const RUN_COLUMNS: &str = "id, trigger, requested_by, status, queued_at, started_at, finished_at, \
     bucket, object_key, size_bytes, tables, rows, files, file_bytes, pruned, error";

/// Settings and where backups stand.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupState)]
pub struct State {
    pub settings: Settings,
    /// When the schedule next backs up (none: off).
    #[serde(with = "time::serde::rfc3339::option")]
    pub next_run_at: Option<OffsetDateTime>,
    /// The backup queued or running, if any.
    pub active: Option<Run>,
    pub last_success: Option<Run>,
    pub last_failure: Option<Run>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Where backups can go: the root organization's storage integrations
    /// and their connections.
    pub destinations: Vec<Destination>,
}

/// A storage integration backups can go to.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupDestination)]
pub struct Destination {
    pub integration_id: Uuid,
    pub name: String,
    /// `s3` or `azure_blob`.
    pub provider: String,
    pub default_bucket: Option<String>,
    pub connections: Vec<DestinationConnection>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupDestinationConnection)]
pub struct DestinationConnection {
    pub id: Uuid,
    pub name: String,
}

async fn destinations(conn: &mut PgConnection) -> EngineResult<Vec<Destination>> {
    let root = root_org(conn).await?;
    let rows: Vec<(Uuid, String, Json)> = sqlx::query_as(
        "SELECT i.id, i.name, v.definition FROM integrations i \
           JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
          WHERE i.org_id = $1 AND v.source_format = $2 ORDER BY lower(i.name)",
    )
    .bind(root)
    .bind(huxley_integrations::storage::SOURCE_FORMAT)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (id, name, definition) in rows {
        let connections: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, name FROM connections WHERE integration_id = $1 AND org_id = $2 ORDER BY lower(name)",
        )
        .bind(id)
        .bind(root)
        .fetch_all(&mut *conn)
        .await?;
        out.push(Destination {
            integration_id: id,
            name,
            provider: definition["storage"]["provider"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            default_bucket: definition["storage"]["bucket"]
                .as_str()
                .filter(|b| !b.is_empty())
                .map(str::to_owned),
            connections: connections
                .into_iter()
                .map(|(id, name)| DestinationConnection { id, name })
                .collect(),
        });
    }
    Ok(out)
}

type SettingsRow = (
    bool,
    Option<Uuid>,
    Option<Uuid>,
    Option<String>,
    String,
    Vec<String>,
    bool,
    String,
    String,
    i32,
    Option<i32>,
    Option<OffsetDateTime>,
    OffsetDateTime,
);

async fn read_settings(
    conn: &mut PgConnection,
) -> EngineResult<(Settings, Option<OffsetDateTime>, OffsetDateTime)> {
    let r: SettingsRow = sqlx::query_as(
        "SELECT enabled, integration_id, connection_id, bucket, prefix, recipients, include_files, \
                schedule, timezone, keep_count, keep_days, next_run_at, updated_at \
           FROM system_backup_settings WHERE id",
    )
    .fetch_one(conn)
    .await?;
    Ok((
        Settings {
            enabled: r.0,
            integration_id: r.1,
            connection_id: r.2,
            bucket: r.3,
            prefix: r.4,
            recipients: r.5,
            include_files: r.6,
            schedule: r.7,
            timezone: r.8,
            keep_count: r.9,
            keep_days: r.10,
        },
        r.11,
        r.12,
    ))
}

async fn one_run(conn: &mut PgConnection, filter: &str) -> EngineResult<Option<Run>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLUMNS} FROM system_backups WHERE {filter} \
          ORDER BY coalesce(finished_at, queued_at) DESC LIMIT 1"
    )))
    .fetch_optional(conn)
    .await?)
}

/// The settings and where backups stand. System scope.
pub async fn get(conn: &mut PgConnection) -> EngineResult<State> {
    let (settings, next_run_at, updated_at) = read_settings(conn).await?;
    Ok(State {
        next_run_at: next_run_at.filter(|_| settings.enabled),
        settings,
        active: one_run(conn, "status IN ('queued', 'running')").await?,
        last_success: one_run(conn, "status = 'succeeded'").await?,
        last_failure: one_run(conn, "status = 'failed'").await?,
        updated_at,
        destinations: destinations(conn).await?,
    })
}

/// Recent backups, newest first. System scope.
pub async fn runs(conn: &mut PgConnection, limit: i64) -> EngineResult<Vec<Run>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLUMNS} FROM system_backups ORDER BY queued_at DESC LIMIT $1"
    )))
    .bind(limit.clamp(1, 500))
    .fetch_all(conn)
    .await?)
}

fn invalid(field: &str, message: impl std::fmt::Display) -> EngineError {
    EngineError::Invalid(format!("{field}: {message}"))
}

fn to_jiff(t: OffsetDateTime) -> Option<jiff::Timestamp> {
    jiff::Timestamp::from_second(t.unix_timestamp()).ok()
}

/// When `schedule` (cron, in `timezone`) next fires after `after`.
pub fn next_after(schedule: &str, timezone: &str, after: OffsetDateTime) -> Option<OffsetDateTime> {
    let cron = huxley_hwf::cron::Cron::parse(schedule).ok()?;
    let zone = huxley_hwf::cron::time_zone(timezone)?;
    let next = cron.next_after(to_jiff(after)?, &zone)?;
    OffsetDateTime::from_unix_timestamp(next.as_second()).ok()
}

/// The prefix, tidied: no leading `/`, ending in one unless empty.
fn tidy_prefix(prefix: &str) -> Result<String, String> {
    let p = prefix.trim().trim_start_matches('/');
    if p.len() > 512 {
        return Err("at most 512 characters".into());
    }
    if p.split('/').any(|s| s == "." || s == "..") || p.chars().any(char::is_control) {
        return Err("a plain folder path, such as huxley-backups/".into());
    }
    Ok(if p.is_empty() || p.ends_with('/') {
        p.to_owned()
    } else {
        format!("{p}/")
    })
}

/// The root organization's id.
pub async fn root_org(conn: &mut PgConnection) -> EngineResult<Uuid> {
    sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL ORDER BY id LIMIT 1")
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| EngineError::Invalid("organization: there's no root organization".into()))
}

/// The keys of a storage integration and connection at the root (checked).
async fn destination(
    conn: &mut PgConnection,
    integration_id: Uuid,
    connection_id: Uuid,
) -> EngineResult<(String, String, Option<String>)> {
    let root = root_org(conn).await?;
    let found: Option<(String, Uuid, String, Json)> = sqlx::query_as(
        "SELECT i.key, i.org_id, v.source_format, v.definition FROM integrations i \
           JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
          WHERE i.id = $1",
    )
    .bind(integration_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((key, org, format, definition)) = found else {
        return Err(invalid("integrationId", "no such integration"));
    };
    if format != huxley_integrations::storage::SOURCE_FORMAT || org != root {
        return Err(invalid(
            "integrationId",
            "choose a storage integration of the root organization",
        ));
    }
    let connection: Option<(String, Uuid)> =
        sqlx::query_as("SELECT key, org_id FROM connections WHERE id = $1 AND integration_id = $2")
            .bind(connection_id)
            .bind(integration_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some((connection, connection_org)) = connection else {
        return Err(invalid(
            "connectionId",
            "not a connection of that integration",
        ));
    };
    if connection_org != root {
        return Err(invalid(
            "connectionId",
            "choose a connection of the root organization",
        ));
    }
    let default_bucket = definition["storage"]["bucket"]
        .as_str()
        .map(str::to_owned)
        .filter(|b| !b.is_empty());
    Ok((key, connection, default_bucket))
}

/// Checks and saves the settings, and when the schedule next runs.
/// System scope.
#[allow(clippy::too_many_lines)] // one check after another
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &Settings,
) -> EngineResult<State> {
    let mut s = s.clone();
    s.prefix = tidy_prefix(&s.prefix).map_err(|m| invalid("prefix", m))?;
    s.bucket = s
        .bucket
        .map(|b| b.trim().to_owned())
        .filter(|b| !b.is_empty());
    s.recipients = s
        .recipients
        .iter()
        .flat_map(|r| r.lines())
        .map(str::trim)
        .filter(|r| !r.is_empty() && !r.starts_with('#'))
        .map(str::to_owned)
        .collect();
    s.recipients.dedup();
    if s.recipients.len() > MAX_RECIPIENTS {
        return Err(invalid(
            "recipients",
            format!("at most {MAX_RECIPIENTS} keys"),
        ));
    }
    if s.recipients.iter().any(|r| r.starts_with("AGE-SECRET-KEY")) {
        return Err(invalid(
            "recipients",
            "that's a private key: paste the public key (age1…) and keep the private key offline",
        ));
    }
    if s.enabled || !s.recipients.is_empty() {
        archive::check_recipients(&s.recipients).map_err(|m| invalid("recipients", m))?;
    }
    s.schedule = s.schedule.split_whitespace().collect::<Vec<_>>().join(" ");
    huxley_hwf::cron::Cron::parse(&s.schedule).map_err(|m| invalid("schedule", m))?;
    if huxley_hwf::cron::time_zone(&s.timezone).is_none() {
        return Err(invalid(
            "timezone",
            "an IANA time zone, such as Europe/London",
        ));
    }
    if !(1..=1000).contains(&s.keep_count) {
        return Err(invalid("keepCount", "from 1 to 1000"));
    }
    if s.keep_days.is_some_and(|d| !(1..=3650).contains(&d)) {
        return Err(invalid("keepDays", "from 1 to 3650 days, or none"));
    }
    match (s.integration_id, s.connection_id) {
        (Some(i), Some(c)) => {
            let (_, _, default_bucket) = destination(conn, i, c).await?;
            if s.bucket.is_none() && default_bucket.is_none() {
                return Err(invalid(
                    "bucket",
                    "the integration has no default bucket: name one",
                ));
            }
        }
        (None, None) if !s.enabled => {}
        (None, _) => return Err(invalid("integrationId", "choose where backups go")),
        (_, None) => return Err(invalid("connectionId", "choose a connection")),
    }
    let next = next_after(&s.schedule, &s.timezone, OffsetDateTime::now_utc());
    sqlx::query(
        "UPDATE system_backup_settings SET enabled = $1, integration_id = $2, connection_id = $3, \
                bucket = $4, prefix = $5, recipients = $6, include_files = $7, schedule = $8, \
                timezone = $9, keep_count = $10, keep_days = $11, next_run_at = $12, \
                updated_by = $13, updated_at = now() WHERE id",
    )
    .bind(s.enabled)
    .bind(s.integration_id)
    .bind(s.connection_id)
    .bind(&s.bucket)
    .bind(&s.prefix)
    .bind(&s.recipients)
    .bind(s.include_files)
    .bind(&s.schedule)
    .bind(&s.timezone)
    .bind(s.keep_count)
    .bind(s.keep_days)
    .bind(next)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("backup.settings_changed").details(json!({
            "enabled": s.enabled,
            "integrationId": s.integration_id,
            "connectionId": s.connection_id,
            "bucket": s.bucket,
            "prefix": s.prefix,
            "recipients": s.recipients,
            "includeFiles": s.include_files,
            "schedule": s.schedule,
            "timezone": s.timezone,
            "keepCount": s.keep_count,
            "keepDays": s.keep_days,
        })),
    )
    .await?;
    get(conn).await
}

/// Queues a backup now (Back Up Now). `None` when one is queued or running
/// already. System scope.
pub async fn request(conn: &mut PgConnection, ctx: &RequestContext) -> EngineResult<Option<Run>> {
    let (settings, _, _) = read_settings(conn).await?;
    if settings.integration_id.is_none() || settings.recipients.is_empty() {
        return Err(invalid(
            "settings",
            "choose where backups go and add a public key first",
        ));
    }
    let id = huxley_core::new_id();
    let inserted = sqlx::query(
        "INSERT INTO system_backups (id, trigger, requested_by) VALUES ($1, 'manual', $2) \
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Ok(None);
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("backup.requested").target("backup", id),
    )
    .await?;
    one_run(conn, &format!("id = '{id}'")).await
}

/// What a finished backup made.
#[derive(Debug, Default)]
struct Outcome {
    bucket: String,
    key: String,
    size: u64,
    summary: Summary,
    pruned: u32,
}

/// The file name for a backup made at `at`.
pub fn file_name(at: OffsetDateTime) -> String {
    let at = at.to_offset(time::UtcOffset::UTC);
    format!(
        "huxley-backup-{:04}{:02}{:02}T{:02}{:02}{:02}Z.tar.gz.age",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

/// When a backup's file was made, from its name.
fn made_at(name: &str) -> Option<OffsetDateTime> {
    let stamp = name
        .strip_prefix("huxley-backup-")?
        .strip_suffix(".tar.gz.age")?;
    let format = time::macros::format_description!("[year][month][day]T[hour][minute][second]Z");
    time::PrimitiveDateTime::parse(stamp, &format)
        .ok()
        .map(time::PrimitiveDateTime::assume_utc)
}

/// The backups to delete from `names` (file names under the prefix):
/// past the newest `keep`, or older than `days`, but never the newest.
fn to_prune(names: &[String], keep: usize, days: Option<i32>, now: OffsetDateTime) -> Vec<String> {
    let mut dated: Vec<(OffsetDateTime, &String)> = names
        .iter()
        .filter_map(|n| made_at(n).map(|t| (t, n)))
        .collect();
    dated.sort_by(|a, b| b.cmp(a));
    dated
        .iter()
        .enumerate()
        .filter(|(i, (t, _))| {
            *i > 0
                && (*i >= keep
                    || days.is_some_and(|d| *t < now - time::Duration::days(i64::from(d))))
        })
        .map(|(_, (_, n))| (*n).clone())
        .collect()
}

/// Streams stored files into the archive.
async fn send_files(
    storage: &Storage,
    pieces: &mpsc::Sender<Piece>,
    summary: &mut Summary,
) -> Result<(), String> {
    let stopped = |_| "the archive stopped".to_owned();
    let files = storage
        .list_files()
        .await
        .map_err(|e| format!("listing stored files: {e}"))?;
    for (key, _) in files {
        if key.starts_with("_huxley/") {
            continue;
        }
        let (size, mut stream) = match storage.get_stream(&key).await {
            Ok(found) => found,
            // Deleted since it was listed.
            Err(huxley_storage::StorageError::NotFound) => continue,
            Err(e) => return Err(format!("reading {key}: {e}")),
        };
        pieces
            .send(Piece::File {
                path: format!("files/{key}"),
                size,
            })
            .await
            .map_err(stopped)?;
        let mut sent = 0u64;
        while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
            let chunk = chunk.map_err(|e| format!("reading {key}: {e}"))?;
            for part in chunk.chunks(FILE_CHUNK) {
                sent += part.len() as u64;
                pieces
                    .send(Piece::Data(Bytes::copy_from_slice(part)))
                    .await
                    .map_err(stopped)?;
            }
        }
        if sent != size {
            return Err(format!("{key} changed while it was read"));
        }
        summary.files += 1;
        summary.file_bytes += size;
    }
    Ok(())
}

/// Writes a whole backup archive to `out`: the database from `owner`, and
/// with `storage`, its files. Returns the manifest and summary. The
/// archive's bytes go to `out` as they're made; an `Err` is sent on it if
/// the archive fails, so whoever reads it never takes a partial archive
/// for a whole one.
pub async fn write_archive(
    owner: &PgPool,
    storage: Option<&Storage>,
    recipients: Vec<String>,
    out: mpsc::Sender<Result<Bytes, String>>,
) -> Result<(Manifest, Summary, u64), String> {
    let (piece_tx, piece_rx) = mpsc::channel::<Piece>(4);
    let failed_out = out.clone();
    let writer = tokio::task::spawn_blocking(move || {
        let result = archive::write(piece_rx, &recipients, out);
        if let Err(e) = &result {
            let _ = failed_out.blocking_send(Err(e.clone()));
        }
        result
    });
    let manifest = Manifest {
        format: archive::FORMAT,
        huxley_version: env!("CARGO_PKG_VERSION").to_owned(),
        created_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .unwrap_or_default(),
        postgres_version: String::new(),
        migrations: Vec::new(),
        tables: Vec::new(),
        partitions: Vec::new(),
        sequences: Vec::new(),
        files: storage.is_some(),
        storage: storage.map(|s| s.describe().to_owned()).unwrap_or_default(),
    };
    let produced = async {
        let (manifest, mut summary) = dump::export(owner, &piece_tx, manifest).await?;
        if let Some(storage) = storage {
            send_files(storage, &piece_tx, &mut summary).await?;
        }
        let end = serde_json::to_vec_pretty(&summary).map_err(|e| e.to_string())?;
        dump::send_entry(&piece_tx, archive::END.into(), Bytes::from(end)).await?;
        Ok::<_, String>((manifest, summary))
    }
    .await;
    if let Err(e) = &produced {
        let _ = piece_tx.send(Piece::Abort(e.clone())).await;
    }
    drop(piece_tx);
    let written = writer.await.map_err(|e| e.to_string())?;
    let (manifest, summary) = produced?;
    Ok((manifest, summary, written?))
}

impl Engine {
    /// Runs one claimed backup to the end.
    async fn back_up(
        &self,
        owner: &PgPool,
        storage: &Storage,
        settings: &Settings,
    ) -> Result<Outcome, String> {
        let (Some(integration_id), Some(connection_id)) =
            (settings.integration_id, settings.connection_id)
        else {
            return Err("no destination is chosen".into());
        };
        if settings.recipients.is_empty() {
            return Err("no public key to encrypt to".into());
        }
        let internal = |e: &dyn std::fmt::Display| e.to_string();
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        let root = root_org(&mut tx).await.map_err(|e| internal(&e))?;
        let (integration, connection, default_bucket) =
            destination(&mut tx, integration_id, connection_id)
                .await
                .map_err(|e| internal(&e))?;
        tx.commit().await.map_err(|e| internal(&e))?;
        let target = match self
            .storage_target(None, root, &integration, Some(&connection))
            .await
            .map_err(|e| internal(&e))?
        {
            Ok(target) => target,
            Err(failure) => {
                return Err(failure["message"]
                    .as_str()
                    .map_or_else(|| failure.to_string(), str::to_owned));
            }
        };
        let Some(bucket) = settings.bucket.clone().or(default_bucket) else {
            return Err("no bucket is chosen".into());
        };
        let key = format!(
            "{}{}",
            settings.prefix,
            file_name(OffsetDateTime::now_utc())
        );
        let (out_tx, out_rx) = mpsc::channel::<Result<Bytes, String>>(4);
        // An archive that fails sends its error down `out`: the upload
        // stops there and never completes a partial file.
        let uploading = upload::upload(
            &self.egress,
            &target,
            &bucket,
            &key,
            "application/octet-stream",
            out_rx,
        );
        let files = settings.include_files.then_some(storage);
        let writing = write_archive(owner, files, settings.recipients.clone(), out_tx);
        let (written, uploaded) = tokio::join!(writing, uploading);
        if let Err(e) = &written {
            return Err(e.clone());
        }
        if let Err(e) = &uploaded {
            return Err(format!("uploading: {e}"));
        }
        let (_, summary, _) = written?;
        let size = uploaded?;
        let pruned = self
            .prune(&target, &bucket, settings)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "deleting old backups failed");
                0
            });
        Ok(Outcome {
            bucket,
            key,
            size,
            summary,
            pruned,
        })
    }

    /// Deletes backups past the retention. Returns how many.
    async fn prune(
        &self,
        target: &crate::storage::Target,
        bucket: &str,
        settings: &Settings,
    ) -> Result<u32, String> {
        let mut names = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let listed = crate::storage::run(
                &self.egress,
                target,
                "storage.list",
                &json!({ "bucket": bucket, "prefix": settings.prefix, "delimiter": "/",
                         "limit": 10_000, "cursor": cursor }),
            )
            .await
            .map_err(|e| e.to_string())?;
            for o in listed["objects"].as_array().into_iter().flatten() {
                if let Some(name) = o["key"]
                    .as_str()
                    .and_then(|k| k.strip_prefix(settings.prefix.as_str()))
                {
                    names.push(name.to_owned());
                }
            }
            match listed["cursor"].as_str() {
                Some(c) if listed["truncated"] == true => cursor = Some(c.to_owned()),
                _ => break,
            }
        }
        let doomed = to_prune(
            &names,
            usize::try_from(settings.keep_count).unwrap_or(1),
            settings.keep_days,
            OffsetDateTime::now_utc(),
        );
        let mut deleted = 0;
        for name in doomed {
            let key = format!("{}{name}", settings.prefix);
            crate::storage::run(
                &self.egress,
                target,
                "storage.delete",
                &json!({ "bucket": bucket, "key": key }),
            )
            .await
            .map_err(|e| e.to_string())?;
            deleted += 1;
        }
        Ok(deleted)
    }

    /// Runs a claimed backup and records how it went.
    pub async fn run_backup(
        &self,
        owner: &PgPool,
        storage: &Storage,
        run_id: Uuid,
    ) -> EngineResult<Run> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let (settings, _, _) = read_settings(&mut tx).await?;
        tx.commit().await?;
        let beat = CancellationToken::new();
        let heartbeat = {
            let (db, beat) = (self.db().clone(), beat.clone());
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        () = beat.cancelled() => return,
                        () = tokio::time::sleep(HEARTBEAT) => {}
                    }
                    if let Ok(mut tx) = begin_scoped(&db, &OrgScope::System).await {
                        let _ = sqlx::query(
                            "UPDATE system_backups SET heartbeat_at = now() WHERE id = $1 AND status = 'running'",
                        )
                        .bind(run_id)
                        .execute(&mut *tx)
                        .await;
                        let _ = tx.commit().await;
                    }
                }
            })
        };
        let started = std::time::Instant::now();
        let outcome = self.back_up(owner, storage, &settings).await;
        beat.cancel();
        let _ = heartbeat.await;
        self.record_backup(run_id, outcome, started.elapsed()).await
    }

    async fn record_backup(
        &self,
        run_id: Uuid,
        outcome: Result<Outcome, String>,
        took: Duration,
    ) -> EngineResult<Run> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let root = root_org(&mut tx).await?;
        let ctx = RequestContext::system(Via::System);
        match &outcome {
            Ok(o) => {
                sqlx::query(
                    "UPDATE system_backups SET status = 'succeeded', finished_at = now(), bucket = $2, \
                            object_key = $3, size_bytes = $4, tables = $5, rows = $6, files = $7, \
                            file_bytes = $8, pruned = $9, error = NULL WHERE id = $1",
                )
                .bind(run_id)
                .bind(&o.bucket)
                .bind(&o.key)
                .bind(i64::try_from(o.size).unwrap_or(i64::MAX))
                .bind(i32::try_from(o.summary.tables).unwrap_or(i32::MAX))
                .bind(i64::try_from(o.summary.rows).unwrap_or(i64::MAX))
                .bind(i32::try_from(o.summary.files).unwrap_or(i32::MAX))
                .bind(i64::try_from(o.summary.file_bytes).unwrap_or(i64::MAX))
                .bind(i32::try_from(o.pruned).unwrap_or(i32::MAX))
                .execute(&mut *tx)
                .await?;
                let details = json!({
                    "bucket": o.bucket, "key": o.key, "sizeBytes": o.size,
                    "tables": o.summary.tables, "rows": o.summary.rows,
                    "files": o.summary.files, "fileBytes": o.summary.file_bytes,
                    "pruned": o.pruned, "seconds": took.as_secs(),
                });
                audit::record(
                    &mut tx,
                    &ctx,
                    AuditRecord::new("backup.succeeded")
                        .org(root)
                        .target("backup", run_id)
                        .details(details.clone()),
                )
                .await?;
                outbox::emit(
                    &mut tx,
                    DomainEvent {
                        event_type: SUCCEEDED_EVENT,
                        org_id: Some(root),
                        subject_type: "backup",
                        subject_id: run_id,
                        payload: details,
                    },
                )
                .await?;
                tracing::info!(%run_id, key = %o.key, size = o.size, seconds = took.as_secs(), "backup done");
            }
            Err(e) => {
                let message: String = e.chars().take(2000).collect();
                sqlx::query(
                    "UPDATE system_backups SET status = 'failed', finished_at = now(), error = $2 WHERE id = $1",
                )
                .bind(run_id)
                .bind(&message)
                .execute(&mut *tx)
                .await?;
                fail_notice(&mut tx, root, run_id, &message).await?;
                tracing::error!(%run_id, error = %message, "backup failed");
            }
        }
        let run = one_run(&mut tx, &format!("id = '{run_id}'"))
            .await?
            .ok_or_else(|| EngineError::Document("the backup row went away".into()))?;
        tx.commit().await?;
        Ok(run)
    }
}

/// Tells the people who manage backups, audits, and emits the event.
async fn fail_notice(
    conn: &mut PgConnection,
    root: Uuid,
    run_id: Uuid,
    message: &str,
) -> EngineResult<()> {
    let ctx = RequestContext::system(Via::System);
    audit::record(
        conn,
        &ctx,
        AuditRecord::new("backup.failed")
            .org(root)
            .target("backup", run_id)
            .details(json!({ "error": message })),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: FAILED_EVENT,
            org_id: Some(root),
            subject_type: "backup",
            subject_id: run_id,
            payload: json!({ "backupId": run_id, "error": message }),
        },
    )
    .await?;
    let people = huxley_authz::holders(conn, huxley_authz::permissions::BACKUP_MANAGE, root)
        .await
        .map_err(|e| EngineError::Document(e.to_string()))?;
    for user_id in people {
        huxley_notify::notify(
            conn,
            huxley_notify::Notice {
                user_id,
                kind: huxley_notify::kinds::BACKUP_FAILED,
                title: "A system backup failed",
                body: message,
                link: Some("/settings/backups"),
            },
        )
        .await
        .map_err(|e| EngineError::Document(e.to_string()))?;
    }
    Ok(())
}

/// One pass of the scheduler: fails backups whose process stopped, queues
/// the scheduled one when it's due, and claims the next queued backup.
async fn tick(engine: &Engine) -> EngineResult<Option<Uuid>> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let stale: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE system_backups SET status = 'failed', finished_at = now(), \
                error = 'interrupted: the server running it stopped' \
          WHERE status = 'running' AND heartbeat_at < now() - make_interval(secs => $1) RETURNING id",
    )
    .bind(STALE_SECS)
    .fetch_all(&mut *tx)
    .await?;
    if !stale.is_empty() {
        let root = root_org(&mut tx).await?;
        for id in stale {
            fail_notice(
                &mut tx,
                root,
                id,
                "interrupted: the server running it stopped",
            )
            .await?;
        }
    }
    let (enabled, schedule, timezone, next_run_at): (bool, String, String, Option<OffsetDateTime>) =
        sqlx::query_as(
            "SELECT enabled, schedule, timezone, next_run_at FROM system_backup_settings WHERE id FOR UPDATE",
        )
        .fetch_one(&mut *tx)
        .await?;
    let settings = (enabled, schedule, timezone);
    let now = OffsetDateTime::now_utc();
    if settings.0 {
        match next_run_at {
            Some(due) if due <= now => {
                sqlx::query(
                    "INSERT INTO system_backups (id, trigger, scheduled_for) VALUES ($1, 'schedule', $2) \
                     ON CONFLICT DO NOTHING",
                )
                .bind(huxley_core::new_id())
                .bind(due)
                .execute(&mut *tx)
                .await?;
                // Missed times (the scheduler was down) back up once.
                sqlx::query("UPDATE system_backup_settings SET next_run_at = $1 WHERE id")
                    .bind(next_after(&settings.1, &settings.2, now))
                    .execute(&mut *tx)
                    .await?;
            }
            None => {
                sqlx::query("UPDATE system_backup_settings SET next_run_at = $1 WHERE id")
                    .bind(next_after(&settings.1, &settings.2, now))
                    .execute(&mut *tx)
                    .await?;
            }
            Some(_) => {}
        }
    }
    let claimed: Option<Uuid> = sqlx::query_scalar(
        "UPDATE system_backups SET status = 'running', started_at = now(), heartbeat_at = now() \
          WHERE id = (SELECT id FROM system_backups WHERE status = 'queued' \
                       ORDER BY queued_at LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id",
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(claimed)
}

/// Runs backups when they're due or asked for, until `shutdown`. For the
/// scheduler role; `owner` is a pool that reads every table (the
/// database's owner), `storage` Huxley's own file storage.
pub async fn run_scheduler(
    engine: Engine,
    owner: PgPool,
    storage: Storage,
    shutdown: CancellationToken,
) {
    loop {
        match tick(&engine).await {
            Ok(Some(run_id)) => {
                tracing::info!(%run_id, "backing up");
                tokio::select! {
                    // A backup stopped by shutdown is marked failed by
                    // the next scheduler, when its heartbeat goes stale.
                    () = shutdown.cancelled() => return,
                    result = engine.run_backup(&owner, &storage, run_id) => {
                        if let Err(e) = result {
                            tracing::error!(error = %e, %run_id, "recording a backup failed");
                        }
                    }
                }
                continue;
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "checking for due backups failed"),
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(TICK) => {}
        }
    }
}

/// Queues a backup and runs it here (`huxley backup now`).
pub async fn back_up_now(engine: &Engine, owner: &PgPool, storage: &Storage) -> EngineResult<Run> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let ctx = RequestContext::system(Via::Cli);
    let queued = request(&mut tx, &ctx).await?;
    let Some(run) = queued else {
        return Err(EngineError::Invalid(
            "backup: one is queued or running already".into(),
        ));
    };
    sqlx::query(
        "UPDATE system_backups SET status = 'running', started_at = now(), heartbeat_at = now() WHERE id = $1",
    )
    .bind(run.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    engine.run_backup(owner, storage, run.id).await
}

/// What a restore put back.
#[derive(Debug, Clone)]
pub struct Restored {
    pub manifest: Manifest,
    pub summary: Summary,
}

/// Restores a backup read from `input`, decrypted with `identities`: the
/// database through `owner` (migrated to the backup's migration first)
/// and, with `storage`, the files. The database part commits only once
/// the whole archive has been read. `say` hears progress.
pub async fn restore(
    owner: &PgPool,
    storage: Option<&Storage>,
    input: Box<dyn Read + Send>,
    identities: Vec<Box<dyn age::Identity + Send + Sync>>,
    options: RestoreOptions,
    say: &(dyn Fn(String) + Sync),
) -> Result<Restored, String> {
    let (tx, mut rx) = mpsc::channel::<Piece>(8);
    let reader = tokio::task::spawn_blocking(move || {
        let result = archive::read(input, &identities, &tx);
        if let Err(e) = &result {
            let _ = tx.blocking_send(Piece::Abort(e.clone()));
        }
        result
    });
    let result = restore_from(owner, storage, &mut rx, options, say).await;
    drop(rx);
    let read = reader.await.map_err(|e| e.to_string())?;
    let restored = result?;
    read?;
    Ok(restored)
}

async fn whole(rx: &mut mpsc::Receiver<Piece>, size: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while (out.len() as u64) < size {
        match rx.recv().await {
            Some(Piece::Data(b)) => out.extend_from_slice(&b),
            Some(Piece::Abort(m)) => return Err(m),
            _ => return Err("the archive ended early".into()),
        }
    }
    Ok(out)
}

async fn restore_from(
    owner: &PgPool,
    storage: Option<&Storage>,
    rx: &mut mpsc::Receiver<Piece>,
    options: RestoreOptions,
    say: &(dyn Fn(String) + Sync),
) -> Result<Restored, String> {
    let manifest: Manifest = match rx.recv().await {
        Some(Piece::File { path, size }) if path == archive::MANIFEST => {
            serde_json::from_slice(&whole(rx, size).await?)
                .map_err(|e| format!("the manifest: {e}"))?
        }
        Some(Piece::Abort(m)) => return Err(m),
        _ => return Err("this isn't a Huxley backup: it has no manifest".into()),
    };
    say(format!(
        "Backup from {} (Huxley {}, PostgreSQL {}): {} tables.",
        manifest.created_at,
        manifest.huxley_version,
        manifest.postgres_version,
        manifest.tables.len()
    ));
    dump::prepare(owner, &manifest, options.replace).await?;
    say(format!(
        "Migrated to {}.",
        manifest.migrations.last().copied().unwrap_or_default()
    ));
    let mut loader = dump::Loader::begin(owner, manifest.clone()).await?;
    let outcome = async {
        let mut pending: Option<Piece> = None;
        let mut summary = Summary::default();
        let mut end: Option<Summary> = None;
        loop {
            let piece = match pending.take() {
                Some(p) => Some(p),
                None => rx.recv().await,
            };
            let Some(piece) = piece else { break };
            let (path, size) = match piece {
                Piece::File { path, size } => (path, size),
                Piece::Abort(m) => return Err(m),
                Piece::Data(_) => return Err("data outside an entry".into()),
            };
            if end.is_some() {
                return Err(format!("{path} comes after the end"));
            }
            if let Some(rest) = path.strip_prefix("db/") {
                let label = rest.split('/').next().unwrap_or_default().to_owned();
                pending = loader.load_table(&label, size, rx).await?;
            } else if let Some(key) = path.strip_prefix("files/") {
                match storage.filter(|_| options.files) {
                    Some(storage) => put_file(storage, key, size, rx).await?,
                    None => drop(whole_skip(rx, size).await?),
                }
                summary.files += 1;
                summary.file_bytes += size;
            } else if path == archive::END {
                end = Some(
                    serde_json::from_slice(&whole(rx, size).await?)
                        .map_err(|e| format!("the summary: {e}"))?,
                );
            } else {
                whole_skip(rx, size).await?;
            }
        }
        let Some(end) = end else {
            return Err("the archive ended early: it has no end".into());
        };
        Ok((end, summary))
    }
    .await;
    let (end, files) = match outcome {
        Ok(o) => o,
        Err(e) => {
            loader.abandon().await;
            return Err(e);
        }
    };
    if loader.summary.tables != end.tables || loader.summary.rows != end.rows {
        let message = format!(
            "the archive says {} tables and {} rows, but {} and {} were read",
            end.tables, end.rows, loader.summary.tables, loader.summary.rows
        );
        loader.abandon().await;
        return Err(message);
    }
    say(format!(
        "Loaded {} rows into {} tables; {} files ({} bytes). Checking foreign keys…",
        end.rows, end.tables, files.files, files.file_bytes
    ));
    let mut summary = loader.finish().await?;
    summary.files = files.files;
    summary.file_bytes = files.file_bytes;
    Ok(Restored { manifest, summary })
}

async fn whole_skip(rx: &mut mpsc::Receiver<Piece>, size: u64) -> Result<(), String> {
    let mut left = size;
    while left > 0 {
        match rx.recv().await {
            Some(Piece::Data(b)) => left = left.saturating_sub(b.len() as u64),
            Some(Piece::Abort(m)) => return Err(m),
            _ => return Err("the archive ended early".into()),
        }
    }
    Ok(())
}

async fn put_file(
    storage: &Storage,
    key: &str,
    size: u64,
    rx: &mut mpsc::Receiver<Piece>,
) -> Result<(), String> {
    let err = |e: huxley_storage::StorageError| format!("writing {key}: {e}");
    if size <= 8 * 1024 * 1024 {
        let bytes = whole(rx, size).await?;
        return storage.put(key, Bytes::from(bytes)).await.map_err(err);
    }
    let mut upload = storage.upload(key).await.map_err(err)?;
    let mut left = size;
    while left > 0 {
        match rx.recv().await {
            Some(Piece::Data(b)) => {
                left = left.saturating_sub(b.len() as u64);
                upload.write(&b).await.map_err(err)?;
            }
            Some(Piece::Abort(m)) => {
                upload.abort().await;
                return Err(m);
            }
            _ => {
                upload.abort().await;
                return Err("the archive ended early".into());
            }
        }
    }
    upload.finish().await.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn names_carry_their_time() {
        let at = datetime!(2026-12-24 02:00:05 UTC);
        let name = file_name(at);
        assert_eq!(name, "huxley-backup-20261224T020005Z.tar.gz.age");
        assert_eq!(made_at(&name), Some(at));
        assert_eq!(made_at("notes.txt"), None);
    }

    #[test]
    fn pruning_keeps_the_newest() {
        let now = datetime!(2026-12-24 03:00 UTC);
        let names: Vec<String> = (1..=5)
            .map(|d| file_name(datetime!(2026-12-20 02:00 UTC) + time::Duration::days(d - 1)))
            .chain(["readme.txt".to_owned()])
            .collect();
        // 20th … 24th: keep 3 → the 20th and 21st go.
        let gone = to_prune(&names, 3, None, now);
        assert_eq!(gone, [names[1].clone(), names[0].clone()]);
        // Also none older than 2 days (before the 22nd, 03:00): the 20th,
        // 21st and 22nd (02:00) go.
        assert_eq!(to_prune(&names, 10, Some(2), now).len(), 3);
        // The newest stays even when it's old.
        let old = vec![file_name(datetime!(2020-01-01 00:00 UTC))];
        assert_eq!(to_prune(&old, 1, Some(1), now), Vec::<String>::new());
    }

    #[test]
    fn prefixes_are_tidied() {
        assert_eq!(tidy_prefix("/backups").unwrap(), "backups/");
        assert_eq!(tidy_prefix("").unwrap(), "");
        assert_eq!(tidy_prefix("a/b/").unwrap(), "a/b/");
        assert!(tidy_prefix("a/../b").is_err());
    }

    #[test]
    fn schedules_run_next() {
        let at = datetime!(2026-12-24 01:30 UTC);
        assert_eq!(
            next_after("0 2 * * *", "UTC", at),
            Some(datetime!(2026-12-24 02:00 UTC))
        );
        assert_eq!(
            next_after("0 2 * * *", "Europe/Berlin", at),
            Some(datetime!(2026-12-25 01:00 UTC))
        );
        assert_eq!(next_after("nope", "UTC", at), None);
    }
}
