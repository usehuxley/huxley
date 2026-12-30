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

/// Which tables the database has: the OID of `instance_setup`, new each
/// time the schema is made again (as [`replace_instance`] does). `None`
/// while there's no such table.
async fn generation(pool: &PgPool) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT to_regclass('public.instance_setup')::oid::int8")
        .fetch_one(pool)
        .await
}

/// Tells every Huxley process on this database that it was replaced: each
/// stops, to be started again by its supervisor (sc-428). Their connection
/// pools cached statements for the tables that were dropped, and much of
/// what they read at startup (settings, keys, mailers, certificates) was
/// the new instance's.
pub async fn announce_replaced(owner: &PgPool) -> Result<(), String> {
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(REPLACED_CHANNEL)
        .execute(owner)
        .await
        .map(|_| ())
        .map_err(|e| format!("announcing the restore: {e}"))
}

/// Waits until this process's database is replaced under it (announced,
/// and its tables are new since this started: anyone may `NOTIFY`, nobody
/// but the owner can remake the tables), then returns `true`; or until
/// `stop`, then `false`. `pool` must reach PostgreSQL directly: LISTEN
/// needs a session of its own.
pub async fn watch_for_replacement(pool: &PgPool, stop: &CancellationToken) -> bool {
    let pause = std::time::Duration::from_secs(5);
    let started = loop {
        match generation(pool).await {
            Ok(g) => break g,
            Err(e) => {
                tracing::debug!(error = %e, "can't read the database's tables yet");
                tokio::select! {
                    () = stop.cancelled() => return false,
                    () = tokio::time::sleep(pause) => {}
                }
            }
        }
    };
    while !stop.is_cancelled() {
        let mut listener = match PgListener::connect_with(pool).await {
            Ok(listener) => listener,
            Err(e) => {
                tracing::warn!(error = %e, "the restore listener can't connect");
                tokio::select! {
                    () = stop.cancelled() => return false,
                    () = tokio::time::sleep(pause) => continue,
                }
            }
        };
        if let Err(e) = listener.listen(REPLACED_CHANNEL).await {
            tracing::warn!(error = %e, "LISTEN failed");
            tokio::select! {
                () = stop.cancelled() => return false,
                () = tokio::time::sleep(pause) => continue,
            }
        }
        loop {
            tokio::select! {
                () = stop.cancelled() => return false,
                received = listener.recv() => match received {
                    Ok(_) => match generation(pool).await {
                        Ok(now) if now != started => return true,
                        Ok(_) => tracing::warn!(
                            "told the database was replaced, but its tables are the ones it had: ignored"
                        ),
                        Err(e) => tracing::warn!(error = %e, "checking the database after a restore"),
                    },
                    Err(e) => {
                        tracing::warn!(error = %e, "the restore listener disconnected");
                        break;
                    }
                }
            }
        }
    }
    false
}
