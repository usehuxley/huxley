//! What Huxley shows and switches about a device's tunnels (ADR-151), as
//! the app (not the gateway): the state the device last reported, and the
//! Tunnels switch. Huxley can switch tunnels off and back on; only the
//! device's local config turns them on in the first place.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::registry::{RegistryError, RegistryResult};

/// A device's tunnels, as it last reported them.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TunnelsView {
    pub device_id: Uuid,
    pub org_id: Uuid,
    pub hostname: String,
    /// Switched off in Huxley when false.
    pub enabled: bool,
    /// Whether the device's allowlists allow any target at all.
    pub allows_any: bool,
    /// Entries in its local allowlist, and in the pushed one it holds
    /// (never the entries themselves: they're the client's network).
    pub local_entries: i32,
    pub pushed_entries: i32,
    /// The pushed allowlist's version it holds (0: none).
    pub pushed_version: i64,
    pub max_tunnels: i32,
    pub open_tunnels: i32,
    /// Since its network process started.
    pub opened: i64,
    pub refused: i64,
    /// Tunnels open with one side closed, waiting for the other.
    pub half_closed_tunnels: i32,
    /// Whether it holds a control stream on a gateway now.
    pub connected: bool,
    /// Organizations below its own that may use it (`agent_tunnel_shares`).
    pub shared_with: Vec<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub changed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub first_seen_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen_at: OffsetDateTime,
}

const SELECT: &str = "SELECT t.device_id, t.org_id, d.hostname, t.enabled, t.allows_any, \
            t.local_entries, t.pushed_entries, t.pushed_version, t.max_tunnels, t.open_tunnels, \
            t.opened, t.refused, t.half_closed_tunnels, \
            EXISTS (SELECT 1 FROM agent_tunnel_presence p WHERE p.device_id = t.device_id \
                     AND p.seen_at > now() - interval '90 seconds') AS connected, \
            ARRAY(SELECT s.org_id FROM agent_tunnel_shares s WHERE s.device_id = t.device_id \
                   ORDER BY s.org_id) AS shared_with, \
            t.changed_at, t.first_seen_at, t.last_seen_at \
       FROM agent_tunnels t JOIN agent_devices d ON d.id = t.device_id";

/// A device's tunnels; `None` when its config has no `[tunnels]`.
///
/// # Errors
/// Database errors.
pub async fn get(conn: &mut PgConnection, device_id: Uuid) -> RegistryResult<Option<TunnelsView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE t.device_id = $1"
    )))
    .bind(device_id)
    .fetch_optional(conn)
    .await?)
}

/// Every device with tunnels the caller can see, by host name.
///
/// # Errors
/// Database errors.
pub async fn list(conn: &mut PgConnection) -> RegistryResult<Vec<TunnelsView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY d.hostname, t.device_id"
    )))
    .fetch_all(conn)
    .await?)
}

/// Switches a device's tunnels off or back on, audited. The gateway
/// refuses opens at once; the device stops at its next heartbeat.
///
/// # Errors
/// `NotFound` when the device has no `[tunnels]`.
pub async fn set_enabled(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    device_id: Uuid,
    enabled: bool,
) -> RegistryResult<TunnelsView> {
    let current = get(&mut *conn, device_id)
        .await?
        .ok_or(RegistryError::NotFound)?;
    if current.enabled == enabled {
        return Ok(current);
    }
    sqlx::query(
        "UPDATE agent_tunnels SET enabled = $2, changed_by = $3, changed_at = now() \
          WHERE device_id = $1",
    )
    .bind(device_id)
    .bind(enabled)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if enabled {
            "agent.tunnels_enabled"
        } else {
            "agent.tunnels_disabled"
        })
        .org(current.org_id)
        .target("agent_device", device_id)
        .details(json!({ "hostname": current.hostname })),
    )
    .await
    .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    get(conn, device_id).await?.ok_or(RegistryError::NotFound)
}
