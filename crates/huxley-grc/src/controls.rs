//! The control set: what the MSP does, each control mapped to
//! requirements in any number of frameworks.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{GrcError, GrcResult, required, text};

/// How many requirements a control maps to, per framework.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ControlFrameworkCount)]
pub struct FrameworkCount {
    pub framework_id: Uuid,
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceControl)]
pub struct Control {
    pub id: Uuid,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub name: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub active: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Mappings by framework (current and older versions together).
    #[sqlx(json)]
    pub frameworks: Vec<FrameworkCount>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ComplianceControlInput)]
pub struct ControlInput {
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default = "yes")]
    pub active: bool,
    /// The version read, when changing one.
    #[serde(default)]
    pub version: Option<i32>,
}

const fn yes() -> bool {
    true
}

/// A requirement a control maps to.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ControlMapping)]
pub struct Mapping {
    pub requirement_id: Uuid,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub statement: Option<String>,
    pub framework_id: Uuid,
    pub framework_name: String,
    pub version_id: Uuid,
    pub version: String,
    /// Whether it's in the framework's current version.
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceControlDetail)]
pub struct ControlDetail {
    #[serde(flatten)]
    pub control: Control,
    pub mappings: Vec<Mapping>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ControlMappingInput)]
pub struct MapInput {
    pub requirement_ids: Vec<Uuid>,
}

const SELECT: &str = "SELECT c.id, c.ref, c.name, c.description, c.category, c.active, c.version, c.updated_at, \
        coalesce((SELECT jsonb_agg(jsonb_build_object('frameworkId', x.framework_id, 'name', x.name, 'count', x.n) \
                   ORDER BY lower(x.name)) \
            FROM (SELECT f.id AS framework_id, f.name, count(*) AS n FROM grc_control_mappings m \
                    JOIN grc_requirements r ON r.id = m.requirement_id \
                    JOIN grc_framework_versions v ON v.id = r.version_id \
                    JOIN grc_frameworks f ON f.id = v.framework_id \
                   WHERE m.control_id = c.id GROUP BY f.id, f.name) x), '[]') AS frameworks \
     FROM grc_controls c";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ControlFilter {
    /// Searches the ref, name and category.
    pub q: Option<String>,
    pub category: Option<String>,
    /// Only active (`true`) or inactive (`false`) ones.
    pub active: Option<bool>,
    /// Only those mapped to a requirement of this framework.
    pub framework_id: Option<Uuid>,
    /// Only those mapped to no requirement.
    #[serde(default)]
    pub unmapped: bool,
}

pub async fn list(conn: &mut PgConnection, f: &ControlFilter) -> GrcResult<Vec<Control>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::text IS NULL OR c.ref ILIKE $1 OR c.name ILIKE $1 OR c.category ILIKE $1) \
           AND ($2::text IS NULL OR c.category = $2) AND ($3::bool IS NULL OR c.active = $3) \
           AND ($4::uuid IS NULL OR EXISTS (SELECT 1 FROM grc_control_mappings m \
                 JOIN grc_requirements r ON r.id = m.requirement_id \
                 JOIN grc_framework_versions v ON v.id = r.version_id \
                WHERE m.control_id = c.id AND v.framework_id = $4)) \
           AND (NOT $5 OR NOT EXISTS (SELECT 1 FROM grc_control_mappings m WHERE m.control_id = c.id)) \
         ORDER BY lower(c.category) NULLS LAST, lower(c.ref)"
    )))
    .bind(crate::search_pattern(f.q.as_deref()))
    .bind(f.category.as_deref().map(str::trim).filter(|c| !c.is_empty()))
    .bind(f.active)
    .bind(f.framework_id)
    .bind(f.unmapped)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<ControlDetail> {
    let control: Control = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE c.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(GrcError::NotFound)?;
    let mappings = sqlx::query_as(
        "SELECT r.id AS requirement_id, r.ref, r.title, left(r.statement, 600) AS statement, f.id AS framework_id, \
            f.name AS framework_name, v.id AS version_id, v.version, v.current \
         FROM grc_control_mappings m JOIN grc_requirements r ON r.id = m.requirement_id \
           JOIN grc_framework_versions v ON v.id = r.version_id JOIN grc_frameworks f ON f.id = v.framework_id \
         WHERE m.control_id = $1 ORDER BY lower(f.name), v.current DESC, r.position",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(ControlDetail { control, mappings })
}

struct Clean {
    reference: String,
    name: String,
    description: Option<String>,
    category: Option<String>,
}

fn check(input: &ControlInput) -> GrcResult<Clean> {
    Ok(Clean {
        reference: required("ref", &input.reference, 40)?,
        name: required("name", &input.name, 200)?,
        description: text("description", input.description.as_deref(), 10_000)?,
        category: text("category", input.category.as_deref(), 100)?,
    })
}

fn taken(e: sqlx::Error) -> GrcError {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            GrcError::invalid("ref", "another control has this ref")
        }
        _ => GrcError::Sqlx(e),
    }
}

async fn event(conn: &mut PgConnection, kind: &'static str, id: Uuid, c: &Clean) -> GrcResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: kind,
            org_id: None,
            subject_type: "grc_control",
            subject_id: id,
            payload: json!({
                "controlId": id, "ref": c.reference, "name": c.name, "link": format!("/compliance/controls/{id}"),
            }),
        },
    )
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ControlInput,
) -> GrcResult<ControlDetail> {
    let c = check(input)?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_controls (id, ref, name, description, category, active) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(&c.reference)
    .bind(&c.name)
    .bind(&c.description)
    .bind(&c.category)
    .bind(input.active)
    .execute(&mut *conn)
    .await
    .map_err(taken)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control.created")
            .target("grc_control", id)
            .details(json!({ "ref": c.reference, "name": c.name })),
    )
    .await?;
    event(conn, "grc.control_created", id, &c).await?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ControlInput,
) -> GrcResult<ControlDetail> {
    let c = check(input)?;
    let done = sqlx::query(
        "UPDATE grc_controls SET ref = $2, name = $3, description = $4, category = $5, active = $6, \
            version = version + 1, updated_at = now() \
         WHERE id = $1 AND ($7::int IS NULL OR version = $7)",
    )
    .bind(id)
    .bind(&c.reference)
    .bind(&c.name)
    .bind(&c.description)
    .bind(&c.category)
    .bind(input.active)
    .bind(input.version)
    .execute(&mut *conn)
    .await
    .map_err(taken)?;
    if done.rows_affected() == 0 {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grc_controls WHERE id = $1)")
                .bind(id)
                .fetch_one(&mut *conn)
                .await?;
        return Err(if exists {
            GrcError::Conflict("someone else changed this control; reload it".into())
        } else {
            GrcError::NotFound
        });
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control.updated")
            .target("grc_control", id)
            .details(json!({ "ref": c.reference, "name": c.name, "active": input.active })),
    )
    .await?;
    event(conn, "grc.control_updated", id, &c).await?;
    get(conn, id).await
}

pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<()> {
    let row: Option<(String, String)> =
        sqlx::query_as("DELETE FROM grc_controls WHERE id = $1 RETURNING ref, name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(d) if crate::in_use(d.as_ref()) => GrcError::Conflict(
                    "compliance programs track this control; make it inactive instead".into(),
                ),
                _ => GrcError::Sqlx(e),
            })?;
    let (reference, name) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control.deleted")
            .target("grc_control", id)
            .details(json!({ "ref": reference, "name": name })),
    )
    .await?;
    Ok(())
}

/// Maps the control to requirements (already mapped ones are kept).
/// Headings can't be mapped.
pub async fn map(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    requirements: &[Uuid],
) -> GrcResult<ControlDetail> {
    if requirements.is_empty() || requirements.len() > 500 {
        return Err(GrcError::invalid("requirementIds", "1 to 500 requirements"));
    }
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grc_controls WHERE id = $1)")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    if !exists {
        return Err(GrcError::NotFound);
    }
    let usable: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM grc_requirements WHERE id = ANY($1) AND assessable",
    )
    .bind(requirements)
    .fetch_one(&mut *conn)
    .await?;
    let mut unique = requirements.to_vec();
    unique.sort_unstable();
    unique.dedup();
    if usable != i64::try_from(unique.len()).unwrap_or(i64::MAX) {
        return Err(GrcError::invalid(
            "requirementIds",
            "each must be a requirement to implement, not a heading",
        ));
    }
    let added = sqlx::query(
        "INSERT INTO grc_control_mappings (control_id, requirement_id) SELECT $1, unnest($2::uuid[]) \
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(&unique)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if added > 0 {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("grc_control.mapped")
                .target("grc_control", id)
                .details(json!({ "requirementIds": unique, "added": added })),
        )
        .await?;
    }
    get(conn, id).await
}

pub async fn unmap(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    requirement: Uuid,
) -> GrcResult<()> {
    let done = sqlx::query(
        "DELETE FROM grc_control_mappings WHERE control_id = $1 AND requirement_id = $2",
    )
    .bind(id)
    .bind(requirement)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(GrcError::NotFound);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_control.unmapped")
            .target("grc_control", id)
            .details(json!({ "requirementId": requirement })),
    )
    .await?;
    Ok(())
}
