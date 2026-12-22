//! `/api/v1/agents/tasks`: running approved scripts on Huxley Agent
//! devices (design §6.10.5.4). Needs `agent:run` at every target device's
//! organization (and to see results). The server builds and signs one task
//! per device and checks it exactly as the device will before queueing it.
//! Secrets the script declares are filled from vault items the caller may
//! reveal (`vault:reveal`), sealed to each device.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use huxley_agent_gateway::dispatch::{self, NewTasks, TaskView};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::Deserialize;
use uuid::Uuid;

use crate::agent_routes::map_err;
use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tasks", get(list_tasks).post(create_tasks))
        .route("/tasks/confirm", axum::routing::post(confirm_tasks))
        .route("/tasks/{id}", get(get_task))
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

/// The caller may reveal every vault item the run's secrets name
/// (`vault:reveal` where each item is, with the vault module on there).
async fn may_reveal(state: &AppState, authed: &Authed, body: &NewTasks) -> ApiResult<()> {
    if body.secrets.is_empty() {
        return Ok(());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let items = dispatch::secret_item_orgs(&mut tx, &body.secrets)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    for (_, org) in items {
        crate::module_routes::require_module_at(state, huxley_vault::MODULE, org).await?;
        authed
            .require_at(state, permissions::VAULT_REVEAL, org)
            .await?;
    }
    Ok(())
}

/// Runs an approved script version on one or more devices (at most 25, of
/// one client, until passkey confirmations for larger runs land).
#[utoipa::path(post, path = "/api/v1/agents/tasks", operation_id = "create_agent_tasks", tag = "agents",
    request_body = NewTasks,
    responses((status = 201, body = Vec<TaskView>),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_tasks(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewTasks>,
) -> ApiResult<(StatusCode, Json<Vec<TaskView>>)> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let orgs: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT org_id FROM agent_devices WHERE id = ANY($1)")
            .bind(&body.device_ids)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    for org in &orgs {
        authed
            .require_at(&state, permissions::AGENT_RUN, *org)
            .await?;
    }
    may_reveal(&state, &authed, &body).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    // A large run carries the person's passkey over exactly this run.
    let confirmed = match &body.confirmation {
        None => false,
        Some(confirmation) => {
            let user = authed.user.auth.user.id;
            let passkey = crate::agent_approval_routes::passkey_of(
                &mut tx,
                user,
                &confirmation.assertion.credential_id,
            )
            .await?;
            let (rp_id, origin) = crate::agent_approval_routes::rp(&state);
            dispatch::check_confirmation(
                &mut tx,
                &body,
                user,
                confirmation,
                &passkey,
                (&rp_id, &[origin.as_str()]),
            )
            .await
            .map_err(map_err)?;
            true
        }
    };
    let tasks = dispatch::create_tasks(
        &mut tx,
        &state.crypto,
        &authed.user.ctx,
        &body,
        None,
        confirmed,
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(tasks)))
}

/// Whether a run needs the person's passkey (more than 25 devices, several
/// clients, or past their sliding window), and if so the statement to sign.
/// Send the run back to `POST /tasks` with `confirmation`.
#[utoipa::path(post, path = "/api/v1/agents/tasks/confirm", operation_id = "confirm_agent_tasks", tag = "agents",
    request_body = NewTasks,
    responses((status = 200, body = Option<dispatch::ConfirmationChallenge>,
        description = "The challenge, or null when the run needs no confirmation")))]
pub async fn confirm_tasks(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewTasks>,
) -> ApiResult<Json<Option<dispatch::ConfirmationChallenge>>> {
    enabled(&state)?;
    let user = authed.user.auth.user.id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let orgs: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT org_id FROM agent_devices WHERE id = ANY($1)")
            .bind(&body.device_ids)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    for org in &orgs {
        authed
            .require_at(&state, permissions::AGENT_RUN, *org)
            .await?;
    }
    may_reveal(&state, &authed, &body).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    // The secrets fit the version, before anyone confirms the run.
    dispatch::check_run_secrets(&mut tx, &body)
        .await
        .map_err(map_err)?;
    let challenge = match dispatch::needs_confirmation(&mut tx, &body, Some(user))
        .await
        .map_err(map_err)?
    {
        None => None,
        Some(reason) => Some(
            dispatch::begin_confirmation(&mut tx, &body, user, reason)
                .await
                .map_err(map_err)?,
        ),
    };
    tx.commit().await.map_err(db_err)?;
    Ok(Json(challenge))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub struct TaskFilter {
    pub device_id: Option<Uuid>,
    pub script_id: Option<Uuid>,
    /// At most 500 (default 100).
    pub limit: Option<i64>,
}

/// The newest tasks the caller may see (`agent:run`).
#[utoipa::path(get, path = "/api/v1/agents/tasks", operation_id = "list_agent_tasks", tag = "agents",
    params(TaskFilter), responses((status = 200, body = Vec<TaskView>)))]
pub async fn list_tasks(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<TaskFilter>,
) -> ApiResult<Json<Vec<TaskView>>> {
    enabled(&state)?;
    let scope = authed
        .permission_scope(&state, permissions::AGENT_RUN, None)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let tasks = dispatch::list_tasks(&mut tx, q.device_id, q.script_id, q.limit.unwrap_or(100))
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(tasks))
}

/// One task, with what the device reported.
#[utoipa::path(get, path = "/api/v1/agents/tasks/{id}", operation_id = "get_agent_task", tag = "agents",
    params(("id" = Uuid, Path)), responses((status = 200, body = TaskView)))]
pub async fn get_task(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<TaskView>> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let task = dispatch::get_task(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    authed
        .require_at(&state, permissions::AGENT_RUN, task.org_id)
        .await?;
    Ok(Json(task))
}

pub fn standing_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/standing-approvals",
            get(list_standing).post(create_standing),
        )
        .route(
            "/standing-approvals/confirm",
            axum::routing::post(confirm_standing),
        )
        .route(
            "/standing-approvals/{id}/revoke",
            axum::routing::post(revoke_standing),
        )
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub struct WorkflowParam {
    pub workflow_id: Uuid,
}

/// `agent:run` at the workflow's organization.
async fn workflow_runner(state: &AppState, authed: &Authed, workflow_id: Uuid) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM workflows WHERE id = $1")
        .bind(workflow_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let org = org.ok_or_else(ApiError::not_found)?;
    authed.require_at(state, permissions::AGENT_RUN, org).await
}

/// A workflow's standing approvals (`agent:run` at its organization).
#[utoipa::path(get, path = "/api/v1/agents/standing-approvals", operation_id = "list_agent_standing_approvals", tag = "agents",
    params(WorkflowParam), responses((status = 200, body = Vec<huxley_agent_gateway::standing::StandingView>)))]
pub async fn list_standing(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<WorkflowParam>,
) -> ApiResult<Json<Vec<huxley_agent_gateway::standing::StandingView>>> {
    enabled(&state)?;
    workflow_runner(&state, &authed, q.workflow_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let list = huxley_agent_gateway::standing::list(&mut tx, q.workflow_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}

/// The statement to sign for a standing approval of the workflow's
/// published version.
#[utoipa::path(post, path = "/api/v1/agents/standing-approvals/confirm", operation_id = "confirm_agent_standing_approval", tag = "agents",
    request_body = huxley_agent_gateway::standing::NewStanding,
    responses((status = 200, body = dispatch::ConfirmationChallenge)))]
pub async fn confirm_standing(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<huxley_agent_gateway::standing::NewStanding>,
) -> ApiResult<Json<dispatch::ConfirmationChallenge>> {
    enabled(&state)?;
    workflow_runner(&state, &authed, body.workflow_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let challenge = huxley_agent_gateway::standing::begin(&mut tx, authed.user.auth.user.id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(challenge))
}

/// Records a standing approval, with the person's passkey over the
/// statement from `/confirm`.
#[utoipa::path(post, path = "/api/v1/agents/standing-approvals", operation_id = "create_agent_standing_approval", tag = "agents",
    request_body = huxley_agent_gateway::standing::NewStanding,
    responses((status = 201, body = huxley_agent_gateway::standing::StandingView),
        (status = 428, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_standing(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<huxley_agent_gateway::standing::NewStanding>,
) -> ApiResult<(
    StatusCode,
    Json<huxley_agent_gateway::standing::StandingView>,
)> {
    enabled(&state)?;
    workflow_runner(&state, &authed, body.workflow_id).await?;
    let user = authed.user.auth.user.id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let Some(confirmation) = &body.confirmation else {
        return Err(map_err(
            huxley_agent_gateway::registry::RegistryError::ConfirmationRequired(
                "confirm the standing approval with your passkey".into(),
            ),
        ));
    };
    let passkey = crate::agent_approval_routes::passkey_of(
        &mut tx,
        user,
        &confirmation.assertion.credential_id,
    )
    .await?;
    let (rp_id, origin) = crate::agent_approval_routes::rp(&state);
    let view = huxley_agent_gateway::standing::create(
        &mut tx,
        &authed.user.ctx,
        user,
        &body,
        &passkey,
        (&rp_id, &[origin.as_str()]),
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(view)))
}

/// Revokes a standing approval.
#[utoipa::path(post, path = "/api/v1/agents/standing-approvals/{id}/revoke", operation_id = "revoke_agent_standing_approval", tag = "agents",
    params(("id" = Uuid, Path)), responses((status = 200, body = huxley_agent_gateway::standing::StandingView)))]
pub async fn revoke_standing(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<huxley_agent_gateway::standing::StandingView>> {
    enabled(&state)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = huxley_agent_gateway::standing::get(&mut tx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    workflow_runner(&state, &authed, view.workflow_id).await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let view = huxley_agent_gateway::standing::revoke(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(view))
}

pub fn update_routes() -> Router<AppState> {
    Router::new().route("/updates", get(get_updates).put(set_updates))
}

/// A provider's agent update rollout, and the versions its devices run.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentUpdates {
    pub settings: huxley_agent_gateway::updates::Settings,
    pub versions: Vec<AgentVersionCount>,
}

#[derive(Debug, serde::Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AgentVersionCount {
    pub version: Option<String>,
    pub devices: i64,
}

async fn updates_state(state: &AppState, org_id: Uuid) -> ApiResult<AgentUpdates> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let settings = huxley_agent_gateway::updates::settings(&mut tx, org_id)
        .await
        .map_err(map_err)?;
    let versions: Vec<AgentVersionCount> = sqlx::query_as(
        "SELECT agent_version AS version, count(*) AS devices FROM agent_devices \
          WHERE provider_org_id = $1 AND status = 'active' GROUP BY agent_version ORDER BY 2 DESC",
    )
    .bind(org_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(AgentUpdates { settings, versions })
}

/// How agent updates roll out to a provider's devices.
#[utoipa::path(get, path = "/api/v1/agents/updates", operation_id = "get_agent_updates", tag = "agents",
    params(crate::agent_routes::OrgParam), responses((status = 200, body = AgentUpdates)))]
pub async fn get_updates(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<crate::agent_routes::OrgParam>,
) -> ApiResult<Json<AgentUpdates>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_READ, q.org_id)
        .await?;
    Ok(Json(updates_state(&state, q.org_id).await?))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAgentUpdates {
    pub org_id: Uuid,
    #[serde(flatten)]
    #[schema(inline)]
    pub settings: huxley_agent_gateway::updates::Settings,
}

/// Pins a version, sets the canary share and delay, or pauses rollout.
#[utoipa::path(put, path = "/api/v1/agents/updates", operation_id = "set_agent_updates", tag = "agents",
    request_body = SetAgentUpdates, responses((status = 200, body = AgentUpdates)))]
pub async fn set_updates(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetAgentUpdates>,
) -> ApiResult<Json<AgentUpdates>> {
    enabled(&state)?;
    authed
        .require_at(&state, permissions::AGENT_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_agent_gateway::updates::set_settings(&mut tx, body.org_id, &body.settings)
        .await
        .map_err(map_err)?;
    huxley_db::audit::record(
        &mut tx,
        &authed.user.ctx,
        huxley_db::audit::AuditRecord::new("agent.update_settings_changed")
            .org(body.org_id)
            .details(serde_json::to_value(&body.settings).unwrap_or_default()),
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(updates_state(&state, body.org_id).await?))
}
