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

/// Who an approver is: a staff user (the MSP's), or a portal contact of a
/// client (co-approval, §6.10.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    User(Uuid),
    Portal { account: Uuid, client: Uuid },
}

impl Who {
    /// The ID an enrolment statement names (`userId`).
    pub const fn id(self) -> Uuid {
        match self {
            Self::User(id) | Self::Portal { account: id, .. } => id,
        }
    }
    pub(crate) const fn user(self) -> Option<Uuid> {
        match self {
            Self::User(id) => Some(id),
            Self::Portal { .. } => None,
        }
    }
    pub(crate) const fn account(self) -> Option<Uuid> {
        match self {
            Self::User(_) => None,
            Self::Portal { account, .. } => Some(account),
        }
    }
    pub(crate) const fn client(self) -> Option<Uuid> {
        match self {
            Self::User(_) => None,
            Self::Portal { client, .. } => Some(client),
        }
    }
}

/// A live (or revoked) approver.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApproverView {
    pub id: Uuid,
    pub org_id: Uuid,
    /// The staff user, for the MSP's approvers.
    pub user_id: Option<Uuid>,
    /// The client, for a client's own approvers (portal contacts).
    pub client_org_id: Option<Uuid>,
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
pub(crate) struct ApproverRow {
    pub(crate) id: Uuid,
    org_id: Uuid,
    user_id: Option<Uuid>,
    client_org_id: Option<Uuid>,
    name: String,
    pub(crate) key: sqlx::types::Json<ApproverKey>,
    fingerprint: String,
    wrapped_seed: sqlx::types::Json<Wrapped>,
    created_at: OffsetDateTime,
    revoked_at: Option<OffsetDateTime>,
}

const APPROVER_COLS: &str = "id, org_id, user_id, client_org_id, name, key, fingerprint, wrapped_seed, created_at, revoked_at";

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
        client_org_id: row.client_org_id,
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
            client_org_id: r.client_org_id,
        })
        .collect())
}

pub(crate) async fn live_approver(
    conn: &mut PgConnection,
    org_id: Uuid,
    who: Who,
) -> RegistryResult<Option<ApproverRow>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {APPROVER_COLS} FROM agent_approvers \
          WHERE org_id = $1 AND (user_id = $2 OR portal_account_id = $3) AND revoked_at IS NULL"
    )))
    .bind(org_id)
    .bind(who.user())
    .bind(who.account())
    .fetch_optional(conn)
    .await?)
}

/// The caller's own live approver key at a provider, if any.
pub async fn my_approver(
    conn: &mut PgConnection,
    org_id: Uuid,
    who: Who,
) -> RegistryResult<Option<MyApprover>> {
    Ok(live_approver(conn, org_id, who).await?.map(|r| MyApprover {
        id: r.id,
        credential_id: r.key.0.passkey.credential_id.clone(),
        wrapped_seed: r.wrapped_seed.0,
    }))
}

/// Starts an enrolment: a single-use nonce for the statement, 10 minutes.
pub async fn begin_enrolment(
    conn: &mut PgConnection,
    org_id: Uuid,
    who: Who,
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
        "INSERT INTO agent_approver_enrolments (nonce, org_id, user_id, portal_account_id, expires_at) \
         VALUES ($1, $2, $3, $4, now() + interval '10 minutes')",
    )
    .bind(&nonce)
    .bind(org_id)
    .bind(who.user())
    .bind(who.account())
    .execute(conn)
    .await?;
    Ok(nonce)
}

/// What finishing an enrolment needs.
#[derive(Debug)]
pub struct Enrolment<'a> {
    pub org_id: Uuid,
    pub who: Who,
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
        || statement.user_id != enrolment.who.id()
        || enrolment.approval.assertion.credential_id != key.passkey.credential_id
        || enrolment.wrapped_seed.credential_id != key.passkey.credential_id
    {
        return Err(invalid(
            "the enrolment statement doesn't match this enrolment",
        ));
    }
    let used = sqlx::query(
        "DELETE FROM agent_approver_enrolments \
          WHERE nonce = $1 AND org_id = $2 AND (user_id = $3 OR portal_account_id = $4) \
            AND expires_at > now()",
    )
    .bind(&statement.nonce)
    .bind(enrolment.org_id)
    .bind(enrolment.who.user())
    .bind(enrolment.who.account())
    .execute(&mut *conn)
    .await?;
    if used.rows_affected() != 1 {
        return Err(invalid(
            "this enrolment expired or was already used; start again",
        ));
    }
    sqlx::query(
        "UPDATE agent_approvers SET revoked_at = now() \
          WHERE org_id = $1 AND (user_id = $2 OR portal_account_id = $3) AND revoked_at IS NULL",
    )
    .bind(enrolment.org_id)
    .bind(enrolment.who.user())
    .bind(enrolment.who.account())
    .execute(&mut *conn)
    .await?;
    let fingerprint = key.fingerprint().to_string();
    let row: ApproverRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO agent_approvers (id, org_id, user_id, portal_account_id, client_org_id, name, key, \
             fingerprint, wrapped_seed) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING {APPROVER_COLS}"
    )))
    .bind(Uuid::now_v7())
    .bind(enrolment.org_id)
    .bind(enrolment.who.user())
    .bind(enrolment.who.account())
    .bind(enrolment.who.client())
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

/// The approver's provider and staff user, if any (to check who may
/// revoke it).
pub async fn approver_owner(
    conn: &mut PgConnection,
    id: Uuid,
) -> RegistryResult<(Uuid, Option<Uuid>)> {
    sqlx::query_as("SELECT org_id, user_id FROM agent_approvers WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(RegistryError::NotFound)
}

pub use huxley_agent_proto::task::ScriptStatement;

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

/// The vault items each slot is limited to (`allowedItems`), sorted, for
/// the slots that have any.
fn secret_items(slots: &serde_json::Value) -> std::collections::BTreeMap<String, Vec<Uuid>> {
    slots
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let name = s["name"].as_str()?;
            let mut items: Vec<Uuid> = s["allowedItems"]
                .as_array()?
                .iter()
                .filter_map(|i| i.as_str()?.parse().ok())
                .collect();
            items.sort_unstable();
            items.dedup();
            (!items.is_empty()).then(|| (name.to_owned(), items))
        })
        .collect()
}

/// The slots marked `bound` (filled per client from signed bindings),
/// sorted.
fn bound_secrets(slots: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = slots
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["bound"].as_bool() == Some(true))
        .filter_map(|s| s["name"].as_str().map(str::to_owned))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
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
        secrets: serde_json::Value,
        created_by: Option<Uuid>,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT s.org_id, s.key, s.name, s.language::text AS language, v.source, v.parameters, \
                    v.secrets, v.created_by \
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
        secrets,
        created_by,
    } = row.ok_or(RegistryError::NotFound)?;
    let provider_org_id = crate::policy::provider_of(conn, org_id).await?;
    let statement = ScriptStatement {
        kind: huxley_agent_proto::task::SCRIPT_KIND.into(),
        v: 1,
        provider_org_id,
        org_id,
        script_id,
        key,
        name,
        language,
        version,
        // Low-privilege accounts come with a per-script setting later.
        run_as: "system".into(),
        source_sha384: sha384_b64(source.as_bytes()),
        parameters_sha384: sha384_b64(
            &serde_json::to_vec(&parameters).map_err(|e| invalid(e.to_string()))?,
        ),
        // The slots' names: approving the version approves exactly these.
        secrets: secrets
            .as_array()
            .map(|slots| {
                slots
                    .iter()
                    .filter_map(|s| s["name"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        // Where a slot is limited to some vault items, exactly those.
        secret_items: secret_items(&secrets),
        // Slots each client's approvers fill with a signed binding.
        bound_secrets: bound_secrets(&secrets),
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
    pub user_id: Option<Uuid>,
    /// Set when a client's own approver gave it (co-approval).
    pub client_org_id: Option<Uuid>,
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
        "SELECT a.id, a.approver_id, p.name AS approver_name, p.user_id, p.client_org_id, p.fingerprint, \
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
    who: Who,
    approval: &Approval,
    check: &Check<'_>,
) -> RegistryResult<ApprovalView> {
    let target = script_version(&mut *conn, script_id, version).await?;
    let provider = target.statement.provider_org_id;
    let approver = live_approver(&mut *conn, provider, who)
        .await?
        .ok_or_else(|| invalid("enrol as an approver first"))?;
    // A client's approvers approve only scripts that may run on its
    // devices: the provider's, or the client's own.
    if let Some(client) = who.client()
        && target.statement.org_id != provider
        && target.statement.org_id != client
    {
        return Err(RegistryError::NotFound);
    }
    let rules = rules(&mut *conn, provider).await?;
    let author_may_approve = rules.as_ref().is_some_and(|r| r.quorum.author_may_approve);
    if !author_may_approve && who.user().is_some() && target.created_by == who.user() {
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
    if who.client().is_none()
        && rules
            .as_ref()
            .is_some_and(|r| r.cli_only_scripts.contains(&script_id))
        && verified.origin != huxley_agent_crypto::webauthn::CLI_ORIGIN
    {
        return Err(invalid(
            "the policy needs this script approved in the CLI: use `huxley agent approve script`",
        ));
    }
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
