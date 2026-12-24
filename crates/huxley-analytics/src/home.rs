//! Home dashboards (sc-263): the staff home page keeps its greeting and
//! shows a dashboard below it, chosen for each person.
//!
//! An assignment is set at an organization (for it and those below) and
//! names a shared dashboard for a person, a team, a role, or everyone there
//! (the organization's default). A person's home page shows the first that
//! applies ([`candidates`]):
//!
//! 1. their own (a person assignment),
//! 2. one of their teams',
//! 3. one of their roles' (held directly or through a team),
//! 4. the organization default,
//!
//! each found from their organization up, else the built-in Home dashboard
//! ([`crate::dashboards::HOME`]). Within one kind the assignment set nearest
//! their organization wins (an organization's own choice over one above
//! it, like page layouts), then the lower priority, then the older one.
//!
//! "Their organization" is the deepest organization at or above every one
//! where they hold a role (the root for those with none).
//!
//! Assignments are this installation's settings, not library items: packs
//! and Git sync don't carry them.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dashboards;
use crate::{AnalyticsError, AnalyticsResult};

/// Who an assignment is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = HomeTarget)]
pub enum Target {
    /// Everyone at the organization and below (its default).
    Org,
    Role,
    Team,
    /// One person.
    User,
}

impl Target {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Org => "org",
            Self::Role => "role",
            Self::Team => "team",
            Self::User => "user",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "org" => Some(Self::Org),
            "role" => Some(Self::Role),
            "team" => Some(Self::Team),
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

/// A target read from its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(transparent)]
#[schema(value_type = Target)]
pub struct TargetText(pub Target);

impl TryFrom<String> for TargetText {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Target::parse(&value)
            .map(Self)
            .ok_or_else(|| format!("no such target {value:?}"))
    }
}

/// A Home dashboard assignment.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = HomeDashboard)]
pub struct Assignment {
    pub id: Uuid,
    /// Where it's set: for this organization and those below.
    pub org_id: Uuid,
    pub org_name: String,
    #[sqlx(try_from = "String")]
    pub target: TargetText,
    /// The role, team or person (none for an organization default).
    pub target_id: Option<Uuid>,
    pub target_name: Option<String>,
    pub dashboard_id: Uuid,
    pub dashboard_name: String,
    /// Among one person's teams (or roles), lower comes first.
    pub priority: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// An assignment to set: for `target` at `org_id`, replacing the one there
/// for the same target.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = HomeDashboardInput)]
pub struct AssignmentInput {
    pub org_id: Uuid,
    pub target: Target,
    /// The role, team or person (leave out for the organization default).
    #[serde(default)]
    pub target_id: Option<Uuid>,
    /// A shared dashboard of the organization or one above it (or a
    /// built-in one).
    pub dashboard_id: Uuid,
    /// 0 to 1000 (default 0): among one person's teams (or roles), lower
    /// comes first.
    #[serde(default)]
    pub priority: i32,
}

fn bad(at: impl Into<String>, message: impl Into<String>) -> AnalyticsError {
    AnalyticsError::Invalid(at.into(), message.into())
}

fn audit_err(e: impl std::fmt::Display) -> AnalyticsError {
    AnalyticsError::Db(sqlx::Error::Protocol(e.to_string()))
}

const SELECT: &str = "SELECT h.id, h.org_id, o.name AS org_name, h.target, \
       coalesce(h.role_id, h.team_id, h.user_id) AS target_id, \
       coalesce(r.name, t.name, u.display_name) AS target_name, \
       h.dashboard_id, d.name AS dashboard_name, h.priority, h.created_at \
  FROM home_dashboards h \
  JOIN organizations o ON o.id = h.org_id \
  JOIN dashboards d ON d.id = h.dashboard_id \
  LEFT JOIN roles r ON r.id = h.role_id \
  LEFT JOIN teams t ON t.id = h.team_id \
  LEFT JOIN users u ON u.id = h.user_id";

/// The organization a person's home page is for: the deepest one at or
/// above every organization where they hold a role (directly or through a
/// team); the root when they hold none.
pub async fn home_org(conn: &mut PgConnection, user: Uuid) -> AnalyticsResult<Option<Uuid>> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "WITH held AS ( \
           SELECT o.path FROM role_assignments ra JOIN organizations o ON o.id = ra.org_id \
            WHERE ra.user_id = $1 \
               OR ra.team_id IN (SELECT team_id FROM team_members WHERE user_id = $1)) \
         SELECT o.id FROM organizations o \
          WHERE EXISTS (SELECT 1 FROM held) \
            AND NOT EXISTS (SELECT 1 FROM held h WHERE NOT o.path @> h.path) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(user)
    .fetch_optional(&mut *conn)
    .await?;
    if found.is_some() {
        return Ok(found);
    }
    Ok(
        sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
            .fetch_optional(conn)
            .await?,
    )
}

/// The assignments that apply to `user` at `org` (their home organization),
/// best first: theirs, their teams', their roles', then organization
/// defaults; each kind nearest `org` first, then by priority, then oldest.
/// Read as the transaction's scope allows (the home page reads them as the
/// system).
pub async fn candidates(
    conn: &mut PgConnection,
    user: Uuid,
    org: Uuid,
) -> AnalyticsResult<Vec<Assignment>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} \
          WHERE o.path @> (SELECT path FROM organizations WHERE id = $2) \
            AND (h.target = 'org' \
                 OR (h.target = 'user' AND h.user_id = $1) \
                 OR (h.target = 'team' AND h.team_id IN \
                       (SELECT team_id FROM team_members WHERE user_id = $1)) \
                 OR (h.target = 'role' AND h.role_id IN \
                       (SELECT ra.role_id FROM role_assignments ra \
                         WHERE ra.user_id = $1 \
                            OR ra.team_id IN (SELECT team_id FROM team_members WHERE user_id = $1)))) \
          ORDER BY CASE h.target WHEN 'user' THEN 0 WHEN 'team' THEN 1 WHEN 'role' THEN 2 ELSE 3 END, \
                   nlevel(o.path) DESC, h.priority, h.created_at, h.id"
    )))
    .bind(user)
    .bind(org)
    .fetch_all(conn)
    .await?)
}

/// The assignments at `org_id` and the organizations above it (those
/// above apply here too unless replaced), nearest first, then by kind and
/// priority.
pub async fn list(conn: &mut PgConnection, org_id: Uuid) -> AnalyticsResult<Vec<Assignment>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE o.path @> (SELECT path FROM organizations WHERE id = $1) \
          ORDER BY nlevel(o.path) DESC, \
                   CASE h.target WHEN 'user' THEN 0 WHEN 'team' THEN 1 WHEN 'role' THEN 2 ELSE 3 END, \
                   h.priority, lower(coalesce(r.name, t.name, u.display_name, '')), h.created_at"
    )))
    .bind(org_id)
    .fetch_all(conn)
    .await?)
}

/// The assignments that name `dashboard_id` (for a built-in dashboard or
/// an organization's version of one: those naming the built-in).
pub async fn of_dashboard(
    conn: &mut PgConnection,
    dashboard_id: Uuid,
) -> AnalyticsResult<Vec<Assignment>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE h.dashboard_id = coalesce( \
             (SELECT b.id FROM dashboards x JOIN dashboards b ON b.builtin = coalesce(x.builtin, x.override_of) \
               WHERE x.id = $1), $1) \
          ORDER BY lower(o.name), h.target, h.created_at"
    )))
    .bind(dashboard_id)
    .fetch_all(conn)
    .await?)
}

/// One assignment.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> AnalyticsResult<Option<Assignment>> {
    Ok(
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE h.id = $1")))
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

/// A dashboard to assign: its owner (a personal one), whether it's at or
/// above the organization, and the built-in it is (or is a version of).
type Assignable = (Option<Uuid>, bool, Option<Uuid>);

/// Checks the dashboard can be a Home dashboard at `org_id`, and returns
/// the dashboard to store: a shared one of the organization or one above
/// it. A built-in dashboard, or an organization's version of one, is
/// stored as the built-in itself: the home page shows each person the
/// version their organization sees (sc-170), and resetting a version
/// leaves the assignment alone. Personal dashboards can't be.
async fn check_dashboard(
    conn: &mut PgConnection,
    org_id: Uuid,
    dashboard_id: Uuid,
) -> AnalyticsResult<Uuid> {
    let prev = dashboards::widen(&mut *conn).await?;
    let found: Result<Option<Assignable>, _> = sqlx::query_as(
        "SELECT d.owner_user_id, o.path @> (SELECT path FROM organizations WHERE id = $2), \
                (SELECT b.id FROM dashboards b WHERE b.builtin = coalesce(d.builtin, d.override_of)) \
           FROM dashboards d JOIN organizations o ON o.id = d.org_id WHERE d.id = $1",
    )
    .bind(dashboard_id)
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await;
    dashboards::restore(&mut *conn, prev).await?;
    match found? {
        None => Err(bad("dashboardId", "there's no such dashboard")),
        Some((Some(_), _, _)) => Err(bad(
            "dashboardId",
            "a personal dashboard can't be a Home dashboard: share it first",
        )),
        Some((None, _, Some(builtin))) => Ok(builtin),
        Some((None, false, None)) => Err(bad(
            "dashboardId",
            "the dashboard belongs to another organization: pick one of this organization or above it",
        )),
        Some((None, true, None)) => Ok(dashboard_id),
    }
}

/// Checks the role, team or person exists (read across organizations:
/// roles and teams are global).
async fn check_target(
    conn: &mut PgConnection,
    target: Target,
    id: Option<Uuid>,
) -> AnalyticsResult<()> {
    let table = match (target, id) {
        (Target::Org, None) => return Ok(()),
        (Target::Org, Some(_)) => {
            return Err(bad(
                "targetId",
                "an organization default names no role, team or person",
            ));
        }
        (_, None) => return Err(bad("targetId", "pick a role, team or person")),
        (Target::Role, Some(_)) => "roles",
        (Target::Team, Some(_)) => "teams",
        (Target::User, Some(_)) => "users",
    };
    let exists: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT EXISTS (SELECT 1 FROM {table} WHERE id = $1)"
    )))
    .bind(id)
    .fetch_one(conn)
    .await?;
    if exists {
        Ok(())
    } else {
        Err(bad(
            "targetId",
            format!("there's no such {}", target.as_str()),
        ))
    }
}

/// Sets a Home dashboard assignment (replacing the one at the organization
/// for the same target). The transaction is scoped to `input.org_id`.
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &AssignmentInput,
) -> AnalyticsResult<Assignment> {
    if !(0..=1000).contains(&input.priority) {
        return Err(bad("priority", "0 to 1000"));
    }
    check_target(&mut *conn, input.target, input.target_id).await?;
    let dashboard = check_dashboard(&mut *conn, input.org_id, input.dashboard_id).await?;
    let (role, team, user) = match input.target {
        Target::Org => (None, None, None),
        Target::Role => (input.target_id, None, None),
        Target::Team => (None, input.target_id, None),
        Target::User => (None, None, input.target_id),
    };
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO home_dashboards (id, org_id, target, role_id, team_id, user_id, dashboard_id, priority, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         ON CONFLICT (org_id, target, coalesce(role_id, team_id, user_id, '00000000-0000-0000-0000-000000000000'::uuid)) \
         DO UPDATE SET dashboard_id = $7, priority = $8, updated_at = now() \
         RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(input.org_id)
    .bind(input.target.as_str())
    .bind(role)
    .bind(team)
    .bind(user)
    .bind(dashboard)
    .bind(input.priority)
    .bind(ctx.actor.id())
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("home_dashboard.set")
            .org(input.org_id)
            .target("dashboard", dashboard)
            .details(json!({
                "assignment": id,
                "for": input.target.as_str(),
                "targetId": input.target_id,
                "priority": input.priority,
            })),
    )
    .await
    .map_err(audit_err)?;
    // Read back with names: the dashboard may be above the scope.
    let prev = dashboards::widen(&mut *conn).await?;
    let found = get(&mut *conn, id).await;
    dashboards::restore(&mut *conn, prev).await?;
    found?.ok_or_else(|| AnalyticsError::Db(sqlx::Error::RowNotFound))
}

/// Removes an assignment (in the transaction's scope). False: none.
pub async fn remove(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AnalyticsResult<bool> {
    let gone: Option<(Uuid, String, Uuid)> = sqlx::query_as(
        "DELETE FROM home_dashboards WHERE id = $1 RETURNING org_id, target, dashboard_id",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((org, target, dashboard)) = gone else {
        return Ok(false);
    };
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("home_dashboard.removed")
            .org(org)
            .target("dashboard", dashboard)
            .details(json!({ "assignment": id, "for": target })),
    )
    .await
    .map_err(audit_err)?;
    Ok(true)
}

/// Whether people at an organization may choose their own Home dashboard
/// (sc-284), and where that's set.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = HomeChoiceSetting)]
pub struct ChoiceSetting {
    /// The organization asked about.
    pub org_id: Uuid,
    /// People there may choose their own (from the dashboards they can see).
    pub self_choice: bool,
    /// Where it's set: here, or the nearest organization above (none: never
    /// set, so they may not).
    pub set_at: Option<Uuid>,
    pub set_at_name: Option<String>,
}

/// Whether people at `org` may choose their own Home dashboard: the
/// nearest setting at or above it (none: they may not). Read as the
/// transaction's scope allows (the home page reads it as the system).
pub async fn choice_setting(conn: &mut PgConnection, org: Uuid) -> AnalyticsResult<ChoiceSetting> {
    let found: Option<(bool, Uuid, String)> = sqlx::query_as(
        "SELECT s.self_choice, o.id, o.name FROM home_dashboard_settings s \
           JOIN organizations o ON o.id = s.org_id \
          WHERE o.path @> (SELECT path FROM organizations WHERE id = $1) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(org)
    .fetch_optional(conn)
    .await?;
    Ok(match found {
        Some((self_choice, at, name)) => ChoiceSetting {
            org_id: org,
            self_choice,
            set_at: Some(at),
            set_at_name: Some(name),
        },
        None => ChoiceSetting {
            org_id: org,
            self_choice: false,
            set_at: None,
            set_at_name: None,
        },
    })
}

/// Sets whether people at `org` (and below, unless one nearer says
/// otherwise) may choose their own Home dashboard; `None` removes the
/// setting here, so the one above applies. The transaction is scoped to
/// `org`.
pub async fn set_choice_setting(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    self_choice: Option<bool>,
) -> AnalyticsResult<()> {
    match self_choice {
        Some(on) => {
            sqlx::query(
                "INSERT INTO home_dashboard_settings (org_id, self_choice, updated_by) \
                 VALUES ($1, $2, $3) \
                 ON CONFLICT (org_id) DO UPDATE SET self_choice = $2, updated_by = $3, updated_at = now()",
            )
            .bind(org)
            .bind(on)
            .bind(ctx.actor.id())
            .execute(&mut *conn)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM home_dashboard_settings WHERE org_id = $1")
                .bind(org)
                .execute(&mut *conn)
                .await?;
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("home_dashboard.self_choice")
            .org(org)
            .details(json!({ "selfChoice": self_choice })),
    )
    .await
    .map_err(audit_err)?;
    Ok(())
}

/// A person's own Home dashboard choice: the dashboard and its name.
pub async fn choice(
    conn: &mut PgConnection,
    user: Uuid,
) -> AnalyticsResult<Option<(Uuid, String)>> {
    let prev = dashboards::widen(&mut *conn).await?;
    let found = sqlx::query_as(
        "SELECT c.dashboard_id, d.name FROM home_dashboard_choices c \
           JOIN dashboards d ON d.id = c.dashboard_id WHERE c.user_id = $1",
    )
    .bind(user)
    .fetch_optional(&mut *conn)
    .await;
    dashboards::restore(&mut *conn, prev).await?;
    Ok(found?)
}

/// The dashboard to store for a choice: a built-in dashboard, or an
/// organization's version of one, is stored as the built-in (each person
/// sees their organization's version). The caller has checked the person
/// can see `dashboard_id`.
pub async fn choosable(conn: &mut PgConnection, dashboard_id: Uuid) -> AnalyticsResult<Uuid> {
    let prev = dashboards::widen(&mut *conn).await?;
    let found: Result<Option<Option<Uuid>>, _> = sqlx::query_scalar(
        "SELECT (SELECT b.id FROM dashboards b WHERE b.builtin = coalesce(d.builtin, d.override_of)) \
           FROM dashboards d WHERE d.id = $1",
    )
    .bind(dashboard_id)
    .fetch_optional(&mut *conn)
    .await;
    dashboards::restore(&mut *conn, prev).await?;
    match found? {
        None => Err(bad("dashboardId", "there's no such dashboard")),
        Some(builtin) => Ok(builtin.unwrap_or(dashboard_id)),
    }
}

/// Sets (or with `None`, clears) the signed-in person's own Home dashboard.
pub async fn set_choice(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user: Uuid,
    dashboard_id: Option<Uuid>,
) -> AnalyticsResult<()> {
    match dashboard_id {
        Some(d) => {
            sqlx::query(
                "INSERT INTO home_dashboard_choices (user_id, dashboard_id) VALUES ($1, $2) \
                 ON CONFLICT (user_id) DO UPDATE SET dashboard_id = $2, chosen_at = now()",
            )
            .bind(user)
            .bind(d)
            .execute(&mut *conn)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM home_dashboard_choices WHERE user_id = $1")
                .bind(user)
                .execute(&mut *conn)
                .await?;
        }
    }
    let mut record = AuditRecord::new("home_dashboard.chosen");
    if let Some(d) = dashboard_id {
        record = record.target("dashboard", d);
    }
    audit::record(
        &mut *conn,
        ctx,
        record.details(json!({ "dashboard": dashboard_id })),
    )
    .await
    .map_err(audit_err)?;
    Ok(())
}
