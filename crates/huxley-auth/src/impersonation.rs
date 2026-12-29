//! Impersonation (sc-318, ADR-144): an administrator acts as a staff member,
//! or opens the client portal as one of a client's contacts.
//!
//! Who may impersonate whom is the API's decision (it holds the
//! permissions); this module does the rest:
//! - a fresh passkey check of the administrator (a password or code never
//!   stands in) in the same transaction that starts it;
//! - a short-lived impersonation bound to the administrator's session. For
//!   a staff member, its token is a second cookie that works only beside the
//!   administrator's own session cookie; for a portal contact, a one-time
//!   link opens a portal session that ends with it;
//! - audit records when it starts and ends, and a security notice to the
//!   person impersonated.

use huxley_core::{Actor, RequestContext};
use huxley_db::audit::{self, AuditRecord};
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use webauthn_rs::prelude::PublicKeyCredential;

use crate::{AuthError, AuthResult, AuthService, Authenticated, UserKind, UserStatus, token};

/// Prefix of the staff impersonation cookie's token.
pub const TOKEN_PREFIX: &str = "hxi_";
/// Prefix of the one-time link that opens the portal as a contact.
pub const PORTAL_LINK_PREFIX: &str = "hxil_";
/// How long the portal link works.
pub const PORTAL_LINK_TTL: Duration = Duration::minutes(2);
/// The reason is kept to this many characters.
pub const MAX_REASON: usize = 500;
/// And must be at least this long (after trimming).
pub const MIN_REASON: usize = 5;

/// Whom an administrator impersonates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A staff member (a user).
    User(Uuid),
    /// A client contact's portal account, at their company.
    PortalAccount { account_id: Uuid, org_id: Uuid },
}

impl Target {
    fn audit_type(self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::PortalAccount { .. } => "portal_account",
        }
    }

    fn id(self) -> Uuid {
        match self {
            Self::User(id) | Self::PortalAccount { account_id: id, .. } => id,
        }
    }
}

/// A started impersonation. `secret` goes to the administrator once: the
/// staff cookie's token, or the portal link's.
#[derive(Debug)]
pub struct Started {
    pub id: Uuid,
    pub secret: String,
    pub expires_at: OffsetDateTime,
}

/// The impersonation a request runs under, for the banner and the audit.
#[derive(Debug, Clone)]
pub struct Active {
    pub id: Uuid,
    pub admin_id: Uuid,
    pub admin_name: String,
    pub admin_email: String,
    pub reason: String,
    pub started_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

/// The reason, trimmed, or `None` when it's too short or too long.
#[must_use]
pub fn normalize_reason(reason: &str) -> Option<String> {
    let reason = reason.trim();
    let length = reason.chars().count();
    (MIN_REASON..=MAX_REASON).contains(&length).then(|| {
        reason
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect()
    })
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    target_user_id: Option<Uuid>,
    reason: String,
    started_at: OffsetDateTime,
    expires_at: OffsetDateTime,
    ended_at: Option<OffsetDateTime>,
    admin_name: String,
    admin_email: String,
}

impl AuthService {
    /// How long an impersonation lasts.
    pub fn impersonation_ttl(&self) -> Duration {
        Duration::minutes(self.config.impersonation_minutes.clamp(5, 240))
    }

    /// Starts an impersonation, after checking the administrator's passkey
    /// answer to [`Self::begin_passkey_check`]. `admin` must be a session
    /// (not an API token) and not itself impersonating: the caller checks
    /// that, and that the administrator may impersonate `target`.
    pub async fn start_impersonation(
        &self,
        ctx: &RequestContext,
        admin: &Authenticated,
        target: Target,
        reason: &str,
        ceremony: Uuid,
        credential: &PublicKeyCredential,
    ) -> AuthResult<Started> {
        if admin.token.is_some() || admin.impersonation.is_some() {
            return Err(AuthError::InvalidCredentials);
        }
        let reason = normalize_reason(reason).ok_or(AuthError::InvalidReason)?;
        let admin_id = admin.user.id;
        let mut tx = self.db.begin().await?;
        if let Err(e) = self
            .check_passkey(&mut tx, admin_id, ceremony, credential)
            .await
        {
            // A failed check is recorded (the ceremony is used up regardless).
            audit::record(
                &mut tx,
                ctx,
                AuditRecord::new("impersonation.passkey_failed")
                    .target(target.audit_type(), target.id()),
            )
            .await?;
            tx.commit().await?;
            return Err(e);
        }
        let now = OffsetDateTime::now_utc();
        let expires_at = now + self.impersonation_ttl();
        let (prefix, link_expires_at, user, account, org) = match target {
            Target::User(id) => (TOKEN_PREFIX, None, Some(id), None, None),
            Target::PortalAccount { account_id, org_id } => (
                PORTAL_LINK_PREFIX,
                Some(now + PORTAL_LINK_TTL),
                None,
                Some(account_id),
                Some(org_id),
            ),
        };
        let secret = token::generate(prefix);
        let id = huxley_core::new_id();
        sqlx::query(
            "INSERT INTO impersonations \
                (id, admin_user_id, admin_session_id, target_user_id, target_portal_account_id, \
                 org_id, reason, token_hash, link_expires_at, started_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id)
        .bind(admin_id)
        .bind(admin.session_id)
        .bind(user)
        .bind(account)
        .bind(org)
        .bind(&reason)
        .bind(&secret.hash)
        .bind(link_expires_at)
        .bind(now)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?;
        let mut record = AuditRecord::new("impersonation.started")
            .target(target.audit_type(), target.id())
            .details(json!({
                "impersonationId": id,
                "reason": reason,
                "expiresAt": expires_at.unix_timestamp(),
                "passkeyVerified": true,
            }));
        if let Some(org) = org {
            record = record.org(org);
        }
        audit::record(&mut tx, ctx, record).await?;
        // For workflows (sc-333): only that it happened. Nothing can start
        // an impersonation from a workflow.
        huxley_db::outbox::emit(
            &mut tx,
            huxley_db::outbox::DomainEvent {
                event_type: "impersonation.started",
                org_id: org,
                subject_type: target.audit_type(),
                subject_id: target.id(),
                payload: json!({
                    "impersonationId": id, "adminId": admin_id, "targetType": target.audit_type(),
                    "targetId": target.id(), "reason": reason,
                    "expiresAt": expires_at.unix_timestamp(),
                }),
            },
        )
        .await?;
        if let (Target::User(user_id), true) = (target, self.config.impersonation_notify) {
            crate::notify_security(
                &mut tx,
                user_id,
                huxley_notify::kinds::IMPERSONATED,
                &format!(
                    "{} signed in as you to see what you see",
                    admin.user.display_name
                ),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(Started {
            id,
            secret: secret.secret,
            expires_at,
        })
    }

    /// The person `admin` is impersonating with the impersonation cookie
    /// `secret`, as a request of theirs. `None` when it isn't one of this
    /// session's, has ended or expired (an expiry is recorded the first
    /// time it's seen), or the person can no longer sign in.
    pub async fn authenticate_impersonation(
        &self,
        ctx: &RequestContext,
        admin: &Authenticated,
        secret: &str,
    ) -> AuthResult<Option<Authenticated>> {
        if admin.token.is_some() || !token::looks_valid(secret, TOKEN_PREFIX) {
            return Ok(None);
        }
        let row: Option<Row> = sqlx::query_as(
            "SELECT i.id, i.target_user_id, i.reason, i.started_at, i.expires_at, i.ended_at, \
                    a.display_name AS admin_name, a.email AS admin_email \
               FROM impersonations i JOIN users a ON a.id = i.admin_user_id \
              WHERE i.token_hash = $1 AND i.admin_session_id = $2 AND i.admin_user_id = $3 \
                AND i.target_user_id IS NOT NULL",
        )
        .bind(token::hash(secret))
        .bind(admin.session_id)
        .bind(admin.user.id)
        .fetch_optional(&self.db)
        .await?;
        let Some(row) = row else { return Ok(None) };
        if row.ended_at.is_some() {
            return Ok(None);
        }
        if row.expires_at <= OffsetDateTime::now_utc() {
            self.end(ctx, row.id, "expired", Some(row.expires_at))
                .await?;
            return Ok(None);
        }
        let Some(target_id) = row.target_user_id else {
            return Ok(None);
        };
        let mut conn = self.db.acquire().await?;
        let Some(user) = crate::find_user(&mut conn, target_id).await? else {
            return Ok(None);
        };
        if user.status != UserStatus::Active || user.kind != UserKind::Human {
            return Ok(None);
        }
        Ok(Some(Authenticated {
            // The administrator's session: signing out ends both.
            session_id: admin.session_id,
            user,
            // The administrator's passkey stands in for the person's own
            // second factor, so the MFA policy doesn't stop them.
            session_mfa: true,
            session_local: false,
            token: None,
            impersonation: Some(Active {
                id: row.id,
                admin_id: admin.user.id,
                admin_name: row.admin_name,
                admin_email: row.admin_email,
                reason: row.reason,
                started_at: row.started_at,
                expires_at: row.expires_at,
            }),
        }))
    }

    /// Ends an impersonation (`ended` by the administrator, `signed_out`,
    /// `expired`). Recorded once; ending one that's over does nothing.
    pub async fn end_impersonation(
        &self,
        ctx: &RequestContext,
        id: Uuid,
        reason: &str,
    ) -> AuthResult<bool> {
        self.end(ctx, id, reason, None).await
    }

    async fn end(
        &self,
        ctx: &RequestContext,
        id: Uuid,
        reason: &str,
        at: Option<OffsetDateTime>,
    ) -> AuthResult<bool> {
        let mut tx = self.db.begin().await?;
        let ended = end_in(&mut tx, ctx, id, reason, at).await?;
        tx.commit().await?;
        Ok(ended)
    }
}

/// (admin, target user, target portal account, company) of one just ended.
type Ended = (Uuid, Option<Uuid>, Option<Uuid>, Option<Uuid>);

/// Ends an impersonation inside the caller's transaction, and any portal
/// session it opened. Returns whether it was still going.
pub async fn end_in(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reason: &str,
    at: Option<OffsetDateTime>,
) -> AuthResult<bool> {
    finish(conn, ctx, id, reason, at, None).await
}

/// Ends someone's impersonation from outside it (sc-329): an administrator
/// with `impersonation:manage`, or the one who started it from another
/// session. Recorded as `impersonation.ended` with the reason `forced`, the
/// actor being who ended it (`ctx`'s), and the administrator who started
/// it in the details. Returns whether it was still going.
pub async fn force_end_in(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    by: Uuid,
) -> AuthResult<bool> {
    finish(conn, ctx, id, "forced", None, Some(by)).await
}

async fn finish(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reason: &str,
    at: Option<OffsetDateTime>,
    forced_by: Option<Uuid>,
) -> AuthResult<bool> {
    let ended: Option<Ended> = sqlx::query_as(
        "UPDATE impersonations SET ended_at = coalesce($3, now()), end_reason = $2 \
          WHERE id = $1 AND ended_at IS NULL \
         RETURNING admin_user_id, target_user_id, target_portal_account_id, org_id",
    )
    .bind(id)
    .bind(reason)
    .bind(at)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((admin, user, account, org)) = ended else {
        return Ok(false);
    };
    sqlx::query(
        "UPDATE portal_sessions SET revoked_at = now() \
          WHERE impersonation_id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    let (kind, target) = match (user, account) {
        (Some(u), _) => ("user", u),
        (None, Some(a)) => ("portal_account", a),
        (None, None) => return Ok(true),
    };
    // Recorded as the administrator's (or, when forced, whoever ended it),
    // outside the impersonation.
    let mut own = ctx
        .clone()
        .with_actor(Actor::User(forced_by.unwrap_or(admin)));
    own.impersonation = None;
    let details = match forced_by {
        None => json!({ "impersonationId": id, "reason": reason }),
        Some(_) => json!({ "impersonationId": id, "reason": reason, "adminId": admin }),
    };
    let mut record = AuditRecord::new("impersonation.ended")
        .target(kind, target)
        .details(details);
    if let Some(org) = org {
        record = record.org(org);
    }
    audit::record(&mut *conn, &own, record).await?;
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: "impersonation.ended",
            org_id: org,
            subject_type: kind,
            subject_id: target,
            payload: json!({
                "impersonationId": id, "adminId": admin, "targetType": kind, "targetId": target,
                "reason": reason, "endedById": forced_by.unwrap_or(admin),
            }),
        },
    )
    .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_are_trimmed_and_bounded() {
        assert_eq!(
            normalize_reason("  Ticket 42: can't see the queue ").as_deref(),
            Some("Ticket 42: can't see the queue")
        );
        assert_eq!(normalize_reason("abc"), None);
        assert_eq!(normalize_reason(&"x".repeat(MAX_REASON + 1)), None);
        assert_eq!(
            normalize_reason("line\u{7}bell").as_deref(),
            Some("linebell")
        );
    }
}
