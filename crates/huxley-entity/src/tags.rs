//! Tags: instance-wide labels applied to entities.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{EntityError, EntityResult, owning_org, taggable};

const COLORS: &[&str] = &["neutral", "accent", "success", "warning", "danger", "info"];

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: Uuid,
    pub name: String,
    /// One of neutral, accent, success, warning, danger, info.
    pub color: String,
    pub description: String,
    /// How many records carry the tag (that the caller can see).
    pub usage: i64,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TagInput {
    pub name: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub description: String,
}

fn default_color() -> String {
    "neutral".into()
}

const SELECT_TAGS: &str = "SELECT t.id, t.name, t.color, t.description, \
    (SELECT count(*) FROM entity_tags e WHERE e.tag_id = t.id) AS usage FROM tags t";

fn check(input: &TagInput) -> EntityResult<(String, String, String)> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 50 || name.chars().any(char::is_control) {
        return Err(EntityError::invalid(
            "name",
            "Enter a name of 1 to 50 characters.",
        ));
    }
    if !COLORS.contains(&input.color.as_str()) {
        return Err(EntityError::invalid("color", "Choose one of the colors."));
    }
    if input.description.chars().count() > 200 {
        return Err(EntityError::invalid(
            "description",
            "Keep it under 200 characters.",
        ));
    }
    Ok((
        name.to_owned(),
        input.color.clone(),
        input.description.trim().to_owned(),
    ))
}

fn map_unique(e: sqlx::Error) -> EntityError {
    match huxley_db::violated_constraint(&e) {
        Some("tags_name_unique") => EntityError::TagNameTaken,
        _ => e.into(),
    }
}

pub(crate) fn db_err(e: huxley_db::DbError) -> EntityError {
    match e {
        huxley_db::DbError::Sqlx(e) => EntityError::Db(e),
        other => EntityError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

pub async fn list(conn: &mut PgConnection) -> EntityResult<Vec<Tag>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_TAGS} ORDER BY lower(t.name)"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> EntityResult<Tag> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_TAGS} WHERE t.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(EntityError::NotFound)
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &TagInput,
) -> EntityResult<Tag> {
    let (name, color, description) = check(input)?;
    let id = huxley_core::new_id();
    sqlx::query("INSERT INTO tags (id, name, color, description) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(&name)
        .bind(&color)
        .bind(&description)
        .execute(&mut *conn)
        .await
        .map_err(map_unique)?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("tag.created")
            .target("tag", id)
            .details(json!({ "name": name })),
    )
    .await
    .map_err(db_err)?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &TagInput,
) -> EntityResult<Tag> {
    let before = get(conn, id).await?;
    let (name, color, description) = check(input)?;
    sqlx::query("UPDATE tags SET name = $2, color = $3, description = $4 WHERE id = $1")
        .bind(id)
        .bind(&name)
        .bind(&color)
        .bind(&description)
        .execute(&mut *conn)
        .await
        .map_err(map_unique)?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("tag.updated")
            .target("tag", id)
            .details(json!({ "before": before.name, "after": name })),
    )
    .await
    .map_err(db_err)?;
    get(conn, id).await
}

/// Deletes a tag and removes it from every record.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> EntityResult<()> {
    let tag = get(conn, id).await?;
    sqlx::query("DELETE FROM tags WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("tag.deleted")
            .target("tag", id)
            .details(json!({ "name": tag.name })),
    )
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Tags on an entity (in the caller's RLS scope).
pub async fn of_entity(
    conn: &mut PgConnection,
    entity_type: &str,
    entity_id: Uuid,
) -> EntityResult<Vec<Tag>> {
    taggable(entity_type)?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_TAGS} WHERE t.id IN (SELECT tag_id FROM entity_tags WHERE entity_type = $1 AND entity_id = $2) \
         ORDER BY lower(t.name)"
    )))
    .bind(entity_type)
    .bind(entity_id)
    .fetch_all(conn)
    .await?)
}

/// Tags an entity (idempotent). Run after checking the entity's update permission.
pub async fn apply(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    entity_type: &str,
    entity_id: Uuid,
    tag_id: Uuid,
) -> EntityResult<()> {
    let tag = get(conn, tag_id).await?;
    let (org_id, _) = owning_org(conn, entity_type, entity_id).await?;
    let added = sqlx::query(
        "INSERT INTO entity_tags (tag_id, entity_type, entity_id, org_id, created_by) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT DO NOTHING",
    )
    .bind(tag_id)
    .bind(entity_type)
    .bind(entity_id)
    .bind(org_id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if added > 0 {
        audit::record(
            conn,
            ctx,
            AuditRecord::new("entity.tagged")
                .org(org_id)
                .target(entity_type, entity_id)
                .details(json!({ "tag": tag.name })),
        )
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

pub async fn remove(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    entity_type: &str,
    entity_id: Uuid,
    tag_id: Uuid,
) -> EntityResult<()> {
    let tag = get(conn, tag_id).await?;
    let (org_id, _) = owning_org(conn, entity_type, entity_id).await?;
    let removed = sqlx::query(
        "DELETE FROM entity_tags WHERE tag_id = $1 AND entity_type = $2 AND entity_id = $3",
    )
    .bind(tag_id)
    .bind(entity_type)
    .bind(entity_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if removed > 0 {
        audit::record(
            conn,
            ctx,
            AuditRecord::new("entity.untagged")
                .org(org_id)
                .target(entity_type, entity_id)
                .details(json!({ "tag": tag.name })),
        )
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

/// One tag on one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Applied {
    pub entity_id: Uuid,
    pub tag_id: Uuid,
    /// The record's owning org, for permission checks.
    pub org_id: Uuid,
}

/// Every tag on every record of a type (in the caller's RLS scope).
pub async fn applied(conn: &mut PgConnection, entity_type: &str) -> EntityResult<Vec<Applied>> {
    taggable(entity_type)?;
    Ok(sqlx::query_as(
        "SELECT entity_id, tag_id, org_id FROM entity_tags WHERE entity_type = $1 \
         ORDER BY entity_id, tag_id",
    )
    .bind(entity_type)
    .fetch_all(conn)
    .await?)
}

/// Sets a record's tags to exactly these names (matched ignoring case;
/// blanks and repeats are skipped). Names no tag has yet become new
/// neutral tags with `create`, and are refused without it (before anything
/// changes). Run after checking the record's update permission.
pub async fn set_names(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    entity_type: &str,
    entity_id: Uuid,
    names: &[String],
    create: bool,
) -> EntityResult<()> {
    put_names(conn, ctx, entity_type, entity_id, names, create, true).await
}

/// Adds tags to a record by name, making new (neutral) tags for names no
/// tag has yet. Its other tags stay. For installing packs.
pub async fn add_names(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    entity_type: &str,
    entity_id: Uuid,
    names: &[String],
) -> EntityResult<()> {
    put_names(conn, ctx, entity_type, entity_id, names, true, false).await
}

async fn put_names(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    entity_type: &str,
    entity_id: Uuid,
    names: &[String],
    create: bool,
    replace: bool,
) -> EntityResult<()> {
    taggable(entity_type)?;
    let mut seen = std::collections::BTreeSet::new();
    let mut wanted = Vec::new();
    let mut missing = Vec::new();
    for name in names {
        let name = name.trim();
        if name.is_empty() || !seen.insert(name.to_lowercase()) {
            continue;
        }
        let found: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM tags WHERE lower(name) = lower($1)")
                .bind(name)
                .fetch_optional(&mut *conn)
                .await?;
        match found {
            Some(id) => wanted.push(Ok(id)),
            None if create => wanted.push(Err(name.to_owned())),
            None => missing.push(name.to_owned()),
        }
    }
    if !missing.is_empty() {
        return Err(EntityError::invalid(
            "names",
            format!(
                "No tag is named {}. Someone who may manage tags can make {}.",
                missing.join(", "),
                if missing.len() == 1 { "it" } else { "them" }
            ),
        ));
    }
    let mut ids = Vec::with_capacity(wanted.len());
    for want in wanted {
        ids.push(match want {
            Ok(id) => id,
            Err(name) => {
                let input = TagInput {
                    name,
                    color: default_color(),
                    description: String::new(),
                };
                self::create(conn, ctx, &input).await?.id
            }
        });
    }
    let current: Vec<Uuid> = sqlx::query_scalar(
        "SELECT tag_id FROM entity_tags WHERE entity_type = $1 AND entity_id = $2",
    )
    .bind(entity_type)
    .bind(entity_id)
    .fetch_all(&mut *conn)
    .await?;
    if replace {
        for id in current.iter().filter(|id| !ids.contains(id)) {
            remove(conn, ctx, entity_type, entity_id, *id).await?;
        }
    }
    for id in ids.iter().filter(|id| !current.contains(id)) {
        apply(conn, ctx, entity_type, entity_id, *id).await?;
    }
    Ok(())
}
