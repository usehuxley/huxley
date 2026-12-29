//! Advisory and project steps (sc-333 slice 6f, ADR-011): changing a
//! business review (its owner, say), turning an approved recommendation
//! into work, and making, reading, changing and marking milestones on
//! projects. Each acts at the run's organization or below, as a workflow,
//! with the module checked in system scope.

use huxley_advisory::plans::{self, RecStatus, Work};
use huxley_advisory::reviews::{self, ReviewChanges};
use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_servicedesk::DeskError;
use huxley_servicedesk::projects::{self, NewProject, ProjectChanges};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::hooks::{given, merged, parse, required_id};
use crate::triage::{id, internal};
use crate::walk::error;

fn advisory_error(e: huxley_advisory::AdvisoryError) -> Json {
    use huxley_advisory::AdvisoryError;
    match e {
        AdvisoryError::NotFound => error("not_found", "not found here"),
        AdvisoryError::Conflict(m) => error("conflict", m),
        AdvisoryError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        other => internal(other),
    }
}

fn project_error(e: DeskError) -> Json {
    match e {
        DeskError::NotFound => error("not_found", "there's no such project here"),
        DeskError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        other => internal(other),
    }
}

/// A review's fields a step can change.
const REVIEW_KEYS: &[&str] = &[
    "title",
    "period_start",
    "period_end",
    "owner_id",
    "due_on",
    "meeting_at",
    "location",
    "summary",
    "talking_points",
    "notes",
    "shared",
];

/// The same, as [`ReviewChanges`] has them.
const REVIEW_FIELDS: &[&str] = &[
    "title",
    "periodStart",
    "periodEnd",
    "ownerId",
    "dueOn",
    "meetingAt",
    "location",
    "summary",
    "talkingPoints",
    "notes",
    "shared",
];

const PROJECT_KEYS: &[&str] = &[
    "name",
    "description",
    "manager_user_id",
    "start_on",
    "end_on",
    "budget_hours",
    "billing_method",
    "template_id",
    "assignees",
    "thresholds",
    "agreement_id",
];

const PROJECT_CHANGE_KEYS: &[&str] = &[
    "name",
    "description",
    "manager_user_id",
    "status",
    "end_on",
    "budget_hours",
    "billing_method",
    "thresholds",
    "portal_visible",
    "agreement_id",
    "fee_amount",
    "cost_budget",
    "qc_required",
];

impl Engine {
    async fn require_advisory(&self, org_id: Uuid) -> Result<(), Json> {
        if self.module_on(huxley_advisory::MODULE, org_id).await? {
            Ok(())
        } else {
            Err(error("module_disabled", "Advisory is turned off"))
        }
    }

    /// `core.advisory.review.update`: what's given replaces the business
    /// review's (`owner_id`, `due_on`, `meeting_at`, `summary`…); the rest
    /// stays. Once delivered, only its notes and sharing change. Output:
    /// the review.
    pub(crate) async fn advisory_review_update(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let review = required_id(input, "review_id")?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let current = reviews::get(&mut tx, review)
            .await
            .map_err(advisory_error)?;
        self.require_advisory(current.org_id).await?;
        let wanted: ReviewChanges =
            parse(merged(&json!(current), REVIEW_FIELDS, input, REVIEW_KEYS))?;
        let ctx = RequestContext::system(Via::Workflow);
        let updated = reviews::update(&mut tx, &ctx, review, &wanted)
            .await
            .map_err(advisory_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(updated))
    }

    /// `core.advisory.recommendation.convert`: an approved recommendation
    /// at the run's organization or below becomes a `ticket`, a `project`
    /// (from `template_id`, starting `start_on`) or an `opportunity`, with
    /// that module on at the client. Output: `{ into, id, link }`.
    pub(crate) async fn advisory_recommendation_convert(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let recommendation = required_id(input, "recommendation_id")?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree.clone()))
            .await
            .map_err(internal)?;
        let r = plans::get(&mut tx, recommendation)
            .await
            .map_err(advisory_error)?;
        tx.commit().await.map_err(internal)?;
        self.require_advisory(r.org_id).await?;
        if r.status != RecStatus::Approved {
            return Err(error(
                "conflict",
                "only approved recommendations become work",
            ));
        }
        if r.opportunity_id.is_some() || r.project_id.is_some() || r.ticket_id.is_some() {
            return Err(error("conflict", "it's already been turned into work"));
        }
        let description = r.description.clone().unwrap_or_default();
        let (work, into, made) = match input["into"].as_str().map(str::trim) {
            Some("ticket") => {
                // Boxed: these futures are big, and every step's would be.
                let out = Box::pin(self.create_ticket(
                    r.org_id,
                    &subtree,
                    &json!({ "title": r.title, "description": description }),
                ))
                .await?;
                let made = parse_id(&out["ticket"]["id"])?;
                (Work::Ticket(made), "ticket", made)
            }
            Some("project") => {
                let start = input["start_on"].as_str().map_or_else(
                    || time::OffsetDateTime::now_utc().date().to_string(),
                    str::to_owned,
                );
                let out = Box::pin(self.project_create(
                    r.org_id,
                    &json!({ "name": r.title, "description": description, "start_on": start,
                             "template_id": input["template_id"] }),
                ))
                .await?;
                let made = parse_id(&out["id"])?;
                (Work::Project(made), "project", made)
            }
            Some("opportunity") => {
                let out = Box::pin(self.sales_step(
                    "core.opportunity.create",
                    r.org_id,
                    &json!({ "name": r.title, "description": description,
                             "amount": r.one_time_cost.to_string(),
                             "recurring": r.recurring_cost.to_string(),
                             "currency": r.currency, "source": "advisory" }),
                ))
                .await?;
                let made = parse_id(&out["id"])?;
                (Work::Opportunity(made), "opportunity", made)
            }
            _ => {
                return Err(error("input", "into is ticket, project or opportunity"));
            }
        };
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        plans::link_work(&mut tx, &ctx, &[recommendation], work)
            .await
            .map_err(advisory_error)?;
        tx.commit().await.map_err(internal)?;
        let link = match into {
            "ticket" => format!("/tickets/{made}"),
            "project" => format!("/projects/{made}"),
            _ => format!("/sales/opportunities/{made}"),
        };
        Ok(json!({ "into": into, "id": made, "link": link }))
    }

    /// `core.project.create`: a project for a client company (`org_id`,
    /// the run's organization or below; default the run's), laid out from
    /// `template_id` if given. Output: the project.
    pub(crate) async fn project_create(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let target = id(input, "org_id")?.unwrap_or(org_id);
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&target) {
            return Err(error(
                "input",
                "org_id must be the run's organization or one below it",
            ));
        }
        self.require_projects(target).await?;
        let mut fields = given(input, PROJECT_KEYS);
        fields.insert("orgId".into(), json!(target));
        let wanted: NewProject = parse(fields)?;
        // Templates and agreements come from above: system scope, as the
        // API does once it's checked the organization.
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let made = projects::create(&mut tx, &ctx, &wanted)
            .await
            .map_err(project_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(made))
    }

    /// A project at the run's organization or below, in a transaction over
    /// the run's subtree, with Projects on at its company.
    async fn project_tx(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<
        (
            sqlx::Transaction<'static, sqlx::Postgres>,
            projects::Project,
        ),
        Json,
    > {
        let project = required_id(input, "project_id")?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let found = projects::get(&mut tx, project)
            .await
            .map_err(project_error)?;
        self.require_projects(found.org_id).await?;
        Ok((tx, found))
    }

    /// `core.project.get`: a project with its budget burn, health,
    /// progress, phases, milestones and tasks.
    pub(crate) async fn project_get(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let (tx, project) = self.project_tx(org_id, input).await?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(project))
    }

    /// `core.project.update`: what's given changes; the rest stays.
    /// Output: the project.
    pub(crate) async fn project_update(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let (mut tx, current) = self.project_tx(org_id, input).await?;
        let mut fields = given(input, PROJECT_CHANGE_KEYS);
        fields.insert("version".into(), json!(current.version));
        let wanted: ProjectChanges = parse(fields)?;
        let ctx = RequestContext::system(Via::Workflow);
        let updated = projects::update(&mut tx, &ctx, current.id, &wanted)
            .await
            .map_err(project_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(updated))
    }

    /// `core.project.milestone`: marks a milestone (`milestone_id`, or by
    /// its `milestone` name) reached, or not with `reached: false`.
    /// Reaching one raises `project.milestone_reached`. Output: the
    /// project.
    pub(crate) async fn project_milestone(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let reached = match &input["reached"] {
            Json::Null => true,
            Json::Bool(b) => *b,
            Json::String(s) if s == "true" || s == "false" => s == "true",
            _ => return Err(error("input", "reached is true or false")),
        };
        let (mut tx, project) = self.project_tx(org_id, input).await?;
        let milestone = if let Some(m) = id(input, "milestone_id")? {
            m
        } else {
            let name = input["milestone"]
                .as_str()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| error("input", "milestone_id or milestone is required"))?;
            project
                .milestones
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(name))
                .map(|m| m.id)
                .ok_or_else(|| error("not_found", "the project has no such milestone"))?
        };
        let ctx = RequestContext::system(Via::Workflow);
        let updated = projects::set_milestone(&mut tx, &ctx, project.id, milestone, reached)
            .await
            .map_err(project_error)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(updated))
    }
}

fn parse_id(v: &Json) -> Result<Uuid, Json> {
    v.as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| error("internal", "the work made has no id"))
}
