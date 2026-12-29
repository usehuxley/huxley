//! Authorization (design doc §11.3).
//!
//! A user's [`Principal`] is the set of their role grants: role permissions ×
//! an org scope, optionally inherited by descendants. Checks answer "may this
//! principal do X at org O?"; [`visible_orgs`] answers "which orgs may they
//! see?", which becomes the request's RLS scope.
//!
//! Evaluation is plain role × scope matching for now. When attribute-based
//! conditions arrive, evaluation moves to Cedar (ADR-006) behind the same
//! `Principal::can` interface.

pub mod explain;
pub mod mfa_policy;
pub mod permissions;
pub mod roles;
pub mod teams;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{DbError, violated_constraint};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

pub use permissions::{Permission, PermissionScope};

/// Key of the Owner role. Only owners may grant or remove it.
pub const OWNER_ROLE: &str = "owner";

/// One role grant: a role's permissions at an org, optionally inherited.
#[derive(Debug, Clone)]
pub struct Grant {
    pub role_key: String,
    pub org_id: Uuid,
    /// ltree path of `org_id`, e.g. `a1b2….c3d4…`.
    pub org_path: String,
    pub inherit: bool,
    pub permissions: Vec<String>,
}

impl Grant {
    fn covers_path(&self, path: &str) -> bool {
        path == self.org_path
            || (self.inherit
                && path.len() > self.org_path.len()
                && path.starts_with(&self.org_path)
                && path.as_bytes()[self.org_path.len()] == b'.')
    }

    fn has(&self, permission: &str) -> bool {
        self.permissions
            .iter()
            .any(|p| p == permissions::WILDCARD || p == permission)
    }
}

/// A user's effective grants, loaded once per request.
#[derive(Debug, Clone)]
pub struct Principal {
    pub user_id: Uuid,
    pub grants: Vec<Grant>,
    /// Path of the root organization, for instance-wide checks.
    pub root_path: Option<String>,
    /// Policy requires this user to have a second factor ([`mfa_policy`]).
    pub requires_mfa: bool,
}

impl Principal {
    /// May the principal use `permission` at the org with this ltree path?
    pub fn can_at_path(&self, permission: &str, org_path: &str) -> bool {
        self.grants
            .iter()
            .any(|g| g.has(permission) && g.covers_path(org_path))
    }

    /// May the principal use an instance-wide permission?
    pub fn can_instance(&self, permission: &str) -> bool {
        self.root_path
            .as_deref()
            .is_some_and(|root| self.can_at_path(permission, root))
    }

    /// Whether the principal holds the Owner role at the root.
    pub fn is_owner(&self) -> bool {
        self.root_path.as_deref().is_some_and(|root| {
            self.grants
                .iter()
                .any(|g| g.role_key == OWNER_ROLE && g.org_path == root)
        })
    }

    /// Narrows every grant to `scopes` (an API token's scopes). `*` keeps
    /// everything. Never adds permissions.
    pub fn restrict_to(&mut self, scopes: &[String]) {
        if scopes.iter().any(|s| s == permissions::WILDCARD) {
            return;
        }
        for grant in &mut self.grants {
            grant.permissions = if grant.permissions.iter().any(|p| p == permissions::WILDCARD) {
                scopes.to_vec()
            } else {
                grant
                    .permissions
                    .iter()
                    .filter(|p| scopes.contains(p))
                    .cloned()
                    .collect()
            };
        }
    }

    /// Of `perms` (`*` meaning every permission), those the principal doesn't
    /// hold at the org with this path. Granting or removing a role, and
    /// minting a token that acts with someone's grants, need them all, so no
    /// one hands out more than they have.
    pub fn lacks_at_path(&self, perms: &[String], org_path: &str) -> Vec<&'static str> {
        let wanted: Vec<&'static str> = if perms.iter().any(|p| p == permissions::WILDCARD) {
            permissions::ALL.iter().map(|p| p.key).collect()
        } else {
            permissions::ALL
                .iter()
                .map(|p| p.key)
                .filter(|key| perms.iter().any(|p| p == key))
                .collect()
        };
        wanted
            .into_iter()
            .filter(|key| !self.can_at_path(key, org_path))
            .collect()
    }

    /// Whether any of the principal's grants is the Owner role.
    pub fn has_owner_role(&self) -> bool {
        self.grants.iter().any(|g| g.role_key == OWNER_ROLE)
    }

    /// What `other` may do that this principal may not: each of `other`'s
    /// permissions, at each of their grants' organizations (and below,
    /// when the grant is inherited), not covered by a grant of this
    /// principal. Empty when this principal holds at least everything
    /// `other` does: impersonating them gains nothing (ADR-144).
    pub fn lacks_for(&self, other: &Self) -> Vec<String> {
        let mut missing = Vec::new();
        for grant in &other.grants {
            let wanted: Vec<&str> = if grant.permissions.iter().any(|p| p == permissions::WILDCARD)
            {
                permissions::ALL.iter().map(|p| p.key).collect()
            } else {
                grant.permissions.iter().map(String::as_str).collect()
            };
            for permission in wanted {
                let covered = self.grants.iter().any(|mine| {
                    mine.has(permission)
                        && mine.covers_path(&grant.org_path)
                        && (!grant.inherit || mine.inherit)
                });
                if !covered && !missing.iter().any(|m: &String| m == permission) {
                    missing.push(permission.to_owned());
                }
            }
        }
        missing.sort();
        missing
    }

    /// Every permission granted anywhere in the tree, with `*` expanded.
    /// For UI hints only (e.g. which navigation to show); never for enforcement.
    pub fn granted_anywhere(&self) -> Vec<&'static str> {
        permissions::ALL
            .iter()
            .map(|p| p.key)
            .filter(|key| self.grants.iter().any(|g| g.has(key)))
            .collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AuthzError {
    #[error("permission denied")]
    Forbidden,
    #[error("role not found")]
    RoleNotFound,
    #[error("assignment not found")]
    AssignmentNotFound,
    #[error("organization not found")]
    OrgNotFound,
    #[error("the user already has this role at this organization")]
    AlreadyAssigned,
    #[error("only an owner can grant or remove the Owner role")]
    OwnerOnly,
    #[error("the instance must keep at least one owner")]
    LastOwner,
    #[error("service accounts can't hold the Owner role")]
    ServiceAccountOwner,
    #[error("the Owner role can't be assigned to a team")]
    OwnerToTeam,
    #[error("system roles can't be changed")]
    SystemRole,
    #[error("the role is assigned {0} time(s); remove those assignments first")]
    RoleInUse(i64),
    #[error("a role with this key already exists")]
    RoleKeyTaken,
    #[error("{0}")]
    InvalidRole(String),
    #[error("you can only grant permissions you hold yourself: {0}")]
    Escalation(String),
    #[error("team not found")]
    TeamNotFound,
    #[error("user not found")]
    UserNotFound,
    #[error("a team with this name already exists")]
    TeamNameTaken,
    #[error("invalid team name")]
    InvalidTeamName,
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<huxley_notify::NotifyError> for AuthzError {
    fn from(error: huxley_notify::NotifyError) -> Self {
        match error {
            huxley_notify::NotifyError::Db(e) => Self::Db(DbError::Sqlx(e)),
            other => Self::Db(DbError::Sqlx(sqlx::Error::Protocol(other.to_string()))),
        }
    }
}

impl From<sqlx::Error> for AuthzError {
    fn from(error: sqlx::Error) -> Self {
        match violated_constraint(&error) {
            Some("role_assignments_unique" | "role_assignments_team_unique") => {
                Self::AlreadyAssigned
            }
            Some("role_assignments_owner_not_team") => Self::OwnerToTeam,
            Some("teams_name_unique") => Self::TeamNameTaken,
            Some("roles_key_key") => Self::RoleKeyTaken,
            _ => Self::Db(DbError::Sqlx(error)),
        }
    }
}

pub type AuthzResult<T> = Result<T, AuthzError>;

#[derive(sqlx::FromRow)]
struct GrantRow {
    role_key: String,
    org_id: Uuid,
    org_path: String,
    inherit: bool,
    permissions: Vec<String>,
}

/// Loads a user's grants. Run in system scope: grants reference orgs the RLS
/// scope is derived from, so they must be readable before that scope exists.
pub async fn load_principal(conn: &mut PgConnection, user_id: Uuid) -> AuthzResult<Principal> {
    let rows: Vec<GrantRow> = sqlx::query_as(
        "SELECT r.key AS role_key, a.org_id, o.path::text AS org_path, a.inherit, r.permissions \
           FROM role_assignments a \
           JOIN roles r ON r.id = a.role_id \
           JOIN organizations o ON o.id = a.org_id AND o.status = 'active' \
          WHERE a.user_id = $1 \
             OR a.team_id IN (SELECT team_id FROM team_members WHERE user_id = $1)",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    let root_path: Option<(String,)> =
        sqlx::query_as("SELECT path::text FROM organizations WHERE parent_id IS NULL")
            .fetch_optional(&mut *conn)
            .await?;
    let requires_mfa = mfa_policy::user_requires_mfa(conn, user_id).await?;
    Ok(Principal {
        user_id,
        grants: rows
            .into_iter()
            .map(|r| Grant {
                role_key: r.role_key,
                org_id: r.org_id,
                org_path: r.org_path,
                inherit: r.inherit,
                permissions: r.permissions,
            })
            .collect(),
        root_path: root_path.map(|(p,)| p),
        requires_mfa,
    })
}

/// Ids of the orgs where the principal holds any grant: the RLS scope for
/// their requests. Run in system scope.
pub async fn visible_orgs(
    conn: &mut PgConnection,
    principal: &Principal,
) -> AuthzResult<Vec<Uuid>> {
    let inherited: Vec<String> = principal
        .grants
        .iter()
        .filter(|g| g.inherit)
        .map(|g| g.org_path.clone())
        .collect();
    let exact: Vec<Uuid> = principal
        .grants
        .iter()
        .filter(|g| !g.inherit)
        .map(|g| g.org_id)
        .collect();
    if inherited.is_empty() && exact.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM organizations WHERE path <@ ANY($1::ltree[]) OR id = ANY($2)",
    )
    .bind(&inherited)
    .bind(&exact)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// The ltree path of an org (system scope), for permission checks.
pub async fn org_path(conn: &mut PgConnection, org_id: Uuid) -> AuthzResult<String> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT path::text FROM organizations WHERE id = $1")
            .bind(org_id)
            .fetch_optional(conn)
            .await?;
    row.map(|(p,)| p).ok_or(AuthzError::OrgNotFound)
}

/// The active people (not service accounts) who hold `permission` at an
/// org: granted there, or above it and inherited, directly or through a
/// team. For telling them about something they may act on; run in system
/// scope.
pub async fn holders(
    conn: &mut PgConnection,
    permission: &str,
    org_id: Uuid,
) -> AuthzResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT u.id FROM role_assignments a \
           JOIN roles r ON r.id = a.role_id \
           JOIN organizations o ON o.id = a.org_id AND o.status = 'active' \
           JOIN organizations t ON t.id = $2 \
           LEFT JOIN team_members m ON m.team_id = a.team_id \
           JOIN users u ON u.id = coalesce(a.user_id, m.user_id) \
          WHERE u.status = 'active' AND u.kind = 'human' \
            AND r.permissions && ARRAY['*', $1]::text[] \
            AND (a.org_id = t.id OR (a.inherit AND t.path <@ o.path)) \
          ORDER BY u.id",
    )
    .bind(permission)
    .bind(org_id)
    .fetch_all(conn)
    .await?)
}

/// Like [`holders`], but only those whose role is granted at `within` or an
/// organization below it: say, a ticket's provider, leaving out people
/// who hold it everywhere from a grant further up. Run in system scope.
pub async fn holders_within(
    conn: &mut PgConnection,
    permission: &str,
    org_id: Uuid,
    within: Uuid,
) -> AuthzResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT u.id FROM role_assignments a \
           JOIN roles r ON r.id = a.role_id \
           JOIN organizations o ON o.id = a.org_id AND o.status = 'active' \
           JOIN organizations t ON t.id = $2 \
           JOIN organizations w ON w.id = $3 \
           LEFT JOIN team_members m ON m.team_id = a.team_id \
           JOIN users u ON u.id = coalesce(a.user_id, m.user_id) \
          WHERE u.status = 'active' AND u.kind = 'human' \
            AND r.permissions && ARRAY['*', $1]::text[] \
            AND (a.org_id = t.id OR (a.inherit AND t.path <@ o.path)) \
            AND o.path <@ w.path \
          ORDER BY u.id",
    )
    .bind(permission)
    .bind(org_id)
    .bind(within)
    .fetch_all(conn)
    .await?)
}

/// The nearest provider organization at or above `org_id`: the provider
/// that owns a client, or a provider itself. Run in system scope.
pub async fn provider_of(conn: &mut PgConnection, org_id: Uuid) -> AuthzResult<Uuid> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT p.id FROM organizations o JOIN organizations p ON p.path @> o.path \
          WHERE o.id = $1 AND p.kind = 'provider' ORDER BY nlevel(p.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    found.ok_or(AuthzError::OrgNotFound)
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Role {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub is_system: bool,
    pub permissions: Vec<String>,
    /// Holders must have a second factor.
    pub require_mfa: bool,
}

pub async fn list_roles(conn: &mut PgConnection) -> AuthzResult<Vec<Role>> {
    Ok(sqlx::query_as(
        "SELECT id, key, name, description, is_system, permissions, require_mfa FROM roles \
         ORDER BY is_system DESC, name",
    )
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Assignment {
    pub id: Uuid,
    /// Set for an assignment to a user.
    pub user_id: Option<Uuid>,
    /// Set for an assignment to a team.
    pub team_id: Option<Uuid>,
    pub team_name: Option<String>,
    /// The user's name and email, for an assignment to a user.
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub role_id: Uuid,
    pub role_key: String,
    pub role_name: String,
    pub org_id: Uuid,
    pub org_name: String,
    pub inherit: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub(crate) const SELECT_ASSIGNMENTS: &str = "SELECT a.id, a.user_id, a.team_id, t.name AS team_name, \
    u.display_name AS user_name, u.email AS user_email, a.role_id, \
    r.key AS role_key, r.name AS role_name, a.org_id, o.name AS org_name, a.inherit, a.created_at \
    FROM role_assignments a JOIN roles r ON r.id = a.role_id JOIN organizations o ON o.id = a.org_id \
    LEFT JOIN teams t ON t.id = a.team_id LEFT JOIN users u ON u.id = a.user_id";

/// A user's assignments that are visible in the current RLS scope.
pub async fn user_assignments(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> AuthzResult<Vec<Assignment>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_ASSIGNMENTS} WHERE a.user_id = $1 ORDER BY o.path, r.name"
    )))
    .bind(user_id)
    .fetch_all(conn)
    .await?)
}

/// The assignments made at an organization itself (not inherited from
/// above), visible in the current RLS scope: who works there, and as what.
pub async fn org_assignments(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> AuthzResult<Vec<Assignment>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_ASSIGNMENTS} WHERE a.org_id = $1 \
         ORDER BY lower(coalesce(u.display_name, t.name)), r.name"
    )))
    .bind(org_id)
    .fetch_all(conn)
    .await?)
}

pub(crate) async fn role_by_id(conn: &mut PgConnection, role_id: Uuid) -> AuthzResult<Role> {
    sqlx::query_as(
        "SELECT id, key, name, description, is_system, permissions, require_mfa \
           FROM roles WHERE id = $1",
    )
    .bind(role_id)
    .fetch_optional(conn)
    .await?
    .ok_or(AuthzError::RoleNotFound)
}

/// Who receives a role assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assignee {
    User(Uuid),
    Team(Uuid),
}

impl Assignee {
    fn kind(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Team(_) => "team",
        }
    }

    fn id(&self) -> Uuid {
        match self {
            Self::User(id) | Self::Team(id) => *id,
        }
    }
}

/// Grants a role to a user. See [`assign_to`].
pub async fn assign(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    actor: &Principal,
    user_id: Uuid,
    role_id: Uuid,
    org_id: Uuid,
    inherit: bool,
) -> AuthzResult<Assignment> {
    assign_to(
        conn,
        ctx,
        actor,
        Assignee::User(user_id),
        role_id,
        org_id,
        inherit,
    )
    .await
}

/// Granting or removing a role at an org needs every permission it carries
/// there (owners excepted), so no one hands out more than they hold.
fn within_reach(actor: &Principal, role: &Role, org_path: &str) -> AuthzResult<()> {
    if actor.is_owner() {
        return Ok(());
    }
    let missing = actor.lacks_at_path(&role.permissions, org_path);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(AuthzError::Escalation(missing.join(", ")))
    }
}

/// Grants a role to a user or team. The caller must hold
/// `role_assignment:manage` at the org; granting Owner additionally requires
/// being an owner, and goes to people only (not teams or service accounts).
/// Run in system scope after the permission check (the target org may be
/// outside the caller's RLS scope only if they lack access, which the check
/// already rejected).
pub async fn assign_to(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    actor: &Principal,
    assignee: Assignee,
    role_id: Uuid,
    org_id: Uuid,
    inherit: bool,
) -> AuthzResult<Assignment> {
    let path = org_path(conn, org_id).await?;
    if !actor.can_at_path(permissions::ROLE_ASSIGN, &path) {
        return Err(AuthzError::Forbidden);
    }
    let role = role_by_id(conn, role_id).await?;
    if role.key == OWNER_ROLE && !actor.is_owner() {
        return Err(AuthzError::OwnerOnly);
    }
    within_reach(actor, &role, &path)?;
    let (user_id, team_id) = match assignee {
        Assignee::User(id) => (Some(id), None),
        Assignee::Team(id) => {
            teams::get(conn, id).await?;
            (None, Some(id))
        }
    };
    if role.key == OWNER_ROLE && team_id.is_some() {
        return Err(AuthzError::OwnerToTeam);
    }
    if let (OWNER_ROLE, Some(user_id)) = (role.key.as_str(), user_id) {
        let (service,): (bool,) =
            sqlx::query_as("SELECT kind = 'service' FROM users WHERE id = $1")
                .bind(user_id)
                .fetch_one(&mut *conn)
                .await?;
        if service {
            return Err(AuthzError::ServiceAccountOwner);
        }
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, team_id, role_id, org_id, inherit, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(user_id)
    .bind(team_id)
    .bind(role_id)
    .bind(org_id)
    .bind(inherit)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("role.assigned")
            .org(org_id)
            .target(assignee.kind(), assignee.id())
            .details(json!({ "role": role.key, "inherit": inherit, "assignmentId": id })),
    )
    .await?;
    granted(&mut *conn, ctx, &role, assignee, id, org_id, inherit).await?;
    let org_name: (String,) = sqlx::query_as("SELECT name FROM organizations WHERE id = $1")
        .bind(org_id)
        .fetch_one(&mut *conn)
        .await?;
    let title = format!("You were given the {} role", role.name);
    let body = format!(
        "At {}{}.",
        org_name.0,
        if inherit {
            " and its sub-organizations"
        } else {
            ""
        }
    );
    match assignee {
        // Not when people grant themselves a role.
        Assignee::User(user_id) if ctx.actor.id() != Some(user_id) => {
            huxley_notify::notify(
                conn,
                huxley_notify::Notice {
                    user_id,
                    kind: huxley_notify::kinds::ROLE_GRANTED,
                    title: &title,
                    body: &body,
                    link: None,
                },
            )
            .await?;
        }
        Assignee::User(_) => {}
        Assignee::Team(team_id) => {
            let team = teams::get(conn, team_id).await?;
            let body = format!("{body} Through your team {}.", team.name);
            huxley_notify::notify_team(
                conn,
                team_id,
                huxley_notify::kinds::ROLE_GRANTED,
                &title,
                &body,
                None,
            )
            .await?;
        }
    }
    fetch_assignment(conn, id).await
}

async fn fetch_assignment(conn: &mut PgConnection, id: Uuid) -> AuthzResult<Assignment> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_ASSIGNMENTS} WHERE a.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(AuthzError::AssignmentNotFound)
}

/// Removes a role grant, keeping at least one root owner. Run in system scope.
pub async fn unassign(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    actor: &Principal,
    assignment_id: Uuid,
) -> AuthzResult<()> {
    let assignment = fetch_assignment(conn, assignment_id).await?;
    let path = org_path(conn, assignment.org_id).await?;
    if !actor.can_at_path(permissions::ROLE_ASSIGN, &path) {
        return Err(AuthzError::Forbidden);
    }
    within_reach(actor, &role_by_id(conn, assignment.role_id).await?, &path)?;
    if assignment.role_key == OWNER_ROLE {
        if !actor.is_owner() {
            return Err(AuthzError::OwnerOnly);
        }
        // Serialize owner removals so two can't race past this check.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('huxley_owner_assignments'))")
            .execute(&mut *conn)
            .await?;
        let (owners,): (i64,) = sqlx::query_as(
            "SELECT count(DISTINCT a.user_id) FROM role_assignments a \
               JOIN roles r ON r.id = a.role_id \
               JOIN organizations o ON o.id = a.org_id AND o.parent_id IS NULL \
               JOIN users u ON u.id = a.user_id AND u.status = 'active' \
              WHERE r.key = 'owner' AND a.id <> $1",
        )
        .bind(assignment_id)
        .fetch_one(&mut *conn)
        .await?;
        if owners == 0 {
            return Err(AuthzError::LastOwner);
        }
    }
    sqlx::query("DELETE FROM role_assignments WHERE id = $1")
        .bind(assignment_id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("role.unassigned")
            .org(assignment.org_id)
            .target(
                if assignment.team_id.is_some() {
                    "team"
                } else {
                    "user"
                },
                assignment
                    .user_id
                    .or(assignment.team_id)
                    .unwrap_or_default(),
            )
            .details(json!({ "role": assignment.role_key, "assignmentId": assignment_id })),
    )
    .await?;
    Ok(())
}

/// Raises `role.granted` for workflows (sc-333): onboarding, e.g. set
/// someone up once they get a role. Telling them is a notification, not a
/// workflow's.
async fn granted(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    role: &Role,
    assignee: Assignee,
    assignment: Uuid,
    org_id: Uuid,
    inherit: bool,
) -> AuthzResult<()> {
    let (user_id, team_id) = match assignee {
        Assignee::User(id) => (Some(id), None),
        Assignee::Team(id) => (None, Some(id)),
    };
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: "role.granted",
            org_id: Some(org_id),
            subject_type: assignee.kind(),
            subject_id: assignee.id(),
            payload: json!({
                "assignmentId": assignment, "role": role.key, "roleName": role.name,
                "inherit": inherit, "userId": user_id, "teamId": team_id,
                "grantedById": ctx.actor.id(),
            }),
        },
    )
    .await?;
    Ok(())
}

/// Grants Owner at the root without permission checks. For bootstrap and
/// `huxley admin create-user --owner` only. Run in system scope.
pub async fn grant_root_owner(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user_id: Uuid,
) -> AuthzResult<()> {
    let (root_id,): (Uuid,) =
        sqlx::query_as("SELECT id FROM organizations WHERE parent_id IS NULL")
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(AuthzError::OrgNotFound)?;
    sqlx::query(
        "INSERT INTO role_assignments (id, user_id, role_id, org_id, inherit) \
         SELECT $1, $2, id, $3, true FROM roles WHERE key = 'owner' \
         ON CONFLICT DO NOTHING",
    )
    .bind(huxley_core::new_id())
    .bind(user_id)
    .bind(root_id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("role.assigned")
            .org(root_id)
            .target("user", user_id)
            .details(json!({ "role": OWNER_ROLE, "inherit": true, "break_glass": true })),
    )
    .await?;
    Ok(())
}

/// Whether disabling this user would leave no active root owner.
pub async fn is_last_owner(conn: &mut PgConnection, user_id: Uuid) -> AuthzResult<bool> {
    let (others,): (i64,) = sqlx::query_as(
        "SELECT count(DISTINCT a.user_id) FROM role_assignments a \
           JOIN roles r ON r.id = a.role_id AND r.key = 'owner' \
           JOIN organizations o ON o.id = a.org_id AND o.parent_id IS NULL \
           JOIN users u ON u.id = a.user_id AND u.status = 'active' \
          WHERE a.user_id <> $1",
    )
    .bind(user_id)
    .fetch_one(&mut *conn)
    .await?;
    let (is_owner,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM role_assignments a \
           JOIN roles r ON r.id = a.role_id AND r.key = 'owner' \
           JOIN organizations o ON o.id = a.org_id AND o.parent_id IS NULL \
          WHERE a.user_id = $1)",
    )
    .bind(user_id)
    .fetch_one(conn)
    .await?;
    Ok(is_owner && others == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(role: &str, path: &str, inherit: bool, perms: &[&str]) -> Grant {
        Grant {
            role_key: role.to_owned(),
            org_id: Uuid::nil(),
            org_path: path.to_owned(),
            inherit,
            permissions: perms.iter().map(|p| (*p).to_owned()).collect(),
        }
    }

    fn principal(grants: Vec<Grant>) -> Principal {
        Principal {
            user_id: Uuid::nil(),
            grants,
            root_path: Some("root".to_owned()),
            requires_mfa: false,
        }
    }

    #[test]
    fn inherited_grants_cover_descendants_only() {
        let p = principal(vec![grant("technician", "root.msp", true, &["org:read"])]);
        assert!(p.can_at_path("org:read", "root.msp"));
        assert!(p.can_at_path("org:read", "root.msp.client"));
        assert!(!p.can_at_path("org:read", "root"), "not upward");
        assert!(
            !p.can_at_path("org:read", "root.msp2"),
            "label prefix is not ancestry"
        );
        assert!(
            !p.can_at_path("org:update", "root.msp"),
            "only granted permissions"
        );
    }

    #[test]
    fn non_inherited_grants_cover_exactly_one_org() {
        let p = principal(vec![grant("technician", "root.msp", false, &["org:read"])]);
        assert!(p.can_at_path("org:read", "root.msp"));
        assert!(!p.can_at_path("org:read", "root.msp.client"));
    }

    #[test]
    fn wildcard_and_instance_checks() {
        let admin = principal(vec![grant("admin", "root", true, &["*"])]);
        assert!(admin.can_instance("user:create"));
        assert!(admin.can_at_path("org:archive", "root.any.depth"));
        assert!(!admin.is_owner());

        let owner = principal(vec![grant(OWNER_ROLE, "root", true, &["*"])]);
        assert!(owner.is_owner());

        let scoped = principal(vec![grant("admin", "root.msp", true, &["*"])]);
        assert!(
            !scoped.can_instance("user:create"),
            "instance perms need a root grant"
        );
        assert!(scoped.granted_anywhere().contains(&"user:create"));
    }

    #[test]
    fn no_grants_means_nothing() {
        let p = principal(vec![]);
        assert!(!p.can_instance("org:read"));
        assert_eq!(p.granted_anywhere(), Vec::<&str>::new());
    }

    #[test]
    fn token_scopes_only_narrow_grants() {
        let mut p = principal(vec![
            grant("admin", "root", true, &["*"]),
            grant("tech", "root.a", true, &["org:read", "user:read"]),
        ]);
        p.restrict_to(&["org:read".to_owned(), "audit:read".to_owned()]);
        assert!(p.can_instance("org:read"));
        assert!(p.can_instance("audit:read"), "admin's * covers the scope");
        assert!(!p.can_instance("user:create"));
        assert!(!p.can_at_path("user:read", "root.a"), "not in scopes");
        let mut q = principal(vec![grant("tech", "root", true, &["org:read"])]);
        q.restrict_to(&["audit:read".to_owned()]);
        assert!(
            !q.can_instance("audit:read"),
            "scopes never add permissions"
        );
        let mut all = principal(vec![grant("tech", "root", true, &["org:read"])]);
        all.restrict_to(&["*".to_owned()]);
        assert!(all.can_instance("org:read"));
    }

    #[test]
    fn lacks_for_compares_permissions_where_they_apply() {
        let admin = principal(vec![grant(
            "admin",
            "root.msp",
            true,
            &["org:read", "ticket:write"],
        )]);
        let tech = principal(vec![grant(
            "tech",
            "root.msp.client",
            false,
            &["ticket:write"],
        )]);
        assert!(admin.lacks_for(&tech).is_empty(), "covered by inheritance");

        let wider = principal(vec![grant("tech", "root", false, &["ticket:write"])]);
        assert_eq!(
            admin.lacks_for(&wider),
            vec!["ticket:write"],
            "not above the admin"
        );

        let narrow_admin = principal(vec![grant("admin", "root.msp", false, &["ticket:write"])]);
        let inheriting = principal(vec![grant("tech", "root.msp", true, &["ticket:write"])]);
        assert_eq!(
            narrow_admin.lacks_for(&inheriting),
            vec!["ticket:write"],
            "an inherited grant reaches below where the admin's stops"
        );

        let extra = principal(vec![grant("tech", "root.msp", false, &["vault:reveal"])]);
        assert_eq!(admin.lacks_for(&extra), vec!["vault:reveal"]);

        let everything = principal(vec![grant("custom", "root.msp", false, &["*"])]);
        assert!(
            admin
                .lacks_for(&everything)
                .contains(&"user:create".to_owned())
        );
        let root = principal(vec![grant("admin", "root", true, &["*"])]);
        assert_eq!(root.lacks_for(&everything), Vec::<String>::new());
        assert_eq!(root.lacks_for(&principal(vec![])), Vec::<String>::new());
        assert!(principal(vec![grant(OWNER_ROLE, "root", true, &["*"])]).has_owner_role());
    }
}
