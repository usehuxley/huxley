//! Restore From Backup in the setup wizard (sc-328, ADR-145 amended): a
//! new, unclaimed instance becomes the one in a backup.
//!
//! Only the API's setup routes call this, for the root owner of an
//! instance whose setup isn't complete (the guard is theirs). Here:
//!
//! 1. **A dry run**: the backup (and an incremental one's earlier backups)
//!    restores into a scratch database, as a test restore does, so a bad
//!    key, a missing link or a backup from a newer Huxley fails before
//!    anything is touched.
//! 2. **The new instance is emptied**: its `public` and `datasets` schemas
//!    are dropped and made again (the migrations make everything in them,
//!    extensions included).
//! 3. **The backup restores** into it, as `huxley backup restore` does, with
//!    its encryption keys adopted if it has them, then migrates to this
//!    Huxley's version.
//!
//! A failure in step 3 leaves an empty database: restart Huxley (it
//! migrates) and run `huxley admin bootstrap` again. Step 1 makes that rare.
//!
//! Afterwards every Huxley process on the database stops and is started
//! again by its supervisor (sc-428): [`announce_replaced`] tells them, and
//! [`watch_for_replacement`] hears it. Recovering in the process instead
//! would mean finding everything that read the database before (pooled
//! connections' cached statements, the key cache, settings, mailers, the
//! runner gateway's certificate, built-in packs) in every process,
//! including workers and schedulers elsewhere; starting again reads it all
//! afresh.

use std::collections::BTreeMap;

use huxley_crypto::Crypto;
use huxley_storage::Storage;
use secrecy::SecretString;
use sqlx::postgres::PgListener;
use sqlx::{Executor as _, PgPool};
use tokio_util::sync::CancellationToken;

use super::{Earlier, Identities, Opening, RestoreOptions, Restored, source, test_restore};

/// A backup in a bucket, and what reading it needs.
pub struct From {
    /// `s3://bucket/key` or `az://container/key`.
    pub url: String,
    /// The provider's settings: `aws_access_key_id`, `aws_secret_access_key`,
    /// `aws_region`, `aws_endpoint`; `azure_storage_account_name`,
    /// `azure_storage_access_key`.
    pub options: BTreeMap<String, SecretString>,
    pub identities: Identities,
    /// Restore the stored files too.
    pub files: bool,
}

impl std::fmt::Debug for From {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("From")
            .field("url", &self.url)
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}

fn opener(from: &From) -> impl Fn(String) -> Opening<'static> + Sync + '_ {
    move |name: String| -> Opening<'static> {
        let at = source::beside(&from.url, &name);
        let options = from.options.clone();
        Box::pin(async move {
            let at = at.ok_or("it isn't next to the backup")?;
            source::open_url(&at, options).await.map(|(_, s)| s)
        })
    }
}

/// Empties the database `owner` connects to: every schema the migrations
/// make. Refuses one whose setup is complete.
async fn wipe(owner: &PgPool) -> Result<(), String> {
    let done: Option<bool> =
        sqlx::query_scalar("SELECT completed_at IS NOT NULL FROM instance_setup LIMIT 1")
            .fetch_optional(owner)
            .await
            .map_err(|e| format!("reading setup: {e}"))?;
    if done == Some(true) {
        return Err("setup is complete here: this instance can't be replaced".into());
    }
    let err = |e: sqlx::Error| format!("emptying the database: {e}");
    // A table at a time: dropping the schemas at once locks every table,
    // index and sequence in one transaction, more than PostgreSQL's lock
    // table holds.
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT format('%I.%I', n.nspname, c.relname) FROM pg_class c \
           JOIN pg_namespace n ON n.oid = c.relnamespace \
          WHERE n.nspname IN ('public', 'datasets') AND c.relkind IN ('r', 'p') \
            AND NOT c.relispartition ORDER BY 1",
    )
    .fetch_all(owner)
    .await
    .map_err(err)?;
    for table in tables {
        owner
            .execute(sqlx::AssertSqlSafe(format!(
                "DROP TABLE IF EXISTS {table} CASCADE"
            )))
            .await
            .map_err(err)?;
    }
    owner
        .execute(
            "DROP SCHEMA IF EXISTS datasets CASCADE; \
             DROP SCHEMA public CASCADE; \
             CREATE SCHEMA public; \
             GRANT USAGE ON SCHEMA public TO PUBLIC;",
        )
        .await
        .map_err(err)?;
    Ok(())
}

/// Replaces this new instance with the backup `from`: see the module.
/// `say` hears how it goes.
pub async fn replace_instance(
    owner: &PgPool,
    storage: &Storage,
    crypto: &Crypto,
    from: &From,
    say: &(dyn Fn(String) + Sync),
) -> Result<Restored, String> {
    let open = opener(from);
    let earlier: Earlier<'_, '_> = &open;
    say(format!("Checking {} in a scratch database…", from.url));
    let (_, input) = source::open_url(&from.url, from.options.clone()).await?;
    let checked =
        test_restore::restore_into_scratch(owner, input, from.identities.clone(), Some(earlier))
            .await
            .map_err(|e| format!("the backup doesn't restore, and nothing was changed: {e}"))?;
    say(format!(
        "It restores: {} tables, {} rows, {} files. Replacing this instance…",
        checked.summary.tables, checked.summary.rows, checked.summary.files
    ));
    wipe(owner).await?;
    let (_, input) = source::open_url(&from.url, from.options.clone()).await?;
    let restored = super::restore(
        owner,
        from.files.then_some(storage),
        input,
        from.identities.clone(),
        RestoreOptions {
            replace: false,
            files: from.files,
        },
        Some(earlier),
        Some(crypto),
        say,
    )
    .await
    .map_err(|e| {
        format!(
            "the restore failed and the database is empty: restart Huxley and run `huxley admin bootstrap` again ({e})"
        )
    })?;
    huxley_db::migrate(owner)
        .await
        .map_err(|e| format!("restored, but migrating to this version failed: {e}"))?;
    say("Restored and migrated.".into());
    Ok(restored)
}

/// Where a replaced database is announced (sc-428).
pub const REPLACED_CHANNEL: &str = "huxley_database_replaced";

/// How often a process looks for a restore it may not have heard of
/// (sc-436): one cheap query.
pub const REPLACED_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Records that this database was replaced (sc-436): a row in
/// `database_replacements` for the OID of `public.instance_setup`, new
/// each time the schema is made again (as [`replace_instance`] does). Only
/// the database owner can write one, so a process can trust it where it
/// can't trust a `NOTIFY`, and it outlasts a process that wasn't listening.
pub async fn mark_replaced(owner: &PgPool) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO database_replacements (instance_setup_oid) \
         SELECT to_regclass('public.instance_setup')::oid::int8 \
         ON CONFLICT (instance_setup_oid) DO UPDATE SET replaced_at = clock_timestamp()",
    )
    .execute(owner)
    .await
    .map(|_| ())
    .map_err(|e| format!("recording the restore: {e}"))
}

/// Tells every Huxley process on this database that it was replaced: each
/// stops, to be started again by its supervisor (sc-428). Their connection
/// pools cached statements for the tables that were dropped, and much of
/// what they read at startup (settings, keys, mailers, certificates) was
/// the new instance's. [`mark_replaced`] first, for a process that misses
/// the `NOTIFY` (sc-436).
pub async fn announce_replaced(owner: &PgPool) -> Result<(), String> {
    mark_replaced(owner).await?;
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(REPLACED_CHANNEL)
        .execute(owner)
        .await
        .map(|_| ())
        .map_err(|e| format!("announcing the restore: {e}"))
}

/// Whether the database was replaced since `since` (the database's clock):
/// [`mark_replaced`] recorded the tables it has now, after that. A row a
/// backup brought along names tables that are gone, so it doesn't count.
async fn replaced_since(pool: &PgPool, since: time::OffsetDateTime) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM database_replacements \
          WHERE instance_setup_oid = to_regclass('public.instance_setup')::oid::int8 \
            AND replaced_at > $1)",
    )
    .bind(since)
    .fetch_one(pool)
    .await
}

/// Waits until this process's database is replaced under it, then returns
/// `true`; or until `stop`, then `false`. See
/// [`watch_for_replacement_every`]; this checks every
/// [`REPLACED_CHECK_EVERY`].
pub async fn watch_for_replacement(pool: &PgPool, stop: &CancellationToken) -> bool {
    watch_for_replacement_every(pool, stop, REPLACED_CHECK_EVERY).await
}

/// Waits until this process's database is replaced under it, then returns
/// `true`; or until `stop`, then `false`. Replaced means [`mark_replaced`]
/// recorded it after this started: checked when a `NOTIFY` on
/// [`REPLACED_CHANNEL`] comes (anyone may send one, so it only says when to
/// look), whenever the LISTEN connection comes back after it was lost
/// (a `NOTIFY` sent meanwhile is gone), and every `every` besides (sc-436).
/// `pool` must reach PostgreSQL directly: LISTEN needs a session of its
/// own.
pub async fn watch_for_replacement_every(
    pool: &PgPool,
    stop: &CancellationToken,
    every: std::time::Duration,
) -> bool {
    let pause = std::time::Duration::from_secs(5);
    let started: time::OffsetDateTime = loop {
        match sqlx::query_scalar("SELECT now()").fetch_one(pool).await {
            Ok(at) => break at,
            Err(e) => {
                tracing::debug!(error = %e, "can't reach the database yet");
                tokio::select! {
                    () = stop.cancelled() => return false,
                    () = tokio::time::sleep(pause) => {}
                }
            }
        }
    };
    let check = |why: &'static str| async move {
        match replaced_since(pool, started).await {
            Ok(true) => {
                tracing::info!(why, "the database was replaced");
                true
            }
            Ok(false) => false,
            // Mid-restore the tables come and go: look again later.
            Err(e) => {
                tracing::debug!(error = %e, why, "can't check whether the database was replaced");
                false
            }
        }
    };
    let listening = async {
        loop {
            let mut listener = match PgListener::connect_with(pool).await {
                Ok(listener) => listener,
                Err(e) => {
                    tracing::warn!(error = %e, "the restore listener can't connect");
                    tokio::time::sleep(pause).await;
                    continue;
                }
            };
            listener.eager_reconnect(true);
            if let Err(e) = listener.listen(REPLACED_CHANNEL).await {
                tracing::warn!(error = %e, "LISTEN failed");
                tokio::time::sleep(pause).await;
                continue;
            }
            // Listening (again): anything announced before now is missed.
            if check("listening").await {
                return;
            }
            loop {
                match listener.try_recv().await {
                    Ok(Some(_)) => {
                        if check("notified").await {
                            return;
                        }
                        tracing::warn!(
                            "told the database was replaced, but no restore is recorded since this started: ignored"
                        );
                    }
                    // Lost and connected again (LISTEN too).
                    Ok(None) => {
                        tracing::warn!("the restore listener reconnected");
                        if check("reconnected").await {
                            return;
                        }
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "the restore listener disconnected");
                        tokio::time::sleep(pause).await;
                        break;
                    }
                }
            }
        }
    };
    let polling = async {
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        loop {
            tick.tick().await;
            if check("timer").await {
                return;
            }
        }
    };
    tokio::select! {
        () = stop.cancelled() => false,
        () = listening => true,
        () = polling => true,
    }
}
