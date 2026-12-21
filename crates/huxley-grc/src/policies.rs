//! Policies and attestations (ADR-105).
//!
//! - **A policy** belongs to an organization (a client's, or the MSP's own),
//!   optionally to a compliance program, with linked controls, an owner and
//!   a review interval. Built-in templates start the common ones.
//! - **Versions** are drafted, approved, then published; publishing makes a
//!   version the one people read and supersedes the last.
//! - **Attestations**: client contacts (in the portal) and staff are asked
//!   to read the published version, and record that they have.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::programs::date;
use crate::{GrcError, GrcResult, required, text};

/// A built-in policy to start from.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = CompliancePolicyTemplate)]
pub struct PolicyTemplate {
    pub key: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    #[serde(skip)]
    body: &'static str,
}

const TEMPLATES: &[PolicyTemplate] = &[
    PolicyTemplate {
        key: "acceptable-use",
        title: "Acceptable use policy",
        category: "People",
        body: include_str!("../policies/acceptable-use.md"),
    },
    PolicyTemplate {
        key: "access-control",
        title: "Access control policy",
        category: "Identity",
        body: include_str!("../policies/access-control.md"),
    },
    PolicyTemplate {
        key: "incident-response",
        title: "Incident response policy",
        category: "Operations",
        body: include_str!("../policies/incident-response.md"),
    },
    PolicyTemplate {
        key: "backup",
        title: "Backup policy",
        category: "Operations",
        body: include_str!("../policies/backup.md"),
    },
    PolicyTemplate {
        key: "business-continuity",
        title: "Business continuity policy",
        category: "Resilience",
        body: include_str!("../policies/business-continuity.md"),
    },
];

pub fn templates() -> &'static [PolicyTemplate] {
    TEMPLATES
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = PolicyStatus)]
pub enum Status {
    Draft,
    Published,
    Retired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = PolicyVersionStatus)]
pub enum VersionStatus {
    Draft,
    Approved,
    Published,
    Superseded,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PolicyControl)]
pub struct ControlRef {
    pub id: Uuid,
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = CompliancePolicy)]
pub struct Policy {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub program_id: Option<Uuid>,
    pub program_name: Option<String>,
    pub title: String,
    pub category: Option<String>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    pub status: Status,
    pub published_version: Option<i32>,
    pub latest_version: i32,
    pub latest_status: VersionStatus,
    pub review_interval_days: i32,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub next_review_on: Option<Date>,
    pub review_due: bool,
    /// For the published version: how many were asked, and have read it.
    pub attestations_requested: i64,
    pub attestations_done: i64,
    #[sqlx(json)]
    pub controls: Vec<ControlRef>,
}

const SELECT: &str = "SELECT p.id, p.org_id, o.name AS org_name, p.program_id, g.name AS program_name, p.title, \
        p.category, p.owner_id, u.display_name AS owner_name, p.status, p.published_version, \
        (SELECT max(v.version) FROM grc_policy_versions v WHERE v.policy_id = p.id) AS latest_version, \
        (SELECT v.status FROM grc_policy_versions v WHERE v.policy_id = p.id ORDER BY v.version DESC LIMIT 1) AS latest_status, \
        p.review_interval_days, p.next_review_on, \
        coalesce(p.status = 'published' AND p.next_review_on <= current_date, false) AS review_due, \
        (SELECT count(*) FROM grc_policy_attestations a WHERE a.policy_id = p.id AND a.version = p.published_version) \
          AS attestations_requested, \
        (SELECT count(*) FROM grc_policy_attestations a WHERE a.policy_id = p.id AND a.version = p.published_version \
          AND a.attested_at IS NOT NULL) AS attestations_done, \
        coalesce((SELECT jsonb_agg(jsonb_build_object('id', c.id, 'ref', c.ref, 'name', c.name) ORDER BY lower(c.ref)) \
            FROM grc_policy_controls pc JOIN grc_controls c ON c.id = pc.control_id WHERE pc.policy_id = p.id), '[]') AS controls \
     FROM grc_policies p JOIN organizations o ON o.id = p.org_id LEFT JOIN grc_programs g ON g.id = p.program_id \
       LEFT JOIN users u ON u.id = p.owner_id";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct PolicyFilter {
    pub org_id: Option<Uuid>,
    /// Retired policies are left out unless asked for.
    #[serde(default)]
    pub retired: bool,
    /// Searches the title, category and organization's name.
    pub q: Option<String>,
}

pub async fn list(conn: &mut PgConnection, f: &PolicyFilter) -> GrcResult<Vec<Policy>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR p.org_id = $1) AND ($2 OR p.status <> 'retired') \
           AND ($3::text IS NULL OR p.title ILIKE $3 OR p.category ILIKE $3 OR o.name ILIKE $3) \
         ORDER BY lower(o.name), lower(p.title) LIMIT 1000"
    )))
    .bind(f.org_id)
    .bind(f.retired)
    .bind(crate::search_pattern(f.q.as_deref()))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<Policy> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE p.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM grc_policies WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = CompliancePolicyVersion)]
pub struct PolicyVersion {
    pub version: i32,
    pub body: String,
    /// The body as HTML, safe to show.
    #[sqlx(skip)]
    pub html: String,
    pub changes: Option<String>,
    pub status: VersionStatus,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub published_at: Option<OffsetDateTime>,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub async fn versions(conn: &mut PgConnection, id: Uuid) -> GrcResult<Vec<PolicyVersion>> {
    let mut out: Vec<PolicyVersion> = sqlx::query_as(
        "SELECT v.version, v.body, v.changes, v.status, a.display_name AS approved_by_name, v.approved_at, \
            v.published_at, c.display_name AS created_by_name, v.created_at \
         FROM grc_policy_versions v LEFT JOIN users a ON a.id = v.approved_by LEFT JOIN users c ON c.id = v.created_by \
         WHERE v.policy_id = $1 ORDER BY v.version DESC",
    )
    .bind(id)
    .fetch_all(conn)
    .await?;
    for v in &mut out {
        v.html = huxley_knowledge::markdown::render(&v.body);
    }
    Ok(out)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = CompliancePolicyInput)]
pub struct PolicyInput {
    pub org_id: Uuid,
    #[serde(default)]
    pub program_id: Option<Uuid>,
    pub title: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default)]
    pub review_interval_days: Option<i32>,
    #[serde(default)]
    pub control_ids: Vec<Uuid>,
    /// Start from a built-in template (its text, with the organization's
    /// name filled in), or give `body`.
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

async fn check(
    conn: &mut PgConnection,
    input: &PolicyInput,
) -> GrcResult<(String, Option<String>, i32)> {
    let title = required("title", &input.title, 200)?;
    let category = text("category", input.category.as_deref(), 100)?;
    let interval = input.review_interval_days.unwrap_or(365);
    if !(30..=1095).contains(&interval) {
        return Err(GrcError::invalid("reviewIntervalDays", "30 to 1,095 days"));
    }
    if let Some(p) = input.program_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM grc_programs WHERE id = $1 AND org_id = $2)",
        )
        .bind(p)
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "programId",
                "a program of the same organization",
            ));
        }
    }
    Ok((title, category, interval))
}

async fn link_controls(
    conn: &mut PgConnection,
    id: Uuid,
    org: Uuid,
    controls: &[Uuid],
) -> GrcResult<()> {
    let mut c = controls.to_vec();
    c.sort_unstable();
    c.dedup();
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM grc_controls WHERE id = ANY($1)")
        .bind(&c)
        .fetch_one(&mut *conn)
        .await?;
    if known != i64::try_from(c.len()).unwrap_or(i64::MAX) {
        return Err(GrcError::invalid("controlIds", "no such control"));
    }
    sqlx::query("DELETE FROM grc_policy_controls WHERE policy_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("INSERT INTO grc_policy_controls (policy_id, org_id, control_id) SELECT $1, $2, unnest($3::uuid[])")
        .bind(id)
        .bind(org)
        .bind(&c)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &PolicyInput,
) -> GrcResult<Policy> {
    let (title, category, interval) = check(&mut *conn, input).await?;
    let body = match (input.template.as_deref(), input.body.as_deref()) {
        (Some(key), _) => {
            let t = TEMPLATES
                .iter()
                .find(|t| t.key == key)
                .ok_or_else(|| GrcError::invalid("template", "no such template"))?;
            let org_name: String =
                sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
                    .bind(input.org_id)
                    .fetch_one(&mut *conn)
                    .await?;
            t.body.replace("{organization}", &org_name)
        }
        (None, Some(body)) => required("body", body, 200_000)?,
        (None, None) => format!("# {title}\n"),
    };
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_policies (id, org_id, program_id, title, category, owner_id, review_interval_days, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(input.program_id)
    .bind(&title)
    .bind(&category)
    .bind(input.owner_id)
    .bind(interval)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO grc_policy_versions (policy_id, org_id, version, body, created_by) VALUES ($1, $2, 1, $3, $4)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(&body)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    link_controls(&mut *conn, id, input.org_id, &input.control_ids).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.created")
            .org(input.org_id)
            .target("grc_policy", id)
            .details(json!({ "title": title, "template": input.template })),
    )
    .await?;
    get(conn, id).await
}

/// Changes a policy's details (not its text: see [`save_draft`]).
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &PolicyInput,
) -> GrcResult<Policy> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    if org != input.org_id {
        return Err(GrcError::invalid(
            "orgId",
            "a policy stays with its organization",
        ));
    }
    let (title, category, interval) = check(&mut *conn, input).await?;
    sqlx::query(
        "UPDATE grc_policies SET program_id = $2, title = $3, category = $4, owner_id = $5, review_interval_days = $6, \
            next_review_on = CASE WHEN status = 'published' THEN coalesce(next_review_on, current_date + $6) END, \
            updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(input.program_id)
    .bind(&title)
    .bind(&category)
    .bind(input.owner_id)
    .bind(interval)
    .execute(&mut *conn)
    .await?;
    link_controls(&mut *conn, id, org, &input.control_ids).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.updated")
            .org(org)
            .target("grc_policy", id)
            .details(json!({ "title": title })),
    )
    .await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = PolicyDraftInput)]
pub struct DraftInput {
    pub body: String,
    #[serde(default)]
    pub changes: Option<String>,
}

/// Saves the draft text: the latest version if it's still a draft (or
/// approved, which sends it back to draft), else a new version.
pub async fn save_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &DraftInput,
) -> GrcResult<Policy> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    let body = required("body", &input.body, 200_000)?;
    let changes = text("changes", input.changes.as_deref(), 2_000)?;
    let latest: (i32, VersionStatus) = sqlx::query_as(
        "SELECT version, status FROM grc_policy_versions WHERE policy_id = $1 ORDER BY version DESC LIMIT 1 FOR UPDATE",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    let version = if matches!(latest.1, VersionStatus::Draft | VersionStatus::Approved) {
        sqlx::query(
            "UPDATE grc_policy_versions SET body = $3, changes = $4, status = 'draft', approved_by = NULL, \
                approved_at = NULL WHERE policy_id = $1 AND version = $2",
        )
        .bind(id)
        .bind(latest.0)
        .bind(&body)
        .bind(&changes)
        .execute(&mut *conn)
        .await?;
        latest.0
    } else {
        sqlx::query(
            "INSERT INTO grc_policy_versions (policy_id, org_id, version, body, changes, created_by) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(org)
        .bind(latest.0 + 1)
        .bind(&body)
        .bind(&changes)
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await?;
        latest.0 + 1
    };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.drafted")
            .org(org)
            .target("grc_policy", id)
            .details(json!({ "version": version })),
    )
    .await?;
    get(conn, id).await
}

/// Approves the latest draft.
pub async fn approve(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<Policy> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    let version: Option<i32> = sqlx::query_scalar(
        "UPDATE grc_policy_versions SET status = 'approved', approved_by = $2, approved_at = now() \
         WHERE policy_id = $1 AND status = 'draft' AND version = (SELECT max(version) FROM grc_policy_versions WHERE policy_id = $1) \
         RETURNING version",
    )
    .bind(id)
    .bind(ctx.actor.id())
    .fetch_optional(&mut *conn)
    .await?;
    let version =
        version.ok_or_else(|| GrcError::Conflict("there's no draft to approve".into()))?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.approved")
            .org(org)
            .target("grc_policy", id)
            .details(json!({ "version": version })),
    )
    .await?;
    get(conn, id).await
}

/// Publishes the approved version: it becomes the one people read and
/// attest, and the next review is due a review interval from today.
pub async fn publish(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<Policy> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    let version: Option<i32> = sqlx::query_scalar(
        "SELECT version FROM grc_policy_versions WHERE policy_id = $1 AND status = 'approved' \
           AND version = (SELECT max(version) FROM grc_policy_versions WHERE policy_id = $1)",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let version =
        version.ok_or_else(|| GrcError::Conflict("approve the latest version first".into()))?;
    sqlx::query("UPDATE grc_policy_versions SET status = 'superseded' WHERE policy_id = $1 AND status = 'published'")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE grc_policy_versions SET status = 'published', published_at = now() WHERE policy_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE grc_policies SET status = 'published', published_version = $2, \
            next_review_on = current_date + review_interval_days, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(version)
    .execute(&mut *conn)
    .await?;
    let p = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.published")
            .org(org)
            .target("grc_policy", id)
            .details(json!({ "version": version })),
    )
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "policy.published",
            org_id: Some(org),
            subject_type: "grc_policy",
            subject_id: id,
            payload: json!({ "policyId": id, "title": p.title, "version": version, "link": format!("/compliance/policies/{id}") }),
        },
    )
    .await?;
    Ok(p)
}

/// Retires a policy: it leaves the portal and lists.
pub async fn retire(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<Policy> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    sqlx::query("UPDATE grc_policies SET status = 'retired', updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.retired")
            .org(org)
            .target("grc_policy", id),
    )
    .await?;
    get(conn, id).await
}

/// Records a review: the next is due a review interval from today.
pub async fn reviewed(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<Policy> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    sqlx::query(
        "UPDATE grc_policies SET next_review_on = current_date + review_interval_days, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.reviewed")
            .org(org)
            .target("grc_policy", id),
    )
    .await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = PolicyAttestationRequest)]
pub struct AttestationRequest {
    /// Client contacts of the policy's organization.
    #[serde(default)]
    pub contact_ids: Vec<Uuid>,
    /// Every contact of the organization with portal access.
    #[serde(default)]
    pub all_portal_contacts: bool,
    /// Staff users.
    #[serde(default)]
    pub user_ids: Vec<Uuid>,
    /// Staff teams: their active members.
    #[serde(default)]
    pub team_ids: Vec<Uuid>,
}

/// The staff users asked: those named, and the active members of the teams
/// named (each once). Fails on an unknown user or team.
async fn staff_to_ask(conn: &mut PgConnection, input: &AttestationRequest) -> GrcResult<Vec<Uuid>> {
    let mut users = input.user_ids.clone();
    if !input.team_ids.is_empty() {
        let mut teams = input.team_ids.clone();
        teams.sort_unstable();
        teams.dedup();
        let found: i64 = sqlx::query_scalar("SELECT count(*) FROM teams WHERE id = ANY($1)")
            .bind(&teams)
            .fetch_one(&mut *conn)
            .await?;
        if found != i64::try_from(teams.len()).unwrap_or(i64::MAX) {
            return Err(GrcError::invalid("teamIds", "no such team"));
        }
        let members: Vec<Uuid> = sqlx::query_scalar(
            "SELECT m.user_id FROM team_members m JOIN users u ON u.id = m.user_id \
              WHERE m.team_id = ANY($1) AND u.status = 'active'",
        )
        .bind(&teams)
        .fetch_all(&mut *conn)
        .await?;
        users.extend(members);
    }
    users.sort_unstable();
    users.dedup();
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE id = ANY($1)")
        .bind(&users)
        .fetch_one(&mut *conn)
        .await?;
    if known != i64::try_from(users.len()).unwrap_or(i64::MAX) {
        return Err(GrcError::invalid("userIds", "no such user"));
    }
    Ok(users)
}

/// Who a request names, resolved: client contacts of the policy's
/// organization and staff users (each once), with the published version
/// they're asked about.
#[derive(Debug, Clone)]
pub struct Audience {
    pub org_id: Uuid,
    pub title: String,
    pub version: i32,
    pub contacts: Vec<Uuid>,
    pub users: Vec<Uuid>,
}

/// Resolves a request to the people it names, for the published version.
/// Fails when the policy isn't published, or on someone who isn't there.
pub async fn audience(
    conn: &mut PgConnection,
    id: Uuid,
    input: &AttestationRequest,
) -> GrcResult<Audience> {
    let p = get(&mut *conn, id).await?;
    let version = p
        .published_version
        .filter(|_| p.status == Status::Published)
        .ok_or_else(|| GrcError::Conflict("publish the policy first".into()))?;
    let mut contacts = input.contact_ids.clone();
    if input.all_portal_contacts {
        let all: Vec<Uuid> = sqlx::query_scalar(
            "SELECT c.id FROM crm_contacts c WHERE c.org_id = $1 AND EXISTS ( \
                SELECT 1 FROM portal_accounts a WHERE a.contact_id = c.id AND a.status <> 'disabled')",
        )
        .bind(p.org_id)
        .fetch_all(&mut *conn)
        .await?;
        contacts.extend(all);
    }
    contacts.sort_unstable();
    contacts.dedup();
    let valid: i64 =
        sqlx::query_scalar("SELECT count(*) FROM crm_contacts WHERE id = ANY($1) AND org_id = $2")
            .bind(&contacts)
            .bind(p.org_id)
            .fetch_one(&mut *conn)
            .await?;
    if valid != i64::try_from(contacts.len()).unwrap_or(i64::MAX) {
        return Err(GrcError::invalid(
            "contactIds",
            "contacts of the policy's organization",
        ));
    }
    let users = staff_to_ask(&mut *conn, input).await?;
    Ok(Audience {
        org_id: p.org_id,
        title: p.title,
        version,
        contacts,
        users,
    })
}

/// Asks people to read the published version (those already asked are
/// left as they are). Returns how many were newly asked.
pub async fn request_attestations(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &AttestationRequest,
) -> GrcResult<u64> {
    let Audience {
        org_id,
        title,
        version,
        contacts,
        users,
    } = audience(&mut *conn, id, input).await?;
    let a = sqlx::query(
        "INSERT INTO grc_policy_attestations (id, policy_id, org_id, version, contact_id, requested_by) \
         SELECT gen_random_uuid(), $1, $2, $3, unnest($4::uuid[]), $5 ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(org_id)
    .bind(version)
    .bind(&contacts)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    let b = sqlx::query(
        "INSERT INTO grc_policy_attestations (id, policy_id, org_id, version, user_id, requested_by) \
         SELECT gen_random_uuid(), $1, $2, $3, unnest($4::uuid[]), $5 ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(org_id)
    .bind(version)
    .bind(&users)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.attestations_requested")
            .org(org_id)
            .target("grc_policy", id)
            .details(json!({ "version": version, "contacts": contacts.len(), "users": users.len(), "new": a + b })),
    )
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "policy.attestation_requested",
            org_id: Some(org_id),
            subject_type: "grc_policy",
            subject_id: id,
            payload: json!({
                "policyId": id, "title": title, "version": version, "contactIds": contacts,
                "recipients": users.iter().map(|u| format!("user:{u}")).collect::<Vec<_>>(),
                "portalLink": "/compliance", "link": "/compliance/my-policies",
            }),
        },
    )
    .await?;
    Ok(a + b)
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = PolicyAttestation)]
pub struct Attestation {
    pub id: Uuid,
    pub policy_id: Uuid,
    pub version: i32,
    pub contact_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    /// The contact's or user's name.
    pub who: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub attested_at: Option<OffsetDateTime>,
    pub signer_name: Option<String>,
    /// How it was given: `read` (Mark as Read) or `signature` (signing the
    /// policy as a document).
    pub attested_via: Option<String>,
    /// For one given by signing: the envelope with the signed copy.
    pub envelope_id: Option<Uuid>,
}

const ATTESTATION: &str = "SELECT a.id, a.policy_id, a.version, a.contact_id, a.user_id, \
        coalesce(nullif(btrim(coalesce(c.first_name, '') || ' ' || coalesce(c.last_name, '')), ''), u.display_name) AS who, \
        a.requested_at, a.attested_at, a.signer_name, a.attested_via, a.envelope_id \
     FROM grc_policy_attestations a LEFT JOIN crm_contacts c ON c.id = a.contact_id LEFT JOIN users u ON u.id = a.user_id";

/// Everyone asked to read the published version (or `version`).
pub async fn attestations(
    conn: &mut PgConnection,
    id: Uuid,
    version: Option<i32>,
) -> GrcResult<Vec<Attestation>> {
    let p = get(&mut *conn, id).await?;
    let Some(v) = version.or(p.published_version) else {
        return Ok(Vec::new());
    };
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ATTESTATION} WHERE a.policy_id = $1 AND a.version = $2 ORDER BY a.attested_at NULLS FIRST, lower(coalesce(c.last_name, u.display_name))"
    )))
    .bind(id)
    .bind(v)
    .fetch_all(conn)
    .await?)
}

/// Who's reading: a contact in the portal, or a staff user.
#[derive(Debug, Clone, Copy)]
pub enum Reader {
    Contact {
        org_id: Uuid,
        contact_id: Uuid,
        account_id: Uuid,
    },
    User(Uuid),
}

/// A policy someone is asked to read, with its text.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PolicyToRead)]
pub struct PolicyToRead {
    pub attestation_id: Uuid,
    pub policy_id: Uuid,
    pub title: String,
    pub org_name: String,
    pub version: i32,
    /// The text as HTML, safe to show.
    pub html: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub attested_at: Option<OffsetDateTime>,
}

#[derive(sqlx::FromRow)]
struct ToReadRow {
    attestation_id: Uuid,
    policy_id: Uuid,
    title: String,
    org_name: String,
    version: i32,
    body: String,
    attested_at: Option<OffsetDateTime>,
}

/// Published policies the reader is asked to read (and has), current
/// versions only.
pub async fn to_read(conn: &mut PgConnection, who: Reader) -> GrcResult<Vec<PolicyToRead>> {
    let (filter, id) = match who {
        Reader::Contact { contact_id, .. } => ("a.contact_id = $1", contact_id),
        Reader::User(u) => ("a.user_id = $1", u),
    };
    let rows: Vec<ToReadRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT a.id AS attestation_id, p.id AS policy_id, p.title, o.name AS org_name, a.version, v.body, a.attested_at \
         FROM grc_policy_attestations a JOIN grc_policies p ON p.id = a.policy_id AND p.published_version = a.version \
           AND p.status = 'published' \
           JOIN grc_policy_versions v ON v.policy_id = a.policy_id AND v.version = a.version \
           JOIN organizations o ON o.id = p.org_id \
         WHERE {filter} ORDER BY a.attested_at NULLS FIRST, lower(p.title)"
    )))
    .bind(id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| PolicyToRead {
            attestation_id: r.attestation_id,
            policy_id: r.policy_id,
            title: r.title,
            org_name: r.org_name,
            version: r.version,
            html: huxley_knowledge::markdown::render(&r.body),
            attested_at: r.attested_at,
        })
        .collect())
}

/// An attestation as attesting locks it: policy, org, version, contact,
/// user, when attested.
type Asked = (
    Uuid,
    Uuid,
    i32,
    Option<Uuid>,
    Option<Uuid>,
    Option<OffsetDateTime>,
);

/// Records that the reader has read the policy.
pub async fn attest(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    who: Reader,
    attestation: Uuid,
    name: &str,
) -> GrcResult<()> {
    let name = required("name", name, 200)?;
    let row: Option<Asked> = sqlx::query_as(
        "SELECT a.policy_id, a.org_id, a.version, a.contact_id, a.user_id, a.attested_at FROM grc_policy_attestations a \
           JOIN grc_policies p ON p.id = a.policy_id AND p.published_version = a.version AND p.status = 'published' \
         WHERE a.id = $1 FOR UPDATE OF a",
    )
    .bind(attestation)
    .fetch_optional(&mut *conn)
    .await?;
    let (policy, org, version, contact, user, attested) = row.ok_or(GrcError::NotFound)?;
    let (account, mine) = match who {
        Reader::Contact {
            org_id,
            contact_id,
            account_id,
        } => (
            Some(account_id),
            org_id == org && contact == Some(contact_id),
        ),
        Reader::User(u) => (None, user == Some(u)),
    };
    if !mine {
        return Err(GrcError::NotFound);
    }
    if attested.is_some() {
        return Err(GrcError::Conflict("already read and recorded".into()));
    }
    sqlx::query(
        "UPDATE grc_policy_attestations SET attested_at = now(), signer_name = $2, account_id = $3, ip = $4, \
           attested_via = 'read' WHERE id = $1",
    )
    .bind(attestation)
    .bind(&name)
    .bind(account)
    .bind(ctx.ip.map(|ip| ip.to_string()))
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_policy.attested")
            .org(org)
            .target("grc_policy", policy)
            .details(json!({ "attestationId": attestation, "version": version, "signer": name, "contactId": contact, "userId": user })),
    )
    .await?;
    outbox::emit(
        &mut *conn,
        DomainEvent {
            event_type: "policy.attested",
            org_id: Some(org),
            subject_type: "grc_policy",
            subject_id: policy,
            payload: json!({ "policyId": policy, "version": version, "signer": name, "contactId": contact, "userId": user }),
        },
    )
    .await?;
    Ok(())
}

/// Someone who signed a policy as a document: a client contact or a staff
/// user (one of the two), the name they signed with, and their IP.
#[derive(Debug, Clone)]
pub struct SignedBy {
    pub contact_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub name: String,
    pub ip: Option<String>,
}

/// Records the attestations of everyone who signed version `version` of a
/// policy in envelope `envelope` (ADR-136): asked or not, each is marked
/// read by signature, linked to the envelope. Those who had already read
/// it are left as they were. Returns how many were recorded.
pub async fn attest_signed(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    policy: Uuid,
    version: i32,
    envelope: Uuid,
    signers: &[SignedBy],
) -> GrcResult<u64> {
    let Some(org) = org_of(&mut *conn, policy).await? else {
        return Ok(0);
    };
    let mut recorded = 0;
    for s in signers {
        let (column, who) = match (s.contact_id, s.user_id) {
            (Some(c), None) => ("contact_id", c),
            (None, Some(u)) => ("user_id", u),
            _ => continue,
        };
        let name: String = s.name.trim().chars().take(200).collect();
        let row: Option<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "INSERT INTO grc_policy_attestations AS a \
                (id, policy_id, org_id, version, {column}, requested_by, attested_at, signer_name, ip, attested_via, envelope_id) \
             VALUES (gen_random_uuid(), $1, $2, $3, $4, $5, now(), $6, $7, 'signature', $8) \
             ON CONFLICT (policy_id, version, {column}) WHERE {column} IS NOT NULL DO UPDATE \
               SET attested_at = now(), signer_name = EXCLUDED.signer_name, ip = EXCLUDED.ip, \
                   attested_via = 'signature', envelope_id = EXCLUDED.envelope_id \
               WHERE a.attested_at IS NULL \
             RETURNING a.id"
        )))
        .bind(policy)
        .bind(org)
        .bind(version)
        .bind(who)
        .bind(ctx.actor.id())
        .bind(&name)
        .bind(&s.ip)
        .bind(envelope)
        .fetch_optional(&mut *conn)
        .await?;
        let Some(attestation) = row else {
            continue;
        };
        recorded += 1;
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("grc_policy.attested")
                .org(org)
                .target("grc_policy", policy)
                .details(json!({ "attestationId": attestation, "version": version, "signer": name,
                    "contactId": s.contact_id, "userId": s.user_id, "via": "signature", "envelopeId": envelope })),
        )
        .await?;
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "policy.attested",
                org_id: Some(org),
                subject_type: "grc_policy",
                subject_id: policy,
                payload: json!({ "policyId": policy, "version": version, "signer": name,
                    "contactId": s.contact_id, "userId": s.user_id, "via": "signature", "envelopeId": envelope }),
            },
        )
        .await?;
    }
    Ok(recorded)
}

/// A policy reminder: its review is due, or people haven't read it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PolicyReminder)]
pub struct PolicyReminder {
    pub policy_id: Uuid,
    pub title: String,
    pub org_name: String,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub review_on: Date,
    /// How many asked haven't read the published version.
    pub unread: i64,
    pub recipient: Option<String>,
}

/// Policies whose review is due within `days`, each announced once
/// (`policy.review_due`), with how many haven't read them.
pub async fn reminders(conn: &mut PgConnection, days: i32) -> GrcResult<Vec<PolicyReminder>> {
    let due: Vec<(Uuid, Date)> = sqlx::query_as(
        "UPDATE grc_policies SET review_notified_for = next_review_on \
         WHERE status = 'published' AND next_review_on <= current_date + $1 \
           AND review_notified_for IS DISTINCT FROM next_review_on RETURNING id, next_review_on",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(due.len());
    for (id, on) in due {
        let p = get(&mut *conn, id).await?;
        outbox::emit(
            &mut *conn,
            DomainEvent {
                event_type: "policy.review_due",
                org_id: Some(p.org_id),
                subject_type: "grc_policy",
                subject_id: id,
                payload: json!({ "policyId": id, "title": p.title, "dueOn": on.to_string(), "ownerId": p.owner_id,
                    "link": format!("/compliance/policies/{id}") }),
            },
        )
        .await?;
        out.push(PolicyReminder {
            policy_id: id,
            title: p.title,
            org_name: p.org_name,
            review_on: on,
            unread: p.attestations_requested - p.attestations_done,
            recipient: p.owner_id.map(|o| format!("user:{o}")),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_name_the_organization_and_have_headings() {
        for t in templates() {
            assert!(t.body.starts_with("# "), "{}", t.key);
            assert!(t.body.contains("{organization}"), "{}", t.key);
            assert!(t.body.len() > 500, "{}", t.key);
        }
    }
}
