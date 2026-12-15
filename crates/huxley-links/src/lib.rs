//! Links (sc-113): bookmarks to the tools people use, shown under Home with
//! a category and a logo. Each belongs to an organization (seen there and
//! below by holders of `link:read`) and may be narrowed to teams, so people
//! only see the links useful to them.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_orgs::settings::{SettingKind, validate};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    /// What's wrong with the input: `(field, message)`.
    #[error("{0}: {1}")]
    Invalid(&'static str, String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type LinkResult<T> = Result<T, LinkError>;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = HomeLink)]
pub struct Link {
    pub id: Uuid,
    pub org_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    /// Links are grouped by it.
    pub category: Option<String>,
    pub url: String,
    /// A `data:` URL.
    pub logo: Option<String>,
    /// Who sees it: members of these teams (empty: everyone who can see
    /// links there).
    pub audience_teams: Vec<Uuid>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = HomeLinkInput)]
pub struct LinkInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    /// An `http` or `https` address.
    pub url: String,
    /// A PNG, JPEG, WebP or SVG image as a `data:` URL, up to 200 KB.
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub audience_teams: Vec<Uuid>,
    /// The version read, to change it only if nobody else has meanwhile.
    #[serde(default)]
    pub version: Option<i32>,
}

/// Who is looking.
#[derive(Debug, Clone, Default)]
pub struct Viewer {
    pub user: Uuid,
    /// Holds `link:manage` everywhere: sees every link, to manage it.
    pub manage_all: bool,
    /// Where they hold `link:manage`: they see every link there.
    pub managed: Vec<Uuid>,
    pub teams: Vec<Uuid>,
}

impl Viewer {
    /// `user`'s teams.
    pub async fn load(
        conn: &mut PgConnection,
        user: Uuid,
        manage_all: bool,
        managed: Vec<Uuid>,
    ) -> LinkResult<Self> {
        let teams = sqlx::query_scalar("SELECT team_id FROM team_members WHERE user_id = $1")
            .bind(user)
            .fetch_all(conn)
            .await?;
        Ok(Self {
            user,
            manage_all,
            managed,
            teams,
        })
    }
}

const COLUMNS: &str =
    "id, org_id, name, description, category, url, logo, audience_teams, version, updated_at";

/// Meant for the viewer, or where they manage links (`$1` manage all, `$2`
/// managed orgs, `$3` teams).
const VISIBLE: &str = "($1 OR org_id = ANY($2) OR cardinality(audience_teams) = 0 \
     OR audience_teams && $3)";

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    org_id: Uuid,
    name: String,
    description: Option<String>,
    category: Option<String>,
    url: String,
    logo: Option<String>,
    audience_teams: Vec<Uuid>,
    version: i32,
    updated_at: OffsetDateTime,
}

impl From<Row> for Link {
    fn from(r: Row) -> Self {
        Self {
            id: r.id,
            org_id: r.org_id,
            name: r.name,
            description: r.description,
            category: r.category,
            url: r.url,
            logo: r.logo,
            audience_teams: r.audience_teams,
            version: r.version,
            updated_at: r.updated_at,
        }
    }
}

/// Trimmed, or `None` when blank.
fn text(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|v| !v.is_empty())
}

/// The input, checked and tidied.
struct Checked<'a> {
    name: &'a str,
    description: Option<&'a str>,
    category: Option<&'a str>,
    url: String,
    logo: Option<&'a str>,
}

async fn check<'a>(conn: &mut PgConnection, input: &'a LinkInput) -> LinkResult<Checked<'a>> {
    let bad = |field, message: &str| Err(LinkError::Invalid(field, message.into()));
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return bad("name", "a name is 1 to 100 characters");
    }
    let description = text(input.description.as_deref());
    if description.is_some_and(|d| d.chars().count() > 500) {
        return bad("description", "a description is up to 500 characters");
    }
    let category = text(input.category.as_deref());
    if category.is_some_and(|c| c.chars().count() > 50) {
        return bad("category", "a category is up to 50 characters");
    }
    let url = match url::Url::parse(input.url.trim()) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => u.to_string(),
        _ => return bad("url", "enter a web address starting https:// or http://"),
    };
    if url.len() > 2000 {
        return bad("url", "that address is too long");
    }
    let logo = text(input.logo.as_deref());
    if let Some(l) = logo
        && validate(SettingKind::Image, l).is_err()
    {
        return bad("logo", "choose a PNG, JPEG, WebP or SVG image up to 200 KB");
    }
    if !input.audience_teams.is_empty() {
        let known: i64 = sqlx::query_scalar("SELECT count(*) FROM teams WHERE id = ANY($1)")
            .bind(&input.audience_teams)
            .fetch_one(conn)
            .await?;
        let mut wanted = input.audience_teams.clone();
        wanted.sort_unstable();
        wanted.dedup();
        if usize::try_from(known).unwrap_or(0) != wanted.len() {
            return bad("audienceTeams", "one of those teams doesn't exist");
        }
    }
    Ok(Checked {
        name,
        description,
        category,
        url,
        logo,
    })
}

fn sorted_teams(teams: &[Uuid]) -> Vec<Uuid> {
    let mut t = teams.to_vec();
    t.sort_unstable();
    t.dedup();
    t
}

/// Links in the transaction's scope meant for `viewer`, by category (none
/// last) then name.
pub async fn list(conn: &mut PgConnection, viewer: &Viewer) -> LinkResult<Vec<Link>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM links WHERE {VISIBLE} \
         ORDER BY lower(category) NULLS LAST, lower(name), id"
    )))
    .bind(viewer.manage_all)
    .bind(&viewer.managed)
    .bind(&viewer.teams)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Link::from).collect())
}

/// One link, if `viewer` may see it.
pub async fn get(conn: &mut PgConnection, viewer: &Viewer, id: Uuid) -> LinkResult<Option<Link>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM links WHERE id = $4 AND {VISIBLE}"
    )))
    .bind(viewer.manage_all)
    .bind(&viewer.managed)
    .bind(&viewer.teams)
    .bind(id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(Link::from))
}

fn audit_err(e: impl std::fmt::Display) -> LinkError {
    LinkError::Db(sqlx::Error::Protocol(e.to_string()))
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &LinkInput,
) -> LinkResult<Link> {
    let c = check(conn, input).await?;
    let id = Uuid::now_v7();
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO links (id, org_id, name, description, category, url, logo, audience_teams, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING {COLUMNS}"
    )))
    .bind(id)
    .bind(org_id)
    .bind(c.name)
    .bind(c.description)
    .bind(c.category)
    .bind(&c.url)
    .bind(c.logo)
    .bind(sorted_teams(&input.audience_teams))
    .bind(ctx.actor.id())
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("link.created")
            .org(org_id)
            .target("link", id)
            .details(json!({ "name": c.name, "url": c.url })),
    )
    .await
    .map_err(audit_err)?;
    Ok(row.into())
}

/// Replaces a link. `Ok(None)`: no such link, or (given a version) someone
/// changed it meanwhile.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &LinkInput,
) -> LinkResult<Option<Link>> {
    let c = check(conn, input).await?;
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE links SET name = $2, description = $3, category = $4, url = $5, logo = $6, \
                audience_teams = $7, version = version + 1, updated_at = now() \
          WHERE id = $1 AND ($8::integer IS NULL OR version = $8) RETURNING {COLUMNS}"
    )))
    .bind(id)
    .bind(c.name)
    .bind(c.description)
    .bind(c.category)
    .bind(&c.url)
    .bind(c.logo)
    .bind(sorted_teams(&input.audience_teams))
    .bind(input.version)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else { return Ok(None) };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("link.updated")
            .org(row.org_id)
            .target("link", id)
            .details(json!({ "name": c.name, "url": c.url })),
    )
    .await
    .map_err(audit_err)?;
    Ok(Some(row.into()))
}

/// Deletes a link; `false` when there was none.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> LinkResult<bool> {
    let gone: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM links WHERE id = $1 RETURNING org_id, name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some((org, name)) = gone else {
        return Ok(false);
    };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("link.deleted")
            .org(org)
            .target("link", id)
            .details(json!({ "name": name })),
    )
    .await
    .map_err(audit_err)?;
    Ok(true)
}

/// The teams a link can be narrowed to, by name.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = LinkTeam)]
pub struct Team {
    pub id: Uuid,
    pub name: String,
}

pub async fn teams(conn: &mut PgConnection) -> LinkResult<Vec<Team>> {
    Ok(
        sqlx::query_as("SELECT id, name FROM teams ORDER BY lower(name), id")
            .fetch_all(conn)
            .await?,
    )
}
