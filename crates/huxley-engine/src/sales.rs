//! The `sales` module's record steps (sc-333 slice 6, ADR-011): leads,
//! opportunities, activities and quotes a workflow can make and change,
//! the follow-ups due each day, and a storefront request's draft quote.
//! Each works at the run's organization or below, as a workflow.

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_sales::SalesError;
use huxley_sales::activities::{self, ActivityInput};
use huxley_sales::leads::{self, LeadInput};
use huxley_sales::opportunities::{self, MoveInput, OpportunityInput};
use huxley_sales::quotes::{self, QuoteInput};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::Engine;
use crate::hooks::{given, merged, parse, required_id};
use crate::triage::{id, internal};
use crate::walk::error;

fn map(e: SalesError) -> Json {
    match e {
        SalesError::NotFound => error("not_found", "there's no such record here"),
        SalesError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        SalesError::VersionConflict => error("conflict", "it changed while the step ran; retry it"),
        SalesError::Conflict(m) => error("conflict", m),
        other => internal(other),
    }
}

const LEAD_KEYS: &[&str] = &[
    "company_name",
    "first_name",
    "last_name",
    "email",
    "phone",
    "source",
    "notes",
    "owner_id",
    "campaign_id",
    "status",
];
const LEAD_FIELDS: &[&str] = &[
    "companyName",
    "firstName",
    "lastName",
    "email",
    "phone",
    "source",
    "notes",
    "ownerId",
    "campaignId",
];
const OPPORTUNITY_KEYS: &[&str] = &[
    "name",
    "description",
    "stage_id",
    "amount",
    "recurring",
    "currency",
    "probability",
    "close_date",
    "forecast",
    "owner_id",
    "contact_id",
    "source",
    "campaign_id",
];
const OPPORTUNITY_FIELDS: &[&str] = &[
    "name",
    "description",
    "amount",
    "recurring",
    "currency",
    "closeDate",
    "forecast",
    "ownerId",
    "contactId",
    "source",
    "campaignId",
];

impl Engine {
    async fn require_sales(&self, org_id: Uuid) -> Result<(), Json> {
        self.require_on(huxley_sales::MODULE, "Sales", org_id).await
    }

    /// Runs `f` in the run's organization and below, as a workflow.
    async fn in_subtree<T: serde::Serialize>(
        &self,
        org_id: Uuid,
        f: impl AsyncFnOnce(&mut PgConnection, &RequestContext) -> Result<T, Json>,
    ) -> Result<Json, Json> {
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let done = f(&mut tx, &ctx).await?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(done))
    }

    /// The organization a create step makes its record at: `org_id` (the
    /// run's organization or below), else the run's. Sales must be on there.
    async fn sales_target(&self, org_id: Uuid, input: &Json) -> Result<Uuid, Json> {
        let subtree = self.subtree(org_id).await?;
        let target = Self::org_in(input, &subtree)?.unwrap_or(org_id);
        self.require_sales(target).await?;
        Ok(target)
    }

    /// Runs one of the sales record steps.
    #[allow(clippy::too_many_lines)] // one arm per step
    pub(crate) async fn sales_step(
        &self,
        step_type: &str,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        match step_type {
            "core.lead.create" => {
                let target = self.sales_target(org_id, input).await?;
                let lead: LeadInput = parse(given(input, LEAD_KEYS))?;
                self.in_subtree(org_id, async |tx, ctx| {
                    leads::create(tx, ctx, target, &lead).await.map_err(map)
                })
                .await
            }
            "core.lead.update" => {
                self.require_sales(org_id).await?;
                let lead = required_id(input, "lead_id")?;
                self.in_subtree(org_id, async |tx, ctx| {
                    let current = leads::get(tx, lead).await.map_err(map)?;
                    let mut fields = merged(&json!(current), LEAD_FIELDS, input, LEAD_KEYS);
                    fields.insert("version".into(), json!(current.version));
                    let change: LeadInput = parse(fields)?;
                    leads::update(tx, ctx, lead, &change).await.map_err(map)
                })
                .await
            }
            "core.opportunity.create" => {
                let target = self.sales_target(org_id, input).await?;
                let opportunity: OpportunityInput = parse(given(input, OPPORTUNITY_KEYS))?;
                self.in_subtree(org_id, async |tx, ctx| {
                    opportunities::create(tx, ctx, target, &opportunity, None)
                        .await
                        .map_err(map)
                })
                .await
            }
            "core.opportunity.update" => {
                self.require_sales(org_id).await?;
                let opportunity = required_id(input, "opportunity_id")?;
                self.in_subtree(org_id, async |tx, ctx| {
                    let current = opportunities::get(tx, opportunity).await.map_err(map)?;
                    let shown = json!(current);
                    let mut fields = merged(&shown, OPPORTUNITY_FIELDS, input, OPPORTUNITY_KEYS);
                    fields.remove("stageId");
                    if !fields.contains_key("probability")
                        && !shown["probabilityOverride"].is_null()
                    {
                        fields.insert("probability".into(), shown["probabilityOverride"].clone());
                    }
                    fields.insert("version".into(), json!(current.version));
                    let change: OpportunityInput = parse(fields)?;
                    opportunities::update(tx, ctx, opportunity, &change)
                        .await
                        .map_err(map)
                })
                .await
            }
            "core.opportunity.move" => {
                self.require_sales(org_id).await?;
                let opportunity = required_id(input, "opportunity_id")?;
                let stage_id = id(input, "stage_id")?;
                let stage_name = input["stage"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let reason_id = id(input, "reason_id")?;
                let reason_note = input["reason_note"].as_str().map(str::to_owned);
                self.in_subtree(org_id, async |tx, ctx| {
                    let stage = match (stage_id, stage_name) {
                        (Some(s), _) => s,
                        (None, Some(name)) => sqlx::query_scalar(
                            "SELECT id FROM sales_stages WHERE lower(name) = lower($1) ORDER BY position LIMIT 1",
                        )
                        .bind(name)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(internal)?
                        .ok_or_else(|| error("input", format!("there's no stage called {name:?}")))?,
                        (None, None) => return Err(error("input", "give stage_id or stage")),
                    };
                    let current = opportunities::get(tx, opportunity).await.map_err(map)?;
                    let to = MoveInput {
                        stage_id: stage,
                        reason_id,
                        reason_note,
                        version: current.version,
                    };
                    opportunities::move_to(tx, ctx, opportunity, &to).await.map_err(map)
                })
                .await
            }
            "core.sales.activity.create" => self.activity_create(org_id, input).await,
            "core.quote.get" => {
                self.require_sales(org_id).await?;
                let quote = required_id(input, "quote_id")?;
                self.in_subtree(org_id, async |tx, _| {
                    quotes::get(tx, quote).await.map_err(map)
                })
                .await
            }
            "core.quote.create_draft" => {
                let subtree = self.subtree(org_id).await?;
                let mut target = Self::org_in(input, &subtree)?;
                if target.is_none()
                    && let Some(opportunity) = id(input, "opportunity_id")?
                {
                    let shown = self
                        .in_subtree(org_id, async |tx, _| {
                            opportunities::get(tx, opportunity).await.map_err(map)
                        })
                        .await?;
                    target = shown["orgId"].as_str().and_then(|s| s.parse().ok());
                }
                let target = target.unwrap_or(org_id);
                self.require_sales(target).await?;
                let quote: QuoteInput = parse(given(
                    input,
                    &[
                        "title",
                        "opportunity_id",
                        "currency",
                        "valid_until",
                        "contact_id",
                        "owner_id",
                        "intro",
                        "terms",
                        "lines",
                    ],
                ))?;
                self.in_subtree(org_id, async |tx, ctx| {
                    quotes::create(tx, ctx, target, &quote).await.map_err(map)
                })
                .await
            }
            "core.sales.follow_ups" => self.sales_follow_ups(org_id, input).await,
            "core.storefront.draft_quote" => {
                self.require_on(huxley_sales::storefront::MODULE, "Storefront", org_id)
                    .await?;
                let request = required_id(input, "request_id")?;
                self.in_subtree(org_id, async |tx, ctx| {
                    huxley_sales::storefront::draft_quote(tx, ctx, request)
                        .await
                        .map_err(map)
                })
                .await
            }
            other => Err(error("unsupported", format!("{other} isn't a sales step"))),
        }
    }

    /// `core.sales.activity.create`: a task, call, meeting or note on a
    /// lead, opportunity, quote or contact.
    async fn activity_create(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        let activity: ActivityInput = parse(given(
            input,
            &[
                "kind",
                "subject",
                "body",
                "lead_id",
                "opportunity_id",
                "quote_id",
                "contact_id",
                "owner_id",
                "due_at",
                "starts_at",
                "ends_at",
                "duration_minutes",
                "outcome",
                "location",
                "done",
            ],
        ))?;
        // Where it belongs, and whether a meeting clashes with one of its
        // owner's appointments, are worked out in system scope (as the
        // API does); the record must then be at the run's organization
        // or below.
        let mut system = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let target = activities::org_for(&mut system, &activity)
            .await
            .map_err(map)?;
        let ctx = RequestContext::system(Via::Workflow);
        activities::check_free(&mut system, &ctx, &activity, None)
            .await
            .map_err(map)?;
        system.commit().await.map_err(internal)?;
        if !self.subtree(org_id).await?.contains(&target) {
            return Err(error("not_found", "there's no such record here"));
        }
        self.require_sales(target).await?;
        self.in_subtree(org_id, async |tx, ctx| {
            activities::create(tx, ctx, target, &activity)
                .await
                .map_err(map)
        })
        .await
    }

    /// `core.sales.follow_ups`: what to follow up today, in the run's
    /// organization and below. Run daily, each comes up once: sent quotes
    /// that expire in exactly `quotes_expiring_days` days (default 7),
    /// open tasks that fell due in the last day, and open opportunities
    /// whose close date was yesterday.
    async fn sales_follow_ups(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        self.require_sales(org_id).await?;
        let days = match &input["quotes_expiring_days"] {
            Json::Null => 7,
            v => v
                .as_i64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .and_then(|d| i32::try_from(d).ok())
                .filter(|d| (0..=90).contains(d))
                .ok_or_else(|| error("input", "quotes_expiring_days is 0 to 90"))?,
        };
        let wanted = |key: &str| input[key] != false && input[key] != "false";
        let (tasks, past_close) = (wanted("overdue_tasks"), wanted("past_close"));
        self.in_subtree(org_id, async |tx, _| {
            let internal = |e: sqlx::Error| internal(e);
            let quotes: Vec<Json> = sqlx::query_scalar(
                "SELECT json_build_object('kind', 'quote_expiring', 'id', q.id, 'number', q.number, \
                        'title', q.title, 'orgId', q.org_id, 'orgName', g.name, 'on', q.valid_until, \
                        'ownerId', q.owner_id, \
                        'recipient', CASE WHEN q.owner_id IS NULL THEN NULL ELSE 'user:' || q.owner_id END, \
                        'link', '/sales/quotes/' || q.id) \
                   FROM sales_quotes q JOIN organizations g ON g.id = q.org_id \
                  WHERE q.status = 'sent' AND q.valid_until = current_date + $1 ORDER BY q.number",
            )
            .bind(days)
            .fetch_all(&mut *tx)
            .await
            .map_err(internal)?;
            let overdue: Vec<Json> = if tasks {
                sqlx::query_scalar(
                    "SELECT json_build_object('kind', 'task_overdue', 'id', a.id, 'title', a.subject, \
                            'orgId', a.org_id, 'on', a.due_at, 'ownerId', a.owner_id, \
                            'recipient', CASE WHEN a.owner_id IS NULL THEN NULL ELSE 'user:' || a.owner_id END, \
                            'opportunityId', a.opportunity_id, 'leadId', a.lead_id, \
                            'link', CASE WHEN a.opportunity_id IS NOT NULL THEN '/sales/opportunities/' || a.opportunity_id \
                                         WHEN a.lead_id IS NOT NULL THEN '/sales/leads/' || a.lead_id \
                                         ELSE '/sales' END) \
                       FROM sales_activities a \
                      WHERE a.kind = 'task' AND a.done_at IS NULL \
                        AND a.due_at >= now() - interval '1 day' AND a.due_at < now() ORDER BY a.due_at",
                )
                .fetch_all(&mut *tx)
                .await
                .map_err(internal)?
            } else {
                Vec::new()
            };
            let closing: Vec<Json> = if past_close {
                sqlx::query_scalar(
                    "SELECT json_build_object('kind', 'past_close', 'id', o.id, 'number', o.number, \
                            'title', o.name, 'orgId', o.org_id, 'orgName', g.name, 'on', o.close_date, \
                            'ownerId', o.owner_id, \
                            'recipient', CASE WHEN o.owner_id IS NULL THEN NULL ELSE 'user:' || o.owner_id END, \
                            'link', '/sales/opportunities/' || o.id) \
                       FROM sales_opportunities o JOIN organizations g ON g.id = o.org_id \
                      WHERE o.status = 'open' AND o.close_date = current_date - 1 ORDER BY o.number",
                )
                .fetch_all(&mut *tx)
                .await
                .map_err(internal)?
            } else {
                Vec::new()
            };
            let follow_ups: Vec<Json> = quotes.into_iter().chain(overdue).chain(closing).collect();
            Ok(json!({ "total": follow_ups.len(), "follow_ups": follow_ups }))
        })
        .await
    }
}
