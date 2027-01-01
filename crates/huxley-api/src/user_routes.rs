//! `/api/v1/users`, `/api/v1/roles`, `/api/v1/permissions`, and role assignments.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_auth::UserStatus;
use huxley_authz::{Assignment, Permission, Role, permissions};
use huxley_core::{Cursor, PageRequest};
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth_routes::UserView;
use crate::authz::{Authed, map_auth, map_authz};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users", get(list_users).post(create_user))
        .route("/users/{id}", get(get_user).patch(update_user))
        .route("/users/{id}/assignments", get(list_assignments))
        .route("/orgs/{id}/role-assignments", get(list_org_assignments))
        .route("/users/{id}/mfa", delete(reset_mfa))
        .route("/users/{id}/password-reset", post(send_password_reset))
        .route(
            "/users/{id}/passkey-grants",
            get(list_passkey_grants).post(issue_passkey_grant),
        )
        .route(
            "/users/{id}/passkey-grants/{grant_id}",
            delete(revoke_passkey_grant),
        )
        .route("/role-assignments", post(create_assignment))
        .route("/role-assignments/{id}", delete(delete_assignment))
        .route("/roles", get(list_roles).post(create_role))
        .route(
            "/roles/{id}",
            axum::routing::put(update_role).delete(delete_role),
        )
        .route(
            "/users/{id}/effective-permissions",
            get(effective_permissions),
        )
        .route("/permissions", get(list_permissions))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserPage {
    pub items: Vec<UserView>,
    /// Null on the last page, and when `sort` or `offset` was given.
    pub next_cursor: Option<String>,
    /// How many match, in all.
    pub total: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct PageParams {
    /// Page size, 1 to 200 (default 50).
    pub limit: Option<u32>,
    /// Opaque cursor from the previous page's `nextCursor`.
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct UserListParams {
    /// Page size, 1 to 200 (default 50).
    pub limit: Option<u32>,
    /// Opaque cursor from the previous page's `nextCursor`.
    pub cursor: Option<String>,
    /// `human` or `service`. Omit for both.
    pub kind: Option<String>,
    /// Only those whose name or email contains this.
    pub q: Option<String>,
    /// What to order by instead of when they were added, `-` first for
    /// descending: `displayName`, `email`, `status`, `lastLoginAt` or
    /// `createdAt`. Pages with `offset`, not `cursor`.
    pub sort: Option<String>,
    /// How many to skip. Not with `cursor`.
    pub offset: Option<i64>,
}

/// Lists users (people and service accounts; filter with `kind`).
#[utoipa::path(get, path = "/api/v1/users", tag = "users", params(UserListParams),
    responses((status = 200, body = UserPage), (status = 403, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_users(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<UserListParams>,
) -> ApiResult<Json<UserPage>> {
    authed.require_instance(permissions::USER_READ)?;
    let kind = match params.kind.as_deref() {
        None => None,
        Some("human") => Some(huxley_auth::UserKind::Human),
        Some("service") => Some(huxley_auth::UserKind::Service),
        Some(_) => {
            return Err(
                ApiError::validation().with_field_error("/kind", "Use `human` or `service`.")
            );
        }
    };
    let order = huxley_core::sort::order_by(params.sort.as_deref(), huxley_auth::USER_SORTS, "id")
        .map_err(|message| {
            ApiError::validation().with_field_error("/sort", format!("Use {message}."))
        })?;
    if params.cursor.is_some() && (order.is_some() || params.offset.is_some()) {
        return Err(ApiError::validation()
            .with_field_error("/cursor", "Page with `offset` when sorting, not `cursor`."));
    }
    let page = PageRequest {
        limit: params.limit,
        cursor: params.cursor.map(Cursor::from),
    };
    let after: Option<Uuid> = page.cursor.as_ref().map(Cursor::decode).transpose()?;
    let limit = page.limit();
    let mut conn = state.db.acquire().await.map_err(db_err)?;
    let q = params.q.as_deref();
    let total = huxley_auth::count_users(&mut conn, kind, q)
        .await
        .map_err(map_auth)?;
    if order.is_some() || params.offset.is_some() {
        let order = order.as_deref().unwrap_or("id");
        let offset = params.offset.unwrap_or(0);
        let users = huxley_auth::sorted_users(&mut conn, order, limit, offset, kind, q)
            .await
            .map_err(map_auth)?;
        return Ok(Json(UserPage {
            items: users.into_iter().map(UserView::from).collect(),
            next_cursor: None,
            total,
        }));
    }
    let users = huxley_auth::list_users(&mut conn, after, limit, kind, q)
        .await
        .map_err(map_auth)?;
    let page = huxley_core::Page::from_overfetch(users, limit, |u| u.id);
    Ok(Json(UserPage {
        items: page.items.into_iter().map(UserView::from).collect(),
        next_cursor: page.next_cursor.map(|c| c.as_str().to_owned()),
        total,
    }))
}

#[utoipa::path(get, path = "/api/v1/users/{id}", tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses((status = 200, body = UserView), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_user(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<UserView>> {
    authed.require_instance(permissions::USER_READ)?;
    let mut conn = state.db.acquire().await.map_err(db_err)?;
    let user = huxley_auth::find_user(&mut conn, id)
        .await
        .map_err(map_auth)?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(user.into()))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserRequest {
    pub email: String,
    pub display_name: String,
    /// Initial password. If omitted (and not inviting), one is generated and
    /// returned once.
    #[schema(format = Password)]
    pub password: Option<String>,
    /// Email the user an invitation to choose their own password instead.
    /// Needs email to be configured.
    #[serde(default)]
    pub invite: bool,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserResponse {
    pub user: UserView,
    /// Present only when Huxley generated the password. Shown once.
    pub generated_password: Option<String>,
    /// An invitation email was sent.
    pub invited: bool,
}

/// Creates a local user. The new user has no roles until one is assigned.
#[utoipa::path(post, path = "/api/v1/users", tag = "users", request_body = CreateUserRequest,
    responses(
        (status = 201, body = CreateUserResponse),
        (status = 409, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn create_user(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateUserRequest>,
) -> ApiResult<(StatusCode, Json<CreateUserResponse>)> {
    authed.require_instance(permissions::USER_CREATE)?;
    if body.invite && !state.auth.email_enabled() {
        return Err(ApiError::unavailable(
            "Invitations need email: set it up under Settings → Email (and auth.public_url must be set).",
        ));
    }
    let (password, generated) = match body.password {
        Some(p) if !p.is_empty() && !body.invite => (p, false),
        _ => {
            let mut bytes = [0u8; 18];
            getrandom::fill(&mut bytes).map_err(|e| ApiError::internal(&e))?;
            (URL_SAFE_NO_PAD.encode(bytes), true)
        }
    };
    let mut tx = state.db.begin().await.map_err(db_err)?;
    let user = huxley_auth::create_user(
        &mut tx,
        &authed.user.ctx,
        &body.email,
        &body.display_name,
        &password,
    )
    .await
    .map_err(map_auth)?;
    tx.commit().await.map_err(db_err)?;
    if body.invite {
        // The random password above is never shown: the invitation replaces it.
        state
            .auth
            .send_invitation(
                &authed.user.ctx,
                user.id,
                &authed.user.auth.user.display_name,
            )
            .await
            .map_err(|e| {
                ApiError::unavailable(format!(
                    "The user was created, but the invitation failed: {e}"
                ))
            })?;
    }
    Ok((
        StatusCode::CREATED,
        Json(CreateUserResponse {
            user: user.into(),
            generated_password: (generated && !body.invite).then_some(password),
            invited: body.invite,
        }),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    /// `active` or `disabled`. Disabling signs the user out everywhere.
    pub status: Option<String>,
}

/// Edits a user's name or status.
#[utoipa::path(patch, path = "/api/v1/users/{id}", tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    request_body = UpdateUserRequest,
    responses((status = 200, body = UserView), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_user(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateUserRequest>,
) -> ApiResult<Json<UserView>> {
    authed.require_instance(permissions::USER_UPDATE)?;
    let status = match body.status.as_deref() {
        None => None,
        Some("active") => Some(UserStatus::Active),
        Some("disabled") => Some(UserStatus::Disabled),
        Some(_) => {
            return Err(
                ApiError::validation().with_field_error("/status", "Use `active` or `disabled`.")
            );
        }
    };
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    if status == Some(UserStatus::Disabled) {
        if id == authed.principal.user_id {
            return Err(ApiError::conflict("You can't disable your own account."));
        }
        if huxley_authz::is_last_owner(&mut tx, id)
            .await
            .map_err(map_authz)?
        {
            return Err(ApiError::conflict(
                "The instance must keep at least one active owner.",
            ));
        }
    }
    let user = huxley_auth::update_user(
        &mut tx,
        &authed.user.ctx,
        id,
        body.display_name.as_deref(),
        status,
    )
    .await
    .map_err(map_auth)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(user.into()))
}

/// Removes a user's second factors (authenticator app and recovery codes) and
/// signs them out everywhere, for when they've lost access to both. Only an
/// owner can reset an owner's MFA.
#[utoipa::path(delete, path = "/api/v1/users/{id}/mfa", tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses(
        (status = 204, description = "MFA removed; the user signs in with a password and can set it up again"),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn reset_mfa(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    authed.require_instance(permissions::USER_UPDATE)?;
    if id == authed.principal.user_id {
        return Err(ApiError::conflict(
            "Reset your own MFA from your profile instead.",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_auth::find_user(&mut tx, id)
        .await
        .map_err(map_auth)?
        .ok_or_else(ApiError::not_found)?;
    let target = huxley_authz::load_principal(&mut tx, id)
        .await
        .map_err(map_authz)?;
    if target.is_owner() && !authed.principal.is_owner() {
        return Err(ApiError::forbidden().with_detail("Only an owner can reset an owner's MFA."));
    }
    huxley_auth::mfa::reset_mfa(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_auth)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Emails a person a link to choose a new password. Their current password
/// keeps working until they use it. Only an owner can send one to an owner.
#[utoipa::path(post, path = "/api/v1/users/{id}/password-reset", tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses(
        (status = 202, description = "The email was sent"),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json"),
        (status = 429, body = ApiError, content_type = "application/problem+json"),
        (status = 502, body = ApiError, content_type = "application/problem+json"),
        (status = 503, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn send_password_reset(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    authed.require_instance(permissions::USER_UPDATE)?;
    if id == authed.principal.user_id {
        return Err(ApiError::conflict(
            "Change your own password from your profile instead.",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_auth::find_user(&mut tx, id)
        .await
        .map_err(map_auth)?
        .ok_or_else(ApiError::not_found)?;
    let target = huxley_authz::load_principal(&mut tx, id)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    if target.is_owner() && !authed.principal.is_owner() {
        return Err(
            ApiError::forbidden().with_detail("Only an owner can send an owner a password reset.")
        );
    }
    state
        .auth
        .send_password_reset(&authed.user.ctx, id, &authed.user.auth.user.display_name)
        .await
        .map_err(map_auth)?;
    Ok(StatusCode::ACCEPTED)
}

/// A one-time passkey grant (sc-299): it lets a person who signs in only
/// with single sign-on add one passkey without "Sign In Again".
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyGrantView {
    pub id: Uuid,
    /// Who issued it.
    pub issued_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: time::OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: time::OffsetDateTime,
    /// When it added a passkey.
    #[serde(with = "time::serde::rfc3339::option")]
    pub used_at: Option<time::OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<time::OffsetDateTime>,
    /// Not used, revoked or expired.
    pub active: bool,
}

impl From<huxley_auth::passkey_grants::PasskeyGrant> for PasskeyGrantView {
    fn from(g: huxley_auth::passkey_grants::PasskeyGrant) -> Self {
        Self {
            active: g.is_active(time::OffsetDateTime::now_utc()),
            id: g.id,
            issued_by_name: g.issued_by_name,
            created_at: g.created_at,
            expires_at: g.expires_at,
            used_at: g.used_at,
            revoked_at: g.revoked_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyGrants {
    /// Why this person can't be given one (they have a password, say), or
    /// none if they can.
    pub ineligible: Option<String>,
    /// The latest, newest first.
    pub grants: Vec<PasskeyGrantView>,
}

/// The person's passkey grants, and whether they can have one.
#[utoipa::path(get, path = "/api/v1/users/{id}/passkey-grants", tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses((status = 200, body = PasskeyGrants), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_passkey_grants(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PasskeyGrants>> {
    authed.require_instance(permissions::USER_READ)?;
    let mut conn = state.db.acquire().await.map_err(db_err)?;
    let ineligible = huxley_auth::passkey_grants::ineligible(&mut conn, id)
        .await
        .map_err(map_auth)?;
    let grants = huxley_auth::passkey_grants::list(&mut conn, id)
        .await
        .map_err(map_auth)?;
    Ok(Json(PasskeyGrants {
        ineligible: ineligible.map(str::to_owned),
        grants: grants.into_iter().map(Into::into).collect(),
    }))
}

/// Lets a person who signs in only with single sign-on add one passkey
/// without "Sign In Again", for an identity provider that never sends
/// `auth_time` (ADR-124). It lasts 30 minutes, works only from a sign-in
/// after it's issued, and is used up by the passkey it adds. It signs
/// nobody in. Issuing one revokes any other still waiting; the person is
/// told. Only an owner can give one to an owner.
#[utoipa::path(post, path = "/api/v1/users/{id}/passkey-grants", tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses(
        (status = 201, body = PasskeyGrantView),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "They have a password, no single sign-on identity, or aren't an active person", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn issue_passkey_grant(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<PasskeyGrantView>)> {
    authed.require_instance(permissions::USER_UPDATE)?;
    if id == authed.principal.user_id {
        return Err(ApiError::conflict(
            "You can't give yourself a passkey grant: ask another administrator.",
        ));
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_auth::find_user(&mut tx, id)
        .await
        .map_err(map_auth)?
        .ok_or_else(ApiError::not_found)?;
    let target = huxley_authz::load_principal(&mut tx, id)
        .await
        .map_err(map_authz)?;
    if target.is_owner() && !authed.principal.is_owner() {
        return Err(
            ApiError::forbidden().with_detail("Only an owner can give an owner a passkey grant.")
        );
    }
    let grant = huxley_auth::passkey_grants::issue(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_auth)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(grant.into())))
}

/// Revokes a passkey grant that hasn't been used.
#[utoipa::path(delete, path = "/api/v1/users/{id}/passkey-grants/{grant_id}", tag = "users",
    params(("id" = Uuid, Path, description = "User id"), ("grant_id" = Uuid, Path, description = "Grant id")),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn revoke_passkey_grant(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, grant_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    authed.require_instance(permissions::USER_UPDATE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_auth::passkey_grants::revoke(&mut tx, &authed.user.ctx, id, grant_id)
        .await
        .map_err(map_auth)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// A user's role assignments that the caller can see.
#[utoipa::path(get, path = "/api/v1/users/{id}/assignments", tag = "users",
    params(("id" = Uuid, Path, description = "User id")),
    responses((status = 200, body = Vec<Assignment>)))]
pub async fn list_assignments(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Assignment>>> {
    authed.require_instance(permissions::USER_READ)?;
    let scope = authed.scope(&state).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let assignments = huxley_authz::user_assignments(&mut tx, id)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(assignments))
}

/// The role assignments made at an organization itself (not those
/// inherited from above it): its users and teams, and their roles.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/role-assignments", tag = "users",
    params(("id" = Uuid, Path, description = "Organization id")),
    responses((status = 200, body = Vec<Assignment>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_org_assignments(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Assignment>>> {
    authed
        .require_at(&state, permissions::USER_READ, id)
        .await?;
    let scope = authed.scope(&state).await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let assignments = huxley_authz::org_assignments(&mut tx, id)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(assignments))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateAssignmentRequest {
    /// Grant to this user. Send exactly one of `userId` or `teamId`.
    pub user_id: Option<Uuid>,
    /// Grant to this team; its members receive the role.
    pub team_id: Option<Uuid>,
    pub role_id: Uuid,
    pub org_id: Uuid,
    /// Also apply to every sub-organization (default true).
    #[serde(default = "default_true")]
    pub inherit: bool,
}

fn default_true() -> bool {
    true
}

/// Grants a role to a user at an organization.
#[utoipa::path(post, path = "/api/v1/role-assignments", tag = "users",
    request_body = CreateAssignmentRequest,
    responses(
        (status = 201, body = Assignment),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn create_assignment(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateAssignmentRequest>,
) -> ApiResult<(StatusCode, Json<Assignment>)> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let assignee = match (body.user_id, body.team_id) {
        (Some(user_id), None) => {
            huxley_auth::find_user(&mut tx, user_id)
                .await
                .map_err(map_auth)?
                .ok_or_else(ApiError::not_found)?;
            huxley_authz::Assignee::User(user_id)
        }
        (None, Some(team_id)) => huxley_authz::Assignee::Team(team_id),
        _ => {
            return Err(ApiError::validation()
                .with_field_error("/userId", "Send exactly one of `userId` or `teamId`."));
        }
    };
    let assignment = huxley_authz::assign_to(
        &mut tx,
        &authed.user.ctx,
        &authed.principal,
        assignee,
        body.role_id,
        body.org_id,
        body.inherit,
    )
    .await
    .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(assignment)))
}

/// Removes a role assignment.
#[utoipa::path(delete, path = "/api/v1/role-assignments/{id}", tag = "users",
    params(("id" = Uuid, Path, description = "Assignment id")),
    responses((status = 204), (status = 409, description = "Would remove the last owner", body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_assignment(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_authz::unassign(&mut tx, &authed.user.ctx, &authed.principal, id)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Roles that can be assigned.
#[utoipa::path(get, path = "/api/v1/roles", tag = "users", responses((status = 200, body = Vec<Role>)))]
pub async fn list_roles(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Role>>> {
    // Anyone who can assign roles somewhere needs the list, not just role:read holders.
    if !authed.principal.can_instance(permissions::ROLE_READ)
        && !authed
            .principal
            .granted_anywhere()
            .contains(&permissions::ROLE_ASSIGN)
    {
        return Err(ApiError::forbidden());
    }
    let mut conn = state.db.acquire().await.map_err(db_err)?;
    Ok(Json(
        huxley_authz::list_roles(&mut conn)
            .await
            .map_err(map_authz)?,
    ))
}

/// Every permission Huxley checks.
#[utoipa::path(get, path = "/api/v1/permissions", tag = "users", responses((status = 200, body = Vec<Permission>)))]
pub async fn list_permissions(_authed: Authed) -> Json<&'static [Permission]> {
    Json(permissions::ALL)
}

/// Creates a custom role. It may only contain permissions you hold
/// instance-wide; only owners can create a role with `*`.
#[utoipa::path(post, path = "/api/v1/roles", tag = "users", request_body = huxley_authz::roles::RoleInput,
    responses((status = 201, body = Role), (status = 403, description = "Missing role:manage, or a permission you don't hold",
        body = ApiError, content_type = "application/problem+json")))]
pub async fn create_role(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<huxley_authz::roles::RoleInput>,
) -> ApiResult<(StatusCode, Json<Role>)> {
    authed.require_instance(permissions::ROLE_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let role = huxley_authz::roles::create(&mut tx, &authed.user.ctx, &authed.principal, &body)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(role)))
}

/// Replaces a custom role's name, description, and permissions. Holders get
/// the change at their next request.
#[utoipa::path(put, path = "/api/v1/roles/{id}", tag = "users",
    params(("id" = Uuid, Path, description = "Role id")), request_body = huxley_authz::roles::RoleInput,
    responses((status = 200, body = Role), (status = 409, description = "System role", body = ApiError, content_type = "application/problem+json")))]
pub async fn update_role(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<huxley_authz::roles::RoleInput>,
) -> ApiResult<Json<Role>> {
    authed.require_instance(permissions::ROLE_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let role = huxley_authz::roles::update(&mut tx, &authed.user.ctx, &authed.principal, id, &body)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(role))
}

/// Deletes a custom role that nobody holds.
#[utoipa::path(delete, path = "/api/v1/roles/{id}", tag = "users",
    params(("id" = Uuid, Path, description = "Role id")),
    responses((status = 204), (status = 409, description = "System role, or still assigned", body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_role(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    authed.require_instance(permissions::ROLE_MANAGE)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_authz::roles::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveParams {
    /// The organization to evaluate at. Defaults to the root.
    pub org_id: Option<Uuid>,
}

/// What a user may do at an organization, and why: each permission with the
/// grants (role, org, team) that give it.
#[utoipa::path(get, path = "/api/v1/users/{id}/effective-permissions", tag = "users",
    params(("id" = Uuid, Path, description = "User id"), EffectiveParams),
    responses((status = 200, body = Vec<huxley_authz::explain::PermissionExplanation>)))]
pub async fn effective_permissions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<EffectiveParams>,
) -> ApiResult<Json<Vec<huxley_authz::explain::PermissionExplanation>>> {
    authed.require_instance(permissions::USER_READ)?;
    authed.require_instance(permissions::ROLE_READ)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    huxley_auth::find_user(&mut tx, id)
        .await
        .map_err(map_auth)?
        .ok_or_else(ApiError::not_found)?;
    let org_id = match params.org_id {
        Some(org) => org,
        None => huxley_orgs::root(&mut tx)
            .await
            .map_err(db_err)?
            .map(|r| r.id)
            .ok_or_else(ApiError::not_found)?,
    };
    let list = huxley_authz::explain::explain(&mut tx, id, org_id)
        .await
        .map_err(map_authz)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(list))
}
