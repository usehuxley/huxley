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
use std::collections::BTreeMap;

use huxley_agent_crypto::{DeviceKemPublic, PublicKey, SignatureSuite, SigningKey};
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
/// Runs on more devices than this, or on several clients, need the
/// person's passkey (§6.10.5.4, the blast-radius guard).
pub const MAX_DEVICES: usize = 25;
/// No run, confirmed or not, goes to more devices than this.
pub const HARD_MAX_DEVICES: usize = 1000;
/// A person's sliding window: more devices than this in it needs a
/// passkey too, so a large run can't be split into small ones.
pub const WINDOW_DEVICES: i64 = 100;
pub const WINDOW: Duration = Duration::minutes(15);
/// How long a confirmation challenge is good for.
const CONFIRMATION_LIFETIME: Duration = Duration::minutes(5);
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
pub(crate) async fn signing_key(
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
    /// The vault item that fills each of the version's secret slots, by
    /// slot name. Every slot needs one, except a slot bound per client:
    /// each device's organization's binding fills it (an item given for a
    /// slot that's also limited to some items fills it where there's no
    /// binding). The caller needs `vault:reveal` where each item is, and
    /// an item must belong to each device's own organization or its
    /// provider. Each device gets the values sealed to its own key; they're
    /// never stored or logged in clear.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secrets: BTreeMap<String, Uuid>,
    /// The person's passkey over this run, when the run is large enough to
    /// need one (from `POST /api/v1/agents/tasks/confirm`).
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub confirmation: Option<RunConfirmation>,
}

/// A passkey's assertion over a run's confirmation statement.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunConfirmation {
    /// base64url of the statement's bytes.
    pub statement: String,
    pub assertion: huxley_agent_crypto::webauthn::Assertion,
}

/// A run, as a confirmation names it (device IDs sorted, nothing else).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfirmedRun {
    pub script_id: Uuid,
    pub version: Option<i32>,
    pub device_ids: Vec<Uuid>,
    pub parameters: serde_json::Value,
    pub timeout_secs: Option<u32>,
    pub expires_in_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secrets: BTreeMap<String, Uuid>,
}

impl ConfirmedRun {
    pub fn of(request: &NewTasks) -> Self {
        let mut device_ids = request.device_ids.clone();
        device_ids.sort_unstable();
        device_ids.dedup();
        Self {
            script_id: request.script_id,
            version: request.version,
            device_ids,
            parameters: request.parameters.clone(),
            timeout_secs: request.timeout_secs,
            expires_in_minutes: request.expires_in_minutes,
            secrets: request.secrets.clone(),
        }
    }
}

/// The organization of each vault item a run's secrets name, so the
/// caller can check it may reveal them (`vault:reveal` there). Run in
/// system scope.
pub async fn secret_item_orgs(
    conn: &mut PgConnection,
    secrets: &BTreeMap<String, Uuid>,
) -> RegistryResult<Vec<(Uuid, Uuid)>> {
    let mut ids: Vec<Uuid> = secrets.values().copied().collect();
    ids.sort_unstable();
    ids.dedup();
    let rows: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT id, org_id FROM vault_items WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(conn)
            .await?;
    if rows.len() != ids.len() {
        return Err(invalid("a vault item for a secret wasn't found"));
    }
    Ok(rows)
}

/// What a person's passkey signs to confirm a large run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfirmationStatement {
    /// `run-confirmation`.
    pub kind: String,
    pub user_id: Uuid,
    pub nonce: String,
    pub expires_at: i64,
    pub run: ConfirmedRun,
}

const CONFIRMATION_KIND: &str = "run-confirmation";

/// A confirmation challenge: the statement to sign, and its digest (the
/// passkey's challenge).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationChallenge {
    /// base64url of the statement's bytes.
    pub statement: String,
    /// base64url digest the passkey signs.
    pub challenge: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// Why the run needs it.
    pub reason: String,
}

/// Why a run needs the person's passkey, if it does. `user` is the person
/// starting it (None for workflows, which can't confirm).
pub async fn needs_confirmation(
    conn: &mut PgConnection,
    request: &NewTasks,
    user: Option<Uuid>,
) -> RegistryResult<Option<String>> {
    let run = ConfirmedRun::of(request);
    if run.device_ids.len() > HARD_MAX_DEVICES {
        return Err(invalid(format!(
            "a run goes to at most {HARD_MAX_DEVICES} devices"
        )));
    }
    if run.device_ids.len() > MAX_DEVICES {
        return Ok(Some(format!(
            "it targets {} devices (more than {MAX_DEVICES})",
            run.device_ids.len()
        )));
    }
    let clients: i64 =
        sqlx::query_scalar("SELECT count(DISTINCT org_id) FROM agent_devices WHERE id = ANY($1)")
            .bind(&run.device_ids)
            .fetch_one(&mut *conn)
            .await?;
    if clients > 1 {
        return Ok(Some(format!("it targets {clients} clients")));
    }
    if let Some(user) = user {
        let recent: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agent_tasks WHERE created_by = $1 AND created_at > $2",
        )
        .bind(user)
        .bind(OffsetDateTime::now_utc() - WINDOW)
        .fetch_one(&mut *conn)
        .await?;
        let total = recent + i64::try_from(run.device_ids.len()).unwrap_or(i64::MAX);
        if total > WINDOW_DEVICES {
            return Ok(Some(format!(
                "you'd reach {total} devices in {} minutes (more than {WINDOW_DEVICES})",
                WINDOW.whole_minutes()
            )));
        }
    }
    Ok(None)
}

/// A confirmation challenge for `user`'s run: a single-use statement naming
/// exactly this run.
pub async fn begin_confirmation(
    conn: &mut PgConnection,
    request: &NewTasks,
    user: Uuid,
    reason: String,
) -> RegistryResult<ConfirmationChallenge> {
    let provider: Uuid = sqlx::query_scalar("SELECT org_id FROM scripts WHERE id = $1")
        .bind(request.script_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(RegistryError::NotFound)?;
    let provider = crate::policy::provider_of(&mut *conn, provider).await?;
    sqlx::query("DELETE FROM agent_run_confirmations WHERE expires_at < now() - interval '1 day'")
        .execute(&mut *conn)
        .await?;
    let expires_at = OffsetDateTime::now_utc() + CONFIRMATION_LIFETIME;
    let statement = ConfirmationStatement {
        kind: CONFIRMATION_KIND.into(),
        user_id: user,
        nonce: random_nonce()?,
        expires_at: expires_at.unix_timestamp(),
        run: ConfirmedRun::of(request),
    };
    sqlx::query(
        "INSERT INTO agent_run_confirmations (nonce, org_id, user_id, expires_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(&statement.nonce)
    .bind(provider)
    .bind(user)
    .bind(expires_at)
    .execute(&mut *conn)
    .await?;
    let bytes = serde_json::to_vec(&statement).map_err(|e| invalid(e.to_string()))?;
    Ok(ConfirmationChallenge {
        challenge: URL_SAFE_NO_PAD.encode(approval::digest(&bytes)),
        statement: URL_SAFE_NO_PAD.encode(bytes),
        expires_at,
        reason,
    })
}

/// Checks `user`'s confirmation of exactly this run, made with `passkey`,
/// and uses it up.
pub async fn check_confirmation(
    conn: &mut PgConnection,
    request: &NewTasks,
    user: Uuid,
    confirmation: &RunConfirmation,
    passkey: &huxley_agent_crypto::webauthn::PasskeyCredential,
    expected_rp: (&str, &[&str]),
) -> RegistryResult<()> {
    let bytes = URL_SAFE_NO_PAD
        .decode(&confirmation.statement)
        .map_err(|_| invalid("the confirmation isn't base64url"))?;
    let statement: ConfirmationStatement =
        serde_json::from_slice(&bytes).map_err(|_| invalid("not a run confirmation"))?;
    if statement.kind != CONFIRMATION_KIND
        || statement.user_id != user
        || statement.run != ConfirmedRun::of(request)
    {
        return Err(invalid(
            "the confirmation is for another run; confirm this one",
        ));
    }
    if statement.expires_at <= OffsetDateTime::now_utc().unix_timestamp() {
        return Err(invalid("the confirmation expired; confirm again"));
    }
    huxley_agent_crypto::webauthn::verify_assertion(
        passkey,
        &confirmation.assertion,
        &huxley_agent_crypto::webauthn::Expected {
            rp_id: expected_rp.0,
            challenge: &approval::digest(&bytes),
            origins: expected_rp.1,
            user_verification: true,
        },
    )
    .map_err(|e| invalid(format!("the passkey confirmation doesn't verify: {e}")))?;
    let consumed = sqlx::query(
        "UPDATE agent_run_confirmations SET used_at = now() \
          WHERE nonce = $1 AND user_id = $2 AND used_at IS NULL AND expires_at > now()",
    )
    .bind(&statement.nonce)
    .bind(user)
    .execute(&mut *conn)
    .await?;
    if consumed.rows_affected() != 1 {
        return Err(invalid("that confirmation was already used; confirm again"));
    }
    Ok(())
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
    /// The script version it runs, or…
    pub script_id: Option<Uuid>,
    pub version: Option<i32>,
    /// …the ad-hoc run it's part of.
    pub adhoc_run_id: Option<Uuid>,
    /// The script's name, or the ad-hoc run's title.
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
    t.adhoc_run_id, coalesce(s.name, a.title, '') AS script_name, \
    CASE WHEN t.status IN ('queued', 'delivered') AND t.expires_at <= now() THEN 'expired' ELSE t.status END AS status, \
    t.reason, t.exit_code, t.stdout, t.stderr, t.output_truncated, t.expires_at, t.created_by, \
    t.created_at, t.delivered_at, t.accepted_at, t.finished_at \
    FROM agent_tasks t JOIN agent_devices d ON d.id = t.device_id \
    LEFT JOIN scripts s ON s.id = t.script_id LEFT JOIN agent_adhoc_runs a ON a.id = t.adhoc_run_id";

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
    kem_public: Vec<u8>,
}

pub(crate) fn random_nonce() -> RegistryResult<String> {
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
    confirmed: bool,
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
    let version = run_version(&mut *conn, request).await?;
    let target = crate::approvals::script_version(&mut *conn, request.script_id, version).await?;
    check_slots(&target.statement, &request.secrets)?;
    let provider = target.statement.provider_org_id;
    let policy = crate::approvals::current_policy(&mut *conn, provider)
        .await?
        .ok_or_else(|| invalid("the organization has no signed policy yet"))?;

    let devices: Vec<TargetDevice> = sqlx::query_as(
        "SELECT id, org_id, provider_org_id, status::text AS status, hostname, ceiling, kem_public \
           FROM agent_devices WHERE id = ANY($1)",
    )
    .bind(&device_ids)
    .fetch_all(&mut *conn)
    .await?;
    if devices.len() != device_ids.len() {
        return Err(RegistryError::NotFound);
    }
    // The blast-radius guard: on the server, against mistakes and a
    // compromised account (a compromised server is the devices' checks'
    // job).
    // Workflows have no person present: a standing approval of the
    // workflow version (a passkey, ahead of time) covers them instead.
    let user = if link.is_some() { None } else { ctx.actor.id() };
    if let Some(reason) = needs_confirmation(&mut *conn, request, user).await?
        && !confirmed
    {
        let mut clients: Vec<Uuid> = devices.iter().map(|d| d.org_id).collect();
        clients.sort_unstable();
        clients.dedup();
        let standing = match link {
            Some(l) => {
                crate::standing::covers(&mut *conn, l.run_id, devices.len(), clients.len()).await?
            }
            None => false,
        };
        if !standing {
            return Err(RegistryError::ConfirmationRequired(if link.is_some() {
                format!(
                    "this run needs a person's passkey: {reason}; give this workflow version a standing approval that covers it"
                )
            } else {
                format!("confirm this run with your passkey: {reason}")
            }));
        }
    }
    for d in &devices {
        // The client may have turned scripts off on its devices, or want
        // its own approvers to approve as well.
        let controls = crate::controls::get(&mut *conn, d.org_id).await?;
        if controls.ceiling == "inventory" {
            return Err(invalid(format!(
                "{}'s organization allows only inventory on its devices",
                d.hostname
            )));
        }
        if controls.co_approvals > 0 {
            let given: i64 = sqlx::query_scalar(
                "SELECT count(DISTINCT a.approver_id) FROM agent_script_approvals a \
                   JOIN agent_approvers p ON p.id = a.approver_id \
                  WHERE a.script_id = $1 AND a.version = $2 AND p.client_org_id = $3 \
                    AND p.revoked_at IS NULL",
            )
            .bind(request.script_id)
            .bind(version)
            .bind(d.org_id)
            .fetch_one(&mut *conn)
            .await?;
            if given < i64::from(controls.co_approvals) {
                return Err(invalid(format!(
                    "{}'s organization requires {} approval(s) from its own approvers ({given} so far)",
                    d.hostname, controls.co_approvals
                )));
            }
        }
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
    // Which item fills each slot on each device (bound slots from the
    // device's organization's binding), and a secret goes only to its own
    // client's devices (or comes from the provider): checked per device,
    // so a run across clients can't carry one client's credentials to
    // another.
    let targets: Vec<Target> = devices
        .iter()
        .map(|d| Target {
            id: d.id,
            org_id: d.org_id,
            provider_org_id: d.provider_org_id,
            hostname: d.hostname.clone(),
        })
        .collect();
    let plans = plan_secrets(&mut *conn, &target.statement, &request.secrets, &targets).await?;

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
    // The values, revealed once for the run (each reveal logged and
    // audited by the vault, naming the item, never the value) and only
    // ever held in memory: each device gets them sealed to its own key.
    let values = reveal_secrets(
        &mut *conn,
        crypto,
        ctx,
        request,
        &target.statement,
        &plans,
        link,
    )
    .await?;
    // Which item filled each slot is signed into the envelope when the
    // version limits or binds any slot, for the device to check; only
    // then, so older agents still read every other envelope.
    let name_items =
        !target.statement.secret_items.is_empty() || !target.statement.bound_secrets.is_empty();

    let mut created = Vec::new();
    for d in &devices {
        let task_id = Uuid::now_v7();
        let plan = plans.get(&d.id).cloned().unwrap_or_default();
        let sealed = match &values {
            None => None,
            Some(values) => {
                let clear = secrets_json(&plan.items, values)?;
                Some(
                    DeviceKemPublic::from_bytes(&d.kem_public)
                        .and_then(|k| k.seal(&clear, task_id.as_bytes()))
                        .map_err(|e| {
                            invalid(format!("couldn't seal the secrets to {}: {e}", d.hostname))
                        })?,
                )
            }
        };
        let envelope = Envelope {
            v: 1,
            task_id,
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
            secrets_sha384: sealed.as_ref().map(task::secrets_digest),
            secret_items: if name_items && sealed.is_some() {
                plan.items.clone()
            } else {
                BTreeMap::new()
            },
        };
        let built = Task {
            envelope: envelope.sign(&key).map_err(|e| invalid(e.to_string()))?,
            statement: statement_b64.clone(),
            approvals: approvals.clone(),
            source: source.clone(),
            parameters_schema: parameters_schema.clone(),
            secrets: sealed,
            bindings: plan.bindings.iter().map(|b| b.signed.clone()).collect(),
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
                adhoc_allowed: d.ceiling.as_deref() == Some("scripts+adhoc"),
            },
            now.unix_timestamp(),
            |_| false,
        )
        .map_err(|e| invalid(format!("{} would refuse it: {e}", d.hostname)))?;
        let binding_ids: Vec<Uuid> = plan.bindings.iter().map(|b| b.id).collect();
        sqlx::query(
            "INSERT INTO agent_tasks (id, org_id, provider_org_id, device_id, script_id, version, \
                                      task, expires_at, created_by, run_id, step_key, attempt, \
                                      binding_ids) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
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
        .bind(&binding_ids)
        .execute(&mut *conn)
        .await?;
        let bound: BTreeMap<&str, Uuid> = plan
            .bindings
            .iter()
            .map(|b| (b.slot.as_str(), b.id))
            .collect();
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
                    // Which vault item filled each slot (and the binding
                    // behind a bound one); never a value.
                    "secrets": plan.items,
                    "bindings": bound,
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

/// The version a run asks for, or the published one.
async fn run_version(conn: &mut PgConnection, request: &NewTasks) -> RegistryResult<i32> {
    match request.version {
        Some(v) => Ok(v),
        None => sqlx::query_scalar::<_, Option<i32>>(
            "SELECT current_version FROM scripts WHERE id = $1",
        )
        .bind(request.script_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(RegistryError::NotFound)?
        .ok_or_else(|| invalid("the script isn't published yet")),
    }
}

/// Checks a run's secrets against the version it runs (every slot
/// filled, nothing else, each from an item the version allows, and a
/// binding for each bound slot on each device's organization), before a
/// person confirms it. Run in system scope.
pub async fn check_run_secrets(conn: &mut PgConnection, request: &NewTasks) -> RegistryResult<()> {
    run_secret_item_orgs(conn, request).await.map(|_| ())
}

/// Every vault item a run would use, on every device (bound slots from
/// each device's organization's binding), with its organization: so the
/// caller can check it may reveal them (`vault:reveal` there). Run in
/// system scope.
pub async fn run_secret_item_orgs(
    conn: &mut PgConnection,
    request: &NewTasks,
) -> RegistryResult<Vec<(Uuid, Uuid)>> {
    let version = run_version(&mut *conn, request).await?;
    let target = crate::approvals::script_version(&mut *conn, request.script_id, version).await?;
    check_slots(&target.statement, &request.secrets)?;
    if target.statement.secrets.is_empty() {
        return Ok(Vec::new());
    }
    let targets: Vec<Target> = sqlx::query_as(
        "SELECT id, org_id, provider_org_id, hostname FROM agent_devices WHERE id = ANY($1)",
    )
    .bind(&request.device_ids)
    .fetch_all(&mut *conn)
    .await?;
    let plans = plan_secrets(&mut *conn, &target.statement, &request.secrets, &targets).await?;
    let mut items: BTreeMap<String, Uuid> = request.secrets.clone();
    for plan in plans.values() {
        for (slot, item) in &plan.items {
            items.insert(format!("{slot}:{item}"), *item);
        }
    }
    secret_item_orgs(conn, &items).await
}

/// Every slot the approved version declares is filled, nothing else, and
/// each restricted slot from one of the vault items the version allows. A
/// bound slot may be left out (bindings fill it); an item for it is only
/// a fallback, so the slot must be limited to some items too.
fn check_slots(
    statement: &task::ScriptStatement,
    given: &BTreeMap<String, Uuid>,
) -> RegistryResult<()> {
    let slots = &statement.secrets;
    if let Some(extra) = given.keys().find(|k| !slots.contains(k)) {
        return Err(invalid(if slots.is_empty() {
            format!(
                "this version declares no secrets, so {extra:?} can't be filled; add the slot to the script and have the new version approved"
            )
        } else {
            format!("this version declares no secret {extra:?}")
        }));
    }
    if let Some(missing) = slots
        .iter()
        .find(|s| !given.contains_key(*s) && !statement.bound_secrets.contains(s))
    {
        return Err(invalid(format!(
            "choose a vault item for the secret {missing:?}"
        )));
    }
    for (slot, item) in given {
        match statement.secret_items.get(slot) {
            Some(allowed) if !allowed.contains(item) => {
                return Err(invalid(format!(
                    "the vault item for the secret {slot:?} isn't one this version allows; choose one of its allowed items"
                )));
            }
            None if statement.bound_secrets.contains(slot) => {
                return Err(invalid(format!(
                    "the secret {slot:?} is bound per client: leave it empty, and each device's organization's binding fills it"
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

/// A device a run targets, as planning its secrets needs it.
#[derive(Debug, Clone, sqlx::FromRow)]
struct Target {
    id: Uuid,
    org_id: Uuid,
    provider_org_id: Option<Uuid>,
    hostname: String,
}

/// What one device gets: the item per slot, and the bindings behind the
/// bound ones.
#[derive(Debug, Clone, Default)]
struct Plan {
    items: BTreeMap<String, Uuid>,
    bindings: Vec<crate::bindings::Active>,
}

/// The vault item per slot on each device: a bound slot from the
/// binding for the device's organization (or, without one, the run's item
/// when the slot is limited to some items), the others from the run. Each
/// item must belong to the device's organization or its provider.
async fn plan_secrets(
    conn: &mut PgConnection,
    statement: &task::ScriptStatement,
    given: &BTreeMap<String, Uuid>,
    targets: &[Target],
) -> RegistryResult<BTreeMap<Uuid, Plan>> {
    let mut plans = BTreeMap::new();
    if statement.secrets.is_empty() {
        return Ok(plans);
    }
    let mut orgs: Vec<Uuid> = targets.iter().map(|t| t.org_id).collect();
    orgs.sort_unstable();
    orgs.dedup();
    let active = crate::bindings::active_for(
        &mut *conn,
        statement.script_id,
        &statement.bound_secrets,
        &orgs,
    )
    .await?;
    for t in targets {
        let mut plan = Plan::default();
        for slot in &statement.secrets {
            let binding = statement
                .bound_secrets
                .contains(slot)
                .then(|| {
                    active
                        .iter()
                        .find(|b| b.org_id == t.org_id && b.slot == *slot)
                })
                .flatten();
            if let Some(b) = binding {
                plan.items.insert(slot.clone(), b.item_id);
                plan.bindings.push(b.clone());
            } else if let Some(item) = given.get(slot) {
                plan.items.insert(slot.clone(), *item);
            } else {
                return Err(invalid(format!(
                    "{}'s organization has no approved binding for the secret {slot:?}: bind one of its vault items to it first",
                    t.hostname
                )));
            }
        }
        plans.insert(t.id, plan);
    }
    let mut all: BTreeMap<String, Uuid> = BTreeMap::new();
    for plan in plans.values() {
        for item in plan.items.values() {
            all.insert(item.to_string(), *item);
        }
    }
    let item_orgs = secret_item_orgs(&mut *conn, &all).await?;
    for t in targets {
        for (slot, item) in &plans[&t.id].items {
            let org = item_orgs
                .iter()
                .find(|(id, _)| id == item)
                .map(|(_, org)| *org);
            if org != Some(t.org_id) && org != t.provider_org_id {
                return Err(invalid(format!(
                    "the vault item for the secret {slot:?} belongs to another client than {}",
                    t.hostname
                )));
            }
        }
    }
    Ok(plans)
}

/// Each vault item the run uses, revealed once for the run (each reveal
/// logged and audited by the vault, naming the item, never the value) and
/// only ever held in memory; `None` when the version declares no slots.
async fn reveal_secrets(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    request: &NewTasks,
    statement: &task::ScriptStatement,
    plans: &BTreeMap<Uuid, Plan>,
    link: Option<&StepLink>,
) -> RegistryResult<Option<BTreeMap<Uuid, zeroize::Zeroizing<String>>>> {
    let mut wanted: BTreeMap<Uuid, &str> = BTreeMap::new();
    for plan in plans.values() {
        for (slot, item) in &plan.items {
            wanted.entry(*item).or_insert(slot.as_str());
        }
    }
    if wanted.is_empty() {
        return Ok(None);
    }
    let by = link.map_or_else(String::new, |l| format!(", workflow run {}", l.run_id));
    let reason = format!(
        "Huxley Agent run of {} version {} on {} device(s){by}",
        statement.name,
        statement.version,
        request.device_ids.len()
    );
    let reason: String = reason.chars().take(500).collect();
    let mut revealed = BTreeMap::new();
    for (item, slot) in wanted {
        let value = huxley_vault::reveal(&mut *conn, ctx, crypto, item, Some(&reason))
            .await
            .map_err(|e| match e {
                huxley_vault::VaultError::NoSecret => invalid(format!(
                    "the vault item for the secret {slot:?} has no secret"
                )),
                huxley_vault::VaultError::NotFound => invalid(format!(
                    "the vault item for the secret {slot:?} wasn't found"
                )),
                other => invalid(other.to_string()),
            })?;
        revealed.insert(item, value);
    }
    Ok(Some(revealed))
}

/// One device's secrets as the JSON it opens (`{ slot: value }`).
fn secrets_json(
    items: &BTreeMap<String, Uuid>,
    values: &BTreeMap<Uuid, zeroize::Zeroizing<String>>,
) -> RegistryResult<zeroize::Zeroizing<Vec<u8>>> {
    let mut pairs: BTreeMap<&str, &str> = BTreeMap::new();
    for (slot, item) in items {
        let value = values
            .get(item)
            .ok_or_else(|| invalid(format!("the secret {slot:?} wasn't revealed")))?;
        pairs.insert(slot.as_str(), value.as_str());
    }
    // Sized up front (JSON escapes at most 6 bytes a byte), so no copy of
    // the values is left behind in a reallocated buffer.
    let room = pairs
        .iter()
        .map(|(k, v)| k.len() + 6 * v.len() + 8)
        .sum::<usize>()
        + 2;
    let mut plain = zeroize::Zeroizing::new(Vec::with_capacity(room));
    serde_json::to_writer(&mut *plain, &pairs).map_err(|e| invalid(e.to_string()))?;
    if plain.len() > huxley_agent_crypto::seal::MAX_SECRET_BYTES {
        return Err(invalid(
            "the secrets are too large to send (64 KiB at most)",
        ));
    }
    Ok(plain)
}

/// Signs a `tunnel v1` request (ADR-151) with the provider's newest live
/// dispatch key the current policy lists. The caller has made every check
/// about who may route through which device; the gateway and the device
/// check again.
///
/// # Errors
/// No signed policy, or no live dispatch key in it.
pub async fn sign_tunnel(
    conn: &mut PgConnection,
    crypto: &Crypto,
    provider: Uuid,
    request: &huxley_agent_proto::tunnels::TunnelRequest,
) -> RegistryResult<huxley_agent_crypto::Signed> {
    let policy = crate::approvals::current_policy(&mut *conn, provider)
        .await?
        .ok_or_else(|| invalid("the provider has no signed agent policy yet"))?;
    let key = signing_key(&mut *conn, crypto, provider, &policy.dispatch_keys).await?;
    request.sign(&key).map_err(|e| invalid(e.to_string()))
}
