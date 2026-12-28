//! The org root's public key and its signed policies (§6.10.3.2,
//! §6.10.3.5), server side. The root's private key is never here:
//!
//! 1. an admin of the provider organization registers the root's public
//!    key once (`huxley-root init` prints it);
//! 2. Huxley builds a **draft** policy from what it knows (dispatch keys,
//!    live approvers from [`crate::approvals`], rules), which the admin signs offline with `huxley-root`;
//! 3. the signed policy is uploaded, verified against the registered root
//!    and the current version, and handed to devices by the gateway.
//!
//! A root rotation is a policy naming the next root, signed by both; once
//! it's accepted, the next root is the registered one.

use huxley_agent_crypto::{PublicKey, Signed};
use huxley_agent_proto::policy::{ApprovalRules, Policy, Quorum};
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::registry::{RegistryError, RegistryResult};

#[allow(clippy::needless_pass_by_value)] // used as map_err(db)
fn db(e: huxley_db::DbError) -> RegistryError {
    RegistryError::Invalid(e.to_string())
}

/// A provider organization's registered root.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RootView {
    pub org_id: Uuid,
    /// `<suite>:<base64url>`: what agents pin (`root_key` in their config).
    pub public_key: String,
    /// `hxaf_…`, to compare out of band.
    pub fingerprint: String,
    /// `offline` or `kms`.
    pub custody: String,
    #[serde(with = "time::serde::rfc3339")]
    pub registered_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub rotated_at: Option<OffsetDateTime>,
}

const ROOT_VIEW: &str = "org_id, public_key, fingerprint, custody, registered_at, rotated_at";

/// The provider organization above (or at) `org_id`: whose root and policy
/// its devices follow. Run in system scope.
pub async fn provider_of(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<Uuid> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT a.id FROM organizations o \
           JOIN organizations a ON a.path @> o.path AND a.kind = 'provider' \
          WHERE o.id = $1 ORDER BY nlevel(a.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    found.ok_or_else(|| RegistryError::Invalid("the organization has no provider above it".into()))
}

pub async fn get_root(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<Option<RootView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ROOT_VIEW} FROM agent_roots WHERE org_id = $1"
    )))
    .bind(org_id)
    .fetch_optional(conn)
    .await?)
}

/// Registers a provider organization's root, once. Changing it afterwards
/// takes a rotation: a policy signed by the old root and the new one.
pub async fn register_root(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    public_key: &str,
    custody: &str,
) -> RegistryResult<RootView> {
    let key = PublicKey::from_text(public_key)
        .map_err(|e| RegistryError::Invalid(format!("root public key: {e}")))?;
    if !matches!(
        key.suite(),
        huxley_agent_crypto::SignatureSuite::Ed25519SlhDsaSha2_256s
            | huxley_agent_crypto::SignatureSuite::P384SlhDsaSha2_256s
    ) {
        return Err(RegistryError::Invalid(
            "a root key is ed25519+slh-dsa-sha2-256s or p384+slh-dsa-sha2-256s".into(),
        ));
    }
    if !matches!(custody, "offline" | "kms") {
        return Err(RegistryError::Invalid("custody is offline or kms".into()));
    }
    if get_root(&mut *conn, org_id).await?.is_some() {
        return Err(RegistryError::Invalid(
            "this organization already has a root; change it with a rotation".into(),
        ));
    }
    let view: RootView = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO agent_roots (org_id, public_key, fingerprint, custody, registered_by) \
         VALUES ($1, $2, $3, $4, $5) RETURNING {ROOT_VIEW}"
    )))
    .bind(org_id)
    .bind(key.to_text())
    .bind(key.fingerprint().to_string())
    .bind(custody)
    .bind(ctx.actor.id())
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.root_registered")
            .org(org_id)
            .details(json!({ "fingerprint": view.fingerprint, "custody": custody })),
    )
    .await
    .map_err(db)?;
    Ok(view)
}

/// The newest policy uploaded for an organization.
pub async fn latest_policy(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> RegistryResult<Option<(u64, Signed)>> {
    let row: Option<(i64, sqlx::types::Json<Signed>)> = sqlx::query_as(
        "SELECT version, signed FROM agent_policies WHERE org_id = $1 ORDER BY version DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|(v, s)| (u64::try_from(v).unwrap_or(0), s.0)))
}

/// What the next policy should say, for the admin to review and sign
/// offline. Dispatch keys and approvers join it as they're added.
pub async fn draft(
    conn: &mut PgConnection,
    org_id: Uuid,
    rp_id: &str,
    origins: Vec<String>,
    client_rp: Option<huxley_agent_proto::policy::RelyingParty>,
) -> RegistryResult<Policy> {
    let root = get_root(&mut *conn, org_id)
        .await?
        .ok_or_else(|| RegistryError::Invalid("register the organization's root first".into()))?;
    let root = PublicKey::from_text(&root.public_key)
        .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    let current = latest_policy(&mut *conn, org_id).await?;
    let approvers = crate::approvals::policy_approvers(&mut *conn, org_id).await?;
    let dispatch_keys = crate::dispatch::policy_keys(&mut *conn, org_id).await?;
    let controls = crate::controls::for_policy(&mut *conn, org_id).await?;
    let rules = crate::adhoc::rules(&mut *conn, org_id).await?;
    // Revoked secret bindings' approvals stop counting on devices too.
    let revoked_bindings = crate::bindings::revoked_approval_ids(&mut *conn, org_id).await?;
    // Keep the current policy's rules; the version moves on and the
    // approvers are the live ones.
    if let Some((version, signed)) = current {
        let bytes = signed
            .unverified_payload()
            .map_err(|e| RegistryError::Invalid(e.to_string()))?;
        if let Ok(mut policy) = serde_json::from_slice::<Policy>(&bytes) {
            policy.version = version + 1;
            policy.root = root;
            policy.next_root = None;
            policy.issued_at = OffsetDateTime::now_utc().unix_timestamp();
            policy.approvers = approvers;
            policy.dispatch_keys = dispatch_keys;
            policy.ceilings.per_client = controls.ceilings;
            policy.adhoc.per_client = controls.adhoc;
            policy.adhoc.enabled = rules.adhoc_enabled;
            policy.discovery.per_client = controls.discovery;
            policy.discovery.enabled = rules.discovery_enabled;
            policy
                .approvals
                .cli_only_scripts
                .clone_from(&rules.cli_only_scripts);
            policy.approvals.cli_only_adhoc = rules.cli_only_adhoc;
            policy.approvals.client_quorum = controls.client_quorum;
            policy.approvals.client_rp = client_rp;
            for id in revoked_bindings {
                if !policy.revoked_approvals.contains(&id) {
                    policy.revoked_approvals.push(id);
                }
            }
            return Ok(policy);
        }
    }
    Ok(Policy {
        version: 1,
        org_id,
        root,
        next_root: None,
        issued_at: OffsetDateTime::now_utc().unix_timestamp(),
        suites: huxley_agent_proto::policy::Suites::default(),
        dispatch_keys,
        approvers,
        approvals: ApprovalRules {
            require_post_quantum: true,
            origins,
            rp_id: rp_id.to_owned(),
            quorum: Quorum::default(),
            cli_only_scripts: rules.cli_only_scripts.clone(),
            cli_only_adhoc: rules.cli_only_adhoc,
            client_quorum: controls.client_quorum,
            client_rp,
        },
        revoked_approvals: revoked_bindings,
        ceilings: huxley_agent_proto::policy::Ceilings {
            per_client: controls.ceilings,
            ..huxley_agent_proto::policy::Ceilings::default()
        },
        adhoc: huxley_agent_proto::policy::AdHoc {
            enabled: rules.adhoc_enabled,
            per_client: controls.adhoc,
        },
        discovery: huxley_agent_proto::policy::Discovery {
            enabled: rules.discovery_enabled,
            per_client: controls.discovery,
        },
    })
}

/// Stores a policy the root signed, after checking it exactly as agents
/// will: signed by the registered root (and the next one, for a rotation),
/// newer than the current one, for this organization.
pub async fn upload_policy(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    signed: &Signed,
) -> RegistryResult<u64> {
    let root = get_root(&mut *conn, org_id)
        .await?
        .ok_or_else(|| RegistryError::Invalid("register the organization's root first".into()))?;
    let pinned = PublicKey::from_text(&root.public_key)
        .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    let current = latest_policy(&mut *conn, org_id).await?.map(|(v, _)| v);
    let (policy, next_pin) = Policy::verify(signed, &pinned, current)
        .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    if policy.org_id != org_id {
        return Err(RegistryError::Invalid(
            "the policy is for another organization".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO agent_policies (org_id, version, signed, uploaded_by) VALUES ($1, $2, $3, $4)",
    )
    .bind(org_id)
    .bind(
        i64::try_from(policy.version)
            .map_err(|_| RegistryError::Invalid("version too large".into()))?,
    )
    .bind(sqlx::types::Json(signed))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let rotated = next_pin != pinned;
    if rotated {
        sqlx::query(
            "UPDATE agent_roots SET public_key = $2, fingerprint = $3, rotated_at = now() WHERE org_id = $1",
        )
        .bind(org_id)
        .bind(next_pin.to_text())
        .bind(next_pin.fingerprint().to_string())
        .execute(&mut *conn)
        .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if rotated {
            "agent.root_rotated"
        } else {
            "agent.policy_uploaded"
        })
        .org(org_id)
        .details(json!({
            "version": policy.version,
            "dispatchKeys": policy.dispatch_keys.len(),
            "approvers": policy.approvers.len(),
            "requirePostQuantum": policy.approvals.require_post_quantum,
            "rootFingerprint": next_pin.fingerprint().to_string(),
        })),
    )
    .await
    .map_err(db)?;
    Ok(policy.version)
}
