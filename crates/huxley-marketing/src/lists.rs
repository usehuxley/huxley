//! Lists: who a campaign can be aimed at.
//!
//! - **Static** lists hold contacts added and removed by hand.
//! - **Dynamic** lists are a saved [`Audience`], resolved each time.
//!
//! Both belong to a provider organization and only reach the contacts of
//! organizations at and below it that the caller can see (row-level
//! security on contacts does the second part).

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::consent::ConsentStatus;
use crate::{MarketingError, MarketingResult, invalid, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = MarketingListKind)]
pub enum Kind {
    Static,
    Dynamic,
}

/// Who a dynamic list holds: contacts matching every part that's set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = MarketingAudience)]
pub struct Audience {
    /// Contacts of these companies, or of the organizations below them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub org_ids: Vec<Uuid>,
    /// The company's relationship: client, prospect, partner or vendor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relationships: Vec<String>,
    /// The company's status: active, inactive, onboarding or offboarding.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub company_statuses: Vec<String>,
    /// The company has one of these tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub company_tag_ids: Vec<Uuid>,
    /// The contact has one of these tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contact_tag_ids: Vec<Uuid>,
    /// The contact's job title contains this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_title: Option<String>,
    /// Only contacts who opted in to marketing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opted_in_only: bool,
    /// Only contacts with an email address.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub with_email: bool,
}

const RELATIONSHIPS: &[&str] = &["client", "prospect", "partner", "vendor"];
const COMPANY_STATUSES: &[&str] = &["active", "inactive", "onboarding", "offboarding"];

impl Audience {
    fn check(&self) -> MarketingResult<Self> {
        if self
            .relationships
            .iter()
            .any(|r| !RELATIONSHIPS.contains(&r.as_str()))
        {
            return invalid(
                "filter",
                "relationships are client, prospect, partner or vendor",
            );
        }
        if self
            .company_statuses
            .iter()
            .any(|r| !COMPANY_STATUSES.contains(&r.as_str()))
        {
            return invalid(
                "filter",
                "company statuses are active, inactive, onboarding or offboarding",
            );
        }
        if self.org_ids.len() + self.company_tag_ids.len() + self.contact_tag_ids.len() > 500 {
            return invalid("filter", "at most 500 companies and tags");
        }
        Ok(Self {
            job_title: text("filter", self.job_title.as_deref(), 200)?,
            ..self.clone()
        })
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingList)]
pub struct List {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub name: String,
    pub description: String,
    pub kind: Kind,
    #[sqlx(json)]
    pub filter: Audience,
    /// Static lists: how many contacts are on it. Dynamic lists: null
    /// (resolved when it's used).
    pub size: Option<i64>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = MarketingListInput)]
pub struct ListInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Fixed once it's made.
    pub kind: Kind,
    /// Dynamic lists only.
    #[serde(default)]
    pub filter: Audience,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

/// A contact, as lists and campaigns show them.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingContact)]
pub struct Contact {
    pub contact_id: Uuid,
    pub name: String,
    pub email: Option<String>,
    pub job_title: Option<String>,
    /// The contact's company.
    pub org_id: Uuid,
    pub org_name: String,
    /// Their marketing consent, when it's recorded.
    pub consent: Option<ConsentStatus>,
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ContactQuery {
    /// In the name, the email or the company.
    pub q: Option<String>,
    /// At most this many (default 500, at most 50000).
    pub limit: Option<i64>,
}

const SELECT: &str = "SELECT l.id, l.org_id, o.name AS org_name, l.name, l.description, l.kind, l.filter, \
        CASE WHEN l.kind = 'static' \
             THEN (SELECT count(*) FROM marketing_list_members m WHERE m.list_id = l.id) END AS size, \
        l.version, l.created_at, l.updated_at \
   FROM marketing_lists l JOIN organizations o ON o.id = l.org_id";

pub async fn get(conn: &mut PgConnection, id: Uuid) -> MarketingResult<List> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE l.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)
}

/// The organization a list belongs to (run in system scope).
pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Uuid> {
    sqlx::query_scalar("SELECT org_id FROM marketing_lists WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)
}

/// Lists you can see, by name.
pub async fn list(conn: &mut PgConnection) -> MarketingResult<Vec<List>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY lower(l.name) LIMIT 1000"
    )))
    .fetch_all(conn)
    .await?)
}

fn check(input: &ListInput) -> MarketingResult<(String, Audience)> {
    if input.description.chars().count() > 2000 {
        return invalid("description", "at most 2000 characters");
    }
    let filter = match input.kind {
        Kind::Static => Audience::default(),
        Kind::Dynamic => input.filter.check()?,
    };
    Ok((required("name", &input.name, 200)?, filter))
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &ListInput,
) -> MarketingResult<List> {
    let (name, filter) = check(input)?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO marketing_lists (id, org_id, name, description, kind, filter, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(org_id)
    .bind(&name)
    .bind(&input.description)
    .bind(input.kind)
    .bind(sqlx::types::Json(&filter))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.list_created")
            .org(org_id)
            .target("marketing_list", id)
            .details(json!({ "name": name, "kind": input.kind })),
    )
    .await?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ListInput,
) -> MarketingResult<List> {
    let current = get(&mut *conn, id).await?;
    if current.kind != input.kind {
        return invalid("kind", "a list's kind can't change");
    }
    let (name, filter) = check(input)?;
    let version = input
        .version
        .ok_or_else(|| MarketingError::Invalid("version", "required".into()))?;
    let done = sqlx::query(
        "UPDATE marketing_lists SET name = $3, description = $4, filter = $5, \
            version = version + 1, updated_at = now() WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .bind(&name)
    .bind(&input.description)
    .bind(sqlx::types::Json(&filter))
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(MarketingError::VersionConflict);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.list_updated")
            .org(current.org_id)
            .target("marketing_list", id)
            .details(json!({ "name": name })),
    )
    .await?;
    get(conn, id).await
}

pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> MarketingResult<()> {
    let current = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM marketing_lists WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.list_deleted")
            .org(current.org_id)
            .target("marketing_list", id)
            .details(json!({ "name": current.name })),
    )
    .await?;
    Ok(())
}

/// The columns of a [`Contact`] from `crm_contacts c`, `organizations g`
/// (its company) and its primary company link `pl`.
pub(crate) const CONTACT_COLUMNS: &str = "c.id AS contact_id, \
    coalesce(nullif(btrim(c.first_name || ' ' || c.last_name), ''), c.email, '') AS name, \
    c.email, pl.job_title, c.org_id, g.name AS org_name, \
    (SELECT k.status FROM marketing_consents k WHERE k.contact_id = c.id) AS consent";

pub(crate) const CONTACT_JOINS: &str = "JOIN organizations g ON g.id = c.org_id \
    LEFT JOIN crm_contact_companies pl ON pl.contact_id = c.id AND pl.is_primary";

/// Contacts in `top`'s organization or below, matching `audience`, with
/// `q` in the name, email or company. Parameters from `$1`: top, then
/// the audience's parts, then q, then limit.
const AUDIENCE_WHERE: &str = "c.archived_at IS NULL \
    AND g.path <@ (SELECT t.path FROM organizations t WHERE t.id = $1) \
    AND (cardinality($2::uuid[]) = 0 OR EXISTS (SELECT 1 FROM organizations f \
         WHERE f.id = ANY($2) AND g.path <@ f.path)) \
    AND (cardinality($3::text[]) = 0 OR EXISTS (SELECT 1 FROM crm_companies co \
         WHERE co.org_id = c.org_id AND co.relationship = ANY($3))) \
    AND (cardinality($4::text[]) = 0 OR EXISTS (SELECT 1 FROM crm_companies co \
         WHERE co.org_id = c.org_id AND co.status = ANY($4))) \
    AND (cardinality($5::uuid[]) = 0 OR EXISTS (SELECT 1 FROM entity_tags t \
         WHERE t.entity_type = 'organization' AND t.entity_id = c.org_id AND t.tag_id = ANY($5))) \
    AND (cardinality($6::uuid[]) = 0 OR EXISTS (SELECT 1 FROM entity_tags t \
         WHERE t.entity_type = 'contact' AND t.entity_id = c.id AND t.tag_id = ANY($6))) \
    AND ($7::text IS NULL OR pl.job_title ILIKE '%' || $7 || '%') \
    AND (NOT $8 OR EXISTS (SELECT 1 FROM marketing_consents k \
         WHERE k.contact_id = c.id AND k.status = 'opted_in')) \
    AND (NOT $9 OR coalesce(btrim(c.email), '') <> '') \
    AND ($10::text IS NULL OR (c.first_name || ' ' || c.last_name) ILIKE '%' || $10 || '%' \
         OR c.email ILIKE '%' || $10 || '%' OR g.name ILIKE '%' || $10 || '%')";

fn search(q: Option<&str>) -> Option<String> {
    q.map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_owned)
}

fn limit(l: Option<i64>) -> i64 {
    l.unwrap_or(500).clamp(1, 50_000)
}

/// Contacts at or below `top` matching `audience` (all of them for the
/// default audience), by name.
pub async fn resolve(
    conn: &mut PgConnection,
    top: Uuid,
    audience: &Audience,
    query: &ContactQuery,
) -> MarketingResult<Vec<Contact>> {
    let a = audience.check()?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {CONTACT_COLUMNS} FROM crm_contacts c {CONTACT_JOINS} \
          WHERE {AUDIENCE_WHERE} ORDER BY lower(c.last_name), lower(c.first_name), c.id LIMIT $11"
    )))
    .bind(top)
    .bind(&a.org_ids)
    .bind(&a.relationships)
    .bind(&a.company_statuses)
    .bind(&a.company_tag_ids)
    .bind(&a.contact_tag_ids)
    .bind(a.job_title)
    .bind(a.opted_in_only)
    .bind(a.with_email)
    .bind(search(query.q.as_deref()))
    .bind(limit(query.limit))
    .fetch_all(conn)
    .await?)
}

/// How many contacts at or below `top` match `audience`.
pub async fn count(
    conn: &mut PgConnection,
    top: Uuid,
    audience: &Audience,
) -> MarketingResult<i64> {
    let a = audience.check()?;
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM crm_contacts c {CONTACT_JOINS} WHERE {AUDIENCE_WHERE}"
    )))
    .bind(top)
    .bind(&a.org_ids)
    .bind(&a.relationships)
    .bind(&a.company_statuses)
    .bind(&a.company_tag_ids)
    .bind(&a.contact_tag_ids)
    .bind(a.job_title)
    .bind(a.opted_in_only)
    .bind(a.with_email)
    .bind(None::<String>)
    .fetch_one(conn)
    .await?)
}

/// Who's on a list now: a static list's contacts, or a dynamic list's
/// matches.
pub async fn contacts(
    conn: &mut PgConnection,
    id: Uuid,
    query: &ContactQuery,
) -> MarketingResult<Vec<Contact>> {
    let list = get(&mut *conn, id).await?;
    match list.kind {
        Kind::Dynamic => resolve(conn, list.org_id, &list.filter, query).await,
        Kind::Static => Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {CONTACT_COLUMNS} FROM marketing_list_members m \
               JOIN crm_contacts c ON c.id = m.contact_id {CONTACT_JOINS} \
              WHERE m.list_id = $1 AND c.archived_at IS NULL \
                AND ($2::text IS NULL OR (c.first_name || ' ' || c.last_name) ILIKE '%' || $2 || '%' \
                     OR c.email ILIKE '%' || $2 || '%' OR g.name ILIKE '%' || $2 || '%') \
              ORDER BY lower(c.last_name), lower(c.first_name), c.id LIMIT $3"
        )))
        .bind(id)
        .bind(search(query.q.as_deref()))
        .bind(limit(query.limit))
        .fetch_all(conn)
        .await?),
    }
}

/// Of `contacts`, those the caller can see at or below `top`.
pub(crate) async fn reachable(
    conn: &mut PgConnection,
    top: Uuid,
    contacts: &[Uuid],
) -> MarketingResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT c.id FROM crm_contacts c JOIN organizations g ON g.id = c.org_id \
          WHERE c.id = ANY($2) AND c.archived_at IS NULL \
            AND g.path <@ (SELECT t.path FROM organizations t WHERE t.id = $1)",
    )
    .bind(top)
    .bind(contacts)
    .fetch_all(conn)
    .await?)
}

/// Adds contacts to a static list; returns how many were new. Contacts
/// outside the list's reach are refused.
pub async fn add(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    contacts: &[Uuid],
) -> MarketingResult<u64> {
    let list = get(&mut *conn, id).await?;
    if list.kind != Kind::Static {
        return invalid(
            "contactIds",
            "a dynamic list's contacts come from its filter",
        );
    }
    if contacts.len() > 50_000 {
        return invalid("contactIds", "at most 50000 at a time");
    }
    let ok = reachable(&mut *conn, list.org_id, contacts).await?;
    if ok.len() < dedup(contacts).len() {
        return invalid(
            "contactIds",
            "some contacts aren't in this list's organizations",
        );
    }
    let added = sqlx::query(
        "INSERT INTO marketing_list_members (list_id, contact_id, org_id, added_by) \
         SELECT $1, unnest($2::uuid[]), $3, $4 ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(&ok)
    .bind(list.org_id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if added > 0 {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("marketing.list_members_added")
                .org(list.org_id)
                .target("marketing_list", id)
                .details(json!({ "added": added })),
        )
        .await?;
    }
    Ok(added)
}

/// Takes contacts off a static list; returns how many were on it.
pub async fn remove(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    contacts: &[Uuid],
) -> MarketingResult<u64> {
    let list = get(&mut *conn, id).await?;
    if list.kind != Kind::Static {
        return invalid(
            "contactIds",
            "a dynamic list's contacts come from its filter",
        );
    }
    let removed = sqlx::query(
        "DELETE FROM marketing_list_members WHERE list_id = $1 AND contact_id = ANY($2)",
    )
    .bind(id)
    .bind(contacts)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if removed > 0 {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("marketing.list_members_removed")
                .org(list.org_id)
                .target("marketing_list", id)
                .details(json!({ "removed": removed })),
        )
        .await?;
    }
    Ok(removed)
}

pub(crate) fn dedup(ids: &[Uuid]) -> Vec<Uuid> {
    let mut v = ids.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

/// Every contact id on a list now (for adding a list to a campaign).
/// Everyone on a list now (a static list's members, or a dynamic list's
/// matches).
pub async fn all_ids(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Vec<Uuid>> {
    Ok(contacts(
        conn,
        id,
        &ContactQuery {
            q: None,
            limit: Some(50_000),
        },
    )
    .await?
    .into_iter()
    .map(|c| c.contact_id)
    .collect())
}
