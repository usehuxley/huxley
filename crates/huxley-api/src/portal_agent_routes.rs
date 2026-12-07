//! The Huxley agent in the client portal (design §6.10.8): client admins
//! see which of their company's devices have the agent, each one's
//! capability ceiling, version and last check-in, and the CA fingerprints
//! their installs pin, to check out of band; the org root's custody and
//! fingerprint; every run on their devices (and a CSV export for audits);
//! and they can lower what the agent may do on their devices. Co-approval
//! comes later. 404 while agents are off.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use huxley_agent_gateway::registry::{self, DeviceStatus};
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::Perm;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::portal_routes::PortalAuthed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/agents", get(agents))
        .route("/agents/controls", axum::routing::put(set_controls))
        .route("/agents/runs", get(runs))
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
    /// The MSP's org root: how its private key is kept (`offline` hardware
    /// keys or `kms`) and its fingerprint, the only key whose policy your
    /// devices accept.
    pub root: Option<PortalAgentRoot>,
    /// What you allow the agent to do on your devices.
    pub controls: huxley_agent_gateway::controls::ClientControls,
    /// Whether you may change `controls`.
    pub can_manage: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgentRoot {
    pub custody: String,
    pub fingerprint: String,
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
    let root = match huxley_agent_gateway::policy::provider_of(&mut tx, org).await {
        Ok(provider) => huxley_agent_gateway::policy::get_root(&mut tx, provider)
            .await
            .map_err(|e| ApiError::internal(&e))?
            .map(|r| PortalAgentRoot {
                custody: r.custody,
                fingerprint: r.fingerprint,
            }),
        Err(_) => None,
    };
    let controls = huxley_agent_gateway::controls::get(&mut tx, org)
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
        root,
        controls,
        can_manage: authed.principal.can(Perm::AgentsManage),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAgentControls {
    /// `inventory` (no code can run), `scripts` (no ad-hoc scripts) or
    /// `scripts+adhoc` (no further limit than what's installed).
    pub ceiling: String,
    pub adhoc_enabled: bool,
}

/// Lowers (or restores) what the agent may do on your company's devices.
/// Huxley stops sending scripts at once; your devices enforce it
/// themselves once the MSP signs its next policy.
#[utoipa::path(put, path = "/api/portal/v1/agents/controls", operation_id = "portal_set_agent_controls", tag = "portal",
    request_body = SetAgentControls,
    responses((status = 200, body = huxley_agent_gateway::controls::ClientControls),
              (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_controls(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Json(body): Json<SetAgentControls>,
) -> ApiResult<Json<huxley_agent_gateway::controls::ClientControls>> {
    if state.agents.is_none() {
        return Err(ApiError::not_found());
    }
    if !authed.principal.can(Perm::AgentsManage) {
        return Err(ApiError::forbidden());
    }
    let org = authed.principal.org_id;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let controls = huxley_agent_gateway::controls::set(
        &mut tx,
        &authed.ctx,
        org,
        &body.ceiling,
        body.adhoc_enabled,
        Some(authed.principal.account_id),
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(controls))
}

/// A run on one of your devices.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgentRun {
    pub id: Uuid,
    pub device_id: Uuid,
    pub hostname: String,
    pub script_name: String,
    pub version: i32,
    /// Who approved this script version.
    pub approvers: Vec<String>,
    pub status: String,
    pub exit_code: Option<i32>,
    pub reason: Option<String>,
    /// The first lines of what it printed.
    pub output_summary: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub struct RunsQuery {
    /// `csv` for an export.
    pub format: Option<String>,
}

fn summary(stdout: Option<&str>) -> String {
    let text: String = stdout
        .unwrap_or_default()
        .lines()
        .take(5)
        .collect::<Vec<_>>()
        .join("\n");
    text.chars().take(500).collect()
}

fn csv_cell(text: &str) -> String {
    // Quoted, and a leading = + - @ neutralised (spreadsheet formulas).
    let text = if text.starts_with(['=', '+', '-', '@']) {
        format!("'{text}")
    } else {
        text.to_owned()
    };
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Every run of a script on your company's devices, newest first (at most
/// 500); `?format=csv` exports them for audits.
#[utoipa::path(get, path = "/api/portal/v1/agents/runs", operation_id = "portal_agent_runs", tag = "portal",
    params(RunsQuery),
    responses((status = 200, body = Vec<PortalAgentRun>),
              (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn runs(
    State(state): State<AppState>,
    authed: PortalAuthed,
    axum::extract::Query(q): axum::extract::Query<RunsQuery>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse as _;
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
    let tasks = huxley_agent_gateway::dispatch::list_tasks(&mut tx, None, None, 500)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(db_err)?;
    // Approvers live with the provider; read their names in system scope.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut runs = Vec::new();
    for t in tasks.into_iter().filter(|t| t.org_id == org) {
        let approvers: Vec<String> = sqlx::query_scalar(
            "SELECT p.name FROM agent_script_approvals a JOIN agent_approvers p ON p.id = a.approver_id \
              WHERE a.script_id = $1 AND a.version = $2 ORDER BY a.created_at",
        )
        .bind(t.script_id)
        .bind(t.version)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        runs.push(PortalAgentRun {
            output_summary: summary(t.stdout.as_deref()),
            id: t.id,
            device_id: t.device_id,
            hostname: t.hostname,
            script_name: t.script_name,
            version: t.version,
            approvers,
            status: t.status,
            exit_code: t.exit_code,
            reason: t.reason,
            created_at: t.created_at,
            finished_at: t.finished_at,
        });
    }
    tx.commit().await.map_err(db_err)?;
    if q.format.as_deref() == Some("csv") {
        let mut out = String::from(
            "run,device,script,version,approvers,status,exit_code,reason,created_at,finished_at\n",
        );
        for r in &runs {
            let row = [
                r.id.to_string(),
                r.hostname.clone(),
                r.script_name.clone(),
                r.version.to_string(),
                r.approvers.join("; "),
                r.status.clone(),
                r.exit_code.map(|c| c.to_string()).unwrap_or_default(),
                r.reason.clone().unwrap_or_default(),
                r.created_at.to_string(),
                r.finished_at.map(|f| f.to_string()).unwrap_or_default(),
            ];
            out.push_str(
                &row.iter()
                    .map(|c| csv_cell(c))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            out.push('\n');
        }
        return Ok((
            [
                (axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    axum::http::header::CONTENT_DISPOSITION,
                    "attachment; filename=\"agent-runs.csv\"",
                ),
            ],
            out,
        )
            .into_response());
    }
    Ok(Json(runs).into_response())
}
