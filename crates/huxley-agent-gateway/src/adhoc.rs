//! Ad-hoc runs (design §6.10.3.4), on the Huxley server: a script that
//! isn't a library version, approved for one run with a passkey tap.
//!
//! A person writes the run (source, parameters, devices of one
//! organization); the server builds its `adhoc` statement and keeps its
//! exact bytes. Approvers approve those bytes, as they approve a script
//! version. Once the approvals meet the policy's quorum (and the client's
//! co-approval, if it asks for one), the run is dispatched: one task per
//! device, each checked here with the agent's own verifier. Devices check
//! it all again and run it once.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{self, Approval, Check};
use huxley_agent_proto::task::{self, ADHOC_KIND, AdHocStatement, Device, Envelope, Limits, Task};
use huxley_core::RequestContext;
use huxley_crypto::Crypto;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::approvals::Who;
use crate::dispatch::{
    DEFAULT_TIMEOUT_SECS, HARD_MAX_DEVICES, MAX_OUTPUT_BYTES, MAX_TIMEOUT_SECS, TaskView,
};
use crate::registry::{RegistryError, RegistryResult};

/// How long an ad-hoc run waits for its approvals by default, and at most.
pub const DEFAULT_EXPIRY_MINUTES: u32 = 60;
pub const MAX_EXPIRY_MINUTES: u32 = 24 * 60;

#[allow(clippy::needless_pass_by_value)] // used as map_err(db)
fn db(e: huxley_db::DbError) -> RegistryError {
    RegistryError::Invalid(e.to_string())
}

fn invalid(message: impl Into<String>) -> RegistryError {
    RegistryError::Invalid(message.into())
}

fn sha384_b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(huxley_agent_crypto::sha384(&[bytes]))
}

/// What the next policy draft proposes, set by the provider's admins. The
/// root signs every change; `huxley-root sign` marks risky ones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AgentPolicyRules)]
pub struct PolicyRules {
    /// Ad-hoc scripts at all (off by default).
    pub adhoc_enabled: bool,
    /// Scripts whose approvals must come from `huxley agent approve`.
    #[serde(default)]
    pub cli_only_scripts: Vec<Uuid>,
    /// Ad-hoc runs' approvals must come from the CLI too.
    #[serde(default)]
    pub cli_only_adhoc: bool,
    /// Network discovery at all (ADR-158; off by default). Devices still
    /// scan only what their own config allows.
    #[serde(default)]
    pub discovery_enabled: bool,
}

pub async fn rules(conn: &mut PgConnection, provider: Uuid) -> RegistryResult<PolicyRules> {
    let row: Option<(bool, Vec<Uuid>, bool, bool)> = sqlx::query_as(
        "SELECT adhoc_enabled, cli_only_scripts, cli_only_adhoc, discovery_enabled \
           FROM agent_policy_rules WHERE org_id = $1",
    )
    .bind(provider)
    .fetch_optional(conn)
    .await?;
    Ok(row.map_or_else(
        PolicyRules::default,
        |(adhoc_enabled, cli_only_scripts, cli_only_adhoc, discovery_enabled)| PolicyRules {
            adhoc_enabled,
            cli_only_scripts,
            cli_only_adhoc,
            discovery_enabled,
        },
    ))
}

pub async fn set_rules(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    provider: Uuid,
    rules: PolicyRules,
) -> RegistryResult<PolicyRules> {
    let before = self::rules(&mut *conn, provider).await?;
    let mut scripts = rules.cli_only_scripts.clone();
    scripts.sort_unstable();
    scripts.dedup();
    if scripts.len() > 1000 {
        return Err(invalid("at most 1000 scripts can need CLI approvals"));
    }
    // Only scripts that can run under this provider's policy.
    let orgs: Vec<Uuid> = sqlx::query_scalar("SELECT org_id FROM scripts WHERE id = ANY($1)")
        .bind(&scripts)
        .fetch_all(&mut *conn)
        .await?;
    if orgs.len() != scripts.len() {
        return Err(RegistryError::NotFound);
    }
    for org in orgs {
        if crate::policy::provider_of(&mut *conn, org).await? != provider {
            return Err(RegistryError::NotFound);
        }
    }
    sqlx::query(
        "INSERT INTO agent_policy_rules (org_id, adhoc_enabled, cli_only_scripts, cli_only_adhoc, \
                discovery_enabled, updated_by, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, now()) \
         ON CONFLICT (org_id) DO UPDATE SET adhoc_enabled = EXCLUDED.adhoc_enabled, \
             cli_only_scripts = EXCLUDED.cli_only_scripts, cli_only_adhoc = EXCLUDED.cli_only_adhoc, \
             discovery_enabled = EXCLUDED.discovery_enabled, \
             updated_by = EXCLUDED.updated_by, updated_at = now()",
    )
    .bind(provider)
    .bind(rules.adhoc_enabled)
    .bind(&scripts)
    .bind(rules.cli_only_adhoc)
    .bind(rules.discovery_enabled)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.policy_rules_changed")
            .org(provider)
            .details(json!({
                "adhocEnabled": { "from": before.adhoc_enabled, "to": rules.adhoc_enabled },
                "cliOnlyAdhoc": { "from": before.cli_only_adhoc, "to": rules.cli_only_adhoc },
                "cliOnlyScripts": { "from": before.cli_only_scripts, "to": scripts },
                "discoveryEnabled": { "from": before.discovery_enabled, "to": rules.discovery_enabled },
            })),
    )
    .await
    .map_err(db)?;
    Ok(PolicyRules {
        cli_only_scripts: scripts,
        ..rules
    })
}

/// An ad-hoc run to approve.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewAgentAdHocRun)]
pub struct NewAdHoc {
    /// The organization whose devices run it: one client, or the provider.
    pub org_id: Uuid,
    pub title: String,
    /// `pwsh` or `python`.
    pub language: String,
    pub source: String,
    /// The values the script gets (approved as they are; no schema).
    #[serde(default = "empty_object")]
    #[schema(value_type = Object)]
    pub parameters: serde_json::Value,
    pub device_ids: Vec<Uuid>,
    #[serde(default)]
    pub timeout_secs: Option<u32>,
    /// How long it may wait for approvals and for offline devices, at most
    /// 24 hours (default 60 minutes).
    #[serde(default)]
    pub expires_in_minutes: Option<u32>,
    /// Refused if given: ad-hoc runs never carry secrets. Save the script
    /// in the library with secret slots and have it approved instead.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub secrets: Option<serde_json::Value>,
}

fn empty_object() -> serde_json::Value {
    json!({})
}

/// An ad-hoc run, as people see it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentAdHocRun)]
pub struct AdHocView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub provider_org_id: Uuid,
    pub title: String,
    pub language: String,
    pub source: String,
    #[schema(value_type = Object)]
    pub parameters: serde_json::Value,
    pub device_ids: Vec<Uuid>,
    pub timeout_secs: i32,
    /// `awaiting_approval`, `dispatched`, `cancelled` or `expired`.
    pub status: String,
    /// base64url of the statement approvers sign.
    pub statement: String,
    /// base64url digest of it: the passkey's challenge.
    pub challenge: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub dispatched_at: Option<OffsetDateTime>,
}

#[derive(sqlx::FromRow)]
struct RunRow {
    id: Uuid,
    org_id: Uuid,
    provider_org_id: Uuid,
    title: String,
    language: String,
    source: String,
    parameters: serde_json::Value,
    device_ids: Vec<Uuid>,
    timeout_secs: i32,
    statement: Vec<u8>,
    status: String,
    expires_at: OffsetDateTime,
    created_by: Option<Uuid>,
    created_at: OffsetDateTime,
    dispatched_at: Option<OffsetDateTime>,
}

const RUN_COLS: &str = "id, org_id, provider_org_id, title, language, source, parameters, device_ids, \
    timeout_secs, statement, status, expires_at, created_by, created_at, dispatched_at";

impl RunRow {
    fn view(self) -> AdHocView {
        let status =
            if self.status == "awaiting_approval" && self.expires_at <= OffsetDateTime::now_utc() {
                "expired".to_owned()
            } else {
                self.status
            };
        AdHocView {
            challenge: URL_SAFE_NO_PAD.encode(approval::digest(&self.statement)),
            statement: URL_SAFE_NO_PAD.encode(&self.statement),
            id: self.id,
            org_id: self.org_id,
            provider_org_id: self.provider_org_id,
            title: self.title,
            language: self.language,
            source: self.source,
            parameters: self.parameters,
            device_ids: self.device_ids,
            timeout_secs: self.timeout_secs,
            status,
            expires_at: self.expires_at,
            created_by: self.created_by,
            created_at: self.created_at,
            dispatched_at: self.dispatched_at,
        }
    }
}

async fn row(conn: &mut PgConnection, id: Uuid) -> RegistryResult<RunRow> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLS} FROM agent_adhoc_runs WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(RegistryError::NotFound)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> RegistryResult<AdHocView> {
    Ok(row(conn, id).await?.view())
}

/// The newest runs (in the caller's scope).
pub async fn list(conn: &mut PgConnection, limit: i64) -> RegistryResult<Vec<AdHocView>> {
    let rows: Vec<RunRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLS} FROM agent_adhoc_runs ORDER BY created_at DESC LIMIT $1"
    )))
    .bind(limit.clamp(1, 200))
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(RunRow::view).collect())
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

async fn target_devices(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> RegistryResult<Vec<TargetDevice>> {
    Ok(sqlx::query_as(
        "SELECT id, org_id, provider_org_id, status::text AS status, hostname, ceiling \
           FROM agent_devices WHERE id = ANY($1) ORDER BY hostname",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?)
}

/// Whether ad-hoc scripts may run on `org`'s devices now: the signed
/// policy, and the client's own controls.
async fn allowed(conn: &mut PgConnection, provider: Uuid, org: Uuid) -> RegistryResult<()> {
    let policy = crate::approvals::current_policy(&mut *conn, provider)
        .await?
        .ok_or_else(|| invalid("the organization has no signed policy yet"))?;
    if !policy.adhoc.enabled {
        return Err(invalid(
            "the signed policy doesn't allow ad-hoc scripts: turn them on, then sign and upload the next policy",
        ));
    }
    let ceiling = policy
        .ceilings
        .per_client
        .get(&org)
        .unwrap_or(&policy.ceilings.default);
    let controls = crate::controls::get(&mut *conn, org).await?;
    if ceiling != "scripts+adhoc"
        || policy.adhoc.per_client.get(&org) == Some(&false)
        || controls.ceiling != "scripts+adhoc"
        || !controls.adhoc_enabled
    {
        return Err(invalid(
            "this organization doesn't allow ad-hoc scripts on its devices",
        ));
    }
    Ok(())
}

/// Checks every device is one of `org`'s, under `provider`, active, and
/// installed to allow ad-hoc scripts.
fn check_devices(devices: &[TargetDevice], org: Uuid, provider: Uuid) -> RegistryResult<()> {
    for d in devices {
        if d.org_id != org {
            return Err(invalid(format!(
                "{} belongs to another organization: an ad-hoc run goes to one organization's devices",
                d.hostname
            )));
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
        if d.ceiling.as_deref() != Some("scripts+adhoc") {
            return Err(invalid(format!(
                "{}'s installed ceiling doesn't allow ad-hoc scripts",
                d.hostname
            )));
        }
    }
    Ok(())
}

/// Writes an ad-hoc run and the statement approvers will sign. Run in
/// system scope after the caller's permissions are checked.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    request: &NewAdHoc,
) -> RegistryResult<AdHocView> {
    if request.secrets.is_some() {
        return Err(invalid(
            "ad-hoc runs can't carry secrets: save the script in the library, declare its secret slots and have it approved",
        ));
    }
    let title = request.title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(invalid("give it a title of up to 200 characters"));
    }
    if !matches!(request.language.as_str(), "pwsh" | "python") {
        return Err(invalid("the language is pwsh or python"));
    }
    if request.source.trim().is_empty() || request.source.len() > task::MAX_SOURCE_BYTES {
        return Err(invalid("the script is empty or too long (256 KiB at most)"));
    }
    if !request.parameters.is_object()
        || serde_json::to_vec(&request.parameters).map_or(usize::MAX, |b| b.len())
            > task::MAX_ADHOC_PARAMETERS_BYTES
    {
        return Err(invalid("the parameters are a JSON object of up to 64 KiB"));
    }
    let mut device_ids = request.device_ids.clone();
    device_ids.sort_unstable();
    device_ids.dedup();
    if device_ids.is_empty() || device_ids.len() > HARD_MAX_DEVICES {
        return Err(invalid(format!("choose 1 to {HARD_MAX_DEVICES} devices")));
    }
    let timeout = request.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if timeout == 0 || timeout > MAX_TIMEOUT_SECS {
        return Err(invalid(format!(
            "the timeout is 1 to {MAX_TIMEOUT_SECS} seconds"
        )));
    }
    let expiry = request.expires_in_minutes.unwrap_or(DEFAULT_EXPIRY_MINUTES);
    if expiry == 0 || expiry > MAX_EXPIRY_MINUTES {
        return Err(invalid("an ad-hoc run expires after 1 minute to 24 hours"));
    }
    let provider = crate::policy::provider_of(&mut *conn, request.org_id).await?;
    allowed(&mut *conn, provider, request.org_id).await?;
    let devices = target_devices(&mut *conn, &device_ids).await?;
    if devices.len() != device_ids.len() {
        return Err(RegistryError::NotFound);
    }
    check_devices(&devices, request.org_id, provider)?;

    let id = Uuid::now_v7();
    let now = OffsetDateTime::now_utc();
    let expires_at = now + Duration::minutes(i64::from(expiry));
    let statement = AdHocStatement {
        kind: ADHOC_KIND.into(),
        v: 1,
        provider_org_id: provider,
        org_id: request.org_id,
        run_id: id,
        language: request.language.clone(),
        // Low-privilege accounts come later, as for script versions.
        run_as: "system".into(),
        source_sha384: sha384_b64(request.source.as_bytes()),
        parameters: request.parameters.clone(),
        device_ids: device_ids.clone(),
        issued_at: now.unix_timestamp(),
        expires_at: expires_at.unix_timestamp(),
    };
    let bytes = serde_json::to_vec(&statement).map_err(|e| invalid(e.to_string()))?;
    sqlx::query(
        "INSERT INTO agent_adhoc_runs (id, org_id, provider_org_id, title, language, source, parameters, \
                                       device_ids, timeout_secs, statement, expires_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(request.org_id)
    .bind(provider)
    .bind(title)
    .bind(&request.language)
    .bind(&request.source)
    .bind(&request.parameters)
    .bind(&device_ids)
    .bind(i32::try_from(timeout).unwrap_or(i32::MAX))
    .bind(&bytes)
    .bind(expires_at)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.adhoc_created")
            .org(request.org_id)
            .details(json!({
                "runId": id,
                "title": title,
                "language": request.language,
                "sourceSha384": statement.source_sha384,
                "devices": device_ids.len(),
            })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// One approval of an ad-hoc run.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentAdHocApproval)]
pub struct AdHocApprovalView {
    pub id: Uuid,
    pub approver_id: Uuid,
    pub approver_name: String,
    pub user_id: Option<Uuid>,
    /// Set when a client's own approver gave it (co-approval).
    pub client_org_id: Option<Uuid>,
    pub post_quantum: bool,
    pub revoked: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub async fn approvals(
    conn: &mut PgConnection,
    run_id: Uuid,
) -> RegistryResult<Vec<AdHocApprovalView>> {
    Ok(sqlx::query_as(
        "SELECT a.id, a.approver_id, p.name AS approver_name, p.user_id, p.client_org_id, \
                a.post_quantum, p.revoked_at IS NOT NULL AS revoked, a.created_at \
           FROM agent_adhoc_approvals a JOIN agent_approvers p ON p.id = a.approver_id \
          WHERE a.run_id = $1 ORDER BY a.created_at",
    )
    .bind(run_id)
    .fetch_all(conn)
    .await?)
}

/// What approving did: the run as it stands, and the tasks if this
/// approval completed the quorum.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentAdHocApproved)]
pub struct Approved {
    pub run: AdHocView,
    pub tasks: Vec<TaskView>,
}

/// Records an approval of an ad-hoc run, after checking it's over this
/// run's statement and verifies against the approver's key; dispatches the
/// run once the approvals are enough. Run in system scope.
pub async fn approve(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    run_id: Uuid,
    who: Who,
    approval: &Approval,
    check: &Check<'_>,
) -> RegistryResult<Approved> {
    let run = row(&mut *conn, run_id).await?;
    let approver = crate::approvals::live_approver(&mut *conn, run.provider_org_id, who)
        .await?
        .ok_or_else(|| invalid("enrol as an approver first"))?;
    // A client's approvers approve only runs on its own devices.
    if let Some(client) = who.client()
        && run.org_id != client
    {
        return Err(RegistryError::NotFound);
    }
    if run.status != "awaiting_approval" || run.expires_at <= OffsetDateTime::now_utc() {
        return Err(invalid(format!(
            "this run can't be approved: it's {}",
            run.view().status.replace('_', " ")
        )));
    }
    let rules = crate::approvals::rules(&mut *conn, run.provider_org_id).await?;
    let author_may_approve = rules.as_ref().is_some_and(|r| r.quorum.author_may_approve);
    if !author_may_approve && who.user().is_some() && run.created_by == who.user() {
        return Err(invalid(
            "the policy doesn't let the person who wrote a run approve it",
        ));
    }
    let signed = URL_SAFE_NO_PAD
        .decode(&approval.statement)
        .map_err(|_| invalid("the statement isn't base64url"))?;
    if signed != run.statement {
        return Err(invalid("the approval is for a different run"));
    }
    let require_post_quantum = rules.as_ref().is_none_or(|r| r.require_post_quantum);
    let verified = approval::verify(
        &approver.key.0,
        approval,
        &Check {
            require_post_quantum,
            ..*check
        },
    )
    .map_err(|e| invalid(format!("the approval doesn't verify: {e}")))?;
    if who.client().is_none()
        && rules.as_ref().is_some_and(|r| r.cli_only_adhoc)
        && verified.origin != huxley_agent_crypto::webauthn::CLI_ORIGIN
    {
        return Err(invalid(
            "the policy needs ad-hoc runs approved in the CLI: use `huxley agent approve adhoc`",
        ));
    }
    let inserted = sqlx::query(
        "INSERT INTO agent_adhoc_approvals (id, org_id, run_id, approver_id, approval, post_quantum) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (run_id, approver_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(run.org_id)
    .bind(run_id)
    .bind(approver.id)
    .bind(sqlx::types::Json(approval))
    .bind(verified.post_quantum)
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(invalid("you've already approved this run"));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.adhoc_approved")
            .org(run.org_id)
            .details(json!({
                "runId": run_id,
                "approverId": approver.id,
                "postQuantum": verified.post_quantum,
            })),
    )
    .await
    .map_err(db)?;
    let tasks = dispatch_if_approved(&mut *conn, crypto, ctx, run_id).await?;
    Ok(Approved {
        run: get(conn, run_id).await?,
        tasks,
    })
}

/// Stops a run that hasn't been dispatched.
pub async fn cancel(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    run_id: Uuid,
) -> RegistryResult<AdHocView> {
    let run = row(&mut *conn, run_id).await?;
    let done = sqlx::query(
        "UPDATE agent_adhoc_runs SET status = 'cancelled' WHERE id = $1 AND status = 'awaiting_approval'",
    )
    .bind(run_id)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() != 1 {
        return Err(invalid(
            "only a run still awaiting approval can be cancelled",
        ));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.adhoc_cancelled")
            .org(run.org_id)
            .details(json!({ "runId": run_id })),
    )
    .await
    .map_err(db)?;
    get(conn, run_id).await
}

/// Dispatches the run if its approvals now meet the policy: the quorum of
/// the provider's approvers, and the client's own when it asks for them.
/// Returns the tasks made (none if it's still waiting).
async fn dispatch_if_approved(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    run_id: Uuid,
) -> RegistryResult<Vec<TaskView>> {
    // One dispatch at a time per run.
    let run: RunRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLS} FROM agent_adhoc_runs WHERE id = $1 FOR UPDATE"
    )))
    .bind(run_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
    if run.status != "awaiting_approval" {
        return Ok(Vec::new());
    }
    let policy = crate::approvals::current_policy(&mut *conn, run.provider_org_id)
        .await?
        .ok_or_else(|| invalid("the organization has no signed policy yet"))?;
    let rows: Vec<(sqlx::types::Json<Approval>, Option<Uuid>)> = sqlx::query_as(
        "SELECT a.approval, p.client_org_id FROM agent_adhoc_approvals a \
           JOIN agent_approvers p ON p.id = a.approver_id \
          WHERE a.run_id = $1 AND p.revoked_at IS NULL ORDER BY a.created_at",
    )
    .bind(run_id)
    .fetch_all(&mut *conn)
    .await?;
    let staff = rows.iter().filter(|(_, c)| c.is_none()).count();
    let client = rows.iter().filter(|(_, c)| *c == Some(run.org_id)).count();
    let quorum = usize::try_from(policy.approvals.quorum.default.max(1)).unwrap_or(usize::MAX);
    let client_quorum = policy
        .approvals
        .client_quorum
        .get(&run.org_id)
        .map_or(0, |q| usize::try_from(*q).unwrap_or(usize::MAX));
    let co_approvals = crate::controls::get(&mut *conn, run.org_id)
        .await?
        .co_approvals;
    let client_needed = client_quorum.max(usize::try_from(co_approvals).unwrap_or(0));
    if staff < quorum || client < client_needed {
        return Ok(Vec::new());
    }
    allowed(&mut *conn, run.provider_org_id, run.org_id).await?;
    let devices = target_devices(&mut *conn, &run.device_ids).await?;
    check_devices(&devices, run.org_id, run.provider_org_id)?;

    let key = crate::dispatch::signing_key(
        &mut *conn,
        crypto,
        run.provider_org_id,
        &policy.dispatch_keys,
    )
    .await?;
    let approvals: Vec<Approval> = rows.into_iter().map(|(a, _)| a.0).collect();
    let now = OffsetDateTime::now_utc();
    let mut ids = Vec::new();
    for d in &devices {
        let built = build_task(&run, d, &key, &policy, &approvals, now)?;
        let task_id = built.task_id;
        let built = built.task;
        sqlx::query(
            "INSERT INTO agent_tasks (id, org_id, provider_org_id, device_id, adhoc_run_id, task, \
                                      expires_at, created_by) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(task_id)
        .bind(d.org_id)
        .bind(run.provider_org_id)
        .bind(d.id)
        .bind(run_id)
        .bind(sqlx::types::Json(&built))
        .bind(run.expires_at)
        .bind(run.created_by)
        .execute(&mut *conn)
        .await?;
        ids.push(task_id);
    }
    sqlx::query(
        "UPDATE agent_adhoc_runs SET status = 'dispatched', dispatched_at = now() WHERE id = $1",
    )
    .bind(run_id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.adhoc_dispatched")
            .org(run.org_id)
            .details(json!({
                "runId": run_id,
                "tasks": ids,
                "sourceSha384": sha384_b64(run.source.as_bytes()),
            })),
    )
    .await
    .map_err(db)?;
    let mut tasks = Vec::new();
    for id in ids {
        tasks.push(crate::dispatch::get_task(&mut *conn, id).await?);
    }
    Ok(tasks)
}

struct Built {
    task_id: Uuid,
    task: Task,
}

/// One device's task: the envelope signed, then checked exactly as the
/// device will check it.
fn build_task(
    run: &RunRow,
    d: &TargetDevice,
    key: &huxley_agent_crypto::SigningKey,
    policy: &huxley_agent_proto::policy::Policy,
    approvals: &[Approval],
    now: OffsetDateTime,
) -> RegistryResult<Built> {
    let statement_b64 = URL_SAFE_NO_PAD.encode(&run.statement);
    let digest = URL_SAFE_NO_PAD.encode(approval::digest(&run.statement));
    let envelope = Envelope {
        v: 1,
        task_id: Uuid::now_v7(),
        nonce: crate::dispatch::random_nonce()?,
        org_id: d.org_id,
        device_id: d.id,
        statement: digest.clone(),
        parameters: run.parameters.clone(),
        not_before: now.unix_timestamp(),
        // The envelope can't outlive the approval.
        expires_at: run.expires_at.unix_timestamp(),
        run_as: "system".into(),
        limits: Limits {
            timeout_secs: u32::try_from(run.timeout_secs).unwrap_or(DEFAULT_TIMEOUT_SECS),
            output_bytes: MAX_OUTPUT_BYTES,
        },
        secrets_sha384: None,
        secret_items: std::collections::BTreeMap::new(),
    };
    let built = Task {
        envelope: envelope.sign(key).map_err(|e| invalid(e.to_string()))?,
        statement: statement_b64.clone(),
        approvals: approvals.to_vec(),
        source: run.source.clone(),
        parameters_schema: String::new(),
        secrets: None,
        bindings: Vec::new(),
    };
    // Exactly the device's checks.
    task::verify(
        &built,
        policy,
        &Device {
            device_id: d.id,
            org_id: d.org_id,
            scripts_allowed: true,
            adhoc_allowed: true,
        },
        now.unix_timestamp(),
        |_| false,
    )
    .map_err(|e| invalid(format!("{} would refuse it: {e}", d.hostname)))?;
    Ok(Built {
        task_id: envelope.task_id,
        task: built,
    })
}
