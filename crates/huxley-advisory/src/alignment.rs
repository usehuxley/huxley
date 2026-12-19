//! Alignment (ADR-108): each client against each standard that applies to
//! it, from alignment reviews and automatic checks, and the score.
//!
//! - A standard applies to a client when it's active and either names no
//!   tiers or names the client's tier.
//! - **Checks:** a workflow (usually scheduled, per client) records what
//!   it found with `core.advisory.record_check`. That sets the alignment
//!   (unless it's not applicable), and a drift to misaligned raises
//!   `standard.misaligned`. The workflow that records a check is kept, so
//!   starting a review can run it again first.
//! - **Reviews** collect answers for the standards due (or all), prefilled
//!   from the current alignment and checks; completing one makes its
//!   answers the client's alignment and sets each next review.
//! - **Score:** aligned standards' share of those answered aligned or
//!   misaligned, weighted by priority (critical 4, high 3, medium 2,
//!   low 1), overall and per category. Kept per day for the trend, and it
//!   feeds client health.

use std::collections::BTreeMap;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::date;
use crate::standards::Priority;
use crate::{AdvisoryError, AdvisoryResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = AlignmentStatus)]
pub enum Status {
    Aligned,
    Misaligned,
    NotApplicable,
    NotReviewed,
}

/// Whether the standard applies to the client (`p` the profile, `st` the standard).
const APPLIES: &str =
    "st.active AND (cardinality(st.tier_ids) = 0 OR p.tier_id = ANY (st.tier_ids))";

/// A client's alignment with one standard.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Alignment {
    pub standard_id: Uuid,
    pub key: String,
    pub category: String,
    pub question: String,
    pub why: Option<String>,
    pub how_to_check: Option<String>,
    pub remedy: Option<String>,
    pub priority: Priority,
    pub status: Status,
    pub notes: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub reviewed_at: Option<OffsetDateTime>,
    pub reviewed_by_name: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub next_review_on: Option<Date>,
    /// Never reviewed, or its review is due.
    pub due: bool,
    pub check_workflow_id: Option<Uuid>,
    pub check_workflow_name: Option<String>,
    pub check_aligned: Option<bool>,
    pub check_summary: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub checked_at: Option<OffsetDateTime>,
}

const SELECT: &str = "SELECT st.id AS standard_id, st.key, st.category, st.question, st.why, st.how_to_check, st.remedy, \
        st.priority, coalesce(a.status, 'not_reviewed') AS status, a.notes, a.reviewed_at, u.display_name AS reviewed_by_name, \
        a.next_review_on, (a.next_review_on IS NULL OR a.next_review_on <= current_date) AS due, \
        a.check_workflow_id, w.name AS check_workflow_name, a.check_aligned, a.check_summary, a.checked_at \
     FROM adv_standards st \
       CROSS JOIN organizations o LEFT JOIN adv_profiles p ON p.org_id = o.id \
       LEFT JOIN adv_alignments a ON a.standard_id = st.id AND a.org_id = o.id \
       LEFT JOIN users u ON u.id = a.reviewed_by LEFT JOIN workflows w ON w.id = a.check_workflow_id";

async fn client(conn: &mut PgConnection, org: Uuid) -> AdvisoryResult<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organizations WHERE id = $1 AND kind = 'client')",
    )
    .bind(org)
    .fetch_one(conn)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(AdvisoryError::NotFound)
    }
}

/// The standards that apply to the client, with its alignment, by category.
pub async fn for_client(conn: &mut PgConnection, org: Uuid) -> AdvisoryResult<Vec<Alignment>> {
    client(&mut *conn, org).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE o.id = $1 AND {APPLIES} ORDER BY lower(st.category), st.key"
    )))
    .bind(org)
    .fetch_all(conn)
    .await?)
}

async fn one(conn: &mut PgConnection, org: Uuid, standard: Uuid) -> AdvisoryResult<Alignment> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE o.id = $1 AND st.id = $2"
    )))
    .bind(org)
    .bind(standard)
    .fetch_optional(conn)
    .await?
    .ok_or(AdvisoryError::NotFound)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlignmentInput {
    pub status: Status,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Records the client's alignment with one standard directly (outside a
/// review): reviewed now, next review a standard's interval from today.
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    standard: Uuid,
    input: &AlignmentInput,
) -> AdvisoryResult<Alignment> {
    let before = one(&mut *conn, org, standard).await?;
    let notes = text("notes", input.notes.as_deref(), 10_000)?;
    if input.status == Status::NotApplicable && notes.is_none() {
        return Err(AdvisoryError::invalid("notes", "say why it doesn't apply"));
    }
    write(
        &mut *conn,
        ctx,
        org,
        standard,
        input.status,
        notes.as_deref(),
    )
    .await?;
    let after = one(&mut *conn, org, standard).await?;
    if before.status != Status::Misaligned && after.status == Status::Misaligned {
        misaligned(&mut *conn, org, &after, "review").await?;
    }
    rescore(&mut *conn, org).await?;
    Ok(after)
}

async fn write(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    standard: Uuid,
    status: Status,
    notes: Option<&str>,
) -> AdvisoryResult<()> {
    let reviewed = status != Status::NotReviewed;
    sqlx::query(
        "INSERT INTO adv_alignments (org_id, standard_id, status, notes, reviewed_at, reviewed_by, next_review_on) \
         SELECT $1, $2, $3, $4, CASE WHEN $6 THEN now() END, CASE WHEN $6 THEN $5::uuid END, \
            CASE WHEN $6 THEN current_date + st.review_interval_days END FROM adv_standards st WHERE st.id = $2 \
         ON CONFLICT (org_id, standard_id) DO UPDATE SET status = EXCLUDED.status, notes = EXCLUDED.notes, \
            reviewed_at = EXCLUDED.reviewed_at, reviewed_by = EXCLUDED.reviewed_by, next_review_on = EXCLUDED.next_review_on",
    )
    .bind(org)
    .bind(standard)
    .bind(status)
    .bind(notes)
    .bind(ctx.actor.id())
    .bind(reviewed)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_alignment.set")
            .org(org)
            .target("advisory_standard", standard)
            .details(json!({ "status": status })),
    )
    .await?;
    Ok(())
}

async fn misaligned(
    conn: &mut PgConnection,
    org: Uuid,
    a: &Alignment,
    by: &str,
) -> AdvisoryResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "standard.misaligned",
            org_id: Some(org),
            subject_type: "advisory_standard",
            subject_id: a.standard_id,
            payload: json!({
                "standardId": a.standard_id, "key": a.key, "question": a.question, "category": a.category,
                "priority": a.priority, "remedy": a.remedy, "by": by, "summary": a.check_summary,
                "link": format!("/advisory/clients/{org}/alignment"),
            }),
        },
    )
    .await?;
    Ok(())
}

/// What an automatic check found.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckResult {
    pub aligned: bool,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub data: Option<Value>,
}

/// Records a check of `standard` (its key or id) for client `org`, from
/// `run_id` of `workflow_id`.
pub async fn record_check(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    standard: &str,
    result: &CheckResult,
    workflow_id: Option<Uuid>,
    run_id: Option<Uuid>,
) -> AdvisoryResult<Alignment> {
    client(&mut *conn, org).await?;
    let found = match standard.parse::<Uuid>() {
        Ok(id) => crate::standards::get(&mut *conn, id).await.ok(),
        Err(_) => crate::standards::by_key(&mut *conn, standard.trim()).await?,
    };
    let st = found.ok_or_else(|| AdvisoryError::invalid("standard", "no such standard"))?;
    let summary = text("summary", result.summary.as_deref(), 20_000)?;
    let data = result.data.clone().filter(|d| !d.is_null());
    if data
        .as_ref()
        .is_some_and(|d| d.to_string().len() > 256 * 1024)
    {
        return Err(AdvisoryError::invalid("data", "at most 256 KB of data"));
    }
    let before = one(&mut *conn, org, st.id).await?;
    let status = if before.status == Status::NotApplicable {
        Status::NotApplicable
    } else if result.aligned {
        Status::Aligned
    } else {
        Status::Misaligned
    };
    sqlx::query(
        "INSERT INTO adv_alignments (org_id, standard_id, status, check_workflow_id, check_aligned, check_summary, \
            check_data, check_run_id, checked_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now()) \
         ON CONFLICT (org_id, standard_id) DO UPDATE SET status = EXCLUDED.status, \
            check_workflow_id = coalesce(EXCLUDED.check_workflow_id, adv_alignments.check_workflow_id), \
            check_aligned = EXCLUDED.check_aligned, check_summary = EXCLUDED.check_summary, \
            check_data = EXCLUDED.check_data, check_run_id = EXCLUDED.check_run_id, checked_at = now()",
    )
    .bind(org)
    .bind(st.id)
    .bind(status)
    .bind(workflow_id)
    .bind(result.aligned)
    .bind(&summary)
    .bind(&data)
    .bind(run_id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_alignment.checked")
            .org(org)
            .target("advisory_standard", st.id)
            .details(json!({ "key": st.key, "aligned": result.aligned, "runId": run_id })),
    )
    .await?;
    let after = one(&mut *conn, org, st.id).await?;
    if before.status != Status::Misaligned && after.status == Status::Misaligned {
        misaligned(&mut *conn, org, &after, "check").await?;
    }
    rescore(&mut *conn, org).await?;
    Ok(after)
}

/// The check workflows that have recorded the client's standards.
pub async fn check_workflows(conn: &mut PgConnection, org: Uuid) -> AdvisoryResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT a.check_workflow_id FROM adv_alignments a JOIN adv_standards st ON st.id = a.standard_id \
         WHERE a.org_id = $1 AND st.active AND a.check_workflow_id IS NOT NULL",
    )
    .bind(org)
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CategoryScore {
    pub category: String,
    pub score: Option<f64>,
    pub aligned: i64,
    pub misaligned: i64,
    pub not_reviewed: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ScorePoint {
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub day: Date,
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AlignmentScore)]
pub struct Score {
    /// 0 to 100; none until something's been answered aligned or misaligned.
    pub score: Option<f64>,
    pub categories: Vec<CategoryScore>,
    /// The last year, oldest first.
    pub trend: Vec<ScorePoint>,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Scores alignments: aligned weight over aligned and misaligned weight.
#[must_use]
pub fn compute(items: &[(String, Priority, Status)]) -> (Option<f64>, Vec<CategoryScore>) {
    let mut cats: BTreeMap<String, (f64, f64, i64, i64, i64)> = BTreeMap::new();
    let (mut good, mut all) = (0.0, 0.0);
    for (category, priority, status) in items {
        let c = cats.entry(category.clone()).or_default();
        let w = priority.weight();
        match status {
            Status::Aligned => {
                c.0 += w;
                c.1 += w;
                c.2 += 1;
                good += w;
                all += w;
            }
            Status::Misaligned => {
                c.1 += w;
                c.3 += 1;
                all += w;
            }
            Status::NotReviewed => c.4 += 1,
            Status::NotApplicable => {}
        }
    }
    let pct = |g: f64, a: f64| (a > 0.0).then(|| round1(g / a * 100.0));
    let categories = cats
        .into_iter()
        .map(
            |(category, (g, a, aligned, misaligned, not_reviewed))| CategoryScore {
                category,
                score: pct(g, a),
                aligned,
                misaligned,
                not_reviewed,
            },
        )
        .collect();
    (pct(good, all), categories)
}

/// The client's score now, and its trend.
pub async fn score(conn: &mut PgConnection, org: Uuid) -> AdvisoryResult<Score> {
    let list = for_client(&mut *conn, org).await?;
    let items: Vec<_> = list
        .iter()
        .map(|a| (a.category.clone(), a.priority, a.status))
        .collect();
    let (score, categories) = compute(&items);
    let trend = sqlx::query_as(
        "SELECT day, score::float8 AS score FROM adv_alignment_scores \
         WHERE org_id = $1 AND day > current_date - 365 ORDER BY day",
    )
    .bind(org)
    .fetch_all(conn)
    .await?;
    Ok(Score {
        score,
        categories,
        trend,
    })
}

/// Keeps today's score for the trend (and client health).
pub async fn rescore(conn: &mut PgConnection, org: Uuid) -> AdvisoryResult<Option<f64>> {
    let s = score(&mut *conn, org).await?;
    let by: BTreeMap<_, _> = s
        .categories
        .iter()
        .map(|c| (c.category.clone(), c.score))
        .collect();
    sqlx::query(
        "INSERT INTO adv_alignment_scores (org_id, day, score, by_category) VALUES ($1, current_date, $2::float8, $3) \
         ON CONFLICT (org_id, day) DO UPDATE SET score = EXCLUDED.score, by_category = EXCLUDED.by_category",
    )
    .bind(org)
    .bind(s.score)
    .bind(json!(by))
    .execute(conn)
    .await?;
    Ok(s.score)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = AlignmentReviewStatus)]
pub enum ReviewStatus {
    Open,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AlignmentReview {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub title: String,
    pub status: ReviewStatus,
    pub assignee_id: Option<Uuid>,
    pub assignee_name: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    pub overdue: bool,
    pub score: Option<f64>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    pub items: i64,
    pub answered: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const REVIEWS: &str = "SELECT r.id, r.org_id, o.name AS org_name, r.title, r.status, r.assignee_id, u.display_name AS assignee_name, \
        r.due_on, coalesce(r.status = 'open' AND r.due_on < current_date, false) AS overdue, r.score::float8 AS score, r.completed_at, \
        (SELECT count(*) FROM adv_alignment_review_items i WHERE i.review_id = r.id) AS items, \
        (SELECT count(*) FROM adv_alignment_review_items i WHERE i.review_id = r.id AND i.status <> 'not_reviewed') AS answered, \
        r.created_at \
     FROM adv_alignment_reviews r JOIN organizations o ON o.id = r.org_id LEFT JOIN users u ON u.id = r.assignee_id";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ReviewFilter {
    pub org_id: Option<Uuid>,
    pub assignee_id: Option<Uuid>,
    /// Only open ones.
    #[serde(default)]
    pub open: bool,
    /// Searches the title and the client's name.
    pub q: Option<String>,
}

pub async fn reviews(
    conn: &mut PgConnection,
    f: &ReviewFilter,
) -> AdvisoryResult<Vec<AlignmentReview>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{REVIEWS} WHERE ($1::uuid IS NULL OR r.org_id = $1) AND ($2::uuid IS NULL OR r.assignee_id = $2) \
           AND (NOT $3 OR r.status = 'open') AND ($4::text IS NULL OR r.title ILIKE $4 OR o.name ILIKE $4) \
         ORDER BY r.status = 'open' DESC, r.due_on NULLS LAST, r.created_at DESC LIMIT 500"
    )))
    .bind(f.org_id)
    .bind(f.assignee_id)
    .bind(f.open)
    .bind(crate::search_pattern(f.q.as_deref()))
    .fetch_all(conn)
    .await?)
}

pub async fn review(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<AlignmentReview> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{REVIEWS} WHERE r.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdvisoryError::NotFound)
}

pub async fn review_org(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM adv_alignment_reviews WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AlignmentReviewItem)]
pub struct ReviewItem {
    pub standard_id: Uuid,
    pub key: String,
    pub category: String,
    pub question: String,
    pub why: Option<String>,
    pub how_to_check: Option<String>,
    pub remedy: Option<String>,
    pub priority: Priority,
    pub status: Status,
    pub notes: Option<String>,
    pub prefilled: bool,
    pub check_aligned: Option<bool>,
    pub check_summary: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub checked_at: Option<OffsetDateTime>,
    pub answered_by_name: Option<String>,
}

pub async fn items(conn: &mut PgConnection, review: Uuid) -> AdvisoryResult<Vec<ReviewItem>> {
    Ok(sqlx::query_as(
        "SELECT st.id AS standard_id, st.key, st.category, st.question, st.why, st.how_to_check, st.remedy, st.priority, \
            i.status, i.notes, i.prefilled, a.check_aligned, a.check_summary, a.checked_at, u.display_name AS answered_by_name \
         FROM adv_alignment_review_items i JOIN adv_standards st ON st.id = i.standard_id \
           LEFT JOIN adv_alignments a ON a.org_id = i.org_id AND a.standard_id = i.standard_id \
           LEFT JOIN users u ON u.id = i.answered_by \
         WHERE i.review_id = $1 ORDER BY lower(st.category), st.key",
    )
    .bind(review)
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewInput {
    pub org_id: Uuid,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub assignee_id: Option<Uuid>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    /// Every standard that applies, not only those due.
    #[serde(default)]
    pub all: bool,
}

/// Starts a review of the standards due (or all that apply), each
/// prefilled from the client's current alignment.
pub async fn start(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ReviewInput,
) -> AdvisoryResult<AlignmentReview> {
    let current = for_client(&mut *conn, input.org_id).await?;
    let chosen: Vec<&Alignment> = current
        .iter()
        .filter(|a| input.all || (a.due && a.status != Status::NotApplicable))
        .collect();
    if chosen.is_empty() {
        return Err(AdvisoryError::Conflict(if current.is_empty() {
            "no standards apply to this client yet".into()
        } else {
            "no standards are due; review them all instead".into()
        }));
    }
    let title = match &input.title {
        Some(t) => required("title", t, 200)?,
        None => format!("Alignment review {}", OffsetDateTime::now_utc().date()),
    };
    if let Some(u) = input.assignee_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
            .bind(u)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(AdvisoryError::invalid("assigneeId", "no such user"));
        }
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO adv_alignment_reviews (id, org_id, title, assignee_id, due_on, created_by) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(&title)
    .bind(input.assignee_id)
    .bind(input.due_on)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    for a in &chosen {
        let prefilled = a.checked_at.is_some() || a.status != Status::NotReviewed;
        sqlx::query(
            "INSERT INTO adv_alignment_review_items (review_id, standard_id, org_id, status, notes, prefilled) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(a.standard_id)
        .bind(input.org_id)
        .bind(a.status)
        .bind(&a.notes)
        .bind(prefilled)
        .execute(&mut *conn)
        .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_alignment_review.started")
            .org(input.org_id)
            .target("advisory_alignment_review", id)
            .details(json!({ "title": title, "standards": chosen.len(), "assigneeId": input.assignee_id })),
    )
    .await?;
    let r = review(conn, id).await?;
    Ok(r)
}

async fn open(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<AlignmentReview> {
    let r = review(&mut *conn, id).await?;
    if r.status != ReviewStatus::Open {
        return Err(AdvisoryError::Conflict("the review is closed".into()));
    }
    Ok(r)
}

/// Answers one standard in an open review.
pub async fn answer(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    standard: Uuid,
    input: &AlignmentInput,
) -> AdvisoryResult<ReviewItem> {
    open(&mut *conn, id).await?;
    let notes = text("notes", input.notes.as_deref(), 10_000)?;
    if input.status == Status::NotApplicable && notes.is_none() {
        return Err(AdvisoryError::invalid("notes", "say why it doesn't apply"));
    }
    let done = sqlx::query(
        "UPDATE adv_alignment_review_items SET status = $3, notes = $4, prefilled = false, answered_by = $5, \
            answered_at = now() WHERE review_id = $1 AND standard_id = $2",
    )
    .bind(id)
    .bind(standard)
    .bind(input.status)
    .bind(&notes)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(AdvisoryError::NotFound);
    }
    items(conn, id)
        .await?
        .into_iter()
        .find(|i| i.standard_id == standard)
        .ok_or(AdvisoryError::NotFound)
}

/// Completes a review: its answers become the client's alignment (those
/// left not reviewed stay as they were), and the score is kept.
pub async fn complete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<AlignmentReview> {
    let r = open(&mut *conn, id).await?;
    let answers = items(&mut *conn, id).await?;
    for i in answers.iter().filter(|i| i.status != Status::NotReviewed) {
        let before = one(&mut *conn, r.org_id, i.standard_id).await?;
        write(
            &mut *conn,
            ctx,
            r.org_id,
            i.standard_id,
            i.status,
            i.notes.as_deref(),
        )
        .await?;
        if before.status != Status::Misaligned && i.status == Status::Misaligned {
            let after = one(&mut *conn, r.org_id, i.standard_id).await?;
            misaligned(&mut *conn, r.org_id, &after, "review").await?;
        }
    }
    let score = rescore(&mut *conn, r.org_id).await?;
    sqlx::query(
        "UPDATE adv_alignment_reviews SET status = 'completed', score = $2::float8, completed_at = now(), completed_by = $3 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(score)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let misaligned = answers
        .iter()
        .filter(|i| i.status == Status::Misaligned)
        .count();
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_alignment_review.completed")
            .org(r.org_id)
            .target("advisory_alignment_review", id)
            .details(json!({ "score": score, "misaligned": misaligned })),
    )
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "alignment_review.completed",
            org_id: Some(r.org_id),
            subject_type: "advisory_alignment_review",
            subject_id: id,
            payload: json!({ "reviewId": id, "title": r.title, "score": score, "misaligned": misaligned,
                "link": format!("/advisory/alignment-reviews/{id}") }),
        },
    )
    .await?;
    review(conn, id).await
}

pub async fn cancel(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<AlignmentReview> {
    let r = open(&mut *conn, id).await?;
    sqlx::query("UPDATE adv_alignment_reviews SET status = 'cancelled' WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_alignment_review.cancelled")
            .org(r.org_id)
            .target("advisory_alignment_review", id),
    )
    .await?;
    review(conn, id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_weigh_priority_and_skip_unanswered() {
        let items = vec![
            ("Identity".to_owned(), Priority::Critical, Status::Aligned),
            ("Identity".to_owned(), Priority::Low, Status::Misaligned),
            ("Backup".to_owned(), Priority::High, Status::Misaligned),
            ("Backup".to_owned(), Priority::High, Status::NotReviewed),
            ("Backup".to_owned(), Priority::Medium, Status::NotApplicable),
        ];
        let (score, cats) = compute(&items);
        // 4 of 4 + 1 + 3.
        assert_eq!(score, Some(50.0));
        let identity = cats.iter().find(|c| c.category == "Identity").unwrap();
        assert_eq!(identity.score, Some(80.0));
        let backup = cats.iter().find(|c| c.category == "Backup").unwrap();
        assert_eq!(backup.score, Some(0.0));
        assert_eq!(backup.not_reviewed, 1);
        assert_eq!(compute(&[]).0, None);
    }
}
