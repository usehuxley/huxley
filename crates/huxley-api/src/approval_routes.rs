//! `/api/v1/approvals`: decisions workflows are waiting for. Being one of an
//! approval's approvers is what lets someone see and decide it.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::approval::{self, ApprovalView, DecisionError, Verdict};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list))
        .route("/{id}", get(detail))
        .route("/{id}/decision", post(decide))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// Approvals waiting for you, then the ones you decided in the last 30 days.
#[utoipa::path(get, path = "/api/v1/approvals", operation_id = "list_my_approvals", tag = "workflows",
    responses((status = 200, body = Vec<ApprovalView>)))]
pub async fn list(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<ApprovalView>>> {
    // Approvers are named by the workflow, wherever its run is.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let approvals = approval::for_approver(&mut tx, authed.user.auth.user.id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(approvals))
}

/// One approval: for its approvers, and anyone who can read the run.
#[utoipa::path(get, path = "/api/v1/approvals/{id}", operation_id = "get_approval", tag = "workflows",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = ApprovalView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn detail(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ApprovalView>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found = approval::approval(&mut tx, id).await.map_err(db_err)?;
    let approver = approval::is_approver(&mut tx, id, authed.user.auth.user.id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let view = found.ok_or_else(ApiError::not_found)?;
    if !approver {
        authed
            .require_at(&state, permissions::WORKFLOW_READ, view.org_id)
            .await?;
    }
    Ok(Json(view))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Reject,
    /// Only where the approval allows it (`allowChanges`).
    RequestChanges,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionRequest {
    pub decision: Decision,
    /// Shown on the run, at most 2000 characters.
    pub comment: Option<String>,
}

/// Approves, rejects or (where allowed) asks for changes. The first
/// decision counts; the workflow continues with it as the step's output.
#[utoipa::path(post, path = "/api/v1/approvals/{id}/decision", operation_id = "decide_approval", tag = "workflows",
    params(("id" = Uuid, Path)), request_body = DecisionRequest,
    responses((status = 200, body = ApprovalView),
              (status = 403, body = ApiError, content_type = "application/problem+json"),
              (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn decide(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DecisionRequest>,
) -> ApiResult<Json<ApprovalView>> {
    if body
        .comment
        .as_deref()
        .is_some_and(|c| c.chars().count() > 2000)
    {
        return Err(ApiError::validation().with_field_error("comment", "at most 2000 characters"));
    }
    let view = state
        .engine
        .decide_approval_as(
            &authed.user.ctx,
            id,
            authed.user.auth.user.id,
            match body.decision {
                Decision::Approve => Verdict::Approve,
                Decision::Reject => Verdict::Reject,
                Decision::RequestChanges => Verdict::RequestChanges,
            },
            body.comment.as_deref(),
        )
        .await
        .map_err(|e| match e {
            DecisionError::NotFound => ApiError::not_found(),
            DecisionError::NotAnApprover => ApiError::new(
                StatusCode::FORBIDDEN,
                "not-an-approver",
                "Only its approvers can decide",
            ),
            DecisionError::Closed => ApiError::conflict(e.to_string()),
            DecisionError::ChangesNotAllowed => ApiError::validation().with_field_error(
                "/decision",
                "this approval can only be approved or rejected",
            ),
            DecisionError::Engine(e) => ApiError::internal(&e),
        })?;
    Ok(Json(view))
}

/// For in-app Approve and Reject buttons on records an approval workflow
/// may decide (sc-333): when a workflow run started for the record (its
/// inputs' `key` holds the record's id) has an open approval, the button
/// decides that approval as the caller, who must be one of its approvers,
/// and the workflow applies the decision. `Ok(true)`: it did. `Ok(false)`:
/// no workflow run for it is going, so the button decides directly, as it
/// does without the workflow. While the run is applying a decision (or
/// between approvals), it's a conflict: deciding directly then would skip
/// the workflow's steps.
pub(crate) async fn through_open_approval(
    state: &AppState,
    authed: &Authed,
    key: &str,
    id: Uuid,
    approve: bool,
    comment: Option<&str>,
) -> ApiResult<bool> {
    let me = authed.user.auth.user.id;
    let lookup = async || {
        let mut tx = begin_scoped(&state.db, &OrgScope::System)
            .await
            .map_err(db_err)?;
        let open = approval::open_for(&mut tx, key, id, me)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok::<_, ApiError>(open)
    };
    let mut open = lookup().await?;
    if let Some(overdue) = open.filter(|o| o.overdue) {
        // Past its expiry: expire it now, as its step job would, rather
        // than wait for a worker to (sc-381).
        expire_overdue(state, overdue.id).await?;
        open = lookup().await?;
    }
    let Some(open) = open else {
        return Ok(false);
    };
    let approval = open.id;
    if !open.pending {
        return Err(applying());
    }
    if !open.mine {
        return Err(not_an_approver());
    }
    state
        .engine
        .decide_approval_as(
            &authed.user.ctx,
            approval,
            me,
            if approve {
                Verdict::Approve
            } else {
                Verdict::Reject
            },
            comment,
        )
        .await
        .map_err(open_decision_error)?;
    Ok(true)
}

/// For a record withdrawn before anyone decided (recalled, cancelled):
/// cancels the open approvals waiting on it, in workflow runs whose inputs'
/// `key` holds its id, and their runs (sc-364).
pub(crate) async fn withdraw(state: &AppState, key: &str, id: Uuid) -> ApiResult<usize> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let n = state
        .engine
        .withdraw_approvals(&mut tx, key, id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(n)
}

/// Expires an open approval that is past its expiry, so the run moves on
/// the way it would when its step job comes due (sc-381).
pub(crate) async fn expire_overdue(state: &AppState, approval: Uuid) -> ApiResult<()> {
    state
        .engine
        .expire_overdue(approval)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    Ok(())
}

/// The approval workflow has a decision and is applying it.
pub(crate) fn applying() -> ApiError {
    ApiError::conflict("Its approval workflow is applying a decision. Reload in a moment.")
}

/// A refused decision on an open approval, as the API says it.
pub(crate) fn open_decision_error(e: DecisionError) -> ApiError {
    match e {
        DecisionError::NotFound => ApiError::not_found(),
        DecisionError::NotAnApprover => not_an_approver(),
        DecisionError::Closed | DecisionError::ChangesNotAllowed => {
            ApiError::conflict(e.to_string())
        }
        DecisionError::Engine(e) => ApiError::internal(&e),
    }
}

/// The caller isn't one of the open approval's approvers.
pub(crate) fn not_an_approver() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "not-an-approver",
        "It's waiting in an approval workflow, for its approvers.",
    )
}
