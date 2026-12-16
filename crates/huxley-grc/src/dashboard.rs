//! The compliance overview (ADR-112): posture and what needs attention
//! across the programs, risks, policies and vendors the scope sees.

use serde::Serialize;
use sqlx::PgConnection;
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::GrcResult;
use crate::programs::date;

/// A program's frameworks and their posture.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProgramPosture {
    pub program_id: Uuid,
    pub org_name: String,
    pub name: String,
    /// The lowest framework score, 0 to 100 (none without frameworks).
    pub score: Option<i64>,
    pub frameworks: Vec<FrameworkScore>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FrameworkScore {
    pub name: String,
    pub score: i64,
}

/// Something that needs attention.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceAttentionItem)]
pub struct Item {
    pub org_name: String,
    pub title: String,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub on: Option<Date>,
    pub link: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceOverview)]
pub struct Overview {
    pub programs: Vec<ProgramPosture>,
    /// Current evidence expiring within 30 days.
    pub expiring_evidence: Vec<Item>,
    /// Open findings (POA&M items) past their date.
    pub overdue_findings: Vec<Item>,
    /// Open risks above their matrix's appetite.
    pub risks_over_appetite: Vec<Item>,
    /// Evidence asked of clients, not yet answered or reviewed.
    pub open_requests: Vec<Item>,
    /// Published policies due for review, or with people who haven't read them.
    pub policies: Vec<Item>,
    /// Vendors due for review, or with expired documents.
    pub vendors: Vec<Item>,
}

pub async fn overview(conn: &mut PgConnection) -> GrcResult<Overview> {
    let mut programs: Vec<ProgramPosture> =
        crate::programs::list(&mut *conn, &crate::programs::ProgramFilter::default())
            .await?
            .into_iter()
            .map(|p| ProgramPosture {
                program_id: p.id,
                org_name: p.org_name,
                name: p.name,
                score: p.frameworks.iter().map(|f| f.posture.score).min(),
                frameworks: p
                    .frameworks
                    .iter()
                    .map(|f| FrameworkScore {
                        name: f.framework_name.clone(),
                        score: f.posture.score,
                    })
                    .collect(),
            })
            .collect();
    programs.sort_by_key(|p| p.score.unwrap_or(101));
    let expiring_evidence = sqlx::query_as(
        "SELECT o.name AS org_name, c.name || ': ' || e.title AS title, e.valid_until AS \"on\", \
            '/compliance/programs/' || e.program_id || '/controls/' || e.control_id AS link \
         FROM grc_evidence e JOIN organizations o ON o.id = e.org_id JOIN grc_controls c ON c.id = e.control_id \
         WHERE e.superseded_by IS NULL AND e.valid_until BETWEEN current_date AND current_date + 30 \
         ORDER BY e.valid_until LIMIT 50",
    )
    .fetch_all(&mut *conn)
    .await?;
    let overdue_findings = sqlx::query_as(
        "SELECT o.name AS org_name, f.title, f.due_on AS \"on\", '/compliance/programs/' || f.program_id || '?tab=findings' AS link \
         FROM grc_findings f JOIN organizations o ON o.id = f.org_id \
         WHERE f.status IN ('open', 'in_progress') AND f.due_on < current_date ORDER BY f.due_on LIMIT 50",
    )
    .fetch_all(&mut *conn)
    .await?;
    let risks = crate::risks::list(
        &mut *conn,
        &crate::risks::RiskFilter {
            over_appetite: true,
            ..Default::default()
        },
    )
    .await?;
    let risks_over_appetite = risks
        .into_iter()
        .take(50)
        .map(|r| Item {
            title: format!("{} (score {})", r.title, r.current.value),
            on: Some(r.next_review_on),
            link: format!("/compliance/risks/{}", r.id),
            org_name: r.org_name,
        })
        .collect();
    let open_requests = sqlx::query_as(
        "SELECT o.name AS org_name, q.title || CASE q.status WHEN 'submitted' THEN ' (answered, to review)' ELSE '' END AS title, \
            q.due_on AS \"on\", '/compliance/programs/' || q.program_id || '?tab=requests' AS link \
         FROM grc_evidence_requests q JOIN organizations o ON o.id = q.org_id \
         WHERE q.status IN ('open', 'submitted') ORDER BY q.status = 'submitted' DESC, q.due_on NULLS LAST LIMIT 50",
    )
    .fetch_all(&mut *conn)
    .await?;
    let policies = sqlx::query_as(
        "SELECT o.name AS org_name, p.title || CASE WHEN p.next_review_on <= current_date THEN ' (review due)' \
                ELSE ' (' || unread.n || ' haven''t read it)' END AS title, p.next_review_on AS \"on\", \
            '/compliance/policies/' || p.id AS link \
         FROM grc_policies p JOIN organizations o ON o.id = p.org_id \
           CROSS JOIN LATERAL (SELECT count(*) AS n FROM grc_policy_attestations a \
               WHERE a.policy_id = p.id AND a.version = p.published_version AND a.attested_at IS NULL) unread \
         WHERE p.status = 'published' AND (p.next_review_on <= current_date OR unread.n > 0) \
         ORDER BY p.next_review_on LIMIT 50",
    )
    .fetch_all(&mut *conn)
    .await?;
    let vendors = sqlx::query_as(
        "SELECT o.name AS org_name, dv.name || CASE WHEN expired.n > 0 THEN ' (' || expired.n || ' expired documents)' \
                ELSE ' (review due)' END AS title, v.next_review_on AS \"on\", \
                '/vendors/' || v.vendor_id || '?tab=risk&org=' || v.org_id AS link \
         FROM grc_vendors v JOIN vendors dv ON dv.id = v.vendor_id JOIN organizations o ON o.id = v.org_id \
           CROSS JOIN LATERAL (SELECT count(*) AS n FROM grc_vendor_documents d WHERE d.vendor_id = v.id \
               AND d.valid_until < current_date) expired \
         WHERE v.status = 'active' AND (v.next_review_on <= current_date OR expired.n > 0) \
         ORDER BY CASE v.criticality WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, v.next_review_on \
         LIMIT 50",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(Overview {
        programs,
        expiring_evidence,
        overdue_findings,
        risks_over_appetite,
        open_requests,
        policies,
        vendors,
    })
}
