//! Knowledge templates: starting points for new articles. Like categories,
//! a template belongs to an organization and is for articles there and
//! below. Using one only fills in a new article's form: the article doesn't
//! remember it, and changing the template changes no articles.
//!
//! A template's key, unique at its organization, is how packs ship it and
//! workflows name it (`core.kb.template`, `core.kb.draft`): the nearest
//! template with that key at or above the run's organization.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::origin::PackOrigin;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::articles::{category, tags, visibility};
use crate::{KbError, KbResult, taken, text};

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = KbTemplate)]
pub struct Template {
    pub id: Uuid,
    pub org_id: Uuid,
    /// Unique at its organization, e.g. `known-issue`.
    pub key: String,
    pub org_name: String,
    pub name: String,
    /// When to use it.
    pub description: String,
    /// The new article's title, e.g. `How to: `.
    pub title: String,
    /// The new article's text, in markdown.
    pub body: String,
    pub category_id: Option<Uuid>,
    pub category_name: Option<String>,
    /// `internal`, `clients` or `public`.
    pub visibility: String,
    pub tags: Vec<String>,
    pub version: i32,
    /// The pack it came from (`edited`: changed here since).
    #[sqlx(skip)]
    pub pack: Option<PackOrigin>,
}

#[derive(sqlx::FromRow)]
struct Row {
    #[sqlx(flatten)]
    template: Template,
    pack: Option<sqlx::types::Json<PackOrigin>>,
    pack_version: Option<i32>,
}

impl From<Row> for Template {
    fn from(row: Row) -> Self {
        let mut template = row.template;
        template.pack = row.pack.map(|p| PackOrigin {
            edited: row.pack_version != Some(template.version),
            ..p.0
        });
        template
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = KbTemplateInput)]
pub struct TemplateInput {
    /// New templates only (default: from the name). It can't change, as
    /// packs and workflows name the template by it.
    #[serde(default)]
    pub key: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub category_id: Option<Uuid>,
    /// Default `internal`.
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

const SELECT: &str = "SELECT t.id, t.org_id, t.key, o.name AS org_name, t.name, t.description, t.title, \
    t.body, t.category_id, c.name AS category_name, t.visibility, t.tags, t.version, t.pack, t.pack_version \
    FROM kb_templates t JOIN organizations o ON o.id = t.org_id \
    LEFT JOIN kb_categories c ON c.id = t.category_id";

/// The templates the transaction's scope can see, by name.
pub async fn list(conn: &mut PgConnection) -> KbResult<Vec<Template>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY lower(t.name), o.name"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Template::from).collect())
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> KbResult<Template> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE t.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?;
    row.map(Template::from).ok_or(KbError::NotFound)
}

/// The template with `key` nearest `org_id`: at it, else at the closest
/// organization above it.
pub async fn find(conn: &mut PgConnection, org_id: Uuid, key: &str) -> KbResult<Template> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} JOIN organizations here ON here.id = $1 \
          WHERE t.key = $2 AND o.path @> here.path \
          ORDER BY nlevel(o.path) DESC LIMIT 1"
    )))
    .bind(org_id)
    .bind(key)
    .fetch_optional(conn)
    .await?;
    row.map(Template::from).ok_or(KbError::NotFound)
}

/// Whether `key` is a template key: a lowercase letter, then up to 63
/// lowercase letters, digits and hyphens.
pub fn valid_key(key: &str) -> bool {
    let mut chars = key.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && key.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A key from a name: "Known issue (Windows)" → `known-issue-windows`.
pub fn key_from(name: &str) -> String {
    let mut key = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            key.push(c);
        } else if !key.ends_with('-') && !key.is_empty() {
            key.push('-');
        }
    }
    let mut key = key.trim_end_matches('-').to_owned();
    if !key.starts_with(|c: char| c.is_ascii_lowercase()) {
        key.insert_str(0, "t-");
    }
    key.truncate(60);
    key.trim_end_matches('-').to_owned()
}

/// `wanted`, or the first of `wanted-2`, `wanted-3`… not taken at `org_id`.
async fn free_key(conn: &mut PgConnection, org_id: Uuid, wanted: &str) -> KbResult<String> {
    let taken: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM kb_templates WHERE org_id = $1 AND (key = $2 OR key LIKE $2 || '-%')",
    )
    .bind(org_id)
    .bind(wanted)
    .fetch_all(conn)
    .await?;
    if !taken.iter().any(|k| k == wanted) {
        return Ok(wanted.to_owned());
    }
    // `taken` has at most `taken.len()` of them, so one of these is free.
    Ok((2..=taken.len() + 2)
        .map(|n| format!("{wanted}-{n}"))
        .find(|k| !taken.contains(k))
        .unwrap_or_else(|| format!("{wanted}-{}", taken.len() + 2)))
}

struct Checked {
    name: String,
    description: String,
    title: String,
    body: String,
    visibility: String,
    tags: Vec<String>,
}

async fn check(conn: &mut PgConnection, org_id: Uuid, input: &TemplateInput) -> KbResult<Checked> {
    let name = text("name", Some(&input.name), 100)?
        .ok_or_else(|| KbError::invalid("name", "a template needs a name"))?;
    category(conn, org_id, input.category_id).await?;
    Ok(Checked {
        name,
        description: text("description", input.description.as_deref(), 500)?.unwrap_or_default(),
        // A title like "How to: " keeps its trailing space.
        title: match input.title.as_deref().map(str::trim_start) {
            Some(t) if t.chars().count() > 300 => {
                return Err(KbError::invalid("title", "at most 300 characters"));
            }
            Some(t) if t.chars().any(char::is_control) => {
                return Err(KbError::invalid("title", "contains control characters"));
            }
            Some(t) => t.to_owned(),
            None => String::new(),
        },
        body: text("body", input.body.as_deref(), 200_000)?.unwrap_or_default(),
        visibility: visibility(input.visibility.as_deref())?.unwrap_or_else(|| "internal".into()),
        tags: tags(input.tags.as_deref())?.unwrap_or_default(),
    })
}

const NAME_TAKEN: &str = "there's already a template with this name here";

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &TemplateInput,
) -> KbResult<Template> {
    let c = check(conn, org_id, input).await?;
    let key = match input
        .key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        Some(key) if valid_key(key) => key.to_owned(),
        Some(_) => {
            return Err(KbError::invalid(
                "key",
                "a lowercase letter, then lowercase letters, digits and hyphens (at most 64)",
            ));
        }
        None => free_key(conn, org_id, &key_from(&c.name)).await?,
    };
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO kb_templates (id, org_id, key, name, description, title, body, category_id, visibility, tags, created_by) \
         VALUES ($1, $2, $11, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(org_id)
    .bind(&c.name)
    .bind(&c.description)
    .bind(&c.title)
    .bind(&c.body)
    .bind(input.category_id)
    .bind(&c.visibility)
    .bind(&c.tags)
    .bind(ctx.actor.id())
    .bind(&key)
    .execute(&mut *conn)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(ref d) if d.constraint() == Some("kb_templates_key") => {
            KbError::invalid("key", "there's already a template with this key here")
        }
        e => taken(e, "kb_templates_name", "name", NAME_TAKEN),
    })?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("kb.template_created")
            .org(org_id)
            .target("kb_template", id)
            .details(json!({ "name": c.name, "key": key })),
    )
    .await?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &TemplateInput,
) -> KbResult<Template> {
    let before = get(conn, id).await?;
    let c = check(conn, before.org_id, input).await?;
    let rows = sqlx::query(
        "UPDATE kb_templates SET name = $3, description = $4, title = $5, body = $6, category_id = $7, \
                visibility = $8, tags = $9, version = version + 1, updated_at = now() \
          WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(input.version.unwrap_or(-1))
    .bind(&c.name)
    .bind(&c.description)
    .bind(&c.title)
    .bind(&c.body)
    .bind(input.category_id)
    .bind(&c.visibility)
    .bind(&c.tags)
    .execute(&mut *conn)
    .await
    .map_err(|e| taken(e, "kb_templates_name", "name", NAME_TAKEN))?
    .rows_affected();
    if rows == 0 {
        return Err(KbError::VersionConflict);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("kb.template_updated")
            .org(before.org_id)
            .target("kb_template", id)
            .details(json!({ "name": c.name })),
    )
    .await?;
    get(conn, id).await
}

pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> KbResult<()> {
    let before = get(conn, id).await?;
    sqlx::query("DELETE FROM kb_templates WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("kb.template_deleted")
            .org(before.org_id)
            .target("kb_template", id)
            .details(json!({ "name": before.name })),
    )
    .await?;
    Ok(())
}

/// A template Huxley offers to start with.
#[derive(Debug)]
pub struct Starter {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub tags: &'static [&'static str],
}

pub const STARTERS: &[Starter] = &[
    Starter {
        key: "how-to",
        name: "How-to",
        description: "Step-by-step instructions for a task.",
        title: "How to: ",
        body: include_str!("../starters/how-to.md"),
        tags: &["how-to"],
    },
    Starter {
        key: "troubleshooting",
        name: "Troubleshooting",
        description: "A problem's symptoms, cause and fix.",
        title: "",
        body: include_str!("../starters/troubleshooting.md"),
        tags: &["troubleshooting"],
    },
    Starter {
        key: "runbook",
        name: "Runbook",
        description: "A procedure to follow for routine or planned work, with checks and rollback.",
        title: "Runbook: ",
        body: include_str!("../starters/runbook.md"),
        tags: &["runbook"],
    },
    Starter {
        key: "client-overview",
        name: "Client overview",
        description: "What a technician should know about a client: contacts, environment, backup and quirks.",
        title: "Client overview: ",
        body: include_str!("../starters/client-overview.md"),
        tags: &["client-overview"],
    },
];

/// Adds the starter templates at `org_id`, skipping any whose name or key
/// is taken there. Returns the ones added.
pub async fn add_starters(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
) -> KbResult<Vec<Template>> {
    let mut added = Vec::new();
    for s in STARTERS {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM kb_templates WHERE org_id = $1 AND (lower(name) = lower($2) OR key = $3))",
        )
        .bind(org_id)
        .bind(s.name)
        .bind(s.key)
        .fetch_one(&mut *conn)
        .await?;
        if exists {
            continue;
        }
        let input = TemplateInput {
            key: Some(s.key.into()),
            name: s.name.into(),
            description: Some(s.description.into()),
            title: Some(s.title.into()),
            body: Some(s.body.into()),
            category_id: None,
            visibility: None,
            tags: Some(s.tags.iter().map(|t| (*t).to_owned()).collect()),
            version: None,
        };
        added.push(create(conn, ctx, org_id, &input).await?);
    }
    Ok(added)
}

/// Records that a pack installed the template as it is now.
pub async fn stamp(conn: &mut PgConnection, id: Uuid, origin: &PackOrigin) -> KbResult<()> {
    sqlx::query("UPDATE kb_templates SET pack = $2, pack_version = version WHERE id = $1")
        .bind(id)
        .bind(sqlx::types::Json(origin))
        .execute(conn)
        .await?;
    Ok(())
}

/// Whether the template changed here since the pack named `pack_key`
/// installed it.
pub async fn changed_since_install(
    conn: &mut PgConnection,
    id: Uuid,
    pack_key: &str,
) -> KbResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT pack->>'key' = $2 AND pack_version IS DISTINCT FROM version FROM kb_templates WHERE id = $1",
    )
    .bind(id)
    .bind(pack_key)
    .fetch_optional(conn)
    .await?
    .flatten()
    .unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::{key_from, valid_key};

    #[test]
    fn keys_come_from_names() {
        assert_eq!(key_from("Known issue (Windows)"), "known-issue-windows");
        assert_eq!(key_from("How-to"), "how-to");
        assert_eq!(key_from("  42 things  "), "t-42-things");
        assert_eq!(key_from("Ünïcode only"), "n-code-only");
        assert!(valid_key(&key_from(&"x".repeat(200))));
        assert!(valid_key("runbook"));
        assert!(!valid_key("Runbook"));
        assert!(!valid_key("1st"));
        assert!(!valid_key(""));
    }
}
