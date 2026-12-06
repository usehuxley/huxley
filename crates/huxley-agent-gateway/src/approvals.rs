//! Approvers and hybrid approvals of script versions (§6.10.3.3).
//!
//! **Enrolment:** the browser makes an ML-DSA-87 key, then does one
//! passkey assertion (with the PRF extension) over an enrolment statement
//! naming that key and a single-use nonce, signs the same statement with
//! the new key, and wraps the key's seed under the PRF output. The server
//! checks both signatures (so the person holds both the passkey and the
//! new key) and stores the public key and the wrapped seed, which it can't
//! open.
//!
//! **Approval:** the server builds the version's statement (hashes of its
//! source and parameters, and what it is); the approver's passkey signs its
//! digest and unlocks the seed, which signs it too. Both are checked here
//! as agents will check them, offline, against the root-signed policy.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{self, Approval, ApproverKey, Check};
use huxley_agent_crypto::webauthn::PasskeyCredential;
use huxley_agent_crypto::wrap::Wrapped;
use huxley_agent_proto::policy::{ApprovalRules, Policy};
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::registry::{RegistryError, RegistryResult};

#[allow(clippy::needless_pass_by_value)] // used as map_err(db)
fn db(e: huxley_db::DbError) -> RegistryError {
    RegistryError::Invalid(e.to_string())
}

fn invalid(message: impl Into<String>) -> RegistryError {
    RegistryError::Invalid(message.into())
}

/// What an approver's enrolment signs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnrolmentStatement {
    /// `approver-enrolment`.
    pub kind: String,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub nonce: String,
    /// The new base64url ML-DSA-87 public key. (The passkey is the one
    /// whose assertion signs the statement: the browser only learns which
    /// one the person picked afterwards.)
    pub ml_dsa_87: String,
}

pub const ENROLMENT_KIND: &str = "approver-enrolment";
pub const SCRIPT_KIND: &str = "script";

/// A live (or revoked) approver.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApproverView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub fingerprint: String,
    /// Whether the policy agents hold lists this approver yet.
    pub in_policy: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
}

/// An approver's own key material, for approving in the browser.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MyApprover {
    pub id: Uuid,
    pub credential_id: String,
    #[schema(value_type = Object)]
    pub wrapped_seed: Wrapped,
}

#[derive(sqlx::FromRow)]
struct ApproverRow {
    id: Uuid,
    org_id: Uuid,
    user_id: Uuid,
    name: String,
    key: sqlx::types::Json<ApproverKey>,
    fingerprint: String,
    wrapped_seed: sqlx::types::Json<Wrapped>,
    created_at: OffsetDateTime,
    revoked_at: Option<OffsetDateTime>,
}

const APPROVER_COLS: &str =
    "id, org_id, user_id, name, key, fingerprint, wrapped_seed, created_at, revoked_at";

/// The approvers' fingerprints in the newest uploaded policy.
async fn policy_fingerprints(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<Vec<String>> {
    Ok(current_policy(conn, org_id)
        .await?
        .map(|p| {
            p.approvers
                .iter()
                .map(|a| a.key.fingerprint().to_string())
                .collect()
        })
        .unwrap_or_default())
}

/// The newest uploaded policy (verified when it was uploaded).
pub async fn current_policy(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> RegistryResult<Option<Policy>> {
    let Some((_, signed)) = crate::policy::latest_policy(conn, org_id).await? else {
        return Ok(None);
    };
    let bytes = signed
        .unverified_payload()
        .map_err(|e| invalid(e.to_string()))?;
    Ok(serde_json::from_slice(&bytes).ok())
}

/// The approval rules in force: the current policy's, or the defaults.
pub async fn rules(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<Option<ApprovalRules>> {
    Ok(current_policy(conn, org_id).await?.map(|p| p.approvals))
}

fn view(row: ApproverRow, in_policy: &[String]) -> ApproverView {
    ApproverView {
        in_policy: in_policy.contains(&row.fingerprint),
        id: row.id,
        org_id: row.org_id,
        user_id: row.user_id,
        name: row.name,
        fingerprint: row.fingerprint,
        created_at: row.created_at,
        revoked_at: row.revoked_at,
    }
}

pub async fn list_approvers(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> RegistryResult<Vec<ApproverView>> {
    let rows: Vec<ApproverRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {APPROVER_COLS} FROM agent_approvers WHERE org_id = $1 \
          ORDER BY revoked_at IS NOT NULL, created_at DESC"
    )))
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    let in_policy = policy_fingerprints(conn, org_id).await?;
    Ok(rows.into_iter().map(|r| view(r, &in_policy)).collect())
}

/// The live approvers, as the next policy lists them.
pub async fn policy_approvers(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> RegistryResult<Vec<huxley_agent_proto::policy::Approver>> {
    let rows: Vec<ApproverRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {APPROVER_COLS} FROM agent_approvers WHERE org_id = $1 AND revoked_at IS NULL \
          ORDER BY created_at"
    )))
    .bind(org_id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| huxley_agent_proto::policy::Approver {
            id: r.id,
            name: r.name,
            key: r.key.0,
            client_org_id: None,
        })
        .collect())
}

async fn live_approver(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> RegistryResult<Option<ApproverRow>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {APPROVER_COLS} FROM agent_approvers \
          WHERE org_id = $1 AND user_id = $2 AND revoked_at IS NULL"
    )))
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(conn)
    .await?)
}

/// The caller's own live approver key at a provider, if any.
pub async fn my_approver(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> RegistryResult<Option<MyApprover>> {
    Ok(live_approver(conn, org_id, user_id)
        .await?
        .map(|r| MyApprover {
            id: r.id,
            credential_id: r.key.0.passkey.credential_id.clone(),
            wrapped_seed: r.wrapped_seed.0,
        }))
}

/// Starts an enrolment: a single-use nonce for the statement, 10 minutes.
pub async fn begin_enrolment(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> RegistryResult<String> {
    sqlx::query("DELETE FROM agent_approver_enrolments WHERE expires_at < now()")
        .execute(&mut *conn)
        .await?;
    let nonce = {
        use aws_lc_rs::rand::SecureRandom as _;
        let mut bytes = [0u8; 32];
        aws_lc_rs::rand::SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| invalid("no randomness"))?;
        URL_SAFE_NO_PAD.encode(bytes)
    };
    sqlx::query(
        "INSERT INTO agent_approver_enrolments (nonce, org_id, user_id, expires_at) \
         VALUES ($1, $2, $3, now() + interval '10 minutes')",
    )
    .bind(&nonce)
    .bind(org_id)
    .bind(user_id)
    .execute(conn)
    .await?;
    Ok(nonce)
}

/// What finishing an enrolment needs.
#[derive(Debug)]
pub struct Enrolment<'a> {
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub name: &'a str,
    /// The passkey the assertion names, from the user's registered passkeys.
    pub passkey: PasskeyCredential,
    pub approval: &'a Approval,
    pub wrapped_seed: Wrapped,
}

/// Finishes an enrolment after checking both signatures over the statement
/// and its nonce. Replaces the user's previous approver key at this
/// provider, if any.
pub async fn finish_enrolment(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    enrolment: Enrolment<'_>,
    check: &Check<'_>,
) -> RegistryResult<ApproverView> {
    let name = enrolment.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(invalid("give the approver a name (up to 200 characters)"));
    }
    let raw = URL_SAFE_NO_PAD
        .decode(&enrolment.approval.statement)
        .map_err(|_| invalid("the statement isn't base64url"))?;
    let statement: EnrolmentStatement =
        serde_json::from_slice(&raw).map_err(|_| invalid("not an enrolment statement"))?;
    let key = ApproverKey {
        passkey: enrolment.passkey,
        ml_dsa_87: Some(statement.ml_dsa_87.clone()),
    };
    // Both halves, always: an approver without a post-quantum key can't
    // enrol through the browser.
    approval::verify(
        &key,
        enrolment.approval,
        &Check {
            require_post_quantum: true,
            ..*check
        },
    )
    .map_err(|e| invalid(format!("the enrolment doesn't verify: {e}")))?;
    if statement.kind != ENROLMENT_KIND
        || statement.org_id != enrolment.org_id
        || statement.user_id != enrolment.user_id
        || enrolment.approval.assertion.credential_id != key.passkey.credential_id
        || enrolment.wrapped_seed.credential_id != key.passkey.credential_id
    {
        return Err(invalid(
            "the enrolment statement doesn't match this enrolment",
        ));
    }
    let used = sqlx::query(
        "DELETE FROM agent_approver_enrolments \
          WHERE nonce = $1 AND org_id = $2 AND user_id = $3 AND expires_at > now()",
    )
    .bind(&statement.nonce)
    .bind(enrolment.org_id)
    .bind(enrolment.user_id)
    .execute(&mut *conn)
    .await?;
    if used.rows_affected() != 1 {
        return Err(invalid(
            "this enrolment expired or was already used; start again",
        ));
    }
    sqlx::query(
        "UPDATE agent_approvers SET revoked_at = now() \
          WHERE org_id = $1 AND user_id = $2 AND revoked_at IS NULL",
    )
    .bind(enrolment.org_id)
    .bind(enrolment.user_id)
    .execute(&mut *conn)
    .await?;
    let fingerprint = key.fingerprint().to_string();
    let row: ApproverRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO agent_approvers (id, org_id, user_id, name, key, fingerprint, wrapped_seed) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {APPROVER_COLS}"
    )))
    .bind(Uuid::now_v7())
    .bind(enrolment.org_id)
    .bind(enrolment.user_id)
    .bind(name)
    .bind(sqlx::types::Json(&key))
    .bind(&fingerprint)
    .bind(sqlx::types::Json(&enrolment.wrapped_seed))
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.approver_enrolled")
            .org(enrolment.org_id)
            .details(json!({ "approverId": row.id, "fingerprint": fingerprint })),
    )
    .await
    .map_err(db)?;
    let in_policy = policy_fingerprints(conn, enrolment.org_id).await?;
    Ok(view(row, &in_policy))
}

/// Revokes an approver: the next draft policy drops them, and their
/// approvals stop counting here at once.
pub async fn revoke_approver(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> RegistryResult<ApproverView> {
    let row: ApproverRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE agent_approvers SET revoked_at = coalesce(revoked_at, now()) \
          WHERE id = $1 RETURNING {APPROVER_COLS}"
    )))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.approver_revoked")
            .org(row.org_id)
            .details(json!({ "approverId": row.id, "fingerprint": row.fingerprint })),
    )
    .await
    .map_err(db)?;
    let in_policy = policy_fingerprints(conn, row.org_id).await?;
    Ok(view(row, &in_policy))
}

/// The approver's provider and user (to check who may revoke it).
pub async fn approver_owner(conn: &mut PgConnection, id: Uuid) -> RegistryResult<(Uuid, Uuid)> {
    sqlx::query_as("SELECT org_id, user_id FROM agent_approvers WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(RegistryError::NotFound)
}

/// What approving a script version means (§6.10.3.9): exactly this source,
/// these parameters, this script. Agents check the source they're sent
/// against `sourceSha384`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptStatement {
    /// `script`.
    pub kind: String,
    pub v: u32,
    /// The provider whose policy lists the approvers.
    pub provider_org_id: Uuid,
    /// The script's organization.
    pub org_id: Uuid,
    pub script_id: Uuid,
    pub key: String,
    pub name: String,
    pub language: String,
    pub version: i32,
    /// base64url SHA-384 of the source's UTF-8 bytes.
    pub source_sha384: String,
    /// base64url SHA-384 of the parameter schema's JSON.
    pub parameters_sha384: String,
}

fn sha384_b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA384, bytes))
}

/// A script version, as approvals see it.
#[derive(Debug, Clone)]
pub struct ScriptVersion {
    pub statement: ScriptStatement,
    /// The statement's exact bytes (what is signed).
    pub bytes: Vec<u8>,
    pub created_by: Option<Uuid>,
}

/// Builds a script version's statement. Run in system scope.
pub async fn script_version(
    conn: &mut PgConnection,
    script_id: Uuid,
    version: i32,
) -> RegistryResult<ScriptVersion> {
    #[derive(sqlx::FromRow)]
    struct Row {
        org_id: Uuid,
        key: String,
        name: String,
        language: String,
        source: String,
        parameters: serde_json::Value,
        created_by: Option<Uuid>,
    }
    let row: Option<Row> =
        sqlx::query_as(
            "SELECT s.org_id, s.key, s.name, s.language::text AS language, v.source, v.parameters, v.created_by \
               FROM scripts s JOIN script_versions v ON v.script_id = s.id \
              WHERE s.id = $1 AND v.version = $2",
        )
        .bind(script_id)
        .bind(version)
        .fetch_optional(&mut *conn)
        .await?;
    let Row {
        org_id,
        key,
        name,
        language,
        source,
        parameters,
        created_by,
    } = row.ok_or(RegistryError::NotFound)?;
    let provider_org_id = crate::policy::provider_of(conn, org_id).await?;
    let statement = ScriptStatement {
        kind: SCRIPT_KIND.into(),
        v: 1,
        provider_org_id,
        org_id,
        script_id,
        key,
        name,
        language,
        version,
        source_sha384: sha384_b64(source.as_bytes()),
        parameters_sha384: sha384_b64(
            &serde_json::to_vec(&parameters).map_err(|e| invalid(e.to_string()))?,
        ),
    };
    let bytes = serde_json::to_vec(&statement).map_err(|e| invalid(e.to_string()))?;
    Ok(ScriptVersion {
        statement,
        bytes,
        created_by,
    })
}

/// One approval of a script version.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentScriptApproval)]
pub struct ApprovalView {
    pub id: Uuid,
    pub approver_id: Uuid,
    pub approver_name: String,
    pub user_id: Uuid,
    pub fingerprint: String,
    pub post_quantum: bool,
    /// The approver has been revoked: the approval no longer counts.
    pub revoked: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub async fn script_approvals(
    conn: &mut PgConnection,
    script_id: Uuid,
    version: i32,
) -> RegistryResult<Vec<ApprovalView>> {
    Ok(sqlx::query_as(
        "SELECT a.id, a.approver_id, p.name AS approver_name, p.user_id, p.fingerprint, \
                a.post_quantum, p.revoked_at IS NOT NULL AS revoked, a.created_at \
           FROM agent_script_approvals a JOIN agent_approvers p ON p.id = a.approver_id \
          WHERE a.script_id = $1 AND a.version = $2 ORDER BY a.created_at",
    )
    .bind(script_id)
    .bind(version)
    .fetch_all(conn)
    .await?)
}

/// Records `user_id`'s approval of a script version, after checking it's
/// over this version's statement and verifies against their approver key.
pub async fn approve_script(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    script_id: Uuid,
    version: i32,
    user_id: Uuid,
    approval: &Approval,
    check: &Check<'_>,
) -> RegistryResult<ApprovalView> {
    let target = script_version(&mut *conn, script_id, version).await?;
    let provider = target.statement.provider_org_id;
    let approver = live_approver(&mut *conn, provider, user_id)
        .await?
        .ok_or_else(|| invalid("enrol as an approver first"))?;
    let rules = rules(&mut *conn, provider).await?;
    let author_may_approve = rules.as_ref().is_some_and(|r| r.quorum.author_may_approve);
    if !author_may_approve && target.created_by == Some(user_id) {
        return Err(invalid(
            "the policy doesn't let authors approve their own scripts",
        ));
    }
    let signed = URL_SAFE_NO_PAD
        .decode(&approval.statement)
        .map_err(|_| invalid("the statement isn't base64url"))?;
    if signed != target.bytes {
        return Err(invalid(
            "the approval is for a different statement (the version changed?); reload and approve again",
        ));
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
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO agent_script_approvals \
           (id, org_id, script_id, version, approver_id, approval, post_quantum) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (script_id, version, approver_id) DO NOTHING",
    )
    .bind(id)
    .bind(target.statement.org_id)
    .bind(script_id)
    .bind(version)
    .bind(approver.id)
    .bind(sqlx::types::Json(approval))
    .bind(verified.post_quantum)
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(invalid("you've already approved this version"));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.script_approved")
            .org(target.statement.org_id)
            .details(json!({
                "scriptId": script_id,
                "version": version,
                "approverId": approver.id,
                "sourceSha384": target.statement.source_sha384,
                "postQuantum": verified.post_quantum,
            })),
    )
    .await
    .map_err(db)?;
    script_approvals(conn, script_id, version)
        .await?
        .into_iter()
        .find(|a| a.id == id)
        .ok_or(RegistryError::NotFound)
}
