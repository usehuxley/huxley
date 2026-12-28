//! What a client allows the agent to do on its devices (design §6.10.8):
//! a lower ceiling (`inventory` turns code off entirely, `scripts` turns
//! off ad-hoc scripts), set by its admins in the portal. Clients can only
//! lower it. The server enforces it as soon as it's set; the next
//! root-signed policy carries it to the devices.

use std::collections::BTreeMap;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::registry::{RegistryError, RegistryResult};

/// A client's controls (the defaults when it set none).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ClientControls {
    pub org_id: Uuid,
    /// `inventory`, `scripts` or `scripts+adhoc` (no further limit).
    pub ceiling: String,
    pub adhoc_enabled: bool,
    /// Approvals the client's own approvers must add to the MSP's for
    /// scripts on its devices (0: none).
    pub co_approvals: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
}

pub async fn get(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<ClientControls> {
    let found: Option<ClientControls> = sqlx::query_as(
        "SELECT org_id, ceiling, adhoc_enabled, co_approvals, updated_at FROM agent_client_controls WHERE org_id = $1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(found.unwrap_or(ClientControls {
        org_id,
        ceiling: "scripts+adhoc".into(),
        adhoc_enabled: true,
        co_approvals: 0,
        updated_at: None,
    }))
}

/// Sets a client's controls (its portal admin, `by`).
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    ceiling: &str,
    adhoc_enabled: bool,
    co_approvals: i32,
    by: Option<Uuid>,
) -> RegistryResult<ClientControls> {
    if !(0..=5).contains(&co_approvals) {
        return Err(RegistryError::Invalid(
            "require 0 to 5 approvals from your own approvers".into(),
        ));
    }
    if !matches!(ceiling, "inventory" | "scripts" | "scripts+adhoc") {
        return Err(RegistryError::Invalid(
            "the ceiling is inventory, scripts or scripts+adhoc".into(),
        ));
    }
    let before = get(&mut *conn, org_id).await?;
    sqlx::query(
        "INSERT INTO agent_client_controls (org_id, ceiling, adhoc_enabled, co_approvals, updated_by, updated_at) \
         VALUES ($1, $2, $3, $4, $5, now()) \
         ON CONFLICT (org_id) DO UPDATE SET ceiling = EXCLUDED.ceiling, \
             adhoc_enabled = EXCLUDED.adhoc_enabled, co_approvals = EXCLUDED.co_approvals, \
             updated_by = EXCLUDED.updated_by, updated_at = now()",
    )
    .bind(org_id)
    .bind(ceiling)
    .bind(adhoc_enabled)
    .bind(co_approvals)
    .bind(by)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.client_controls_changed")
            .org(org_id)
            .details(json!({
                "ceiling": { "from": before.ceiling, "to": ceiling },
                "adhocEnabled": { "from": before.adhoc_enabled, "to": adhoc_enabled },
                "coApprovals": { "from": before.co_approvals, "to": co_approvals },
            })),
    )
    .await
    .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    get(conn, org_id).await
}

/// The provider's clients' limits, as the next policy lists them.
#[derive(Debug, Default)]
pub struct PolicyControls {
    pub ceilings: BTreeMap<Uuid, String>,
    pub adhoc: BTreeMap<Uuid, bool>,
    /// Clients that switched network discovery off (ADR-158).
    pub discovery: BTreeMap<Uuid, bool>,
    pub client_quorum: BTreeMap<Uuid, u32>,
}

pub async fn for_policy(conn: &mut PgConnection, provider: Uuid) -> RegistryResult<PolicyControls> {
    let rows: Vec<(Uuid, String, bool, i32, bool)> = sqlx::query_as(
        "SELECT c.org_id, c.ceiling, c.adhoc_enabled, c.co_approvals, c.discovery_allowed \
           FROM agent_client_controls c \
           JOIN organizations o ON o.id = c.org_id \
           JOIN organizations p ON p.id = $1 AND o.path <@ p.path \
          WHERE c.ceiling <> 'scripts+adhoc' OR NOT c.adhoc_enabled OR c.co_approvals > 0 \
             OR NOT c.discovery_allowed",
    )
    .bind(provider)
    .fetch_all(conn)
    .await?;
    let mut out = PolicyControls::default();
    for (org, ceiling, adhoc_enabled, co, discovery_allowed) in rows {
        if !discovery_allowed {
            out.discovery.insert(org, false);
        }
        if ceiling != "scripts+adhoc" {
            out.ceilings.insert(org, ceiling);
        }
        if !adhoc_enabled {
            out.adhoc.insert(org, false);
        }
        if co > 0 {
            out.client_quorum
                .insert(org, u32::try_from(co).unwrap_or(0));
        }
    }
    Ok(out)
}
