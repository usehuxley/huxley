//! Knowledge pages of engine projects (ADR-127): markdown kept with a
//! project, the context for the assistant that builds things in it.
//!
//! A page has a slug (unique in its project), a title, a markdown body (at
//! most 256 KB) and a position in the project's order. Every save bumps its
//! `revision`; a save made on an older revision is refused with the current
//! one, so two editors don't overwrite each other. An archived project's
//! pages can be read but not changed. Pages go with their project.
//!
//! Every change is audited against the project, without the body (only its
//! length).

use huxley_core::RequestContext;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::audit::{self, AuditRecord};
use crate::engine_projects::{self, EngineProject, EngineProjectError, valid_key};

/// The audit target (the project).
const TARGET: &str = "engine_project";

/// The most a page's body holds, in bytes (256 KB).
pub const MAX_BODY_BYTES: usize = 256 * 1024;

/// The most pages a project holds.
pub const MAX_PAGES: i64 = 500;

/// Slugs the API's paths use (`/pages/order`), so no page can have them.
pub const RESERVED_SLUGS: &[&str] = &["order"];

#[derive(Debug, thiserror::Error)]
pub enum PageError {
    #[error("engine project not found")]
    ProjectNotFound,
    #[error("knowledge page not found")]
    NotFound,
    #[error("there's already a page {0:?} in this project")]
    SlugTaken(String),
    #[error("{message}")]
    Invalid {
        field: &'static str,
        message: String,
    },
    #[error("the project is archived: restore it to change its pages")]
    Archived,
    /// The page was saved meanwhile: it's at `current` now.
    #[error("the page was changed since revision {expected}: it's at revision {current} now")]
    RevisionConflict { expected: i32, current: i32 },
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type PageResult<T> = Result<T, PageError>;

/// A page in the project's list, without its body.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = EngineProjectPageSummary)]
pub struct PageSummary {
    pub id: Uuid,
    /// Unique in the project: lowercase letters, digits and dashes.
    pub slug: String,
    pub title: String,
    /// Its place in the project's order (lowest first).
    pub position: i32,
    /// Bumped by every save, from 1.
    pub revision: i32,
    /// How long the body is, in bytes.
    pub size: i32,
    pub updated_by: Option<Uuid>,
    pub updated_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A page, with its markdown body.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = EngineProjectPage)]
pub struct Page {
    pub id: Uuid,
    pub project_id: Uuid,
    pub org_id: Uuid,
    pub slug: String,
    pub title: String,
    /// Markdown.
    pub body: String,
    pub position: i32,
    pub revision: i32,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Option<Uuid>,
    pub updated_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A page to make. It goes last in the project's order.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewEngineProjectPage)]
pub struct NewPage {
    /// `^[a-z][a-z0-9-]{0,63}$`, unique in the project (not `order`).
    pub slug: String,
    /// 1 to 200 characters.
    pub title: String,
    /// Markdown, at most 256 KB.
    #[serde(default)]
    pub body: String,
}

/// Changes to a page, made on `revision`: what's left out stays as it is.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = EngineProjectPageChanges)]
pub struct PageChanges {
    /// The revision the changes were made on. Another one (the page was
    /// saved meanwhile) is a 409 with the current revision.
    pub revision: i32,
    #[serde(default)]
    pub title: Option<String>,
    /// A new slug (renames the page's address).
    #[serde(default)]
    pub slug: Option<String>,
    /// Markdown, at most 256 KB.
    #[serde(default)]
    pub body: Option<String>,
}

const SUMMARY: &str = "p.id, p.slug, p.title, p.position, p.revision, \
     octet_length(p.body) AS size, p.updated_by, u.display_name AS updated_by_name, p.updated_at";
const FULL: &str = "p.id, p.project_id, p.org_id, p.slug, p.title, p.body, p.position, \
     p.revision, p.created_by, p.created_at, p.updated_by, u.display_name AS updated_by_name, \
     p.updated_at";
const FROM: &str = "engine_project_pages p LEFT JOIN users u ON u.id = p.updated_by";

fn invalid(field: &'static str, message: &str) -> PageError {
    PageError::Invalid {
        field,
        message: message.to_owned(),
    }
}

fn db(e: crate::DbError) -> PageError {
    match e {
        crate::DbError::Sqlx(e) => PageError::Db(e),
        other => PageError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

fn project_err(e: EngineProjectError) -> PageError {
    match e {
        EngineProjectError::Db(e) => PageError::Db(e),
        _ => PageError::ProjectNotFound,
    }
}

/// Whether `slug` can name a page: a project key's form, and not reserved.
pub fn valid_slug(slug: &str) -> bool {
    valid_key(slug) && !RESERVED_SLUGS.contains(&slug)
}

fn clean_slug(slug: &str) -> PageResult<String> {
    let slug = slug.trim();
    if RESERVED_SLUGS.contains(&slug) {
        return Err(invalid("slug", "that slug is reserved: choose another"));
    }
    if !valid_slug(slug) {
        return Err(invalid(
            "slug",
            "a slug starts with a lowercase letter, then up to 63 lowercase letters, digits or dashes",
        ));
    }
    Ok(slug.to_owned())
}

fn clean_title(title: &str) -> PageResult<String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(invalid("title", "a page's title is 1 to 200 characters"));
    }
    Ok(title.to_owned())
}

fn check_body(body: &str) -> PageResult<()> {
    if body.len() > MAX_BODY_BYTES {
        return Err(invalid("body", "a page is at most 256 KB"));
    }
    Ok(())
}

/// The project, if it's visible here.
async fn project(conn: &mut PgConnection, project_id: Uuid) -> PageResult<EngineProject> {
    engine_projects::get(conn, project_id)
        .await
        .map_err(project_err)
}

/// The project, if it's visible here and can be changed (not archived).
async fn writable(conn: &mut PgConnection, project_id: Uuid) -> PageResult<EngineProject> {
    let p = project(conn, project_id).await?;
    if p.archived {
        return Err(PageError::Archived);
    }
    Ok(p)
}

fn slug_taken(slug: &str) -> impl FnOnce(sqlx::Error) -> PageError + '_ {
    move |e| match &e {
        sqlx::Error::Database(d)
            if d.constraint() == Some("engine_project_pages_project_id_slug_key") =>
        {
            PageError::SlugTaken(slug.to_owned())
        }
        _ => PageError::Db(e),
    }
}

/// Project `project_id`'s pages in order, without their bodies.
pub async fn list(conn: &mut PgConnection, project_id: Uuid) -> PageResult<Vec<PageSummary>> {
    project(&mut *conn, project_id).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY} FROM {FROM} WHERE p.project_id = $1 ORDER BY p.position, p.slug"
    )))
    .bind(project_id)
    .fetch_all(conn)
    .await?)
}

/// How many pages project `project_id` has (visible here).
pub async fn count(conn: &mut PgConnection, project_id: Uuid) -> PageResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM engine_project_pages WHERE project_id = $1")
            .bind(project_id)
            .fetch_one(conn)
            .await?,
    )
}

/// Page `slug` of project `project_id`.
pub async fn get(conn: &mut PgConnection, project_id: Uuid, slug: &str) -> PageResult<Page> {
    project(&mut *conn, project_id).await?;
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {FULL} FROM {FROM} WHERE p.project_id = $1 AND p.slug = $2"
    )))
    .bind(project_id)
    .bind(slug)
    .fetch_optional(conn)
    .await?
    .ok_or(PageError::NotFound)
}

/// Makes a page, last in the project's order.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    project_id: Uuid,
    input: &NewPage,
) -> PageResult<Page> {
    let p = writable(&mut *conn, project_id).await?;
    let slug = clean_slug(&input.slug)?;
    let title = clean_title(&input.title)?;
    check_body(&input.body)?;
    // One writer at a time per project, for the position and the count.
    sqlx::query("SELECT 1 FROM engine_projects WHERE id = $1 FOR UPDATE")
        .bind(project_id)
        .execute(&mut *conn)
        .await?;
    if count(&mut *conn, project_id).await? >= MAX_PAGES {
        return Err(invalid("slug", "a project holds at most 500 pages"));
    }
    let actor = ctx.actor.id();
    sqlx::query(
        "INSERT INTO engine_project_pages \
             (id, project_id, org_id, slug, title, body, position, created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6, \
                 (SELECT coalesce(max(position), -1) + 1 FROM engine_project_pages WHERE project_id = $2), \
                 $7, $7)",
    )
    .bind(huxley_core::new_id())
    .bind(project_id)
    .bind(p.org_id)
    .bind(&slug)
    .bind(&title)
    .bind(&input.body)
    .bind(actor)
    .execute(&mut *conn)
    .await
    .map_err(slug_taken(&slug))?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("engine_project.page_created")
            .org(p.org_id)
            .target(TARGET, project_id)
            .details(json!({ "slug": slug, "title": title, "bodyBytes": input.body.len() })),
    )
    .await
    .map_err(db)?;
    get(conn, project_id, &slug).await
}

/// Changes page `slug` (its title, slug or body), made on
/// `changes.revision`. Saving bumps the revision; a page saved meanwhile is
/// a [`PageError::RevisionConflict`].
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    project_id: Uuid,
    slug: &str,
    changes: &PageChanges,
) -> PageResult<Page> {
    let p = writable(&mut *conn, project_id).await?;
    let current = get(&mut *conn, project_id, slug).await?;
    if current.revision != changes.revision {
        return Err(PageError::RevisionConflict {
            expected: changes.revision,
            current: current.revision,
        });
    }
    let title = match &changes.title {
        Some(t) => clean_title(t)?,
        None => current.title.clone(),
    };
    let new_slug = match &changes.slug {
        Some(s) if s.trim() != current.slug => clean_slug(s)?,
        _ => current.slug.clone(),
    };
    let body = changes.body.as_ref().unwrap_or(&current.body);
    check_body(body)?;
    if title == current.title && new_slug == current.slug && *body == current.body {
        return Ok(current);
    }
    let updated = sqlx::query(
        "UPDATE engine_project_pages \
            SET title = $4, slug = $5, body = $6, revision = revision + 1, \
                updated_by = $7, updated_at = now() \
          WHERE project_id = $1 AND slug = $2 AND revision = $3",
    )
    .bind(project_id)
    .bind(slug)
    .bind(changes.revision)
    .bind(&title)
    .bind(&new_slug)
    .bind(body)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(slug_taken(&new_slug))?;
    if updated.rows_affected() == 0 {
        // Saved by someone else between the read and the write.
        let now = get(&mut *conn, project_id, slug).await?;
        return Err(PageError::RevisionConflict {
            expected: changes.revision,
            current: now.revision,
        });
    }
    let mut details = json!({
        "slug": new_slug,
        "title": title,
        "revision": current.revision + 1,
        "bodyChanged": *body != current.body,
        "bodyBytes": body.len(),
    });
    if new_slug != current.slug {
        details["previousSlug"] = json!(current.slug);
    }
    if title != current.title {
        details["previousTitle"] = json!(current.title);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("engine_project.page_updated")
            .org(p.org_id)
            .target(TARGET, project_id)
            .details(details),
    )
    .await
    .map_err(db)?;
    get(conn, project_id, &new_slug).await
}

/// Deletes page `slug`.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    project_id: Uuid,
    slug: &str,
) -> PageResult<()> {
    let p = writable(&mut *conn, project_id).await?;
    let current = get(&mut *conn, project_id, slug).await?;
    sqlx::query("DELETE FROM engine_project_pages WHERE id = $1")
        .bind(current.id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("engine_project.page_deleted")
            .org(p.org_id)
            .target(TARGET, project_id)
            .details(json!({
                "slug": current.slug,
                "title": current.title,
                "revision": current.revision,
                "bodyBytes": current.body.len(),
            })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// Puts the project's pages in the order of `slugs`, which names each of
/// them once. Revisions stay as they are.
pub async fn reorder(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    project_id: Uuid,
    slugs: &[String],
) -> PageResult<Vec<PageSummary>> {
    let p = writable(&mut *conn, project_id).await?;
    sqlx::query("SELECT 1 FROM engine_projects WHERE id = $1 FOR UPDATE")
        .bind(project_id)
        .execute(&mut *conn)
        .await?;
    let mut existing: Vec<String> =
        sqlx::query_scalar("SELECT slug FROM engine_project_pages WHERE project_id = $1")
            .bind(project_id)
            .fetch_all(&mut *conn)
            .await?;
    let mut given = slugs.to_vec();
    existing.sort();
    given.sort();
    if existing != given {
        return Err(invalid(
            "slugs",
            "list each of the project's pages once, in the order you want",
        ));
    }
    sqlx::query(
        "UPDATE engine_project_pages p SET position = o.n - 1 \
           FROM unnest($2::text[]) WITH ORDINALITY AS o(slug, n) \
          WHERE p.project_id = $1 AND p.slug = o.slug AND p.position <> o.n - 1",
    )
    .bind(project_id)
    .bind(slugs)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("engine_project.pages_reordered")
            .org(p.org_id)
            .target(TARGET, project_id)
            .details(json!({ "slugs": slugs })),
    )
    .await
    .map_err(db)?;
    list(conn, project_id).await
}

/// A page with the pack that installed it, for installing a pack over it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PackedPage {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub body: String,
    pub revision: i32,
    /// The pack that installed it (its key), if one did.
    pub pack_key: Option<String>,
    /// The slug the pack gave it (it may have been renamed since).
    pub pack_slug: Option<String>,
    /// Its revision when the pack wrote it: another one now means it was
    /// changed here since.
    pub pack_revision: Option<i32>,
}

impl PackedPage {
    /// Installed by `pack_key` and not changed since.
    pub fn untouched_from(&self, pack_key: &str) -> bool {
        self.pack_key.as_deref() == Some(pack_key) && self.pack_revision == Some(self.revision)
    }
}

/// Project `project_id`'s pages in order, with the packs that installed
/// them.
pub async fn packed(conn: &mut PgConnection, project_id: Uuid) -> PageResult<Vec<PackedPage>> {
    Ok(sqlx::query_as(
        "SELECT id, slug, title, body, revision, pack ->> 'key' AS pack_key, \
                pack ->> 'slug' AS pack_slug, pack_revision \
           FROM engine_project_pages WHERE project_id = $1 ORDER BY position, slug",
    )
    .bind(project_id)
    .fetch_all(conn)
    .await?)
}

/// Records that `origin` installed page `id` as it is now: its slug and
/// revision, so a later change here is seen.
pub async fn stamp(
    conn: &mut PgConnection,
    id: Uuid,
    origin: &crate::origin::PackOrigin,
) -> PageResult<()> {
    sqlx::query(
        "UPDATE engine_project_pages \
            SET pack = $2::jsonb || jsonb_build_object('slug', slug), pack_revision = revision \
          WHERE id = $1",
    )
    .bind(id)
    .bind(sqlx::types::Json(origin))
    .execute(conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::valid_slug;

    #[test]
    fn slugs() {
        assert!(valid_slug("conventions"));
        assert!(valid_slug("api-notes-2"));
        assert!(!valid_slug("order"));
        assert!(!valid_slug("Notes"));
        assert!(!valid_slug("2nd"));
        assert!(!valid_slug(""));
    }
}
