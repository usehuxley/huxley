//! Engine projects (ADR-127): groups of workflow-engine items (workflows,
//! forms, scripts, snippets and datasets) worked on together. Not the PSA's
//! projects.
//!
//! A project belongs to an organization. An item is in at most one project,
//! of its own organization, beside its folder: joining or leaving a project
//! never moves it between folders. Built-in (system) items don't join, nor
//! do personal dashboards.
//! Archiving a project hides it from lists and pickers; its items stay in
//! it. Deleting one takes its items out of it (the foreign keys set
//! `project_id` to null).

use huxley_core::RequestContext;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::audit::{self, AuditRecord};
use crate::folders::FolderKind;

/// The audit target and action prefix.
const TARGET: &str = "engine_project";

#[derive(Debug, thiserror::Error)]
pub enum EngineProjectError {
    #[error("engine project not found")]
    NotFound,
    /// An item to add or take out doesn't exist (here).
    #[error("not found")]
    ItemNotFound,
    #[error("there's already a project with the key {0:?} in this organization")]
    KeyTaken(String),
    /// A field that's empty, too long or badly formed.
    #[error("{message}")]
    Invalid {
        field: &'static str,
        message: String,
    },
    /// A built-in item, an item of another organization, or an archived
    /// project.
    #[error("{0}")]
    Rule(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type EngineProjectResult<T> = Result<T, EngineProjectError>;

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EngineProject {
    pub id: Uuid,
    pub org_id: Uuid,
    /// Unique in its organization: lowercase letters, digits and dashes.
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    /// Hidden from lists and pickers; its items stay in it.
    pub archived: bool,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A project to make.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewEngineProject {
    /// `^[a-z][a-z0-9-]{0,63}$`, unique in the organization.
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Changes to a project: what's left out stays as it is.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EngineProjectChanges {
    #[serde(default)]
    pub name: Option<String>,
    /// Empty clears it.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub archived: Option<bool>,
}

/// How many items of each kind a project holds.
#[derive(Debug, Clone, Copy, Default, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ItemCounts {
    pub workflows: i64,
    pub forms: i64,
    pub scripts: i64,
    pub snippets: i64,
    pub datasets: i64,
    pub reports: i64,
    pub report_blocks: i64,
    pub widgets: i64,
    pub dashboards: i64,
}

/// An item in a project.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ProjectItem {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub folder_id: Option<Uuid>,
}

const COLUMNS: &str =
    "id, org_id, key, name, description, archived, created_by, created_at, updated_at";

fn rule(message: impl Into<String>) -> EngineProjectError {
    EngineProjectError::Rule(message.into())
}

fn invalid(field: &'static str, message: &str) -> EngineProjectError {
    EngineProjectError::Invalid {
        field,
        message: message.to_owned(),
    }
}

/// Whether `key` is a project key: `^[a-z][a-z0-9-]{0,63}$`.
pub fn valid_key(key: &str) -> bool {
    (1..=64).contains(&key.len())
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn clean_name(name: &str) -> EngineProjectResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(invalid("name", "a project's name is 1 to 200 characters"));
    }
    Ok(name.to_owned())
}

fn clean_description(description: Option<&str>) -> EngineProjectResult<Option<String>> {
    let description = description.map(str::trim).filter(|d| !d.is_empty());
    if description.is_some_and(|d| d.chars().count() > 2000) {
        return Err(invalid(
            "description",
            "a description is up to 2000 characters",
        ));
    }
    Ok(description.map(str::to_owned))
}

/// Every project visible here (RLS), by organization and name; archived
/// ones only with `archived`.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Option<Uuid>,
    archived: bool,
) -> EngineProjectResult<Vec<EngineProject>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM engine_projects \
          WHERE ($1::uuid IS NULL OR org_id = $1) AND ($2 OR NOT archived) \
          ORDER BY org_id, lower(name), id"
    )))
    .bind(org_id)
    .bind(archived)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> EngineProjectResult<EngineProject> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM engine_projects WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(EngineProjectError::NotFound)
}

/// Organization `org_id`'s project with `key`, if it has one.
pub async fn by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> EngineProjectResult<Option<EngineProject>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM engine_projects WHERE org_id = $1 AND key = $2"
    )))
    .bind(org_id)
    .bind(key)
    .fetch_optional(conn)
    .await?)
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &NewEngineProject,
) -> EngineProjectResult<EngineProject> {
    let key = input.key.trim();
    if !valid_key(key) {
        return Err(invalid(
            "key",
            "a key starts with a lowercase letter, then up to 63 lowercase letters, digits or dashes",
        ));
    }
    let name = clean_name(&input.name)?;
    let description = clean_description(input.description.as_deref())?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO engine_projects (id, org_id, key, name, description, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(org_id)
    .bind(key)
    .bind(&name)
    .bind(&description)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("engine_projects_org_id_key_key") => {
            EngineProjectError::KeyTaken(key.to_owned())
        }
        _ => EngineProjectError::Db(e),
    })?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("engine_project.created")
            .org(org_id)
            .target(TARGET, id)
            .details(json!({ "key": key, "name": name })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

fn folder_err(e: crate::folders::FolderError) -> EngineProjectError {
    match e {
        crate::folders::FolderError::Db(e) => EngineProjectError::Db(e),
        other => EngineProjectError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

fn db(e: crate::DbError) -> EngineProjectError {
    match e {
        crate::DbError::Sqlx(e) => EngineProjectError::Db(e),
        other => EngineProjectError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

/// Renames a project, changes its description, or archives or restores it.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    changes: &EngineProjectChanges,
) -> EngineProjectResult<EngineProject> {
    let current = get(&mut *conn, id).await?;
    let name = match &changes.name {
        Some(n) => clean_name(n)?,
        None => current.name.clone(),
    };
    let description = match &changes.description {
        Some(d) => clean_description(Some(d))?,
        None => current.description.clone(),
    };
    let archived = changes.archived.unwrap_or(current.archived);
    if name == current.name && description == current.description && archived == current.archived {
        return Ok(current);
    }
    sqlx::query(
        "UPDATE engine_projects SET name = $2, description = $3, archived = $4, updated_at = now() \
          WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(archived)
    .execute(&mut *conn)
    .await?;
    if name != current.name || description != current.description {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("engine_project.updated")
                .org(current.org_id)
                .target(TARGET, id)
                .details(json!({
                    "name": name, "previousName": current.name,
                    "descriptionChanged": description != current.description,
                })),
        )
        .await
        .map_err(db)?;
    }
    if archived != current.archived {
        let action = if archived {
            "engine_project.archived"
        } else {
            "engine_project.restored"
        };
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new(action)
                .org(current.org_id)
                .target(TARGET, id)
                .details(json!({ "name": name })),
        )
        .await
        .map_err(db)?;
    }
    get(conn, id).await
}

/// Deletes a project. Its items stay, in no project.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> EngineProjectResult<()> {
    let current = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM engine_projects WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("engine_project.deleted")
            .org(current.org_id)
            .target(TARGET, id)
            .details(json!({ "key": current.key, "name": current.name })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// How many items of each kind are in project `id` (that are visible here).
pub async fn counts(conn: &mut PgConnection, id: Uuid) -> EngineProjectResult<ItemCounts> {
    Ok(sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflows WHERE project_id = $1) AS workflows, \
                (SELECT count(*) FROM forms WHERE project_id = $1) AS forms, \
                (SELECT count(*) FROM scripts WHERE project_id = $1) AS scripts, \
                (SELECT count(*) FROM snippets WHERE project_id = $1) AS snippets, \
                (SELECT count(*) FROM datasets WHERE project_id = $1) AS datasets, \
                (SELECT count(*) FROM reports WHERE project_id = $1) AS reports, \
                (SELECT count(*) FROM report_blocks WHERE project_id = $1) AS report_blocks, \
                (SELECT count(*) FROM widgets WHERE project_id = $1) AS widgets, \
                (SELECT count(*) FROM dashboards WHERE project_id = $1) AS dashboards",
    )
    .bind(id)
    .fetch_one(conn)
    .await?)
}

/// How many items of each kind are in each of the projects `ids` (that are
/// visible here), by project id.
pub async fn counts_of(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> EngineProjectResult<std::collections::HashMap<Uuid, ItemCounts>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        #[sqlx(flatten)]
        counts: ItemCounts,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT p.id, \
                (SELECT count(*) FROM workflows WHERE project_id = p.id) AS workflows, \
                (SELECT count(*) FROM forms WHERE project_id = p.id) AS forms, \
                (SELECT count(*) FROM scripts WHERE project_id = p.id) AS scripts, \
                (SELECT count(*) FROM snippets WHERE project_id = p.id) AS snippets, \
                (SELECT count(*) FROM datasets WHERE project_id = p.id) AS datasets, \
                (SELECT count(*) FROM reports WHERE project_id = p.id) AS reports, \
                (SELECT count(*) FROM report_blocks WHERE project_id = p.id) AS report_blocks, \
                (SELECT count(*) FROM widgets WHERE project_id = p.id) AS widgets, \
                (SELECT count(*) FROM dashboards WHERE project_id = p.id) AS dashboards \
           FROM engine_projects p WHERE p.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|r| (r.id, r.counts)).collect())
}

/// The items of `kind` in project `id`, by name.
pub async fn items(
    conn: &mut PgConnection,
    id: Uuid,
    kind: FolderKind,
) -> EngineProjectResult<Vec<ProjectItem>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT id, key, name, folder_id FROM {} WHERE project_id = $1 ORDER BY lower(name), id",
        kind.table()
    )))
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// An item's organization, project and whether it's built in.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct Membership {
    pub org_id: Uuid,
    pub project_id: Option<Uuid>,
    pub system: bool,
}

/// Item `id` of `kind`'s organization and project (RLS applies).
pub async fn membership(
    conn: &mut PgConnection,
    kind: FolderKind,
    id: Uuid,
) -> EngineProjectResult<Membership> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT org_id, project_id, system FROM {} WHERE id = $1",
        kind.table()
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(EngineProjectError::ItemNotFound)
}

/// Puts items of `kind` in `project` (none: takes them out of theirs), all
/// or none. Each must be of the project's organization and not built in.
/// Their folders stay as they are. Items already there are left alone.
pub async fn set_items(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: FolderKind,
    ids: &[Uuid],
    project: Option<Uuid>,
) -> EngineProjectResult<()> {
    let target = match project {
        Some(p) => Some(get(&mut *conn, p).await?),
        None => None,
    };
    if target.as_ref().is_some_and(|p| p.archived) {
        return Err(rule("that project is archived: restore it to add to it"));
    }
    for &id in ids {
        let item = membership(&mut *conn, kind, id).await?;
        if item.project_id == project {
            continue;
        }
        if item.system {
            return Err(rule(format!(
                "built-in {} can't join projects",
                kind.plural()
            )));
        }
        if project.is_some()
            && crate::folders::personal(&mut *conn, kind, id)
                .await
                .map_err(folder_err)?
        {
            return Err(rule(
                "personal dashboards can't join projects: share it first",
            ));
        }
        if let Some(p) = &target
            && p.org_id != item.org_id
        {
            return Err(rule("a project can only hold its own organization's items"));
        }
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {} SET project_id = $2 WHERE id = $1",
            kind.table()
        )))
        .bind(id)
        .bind(project)
        .execute(&mut *conn)
        .await?;
        let action = format!("{}.project_changed", kind.as_str());
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new(&action)
                .org(item.org_id)
                .target(kind.as_str(), id)
                .details(json!({ "projectId": project, "previousProjectId": item.project_id })),
        )
        .await
        .map_err(db)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::valid_key;

    #[test]
    fn keys() {
        assert!(valid_key("onboarding"));
        assert!(valid_key("m365-tenant-2"));
        assert!(!valid_key(""));
        assert!(!valid_key("2fast"));
        assert!(!valid_key("Upper"));
        assert!(!valid_key("under_score"));
        assert!(valid_key(&format!("a{}", "b".repeat(63))));
        assert!(!valid_key(&format!("a{}", "b".repeat(64))));
    }
}
