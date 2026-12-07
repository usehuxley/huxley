//! `/api/v1/agents/adhoc`: ad-hoc scripts on Huxley agent devices, a
//! passkey tap per run (design §6.10.3.4). Writing a run needs `agent:run`
//! at its organization; approving it needs `agent:approve`. Once the
//! approvals meet the signed policy's quorum, the run is dispatched.
//!
//! `/api/v1/agents/policy-rules`: what the next policy draft proposes (ad-hoc
//! scripts on or off), for the provider's admins (`agent:manage`). The org
//! root signs every change.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{Approval, Check};
use huxley_agent_crypto::wrap::{self, Purpose};
use huxley_agent_gateway::adhoc::{
    self, AdHocApprovalView, AdHocView, Approved, NewAdHoc, PolicyRules,
};
use huxley_agent_gateway::approvals::{self, MyApprover};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::agent_routes::{OrgParam, map_err};
use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/adhoc", get(list_runs).post(create_run))
        .route("/adhoc/{id}", get(get_run))
        .route("/adhoc/{id}/approve", post(approve_run))
        .route("/adhoc/{id}/cancel", post(cancel_run))
        .route("/policy-rules", get(get_rules).put(set_rules))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn enabled(state: &AppState) -> ApiResult<()> {
    state
        .agents
        .as_deref()
        .map(|_| ())
        .ok_or_else(ApiError::not_found)
}

async fn run_org(state: &AppState, id: Uuid) -> ApiResult<AdHocView> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let run = adhoc::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(run)
}

/// Writes an ad-hoc run for one organization's devices. It waits for
/// approvals, then is dispatched.
#[utoipa::path(post, path = "/api/v1/agents/adhoc", operation_id = "create_agent_adhoc_run", tag = "agents",
    request_body = NewAdHoc,
    responses((status = 201, body = AdHocView),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_run(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewAdHoc>,
) -> ApiResult<(StatusCode, Json<AdHocView>)> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_RUN, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let run = adhoc::create(&mut tx, &authed.user.ctx, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(run)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub struct RunFilter {
    /// At most 200 (default 50).
    pub limit: Option<i64>,
}

/// The newest ad-hoc runs the caller may see (`agent:run`).
#[utoipa::path(get, path = "/api/v1/agents/adhoc", operation_id = "list_agent_adhoc_runs", tag = "agents",
    params(RunFilter), responses((status = 200, body = Vec<AdHocView>)))]
pub async fn list_runs(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<RunFilter>,
) -> ApiResult<Json<Vec<AdHocView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_RUN, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let runs = adhoc::list(&mut tx, q.limit.unwrap_or(50))
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(runs))
}

/// An ad-hoc run, its approvals, and what approving it takes.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AgentAdHocRunState)]
pub struct RunState {
    pub run: AdHocView,
    pub approvals: Vec<AdHocApprovalView>,
    /// Approvals the signed policy asks for from the provider's approvers.
    pub required: u32,
    /// And from the organization's own approvers (co-approval).
    pub client_required: u32,
    /// Whether the person who wrote it may approve it.
    pub author_may_approve: bool,
    pub rp_id: String,
    pub prf_salt: String,
    /// The caller's approver key at the provider, to approve with.
    pub me: Option<MyApprover>,
    /// The tasks it made, once dispatched.
    pub tasks: Vec<huxley_agent_gateway::dispatch::TaskView>,
    /// The signed policy needs ad-hoc runs approved in the CLI
    /// (`huxley agent approve`), not the browser.
    pub cli_only: bool,
}

/// An ad-hoc run, with its approvals and tasks.
#[utoipa::path(get, path = "/api/v1/agents/adhoc/{id}", operation_id = "get_agent_adhoc_run", tag = "agents",
    params(("id" = Uuid, Path)), responses((status = 200, body = RunState)))]
pub async fn get_run(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RunState>> {
    enabled(&state)?;
    let run = run_org(&state, id).await?;
    // People who run scripts or approve them see it.
    if authed
        .require_at(&state, permissions::AGENT_RUN, run.org_id)
        .await
        .is_err()
    {
        authed
            .require_at(&state, permissions::AGENT_APPROVE, run.org_id)
            .await?;
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = adhoc::approvals(&mut tx, id).await.map_err(map_err)?;
    let rules = approvals::rules(&mut tx, run.provider_org_id)
        .await
        .map_err(map_err)?;
    let policy = approvals::current_policy(&mut tx, run.provider_org_id)
        .await
        .map_err(map_err)?;
    let co = huxley_agent_gateway::controls::get(&mut tx, run.org_id)
        .await
        .map_err(map_err)?
        .co_approvals;
    let client_quorum = policy
        .as_ref()
        .and_then(|p| p.approvals.client_quorum.get(&run.org_id).copied())
        .unwrap_or(0);
    let me = approvals::my_approver(
        &mut tx,
        run.provider_org_id,
        approvals::Who::User(authed.user.auth.user.id),
    )
    .await
    .map_err(map_err)?;
    let tasks: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM agent_tasks WHERE adhoc_run_id = $1 ORDER BY created_at",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut task_views = Vec::new();
    for t in tasks {
        task_views.push(
            huxley_agent_gateway::dispatch::get_task(&mut tx, t)
                .await
                .map_err(map_err)?,
        );
    }
    tx.commit().await.map_err(db_err)?;
    let cli_only = rules.as_ref().is_some_and(|r| r.cli_only_adhoc);
    let quorum = rules.map(|r| r.quorum).unwrap_or_default();
    Ok(Json(RunState {
        cli_only,
        run,
        approvals: list,
        required: quorum.default.max(1),
        client_required: client_quorum.max(u32::try_from(co).unwrap_or(0)),
        author_may_approve: quorum.author_may_approve,
        rp_id: crate::agent_approval_routes::rp(&state).0,
        prf_salt: URL_SAFE_NO_PAD.encode(wrap::prf_salt(Purpose::ApproverKey)),
        me,
        tasks: task_views,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ApproveAgentAdHocRequest)]
pub struct ApproveRequest {
    #[schema(value_type = Object)]
    pub approval: Approval,
}

/// Approves an ad-hoc run with the caller's approver key; dispatches it if
/// that meets the quorum.
#[utoipa::path(post, path = "/api/v1/agents/adhoc/{id}/approve", operation_id = "approve_agent_adhoc_run", tag = "agents",
    params(("id" = Uuid, Path)),
    request_body = ApproveRequest,
    responses((status = 201, body = Approved),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn approve_run(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ApproveRequest>,
) -> ApiResult<(StatusCode, Json<Approved>)> {
    enabled(&state)?;
    let run = run_org(&state, id).await?;
    authed
        .require_at(&state, permissions::AGENT_APPROVE, run.org_id)
        .await?;
    let (rp_id, origin) = crate::agent_approval_routes::rp(&state);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let approved = adhoc::approve(
        &mut tx,
        &state.crypto,
        &authed.user.ctx,
        id,
        approvals::Who::User(authed.user.auth.user.id),
        &body.approval,
        &Check {
            rp_id: &rp_id,
            // The browser, or `huxley agent approve` with a security key.
            origins: &[origin.as_str(), huxley_agent_crypto::webauthn::CLI_ORIGIN],
            user_verification: true,
            require_post_quantum: true,
        },
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(approved)))
}

/// Cancels an ad-hoc run still awaiting approval.
#[utoipa::path(post, path = "/api/v1/agents/adhoc/{id}/cancel", operation_id = "cancel_agent_adhoc_run", tag = "agents",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = AdHocView),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn cancel_run(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AdHocView>> {
    enabled(&state)?;
    let run = run_org(&state, id).await?;
    authed
        .require_at(&state, permissions::AGENT_RUN, run.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = adhoc::cancel(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

/// What the next policy draft proposes for a provider organization.
#[utoipa::path(get, path = "/api/v1/agents/policy-rules", operation_id = "get_agent_policy_rules", tag = "agents",
    params(OrgParam), responses((status = 200, body = PolicyRules)))]
pub async fn get_rules(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<OrgParam>,
) -> ApiResult<Json<PolicyRules>> {
    enabled(&state)?;
    crate::agent_routes::provider_admin(&state, &authed, q.org_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let rules = adhoc::rules(&mut tx, q.org_id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(rules))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SetAgentPolicyRulesRequest)]
pub struct SetRulesRequest {
    pub org_id: Uuid,
    pub rules: PolicyRules,
}

/// Changes what the next policy draft proposes. Devices follow only once
/// the org root signs a policy that says so.
#[utoipa::path(put, path = "/api/v1/agents/policy-rules", operation_id = "set_agent_policy_rules", tag = "agents",
    request_body = SetRulesRequest, responses((status = 200, body = PolicyRules)))]
pub async fn set_rules(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetRulesRequest>,
) -> ApiResult<Json<PolicyRules>> {
    enabled(&state)?;
    crate::agent_routes::provider_admin(&state, &authed, body.org_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let rules = adhoc::set_rules(&mut tx, &authed.user.ctx, body.org_id, body.rules)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(rules))
}
