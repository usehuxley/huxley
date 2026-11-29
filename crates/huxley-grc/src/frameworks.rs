//! Frameworks, their versions and requirements, as stored.

use std::collections::HashMap;
use std::fmt::Write as _;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::format::{Flat, Framework};
use crate::{GrcError, GrcResult};

/// Where a framework version came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = FrameworkSource)]
pub enum Source {
    Builtin,
    Import,
    Pack,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = FrameworkProfile)]
pub struct ProfileSummary {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub requirement_count: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = FrameworkVersion)]
pub struct VersionSummary {
    pub id: Uuid,
    pub version: String,
    pub current: bool,
    pub source: Source,
    pub requirement_count: i32,
    /// Requirements to implement (not headings).
    pub assessable_count: i64,
    /// Of those, how many at least one control maps to.
    pub mapped_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub imported_at: OffsetDateTime,
    #[sqlx(skip)]
    pub profiles: Vec<ProfileSummary>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceFramework)]
pub struct FrameworkInfo {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
    pub licence: Option<String>,
    pub builtin: bool,
    /// Newest first; the current one is marked.
    #[sqlx(skip)]
    pub versions: Vec<VersionSummary>,
}

/// The result of an import.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = FrameworkImport)]
pub struct Imported {
    pub framework_id: Uuid,
    pub version_id: Uuid,
    /// False when this exact version was already there.
    pub created: bool,
    /// Control mappings carried over from the previous current version,
    /// by matching requirement refs.
    pub carried_mappings: u64,
}

/// What a requirements list includes.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct RequirementFilter {
    /// Text in the ref, title or statement.
    pub q: Option<String>,
    /// Only requirements in this profile.
    pub profile_id: Option<Uuid>,
    /// Only assessable requirements no control maps to.
    #[serde(default)]
    pub unmapped: bool,
}

/// A control, as shown beside a requirement.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = MappedControl)]
pub struct ControlRef {
    pub id: Uuid,
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceRequirement)]
pub struct RequirementRow {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub statement: Option<String>,
    pub assessable: bool,
    pub depth: i16,
    #[sqlx(json)]
    pub controls: Vec<ControlRef>,
}

/// One requirement in full, with where it sits.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ComplianceRequirementDetail)]
pub struct RequirementDetail {
    pub id: Uuid,
    pub version_id: Uuid,
    pub framework_id: Uuid,
    pub framework_name: String,
    pub version: String,
    pub parent_id: Option<Uuid>,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub statement: Option<String>,
    pub guidance: Option<String>,
    pub assessable: bool,
    #[sqlx(json)]
    pub controls: Vec<ControlRef>,
}

/// A requirement found by search, for picking one to map.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = RequirementSearchHit)]
pub struct RequirementHit {
    pub id: Uuid,
    #[serde(rename = "ref")]
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub title: Option<String>,
    pub statement: Option<String>,
    pub framework_id: Uuid,
    pub framework_name: String,
    pub version_id: Uuid,
    pub version: String,
}

fn digest(framework: &Framework) -> String {
    // A tuple of structs serializes in a fixed order, whatever serde_json's
    // map features (a `json!` object's key order isn't fixed).
    let body =
        serde_json::to_vec(&(&framework.requirements, &framework.profiles)).unwrap_or_default();
    let hash = Sha256::digest(&body);
    let mut out = String::with_capacity(64);
    for b in hash {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Imports a framework version. The framework is made (or its details
/// updated); the version becomes current, and control mappings on the
/// previous current version carry over where refs match. Importing the
/// exact same version again changes nothing.
#[allow(clippy::too_many_lines)] // one import, in steps that read in order
pub async fn import(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    framework: &Framework,
    flat: &[Flat],
    source: Source,
) -> GrcResult<Imported> {
    let digest = digest(framework);
    let framework_id: Uuid = sqlx::query_scalar(
        "INSERT INTO grc_frameworks (id, key, name, publisher, description, url, licence, builtin) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT (key) DO UPDATE SET name = EXCLUDED.name, publisher = EXCLUDED.publisher, \
            description = EXCLUDED.description, url = EXCLUDED.url, licence = EXCLUDED.licence, \
            builtin = grc_frameworks.builtin OR EXCLUDED.builtin \
         RETURNING id",
    )
    .bind(huxley_core::new_id())
    .bind(&framework.key)
    .bind(&framework.name)
    .bind(&framework.publisher)
    .bind(&framework.description)
    .bind(&framework.url)
    .bind(&framework.licence)
    .bind(source == Source::Builtin)
    .fetch_one(&mut *conn)
    .await?;

    let existing: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT id, digest FROM grc_framework_versions WHERE framework_id = $1 AND version = $2",
    )
    .bind(framework_id)
    .bind(&framework.version)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((version_id, was)) = existing {
        if was == digest {
            return Ok(Imported {
                framework_id,
                version_id,
                created: false,
                carried_mappings: 0,
            });
        }
        return Err(GrcError::Conflict(format!(
            "{} {} is already here with different requirements; import the new text as another version",
            framework.name, framework.version
        )));
    }

    let previous: Option<Uuid> = sqlx::query_scalar(
        "UPDATE grc_framework_versions SET current = false WHERE framework_id = $1 AND current RETURNING id",
    )
    .bind(framework_id)
    .fetch_optional(&mut *conn)
    .await?;
    let version_id = huxley_core::new_id();
    let count = i32::try_from(flat.len()).unwrap_or(i32::MAX);
    sqlx::query(
        "INSERT INTO grc_framework_versions (id, framework_id, version, current, source, digest, requirement_count, imported_by) \
         VALUES ($1, $2, $3, true, $4, $5, $6, $7)",
    )
    .bind(version_id)
    .bind(framework_id)
    .bind(&framework.version)
    .bind(source)
    .bind(&digest)
    .bind(count)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;

    // Requirements in one statement: ids made here so parents resolve.
    let ids: HashMap<&str, Uuid> = flat
        .iter()
        .map(|r| (r.reference.as_str(), huxley_core::new_id()))
        .collect();
    let mut col_id = Vec::with_capacity(flat.len());
    let mut col_parent = Vec::with_capacity(flat.len());
    let mut col_ref = Vec::with_capacity(flat.len());
    let mut col_title = Vec::with_capacity(flat.len());
    let mut col_kind = Vec::with_capacity(flat.len());
    let mut col_statement = Vec::with_capacity(flat.len());
    let mut col_guidance = Vec::with_capacity(flat.len());
    let mut col_assessable = Vec::with_capacity(flat.len());
    let mut col_depth = Vec::with_capacity(flat.len());
    let mut col_position = Vec::with_capacity(flat.len());
    for (i, r) in flat.iter().enumerate() {
        col_id.push(ids[r.reference.as_str()]);
        col_parent.push(r.parent.as_deref().map(|p| ids[p]));
        col_ref.push(r.reference.clone());
        col_title.push(r.title.clone());
        col_kind.push(r.kind.clone());
        col_statement.push(r.statement.clone());
        col_guidance.push(r.guidance.clone());
        col_assessable.push(r.assessable);
        col_depth.push(i16::try_from(r.depth).unwrap_or(i16::MAX));
        col_position.push(i32::try_from(i).unwrap_or(i32::MAX));
    }
    sqlx::query(
        "INSERT INTO grc_requirements (id, version_id, parent_id, ref, title, kind, statement, guidance, assessable, depth, position) \
         SELECT u.id, $1, u.parent_id, u.ref, u.title, u.kind, u.statement, u.guidance, u.assessable, u.depth, u.position \
           FROM unnest($2::uuid[], $3::uuid[], $4::text[], $5::text[], $6::text[], $7::text[], $8::text[], $9::bool[], \
                       $10::int2[], $11::int4[]) \
             AS u(id, parent_id, ref, title, kind, statement, guidance, assessable, depth, position)",
    )
    .bind(version_id)
    .bind(&col_id)
    .bind(&col_parent)
    .bind(&col_ref)
    .bind(&col_title)
    .bind(&col_kind)
    .bind(&col_statement)
    .bind(&col_guidance)
    .bind(&col_assessable)
    .bind(&col_depth)
    .bind(&col_position)
    .execute(&mut *conn)
    .await?;

    for p in &framework.profiles {
        let profile_id = huxley_core::new_id();
        sqlx::query(
            "INSERT INTO grc_profiles (id, version_id, key, name, description) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(profile_id)
        .bind(version_id)
        .bind(&p.key)
        .bind(&p.name)
        .bind(&p.description)
        .execute(&mut *conn)
        .await?;
        let members: Vec<Uuid> = p
            .requirements
            .iter()
            .filter_map(|r| ids.get(r.as_str()).copied())
            .collect();
        sqlx::query(
            "INSERT INTO grc_profile_requirements (profile_id, requirement_id) \
             SELECT $1, unnest($2::uuid[]) ON CONFLICT DO NOTHING",
        )
        .bind(profile_id)
        .bind(&members)
        .execute(&mut *conn)
        .await?;
    }

    let carried = match previous {
        Some(old) => sqlx::query(
            "INSERT INTO grc_control_mappings (control_id, requirement_id) \
             SELECT m.control_id, n.id FROM grc_control_mappings m \
               JOIN grc_requirements o ON o.id = m.requirement_id AND o.version_id = $1 \
               JOIN grc_requirements n ON n.version_id = $2 AND n.ref = o.ref \
             ON CONFLICT DO NOTHING",
        )
        .bind(old)
        .bind(version_id)
        .execute(&mut *conn)
        .await?
        .rows_affected(),
        None => 0,
    };

    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_framework.imported")
            .target("grc_framework", framework_id)
            .details(json!({
                "key": framework.key, "version": framework.version, "source": source,
                "requirements": flat.len(), "carriedMappings": carried,
            })),
    )
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "grc.framework_imported",
            org_id: None,
            subject_type: "grc_framework",
            subject_id: framework_id,
            payload: json!({
                "frameworkId": framework_id, "versionId": version_id, "key": framework.key,
                "name": framework.name, "version": framework.version, "link": format!("/compliance/frameworks/{framework_id}"),
            }),
        },
    )
    .await?;
    Ok(Imported {
        framework_id,
        version_id,
        created: true,
        carried_mappings: carried,
    })
}

const VERSIONS: &str = "SELECT v.id, v.version, v.current, v.source, v.requirement_count, v.imported_at, \
        (SELECT count(*) FROM grc_requirements r WHERE r.version_id = v.id AND r.assessable) AS assessable_count, \
        (SELECT count(*) FROM grc_requirements r WHERE r.version_id = v.id AND r.assessable \
            AND EXISTS (SELECT 1 FROM grc_control_mappings m WHERE m.requirement_id = r.id)) AS mapped_count \
     FROM grc_framework_versions v";

async fn versions(conn: &mut PgConnection, framework: Uuid) -> GrcResult<Vec<VersionSummary>> {
    let mut out: Vec<VersionSummary> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VERSIONS} WHERE v.framework_id = $1 ORDER BY v.current DESC, v.imported_at DESC"
    )))
    .bind(framework)
    .fetch_all(&mut *conn)
    .await?;
    for v in &mut out {
        v.profiles = sqlx::query_as(
            "SELECT p.id, p.key, p.name, p.description, \
                (SELECT count(*) FROM grc_profile_requirements pr WHERE pr.profile_id = p.id) AS requirement_count \
             FROM grc_profiles p WHERE p.version_id = $1 ORDER BY p.name",
        )
        .bind(v.id)
        .fetch_all(&mut *conn)
        .await?;
    }
    Ok(out)
}

const FRAMEWORK: &str =
    "SELECT id, key, name, publisher, description, url, licence, builtin FROM grc_frameworks";

/// Every framework, by name, with its versions.
pub async fn list(conn: &mut PgConnection) -> GrcResult<Vec<FrameworkInfo>> {
    let mut out: Vec<FrameworkInfo> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{FRAMEWORK} ORDER BY lower(name)"
    )))
    .fetch_all(&mut *conn)
    .await?;
    for f in &mut out {
        f.versions = versions(conn, f.id).await?;
    }
    Ok(out)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<FrameworkInfo> {
    let mut f: FrameworkInfo =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{FRAMEWORK} WHERE id = $1")))
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(GrcError::NotFound)?;
    f.versions = versions(conn, id).await?;
    Ok(f)
}

/// The keys of installed frameworks, with their installed versions.
pub async fn installed(conn: &mut PgConnection) -> GrcResult<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT f.key, v.version FROM grc_framework_versions v JOIN grc_frameworks f ON f.id = v.framework_id",
    )
    .fetch_all(conn)
    .await?)
}

const CONTROLS: &str = "coalesce((SELECT jsonb_agg(jsonb_build_object('id', c.id, 'ref', c.ref, 'name', c.name) ORDER BY lower(c.ref)) \
        FROM grc_control_mappings m JOIN grc_controls c ON c.id = m.control_id WHERE m.requirement_id = r.id), '[]') AS controls";

/// A version's requirements in document order.
pub async fn requirements(
    conn: &mut PgConnection,
    version: Uuid,
    f: &RequirementFilter,
) -> GrcResult<Vec<RequirementRow>> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM grc_framework_versions WHERE id = $1)")
            .bind(version)
            .fetch_one(&mut *conn)
            .await?;
    if !exists {
        return Err(GrcError::NotFound);
    }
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
    let mut sql = format!(
        "SELECT r.id, r.parent_id, r.ref, r.title, r.kind, r.statement, r.assessable, r.depth, {CONTROLS} \
         FROM grc_requirements r WHERE r.version_id = $1"
    );
    if q.is_some() {
        sql.push_str(" AND (r.ref ILIKE $2 OR r.title ILIKE $2 OR r.statement ILIKE $2)");
    }
    if f.profile_id.is_some() {
        sql.push_str(if q.is_some() { " AND r.id IN (SELECT requirement_id FROM grc_profile_requirements WHERE profile_id = $3)" }
            else { " AND r.id IN (SELECT requirement_id FROM grc_profile_requirements WHERE profile_id = $2)" });
    }
    if f.unmapped {
        sql.push_str(
            " AND r.assessable AND NOT EXISTS (SELECT 1 FROM grc_control_mappings m WHERE m.requirement_id = r.id)",
        );
    }
    sql.push_str(" ORDER BY r.position");
    let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(version);
    if let Some(q) = &q {
        query = query.bind(q);
    }
    if let Some(p) = f.profile_id {
        query = query.bind(p);
    }
    Ok(query.fetch_all(conn).await?)
}

pub async fn requirement(conn: &mut PgConnection, id: Uuid) -> GrcResult<RequirementDetail> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT r.id, r.version_id, f.id AS framework_id, f.name AS framework_name, v.version, r.parent_id, r.ref, \
            r.title, r.kind, r.statement, r.guidance, r.assessable, {CONTROLS} \
         FROM grc_requirements r JOIN grc_framework_versions v ON v.id = r.version_id \
           JOIN grc_frameworks f ON f.id = v.framework_id WHERE r.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(GrcError::NotFound)
}

/// Assessable requirements matching `q`, in current versions (or one
/// version), for mapping a control. At most 50.
pub async fn search(
    conn: &mut PgConnection,
    q: &str,
    version: Option<Uuid>,
) -> GrcResult<Vec<RequirementHit>> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let like = format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    Ok(sqlx::query_as(
        "SELECT r.id, r.ref, r.title, left(r.statement, 300) AS statement, f.id AS framework_id, \
            f.name AS framework_name, v.id AS version_id, v.version \
         FROM grc_requirements r JOIN grc_framework_versions v ON v.id = r.version_id \
           JOIN grc_frameworks f ON f.id = v.framework_id \
         WHERE r.assessable AND (($2::uuid IS NULL AND v.current) OR v.id = $2) \
           AND (r.ref ILIKE $1 OR r.title ILIKE $1 OR r.statement ILIKE $1) \
         ORDER BY (r.ref ILIKE $3) DESC, lower(f.name), r.position LIMIT 50",
    )
    .bind(&like)
    .bind(version)
    .bind(format!(
        "{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    ))
    .fetch_all(conn)
    .await?)
}

/// Makes `version` the one new programs use.
pub async fn make_current(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    version: Uuid,
) -> GrcResult<()> {
    let framework: Uuid =
        sqlx::query_scalar("SELECT framework_id FROM grc_framework_versions WHERE id = $1")
            .bind(version)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(GrcError::NotFound)?;
    sqlx::query(
        "UPDATE grc_framework_versions SET current = false WHERE framework_id = $1 AND current",
    )
    .bind(framework)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE grc_framework_versions SET current = true WHERE id = $1")
        .bind(version)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_framework.version_current")
            .target("grc_framework", framework)
            .details(json!({ "versionId": version })),
    )
    .await?;
    Ok(())
}

/// Removes a framework, every version, and the mappings to it.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<()> {
    let row: Option<(String, String)> =
        sqlx::query_as("DELETE FROM grc_frameworks WHERE id = $1 RETURNING key, name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(d) if d.is_foreign_key_violation() => GrcError::Conflict(
                    "compliance programs use this framework; take it out of them first".into(),
                ),
                _ => GrcError::Sqlx(e),
            })?;
    let (key, name) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_framework.deleted")
            .target("grc_framework", id)
            .details(json!({ "key": key, "name": name })),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The digest must not depend on `serde_json`'s features: workspace
    /// builds turn on `preserve_order`, single-crate builds don't, and a
    /// built-in framework must digest the same in both.
    #[test]
    fn the_digest_is_fixed() {
        let f: Framework = serde_json::from_value(json!({
            "format": crate::format::FORMAT, "key": "demo", "name": "Demo", "version": "1",
            "profiles": [{ "key": "core", "name": "Core", "requirements": ["A"] }],
            "requirements": [{ "ref": "A", "title": "Access", "statement": "Use MFA." }]
        }))
        .unwrap();
        assert_eq!(
            digest(&f),
            "4f7085c34cd283e8f5ea8332120841c35be8a1795a5bdde995a7565a1701947e"
        );
    }
}
