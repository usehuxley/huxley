//! Compliance programs (ADR-097): an organization's compliance against
//! framework versions.
//!
//! - **Applicability:** a requirement applies by default (when the
//!   framework has a profile in the program, only if it's in the profile).
//!   Decisions that differ are kept, with a justification when a
//!   requirement doesn't apply.
//! - **Controls in scope** are the active controls mapped to applicable
//!   requirements. Each has an implementation status, an owner, and a
//!   responsibility (MSP, client, shared, or a third party): the shared
//!   responsibility matrix.
//! - **A requirement's status** follows its controls (ignoring those not
//!   applicable in the program): met when all are implemented; partial
//!   when some are implemented or partial; not met otherwise; a gap when
//!   no control maps to it.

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

use crate::{GrcError, GrcResult, required, text};

/// Dates as `YYYY-MM-DD` in JSON.
pub(crate) mod date {
    time::serde::format_description!(ymd, Date, "[year]-[month]-[day]");
    pub(crate) use ymd::option;

    pub(crate) mod required {
        pub(crate) use super::ymd::{deserialize, serialize};
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = ComplianceProgramStatus)]
pub enum ProgramStatus {
    Active,
    Archived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = ImplementationStatus)]
pub enum ImplStatus {
    NotStarted,
    Planned,
    Partial,
    Implemented,
    NotApplicable,
}

impl ImplStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::Planned => "planned",
            Self::Partial => "partial",
            Self::Implemented => "implemented",
            Self::NotApplicable => "not_applicable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Responsibility {
    Msp,
    Client,
    Shared,
    ThirdParty,
}

impl Responsibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Msp => "msp",
            Self::Client => "client",
            Self::Shared => "shared",
            Self::ThirdParty => "third_party",
        }
    }
}

/// Where a requirement stands in a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum RequirementStatus {
    Met,
    Partial,
    NotMet,
    /// No control maps to it.
    Gap,
    NotApplicable,
}

impl RequirementStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::Partial => "partial",
            Self::NotMet => "not_met",
            Self::Gap => "gap",
            Self::NotApplicable => "not_applicable",
        }
    }
}

/// How a framework stands in a program.
#[derive(Debug, Clone, Default, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Posture {
    pub applicable: i64,
    pub met: i64,
    pub partial: i64,
    pub not_met: i64,
    pub gap: i64,
    pub not_applicable: i64,
    /// Met, with partial counting half, over applicable: 0 to 100.
    #[sqlx(skip)]
    pub score: i64,
}

impl Posture {
    fn scored(mut self) -> Self {
        self.score = if self.applicable > 0 {
            (self.met * 200 + self.partial * 100 + self.applicable) / (self.applicable * 2)
        } else {
            0
        };
        self
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProgramFramework {
    pub version_id: Uuid,
    pub framework_id: Uuid,
    pub framework_name: String,
    pub version: String,
    /// Whether this is the framework's current version.
    pub current: bool,
    pub profile_id: Option<Uuid>,
    pub profile_name: Option<String>,
    #[sqlx(skip)]
    pub posture: Posture,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceProgram)]
pub struct Program {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub name: String,
    pub description: Option<String>,
    pub scope: Option<String>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    pub status: ProgramStatus,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    #[sqlx(skip)]
    pub frameworks: Vec<ProgramFramework>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrameworkChoice {
    pub version_id: Uuid,
    #[serde(default)]
    pub profile_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ComplianceProgramInput)]
pub struct ProgramInput {
    pub org_id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default)]
    pub frameworks: Vec<FrameworkChoice>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ComplianceProgramUpdate)]
pub struct ProgramUpdate {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    pub status: ProgramStatus,
    pub version: i32,
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ProgramFilter {
    pub org_id: Option<Uuid>,
    /// Archived ones are left out unless asked for.
    #[serde(default)]
    pub archived: bool,
    /// Searches the program's and the organization's names.
    pub q: Option<String>,
}

/// A control as it stands against one requirement in a program.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequirementControl {
    pub id: Uuid,
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
    pub status: ImplStatus,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProgramRequirement {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub statement: Option<String>,
    pub depth: i16,
    pub assessable: bool,
    pub applicable: bool,
    /// Whether applicability was decided here (rather than the default).
    pub decided: bool,
    pub justification: Option<String>,
    /// None for headings.
    pub status: Option<RequirementStatus>,
    #[sqlx(json)]
    pub controls: Vec<RequirementControl>,
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ProgramRequirementFilter {
    /// The framework version (one in the program).
    pub version_id: Uuid,
    pub status: Option<RequirementStatus>,
    pub q: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplicabilityInput {
    pub requirement_ids: Vec<Uuid>,
    /// `null` goes back to the default.
    pub applicable: Option<bool>,
    /// Needed when they don't apply.
    #[serde(default)]
    pub justification: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProgramControl {
    pub control_id: Uuid,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub name: String,
    pub category: Option<String>,
    pub description: Option<String>,
    pub status: ImplStatus,
    pub responsibility: Responsibility,
    pub third_party: Option<String>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    pub notes: Option<String>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub target_date: Option<Date>,
    /// The implementation's version (0 when none is recorded yet).
    pub version: i32,
    /// Applicable requirements in the program it maps to.
    pub requirement_count: i64,
    /// Current evidence (not superseded, not past its date).
    pub evidence_count: i64,
    /// Evidence past its date and not replaced.
    pub expired_count: i64,
    /// Whether every active test with a result last passed (None: no
    /// results yet).
    pub tests_passing: Option<bool>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImplementationInput {
    pub status: ImplStatus,
    pub responsibility: Responsibility,
    #[serde(default)]
    pub third_party: Option<String>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default, with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub target_date: Option<Date>,
    /// The version read (0 when none was recorded).
    pub version: i32,
}

const PROGRAM: &str = "SELECT p.id, p.org_id, o.name AS org_name, p.name, p.description, p.scope, p.owner_id, \
        u.display_name AS owner_name, p.status, p.version, p.updated_at \
     FROM grc_programs p JOIN organizations o ON o.id = p.org_id LEFT JOIN users u ON u.id = p.owner_id";

/// Each requirement of a program's framework version, with its
/// applicability, status and controls. `$1` is the program, `$2` the
/// version.
const REQUIREMENTS: &str = "WITH pf AS (SELECT version_id, profile_id FROM grc_program_frameworks \
        WHERE program_id = $1 AND version_id = $2), \
    req AS (SELECT r.id, r.parent_id, r.ref, r.title, r.kind, r.statement, r.depth, r.position, r.assessable, \
            coalesce(a.applicable, CASE WHEN pf.profile_id IS NULL THEN true ELSE EXISTS ( \
                SELECT 1 FROM grc_profile_requirements pr WHERE pr.profile_id = pf.profile_id AND pr.requirement_id = r.id) END) \
              AS applicable, \
            a.requirement_id IS NOT NULL AS decided, a.justification \
        FROM grc_requirements r JOIN pf ON pf.version_id = r.version_id \
        LEFT JOIN grc_applicability a ON a.program_id = $1 AND a.requirement_id = r.id), \
    ctl AS (SELECT m.requirement_id, c.id, c.ref, c.name, coalesce(i.status, 'not_started') AS status \
        FROM grc_control_mappings m JOIN grc_controls c ON c.id = m.control_id AND c.active \
        LEFT JOIN grc_control_implementations i ON i.program_id = $1 AND i.control_id = c.id \
        WHERE m.requirement_id IN (SELECT id FROM req WHERE assessable)), \
    rows AS (SELECT req.*, \
        CASE WHEN NOT req.assessable THEN NULL \
             WHEN NOT req.applicable THEN 'not_applicable' \
             WHEN NOT EXISTS (SELECT 1 FROM ctl WHERE ctl.requirement_id = req.id AND ctl.status <> 'not_applicable') THEN 'gap' \
             WHEN NOT EXISTS (SELECT 1 FROM ctl WHERE ctl.requirement_id = req.id AND ctl.status NOT IN ('implemented', 'not_applicable')) THEN 'met' \
             WHEN EXISTS (SELECT 1 FROM ctl WHERE ctl.requirement_id = req.id AND ctl.status IN ('implemented', 'partial')) THEN 'partial' \
             ELSE 'not_met' END AS status, \
        coalesce((SELECT jsonb_agg(jsonb_build_object('id', ctl.id, 'ref', ctl.ref, 'name', ctl.name, 'status', ctl.status) \
                   ORDER BY lower(ctl.ref)) FROM ctl WHERE ctl.requirement_id = req.id), '[]') AS controls \
        FROM req)";

async fn posture(conn: &mut PgConnection, program: Uuid, version: Uuid) -> GrcResult<Posture> {
    let p: Posture = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{REQUIREMENTS} SELECT \
            count(*) FILTER (WHERE status IS NOT NULL AND status <> 'not_applicable') AS applicable, \
            count(*) FILTER (WHERE status = 'met') AS met, \
            count(*) FILTER (WHERE status = 'partial') AS partial, \
            count(*) FILTER (WHERE status = 'not_met') AS not_met, \
            count(*) FILTER (WHERE status = 'gap') AS gap, \
            count(*) FILTER (WHERE status = 'not_applicable') AS not_applicable \
         FROM rows"
    )))
    .bind(program)
    .bind(version)
    .fetch_one(conn)
    .await?;
    Ok(p.scored())
}

async fn frameworks_of(conn: &mut PgConnection, program: Uuid) -> GrcResult<Vec<ProgramFramework>> {
    let mut out: Vec<ProgramFramework> = sqlx::query_as(
        "SELECT pf.version_id, f.id AS framework_id, f.name AS framework_name, v.version, v.current, \
            pf.profile_id, pr.name AS profile_name \
         FROM grc_program_frameworks pf JOIN grc_framework_versions v ON v.id = pf.version_id \
           JOIN grc_frameworks f ON f.id = v.framework_id LEFT JOIN grc_profiles pr ON pr.id = pf.profile_id \
         WHERE pf.program_id = $1 ORDER BY lower(f.name)",
    )
    .bind(program)
    .fetch_all(&mut *conn)
    .await?;
    for f in &mut out {
        f.posture = posture(conn, program, f.version_id).await?;
    }
    Ok(out)
}

/// Programs the scope can see, by organization then name.
pub async fn list(conn: &mut PgConnection, f: &ProgramFilter) -> GrcResult<Vec<Program>> {
    let mut sql = format!("{PROGRAM} WHERE true");
    if f.org_id.is_some() {
        sql.push_str(" AND p.org_id = $1");
    }
    if !f.archived {
        sql.push_str(" AND p.status = 'active'");
    }
    let search = crate::search_pattern(f.q.as_deref());
    if search.is_some() {
        let n = if f.org_id.is_some() { 2 } else { 1 };
        let _ = write!(sql, " AND (p.name ILIKE ${n} OR o.name ILIKE ${n})");
    }
    sql.push_str(" ORDER BY lower(o.name), lower(p.name) LIMIT 500");
    let mut q = sqlx::query_as(sqlx::AssertSqlSafe(sql));
    if let Some(org) = f.org_id {
        q = q.bind(org);
    }
    if let Some(s) = search {
        q = q.bind(s);
    }
    let mut out: Vec<Program> = q.fetch_all(&mut *conn).await?;
    for p in &mut out {
        p.frameworks = frameworks_of(conn, p.id).await?;
    }
    Ok(out)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<Program> {
    let mut p: Program = sqlx::query_as(sqlx::AssertSqlSafe(format!("{PROGRAM} WHERE p.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(GrcError::NotFound)?;
    p.frameworks = frameworks_of(conn, id).await?;
    Ok(p)
}

/// The organization a program belongs to.
pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM grc_programs WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

async fn check_owner(conn: &mut PgConnection, owner: Option<Uuid>) -> GrcResult<()> {
    if let Some(owner) = owner {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
            .bind(owner)
            .fetch_one(conn)
            .await?;
        if !ok {
            return Err(GrcError::invalid("ownerId", "no such user"));
        }
    }
    Ok(())
}

async fn check_choice(conn: &mut PgConnection, c: &FrameworkChoice) -> GrcResult<()> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grc_framework_versions WHERE id = $1)")
            .bind(c.version_id)
            .fetch_one(&mut *conn)
            .await?;
    if !exists {
        return Err(GrcError::invalid("versionId", "no such framework version"));
    }
    if let Some(p) = c.profile_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM grc_profiles WHERE id = $1 AND version_id = $2)",
        )
        .bind(p)
        .bind(c.version_id)
        .fetch_one(conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "profileId",
                "not a profile of that framework version",
            ));
        }
    }
    Ok(())
}

async fn event(
    conn: &mut PgConnection,
    kind: &'static str,
    org: Uuid,
    program: Uuid,
    payload: serde_json::Value,
) -> GrcResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: kind,
            org_id: Some(org),
            subject_type: "grc_program",
            subject_id: program,
            payload,
        },
    )
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ProgramInput,
) -> GrcResult<Program> {
    let name = required("name", &input.name, 200)?;
    let description = text("description", input.description.as_deref(), 4_000)?;
    let scope = text("scope", input.scope.as_deref(), 4_000)?;
    check_owner(&mut *conn, input.owner_id).await?;
    for c in &input.frameworks {
        check_choice(&mut *conn, c).await?;
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_programs (id, org_id, name, description, scope, owner_id) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(&name)
    .bind(&description)
    .bind(&scope)
    .bind(input.owner_id)
    .execute(&mut *conn)
    .await?;
    for c in &input.frameworks {
        sqlx::query(
            "INSERT INTO grc_program_frameworks (program_id, org_id, version_id, profile_id) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (program_id, version_id) DO UPDATE SET profile_id = EXCLUDED.profile_id",
        )
        .bind(id)
        .bind(input.org_id)
        .bind(c.version_id)
        .bind(c.profile_id)
        .execute(&mut *conn)
        .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.created")
            .org(input.org_id)
            .target("grc_program", id)
            .details(json!({ "name": name, "frameworks": input.frameworks.len() })),
    )
    .await?;
    event(
        conn,
        "grc.program_created",
        input.org_id,
        id,
        json!({ "programId": id, "name": name, "link": format!("/compliance/programs/{id}") }),
    )
    .await?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ProgramUpdate,
) -> GrcResult<Program> {
    let name = required("name", &input.name, 200)?;
    let description = text("description", input.description.as_deref(), 4_000)?;
    let scope = text("scope", input.scope.as_deref(), 4_000)?;
    check_owner(&mut *conn, input.owner_id).await?;
    let org: Option<Uuid> = sqlx::query_scalar(
        "UPDATE grc_programs SET name = $2, description = $3, scope = $4, owner_id = $5, status = $6, \
            version = version + 1, updated_at = now() WHERE id = $1 AND version = $7 RETURNING org_id",
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(&scope)
    .bind(input.owner_id)
    .bind(input.status)
    .bind(input.version)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(org) = org else {
        return Err(match org_of(&mut *conn, id).await? {
            Some(_) => GrcError::Conflict("someone else changed this program; reload it".into()),
            None => GrcError::NotFound,
        });
    };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.updated")
            .org(org)
            .target("grc_program", id)
            .details(json!({ "name": name, "status": input.status })),
    )
    .await?;
    get(conn, id).await
}

/// Adds a framework version to a program, or changes its profile.
pub async fn set_framework(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    choice: &FrameworkChoice,
) -> GrcResult<Program> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    check_choice(&mut *conn, choice).await?;
    sqlx::query(
        "INSERT INTO grc_program_frameworks (program_id, org_id, version_id, profile_id) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (program_id, version_id) DO UPDATE SET profile_id = EXCLUDED.profile_id",
    )
    .bind(id)
    .bind(org)
    .bind(choice.version_id)
    .bind(choice.profile_id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.framework_set")
            .org(org)
            .target("grc_program", id)
            .details(json!({ "versionId": choice.version_id, "profileId": choice.profile_id })),
    )
    .await?;
    get(conn, id).await
}

/// Takes a framework version out of a program, with its applicability
/// decisions.
pub async fn remove_framework(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    version: Uuid,
) -> GrcResult<()> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    let done =
        sqlx::query("DELETE FROM grc_program_frameworks WHERE program_id = $1 AND version_id = $2")
            .bind(id)
            .bind(version)
            .execute(&mut *conn)
            .await?;
    if done.rows_affected() == 0 {
        return Err(GrcError::NotFound);
    }
    sqlx::query(
        "DELETE FROM grc_applicability a USING grc_requirements r \
         WHERE a.program_id = $1 AND a.requirement_id = r.id AND r.version_id = $2",
    )
    .bind(id)
    .bind(version)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.framework_removed")
            .org(org)
            .target("grc_program", id)
            .details(json!({ "versionId": version })),
    )
    .await?;
    Ok(())
}

async fn in_program(conn: &mut PgConnection, id: Uuid, version: Uuid) -> GrcResult<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM grc_program_frameworks WHERE program_id = $1 AND version_id = $2)",
    )
    .bind(id)
    .bind(version)
    .fetch_one(conn)
    .await?;
    if ok { Ok(()) } else { Err(GrcError::NotFound) }
}

/// A framework's requirements in a program, in document order.
pub async fn requirements(
    conn: &mut PgConnection,
    id: Uuid,
    f: &ProgramRequirementFilter,
) -> GrcResult<Vec<ProgramRequirement>> {
    in_program(&mut *conn, id, f.version_id).await?;
    let mut sql = format!(
        "{REQUIREMENTS} SELECT id, parent_id, ref, title, kind, statement, depth, assessable, applicable, decided, \
            justification, status, controls FROM rows WHERE true"
    );
    let q =
        f.q.as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| {
                format!(
                    "%{}%",
                    q.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            });
    if q.is_some() {
        sql.push_str(" AND (ref ILIKE $3 OR title ILIKE $3 OR statement ILIKE $3)");
    }
    if f.status.is_some() {
        sql.push_str(if q.is_some() {
            " AND status = $4"
        } else {
            " AND status = $3"
        });
    }
    sql.push_str(" ORDER BY position");
    let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(f.version_id);
    if let Some(q) = &q {
        query = query.bind(q);
    }
    if let Some(s) = f.status {
        query = query.bind(s.as_str());
    }
    Ok(query.fetch_all(conn).await?)
}

/// Decides whether requirements apply (or, with `applicable: null`,
/// returns them to the default).
pub async fn set_applicability(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ApplicabilityInput,
) -> GrcResult<u64> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    if input.requirement_ids.is_empty() || input.requirement_ids.len() > 2_000 {
        return Err(GrcError::invalid(
            "requirementIds",
            "1 to 2,000 requirements",
        ));
    }
    let justification = text("justification", input.justification.as_deref(), 2_000)?;
    if input.applicable == Some(false) && justification.is_none() {
        return Err(GrcError::invalid(
            "justification",
            "say why they don't apply",
        ));
    }
    // Only assessable requirements of the program's frameworks.
    let valid: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM grc_requirements r JOIN grc_program_frameworks pf \
           ON pf.version_id = r.version_id AND pf.program_id = $1 \
         WHERE r.id = ANY($2) AND r.assessable",
    )
    .bind(id)
    .bind(&input.requirement_ids)
    .fetch_one(&mut *conn)
    .await?;
    let mut unique = input.requirement_ids.clone();
    unique.sort_unstable();
    unique.dedup();
    if valid != i64::try_from(unique.len()).unwrap_or(i64::MAX) {
        return Err(GrcError::invalid(
            "requirementIds",
            "each must be a requirement (not a heading) of a framework in this program",
        ));
    }
    let changed = match input.applicable {
        None => sqlx::query("DELETE FROM grc_applicability WHERE program_id = $1 AND requirement_id = ANY($2)")
            .bind(id)
            .bind(&unique)
            .execute(&mut *conn)
            .await?
            .rows_affected(),
        Some(applicable) => sqlx::query(
            "INSERT INTO grc_applicability (program_id, org_id, requirement_id, applicable, justification, decided_by) \
             SELECT $1, $2, unnest($3::uuid[]), $4, $5, $6 \
             ON CONFLICT (program_id, requirement_id) DO UPDATE SET applicable = EXCLUDED.applicable, \
                justification = EXCLUDED.justification, decided_by = EXCLUDED.decided_by, decided_at = now()",
        )
        .bind(id)
        .bind(org)
        .bind(&unique)
        .bind(applicable)
        .bind(&justification)
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await?
        .rows_affected(),
    };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.applicability_set")
            .org(org)
            .target("grc_program", id)
            .details(json!({
                "requirementIds": unique, "applicable": input.applicable, "justification": justification,
            })),
    )
    .await?;
    event(
        conn,
        "grc.applicability_changed",
        org,
        id,
        json!({ "programId": id, "requirements": unique.len(), "applicable": input.applicable }),
    )
    .await?;
    Ok(changed)
}

/// The controls in a program's scope, with how each is implemented.
pub async fn controls(conn: &mut PgConnection, id: Uuid) -> GrcResult<Vec<ProgramControl>> {
    org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    // Applicable requirements across the program's versions.
    let rows: Vec<ProgramControl> = sqlx::query_as(
        "WITH applicable AS ( \
            SELECT r.id FROM grc_requirements r JOIN grc_program_frameworks pf ON pf.version_id = r.version_id \
            LEFT JOIN grc_applicability a ON a.program_id = $1 AND a.requirement_id = r.id \
            WHERE pf.program_id = $1 AND r.assessable AND coalesce(a.applicable, CASE WHEN pf.profile_id IS NULL THEN true \
              ELSE EXISTS (SELECT 1 FROM grc_profile_requirements pr WHERE pr.profile_id = pf.profile_id \
                AND pr.requirement_id = r.id) END)), \
         scoped AS ( \
            SELECT m.control_id, count(DISTINCT m.requirement_id) AS n FROM grc_control_mappings m \
            WHERE m.requirement_id IN (SELECT id FROM applicable) GROUP BY m.control_id \
            UNION ALL \
            SELECT i.control_id, 0 FROM grc_control_implementations i WHERE i.program_id = $1 \
            UNION ALL \
            SELECT t.control_id, 0 FROM grc_control_tests t WHERE t.program_id = $1), \
         counted AS (SELECT control_id, max(n) AS n FROM scoped GROUP BY control_id) \
         SELECT c.id AS control_id, c.ref, c.name, c.category, c.description, \
            coalesce(i.status, 'not_started') AS status, coalesce(i.responsibility, 'msp') AS responsibility, \
            i.third_party, i.owner_id, u.display_name AS owner_name, i.notes, i.target_date, \
            coalesce(i.version, 0) AS version, counted.n AS requirement_count, i.updated_at, \
            (SELECT count(*) FROM grc_evidence e WHERE e.program_id = $1 AND e.control_id = c.id \
               AND e.superseded_by IS NULL AND (e.valid_until IS NULL OR e.valid_until >= current_date)) AS evidence_count, \
            (SELECT count(*) FROM grc_evidence e WHERE e.program_id = $1 AND e.control_id = c.id \
               AND e.superseded_by IS NULL AND e.valid_until < current_date) AS expired_count, \
            (SELECT bool_and(t.last_result = 'pass') FROM grc_control_tests t WHERE t.program_id = $1 \
               AND t.control_id = c.id AND t.active AND t.last_result IS NOT NULL) AS tests_passing \
         FROM counted JOIN grc_controls c ON c.id = counted.control_id \
         LEFT JOIN grc_control_implementations i ON i.program_id = $1 AND i.control_id = c.id \
         LEFT JOIN users u ON u.id = i.owner_id \
         WHERE c.active OR i.control_id IS NOT NULL \
         ORDER BY lower(c.category) NULLS LAST, lower(c.ref)",
    )
    .bind(id)
    .fetch_all(conn)
    .await?;
    Ok(rows)
}

/// Records how a control is implemented in a program.
pub async fn set_implementation(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    control: Uuid,
    input: &ImplementationInput,
) -> GrcResult<ProgramControl> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grc_controls WHERE id = $1)")
            .bind(control)
            .fetch_one(&mut *conn)
            .await?;
    if !exists {
        return Err(GrcError::NotFound);
    }
    check_owner(&mut *conn, input.owner_id).await?;
    let notes = text("notes", input.notes.as_deref(), 10_000)?;
    let third_party = text("thirdParty", input.third_party.as_deref(), 200)?;
    if input.responsibility == Responsibility::ThirdParty && third_party.is_none() {
        return Err(GrcError::invalid("thirdParty", "name the third party"));
    }
    let before: Option<(String, i32)> = sqlx::query_as(
        "SELECT status, version FROM grc_control_implementations WHERE program_id = $1 AND control_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(control)
    .fetch_optional(&mut *conn)
    .await?;
    let current = before.as_ref().map_or(0, |(_, v)| *v);
    if current != input.version {
        return Err(GrcError::Conflict(
            "someone else changed this control's implementation; reload it".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO grc_control_implementations (program_id, org_id, control_id, status, responsibility, third_party, \
            owner_id, notes, target_date, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         ON CONFLICT (program_id, control_id) DO UPDATE SET status = EXCLUDED.status, \
            responsibility = EXCLUDED.responsibility, third_party = EXCLUDED.third_party, owner_id = EXCLUDED.owner_id, \
            notes = EXCLUDED.notes, target_date = EXCLUDED.target_date, updated_by = EXCLUDED.updated_by, \
            updated_at = now(), version = grc_control_implementations.version + 1",
    )
    .bind(id)
    .bind(org)
    .bind(control)
    .bind(input.status)
    .bind(input.responsibility)
    .bind(&third_party)
    .bind(input.owner_id)
    .bind(&notes)
    .bind(input.target_date)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let was = before.map(|(s, _)| s);
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_program.control_set")
            .org(org)
            .target("grc_program", id)
            .details(json!({
                "controlId": control, "status": input.status, "was": was, "responsibility": input.responsibility,
            })),
    )
    .await?;
    if was.as_deref() != Some(input.status.as_str()) {
        event(
            &mut *conn,
            "control.status_changed",
            org,
            id,
            json!({
                "programId": id, "controlId": control, "status": input.status,
                "was": was.unwrap_or_else(|| "not_started".to_owned()),
                "link": format!("/compliance/programs/{id}?tab=controls"),
            }),
        )
        .await?;
    }
    controls(conn, id)
        .await?
        .into_iter()
        .find(|c| c.control_id == control)
        .ok_or(GrcError::NotFound)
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

/// The Statement of Applicability for one framework in a program, as CSV:
/// each requirement, whether it applies and why not, its status, and the
/// controls that meet it.
pub async fn statement_of_applicability(
    conn: &mut PgConnection,
    id: Uuid,
    version: Uuid,
) -> GrcResult<String> {
    let rows = requirements(
        conn,
        id,
        &ProgramRequirementFilter {
            version_id: version,
            status: None,
            q: None,
        },
    )
    .await?;
    let mut out = String::from("ref,title,applicable,justification,status,controls\n");
    for r in rows.iter().filter(|r| r.assessable) {
        let controls = r
            .controls
            .iter()
            .map(|c| format!("{} ({})", c.reference, c.status.as_str()))
            .collect::<Vec<_>>()
            .join("; ");
        let line = [
            csv_field(&r.reference),
            csv_field(
                r.title
                    .as_deref()
                    .or(r.statement.as_deref())
                    .unwrap_or_default(),
            ),
            (if r.applicable { "yes" } else { "no" }).to_owned(),
            csv_field(r.justification.as_deref().unwrap_or_default()),
            r.status.map_or("", RequirementStatus::as_str).to_owned(),
            csv_field(&controls),
        ];
        out.push_str(&line.join(","));
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_counts_partial_as_half() {
        let p = Posture {
            applicable: 4,
            met: 2,
            partial: 1,
            ..Posture::default()
        }
        .scored();
        assert_eq!(p.score, 63); // (2 + 0.5) / 4 = 62.5, rounded
        assert_eq!(Posture::default().scored().score, 0);
    }

    #[test]
    fn csv_fields_are_quoted_and_defused() {
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("=cmd"), "'=cmd");
    }
}
