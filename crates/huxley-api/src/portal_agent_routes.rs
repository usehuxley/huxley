//! The Huxley Agent in the client portal (design §6.10.8): client admins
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
        .route("/agents/discovery", get(discovery).put(set_discovery))
        .route("/agents/runs", get(runs))
        .route("/agents/approvals", get(approvals))
        .route(
            "/agents/approvers/enrol",
            axum::routing::post(begin_enrolment),
        )
        .route(
            "/agents/approvers/enrol/finish",
            axum::routing::post(finish_enrolment),
        )
        .route(
            "/agents/approvals/scripts/{script_id}/versions/{version}",
            axum::routing::post(approve_script),
        )
        .route(
            "/agents/approvals/adhoc/{id}",
            axum::routing::post(approve_adhoc),
        )
        .route("/agents/bindings", get(list_bindings).post(create_binding))
        .route(
            "/agents/bindings/{id}/approve",
            axum::routing::post(approve_binding),
        )
        .route(
            "/agents/bindings/{id}/revoke",
            axum::routing::post(revoke_binding),
        )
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
    /// Your company's own relays (ADR-138, sc-250): devices of yours that
    /// pass other devices' connections on to Huxley.
    pub relays: Vec<PortalAgentRelay>,
    /// The relays your provider has your devices try, after the ones in
    /// each device's own config (sc-249). Empty: none.
    pub relay_list: Vec<String>,
    /// Relay lists for some of your sites (sc-288): devices at that site
    /// (through their asset) get the site's list instead of `relay_list`.
    pub site_relay_lists: Vec<PortalSiteRelayList>,
}

/// A site's relay list, read-only.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalSiteRelayList {
    pub site_id: Uuid,
    pub site_name: String,
    pub relays: Vec<String>,
}

/// One of the company's relays, read-only.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgentRelay {
    /// The relay's own device.
    pub device_id: Uuid,
    pub hostname: String,
    /// The relay device's status: it forwards only while it's active.
    pub device_status: DeviceStatus,
    /// Switched off by your provider when false.
    pub enabled: bool,
    /// False when the relay device can't open its port (sc-251).
    pub listening: bool,
    pub listen: String,
    /// Devices whose last check-in, in the last 10 minutes, came through it.
    pub agents: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen_at: OffsetDateTime,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgentRoot {
    pub custody: String,
    pub fingerprint: String,
}

/// Your company's devices with the Huxley Agent (client admins).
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
    // Relays in this company only (not its sub-organizations), as for devices.
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let relays = registry::list_relays(&mut tx)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .into_iter()
        .filter(|r| r.org_id == org)
        .map(|r| PortalAgentRelay {
            device_id: r.device_id,
            hostname: r.hostname,
            device_status: r.device_status,
            enabled: r.enabled,
            listening: r.listening,
            listen: r.listen,
            agents: r.agents,
            last_seen_at: r.last_seen_at,
        })
        .collect();
    let (relay_list, site_relay_lists) = relay_lists(&mut tx, org).await?;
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
        relays,
        relay_list,
        site_relay_lists,
    }))
}

/// The relay lists the company's devices get: its own, and its sites'.
async fn relay_lists(
    conn: &mut sqlx::PgConnection,
    org: Uuid,
) -> ApiResult<(Vec<String>, Vec<PortalSiteRelayList>)> {
    let list = registry::relay_list(&mut *conn, org)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .unwrap_or_default();
    let sites = registry::list_site_relay_lists(&mut *conn)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .into_iter()
        .filter(|l| l.org_id == org)
        .map(|l| PortalSiteRelayList {
            site_id: l.site_id,
            site_name: l.site_name,
            relays: l.relays,
        })
        .collect();
    Ok((list, sites))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAgentControls {
    /// `inventory` (no code can run), `scripts` (no ad-hoc scripts) or
    /// `scripts+adhoc` (no further limit than what's installed).
    pub ceiling: String,
    pub adhoc_enabled: bool,
    /// Approvals your own approvers must add to your provider's, for
    /// scripts on your devices (0 to 5; default 0).
    #[serde(default)]
    pub co_approvals: Option<i32>,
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
        body.co_approvals.unwrap_or(0),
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
    /// The script's name, or the ad-hoc run's title.
    pub script_name: String,
    /// The script version (none for an ad-hoc run).
    pub version: Option<i32>,
    /// An ad-hoc script, approved for this run only.
    pub adhoc: bool,
    /// Who approved this script version, or this ad-hoc run.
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
              WHERE a.script_id = $1 AND a.version = $2 \
             UNION ALL \
             SELECT p.name FROM agent_adhoc_approvals a JOIN agent_approvers p ON p.id = a.approver_id \
              WHERE a.run_id = $3",
        )
        .bind(t.script_id)
        .bind(t.version)
        .bind(t.adhoc_run_id)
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
            adhoc: t.adhoc_run_id.is_some(),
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
                r.version
                    .map_or_else(|| "ad-hoc".to_owned(), |v| v.to_string()),
                r.approvers.join("; "),
                r.status.clone(),
                r.exit_code.map_or_default(|c| c.to_string()),
                r.reason.clone().unwrap_or_default(),
                r.created_at.to_string(),
                r.finished_at.map_or_default(|f| f.to_string()),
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

// Co-approval (design §6.10.8): a client's own approvers, portal contacts
// with a passkey and an ML-DSA-87 key, approve scripts that may run on the
// company's devices, as well as the MSP's approvers. Their approvals are
// made in the portal, at its relying party, and agents check them against
// the policy's `client_rp`.

use huxley_agent_crypto::approval::{self as approval_crypto, Approval, Check};
use huxley_agent_crypto::wrap::{self, Purpose, Wrapped};
use huxley_agent_gateway::approvals::{self, Who};

fn b64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The portal's relying party and origin (its passkeys are bound to
/// `portal_public_url`).
fn portal_rp(state: &AppState) -> ApiResult<(String, String)> {
    let url = state.config.portal_public_url.as_deref().ok_or_else(|| {
        ApiError::unavailable(
            "Approving needs the portal's public URL (http.api.portal_public_url).",
        )
    })?;
    let origin = url.trim_end_matches('/').to_owned();
    Ok((crate::agent_routes::url_host(&origin), origin))
}

/// The approver identity of the visitor, and their company's provider.
async fn approver_of(state: &AppState, authed: &PortalAuthed) -> ApiResult<(Who, Uuid)> {
    if state.agents.is_none() {
        return Err(ApiError::not_found());
    }
    if !authed.principal.can(Perm::AgentsApprove) {
        return Err(ApiError::forbidden());
    }
    let client = authed.principal.org_id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let provider = huxley_agent_gateway::policy::provider_of(&mut tx, client)
        .await
        .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((
        Who::Portal {
            account: authed.principal.account_id,
            client,
        },
        provider,
    ))
}

/// A script version the company's approvers may approve.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalScriptApproval {
    pub script_id: Uuid,
    pub version: i32,
    pub name: String,
    pub language: String,
    /// base64url SHA-384 of the source.
    pub source_sha384: String,
    /// base64url of the statement's exact bytes.
    pub statement_bytes: String,
    /// base64url digest: the passkey's challenge.
    pub digest: String,
    /// The MSP's approvals so far.
    pub msp_approvals: i64,
    /// Your company's approvals so far.
    pub client_approvals: i64,
    pub approved_by_me: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgentApprovals {
    /// Approvals your company's approvers must add (your controls).
    pub required: i32,
    pub rp_id: String,
    pub prf_salt: String,
    /// Your approver key, to approve with.
    pub me: Option<approvals::MyApprover>,
    pub scripts: Vec<PortalScriptApproval>,
    /// Ad-hoc runs on your devices waiting for approval: each is approved
    /// for that one run.
    pub adhoc: Vec<PortalAdHocApproval>,
}

/// An ad-hoc run on your company's devices, waiting for approval.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAdHocApproval {
    pub id: Uuid,
    pub title: String,
    pub language: String,
    /// Exactly what would run.
    pub source: String,
    #[schema(value_type = Object)]
    pub parameters: serde_json::Value,
    /// The devices it would run on.
    pub hostnames: Vec<String>,
    /// base64url of the statement's exact bytes.
    pub statement_bytes: String,
    /// base64url digest: the passkey's challenge.
    pub digest: String,
    pub msp_approvals: i64,
    pub client_approvals: i64,
    pub approved_by_me: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

/// Script versions the MSP approved that may run on your devices, and
/// what your company's approvers have approved.
#[utoipa::path(get, path = "/api/portal/v1/agents/approvals", operation_id = "portal_agent_approvals", tag = "portal",
    responses((status = 200, body = PortalAgentApprovals),
              (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn approvals(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalAgentApprovals>> {
    let (who, provider) = approver_of(&state, &authed).await?;
    let (rp_id, _) = portal_rp(&state)?;
    let client = authed.principal.org_id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let required = huxley_agent_gateway::controls::get(&mut tx, client)
        .await
        .map_err(crate::agent_routes::map_err)?
        .co_approvals;
    let me = approvals::my_approver(&mut tx, provider, who)
        .await
        .map_err(crate::agent_routes::map_err)?;
    // The newest MSP-approved version of each script that may run here.
    let versions: Vec<(Uuid, i32)> = sqlx::query_as(
        "SELECT DISTINCT ON (s.id) s.id, a.version FROM agent_script_approvals a \
           JOIN agent_approvers p ON p.id = a.approver_id \
           JOIN scripts s ON s.id = a.script_id \
          WHERE p.org_id = $1 AND p.client_org_id IS NULL AND p.revoked_at IS NULL \
            AND (s.org_id = $1 OR s.org_id = $2) \
          ORDER BY s.id, a.version DESC LIMIT 200",
    )
    .bind(provider)
    .bind(client)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut scripts = Vec::new();
    for (script_id, version) in versions {
        let target = approvals::script_version(&mut tx, script_id, version)
            .await
            .map_err(crate::agent_routes::map_err)?;
        let given = approvals::script_approvals(&mut tx, script_id, version)
            .await
            .map_err(crate::agent_routes::map_err)?;
        let live = given.iter().filter(|a| !a.revoked);
        scripts.push(PortalScriptApproval {
            script_id,
            version,
            name: target.statement.name.clone(),
            language: target.statement.language.clone(),
            source_sha384: target.statement.source_sha384.clone(),
            statement_bytes: b64(&target.bytes),
            digest: b64(&approval_crypto::digest(&target.bytes)),
            msp_approvals: i64::try_from(
                live.clone().filter(|a| a.client_org_id.is_none()).count(),
            )
            .unwrap_or(0),
            client_approvals: i64::try_from(
                live.clone()
                    .filter(|a| a.client_org_id == Some(client))
                    .count(),
            )
            .unwrap_or(0),
            approved_by_me: me
                .as_ref()
                .is_some_and(|m| given.iter().any(|a| a.approver_id == m.id && !a.revoked)),
        });
    }
    let adhoc = waiting_adhoc(&mut tx, client, me.as_ref()).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalAgentApprovals {
        required,
        rp_id,
        prf_salt: b64(&wrap::prf_salt(Purpose::ApproverKey)),
        me,
        scripts,
        adhoc,
    }))
}

/// Ad-hoc runs on `client`'s devices still waiting for approval.
async fn waiting_adhoc(
    tx: &mut sqlx::PgConnection,
    client: Uuid,
    me: Option<&approvals::MyApprover>,
) -> ApiResult<Vec<PortalAdHocApproval>> {
    // Ad-hoc runs on this company's devices, still waiting.
    let waiting: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM agent_adhoc_runs \
          WHERE org_id = $1 AND status = 'awaiting_approval' AND expires_at > now() \
          ORDER BY created_at DESC LIMIT 50",
    )
    .bind(client)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut adhoc = Vec::new();
    for id in waiting {
        let run = huxley_agent_gateway::adhoc::get(&mut *tx, id)
            .await
            .map_err(crate::agent_routes::map_err)?;
        let given = huxley_agent_gateway::adhoc::approvals(&mut *tx, id)
            .await
            .map_err(crate::agent_routes::map_err)?;
        let hostnames: Vec<String> = sqlx::query_scalar(
            "SELECT hostname FROM agent_devices WHERE id = ANY($1) AND org_id = $2 ORDER BY hostname",
        )
        .bind(&run.device_ids)
        .bind(client)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let live = given.iter().filter(|a| !a.revoked);
        adhoc.push(PortalAdHocApproval {
            msp_approvals: i64::try_from(
                live.clone().filter(|a| a.client_org_id.is_none()).count(),
            )
            .unwrap_or(0),
            client_approvals: i64::try_from(
                live.clone()
                    .filter(|a| a.client_org_id == Some(client))
                    .count(),
            )
            .unwrap_or(0),
            approved_by_me: me
                .is_some_and(|m| given.iter().any(|a| a.approver_id == m.id && !a.revoked)),
            id,
            title: run.title,
            language: run.language,
            source: run.source,
            parameters: run.parameters,
            hostnames,
            statement_bytes: run.statement,
            digest: run.challenge,
            expires_at: run.expires_at,
        });
    }
    Ok(adhoc)
}

/// What the browser needs to enrol a company approver.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalEnrolmentChallenge {
    /// The provider whose policy will list you.
    pub org_id: Uuid,
    /// Your portal account (the statement's `userId`).
    pub user_id: Uuid,
    pub nonce: String,
    pub rp_id: String,
    pub prf_salt: String,
    pub credential_ids: Vec<String>,
}

/// Starts enrolling the visitor as one of the company's approvers.
#[utoipa::path(post, path = "/api/portal/v1/agents/approvers/enrol", operation_id = "portal_begin_agent_approver", tag = "portal",
    responses((status = 200, body = PortalEnrolmentChallenge)))]
pub async fn begin_enrolment(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalEnrolmentChallenge>> {
    let (who, provider) = approver_of(&state, &authed).await?;
    let (rp_id, _) = portal_rp(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let credential_ids: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT credential_id FROM portal_passkeys WHERE account_id = $1")
            .bind(authed.principal.account_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
    if credential_ids.is_empty() {
        return Err(ApiError::validation().with_detail("Add a passkey to your profile first."));
    }
    let nonce = approvals::begin_enrolment(&mut tx, provider, who)
        .await
        .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalEnrolmentChallenge {
        org_id: provider,
        user_id: who.id(),
        nonce,
        rp_id,
        prf_salt: b64(&wrap::prf_salt(Purpose::ApproverKey)),
        credential_ids: credential_ids.iter().map(|c| b64(c)).collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortalFinishEnrolment {
    pub name: String,
    #[schema(value_type = Object)]
    pub approval: Approval,
    #[schema(value_type = Object)]
    pub wrapped_seed: Wrapped,
}

/// The visitor's portal passkey as the agent's verifier takes it.
async fn portal_passkey(
    tx: &mut sqlx::PgConnection,
    account: Uuid,
    credential_id: &str,
) -> ApiResult<huxley_agent_crypto::webauthn::PasskeyCredential> {
    use base64::Engine as _;
    let id = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(credential_id)
        .map_err(|_| ApiError::validation().with_detail("Unknown passkey."))?;
    let row: Option<(sqlx::types::Json<webauthn_rs::prelude::Passkey>,)> = sqlx::query_as(
        "SELECT passkey FROM portal_passkeys WHERE account_id = $1 AND credential_id = $2",
    )
    .bind(account)
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    let raw = row
        .and_then(|(p,)| huxley_auth::passkey::raw_key_of(&p.0, &id))
        .ok_or_else(|| {
            ApiError::validation()
                .with_detail("That passkey isn't yours, or uses an algorithm agents can't check.")
        })?;
    let algorithm = huxley_agent_crypto::webauthn::CoseAlgorithm::from_name(raw.algorithm)
        .ok_or_else(|| ApiError::internal(&format!("unmapped algorithm {}", raw.algorithm)))?;
    Ok(huxley_agent_crypto::webauthn::PasskeyCredential {
        credential_id: credential_id.to_owned(),
        algorithm,
        public_key: b64(&raw.public_key),
    })
}

/// Finishes enrolling: both signatures over the statement are checked. The
/// MSP's next signed policy lists you.
#[utoipa::path(post, path = "/api/portal/v1/agents/approvers/enrol/finish", operation_id = "portal_finish_agent_approver", tag = "portal",
    request_body = PortalFinishEnrolment,
    responses((status = 201, body = approvals::ApproverView)))]
pub async fn finish_enrolment(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Json(body): Json<PortalFinishEnrolment>,
) -> ApiResult<(axum::http::StatusCode, Json<approvals::ApproverView>)> {
    let (who, provider) = approver_of(&state, &authed).await?;
    let (rp_id, origin) = portal_rp(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let passkey = portal_passkey(
        &mut tx,
        authed.principal.account_id,
        &body.approval.assertion.credential_id,
    )
    .await?;
    let view = approvals::finish_enrolment(
        &mut tx,
        &authed.ctx,
        approvals::Enrolment {
            org_id: provider,
            who,
            name: &body.name,
            passkey,
            approval: &body.approval,
            wrapped_seed: body.wrapped_seed,
        },
        &Check {
            rp_id: &rp_id,
            origins: &[origin.as_str()],
            user_verification: true,
            require_post_quantum: true,
        },
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((axum::http::StatusCode::CREATED, Json(view)))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortalApproveScript {
    #[schema(value_type = Object)]
    pub approval: Approval,
}

/// Approves a script version for your company's devices.
#[utoipa::path(post, path = "/api/portal/v1/agents/approvals/scripts/{script_id}/versions/{version}", operation_id = "portal_approve_agent_script", tag = "portal",
    params(("script_id" = Uuid, Path), ("version" = i32, Path)),
    request_body = PortalApproveScript,
    responses((status = 201, body = approvals::ApprovalView)))]
pub async fn approve_script(
    State(state): State<AppState>,
    authed: PortalAuthed,
    axum::extract::Path((script_id, version)): axum::extract::Path<(Uuid, i32)>,
    Json(body): Json<PortalApproveScript>,
) -> ApiResult<(axum::http::StatusCode, Json<approvals::ApprovalView>)> {
    let (who, _) = approver_of(&state, &authed).await?;
    let (rp_id, origin) = portal_rp(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = approvals::approve_script(
        &mut tx,
        &authed.ctx,
        script_id,
        version,
        who,
        &body.approval,
        &Check {
            rp_id: &rp_id,
            origins: &[origin.as_str()],
            user_verification: true,
            require_post_quantum: true,
        },
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((axum::http::StatusCode::CREATED, Json(view)))
}

/// What approving an ad-hoc run did.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAdHocApproved {
    /// The approvals were enough: it was sent to the devices.
    pub dispatched: bool,
}

/// Approves an ad-hoc run on your company's devices, for that one run.
#[utoipa::path(post, path = "/api/portal/v1/agents/approvals/adhoc/{id}", operation_id = "portal_approve_agent_adhoc", tag = "portal",
    params(("id" = Uuid, Path)),
    request_body = PortalApproveScript,
    responses((status = 201, body = PortalAdHocApproved)))]
pub async fn approve_adhoc(
    State(state): State<AppState>,
    authed: PortalAuthed,
    axum::extract::Path(id): axum::extract::Path<Uuid>,
    Json(body): Json<PortalApproveScript>,
) -> ApiResult<(axum::http::StatusCode, Json<PortalAdHocApproved>)> {
    let (who, _) = approver_of(&state, &authed).await?;
    let (rp_id, origin) = portal_rp(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    // Only this company's runs (approve says not found otherwise).
    let approved = huxley_agent_gateway::adhoc::approve(
        &mut tx,
        &state.crypto,
        &authed.ctx,
        id,
        who,
        &body.approval,
        &Check {
            rp_id: &rp_id,
            origins: &[origin.as_str()],
            user_verification: true,
            require_post_quantum: true,
        },
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(PortalAdHocApproved {
            dispatched: !approved.tasks.is_empty(),
        }),
    ))
}

// Secret bindings (sc-229): a script the MSP runs on every client can fill
// a secret per client, from the vault item that client's binding names.
// The company's approvers see the bindings for its devices, can bind one
// of the company's own vault items, approve bindings (the MSP's too) and
// revoke them.

use huxley_agent_gateway::bindings::{self, BindingView};

/// A script whose published version binds secrets per client, and may run
/// on the company's devices.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalBoundScript {
    pub script_id: Uuid,
    pub name: String,
    /// The secrets each client binds.
    pub slots: Vec<String>,
}

/// One of the company's vault items with a secret (its name only).
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortalVaultItem {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalAgentBindings {
    pub scripts: Vec<PortalBoundScript>,
    /// The bindings for your devices, live first (revoked ones too).
    pub bindings: Vec<BindingView>,
    /// Your company's vault items you can bind (approvers only).
    pub items: Vec<PortalVaultItem>,
    pub rp_id: String,
    pub prf_salt: String,
    /// Your approver key, to approve with.
    pub me: Option<approvals::MyApprover>,
    /// Whether you may make, approve and revoke bindings.
    pub can_approve: bool,
}

/// Scripts that bind secrets per client, and the bindings for your
/// company's devices.
#[utoipa::path(get, path = "/api/portal/v1/agents/bindings", operation_id = "portal_agent_bindings", tag = "portal",
    responses((status = 200, body = PortalAgentBindings),
              (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_bindings(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalAgentBindings>> {
    if state.agents.is_none() {
        return Err(ApiError::not_found());
    }
    if !authed.principal.can(Perm::Agents) {
        return Err(ApiError::forbidden());
    }
    let can_approve = authed.principal.can(Perm::AgentsApprove);
    let client = authed.principal.org_id;
    let rp_id = portal_rp(&state).map_or_default(|(rp, _)| rp);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let provider = huxley_agent_gateway::policy::provider_of(&mut tx, client)
        .await
        .map_err(crate::agent_routes::map_err)?;
    // Published scripts that may run here, whose version binds a secret.
    let rows: Vec<(Uuid, String, Vec<String>)> = sqlx::query_as(
        "SELECT s.id, s.name, ARRAY(SELECT e->>'name' FROM jsonb_array_elements(v.secrets) e \
                 WHERE (e->>'bound')::boolean IS TRUE ORDER BY 1) \
           FROM scripts s JOIN script_versions v ON v.script_id = s.id AND v.version = s.current_version \
          WHERE (s.org_id = $1 OR s.org_id = $2) AND NOT s.archived \
            AND EXISTS (SELECT 1 FROM jsonb_array_elements(v.secrets) e WHERE (e->>'bound')::boolean IS TRUE) \
          ORDER BY s.name LIMIT 200",
    )
    .bind(provider)
    .bind(client)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let list = bindings::list(
        &mut tx,
        &bindings::Filter {
            script_id: None,
            org_ids: Some(vec![client]),
            include_revoked: true,
        },
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    let (items, me) = if can_approve {
        let items: Vec<PortalVaultItem> = sqlx::query_as(
            "SELECT id, name FROM vault_items WHERE org_id = $1 AND secret_sealed IS NOT NULL \
              ORDER BY name LIMIT 500",
        )
        .bind(client)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let me = approvals::my_approver(
            &mut tx,
            provider,
            Who::Portal {
                account: authed.principal.account_id,
                client,
            },
        )
        .await
        .map_err(crate::agent_routes::map_err)?;
        (items, me)
    } else {
        (Vec::new(), None)
    };
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalAgentBindings {
        scripts: rows
            .into_iter()
            .map(|(script_id, name, slots)| PortalBoundScript {
                script_id,
                name,
                slots,
            })
            .collect(),
        bindings: list,
        items,
        rp_id,
        prf_salt: b64(&wrap::prf_salt(Purpose::ApproverKey)),
        me,
        can_approve,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortalNewBinding {
    pub script_id: Uuid,
    pub slot: String,
    /// One of your company's vault items.
    pub item_id: Uuid,
}

/// Binds one of your company's vault items to a script's secret, for your
/// devices. It waits for approvals (yours count).
#[utoipa::path(post, path = "/api/portal/v1/agents/bindings", operation_id = "portal_create_agent_binding", tag = "portal",
    request_body = PortalNewBinding,
    responses((status = 201, body = BindingView),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_binding(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Json(body): Json<PortalNewBinding>,
) -> ApiResult<(axum::http::StatusCode, Json<BindingView>)> {
    let (who, _) = approver_of(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = bindings::create(
        &mut tx,
        &authed.ctx,
        &bindings::NewBinding {
            script_id: body.script_id,
            slot: body.slot,
            org_id: authed.principal.org_id,
            item_id: body.item_id,
        },
        who,
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((axum::http::StatusCode::CREATED, Json(view)))
}

/// Approves a binding for your company's devices.
#[utoipa::path(post, path = "/api/portal/v1/agents/bindings/{id}/approve", operation_id = "portal_approve_agent_binding", tag = "portal",
    params(("id" = Uuid, Path)),
    request_body = PortalApproveScript,
    responses((status = 201, body = BindingView)))]
pub async fn approve_binding(
    State(state): State<AppState>,
    authed: PortalAuthed,
    axum::extract::Path(id): axum::extract::Path<Uuid>,
    Json(body): Json<PortalApproveScript>,
) -> ApiResult<(axum::http::StatusCode, Json<BindingView>)> {
    let (who, _) = approver_of(&state, &authed).await?;
    let (rp_id, origin) = portal_rp(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    // Only this company's bindings (approve says not found otherwise).
    let view = bindings::approve(
        &mut tx,
        &authed.ctx,
        id,
        who,
        &body.approval,
        &Check {
            rp_id: &rp_id,
            origins: &[origin.as_str()],
            user_verification: true,
            require_post_quantum: true,
        },
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((axum::http::StatusCode::CREATED, Json(view)))
}

/// Revokes a binding for your company's devices: runs stop using it at
/// once.
#[utoipa::path(post, path = "/api/portal/v1/agents/bindings/{id}/revoke", operation_id = "portal_revoke_agent_binding", tag = "portal",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = BindingView)))]
pub async fn revoke_binding(
    State(state): State<AppState>,
    authed: PortalAuthed,
    axum::extract::Path(id): axum::extract::Path<Uuid>,
) -> ApiResult<Json<BindingView>> {
    let (who, _) = approver_of(&state, &authed).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = bindings::revoke(&mut tx, &authed.ctx, id, who)
        .await
        .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

// ---------------------------------------------------------------------------
// Network discovery (ADR-158 §9): what your provider's scans found on your
// networks, and your off switch.

/// One of your devices that can scan your network.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalDiscoveryCollector {
    pub device_id: Uuid,
    pub hostname: String,
    /// Checked in within the last 3 minutes.
    pub online: bool,
    /// How many networks its own config lets it scan.
    pub allow_count: i32,
}

/// A scan of your network.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalDiscoveryScan {
    pub id: Uuid,
    pub status: String,
    pub reason: Option<String>,
    pub profile_name: Option<String>,
    pub site_name: Option<String>,
    pub device_hostname: Option<String>,
    pub ranges: Vec<String>,
    /// Hosts it found.
    pub hosts: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

/// A device found on your network.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalDiscoveredDevice {
    pub id: Uuid,
    pub display_name: String,
    /// `new` (waiting for your provider's review), `approved`, `ignored`
    /// or `managed` (it runs the agent).
    pub status: String,
    pub type_name: Option<String>,
    pub vendor: Option<String>,
    pub ips: Vec<String>,
    pub site_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen: OffsetDateTime,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalDiscovery {
    /// Your provider has turned network discovery on for you.
    pub provider_enabled: bool,
    /// You allow it. Off: no network discovery for you, whatever your
    /// provider has set up: no scans run on your networks, and nothing is
    /// imported (from DHCP servers, network controllers or anything else).
    pub allowed: bool,
    /// Whether you may switch it off or on.
    pub can_manage: bool,
    pub collectors: Vec<PortalDiscoveryCollector>,
    /// The latest 50 scans.
    pub scans: Vec<PortalDiscoveryScan>,
    /// The 500 devices seen most recently.
    pub devices: Vec<PortalDiscoveredDevice>,
}

/// Network discovery on your company's networks (client admins with
/// `portal.agent:read`). 404 while agents or Assets and CMDB are off.
#[utoipa::path(get, path = "/api/portal/v1/agents/discovery", operation_id = "portal_agent_discovery", tag = "portal",
    responses((status = 200, body = PortalDiscovery), (status = 403, body = ApiError, content_type = "application/problem+json"),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn discovery(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<PortalDiscovery>> {
    let org = discovery_access(&state, &authed, Perm::Agents).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let settings = huxley_agent_gateway::scans::settings(&mut tx, org)
        .await
        .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    // This company's own records only, not its sub-organizations'.
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let collectors = huxley_discovery::profiles::collectors(&mut tx, org)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .into_iter()
        .filter(|c| c.discovery)
        .map(|c| PortalDiscoveryCollector {
            device_id: c.device_id,
            hostname: c.hostname,
            online: c.online,
            allow_count: c.allow_count,
        })
        .collect();
    let scans = huxley_agent_gateway::scans::list(
        &mut tx,
        &huxley_agent_gateway::scans::ScanQuery {
            org_id: Some(org),
            limit: Some(50),
            ..Default::default()
        },
    )
    .await
    .map_err(crate::agent_routes::map_err)?
    .into_iter()
    .map(|s| PortalDiscoveryScan {
        id: s.id,
        status: s.status,
        reason: s.reason,
        profile_name: s.profile_name,
        site_name: s.site_name,
        device_hostname: s.device_hostname,
        ranges: s.ranges,
        hosts: s.hosts,
        created_at: s.created_at,
        finished_at: s.finished_at,
    })
    .collect();
    let devices = huxley_discovery::devices::list(
        &mut tx,
        &huxley_discovery::devices::DeviceQuery {
            org_id: Some(org),
            limit: Some(500),
            ..Default::default()
        },
    )
    .await
    .map_err(|e| ApiError::internal(&e))?
    .into_iter()
    .map(|d| PortalDiscoveredDevice {
        id: d.id,
        display_name: d.display_name,
        status: d.status,
        type_name: d.suggested_type_name,
        vendor: d.vendor,
        ips: d.ips,
        site_name: d.site_name,
        last_seen: d.last_seen,
    })
    .collect();
    tx.commit().await.map_err(db_err)?;
    Ok(Json(PortalDiscovery {
        provider_enabled: settings.enabled,
        allowed: settings.client_allowed,
        can_manage: authed.principal.can(Perm::AgentsManage),
        collectors,
        scans,
        devices,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetPortalDiscovery {
    pub allowed: bool,
}

/// Switches network discovery off for your company, or back on
/// (`portal.agent:manage`). Off means no network discovery for you,
/// whatever the source, and wins over your provider's setup: scans not
/// yet started are cancelled at once, no new ones run, imports into your
/// organization are refused, and your devices refuse scans themselves once
/// your provider signs its next policy.
#[utoipa::path(put, path = "/api/portal/v1/agents/discovery", operation_id = "portal_set_agent_discovery", tag = "portal",
    request_body = SetPortalDiscovery,
    responses((status = 200, body = huxley_agent_gateway::scans::Settings),
              (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_discovery(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Json(body): Json<SetPortalDiscovery>,
) -> ApiResult<Json<huxley_agent_gateway::scans::Settings>> {
    let org = discovery_access(&state, &authed, Perm::AgentsManage).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::Orgs(vec![org]))
        .await
        .map_err(db_err)?;
    let settings = huxley_agent_gateway::scans::set_client_allowed(
        &mut tx,
        &authed.ctx,
        org,
        body.allowed,
        Some(authed.principal.account_id),
    )
    .await
    .map_err(crate::agent_routes::map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(settings))
}

/// Agents and Assets and CMDB are on, and the account holds `perm`: the
/// company's organization.
async fn discovery_access(state: &AppState, authed: &PortalAuthed, perm: Perm) -> ApiResult<Uuid> {
    if state.agents.is_none() {
        return Err(ApiError::not_found());
    }
    if !authed.principal.can(perm) {
        return Err(ApiError::forbidden());
    }
    let org = authed.principal.org_id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let on = huxley_modules::is_active_at(&mut tx, huxley_cmdb::MODULE, org)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(db_err)?;
    if on {
        Ok(org)
    } else {
        Err(ApiError::not_found())
    }
}
