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
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
}

pub async fn get(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<ClientControls> {
    let found: Option<ClientControls> = sqlx::query_as(
        "SELECT org_id, ceiling, adhoc_enabled, updated_at FROM agent_client_controls WHERE org_id = $1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(found.unwrap_or(ClientControls {
        org_id,
        ceiling: "scripts+adhoc".into(),
        adhoc_enabled: true,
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
    by: Option<Uuid>,
) -> RegistryResult<ClientControls> {
    if !matches!(ceiling, "inventory" | "scripts" | "scripts+adhoc") {
        return Err(RegistryError::Invalid(
            "the ceiling is inventory, scripts or scripts+adhoc".into(),
        ));
    }
    let before = get(&mut *conn, org_id).await?;
    sqlx::query(
        "INSERT INTO agent_client_controls (org_id, ceiling, adhoc_enabled, updated_by, updated_at) \
         VALUES ($1, $2, $3, $4, now()) \
         ON CONFLICT (org_id) DO UPDATE SET ceiling = EXCLUDED.ceiling, \
             adhoc_enabled = EXCLUDED.adhoc_enabled, updated_by = EXCLUDED.updated_by, updated_at = now()",
    )
    .bind(org_id)
    .bind(ceiling)
    .bind(adhoc_enabled)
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
            })),
    )
    .await
    .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    get(conn, org_id).await
}

/// Lowered ceilings and ad-hoc switches of the provider's clients, as the
/// next policy lists them.
pub async fn for_policy(
    conn: &mut PgConnection,
    provider: Uuid,
) -> RegistryResult<(BTreeMap<Uuid, String>, BTreeMap<Uuid, bool>)> {
    let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT c.org_id, c.ceiling, c.adhoc_enabled FROM agent_client_controls c \
           JOIN organizations o ON o.id = c.org_id \
           JOIN organizations p ON p.id = $1 AND o.path <@ p.path \
          WHERE c.ceiling <> 'scripts+adhoc' OR NOT c.adhoc_enabled",
    )
    .bind(provider)
    .fetch_all(conn)
    .await?;
    let mut ceilings = BTreeMap::new();
    let mut adhoc = BTreeMap::new();
    for (org, ceiling, adhoc_enabled) in rows {
        if ceiling != "scripts+adhoc" {
            ceilings.insert(org, ceiling);
        }
        if !adhoc_enabled {
            adhoc.insert(org, false);
        }
    }
    Ok((ceilings, adhoc))
}
