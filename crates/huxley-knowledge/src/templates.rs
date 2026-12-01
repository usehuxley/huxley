//! Knowledge templates: starting points for new articles. Like categories,
//! a template belongs to an organization and is for articles there and
//! below. Using one only fills in a new article's form: the article doesn't
//! remember it, and changing the template changes no articles.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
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
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = KbTemplateInput)]
pub struct TemplateInput {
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

const SELECT: &str = "SELECT t.id, t.org_id, o.name AS org_name, t.name, t.description, t.title, \
    t.body, t.category_id, c.name AS category_name, t.visibility, t.tags, t.version \
    FROM kb_templates t JOIN organizations o ON o.id = t.org_id \
    LEFT JOIN kb_categories c ON c.id = t.category_id";

/// The templates the transaction's scope can see, by name.
pub async fn list(conn: &mut PgConnection) -> KbResult<Vec<Template>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY lower(t.name), o.name"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> KbResult<Template> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE t.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(KbError::NotFound)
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
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO kb_templates (id, org_id, name, description, title, body, category_id, visibility, tags, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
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
    .execute(&mut *conn)
    .await
    .map_err(|e| taken(e, "kb_templates_name", "name", NAME_TAKEN))?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("kb.template_created")
            .org(org_id)
            .target("kb_template", id)
            .details(json!({ "name": c.name })),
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
    pub name: &'static str,
    pub description: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub tags: &'static [&'static str],
}

pub const STARTERS: &[Starter] = &[
    Starter {
        name: "How-to",
        description: "Step-by-step instructions for a task.",
        title: "How to: ",
        body: include_str!("../starters/how-to.md"),
        tags: &["how-to"],
    },
    Starter {
        name: "Troubleshooting",
        description: "A problem's symptoms, cause and fix.",
        title: "",
        body: include_str!("../starters/troubleshooting.md"),
        tags: &["troubleshooting"],
    },
    Starter {
        name: "Runbook",
        description: "A procedure to follow for routine or planned work, with checks and rollback.",
        title: "Runbook: ",
        body: include_str!("../starters/runbook.md"),
        tags: &["runbook"],
    },
    Starter {
        name: "Client overview",
        description: "What a technician should know about a client: contacts, environment, backup and quirks.",
        title: "Client overview: ",
        body: include_str!("../starters/client-overview.md"),
        tags: &["client-overview"],
    },
];

/// Adds the starter templates at `org_id`, skipping any whose name is taken
/// there. Returns the ones added.
pub async fn add_starters(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
) -> KbResult<Vec<Template>> {
    let mut added = Vec::new();
    for s in STARTERS {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM kb_templates WHERE org_id = $1 AND lower(name) = lower($2))",
        )
        .bind(org_id)
        .bind(s.name)
        .fetch_one(&mut *conn)
        .await?;
        if exists {
            continue;
        }
        let input = TemplateInput {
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
