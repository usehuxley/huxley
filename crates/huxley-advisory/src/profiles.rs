//! Service tiers, client profiles and stakeholders (ADR-107).

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{AdvisoryError, AdvisoryResult, required, text};

/// The account-team roles advisory reads (sc-146), by lowercased name:
/// whoever holds one at a client advises it. Archived roles count too, since
/// the people holding one keep it until they're taken off.
const ADVISOR_ROLES: &str = "('vcio', 'vciso', 'account manager')";

/// SQL selecting `cols` (of `m` the entry, `u` the user) for the people
/// holding account-team role `role` (lowercased) at the client `org` (an
/// SQL expression), first added first: the first is the primary one.
pub(crate) fn holders_sql(cols: &str, org: &str, role: &str) -> String {
    format!(
        "SELECT {cols} FROM crm_account_team m JOIN crm_team_roles r ON r.id = m.role_id \
           JOIN users u ON u.id = m.user_id \
         WHERE m.org_id = {org} AND lower(btrim(r.name)) = '{role}' ORDER BY m.created_at, m.id"
    )
}

/// SQL true when `user` (an SQL expression) advises the client `org`: holds
/// a vCIO, vCISO or Account Manager role on its account team.
pub(crate) fn advises_sql(org: &str, user: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM crm_account_team atm JOIN crm_team_roles atr ON atr.id = atm.role_id \
         WHERE atm.org_id = {org} AND atm.user_id = {user} AND lower(btrim(atr.name)) IN {ADVISOR_ROLES})"
    )
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdvisoryTier)]
pub struct Tier {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub position: i32,
    /// Clients on it.
    pub clients: i64,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AdvisoryTierInput)]
pub struct TierInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub position: i32,
}

pub async fn tiers(conn: &mut PgConnection) -> AdvisoryResult<Vec<Tier>> {
    Ok(sqlx::query_as(
        "SELECT t.id, t.name, t.description, t.position, \
            (SELECT count(*) FROM adv_profiles p WHERE p.tier_id = t.id) AS clients \
         FROM adv_tiers t ORDER BY t.position, lower(t.name)",
    )
    .fetch_all(conn)
    .await?)
}

/// Adds a tier, or (with `id`) changes one.
pub async fn save_tier(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Option<Uuid>,
    input: &TierInput,
) -> AdvisoryResult<Tier> {
    let name = required("name", &input.name, 100)?;
    let description = text("description", input.description.as_deref(), 2_000)?;
    let id = id.unwrap_or_else(huxley_core::new_id);
    let saved = sqlx::query(
        "INSERT INTO adv_tiers (id, name, description, position) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, description = EXCLUDED.description, \
            position = EXCLUDED.position",
    )
    .bind(id)
    .bind(&name)
    .bind(&description)
    .bind(input.position)
    .execute(&mut *conn)
    .await;
    if let Err(sqlx::Error::Database(e)) = &saved
        && e.is_unique_violation()
    {
        return Err(AdvisoryError::invalid("name", "another tier has that name"));
    }
    saved?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_tier.saved")
            .target("advisory_tier", id)
            .details(json!({ "name": name })),
    )
    .await?;
    tiers(conn)
        .await?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or(AdvisoryError::NotFound)
}

/// Removes a tier; clients on it are left without one.
pub async fn delete_tier(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<()> {
    let name: Option<String> =
        sqlx::query_scalar("DELETE FROM adv_tiers WHERE id = $1 RETURNING name")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let name = name.ok_or(AdvisoryError::NotFound)?;
    sqlx::query(
        "UPDATE adv_standards SET tier_ids = array_remove(tier_ids, $1) WHERE $1 = ANY (tier_ids)",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_tier.deleted")
            .target("advisory_tier", id)
            .details(json!({ "name": name })),
    )
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = StakeholderRole)]
pub enum StakeholderRole {
    DecisionMaker,
    Finance,
    Technical,
    Champion,
    Other,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Stakeholder {
    pub id: Uuid,
    pub contact_id: Uuid,
    pub name: String,
    pub email: Option<String>,
    pub title: Option<String>,
    pub role: StakeholderRole,
    pub notes: Option<String>,
}

/// A client's profile. Every client has one; unsaved, it's empty.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdvisoryProfile)]
pub struct Profile {
    pub org_id: Uuid,
    pub org_name: String,
    pub tier_id: Option<Uuid>,
    pub tier_name: Option<String>,
    pub goals: Option<String>,
    pub priorities: Option<String>,
    /// The client's vCIOs, vCISOs and account managers: from its account
    /// team, first added first (the first is the primary one).
    pub vcios: Vec<Advisor>,
    pub vcisos: Vec<Advisor>,
    pub account_managers: Vec<Advisor>,
    pub notes: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
    pub stakeholders: Vec<Stakeholder>,
}

#[derive(sqlx::FromRow)]
struct ProfileRow {
    org_id: Uuid,
    org_name: String,
    tier_id: Option<Uuid>,
    tier_name: Option<String>,
    goals: Option<String>,
    priorities: Option<String>,
    notes: Option<String>,
    updated_at: Option<OffsetDateTime>,
}

/// Someone advising a client, from its account team.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdvisoryAdvisor)]
pub struct Advisor {
    pub user_id: Uuid,
    pub name: String,
    pub email: String,
}

async fn advisors(conn: &mut PgConnection, org: Uuid, role: &str) -> AdvisoryResult<Vec<Advisor>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(holders_sql(
        "m.user_id, u.display_name AS name, u.email",
        "$1",
        role,
    )))
    .bind(org)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, org: Uuid) -> AdvisoryResult<Profile> {
    let row: ProfileRow = sqlx::query_as(
        "SELECT o.id AS org_id, o.name AS org_name, p.tier_id, t.name AS tier_name, p.goals, p.priorities, \
            p.notes, p.updated_at \
         FROM organizations o LEFT JOIN adv_profiles p ON p.org_id = o.id \
           LEFT JOIN adv_tiers t ON t.id = p.tier_id \
         WHERE o.id = $1 AND o.kind = 'client'",
    )
    .bind(org)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(AdvisoryError::NotFound)?;
    let stakeholders = sqlx::query_as(
        "SELECT s.id, s.contact_id, btrim(c.first_name || ' ' || c.last_name) AS name, c.email, \
            cc.job_title AS title, s.role, s.notes \
         FROM adv_stakeholders s JOIN crm_contacts c ON c.id = s.contact_id \
           LEFT JOIN crm_contact_companies cc ON cc.contact_id = c.id AND cc.org_id = s.org_id \
         WHERE s.org_id = $1 ORDER BY s.role, lower(c.first_name)",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Profile {
        org_id: row.org_id,
        org_name: row.org_name,
        tier_id: row.tier_id,
        tier_name: row.tier_name,
        goals: row.goals,
        priorities: row.priorities,
        vcios: advisors(&mut *conn, org, "vcio").await?,
        vcisos: advisors(&mut *conn, org, "vciso").await?,
        account_managers: advisors(&mut *conn, org, "account manager").await?,
        notes: row.notes,
        updated_at: row.updated_at,
        stakeholders,
    })
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AdvisoryProfileInput)]
pub struct ProfileInput {
    #[serde(default)]
    pub tier_id: Option<Uuid>,
    #[serde(default)]
    pub goals: Option<String>,
    #[serde(default)]
    pub priorities: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

pub async fn save(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    input: &ProfileInput,
) -> AdvisoryResult<Profile> {
    get(&mut *conn, org).await?;
    let goals = text("goals", input.goals.as_deref(), 10_000)?;
    let priorities = text("priorities", input.priorities.as_deref(), 10_000)?;
    let notes = text("notes", input.notes.as_deref(), 10_000)?;
    if let Some(t) = input.tier_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM adv_tiers WHERE id = $1)")
            .bind(t)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(AdvisoryError::invalid("tierId", "no such tier"));
        }
    }
    sqlx::query(
        "INSERT INTO adv_profiles (org_id, tier_id, goals, priorities, notes) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (org_id) DO UPDATE SET tier_id = EXCLUDED.tier_id, goals = EXCLUDED.goals, \
            priorities = EXCLUDED.priorities, notes = EXCLUDED.notes, updated_at = now()",
    )
    .bind(org)
    .bind(input.tier_id)
    .bind(&goals)
    .bind(&priorities)
    .bind(&notes)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_profile.saved")
            .org(org)
            .target("organization", org)
            .details(json!({ "tierId": input.tier_id })),
    )
    .await?;
    get(conn, org).await
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StakeholderInput {
    pub contact_id: Uuid,
    pub role: StakeholderRole,
    #[serde(default)]
    pub notes: Option<String>,
}

pub async fn add_stakeholder(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    input: &StakeholderInput,
) -> AdvisoryResult<Profile> {
    get(&mut *conn, org).await?;
    let notes = text("notes", input.notes.as_deref(), 2_000)?;
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM crm_contact_companies WHERE contact_id = $1 AND org_id = $2)",
    )
    .bind(input.contact_id)
    .bind(org)
    .fetch_one(&mut *conn)
    .await?;
    if !ok {
        return Err(AdvisoryError::invalid(
            "contactId",
            "a contact at this client",
        ));
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO adv_stakeholders (id, org_id, contact_id, role, notes) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (org_id, contact_id, role) DO UPDATE SET notes = EXCLUDED.notes",
    )
    .bind(id)
    .bind(org)
    .bind(input.contact_id)
    .bind(input.role)
    .bind(&notes)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_stakeholder.added")
            .org(org)
            .target("crm_contact", input.contact_id)
            .details(json!({ "role": input.role })),
    )
    .await?;
    get(conn, org).await
}

pub async fn stakeholder_org(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM adv_stakeholders WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn remove_stakeholder(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<()> {
    let row: Option<(Uuid, Uuid)> =
        sqlx::query_as("DELETE FROM adv_stakeholders WHERE id = $1 RETURNING org_id, contact_id")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, contact) = row.ok_or(AdvisoryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_stakeholder.removed")
            .org(org)
            .target("crm_contact", contact),
    )
    .await?;
    Ok(())
}

/// A client in the advisory list.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AdvisedClient {
    pub org_id: Uuid,
    pub name: String,
    pub tier_name: Option<String>,
    /// Its vCIOs and vCISOs from the account team, first added first.
    pub vcio_names: Vec<String>,
    pub vciso_names: Vec<String>,
    /// The latest alignment score, 0 to 100.
    pub alignment: Option<f64>,
    pub misaligned: i64,
    /// Standards due for review (or never reviewed) that apply to it.
    pub due: i64,
    pub open_reviews: i64,
}

/// Client companies the scope sees, with their profile and alignment.
/// `mine` keeps those `user` advises (as vCIO, vCISO or account manager on
/// its account team).
pub async fn clients(
    conn: &mut PgConnection,
    mine: Option<Uuid>,
    q: Option<&str>,
) -> AdvisoryResult<Vec<AdvisedClient>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT o.id AS org_id, o.name, t.name AS tier_name, ARRAY({vcio}) AS vcio_names, \
            ARRAY({vciso}) AS vciso_names, \
            (SELECT s.score::float8 FROM adv_alignment_scores s WHERE s.org_id = o.id ORDER BY s.day DESC LIMIT 1) AS alignment, \
            (SELECT count(*) FROM adv_alignments a JOIN adv_standards st ON st.id = a.standard_id \
               WHERE a.org_id = o.id AND st.active AND a.status = 'misaligned') AS misaligned, \
            (SELECT count(*) FROM adv_standards st LEFT JOIN adv_alignments a ON a.standard_id = st.id AND a.org_id = o.id \
               WHERE st.active AND (cardinality(st.tier_ids) = 0 OR p.tier_id = ANY (st.tier_ids)) \
                 AND coalesce(a.status, 'not_reviewed') <> 'not_applicable' \
                 AND (a.next_review_on IS NULL OR a.next_review_on <= current_date)) AS due, \
            (SELECT count(*) FROM adv_alignment_reviews r WHERE r.org_id = o.id AND r.status = 'open') AS open_reviews \
         FROM organizations o LEFT JOIN adv_profiles p ON p.org_id = o.id LEFT JOIN adv_tiers t ON t.id = p.tier_id \
         WHERE o.kind = 'client' AND o.status = 'active' \
           AND ($1::uuid IS NULL OR {mine}) AND ($2::text IS NULL OR o.name ILIKE $2) \
         ORDER BY lower(o.name) LIMIT 2000",
        vcio = holders_sql("u.display_name", "o.id", "vcio"),
        vciso = holders_sql("u.display_name", "o.id", "vciso"),
        mine = advises_sql("o.id", "$1"),
    )))
    .bind(mine)
    .bind(crate::search_pattern(q))
    .fetch_all(conn)
    .await?)
}
