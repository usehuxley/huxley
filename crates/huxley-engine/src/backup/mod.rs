//! System backups (sc-311, ADR-145): the database and stored files,
//! encrypted on the server with age to public keys the owners hold, and
//! uploaded to storage integrations' buckets on a schedule.
//!
//! - **Settings** are one row (`system_backup_settings`) and the
//!   destinations (`system_backup_destinations`), changed with
//!   `platform:backup:manage`.
//! - **Runs** (`system_backups`) are queued by the schedule or by Back Up
//!   Now, and run one at a time by a scheduler process ([`run_scheduler`]).
//!   A running backup's heartbeat stops if its process dies; another then
//!   marks it failed.
//! - **The file** ([`archive`]) is a gzipped tar, encrypted as it's
//!   written and uploaded in parts ([`upload`]) to every destination at
//!   once, so a backup never sits in memory or on disk. Old backups past
//!   the retention are deleted after a successful one, destination by
//!   destination.
//! - **Files** are backed up whole every so often and otherwise only when
//!   changed ([`incremental`], sc-328).
//! - **Restoring** ([`restore`]) is `huxley backup restore`.

pub mod archive;
pub mod dump;
pub mod incremental;
pub mod keys;
pub mod replace;
pub mod source;
pub mod test_restore;
mod upload;

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io::Read;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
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
pub use dump::{RestoreOptions, SealKeys};
use incremental::{Indexed, Kind, Previous};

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
/// Destinations at most.
const MAX_DESTINATIONS: usize = 5;
/// Files are read in chunks of this.
const FILE_CHUNK: usize = 4 * 1024 * 1024;

/// Backup settings (Settings → Backups).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupSettings)]
#[allow(clippy::struct_excessive_bools)] // independent switches, each its own setting
pub struct Settings {
    /// Back up on the schedule.
    pub enabled: bool,
    /// Where backups go (sc-328: up to five): each backup is uploaded to
    /// every one.
    #[serde(default)]
    pub destinations: Vec<DestinationSetting>,
    /// age public keys (`age1pq1…` post-quantum, or `age1…`): anyone with
    /// one of the matching private keys can restore. Huxley never has them.
    #[serde(default)]
    pub recipients: Vec<String>,
    /// Back up stored files (attachments, receipts, inbound email, large
    /// workflow data) too.
    pub include_files: bool,
    /// Every this many backups has every stored file; those between have
    /// only the files changed since the backup before (1: always all).
    #[serde(default = "default_full_every")]
    pub full_every: i32,
    /// Five-field cron, such as `0 2 * * *` (02:00 every day).
    pub schedule: String,
    /// IANA time zone the schedule is in.
    pub timezone: String,
    /// Keep this many backups.
    pub keep_count: i32,
    /// And none older than this many days (none: no age limit).
    #[serde(default)]
    pub keep_days: Option<i32>,
    /// Restore the newest backup into a scratch database on
    /// `test_schedule`, to check it can be (sc-328). Backups are then
    /// encrypted to a key Huxley holds too ([`test_restore`]).
    #[serde(default)]
    pub test_restores: bool,
    /// Five-field cron for test restores, in `timezone`.
    #[serde(default = "default_test_schedule")]
    pub test_schedule: String,
    /// Put every data key in each backup, encrypted to `recipients`, so it
    /// restores with no key-encryption key of this instance's ([`keys`]).
    /// Whoever holds one of the private keys can then read every secret.
    #[serde(default)]
    pub include_keys: bool,
}

fn default_test_schedule() -> String {
    "0 4 * * 0".into()
}

const fn default_full_every() -> i32 {
    7
}

/// One place backups go: a storage integration (ADR-142) of the root
/// organization, one of its own connections, a bucket and a folder.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupDestinationSetting)]
pub struct DestinationSetting {
    /// Set once saved.
    #[serde(default)]
    pub id: Option<Uuid>,
    pub integration_id: Uuid,
    pub connection_id: Uuid,
    /// The bucket or container; none: the integration's default.
    #[serde(default)]
    pub bucket: Option<String>,
    /// Key prefix, such as `huxley-backups/`.
    #[serde(default)]
    pub prefix: String,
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
    /// `full` (every stored file) or `incremental` (the files changed since
    /// the backup before), once it's started.
    pub kind: Option<String>,
    /// The backup's file name, the same at every destination.
    pub file_name: Option<String>,
    /// The first destination's bucket and key.
    pub bucket: Option<String>,
    pub object_key: Option<String>,
    /// Bytes uploaded (compressed and encrypted), to each destination.
    pub size_bytes: Option<i64>,
    pub tables: Option<i32>,
    pub rows: Option<i64>,
    /// Files in this backup.
    pub files: Option<i32>,
    pub file_bytes: Option<i64>,
    /// Files unchanged since an earlier backup, which holds them.
    pub files_unchanged: Option<i32>,
    /// Old backups deleted after this one, at every destination.
    pub pruned: Option<i32>,
    pub error: Option<String>,
    /// How the upload to each destination went.
    #[sqlx(skip)]
    pub uploads: Vec<UploadOutcome>,
}

/// A backup's upload to one destination.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupUpload)]
pub struct UploadOutcome {
    pub destination_id: Uuid,
    /// `Integration · Connection`.
    pub destination: String,
    pub bucket: Option<String>,
    pub object_key: Option<String>,
    /// `succeeded` or `failed`.
    pub status: String,
    pub size_bytes: Option<i64>,
    pub pruned: Option<i32>,
    pub error: Option<String>,
}

const RUN_COLUMNS: &str = "id, trigger, requested_by, status, queued_at, started_at, finished_at, \
     kind, file_name, bucket, object_key, size_bytes, tables, rows, files, file_bytes, \
     files_unchanged, pruned, error";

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
    pub choices: Vec<Destination>,
    /// When the next test restore is (none: off).
    #[serde(with = "time::serde::rfc3339::option")]
    pub test_next_run_at: Option<OffsetDateTime>,
    /// The test restore queued or running, if any.
    pub active_test: Option<test_restore::TestRun>,
    /// The last test restore that finished.
    pub last_test: Option<test_restore::TestRun>,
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

async fn choices(conn: &mut PgConnection) -> EngineResult<Vec<Destination>> {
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
    Vec<String>,
    bool,
    i32,
    String,
    String,
    i32,
    Option<i32>,
    Option<OffsetDateTime>,
    OffsetDateTime,
    bool,
    String,
    bool,
);

async fn read_settings(
    conn: &mut PgConnection,
) -> EngineResult<(Settings, Option<OffsetDateTime>, OffsetDateTime)> {
    let r: SettingsRow = sqlx::query_as(
        "SELECT enabled, recipients, include_files, full_every, schedule, timezone, keep_count, \
                keep_days, next_run_at, updated_at, test_enabled, test_schedule, include_keys \
           FROM system_backup_settings WHERE id",
    )
    .fetch_one(&mut *conn)
    .await?;
    let destinations: Vec<(Uuid, Uuid, Uuid, Option<String>, String)> = sqlx::query_as(
        "SELECT id, integration_id, connection_id, bucket, prefix FROM system_backup_destinations \
          ORDER BY position, created_at",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok((
        Settings {
            enabled: r.0,
            destinations: destinations
                .into_iter()
                .map(|d| DestinationSetting {
                    id: Some(d.0),
                    integration_id: d.1,
                    connection_id: d.2,
                    bucket: d.3,
                    prefix: d.4,
                })
                .collect(),
            recipients: r.1,
            include_files: r.2,
            full_every: r.3,
            schedule: r.4,
            timezone: r.5,
            keep_count: r.6,
            keep_days: r.7,
            test_restores: r.10,
            test_schedule: r.11,
            include_keys: r.12,
        },
        r.8,
        r.9,
    ))
}

/// Fills in each run's uploads.
async fn with_uploads(conn: &mut PgConnection, mut runs: Vec<Run>) -> EngineResult<Vec<Run>> {
    if runs.is_empty() {
        return Ok(runs);
    }
    let ids: Vec<Uuid> = runs.iter().map(|r| r.id).collect();
    let rows: Vec<(Uuid, UploadOutcome)> = sqlx::query_as::<_, UploadRow>(
        "SELECT backup_id, destination_id, destination, bucket, object_key, status, size_bytes, \
                pruned, error \
           FROM system_backup_uploads WHERE backup_id = ANY($1) ORDER BY finished_at, destination",
    )
    .bind(&ids)
    .fetch_all(conn)
    .await?
    .into_iter()
    .map(UploadRow::split)
    .collect();
    for (backup, upload) in rows {
        if let Some(run) = runs.iter_mut().find(|r| r.id == backup) {
            run.uploads.push(upload);
        }
    }
    Ok(runs)
}

#[derive(sqlx::FromRow)]
struct UploadRow {
    backup_id: Uuid,
    #[sqlx(flatten)]
    upload: UploadOutcome,
}

impl UploadRow {
    fn split(self) -> (Uuid, UploadOutcome) {
        (self.backup_id, self.upload)
    }
}

async fn one_run(conn: &mut PgConnection, filter: &str) -> EngineResult<Option<Run>> {
    let run: Option<Run> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLUMNS} FROM system_backups WHERE {filter} \
          ORDER BY coalesce(finished_at, queued_at) DESC LIMIT 1"
    )))
    .fetch_optional(&mut *conn)
    .await?;
    Ok(with_uploads(conn, run.into_iter().collect()).await?.pop())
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
        choices: choices(conn).await?,
        test_next_run_at: test_restore::next_at(conn).await?,
        active_test: test_restore::one(conn, "status IN ('queued', 'running')").await?,
        last_test: test_restore::one(conn, "status IN ('succeeded', 'failed')").await?,
    })
}

/// Recent backups, newest first. System scope.
pub async fn runs(conn: &mut PgConnection, limit: i64) -> EngineResult<Vec<Run>> {
    let runs = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLUMNS} FROM system_backups ORDER BY queued_at DESC LIMIT $1"
    )))
    .bind(limit.clamp(1, 500))
    .fetch_all(&mut *conn)
    .await?;
    with_uploads(conn, runs).await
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
/// System scope. Changing the destinations, the public keys or whether
/// files are included makes the next backup a full one.
#[allow(clippy::too_many_lines)] // one check after another
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &Settings,
) -> EngineResult<State> {
    let (before, _, _) = read_settings(conn).await?;
    let mut s = s.clone();
    if s.destinations.len() > MAX_DESTINATIONS {
        return Err(invalid(
            "destinations",
            format!("at most {MAX_DESTINATIONS}"),
        ));
    }
    let mut places = BTreeSet::new();
    for (i, d) in s.destinations.iter_mut().enumerate() {
        let field = format!("destinations/{i}");
        d.prefix = tidy_prefix(&d.prefix).map_err(|m| invalid(&format!("{field}/prefix"), m))?;
        d.bucket = d
            .bucket
            .as_ref()
            .map(|b| b.trim().to_owned())
            .filter(|b| !b.is_empty());
        let (_, _, default_bucket) = destination(conn, d.integration_id, d.connection_id)
            .await
            .map_err(|e| match e {
                EngineError::Invalid(m) => EngineError::Invalid(format!("{field}/{m}")),
                other => other,
            })?;
        let Some(bucket) = d.bucket.clone().or(default_bucket) else {
            return Err(invalid(
                &format!("{field}/bucket"),
                "the integration has no default bucket: name one",
            ));
        };
        if !places.insert((d.integration_id, bucket, d.prefix.clone())) {
            return Err(invalid(
                &format!("{field}/prefix"),
                "another destination is the same bucket and folder",
            ));
        }
    }
    if s.enabled && s.destinations.is_empty() {
        return Err(invalid("destinations", "choose where backups go"));
    }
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
    if !(1..=100).contains(&s.full_every) {
        return Err(invalid("fullEvery", "from 1 to 100"));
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
    if s.test_restores && (s.destinations.is_empty() || s.recipients.is_empty()) {
        return Err(invalid(
            "testRestores",
            "choose where backups go and add a public key first",
        ));
    }
    s.test_schedule = s
        .test_schedule
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    huxley_hwf::cron::Cron::parse(&s.test_schedule).map_err(|m| invalid("testSchedule", m))?;
    let next = next_after(&s.schedule, &s.timezone, OffsetDateTime::now_utc());
    let test_next = s
        .test_restores
        .then(|| next_after(&s.test_schedule, &s.timezone, OffsetDateTime::now_utc()))
        .flatten();
    if before.include_keys != s.include_keys {
        audit::record(
            conn,
            ctx,
            AuditRecord::new("backup.keys_inclusion_changed")
                .details(json!({ "includeKeys": s.include_keys })),
        )
        .await?;
    }
    sqlx::query(
        "UPDATE system_backup_settings SET test_enabled = $1, test_schedule = $2, \
                test_next_run_at = $3, include_keys = $4, \
                test_recipient = CASE WHEN $1 THEN test_recipient END, \
                test_identity = CASE WHEN $1 THEN test_identity END WHERE id",
    )
    .bind(s.test_restores)
    .bind(&s.test_schedule)
    .bind(test_next)
    .bind(s.include_keys)
    .execute(&mut *conn)
    .await?;
    if !s.test_restores {
        // The key is gone: no backup so far can be tested.
        sqlx::query("UPDATE system_backups SET test_key = false WHERE test_key")
            .execute(&mut *conn)
            .await?;
    }
    sqlx::query(
        "UPDATE system_backup_settings SET enabled = $1, recipients = $2, include_files = $3, \
                full_every = $4, schedule = $5, timezone = $6, keep_count = $7, keep_days = $8, \
                next_run_at = $9, updated_by = $10, updated_at = now() WHERE id",
    )
    .bind(s.enabled)
    .bind(&s.recipients)
    .bind(s.include_files)
    .bind(s.full_every)
    .bind(&s.schedule)
    .bind(&s.timezone)
    .bind(s.keep_count)
    .bind(s.keep_days)
    .bind(next)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    // Destinations: kept ones keep their ids (their uploads' history).
    sqlx::query("DELETE FROM system_backup_destinations")
        .execute(&mut *conn)
        .await?;
    for (i, d) in s.destinations.iter_mut().enumerate() {
        let id =
            d.id.filter(|id| before.destinations.iter().any(|b| b.id == Some(*id)))
                .unwrap_or_else(huxley_core::new_id);
        sqlx::query(
            "INSERT INTO system_backup_destinations (id, position, integration_id, connection_id, bucket, prefix) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(i32::try_from(i).unwrap_or(i32::MAX))
        .bind(d.integration_id)
        .bind(d.connection_id)
        .bind(&d.bucket)
        .bind(&d.prefix)
        .execute(&mut *conn)
        .await?;
        d.id = Some(id);
    }
    let places_of = |x: &Settings| {
        x.destinations
            .iter()
            .map(|d| {
                (
                    d.integration_id,
                    d.connection_id,
                    d.bucket.clone(),
                    d.prefix.clone(),
                )
            })
            .collect::<BTreeSet<_>>()
    };
    if places_of(&before) != places_of(&s)
        || before.recipients != s.recipients
        || before.include_files != s.include_files
        || before.test_restores != s.test_restores
    {
        // A new destination or key can't use the backups before it: start
        // over with a full one.
        sqlx::query("DELETE FROM system_backup_files")
            .execute(&mut *conn)
            .await?;
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("backup.settings_changed").details(json!({
            "enabled": s.enabled,
            "destinations": s.destinations.iter().map(|d| json!({
                "integrationId": d.integration_id,
                "connectionId": d.connection_id,
                "bucket": d.bucket,
                "prefix": d.prefix,
            })).collect::<Vec<_>>(),
            "recipients": s.recipients,
            "includeFiles": s.include_files,
            "fullEvery": s.full_every,
            "schedule": s.schedule,
            "timezone": s.timezone,
            "keepCount": s.keep_count,
            "keepDays": s.keep_days,
            "testRestores": s.test_restores,
            "testSchedule": s.test_schedule,
            "includeKeys": s.include_keys,
        })),
    )
    .await?;
    get(conn).await
}

/// Queues a backup now (Back Up Now). `None` when one is queued or running
/// already. System scope.
pub async fn request(conn: &mut PgConnection, ctx: &RequestContext) -> EngineResult<Option<Run>> {
    let (settings, _, _) = read_settings(conn).await?;
    if settings.destinations.is_empty() || settings.recipients.is_empty() {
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

/// A destination, resolved for a backup.
struct Place {
    id: Uuid,
    label: String,
    target: crate::storage::Target,
    bucket: String,
    prefix: String,
}

/// What a backup made.
#[derive(Debug, Default)]
struct Outcome {
    kind: Kind,
    name: String,
    size: u64,
    summary: Summary,
    uploads: Vec<(Uuid, UploadOutcome)>,
    /// Every stored file and where it's held, for the next backup.
    index: Option<Vec<Indexed>>,
    /// Why it failed, if it did (some destinations may still have it).
    error: Option<String>,
    /// Encrypted to the test-restore key too.
    test_key: bool,
}

/// The last full backup's files, from `system_backup_files`.
type IndexRow = (String, i64, Option<OffsetDateTime>, Option<String>, String);

async fn previous_index(conn: &mut PgConnection) -> EngineResult<Previous> {
    let rows: Vec<IndexRow> =
        sqlx::query_as("SELECT key, size, modified, etag, held_in FROM system_backup_files")
            .fetch_all(conn)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(key, size, modified, etag, held_in)| {
            (
                key.clone(),
                Indexed {
                    key,
                    size: u64::try_from(size).unwrap_or_default(),
                    modified_ms: modified.map(|t| {
                        i64::try_from(t.unix_timestamp_nanos() / 1_000_000).unwrap_or_default()
                    }),
                    etag,
                    held_in,
                },
            )
        })
        .collect())
}

/// Incremental backups made since the last full one.
async fn since_full(conn: &mut PgConnection) -> EngineResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM system_backups \
          WHERE status = 'succeeded' AND kind = 'incremental' \
            AND finished_at > coalesce((SELECT max(finished_at) FROM system_backups \
                                         WHERE status = 'succeeded' AND kind = 'full'), '-infinity')",
    )
    .fetch_one(conn)
    .await?)
}

/// Replaces `system_backup_files` with `index`.
async fn save_index(conn: &mut PgConnection, index: &[Indexed]) -> EngineResult<()> {
    sqlx::query("DELETE FROM system_backup_files")
        .execute(&mut *conn)
        .await?;
    for chunk in index.chunks(5000) {
        let keys: Vec<&str> = chunk.iter().map(|f| f.key.as_str()).collect();
        let sizes: Vec<i64> = chunk
            .iter()
            .map(|f| i64::try_from(f.size).unwrap_or(i64::MAX))
            .collect();
        let modified: Vec<Option<OffsetDateTime>> = chunk
            .iter()
            .map(|f| {
                f.modified_ms.and_then(|ms| {
                    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
                })
            })
            .collect();
        let etags: Vec<Option<&str>> = chunk.iter().map(|f| f.etag.as_deref()).collect();
        let held: Vec<&str> = chunk.iter().map(|f| f.held_in.as_str()).collect();
        sqlx::query(
            "INSERT INTO system_backup_files (key, size, modified, etag, held_in) \
             SELECT * FROM unnest($1::text[], $2::bigint[], $3::timestamptz[], $4::text[], $5::text[])",
        )
        .bind(&keys)
        .bind(&sizes)
        .bind(&modified)
        .bind(&etags)
        .bind(&held)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Which stored files a backup takes, and how it records them.
#[derive(Debug, Clone, Copy)]
pub struct FilePlan<'a> {
    pub storage: &'a Storage,
    /// The previous backup's files: those unchanged since are left out
    /// (an incremental backup). None: every file goes in (a full one).
    pub previous: Option<&'a Previous>,
}

/// Streams stored files into the archive: every one, or (with `previous`)
/// those new or changed since. Returns the index of every file.
async fn send_files(
    plan: FilePlan<'_>,
    name: &str,
    pieces: &mpsc::Sender<Piece>,
    summary: &mut Summary,
) -> Result<Vec<Indexed>, String> {
    let stopped = |_| "the archive stopped".to_owned();
    let files = plan
        .storage
        .list_files()
        .await
        .map_err(|e| format!("listing stored files: {e}"))?;
    let mut index = Vec::with_capacity(files.len());
    for file in files {
        let key = &file.key;
        if key.starts_with("_huxley/") {
            continue;
        }
        if let Some(before) = plan
            .previous
            .and_then(|p| p.get(key))
            .filter(|b| b.same(&file))
        {
            index.push(before.clone());
            summary.files_unchanged += 1;
            continue;
        }
        let (size, mut stream) = match plan.storage.get_stream(key).await {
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
        index.push(Indexed {
            key: key.clone(),
            size,
            modified_ms: Some(file.modified_ms),
            etag: file.etag.clone(),
            held_in: name.to_owned(),
        });
    }
    Ok(index)
}

/// Sends the index as `index/<n>.jsonl` entries.
async fn send_index(pieces: &mpsc::Sender<Piece>, index: &[Indexed]) -> Result<(), String> {
    let mut part = 0u32;
    let mut buf = BytesMut::new();
    for f in index {
        serde_json::to_writer(bytes::BufMut::writer(&mut buf), f).map_err(|e| e.to_string())?;
        buf.extend_from_slice(b"\n");
        if buf.len() >= incremental::INDEX_PART_BYTES {
            part += 1;
            let path = format!("{}{part:06}.jsonl", incremental::INDEX_DIR);
            dump::send_entry(pieces, path, buf.split().freeze()).await?;
        }
    }
    if !buf.is_empty() || part == 0 {
        part += 1;
        let path = format!("{}{part:06}.jsonl", incremental::INDEX_DIR);
        dump::send_entry(pieces, path, buf.freeze()).await?;
    }
    Ok(())
}

/// What [`write_archive`] made.
#[derive(Debug)]
pub struct Written {
    pub manifest: Manifest,
    pub summary: Summary,
    /// Encrypted bytes.
    pub size: u64,
    /// Every stored file and the backup holding it (with files).
    pub index: Option<Vec<Indexed>>,
}

/// Writes a whole backup archive named `name` to `out`: the database from
/// `owner`, and with `files`, the stored files (all, or the changed ones);
/// with `keys`, the encryption keys, read in the database's snapshot.
/// The archive's bytes go to `out` as they're made; an `Err` is sent on it
/// if the archive fails, so whoever reads it never takes a partial
/// archive for a whole one.
pub async fn write_archive(
    owner: &PgPool,
    files: Option<FilePlan<'_>>,
    name: &str,
    recipients: Vec<String>,
    keys: Option<SealKeys<'_>>,
    out: mpsc::Sender<Result<Bytes, String>>,
) -> Result<Written, String> {
    let (piece_tx, piece_rx) = mpsc::channel::<Piece>(4);
    let failed_out = out.clone();
    let writer = tokio::task::spawn_blocking(move || {
        let result = archive::write(piece_rx, &recipients, out);
        if let Err(e) = &result {
            let _ = failed_out.blocking_send(Err(e.clone()));
        }
        result
    });
    let kind = match files {
        Some(FilePlan {
            previous: Some(_), ..
        }) => Kind::Incremental,
        _ => Kind::Full,
    };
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
        files: files.is_some(),
        storage: files.map_or_default(|f| f.storage.describe().to_owned()),
        name: name.to_owned(),
        kind,
        keys: keys.is_some(),
    };
    let produced = async {
        let dump::Exported {
            manifest,
            mut summary,
            sealed_keys,
        } = dump::export(owner, &piece_tx, manifest, keys).await?;
        let mut index = None;
        if let Some(plan) = files {
            let listed = send_files(plan, name, &piece_tx, &mut summary).await?;
            send_index(&piece_tx, &listed).await?;
            index = Some(listed);
        }
        if let Some(sealed) = sealed_keys {
            dump::send_entry(&piece_tx, keys::ENTRY.into(), Bytes::from(sealed)).await?;
        }
        let end = serde_json::to_vec_pretty(&summary).map_err(|e| e.to_string())?;
        dump::send_entry(&piece_tx, archive::END.into(), Bytes::from(end)).await?;
        Ok::<_, String>((manifest, summary, index))
    }
    .await;
    if let Err(e) = &produced {
        let _ = piece_tx.send(Piece::Abort(e.clone())).await;
    }
    drop(piece_tx);
    let written = writer.await.map_err(|e| e.to_string())?;
    let (manifest, summary, index) = produced?;
    Ok(Written {
        manifest,
        summary,
        size: written?,
        index,
    })
}

impl Engine {
    /// Resolves the destinations; one that can't be used is a failed
    /// upload, not a failed backup.
    async fn places(
        &self,
        settings: &Settings,
    ) -> Result<(Vec<Place>, Vec<(Uuid, UploadOutcome)>), String> {
        let internal = |e: &dyn std::fmt::Display| e.to_string();
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        let root = root_org(&mut tx).await.map_err(|e| internal(&e))?;
        let mut found = Vec::new();
        let mut failed = Vec::new();
        for d in &settings.destinations {
            let id = d.id.unwrap_or_default();
            let label: Option<String> = sqlx::query_scalar(
                "SELECT i.name || ' · ' || c.name FROM integrations i \
                   JOIN connections c ON c.integration_id = i.id \
                  WHERE i.id = $1 AND c.id = $2",
            )
            .bind(d.integration_id)
            .bind(d.connection_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| internal(&e))?;
            let label = label.unwrap_or_else(|| "A removed integration".into());
            match destination(&mut tx, d.integration_id, d.connection_id).await {
                Ok(resolved) => found.push((id, label, d, resolved)),
                Err(e) => failed.push((
                    id,
                    failed_upload(id, &label, d.bucket.clone(), e.to_string()),
                )),
            }
        }
        tx.commit().await.map_err(|e| internal(&e))?;
        let mut places = Vec::new();
        for (id, label, d, (integration, connection, default_bucket)) in found {
            let Some(bucket) = d.bucket.clone().or(default_bucket) else {
                failed.push((
                    id,
                    failed_upload(id, &label, None, "no bucket is chosen".into()),
                ));
                continue;
            };
            match self
                .storage_target(None, root, &integration, Some(&connection))
                .await
                .map_err(|e| internal(&e))?
            {
                Ok(target) => places.push(Place {
                    id,
                    label,
                    target,
                    bucket,
                    prefix: d.prefix.clone(),
                }),
                Err(failure) => failed.push((
                    id,
                    failed_upload(
                        id,
                        &label,
                        Some(bucket),
                        failure["message"]
                            .as_str()
                            .map_or_else(|| failure.to_string(), str::to_owned),
                    ),
                )),
            }
        }
        Ok((places, failed))
    }

    /// Runs one claimed backup to the end: the archive is made once and
    /// uploaded to every destination at the same time.
    #[allow(clippy::too_many_lines)] // write, upload, prune, record each
    async fn back_up(
        &self,
        owner: &PgPool,
        storage: &Storage,
        settings: &Settings,
    ) -> Result<Outcome, String> {
        if settings.destinations.is_empty() {
            return Err("no destination is chosen".into());
        }
        if settings.recipients.is_empty() {
            return Err("no public key to encrypt to".into());
        }
        let (places, mut uploads) = self.places(settings).await?;
        if places.is_empty() {
            let why = uploads
                .iter()
                .map(|(_, u)| format!("{}: {}", u.destination, u.error.clone().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(format!("no destination can be used: {why}"));
        }
        let (previous, since) = {
            let mut tx = begin_scoped(self.db(), &OrgScope::System)
                .await
                .map_err(|e| e.to_string())?;
            let previous = if settings.include_files {
                previous_index(&mut tx).await.map_err(|e| e.to_string())?
            } else {
                Previous::new()
            };
            let since = since_full(&mut tx).await.map_err(|e| e.to_string())?;
            tx.commit().await.map_err(|e| e.to_string())?;
            (previous, since)
        };
        // With test restores on, Huxley's own test key can read it too.
        let mut recipients = settings.recipients.clone();
        let test_key = settings.test_restores;
        if test_key {
            let mut tx = begin_scoped(self.db(), &OrgScope::System)
                .await
                .map_err(|e| e.to_string())?;
            let root = root_org(&mut tx).await.map_err(|e| e.to_string())?;
            let public = self
                .test_recipient(&mut tx, root, &settings.recipients)
                .await
                .map_err(|e| e.to_string())?;
            tx.commit().await.map_err(|e| e.to_string())?;
            recipients.push(public);
        }
        let kind = incremental::next_kind(
            settings.include_files,
            !previous.is_empty(),
            since,
            settings.full_every,
        );
        let name = incremental::file_name(OffsetDateTime::now_utc(), kind);
        let (out_tx, out_rx) = mpsc::channel::<Result<Bytes, String>>(4);
        let mut senders = Vec::with_capacity(places.len());
        let mut uploading = Vec::with_capacity(places.len());
        for place in &places {
            let (tx, rx) = mpsc::channel::<Result<Bytes, String>>(4);
            senders.push(tx);
            let key = format!("{}{name}", place.prefix);
            uploading.push(async move {
                let result = upload::upload(
                    &self.egress,
                    &place.target,
                    &place.bucket,
                    &key,
                    "application/octet-stream",
                    rx,
                )
                .await;
                (key, result)
            });
        }
        // An archive that fails sends its error down `out`: each upload
        // stops there and never completes a partial file.
        let teeing = upload::tee(out_rx, senders);
        let plan = settings.include_files.then_some(FilePlan {
            storage,
            previous: (kind == Kind::Incremental).then_some(&previous),
        });
        // The encryption keys, to the owners' keys only (not the test key),
        // read in the backup's snapshot.
        let keys = settings.include_keys.then_some(SealKeys {
            crypto: &self.crypto,
            recipients: &settings.recipients,
        });
        let writing = write_archive(owner, plan, &name, recipients, keys, out_tx);
        let (written, _, uploaded) =
            tokio::join!(writing, teeing, futures_util::future::join_all(uploading));
        let mut outcome = Outcome {
            kind,
            name: name.clone(),
            test_key,
            ..Outcome::default()
        };
        let mut errors: Vec<String> = uploads
            .iter()
            .map(|(_, u)| format!("{}: {}", u.destination, u.error.clone().unwrap_or_default()))
            .collect();
        let written = match written {
            Ok(w) => w,
            Err(e) => {
                // Nothing was completed anywhere. When every upload failed,
                // the archive only heard that they stopped: say why.
                let why: Vec<String> = places
                    .iter()
                    .zip(&uploaded)
                    .filter_map(|(p, (_, r))| {
                        r.as_ref()
                            .err()
                            .map(|e| format!("{}: uploading: {e}", p.label))
                    })
                    .collect();
                return Err(if why.is_empty() { e } else { why.join("; ") });
            }
        };
        for (place, (key, result)) in places.iter().zip(uploaded) {
            match result {
                Ok(size) => {
                    let pruned = self.prune(place, settings).await.unwrap_or_else(|e| {
                        tracing::warn!(error = %e, destination = %place.label, "deleting old backups failed");
                        0
                    });
                    outcome.size = size;
                    outcome.uploads.push((
                        place.id,
                        UploadOutcome {
                            destination_id: place.id,
                            destination: place.label.clone(),
                            bucket: Some(place.bucket.clone()),
                            object_key: Some(key),
                            status: "succeeded".into(),
                            size_bytes: Some(i64::try_from(size).unwrap_or(i64::MAX)),
                            pruned: Some(i32::try_from(pruned).unwrap_or(i32::MAX)),
                            error: None,
                        },
                    ));
                }
                Err(e) => {
                    errors.push(format!("{}: uploading: {e}", place.label));
                    outcome.uploads.push((
                        place.id,
                        failed_upload(
                            place.id,
                            &place.label,
                            Some(place.bucket.clone()),
                            format!("uploading: {e}"),
                        ),
                    ));
                }
            }
        }
        outcome.uploads.append(&mut uploads);
        outcome.summary = written.summary;
        if errors.is_empty() {
            outcome.index = written.index;
        } else {
            outcome.error = Some(errors.join("; "));
        }
        Ok(outcome)
    }

    /// Deletes backups past the retention at one destination. Returns how
    /// many.
    async fn prune(&self, place: &Place, settings: &Settings) -> Result<u32, String> {
        let mut names = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let listed = crate::storage::run(
                &self.egress,
                &place.target,
                "storage.list",
                &json!({ "bucket": place.bucket, "prefix": place.prefix, "delimiter": "/",
                         "limit": 10_000, "cursor": cursor }),
            )
            .await
            .map_err(|e| e.to_string())?;
            for o in listed["objects"].as_array().into_iter().flatten() {
                if let Some(name) = o["key"]
                    .as_str()
                    .and_then(|k| k.strip_prefix(place.prefix.as_str()))
                {
                    names.push(name.to_owned());
                }
            }
            match listed["cursor"].as_str() {
                Some(c) if listed["truncated"] == true => cursor = Some(c.to_owned()),
                _ => break,
            }
        }
        let doomed = incremental::to_prune(
            &names,
            usize::try_from(settings.keep_count).unwrap_or(1),
            settings.keep_days,
            OffsetDateTime::now_utc(),
        );
        let mut deleted = 0;
        for name in doomed {
            let key = format!("{}{name}", place.prefix);
            crate::storage::run(
                &self.egress,
                &place.target,
                "storage.delete",
                &json!({ "bucket": place.bucket, "key": key }),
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

    #[allow(clippy::too_many_lines)] // the row, the uploads, audit, events
    async fn record_backup(
        &self,
        run_id: Uuid,
        outcome: Result<Outcome, String>,
        took: Duration,
    ) -> EngineResult<Run> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let root = root_org(&mut tx).await?;
        let ctx = RequestContext::system(Via::System);
        if let Ok(o) = &outcome {
            for (destination_id, u) in &o.uploads {
                sqlx::query(
                    "INSERT INTO system_backup_uploads (backup_id, destination_id, destination, bucket, \
                            object_key, status, size_bytes, pruned, error) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) ON CONFLICT DO NOTHING",
                )
                .bind(run_id)
                .bind(destination_id)
                .bind(&u.destination)
                .bind(&u.bucket)
                .bind(&u.object_key)
                .bind(&u.status)
                .bind(u.size_bytes)
                .bind(u.pruned)
                .bind(&u.error)
                .execute(&mut *tx)
                .await?;
            }
            let first = o.uploads.iter().find(|(_, u)| u.status == "succeeded");
            let pruned: i32 = o.uploads.iter().filter_map(|(_, u)| u.pruned).sum();
            sqlx::query(
                "UPDATE system_backups SET kind = $2, file_name = $3, bucket = $4, object_key = $5, \
                        size_bytes = $6, tables = $7, rows = $8, files = $9, file_bytes = $10, \
                        files_unchanged = $11, pruned = $12, test_key = $13 WHERE id = $1",
            )
            .bind(run_id)
            .bind(o.kind.key())
            .bind(&o.name)
            .bind(first.and_then(|(_, u)| u.bucket.clone()))
            .bind(first.and_then(|(_, u)| u.object_key.clone()))
            .bind(i64::try_from(o.size).unwrap_or(i64::MAX))
            .bind(i32::try_from(o.summary.tables).unwrap_or(i32::MAX))
            .bind(i64::try_from(o.summary.rows).unwrap_or(i64::MAX))
            .bind(i32::try_from(o.summary.files).unwrap_or(i32::MAX))
            .bind(i64::try_from(o.summary.file_bytes).unwrap_or(i64::MAX))
            .bind(i32::try_from(o.summary.files_unchanged).unwrap_or(i32::MAX))
            .bind(pruned)
            .bind(o.test_key)
            .execute(&mut *tx)
            .await?;
        }
        let failure = match &outcome {
            Ok(o) => o.error.clone(),
            Err(e) => Some(e.clone()),
        };
        match (&outcome, failure) {
            (Ok(o), None) => {
                if let Some(index) = &o.index {
                    save_index(&mut tx, index).await?;
                } else {
                    sqlx::query("DELETE FROM system_backup_files")
                        .execute(&mut *tx)
                        .await?;
                }
                sqlx::query(
                    "UPDATE system_backups SET status = 'succeeded', finished_at = now(), error = NULL WHERE id = $1",
                )
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
                let pruned: i32 = o.uploads.iter().filter_map(|(_, u)| u.pruned).sum();
                let details = json!({
                    "kind": o.kind.key(), "fileName": o.name, "sizeBytes": o.size,
                    "destinations": o.uploads.iter().map(|(_, u)| json!({
                        "destination": u.destination, "bucket": u.bucket, "key": u.object_key,
                    })).collect::<Vec<_>>(),
                    "tables": o.summary.tables, "rows": o.summary.rows,
                    "files": o.summary.files, "fileBytes": o.summary.file_bytes,
                    "filesUnchanged": o.summary.files_unchanged,
                    "pruned": pruned, "seconds": took.as_secs(),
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
                tracing::info!(%run_id, name = %o.name, kind = o.kind.key(), size = o.size, seconds = took.as_secs(), "backup done");
            }
            (_, failure) => {
                let message: String = failure.unwrap_or_default().chars().take(2000).collect();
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

fn failed_upload(id: Uuid, label: &str, bucket: Option<String>, error: String) -> UploadOutcome {
    UploadOutcome {
        destination_id: id,
        destination: label.to_owned(),
        bucket,
        object_key: None,
        status: "failed".into(),
        size_bytes: None,
        pruned: None,
        error: Some(error),
    }
}

/// Tells the people who manage backups, audits, and emits the event.
async fn fail_notice(
    conn: &mut PgConnection,
    root: Uuid,
    run_id: Uuid,
    message: &str,
) -> EngineResult<()> {
    alert(
        conn,
        root,
        &Alert {
            event: FAILED_EVENT,
            subject: "backup",
            id: run_id,
            payload: json!({ "backupId": run_id, "error": message }),
            title: "A system backup failed",
        },
        message,
    )
    .await
}

/// A failure to tell people about.
struct Alert {
    /// The audit action and event type.
    event: &'static str,
    subject: &'static str,
    id: Uuid,
    payload: Json,
    title: &'static str,
}

/// Audits `alert`, emits its event, and notifies the people who manage
/// backups.
async fn alert(
    conn: &mut PgConnection,
    root: Uuid,
    alert: &Alert,
    message: &str,
) -> EngineResult<()> {
    let ctx = RequestContext::system(Via::System);
    audit::record(
        conn,
        &ctx,
        AuditRecord::new(alert.event)
            .org(root)
            .target(alert.subject, alert.id)
            .details(json!({ "error": message })),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: alert.event,
            org_id: Some(root),
            subject_type: alert.subject,
            subject_id: alert.id,
            payload: alert.payload.clone(),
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
                title: alert.title,
                body: message,
                link: Some("/settings/backups"),
            },
        )
        .await
        .map_err(|e| EngineError::Document(e.to_string()))?;
    }
    Ok(())
}

/// What the scheduler claimed to run.
enum Claimed {
    Backup(Uuid),
    Test(Uuid),
}

/// One pass of the scheduler: fails backups whose process stopped, queues
/// the scheduled one when it's due, and claims the next queued backup (or,
/// with none, test restore).
async fn tick(engine: &Engine) -> EngineResult<Option<Claimed>> {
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
    let claimed = match claimed {
        Some(id) => Some(Claimed::Backup(id)),
        None => test_restore::tick(&mut tx, STALE_SECS)
            .await?
            .map(Claimed::Test),
    };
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
            Ok(Some(Claimed::Test(id))) => {
                tracing::info!(%id, "test-restoring the newest backup");
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    result = engine.run_test_restore(&owner, id) => {
                        if let Err(e) = result {
                            tracing::error!(error = %e, %id, "recording a test restore failed");
                        }
                    }
                }
                continue;
            }
            Ok(Some(Claimed::Backup(run_id))) => {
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
    /// The earlier backups an incremental one's files were read from.
    pub earlier: Vec<String>,
    /// With the backup's encryption keys adopted ([`keys`]): how many data
    /// keys were re-wrapped, and how many restored ones the backup had no
    /// key for (made while it was being written).
    pub keys: Option<(u64, u64)>,
    /// The backup's `keys.age`, still sealed.
    sealed_keys: Option<Vec<u8>>,
}

/// age private keys from `text` (an identity file's contents: one
/// `AGE-SECRET-KEY-…` a line, `#` comments).
pub fn parse_identities(text: &str) -> Result<Identities, String> {
    let identities = age::IdentityFile::from_buffer(std::io::BufReader::new(text.as_bytes()))
        .map_err(|_| "that isn't an age private key (AGE-SECRET-KEY-…)".to_owned())?
        .into_identities()
        .map_err(|_| "that isn't an age private key (AGE-SECRET-KEY-…)".to_owned())?;
    if identities.is_empty() {
        return Err("paste the backup's private key (AGE-SECRET-KEY-…)".into());
    }
    Ok(Arc::new(identities))
}

/// The private keys a restore decrypts with, shared by the archives of a
/// chain.
pub type Identities = Arc<Vec<Box<dyn age::Identity + Send + Sync>>>;

/// A backup file, opened for reading.
pub type Source = Box<dyn Read + Send>;

/// An earlier backup, opening.
pub type Opening<'f> = Pin<Box<dyn Future<Output = Result<Source, String>> + Send + 'f>>;

/// Opens an earlier backup by file name, next to the one being restored
/// (an incremental backup's files are in the backups before it).
pub type Earlier<'a, 'f> = &'a (dyn Fn(String) -> Opening<'f> + Sync);

/// Restores a backup read from `input`, decrypted with `identities`: the
/// database through `owner` (migrated to the backup's migration first)
/// and, with `storage`, the files. An incremental backup's other files are
/// read from the earlier backups it names, opened with `earlier`. The
/// database part commits only once every archive has been read to its
/// end. `say` hears progress.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // a restore's parts
pub async fn restore(
    owner: &PgPool,
    storage: Option<&Storage>,
    input: Source,
    identities: Identities,
    options: RestoreOptions,
    earlier: Option<Earlier<'_, '_>>,
    adopt: Option<&huxley_crypto::Crypto>,
    say: &(dyn Fn(String) + Sync),
) -> Result<Restored, String> {
    let (tx, mut rx) = mpsc::channel::<Piece>(8);
    let ids = identities.clone();
    let reader = tokio::task::spawn_blocking(move || {
        let result = archive::read(input, &ids, &tx);
        if let Err(e) = &result {
            let _ = tx.blocking_send(Piece::Abort(e.clone()));
        }
        result
    });
    let result = restore_from(owner, storage, &mut rx, options, say).await;
    drop(rx);
    let read = reader.await.map_err(|e| e.to_string())?;
    let (mut loader, mut restored, index) = match (result, read) {
        (Ok(r), Ok(())) => r,
        (Ok((loader, _, _)), Err(e)) => {
            loader.abandon().await;
            return Err(e);
        }
        (Err(e), _) => return Err(e),
    };
    // An incremental backup's other files, from the backups before it.
    let wanted = incremental::wanted(&index, &restored.manifest.name);
    if !wanted.is_empty() {
        let outcome = match earlier {
            Some(open) => {
                let files = storage.filter(|_| options.files);
                read_earlier(files, wanted, identities.clone(), open, say).await
            }
            None if !options.files || storage.is_none() => Ok((0, 0, Vec::new())),
            None => Err(format!(
                "this backup is incremental: its other files are in {} earlier backups ({}), which can't be read from here. Restore from the file's folder or bucket, or restore the database only",
                wanted.len(),
                wanted.keys().cloned().collect::<Vec<_>>().join(", ")
            )),
        };
        match outcome {
            Ok((files, bytes, names)) => {
                restored.summary.files += files;
                restored.summary.file_bytes += bytes;
                restored.earlier = names;
            }
            Err(e) => {
                loader.abandon().await;
                return Err(e);
            }
        }
    }
    say(format!(
        "Loaded {} rows into {} tables; {} files ({} bytes). Checking foreign keys…",
        restored.summary.rows,
        restored.summary.tables,
        restored.summary.files,
        restored.summary.file_bytes
    ));
    // The backup's encryption keys, re-wrapped with this instance's KEK.
    if let (Some(crypto), Some(sealed)) = (adopt, restored.sealed_keys.take()) {
        let adopted = match keys::open(&sealed, &identities) {
            Ok(found) => crypto
                .adopt_keys(loader.conn(), &found)
                .await
                .map_err(|e| format!("adopting the backup's encryption keys: {e}")),
            Err(e) => Err(e),
        };
        match adopted {
            Ok(counts) => {
                say(format!(
                    "Adopted {} encryption keys from the backup ({} without one).",
                    counts.0, counts.1
                ));
                restored.keys = Some(counts);
            }
            Err(e) => {
                loader.abandon().await;
                return Err(e);
            }
        }
    }
    // The restored instance's next backup starts a chain of its own.
    if let Err(e) = sqlx::query("DELETE FROM system_backup_files")
        .execute(loader.conn())
        .await
    {
        loader.abandon().await;
        return Err(e.to_string());
    }
    let summary = loader.finish().await?;
    restored.summary.tables = summary.tables;
    restored.summary.rows = summary.rows;
    Ok(restored)
}

/// Reads the files `wanted` from each earlier backup (writing them to
/// `files`, or only checking they're there). Returns how many files and
/// bytes, and the backups read.
async fn read_earlier(
    files: Option<&Storage>,
    wanted: BTreeMap<String, BTreeSet<String>>,
    identities: Identities,
    open: Earlier<'_, '_>,
    say: &(dyn Fn(String) + Sync),
) -> Result<(u32, u64, Vec<String>), String> {
    let (mut count, mut bytes) = (0u32, 0u64);
    let mut names = Vec::new();
    // Newest first: the nearest backup has most of them.
    for (name, mut keys) in wanted.into_iter().rev() {
        say(format!("Reading {} files from {name}…", keys.len()));
        let input = open(name.clone())
            .await
            .map_err(|e| format!("{name}, which this backup needs: {e}"))?;
        let (tx, mut rx) = mpsc::channel::<Piece>(8);
        let ids = identities.clone();
        let reader = tokio::task::spawn_blocking(move || {
            let result = archive::read(input, &ids, &tx);
            if let Err(e) = &result {
                let _ = tx.blocking_send(Piece::Abort(e.clone()));
            }
            result
        });
        let walked = async {
            while let Some(piece) = rx.recv().await {
                let (path, size) = match piece {
                    Piece::File { path, size } => (path, size),
                    Piece::Abort(m) => return Err(m),
                    Piece::Data(_) => return Err("data outside an entry".into()),
                };
                match path.strip_prefix("files/") {
                    Some(key) if keys.remove(key) => {
                        match files {
                            Some(storage) => put_file(storage, key, size, &mut rx).await?,
                            None => whole_skip(&mut rx, size).await?,
                        }
                        count += 1;
                        bytes += size;
                    }
                    _ => whole_skip(&mut rx, size).await?,
                }
            }
            Ok::<_, String>(())
        }
        .await;
        drop(rx);
        let read = reader.await.map_err(|e| e.to_string())?;
        walked.map_err(|e| format!("{name}: {e}"))?;
        read.map_err(|e| format!("{name}: {e}"))?;
        if let Some(missing) = keys.first() {
            return Err(format!(
                "{name} doesn't have {missing} (and {} more files) that this backup says it holds",
                keys.len() - 1
            ));
        }
        names.push(name);
    }
    Ok((count, bytes, names))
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

/// Reads the newest archive: loads the database (not yet committed) and
/// writes its files. Returns the loader, what was restored, and the index.
#[allow(clippy::too_many_lines)] // one entry kind after another
async fn restore_from(
    owner: &PgPool,
    storage: Option<&Storage>,
    rx: &mut mpsc::Receiver<Piece>,
    options: RestoreOptions,
    say: &(dyn Fn(String) + Sync),
) -> Result<(dump::Loader, Restored, Vec<Indexed>), String> {
    let manifest: Manifest = match rx.recv().await {
        Some(Piece::File { path, size }) if path == archive::MANIFEST => {
            serde_json::from_slice(&whole(rx, size).await?)
                .map_err(|e| format!("the manifest: {e}"))?
        }
        Some(Piece::Abort(m)) => return Err(m),
        _ => return Err("this isn't a Huxley backup: it has no manifest".into()),
    };
    say(format!(
        "Backup from {} (Huxley {}, PostgreSQL {}, {}): {} tables.",
        manifest.created_at,
        manifest.huxley_version,
        manifest.postgres_version,
        manifest.kind.key(),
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
        let mut index: Vec<Indexed> = Vec::new();
        let mut sealed_keys: Option<Vec<u8>> = None;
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
                    None => whole_skip(rx, size).await?,
                }
                summary.files += 1;
                summary.file_bytes += size;
            } else if path.starts_with(incremental::INDEX_DIR) {
                let part = whole(rx, size).await?;
                for line in part.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                    index.push(serde_json::from_slice(line).map_err(|e| format!("{path}: {e}"))?);
                }
            } else if path == keys::ENTRY {
                sealed_keys = Some(whole(rx, size).await?);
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
        Ok((end, summary, index, sealed_keys))
    }
    .await;
    let (end, files, index, sealed_keys) = match outcome {
        Ok(o) => o,
        Err(e) => {
            loader.abandon().await;
            return Err(e);
        }
    };
    if loader.summary.tables != end.tables
        || loader.summary.rows != end.rows
        || files.files != end.files
    {
        let message = format!(
            "the archive says {} tables, {} rows and {} files, but {}, {} and {} were read",
            end.tables,
            end.rows,
            end.files,
            loader.summary.tables,
            loader.summary.rows,
            files.files
        );
        loader.abandon().await;
        return Err(message);
    }
    let mut summary = loader.summary.clone();
    summary.files = files.files;
    summary.file_bytes = files.file_bytes;
    summary.files_unchanged = end.files_unchanged;
    Ok((
        loader,
        Restored {
            manifest,
            summary,
            earlier: Vec::new(),
            keys: None,
            sealed_keys,
        },
        index,
    ))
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
