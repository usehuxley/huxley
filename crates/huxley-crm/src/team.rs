//! Account teams (sc-126): provider staff assigned to a client with a
//! role, such as Account Manager or Primary Technician. The roles are one
//! list for the instance (seeded, kept under Settings); a person may hold
//! several roles at a client, and a role may have several people.
//!
//! This says who looks after a client; it grants nothing. What people can
//! see and do still comes from their role assignments.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{CrmError, CrmResult, text};

/// A role on an account team.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AccountTeamRole)]
pub struct TeamRole {
    pub id: Uuid,
    pub name: String,
    pub archived: bool,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AccountTeamRoleInput)]
pub struct TeamRoleInput {
    pub name: String,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

/// Someone on a client's account team, in one role.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AccountTeamMember {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub user_name: String,
    pub user_email: String,
    pub role_id: Uuid,
    pub role_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const ROLES: &str =
    "SELECT id, name, archived_at IS NOT NULL AS archived, version FROM crm_team_roles";

/// The roles in order; archived ones only when asked.
pub async fn roles(conn: &mut PgConnection, archived: bool) -> CrmResult<Vec<TeamRole>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ROLES} WHERE $1 OR archived_at IS NULL \
         ORDER BY archived_at IS NOT NULL, position, lower(name)"
    )))
    .bind(archived)
    .fetch_all(conn)
    .await?)
}

async fn role(conn: &mut PgConnection, id: Uuid) -> CrmResult<TeamRole> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{ROLES} WHERE id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(CrmError::NotFound)
}

fn name_taken(e: sqlx::Error) -> CrmError {
    match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("crm_team_roles_name") => {
            CrmError::invalid("name", "another role has this name")
        }
        _ => CrmError::Sqlx(e),
    }
}

fn role_name(input: &TeamRoleInput) -> CrmResult<String> {
    text("name", Some(&input.name), 60)?
        .ok_or_else(|| CrmError::invalid("name", "a role needs a name"))
}

pub async fn create_role(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &TeamRoleInput,
) -> CrmResult<TeamRole> {
    let name = role_name(input)?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO crm_team_roles (id, name, position) \
         VALUES ($1, $2, (SELECT coalesce(max(position), 0) + 1 FROM crm_team_roles))",
    )
    .bind(id)
    .bind(&name)
    .execute(&mut *conn)
    .await
    .map_err(name_taken)?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("account_team_role.created")
            .target("account_team_role", id)
            .details(json!({ "name": name })),
    )
    .await?;
    role(conn, id).await
}

/// Renames a role, if `input.version` is still current.
pub async fn update_role(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &TeamRoleInput,
) -> CrmResult<TeamRole> {
    let name = role_name(input)?;
    let rows = sqlx::query(
        "UPDATE crm_team_roles SET name = $3, version = version + 1 \
          WHERE id = $1 AND version = $2 AND archived_at IS NULL",
    )
    .bind(id)
    .bind(input.version.unwrap_or(-1))
    .bind(&name)
    .execute(&mut *conn)
    .await
    .map_err(name_taken)?
    .rows_affected();
    if rows == 0 {
        role(conn, id).await?;
        return Err(CrmError::VersionConflict);
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("account_team_role.updated")
            .target("account_team_role", id)
            .details(json!({ "name": name })),
    )
    .await?;
    role(conn, id).await
}

/// Archives a role: it's no longer offered, and the people who held it at
/// clients keep it until they're taken off.
pub async fn archive_role(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> CrmResult<()> {
    let found = role(conn, id).await?;
    sqlx::query(
        "UPDATE crm_team_roles SET archived_at = coalesce(archived_at, now()) WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("account_team_role.archived")
            .target("account_team_role", id)
            .details(json!({ "name": found.name })),
    )
    .await?;
    Ok(())
}

const MEMBERS: &str = "SELECT m.id, m.org_id, m.user_id, u.display_name AS user_name, \
    u.email AS user_email, m.role_id, r.name AS role_name, m.created_at \
    FROM crm_account_team m JOIN users u ON u.id = m.user_id \
    JOIN crm_team_roles r ON r.id = m.role_id";

/// A client's account team, by role (in the roles' order), then name.
pub async fn members(conn: &mut PgConnection, org_id: Uuid) -> CrmResult<Vec<AccountTeamMember>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{MEMBERS} WHERE m.org_id = $1 ORDER BY r.position, lower(r.name), lower(u.display_name)"
    )))
    .bind(org_id)
    .fetch_all(conn)
    .await?)
}

async fn member(conn: &mut PgConnection, id: Uuid) -> CrmResult<AccountTeamMember> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{MEMBERS} WHERE m.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(CrmError::NotFound)
}

/// The organization an account team entry belongs to, if it's visible.
pub async fn member_org(conn: &mut PgConnection, id: Uuid) -> CrmResult<Uuid> {
    sqlx::query_scalar("SELECT org_id FROM crm_account_team WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(CrmError::NotFound)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountTeamInput {
    /// A person (not a service account), active.
    pub user_id: Uuid,
    /// A role from the list, not archived.
    pub role_id: Uuid,
}

/// Puts someone on a client's account team in a role. Holding the role
/// already is fine: the existing entry comes back.
pub async fn add(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &AccountTeamInput,
) -> CrmResult<AccountTeamMember> {
    let role = role(conn, input.role_id)
        .await
        .map_err(|_| CrmError::invalid("roleId", "no such role"))?;
    if role.archived {
        return Err(CrmError::invalid("roleId", "this role is archived"));
    }
    let person: Option<bool> =
        sqlx::query_scalar("SELECT kind = 'human' AND status = 'active' FROM users WHERE id = $1")
            .bind(input.user_id)
            .fetch_optional(&mut *conn)
            .await?;
    if person != Some(true) {
        return Err(CrmError::invalid("userId", "an active person"));
    }
    let id = huxley_core::new_id();
    let made: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO crm_account_team (id, org_id, user_id, role_id, created_by) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT ON CONSTRAINT crm_account_team_one DO NOTHING \
         RETURNING id",
    )
    .bind(id)
    .bind(org_id)
    .bind(input.user_id)
    .bind(input.role_id)
    .bind(ctx.actor.id())
    .fetch_optional(&mut *conn)
    .await?;
    let Some(id) = made else {
        let existing: Uuid = sqlx::query_scalar(
            "SELECT id FROM crm_account_team WHERE org_id = $1 AND user_id = $2 AND role_id = $3",
        )
        .bind(org_id)
        .bind(input.user_id)
        .bind(input.role_id)
        .fetch_one(&mut *conn)
        .await?;
        return member(conn, existing).await;
    };
    let added = member(conn, id).await?;
    let details = json!({
        "userId": added.user_id, "userName": added.user_name,
        "roleId": added.role_id, "role": added.role_name,
    });
    audit::record(
        conn,
        ctx,
        AuditRecord::new("account_team.added")
            .org(org_id)
            .target("organization", org_id)
            .details(details.clone()),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "account_team.added",
            org_id: Some(org_id),
            subject_type: "organization",
            subject_id: org_id,
            payload: details,
        },
    )
    .await?;
    Ok(added)
}

/// Takes someone off a client's account team in one role.
pub async fn remove(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> CrmResult<()> {
    let gone = member(conn, id).await?;
    sqlx::query("DELETE FROM crm_account_team WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let details = json!({
        "userId": gone.user_id, "userName": gone.user_name,
        "roleId": gone.role_id, "role": gone.role_name,
    });
    audit::record(
        conn,
        ctx,
        AuditRecord::new("account_team.removed")
            .org(gone.org_id)
            .target("organization", gone.org_id)
            .details(details.clone()),
    )
    .await?;
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "account_team.removed",
            org_id: Some(gone.org_id),
            subject_type: "organization",
            subject_id: gone.org_id,
            payload: details,
        },
    )
    .await?;
    Ok(())
}
