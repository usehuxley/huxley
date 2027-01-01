//! Authentication for Huxley (design doc §11.2).
//!
//! Local accounts (Argon2id passwords), server-side sessions with idle and
//! absolute timeouts, login lockout with backoff, and TOTP multi-factor
//! authentication with recovery codes ([`mfa`]), and passkeys ([`passkey`]).
//! OIDC and API tokens build on the same pieces.

pub mod api_tokens;
pub mod email_flows;
pub mod impersonation;
pub mod mfa;
pub mod oauth;
pub mod passkey;
pub mod passkey_grants;
pub mod password;
pub mod system_email;
pub mod token;
pub mod totp;

use huxley_core::{Actor, RequestContext};
use huxley_crypto::{Crypto, CryptoError};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{DbError, violated_constraint};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

pub use mfa::{MfaChallenge, MfaMethod, MfaStatus, SecondFactor};
pub use passkey::{Ceremony, PasskeyInfo, RegisteredPasskey};
pub use password::PasswordPolicyError;
pub use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential};

/// Authentication settings (`[auth]` in `huxley.toml`, or `HUXLEY_AUTH__*`).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AuthConfig {
    /// A session expires after this many minutes without activity.
    pub session_idle_minutes: i64,
    /// A session expires this many hours after login regardless of activity.
    pub session_absolute_hours: i64,
    /// Failed attempts before the account locks temporarily.
    pub lockout_threshold: i32,
    /// First lockout duration; doubles with each further failure.
    pub lockout_base_seconds: i64,
    /// Upper bound on a single lockout.
    pub lockout_max_seconds: i64,
    /// The staff web app's public URL as users' browsers see it, e.g.
    /// `https://huxley.example.com`. Passkeys are bound to its host name and
    /// are unavailable while this is unset.
    pub public_url: Option<String>,
    /// How long an impersonation lasts (ADR-144), 5 to 240 minutes. It
    /// isn't extended by activity.
    pub impersonation_minutes: i64,
    /// Tell staff members when someone impersonates them (a security
    /// notice in the app and by email).
    pub impersonation_notify: bool,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            session_idle_minutes: 8 * 60,
            session_absolute_hours: 7 * 24,
            lockout_threshold: 5,
            lockout_base_seconds: 60,
            lockout_max_seconds: 3600,
            public_url: None,
            impersonation_minutes: 30,
            impersonation_notify: true,
        }
    }
}

impl AuthConfig {
    /// Checks settings that can't be checked by deserializing alone.
    pub fn validate(&self) -> AuthResult<()> {
        passkey::relying_party(self).map(|_| ())
    }

    fn idle(&self) -> Duration {
        Duration::minutes(self.session_idle_minutes)
    }

    fn absolute(&self) -> Duration {
        Duration::hours(self.session_absolute_hours)
    }

    /// Lockout after the `failures`th consecutive failure, if any.
    fn lockout_for(&self, failures: i32) -> Option<Duration> {
        let over = failures - self.lockout_threshold;
        if over < 0 {
            return None;
        }
        let exponent = u32::try_from(over.min(20)).unwrap_or(20);
        let seconds = self
            .lockout_base_seconds
            .saturating_mul(1_i64 << exponent)
            .min(self.lockout_max_seconds);
        Some(Duration::seconds(seconds))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "user_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum UserStatus {
    Active,
    Disabled,
}

/// People sign in; service accounts only use API tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "user_kind", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum UserKind {
    Human,
    Service,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub status: UserStatus,
    pub last_login_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub kind: UserKind,
    /// The user proved they receive mail at `email` (a verification link, a
    /// password reset, or an identity provider vouching for it).
    pub email_verified: bool,
    /// Has a second factor: for staff, at least one passkey (ADR-124).
    pub mfa_enabled: bool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    pub created_at: OffsetDateTime,
    pub last_seen_at: Option<OffsetDateTime>,
    pub absolute_expires_at: OffsetDateTime,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

/// A validated session and its user.
#[derive(Debug, Clone)]
pub struct Authenticated {
    pub session_id: Uuid,
    pub user: User,
    /// The session's sign-in was multi-factor (a second factor, a passkey,
    /// or SSO the provider reported as MFA). Satisfies the MFA policy even
    /// for users with no Huxley second factor.
    pub session_mfa: bool,
    /// The session began with a password (ADR-124): a local sign-in, which
    /// needs a passkey whatever the MFA policy says.
    pub session_local: bool,
    /// Set when the request authenticated with an API token rather than a
    /// session; `session_id` is then the token's id.
    pub token: Option<api_tokens::TokenGrant>,
    /// Set while an administrator impersonates this user (ADR-144):
    /// `session_id` is then the administrator's session.
    pub impersonation: Option<impersonation::Active>,
}

/// The result of a correct password.
#[derive(Debug)]
pub enum LoginOutcome {
    /// Signed in: the user has no second factor.
    SignedIn(LoginSuccess),
    /// The user must complete [`AuthService::complete_mfa`] with this challenge.
    MfaRequired(MfaChallenge),
}

impl LoginOutcome {
    /// The session, if no second factor was required.
    pub fn into_session(self) -> Option<LoginSuccess> {
        match self {
            Self::SignedIn(success) => Some(success),
            Self::MfaRequired(_) => None,
        }
    }
}

/// A successful login. `token` must be sent to the client exactly once.
#[derive(Debug)]
pub struct LoginSuccess {
    pub user: User,
    pub session_id: Uuid,
    pub token: String,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// Wrong email or password, disabled, or locked. Deliberately one variant:
    /// responses must not reveal which.
    #[error("invalid email or password")]
    InvalidCredentials,
    #[error("an account with this email already exists")]
    EmailTaken,
    #[error("invalid email address")]
    InvalidEmail,
    #[error("invalid display name")]
    InvalidDisplayName,
    #[error(transparent)]
    WeakPassword(#[from] PasswordPolicyError),
    #[error("session not found")]
    SessionNotFound,
    #[error("user not found")]
    UserNotFound,
    #[error("current password is incorrect")]
    WrongCurrentPassword,
    /// A password-less change needs a recent single sign-on, and this
    /// session isn't one.
    #[error("sign in again to make this change")]
    SignInTooOld,
    /// An administrator's passkey grant (sc-299) is waiting, but only a
    /// session that began after it can use it.
    #[error("sign out and sign in again to use the passkey grant")]
    SignInBeforeGrant,
    /// A passkey grant is only for people who sign in with single sign-on
    /// alone (no password, an identity at a provider).
    #[error("{0}")]
    NotSsoOnly(&'static str),
    #[error("passkey grant not found")]
    PasskeyGrantNotFound,
    /// An impersonation's reason is missing, too short or too long.
    #[error("enter a reason of 5 to 500 characters")]
    InvalidReason,
    /// Unknown, expired, used up, or the account can no longer sign in.
    #[error("the sign-in attempt has expired; start again")]
    InvalidMfaChallenge,
    #[error("invalid authentication code")]
    InvalidMfaCode,
    #[error("no passkey is set up")]
    MfaNotEnabled,
    /// Removing it would leave a password sign-in with no second factor.
    #[error("this is your last passkey; add another before removing it")]
    LastPasskey,
    #[error("auth.public_url must be an absolute http(s) URL with a host name")]
    InvalidPublicUrl,
    #[error("passkeys are not configured: set auth.public_url")]
    PasskeysNotConfigured,
    #[error("the passkey could not be verified")]
    InvalidPasskey,
    #[error("the passkey request has expired; start again")]
    InvalidCeremony,
    #[error("invalid passkey name")]
    InvalidPasskeyName,
    #[error("this passkey is already registered")]
    PasskeyAlreadyRegistered,
    #[error("passkey not found")]
    PasskeyNotFound,
    #[error("the link is invalid or has expired")]
    InvalidEmailToken,
    #[error("email is not set up (Settings → Email), or auth.public_url isn't set")]
    EmailNotConfigured,
    #[error("this person has no password to reset")]
    NoPassword,
    #[error("a password reset was sent a moment ago")]
    ResetThrottled,
    #[error("invalid email settings: {0}")]
    InvalidEmailSettings(String),
    #[error("the email couldn't be sent: {0}")]
    SendFailed(String),
    #[error("invalid token name")]
    InvalidTokenName,
    #[error("invalid token expiry: {0}")]
    InvalidTokenExpiry(&'static str),
    #[error("token not found")]
    TokenNotFound,
    #[error("the instance has no root organization; run `huxley admin bootstrap`")]
    NoRootOrg,
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for AuthError {
    fn from(error: sqlx::Error) -> Self {
        match violated_constraint(&error) {
            Some("users_email_unique") => Self::EmailTaken,
            _ => Self::Db(DbError::Sqlx(error)),
        }
    }
}

pub type AuthResult<T> = Result<T, AuthError>;

/// Sessions are only "touched" (idle timeout extended) this often, to avoid a
/// write on every request.
const TOUCH_INTERVAL: Duration = Duration::seconds(60);

fn normalize_email(email: &str) -> AuthResult<String> {
    let email = email.trim();
    let valid = email.len() <= 320
        && !email.chars().any(char::is_whitespace)
        && email
            .split_once('@')
            .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'));
    if valid {
        Ok(email.to_owned())
    } else {
        Err(AuthError::InvalidEmail)
    }
}

pub(crate) fn normalize_display_name(name: &str) -> AuthResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 || name.chars().any(char::is_control) {
        return Err(AuthError::InvalidDisplayName);
    }
    Ok(name.to_owned())
}

// sqlx requires static SQL.
#[macro_export]
#[doc(hidden)]
macro_rules! select_user {
    ($rest:literal) => {
        concat!(
            "SELECT id, email, display_name, status, last_login_at, created_at, kind, \
                    email_verified_at IS NOT NULL AS email_verified, \
                    EXISTS (SELECT 1 FROM user_passkeys k WHERE k.user_id = users.id) AS mfa_enabled \
               FROM users ",
            $rest
        )
    };
}

/// Creates a local user with a password. Runs in the caller's transaction.
pub async fn create_user(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    email: &str,
    display_name: &str,
    password: &str,
) -> AuthResult<User> {
    let email = normalize_email(email)?;
    let display_name = normalize_display_name(display_name)?;
    password::validate(password)?;
    let hash = password::hash(password);

    let id = huxley_core::new_id();
    let user: User = sqlx::query_as(
        "INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3) \
         RETURNING id, email, display_name, status, last_login_at, created_at, kind, \
                   email_verified_at IS NOT NULL AS email_verified, false AS mfa_enabled",
    )
    .bind(id)
    .bind(&email)
    .bind(&display_name)
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query("INSERT INTO user_passwords (user_id, hash) VALUES ($1, $2)")
        .bind(id)
        .bind(&hash)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("user.created")
            .target("user", id)
            .details(json!({ "after": { "email": email, "displayName": display_name } })),
    )
    .await?;
    Ok(user)
}

/// Creates a user who signs in through an external identity provider and has
/// no password. Runs in the caller's transaction.
pub async fn create_external_user(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    email: &str,
    display_name: &str,
    provider: &str,
) -> AuthResult<User> {
    let email = normalize_email(email)?;
    let display_name = normalize_display_name(display_name).unwrap_or_else(|_| email.clone());
    let id = huxley_core::new_id();
    let user: User = sqlx::query_as(
        "INSERT INTO users (id, email, display_name, email_verified_at) VALUES ($1, $2, $3, now()) \
         RETURNING id, email, display_name, status, last_login_at, created_at, kind, \
                   email_verified_at IS NOT NULL AS email_verified, false AS mfa_enabled",
    )
    .bind(id)
    .bind(&email)
    .bind(&display_name)
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("user.created")
            .target("user", id)
            .details(json!({
                "after": { "email": email, "displayName": display_name },
                "provisionedBy": provider,
            })),
    )
    .await?;
    Ok(user)
}

/// Finds a user by email, case-insensitively.
pub async fn find_user_by_email(conn: &mut PgConnection, email: &str) -> AuthResult<Option<User>> {
    Ok(
        sqlx::query_as(select_user!("WHERE lower(email) = lower($1)"))
            .bind(email.trim())
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn find_user(conn: &mut PgConnection, id: Uuid) -> AuthResult<Option<User>> {
    Ok(sqlx::query_as(select_user!("WHERE id = $1"))
        .bind(id)
        .fetch_optional(conn)
        .await?)
}

/// The `ILIKE` pattern for a name or email containing `q` (`%` and `_` taken
/// literally).
fn contains(q: Option<&str>) -> Option<String> {
    q.map(str::trim).filter(|q| !q.is_empty()).map(|q| {
        let escaped = q
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        format!("%{escaped}%")
    })
}

/// What users can be sorted by.
pub const USER_SORTS: &[(&str, &str)] = &[
    ("displayName", "lower(display_name)"),
    ("email", "lower(email)"),
    ("status", "status"),
    ("lastLoginAt", "last_login_at"),
    ("createdAt", "created_at"),
];

/// A page of users in `order`, which must come from
/// `huxley_core::sort::order_by` with [`USER_SORTS`].
pub async fn sorted_users(
    conn: &mut PgConnection,
    order: &str,
    limit: u32,
    offset: i64,
    kind: Option<UserKind>,
    q: Option<&str>,
) -> AuthResult<Vec<User>> {
    let sql = format!(
        "{} ORDER BY {order} LIMIT $3 OFFSET $4",
        select_user!(
            "WHERE ($1::user_kind IS NULL OR kind = $1) \
               AND ($2::text IS NULL OR display_name ILIKE $2 OR email ILIKE $2)"
        )
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(kind)
        .bind(contains(q))
        .bind(i64::from(limit))
        .bind(offset.max(0))
        .fetch_all(conn)
        .await?)
}

/// How many users match.
pub async fn count_users(
    conn: &mut PgConnection,
    kind: Option<UserKind>,
    q: Option<&str>,
) -> AuthResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM users WHERE ($1::user_kind IS NULL OR kind = $1) \
            AND ($2::text IS NULL OR display_name ILIKE $2 OR email ILIKE $2)",
    )
    .bind(kind)
    .bind(contains(q))
    .fetch_one(conn)
    .await?)
}

/// Users ordered by creation (UUIDv7 ids sort by time), after `after` if given.
/// Returns up to `limit + 1` rows so the caller can tell whether more exist.
pub async fn list_users(
    conn: &mut PgConnection,
    after: Option<Uuid>,
    limit: u32,
    kind: Option<UserKind>,
    q: Option<&str>,
) -> AuthResult<Vec<User>> {
    let q = contains(q);
    Ok(sqlx::query_as(select_user!(
        "WHERE ($1::uuid IS NULL OR id > $1) AND ($3::user_kind IS NULL OR kind = $3) \
           AND ($4::text IS NULL OR display_name ILIKE $4 OR email ILIKE $4) \
         ORDER BY id LIMIT $2"
    ))
    .bind(after)
    .bind(i64::from(limit) + 1)
    .bind(kind)
    .bind(q)
    .fetch_all(conn)
    .await?)
}

/// Changes a user's display name and/or status. Disabling revokes every
/// session in the same transaction, so access ends immediately.
pub async fn update_user(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    display_name: Option<&str>,
    status: Option<UserStatus>,
) -> AuthResult<User> {
    let before = find_user(conn, id).await?.ok_or(AuthError::UserNotFound)?;
    let display_name = display_name.map(normalize_display_name).transpose()?;
    let user: User = sqlx::query_as(
        "UPDATE users SET display_name = coalesce($2, display_name), \
                status = coalesce($3, status), version = version + 1 \
          WHERE id = $1 \
         RETURNING id, email, display_name, status, last_login_at, created_at, kind, \
                   email_verified_at IS NOT NULL AS email_verified, \
                   EXISTS (SELECT 1 FROM user_passkeys k WHERE k.user_id = users.id) AS mfa_enabled",
    )
    .bind(id)
    .bind(display_name.as_deref())
    .bind(status)
    .fetch_one(&mut *conn)
    .await?;
    let mut revoked = 0;
    if before.status == UserStatus::Active && user.status == UserStatus::Disabled {
        revoked = sqlx::query(
            "UPDATE sessions SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(id)
        .execute(&mut *conn)
        .await?
        .rows_affected();
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("user.updated")
            .target("user", id)
            .details(json!({
                "before": { "displayName": before.display_name, "status": before.status },
                "after": { "displayName": user.display_name, "status": user.status },
                "sessionsRevoked": revoked,
            })),
    )
    .await?;
    Ok(user)
}

/// Authentication operations that own their transactions.
#[derive(Debug, Clone)]
pub struct AuthService {
    db: PgPool,
    config: AuthConfig,
    crypto: Crypto,
    /// The WebAuthn relying party, when `public_url` is set.
    webauthn: Option<std::sync::Arc<webauthn_rs::Webauthn>>,
    /// Sends password reset, invitation, and verification emails.
    mailer: huxley_email::Mailer,
    /// Where new email settings go once saved (ADR-121).
    live: Option<huxley_email::LiveMailer>,
    /// Marketing email's mailer (its own account, falling back to
    /// `mailer`; sc-337) and where its settings go once saved. None:
    /// `mailer`. Boxed in an `Arc` to keep the service small.
    marketing: Option<std::sync::Arc<(huxley_email::Mailer, huxley_email::LiveMailer)>>,
}

#[derive(sqlx::FromRow)]
struct LoginRow {
    id: Uuid,
    status: UserStatus,
    failed_login_count: i32,
    locked_until: Option<OffsetDateTime>,
    hash: Option<String>,
}

impl AuthService {
    /// Call [`AuthConfig::validate`] first: an invalid `public_url` here
    /// just leaves passkeys off.
    pub fn new(db: PgPool, config: AuthConfig, crypto: Crypto) -> Self {
        let webauthn = passkey::relying_party(&config)
            .ok()
            .flatten()
            .map(std::sync::Arc::new);
        Self {
            db,
            config,
            crypto,
            webauthn,
            mailer: huxley_email::Mailer::disabled(),
            live: None,
            marketing: None,
        }
    }

    /// Enables emails (password reset, invitations, verification).
    #[must_use]
    pub fn with_mailer(mut self, mailer: huxley_email::Mailer) -> Self {
        self.mailer = mailer;
        self
    }

    /// The mailer (disabled unless email is set up).
    pub fn mailer(&self) -> &huxley_email::Mailer {
        &self.mailer
    }

    /// Sends marketing email with `mailer` (its own account, falling back
    /// to the system mailer: [`huxley_email::Mailer::or`]), whose account
    /// `live` changes when it's saved (sc-337).
    #[must_use]
    pub fn with_marketing_mailer(
        mut self,
        mailer: huxley_email::Mailer,
        live: huxley_email::LiveMailer,
    ) -> Self {
        self.marketing = Some(std::sync::Arc::new((mailer, live)));
        self
    }

    /// What marketing email goes out through: its own account when one is
    /// set up, else the system mailer.
    pub fn marketing_mailer(&self) -> &huxley_email::Mailer {
        self.marketing.as_ref().map_or(&self.mailer, |m| &m.0)
    }

    pub fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// Verifies credentials and starts a session, or issues an MFA challenge
    /// if the user has a second factor.
    ///
    /// Every failure returns [`AuthError::InvalidCredentials`] and takes about
    /// the same time, whether the email is unknown, the password is wrong, or
    /// the account is disabled or locked.
    pub async fn login(
        &self,
        ctx: &RequestContext,
        email: &str,
        password: &str,
    ) -> AuthResult<LoginOutcome> {
        let email = email.trim();
        let mut tx = self.db.begin().await?;
        let row: Option<LoginRow> = sqlx::query_as(
            "SELECT u.id, u.status, u.failed_login_count, u.locked_until, p.hash \
               FROM users u LEFT JOIN user_passwords p ON p.user_id = u.id \
              WHERE lower(u.email) = lower($1) AND u.kind = 'human' \
              FOR UPDATE OF u",
        )
        .bind(email)
        .fetch_optional(&mut *tx)
        .await?;

        let Some(row) = row else {
            password::verify_dummy(password);
            self.audit_failure(&mut tx, ctx, None, email, "unknown_user")
                .await?;
            tx.commit().await?;
            return Err(AuthError::InvalidCredentials);
        };

        let now = OffsetDateTime::now_utc();
        let password_ok = if let Some(hash) = &row.hash {
            password::verify(password, hash)
        } else {
            password::verify_dummy(password);
            false
        };

        let reason = if row.status == UserStatus::Disabled {
            Some("disabled")
        } else if row.locked_until.is_some_and(|until| until > now) {
            Some("locked")
        } else if !password_ok {
            Some("bad_password")
        } else {
            None
        };

        if let Some(reason) = reason {
            self.record_failure(&mut tx, ctx, &row, email, reason, now)
                .await?;
            tx.commit().await?;
            return Err(AuthError::InvalidCredentials);
        }

        // The failure counter is left alone until the second factor succeeds,
        // so wrong codes and wrong passwords share one lockout budget.
        if mfa::has_mfa(&mut tx, row.id).await? {
            let challenge = self.issue_challenge(&mut tx, ctx, row.id, now).await?;
            tx.commit().await?;
            return Ok(LoginOutcome::MfaRequired(challenge));
        }

        let success = self
            .finish_login(&mut tx, ctx, row.id, now, "password", false)
            .await?;
        tx.commit().await?;
        Ok(LoginOutcome::SignedIn(success))
    }

    /// Starts a session for a user an external identity provider vouched for
    /// (SSO), inside the caller's transaction. Disabled users are refused.
    /// `mfa` says whether the provider's sign-in counts as multi-factor.
    pub async fn start_external_session(
        &self,
        conn: &mut PgConnection,
        ctx: &RequestContext,
        user_id: Uuid,
        method: &str,
        mfa: bool,
    ) -> AuthResult<LoginSuccess> {
        let (status,): (UserStatus,) =
            sqlx::query_as("SELECT status FROM users WHERE id = $1 FOR UPDATE")
                .bind(user_id)
                .fetch_optional(&mut *conn)
                .await?
                .ok_or(AuthError::UserNotFound)?;
        if status == UserStatus::Disabled {
            return Err(AuthError::InvalidCredentials);
        }
        self.finish_login(conn, ctx, user_id, OffsetDateTime::now_utc(), method, mfa)
            .await
    }

    /// The database pool, for services built on top of authentication.
    pub fn db(&self) -> &PgPool {
        &self.db
    }

    /// The configured public URL of the staff app, if any.
    pub fn public_url(&self) -> Option<&str> {
        self.config.public_url.as_deref()
    }

    /// Starts a session and loads the user, inside the caller's transaction.
    async fn finish_login(
        &self,
        conn: &mut PgConnection,
        ctx: &RequestContext,
        user_id: Uuid,
        now: OffsetDateTime,
        method: &str,
        mfa: bool,
    ) -> AuthResult<LoginSuccess> {
        let (session_id, token, expires_at) = self
            .start_session(conn, ctx, user_id, now, method, mfa)
            .await?;
        let user = find_user(conn, user_id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;
        Ok(LoginSuccess {
            user,
            session_id,
            token,
            expires_at,
        })
    }

    /// Records a failed attempt. Only wrong passwords count toward lockout, so
    /// a locked account's lock isn't extended forever by repeated attempts.
    async fn record_failure(
        &self,
        conn: &mut PgConnection,
        ctx: &RequestContext,
        row: &LoginRow,
        email: &str,
        reason: &str,
        now: OffsetDateTime,
    ) -> AuthResult<()> {
        if reason == "bad_password" {
            self.count_failure(conn, ctx, row.id, row.failed_login_count, now)
                .await?;
        }
        self.audit_failure(conn, ctx, Some(row.id), email, reason)
            .await
    }

    /// Adds one to the user's consecutive failures and locks the account once
    /// the threshold is reached.
    async fn count_failure(
        &self,
        conn: &mut PgConnection,
        ctx: &RequestContext,
        user_id: Uuid,
        failures_before: i32,
        now: OffsetDateTime,
    ) -> AuthResult<()> {
        let failures = failures_before + 1;
        let locked_until = self.config.lockout_for(failures).map(|d| now + d);
        sqlx::query(
            "UPDATE users SET failed_login_count = $2, \
             locked_until = coalesce($3, locked_until) WHERE id = $1",
        )
        .bind(user_id)
        .bind(failures)
        .bind(locked_until)
        .execute(&mut *conn)
        .await?;
        if let Some(until) = locked_until {
            audit::record(
                conn,
                &ctx.clone().with_actor(Actor::Anonymous),
                AuditRecord::new("auth.account_locked")
                    .target("user", user_id)
                    .details(json!({ "failures": failures, "until": until.unix_timestamp() })),
            )
            .await?;
        }
        Ok(())
    }

    /// Resets failure counters and creates a session. Returns (id, token, expiry).
    async fn start_session(
        &self,
        conn: &mut PgConnection,
        ctx: &RequestContext,
        user_id: Uuid,
        now: OffsetDateTime,
        method: &str,
        mfa: bool,
    ) -> AuthResult<(Uuid, String, OffsetDateTime)> {
        sqlx::query(
            "UPDATE users SET failed_login_count = 0, locked_until = NULL, last_login_at = now() \
             WHERE id = $1",
        )
        .bind(user_id)
        .execute(&mut *conn)
        .await?;

        let token = token::generate(token::SESSION_PREFIX);
        let session_id = huxley_core::new_id();
        let absolute_expires_at = now + self.config.absolute();
        let idle_expires_at = (now + self.config.idle()).min(absolute_expires_at);
        sqlx::query(
            "INSERT INTO sessions \
                (id, user_id, token_hash, idle_expires_at, absolute_expires_at, ip, user_agent, \
                 auth_method, mfa) \
             VALUES ($1, $2, $3, $4, $5, $6::inet, $7, $8, $9)",
        )
        .bind(session_id)
        .bind(user_id)
        .bind(&token.hash)
        .bind(idle_expires_at)
        .bind(absolute_expires_at)
        .bind(ctx.ip.map(|ip| ip.to_string()))
        .bind(ctx.user_agent_truncated())
        .bind(method)
        .bind(mfa)
        .execute(&mut *conn)
        .await?;

        audit::record(
            conn,
            &ctx.clone().with_actor(Actor::User(user_id)),
            AuditRecord::new("auth.login_succeeded")
                .target("session", session_id)
                .details(json!({ "method": method, "mfa": mfa })),
        )
        .await?;
        Ok((session_id, token.secret, absolute_expires_at))
    }

    async fn audit_failure(
        &self,
        conn: &mut PgConnection,
        ctx: &RequestContext,
        user_id: Option<Uuid>,
        email: &str,
        reason: &str,
    ) -> AuthResult<()> {
        let mut record = AuditRecord::new("auth.login_failed").details(json!({
            "reason": reason,
            // Truncated so an attacker can't stuff arbitrary data into the log.
            "email": email.chars().take(320).collect::<String>(),
        }));
        if let Some(id) = user_id {
            record = record.target("user", id);
        }
        audit::record(conn, &ctx.clone().with_actor(Actor::Anonymous), record).await?;
        Ok(())
    }

    /// Resolves a session token to its user, extending the idle timeout.
    /// Returns `None` for unknown, expired, or revoked sessions and disabled users.
    pub async fn authenticate(&self, secret: &str) -> AuthResult<Option<Authenticated>> {
        if !token::looks_valid(secret, token::SESSION_PREFIX) {
            return Ok(None);
        }
        let hash = token::hash(secret);
        let row: Option<(
            Uuid,
            Uuid,
            Option<OffsetDateTime>,
            OffsetDateTime,
            bool,
            bool,
        )> = sqlx::query_as(
            "SELECT s.id, s.user_id, s.last_seen_at, s.absolute_expires_at, s.mfa, \
                        coalesce(s.auth_method LIKE 'password%', false) \
               FROM sessions s JOIN users u ON u.id = s.user_id \
              WHERE s.token_hash = $1 AND s.revoked_at IS NULL \
                AND s.idle_expires_at > now() AND s.absolute_expires_at > now() \
                AND u.status = 'active'",
        )
        .bind(&hash)
        .fetch_optional(&self.db)
        .await?;
        let Some((
            session_id,
            user_id,
            last_seen_at,
            absolute_expires_at,
            session_mfa,
            session_local,
        )) = row
        else {
            return Ok(None);
        };

        let now = OffsetDateTime::now_utc();
        if last_seen_at.is_none_or(|seen| now - seen > TOUCH_INTERVAL) {
            let idle_expires_at = (now + self.config.idle()).min(absolute_expires_at);
            sqlx::query(
                "UPDATE sessions SET last_seen_at = $2, idle_expires_at = $3 WHERE id = $1",
            )
            .bind(session_id)
            .bind(now)
            .bind(idle_expires_at)
            .execute(&self.db)
            .await?;
        }

        let mut conn = self.db.acquire().await?;
        Ok(find_user(&mut conn, user_id)
            .await?
            .map(|user| Authenticated {
                session_id,
                user,
                session_mfa,
                session_local,
                token: None,
                impersonation: None,
            }))
    }

    /// Ends the current session.
    pub async fn logout(&self, ctx: &RequestContext, session_id: Uuid) -> AuthResult<()> {
        self.revoke(ctx, session_id, "auth.logout").await
    }

    /// Changes the user's password after checking the current one. Every
    /// other session of the user is revoked; `keep_session` stays signed in.
    pub async fn change_password(
        &self,
        ctx: &RequestContext,
        user_id: Uuid,
        keep_session: Uuid,
        current: &str,
        new: &str,
    ) -> AuthResult<()> {
        password::validate(new)?;
        let mut tx = self.db.begin().await?;
        if !verify_password(&mut tx, user_id, current).await? {
            audit::record(
                &mut tx,
                ctx,
                AuditRecord::new("auth.password_change_failed").target("user", user_id),
            )
            .await?;
            tx.commit().await?;
            return Err(AuthError::WrongCurrentPassword);
        }
        sqlx::query(
            "INSERT INTO user_passwords (user_id, hash) VALUES ($1, $2) \
             ON CONFLICT (user_id) DO UPDATE SET hash = excluded.hash, updated_at = now()",
        )
        .bind(user_id)
        .bind(password::hash(new))
        .execute(&mut *tx)
        .await?;
        let revoked = sqlx::query(
            "UPDATE sessions SET revoked_at = now() \
             WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL",
        )
        .bind(user_id)
        .bind(keep_session)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new("auth.password_changed")
                .target("user", user_id)
                .details(json!({ "otherSessionsRevoked": revoked })),
        )
        .await?;
        notify_security(
            &mut tx,
            user_id,
            huxley_notify::kinds::PASSWORD_CHANGED,
            "Your password was changed",
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The user's active sessions, newest first.
    pub async fn list_sessions(&self, user_id: Uuid) -> AuthResult<Vec<Session>> {
        Ok(sqlx::query_as(
            "SELECT id, user_id, created_at, last_seen_at, absolute_expires_at, \
                    host(ip) AS ip, user_agent \
               FROM sessions \
              WHERE user_id = $1 AND revoked_at IS NULL \
                AND idle_expires_at > now() AND absolute_expires_at > now() \
              ORDER BY created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.db)
        .await?)
    }

    /// Revokes one of the user's own sessions (e.g. "sign out that device").
    pub async fn revoke_own_session(
        &self,
        ctx: &RequestContext,
        user_id: Uuid,
        session_id: Uuid,
    ) -> AuthResult<()> {
        let owner: Option<(Uuid,)> =
            sqlx::query_as("SELECT user_id FROM sessions WHERE id = $1 AND revoked_at IS NULL")
                .bind(session_id)
                .fetch_optional(&self.db)
                .await?;
        match owner {
            Some((owner,)) if owner == user_id => {
                self.revoke(ctx, session_id, "auth.session_revoked").await
            }
            _ => Err(AuthError::SessionNotFound),
        }
    }

    async fn revoke(&self, ctx: &RequestContext, session_id: Uuid, action: &str) -> AuthResult<()> {
        let mut tx = self.db.begin().await?;
        sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new(action).target("session", session_id),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// Tells a user about a change to their account's security, in their
/// notifications and by email. Runs in the caller's transaction.
pub(crate) async fn notify_security(
    conn: &mut PgConnection,
    user_id: Uuid,
    kind: &'static str,
    title: &str,
) -> AuthResult<()> {
    huxley_notify::notify(
        conn,
        huxley_notify::Notice {
            user_id,
            kind,
            title,
            body: "If this wasn't you, reset your password and tell your Huxley administrator straight away.",
            link: Some("/profile"),
        },
    )
    .await
    .map_err(|e| match e {
        huxley_notify::NotifyError::Db(e) => AuthError::Db(DbError::Sqlx(e)),
        other => AuthError::Db(DbError::Sqlx(sqlx::Error::Protocol(other.to_string()))),
    })?;
    Ok(())
}

/// Checks a signed-in user's password (re-authentication before sensitive
/// changes). Locks the password row until the transaction ends.
async fn verify_password(
    conn: &mut PgConnection,
    user_id: Uuid,
    candidate: &str,
) -> AuthResult<bool> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT hash FROM user_passwords WHERE user_id = $1 FOR UPDATE")
            .bind(user_id)
            .fetch_optional(conn)
            .await?;
    if let Some((hash,)) = &row {
        Ok(password::verify(candidate, hash))
    } else {
        password::verify_dummy(candidate);
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockout_backs_off_exponentially_and_caps() {
        let config = AuthConfig::default();
        assert_eq!(config.lockout_for(4), None);
        assert_eq!(config.lockout_for(5), Some(Duration::seconds(60)));
        assert_eq!(config.lockout_for(6), Some(Duration::seconds(120)));
        assert_eq!(config.lockout_for(7), Some(Duration::seconds(240)));
        assert_eq!(config.lockout_for(50), Some(Duration::seconds(3600)));
    }

    #[test]
    fn emails_are_validated() {
        assert_eq!(
            normalize_email("  a@example.com ").unwrap(),
            "a@example.com"
        );
        assert!(normalize_email("no-at-sign").is_err());
        assert!(normalize_email("@example.com").is_err());
        assert!(normalize_email("a@localhost").is_err());
        assert!(normalize_email("a b@example.com").is_err());
    }

    #[test]
    fn display_names_are_validated() {
        assert_eq!(normalize_display_name(" Ada ").unwrap(), "Ada");
        assert!(normalize_display_name("").is_err());
        assert!(normalize_display_name("a\nb").is_err());
    }
}
