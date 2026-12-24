//! Signed per-client secret bindings (sc-229, ADR-123 third amendment).
//!
//! A script version can mark a secret slot as **bound**: on each client's
//! devices, the slot is filled from the vault item a binding for that
//! client names. A binding is a statement `{script, slot, client, item}`
//! ([`BindingStatement`]) that approvers sign with the same hybrid
//! approvals as script versions, kept apart from versions, so adding a
//! client is one binding and not a new version.
//!
//! - The provider's approvers may bind for any of its clients, an item at
//!   that client or at the provider. A client's own approvers (portal
//!   contacts) only for their own client, and only its own items.
//! - A binding counts once enough approvers authorised for its client
//!   (the provider's, or the client's own) approved it: the policy's
//!   quorum, and the client's co-approvals on top when it asks for them.
//!   Then it replaces the client's previous binding for the slot.
//! - Revoking one stops runs using it at once (queued tasks carrying it
//!   expire), and the next draft policy lists its approvals as revoked, so
//!   devices refuse it too once the root signs that policy.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{self, Approval, Check};
use huxley_agent_proto::task::{BINDING_KIND, BindingStatement, SignedBinding};
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::approvals::Who;
use crate::registry::{RegistryError, RegistryResult};

#[allow(clippy::needless_pass_by_value)] // used as map_err(db)
fn db(e: huxley_db::DbError) -> RegistryError {
    RegistryError::Invalid(e.to_string())
}

fn invalid(message: impl Into<String>) -> RegistryError {
    RegistryError::Invalid(message.into())
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// What to bind.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewAgentSecretBinding)]
pub struct NewBinding {
    pub script_id: Uuid,
    /// A slot the script's published version marks as bound.
    pub slot: String,
    /// The client (or the provider) whose devices it's for.
    pub org_id: Uuid,
    /// The vault item that fills the slot there: at that organization, or
    /// (for the provider's approvers) at the provider.
    pub item_id: Uuid,
}

/// One approval of a binding.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentSecretBindingApproval)]
pub struct BindingApprovalView {
    pub approver_id: Uuid,
    pub approver_name: String,
    /// Set when the client's own approver gave it.
    pub client_org_id: Option<Uuid>,
    pub post_quantum: bool,
    /// The approver has been revoked: the approval no longer counts.
    pub revoked: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A binding, as people see it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentSecretBinding)]
pub struct BindingView {
    pub id: Uuid,
    /// The client (or the provider) whose devices it's for.
    pub org_id: Uuid,
    pub org_name: String,
    pub provider_org_id: Uuid,
    pub script_id: Uuid,
    pub script_name: String,
    pub slot: String,
    pub item_id: Uuid,
    pub item_name: String,
    /// The item's organization.
    pub item_org_id: Uuid,
    /// `pending` (waiting for approvals), `active` (runs use it) or
    /// `revoked`.
    pub status: String,
    #[schema(value_type = Object)]
    pub statement: BindingStatement,
    /// base64url of the exact statement bytes that are signed.
    pub statement_bytes: String,
    /// base64url SHA-384 digest: the passkey's challenge.
    pub digest: String,
    pub approvals: Vec<BindingApprovalView>,
    /// Approvals it needs (the policy's quorum) ...
    pub required: u32,
    /// ... of which from the client's own approvers (its co-approvals).
    pub client_required: u32,
    pub created_by: Option<Uuid>,
    /// Set when a client's portal contact made it.
    pub created_by_portal: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub active_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
    pub revoked_reason: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    org_id: Uuid,
    org_name: String,
    provider_org_id: Uuid,
    script_id: Uuid,
    script_name: String,
    slot: String,
    item_id: Uuid,
    item_name: String,
    item_org_id: Uuid,
    statement: Vec<u8>,
    created_by: Option<Uuid>,
    created_by_portal: Option<Uuid>,
    created_at: OffsetDateTime,
    active_at: Option<OffsetDateTime>,
    revoked_at: Option<OffsetDateTime>,
    revoked_reason: Option<String>,
}

const SELECT: &str = "SELECT b.id, b.org_id, o.name AS org_name, b.provider_org_id, b.script_id, \
    s.name AS script_name, b.slot, b.item_id, i.name AS item_name, i.org_id AS item_org_id, \
    b.statement, b.created_by, b.created_by_portal, b.created_at, b.active_at, b.revoked_at, \
    b.revoked_reason \
    FROM agent_secret_bindings b \
    JOIN organizations o ON o.id = b.org_id \
    JOIN scripts s ON s.id = b.script_id \
    JOIN vault_items i ON i.id = b.item_id";

/// The approvals a binding needs: the policy's quorum (default 1), and
/// the client's co-approvals.
async fn needed(conn: &mut PgConnection, provider: Uuid, org: Uuid) -> RegistryResult<(u32, u32)> {
    let quorum = crate::approvals::rules(&mut *conn, provider)
        .await?
        .map_or(1, |r| r.quorum.default)
        .max(1);
    let client = crate::controls::get(&mut *conn, org).await?.co_approvals;
    Ok((quorum, u32::try_from(client).unwrap_or(0)))
}

async fn approvals_of(
    conn: &mut PgConnection,
    binding: Uuid,
) -> RegistryResult<Vec<BindingApprovalView>> {
    Ok(sqlx::query_as(
        "SELECT a.approver_id, p.name AS approver_name, p.client_org_id, a.post_quantum, \
                p.revoked_at IS NOT NULL AS revoked, a.created_at \
           FROM agent_secret_binding_approvals a JOIN agent_approvers p ON p.id = a.approver_id \
          WHERE a.binding_id = $1 ORDER BY a.created_at",
    )
    .bind(binding)
    .fetch_all(conn)
    .await?)
}

async fn view(conn: &mut PgConnection, row: Row) -> RegistryResult<BindingView> {
    let statement: BindingStatement =
        serde_json::from_slice(&row.statement).map_err(|e| invalid(e.to_string()))?;
    let approvals = approvals_of(&mut *conn, row.id).await?;
    let (required, client_required) = needed(&mut *conn, row.provider_org_id, row.org_id).await?;
    let status = if row.revoked_at.is_some() {
        "revoked"
    } else if row.active_at.is_some() {
        "active"
    } else {
        "pending"
    };
    Ok(BindingView {
        id: row.id,
        org_id: row.org_id,
        org_name: row.org_name,
        provider_org_id: row.provider_org_id,
        script_id: row.script_id,
        script_name: row.script_name,
        slot: row.slot,
        item_id: row.item_id,
        item_name: row.item_name,
        item_org_id: row.item_org_id,
        status: status.into(),
        statement,
        statement_bytes: b64(&row.statement),
        digest: b64(&approval::digest(&row.statement)),
        approvals,
        required,
        client_required,
        created_by: row.created_by,
        created_by_portal: row.created_by_portal,
        created_at: row.created_at,
        active_at: row.active_at,
        revoked_at: row.revoked_at,
        revoked_reason: row.revoked_reason,
    })
}

/// One binding. Run in system scope (callers check who may see it).
pub async fn get(conn: &mut PgConnection, id: Uuid) -> RegistryResult<BindingView> {
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE b.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(RegistryError::NotFound)?;
    view(conn, row).await
}

/// Which bindings to list.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub script_id: Option<Uuid>,
    /// Only bindings for these organizations' devices.
    pub org_ids: Option<Vec<Uuid>>,
    /// Revoked ones too.
    pub include_revoked: bool,
}

/// Bindings, newest first (at most 500). Run in system scope.
pub async fn list(conn: &mut PgConnection, filter: &Filter) -> RegistryResult<Vec<BindingView>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR b.script_id = $1) \
            AND ($2::uuid[] IS NULL OR b.org_id = ANY($2)) \
            AND ($3 OR b.revoked_at IS NULL) \
          ORDER BY b.revoked_at IS NOT NULL, o.name, s.name, b.slot, b.created_at DESC LIMIT 500"
    )))
    .bind(filter.script_id)
    .bind(filter.org_ids.as_deref())
    .bind(filter.include_revoked)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(view(&mut *conn, row).await?);
    }
    Ok(out)
}

/// A binding's organization and provider, to check who may act on it.
pub async fn owner(conn: &mut PgConnection, id: Uuid) -> RegistryResult<(Uuid, Uuid)> {
    sqlx::query_as("SELECT org_id, provider_org_id FROM agent_secret_bindings WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(RegistryError::NotFound)
}

/// The slots the script's published version marks as bound, and the
/// script's organization.
pub async fn bound_slots(
    conn: &mut PgConnection,
    script_id: Uuid,
) -> RegistryResult<(Uuid, Vec<String>)> {
    let row: Option<(Uuid, Option<i32>)> =
        sqlx::query_as("SELECT org_id, current_version FROM scripts WHERE id = $1")
            .bind(script_id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, version) = row.ok_or(RegistryError::NotFound)?;
    let Some(version) = version else {
        return Ok((org, Vec::new()));
    };
    let target = crate::approvals::script_version(conn, script_id, version).await?;
    Ok((org, target.statement.bound_secrets))
}

/// Makes a binding, waiting for approvals. Run in system scope after the
/// caller's permissions are checked; `who` is checked here (a client's
/// approver binds only its own client's items).
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    request: &NewBinding,
    who: Who,
) -> RegistryResult<BindingView> {
    let (script_org, slots) = bound_slots(&mut *conn, request.script_id).await?;
    let provider = crate::policy::provider_of(&mut *conn, request.org_id).await?;
    if crate::policy::provider_of(&mut *conn, script_org).await? != provider {
        return Err(RegistryError::NotFound);
    }
    // The script runs on this organization's devices at all.
    if script_org != provider && script_org != request.org_id {
        return Err(invalid(
            "the script belongs to another client, so it never runs on these devices",
        ));
    }
    if let Some(client) = who.client()
        && client != request.org_id
    {
        return Err(RegistryError::NotFound);
    }
    if !slots.contains(&request.slot) {
        return Err(invalid(format!(
            "the script's published version doesn't bind the secret {:?} per client",
            request.slot
        )));
    }
    check_item(&mut *conn, request, who, provider).await?;
    let waiting: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM agent_secret_bindings \
          WHERE script_id = $1 AND slot = $2 AND org_id = $3 \
            AND revoked_at IS NULL AND active_at IS NULL)",
    )
    .bind(request.script_id)
    .bind(&request.slot)
    .bind(request.org_id)
    .fetch_one(&mut *conn)
    .await?;
    if waiting {
        return Err(invalid(
            "a binding for this secret and organization is already waiting for approvals: approve or revoke it first",
        ));
    }
    let id = Uuid::now_v7();
    let statement = BindingStatement {
        kind: BINDING_KIND.into(),
        v: 1,
        provider_org_id: provider,
        binding_id: id,
        script_id: request.script_id,
        slot: request.slot.clone(),
        client_org_id: request.org_id,
        item_id: request.item_id,
        issued_at: OffsetDateTime::now_utc().unix_timestamp(),
    };
    let bytes = serde_json::to_vec(&statement).map_err(|e| invalid(e.to_string()))?;
    sqlx::query(
        "INSERT INTO agent_secret_bindings \
           (id, org_id, provider_org_id, script_id, slot, item_id, statement, created_by, created_by_portal) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(request.org_id)
    .bind(provider)
    .bind(request.script_id)
    .bind(&request.slot)
    .bind(request.item_id)
    .bind(&bytes)
    .bind(who.user())
    .bind(who.account())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.secret_binding_created")
            .org(request.org_id)
            .details(json!({
                "bindingId": id,
                "scriptId": request.script_id,
                "slot": request.slot,
                "itemId": request.item_id,
            })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// The vault item may fill the binding: it exists, holds a secret, and
/// belongs to the organization (or its provider; a client's own approvers
/// bind only their own items).
async fn check_item(
    conn: &mut PgConnection,
    request: &NewBinding,
    who: Who,
    provider: Uuid,
) -> RegistryResult<()> {
    let item_org: Option<(Uuid, bool)> =
        sqlx::query_as("SELECT org_id, secret_sealed IS NOT NULL FROM vault_items WHERE id = $1")
            .bind(request.item_id)
            .fetch_optional(&mut *conn)
            .await?;
    let (item_org, has_secret) = item_org.ok_or_else(|| invalid("the vault item wasn't found"))?;
    let allowed = match who.client() {
        // A client's own approvers bind only their own items.
        Some(client) => item_org == client,
        None => item_org == request.org_id || item_org == provider,
    };
    if !allowed {
        return Err(invalid(if who.client().is_some() {
            "choose one of your own organization's vault items"
        } else {
            "the vault item must belong to that organization or its provider"
        }));
    }
    if !has_secret {
        return Err(invalid(
            "the vault item has no secret to fill the slot with",
        ));
    }
    Ok(())
}

/// A binding's row: organization, provider, script, statement, revoked.
type BindingRow = (Uuid, Uuid, Uuid, Vec<u8>, Option<OffsetDateTime>);

/// Records an approval of a binding, after checking it's over the
/// binding's statement and verifies against the approver's key; once
/// there are enough, the binding replaces the client's previous one.
pub async fn approve(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    who: Who,
    approval: &Approval,
    check: &Check<'_>,
) -> RegistryResult<BindingView> {
    let row: Option<BindingRow> = sqlx::query_as(
        "SELECT org_id, provider_org_id, script_id, statement, revoked_at \
           FROM agent_secret_bindings WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org, provider, script_id, bytes, revoked) = row.ok_or(RegistryError::NotFound)?;
    if who.client().is_some_and(|c| c != org) {
        return Err(RegistryError::NotFound);
    }
    if revoked.is_some() {
        return Err(invalid("the binding was revoked"));
    }
    let approver = crate::approvals::live_approver(&mut *conn, provider, who)
        .await?
        .ok_or_else(|| invalid("enrol as an approver first"))?;
    let signed = URL_SAFE_NO_PAD
        .decode(&approval.statement)
        .map_err(|_| invalid("the statement isn't base64url"))?;
    if signed != bytes {
        return Err(invalid(
            "the approval is for a different statement; reload and approve again",
        ));
    }
    let rules = crate::approvals::rules(&mut *conn, provider).await?;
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
            "the policy needs this script's bindings approved in the CLI: use `huxley agent approve binding`",
        ));
    }
    let inserted = sqlx::query(
        "INSERT INTO agent_secret_binding_approvals \
           (id, org_id, binding_id, approver_id, approval, post_quantum) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (binding_id, approver_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(id)
    .bind(approver.id)
    .bind(sqlx::types::Json(approval))
    .bind(verified.post_quantum)
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(invalid("you've already approved this binding"));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.secret_binding_approved")
            .org(org)
            .details(json!({
                "bindingId": id,
                "approverId": approver.id,
                "postQuantum": verified.post_quantum,
            })),
    )
    .await
    .map_err(db)?;
    activate_if_approved(&mut *conn, ctx, id).await?;
    get(conn, id).await
}

/// Live approvals by approvers authorised for the binding's organization:
/// all of them, and the organization's own.
async fn counts(conn: &mut PgConnection, id: Uuid, org: Uuid) -> RegistryResult<(u32, u32)> {
    let (all, own): (i64, i64) = sqlx::query_as(
        "SELECT count(DISTINCT a.approver_id), \
                count(DISTINCT a.approver_id) FILTER (WHERE p.client_org_id = $2) \
           FROM agent_secret_binding_approvals a JOIN agent_approvers p ON p.id = a.approver_id \
          WHERE a.binding_id = $1 AND p.revoked_at IS NULL \
            AND (p.client_org_id IS NULL OR p.client_org_id = $2)",
    )
    .bind(id)
    .bind(org)
    .fetch_one(conn)
    .await?;
    Ok((
        u32::try_from(all).unwrap_or(0),
        u32::try_from(own).unwrap_or(0),
    ))
}

async fn activate_if_approved(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> RegistryResult<()> {
    let (org, provider, script_id, slot, active): (
        Uuid,
        Uuid,
        Uuid,
        String,
        Option<OffsetDateTime>,
    ) = sqlx::query_as(
        "SELECT org_id, provider_org_id, script_id, slot, active_at \
               FROM agent_secret_bindings WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    if active.is_some() {
        return Ok(());
    }
    let (required, client_required) = needed(&mut *conn, provider, org).await?;
    let (all, own) = counts(&mut *conn, id, org).await?;
    if all < required || own < client_required {
        return Ok(());
    }
    // The client's previous binding for this slot is replaced.
    let replaced: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE agent_secret_bindings \
            SET revoked_at = now(), revoked_reason = 'replaced' \
          WHERE script_id = $1 AND slot = $2 AND org_id = $3 AND id <> $4 \
            AND revoked_at IS NULL AND active_at IS NOT NULL RETURNING id",
    )
    .bind(script_id)
    .bind(&slot)
    .bind(org)
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    for old in &replaced {
        stop_queued(&mut *conn, *old).await?;
    }
    sqlx::query("UPDATE agent_secret_bindings SET active_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.secret_binding_activated")
            .org(org)
            .details(json!({ "bindingId": id, "replaced": replaced })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// Queued tasks that carry a binding expire (devices never get them).
async fn stop_queued(conn: &mut PgConnection, binding: Uuid) -> RegistryResult<u64> {
    Ok(sqlx::query(
        "UPDATE agent_tasks SET status = 'expired', finished_at = now(), \
                reason = 'the secret binding it carries was revoked' \
          WHERE status = 'queued' AND $1 = ANY (binding_ids)",
    )
    .bind(binding)
    .execute(conn)
    .await?
    .rows_affected())
}

/// Revokes a binding: runs stop using it at once, and the next draft
/// policy lists its approvals as revoked. A client's approver may revoke
/// only its own client's bindings.
pub async fn revoke(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    who: Who,
) -> RegistryResult<BindingView> {
    let (org, _) = owner(&mut *conn, id).await?;
    if who.client().is_some_and(|c| c != org) {
        return Err(RegistryError::NotFound);
    }
    let done = sqlx::query(
        "UPDATE agent_secret_bindings \
            SET revoked_at = now(), revoked_by = $2, revoked_by_portal = $3, revoked_reason = 'revoked' \
          WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .bind(who.user())
    .bind(who.account())
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 1 {
        let stopped = stop_queued(&mut *conn, id).await?;
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("agent.secret_binding_revoked")
                .org(org)
                .details(json!({ "bindingId": id, "queuedTasksStopped": stopped })),
        )
        .await
        .map_err(db)?;
    }
    get(conn, id).await
}

/// A binding a run uses: the item and what the task carries.
#[derive(Debug, Clone)]
pub struct Active {
    pub id: Uuid,
    pub org_id: Uuid,
    pub slot: String,
    pub item_id: Uuid,
    pub signed: SignedBinding,
}

/// The live, approved bindings of a script's slots for these
/// organizations, with their approvals (live approvers only).
pub async fn active_for(
    conn: &mut PgConnection,
    script_id: Uuid,
    slots: &[String],
    orgs: &[Uuid],
) -> RegistryResult<Vec<Active>> {
    if slots.is_empty() || orgs.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(Uuid, Uuid, String, Uuid, Vec<u8>)> = sqlx::query_as(
        "SELECT id, org_id, slot, item_id, statement FROM agent_secret_bindings \
          WHERE script_id = $1 AND slot = ANY($2) AND org_id = ANY($3) \
            AND revoked_at IS NULL AND active_at IS NOT NULL",
    )
    .bind(script_id)
    .bind(slots)
    .bind(orgs)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (id, org_id, slot, item_id, statement) in rows {
        let approvals: Vec<(sqlx::types::Json<Approval>,)> = sqlx::query_as(
            "SELECT a.approval FROM agent_secret_binding_approvals a \
               JOIN agent_approvers p ON p.id = a.approver_id \
              WHERE a.binding_id = $1 AND p.revoked_at IS NULL ORDER BY a.created_at",
        )
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
        out.push(Active {
            id,
            org_id,
            slot,
            item_id,
            signed: SignedBinding {
                statement: b64(&statement),
                approvals: approvals.into_iter().map(|(a,)| a.0).collect(),
            },
        });
    }
    Ok(out)
}

/// The approval IDs of the provider's revoked bindings (by live
/// approvers: a revoked approver's approvals leave the policy anyway),
/// for the next draft policy's `revoked_approvals`.
pub async fn revoked_approval_ids(
    conn: &mut PgConnection,
    provider: Uuid,
) -> RegistryResult<Vec<String>> {
    let rows: Vec<(sqlx::types::Json<Approval>,)> = sqlx::query_as(
        "SELECT a.approval FROM agent_secret_binding_approvals a \
           JOIN agent_secret_bindings b ON b.id = a.binding_id \
           JOIN agent_approvers p ON p.id = a.approver_id \
          WHERE b.provider_org_id = $1 AND b.revoked_at IS NOT NULL AND p.revoked_at IS NULL \
          ORDER BY a.created_at",
    )
    .bind(provider)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .iter()
        .map(|(a,)| huxley_agent_proto::task::approval_id(&a.0))
        .collect())
}
