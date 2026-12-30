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

use std::collections::BTreeMap;

use huxley_crypto::Crypto;
use huxley_storage::Storage;
use secrecy::SecretString;
use sqlx::{Executor as _, PgPool};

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
