//! `/api/v1/setup/restore`: the setup wizard's Restore From Backup (sc-328,
//! ADR-145 amended). The choice is the wizard's first after the owner's
//! passkey and account steps: start new, or make this instance the one in a
//! backup.
//!
//! Who can: only the root owner while setup isn't complete, as for every
//! other setup step. That owner signed in with the one-time password
//! `huxley admin bootstrap` printed on the server, added a passkey (ADR-124)
//! and replaced the password, so whoever merely reaches the wizard first
//! can't. And it needs the backup's private key, which the server never has.
//!
//! The restore runs in this process, in the background; `GET` says how it
//! goes. Afterwards the database is the backup's: this session is gone, and
//! the owner signs in with an account from the backup. Every Huxley
//! process on the database then stops, to be started again by its
//! supervisor, and reads the restored database afresh (sc-428,
//! `backup::replace::announce_replaced`); the wizard waits for it.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use http::StatusCode;
use huxley_core::{RequestContext, Via};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::backup;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::authz::Authed;
use crate::setup_routes::owner_during_setup;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/setup/restore", get(progress).post(start))
        .route("/setup/restore/state", get(public_state))
}

/// How a restore from the wizard is going, in this process.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = SetupRestoreProgress)]
pub struct Progress {
    /// `idle`, `running`, `succeeded` or `failed`.
    pub status: String,
    /// What it's done so far, a line each.
    pub lines: Vec<String>,
    pub error: Option<String>,
}

static PROGRESS: LazyLock<Arc<Mutex<Progress>>> = LazyLock::new(|| {
    Arc::new(Mutex::new(Progress {
        status: "idle".into(),
        ..Progress::default()
    }))
});

fn current() -> Progress {
    PROGRESS.lock().expect("progress lock").clone()
}

/// Where the backup is, and the key that opens it.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupRestoreRequest {
    /// `s3://bucket/folder/huxley-backup-….tar.gz.age` or
    /// `az://container/folder/…`. For an incremental backup, the earlier
    /// ones are read from the same folder.
    pub url: String,
    /// S3: access key id, secret, region, and endpoint (for S3-compatible
    /// storage). Empty: from the server's environment.
    #[serde(default)]
    pub access_key_id: String,
    #[serde(default)]
    #[schema(format = Password)]
    pub secret_access_key: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub endpoint: String,
    /// Azure: the storage account and its key.
    #[serde(default)]
    pub account_name: String,
    #[serde(default)]
    #[schema(format = Password)]
    pub account_key: String,
    /// The age private key (`AGE-SECRET-KEY-…`), one a line. Kept in
    /// memory for the restore only.
    #[schema(format = Password)]
    pub private_key: String,
    /// Restore the stored files too (default on).
    #[serde(default = "yes")]
    pub include_files: bool,
}

const fn yes() -> bool {
    true
}

impl std::fmt::Debug for SetupRestoreRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupRestoreRequest")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// How long after a restore the processes restart: the wizard looks every
/// few seconds.
const RESTART_AFTER: std::time::Duration = std::time::Duration::from_secs(4);

/// [`record`], on a connection of its own.
async fn record_afresh(
    owner: &sqlx::PgPool,
    url: &str,
    by: &str,
    restored: &backup::Restored,
) -> Result<(), String> {
    let fresh = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(owner.connect_options().as_ref().clone())
        .await
        .map_err(|e| e.to_string())?;
    let result = record(&fresh, url, by, restored).await;
    fresh.close().await;
    result
}

/// Audits the restore in the restored instance.
async fn record(
    db: &sqlx::PgPool,
    url: &str,
    by: &str,
    restored: &backup::Restored,
) -> Result<(), String> {
    let mut tx = begin_scoped(db, &OrgScope::System)
        .await
        .map_err(|e| e.to_string())?;
    audit::record(
        &mut tx,
        &RequestContext::system(Via::System),
        AuditRecord::new("setup.restored_from_backup").details(serde_json::json!({
            "url": url,
            "by": by,
            "backupMadeAt": restored.manifest.created_at,
            "huxleyVersion": restored.manifest.huxley_version,
            "tables": restored.summary.tables,
            "rows": restored.summary.rows,
            "files": restored.summary.files,
            "keysAdopted": restored.keys.map(|k| k.0),
        })),
    )
    .await
    .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())
}

fn invalid(field: &str, message: &str) -> ApiError {
    ApiError::validation().with_field_error(format!("/{field}"), message.to_owned())
}

fn options(body: &SetupRestoreRequest) -> BTreeMap<String, SecretString> {
    let mut options = BTreeMap::new();
    let mut put = |k: &str, v: &str| {
        if !v.trim().is_empty() {
            options.insert(k.to_owned(), SecretString::from(v.trim().to_owned()));
        }
    };
    put("aws_access_key_id", &body.access_key_id);
    put("aws_secret_access_key", &body.secret_access_key);
    put("aws_region", &body.region);
    put("aws_endpoint", &body.endpoint);
    if body.endpoint.trim().starts_with("http://") {
        put("aws_allow_http", "true");
    }
    put("azure_storage_account_name", &body.account_name);
    put("azure_storage_access_key", &body.account_key);
    options
}

/// How the wizard's restore is going (the root owner, during setup).
#[utoipa::path(get, path = "/api/v1/setup/restore", operation_id = "get_setup_restore", tag = "setup",
    responses((status = 200, body = Progress)))]
pub async fn progress(State(state): State<AppState>, authed: Authed) -> ApiResult<Json<Progress>> {
    owner_during_setup(&state, &authed).await?;
    Ok(Json(current()))
}

/// Whether a wizard restore is running or done, without its details: after
/// one succeeds, the session that started it is gone.
#[utoipa::path(get, path = "/api/v1/setup/restore/state", operation_id = "get_setup_restore_state", tag = "setup",
    responses((status = 200, body = Progress)))]
pub async fn public_state() -> Json<Progress> {
    let p = current();
    Json(Progress {
        status: p.status,
        lines: Vec::new(),
        error: None,
    })
}

/// Starts making this new instance the one in a backup. Only the root
/// owner, with their passkey and own password, while setup isn't complete.
#[utoipa::path(post, path = "/api/v1/setup/restore", operation_id = "start_setup_restore", tag = "setup",
    request_body = SetupRestoreRequest,
    responses((status = 202, body = Progress),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 503, body = ApiError, content_type = "application/problem+json")))]
pub async fn start(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetupRestoreRequest>,
) -> ApiResult<(StatusCode, Json<Progress>)> {
    let setup = owner_during_setup(&state, &authed).await?;
    if setup.account_done_at.is_none() {
        return Err(ApiError::conflict(
            "Set your name and a new password first.",
        ));
    }
    let Some(owner) = state.owner_db.clone() else {
        return Err(ApiError::unavailable(
            "This server has no database owner connection: restore with `huxley backup restore`.",
        ));
    };
    let url = body.url.trim().to_owned();
    if !(url.starts_with("s3://") || url.starts_with("az://")) {
        return Err(invalid("url", "An s3:// or az:// URL of the backup file."));
    }
    if url.ends_with('/') {
        return Err(invalid("url", "Name the backup file, not its folder."));
    }
    let identities =
        backup::parse_identities(&body.private_key).map_err(|m| invalid("privateKey", &m))?;
    // The backup is checked in a scratch database first: say now if the
    // login can't make one (sc-428).
    if let Err(m) = backup::test_restore::check_can_create_databases(&owner).await {
        return Err(ApiError::conflict(crate::backup_routes::sentence(&m)));
    }
    let from = backup::replace::From {
        url,
        options: options(&body),
        identities,
        files: body.include_files,
    };
    {
        let mut p = PROGRESS.lock().expect("progress lock");
        if p.status == "running" {
            return Err(ApiError::conflict("A restore is already running."));
        }
        *p = Progress {
            status: "running".into(),
            lines: vec![format!("Restoring {}…", from.url)],
            error: None,
        };
    }
    tracing::warn!(url = %from.url, by = %authed.user.auth.user.id, "replacing this new instance with a backup (setup wizard)");
    let (storage, crypto) = (state.storage.clone(), state.crypto.clone());
    let by = authed.user.auth.user.email.clone();
    tokio::spawn(async move {
        let say = |line: String| {
            tracing::info!(message = %line, "setup restore");
            PROGRESS.lock().expect("progress lock").lines.push(line);
        };
        let result =
            backup::replace::replace_instance(&owner, &storage, &crypto, &from, &say).await;
        if let Ok(restored) = &result {
            // In the restored database's audit log: the old one is gone.
            // On a new connection: this process's pooled ones cached
            // statements for the tables that were dropped.
            if let Err(e) = record_afresh(&owner, &from.url, &by, restored).await {
                tracing::warn!(error = %e, "couldn't audit the setup restore");
            }
        }
        let restored = {
            let mut p = PROGRESS.lock().expect("progress lock");
            match result {
                Ok(restored) => {
                    p.lines.push(format!(
                        "Done: {} tables, {} rows, {} files from the backup made {}.",
                        restored.summary.tables,
                        restored.summary.rows,
                        restored.summary.files,
                        restored.manifest.created_at
                    ));
                    p.lines.push(
                        "Huxley is restarting to read the restored database. Then sign in \
                         with an account from the backup."
                            .into(),
                    );
                    p.status = "succeeded".into();
                    true
                }
                Err(e) => {
                    tracing::error!(error = %e, "the setup wizard's restore failed");
                    p.status = "failed".into();
                    p.error = Some(e);
                    false
                }
            }
        };
        if restored {
            // Every server process stops and is started again (this one
            // too): give the wizard a moment to see it's done first.
            tokio::time::sleep(RESTART_AFTER).await;
            tracing::warn!("the database was replaced: restarting every Huxley process");
            if let Err(e) = backup::replace::announce_replaced(&owner).await {
                tracing::error!(error = %e, "couldn't tell Huxley's processes to restart");
                PROGRESS.lock().expect("progress lock").lines.push(
                    "Restart Huxley now (every server process: they remember the database \
                     that was here)."
                        .into(),
                );
            }
        }
    });
    Ok((StatusCode::ACCEPTED, Json(current())))
}
