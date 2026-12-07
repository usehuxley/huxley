//! Dispatch (§6.10.5.4), on the Huxley server, never in the gateway: the
//! dispatch key and building tasks.
//!
//! The dispatch key's seeds are encrypted with the provider's data key; the
//! gateway's database role can't read them. A task is built per device,
//! signed, and then checked with the **same verifier the agent runs**
//! (`huxley_agent_proto::task::verify`) against the current policy before
//! it's queued, so a task the device would refuse is refused here, with a
//! clear reason, instead.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{self, Approval};
use huxley_agent_crypto::{PublicKey, SignatureSuite, SigningKey};
use huxley_agent_proto::policy::DispatchKey;
use huxley_agent_proto::task::{self, Device, Envelope, Limits, Task};
use huxley_core::RequestContext;
use huxley_crypto::{Binding, Crypto};
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::registry::{RegistryError, RegistryResult};

const PURPOSE: &str = "agent_dispatch_key";
/// How long a dispatch key is listed for.
const KEY_LIFETIME: Duration = Duration::days(365);
/// Runs on more devices than this, or on several clients, need a passkey
/// confirmation (§6.10.5.4); until that lands they're refused.
pub const MAX_DEVICES: usize = 25;
pub const DEFAULT_TIMEOUT_SECS: u32 = 300;
pub const MAX_TIMEOUT_SECS: u32 = 3600;
pub const DEFAULT_EXPIRY_MINUTES: u32 = 60;
pub const MAX_EXPIRY_MINUTES: u32 = 7 * 24 * 60;
/// Output reported per task (stdout and stderr together).
pub const MAX_OUTPUT_BYTES: u32 = 512 * 1024;

#[allow(clippy::needless_pass_by_value)] // used as map_err(db)
fn db(e: huxley_db::DbError) -> RegistryError {
    RegistryError::Invalid(e.to_string())
}

fn invalid(message: impl Into<String>) -> RegistryError {
    RegistryError::Invalid(message.into())
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    id: Uuid,
    public_key: String,
    sealed_seeds: Vec<u8>,
    not_after: OffsetDateTime,
}

/// The provider's live dispatch keys, as the next policy lists them.
pub async fn policy_keys(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> RegistryResult<Vec<DispatchKey>> {
    let rows: Vec<(String, OffsetDateTime)> = sqlx::query_as(
        "SELECT public_key, not_after FROM agent_dispatch_keys \
          WHERE org_id = $1 AND retired_at IS NULL AND not_after > now() ORDER BY created_at",
    )
    .bind(org_id)
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(text, not_after)| {
            Ok(DispatchKey {
                key: PublicKey::from_text(&text).map_err(|e| invalid(e.to_string()))?,
                not_after: not_after.unix_timestamp(),
            })
        })
        .collect()
}

/// Makes the provider's dispatch key if it has no live one (renewing it a
/// month before it lapses). Returns the newest key's public half.
pub async fn ensure_key(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    org_id: Uuid,
) -> RegistryResult<PublicKey> {
    let newest: Option<(String, OffsetDateTime)> = sqlx::query_as(
        "SELECT public_key, not_after FROM agent_dispatch_keys \
          WHERE org_id = $1 AND retired_at IS NULL ORDER BY created_at DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((text, not_after)) = newest
        && not_after > OffsetDateTime::now_utc() + Duration::days(30)
    {
        return PublicKey::from_text(&text).map_err(|e| invalid(e.to_string()));
    }
    let key =
        SigningKey::generate(SignatureSuite::Ed25519MlDsa87).map_err(|e| invalid(e.to_string()))?;
    let public = key.public();
    let id = Uuid::now_v7();
    let sealed = crypto
        .encrypt(
            org_id,
            Binding {
                purpose: PURPOSE,
                record: id,
            },
            key.seeds(),
        )
        .await?;
    sqlx::query(
        "INSERT INTO agent_dispatch_keys (id, org_id, public_key, fingerprint, sealed_seeds, not_after) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(org_id)
    .bind(public.to_text())
    .bind(public.fingerprint().to_string())
    .bind(sealed)
    .bind(OffsetDateTime::now_utc() + KEY_LIFETIME)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.dispatch_key_created")
            .org(org_id)
            .details(json!({ "fingerprint": public.fingerprint().to_string() })),
    )
    .await
    .map_err(db)?;
    Ok(public)
}

/// The newest live dispatch key the current policy lists, unlocked.
async fn signing_key(
    conn: &mut PgConnection,
    crypto: &Crypto,
    org_id: Uuid,
    listed: &[DispatchKey],
) -> RegistryResult<SigningKey> {
    let rows: Vec<KeyRow> = sqlx::query_as(
        "SELECT id, public_key, sealed_seeds, not_after FROM agent_dispatch_keys \
          WHERE org_id = $1 AND retired_at IS NULL AND not_after > now() ORDER BY created_at DESC",
    )
    .bind(org_id)
    .fetch_all(conn)
    .await?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    for row in rows {
        let Ok(public) = PublicKey::from_text(&row.public_key) else {
            continue;
        };
        if !listed.iter().any(|k| k.key == public && k.not_after > now) {
            continue;
        }
        let seeds = crypto
            .decrypt(
                Binding {
                    purpose: PURPOSE,
                    record: row.id,
                },
                &row.sealed_seeds,
            )
            .await?;
        let key = SigningKey::from_seeds(SignatureSuite::Ed25519MlDsa87, &seeds)
            .map_err(|e| invalid(e.to_string()))?;
        if key.public() == public && row.not_after.unix_timestamp() > now {
            return Ok(key);
        }
    }
    Err(invalid(
        "the signed policy doesn't list a live dispatch key yet: sign the draft policy with huxley-root and upload it",
    ))
}

/// The approvals stored for a script version (live approvers only).
async fn stored_approvals(
    conn: &mut PgConnection,
    script_id: Uuid,
    version: i32,
) -> RegistryResult<Vec<Approval>> {
    let rows: Vec<(sqlx::types::Json<Approval>,)> = sqlx::query_as(
        "SELECT a.approval FROM agent_script_approvals a \
           JOIN agent_approvers p ON p.id = a.approver_id \
          WHERE a.script_id = $1 AND a.version = $2 AND p.revoked_at IS NULL ORDER BY a.created_at",
    )
    .bind(script_id)
    .bind(version)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|(a,)| a.0).collect())
}

/// What to run, where.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewAgentTasks)]
pub struct NewTasks {
    pub script_id: Uuid,
    /// The approved version to run (default: the published one).
    #[serde(default)]
    pub version: Option<i32>,
    pub device_ids: Vec<Uuid>,
    /// The run's parameters, checked against the approved schema.
    #[serde(default = "empty_object")]
    pub parameters: serde_json::Value,
    #[serde(default)]
    pub timeout_secs: Option<u32>,
    /// How long a device that's offline may still pick it up.
    #[serde(default)]
    pub expires_in_minutes: Option<u32>,
}

/// The workflow step attempt that makes tasks (`core.agent.run_script`).
#[derive(Debug, Clone)]
pub struct StepLink {
    pub run_id: Uuid,
    pub step_key: String,
    pub attempt: i32,
}

/// The tasks a workflow step attempt made, if any.
pub async fn tasks_for_step(
    conn: &mut PgConnection,
    link: &StepLink,
) -> RegistryResult<Vec<TaskView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{TASK_VIEW} WHERE t.run_id = $1 AND t.step_key = $2 AND t.attempt = $3 ORDER BY d.hostname"
    )))
    .bind(link.run_id)
    .bind(&link.step_key)
    .bind(link.attempt)
    .fetch_all(conn)
    .await?)
}

fn empty_object() -> serde_json::Value {
    json!({})
}

/// A task, as people see it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentTask)]
pub struct TaskView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub device_id: Uuid,
    pub hostname: String,
    pub script_id: Uuid,
    pub version: i32,
    pub script_name: String,
    /// queued, delivered, accepted, rejected, running, succeeded, failed,
    /// `timed_out` or expired.
    pub status: String,
    pub reason: Option<String>,
    pub exit_code: Option<i32>,
    /// As the device reported it: untrusted text.
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub output_truncated: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub delivered_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub accepted_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

const TASK_VIEW: &str = "SELECT t.id, t.org_id, t.device_id, d.hostname, t.script_id, t.version, \
    s.name AS script_name, \
    CASE WHEN t.status IN ('queued', 'delivered') AND t.expires_at <= now() THEN 'expired' ELSE t.status END AS status, \
    t.reason, t.exit_code, t.stdout, t.stderr, t.output_truncated, t.expires_at, t.created_by, \
    t.created_at, t.delivered_at, t.accepted_at, t.finished_at \
    FROM agent_tasks t JOIN agent_devices d ON d.id = t.device_id JOIN scripts s ON s.id = t.script_id";

pub async fn get_task(conn: &mut PgConnection, id: Uuid) -> RegistryResult<TaskView> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{TASK_VIEW} WHERE t.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(RegistryError::NotFound)
}

/// The newest tasks, by device or script (run in the caller's scope).
pub async fn list_tasks(
    conn: &mut PgConnection,
    device_id: Option<Uuid>,
    script_id: Option<Uuid>,
    limit: i64,
) -> RegistryResult<Vec<TaskView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{TASK_VIEW} WHERE ($1::uuid IS NULL OR t.device_id = $1) \
           AND ($2::uuid IS NULL OR t.script_id = $2) ORDER BY t.created_at DESC LIMIT $3"
    )))
    .bind(device_id)
    .bind(script_id)
    .bind(limit.clamp(1, 500))
    .fetch_all(conn)
    .await?)
}

#[derive(sqlx::FromRow)]
struct TargetDevice {
    id: Uuid,
    org_id: Uuid,
    provider_org_id: Option<Uuid>,
    status: String,
    hostname: String,
    ceiling: Option<String>,
}

fn random_nonce() -> RegistryResult<String> {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut bytes = [0u8; 32];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| invalid("no randomness"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Builds, signs, checks and queues one task per device. Run in system
/// scope after the caller's permissions are checked.
#[allow(clippy::too_many_lines)] // the checks, in the order a person reads them
pub async fn create_tasks(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    request: &NewTasks,
    link: Option<&StepLink>,
) -> RegistryResult<Vec<TaskView>> {
    let mut device_ids = request.device_ids.clone();
    device_ids.sort_unstable();
    device_ids.dedup();
    if device_ids.is_empty() {
        return Err(invalid("choose at least one device"));
    }
    let timeout = request.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if timeout == 0 || timeout > MAX_TIMEOUT_SECS {
        return Err(invalid(format!(
            "the timeout is 1 to {MAX_TIMEOUT_SECS} seconds"
        )));
    }
    let expiry = request.expires_in_minutes.unwrap_or(DEFAULT_EXPIRY_MINUTES);
    if expiry == 0 || expiry > MAX_EXPIRY_MINUTES {
        return Err(invalid("tasks expire after 1 minute to 7 days"));
    }
    let version = match request.version {
        Some(v) => v,
        None => sqlx::query_scalar::<_, Option<i32>>(
            "SELECT current_version FROM scripts WHERE id = $1",
        )
        .bind(request.script_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(RegistryError::NotFound)?
        .ok_or_else(|| invalid("the script isn't published yet"))?,
    };
    let target = crate::approvals::script_version(&mut *conn, request.script_id, version).await?;
    let provider = target.statement.provider_org_id;
    let policy = crate::approvals::current_policy(&mut *conn, provider)
        .await?
        .ok_or_else(|| invalid("the organization has no signed policy yet"))?;

    let devices: Vec<TargetDevice> = sqlx::query_as(
        "SELECT id, org_id, provider_org_id, status::text AS status, hostname, ceiling \
           FROM agent_devices WHERE id = ANY($1)",
    )
    .bind(&device_ids)
    .fetch_all(&mut *conn)
    .await?;
    if devices.len() != device_ids.len() {
        return Err(RegistryError::NotFound);
    }
    let mut clients: Vec<Uuid> = devices.iter().map(|d| d.org_id).collect();
    clients.sort_unstable();
    clients.dedup();
    if devices.len() > MAX_DEVICES || clients.len() > 1 {
        return Err(invalid(format!(
            "runs on more than {MAX_DEVICES} devices or on several clients need a passkey confirmation, which isn't available yet: run on fewer devices, one client at a time"
        )));
    }
    for d in &devices {
        if d.provider_org_id != Some(provider) {
            return Err(invalid(format!(
                "{} follows another provider's policy",
                d.hostname
            )));
        }
        if d.status != "active" {
            return Err(invalid(format!(
                "{} isn't active ({})",
                d.hostname, d.status
            )));
        }
        if !matches!(d.ceiling.as_deref(), Some("scripts" | "scripts+adhoc")) {
            return Err(invalid(format!(
                "{}'s installed ceiling doesn't allow scripts",
                d.hostname
            )));
        }
    }

    let key = signing_key(&mut *conn, crypto, provider, &policy.dispatch_keys).await?;
    let approvals = stored_approvals(&mut *conn, request.script_id, version).await?;
    let parameters_schema = sqlx::query_scalar::<_, serde_json::Value>(
        "SELECT parameters FROM script_versions WHERE script_id = $1 AND version = $2",
    )
    .bind(request.script_id)
    .bind(version)
    .fetch_one(&mut *conn)
    .await
    .map(|v| serde_json::to_string(&v).unwrap_or_default())?;
    let source = sqlx::query_scalar::<_, String>(
        "SELECT source FROM script_versions WHERE script_id = $1 AND version = $2",
    )
    .bind(request.script_id)
    .bind(version)
    .fetch_one(&mut *conn)
    .await?;
    let statement_b64 = URL_SAFE_NO_PAD.encode(&target.bytes);
    let now = OffsetDateTime::now_utc();
    let expires_at = now + Duration::minutes(i64::from(expiry));

    let mut created = Vec::new();
    for d in &devices {
        let envelope = Envelope {
            v: 1,
            task_id: Uuid::now_v7(),
            nonce: random_nonce()?,
            org_id: d.org_id,
            device_id: d.id,
            statement: URL_SAFE_NO_PAD.encode(approval::digest(&target.bytes)),
            parameters: request.parameters.clone(),
            not_before: now.unix_timestamp(),
            expires_at: expires_at.unix_timestamp(),
            run_as: target.statement.run_as.clone(),
            limits: Limits {
                timeout_secs: timeout,
                output_bytes: MAX_OUTPUT_BYTES,
            },
            secrets_sha384: None,
        };
        let built = Task {
            envelope: envelope.sign(&key).map_err(|e| invalid(e.to_string()))?,
            statement: statement_b64.clone(),
            approvals: approvals.clone(),
            source: source.clone(),
            parameters_schema: parameters_schema.clone(),
            secrets: None,
        };
        // Exactly the device's checks (its installed ceiling was checked
        // above from what it reports).
        task::verify(
            &built,
            &policy,
            &Device {
                device_id: d.id,
                org_id: d.org_id,
                scripts_allowed: true,
            },
            now.unix_timestamp(),
            |_| false,
        )
        .map_err(|e| invalid(format!("{} would refuse it: {e}", d.hostname)))?;
        sqlx::query(
            "INSERT INTO agent_tasks (id, org_id, provider_org_id, device_id, script_id, version, \
                                      task, expires_at, created_by, run_id, step_key, attempt) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(envelope.task_id)
        .bind(d.org_id)
        .bind(provider)
        .bind(d.id)
        .bind(request.script_id)
        .bind(version)
        .bind(sqlx::types::Json(&built))
        .bind(expires_at)
        .bind(ctx.actor.id())
        .bind(link.map(|l| l.run_id))
        .bind(link.map(|l| l.step_key.as_str()))
        .bind(link.map(|l| l.attempt))
        .execute(&mut *conn)
        .await?;
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("agent.task_created")
                .org(d.org_id)
                .details(json!({
                    "taskId": envelope.task_id,
                    "deviceId": d.id,
                    "scriptId": request.script_id,
                    "version": version,
                    "sourceSha384": target.statement.source_sha384,
                })),
        )
        .await
        .map_err(db)?;
        created.push(envelope.task_id);
    }
    let mut views = Vec::new();
    for id in created {
        views.push(get_task(&mut *conn, id).await?);
    }
    Ok(views)
}
