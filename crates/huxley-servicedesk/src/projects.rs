//! Projects (ADR-056): a client's project with phases, milestones and
//! tasks (tickets of the Project task type), created blank or from a
//! template; budget burn from time on its tasks, with
//! `project.budget_threshold` raised once per threshold; health from
//! milestones and burn; what the client's portal shows.

use std::collections::BTreeMap;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::{Date, Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::project_scope::{self, ScopeChange};
use crate::project_status::{self, StatusReport};
use crate::project_templates;
use crate::tickets::{self, NewTicket};
use crate::{DeskError, DeskResult};

pub const STATUSES: &[&str] = &["planned", "active", "on_hold", "completed", "cancelled"];
pub const BILLING: &[&str] = &[
    "fixed_fee",
    "milestone",
    "time_materials",
    "not_to_exceed",
    "agreement",
];

/// `YYYY-MM-DD`.
pub fn parse_date(s: &str, field: &str) -> DeskResult<Date> {
    let bad = || DeskError::invalid(field, "a date: YYYY-MM-DD");
    let mut parts = s.trim().splitn(3, '-');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad());
    };
    let (y, m, d): (i32, u8, u8) = (
        y.parse().map_err(|_| bad())?,
        m.parse().map_err(|_| bad())?,
        d.parse().map_err(|_| bad())?,
    );
    Date::from_calendar_date(y, time::Month::try_from(m).map_err(|_| bad())?, d).map_err(|_| bad())
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewProject {
    /// The client company it's for.
    pub org_id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub manager_user_id: Option<Uuid>,
    /// `YYYY-MM-DD`.
    pub start_on: String,
    #[serde(default)]
    pub end_on: Option<String>,
    /// Default: the template's phase budgets added up.
    #[serde(default)]
    pub budget_hours: Option<f64>,
    #[serde(default)]
    pub billing_method: Option<String>,
    #[serde(default)]
    pub template_id: Option<Uuid>,
    /// A template task's key → who's assigned it.
    #[serde(default)]
    pub assignees: BTreeMap<String, Uuid>,
    #[serde(default)]
    pub thresholds: Option<Vec<i16>>,
    /// The client's agreement it bills against.
    #[serde(default)]
    pub agreement_id: Option<Uuid>,
    /// Lay it out from this (a template's shape) when there's no template:
    /// a sales scope's work breakdown, say.
    #[serde(default)]
    pub structure: Option<project_templates::Structure>,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectChanges {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub manager_user_id: Option<Uuid>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub end_on: Option<String>,
    #[serde(default)]
    pub budget_hours: Option<f64>,
    #[serde(default)]
    pub billing_method: Option<String>,
    #[serde(default)]
    pub thresholds: Option<Vec<i16>>,
    #[serde(default)]
    pub portal_visible: Option<bool>,
    #[serde(default)]
    pub agreement_id: Option<Uuid>,
    /// Unlink the agreement.
    #[serde(default)]
    pub clear_agreement: bool,
    /// The fixed fee (or not-to-exceed cap) it bills.
    #[serde(default)]
    pub fee_amount: Option<f64>,
    /// Remove the fee.
    #[serde(default)]
    pub clear_fee: bool,
    /// The expense budget (cost).
    #[serde(default)]
    pub cost_budget: Option<f64>,
    /// Remove the expense budget.
    #[serde(default)]
    pub clear_cost_budget: bool,
    /// Whether it can be completed only once every QC item is checked.
    #[serde(default)]
    pub qc_required: Option<bool>,
    pub version: i32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    /// `on_track`, `at_risk` or `off_track`.
    pub level: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPhase {
    pub id: Uuid,
    pub name: String,
    pub position: i32,
    pub budget_hours: Option<f64>,
    pub used_hours: f64,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Milestone {
    pub id: Uuid,
    pub name: String,
    pub due_on: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub reached_at: Option<OffsetDateTime>,
    pub client_visible: bool,
    /// What reaching it bills (milestone-billed projects).
    pub amount: Option<f64>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTask {
    pub ticket_id: Uuid,
    pub reference: String,
    pub title: String,
    pub status_name: String,
    pub status_category: String,
    pub assignee_user_id: Option<Uuid>,
    pub assignee_name: Option<String>,
    pub phase_id: Option<Uuid>,
    pub estimate_hours: Option<f64>,
    pub used_hours: f64,
    pub depends_on: Vec<Uuid>,
    /// A task it depends on isn't done yet.
    pub waiting: bool,
    pub client_visible: bool,
    pub start_on: Option<String>,
    pub due_on: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: Uuid,
    org_id: Uuid,
    org_name: String,
    name: String,
    description: String,
    manager_user_id: Option<Uuid>,
    manager_name: Option<String>,
    status: String,
    start_on: String,
    end_on: Option<String>,
    budget_hours: Option<f64>,
    used_hours: f64,
    billing_method: String,
    fee_amount: Option<f64>,
    cost_budget: Option<f64>,
    expense_cost: f64,
    thresholds: Vec<i16>,
    thresholds_fired: Vec<i16>,
    portal_visible: bool,
    template_id: Option<Uuid>,
    agreement_id: Option<Uuid>,
    agreement_name: Option<String>,
    qc_required: bool,
    version: i32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub name: String,
    pub description: String,
    pub manager_user_id: Option<Uuid>,
    pub manager_name: Option<String>,
    pub status: String,
    pub start_on: String,
    pub end_on: Option<String>,
    pub budget_hours: Option<f64>,
    /// Hours logged on its tasks.
    pub used_hours: f64,
    /// Used against budget, in percent.
    pub burn_percent: Option<f64>,
    pub billing_method: String,
    /// What it bills: the fixed fee, or a not-to-exceed cap.
    pub fee_amount: Option<f64>,
    /// Its expense budget (cost).
    pub cost_budget: Option<f64>,
    /// Expenses on it (submitted, approved or paid back).
    pub expense_cost: f64,
    /// Expenses against the cost budget, in percent.
    pub cost_burn_percent: Option<f64>,
    pub thresholds: Vec<i16>,
    pub thresholds_fired: Vec<i16>,
    pub portal_visible: bool,
    pub template_id: Option<Uuid>,
    pub agreement_id: Option<Uuid>,
    pub agreement_name: Option<String>,
    pub health: Health,
    pub progress: Progress,
    pub phases: Vec<ProjectPhase>,
    pub milestones: Vec<Milestone>,
    pub tasks: Vec<ProjectTask>,
    pub scope_changes: Vec<ScopeChange>,
    /// The latest status reports, newest first.
    pub status_reports: Vec<StatusReport>,
    /// Its QC/QA checklist, project-wide items first, then by phase.
    pub qc_items: Vec<QcItem>,
    /// QC items checked off of all.
    pub qc_progress: Progress,
    /// It can't be marked completed until every QC item is checked.
    pub qc_required: bool,
    pub version: i32,
}

/// An item on a project's QC/QA checklist, and who confirmed it.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ProjectQcItem)]
pub struct QcItem {
    pub id: Uuid,
    /// The phase it checks (none: the project as a whole).
    pub phase_id: Option<Uuid>,
    pub title: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub checked_at: Option<OffsetDateTime>,
    pub checked_by: Option<Uuid>,
    pub checked_by_name: Option<String>,
    pub note: Option<String>,
}

const SELECT: &str = "SELECT p.id, p.org_id, o.name AS org_name, p.name, p.description, p.manager_user_id, \
     u.display_name AS manager_name, p.status, to_char(p.start_on, 'YYYY-MM-DD') AS start_on, \
     to_char(p.end_on, 'YYYY-MM-DD') AS end_on, p.budget_hours::float8 AS budget_hours, \
     coalesce((SELECT sum(e.minutes) FROM sd_time_entries e JOIN prj_tasks k ON k.ticket_id = e.ticket_id \
               WHERE k.project_id = p.id), 0)::float8 / 60 AS used_hours, \
     p.billing_method, p.fee_amount::float8 AS fee_amount, p.cost_budget::float8 AS cost_budget, \
     coalesce((SELECT sum(x.amount) FROM exp_entries x WHERE x.project_id = p.id \
               AND x.status IN ('submitted', 'approved', 'reimbursed')), 0)::float8 AS expense_cost, p.thresholds, p.thresholds_fired, p.portal_visible, p.template_id, \
     p.agreement_id, a.name AS agreement_name, p.qc_required, p.version \
     FROM prj_projects p JOIN organizations o ON o.id = p.org_id LEFT JOIN users u ON u.id = p.manager_user_id \
     LEFT JOIN contract_agreements a ON a.id = p.agreement_id";

fn burn(budget: Option<f64>, used: f64) -> Option<f64> {
    budget
        .filter(|b| *b > 0.0)
        .map(|b| (used / b * 1000.0).round() / 10.0)
}

/// On track, at risk or off track, and why.
fn health(row: &Row, milestones: &[Milestone], progress: &Progress, today: Date) -> Health {
    let mut reasons = Vec::new();
    let overdue: Vec<&str> = milestones
        .iter()
        .filter(|m| {
            m.reached_at.is_none()
                && m.due_on
                    .as_deref()
                    .and_then(|d| parse_date(d, "dueOn").ok())
                    .is_some_and(|d| d < today)
        })
        .map(|m| m.name.as_str())
        .collect();
    if !overdue.is_empty() {
        reasons.push(format!(
            "Overdue milestone{}: {}",
            if overdue.len() == 1 { "" } else { "s" },
            overdue.join(", ")
        ));
    }
    let burn = burn(row.budget_hours, row.used_hours);
    if burn.is_some_and(|b| b > 100.0) {
        reasons.push(format!(
            "Over budget: {:.0}% used",
            burn.unwrap_or_default()
        ));
    }
    let off = !reasons.is_empty();
    // Spending ahead of progress.
    #[allow(clippy::cast_precision_loss)]
    let done = if progress.total > 0 {
        progress.done as f64 / progress.total as f64 * 100.0
    } else {
        0.0
    };
    if let Some(b) = burn.filter(|b| *b <= 100.0 && *b > done + 25.0) {
        reasons.push(format!(
            "{b:.0}% of the budget used with {done:.0}% of tasks done"
        ));
    }
    let level = if off {
        "off_track"
    } else if reasons.is_empty() {
        "on_track"
    } else {
        "at_risk"
    };
    Health {
        level: level.into(),
        reasons,
    }
}

/// A project's phases, milestones, tasks and QC items.
type Parts = (
    Vec<ProjectPhase>,
    Vec<Milestone>,
    Vec<ProjectTask>,
    Vec<QcItem>,
);

async fn details(conn: &mut PgConnection, id: Uuid) -> DeskResult<Parts> {
    let phases: Vec<ProjectPhase> = sqlx::query_as(
        "SELECT ph.id, ph.name, ph.position, ph.budget_hours::float8 AS budget_hours, \
                coalesce((SELECT sum(e.minutes) FROM sd_time_entries e JOIN prj_tasks k ON k.ticket_id = e.ticket_id \
                          WHERE k.phase_id = ph.id), 0)::float8 / 60 AS used_hours \
           FROM prj_phases ph WHERE ph.project_id = $1 ORDER BY ph.position",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let milestones: Vec<Milestone> = sqlx::query_as(
        "SELECT id, name, to_char(due_on, 'YYYY-MM-DD') AS due_on, reached_at, client_visible, amount::float8 AS amount \
           FROM prj_milestones WHERE project_id = $1 ORDER BY position, due_on",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let tasks: Vec<ProjectTask> = sqlx::query_as(
        "SELECT k.ticket_id, t.number_prefix || '-' || t.number AS reference, t.title, s.name AS status_name, \
                s.category AS status_category, t.assignee_user_id, u.display_name AS assignee_name, k.phase_id, \
                k.estimate_hours::float8 AS estimate_hours, \
                coalesce((SELECT sum(e.minutes) FROM sd_time_entries e WHERE e.ticket_id = k.ticket_id), 0)::float8 / 60 AS used_hours, \
                k.depends_on, \
                EXISTS (SELECT 1 FROM sd_tickets d JOIN sd_statuses ds ON ds.id = d.status_id \
                         WHERE d.id = ANY(k.depends_on) AND ds.category NOT IN ('resolved', 'closed')) AS waiting, \
                k.client_visible, to_char(k.start_on, 'YYYY-MM-DD') AS start_on, \
                to_char(k.due_on, 'YYYY-MM-DD') AS due_on \
           FROM prj_tasks k JOIN sd_tickets t ON t.id = k.ticket_id JOIN sd_statuses s ON s.id = t.status_id \
           LEFT JOIN users u ON u.id = t.assignee_user_id \
          WHERE k.project_id = $1 ORDER BY k.position, t.number",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let qc: Vec<QcItem> = sqlx::query_as(
        "SELECT q.id, q.phase_id, q.title, q.checked_at, q.checked_by, u.display_name AS checked_by_name, q.note \
           FROM prj_qc_items q LEFT JOIN prj_phases ph ON ph.id = q.phase_id LEFT JOIN users u ON u.id = q.checked_by \
          WHERE q.project_id = $1 ORDER BY ph.position NULLS FIRST, q.position, q.created_at",
    )
    .bind(id)
    .fetch_all(conn)
    .await?;
    Ok((phases, milestones, tasks, qc))
}

fn assemble(
    row: Row,
    (phases, milestones, tasks, qc_items): Parts,
    scope_changes: Vec<ScopeChange>,
    status_reports: Vec<StatusReport>,
) -> Project {
    let progress = Progress {
        done: i64::try_from(
            tasks
                .iter()
                .filter(|t| matches!(t.status_category.as_str(), "resolved" | "closed"))
                .count(),
        )
        .unwrap_or(0),
        total: i64::try_from(tasks.len()).unwrap_or(0),
    };
    let health = health(
        &row,
        &milestones,
        &progress,
        OffsetDateTime::now_utc().date(),
    );
    Project {
        burn_percent: burn(row.budget_hours, row.used_hours),
        id: row.id,
        org_id: row.org_id,
        org_name: row.org_name,
        name: row.name,
        description: row.description,
        manager_user_id: row.manager_user_id,
        manager_name: row.manager_name,
        status: row.status,
        start_on: row.start_on,
        end_on: row.end_on,
        budget_hours: row.budget_hours,
        used_hours: (row.used_hours * 100.0).round() / 100.0,
        billing_method: row.billing_method,
        fee_amount: row.fee_amount,
        cost_budget: row.cost_budget,
        expense_cost: (row.expense_cost * 100.0).round() / 100.0,
        cost_burn_percent: burn(row.cost_budget, row.expense_cost),
        thresholds: row.thresholds,
        thresholds_fired: row.thresholds_fired,
        portal_visible: row.portal_visible,
        template_id: row.template_id,
        agreement_id: row.agreement_id,
        agreement_name: row.agreement_name,
        health,
        progress,
        phases,
        milestones,
        tasks,
        scope_changes,
        status_reports,
        qc_progress: Progress {
            done: i64::try_from(qc_items.iter().filter(|q| q.checked_at.is_some()).count())
                .unwrap_or(0),
            total: i64::try_from(qc_items.len()).unwrap_or(0),
        },
        qc_items,
        qc_required: row.qc_required,
        version: row.version,
    }
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> DeskResult<Project> {
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE p.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(DeskError::NotFound)?;
    let parts = details(&mut *conn, id).await?;
    let scope = project_scope::list(&mut *conn, id).await?;
    let reports = project_status::list(&mut *conn, id, 5).await?;
    Ok(assemble(row, parts, scope, reports))
}

/// Which projects to list.
#[derive(Debug, Clone, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(rename_all = "camelCase")]
pub struct Filter {
    /// One company's projects.
    pub org_id: Option<Uuid>,
    /// Words in the project's or the company's name.
    pub q: Option<String>,
    /// `planned`, `active`, `on_hold`, `completed` or `cancelled`.
    pub status: Option<String>,
    /// `on_track`, `at_risk` or `off_track`.
    pub health: Option<String>,
}

/// Projects in the transaction's scope that match, newest first.
pub async fn list(conn: &mut PgConnection, filter: &Filter) -> DeskResult<Vec<Project>> {
    let q = filter.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR p.org_id = $1) \
           AND ($2::text IS NULL OR p.name ILIKE '%' || $2 || '%' OR o.name ILIKE '%' || $2 || '%') \
           AND ($3::text IS NULL OR p.status = $3) \
         ORDER BY p.created_at DESC LIMIT 500"
    )))
    .bind(filter.org_id)
    .bind(q)
    .bind(filter.status.as_deref().filter(|s| !s.is_empty()))
    .fetch_all(&mut *conn)
    .await?;
    let health = filter.health.as_deref().filter(|h| !h.is_empty());
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let parts = details(&mut *conn, row.id).await?;
        let scope = project_scope::list(&mut *conn, row.id).await?;
        let reports = project_status::list(&mut *conn, row.id, 1).await?;
        let project = assemble(row, parts, scope, reports);
        // Health is worked out from the parts, not stored.
        if health.is_none_or(|h| project.health.level == h) {
            out.push(project);
        }
    }
    Ok(out)
}

fn check_thresholds(t: &[i16]) -> DeskResult<Vec<i16>> {
    if t.len() > 10 || t.iter().any(|v| !(1..=500).contains(v)) {
        return Err(DeskError::invalid(
            "thresholds",
            "up to 10 percentages, 1 to 500",
        ));
    }
    let mut v = t.to_vec();
    v.sort_unstable();
    v.dedup();
    Ok(v)
}

pub(crate) async fn emit(
    conn: &mut PgConnection,
    event: &'static str,
    project: Uuid,
    org: Uuid,
    mut payload: Json,
) -> DeskResult<()> {
    // Workflows for one template's projects filter on it; notices go to
    // its manager.
    let found: Option<(Option<Uuid>, Option<Uuid>)> =
        sqlx::query_as("SELECT template_id, manager_user_id FROM prj_projects WHERE id = $1")
            .bind(project)
            .fetch_optional(&mut *conn)
            .await?;
    let (template, manager) = found.unwrap_or_default();
    if let Some(o) = payload.as_object_mut() {
        o.insert("projectId".into(), json!(project));
        o.insert("templateId".into(), json!(template));
        o.insert("managerUserId".into(), json!(manager));
        o.entry("link")
            .or_insert_with(|| json!(format!("/projects/{project}")));
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(org),
            subject_type: "project",
            subject_id: project,
            payload,
        },
    )
    .await?;
    Ok(())
}

/// Where a task sits in its project.
struct TaskPlace {
    phase: Option<Uuid>,
    estimate: Option<f64>,
    position: i32,
    client_visible: bool,
    start_on: Option<Date>,
    due_on: Option<Date>,
}

/// A task ticket in a project.
async fn task_ticket(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    project: (Uuid, Uuid),
    prefix: &str,
    (title, description, assignee): (&str, &str, Option<Uuid>),
    place: TaskPlace,
) -> DeskResult<Uuid> {
    let (project_id, org) = project;
    let ticket = tickets::create(
        conn,
        ctx,
        &NewTicket {
            org_id: org,
            r#type: Some("project_task".into()),
            title: title.to_owned(),
            description: (!description.is_empty()).then(|| description.to_owned()),
            assignee_user_id: assignee,
            source: Some("project".into()),
            ..NewTicket::default()
        },
        prefix,
        None,
    )
    .await?;
    sqlx::query(
        "INSERT INTO prj_tasks (ticket_id, project_id, org_id, phase_id, estimate_hours, position, client_visible, \
                                start_on, due_on) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(ticket.id)
    .bind(project_id)
    .bind(org)
    .bind(place.phase)
    .bind(place.estimate)
    .bind(place.position)
    .bind(place.client_visible)
    .bind(place.start_on)
    .bind(place.due_on)
    .execute(&mut *conn)
    .await?;
    Ok(ticket.id)
}

/// Creates a project, laid out from its template if given: phases,
/// milestones (due their offset after the start), and task tickets
/// (assigned as `assignees` says). Raises `project.created`.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &NewProject,
) -> DeskResult<Project> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(DeskError::invalid("name", "1 to 200 characters"));
    }
    let start = parse_date(&input.start_on, "startOn")?;
    let end = input
        .end_on
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| parse_date(s, "endOn"))
        .transpose()?;
    if end.is_some_and(|e| e < start) {
        return Err(DeskError::invalid("endOn", "on or after the start"));
    }
    let billing = input
        .billing_method
        .clone()
        .unwrap_or_else(|| "time_materials".into());
    if !BILLING.contains(&billing.as_str()) {
        return Err(DeskError::invalid("billingMethod", BILLING.join(", ")));
    }
    let template = match input.template_id {
        Some(t) => Some(project_templates::get(&mut *conn, t).await?),
        None => None,
    };
    let structure = template
        .as_ref()
        .map(|t| t.structure.clone())
        .or_else(|| input.structure.clone());
    if let Some(key) = input.assignees.keys().find(|k| {
        !structure
            .as_ref()
            .is_some_and(|st| st.tasks().any(|(_, x)| &x.key == *k))
    }) {
        return Err(DeskError::invalid(
            "assignees",
            format!("the template has no task {key:?}"),
        ));
    }
    let budget = input.budget_hours.or_else(|| {
        template
            .as_ref()
            .and_then(template_budget)
            .or_else(|| structure.as_ref().and_then(structure_budget))
    });
    let thresholds = check_thresholds(input.thresholds.as_deref().unwrap_or(&[50, 75, 90, 100]))?;
    if let Some(a) = input.agreement_id {
        check_agreement(&mut *conn, a, input.org_id).await?;
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO prj_projects (id, org_id, name, description, manager_user_id, start_on, end_on, budget_hours, \
                                   billing_method, template_id, thresholds, created_by, agreement_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(name)
    .bind(input.description.trim())
    .bind(input.manager_user_id)
    .bind(start)
    .bind(end)
    .bind(budget)
    .bind(&billing)
    .bind(input.template_id)
    .bind(&thresholds)
    .bind(ctx.actor.id())
    .bind(input.agreement_id)
    .execute(&mut *conn)
    .await?;
    if let Some(st) = &structure {
        lay_out(conn, ctx, (id, input.org_id), start, st, &input.assignees).await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("project.created")
            .org(input.org_id)
            .target("project", id),
    )
    .await?;
    emit(
        &mut *conn,
        "project.created",
        id,
        input.org_id,
        json!({ "name": name, "templateId": input.template_id }),
    )
    .await?;
    get(conn, id).await
}

/// A template's phase budgets added up, if any.
fn template_budget(t: &project_templates::Template) -> Option<f64> {
    Some(
        t.structure
            .phases
            .iter()
            .filter_map(|p| p.budget_hours)
            .sum::<f64>(),
    )
    .filter(|b| *b > 0.0)
}

/// A laid-out structure's budget: its phases' budgets, else its tasks' estimates.
fn structure_budget(st: &project_templates::Structure) -> Option<f64> {
    let phases: f64 = st.phases.iter().filter_map(|p| p.budget_hours).sum();
    let tasks: f64 = st.tasks().filter_map(|(_, t)| t.estimate_hours).sum();
    Some(if phases > 0.0 { phases } else { tasks }).filter(|b| *b > 0.0)
}

/// An agreement a project of `org` may bill against: the company's own.
async fn check_agreement(conn: &mut PgConnection, agreement: Uuid, org: Uuid) -> DeskResult<()> {
    let at: Option<Uuid> =
        sqlx::query_scalar("SELECT org_id FROM contract_agreements WHERE id = $1")
            .bind(agreement)
            .fetch_optional(conn)
            .await?;
    if at == Some(org) {
        Ok(())
    } else {
        Err(DeskError::invalid(
            "agreementId",
            "one of the client's agreements",
        ))
    }
}

/// A template's QC items: the project's, then each phase's.
async fn lay_out_qc(
    conn: &mut PgConnection,
    (id, org): (Uuid, Uuid),
    structure: &project_templates::Structure,
    phase_ids: &[Uuid],
) -> DeskResult<()> {
    let qc: Vec<(Option<Uuid>, &String)> = structure
        .qc
        .iter()
        .map(|q| (None, q))
        .chain(
            structure
                .phases
                .iter()
                .zip(phase_ids)
                .flat_map(|(p, pid)| p.qc.iter().map(move |q| (Some(*pid), q))),
        )
        .collect();
    for (i, (phase, title)) in qc.into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO prj_qc_items (id, project_id, org_id, phase_id, title, position) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(org)
        .bind(phase)
        .bind(title.trim())
        .bind(i32::try_from(i).unwrap_or(0))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Completing a project that requires QC needs every item checked.
fn qc_done(current: &Project, status: &str, required: bool) -> DeskResult<()> {
    let open = current.qc_progress.total - current.qc_progress.done;
    if status == "completed" && current.status != "completed" && required && open > 0 {
        return Err(DeskError::invalid(
            "status",
            format!(
                "{open} QC item{} still to check before it's completed",
                if open == 1 { "" } else { "s" }
            ),
        ));
    }
    Ok(())
}

/// Phases, milestones and tasks from a template.
async fn lay_out(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    (id, org): (Uuid, Uuid),
    start: Date,
    structure: &project_templates::Structure,
    assignees: &BTreeMap<String, Uuid>,
) -> DeskResult<()> {
    let prefix = tickets::prefix_for(&mut *conn, org).await?;
    let mut phase_ids = Vec::new();
    for (i, p) in structure.phases.iter().enumerate() {
        let pid = Uuid::now_v7();
        sqlx::query("INSERT INTO prj_phases (id, project_id, org_id, name, position, budget_hours) VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(pid)
            .bind(id)
            .bind(org)
            .bind(&p.name)
            .bind(i32::try_from(i).unwrap_or(0))
            .bind(p.budget_hours)
            .execute(&mut *conn)
            .await?;
        phase_ids.push(pid);
    }
    lay_out_qc(&mut *conn, (id, org), structure, &phase_ids).await?;
    for (i, m) in structure.milestones.iter().enumerate() {
        sqlx::query(
            "INSERT INTO prj_milestones (id, project_id, org_id, name, due_on, client_visible, position) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(org)
        .bind(&m.name)
        .bind(start + Duration::days(i64::from(m.offset_days)))
        .bind(m.client_visible)
        .bind(i32::try_from(i).unwrap_or(0))
        .execute(&mut *conn)
        .await?;
    }
    let mut made: BTreeMap<&str, Uuid> = BTreeMap::new();
    for (n, (phase, t)) in structure.tasks().enumerate() {
        let task_start = t
            .start_offset_days
            .map(|d| start + Duration::days(i64::from(d)));
        let ticket = task_ticket(
            conn,
            ctx,
            (id, org),
            &prefix,
            (&t.title, &t.description, assignees.get(&t.key).copied()),
            TaskPlace {
                phase: phase_ids.get(phase).copied(),
                estimate: t.estimate_hours,
                position: i32::try_from(n).unwrap_or(0),
                client_visible: t.client_visible,
                start_on: task_start,
                due_on: task_start
                    .and_then(|d| t.duration_days.map(|n| d + Duration::days(i64::from(n)))),
            },
        )
        .await?;
        for s in &t.skills {
            sqlx::query(
                "INSERT INTO wf_requirements (id, target_type, target_id, skill_id, min_level) \
                 SELECT $1, 'ticket', $2, id, $4 FROM wf_skills WHERE id = $3 ON CONFLICT DO NOTHING",
            )
            .bind(Uuid::now_v7())
            .bind(ticket)
            .bind(s.skill_id)
            .bind(s.min_level)
            .execute(&mut *conn)
            .await?;
        }
        made.insert(t.key.as_str(), ticket);
    }
    for (_, t) in structure.tasks().filter(|(_, t)| !t.depends_on.is_empty()) {
        let deps: Vec<Uuid> = t
            .depends_on
            .iter()
            .filter_map(|d| made.get(d.as_str()).copied())
            .collect();
        sqlx::query("UPDATE prj_tasks SET depends_on = $2 WHERE ticket_id = $1")
            .bind(made[t.key.as_str()])
            .bind(&deps)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Changes a project (send the version you read).
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    c: &ProjectChanges,
) -> DeskResult<Project> {
    let current = get(&mut *conn, id).await?;
    if c.version != current.version {
        return Err(DeskError::VersionConflict);
    }
    let name = c
        .name
        .as_deref()
        .map_or_else(|| current.name.clone(), |n| n.trim().to_owned());
    if name.is_empty() || name.chars().count() > 200 {
        return Err(DeskError::invalid("name", "1 to 200 characters"));
    }
    let status = c.status.clone().unwrap_or(current.status.clone());
    if !STATUSES.contains(&status.as_str()) {
        return Err(DeskError::invalid("status", STATUSES.join(", ")));
    }
    let billing = c
        .billing_method
        .clone()
        .unwrap_or(current.billing_method.clone());
    if !BILLING.contains(&billing.as_str()) {
        return Err(DeskError::invalid("billingMethod", BILLING.join(", ")));
    }
    let end = match &c.end_on {
        Some(e) if e.is_empty() => None,
        Some(e) => Some(parse_date(e, "endOn")?),
        None => current
            .end_on
            .as_deref()
            .map(|e| parse_date(e, "endOn"))
            .transpose()?,
    };
    let thresholds = match &c.thresholds {
        Some(t) => check_thresholds(t)?,
        None => current.thresholds.clone(),
    };
    if c.fee_amount.is_some_and(|f| !f.is_finite() || f < 0.0) {
        return Err(DeskError::invalid("feeAmount", "zero or more"));
    }
    if c.cost_budget.is_some_and(|f| !f.is_finite() || f < 0.0) {
        return Err(DeskError::invalid("costBudget", "zero or more"));
    }
    let qc_required = c.qc_required.unwrap_or(current.qc_required);
    qc_done(&current, &status, qc_required)?;
    let agreement = if c.clear_agreement {
        None
    } else if let Some(a) = c.agreement_id {
        check_agreement(&mut *conn, a, current.org_id).await?;
        Some(a)
    } else {
        current.agreement_id
    };
    sqlx::query(
        "UPDATE prj_projects SET name = $2, description = $3, manager_user_id = $4, status = $5, end_on = $6, \
                budget_hours = $7, billing_method = $8, thresholds = $9, portal_visible = $10, agreement_id = $11, \
                fee_amount = $12::float8::numeric, cost_budget = $13::float8::numeric, qc_required = $14, \
                thresholds_fired = (SELECT coalesce(array_agg(f), '{}') FROM unnest(thresholds_fired) f WHERE f = ANY($9)), \
                version = version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(c.description.as_deref().map_or_else(|| current.description.clone(), |d| d.trim().to_owned()))
    .bind(c.manager_user_id.or(current.manager_user_id))
    .bind(&status)
    .bind(end)
    .bind(c.budget_hours.or(current.budget_hours))
    .bind(&billing)
    .bind(&thresholds)
    .bind(c.portal_visible.unwrap_or(current.portal_visible))
    .bind(agreement)
    .bind(if c.clear_fee { None } else { c.fee_amount.or(current.fee_amount) })
    .bind(if c.clear_cost_budget { None } else { c.cost_budget.or(current.cost_budget) })
    .bind(qc_required)
    .execute(&mut *conn)
    .await?;
    if status != current.status {
        emit(
            &mut *conn,
            "project.status_changed",
            id,
            current.org_id,
            json!({ "name": name, "from": current.status, "to": status }),
        )
        .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("project.updated")
            .org(current.org_id)
            .target("project", id),
    )
    .await?;
    // A bigger budget can bring burn back under thresholds already raised.
    check_budget(&mut *conn, id).await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewTask {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub phase_id: Option<Uuid>,
    #[serde(default)]
    pub assignee_user_id: Option<Uuid>,
    #[serde(default)]
    pub estimate_hours: Option<f64>,
    #[serde(default)]
    pub depends_on: Vec<Uuid>,
    #[serde(default)]
    pub client_visible: bool,
    /// `YYYY-MM-DD`.
    #[serde(default)]
    pub start_on: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
}

/// Changes to a task's place in its project (send what changes; an empty
/// date clears it).
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskChanges {
    #[serde(default)]
    pub phase_id: Option<Uuid>,
    /// Take the task out of its phase.
    #[serde(default)]
    pub clear_phase: bool,
    #[serde(default)]
    pub estimate_hours: Option<f64>,
    #[serde(default)]
    pub start_on: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
    #[serde(default)]
    pub depends_on: Option<Vec<Uuid>>,
    #[serde(default)]
    pub client_visible: Option<bool>,
}

fn task_dates(start: Option<&str>, due: Option<&str>) -> DeskResult<(Option<Date>, Option<Date>)> {
    let start = start
        .filter(|s| !s.is_empty())
        .map(|s| parse_date(s, "startOn"))
        .transpose()?;
    let due = due
        .filter(|s| !s.is_empty())
        .map(|s| parse_date(s, "dueOn"))
        .transpose()?;
    if let (Some(s), Some(d)) = (start, due)
        && d < s
    {
        return Err(DeskError::invalid("dueOn", "on or after the start"));
    }
    Ok((start, due))
}

/// Changes a task's phase, estimate, dates, dependencies or client
/// visibility.
pub async fn update_task(
    conn: &mut PgConnection,
    id: Uuid,
    ticket: Uuid,
    c: &TaskChanges,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let task = project
        .tasks
        .iter()
        .find(|t| t.ticket_id == ticket)
        .ok_or(DeskError::NotFound)?;
    if c.phase_id
        .is_some_and(|p| !project.phases.iter().any(|x| x.id == p))
    {
        return Err(DeskError::invalid("phaseId", "not a phase of this project"));
    }
    if c.estimate_hours
        .is_some_and(|h| !(0.0..=10_000.0).contains(&h))
    {
        return Err(DeskError::invalid("estimateHours", "0 to 10,000"));
    }
    let deps = c
        .depends_on
        .clone()
        .unwrap_or_else(|| task.depends_on.clone());
    if deps
        .iter()
        .any(|d| *d == ticket || !project.tasks.iter().any(|t| t.ticket_id == *d))
    {
        return Err(DeskError::invalid(
            "dependsOn",
            "other tasks of this project",
        ));
    }
    let (start, due) = task_dates(
        c.start_on.as_deref().or(task.start_on.as_deref()),
        c.due_on.as_deref().or(task.due_on.as_deref()),
    )?;
    sqlx::query(
        "UPDATE prj_tasks SET phase_id = $2, estimate_hours = $3, start_on = $4, due_on = $5, depends_on = $6, \
                client_visible = $7 WHERE ticket_id = $1",
    )
    .bind(ticket)
    .bind(if c.clear_phase {
        None
    } else {
        c.phase_id.or(task.phase_id)
    })
    .bind(c.estimate_hours.or(task.estimate_hours))
    .bind(start)
    .bind(due)
    .bind(&deps)
    .bind(c.client_visible.unwrap_or(task.client_visible))
    .execute(&mut *conn)
    .await?;
    get(conn, id).await
}

/// Adds a task (a ticket) to a project.
pub async fn add_task(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &NewTask,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    if input
        .phase_id
        .is_some_and(|p| !project.phases.iter().any(|x| x.id == p))
    {
        return Err(DeskError::invalid("phaseId", "not a phase of this project"));
    }
    if input
        .depends_on
        .iter()
        .any(|d| !project.tasks.iter().any(|t| t.ticket_id == *d))
    {
        return Err(DeskError::invalid("dependsOn", "tasks of this project"));
    }
    let (start_on, due_on) = task_dates(input.start_on.as_deref(), input.due_on.as_deref())?;
    let prefix = tickets::prefix_for(&mut *conn, project.org_id).await?;
    let position = i32::try_from(project.tasks.len()).unwrap_or(0);
    let ticket = task_ticket(
        conn,
        ctx,
        (id, project.org_id),
        &prefix,
        (&input.title, &input.description, input.assignee_user_id),
        TaskPlace {
            phase: input.phase_id,
            estimate: input.estimate_hours,
            position,
            client_visible: input.client_visible,
            start_on,
            due_on,
        },
    )
    .await?;
    sqlx::query("UPDATE prj_tasks SET depends_on = $2 WHERE ticket_id = $1")
        .bind(ticket)
        .bind(&input.depends_on)
        .execute(&mut *conn)
        .await?;
    get(conn, id).await
}

/// A phase to add to a project (at the end).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewPhase {
    pub name: String,
    #[serde(default)]
    pub budget_hours: Option<f64>,
}

/// Changes to a phase (send what changes).
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PhaseChanges {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub budget_hours: Option<f64>,
    /// Remove the phase's budget.
    #[serde(default)]
    pub clear_budget: bool,
}

fn phase_name(name: &str) -> DeskResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(DeskError::invalid("name", "1 to 200 characters"));
    }
    Ok(name.to_owned())
}

fn phase_budget(hours: Option<f64>) -> DeskResult<Option<f64>> {
    if hours.is_some_and(|h| !h.is_finite() || !(0.0..=100_000.0).contains(&h)) {
        return Err(DeskError::invalid("budgetHours", "0 to 100,000"));
    }
    Ok(hours)
}

async fn plan_audit(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    action: &'static str,
    project: &Project,
    details: Json,
) -> DeskResult<()> {
    audit::record(
        conn,
        ctx,
        AuditRecord::new(action)
            .org(project.org_id)
            .target("project", project.id)
            .details(details),
    )
    .await?;
    Ok(())
}

/// Adds a phase at the end of a project.
pub async fn add_phase(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &NewPhase,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let name = phase_name(&input.name)?;
    let budget = phase_budget(input.budget_hours)?;
    if project.phases.len() >= 100 {
        return Err(DeskError::invalid("name", "up to 100 phases"));
    }
    let phase = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO prj_phases (id, project_id, org_id, name, position, budget_hours) \
         VALUES ($1, $2, $3, $4, (SELECT coalesce(max(position), -1) + 1 FROM prj_phases WHERE project_id = $2), $5)",
    )
    .bind(phase)
    .bind(id)
    .bind(project.org_id)
    .bind(&name)
    .bind(budget)
    .execute(&mut *conn)
    .await?;
    plan_audit(
        &mut *conn,
        ctx,
        "project.phase_added",
        &project,
        json!({ "phaseId": phase, "name": name }),
    )
    .await?;
    get(conn, id).await
}

/// Renames a phase or changes its budget.
pub async fn update_phase(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    phase: Uuid,
    c: &PhaseChanges,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let current = project
        .phases
        .iter()
        .find(|p| p.id == phase)
        .ok_or(DeskError::NotFound)?;
    let name = phase_name(c.name.as_deref().unwrap_or(&current.name))?;
    let budget = if c.clear_budget {
        None
    } else {
        phase_budget(c.budget_hours.or(current.budget_hours))?
    };
    sqlx::query("UPDATE prj_phases SET name = $2, budget_hours = $3 WHERE id = $1")
        .bind(phase)
        .bind(&name)
        .bind(budget)
        .execute(&mut *conn)
        .await?;
    plan_audit(
        &mut *conn,
        ctx,
        "project.phase_updated",
        &project,
        json!({ "phaseId": phase, "from": current.name, "name": name, "budgetHours": budget }),
    )
    .await?;
    get(conn, id).await
}

/// Removes a phase; its tasks (and expenses) stay in the project with no
/// phase.
pub async fn delete_phase(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    phase: Uuid,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let current = project
        .phases
        .iter()
        .find(|p| p.id == phase)
        .ok_or(DeskError::NotFound)?;
    sqlx::query("DELETE FROM prj_phases WHERE id = $1")
        .bind(phase)
        .execute(&mut *conn)
        .await?;
    let order: Vec<Uuid> = project
        .phases
        .iter()
        .map(|p| p.id)
        .filter(|p| *p != phase)
        .collect();
    renumber(&mut *conn, &order).await?;
    plan_audit(
        &mut *conn,
        ctx,
        "project.phase_deleted",
        &project,
        json!({ "phaseId": phase, "name": current.name }),
    )
    .await?;
    get(conn, id).await
}

async fn renumber(conn: &mut PgConnection, order: &[Uuid]) -> DeskResult<()> {
    sqlx::query(
        "UPDATE prj_phases ph SET position = o.n - 1 \
           FROM unnest($1::uuid[]) WITH ORDINALITY AS o(id, n) WHERE ph.id = o.id",
    )
    .bind(order)
    .execute(conn)
    .await?;
    Ok(())
}

/// Puts a project's phases in this order (every phase, once).
pub async fn reorder_phases(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    order: &[Uuid],
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let mut want: Vec<Uuid> = order.to_vec();
    want.sort_unstable();
    want.dedup();
    let mut have: Vec<Uuid> = project.phases.iter().map(|p| p.id).collect();
    have.sort_unstable();
    if want != have || order.len() != have.len() {
        return Err(DeskError::invalid(
            "phaseIds",
            "every phase of this project, once",
        ));
    }
    renumber(&mut *conn, order).await?;
    plan_audit(
        &mut *conn,
        ctx,
        "project.phases_reordered",
        &project,
        json!({ "phaseIds": order }),
    )
    .await?;
    get(conn, id).await
}

/// An item to add to a project's QC/QA checklist.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewProjectQcItem)]
pub struct NewQcItem {
    pub title: String,
    /// The phase it checks (none: the project as a whole).
    #[serde(default)]
    pub phase_id: Option<Uuid>,
}

/// Changes to a QC item (send what changes).
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ProjectQcItemChanges)]
pub struct QcItemChanges {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub phase_id: Option<Uuid>,
    /// Make it about the project as a whole.
    #[serde(default)]
    pub clear_phase: bool,
}

/// Checking an item off (or undoing that), with an optional note.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ProjectQcCheck)]
pub struct QcCheck {
    pub checked: bool,
    #[serde(default)]
    pub note: Option<String>,
}

fn qc_title(title: &str) -> DeskResult<String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 300 {
        return Err(DeskError::invalid("title", "1 to 300 characters"));
    }
    Ok(title.to_owned())
}

fn qc_phase(project: &Project, phase: Option<Uuid>) -> DeskResult<()> {
    if phase.is_some_and(|p| !project.phases.iter().any(|x| x.id == p)) {
        return Err(DeskError::invalid("phaseId", "not a phase of this project"));
    }
    Ok(())
}

fn qc_item(project: &Project, item: Uuid) -> DeskResult<&QcItem> {
    project
        .qc_items
        .iter()
        .find(|q| q.id == item)
        .ok_or(DeskError::NotFound)
}

/// Adds an item to a project's QC/QA checklist.
pub async fn add_qc_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &NewQcItem,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let title = qc_title(&input.title)?;
    qc_phase(&project, input.phase_id)?;
    if project.qc_items.len() >= 500 {
        return Err(DeskError::invalid("title", "up to 500 QC items a project"));
    }
    let item = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO prj_qc_items (id, project_id, org_id, phase_id, title, position) \
         VALUES ($1, $2, $3, $4, $5, (SELECT coalesce(max(position), -1) + 1 FROM prj_qc_items WHERE project_id = $2))",
    )
    .bind(item)
    .bind(id)
    .bind(project.org_id)
    .bind(input.phase_id)
    .bind(&title)
    .execute(&mut *conn)
    .await?;
    plan_audit(
        &mut *conn,
        ctx,
        "project.qc_item_added",
        &project,
        json!({ "itemId": item, "title": title, "phaseId": input.phase_id }),
    )
    .await?;
    get(conn, id).await
}

/// Rewords a QC item or moves it to another phase.
pub async fn update_qc_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    item: Uuid,
    c: &QcItemChanges,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let current = qc_item(&project, item)?;
    let title = qc_title(c.title.as_deref().unwrap_or(&current.title))?;
    let phase = if c.clear_phase {
        None
    } else {
        c.phase_id.or(current.phase_id)
    };
    qc_phase(&project, phase)?;
    sqlx::query("UPDATE prj_qc_items SET title = $2, phase_id = $3 WHERE id = $1")
        .bind(item)
        .bind(&title)
        .bind(phase)
        .execute(&mut *conn)
        .await?;
    plan_audit(
        &mut *conn,
        ctx,
        "project.qc_item_updated",
        &project,
        json!({ "itemId": item, "from": current.title, "title": title, "phaseId": phase }),
    )
    .await?;
    get(conn, id).await
}

/// Removes a QC item.
pub async fn delete_qc_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    item: Uuid,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let current = qc_item(&project, item)?;
    sqlx::query("DELETE FROM prj_qc_items WHERE id = $1")
        .bind(item)
        .execute(&mut *conn)
        .await?;
    plan_audit(
        &mut *conn,
        ctx,
        "project.qc_item_deleted",
        &project,
        json!({ "itemId": item, "title": current.title }),
    )
    .await?;
    get(conn, id).await
}

/// Checks a QC item off as confirmed by whoever's acting (now, with an
/// optional note), or undoes that.
pub async fn check_qc_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    item: Uuid,
    check: &QcCheck,
) -> DeskResult<Project> {
    let project = get(&mut *conn, id).await?;
    let current = qc_item(&project, item)?;
    let note = check
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.chars().count() > 2000) {
        return Err(DeskError::invalid("note", "up to 2,000 characters"));
    }
    if check.checked {
        sqlx::query(
            "UPDATE prj_qc_items SET checked_at = now(), checked_by = $2, note = $3 WHERE id = $1",
        )
        .bind(item)
        .bind(ctx.actor.id())
        .bind(note)
        .execute(&mut *conn)
        .await?;
    } else {
        sqlx::query(
            "UPDATE prj_qc_items SET checked_at = NULL, checked_by = NULL, note = NULL WHERE id = $1",
        )
        .bind(item)
        .execute(&mut *conn)
        .await?;
    }
    plan_audit(
        &mut *conn,
        ctx,
        if check.checked {
            "project.qc_checked"
        } else {
            "project.qc_unchecked"
        },
        &project,
        json!({ "itemId": item, "title": current.title, "phaseId": current.phase_id, "note": note }),
    )
    .await?;
    get(conn, id).await
}

/// Marks a milestone reached (or not). Reaching one raises
/// `project.milestone_reached`.
pub async fn set_milestone(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    milestone: Uuid,
    reached: bool,
) -> DeskResult<Project> {
    let row: Option<(String, Option<OffsetDateTime>, Uuid)> = sqlx::query_as(
        "SELECT name, reached_at, org_id FROM prj_milestones WHERE id = $1 AND project_id = $2",
    )
    .bind(milestone)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (name, was, org) = row.ok_or(DeskError::NotFound)?;
    sqlx::query("UPDATE prj_milestones SET reached_at = CASE WHEN $2 THEN coalesce(reached_at, now()) END WHERE id = $1")
        .bind(milestone)
        .bind(reached)
        .execute(&mut *conn)
        .await?;
    if reached && was.is_none() {
        let project: String = sqlx::query_scalar("SELECT name FROM prj_projects WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
        emit(
            &mut *conn,
            "project.milestone_reached",
            id,
            org,
            json!({
                "name": project, "milestone": name, "milestoneId": milestone, "actorId": ctx.actor.id(),
            }),
        )
        .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("project.milestone")
            .org(org)
            .target("project", id)
            .details(json!({ "milestone": name, "reached": reached })),
    )
    .await?;
    get(conn, id).await
}

/// Sets what reaching a milestone bills (none: nothing).
pub async fn set_milestone_amount(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    milestone: Uuid,
    amount: Option<f64>,
) -> DeskResult<Project> {
    if amount.is_some_and(|a| !a.is_finite() || a < 0.0) {
        return Err(DeskError::invalid("amount", "zero or more"));
    }
    let org: Option<Uuid> = sqlx::query_scalar(
        "UPDATE prj_milestones SET amount = $3::float8::numeric WHERE id = $1 AND project_id = $2 RETURNING org_id",
    )
    .bind(milestone)
    .bind(id)
    .bind(amount)
    .fetch_optional(&mut *conn)
    .await?;
    let org = org.ok_or(DeskError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("project.milestone_amount")
            .org(org)
            .target("project", id)
            .details(json!({ "milestone": milestone, "amount": amount })),
    )
    .await?;
    get(conn, id).await
}

/// A project's budget state: org, name, budget hours, used hours,
/// thresholds and those raised.
type BudgetRow = (Uuid, String, Option<f64>, f64, Vec<i16>, Vec<i16>);

/// Raises `project.budget_threshold` for each threshold the project's burn
/// has reached that wasn't raised yet (and forgets thresholds it has
/// dropped back under). Called after time changes on its tasks.
pub async fn check_budget(conn: &mut PgConnection, project: Uuid) -> DeskResult<Vec<i16>> {
    let row: Option<BudgetRow> = sqlx::query_as(
        "SELECT p.org_id, p.name, p.budget_hours::float8, \
                coalesce((SELECT sum(e.minutes) FROM sd_time_entries e JOIN prj_tasks k ON k.ticket_id = e.ticket_id \
                          WHERE k.project_id = p.id), 0)::float8 / 60, p.thresholds, p.thresholds_fired \
           FROM prj_projects p WHERE p.id = $1",
    )
    .bind(project)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((org, name, budget, used, thresholds, fired)) = row else {
        return Ok(Vec::new());
    };
    let Some(percent) = burn(budget, used) else {
        return Ok(Vec::new());
    };
    let reached: Vec<i16> = thresholds
        .iter()
        .copied()
        .filter(|t| percent >= f64::from(*t))
        .collect();
    let new: Vec<i16> = reached
        .iter()
        .copied()
        .filter(|t| !fired.contains(t))
        .collect();
    if reached != fired {
        sqlx::query("UPDATE prj_projects SET thresholds_fired = $2 WHERE id = $1")
            .bind(project)
            .bind(&reached)
            .execute(&mut *conn)
            .await?;
    }
    for t in &new {
        emit(
            &mut *conn,
            "project.budget_threshold",
            project,
            org,
            json!({ "name": name, "threshold": t, "percent": percent, "usedHours": (used * 100.0).round() / 100.0, "budgetHours": budget }),
        )
        .await?;
    }
    Ok(new)
}

/// After time changes on a ticket: its project's budget check, if it's a
/// project task.
pub async fn after_time(conn: &mut PgConnection, ticket: Uuid) -> DeskResult<()> {
    let project: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM prj_tasks WHERE ticket_id = $1")
            .bind(ticket)
            .fetch_optional(&mut *conn)
            .await?;
    if let Some(p) = project {
        check_budget(conn, p).await?;
    }
    Ok(())
}

/// After a ticket's status changes: `project.task_completed` when a
/// project task is done.
pub async fn after_status(conn: &mut PgConnection, ticket: Uuid, category: &str) -> DeskResult<()> {
    if category != "resolved" {
        return Ok(());
    }
    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT k.project_id, k.org_id, t.title FROM prj_tasks k JOIN sd_tickets t ON t.id = k.ticket_id WHERE k.ticket_id = $1",
    )
    .bind(ticket)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((project, org, title)) = row {
        emit(
            conn,
            "project.task_completed",
            project,
            org,
            json!({ "taskId": ticket, "title": title }),
        )
        .await?;
    }
    Ok(())
}

/// What a client's portal shows of a project.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalProject {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub status: String,
    pub start_on: String,
    pub end_on: Option<String>,
    pub progress: Progress,
    pub milestones: Vec<Milestone>,
    /// Tasks marked for the client.
    pub tasks: Vec<PortalTask>,
    /// Scope changes sent to the client (not drafts or withdrawn ones).
    pub scope_changes: Vec<ScopeChange>,
    /// The latest status report shared with the client.
    pub latest_report: Option<StatusReport>,
    /// Support tickets related to it (sc-272) that the account sees: the
    /// company's, or only its own (filled in by the API).
    pub related_tickets: Vec<crate::portal::PortalTicket>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalTask {
    pub title: String,
    pub status_name: String,
    pub done: bool,
}

/// A company's projects as its portal shows them.
pub async fn for_portal(conn: &mut PgConnection, org_id: Uuid) -> DeskResult<Vec<PortalProject>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM prj_projects WHERE org_id = $1 AND portal_visible AND status <> 'cancelled' ORDER BY start_on DESC",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::new();
    for id in ids {
        let p = get(&mut *conn, id).await?;
        out.push(PortalProject {
            id: p.id,
            name: p.name,
            description: p.description,
            status: p.status,
            start_on: p.start_on,
            end_on: p.end_on,
            progress: p.progress,
            milestones: p
                .milestones
                .into_iter()
                .filter(|m| m.client_visible)
                .collect(),
            latest_report: p.status_reports.iter().find(|r| r.client_visible).cloned(),
            scope_changes: p
                .scope_changes
                .into_iter()
                .filter(|c| matches!(c.state.as_str(), "submitted" | "approved" | "rejected"))
                .collect(),
            tasks: p
                .tasks
                .into_iter()
                .filter(|t| t.client_visible)
                .map(|t| PortalTask {
                    done: matches!(t.status_category.as_str(), "resolved" | "closed"),
                    title: t.title,
                    status_name: t.status_name,
                })
                .collect(),
            related_tickets: Vec::new(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_burn() {
        assert_eq!(
            parse_date("2026-12-01", "x").unwrap().to_string(),
            "2026-12-01"
        );
        assert!(parse_date("12/01/2026", "x").is_err());
        assert_eq!(burn(Some(40.0), 30.0), Some(75.0));
        assert_eq!(burn(None, 30.0), None);
        assert_eq!(check_thresholds(&[90, 50, 50]).unwrap(), vec![50, 90]);
        assert!(check_thresholds(&[0]).is_err());
    }
}
