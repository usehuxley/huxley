//! `/api/v1/impersonation`: acting as a staff member, or opening the client
//! portal as a client's contact (sc-318, ADR-144).
//!
//! Starting one takes `user:impersonate` (staff) or `portal:impersonate`
//! (portal contacts), a reason, and a fresh passkey check, from a session
//! (never an API token) that isn't impersonating already. A staff member
//! may be impersonated only when every one of their roles is at an
//! organization where the administrator holds `user:impersonate`, and they
//! hold nothing the administrator doesn't. Owners, service accounts,
//! disabled people and yourself, never.
//!
//! While impersonating, requests run as the person, with the audit log
//! naming the administrator as the actor ([`huxley_core::Impersonation`]),
//! and what's in [`blocked`] is refused.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_auth::impersonation::{self, Target};
use huxley_auth::{AuthError, PublicKeyCredential, User, UserKind, UserStatus};
use huxley_authz::{Principal, permissions};
use huxley_core::Impersonation;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth_routes::map_auth_error;
use crate::authz::Authed;
use crate::passkey_routes::CeremonyView;
use crate::session::CurrentUser;
use crate::{ApiError, ApiResult, AppState};

/// The staff impersonation cookie: works only beside the administrator's
/// own session cookie.
pub const COOKIE_NAME: &str = "hx_impersonation";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/impersonation/options", post(options))
        .route("/impersonation", post(start))
        .route("/impersonation/end", post(end))
        .route("/impersonation/candidates", get(candidates))
        .route("/impersonation/active", get(active))
        .route("/impersonation/{id}/end", post(force_end))
}

/// Whom to impersonate: exactly one.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImpersonationTarget {
    /// A staff member.
    pub user_id: Option<Uuid>,
    /// A client contact's portal account.
    pub portal_account_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartImpersonationRequest {
    pub user_id: Option<Uuid>,
    pub portal_account_id: Option<Uuid>,
    /// Why: kept in the audit log. 5 to 500 characters.
    pub reason: String,
    /// From `POST /api/v1/impersonation/options`.
    pub ceremony: Uuid,
    /// `credential.toJSON()` from `navigator.credentials.get`.
    #[schema(value_type = Object)]
    pub credential: PublicKeyCredential,
}

/// A started impersonation.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartedImpersonation {
    pub id: Uuid,
    /// Whom it's for.
    pub name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// Portal contacts: open this (once, within 2 minutes) to see the
    /// portal as them. Staff: the impersonation cookie is set instead.
    pub portal_url: Option<String>,
}

/// The impersonation a session is in, for the banner.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImpersonationView {
    pub id: Uuid,
    /// The administrator.
    pub admin_id: Uuid,
    pub admin_name: String,
    pub admin_email: String,
    pub reason: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

impl From<&impersonation::Active> for ImpersonationView {
    fn from(a: &impersonation::Active) -> Self {
        Self {
            id: a.id,
            admin_id: a.admin_id,
            admin_name: a.admin_name.clone(),
            admin_email: a.admin_email.clone(),
            reason: a.reason.clone(),
            started_at: a.started_at,
            expires_at: a.expires_at,
        }
    }
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

fn refused(detail: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "impersonation-refused",
        "You can't impersonate them",
    )
    .with_detail(detail)
}

/// 401 for a request in an impersonation that's over (ended, expired, or
/// no longer allowed): the app drops the cookie and goes back to the
/// administrator's own session.
pub fn ended_error() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "impersonation-ended",
        "The impersonation has ended",
    )
    .with_detail("You're back in your own session.")
}

/// The impersonation cookie's token, if sent.
pub fn token_from_headers(headers: &http::HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE_NAME)
        .map(|(_, value)| value)
        .filter(|v| !v.is_empty())
}

fn set_cookie(secret: &str, expires_at: OffsetDateTime, secure: bool) -> HeaderValue {
    let max_age = (expires_at - OffsetDateTime::now_utc())
        .whole_seconds()
        .max(0);
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={secret}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax{secure}"
    ))
    .expect("valid header characters")
}

/// `Set-Cookie` that drops the impersonation cookie.
pub fn clear_cookie(secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{secure}"
    ))
    .expect("valid header characters")
}

/// Paths (under `/api/v1`) where a session's impersonation cookie is set
/// aside: they end it, so they run as the administrator.
pub fn ends_impersonation(path: &str) -> bool {
    matches!(path, "/api/v1/auth/logout" | "/api/v1/impersonation/end")
}

fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// What an impersonating administrator can't do as the person (ADR-144),
/// with the reason shown. Checked on every request before its handler;
/// `path` is the full path, e.g. `/api/v1/auth/passkeys`.
///
/// - anything about the person's own sign-in: password, passkeys, MFA,
///   sessions, email, API tokens, connected apps and OAuth consent;
/// - access administration: users, roles, teams, service accounts and
///   security settings;
/// - secrets, whatever the method: the credential vault, a connection's
///   event endpoint (its URL carries a token) and dev git sources (their
///   webhook tokens);
/// - any change whose path has a secret-like word as a segment or part of
///   one (`secret`, `token`, `reveal`, `key`, `credential`, `password`,
///   `passkey`, `mfa`, `enrollment`, …), wherever it lives: new secret
///   routes are blocked without being listed;
/// - things a person attests to themselves: approvals and decisions
///   (anything named `approv…`), standing approvals, signing, the Huxley
///   Agent (whose approvals are signed with the person's own passkey), and
///   confirming script runs;
/// - starting another impersonation.
pub fn blocked(method: &Method, path: &str) -> Option<&'static str> {
    let path = path.strip_prefix("/api/v1").unwrap_or(path);
    let under = |prefix: &str| {
        path == prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    if under("/impersonation") {
        return Some("You can't start another impersonation while impersonating.");
    }
    // Reading these shows secrets, so they're closed for any method.
    if under("/vault") || under("/dev/git-sources") || reveals_hook_token(path) {
        return Some("Secrets and credentials aren't available while impersonating.");
    }
    if is_safe(method) {
        return None;
    }
    if under("/auth") || under("/oauth") {
        return Some(
            "Their password, passkeys, sessions, email and tokens can't be changed while impersonating.",
        );
    }
    if under("/users")
        || under("/role-assignments")
        || under("/roles")
        || under("/teams")
        || under("/service-accounts")
        || under("/security")
    {
        return Some("People, roles and security settings can't be changed while impersonating.");
    }
    if under("/agents")
        || under("/sign/mine")
        || path.contains("/approv")
        || path.contains("/standing")
        || path.contains("/decision")
        || path.ends_with("/run/confirm")
    {
        return Some(
            "Approvals, signatures and other decisions are theirs to make: they can't be made while impersonating.",
        );
    }
    if names_a_secret(path) {
        return Some("Secrets and credentials can't be revealed or changed while impersonating.");
    }
    None
}

/// Words that mark a route as handling secrets or sign-in factors.
const SECRET_WORDS: &[&str] = &[
    "secret",
    "secrets",
    "token",
    "tokens",
    "reveal",
    "reveals",
    "key",
    "keys",
    "credential",
    "credentials",
    "password",
    "passwords",
    "passkey",
    "passkeys",
    "mfa",
    "totp",
    "enrollment",
    "enrollments",
];

/// Whether a segment of `path`, or a `-`/`_`/`.`-separated word of one,
/// is a [`SECRET_WORDS`] word. Whole words only, so `/keyboards` or
/// `/monkeys` don't count.
pub fn names_a_secret(path: &str) -> bool {
    path.split('/')
        .flat_map(|segment| segment.split(['-', '_', '.']))
        .any(|word| SECRET_WORDS.contains(&word.to_ascii_lowercase().as_str()))
}

/// `/connections/{id}/event-endpoint`: its URL carries the hook token.
fn reveals_hook_token(path: &str) -> bool {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    matches!(parts.as_slice(), ["connections", _, "event-endpoint", ..])
}

/// What a staff member viewing the portal as a contact can't do (ADR-144):
/// anything but reading, apart from leaving. `path` is the full path.
pub fn portal_blocked(method: &Method, path: &str) -> Option<&'static str> {
    if is_safe(method) || path.ends_with("/auth/logout") {
        None
    } else {
        Some(
            "Viewing the portal as a contact is read-only: nothing can be changed or sent as them.",
        )
    }
}

/// 403 for a blocked request.
pub fn blocked_error(reason: &str) -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "impersonation-blocked",
        "Not while impersonating",
    )
    .with_detail(reason)
}

/// Why `admin` may not impersonate the staff member `target`, if they may
/// not.
pub fn user_refusal(admin: &Principal, target: &User, theirs: &Principal) -> Option<String> {
    if target.id == admin.user_id {
        return Some("You can't impersonate yourself.".into());
    }
    if target.kind == UserKind::Service {
        return Some("Service accounts can't be impersonated: they don't sign in.".into());
    }
    if target.status != UserStatus::Active {
        return Some("They're disabled.".into());
    }
    if theirs.has_owner_role() {
        return Some("Owners can't be impersonated.".into());
    }
    let in_scope = if theirs.grants.is_empty() {
        admin.can_instance(permissions::USER_IMPERSONATE)
    } else {
        theirs
            .grants
            .iter()
            .all(|g| admin.can_at_path(permissions::USER_IMPERSONATE, &g.org_path))
    };
    if !in_scope {
        return Some(format!(
            "They have roles at organizations where you don't hold {}.",
            permissions::USER_IMPERSONATE
        ));
    }
    let missing = admin.lacks_for(theirs);
    if !missing.is_empty() {
        return Some(format!(
            "They hold permissions you don't, where they hold them: {}.",
            missing.join(", ")
        ));
    }
    None
}

/// The staff member `admin` may impersonate, or why not.
async fn check_user(state: &AppState, admin: &Authed, id: Uuid) -> ApiResult<User> {
    if !admin
        .principal
        .granted_anywhere()
        .contains(&permissions::USER_IMPERSONATE)
    {
        return Err(ApiError::forbidden());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let user = huxley_auth::find_user(&mut tx, id)
        .await
        .map_err(map_auth_error)?
        .ok_or_else(ApiError::not_found)?;
    let theirs = huxley_authz::load_principal(&mut tx, id)
        .await
        .map_err(crate::authz::map_authz)?;
    tx.commit().await.map_err(db_err)?;
    match user_refusal(&admin.principal, &user, &theirs) {
        Some(reason) => Err(refused(reason)),
        None => Ok(user),
    }
}

/// A portal account `admin` may open the portal as: (id, company, name).
async fn check_portal(
    state: &AppState,
    admin: &Authed,
    id: Uuid,
) -> ApiResult<(Uuid, Uuid, String)> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let found: Option<(Uuid, String, String, bool)> = sqlx::query_as(
        "SELECT a.org_id, a.status, btrim(c.first_name || ' ' || c.last_name), \
                c.archived_at IS NULL \
           FROM portal_accounts a JOIN crm_contacts c ON c.id = a.contact_id WHERE a.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let (org, status, name, current) = found.ok_or_else(ApiError::not_found)?;
    admin
        .require_at(state, permissions::PORTAL_IMPERSONATE, org)
        .await?;
    crate::module_routes::require_module_at(state, huxley_portal::MODULE, org).await?;
    if status != "active" || !current {
        return Err(refused(
            "Only active portal accounts can be opened: they haven't signed in yet, or their access is off.",
        ));
    }
    Ok((id, org, name))
}

/// The administrator: a real session of their own, not impersonating.
fn own_session(authed: &Authed) -> ApiResult<()> {
    if authed.user.auth.token.is_some() {
        return Err(refused(
            "Impersonating needs a signed-in session and your passkey, not an API token.",
        ));
    }
    if authed.user.auth.impersonation.is_some() {
        return Err(blocked_error(
            "You can't start another impersonation while impersonating.",
        ));
    }
    Ok(())
}

fn target_of(user_id: Option<Uuid>, portal_account_id: Option<Uuid>) -> ApiResult<Uuid> {
    match (user_id, portal_account_id) {
        (Some(id), None) | (None, Some(id)) => Ok(id),
        _ => Err(ApiError::validation()
            .with_field_error("/userId", "Give a userId or a portalAccountId.")),
    }
}

fn map_start_error(e: AuthError) -> ApiError {
    match e {
        AuthError::InvalidReason => ApiError::validation().with_field_error(
            "/reason",
            "Say why, in 5 to 500 characters. It's kept in the audit log.",
        ),
        AuthError::MfaNotEnabled => {
            ApiError::conflict("Impersonating needs your passkey: add one from your profile first.")
        }
        other => map_auth_error(other),
    }
}

/// Starts the passkey check for impersonating someone, after checking you
/// may. Answer it with `POST /api/v1/impersonation`.
#[utoipa::path(post, path = "/api/v1/impersonation/options", tag = "auth",
    operation_id = "impersonation_options",
    request_body = ImpersonationTarget,
    responses(
        (status = 200, body = CeremonyView),
        (status = 403, description = "Not allowed, or `impersonation-refused` with why", body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "You have no passkey", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn options(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ImpersonationTarget>,
) -> ApiResult<Json<CeremonyView>> {
    own_session(&authed)?;
    let id = target_of(body.user_id, body.portal_account_id)?;
    if body.user_id.is_some() {
        check_user(&state, &authed, id).await?;
    } else {
        check_portal(&state, &authed, id).await?;
    }
    let ceremony = state
        .auth
        .begin_passkey_check(authed.user.auth.user.id)
        .await
        .map_err(map_start_error)?;
    Ok(Json(ceremony.into()))
}

/// Starts impersonating, with the passkey check's answer and a reason. For
/// a staff member it sets the impersonation cookie (`hx_impersonation`),
/// which works beside your session cookie: requests run as them until you
/// end it (`POST /api/v1/impersonation/end`), sign out, or it expires. For
/// a portal contact it returns `portalUrl`: open it to see the portal as
/// them (read-only).
#[utoipa::path(post, path = "/api/v1/impersonation", tag = "auth",
    operation_id = "start_impersonation",
    request_body = StartImpersonationRequest,
    responses(
        (status = 201, body = StartedImpersonation),
        (status = 401, description = "The passkey didn't verify", body = ApiError, content_type = "application/problem+json"),
        (status = 403, description = "Not allowed, or `impersonation-refused` with why", body = ApiError, content_type = "application/problem+json"),
        (status = 422, description = "No reason", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn start(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<StartImpersonationRequest>,
) -> ApiResult<Response> {
    own_session(&authed)?;
    let id = target_of(body.user_id, body.portal_account_id)?;
    if impersonation::normalize_reason(&body.reason).is_none() {
        return Err(map_start_error(AuthError::InvalidReason));
    }
    let (target, name, portal_base) = if body.user_id.is_some() {
        let user = check_user(&state, &authed, id).await?;
        (Target::User(user.id), user.display_name, None)
    } else {
        let (account_id, org_id, name) = check_portal(&state, &authed, id).await?;
        let base = crate::portal_routes::portal_url_for(&state, account_id)
            .await
            .ok_or_else(|| {
                ApiError::unavailable(
                    "The portal's address isn't set: set a portal domain, or http.portal_public_url.",
                )
            })?;
        (
            Target::PortalAccount { account_id, org_id },
            name,
            Some(base),
        )
    };
    let started = state
        .auth
        .start_impersonation(
            &authed.user.ctx,
            &authed.user.auth,
            target,
            &body.reason,
            body.ceremony,
            &body.credential,
        )
        .await
        .map_err(map_start_error)?;
    let view = StartedImpersonation {
        id: started.id,
        name,
        expires_at: started.expires_at,
        portal_url: portal_base.as_ref().map(|base| {
            format!(
                "{}/auth/impersonate?token={}",
                base.trim_end_matches('/'),
                started.secret
            )
        }),
    };
    let mut response = (StatusCode::CREATED, Json(view)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if portal_base.is_none() {
        headers.insert(
            header::SET_COOKIE,
            set_cookie(
                &started.secret,
                started.expires_at,
                state.config.cookie_secure,
            ),
        );
    }
    Ok(response)
}

/// Ends the session's impersonation and drops its cookie: back to your own
/// session. Does nothing when there's none.
#[utoipa::path(post, path = "/api/v1/impersonation/end", tag = "auth",
    operation_id = "end_impersonation",
    responses((status = 204, description = "Ended (or there was none)")))]
pub async fn end(
    State(state): State<AppState>,
    headers: http::HeaderMap,
    user: Option<CurrentUser>,
) -> ApiResult<Response> {
    if let (Some(user), Some(secret)) = (user, token_from_headers(&headers)) {
        end_for(&state, &user, secret, "ended").await?;
    }
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, clear_cookie(state.config.cookie_secure))],
    )
        .into_response())
}

/// Ends the impersonation `secret` of `admin`'s session, if it's going.
pub(crate) async fn end_for(
    state: &AppState,
    admin: &CurrentUser,
    secret: &str,
    reason: &str,
) -> ApiResult<()> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM impersonations \
          WHERE token_hash = $1 AND admin_session_id = $2 AND admin_user_id = $3",
    )
    .bind(huxley_auth::token::hash(secret))
    .bind(admin.auth.session_id)
    .bind(admin.auth.user.id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    if let Some(id) = id {
        impersonation::end_in(&mut tx, &admin.ctx, id, reason, None)
            .await
            .map_err(map_auth_error)?;
    }
    tx.commit().await.map_err(db_err)
}

/// How many people the picker shows.
const CANDIDATES_SHOWN: usize = 25;
/// How many people it looks through to find them.
const CANDIDATES_SCANNED: u32 = 200;

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct CandidateParams {
    /// A name or email containing this.
    pub q: Option<String>,
}

/// A staff member you may impersonate.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImpersonationCandidate {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
}

/// Staff members you may impersonate (sc-329): the picker for
/// administrators who hold `user:impersonate` without `user:read`. Only
/// people the rules allow (ADR-144) are listed, so it shows no one you
/// couldn't already see as. Up to 25, by name; search to narrow.
#[utoipa::path(get, path = "/api/v1/impersonation/candidates", tag = "auth",
    operation_id = "impersonation_candidates",
    params(CandidateParams),
    responses(
        (status = 200, body = [ImpersonationCandidate]),
        (status = 403, description = "You don't hold `user:impersonate` anywhere", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn candidates(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<CandidateParams>,
) -> ApiResult<Json<Vec<ImpersonationCandidate>>> {
    if !authed
        .principal
        .granted_anywhere()
        .contains(&permissions::USER_IMPERSONATE)
    {
        return Err(ApiError::forbidden());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut users = huxley_auth::list_users(
        &mut tx,
        None,
        CANDIDATES_SCANNED,
        Some(UserKind::Human),
        params.q.as_deref(),
    )
    .await
    .map_err(map_auth_error)?;
    users.retain(|u| u.status == UserStatus::Active && u.id != authed.principal.user_id);
    users.sort_by_cached_key(|u| u.display_name.to_lowercase());
    let mut found = Vec::new();
    for user in users {
        let theirs = huxley_authz::load_principal(&mut tx, user.id)
            .await
            .map_err(crate::authz::map_authz)?;
        if user_refusal(&authed.principal, &user, &theirs).is_none() {
            found.push(ImpersonationCandidate {
                id: user.id,
                display_name: user.display_name,
                email: user.email,
            });
            if found.len() == CANDIDATES_SHOWN {
                break;
            }
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Json(found))
}

/// An impersonation that's going on.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ActiveImpersonation {
    pub id: Uuid,
    /// Who started it.
    pub admin_id: Uuid,
    pub admin_name: String,
    /// `user` (a staff member) or `portal_account` (a client's contact).
    pub target_type: String,
    pub target_id: Uuid,
    pub target_name: Option<String>,
    /// The contact's company (portal).
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
    pub reason: String,
    /// Portal: whether its one-time link has been opened.
    pub portal_opened: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

/// The impersonations going on now.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActiveImpersonations {
    pub items: Vec<ActiveImpersonation>,
    /// Everyone's (you hold `impersonation:manage`), or only yours.
    pub everyone: bool,
}

const ACTIVE_SELECT: &str = "SELECT i.id, i.admin_user_id AS admin_id, a.display_name AS admin_name, \
        CASE WHEN i.target_user_id IS NULL THEN 'portal_account' ELSE 'user' END AS target_type, \
        coalesce(i.target_user_id, i.target_portal_account_id) AS target_id, \
        coalesce(t.display_name, NULLIF(btrim(c.first_name || ' ' || c.last_name), '')) AS target_name, \
        i.org_id, o.name AS org_name, i.reason, i.link_used_at IS NOT NULL AS portal_opened, \
        i.started_at, i.expires_at \
   FROM impersonations i JOIN users a ON a.id = i.admin_user_id \
   LEFT JOIN users t ON t.id = i.target_user_id \
   LEFT JOIN portal_accounts pa ON pa.id = i.target_portal_account_id \
   LEFT JOIN crm_contacts c ON c.id = pa.contact_id \
   LEFT JOIN organizations o ON o.id = i.org_id \
  WHERE i.ended_at IS NULL AND i.expires_at > now() \
    AND NOT (i.target_portal_account_id IS NOT NULL AND i.link_used_at IS NULL \
             AND i.link_expires_at <= now())";

/// Whether `authed` may see and end everyone's impersonations, or only
/// their own (they may impersonate someone). Neither: 403.
fn active_scope(authed: &Authed) -> ApiResult<bool> {
    if authed
        .principal
        .can_instance(permissions::IMPERSONATION_MANAGE)
    {
        return Ok(true);
    }
    let granted = authed.principal.granted_anywhere();
    if granted.contains(&permissions::USER_IMPERSONATE)
        || granted.contains(&permissions::PORTAL_IMPERSONATE)
    {
        Ok(false)
    } else {
        Err(ApiError::forbidden())
    }
}

/// The impersonations going on now (sc-329): everyone's with
/// `impersonation:manage`, else your own (with `user:impersonate` or
/// `portal:impersonate`). Newest first.
#[utoipa::path(get, path = "/api/v1/impersonation/active", tag = "auth",
    operation_id = "list_active_impersonations",
    responses(
        (status = 200, body = ActiveImpersonations),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn active(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<ActiveImpersonations>> {
    let everyone = active_scope(&authed)?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let items: Vec<ActiveImpersonation> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ACTIVE_SELECT} AND ($1::uuid IS NULL OR i.admin_user_id = $1) \
          ORDER BY i.started_at DESC LIMIT 200"
    )))
    .bind((!everyone).then_some(authed.principal.user_id))
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(ActiveImpersonations { items, everyone }))
}

/// Ends an impersonation now, from outside it (sc-329): anyone's with
/// `impersonation:manage` (recorded as forced, by you), or one of your own
/// from another session or tab. The administrator's next request finds it
/// over, and a portal session it opened stops working. Ending one that's
/// already over does nothing.
#[utoipa::path(post, path = "/api/v1/impersonation/{id}/end", tag = "auth",
    operation_id = "force_end_impersonation",
    params(("id" = Uuid, Path)),
    responses(
        (status = 204, description = "Ended (or it was over)"),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 404, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn force_end(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let everyone = active_scope(&authed)?;
    let me = authed.principal.user_id;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let admin: Option<Uuid> =
        sqlx::query_scalar("SELECT admin_user_id FROM impersonations WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    let admin = admin
        .filter(|a| everyone || *a == me)
        .ok_or_else(ApiError::not_found)?;
    if admin == me {
        impersonation::end_in(&mut tx, &authed.user.ctx, id, "ended", None).await
    } else {
        impersonation::force_end_in(&mut tx, &authed.user.ctx, id, me).await
    }
    .map_err(map_auth_error)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Turns the administrator's request into the impersonated person's, when
/// it carries the impersonation cookie: re-checks the administrator may
/// still impersonate them, refuses what's [`blocked`], and records each
/// change made. `path` is the request's full path.
pub(crate) async fn apply(
    state: &AppState,
    admin: CurrentUser,
    secret: &str,
    method: &Method,
    path: &str,
) -> ApiResult<CurrentUser> {
    let target = state
        .auth
        .authenticate_impersonation(&admin.ctx, &admin.auth, secret)
        .await
        .map_err(map_auth_error)?
        .ok_or_else(ended_error)?;
    let active = target
        .impersonation
        .clone()
        .ok_or_else(|| ApiError::internal(&"an impersonation without its record"))?;
    // Still allowed? Roles may have changed since it started.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mine = huxley_authz::load_principal(&mut tx, admin.auth.user.id)
        .await
        .map_err(crate::authz::map_authz)?;
    let theirs = huxley_authz::load_principal(&mut tx, target.user.id)
        .await
        .map_err(crate::authz::map_authz)?;
    tx.commit().await.map_err(db_err)?;
    if let Some(reason) = user_refusal(&mine, &target.user, &theirs) {
        tracing::info!(impersonation = %active.id, %reason, "impersonation no longer allowed");
        state
            .auth
            .end_impersonation(&admin.ctx, active.id, "revoked")
            .await
            .map_err(map_auth_error)?;
        return Err(ended_error());
    }
    if let Some(reason) = blocked(method, path) {
        return Err(blocked_error(reason));
    }
    let mut ctx = admin
        .ctx
        .clone()
        .with_actor(huxley_core::Actor::User(target.user.id));
    ctx.impersonation = Some(Impersonation {
        id: active.id,
        by: admin.auth.user.id,
        subject_type: "user",
        subject_id: target.user.id,
    });
    if !is_safe(method) {
        // Every change made, whether or not its handler audits it.
        let mut tx = begin_scoped(&state.db, &OrgScope::System)
            .await
            .map_err(db_err)?;
        audit::record(
            &mut tx,
            &ctx,
            AuditRecord::new("impersonation.request")
                .target("user", target.user.id)
                .details(json!({ "method": method.as_str(), "path": path })),
        )
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
    }
    Ok(CurrentUser { auth: target, ctx })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_sign_in_secrets_attestations_and_nesting() {
        let post = Method::POST;
        for path in [
            "/api/v1/auth/password",
            "/api/v1/auth/passkeys/options",
            "/api/v1/auth/mfa/recovery-codes",
            "/api/v1/auth/tokens",
            "/api/v1/auth/sessions/abc",
            "/api/v1/auth/email/verification",
            "/api/v1/oauth/consent",
            "/api/v1/users/abc/passkey-grants",
            "/api/v1/role-assignments",
            "/api/v1/service-accounts",
            "/api/v1/vault/items/abc/reveal",
            "/api/v1/approvals/abc/decision",
            "/api/v1/expense-reports/abc/approve",
            "/api/v1/agents/approvers/enrol",
            "/api/v1/sign/mine/abc/open",
            "/api/v1/scripts/abc/run/confirm",
            "/api/v1/workflows/abc/standing",
        ] {
            assert!(blocked(&post, path).is_some(), "{path}");
        }
        assert!(blocked(&Method::DELETE, "/api/v1/auth/passkeys/abc").is_some());
        assert!(blocked(&Method::GET, "/api/v1/impersonation/options").is_some());
        // Nor the picker, the active list or ending someone else's.
        assert!(blocked(&Method::GET, "/api/v1/impersonation/candidates").is_some());
        assert!(blocked(&Method::GET, "/api/v1/impersonation/active").is_some());
        assert!(blocked(&post, "/api/v1/impersonation/abc/end").is_some());
        assert!(blocked(&post, "/api/v1/impersonation").is_some());
    }

    #[test]
    fn lets_ordinary_work_and_reading_through() {
        assert_eq!(blocked(&Method::GET, "/api/v1/auth/passkeys"), None);
        assert_eq!(blocked(&Method::POST, "/api/v1/tickets"), None);
        assert_eq!(blocked(&Method::PATCH, "/api/v1/tickets/abc"), None);
        assert_eq!(
            blocked(&Method::POST, "/api/v1/authors"),
            None,
            "a prefix isn't a path"
        );
        assert_eq!(blocked(&Method::POST, "/api/v1/usersettings"), None);
    }

    #[test]
    fn secret_words_match_whole_words_only() {
        for path in [
            "/api/v1/connections/abc/event-endpoint/secret",
            "/api/v1/dev/git-sources/abc/secret",
            "/api/v1/portal-accounts/abc/mfa-reset",
            "/api/v1/runners/enrollments",
            "/api/v1/things/abc/api_keys",
            "/api/v1/x/credentials.json",
        ] {
            assert!(names_a_secret(path), "{path}");
            assert!(blocked(&Method::POST, path).is_some(), "{path}");
        }
        for path in ["/api/v1/keyboards", "/api/v1/monkeys", "/api/v1/tokenizer"] {
            assert!(!names_a_secret(path), "{path}");
        }
        // Secret-revealing reads are closed too.
        for path in [
            "/api/v1/vault/items/abc",
            "/api/v1/dev/git-sources",
            "/api/v1/connections/abc/event-endpoint",
        ] {
            assert!(blocked(&Method::GET, path).is_some(), "{path}");
        }
        assert_eq!(blocked(&Method::GET, "/api/v1/connections/abc"), None);
    }

    /// Operations a staff member may still use while impersonating although
    /// their path or operation id has a secret-like word. Each needs a
    /// reason; anything new that matches fails the test below until it's
    /// blocked or listed here.
    const SECRET_LOOKING_BUT_SAFE: &[(&str, &str, &str)] = &[
        // Reads that list or describe, never return a secret value.
        (
            "get",
            "/api/v1/auth/passkeys",
            "names and dates of passkeys",
        ),
        ("get", "/api/v1/auth/mfa", "whether MFA is on"),
        (
            "get",
            "/api/v1/auth/tokens",
            "token names and prefixes only",
        ),
        (
            "get",
            "/api/v1/agents/tokens",
            "token names and prefixes only",
        ),
        (
            "get",
            "/api/v1/agents/bindings",
            "which secret, not its value",
        ),
        (
            "get",
            "/api/v1/agents/bindings/{id}",
            "which secret, not its value",
        ),
        ("get", "/api/v1/security/mfa-policy", "who must use MFA"),
        (
            "get",
            "/api/v1/discovery/snmp-credentials",
            "SNMP vault items' names and settings, never their secrets",
        ),
        (
            "get",
            "/api/v1/service-accounts/{id}/tokens",
            "token names and prefixes only",
        ),
        (
            "get",
            "/api/v1/users/{id}/passkey-grants",
            "who may add a passkey, not a credential",
        ),
        // Secret links (ADR-148): the link's state and who opened it. The
        // secret is never there: Huxley keeps only ciphertext (and never
        // returns it to staff), the token only as a hash, and the key is
        // in the link's fragment. Making, expiring and deleting are blocked.
        (
            "get",
            "/api/v1/secret-links",
            "link states only, never the secret, token or ciphertext",
        ),
        (
            "get",
            "/api/v1/secret-links/{id}",
            "a link's state and opens, never the secret, token or ciphertext",
        ),
        (
            "get",
            "/api/v1/secret-links/settings",
            "defaults and limits",
        ),
        // Secret requests (sc-325): a request's state, never what was
        // sent (only a reveal, a blocked POST, returns that).
        (
            "get",
            "/api/v1/secret-requests",
            "request states only, never what was sent",
        ),
        (
            "get",
            "/api/v1/secret-requests/{id}",
            "a request's state, never what was sent",
        ),
        ("get", "/api/portal/v1/me/mfa", "whether MFA is on"),
        (
            "get",
            "/api/portal/v1/me/mfa/passkeys",
            "names and dates of passkeys",
        ),
    ];

    /// Every operation in the OpenAPI document whose path or operation id
    /// names a secret or a sign-in factor is blocked while impersonating
    /// (staff or portal), unless listed in [`SECRET_LOOKING_BUT_SAFE`].
    /// Public operations (no session, so no impersonation) don't count.
    #[test]
    fn every_secret_route_in_the_api_is_blocked() {
        use utoipa::OpenApi as _;
        let doc = serde_json::to_value(crate::openapi::ApiDoc::openapi()).unwrap();
        let mut missed = Vec::new();
        for (path, item) in doc["paths"].as_object().unwrap() {
            // Path parameters are values, not words: `/{key}` isn't a key.
            let literal: String = path
                .split('/')
                .filter(|s| !s.starts_with('{'))
                .collect::<Vec<_>>()
                .join("/");
            let concrete: String = path
                .split('/')
                .map(|s| if s.starts_with('{') { "x" } else { s })
                .collect::<Vec<_>>()
                .join("/");
            for (verb, op) in item.as_object().unwrap() {
                let Ok(method) = verb.to_ascii_uppercase().parse::<Method>() else {
                    continue;
                };
                if op["security"].as_array().is_some_and(Vec::is_empty) {
                    continue;
                }
                let id = op["operationId"].as_str().unwrap_or_default();
                if !names_a_secret(&literal) && !names_a_secret(&id.replace('_', "/")) {
                    continue;
                }
                if SECRET_LOOKING_BUT_SAFE
                    .iter()
                    .any(|(v, p, _)| v == verb && p == path)
                {
                    continue;
                }
                let stopped = if path.starts_with("/api/portal/") {
                    portal_blocked(&method, &concrete).is_some()
                } else {
                    blocked(&method, &concrete).is_some()
                };
                if !stopped {
                    missed.push(format!("{} {path} ({id})", verb.to_ascii_uppercase()));
                }
            }
        }
        for (verb, path, _) in SECRET_LOOKING_BUT_SAFE {
            if doc["paths"][*path][*verb].is_null() {
                missed.push(format!("listed as safe but not in the API: {verb} {path}"));
            }
        }
        assert!(
            missed.is_empty(),
            "allowed while impersonating: block these in `blocked` or list them, \
             with a reason, in SECRET_LOOKING_BUT_SAFE:\n{}",
            missed.join("\n")
        );
    }

    #[test]
    fn secret_links_are_read_only_while_impersonating() {
        for (method, path) in [
            (Method::POST, "/api/v1/secret-links"),
            (Method::POST, "/api/v1/secret-links/x/expire"),
            (Method::DELETE, "/api/v1/secret-links/x"),
            (Method::PUT, "/api/v1/secret-links/settings"),
        ] {
            assert!(blocked(&method, path).is_some(), "{method} {path}");
        }
        assert_eq!(blocked(&Method::GET, "/api/v1/secret-links/x"), None);
        // Requests: reading their state, yes; revealing or saving, no.
        for path in [
            "/api/v1/secret-requests",
            "/api/v1/secret-requests/x/reveal",
            "/api/v1/secret-requests/x/save",
            "/api/v1/secret-requests/x/close",
        ] {
            assert!(blocked(&Method::POST, path).is_some(), "{path}");
        }
        assert_eq!(blocked(&Method::GET, "/api/v1/secret-requests/x"), None);
        assert!(portal_blocked(&Method::POST, "/api/portal/v1/secret-requests/x").is_some());
        // Opening a link uses up a view on the contact's behalf.
        assert!(portal_blocked(&Method::POST, "/api/portal/v1/secret-links/x/open").is_some());
        assert_eq!(
            portal_blocked(&Method::GET, "/api/portal/v1/secret-links/x"),
            None
        );
    }

    #[test]
    fn ending_paths_are_set_aside() {
        assert!(ends_impersonation("/api/v1/auth/logout"));
        assert!(ends_impersonation("/api/v1/impersonation/end"));
        assert!(!ends_impersonation("/api/v1/impersonation"));
    }
}
