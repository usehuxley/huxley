//! Business reviews (ADR-111): QBRs, EBRs and security reviews.
//!
//! - **Templates** list the sections a review has, per audience; three
//!   ship (QBR, EBR, security review). **Cadences** say how often each
//!   tier gets each template; `core.advisory.reviews_due` creates the next
//!   review ahead of time and raises `review.due`.
//! - A review is **assembled** from live data for its period into a
//!   snapshot (service, health, alignment, security, the roadmap and
//!   budget, what's for decision, action items), refreshed while it's
//!   prepared, and **frozen** when it's delivered (`review.delivered`).
//! - **Attendees**, notes, decisions on recommendations, and **action
//!   items** (the MSP's or the client's) are kept with it. Open action
//!   items carry into the next review; overdue ones raise
//!   `action_item.overdue` once.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Date, Duration, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::date;
use crate::{AdvisoryError, AdvisoryResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = ReviewAudience)]
pub enum Audience {
    Qbr,
    Ebr,
    Security,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = ReviewSectionKind)]
pub enum SectionKind {
    /// The executive summary and talking points.
    Summary,
    /// Tickets, SLA and satisfaction in the period.
    Service,
    Health,
    Alignment,
    /// Compliance posture, top risks and acceptances.
    Security,
    /// Initiatives, what was done, and the budget ahead.
    Roadmap,
    /// Recommendations waiting for the client's decision.
    Recommendations,
    /// Action items open and done.
    Actions,
    /// The template's own text.
    Text,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ReviewTemplateSection)]
pub struct Section {
    pub kind: SectionKind,
    pub title: String,
    /// For text sections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ReviewTemplate {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub audience: Audience,
    pub description: Option<String>,
    #[sqlx(json)]
    pub sections: Vec<Section>,
    pub active: bool,
}

pub async fn templates(conn: &mut PgConnection) -> AdvisoryResult<Vec<ReviewTemplate>> {
    Ok(sqlx::query_as(
        "SELECT id, key, name, audience, description, sections, active FROM adv_review_templates ORDER BY audience, lower(name)",
    )
    .fetch_all(conn)
    .await?)
}

pub async fn template(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<ReviewTemplate> {
    sqlx::query_as(
        "SELECT id, key, name, audience, description, sections, active FROM adv_review_templates WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(AdvisoryError::NotFound)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ReviewTemplateInput)]
pub struct TemplateInput {
    /// New templates only.
    #[serde(default)]
    pub key: Option<String>,
    pub name: String,
    pub audience: Audience,
    #[serde(default)]
    pub description: Option<String>,
    pub sections: Vec<Section>,
    #[serde(default)]
    pub active: Option<bool>,
}

/// Adds a template, or (with `id`) changes one.
#[allow(clippy::single_match_else)] // adding and changing read better side by side
pub async fn save_template(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Option<Uuid>,
    input: &TemplateInput,
) -> AdvisoryResult<ReviewTemplate> {
    let name = required("name", &input.name, 100)?;
    let description = text("description", input.description.as_deref(), 2_000)?;
    if input.sections.is_empty() || input.sections.len() > 30 {
        return Err(AdvisoryError::invalid("sections", "1 to 30 sections"));
    }
    let mut sections = Vec::new();
    for s in &input.sections {
        sections.push(Section {
            kind: s.kind,
            title: required("sections", &s.title, 120)?,
            body: text("sections", s.body.as_deref(), 20_000)?,
        });
    }
    let id = match id {
        Some(id) => {
            let done = sqlx::query(
                "UPDATE adv_review_templates SET name = $2, audience = $3, description = $4, sections = $5, \
                    active = coalesce($6, active), updated_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(&name)
            .bind(input.audience)
            .bind(&description)
            .bind(json!(sections))
            .bind(input.active)
            .execute(&mut *conn)
            .await?;
            if done.rows_affected() == 0 {
                return Err(AdvisoryError::NotFound);
            }
            id
        }
        None => {
            let key = input
                .key
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            if key.is_empty()
                || key.len() > 100
                || !key.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
                })
            {
                return Err(AdvisoryError::invalid(
                    "key",
                    "lowercase letters, digits, '.', '_' and '-'",
                ));
            }
            let id = huxley_core::new_id();
            let done = sqlx::query(
                "INSERT INTO adv_review_templates (id, key, name, audience, description, sections, active) \
                 VALUES ($1, $2, $3, $4, $5, $6, coalesce($7, true))",
            )
            .bind(id)
            .bind(&key)
            .bind(&name)
            .bind(input.audience)
            .bind(&description)
            .bind(json!(sections))
            .bind(input.active)
            .execute(&mut *conn)
            .await;
            if let Err(sqlx::Error::Database(e)) = &done
                && e.is_unique_violation()
            {
                return Err(AdvisoryError::invalid(
                    "key",
                    "another template has that key",
                ));
            }
            done?;
            id
        }
    };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_review_template.saved")
            .target("advisory_review_template", id)
            .details(json!({ "name": name, "sections": sections.len() })),
    )
    .await?;
    template(conn, id).await
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Cadence {
    pub tier_id: Uuid,
    pub tier_name: String,
    pub template_id: Uuid,
    pub template_name: String,
    pub every_months: i32,
    pub lead_days: i32,
}

pub async fn cadences(conn: &mut PgConnection) -> AdvisoryResult<Vec<Cadence>> {
    Ok(sqlx::query_as(
        "SELECT c.tier_id, t.name AS tier_name, c.template_id, r.name AS template_name, c.every_months, c.lead_days \
         FROM adv_tier_cadences c JOIN adv_tiers t ON t.id = c.tier_id JOIN adv_review_templates r ON r.id = c.template_id \
         ORDER BY t.position, lower(t.name), lower(r.name)",
    )
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CadenceInput {
    pub tier_id: Uuid,
    pub template_id: Uuid,
    /// None removes it.
    #[serde(default)]
    pub every_months: Option<i32>,
    #[serde(default)]
    pub lead_days: Option<i32>,
}

pub async fn set_cadence(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &CadenceInput,
) -> AdvisoryResult<Vec<Cadence>> {
    match input.every_months {
        None => {
            sqlx::query("DELETE FROM adv_tier_cadences WHERE tier_id = $1 AND template_id = $2")
                .bind(input.tier_id)
                .bind(input.template_id)
                .execute(&mut *conn)
                .await?;
        }
        Some(m) => {
            if !(1..=24).contains(&m) {
                return Err(AdvisoryError::invalid("everyMonths", "1 to 24 months"));
            }
            let lead = input.lead_days.unwrap_or(21);
            if !(0..=90).contains(&lead) {
                return Err(AdvisoryError::invalid("leadDays", "0 to 90 days"));
            }
            let done = sqlx::query(
                "INSERT INTO adv_tier_cadences (tier_id, template_id, every_months, lead_days) \
                 SELECT t.id, r.id, $3, $4 FROM adv_tiers t, adv_review_templates r WHERE t.id = $1 AND r.id = $2 \
                 ON CONFLICT (tier_id, template_id) DO UPDATE SET every_months = EXCLUDED.every_months, \
                    lead_days = EXCLUDED.lead_days",
            )
            .bind(input.tier_id)
            .bind(input.template_id)
            .bind(m)
            .bind(lead)
            .execute(&mut *conn)
            .await?;
            if done.rows_affected() == 0 {
                return Err(AdvisoryError::invalid("tierId", "no such tier or template"));
            }
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_cadence.set")
            .target("advisory_tier", input.tier_id)
            .details(json!({ "templateId": input.template_id, "everyMonths": input.every_months })),
    )
    .await?;
    cadences(conn).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = BusinessReviewStatus)]
pub enum Status {
    Preparing,
    Ready,
    Delivered,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct BusinessReview {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub template_id: Uuid,
    pub template_name: String,
    pub audience: Audience,
    pub title: String,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub period_start: Date,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub period_end: Date,
    pub status: Status,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub meeting_at: Option<OffsetDateTime>,
    pub location: Option<String>,
    pub summary: Option<String>,
    pub talking_points: Option<String>,
    pub notes: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub assembled_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub delivered_at: Option<OffsetDateTime>,
    pub shared: bool,
}

const REVIEWS: &str = "SELECT b.id, b.org_id, o.name AS org_name, b.template_id, t.name AS template_name, t.audience, b.title, \
        b.period_start, b.period_end, b.status, b.owner_id, u.display_name AS owner_name, b.due_on, b.meeting_at, b.location, \
        b.summary, b.talking_points, b.notes, b.assembled_at, b.delivered_at, b.shared \
     FROM adv_business_reviews b JOIN organizations o ON o.id = b.org_id JOIN adv_review_templates t ON t.id = b.template_id \
       LEFT JOIN users u ON u.id = b.owner_id";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ReviewFilter {
    pub org_id: Option<Uuid>,
    pub owner_id: Option<Uuid>,
    /// Only those being prepared or ready.
    #[serde(default)]
    pub upcoming: bool,
    /// Searches the title and the client's name.
    pub q: Option<String>,
}

pub async fn list(
    conn: &mut PgConnection,
    f: &ReviewFilter,
) -> AdvisoryResult<Vec<BusinessReview>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{REVIEWS} WHERE ($1::uuid IS NULL OR b.org_id = $1) AND ($2::uuid IS NULL OR b.owner_id = $2) \
           AND (NOT $3 OR b.status IN ('preparing', 'ready')) \
           AND ($4::text IS NULL OR b.title ILIKE $4 OR o.name ILIKE $4) \
         ORDER BY b.status IN ('preparing', 'ready') DESC, coalesce(b.meeting_at::date, b.due_on, b.period_end) DESC LIMIT 500"
    )))
    .bind(f.org_id)
    .bind(f.owner_id)
    .bind(f.upcoming)
    .bind(crate::search_pattern(f.q.as_deref()))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<BusinessReview> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{REVIEWS} WHERE b.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdvisoryError::NotFound)
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM adv_business_reviews WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

/// The snapshot as shown: each of the template's sections with its data.
pub async fn snapshot(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Value> {
    sqlx::query_scalar("SELECT snapshot FROM adv_business_reviews WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdvisoryError::NotFound)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewReview {
    pub org_id: Uuid,
    pub template_id: Uuid,
    #[serde(default)]
    pub title: Option<String>,
    /// Default: the template's cadence (or three months) up to today.
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub period_start: Option<Date>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub period_end: Option<Date>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
}

fn months_back(d: Date, months: i32) -> Date {
    let total = d.year() * 12 + i32::from(u8::from(d.month())) - 1 - months;
    let (y, m) = (
        total.div_euclid(12),
        u8::try_from(total.rem_euclid(12) + 1).unwrap_or(1),
    );
    let month = time::Month::try_from(m).unwrap_or(time::Month::January);
    Date::from_calendar_date(y, month, d.day().min(28)).unwrap_or(d)
}

/// Starts preparing a review and assembles it.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &NewReview,
    reach: crate::budget::Reach,
) -> AdvisoryResult<BusinessReview> {
    let t = template(&mut *conn, input.template_id).await?;
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organizations WHERE id = $1 AND kind = 'client')",
    )
    .bind(input.org_id)
    .fetch_one(&mut *conn)
    .await?;
    if !ok {
        return Err(AdvisoryError::NotFound);
    }
    let today = OffsetDateTime::now_utc().date();
    let months: Option<i32> = sqlx::query_scalar(
        "SELECT c.every_months FROM adv_tier_cadences c JOIN adv_profiles p ON p.tier_id = c.tier_id \
         WHERE p.org_id = $1 AND c.template_id = $2",
    )
    .bind(input.org_id)
    .bind(t.id)
    .fetch_optional(&mut *conn)
    .await?;
    let end = input.period_end.unwrap_or(today);
    let start = input
        .period_start
        .unwrap_or_else(|| months_back(end, months.unwrap_or(3)));
    if start > end {
        return Err(AdvisoryError::invalid(
            "periodStart",
            "on or before the end",
        ));
    }
    let title = match &input.title {
        Some(s) => required("title", s, 200)?,
        None => format!(
            "{} {}",
            t.name,
            crate::plans::quarter_of(end).replace('-', " ")
        ),
    };
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO adv_business_reviews (id, org_id, template_id, title, period_start, period_end, owner_id, due_on, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(t.id)
    .bind(&title)
    .bind(start)
    .bind(end)
    .bind(input.owner_id)
    .bind(input.due_on)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.created")
            .org(input.org_id)
            .target("advisory_business_review", id)
            .details(json!({ "title": title, "template": t.key })),
    )
    .await?;
    assemble(&mut *conn, ctx, id, reach).await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewChanges {
    pub title: String,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub period_start: Date,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub period_end: Date,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub meeting_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub talking_points: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default = "yes")]
    pub shared: bool,
}

const fn yes() -> bool {
    true
}

/// Changes a review. Once delivered, only its notes and sharing change.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ReviewChanges,
) -> AdvisoryResult<BusinessReview> {
    let before = get(&mut *conn, id).await?;
    let notes = text("notes", input.notes.as_deref(), 50_000)?;
    if matches!(before.status, Status::Delivered | Status::Cancelled) {
        sqlx::query("UPDATE adv_business_reviews SET notes = $2, shared = $3, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(&notes)
            .bind(input.shared)
            .execute(&mut *conn)
            .await?;
    } else {
        if input.period_start > input.period_end {
            return Err(AdvisoryError::invalid(
                "periodStart",
                "on or before the end",
            ));
        }
        sqlx::query(
            "UPDATE adv_business_reviews SET title = $2, period_start = $3, period_end = $4, owner_id = $5, due_on = $6, \
                meeting_at = $7, location = $8, summary = $9, talking_points = $10, notes = $11, shared = $12, \
                updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(required("title", &input.title, 200)?)
        .bind(input.period_start)
        .bind(input.period_end)
        .bind(input.owner_id)
        .bind(input.due_on)
        .bind(input.meeting_at)
        .bind(text("location", input.location.as_deref(), 500)?)
        .bind(text("summary", input.summary.as_deref(), 20_000)?)
        .bind(text("talkingPoints", input.talking_points.as_deref(), 20_000)?)
        .bind(&notes)
        .bind(input.shared)
        .execute(&mut *conn)
        .await?;
        if before.meeting_at != input.meeting_at && input.meeting_at.is_some() {
            let after = get(&mut *conn, id).await?;
            emit(&mut *conn, "review.scheduled", &after, json!({})).await?;
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.updated")
            .org(before.org_id)
            .target("advisory_business_review", id),
    )
    .await?;
    get(conn, id).await
}

async fn emit(
    conn: &mut PgConnection,
    kind: &'static str,
    r: &BusinessReview,
    extra: Value,
) -> AdvisoryResult<()> {
    let mut payload = json!({
        "reviewId": r.id, "title": r.title, "template": r.template_name, "audience": r.audience,
        "ownerId": r.owner_id, "dueOn": r.due_on.map(|d| d.to_string()),
        "meetingAt": r.meeting_at.and_then(|m| m.format(&time::format_description::well_known::Rfc3339).ok()),
        "link": format!("/advisory/business-reviews/{}", r.id),
    });
    if let (Some(p), Value::Object(e)) = (payload.as_object_mut(), extra) {
        p.extend(e);
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: kind,
            org_id: Some(r.org_id),
            subject_type: "advisory_business_review",
            subject_id: r.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

/// Assembles the review's snapshot from live data (not once delivered).
/// Sections drawing on modules outside `reach` (what the person assembling
/// it may read) are left out, marked `{"restricted": true}`.
#[allow(clippy::too_many_lines)] // one query per section, in order
pub async fn assemble(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reach: crate::budget::Reach,
) -> AdvisoryResult<Value> {
    let r = get(&mut *conn, id).await?;
    if matches!(r.status, Status::Delivered | Status::Cancelled) {
        return Err(AdvisoryError::Conflict(
            "a delivered review stays as it was delivered".into(),
        ));
    }
    let t = template(&mut *conn, r.template_id).await?;
    let (org, from, to) = (
        r.org_id,
        r.period_start.midnight().assume_utc(),
        (r.period_end + Duration::days(1)).midnight().assume_utc(),
    );
    let mut sections = Vec::new();
    for s in &t.sections {
        let data = match s.kind {
            SectionKind::Service if !reach.tickets => json!({ "restricted": true }),
            SectionKind::Health if !reach.health => json!({ "restricted": true }),
            SectionKind::Security if !reach.compliance => json!({ "restricted": true }),
            SectionKind::Summary => json!({}),
            SectionKind::Text => json!({ "body": s.body }),
            SectionKind::Service => {
                let (opened, resolved): (i64, i64) = sqlx::query_as(
                    "SELECT count(*) FILTER (WHERE created_at >= $2 AND created_at < $3), \
                        count(*) FILTER (WHERE resolved_at >= $2 AND resolved_at < $3) FROM sd_tickets WHERE org_id = $1",
                )
                .bind(org)
                .bind(from)
                .bind(to)
                .fetch_one(&mut *conn)
                .await?;
                let (missed, with_sla): (i64, i64) = sqlx::query_as(
                    "SELECT count(*) FILTER (WHERE l.response_breached_at IS NOT NULL OR l.resolution_breached_at IS NOT NULL), \
                        count(*) FROM sd_ticket_sla l JOIN sd_tickets t ON t.id = l.ticket_id \
                     WHERE t.org_id = $1 AND t.created_at >= $2 AND t.created_at < $3",
                )
                .bind(org)
                .bind(from)
                .bind(to)
                .fetch_one(&mut *conn)
                .await?;
                let (satisfied, answers): (i64, i64) = sqlx::query_as(
                    "SELECT count(*) FILTER (WHERE (scale = 'thumbs' AND rating = 5) OR (scale = 'five' AND rating >= 4)), count(*) \
                     FROM cx_surveys WHERE org_id = $1 AND responded_at >= $2 AND responded_at < $3",
                )
                .bind(org)
                .bind(from)
                .bind(to)
                .fetch_one(&mut *conn)
                .await?;
                let by_type: Vec<(String, i64)> = sqlx::query_as(
                    "SELECT ty.name, count(*) FROM sd_tickets t JOIN sd_ticket_types ty ON ty.id = t.type_id \
                     WHERE t.org_id = $1 AND t.created_at >= $2 AND t.created_at < $3 GROUP BY ty.name ORDER BY count(*) DESC LIMIT 5",
                )
                .bind(org)
                .bind(from)
                .bind(to)
                .fetch_all(&mut *conn)
                .await?;
                let top: Vec<(String, i64)> = sqlx::query_as(
                    "SELECT lower(btrim(title)), count(*) FROM sd_tickets WHERE org_id = $1 AND created_at >= $2 AND created_at < $3 \
                     GROUP BY lower(btrim(title)) HAVING count(*) > 1 ORDER BY count(*) DESC LIMIT 5",
                )
                .bind(org)
                .bind(from)
                .bind(to)
                .fetch_all(&mut *conn)
                .await?;
                #[allow(clippy::cast_precision_loss)]
                let pct =
                    |n: i64, d: i64| (d > 0).then(|| (n as f64 * 1000.0 / d as f64).round() / 10.0);
                json!({
                    "opened": opened, "resolved": resolved,
                    "slaMet": pct(with_sla - missed, with_sla), "slaTickets": with_sla,
                    "satisfied": pct(satisfied, answers), "surveyAnswers": answers,
                    "byType": by_type.iter().map(|(n, c)| json!({ "name": n, "count": c })).collect::<Vec<_>>(),
                    "repeated": top.iter().map(|(n, c)| json!({ "title": n, "count": c })).collect::<Vec<_>>(),
                })
            }
            SectionKind::Health => {
                let now: Option<(Date, Option<i16>, Value)> = sqlx::query_as(
                    "SELECT computed_on, score, reasons FROM cx_health WHERE org_id = $1 AND computed_on <= $2 \
                     ORDER BY computed_on DESC LIMIT 1",
                )
                .bind(org)
                .bind(r.period_end)
                .fetch_optional(&mut *conn)
                .await?;
                let before: Option<Option<i16>> = sqlx::query_scalar(
                    "SELECT score FROM cx_health WHERE org_id = $1 AND computed_on <= $2 ORDER BY computed_on DESC LIMIT 1",
                )
                .bind(org)
                .bind(r.period_start)
                .fetch_optional(&mut *conn)
                .await?;
                json!({
                    "score": now.as_ref().and_then(|n| n.1), "asOf": now.as_ref().map(|n| n.0.to_string()),
                    "reasons": now.map(|n| n.2).unwrap_or(json!([])), "before": before.flatten(),
                })
            }
            SectionKind::Alignment => {
                let s = crate::alignment::score(&mut *conn, org).await?;
                let before: Option<Option<f64>> = sqlx::query_scalar(
                    "SELECT score::float8 FROM adv_alignment_scores WHERE org_id = $1 AND day <= $2 ORDER BY day DESC LIMIT 1",
                )
                .bind(org)
                .bind(r.period_start)
                .fetch_optional(&mut *conn)
                .await?;
                let mut misaligned: Vec<_> = crate::alignment::for_client(&mut *conn, org)
                    .await?
                    .into_iter()
                    .filter(|a| a.status == crate::alignment::Status::Misaligned)
                    .collect();
                misaligned.sort_by(|a, b| b.priority.weight().total_cmp(&a.priority.weight()));
                json!({
                    "score": s.score, "before": before.flatten(), "categories": s.categories,
                    "misaligned": misaligned.iter().take(10).map(|a| json!({
                        "question": a.question, "category": a.category, "priority": a.priority, "remedy": a.remedy,
                    })).collect::<Vec<_>>(),
                })
            }
            SectionKind::Security => {
                let programs = huxley_grc::programs::list(
                    &mut *conn,
                    &huxley_grc::programs::ProgramFilter {
                        org_id: Some(org),
                        archived: false,
                        ..Default::default()
                    },
                )
                .await
                .unwrap_or_default();
                let risks = huxley_grc::risks::list(
                    &mut *conn,
                    &huxley_grc::risks::RiskFilter {
                        org_id: Some(org),
                        ..Default::default()
                    },
                )
                .await
                .unwrap_or_default();
                let accepted = risks
                    .iter()
                    .filter(|r| r.status == huxley_grc::risks::Status::Accepted)
                    .count();
                json!({
                    "programs": programs.iter().map(|p| json!({
                        "name": p.name,
                        "frameworks": p.frameworks.iter().map(|f| json!({
                            "name": f.framework_name, "version": f.version, "score": f.posture.score,
                            "met": f.posture.met, "applicable": f.posture.applicable,
                        })).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                    "openRisks": risks.len(), "accepted": accepted,
                    "overAppetite": risks.iter().filter(|r| r.over_appetite).count(),
                    "topRisks": risks.iter().take(5).map(|r| json!({
                        "title": r.title, "score": r.current.value, "band": r.current.band, "treatment": r.treatment,
                    })).collect::<Vec<_>>(),
                })
            }
            SectionKind::Roadmap => {
                let inits = crate::plans::initiatives(&mut *conn, Some(org)).await?;
                let done: Vec<(String,)> = sqlx::query_as(
                    "SELECT title FROM adv_recommendations WHERE org_id = $1 AND status = 'done' \
                       AND updated_at >= $2 AND updated_at < $3 ORDER BY updated_at",
                )
                .bind(org)
                .bind(from)
                .bind(to)
                .fetch_all(&mut *conn)
                .await?;
                let b = crate::budget::budget(&mut *conn, org, None, 1, reach).await?;
                let total = |v: &[rust_decimal::Decimal]| {
                    v.iter()
                        .copied()
                        .sum::<rust_decimal::Decimal>()
                        .round_dp(0)
                        .to_string()
                };
                json!({
                    "initiatives": inits.iter().filter(|i| i.status != crate::plans::InitiativeStatus::Declined).map(|i| json!({
                        "title": i.title, "status": i.status, "start": i.start_quarter, "end": i.end_quarter,
                        "oneTimeCost": i.one_time_cost.round_dp(0).to_string(),
                    })).collect::<Vec<_>>(),
                    "done": done.into_iter().map(|d| d.0).collect::<Vec<_>>(),
                    "budget": { "currency": b.currency, "quarters": b.quarters, "minimum": total(&b.minimum),
                        "recommended": total(&b.recommended) },
                })
            }
            SectionKind::Recommendations => {
                let recs = crate::plans::list(
                    &mut *conn,
                    &crate::plans::RecommendationFilter {
                        org_id: Some(org),
                        ..Default::default()
                    },
                )
                .await?;
                json!({
                    "items": recs.iter().filter(|r| matches!(r.status, crate::plans::RecStatus::Proposed | crate::plans::RecStatus::Deferred)).map(|r| json!({
                        "id": r.id, "title": r.title, "description": r.description, "priority": r.priority,
                        "oneTimeCost": r.one_time_cost.round_dp(0).to_string(), "recurringCost": r.recurring_cost.round_dp(0).to_string(),
                        "currency": r.currency, "quarter": r.target_quarter, "status": r.status,
                    })).collect::<Vec<_>>(),
                })
            }
            SectionKind::Actions => {
                let open = actions(
                    &mut *conn,
                    &ActionFilter {
                        org_id: Some(org),
                        open: true,
                        ..Default::default()
                    },
                )
                .await?;
                let done: Vec<(String,)> = sqlx::query_as(
                    "SELECT title FROM adv_action_items WHERE org_id = $1 AND status = 'done' AND done_at >= $2 AND done_at < $3",
                )
                .bind(org)
                .bind(from)
                .bind(to)
                .fetch_all(&mut *conn)
                .await?;
                json!({ "open": open, "done": done.into_iter().map(|d| d.0).collect::<Vec<_>>() })
            }
        };
        sections.push(json!({ "kind": s.kind, "title": s.title, "data": data }));
    }
    let snapshot = json!({ "sections": sections });
    sqlx::query("UPDATE adv_business_reviews SET snapshot = $2, assembled_at = now(), updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(&snapshot)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.assembled")
            .org(r.org_id)
            .target("advisory_business_review", id),
    )
    .await?;
    Ok(snapshot)
}

/// Marks it ready (prepared), or back to preparing.
pub async fn set_ready(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    ready: bool,
) -> AdvisoryResult<BusinessReview> {
    let r = get(&mut *conn, id).await?;
    if !matches!(r.status, Status::Preparing | Status::Ready) {
        return Err(AdvisoryError::Conflict("the review is closed".into()));
    }
    sqlx::query("UPDATE adv_business_reviews SET status = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(if ready {
            Status::Ready
        } else {
            Status::Preparing
        })
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.status")
            .org(r.org_id)
            .target("advisory_business_review", id)
            .details(json!({ "ready": ready })),
    )
    .await?;
    get(conn, id).await
}

/// Delivers it: assembled one last time, then frozen. `review.delivered`
/// carries the attendees and action items, for a follow-up.
pub async fn deliver(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reach: crate::budget::Reach,
) -> AdvisoryResult<BusinessReview> {
    let r = get(&mut *conn, id).await?;
    if !matches!(r.status, Status::Preparing | Status::Ready) {
        return Err(AdvisoryError::Conflict("the review is closed".into()));
    }
    assemble(&mut *conn, ctx, id, reach).await?;
    sqlx::query("UPDATE adv_business_reviews SET status = 'delivered', delivered_at = now(), updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.delivered")
            .org(r.org_id)
            .target("advisory_business_review", id),
    )
    .await?;
    let after = get(&mut *conn, id).await?;
    let people = attendees(&mut *conn, id).await?;
    let items = actions(
        &mut *conn,
        &ActionFilter {
            review_id: Some(id),
            ..Default::default()
        },
    )
    .await?;
    emit(
        &mut *conn,
        "review.delivered",
        &after,
        json!({
            "attendees": people.iter().filter(|a| a.attended != Some(false)).map(|a| json!({
                "name": a.name, "email": a.email, "contactId": a.contact_id, "userId": a.user_id,
            })).collect::<Vec<_>>(),
            "actionItems": items.iter().map(|i| json!({ "title": i.title, "side": i.side, "owner": i.owner_name,
                "dueOn": i.due_on.map(|d| d.to_string()) })).collect::<Vec<_>>(),
            "summary": after.summary,
        }),
    )
    .await?;
    Ok(after)
}

pub async fn cancel(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<BusinessReview> {
    let r = get(&mut *conn, id).await?;
    if !matches!(r.status, Status::Preparing | Status::Ready) {
        return Err(AdvisoryError::Conflict("the review is closed".into()));
    }
    sqlx::query(
        "UPDATE adv_business_reviews SET status = 'cancelled', updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.cancelled")
            .org(r.org_id)
            .target("advisory_business_review", id),
    )
    .await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Attendee {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    pub name: String,
    pub email: Option<String>,
    /// The MSP's (a user) or the client's (a contact).
    pub staff: bool,
    pub attended: Option<bool>,
}

pub async fn attendees(conn: &mut PgConnection, review: Uuid) -> AdvisoryResult<Vec<Attendee>> {
    Ok(sqlx::query_as(
        "SELECT a.id, a.user_id, a.contact_id, coalesce(u.display_name, btrim(c.first_name || ' ' || c.last_name)) AS name, \
            coalesce(u.email, c.email) AS email, (a.user_id IS NOT NULL) AS staff, a.attended \
         FROM adv_review_attendees a LEFT JOIN users u ON u.id = a.user_id LEFT JOIN crm_contacts c ON c.id = a.contact_id \
         WHERE a.review_id = $1 ORDER BY (a.user_id IS NOT NULL), name",
    )
    .bind(review)
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttendeeInput {
    #[serde(default)]
    pub user_id: Option<Uuid>,
    #[serde(default)]
    pub contact_id: Option<Uuid>,
}

pub async fn add_attendee(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    review: Uuid,
    input: &AttendeeInput,
) -> AdvisoryResult<Vec<Attendee>> {
    let r = get(&mut *conn, review).await?;
    match (input.user_id, input.contact_id) {
        (Some(_), None) | (None, Some(_)) => {}
        _ => return Err(AdvisoryError::invalid("userId", "a user or a contact")),
    }
    if let Some(c) = input.contact_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM crm_contact_companies WHERE contact_id = $1 AND org_id = $2)")
            .bind(c)
            .bind(r.org_id)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(AdvisoryError::invalid(
                "contactId",
                "a contact at this client",
            ));
        }
    }
    sqlx::query(
        "INSERT INTO adv_review_attendees (id, review_id, org_id, user_id, contact_id) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT DO NOTHING",
    )
    .bind(huxley_core::new_id())
    .bind(review)
    .bind(r.org_id)
    .bind(input.user_id)
    .bind(input.contact_id)
    .execute(&mut *conn)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => AdvisoryError::invalid("userId", "no such user"),
        _ => AdvisoryError::Sqlx(e),
    })?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.attendee_added")
            .org(r.org_id)
            .target("advisory_business_review", review)
            .details(json!({ "userId": input.user_id, "contactId": input.contact_id })),
    )
    .await?;
    attendees(conn, review).await
}

pub async fn attendee_review(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT review_id FROM adv_review_attendees WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

/// Records whether they came (none clears it), or removes them.
pub async fn set_attendance(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    attended: Option<bool>,
    remove: bool,
) -> AdvisoryResult<()> {
    let row: Option<(Uuid, Uuid)> = if remove {
        sqlx::query_as("DELETE FROM adv_review_attendees WHERE id = $1 RETURNING review_id, org_id")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
    } else {
        sqlx::query_as("UPDATE adv_review_attendees SET attended = $2 WHERE id = $1 RETURNING review_id, org_id")
            .bind(id)
            .bind(attended)
            .fetch_optional(&mut *conn)
            .await?
    };
    let (review, org) = row.ok_or(AdvisoryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_business_review.attendance")
            .org(org)
            .target("advisory_business_review", review)
            .details(json!({ "attendee": id, "attended": attended, "removed": remove })),
    )
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ActionSide {
    Msp,
    Client,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ActionStatus {
    Open,
    Done,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ActionItem {
    pub id: Uuid,
    pub org_id: Uuid,
    pub review_id: Option<Uuid>,
    pub review_title: Option<String>,
    pub title: String,
    pub side: ActionSide,
    pub owner_user_id: Option<Uuid>,
    pub owner_contact_id: Option<Uuid>,
    pub owner_name: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    pub overdue: bool,
    pub status: ActionStatus,
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ActionFilter {
    pub org_id: Option<Uuid>,
    pub review_id: Option<Uuid>,
    #[serde(default)]
    pub open: bool,
}

pub async fn actions(conn: &mut PgConnection, f: &ActionFilter) -> AdvisoryResult<Vec<ActionItem>> {
    Ok(sqlx::query_as(
        "SELECT i.id, i.org_id, i.review_id, b.title AS review_title, i.title, i.side, i.owner_user_id, i.owner_contact_id, \
            coalesce(u.display_name, btrim(c.first_name || ' ' || c.last_name)) AS owner_name, i.due_on, \
            coalesce(i.status = 'open' AND i.due_on < current_date, false) AS overdue, i.status \
         FROM adv_action_items i LEFT JOIN adv_business_reviews b ON b.id = i.review_id \
           LEFT JOIN users u ON u.id = i.owner_user_id LEFT JOIN crm_contacts c ON c.id = i.owner_contact_id \
         WHERE ($1::uuid IS NULL OR i.org_id = $1) AND ($2::uuid IS NULL OR i.review_id = $2) AND (NOT $3 OR i.status = 'open') \
         ORDER BY i.status = 'open' DESC, i.due_on NULLS LAST, i.created_at LIMIT 500",
    )
    .bind(f.org_id)
    .bind(f.review_id)
    .bind(f.open)
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionInput {
    pub org_id: Uuid,
    #[serde(default)]
    pub review_id: Option<Uuid>,
    pub title: String,
    pub side: ActionSide,
    #[serde(default)]
    pub owner_user_id: Option<Uuid>,
    #[serde(default)]
    pub owner_contact_id: Option<Uuid>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
}

pub async fn add_action(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ActionInput,
) -> AdvisoryResult<ActionItem> {
    let title = required("title", &input.title, 300)?;
    if let Some(r) = input.review_id
        && org_of(&mut *conn, r).await? != Some(input.org_id)
    {
        return Err(AdvisoryError::invalid(
            "reviewId",
            "a review of the same client",
        ));
    }
    if let Some(c) = input.owner_contact_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM crm_contact_companies WHERE contact_id = $1 AND org_id = $2)")
            .bind(c)
            .bind(input.org_id)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(AdvisoryError::invalid(
                "ownerContactId",
                "a contact at this client",
            ));
        }
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO adv_action_items (id, org_id, review_id, title, side, owner_user_id, owner_contact_id, due_on, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(input.review_id)
    .bind(&title)
    .bind(input.side)
    .bind(input.owner_user_id)
    .bind(input.owner_contact_id)
    .bind(input.due_on)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_action_item.added")
            .org(input.org_id)
            .target("advisory_action_item", id)
            .details(json!({ "title": title, "side": input.side })),
    )
    .await?;
    actions(
        &mut *conn,
        &ActionFilter {
            org_id: Some(input.org_id),
            ..Default::default()
        },
    )
    .await?
    .into_iter()
    .find(|a| a.id == id)
    .ok_or(AdvisoryError::NotFound)
}

pub async fn action_org(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM adv_action_items WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn set_action_status(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    status: ActionStatus,
) -> AdvisoryResult<()> {
    let org: Option<Uuid> = sqlx::query_scalar(
        "UPDATE adv_action_items SET status = $2, done_at = CASE WHEN $2 = 'done' THEN now() END WHERE id = $1 RETURNING org_id",
    )
    .bind(id)
    .bind(status)
    .fetch_optional(&mut *conn)
    .await?;
    let org = org.ok_or(AdvisoryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_action_item.status")
            .org(org)
            .target("advisory_action_item", id)
            .details(json!({ "status": status })),
    )
    .await?;
    Ok(())
}

/// What `core.advisory.reviews_due` found.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdvisoryReminder)]
pub struct Reminder {
    /// `review_due` or `action_item_overdue`.
    pub kind: String,
    pub org_name: String,
    pub title: String,
    pub link: String,
    pub on: Option<String>,
    pub recipient: Option<String>,
}

/// An overdue action item: id, organization, its name, title, due, owner, vCIO.
type Overdue = (
    Uuid,
    Uuid,
    String,
    String,
    Option<Date>,
    Option<Uuid>,
    Option<Uuid>,
);

#[derive(sqlx::FromRow)]
struct DueRow {
    org_id: Uuid,
    org_name: String,
    template_id: Uuid,
    template_name: String,
    every_months: i32,
    lead_days: i32,
    last_end: Option<Date>,
    vcio_id: Option<Uuid>,
}

/// Creates the next review for each client whose tier's cadence says one
/// is due (within its lead time) and that has none being prepared,
/// raising `review.due`; and raises `action_item.overdue` once per item.
pub async fn reminders(
    conn: &mut PgConnection,
    ctx: &RequestContext,
) -> AdvisoryResult<Vec<Reminder>> {
    let today = OffsetDateTime::now_utc().date();
    // The review goes to the client's primary (first-added) vCIO.
    let due: Vec<DueRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name AS org_name, c.template_id, t.name AS template_name, c.every_months, c.lead_days, \
            (SELECT max(b.period_end) FROM adv_business_reviews b WHERE b.org_id = o.id AND b.template_id = c.template_id \
               AND b.status <> 'cancelled') AS last_end, ({vcio} LIMIT 1) AS vcio_id \
         FROM adv_profiles p JOIN organizations o ON o.id = p.org_id AND o.status = 'active' \
           JOIN adv_tier_cadences c ON c.tier_id = p.tier_id JOIN adv_review_templates t ON t.id = c.template_id AND t.active \
         WHERE NOT EXISTS (SELECT 1 FROM adv_business_reviews b WHERE b.org_id = o.id AND b.template_id = c.template_id \
             AND b.status IN ('preparing', 'ready'))",
        vcio = crate::profiles::holders_sql("m.user_id", "o.id", "vcio"),
    )))
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::new();
    for d in due {
        // Next one is due a cadence after the last one's period (or now).
        let due_on = match d.last_end {
            Some(e) => {
                let back = months_back(e, -d.every_months);
                back.max(e)
            }
            None => today,
        };
        if due_on - Duration::days(i64::from(d.lead_days)) > today {
            continue;
        }
        let start = d.last_end.map_or_else(
            || months_back(due_on, d.every_months),
            |e| e + Duration::days(1),
        );
        let review = create(
            &mut *conn,
            ctx,
            &NewReview {
                org_id: d.org_id,
                template_id: d.template_id,
                title: None,
                period_start: Some(start.min(due_on)),
                period_end: Some(due_on.max(start)),
                owner_id: d.vcio_id,
                due_on: Some(due_on),
            },
            // No one is behind this: only advisory's own data. Whoever
            // prepares it assembles it again with what they may read.
            crate::budget::Reach::default(),
        )
        .await?;
        emit(&mut *conn, "review.due", &review, json!({})).await?;
        out.push(Reminder {
            kind: "review_due".into(),
            org_name: d.org_name,
            title: format!("{} due {due_on}", d.template_name),
            link: format!("/advisory/business-reviews/{}", review.id),
            on: Some(due_on.to_string()),
            recipient: d.vcio_id.map(|u| format!("user:{u}")),
        });
    }
    let overdue: Vec<Overdue> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE adv_action_items i SET overdue_notified = true FROM organizations o \
         WHERE o.id = i.org_id AND i.status = 'open' AND i.due_on < current_date AND NOT i.overdue_notified \
         RETURNING i.id, i.org_id, o.name, i.title, i.due_on, i.owner_user_id, \
            ({vcio} LIMIT 1)",
        vcio = crate::profiles::holders_sql("m.user_id", "i.org_id", "vcio"),
    )))
    .fetch_all(&mut *conn)
    .await?;
    for (id, org, org_name, title, due_on, owner, vcio) in overdue {
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "action_item.overdue",
                org_id: Some(org),
                subject_type: "advisory_action_item",
                subject_id: id,
                payload: json!({ "actionItemId": id, "title": title, "dueOn": due_on.map(|d| d.to_string()),
                    "ownerUserId": owner, "vcioId": vcio }),
            },
        )
        .await?;
        out.push(Reminder {
            kind: "action_item_overdue".into(),
            org_name,
            title,
            link: format!("/advisory/clients/{org}"),
            on: due_on.map(|d| d.to_string()),
            recipient: owner.or(vcio).map(|u| format!("user:{u}")),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_back_crosses_years() {
        assert_eq!(
            months_back(time::macros::date!(2027 - 02 - 15), 3),
            time::macros::date!(2026 - 11 - 15)
        );
        assert_eq!(
            months_back(time::macros::date!(2027 - 01 - 31), -3),
            time::macros::date!(2027 - 04 - 28)
        );
    }
}

/// The snapshot as numbered facts, `[1] …`, for drafting a summary that
/// cites them. Only what the snapshot holds is stated.
#[allow(clippy::too_many_lines)] // one arm per kind of section
#[must_use]
pub fn facts(snapshot: &Value) -> Vec<String> {
    let s = |v: &Value| match v {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let pct = |v: &Value| v.as_f64().map(|n| format!("{n:.0}%"));
    let mut out = Vec::new();
    for sec in snapshot["sections"].as_array().into_iter().flatten() {
        let d = &sec["data"];
        match sec["kind"].as_str().unwrap_or("") {
            "service" => {
                out.push(format!(
                    "Tickets opened this period: {}; resolved: {}.",
                    s(&d["opened"]),
                    s(&d["resolved"])
                ));
                if let Some(p) = pct(&d["slaMet"]) {
                    out.push(format!(
                        "SLA targets met on {p} of {} tickets with targets.",
                        s(&d["slaTickets"])
                    ));
                }
                if let Some(p) = pct(&d["satisfied"]) {
                    out.push(format!(
                        "{p} of {} satisfaction survey answers were satisfied.",
                        s(&d["surveyAnswers"])
                    ));
                }
                for r in d["repeated"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "Recurring ticket \"{}\": {} times.",
                        s(&r["title"]),
                        s(&r["count"])
                    ));
                }
            }
            "health" => {
                if !d["score"].is_null() {
                    out.push(format!(
                        "Client health score {} (was {} at the period's start).",
                        s(&d["score"]),
                        if d["before"].is_null() {
                            "not scored".into()
                        } else {
                            s(&d["before"])
                        }
                    ));
                }
                for r in d["reasons"].as_array().into_iter().flatten().take(3) {
                    out.push(format!("Health concern: {}", s(r)));
                }
            }
            "alignment" => {
                if let Some(p) = pct(&d["score"]) {
                    out.push(format!(
                        "Aligned with the MSP's standards: {p} (was {} at the period's start).",
                        pct(&d["before"]).unwrap_or_else(|| "not scored".into())
                    ));
                }
                for m in d["misaligned"].as_array().into_iter().flatten().take(5) {
                    out.push(format!(
                        "Misaligned ({} priority): {}",
                        s(&m["priority"]),
                        s(&m["question"])
                    ));
                }
            }
            "security" => {
                for p in d["programs"].as_array().into_iter().flatten() {
                    for f in p["frameworks"].as_array().into_iter().flatten() {
                        out.push(format!(
                            "{} posture: {}% ({} of {} requirements met).",
                            s(&f["name"]),
                            s(&f["score"]),
                            s(&f["met"]),
                            s(&f["applicable"])
                        ));
                    }
                }
                out.push(format!(
                    "Open risks: {}, of which {} above appetite and {} accepted by the client.",
                    s(&d["openRisks"]),
                    s(&d["overAppetite"]),
                    s(&d["accepted"])
                ));
                for r in d["topRisks"].as_array().into_iter().flatten().take(3) {
                    out.push(format!(
                        "Top risk: {} (score {}).",
                        s(&r["title"]),
                        s(&r["score"])
                    ));
                }
            }
            "roadmap" => {
                for i in d["initiatives"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "Initiative \"{}\": {} ({} to {}).",
                        s(&i["title"]),
                        s(&i["status"]).replace('_', " "),
                        s(&i["start"]),
                        s(&i["end"])
                    ));
                }
                for done in d["done"].as_array().into_iter().flatten() {
                    out.push(format!("Done this period: {}.", s(done)));
                }
                let b = &d["budget"];
                out.push(format!(
                    "Budget for the next 12 months: {} {} minimum, {} recommended.",
                    s(&b["currency"]),
                    s(&b["minimum"]),
                    s(&b["recommended"])
                ));
            }
            "recommendations" => {
                for r in d["items"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "For decision ({} priority): {}, {} {} one-time.",
                        s(&r["priority"]),
                        s(&r["title"]),
                        s(&r["currency"]),
                        s(&r["oneTimeCost"])
                    ));
                }
            }
            "actions" => {
                for a in d["open"].as_array().into_iter().flatten() {
                    out.push(format!(
                        "Open action ({}): {}{}.",
                        if a["side"] == "msp" { "MSP" } else { "client" },
                        s(&a["title"]),
                        if a["overdue"] == true {
                            ", overdue"
                        } else {
                            ""
                        }
                    ));
                }
            }
            _ => {}
        }
    }
    out.into_iter()
        .enumerate()
        .map(|(i, f)| format!("[{}] {f}", i + 1))
        .collect()
}

#[cfg(test)]
mod facts_tests {
    use super::*;

    #[test]
    fn facts_are_numbered_from_the_snapshot() {
        let snap = json!({ "sections": [
            { "kind": "summary", "data": {} },
            { "kind": "service", "data": { "opened": 12, "resolved": 10, "slaMet": 91.7, "slaTickets": 12,
                "satisfied": null, "surveyAnswers": 0, "repeated": [] } },
            { "kind": "alignment", "data": { "score": 80.0, "before": null, "misaligned": [
                { "priority": "high", "question": "Is MFA on?" }] } },
        ]});
        let f = facts(&snap);
        assert_eq!(f[0], "[1] Tickets opened this period: 12; resolved: 10.");
        assert_eq!(
            f[1],
            "[2] SLA targets met on 92% of 12 tickets with targets."
        );
        assert_eq!(
            f[2],
            "[3] Aligned with the MSP's standards: 80% (was not scored at the period's start)."
        );
        assert_eq!(f[3], "[4] Misaligned (high priority): Is MFA on?");
        assert_eq!(f.len(), 4);
    }
}
