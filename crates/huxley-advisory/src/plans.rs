//! Recommendations, initiatives and the roadmap (ADR-109).
//!
//! - A **recommendation** is a change for the client, in business
//!   language, with its cost, effort and target quarter. Staff draft it,
//!   propose it (the client then sees it in the portal), and the client
//!   approves, defers or declines it, in the portal or in a meeting.
//! - Related recommendations group into an **initiative**, laid out on the
//!   **roadmap** by quarter. An approved one becomes an opportunity, a
//!   project or a ticket; the link shows how that work is going.

use std::fmt::Write as _;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::standards::Priority;
use crate::{AdvisoryError, AdvisoryResult, required, text};

/// A quarter, `YYYY-Qn`.
pub fn check_quarter(field: &str, q: Option<&str>) -> AdvisoryResult<Option<String>> {
    let Some(q) = q.map(str::trim).filter(|q| !q.is_empty()) else {
        return Ok(None);
    };
    let ok = q.len() == 7
        && q[..4].chars().all(|c| c.is_ascii_digit())
        && &q[4..6] == "-Q"
        && matches!(&q[6..], "1" | "2" | "3" | "4");
    if ok {
        Ok(Some(q.to_owned()))
    } else {
        Err(AdvisoryError::invalid(field, "a quarter, e.g. 2027-Q1"))
    }
}

/// The quarter a date falls in.
#[must_use]
pub fn quarter_of(d: time::Date) -> String {
    format!("{}-Q{}", d.year(), (u8::from(d.month()) - 1) / 3 + 1)
}

/// `n` quarters from `start` (`YYYY-Qn`), in order.
#[must_use]
pub fn quarters(start: &str, n: usize) -> Vec<String> {
    let (mut y, mut q): (i32, i32) = (
        start[..4].parse().unwrap_or(2026),
        start[6..].parse().unwrap_or(1),
    );
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(format!("{y}-Q{q}"));
        q += 1;
        if q > 4 {
            q = 1;
            y += 1;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RecommendationStatus)]
pub enum RecStatus {
    Draft,
    Proposed,
    Approved,
    Deferred,
    Declined,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RecommendationSource)]
pub enum Source {
    Manual,
    Standard,
    Risk,
    Asset,
    TicketTrend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Effort {
    Small,
    Medium,
    Large,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdvisoryRecommendation)]
pub struct Recommendation {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub initiative_id: Option<Uuid>,
    pub initiative_title: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub source: Source,
    pub standard_id: Option<Uuid>,
    pub standard_question: Option<String>,
    pub risk_id: Option<Uuid>,
    pub risk_title: Option<String>,
    pub asset_id: Option<Uuid>,
    pub priority: Priority,
    #[schema(value_type = String)]
    pub one_time_cost: Decimal,
    /// Per month.
    #[schema(value_type = String)]
    pub recurring_cost: Decimal,
    pub currency: String,
    pub effort: Option<Effort>,
    pub target_quarter: Option<String>,
    pub status: RecStatus,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decided_by_name: Option<String>,
    /// Decided in the portal, by the client's contact.
    pub decided_in_portal: bool,
    pub decision_note: Option<String>,
    pub opportunity_id: Option<Uuid>,
    pub opportunity_status: Option<String>,
    pub project_id: Option<Uuid>,
    pub project_status: Option<String>,
    pub ticket_id: Option<Uuid>,
    pub ticket_reference: Option<String>,
    pub ticket_status: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

const RECS: &str = "SELECT r.id, r.org_id, o.name AS org_name, r.initiative_id, i.title AS initiative_title, r.title, \
        r.description, r.category, r.source, r.standard_id, st.question AS standard_question, r.risk_id, rk.title AS risk_title, \
        r.asset_id, r.priority, r.one_time_cost, r.recurring_cost, r.currency, r.effort, r.target_quarter, r.status, \
        r.decided_at, r.decided_by_name, (r.decided_by_contact_id IS NOT NULL) AS decided_in_portal, r.decision_note, \
        r.opportunity_id, op.status AS opportunity_status, r.project_id, pj.status AS project_status, \
        r.ticket_id, CASE WHEN t.id IS NOT NULL THEN t.number_prefix || '-' || t.number END AS ticket_reference, ts.category AS ticket_status, r.updated_at \
     FROM adv_recommendations r JOIN organizations o ON o.id = r.org_id \
       LEFT JOIN adv_initiatives i ON i.id = r.initiative_id LEFT JOIN adv_standards st ON st.id = r.standard_id \
       LEFT JOIN grc_risks rk ON rk.id = r.risk_id LEFT JOIN sales_opportunities op ON op.id = r.opportunity_id \
       LEFT JOIN prj_projects pj ON pj.id = r.project_id LEFT JOIN sd_tickets t ON t.id = r.ticket_id \
       LEFT JOIN sd_statuses ts ON ts.id = t.status_id";

const ORDER: &str = " ORDER BY CASE r.priority WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, \
        r.target_quarter NULLS LAST, r.created_at";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct RecommendationFilter {
    pub org_id: Option<Uuid>,
    pub status: Option<RecStatus>,
    pub initiative_id: Option<Uuid>,
    /// Declined and done ones are left out unless asked for (or filtered by status).
    #[serde(default)]
    pub closed: bool,
}

pub async fn list(
    conn: &mut PgConnection,
    f: &RecommendationFilter,
) -> AdvisoryResult<Vec<Recommendation>> {
    let mut sql = format!(
        "{RECS} WHERE ($1::uuid IS NULL OR r.org_id = $1) AND ($2::text IS NULL OR r.status = $2) \
        AND ($3::uuid IS NULL OR r.initiative_id = $3)"
    );
    if f.status.is_none() && !f.closed {
        sql.push_str(" AND r.status NOT IN ('declined', 'done')");
    }
    let _ = write!(sql, "{ORDER} LIMIT 1000");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(f.org_id)
        .bind(f.status)
        .bind(f.initiative_id)
        .fetch_all(conn)
        .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Recommendation> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{RECS} WHERE r.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdvisoryError::NotFound)
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM adv_recommendations WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecommendationInput {
    pub org_id: Uuid,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub initiative_id: Option<Uuid>,
    #[serde(default)]
    pub standard_id: Option<Uuid>,
    #[serde(default)]
    pub risk_id: Option<Uuid>,
    pub priority: Priority,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub one_time_cost: Option<Decimal>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub recurring_cost: Option<Decimal>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub target_quarter: Option<String>,
    /// draft or proposed (decisions are recorded with a decision).
    #[serde(default)]
    pub status: Option<RecStatus>,
}

struct Clean {
    title: String,
    description: Option<String>,
    category: Option<String>,
    one_time: Decimal,
    recurring: Decimal,
    currency: String,
    quarter: Option<String>,
}

async fn clean(conn: &mut PgConnection, input: &RecommendationInput) -> AdvisoryResult<Clean> {
    let one_time = input.one_time_cost.unwrap_or_default();
    let recurring = input.recurring_cost.unwrap_or_default();
    if one_time < Decimal::ZERO || recurring < Decimal::ZERO {
        return Err(AdvisoryError::invalid("oneTimeCost", "zero or more"));
    }
    let currency = input
        .currency
        .as_deref()
        .map_or_else(|| "USD".to_owned(), |c| c.trim().to_ascii_uppercase());
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(AdvisoryError::invalid(
            "currency",
            "a three-letter code, e.g. USD",
        ));
    }
    for (field, table, id) in [
        ("initiativeId", "adv_initiatives", input.initiative_id),
        ("riskId", "grc_risks", input.risk_id),
    ] {
        if let Some(id) = id {
            let ok: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT EXISTS (SELECT 1 FROM {table} WHERE id = $1 AND org_id = $2)"
            )))
            .bind(id)
            .bind(input.org_id)
            .fetch_one(&mut *conn)
            .await?;
            if !ok {
                return Err(AdvisoryError::invalid(field, "one of the same client"));
            }
        }
    }
    if let Some(s) = input.standard_id {
        crate::standards::get(&mut *conn, s)
            .await
            .map_err(|_| AdvisoryError::invalid("standardId", "no such standard"))?;
    }
    if matches!(input.status, Some(s) if !matches!(s, RecStatus::Draft | RecStatus::Proposed)) {
        return Err(AdvisoryError::invalid(
            "status",
            "draft or proposed; the client's decision is recorded as a decision",
        ));
    }
    Ok(Clean {
        title: required("title", &input.title, 300)?,
        description: text("description", input.description.as_deref(), 10_000)?,
        category: text("category", input.category.as_deref(), 100)?,
        one_time,
        recurring,
        currency,
        quarter: check_quarter("targetQuarter", input.target_quarter.as_deref())?,
    })
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &RecommendationInput,
) -> AdvisoryResult<Recommendation> {
    let c = clean(&mut *conn, input).await?;
    let source = if input.standard_id.is_some() {
        Source::Standard
    } else if input.risk_id.is_some() {
        Source::Risk
    } else {
        Source::Manual
    };
    let id = huxley_core::new_id();
    let done = sqlx::query(
        "INSERT INTO adv_recommendations (id, org_id, initiative_id, title, description, category, source, standard_id, \
            risk_id, priority, one_time_cost, recurring_cost, currency, effort, target_quarter, status, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(input.initiative_id)
    .bind(&c.title)
    .bind(&c.description)
    .bind(&c.category)
    .bind(source)
    .bind(input.standard_id)
    .bind(input.risk_id)
    .bind(input.priority)
    .bind(c.one_time)
    .bind(c.recurring)
    .bind(&c.currency)
    .bind(input.effort)
    .bind(&c.quarter)
    .bind(input.status.unwrap_or(RecStatus::Draft))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await;
    if let Err(sqlx::Error::Database(e)) = &done
        && e.is_unique_violation()
    {
        return Err(AdvisoryError::Conflict(
            "there's already an open recommendation for that".into(),
        ));
    }
    done?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_recommendation.created")
            .org(input.org_id)
            .target("advisory_recommendation", id)
            .details(json!({ "title": c.title, "priority": input.priority })),
    )
    .await?;
    get(conn, id).await
}

/// Changes a recommendation. Once decided, only its grouping, quarter and
/// costs change; record a new decision to change the outcome.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &RecommendationInput,
) -> AdvisoryResult<Recommendation> {
    let before = get(&mut *conn, id).await?;
    if before.org_id != input.org_id {
        return Err(AdvisoryError::invalid(
            "orgId",
            "a recommendation stays with its client",
        ));
    }
    let c = clean(&mut *conn, input).await?;
    // Staff move it between draft and proposed; decisions stay decisions.
    let status = match input.status {
        Some(s) if matches!(before.status, RecStatus::Draft | RecStatus::Proposed) => s,
        _ => before.status,
    };
    sqlx::query(
        "UPDATE adv_recommendations SET initiative_id = $2, title = $3, description = $4, category = $5, \
            risk_id = $6, priority = $7, one_time_cost = $8, recurring_cost = $9, currency = $10, effort = $11, \
            target_quarter = $12, status = $13, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(input.initiative_id)
    .bind(&c.title)
    .bind(&c.description)
    .bind(&c.category)
    .bind(input.risk_id)
    .bind(input.priority)
    .bind(c.one_time)
    .bind(c.recurring)
    .bind(&c.currency)
    .bind(input.effort)
    .bind(&c.quarter)
    .bind(status)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_recommendation.updated")
            .org(before.org_id)
            .target("advisory_recommendation", id)
            .details(json!({ "title": c.title, "status": status })),
    )
    .await?;
    get(conn, id).await
}

pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> AdvisoryResult<()> {
    let r = get(&mut *conn, id).await?;
    if !matches!(r.status, RecStatus::Draft | RecStatus::Proposed) {
        return Err(AdvisoryError::Conflict(
            "the client has decided on it; it stays on the record".into(),
        ));
    }
    sqlx::query("DELETE FROM adv_recommendations WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_recommendation.deleted")
            .org(r.org_id)
            .target("advisory_recommendation", id)
            .details(json!({ "title": r.title })),
    )
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = RecommendationDecision)]
pub enum Decision {
    Approve,
    Defer,
    Decline,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = RecommendationDecisionInput)]
pub struct DecisionInput {
    pub decision: Decision,
    #[serde(default)]
    pub note: Option<String>,
    /// For a deferral: the quarter to look at it again.
    #[serde(default)]
    pub defer_to: Option<String>,
    /// Staff recording a decision made in a meeting: who at the client
    /// made it.
    #[serde(default)]
    pub on_behalf_of: Option<String>,
    /// The business review it was decided in.
    #[serde(default)]
    pub review_id: Option<Uuid>,
}

/// Who decided.
#[derive(Debug, Clone)]
pub enum Decider {
    /// Staff, recording it (in a review meeting, say).
    Staff { user_id: Option<Uuid>, name: String },
    /// The client's contact, in the portal.
    Contact { contact_id: Uuid, name: String },
}

/// Records the client's decision on a proposed (or deferred) one; a
/// decision can be changed until the work starts.
pub async fn decide(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    by: &Decider,
    input: &DecisionInput,
) -> AdvisoryResult<Recommendation> {
    let r = get(&mut *conn, id).await?;
    let started = r.opportunity_id.is_some() || r.project_id.is_some() || r.ticket_id.is_some();
    if r.status == RecStatus::Draft {
        return Err(AdvisoryError::Conflict(
            "propose it to the client first".into(),
        ));
    }
    if r.status == RecStatus::Done || started {
        return Err(AdvisoryError::Conflict("the work on it has started".into()));
    }
    if let Some(review) = input.review_id
        && crate::reviews::org_of(&mut *conn, review).await? != Some(r.org_id)
    {
        return Err(AdvisoryError::invalid(
            "reviewId",
            "a review of the same client",
        ));
    }
    let note = text("note", input.note.as_deref(), 4_000)?;
    let defer_to = check_quarter("deferTo", input.defer_to.as_deref())?;
    let status = match input.decision {
        Decision::Approve => RecStatus::Approved,
        Decision::Defer => RecStatus::Deferred,
        Decision::Decline => RecStatus::Declined,
    };
    let (user, contact, name) = match by {
        Decider::Staff { user_id, name } => {
            let who = text("onBehalfOf", input.on_behalf_of.as_deref(), 200)?;
            (
                *user_id,
                None,
                who.map_or_else(|| name.clone(), |w| format!("{w} (recorded by {name})")),
            )
        }
        Decider::Contact { contact_id, name } => (None, Some(*contact_id), name.clone()),
    };
    sqlx::query(
        "UPDATE adv_recommendations SET status = $2, decided_at = now(), decided_by_user_id = $3, \
            decided_by_contact_id = $4, decided_by_name = $5, decision_note = $6, \
            target_quarter = coalesce($7, target_quarter), decided_in_review_id = $8, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(user)
    .bind(contact)
    .bind(&name)
    .bind(&note)
    .bind(&defer_to)
    .bind(input.review_id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_recommendation.decided")
            .org(r.org_id)
            .target("advisory_recommendation", id)
            .details(json!({ "decision": input.decision, "by": name, "note": note })),
    )
    .await?;
    let after = get(&mut *conn, id).await?;
    let event = match input.decision {
        Decision::Approve => "recommendation.approved",
        Decision::Defer => "recommendation.deferred",
        Decision::Decline => "recommendation.declined",
    };
    emit(
        &mut *conn,
        event,
        &after,
        json!({ "by": name, "note": note }),
    )
    .await?;
    Ok(after)
}

async fn emit(
    conn: &mut PgConnection,
    kind: &'static str,
    r: &Recommendation,
    extra: Value,
) -> AdvisoryResult<()> {
    let mut payload = json!({
        "recommendationId": r.id, "title": r.title, "priority": r.priority, "status": r.status,
        "riskId": r.risk_id, "initiativeId": r.initiative_id,
        "oneTimeCost": r.one_time_cost.to_string(), "recurringCost": r.recurring_cost.to_string(),
        "currency": r.currency, "link": format!("/advisory/clients/{}/plan", r.org_id),
    });
    if let (Some(p), Value::Object(e)) = (payload.as_object_mut(), extra) {
        p.extend(e);
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: kind,
            org_id: Some(r.org_id),
            subject_type: "advisory_recommendation",
            subject_id: r.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

/// Marks a recommendation done (outside linked work, or after it).
pub async fn done(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<Recommendation> {
    let r = get(&mut *conn, id).await?;
    if r.status != RecStatus::Approved {
        return Err(AdvisoryError::Conflict(
            "only approved recommendations are done".into(),
        ));
    }
    sqlx::query("UPDATE adv_recommendations SET status = 'done', updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_recommendation.done")
            .org(r.org_id)
            .target("advisory_recommendation", id),
    )
    .await?;
    get(conn, id).await
}

/// What a recommendation (or initiative) was turned into.
#[derive(Debug, Clone, Copy)]
pub enum Work {
    Opportunity(Uuid),
    Project(Uuid),
    Ticket(Uuid),
}

/// Links approved recommendations to the work made from them.
pub async fn link_work(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ids: &[Uuid],
    work: Work,
) -> AdvisoryResult<()> {
    let (column, wid, kind) = match work {
        Work::Opportunity(w) => ("opportunity_id", w, "opportunity"),
        Work::Project(w) => ("project_id", w, "project"),
        Work::Ticket(w) => ("ticket_id", w, "ticket"),
    };
    for id in ids {
        let r = get(&mut *conn, *id).await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE adv_recommendations SET {column} = $2, updated_at = now() WHERE id = $1"
        )))
        .bind(id)
        .bind(wid)
        .execute(&mut *conn)
        .await?;
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("advisory_recommendation.converted")
                .org(r.org_id)
                .target("advisory_recommendation", *id)
                .details(json!({ "into": kind, "id": wid })),
        )
        .await?;
    }
    Ok(())
}

/// Drafts recommendations from the client's misaligned standards (their
/// remedy) and open risks without one. Returns how many it drafted.
pub async fn suggest(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
) -> AdvisoryResult<usize> {
    let from_standards = sqlx::query(
        "INSERT INTO adv_recommendations (id, org_id, title, description, category, source, standard_id, priority, created_by) \
         SELECT gen_random_uuid(), a.org_id, st.question, coalesce(st.remedy, st.why), st.category, 'standard', st.id, \
            st.priority, $2 \
         FROM adv_alignments a JOIN adv_standards st ON st.id = a.standard_id \
         WHERE a.org_id = $1 AND a.status = 'misaligned' AND st.active \
         ON CONFLICT DO NOTHING",
    )
    .bind(org)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    let from_risks = sqlx::query(
        "INSERT INTO adv_recommendations (id, org_id, title, description, category, source, risk_id, priority, created_by) \
         SELECT gen_random_uuid(), r.org_id, 'Reduce the risk: ' || r.title, coalesce(r.treatment_plan, r.description), \
            r.category, 'risk', r.id, 'high', $2 \
         FROM grc_risks r \
         WHERE r.org_id = $1 AND r.status IN ('identified', 'treating') AND coalesce(r.treatment, 'mitigate') = 'mitigate' \
         ON CONFLICT DO NOTHING",
    )
    .bind(org)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    let n = usize::try_from(from_standards + from_risks).unwrap_or(usize::MAX);
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_recommendation.suggested")
            .org(org)
            .details(json!({ "fromStandards": from_standards, "fromRisks": from_risks })),
    )
    .await?;
    Ok(n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = InitiativeStatus)]
pub enum InitiativeStatus {
    Proposed,
    Approved,
    InProgress,
    Done,
    Deferred,
    Declined,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Initiative {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub title: String,
    pub description: Option<String>,
    pub status: InitiativeStatus,
    pub start_quarter: Option<String>,
    pub end_quarter: Option<String>,
    pub depends_on: Vec<Uuid>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    pub opportunity_id: Option<Uuid>,
    pub opportunity_status: Option<String>,
    pub project_id: Option<Uuid>,
    pub project_status: Option<String>,
    pub recommendations: i64,
    pub approved: i64,
    #[schema(value_type = String)]
    pub one_time_cost: Decimal,
    #[schema(value_type = String)]
    pub recurring_cost: Decimal,
}

const INITIATIVES: &str = "SELECT i.id, i.org_id, o.name AS org_name, i.title, i.description, i.status, i.start_quarter, \
        i.end_quarter, i.depends_on, i.owner_id, u.display_name AS owner_name, i.opportunity_id, op.status AS opportunity_status, \
        i.project_id, pj.status AS project_status, \
        (SELECT count(*) FROM adv_recommendations r WHERE r.initiative_id = i.id AND r.status <> 'declined') AS recommendations, \
        (SELECT count(*) FROM adv_recommendations r WHERE r.initiative_id = i.id AND r.status IN ('approved', 'done')) AS approved, \
        coalesce((SELECT sum(r.one_time_cost) FROM adv_recommendations r WHERE r.initiative_id = i.id AND r.status <> 'declined'), 0) AS one_time_cost, \
        coalesce((SELECT sum(r.recurring_cost) FROM adv_recommendations r WHERE r.initiative_id = i.id AND r.status <> 'declined'), 0) AS recurring_cost \
     FROM adv_initiatives i JOIN organizations o ON o.id = i.org_id LEFT JOIN users u ON u.id = i.owner_id \
       LEFT JOIN sales_opportunities op ON op.id = i.opportunity_id LEFT JOIN prj_projects pj ON pj.id = i.project_id";

pub async fn initiatives(
    conn: &mut PgConnection,
    org: Option<Uuid>,
) -> AdvisoryResult<Vec<Initiative>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{INITIATIVES} WHERE ($1::uuid IS NULL OR i.org_id = $1) ORDER BY i.start_quarter NULLS LAST, lower(i.title) LIMIT 500"
    )))
    .bind(org)
    .fetch_all(conn)
    .await?)
}

pub async fn initiative(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Initiative> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{INITIATIVES} WHERE i.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(AdvisoryError::NotFound)
}

pub async fn initiative_org(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM adv_initiatives WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InitiativeInput {
    pub org_id: Uuid,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: Option<InitiativeStatus>,
    #[serde(default)]
    pub start_quarter: Option<String>,
    #[serde(default)]
    pub end_quarter: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<Uuid>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
}

pub async fn save_initiative(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Option<Uuid>,
    input: &InitiativeInput,
) -> AdvisoryResult<Initiative> {
    let title = required("title", &input.title, 200)?;
    let description = text("description", input.description.as_deref(), 10_000)?;
    let start = check_quarter("startQuarter", input.start_quarter.as_deref())?;
    let end = check_quarter("endQuarter", input.end_quarter.as_deref())?;
    if end.is_some() && start.is_none() {
        return Err(AdvisoryError::invalid(
            "startQuarter",
            "give a start with an end",
        ));
    }
    if let (Some(s), Some(e)) = (&start, &end)
        && e < s
    {
        return Err(AdvisoryError::invalid(
            "endQuarter",
            "at or after the start",
        ));
    }
    let known: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM adv_initiatives WHERE id = ANY($1) AND org_id = $2",
    )
    .bind(&input.depends_on)
    .bind(input.org_id)
    .fetch_one(&mut *conn)
    .await?;
    if usize::try_from(known).unwrap_or(0) != input.depends_on.len()
        || id.is_some_and(|i| input.depends_on.contains(&i))
    {
        return Err(AdvisoryError::invalid(
            "dependsOn",
            "other initiatives of the same client",
        ));
    }
    let before = match id {
        Some(i) => {
            let b = initiative(&mut *conn, i).await?;
            if b.org_id != input.org_id {
                return Err(AdvisoryError::invalid(
                    "orgId",
                    "an initiative stays with its client",
                ));
            }
            Some(b)
        }
        None => None,
    };
    let id = id.unwrap_or_else(huxley_core::new_id);
    let status = input
        .status
        .or(before.as_ref().map(|b| b.status))
        .unwrap_or(InitiativeStatus::Proposed);
    sqlx::query(
        "INSERT INTO adv_initiatives (id, org_id, title, description, status, start_quarter, end_quarter, depends_on, \
            owner_id, created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         ON CONFLICT (id) DO UPDATE SET title = EXCLUDED.title, description = EXCLUDED.description, \
            status = EXCLUDED.status, start_quarter = EXCLUDED.start_quarter, end_quarter = EXCLUDED.end_quarter, \
            depends_on = EXCLUDED.depends_on, owner_id = EXCLUDED.owner_id, updated_at = now()",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(&title)
    .bind(&description)
    .bind(status)
    .bind(&start)
    .bind(&end)
    .bind(&input.depends_on)
    .bind(input.owner_id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_initiative.saved")
            .org(input.org_id)
            .target("advisory_initiative", id)
            .details(json!({ "title": title, "status": status, "start": start, "end": end })),
    )
    .await?;
    let after = initiative(&mut *conn, id).await?;
    if before.is_some_and(|b| b.status != after.status) {
        initiative_changed(&mut *conn, &after).await?;
    }
    Ok(after)
}

async fn initiative_changed(conn: &mut PgConnection, i: &Initiative) -> AdvisoryResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "initiative.status_changed",
            org_id: Some(i.org_id),
            subject_type: "advisory_initiative",
            subject_id: i.id,
            payload: json!({ "initiativeId": i.id, "title": i.title, "status": i.status,
                "link": format!("/advisory/clients/{}/plan", i.org_id) }),
        },
    )
    .await?;
    Ok(())
}

/// Links an initiative to the work made from it, and starts it.
pub async fn link_initiative(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    work: Work,
) -> AdvisoryResult<Initiative> {
    let (column, wid) = match work {
        Work::Opportunity(w) => ("opportunity_id", w),
        Work::Project(w) => ("project_id", w),
        Work::Ticket(_) => {
            return Err(AdvisoryError::invalid(
                "into",
                "an opportunity or a project",
            ));
        }
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE adv_initiatives SET {column} = $2, status = 'in_progress', updated_at = now() WHERE id = $1"
    )))
    .bind(id)
    .bind(wid)
    .execute(&mut *conn)
    .await?;
    let i = initiative(&mut *conn, id).await?;
    let recs: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM adv_recommendations WHERE initiative_id = $1 AND status = 'approved'",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    link_work(&mut *conn, ctx, &recs, work).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_initiative.converted")
            .org(i.org_id)
            .target("advisory_initiative", id)
            .details(json!({ "into": column, "id": wid })),
    )
    .await?;
    initiative_changed(&mut *conn, &i).await?;
    Ok(i)
}

pub async fn delete_initiative(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<()> {
    let i = initiative(&mut *conn, id).await?;
    sqlx::query("UPDATE adv_initiatives SET depends_on = array_remove(depends_on, $1) WHERE $1 = ANY (depends_on)")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM adv_initiatives WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_initiative.deleted")
            .org(i.org_id)
            .target("advisory_initiative", id)
            .details(json!({ "title": i.title })),
    )
    .await?;
    Ok(())
}

/// A quarter on the roadmap: its initiatives and the recommendations not
/// in one, with what they cost.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoadmapQuarter {
    pub quarter: String,
    /// Initiatives running in it (start to end).
    pub initiatives: Vec<Uuid>,
    /// Recommendations targeted at it outside an initiative.
    pub recommendations: Vec<Uuid>,
    #[schema(value_type = String)]
    pub one_time_cost: Decimal,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Roadmap {
    pub quarters: Vec<RoadmapQuarter>,
    pub initiatives: Vec<Initiative>,
    pub recommendations: Vec<Recommendation>,
    /// Neither planned in a quarter nor in a planned initiative.
    pub unscheduled: Vec<Uuid>,
}

/// The client's roadmap: `count` quarters from `from` (default this one).
pub async fn roadmap(
    conn: &mut PgConnection,
    org: Uuid,
    from: Option<&str>,
    count: usize,
    portal: bool,
) -> AdvisoryResult<Roadmap> {
    let from = check_quarter("from", from)?
        .unwrap_or_else(|| quarter_of(OffsetDateTime::now_utc().date()));
    let qs = quarters(&from, count.clamp(1, 20));
    let mut inits = initiatives(&mut *conn, Some(org)).await?;
    inits.retain(|i| i.status != InitiativeStatus::Declined);
    let mut recs = list(
        &mut *conn,
        &RecommendationFilter {
            org_id: Some(org),
            ..RecommendationFilter::default()
        },
    )
    .await?;
    if portal {
        recs.retain(|r| r.status != RecStatus::Draft);
    }
    let mut out = Vec::new();
    for q in &qs {
        let running: Vec<&Initiative> = inits
            .iter()
            .filter(|i| {
                i.start_quarter.as_deref().is_some_and(|s| {
                    s <= q.as_str() && i.end_quarter.as_deref().unwrap_or(s) >= q.as_str()
                })
            })
            .collect();
        let loose: Vec<&Recommendation> = recs
            .iter()
            .filter(|r| {
                r.initiative_id.is_none() && r.target_quarter.as_deref() == Some(q.as_str())
            })
            .collect();
        // One-time costs land in an initiative's first quarter.
        let cost = running
            .iter()
            .filter(|i| i.start_quarter.as_deref() == Some(q.as_str()))
            .map(|i| i.one_time_cost)
            .sum::<Decimal>()
            + loose.iter().map(|r| r.one_time_cost).sum::<Decimal>();
        out.push(RoadmapQuarter {
            quarter: q.clone(),
            initiatives: running.iter().map(|i| i.id).collect(),
            recommendations: loose.iter().map(|r| r.id).collect(),
            one_time_cost: cost,
        });
    }
    let unscheduled = recs
        .iter()
        .filter(|r| {
            r.target_quarter.is_none()
                && r.initiative_id
                    .is_none_or(|i| inits.iter().any(|x| x.id == i && x.start_quarter.is_none()))
        })
        .map(|r| r.id)
        .collect();
    Ok(Roadmap {
        quarters: out,
        initiatives: inits,
        recommendations: recs,
        unscheduled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarters_roll_over_years() {
        assert_eq!(
            quarters("2026-Q3", 4),
            ["2026-Q3", "2026-Q4", "2027-Q1", "2027-Q2"]
        );
        assert_eq!(quarter_of(time::macros::date!(2027 - 05 - 01)), "2027-Q2");
        assert!(check_quarter("q", Some("2027-Q5")).is_err());
        assert!(check_quarter("q", Some("27-Q1")).is_err());
        assert_eq!(
            check_quarter("q", Some(" 2027-Q1 ")).unwrap().as_deref(),
            Some("2027-Q1")
        );
        assert_eq!(check_quarter("q", Some("")).unwrap(), None);
    }
}
