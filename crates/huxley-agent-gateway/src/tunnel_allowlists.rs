//! A client's tunnel allowlist, pushed by Huxley and signed by the
//! provider's root (ADR-151), server side. Like the policy, the root's
//! private key is never here:
//!
//! 1. an administrator sets the entries for a client: Huxley stores a
//!    **draft** with the next version;
//! 2. they sign it offline with `huxley-root tunnel-sign`;
//! 3. the signed allowlist is uploaded, verified against the registered
//!    root and the current version, and served to the client's devices,
//!    which verify it again against their pinned root.
//!
//! On a device the pushed list can only narrow its local one: a target
//! must be in both. Without a local list (`[tunnels]` with no `allow`), the
//! pushed one decides.

use huxley_agent_crypto::{PublicKey, Signed};
use huxley_agent_proto::tunnels::{ALLOWLIST_KIND, Allowlist, PushedAllowlist};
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

/// What Huxley holds for one organization's pushed allowlist.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistState {
    pub org_id: Uuid,
    /// The organization's name, for the person signing to read (the ID is
    /// what's signed).
    pub org_name: Option<String>,
    pub provider_org_id: Uuid,
    /// The signed version devices get (0: none yet).
    pub version: u64,
    /// The signed list's entries; none when lifted or not signed yet.
    pub allow: Option<Vec<String>>,
    /// Whether a signed list exists.
    pub signed_present: bool,
    /// The signed object, for `huxley-root tunnel-sign` to diff against.
    #[schema(value_type = Option<Object>)]
    pub current: Option<Signed>,
    /// What to sign next, if an administrator changed the entries.
    #[schema(value_type = Option<Object>)]
    pub draft: Option<PushedAllowlist>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub drafted_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub uploaded_at: Option<OffsetDateTime>,
}

#[derive(sqlx::FromRow)]
struct Row {
    org_id: Uuid,
    org_name: Option<String>,
    provider_org_id: Uuid,
    version: i64,
    allow: Option<Vec<String>>,
    signed: Option<sqlx::types::Json<Signed>>,
    draft: Option<sqlx::types::Json<PushedAllowlist>>,
    drafted_at: Option<OffsetDateTime>,
    uploaded_at: Option<OffsetDateTime>,
}

impl From<Row> for AllowlistState {
    fn from(r: Row) -> Self {
        Self {
            org_id: r.org_id,
            org_name: r.org_name,
            provider_org_id: r.provider_org_id,
            version: u64::try_from(r.version).unwrap_or(0),
            allow: r.allow,
            signed_present: r.signed.is_some(),
            current: r.signed.map(|s| s.0),
            draft: r.draft.map(|d| d.0),
            drafted_at: r.drafted_at,
            uploaded_at: r.uploaded_at,
        }
    }
}

const COLUMNS: &str = "a.org_id, o.name AS org_name, a.provider_org_id, a.version, a.allow, \
     a.signed, a.draft, a.drafted_at, a.uploaded_at";
const FROM: &str = "agent_tunnel_allowlists a LEFT JOIN organizations o ON o.id = a.org_id";

pub async fn get(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<Option<AllowlistState>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM {FROM} WHERE a.org_id = $1"
    )))
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(Into::into))
}

/// Every allowlist the caller's scope shows.
pub async fn list_visible(conn: &mut PgConnection) -> RegistryResult<Vec<AllowlistState>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM {FROM} ORDER BY a.provider_org_id, a.org_id"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Every organization's allowlist under `provider_org_id`.
pub async fn list(
    conn: &mut PgConnection,
    provider_org_id: Uuid,
) -> RegistryResult<Vec<AllowlistState>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM {FROM} WHERE a.provider_org_id = $1 ORDER BY a.org_id"
    )))
    .bind(provider_org_id)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Sets the draft for `org_id`: `allow` (checked as a device would), or
/// none to lift the pushed list. The next version is one more than the
/// signed one. Audited as `agent.tunnel_allowlist_drafted`.
pub async fn set_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    allow: Option<Vec<String>>,
) -> RegistryResult<AllowlistState> {
    let provider = crate::policy::provider_of(&mut *conn, org_id).await?;
    let allow = match allow {
        Some(entries) => {
            let entries: Vec<String> = entries
                .iter()
                .map(|e| e.trim().to_owned())
                .filter(|e| !e.is_empty())
                .collect();
            Allowlist::parse_pushed(&entries).map_err(RegistryError::Invalid)?;
            Some(entries)
        }
        None => None,
    };
    let current = get(&mut *conn, org_id).await?;
    // Which organizations each of its devices is shared with, as Huxley
    // holds it now: the device checks a step's organization against it.
    let rows: Vec<(Uuid, Vec<Uuid>)> = sqlx::query_as(
        "SELECT device_id, array_agg(org_id ORDER BY org_id) FROM agent_tunnel_shares \
          WHERE device_org_id = $1 GROUP BY device_id",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    let shares: std::collections::BTreeMap<Uuid, Vec<Uuid>> = rows.into_iter().collect();
    let draft = PushedAllowlist {
        kind: ALLOWLIST_KIND.into(),
        v: 1,
        provider_org_id: provider,
        org_id,
        version: current.as_ref().map_or(0, |c| c.version) + 1,
        issued_at: OffsetDateTime::now_utc().unix_timestamp(),
        allow,
        shares,
    };
    sqlx::query(
        "INSERT INTO agent_tunnel_allowlists (org_id, provider_org_id, draft, drafted_by, drafted_at) \
         VALUES ($1, $2, $3, $4, now()) \
         ON CONFLICT (org_id) DO UPDATE SET draft = EXCLUDED.draft, drafted_by = EXCLUDED.drafted_by, \
             drafted_at = now()",
    )
    .bind(org_id)
    .bind(provider)
    .bind(sqlx::types::Json(&draft))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.tunnel_allowlist_drafted")
            .org(org_id)
            .details(json!({
                "version": draft.version,
                "entries": draft.allow.as_ref().map(Vec::len),
                "lifted": draft.allow.is_none(),
                "sharedDevices": draft.shares.len(),
            })),
    )
    .await
    .map_err(db)?;
    get(conn, org_id).await?.ok_or(RegistryError::NotFound)
}

/// Takes a signed allowlist: signed by the provider's registered root, for
/// an organization under that provider, newer than the one held. Its
/// devices pick it up at their next heartbeat. Audited as
/// `agent.tunnel_allowlist_uploaded`.
pub async fn upload(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    signed: &Signed,
) -> RegistryResult<AllowlistState> {
    let claimed: PushedAllowlist = signed
        .unverified_payload()
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| RegistryError::Invalid("not a tunnel allowlist".into()))?;
    let provider = crate::policy::provider_of(&mut *conn, claimed.org_id).await?;
    if claimed.provider_org_id != provider {
        return Err(RegistryError::Invalid(
            "the allowlist names another provider".into(),
        ));
    }
    let root = crate::policy::get_root(&mut *conn, provider)
        .await?
        .ok_or_else(|| RegistryError::Invalid("register the provider's root first".into()))?;
    let pinned = PublicKey::from_text(&root.public_key)
        .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    let held = get(&mut *conn, claimed.org_id)
        .await?
        .filter(|s| s.signed_present)
        .map(|s| s.version);
    let list = PushedAllowlist::verify(signed, &pinned, claimed.org_id, held)
        .map_err(RegistryError::Invalid)?;
    let version = i64::try_from(list.version)
        .map_err(|_| RegistryError::Invalid("version too large".into()))?;
    sqlx::query(
        "INSERT INTO agent_tunnel_allowlists (org_id, provider_org_id, version, signed, allow, \
                uploaded_by, uploaded_at) \
         VALUES ($1, $2, $3, $4, $5, $6, now()) \
         ON CONFLICT (org_id) DO UPDATE SET version = EXCLUDED.version, signed = EXCLUDED.signed, \
             allow = EXCLUDED.allow, uploaded_by = EXCLUDED.uploaded_by, uploaded_at = now(), \
             draft = CASE WHEN (agent_tunnel_allowlists.draft->>'version')::bigint <= EXCLUDED.version \
                          THEN NULL ELSE agent_tunnel_allowlists.draft END",
    )
    .bind(list.org_id)
    .bind(provider)
    .bind(version)
    .bind(sqlx::types::Json(signed))
    .bind(&list.allow)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.tunnel_allowlist_uploaded")
            .org(list.org_id)
            .details(json!({
                "version": list.version,
                "entries": list.allow.as_ref().map(Vec::len),
                "lifted": list.allow.is_none(),
                "rootFingerprint": pinned.fingerprint().to_string(),
            })),
    )
    .await
    .map_err(db)?;
    get(conn, list.org_id).await?.ok_or(RegistryError::NotFound)
}

/// Drafts the next allowlist for `org_id` with the entries it has now (the
/// waiting draft's, else the signed list's) and the shares as they are
/// now, after a share changed.
pub async fn refresh_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
) -> RegistryResult<AllowlistState> {
    let current = get(&mut *conn, org_id).await?;
    let allow = current.and_then(|c| match c.draft {
        Some(d) => d.allow,
        None => c.allow,
    });
    set_draft(conn, ctx, org_id, allow).await
}

/// The organizations below `device_id`'s that may use its tunnels.
pub async fn shares_of(conn: &mut PgConnection, device_id: Uuid) -> RegistryResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT org_id FROM agent_tunnel_shares WHERE device_id = $1 ORDER BY org_id",
    )
    .bind(device_id)
    .fetch_all(conn)
    .await?)
}

/// Shares `device_id`'s tunnels with `orgs` (replacing the list), each
/// strictly below the device's organization, and drafts the device
/// organization's next allowlist so its devices learn it once the root
/// signs. Audited as `agent.tunnel_shares_set`.
pub async fn set_shares(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    device_id: Uuid,
    orgs: Vec<Uuid>,
) -> RegistryResult<Vec<Uuid>> {
    let mut orgs = orgs;
    orgs.sort_unstable();
    orgs.dedup();
    if orgs.len() > huxley_agent_proto::tunnels::MAX_SHARES {
        return Err(RegistryError::Invalid(format!(
            "at most {} organizations",
            huxley_agent_proto::tunnels::MAX_SHARES
        )));
    }
    let device_org: Uuid = sqlx::query_scalar(
        "SELECT org_id FROM agent_devices WHERE id = $1 AND status <> 'revoked'",
    )
    .bind(device_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
    let below: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organizations o, organizations d \
          WHERE d.id = $1 AND o.id = ANY($2) AND o.id <> d.id AND d.path @> o.path",
    )
    .bind(device_org)
    .bind(&orgs)
    .fetch_one(&mut *conn)
    .await?;
    if usize::try_from(below).ok() != Some(orgs.len()) {
        return Err(RegistryError::Invalid(
            "a device can be shared only with organizations below its own".into(),
        ));
    }
    sqlx::query("DELETE FROM agent_tunnel_shares WHERE device_id = $1")
        .bind(device_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO agent_tunnel_shares (device_id, device_org_id, org_id, created_by) \
         SELECT $1, $2, unnest($3::uuid[]), $4",
    )
    .bind(device_id)
    .bind(device_org)
    .bind(&orgs)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.tunnel_shares_set")
            .org(device_org)
            .target("agent_device", device_id)
            .details(json!({ "orgs": orgs })),
    )
    .await
    .map_err(db)?;
    refresh_draft(conn, ctx, device_org).await?;
    Ok(orgs)
}
