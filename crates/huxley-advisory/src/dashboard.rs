//! The advisor's workload (ADR-112): what needs doing across the clients
//! they advise (or every client the scope sees).

use serde::Serialize;
use sqlx::PgConnection;
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AdvisoryResult;
use crate::date;

/// One thing on the advisor's list.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WorkItem {
    pub org_id: Uuid,
    pub org_name: String,
    pub title: String,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub on: Option<Date>,
    pub link: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Workload {
    /// Reviews being prepared or ready, soonest first.
    pub upcoming_reviews: Vec<WorkItem>,
    /// Reviews past their due date, or meeting within two days, still being prepared.
    pub overdue_preparation: Vec<WorkItem>,
    /// Clients whose tier's cadence says a review is overdue, with none being prepared.
    pub past_cadence: Vec<WorkItem>,
    /// Clients with standards due for review and no alignment review in a year.
    pub stale_alignment: Vec<WorkItem>,
    /// Recommendations proposed two weeks ago or more, still undecided.
    pub waiting_on_clients: Vec<WorkItem>,
    /// Open action items past their date.
    pub overdue_actions: Vec<WorkItem>,
}

/// The workload of clients advised by `advisor` (as vCIO, vCISO or account
/// manager), or every client the scope sees.
pub async fn workload(conn: &mut PgConnection, advisor: Option<Uuid>) -> AdvisoryResult<Workload> {
    // Clients in view: advised by them, when asked.
    const MINE: &str = "($1::uuid IS NULL OR EXISTS (SELECT 1 FROM adv_profiles p WHERE p.org_id = o.id \
        AND $1 IN (p.vcio_id, p.vciso_id, p.account_manager_id)))";
    let upcoming_reviews = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name AS org_name, b.title, coalesce(b.meeting_at::date, b.due_on) AS \"on\", \
            '/advisory/business-reviews/' || b.id AS link \
         FROM adv_business_reviews b JOIN organizations o ON o.id = b.org_id \
         WHERE b.status IN ('preparing', 'ready') AND {MINE} \
         ORDER BY coalesce(b.meeting_at::date, b.due_on) NULLS LAST LIMIT 50"
    )))
    .bind(advisor)
    .fetch_all(&mut *conn)
    .await?;
    let overdue_preparation = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name AS org_name, b.title, coalesce(b.meeting_at::date, b.due_on) AS \"on\", \
            '/advisory/business-reviews/' || b.id AS link \
         FROM adv_business_reviews b JOIN organizations o ON o.id = b.org_id \
         WHERE b.status = 'preparing' AND (b.due_on < current_date OR b.meeting_at < now() + interval '2 days') AND {MINE} \
         ORDER BY coalesce(b.meeting_at::date, b.due_on) LIMIT 50"
    )))
    .bind(advisor)
    .fetch_all(&mut *conn)
    .await?;
    let past_cadence = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name AS org_name, t.name || ' overdue' AS title, \
            (last.end_on + make_interval(months => c.every_months))::date AS \"on\", \
            '/advisory/clients/' || o.id AS link \
         FROM adv_profiles pr JOIN organizations o ON o.id = pr.org_id AND o.status = 'active' \
           JOIN adv_tier_cadences c ON c.tier_id = pr.tier_id JOIN adv_review_templates t ON t.id = c.template_id \
           CROSS JOIN LATERAL (SELECT max(b.period_end) AS end_on FROM adv_business_reviews b \
               WHERE b.org_id = o.id AND b.template_id = c.template_id AND b.status = 'delivered') last \
         WHERE (last.end_on IS NULL OR last.end_on + make_interval(months => c.every_months) < current_date) \
           AND NOT EXISTS (SELECT 1 FROM adv_business_reviews b WHERE b.org_id = o.id AND b.template_id = c.template_id \
               AND b.status IN ('preparing', 'ready')) AND {MINE} \
         ORDER BY \"on\" NULLS FIRST LIMIT 50"
    )))
    .bind(advisor)
    .fetch_all(&mut *conn)
    .await?;
    let stale_alignment = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name AS org_name, \
            due.n || ' standards due for review' AS title, last.done_on AS \"on\", '/advisory/clients/' || o.id AS link \
         FROM organizations o LEFT JOIN adv_profiles p ON p.org_id = o.id \
           CROSS JOIN LATERAL (SELECT count(*) AS n FROM adv_standards st \
               LEFT JOIN adv_alignments a ON a.standard_id = st.id AND a.org_id = o.id \
               WHERE st.active AND (cardinality(st.tier_ids) = 0 OR p.tier_id = ANY (st.tier_ids)) \
                 AND coalesce(a.status, 'not_reviewed') <> 'not_applicable' \
                 AND (a.next_review_on IS NULL OR a.next_review_on <= current_date)) due \
           CROSS JOIN LATERAL (SELECT max(r.completed_at)::date AS done_on FROM adv_alignment_reviews r \
               WHERE r.org_id = o.id AND r.status = 'completed') last \
         WHERE o.kind = 'client' AND o.status = 'active' AND p.org_id IS NOT NULL AND due.n > 0 \
           AND (last.done_on IS NULL OR last.done_on < current_date - 365) \
           AND NOT EXISTS (SELECT 1 FROM adv_alignment_reviews r WHERE r.org_id = o.id AND r.status = 'open') AND {MINE} \
         ORDER BY last.done_on NULLS FIRST, o.name LIMIT 50"
    )))
    .bind(advisor)
    .fetch_all(&mut *conn)
    .await?;
    let waiting_on_clients = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name AS org_name, r.title, r.updated_at::date AS \"on\", \
            '/advisory/clients/' || o.id || '/plan' AS link \
         FROM adv_recommendations r JOIN organizations o ON o.id = r.org_id \
         WHERE r.status = 'proposed' AND r.updated_at < now() - interval '14 days' AND {MINE} \
         ORDER BY r.updated_at LIMIT 50"
    )))
    .bind(advisor)
    .fetch_all(&mut *conn)
    .await?;
    let overdue_actions = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name AS org_name, i.title, i.due_on AS \"on\", \
            coalesce('/advisory/business-reviews/' || i.review_id, '/advisory/clients/' || o.id) AS link \
         FROM adv_action_items i JOIN organizations o ON o.id = i.org_id \
         WHERE i.status = 'open' AND i.due_on < current_date AND {MINE} \
         ORDER BY i.due_on LIMIT 50"
    )))
    .bind(advisor)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Workload {
        upcoming_reviews,
        overdue_preparation,
        past_cadence,
        stale_alignment,
        waiting_on_clients,
        overdue_actions,
    })
}
