//! Snippets: reusable text that workflows read with `snippet('<key>')`:
//! JSON, HTML, Markdown, YAML, XML, AI prompts or plain text. Each change is
//! a new immutable version. A library at an organization is shared with the
//! organizations below it (`find`). Nothing here evaluates the text: the
//! expression engine renders it when a workflow asks to.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// Longest content accepted, in bytes.
pub const MAX_CONTENT_BYTES: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SnippetError {
    #[error("snippet not found")]
    NotFound,
    #[error("version not found")]
    VersionNotFound,
    #[error("another snippet in this organization already has the key {0:?}")]
    KeyTaken(String),
    /// What's wrong, and where: `(field, message)`.
    #[error("{1}")]
    Invalid(String, String),
    #[error("the snippet is archived")]
    Archived,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type SnippetResult<T> = Result<T, SnippetError>;

fn invalid(field: &str, message: impl Into<String>) -> SnippetError {
    SnippetError::Invalid(field.to_owned(), message.into())
}

fn db(e: huxley_db::DbError) -> SnippetError {
    match e {
        huxley_db::DbError::Sqlx(e) => SnippetError::Db(e),
        other => SnippetError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

/// What a snippet holds. It picks the editor's highlighting and a check on
/// save; `json` snippets also come out of `snippet()` as a value, not text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SnippetFormat {
    Text,
    Markdown,
    Html,
    Json,
    Yaml,
    Xml,
    /// An AI prompt (usually rendered, with `render=true`).
    Prompt,
}

impl SnippetFormat {
    pub const ALL: [Self; 7] = [
        Self::Text,
        Self::Markdown,
        Self::Html,
        Self::Json,
        Self::Yaml,
        Self::Xml,
        Self::Prompt,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Markdown => "markdown",
            Self::Html => "html",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Xml => "xml",
            Self::Prompt => "prompt",
        }
    }
}

impl TryFrom<String> for SnippetFormat {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|f| f.as_str() == value)
            .ok_or_else(|| format!("unknown snippet format {value:?}"))
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SnippetSummary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    #[sqlx(try_from = "String")]
    pub format: SnippetFormat,
    pub current_version: i32,
    pub archived: bool,
    /// Its folder (none: unfiled).
    pub folder_id: Option<Uuid>,
    /// Installed from a built-in pack: it stays in its System folder.
    pub system: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A snippet with its current version's content.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    #[serde(flatten)]
    pub summary: SnippetSummary,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SnippetVersion {
    pub version: i32,
    pub notes: Option<String>,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The pack this version came from, if it did.
    #[sqlx(json(nullable))]
    pub pack: Option<huxley_db::origin::PackOrigin>,
}

/// A new snippet.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewSnippet {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub format: SnippetFormat,
    pub content: String,
}

/// Changes to a snippet's name, description or format (not versioned).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnippetDetails {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub format: SnippetFormat,
}

/// The next version of a snippet.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewSnippetVersion {
    pub content: String,
    #[serde(default)]
    pub notes: Option<String>,
    /// The version this edit started from: if the snippet has moved on
    /// since, nothing is saved (409).
    #[serde(default)]
    pub base_version: Option<i32>,
}

pub fn valid_key(key: &str) -> bool {
    key.len() <= 64
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Whether text holds Jinja (then it's checked only once rendered).
fn templated(text: &str) -> bool {
    text.contains("{{") || text.contains("{%")
}

/// Checks content for its format: not empty, not too long, and JSON or
/// YAML that parses (unless it holds Jinja, which only parses rendered).
pub fn check_content(format: SnippetFormat, content: &str) -> SnippetResult<()> {
    if content.trim().is_empty() {
        return Err(invalid("content", "is empty"));
    }
    if content.len() > MAX_CONTENT_BYTES {
        return Err(invalid("content", "at most 256 KB"));
    }
    if templated(content) {
        return Ok(());
    }
    match format {
        SnippetFormat::Json => {
            serde_json::from_str::<Json>(content)
                .map_err(|e| invalid("content", format!("not valid JSON: {e}")))?;
        }
        SnippetFormat::Yaml => {
            serde_saphyr::from_str::<Json>(content)
                .map_err(|e| invalid("content", format!("not valid YAML: {e}")))?;
        }
        _ => {}
    }
    Ok(())
}

fn check_details(name: &str, description: Option<&str>) -> SnippetResult<()> {
    if name.trim().is_empty() || name.chars().count() > 200 {
        return Err(invalid("name", "1 to 200 characters"));
    }
    if description.is_some_and(|d| d.chars().count() > 2000) {
        return Err(invalid("description", "at most 2,000 characters"));
    }
    Ok(())
}

fn clean(description: Option<&str>) -> Option<&str> {
    description.map(str::trim).filter(|d| !d.is_empty())
}

const SUMMARY: &str = "id, org_id, key, name, description, format, current_version, archived, \
                       folder_id, system, updated_at";

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &NewSnippet,
) -> SnippetResult<Snippet> {
    if !valid_key(&input.key) {
        return Err(invalid(
            "key",
            "lowercase letters, digits and hyphens, starting with a letter",
        ));
    }
    check_details(&input.name, input.description.as_deref())?;
    check_content(input.format, &input.content)?;
    let id = huxley_core::new_id();
    let inserted = sqlx::query(
        "INSERT INTO snippets (id, org_id, key, name, description, format, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (org_id, key) DO NOTHING",
    )
    .bind(id)
    .bind(org_id)
    .bind(&input.key)
    .bind(input.name.trim())
    .bind(clean(input.description.as_deref()))
    .bind(input.format.as_str())
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(SnippetError::KeyTaken(input.key.clone()));
    }
    insert_version(conn, ctx, id, 1, org_id, &input.content, None).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("snippet.created")
            .org(org_id)
            .target("snippet", id)
            .details(json!({ "key": input.key, "format": input.format })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

async fn insert_version(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    version: i32,
    org_id: Uuid,
    content: &str,
    notes: Option<&str>,
) -> SnippetResult<()> {
    sqlx::query(
        "INSERT INTO snippet_versions (snippet_id, version, org_id, content, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(version)
    .bind(org_id)
    .bind(content)
    .bind(clean(notes))
    .bind(ctx.actor.id())
    .execute(conn)
    .await?;
    Ok(())
}

/// Saves the next version and makes it current. Content identical to the
/// current version saves nothing.
pub async fn save_version(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &NewSnippetVersion,
) -> SnippetResult<Snippet> {
    let row: Option<(Uuid, i32, bool, String)> = sqlx::query_as(
        "SELECT org_id, current_version, archived, format FROM snippets WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (org_id, current, archived, format) = row.ok_or(SnippetError::NotFound)?;
    if archived {
        return Err(SnippetError::Archived);
    }
    let format = SnippetFormat::try_from(format).unwrap_or(SnippetFormat::Text);
    check_content(format, &input.content)?;
    if input.base_version.is_some_and(|base| base != current) {
        return Err(invalid(
            "baseVersion",
            format!("the snippet is now at version {current}: reload it and try again"),
        ));
    }
    if version_content(&mut *conn, id, current).await? == input.content {
        return get(conn, id).await;
    }
    let version = current + 1;
    insert_version(
        conn,
        ctx,
        id,
        version,
        org_id,
        &input.content,
        input.notes.as_deref(),
    )
    .await?;
    sqlx::query("UPDATE snippets SET current_version = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(version)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("snippet.version_saved")
            .org(org_id)
            .target("snippet", id)
            .details(json!({ "version": version })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

/// Renames a snippet, or changes its description or format. The format
/// must suit the current content.
pub async fn update_details(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &SnippetDetails,
) -> SnippetResult<Snippet> {
    check_details(&input.name, input.description.as_deref())?;
    let snippet = get(&mut *conn, id).await?;
    if input.format != snippet.summary.format {
        check_content(input.format, &snippet.content)?;
    }
    sqlx::query(
        "UPDATE snippets SET name = $2, description = $3, format = $4, updated_at = now() \
          WHERE id = $1",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(clean(input.description.as_deref()))
    .bind(input.format.as_str())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("snippet.updated")
            .org(snippet.summary.org_id)
            .target("snippet", id)
            .details(json!({ "name": input.name.trim(), "format": input.format })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

pub async fn set_archived(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    archived: bool,
) -> SnippetResult<Snippet> {
    let snippet = summary(&mut *conn, id).await?;
    sqlx::query("UPDATE snippets SET archived = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(archived)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if archived {
            "snippet.archived"
        } else {
            "snippet.restored"
        })
        .org(snippet.org_id)
        .target("snippet", id),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

pub async fn summary(conn: &mut PgConnection, id: Uuid) -> SnippetResult<SnippetSummary> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM snippets WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(SnippetError::NotFound)
}

/// A snippet with its current version's content.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> SnippetResult<Snippet> {
    let summary = summary(&mut *conn, id).await?;
    let content = version_content(conn, id, summary.current_version).await?;
    Ok(Snippet { summary, content })
}

/// One version's content.
pub async fn version_content(
    conn: &mut PgConnection,
    id: Uuid,
    version: i32,
) -> SnippetResult<String> {
    sqlx::query_scalar(
        "SELECT content FROM snippet_versions WHERE snippet_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .fetch_optional(conn)
    .await?
    .ok_or(SnippetError::VersionNotFound)
}

pub async fn versions(conn: &mut PgConnection, id: Uuid) -> SnippetResult<Vec<SnippetVersion>> {
    summary(&mut *conn, id).await?;
    Ok(sqlx::query_as(
        "SELECT version, notes, created_by, created_at, pack FROM snippet_versions \
          WHERE snippet_id = $1 ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// Snippets in the caller's scope, by name.
pub async fn list(conn: &mut PgConnection) -> SnippetResult<Vec<SnippetSummary>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM snippets ORDER BY archived, lower(name), id"
    )))
    .fetch_all(conn)
    .await?)
}

/// The snippet `key` refers to from `org_id`: its own or the nearest
/// organization above it that has one (not archived), with its current
/// content.
pub async fn find(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> SnippetResult<Option<Snippet>> {
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT s.id FROM snippets s JOIN organizations o ON o.id = s.org_id \
          WHERE s.key = $1 AND NOT s.archived \
            AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(key)
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await?;
    match id {
        Some(id) => Ok(Some(get(conn, id).await?)),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_is_checked_for_its_format() {
        assert!(check_content(SnippetFormat::Text, "  ").is_err());
        assert!(check_content(SnippetFormat::Json, r#"{"a": 1}"#).is_ok());
        assert!(check_content(SnippetFormat::Json, "{a: 1").is_err());
        // Jinja is checked once rendered.
        assert!(check_content(SnippetFormat::Json, r#"{"n": {{ n }}}"#).is_ok());
        assert!(check_content(SnippetFormat::Yaml, "a: 1\nb: [2, 3]\n").is_ok());
        assert!(check_content(SnippetFormat::Yaml, "a: [1, 2\n").is_err());
        assert!(check_content(SnippetFormat::Html, "<p>Hi</p>").is_ok());
        assert!(check_content(SnippetFormat::Prompt, &"x".repeat(MAX_CONTENT_BYTES + 1)).is_err());
        assert!(valid_key("welcome-email"));
        assert!(!valid_key("Welcome"));
        assert_eq!(
            SnippetFormat::try_from("prompt".to_owned()),
            Ok(SnippetFormat::Prompt)
        );
    }
}
