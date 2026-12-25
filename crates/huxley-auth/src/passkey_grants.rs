//! One-time passkey grants (sc-299, ADR-124). Adding a passkey without a
//! password needs "Sign In Again" at the identity provider, which needs the
//! provider to send `auth_time`. For a provider that never does, an
//! administrator can let one named person who signs in only with single
//! sign-on add one passkey without it.
//!
//! A grant:
//! - lasts [`GRANT_TTL`] and adds at most one passkey (it's used up when the
//!   passkey is saved);
//! - works only from a single sign-on session that began after it was
//!   issued, so a session taken earlier can't use it;
//! - only stands in for "Sign In Again" when adding a passkey. It signs
//!   nobody in, and changes nothing else;
//! - is audited when issued, used and revoked, and the person is told.
//!
//! Issuing one revokes any other still waiting for the same person.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{AuthError, AuthResult};

/// How long a grant lasts.
pub const GRANT_TTL: Duration = Duration::minutes(30);

/// A grant, for the person's admin page.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyGrant {
    pub id: Uuid,
    pub issued_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub used_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
}

impl PasskeyGrant {
    /// Not used, revoked or expired.
    #[must_use]
    pub fn is_active(&self, now: OffsetDateTime) -> bool {
        self.used_at.is_none() && self.revoked_at.is_none() && self.expires_at > now
    }
}

const SELECT: &str = "SELECT g.id, u.display_name AS issued_by_name, g.created_at, g.expires_at, \
    g.used_at, g.revoked_at FROM passkey_grants g LEFT JOIN users u ON u.id = g.issued_by";

/// Why `user_id` can't have a grant, if they can't: they're not an active
/// person, they have a password (they confirm with it instead), or they
/// have no single sign-on identity.
pub async fn ineligible(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> AuthResult<Option<&'static str>> {
    let row: Option<(bool, bool, bool)> = sqlx::query_as(
        "SELECT u.status = 'active' AND u.kind = 'human', \
                EXISTS (SELECT 1 FROM user_passwords p WHERE p.user_id = u.id), \
                EXISTS (SELECT 1 FROM user_identities i WHERE i.user_id = u.id) \
           FROM users u WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(conn)
    .await?;
    let Some((person, password, sso)) = row else {
        return Err(AuthError::UserNotFound);
    };
    Ok(if !person {
        Some("Only an active person can be given a passkey grant.")
    } else if password {
        Some("This person has a password: they confirm with it to add a passkey.")
    } else if !sso {
        Some("This person doesn't sign in with single sign-on.")
    } else {
        None
    })
}

/// Someone who signs in only with single sign-on, at one provider (sc-309).
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SsoOnlyPerson {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    /// When the grant they're waiting on expires, if one is.
    #[serde(with = "time::serde::rfc3339::option")]
    pub grant_expires_at: Option<OffsetDateTime>,
}

/// The most people [`sso_only_at`] lists.
pub const SSO_ONLY_LIMIT: i64 = 100;

/// The active people with an identity at `provider_id` and no password
/// (those a grant is for), by name: at most [`SSO_ONLY_LIMIT`], and how
/// many there are.
pub async fn sso_only_at(
    conn: &mut PgConnection,
    provider_id: Uuid,
) -> AuthResult<(Vec<SsoOnlyPerson>, i64)> {
    const WHERE: &str = "FROM users u \
        WHERE u.status = 'active' AND u.kind = 'human' \
          AND EXISTS (SELECT 1 FROM user_identities i WHERE i.user_id = u.id AND i.provider_id = $1) \
          AND NOT EXISTS (SELECT 1 FROM user_passwords p WHERE p.user_id = u.id)";
    let people: Vec<SsoOnlyPerson> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT u.id, u.display_name, u.email, \
                (SELECT max(g.expires_at) FROM passkey_grants g \
                  WHERE g.user_id = u.id AND g.used_at IS NULL AND g.revoked_at IS NULL \
                    AND g.expires_at > now()) AS grant_expires_at \
           {WHERE} ORDER BY lower(u.display_name), u.id LIMIT $2"
    )))
    .bind(provider_id)
    .bind(SSO_ONLY_LIMIT)
    .fetch_all(&mut *conn)
    .await?;
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) {WHERE}")))
        .bind(provider_id)
        .fetch_one(conn)
        .await?;
    Ok((people, total))
}

/// Lets `user_id` add one passkey without signing in again, for
/// [`GRANT_TTL`]. Revokes any other grant still waiting for them.
pub async fn issue(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user_id: Uuid,
) -> AuthResult<PasskeyGrant> {
    if let Some(reason) = ineligible(&mut *conn, user_id).await? {
        return Err(AuthError::NotSsoOnly(reason));
    }
    sqlx::query(
        "UPDATE passkey_grants SET revoked_at = now() \
          WHERE user_id = $1 AND used_at IS NULL AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO passkey_grants (id, user_id, issued_by, expires_at) \
         VALUES ($1, $2, $3, now() + make_interval(secs => $4))",
    )
    .bind(id)
    .bind(user_id)
    .bind(ctx.actor.id())
    .bind(GRANT_TTL.as_seconds_f64())
    .execute(&mut *conn)
    .await?;
    let grant = get(&mut *conn, user_id, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("auth.passkey_grant_issued")
            .target("user", user_id)
            .details(json!({ "grant": id, "expiresAt": grant.expires_at.unix_timestamp() })),
    )
    .await?;
    crate::notify_security(
        conn,
        user_id,
        huxley_notify::kinds::MFA_CHANGED,
        "An administrator let you add a passkey without signing in again",
    )
    .await?;
    Ok(grant)
}

async fn get(conn: &mut PgConnection, user_id: Uuid, id: Uuid) -> AuthResult<PasskeyGrant> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE g.id = $1 AND g.user_id = $2"
    )))
    .bind(id)
    .bind(user_id)
    .fetch_optional(conn)
    .await?
    .ok_or(AuthError::PasskeyGrantNotFound)
}

/// `user_id`'s latest grants, newest first.
pub async fn list(conn: &mut PgConnection, user_id: Uuid) -> AuthResult<Vec<PasskeyGrant>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE g.user_id = $1 ORDER BY g.created_at DESC LIMIT 5"
    )))
    .bind(user_id)
    .fetch_all(conn)
    .await?)
}

/// Revokes a grant that's still waiting.
pub async fn revoke(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user_id: Uuid,
    id: Uuid,
) -> AuthResult<()> {
    let revoked = sqlx::query(
        "UPDATE passkey_grants SET revoked_at = now() \
          WHERE id = $1 AND user_id = $2 AND used_at IS NULL AND revoked_at IS NULL",
    )
    .bind(id)
    .bind(user_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if revoked == 0 {
        return Err(AuthError::PasskeyGrantNotFound);
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("auth.passkey_grant_revoked")
            .target("user", user_id)
            .details(json!({ "grant": id })),
    )
    .await?;
    Ok(())
}

/// The grant `session_id` (a single sign-on session of `user_id`) may use
/// to add a passkey, if any. A grant issued after the session began gives
/// [`AuthError::SignInBeforeGrant`]: sign in again (plainly; no `auth_time`
/// needed) to use it.
pub(crate) async fn usable(
    conn: &mut PgConnection,
    user_id: Uuid,
    session_id: Uuid,
) -> AuthResult<Option<Uuid>> {
    let row: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT g.id, s.created_at >= g.created_at FROM passkey_grants g \
           JOIN sessions s ON s.id = $2 AND s.user_id = g.user_id AND s.revoked_at IS NULL \
                          AND NOT coalesce(s.auth_method LIKE 'password%', false) \
          WHERE g.user_id = $1 AND g.used_at IS NULL AND g.revoked_at IS NULL AND g.expires_at > now() \
          ORDER BY g.created_at DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(session_id)
    .fetch_optional(conn)
    .await?;
    match row {
        None => Ok(None),
        Some((id, true)) => Ok(Some(id)),
        Some((_, false)) => Err(AuthError::SignInBeforeGrant),
    }
}

/// Uses up `grant` for `passkey`, in the transaction saving the passkey.
/// One that's meanwhile been used, revoked or expired fails the save.
pub(crate) async fn use_up(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    user_id: Uuid,
    grant: Uuid,
    passkey: Uuid,
) -> AuthResult<()> {
    let used = sqlx::query(
        "UPDATE passkey_grants SET used_at = now(), passkey_id = $3 \
          WHERE id = $1 AND user_id = $2 AND used_at IS NULL AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(grant)
    .bind(user_id)
    .bind(passkey)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if used == 0 {
        return Err(AuthError::SignInTooOld);
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("auth.passkey_grant_used")
            .target("user", user_id)
            .details(json!({ "grant": grant, "passkey": passkey })),
    )
    .await?;
    Ok(())
}
