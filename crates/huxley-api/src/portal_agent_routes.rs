//! The Huxley agent in the client portal (design §6.10.8): client admins
//! see which of their company's devices have the agent, each one's
//! capability ceiling, version and last check-in, and the CA fingerprints
//! their installs pin, to check out of band. Lowering ceilings, run history
//! and co-approval arrive with signed scripts. 404 while agents are off.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use huxley_agent_gateway::registry::{self, DeviceStatus};
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::Perm;
use serde::Serialize;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::portal_routes::PortalAuthed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new().route("/agents", get(agents))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// One of the company's devices with the agent.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgentDevice {
    pub id: Uuid,
    pub hostname: String,
    pub os: String,
    pub os_version: Option<String>,
    pub status: DeviceStatus,
    /// What the agent may do there: `inventory` (no code can run),
    /// `scripts` or `scripts+adhoc`, as the device reports it.
    pub ceiling: Option<String>,
    pub agent_version: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
    /// The device's entry under Devices, if it has one.
    pub asset_id: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgents {
    pub devices: Vec<PortalAgentDevice>,
    /// SHA-384 of each CA certificate the agent pins for the gateway, as
    /// `huxley-agent status` prints them on a device.
    pub ca_fingerprints: Vec<String>,
}

/// Your company's devices with the Huxley agent (client admins).
#[utoipa::path(get, path = "/api/portal/v1/agents", operation_id = "portal_agents", tag = "portal",
    responses((status = 200, body = PortalAgents), (status = 403, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn agents(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalAgents>> {
    if state.agents.is_none() {
        return Err(ApiError::not_found());
    }
    if !authed.principal.can(Perm::Agents) {
        return Err(ApiError::forbidden());
    }
    let org = authed.principal.org_id;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let devices = registry::list_devices(&mut tx)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(db_err)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let bundle = registry::ca_bundle(&mut tx)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(db_err)?;
    let ca_fingerprints = huxley_agent_proto::tls::certs(&bundle)
        .unwrap_or_default()
        .iter()
        .map(|c| {
            huxley_agent_crypto::sha384(&[c.as_ref()]).iter().fold(
                String::from("sha384:"),
                |mut out, b| {
                    use std::fmt::Write as _;
                    let _ = write!(out, "{b:02x}");
                    out
                },
            )
        })
        .collect();
    Ok(Json(PortalAgents {
        devices: devices
            .into_iter()
            // Only this company's own devices, not its sub-organizations'.
            .filter(|d| d.org_id == org)
            .map(|d| PortalAgentDevice {
                id: d.id,
                hostname: d.hostname,
                os: d.os,
                os_version: d.os_version,
                status: d.status,
                ceiling: d.ceiling,
                agent_version: d.agent_version,
                last_seen_at: d.last_seen_at,
                asset_id: d.asset_id,
            })
            .collect(),
        ca_fingerprints,
    }))
}
