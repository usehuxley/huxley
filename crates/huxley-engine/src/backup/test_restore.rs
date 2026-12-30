//! Test restores (sc-328, ADR-145 amended): on a schedule (or Test
//! Restore Now), the newest backup is downloaded from a destination that
//! has it, decrypted, and restored into a scratch database next to the
//! live one, which is then dropped. A failure alerts as a failed backup
//! does.
//!
//! - **Decrypting needs a private key**, and Huxley never has the owners'.
//!   While test restores are on, Huxley makes an age key pair of its own
//!   (the same kind as the owners' keys), keeps the private key sealed with
//!   the root organization's data key (ADR-018), and adds the public key to
//!   every backup's recipients. Whoever can unseal it (the database and the
//!   key-encryption key) can read the backups too, which is no more than
//!   reading the live database. Turning test restores off forgets it.
//! - **The scratch database** is `huxley_restore_test_<uuid>` on the same
//!   PostgreSQL server, made with `CREATE DATABASE`: the database owner's
//!   login needs `CREATEDB`, checked first so the failure says so
//!   ([`check_can_create_databases`]). It's never the live database: the name is made here
//!   and checked against `current_database()` before and after connecting,
//!   and the restore only goes into an empty database. It's dropped
//!   afterwards whatever happened.
//! - **Files aren't written anywhere**: the restore reads and checks every
//!   one (and an incremental backup's earlier backups) without storing it.

use std::sync::Arc;

use age::secrecy::ExposeSecret as _;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Binding;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use huxley_db::{OrgScope, begin_scoped};
use serde::Serialize;
use serde_json::json;
use sqlx::{Executor as _, PgConnection, PgPool};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    Alert, Earlier, HEARTBEAT, Identities, Opening, Place, RestoreOptions, Restored, Source, alert,
    archive, next_after, read_settings, root_org, upload,
};
use crate::{Engine, EngineError, EngineResult};

/// A test restore succeeded.
pub const SUCCEEDED_EVENT: &str = "backup.test_succeeded";
/// A test restore failed.
pub const FAILED_EVENT: &str = "backup.test_failed";
/// What the sealed private key is bound to.
const BINDING: &str = "system_backup_test_identity";
/// Scratch databases are named so.
pub const SCRATCH_PREFIX: &str = "huxley_restore_test_";

/// A test restore.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = BackupTestRun)]
pub struct TestRun {
    pub id: Uuid,
    /// `schedule` or `manual`.
    pub trigger: String,
    /// `queued`, `running`, `succeeded` or `failed`.
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub queued_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// The backup restored.
    pub backup_id: Option<Uuid>,
    pub file_name: Option<String>,
    /// The destination it was downloaded from.
    pub destination: Option<String>,
    pub tables: Option<i32>,
    pub rows: Option<i64>,
    pub files: Option<i32>,
    /// Earlier backups an incremental one's files were read from.
    pub earlier: Option<i32>,
    pub error: Option<String>,
}

const COLUMNS: &str = "id, trigger, status, queued_at, started_at, finished_at, backup_id, \
     file_name, destination, tables, rows, files, earlier, error";

/// The newest test restore matching `filter`. System scope.
pub(super) async fn one(conn: &mut PgConnection, filter: &str) -> EngineResult<Option<TestRun>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM system_backup_tests WHERE {filter} \
          ORDER BY coalesce(finished_at, queued_at) DESC LIMIT 1"
    )))
    .fetch_optional(&mut *conn)
    .await?)
}

/// Recent test restores, newest first. System scope.
pub async fn runs(conn: &mut PgConnection, limit: i64) -> EngineResult<Vec<TestRun>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM system_backup_tests ORDER BY queued_at DESC LIMIT $1"
    )))
    .bind(limit.clamp(1, 500))
    .fetch_all(&mut *conn)
    .await?)
}

/// When the schedule next tests (none: off).
pub(super) async fn next_at(conn: &mut PgConnection) -> EngineResult<Option<OffsetDateTime>> {
    Ok(sqlx::query_scalar(
        "SELECT test_next_run_at FROM system_backup_settings WHERE id AND test_enabled",
    )
    .fetch_optional(&mut *conn)
    .await?
    .flatten())
}

/// Queues a test restore now (Test Restore Now). `None` when one is queued
/// or running already. System scope.
pub async fn request(
    conn: &mut PgConnection,
    ctx: &RequestContext,
) -> EngineResult<Option<TestRun>> {
    let (settings, _, _) = read_settings(conn).await?;
    if !settings.test_restores {
        return Err(EngineError::Invalid(
            "testRestores: turn on test restores and save first".into(),
        ));
    }
    let id = huxley_core::new_id();
    let inserted = sqlx::query(
        "INSERT INTO system_backup_tests (id, trigger, requested_by) VALUES ($1, 'manual', $2) \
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
        AuditRecord::new("backup.test_requested").target("backup_test", id),
    )
    .await?;
    one(conn, &format!("id = '{id}'")).await
}

/// The scheduler's part: fails test restores whose process stopped, queues
/// the scheduled one when it's due, and claims the next queued one.
pub(super) async fn tick(conn: &mut PgConnection, stale_secs: f64) -> EngineResult<Option<Uuid>> {
    let stale: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE system_backup_tests SET status = 'failed', finished_at = now(), \
                error = 'interrupted: the server running it stopped' \
          WHERE status = 'running' AND heartbeat_at < now() - make_interval(secs => $1) RETURNING id",
    )
    .bind(stale_secs)
    .fetch_all(&mut *conn)
    .await?;
    if !stale.is_empty() {
        let root = root_org(conn).await?;
        for id in stale {
            failed(conn, root, id, "interrupted: the server running it stopped").await?;
        }
    }
    let (enabled, schedule, timezone, due): (bool, String, String, Option<OffsetDateTime>) =
        sqlx::query_as(
            "SELECT test_enabled, test_schedule, timezone, test_next_run_at \
               FROM system_backup_settings WHERE id FOR UPDATE",
        )
        .fetch_one(&mut *conn)
        .await?;
    let now = OffsetDateTime::now_utc();
    if enabled && due.is_none_or(|due| due <= now) {
        if let Some(due) = due {
            sqlx::query(
                "INSERT INTO system_backup_tests (id, trigger, scheduled_for) \
                 VALUES ($1, 'schedule', $2) ON CONFLICT DO NOTHING",
            )
            .bind(huxley_core::new_id())
            .bind(due)
            .execute(&mut *conn)
            .await?;
        }
        sqlx::query("UPDATE system_backup_settings SET test_next_run_at = $1 WHERE id")
            .bind(next_after(&schedule, &timezone, now))
            .execute(&mut *conn)
            .await?;
    }
    Ok(sqlx::query_scalar(
        "UPDATE system_backup_tests SET status = 'running', started_at = now(), heartbeat_at = now() \
          WHERE id = (SELECT id FROM system_backup_tests WHERE status = 'queued' \
                       ORDER BY queued_at LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING id",
    )
    .fetch_optional(&mut *conn)
    .await?)
}

/// Audits a failed test restore, emits the event, and tells the people who
/// manage backups.
async fn failed(conn: &mut PgConnection, root: Uuid, id: Uuid, message: &str) -> EngineResult<()> {
    alert(
        conn,
        root,
        &Alert {
            event: FAILED_EVENT,
            subject: "backup_test",
            id,
            payload: json!({ "testId": id, "error": message }),
            title: "A backup test restore failed",
        },
        message,
    )
    .await
}

fn binding() -> Binding<'static> {
    Binding {
        purpose: BINDING,
        record: Uuid::nil(),
    }
}

/// Whether `recipients` are post-quantum keys (then so is the test key).
fn post_quantum(recipients: &[String]) -> bool {
    recipients.iter().all(|r| r.starts_with("age1pq1"))
}

/// A new key pair of the kind `recipients` are: (private, public).
fn generate(recipients: &[String]) -> (String, String) {
    if post_quantum(recipients) {
        let id = age::pq::Identity::generate();
        (
            id.to_string().expose_secret().to_owned(),
            id.to_public().to_string(),
        )
    } else {
        // The owners' keys are classic, and age won't mix the kinds.
        #[allow(deprecated)]
        let id = age::x25519::Identity::generate();
        (
            id.to_string().expose_secret().to_owned(),
            id.to_public().to_string(),
        )
    }
}

/// A scratch database's name.
pub fn scratch_name() -> String {
    format!("{SCRATCH_PREFIX}{}", Uuid::now_v7().simple())
}

/// Refuses anything but a scratch database's name, and `live`.
pub fn check_scratch(name: &str, live: &str) -> Result<(), String> {
    let ok = name
        .strip_prefix(SCRATCH_PREFIX)
        .is_some_and(|rest| rest.len() == 32 && rest.chars().all(|c| c.is_ascii_hexdigit()));
    if !ok || name == live {
        return Err(format!(
            "refusing to test-restore into {name}: only a new scratch database"
        ));
    }
    Ok(())
}

/// The newest backup that can be tested, and where to download it.
struct Tested {
    backup_id: Uuid,
    name: String,
    place: Place,
    key: String,
}

impl Engine {
    /// The test key's public half, made (and sealed) when there's none or
    /// it's of the other kind from `recipients`. System scope.
    pub(super) async fn test_recipient(
        &self,
        conn: &mut PgConnection,
        root: Uuid,
        recipients: &[String],
    ) -> EngineResult<String> {
        let current: Option<String> =
            sqlx::query_scalar("SELECT test_recipient FROM system_backup_settings WHERE id")
                .fetch_one(&mut *conn)
                .await?;
        if let Some(public) =
            current.filter(|p| p.starts_with("age1pq1") == post_quantum(recipients))
        {
            return Ok(public);
        }
        let (secret, public) = generate(recipients);
        let sealed = self
            .crypto
            .encrypt(root, binding(), secret.as_bytes())
            .await
            .map_err(|e| EngineError::Document(format!("sealing the test-restore key: {e}")))?;
        sqlx::query(
            "UPDATE system_backup_settings SET test_recipient = $1, test_identity = $2 WHERE id",
        )
        .bind(&public)
        .bind(&sealed)
        .execute(&mut *conn)
        .await?;
        // Backups so far were encrypted to the old key, if any.
        sqlx::query("UPDATE system_backups SET test_key = false WHERE test_key")
            .execute(&mut *conn)
            .await?;
        Ok(public)
    }

    /// The test key's private half.
    async fn test_identity(&self, conn: &mut PgConnection) -> Result<Identities, String> {
        let sealed: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT test_identity FROM system_backup_settings WHERE id")
                .fetch_one(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;
        let sealed = sealed.ok_or("test restores have no key yet: back up first")?;
        let secret = self
            .crypto
            .decrypt(binding(), &sealed)
            .await
            .map_err(|e| format!("unsealing the test-restore key: {e}"))?;
        let text = std::str::from_utf8(&secret).map_err(|e| e.to_string())?;
        let identity: Box<dyn age::Identity + Send + Sync> =
            if text.starts_with("AGE-SECRET-KEY-PQ-") {
                Box::new(
                    text.parse::<age::pq::Identity>()
                        .map_err(|_| "the test-restore key doesn't parse")?,
                )
            } else {
                Box::new(
                    text.parse::<age::x25519::Identity>()
                        .map_err(|_| "the test-restore key doesn't parse")?,
                )
            };
        Ok(Arc::new(vec![identity]))
    }

    /// The newest backup encrypted to the test key, and a destination it
    /// was uploaded to that can still be reached.
    async fn tested(&self, identities_out: &mut Option<Identities>) -> Result<Tested, String> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| e.to_string())?;
        let (settings, _, _) = read_settings(&mut tx).await.map_err(|e| e.to_string())?;
        let backup: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT id, file_name FROM system_backups \
              WHERE status = 'succeeded' AND test_key AND file_name IS NOT NULL \
              ORDER BY finished_at DESC LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        let Some((backup_id, name)) = backup else {
            return Err("no backup can be tested yet: back up with test restores on first".into());
        };
        let uploads: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT destination_id, object_key FROM system_backup_uploads \
              WHERE backup_id = $1 AND status = 'succeeded' AND object_key IS NOT NULL",
        )
        .bind(backup_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        *identities_out = Some(self.test_identity(&mut tx).await?);
        tx.commit().await.map_err(|e| e.to_string())?;
        let (places, unusable) = self.places(&settings).await?;
        for place in places {
            if let Some((_, key)) = uploads.iter().find(|(id, _)| *id == place.id) {
                return Ok(Tested {
                    backup_id,
                    name,
                    place,
                    key: key.clone(),
                });
            }
        }
        let why = unusable
            .iter()
            .map(|(_, u)| format!("{}: {}", u.destination, u.error.clone().unwrap_or_default()))
            .collect::<Vec<_>>();
        Err(if why.is_empty() {
            format!("{name} isn't in any destination backups go to now")
        } else {
            format!("{name} can't be downloaded: {}", why.join("; "))
        })
    }

    /// Opens `key` at `place` for reading, as it downloads.
    async fn download(&self, place: &Place, key: String) -> Result<Source, String> {
        let rx = upload::download(&self.egress, &place.target, &place.bucket, &key).await?;
        Ok(Box::new(archive::ChannelReader::new(rx)))
    }

    /// Restores the newest testable backup into a new scratch database
    /// next to `owner`'s (the live database's owner pool), and drops it.
    async fn test_restore(&self, owner: &PgPool) -> (Option<Tested>, Result<Restored, String>) {
        let mut identities = None;
        let tested = match self.tested(&mut identities).await {
            Ok(t) => t,
            Err(e) => return (None, Err(e)),
        };
        let identities = identities.unwrap_or_default();
        let result = self.restore_tested(owner, &tested, identities).await;
        (Some(tested), result)
    }

    async fn restore_tested(
        &self,
        owner: &PgPool,
        tested: &Tested,
        identities: Identities,
    ) -> Result<Restored, String> {
        let place = &tested.place;
        let input = self
            .download(place, tested.key.clone())
            .await
            .map_err(|e| format!("downloading {} from {}: {e}", tested.name, place.label))?;
        let earlier = |name: String| -> Opening<'_> {
            Box::pin(self.download(place, format!("{}{name}", place.prefix)))
        };
        restore_into_scratch(owner, input, identities, Some(&earlier)).await
    }

    /// Runs one claimed test restore to the end and records it.
    pub async fn run_test_restore(&self, owner: &PgPool, id: Uuid) -> EngineResult<TestRun> {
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
                            "UPDATE system_backup_tests SET heartbeat_at = now() \
                              WHERE id = $1 AND status = 'running'",
                        )
                        .bind(id)
                        .execute(&mut *tx)
                        .await;
                        let _ = tx.commit().await;
                    }
                }
            })
        };
        let (tested, result) = self.test_restore(owner).await;
        beat.cancel();
        let _ = heartbeat.await;
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let root = root_org(&mut tx).await?;
        if let Some(t) = &tested {
            sqlx::query(
                "UPDATE system_backup_tests SET backup_id = $2, file_name = $3, destination = $4 \
                  WHERE id = $1",
            )
            .bind(id)
            .bind(t.backup_id)
            .bind(&t.name)
            .bind(&t.place.label)
            .execute(&mut *tx)
            .await?;
        }
        let ctx = RequestContext::system(Via::System);
        match &result {
            Ok(restored) => {
                let s = &restored.summary;
                sqlx::query(
                    "UPDATE system_backup_tests SET status = 'succeeded', finished_at = now(), \
                            tables = $2, rows = $3, files = $4, earlier = $5, error = NULL \
                      WHERE id = $1",
                )
                .bind(id)
                .bind(i32::try_from(s.tables).unwrap_or(i32::MAX))
                .bind(i64::try_from(s.rows).unwrap_or(i64::MAX))
                .bind(i32::try_from(s.files).unwrap_or(i32::MAX))
                .bind(i32::try_from(restored.earlier.len()).unwrap_or(i32::MAX))
                .execute(&mut *tx)
                .await?;
                let name = tested.as_ref().map(|t| t.name.clone());
                audit::record(
                    &mut tx,
                    &ctx,
                    AuditRecord::new(SUCCEEDED_EVENT)
                        .org(root)
                        .target("backup_test", id)
                        .details(json!({ "fileName": name, "tables": s.tables, "rows": s.rows })),
                )
                .await?;
                outbox::emit(
                    &mut tx,
                    DomainEvent {
                        event_type: SUCCEEDED_EVENT,
                        org_id: Some(root),
                        subject_type: "backup_test",
                        subject_id: id,
                        payload: json!({ "testId": id, "fileName": name }),
                    },
                )
                .await?;
            }
            Err(e) => {
                tracing::warn!(error = %e, %id, "a backup test restore failed");
                sqlx::query(
                    "UPDATE system_backup_tests SET status = 'failed', finished_at = now(), \
                            error = $2 WHERE id = $1",
                )
                .bind(id)
                .bind(e)
                .execute(&mut *tx)
                .await?;
                failed(&mut tx, root, id, e).await?;
            }
        }
        let run = one(&mut tx, &format!("id = '{id}'"))
            .await?
            .ok_or_else(|| EngineError::Document("the test restore went missing".into()))?;
        tx.commit().await?;
        Ok(run)
    }
}

/// Restores `input` (and the earlier backups an incremental one needs,
/// opened with `earlier`) into a new scratch database next to `owner`'s,
/// reading and checking every file without storing it; then drops the
/// scratch database, whatever happened.
pub async fn restore_into_scratch(
    owner: &PgPool,
    input: Source,
    identities: Identities,
    earlier: Option<Earlier<'_, '_>>,
) -> Result<Restored, String> {
    let scratch = Scratch::create(owner).await?;
    let say = |m: String| tracing::debug!(message = %m, "test restore");
    let result = super::restore(
        &scratch.pool,
        None,
        input,
        identities,
        RestoreOptions {
            replace: false,
            files: true,
        },
        earlier,
        None,
        &say,
    )
    .await;
    let checked = match &result {
        Ok(_) => scratch.check().await,
        Err(_) => Ok(()),
    };
    scratch.drop_it(owner).await;
    let restored = result?;
    checked?;
    Ok(restored)
}

/// Queues a test restore and runs it here (`huxley backup test`).
pub async fn test_restore_now(engine: &Engine, owner: &PgPool) -> EngineResult<TestRun> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let ctx = RequestContext::system(Via::Cli);
    let Some(run) = request(&mut tx, &ctx).await? else {
        return Err(EngineError::Invalid(
            "testRestores: one is queued or running already".into(),
        ));
    };
    sqlx::query(
        "UPDATE system_backup_tests SET status = 'running', started_at = now(), heartbeat_at = now() \
          WHERE id = $1",
    )
    .bind(run.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    engine.run_test_restore(owner, run.id).await
}

/// Checks that `owner`'s login may make the scratch databases test
/// restores (and the setup wizard's check) need: `CREATEDB` (sc-428). The
/// error says what to run.
pub async fn check_can_create_databases(owner: &PgPool) -> Result<(), String> {
    let (login, allowed): (String, bool) = sqlx::query_as(
        "SELECT rolname::text, rolcreatedb OR rolsuper FROM pg_roles WHERE rolname = current_user",
    )
    .fetch_one(owner)
    .await
    .map_err(|e| format!("checking the database login's privileges: {e}"))?;
    if allowed {
        return Ok(());
    }
    Err(no_createdb(&login))
}

fn no_createdb(login: &str) -> String {
    format!(
        "the database login Huxley migrates with ({login}) needs the CREATEDB privilege: test \
         restores, and the setup wizard's check of a backup, restore into a scratch database. \
         Run `ALTER ROLE {} CREATEDB;` as a superuser (on managed PostgreSQL, the admin user)",
        super::dump::ident(login)
    )
}

/// A scratch database, made for one test restore.
struct Scratch {
    name: String,
    pool: PgPool,
}

impl Scratch {
    async fn create(owner: &PgPool) -> Result<Self, String> {
        let live: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(owner)
            .await
            .map_err(|e| e.to_string())?;
        let name = scratch_name();
        check_scratch(&name, &live)?;
        check_can_create_databases(owner).await?;
        owner
            .execute(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .await
            .map_err(|e| format!("making the scratch database: {e}"))?;
        let options = owner.connect_options().as_ref().clone().database(&name);
        let pool = match sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
        {
            Ok(pool) => pool,
            Err(e) => {
                drop_database(owner, &name).await;
                return Err(format!("connecting to the scratch database: {e}"));
            }
        };
        let scratch = Self { name, pool };
        // Belt and braces: this is the new database, not the live one.
        let at: Result<String, _> = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&scratch.pool)
            .await;
        match at {
            Ok(at) if at == scratch.name && at != live => Ok(scratch),
            Ok(at) => {
                scratch.drop_it(owner).await;
                Err(format!("the scratch connection reached {at}"))
            }
            Err(e) => {
                scratch.drop_it(owner).await;
                Err(e.to_string())
            }
        }
    }

    /// A last look: the restored instance has its root organization.
    async fn check(&self) -> Result<(), String> {
        let roots: i64 =
            sqlx::query_scalar("SELECT count(*) FROM organizations WHERE parent_id IS NULL")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| format!("reading the restored database: {e}"))?;
        if roots == 1 {
            Ok(())
        } else {
            Err(format!(
                "the restored database has {roots} root organizations"
            ))
        }
    }

    async fn drop_it(self, owner: &PgPool) {
        self.pool.close().await;
        drop_database(owner, &self.name).await;
    }
}

async fn drop_database(owner: &PgPool, name: &str) {
    if check_scratch(name, "").is_err() {
        return;
    }
    if let Err(e) = owner
        .execute(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
        )))
        .await
    {
        tracing::warn!(error = %e, database = %name, "dropping the scratch database failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_scratch_databases_are_restored_into() {
        let name = scratch_name();
        assert!(check_scratch(&name, "huxley").is_ok());
        assert!(check_scratch(&name, &name).is_err(), "the live one");
        assert!(check_scratch("huxley", "other").is_err());
        assert!(check_scratch("huxley_restore_test_x; DROP DATABASE huxley", "huxley").is_err());
        assert!(check_scratch(&format!("{name}0"), "huxley").is_err());
    }

    #[test]
    fn the_test_key_matches_the_owners_keys() {
        let pq = age::pq::Identity::generate().to_public().to_string();
        let (secret, public) = generate(std::slice::from_ref(&pq));
        assert!(secret.starts_with("AGE-SECRET-KEY-PQ-"));
        assert!(public.starts_with("age1pq1"));
        assert!(archive::check_recipients(&[pq, public]).is_ok());
        #[allow(deprecated)]
        let classic = age::x25519::Identity::generate().to_public().to_string();
        let (_, public) = generate(std::slice::from_ref(&classic));
        assert!(!public.starts_with("age1pq1"));
        assert!(archive::check_recipients(&[classic, public]).is_ok());
    }
}
