//! `/api/v1/auth`: sign in, sign out, current user, and session management.

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use huxley_auth::{
    AuthError, LoginOutcome, LoginSuccess, MfaMethod, PublicKeyCredential, SecondFactor, Session,
    User, UserStatus,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::context::ClientInfo;
use crate::passkey_routes::CeremonyView;
use crate::session::{self, CurrentUser};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/login", post(login))
        .route("/login/mfa", post(login_mfa))
        .route("/login/mfa/passkey", post(login_mfa_passkey_options))
        .route("/login/passkey/options", post(login_passkey_options))
        .route("/login/passkey", post(login_passkey))
        .route("/methods", get(methods))
        .route("/branding", get(staff_branding))
        .route("/custom.css", get(crate::custom_css::staff_custom_css))
        .route("/map-tiles", get(crate::crm_routes::map_tile_origin))
        .route("/password-reset", post(request_password_reset))
        .route("/password-reset/confirm", post(confirm_password_reset))
        .route("/email/verification", post(request_email_verification))
        .route("/email/verify", post(verify_email))
        .route("/logout", post(logout))
        .route("/me", get(me))
        .route("/password", post(change_password))
        .route("/sessions", get(list_sessions))
        .route("/sessions/{id}", delete(revoke_session))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub email: String,
    #[schema(format = Password)]
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    /// `active` or `disabled`.
    pub status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_login_at: Option<OffsetDateTime>,
    /// Has a second factor (authenticator app) set up.
    pub mfa_enabled: bool,
    /// `human` or `service` (a service account, which uses API tokens).
    pub kind: String,
    /// The user has proved they receive mail at `email`.
    pub email_verified: bool,
}

impl From<User> for UserView {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            email: user.email,
            display_name: user.display_name,
            status: match user.status {
                UserStatus::Active => "active",
                UserStatus::Disabled => "disabled",
            }
            .to_owned(),
            last_login_at: user.last_login_at,
            mfa_enabled: user.mfa_enabled,
            email_verified: user.email_verified,
            kind: match user.kind {
                huxley_auth::UserKind::Human => "human",
                huxley_auth::UserKind::Service => "service",
            }
            .to_owned(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    /// True for the session making this request.
    pub current: bool,
}

impl SessionView {
    fn new(session: Session, current_id: Uuid) -> Self {
        Self {
            current: session.id == current_id,
            id: session.id,
            created_at: session.created_at,
            last_seen_at: session.last_seen_at,
            expires_at: session.absolute_expires_at,
            ip: session.ip,
            user_agent: session.user_agent,
        }
    }
}

pub(crate) fn map_auth_error(error: AuthError) -> ApiError {
    match error {
        AuthError::InvalidMfaChallenge => ApiError::new(
            StatusCode::UNAUTHORIZED,
            "mfa-challenge-expired",
            "The sign-in attempt has expired",
        )
        .with_detail("Sign in again with your email and password."),
        AuthError::InvalidMfaCode => ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid-mfa-code",
            "Invalid authentication code",
        ),
        AuthError::MfaNotEnabled => ApiError::conflict("No passkey is set up."),
        AuthError::LastPasskey => ApiError::conflict(
            "This is your last passkey. Signing in with a password needs one: add another \
             passkey before removing this one.",
        ),
        AuthError::InvalidPasskey => ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid-passkey",
            "The passkey could not be verified",
        ),
        AuthError::InvalidCeremony => ApiError::validation()
            .with_field_error("/ceremony", "The passkey request expired. Try again."),
        AuthError::InvalidPasskeyName => {
            ApiError::validation().with_field_error("/name", "Enter a name of 1 to 100 characters.")
        }
        AuthError::PasskeyAlreadyRegistered => {
            ApiError::conflict("This passkey is already registered.")
        }
        AuthError::PasskeysNotConfigured => ApiError::unavailable(
            "Passkeys aren't configured on this server (auth.public_url is not set).",
        ),
        AuthError::WrongCurrentPassword => {
            ApiError::validation().with_field_error("/password", "The password is incorrect.")
        }
        AuthError::SignInTooOld => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "sign-in-too-old",
            "Sign in again",
        )
        .with_detail("Adding a passkey needs a sign-in from the last 5 minutes. Sign in again."),
        AuthError::SignInBeforeGrant => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "sign-in-before-grant",
            "Sign out and sign in again",
        )
        .with_detail(
            "An administrator has let you add a passkey without signing in again, but only from a \
             sign-in after they did. Sign out, sign in, and add the passkey then.",
        ),
        AuthError::InvalidEmailToken => ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid-link",
            "This link is invalid or has expired",
        )
        .with_detail("Links work once and expire. Ask for a new one."),
        AuthError::EmailNotConfigured => ApiError::unavailable(
            "Email isn't set up: set it up under Settings → Email (and auth.public_url must be set).",
        ),
        AuthError::InvalidCredentials => ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid-credentials",
            "Invalid email or password",
        ),
        AuthError::SessionNotFound | AuthError::PasskeyNotFound => ApiError::not_found(),
        AuthError::WeakPassword(e) => {
            ApiError::validation().with_field_error("/newPassword", e.to_string())
        }
        other => ApiError::internal(&other),
    }
}

/// Second-factor methods offered for a challenge.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum MfaMethodView {
    Passkey,
    RecoveryCode,
}

impl From<MfaMethod> for MfaMethodView {
    fn from(method: MfaMethod) -> Self {
        match method {
            MfaMethod::Passkey => Self::Passkey,
            MfaMethod::RecoveryCode => Self::RecoveryCode,
        }
    }
}

/// The result of a sign-in step.
#[derive(Debug, Serialize, ToSchema)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum LoginResponse {
    /// Signed in; the session cookie is set.
    SignedIn {
        user: UserView,
        /// Where to go next (single sign-on remembers it across the redirect).
        #[serde(skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    /// The password was right; finish with `POST /api/v1/auth/login/mfa`.
    #[serde(rename_all = "camelCase")]
    MfaRequired {
        /// Pass to `/login/mfa`. Valid for a few minutes and a few attempts.
        challenge: String,
        #[serde(with = "time::serde::rfc3339")]
        expires_at: OffsetDateTime,
        methods: Vec<MfaMethodView>,
    },
}

pub(crate) async fn rate_limit(
    state: &AppState,
    ctx: &huxley_core::RequestContext,
) -> ApiResult<()> {
    if let Some(ip) = ctx.ip
        && !state.login_limiter.check(ip).await
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many sign-in attempts",
        )
        .with_detail("Wait a minute and try again."));
    }
    Ok(())
}

pub(crate) fn signed_in(state: &AppState, success: LoginSuccess, next: Option<String>) -> Response {
    let cookie = session::set_cookie(
        &success.token,
        success.expires_at,
        state.config.cookie_secure,
    );
    (
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".parse().expect("valid")),
        ],
        Json(LoginResponse::SignedIn {
            user: success.user.into(),
            next,
        }),
    )
        .into_response()
}

/// Signs in with email and password. Sets the session cookie, or asks for a
/// second factor if the user has one.
#[utoipa::path(post, path = "/api/v1/auth/login", tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Signed in (session cookie set), or a second factor is required",
            body = LoginResponse),
        (status = 401, description = "Wrong email or password, or the account is disabled or locked",
            body = ApiError, content_type = "application/problem+json"),
        (status = 429, description = "Too many attempts from this address",
            body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn login(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(body): Json<LoginRequest>,
) -> ApiResult<Response> {
    rate_limit(&state, &ctx).await?;
    let outcome = state
        .auth
        .login(&ctx, &body.email, &body.password)
        .await
        .map_err(map_auth_error)?;
    Ok(match outcome {
        LoginOutcome::SignedIn(success) => signed_in(&state, success, None),
        LoginOutcome::MfaRequired(challenge) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(LoginResponse::MfaRequired {
                challenge: challenge.token,
                expires_at: challenge.expires_at,
                methods: challenge.methods.into_iter().map(Into::into).collect(),
            }),
        )
            .into_response(),
    })
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LoginMfaRequest {
    /// From the `mfaRequired` response.
    pub challenge: String,
    /// One of the user's recovery codes. Each works once.
    pub recovery_code: Option<String>,
    /// A passkey answer to `/login/mfa/passkey`.
    pub passkey: Option<PasskeyAnswer>,
}

/// The browser's answer to a passkey sign-in ceremony.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAnswer {
    pub ceremony: Uuid,
    /// `credential.toJSON()` from `navigator.credentials.get`.
    #[schema(value_type = Object)]
    pub credential: PublicKeyCredential,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MfaChallengeRequest {
    /// From the `mfaRequired` response.
    pub challenge: String,
}

/// Sign-in methods this server offers, for the sign-in page.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethodsView {
    /// Passkeys are configured (`auth.public_url` is set).
    pub passkeys: bool,
    /// "Forgot password" works (email and `auth.public_url` are configured).
    pub password_reset: bool,
}

/// Completes sign-in with a second factor. Send exactly one of `passkey` or
/// `recoveryCode`.
#[utoipa::path(post, path = "/api/v1/auth/login/mfa", tag = "auth",
    request_body = LoginMfaRequest,
    responses(
        (status = 200, description = "Signed in; session cookie set", body = LoginResponse),
        (status = 401, description = "Wrong code, or the challenge expired or ran out of attempts",
            body = ApiError, content_type = "application/problem+json"),
        (status = 429, description = "Too many attempts from this address",
            body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn login_mfa(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(body): Json<LoginMfaRequest>,
) -> ApiResult<Response> {
    rate_limit(&state, &ctx).await?;
    let factor = match (body.recovery_code.as_deref(), body.passkey.as_ref()) {
        (Some(code), None) => SecondFactor::RecoveryCode(code),
        (None, Some(answer)) => SecondFactor::Passkey {
            ceremony: answer.ceremony,
            credential: &answer.credential,
        },
        _ => {
            return Err(ApiError::validation().with_field_error(
                "/passkey",
                "Send exactly one of `passkey` or `recoveryCode`.",
            ));
        }
    };
    let success = state
        .auth
        .complete_mfa(&ctx, &body.challenge, factor)
        .await
        .map_err(map_auth_error)?;
    Ok(signed_in(&state, success, None))
}

/// Options for answering an MFA challenge with a passkey. Finish with
/// `POST /api/v1/auth/login/mfa` and a `passkey` answer.
#[utoipa::path(post, path = "/api/v1/auth/login/mfa/passkey", tag = "auth",
    request_body = MfaChallengeRequest,
    responses(
        (status = 200, body = CeremonyView),
        (status = 401, description = "The challenge expired", body = ApiError, content_type = "application/problem+json"),
        (status = 409, description = "The user has no passkeys", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn login_mfa_passkey_options(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(body): Json<MfaChallengeRequest>,
) -> ApiResult<Response> {
    rate_limit(&state, &ctx).await?;
    let ceremony = state
        .auth
        .begin_mfa_passkey(&body.challenge)
        .await
        .map_err(map_auth_error)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(CeremonyView::from(ceremony)),
    )
        .into_response())
}

/// Options for passwordless sign-in with a passkey.
#[utoipa::path(post, path = "/api/v1/auth/login/passkey/options", tag = "auth",
    responses(
        (status = 200, body = CeremonyView),
        (status = 503, description = "Passkeys aren't configured", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn login_passkey_options(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
) -> ApiResult<Response> {
    rate_limit(&state, &ctx).await?;
    let ceremony = state
        .auth
        .begin_passkey_login()
        .await
        .map_err(map_auth_error)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(CeremonyView::from(ceremony)),
    )
        .into_response())
}

/// Signs in with a passkey alone. A passkey verifies the user on the device,
/// so no second factor is asked for.
#[utoipa::path(post, path = "/api/v1/auth/login/passkey", tag = "auth",
    request_body = PasskeyAnswer,
    responses(
        (status = 200, description = "Signed in; session cookie set", body = LoginResponse),
        (status = 401, description = "The passkey could not be verified", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn login_passkey(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(body): Json<PasskeyAnswer>,
) -> ApiResult<Response> {
    rate_limit(&state, &ctx).await?;
    let success = state
        .auth
        .finish_passkey_login(&ctx, body.ceremony, &body.credential)
        .await
        .map_err(map_auth_error)?;
    Ok(signed_in(&state, success, None))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PasswordResetRequest {
    pub email: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmPasswordResetRequest {
    /// From the emailed link.
    pub token: String,
    #[schema(format = Password)]
    pub new_password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VerifyEmailRequest {
    /// From the emailed link.
    pub token: String,
}

/// Emails a password reset link if the address belongs to an account with a
/// password. Responds the same way whether or not it does.
#[utoipa::path(post, path = "/api/v1/auth/password-reset", tag = "auth",
    request_body = PasswordResetRequest,
    responses(
        (status = 202, description = "If the account exists and can reset, a link is on its way"),
        (status = 429, body = ApiError, content_type = "application/problem+json"),
        (status = 503, description = "Email isn't configured", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn request_password_reset(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(body): Json<PasswordResetRequest>,
) -> ApiResult<StatusCode> {
    rate_limit(&state, &ctx).await?;
    state
        .auth
        .request_password_reset(&ctx, &body.email)
        .await
        .map_err(map_auth_error)?;
    Ok(StatusCode::ACCEPTED)
}

/// Sets a new password with a reset or invitation link. Signs out every
/// session; sign in again afterwards.
#[utoipa::path(post, path = "/api/v1/auth/password-reset/confirm", tag = "auth",
    request_body = ConfirmPasswordResetRequest,
    responses(
        (status = 204, description = "Password set"),
        (status = 400, description = "Invalid or expired link", body = ApiError, content_type = "application/problem+json"),
        (status = 422, description = "Password too weak", body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn confirm_password_reset(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(body): Json<ConfirmPasswordResetRequest>,
) -> ApiResult<StatusCode> {
    rate_limit(&state, &ctx).await?;
    state
        .auth
        .reset_password(&ctx, &body.token, &body.new_password)
        .await
        .map_err(|e| match e {
            AuthError::WeakPassword(e) => {
                ApiError::validation().with_field_error("/newPassword", e.to_string())
            }
            other => map_auth_error(other),
        })?;
    Ok(StatusCode::NO_CONTENT)
}

/// Emails the signed-in user a link to verify their address.
#[utoipa::path(post, path = "/api/v1/auth/email/verification", tag = "auth",
    responses((status = 202), (status = 503, body = ApiError, content_type = "application/problem+json")))]
pub async fn request_email_verification(
    State(state): State<AppState>,
    user: CurrentUser,
) -> ApiResult<StatusCode> {
    state
        .auth
        .request_email_verification(&user.ctx, &user.auth.user)
        .await
        .map_err(map_auth_error)?;
    Ok(StatusCode::ACCEPTED)
}

/// Verifies an address with the emailed link. No session needed.
#[utoipa::path(post, path = "/api/v1/auth/email/verify", tag = "auth",
    request_body = VerifyEmailRequest,
    responses((status = 204), (status = 400, body = ApiError, content_type = "application/problem+json")))]
pub async fn verify_email(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(body): Json<VerifyEmailRequest>,
) -> ApiResult<StatusCode> {
    rate_limit(&state, &ctx).await?;
    state
        .auth
        .verify_email(&ctx, &body.token)
        .await
        .map_err(map_auth_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sign-in methods offered by this server.
#[utoipa::path(get, path = "/api/v1/auth/methods", tag = "auth",
    responses((status = 200, body = AuthMethodsView)))]
pub async fn methods(State(state): State<AppState>) -> Json<AuthMethodsView> {
    Json(AuthMethodsView {
        passkeys: state.auth.passkeys_enabled(),
        password_reset: state.auth.email_enabled(),
    })
}

/// How the staff app looks before anyone signs in: the platform name,
/// sign-in logo and favicon set at the root organization (each `null`
/// when unset: Huxley's own). Nothing else.
#[utoipa::path(get, path = "/api/v1/auth/branding", tag = "auth",
    responses((status = 200, body = huxley_orgs::settings::PlatformBranding)))]
pub async fn staff_branding(State(state): State<AppState>) -> ApiResult<Response> {
    let mut tx = huxley_db::begin_scoped(&state.db, &huxley_db::OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let branding = huxley_orgs::settings::platform_branding(&mut tx)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok((
        [(header::CACHE_CONTROL, "public, max-age=60")],
        Json(branding),
    )
        .into_response())
}

/// Signs out the current session and clears the cookie.
#[utoipa::path(post, path = "/api/v1/auth/logout", tag = "auth",
    responses((status = 204, description = "Signed out")))]
pub async fn logout(
    State(state): State<AppState>,
    headers: http::HeaderMap,
    user: Option<CurrentUser>,
) -> ApiResult<Response> {
    if let Some(user) = user {
        // Signing out while impersonating ends that too (ADR-144).
        if let Some(secret) = crate::impersonation_routes::token_from_headers(&headers) {
            crate::impersonation_routes::end_for(&state, &user, secret, "signed_out").await?;
        }
        state
            .auth
            .logout(&user.ctx, user.auth.session_id)
            .await
            .map_err(map_auth_error)?;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    headers.append(
        header::SET_COOKIE,
        session::clear_cookie(state.config.cookie_secure),
    );
    headers.append(
        header::SET_COOKIE,
        crate::impersonation_routes::clear_cookie(state.config.cookie_secure),
    );
    Ok(response)
}

/// The signed-in user.
#[utoipa::path(get, path = "/api/v1/auth/me", tag = "auth",
    responses(
        (status = 200, description = "The signed-in user", body = MeView),
        (status = 401, description = "Not signed in", body = ApiError,
            content_type = "application/problem+json"),
    ))]
pub async fn me(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<MeView>> {
    // Not the enforcing extractor: the app needs to learn that setup is
    // required, and this is how it finds out.
    let authed = Authed::load(user, &state).await?;
    let mut tx = huxley_db::begin_scoped(&state.db, &huxley_db::OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let active_modules = huxley_modules::states(&mut tx)
        .await
        .map_err(|e| ApiError::internal(&e))?
        .into_iter()
        .filter(|m| m.active)
        .map(|m| m.module.key)
        .collect();
    let setup = huxley_orgs::setup::state(&mut tx)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    let is_owner = authed.principal.is_owner();
    let sso_provider =
        if authed.user.auth.token.is_some() || authed.user.auth.impersonation.is_some() {
            None
        } else {
            state
                .auth
                .session_sso_provider(authed.user.auth.session_id)
                .await
                .map_err(map_auth_error)?
        };
    // Its display name, for messages about it.
    let sso_provider_name = match &sso_provider {
        None => None,
        Some(key) => {
            let mut tx = huxley_db::begin_scoped(&state.db, &huxley_db::OrgScope::System)
                .await
                .map_err(|e| ApiError::internal(&e))?;
            let buttons = huxley_sso::providers::buttons(&mut tx)
                .await
                .map_err(|e| ApiError::internal(&e))?;
            tx.commit().await.map_err(|e| ApiError::internal(&e))?;
            buttons.into_iter().find(|b| &b.key == key).map(|b| b.name)
        }
    };
    Ok(Json(MeView {
        setup_required: is_owner && !setup.is_complete(),
        active_modules,
        granted_permissions: authed.principal.granted_anywhere(),
        is_owner,
        mfa_setup_required: authed.mfa_setup_required(),
        password_session: authed.user.auth.session_local,
        sso_provider,
        sso_provider_name,
        impersonation: authed
            .user
            .auth
            .impersonation
            .as_ref()
            .map(crate::impersonation_routes::ImpersonationView::from),
        user: authed.user.auth.user.into(),
    }))
}

/// The signed-in user plus permission hints for the UI.
#[allow(clippy::struct_excessive_bools)] // independent facts about the session
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeView {
    #[serde(flatten)]
    pub user: UserView,
    /// Permissions granted at any organization. For deciding what to show;
    /// the API enforces permissions on every request regardless.
    pub granted_permissions: Vec<&'static str>,
    /// Holds the Owner role at the root organization.
    pub is_owner: bool,
    /// Feature modules that are enabled and released.
    pub active_modules: Vec<&'static str>,
    /// Policy requires a second factor and the user has none. Until they add
    /// one, every API call except profile and MFA setup returns
    /// `403 mfa-setup-required`.
    pub mfa_setup_required: bool,
    /// This session began with a password, rather than single sign-on or a
    /// passkey alone. Adding a passkey re-checks the password then; after a
    /// recent single sign-on it needn't.
    pub password_session: bool,
    /// The key of the identity provider this session signed in with, if it
    /// was single sign-on: where "Sign In Again" goes.
    pub sso_provider: Option<String>,
    /// That identity provider's name, while it's enabled.
    pub sso_provider_name: Option<String>,
    /// First-run setup isn't complete and this user (a root owner) is the
    /// one to do it: the app takes them to the setup wizard (ADR-119).
    pub setup_required: bool,
    /// Set while an administrator impersonates this user (ADR-144): who,
    /// why, and until when. The app shows a banner with a way to end it.
    pub impersonation: Option<crate::impersonation_routes::ImpersonationView>,
}

/// The signed-in user's active sessions.
#[utoipa::path(get, path = "/api/v1/auth/sessions", tag = "auth",
    responses((status = 200, description = "Active sessions, newest first", body = Vec<SessionView>)))]
pub async fn list_sessions(
    State(state): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<SessionView>>> {
    let sessions = state
        .auth
        .list_sessions(user.auth.user.id)
        .await
        .map_err(map_auth_error)?;
    Ok(Json(
        sessions
            .into_iter()
            .map(|s| SessionView::new(s, user.auth.session_id))
            .collect(),
    ))
}

/// Revokes one of the signed-in user's sessions, e.g. a lost device.
#[utoipa::path(delete, path = "/api/v1/auth/sessions/{id}", tag = "auth",
    params(("id" = Uuid, Path, description = "Session id")),
    responses(
        (status = 204, description = "Session revoked"),
        (status = 404, description = "No such session for this user", body = ApiError,
            content_type = "application/problem+json"),
    ))]
pub async fn revoke_session(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    state
        .auth
        .revoke_own_session(&user.ctx, user.auth.user.id, id)
        .await
        .map_err(map_auth_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    #[schema(format = Password)]
    pub current_password: String,
    #[schema(format = Password)]
    pub new_password: String,
}

/// Changes the signed-in user's password. Signs out all their other sessions.
#[utoipa::path(post, path = "/api/v1/auth/password", tag = "auth",
    request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "Password changed; other sessions signed out"),
        (status = 422, description = "Current password wrong or new password too weak",
            body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn change_password(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<ChangePasswordRequest>,
) -> ApiResult<StatusCode> {
    state
        .auth
        .change_password(
            &user.ctx,
            user.auth.user.id,
            user.auth.session_id,
            &body.current_password,
            &body.new_password,
        )
        .await
        .map_err(|e| match e {
            AuthError::WrongCurrentPassword => ApiError::validation()
                .with_field_error("/currentPassword", "The current password is incorrect."),
            other => map_auth_error(other),
        })?;
    Ok(StatusCode::NO_CONTENT)
}
