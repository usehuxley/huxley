//! Standing approvals (design §6.10.5.4): a person's passkey, ahead of
//! time, lets one workflow version run scripts on more devices (or more
//! clients) than the blast-radius guard allows without a person present,
//! within limits they set, for a while (90 days by default).
//!
//! The statement names the workflow, its version, the limits and the
//! expiry; the passkey signs its digest (with user verification), checked
//! with the agent's assertion verifier against the person's stored key.
//! Each challenge is single use.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval;
use huxley_agent_crypto::webauthn::{Assertion, Expected, PasskeyCredential, verify_assertion};
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::registry::{RegistryError, RegistryResult};

const KIND: &str = "standing-approval";
const CHALLENGE_LIFETIME: Duration = Duration::minutes(5);
pub const DEFAULT_DAYS: u32 = 90;
pub const MAX_DAYS: u32 = 365;

fn invalid(message: impl Into<String>) -> RegistryError {
    RegistryError::Invalid(message.into())
}

/// What to approve.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewStanding {
    pub workflow_id: Uuid,
    /// Devices per run and per 15 minutes (at most 1000).
    pub max_devices: u32,
    /// Clients per run (default 1).
    #[serde(default)]
    pub max_clients: Option<u32>,
    /// How long it lasts (default 90 days, at most 365).
    #[serde(default)]
    pub days: Option<u32>,
    /// The passkey over the statement from the challenge.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub confirmation: Option<StandingConfirmation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StandingConfirmation {
    pub statement: String,
    pub assertion: Assertion,
}

/// What the passkey signs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StandingStatement {
    pub kind: String,
    pub user_id: Uuid,
    pub nonce: String,
    /// When the challenge lapses.
    pub sign_by: i64,
    pub workflow_id: Uuid,
    pub workflow_version: i32,
    pub max_devices: u32,
    pub max_clients: u32,
    /// When the standing approval lapses.
    pub expires_at: i64,
}

/// A standing approval, as people see it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct StandingView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub workflow_id: Uuid,
    pub workflow_version: i32,
    pub max_devices: i32,
    pub max_clients: i32,
    pub approved_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
    /// The workflow's published version is still this one.
    pub current: bool,
}

const VIEW: &str = "SELECT a.id, a.org_id, a.workflow_id, a.workflow_version, a.max_devices, \
    a.max_clients, a.approved_by, a.expires_at, a.created_at, a.revoked_at, \
    (w.current_version = a.workflow_version) AS current \
    FROM agent_standing_approvals a JOIN workflows w ON w.id = a.workflow_id";

/// The workflow's organization and published version.
pub async fn workflow(conn: &mut PgConnection, workflow_id: Uuid) -> RegistryResult<(Uuid, i32)> {
    let row: Option<(Uuid, Option<i32>)> =
        sqlx::query_as("SELECT org_id, current_version FROM workflows WHERE id = $1")
            .bind(workflow_id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, version) = row.ok_or(RegistryError::NotFound)?;
    Ok((
        org,
        version.ok_or_else(|| invalid("publish the workflow first"))?,
    ))
}

fn statement_for(
    user: Uuid,
    nonce: String,
    request: &NewStanding,
    version: i32,
) -> RegistryResult<StandingStatement> {
    let max_clients = request.max_clients.unwrap_or(1);
    let days = request.days.unwrap_or(DEFAULT_DAYS);
    if !(1..=1000).contains(&request.max_devices) || !(1..=1000).contains(&max_clients) {
        return Err(invalid("allow 1 to 1000 devices and clients"));
    }
    if days == 0 || days > MAX_DAYS {
        return Err(invalid(format!(
            "a standing approval lasts 1 to {MAX_DAYS} days"
        )));
    }
    let now = OffsetDateTime::now_utc();
    Ok(StandingStatement {
        kind: KIND.into(),
        user_id: user,
        nonce,
        sign_by: (now + CHALLENGE_LIFETIME).unix_timestamp(),
        workflow_id: request.workflow_id,
        workflow_version: version,
        max_devices: request.max_devices,
        max_clients,
        // Whole days from the challenge, so the signed and stored expiry
        // are the same.
        expires_at: (now + Duration::days(i64::from(days))).unix_timestamp(),
    })
}

/// A challenge: the statement for this workflow's published version.
pub async fn begin(
    conn: &mut PgConnection,
    user: Uuid,
    request: &NewStanding,
) -> RegistryResult<crate::dispatch::ConfirmationChallenge> {
    let (org, version) = workflow(&mut *conn, request.workflow_id).await?;
    let statement = statement_for(user, crate::dispatch::random_nonce()?, request, version)?;
    sqlx::query(
        "INSERT INTO agent_run_confirmations (nonce, org_id, user_id, expires_at) \
         VALUES ($1, $2, $3, to_timestamp($4))",
    )
    .bind(&statement.nonce)
    .bind(org)
    .bind(user)
    .bind(statement.sign_by)
    .execute(&mut *conn)
    .await?;
    let bytes = serde_json::to_vec(&statement).map_err(|e| invalid(e.to_string()))?;
    Ok(crate::dispatch::ConfirmationChallenge {
        challenge: URL_SAFE_NO_PAD.encode(approval::digest(&bytes)),
        statement: URL_SAFE_NO_PAD.encode(bytes),
        expires_at: OffsetDateTime::from_unix_timestamp(statement.sign_by)
            .unwrap_or(OffsetDateTime::UNIX_EPOCH),
        reason: format!(
            "let version {version} of this workflow run on up to {} devices across {} clients",
            statement.max_devices, statement.max_clients
        ),
    })
}

/// Records a standing approval after checking the person's passkey over
/// exactly this request, once.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user: Uuid,
    request: &NewStanding,
    passkey: &PasskeyCredential,
    expected_rp: (&str, &[&str]),
) -> RegistryResult<StandingView> {
    let confirmation = request.confirmation.as_ref().ok_or_else(|| {
        RegistryError::ConfirmationRequired(
            "confirm the standing approval with your passkey".into(),
        )
    })?;
    let bytes = URL_SAFE_NO_PAD
        .decode(&confirmation.statement)
        .map_err(|_| invalid("the confirmation isn't base64url"))?;
    let statement: StandingStatement =
        serde_json::from_slice(&bytes).map_err(|_| invalid("not a standing approval"))?;
    let (org, version) = workflow(&mut *conn, request.workflow_id).await?;
    let mut expected = statement_for(user, statement.nonce.clone(), request, version)?;
    // Times come from the signed statement; everything else must match.
    expected.sign_by = statement.sign_by;
    expected.expires_at = statement.expires_at;
    if statement != expected {
        return Err(invalid(
            "the confirmation is for something else; confirm this one",
        ));
    }
    if statement.sign_by <= OffsetDateTime::now_utc().unix_timestamp() {
        return Err(invalid("the confirmation expired; confirm again"));
    }
    verify_assertion(
        passkey,
        &confirmation.assertion,
        &Expected {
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
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO agent_standing_approvals (id, org_id, workflow_id, workflow_version, max_devices, \
             max_clients, approved_by, statement, assertion, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, to_timestamp($10))",
    )
    .bind(id)
    .bind(org)
    .bind(request.workflow_id)
    .bind(version)
    .bind(i32::try_from(statement.max_devices).unwrap_or(1000))
    .bind(i32::try_from(statement.max_clients).unwrap_or(1000))
    .bind(user)
    .bind(&confirmation.statement)
    .bind(sqlx::types::Json(&confirmation.assertion))
    .bind(statement.expires_at)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.standing_approval_created")
            .org(org)
            .details(json!({
                "id": id,
                "workflowId": request.workflow_id,
                "workflowVersion": version,
                "maxDevices": statement.max_devices,
                "maxClients": statement.max_clients,
                "expiresAt": statement.expires_at,
            })),
    )
    .await
    .map_err(|e| invalid(e.to_string()))?;
    get(conn, id).await
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> RegistryResult<StandingView> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{VIEW} WHERE a.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(RegistryError::NotFound)
}

pub async fn list(conn: &mut PgConnection, workflow_id: Uuid) -> RegistryResult<Vec<StandingView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VIEW} WHERE a.workflow_id = $1 ORDER BY a.created_at DESC"
    )))
    .bind(workflow_id)
    .fetch_all(conn)
    .await?)
}

pub async fn revoke(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> RegistryResult<StandingView> {
    let org: Uuid = sqlx::query_scalar(
        "UPDATE agent_standing_approvals SET revoked_at = coalesce(revoked_at, now()) WHERE id = $1 RETURNING org_id",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.standing_approval_revoked")
            .org(org)
            .details(json!({ "id": id })),
    )
    .await
    .map_err(|e| invalid(e.to_string()))?;
    get(conn, id).await
}

/// Whether a workflow run's tasks are covered by a live standing approval
/// of its workflow version: `devices` and `clients` in this run, and the
/// devices the workflow reached in the last 15 minutes.
pub async fn covers(
    conn: &mut PgConnection,
    run_id: Uuid,
    devices: usize,
    clients: usize,
) -> RegistryResult<bool> {
    let row: Option<(Option<Uuid>, Option<i32>)> =
        sqlx::query_as("SELECT workflow_id, workflow_version FROM runs WHERE id = $1")
            .bind(run_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some((Some(workflow_id), Some(version))) = row else {
        return Ok(false);
    };
    let limits: Option<(i32, i32)> = sqlx::query_as(
        "SELECT max(max_devices), max(max_clients) FROM agent_standing_approvals \
          WHERE workflow_id = $1 AND workflow_version = $2 AND revoked_at IS NULL AND expires_at > now() \
         HAVING count(*) > 0",
    )
    .bind(workflow_id)
    .bind(version)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((max_devices, max_clients)) = limits else {
        return Ok(false);
    };
    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_tasks t JOIN runs r ON r.id = t.run_id \
          WHERE r.workflow_id = $1 AND t.created_at > now() - interval '15 minutes'",
    )
    .bind(workflow_id)
    .fetch_one(&mut *conn)
    .await?;
    let devices = i64::try_from(devices).unwrap_or(i64::MAX);
    Ok(devices + recent <= i64::from(max_devices)
        && i64::try_from(clients).unwrap_or(i64::MAX) <= i64::from(max_clients))
}
