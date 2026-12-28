//! `decide` steps for approvals that people otherwise make in the app
//! (sc-333 slice 4, ADR-011): publishing a dashboard
//! (`core.dashboard.decide`), timesheets (`core.timesheet.decide`), time
//! off (`core.time_off.decide`) and a client's approval of a storefront
//! request (`core.storefront.decide`, sc-350). Each applies a decision an
//! approval step made, or the workflow's own; whoever decided an approval
//! must be allowed to by the same rules as the app's buttons.

use huxley_analytics::publishing;
use huxley_core::{Actor, RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_sales::{SalesError, storefront};
use huxley_workforce::{WorkforceError, availability, timesheets};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::Engine;
use crate::approval::{StepDecision, step_decision};
use crate::triage::{id, internal};
use crate::walk::error;

/// Whether `user` holds `permission` at `org_id` (granted there or
/// inherited from above). Run in system scope.
pub(crate) async fn holds(
    conn: &mut PgConnection,
    permission: &str,
    org_id: Uuid,
    user: Uuid,
) -> Result<bool, Json> {
    Ok(huxley_authz::holders(conn, permission, org_id)
        .await
        .map_err(internal)?
        .contains(&user))
}

async fn root(conn: &mut PgConnection) -> Result<Uuid, Json> {
    sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
        .fetch_one(conn)
        .await
        .map_err(internal)
}

fn staff_only(d: &StepDecision, what: &str) -> Result<(), Json> {
    if d.portal.is_some() {
        Err(error(
            "forbidden",
            format!("client contacts don't decide {what}"),
        ))
    } else {
        Ok(())
    }
}

fn actor(d: &StepDecision) -> RequestContext {
    RequestContext::system(Via::Workflow).with_actor(d.user.map_or(Actor::System, Actor::User))
}

/// A rejection's comment: what the approver said, else who sent it back.
fn rejection(d: &StepDecision) -> String {
    d.comment.clone().unwrap_or_else(|| match &d.name {
        Some(name) if !d.automatic() => format!("Sent back by {name}."),
        _ => "Sent back by the approval workflow.".to_owned(),
    })
}

fn workforce_error(e: WorkforceError, what: &str) -> Json {
    match e {
        WorkforceError::NotFound => error("not_found", format!("no such {what}")),
        WorkforceError::Invalid { field, message } => {
            error("conflict", format!("{field}: {message}"))
        }
        WorkforceError::VersionConflict => error("conflict", e.to_string()),
        other => internal(other),
    }
}

impl Engine {
    /// `core.dashboard.decide`: publishes a pending dashboard submission
    /// (in the run's organization or below) or sends it back. Output: the
    /// submission.
    pub(crate) async fn dashboard_decide(
        &self,
        org_id: Uuid,
        run: (Uuid, &str),
        input: &Json,
    ) -> Result<Json, Json> {
        let submission = id(input, "submission_id")?
            .ok_or_else(|| error("input", "submission_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let decision = step_decision(&mut tx, run, input).await?;
        staff_only(&decision, "dashboards")?;
        let found = publishing::get(&mut tx, submission)
            .await
            .map_err(internal)?
            .filter(|s| subtree.contains(&s.org_id))
            .ok_or_else(|| error("not_found", "no such dashboard submission here"))?;
        if let Some(user) = decision.user {
            let name = decision.name.clone().unwrap_or_default();
            if found.submitted_by == Some(user) {
                return Err(error(
                    "forbidden",
                    format!("{name} submitted it: someone else decides it"),
                ));
            }
            if !holds(
                &mut tx,
                huxley_authz::permissions::DASHBOARD_MANAGE,
                found.org_id,
                user,
            )
            .await?
            {
                return Err(error(
                    "forbidden",
                    format!("{name} can't publish dashboards here (dashboard:manage)"),
                ));
            }
        }
        tx.commit().await.map_err(internal)?;
        let comment = if decision.approved() {
            decision.comment.clone()
        } else {
            Some(rejection(&decision))
        };
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(vec![found.org_id]))
            .await
            .map_err(internal)?;
        let decided = publishing::decide(
            &mut tx,
            &actor(&decision),
            submission,
            decision.approved(),
            comment.as_deref(),
        )
        .await
        .map_err(|e| match e {
            huxley_analytics::AnalyticsError::Invalid(field, message) => {
                error("input", format!("{field}: {message}"))
            }
            other => internal(other),
        })?
        .ok_or_else(|| error("conflict", "it was already decided or withdrawn"))?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(decided))
    }

    async fn workforce_on(&self, conn: &mut PgConnection) -> Result<(), Json> {
        if huxley_modules::is_active(conn, huxley_workforce::MODULE)
            .await
            .map_err(internal)?
        {
            Ok(())
        } else {
            Err(error(
                "module_disabled",
                "The workforce module is turned off",
            ))
        }
    }

    /// `core.timesheet.decide`: approves or rejects a submitted timesheet.
    /// Output: the timesheet.
    pub(crate) async fn timesheet_decide(
        &self,
        run: (Uuid, &str),
        input: &Json,
    ) -> Result<Json, Json> {
        let sheet =
            id(input, "timesheet_id")?.ok_or_else(|| error("input", "timesheet_id is required"))?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        self.workforce_on(&mut tx).await?;
        let decision = step_decision(&mut tx, run, input).await?;
        staff_only(&decision, "timesheets")?;
        let found = timesheets::get(&mut tx, sheet)
            .await
            .map_err(|e| workforce_error(e, "timesheet"))?;
        if let Some(user) = decision.user {
            let root = root(&mut tx).await?;
            let manages = holds(
                &mut tx,
                huxley_authz::permissions::WORKFORCE_MANAGE,
                root,
                user,
            )
            .await?;
            let approves = manages
                || holds(
                    &mut tx,
                    huxley_authz::permissions::TIMESHEET_APPROVE,
                    root,
                    user,
                )
                .await?;
            let may = approves
                && timesheets::can_review(&mut tx, user, found.user_id, manages)
                    .await
                    .map_err(|e| workforce_error(e, "timesheet"))?;
            if !may {
                return Err(error(
                    "forbidden",
                    format!(
                        "{} doesn't review {}'s timesheets",
                        decision.name.clone().unwrap_or_default(),
                        found.person
                    ),
                ));
            }
        }
        let note = if decision.approved() {
            decision.comment.clone()
        } else {
            Some(rejection(&decision))
        };
        let decided = timesheets::decide(
            &mut tx,
            &actor(&decision),
            sheet,
            decision.approved(),
            decision.user,
            note.as_deref(),
        )
        .await
        .map_err(|e| workforce_error(e, "timesheet"))?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(decided))
    }

    /// `core.time_off.decide`: approves or declines requested time off.
    /// Output: the time off.
    pub(crate) async fn time_off_decide(
        &self,
        run: (Uuid, &str),
        input: &Json,
    ) -> Result<Json, Json> {
        let time_off =
            id(input, "time_off_id")?.ok_or_else(|| error("input", "time_off_id is required"))?;
        // Time off is declined, not rejected.
        let mut input = input.clone();
        if input["decision"] == "declined" {
            input["decision"] = json!("rejected");
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        self.workforce_on(&mut tx).await?;
        let decision = step_decision(&mut tx, run, &input).await?;
        staff_only(&decision, "time off")?;
        if let Some(user) = decision.user {
            let root = root(&mut tx).await?;
            if !holds(
                &mut tx,
                huxley_authz::permissions::WORKFORCE_MANAGE,
                root,
                user,
            )
            .await?
            {
                return Err(error(
                    "forbidden",
                    format!(
                        "{} can't decide time off (workforce:manage)",
                        decision.name.clone().unwrap_or_default()
                    ),
                ));
            }
        }
        let decided = availability::decide(
            &mut tx,
            &actor(&decision),
            time_off,
            decision.approved(),
            decision.user,
            decision.comment.as_deref(),
        )
        .await
        .map_err(|e| workforce_error(e, "time off"))?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(decided))
    }

    /// `core.storefront.decide`: a storefront request's client approval
    /// (in the run's organization or below). Decided through an approval
    /// step, the approver must be a client approver or client admin at the
    /// request's company, and not whoever asked: the same people the
    /// request's `approvers` names. Staff can't approve for the client.
    /// Open approvals on the request in other runs close as cancelled.
    /// Output: the request.
    pub(crate) async fn storefront_decide(
        &self,
        org_id: Uuid,
        run: (Uuid, &str),
        input: &Json,
    ) -> Result<Json, Json> {
        let request =
            id(input, "request_id")?.ok_or_else(|| error("input", "request_id is required"))?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let d = step_decision(&mut tx, run, input).await?;
        let not_here = || error("not_found", "no such storefront request here");
        let org = storefront::request_org(&mut tx, request)
            .await
            .map_err(internal)?
            .filter(|o| subtree.contains(o))
            .ok_or_else(not_here)?;
        if !huxley_modules::is_active_at(&mut tx, storefront::MODULE, org)
            .await
            .map_err(internal)?
        {
            return Err(error("module_disabled", "The storefront is turned off"));
        }
        let name = d.name.clone().unwrap_or_default();
        if d.user.is_some() {
            return Err(error(
                "forbidden",
                format!("{name} can't approve for the client: only its client approvers can"),
            ));
        }
        let by = match d.portal {
            Some(account) => storefront::approver_for(&mut tx, request, account)
                .await
                .map_err(internal)?
                .ok_or_else(|| {
                    error(
                        "forbidden",
                        format!(
                            "{name} can't approve this request (a client approver or admin at its \
                             company, other than whoever asked)"
                        ),
                    )
                })?,
            None => storefront::DecidedBy::default(),
        };
        let ctx = RequestContext::system(Via::Workflow);
        let comment = d.comment.clone().unwrap_or_default();
        let out = storefront::decide_by(&mut tx, &ctx, request, &by, d.approved(), &comment)
            .await
            .map_err(|e| match e {
                SalesError::NotFound => not_here(),
                SalesError::Conflict(m) => error("conflict", m),
                SalesError::Invalid { field, message } => {
                    error("input", format!("{field}: {message}"))
                }
                other => internal(other),
            })?;
        // Decided here, another run's approval waiting on it is moot: it
        // closes as cancelled and its run stops (sc-373).
        self.withdraw_approvals_except(&mut tx, "requestId", request, Some(run.0))
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(out.request))
    }
}
