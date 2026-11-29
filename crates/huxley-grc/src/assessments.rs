//! Assessments and findings (ADR-102).
//!
//! - **An assessment** evaluates a program against one of its framework
//!   versions at a point in time: each assessable requirement is met,
//!   partially met, not met, or not applicable. It starts with suggestions
//!   from the program's controls, which the assessor confirms or changes.
//!   Completing it freezes the score, and can raise findings for what
//!   wasn't met.
//! - **Findings** are tracked as a plan of action and milestones (POA&M):
//!   severity, owner, due date, milestones, a linked ticket or risk, and a
//!   resolution.

use std::fmt::Write as _;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::programs::{self, ProgramRequirementFilter, RequirementStatus, date};
use crate::{GrcError, GrcResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AssessmentKind {
    #[serde(rename = "self")]
    #[sqlx(rename = "self")]
    SelfAssessment,
    InternalAudit,
    Readiness,
    ExternalAudit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AssessmentStatus {
    InProgress,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = AssessmentResultValue)]
pub enum Outcome {
    Met,
    PartiallyMet,
    NotMet,
    NotApplicable,
}

impl Outcome {
    fn from_status(s: RequirementStatus) -> Self {
        match s {
            RequirementStatus::Met => Self::Met,
            RequirementStatus::Partial => Self::PartiallyMet,
            RequirementStatus::NotMet | RequirementStatus::Gap => Self::NotMet,
            RequirementStatus::NotApplicable => Self::NotApplicable,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::PartiallyMet => "partially_met",
            Self::NotMet => "not_met",
            Self::NotApplicable => "not_applicable",
        }
    }
}

/// How an assessment came out (or stands so far).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AssessmentCounts {
    pub met: i64,
    pub partially_met: i64,
    pub not_met: i64,
    pub not_applicable: i64,
    pub unanswered: i64,
}

impl AssessmentCounts {
    /// Met, partially met counting half, over what applies: 0–100.
    fn score(&self) -> i32 {
        let applicable = self.met + self.partially_met + self.not_met;
        if applicable == 0 {
            return 0;
        }
        i32::try_from((self.met * 200 + self.partially_met * 100 + applicable) / (applicable * 2))
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Assessment {
    pub id: Uuid,
    pub program_id: Uuid,
    pub program_name: String,
    pub version_id: Uuid,
    pub framework_name: String,
    pub version: String,
    pub name: String,
    pub kind: AssessmentKind,
    pub status: AssessmentStatus,
    pub assessor_id: Option<Uuid>,
    pub assessor_name: Option<String>,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub started_on: Date,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    /// Frozen at completion; so far, while in progress.
    pub score: Option<i32>,
    #[sqlx(skip)]
    pub counts: AssessmentCounts,
}

const SELECT: &str = "SELECT a.id, a.program_id, p.name AS program_name, a.version_id, f.name AS framework_name, \
        v.version, a.name, a.kind, a.status, a.assessor_id, coalesce(a.assessor_name, u.display_name) AS assessor_name, \
        a.started_on, a.completed_at, a.score \
     FROM grc_assessments a JOIN grc_programs p ON p.id = a.program_id \
       JOIN grc_framework_versions v ON v.id = a.version_id JOIN grc_frameworks f ON f.id = v.framework_id \
       LEFT JOIN users u ON u.id = a.assessor_id";

async fn counts(conn: &mut PgConnection, id: Uuid) -> GrcResult<AssessmentCounts> {
    Ok(sqlx::query_as(
        "SELECT count(*) FILTER (WHERE result = 'met') AS met, \
            count(*) FILTER (WHERE result = 'partially_met') AS partially_met, \
            count(*) FILTER (WHERE result = 'not_met') AS not_met, \
            count(*) FILTER (WHERE result = 'not_applicable') AS not_applicable, \
            count(*) FILTER (WHERE result IS NULL) AS unanswered \
         FROM grc_assessment_results WHERE assessment_id = $1",
    )
    .bind(id)
    .fetch_one(conn)
    .await?)
}

async fn filled(conn: &mut PgConnection, mut a: Assessment) -> GrcResult<Assessment> {
    a.counts = counts(&mut *conn, a.id).await?;
    if a.status == AssessmentStatus::InProgress {
        a.score = Some(a.counts.score());
    }
    Ok(a)
}

pub async fn list(conn: &mut PgConnection, program: Uuid) -> GrcResult<Vec<Assessment>> {
    let rows: Vec<Assessment> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE a.program_id = $1 ORDER BY a.started_on DESC, a.created_at DESC"
    )))
    .bind(program)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for a in rows {
        out.push(filled(&mut *conn, a).await?);
    }
    Ok(out)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<Assessment> {
    let a: Assessment = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE a.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(GrcError::NotFound)?;
    filled(conn, a).await
}

pub async fn program_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT program_id FROM grc_assessments WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssessmentInput {
    pub version_id: Uuid,
    pub name: String,
    #[serde(default = "self_kind")]
    pub kind: AssessmentKind,
    /// An outside assessor's name (default: you).
    #[serde(default)]
    pub assessor_name: Option<String>,
}

const fn self_kind() -> AssessmentKind {
    AssessmentKind::SelfAssessment
}

/// Starts an assessment, with each requirement's result suggested from the
/// program's controls.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
    input: &AssessmentInput,
) -> GrcResult<Assessment> {
    let org = programs::org_of(&mut *conn, program)
        .await?
        .ok_or(GrcError::NotFound)?;
    let name = required("name", &input.name, 200)?;
    let assessor_name = text("assessorName", input.assessor_name.as_deref(), 200)?;
    let rows = programs::requirements(
        &mut *conn,
        program,
        &ProgramRequirementFilter {
            version_id: input.version_id,
            status: None,
            q: None,
        },
    )
    .await
    .map_err(|e| match e {
        GrcError::NotFound => GrcError::invalid("versionId", "a framework version in this program"),
        other => other,
    })?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_assessments (id, program_id, org_id, version_id, name, kind, assessor_id, assessor_name, \
            created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $7)",
    )
    .bind(id)
    .bind(program)
    .bind(org)
    .bind(input.version_id)
    .bind(&name)
    .bind(input.kind)
    .bind(ctx.actor.id())
    .bind(&assessor_name)
    .execute(&mut *conn)
    .await?;
    let (ids, suggested): (Vec<Uuid>, Vec<&str>) = rows
        .iter()
        .filter(|r| r.assessable)
        .filter_map(|r| r.status.map(|s| (r.id, Outcome::from_status(s).as_str())))
        .unzip();
    sqlx::query(
        "INSERT INTO grc_assessment_results (assessment_id, org_id, requirement_id, suggested) \
         SELECT $1, $2, u.r, u.s FROM unnest($3::uuid[], $4::text[]) AS u(r, s)",
    )
    .bind(id)
    .bind(org)
    .bind(&ids)
    .bind(&suggested)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_assessment.started")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "assessmentId": id, "name": name, "kind": input.kind })),
    )
    .await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AssessmentResult {
    pub requirement_id: Uuid,
    pub parent_id: Option<Uuid>,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub statement: Option<String>,
    pub depth: i16,
    pub assessable: bool,
    /// None for headings (and requirements not in the assessment).
    pub in_scope: bool,
    pub result: Option<Outcome>,
    pub suggested: Option<Outcome>,
    pub notes: Option<String>,
    pub answered_by_name: Option<String>,
}

/// The assessment's requirements in document order, with results.
pub async fn results(conn: &mut PgConnection, id: Uuid) -> GrcResult<Vec<AssessmentResult>> {
    let version: Uuid = sqlx::query_scalar("SELECT version_id FROM grc_assessments WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(GrcError::NotFound)?;
    Ok(sqlx::query_as(
        "SELECT r.id AS requirement_id, r.parent_id, r.ref, r.title, r.statement, r.depth, r.assessable, \
            x.requirement_id IS NOT NULL AS in_scope, x.result, x.suggested, x.notes, u.display_name AS answered_by_name \
         FROM grc_requirements r \
           LEFT JOIN grc_assessment_results x ON x.assessment_id = $1 AND x.requirement_id = r.id \
           LEFT JOIN users u ON u.id = x.answered_by \
         WHERE r.version_id = $2 ORDER BY r.position",
    )
    .bind(id)
    .bind(version)
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AssessmentResultInput)]
pub struct ResultInput {
    pub requirement_id: Uuid,
    /// `null` clears it.
    pub result: Option<Outcome>,
    #[serde(default)]
    pub notes: Option<String>,
}

async fn in_progress(conn: &mut PgConnection, id: Uuid) -> GrcResult<(Uuid, Uuid)> {
    let row: Option<(Uuid, Uuid, AssessmentStatus)> = sqlx::query_as(
        "SELECT program_id, org_id, status FROM grc_assessments WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (program, org, status) = row.ok_or(GrcError::NotFound)?;
    if status != AssessmentStatus::InProgress {
        return Err(GrcError::Conflict("this assessment is completed".into()));
    }
    Ok((program, org))
}

/// Records results (up to 2,000 at once).
pub async fn set_results(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    items: &[ResultInput],
) -> GrcResult<Assessment> {
    let (program, org) = in_progress(&mut *conn, id).await?;
    if items.is_empty() || items.len() > 2_000 {
        return Err(GrcError::invalid("results", "1 to 2,000 results"));
    }
    for item in items {
        let notes = text("notes", item.notes.as_deref(), 10_000)?;
        let done = sqlx::query(
            "UPDATE grc_assessment_results SET result = $3, notes = $4, answered_by = $5, answered_at = now() \
             WHERE assessment_id = $1 AND requirement_id = $2",
        )
        .bind(id)
        .bind(item.requirement_id)
        .bind(item.result)
        .bind(&notes)
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await?;
        if done.rows_affected() == 0 {
            return Err(GrcError::invalid(
                "requirementId",
                "a requirement in this assessment",
            ));
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_assessment.results_set")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "assessmentId": id, "results": items.len() })),
    )
    .await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AssessmentCompleteInput)]
pub struct CompleteInput {
    /// Take the suggestion for anything not yet answered.
    #[serde(default)]
    pub accept_suggestions: bool,
    /// Raise a finding for each requirement not met or partially met.
    #[serde(default = "yes")]
    pub raise_findings: bool,
}

const fn yes() -> bool {
    true
}

/// A requirement not met: id, ref, title, statement, result, notes.
type Gap = (
    Uuid,
    String,
    Option<String>,
    Option<String>,
    Outcome,
    Option<String>,
);

/// Completes the assessment: every requirement answered, the score frozen,
/// and (optionally) findings raised for what wasn't met.
pub async fn complete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &CompleteInput,
) -> GrcResult<Assessment> {
    let (program, org) = in_progress(&mut *conn, id).await?;
    if input.accept_suggestions {
        sqlx::query(
            "UPDATE grc_assessment_results SET result = suggested, answered_by = $2, answered_at = now() \
             WHERE assessment_id = $1 AND result IS NULL AND suggested IS NOT NULL",
        )
        .bind(id)
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await?;
    }
    let c = counts(&mut *conn, id).await?;
    if c.unanswered > 0 {
        return Err(GrcError::Conflict(format!(
            "{} requirements aren't answered yet",
            c.unanswered
        )));
    }
    let score = c.score();
    sqlx::query(
        "UPDATE grc_assessments SET status = 'completed', completed_at = now(), score = $2, counts = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(score)
    .bind(json!(c))
    .execute(&mut *conn)
    .await?;
    let mut raised = 0;
    if input.raise_findings {
        let gaps: Vec<Gap> = sqlx::query_as(
            "SELECT r.id, r.ref, r.title, r.statement, x.result, x.notes FROM grc_assessment_results x \
               JOIN grc_requirements r ON r.id = x.requirement_id \
             WHERE x.assessment_id = $1 AND x.result IN ('not_met', 'partially_met') ORDER BY r.position",
        )
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
        for (req, reference, title, statement, outcome, notes) in gaps {
            let label = title
                .or_else(|| statement.map(|s| s.chars().take(120).collect()))
                .unwrap_or_default();
            let input = FindingInput {
                title: format!(
                    "{reference} {}: {label}",
                    if outcome == Outcome::NotMet {
                        "not met"
                    } else {
                        "partially met"
                    }
                ),
                description: notes,
                severity: if outcome == Outcome::NotMet {
                    Severity::High
                } else {
                    Severity::Moderate
                },
                status: None,
                owner_id: None,
                due_on: None,
                milestones: Vec::new(),
                ticket_id: None,
                requirement_id: Some(req),
                control_id: None,
                resolution: None,
                version: None,
            };
            insert_finding(&mut *conn, ctx, program, org, Some(id), &input).await?;
            raised += 1;
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_assessment.completed")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "assessmentId": id, "score": score, "findings": raised })),
    )
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "assessment.completed",
            org_id: Some(org),
            subject_type: "grc_program",
            subject_id: program,
            payload: json!({
                "programId": program, "assessmentId": id, "score": score, "counts": c, "findings": raised,
                "link": format!("/compliance/assessments/{id}"),
            }),
        },
    )
    .await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = FindingSeverity)]
pub enum Severity {
    Low,
    Moderate,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = FindingStatus)]
pub enum FindingStatus {
    Open,
    InProgress,
    Resolved,
    /// Not fixed: a risk the client accepted covers it.
    RiskAccepted,
}

impl FindingStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::InProgress => "in_progress",
            Self::Resolved => "resolved",
            Self::RiskAccepted => "risk_accepted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = FindingMilestone)]
pub struct Milestone {
    pub title: String,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: Uuid,
    pub program_id: Uuid,
    pub assessment_id: Option<Uuid>,
    pub assessment_name: Option<String>,
    pub requirement_id: Option<Uuid>,
    pub requirement_ref: Option<String>,
    pub control_id: Option<Uuid>,
    pub control_ref: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub severity: Severity,
    pub status: FindingStatus,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    pub overdue: bool,
    #[sqlx(json)]
    pub milestones: Vec<Milestone>,
    pub ticket_id: Option<Uuid>,
    pub risk_id: Option<Uuid>,
    pub resolution: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub resolved_at: Option<OffsetDateTime>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const FINDING: &str = "SELECT f.id, f.program_id, f.assessment_id, a.name AS assessment_name, f.requirement_id, \
        r.ref AS requirement_ref, f.control_id, c.ref AS control_ref, f.title, f.description, f.severity, f.status, \
        f.owner_id, u.display_name AS owner_name, f.due_on, \
        coalesce(f.status IN ('open', 'in_progress') AND f.due_on < current_date, false) AS overdue, f.milestones, f.ticket_id, \
        f.risk_id, f.resolution, f.resolved_at, f.version, f.created_at \
     FROM grc_findings f LEFT JOIN grc_assessments a ON a.id = f.assessment_id \
       LEFT JOIN grc_requirements r ON r.id = f.requirement_id LEFT JOIN grc_controls c ON c.id = f.control_id \
       LEFT JOIN users u ON u.id = f.owner_id";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct FindingFilter {
    /// Resolved and risk-accepted findings are left out unless asked for.
    #[serde(default)]
    pub closed: bool,
    pub assessment_id: Option<Uuid>,
}

pub async fn findings(
    conn: &mut PgConnection,
    program: Uuid,
    f: &FindingFilter,
) -> GrcResult<Vec<Finding>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{FINDING} WHERE f.program_id = $1 AND ($2 OR f.status IN ('open', 'in_progress')) \
            AND ($3::uuid IS NULL OR f.assessment_id = $3) \
         ORDER BY CASE f.severity WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'moderate' THEN 2 ELSE 3 END, \
            f.due_on NULLS LAST, f.created_at"
    )))
    .bind(program)
    .bind(f.closed)
    .bind(f.assessment_id)
    .fetch_all(conn)
    .await?)
}

pub async fn finding(conn: &mut PgConnection, id: Uuid) -> GrcResult<Finding> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{FINDING} WHERE f.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

pub async fn finding_program(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT program_id FROM grc_findings WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindingInput {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    pub severity: Severity,
    #[serde(default)]
    pub status: Option<FindingStatus>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub due_on: Option<Date>,
    #[serde(default)]
    pub milestones: Vec<Milestone>,
    #[serde(default)]
    pub ticket_id: Option<Uuid>,
    #[serde(default)]
    pub requirement_id: Option<Uuid>,
    #[serde(default)]
    pub control_id: Option<Uuid>,
    #[serde(default)]
    pub resolution: Option<String>,
    /// The version read, when changing one.
    #[serde(default)]
    pub version: Option<i32>,
}

struct CleanFinding {
    title: String,
    description: Option<String>,
    resolution: Option<String>,
    milestones: serde_json::Value,
}

async fn clean_finding(
    conn: &mut PgConnection,
    org: Uuid,
    input: &FindingInput,
) -> GrcResult<CleanFinding> {
    let title = required("title", &input.title, 300)?;
    let description = text("description", input.description.as_deref(), 10_000)?;
    let resolution = text("resolution", input.resolution.as_deref(), 4_000)?;
    if input.milestones.len() > 50 {
        return Err(GrcError::invalid("milestones", "at most 50"));
    }
    for m in &input.milestones {
        required("milestones", &m.title, 200)?;
    }
    if input.status == Some(FindingStatus::Resolved) && resolution.is_none() {
        return Err(GrcError::invalid("resolution", "say how it was resolved"));
    }
    if let Some(ticket) = input.ticket_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sd_tickets WHERE id = $1 AND org_id = $2)",
        )
        .bind(ticket)
        .bind(org)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "ticketId",
                "a ticket of the program's organization",
            ));
        }
    }
    Ok(CleanFinding {
        title,
        description,
        resolution,
        milestones: json!(input.milestones),
    })
}

async fn insert_finding(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
    org: Uuid,
    assessment: Option<Uuid>,
    input: &FindingInput,
) -> GrcResult<Uuid> {
    let c = clean_finding(&mut *conn, org, input).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_findings (id, program_id, org_id, assessment_id, requirement_id, control_id, title, description, \
            severity, status, owner_id, due_on, milestones, ticket_id, resolution, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(id)
    .bind(program)
    .bind(org)
    .bind(assessment)
    .bind(input.requirement_id)
    .bind(input.control_id)
    .bind(&c.title)
    .bind(&c.description)
    .bind(input.severity)
    .bind(input.status.unwrap_or(FindingStatus::Open))
    .bind(input.owner_id)
    .bind(input.due_on)
    .bind(&c.milestones)
    .bind(input.ticket_id)
    .bind(&c.resolution)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "finding.created",
            org_id: Some(org),
            subject_type: "grc_program",
            subject_id: program,
            payload: json!({
                "programId": program, "findingId": id, "title": c.title, "severity": input.severity,
                "assessmentId": assessment, "link": format!("/compliance/programs/{program}?tab=findings"),
            }),
        },
    )
    .await?;
    Ok(id)
}

pub async fn create_finding(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    program: Uuid,
    input: &FindingInput,
) -> GrcResult<Finding> {
    let org = programs::org_of(&mut *conn, program)
        .await?
        .ok_or(GrcError::NotFound)?;
    let id = insert_finding(&mut *conn, ctx, program, org, None, input).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_finding.created")
            .org(org)
            .target("grc_program", program)
            .details(json!({ "findingId": id })),
    )
    .await?;
    finding(conn, id).await
}

pub async fn update_finding(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &FindingInput,
) -> GrcResult<Finding> {
    let before = finding(&mut *conn, id).await?;
    if input.version.is_some_and(|v| v != before.version) {
        return Err(GrcError::Conflict(
            "someone else changed this finding; reload it".into(),
        ));
    }
    let org = programs::org_of(&mut *conn, before.program_id)
        .await?
        .ok_or(GrcError::NotFound)?;
    let c = clean_finding(&mut *conn, org, input).await?;
    let status = input.status.unwrap_or(before.status);
    sqlx::query(
        "UPDATE grc_findings SET title = $2, description = $3, severity = $4, status = $5, owner_id = $6, due_on = $7, \
            milestones = $8, ticket_id = $9, resolution = $10, requirement_id = coalesce($11, requirement_id), \
            control_id = coalesce($12, control_id), \
            resolved_at = CASE WHEN $5 = 'resolved' THEN coalesce(resolved_at, now()) ELSE NULL END, \
            version = version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&c.title)
    .bind(&c.description)
    .bind(input.severity)
    .bind(status)
    .bind(input.owner_id)
    .bind(input.due_on)
    .bind(&c.milestones)
    .bind(input.ticket_id)
    .bind(&c.resolution)
    .bind(input.requirement_id)
    .bind(input.control_id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_finding.updated")
            .org(org)
            .target("grc_program", before.program_id)
            .details(json!({ "findingId": id, "status": status, "was": before.status })),
    )
    .await?;
    if status != before.status && status == FindingStatus::Resolved {
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "finding.resolved",
                org_id: Some(org),
                subject_type: "grc_program",
                subject_id: before.program_id,
                payload: json!({ "programId": before.program_id, "findingId": id, "title": c.title }),
            },
        )
        .await?;
    }
    finding(conn, id).await
}

/// Raises a risk from a finding (on the default matrix, scored possible ×
/// moderate until assessed), and links them.
pub async fn raise_risk(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<Finding> {
    let f = finding(&mut *conn, id).await?;
    if f.risk_id.is_some() {
        return Err(GrcError::Conflict("this finding already has a risk".into()));
    }
    let org = programs::org_of(&mut *conn, f.program_id)
        .await?
        .ok_or(GrcError::NotFound)?;
    let mid = |levels: usize| i16::try_from(levels.div_ceil(2)).unwrap_or(1);
    let matrices = crate::risks::matrices(&mut *conn).await?;
    let m = matrices
        .iter()
        .find(|m| m.is_default)
        .or(matrices.first())
        .ok_or_else(|| GrcError::Conflict("there's no risk matrix".into()))?;
    let risk = crate::risks::create(
        &mut *conn,
        ctx,
        &crate::risks::RiskInput {
            org_id: org,
            program_id: Some(f.program_id),
            vendor_id: None,
            matrix_id: Some(m.id),
            title: f.title.clone(),
            description: f.description.clone(),
            category: None,
            owner_id: f.owner_id,
            inherent_likelihood: mid(m.likelihood.len()),
            inherent_impact: mid(m.impact.len()),
            residual_likelihood: None,
            residual_impact: None,
            treatment: None,
            treatment_plan: None,
            transferred_to: None,
            status: None,
            annual_loss_low: None,
            annual_loss_high: None,
            currency: None,
            review_interval_days: None,
            source: Some(crate::risks::Source::Finding),
            source_ref: Some(id),
            control_ids: f.control_id.into_iter().collect(),
            asset_ids: Vec::new(),
            version: None,
        },
    )
    .await?;
    sqlx::query("UPDATE grc_findings SET risk_id = $2, updated_at = now(), version = version + 1 WHERE id = $1")
        .bind(id)
        .bind(risk.id)
        .execute(&mut *conn)
        .await?;
    finding(conn, id).await
}

/// Quotes a CSV field, defusing spreadsheet formulas.
fn csv_field(value: &str) -> String {
    let value = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

/// The program's plan of action and milestones, as CSV: every finding
/// still open or in progress (or every one, with `closed`).
pub async fn poam_csv(conn: &mut PgConnection, program: Uuid, closed: bool) -> GrcResult<String> {
    let list = findings(
        conn,
        program,
        &FindingFilter {
            closed,
            assessment_id: None,
        },
    )
    .await?;
    let mut out = String::from(
        "id,title,requirement,control,severity,status,owner,due,milestones,assessment,created,resolution\n",
    );
    for f in list {
        let milestones = f
            .milestones
            .iter()
            .map(|m| {
                format!(
                    "{}{}{}",
                    if m.done { "[x] " } else { "[ ] " },
                    m.title,
                    m.due_on.map(|d| format!(" ({d})")).unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let _ = writeln!(
            out,
            "{},{},{},{},{},{},{},{},{},{},{},{}",
            f.id,
            csv_field(&f.title),
            csv_field(f.requirement_ref.as_deref().unwrap_or_default()),
            csv_field(f.control_ref.as_deref().unwrap_or_default()),
            serde_json::to_value(f.severity)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            f.status.as_str(),
            csv_field(f.owner_name.as_deref().unwrap_or_default()),
            f.due_on.map(|d| d.to_string()).unwrap_or_default(),
            csv_field(&milestones),
            csv_field(f.assessment_name.as_deref().unwrap_or_default()),
            f.created_at.date(),
            csv_field(f.resolution.as_deref().unwrap_or_default()),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_score_leaves_out_what_doesnt_apply() {
        let c = AssessmentCounts {
            met: 3,
            partially_met: 2,
            not_met: 5,
            not_applicable: 10,
            unanswered: 0,
        };
        assert_eq!(c.score(), 40); // (3 + 1) / 10
        assert_eq!(AssessmentCounts::default().score(), 0);
    }
}
