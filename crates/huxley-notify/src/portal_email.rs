//! Portal email preferences (ADR-135 addendum, sc-166).
//!
//! Client contacts choose which kinds of portal email they get, on their
//! profile in the portal or from the manage link in each email. Kinds are
//! registered in [`KINDS`]; a contact with no row for a kind gets its
//! default. Turning email off never hides anything in the portal itself
//! (the banner and bell stay), and critical announcements are emailed
//! regardless, as for staff.
//!
//! Every email of a kind carries a manage link: a random token (only its
//! SHA-256 is stored) for that one account and that one kind, which lapses
//! after [`LINK_LIFETIME`] (the retention sweep removes it) and goes with
//! the account. The token is the only
//! thing the page needs, and an unknown, expired or malformed token gets
//! the same not-found answer, so links can't be used to discover accounts.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{NotifyError, NotifyResult};

/// Announcements staff send to client contacts (ADR-135).
pub const ANNOUNCEMENTS: &str = "announcement";

/// A kind of portal email.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PortalEmailKind)]
pub struct Kind {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    /// Sent unless the contact turned it off.
    pub default: bool,
    /// What's sent even when it's off, if anything.
    pub always_sent: Option<&'static str>,
}

pub const KINDS: &[Kind] = &[Kind {
    key: ANNOUNCEMENTS,
    label: "Announcements",
    description: "Announcements from your IT provider, such as maintenance windows and outages. \
                  They're always shown in the portal.",
    default: true,
    always_sent: Some("Critical announcements are always emailed."),
}];

pub fn kind(key: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.key == key)
}

/// How long a manage link works.
pub const LINK_LIFETIME: time::Duration = time::Duration::days(180);

const TOKEN_PREFIX: &str = "hxu_";

/// A kind and whether the contact gets it by email.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PortalEmailPreference)]
pub struct Preference {
    #[serde(flatten)]
    pub kind: Kind,
    pub email: bool,
}

/// The account's preferences for every kind.
pub async fn preferences(
    conn: &mut PgConnection,
    account_id: Uuid,
) -> NotifyResult<Vec<Preference>> {
    let set: Vec<(String, bool)> =
        sqlx::query_as("SELECT kind, email FROM portal_email_preferences WHERE account_id = $1")
            .bind(account_id)
            .fetch_all(conn)
            .await?;
    Ok(KINDS
        .iter()
        .map(|k| Preference {
            kind: *k,
            email: set
                .iter()
                .find(|(key, _)| key == k.key)
                .map_or(k.default, |(_, email)| *email),
        })
        .collect())
}

/// Whether the account gets `kind` by email.
pub async fn wants(
    conn: &mut PgConnection,
    account_id: Uuid,
    kind_key: &str,
) -> NotifyResult<bool> {
    let k = kind(kind_key).ok_or_else(|| NotifyError::UnknownKind(kind_key.into()))?;
    let set: Option<bool> = sqlx::query_scalar(
        "SELECT email FROM portal_email_preferences WHERE account_id = $1 AND kind = $2",
    )
    .bind(account_id)
    .bind(k.key)
    .fetch_optional(conn)
    .await?;
    Ok(set.unwrap_or(k.default))
}

/// Of `accounts`, those that turned `kind` emails off (or never had them on).
pub async fn opted_out(
    conn: &mut PgConnection,
    accounts: &[Uuid],
    kind_key: &str,
) -> NotifyResult<Vec<Uuid>> {
    let k = kind(kind_key).ok_or_else(|| NotifyError::UnknownKind(kind_key.into()))?;
    let rows: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT account_id, email FROM portal_email_preferences \
          WHERE kind = $1 AND account_id = ANY($2)",
    )
    .bind(k.key)
    .bind(accounts)
    .fetch_all(conn)
    .await?;
    Ok(accounts
        .iter()
        .filter(|a| {
            !rows
                .iter()
                .find(|(id, _)| id == *a)
                .map_or(k.default, |(_, email)| *email)
        })
        .copied()
        .collect())
}

/// Sets whether the account gets `kind` by email.
pub async fn set(
    conn: &mut PgConnection,
    account_id: Uuid,
    kind_key: &str,
    email: bool,
) -> NotifyResult<()> {
    let k = kind(kind_key).ok_or_else(|| NotifyError::UnknownKind(kind_key.into()))?;
    sqlx::query(
        "INSERT INTO portal_email_preferences (account_id, kind, email) VALUES ($1, $2, $3) \
         ON CONFLICT (account_id, kind) DO UPDATE SET email = excluded.email, updated_at = now()",
    )
    .bind(account_id)
    .bind(k.key)
    .bind(email)
    .execute(conn)
    .await?;
    Ok(())
}

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

fn looks_valid(secret: &str) -> bool {
    // 32 bytes encode to 43 base64url characters without padding.
    secret.len() == TOKEN_PREFIX.len() + 43
        && secret.starts_with(TOKEN_PREFIX)
        && secret[TOKEN_PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A new manage link's token for the account and kind: put it in the email,
/// it isn't kept.
pub async fn issue_link(
    conn: &mut PgConnection,
    account_id: Uuid,
    kind_key: &str,
) -> NotifyResult<String> {
    let k = kind(kind_key).ok_or_else(|| NotifyError::UnknownKind(kind_key.into()))?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system RNG is available");
    let secret = format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes));
    sqlx::query(
        "INSERT INTO portal_email_links (token_hash, account_id, kind, expires_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(hash(&secret))
    .bind(account_id)
    .bind(k.key)
    .bind(OffsetDateTime::now_utc() + LINK_LIFETIME)
    .execute(conn)
    .await?;
    Ok(secret)
}

/// Who and what a manage link is for.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Link {
    pub account_id: Uuid,
    pub org_id: Uuid,
    pub kind: String,
    /// The account's address.
    pub email: String,
}

impl Link {
    /// The address with most of its local part hidden, to show on the page.
    pub fn masked_email(&self) -> String {
        match self.email.split_once('@') {
            Some((local, domain)) => {
                let first: String = local.chars().take(1).collect();
                format!("{first}•••@{domain}")
            }
            None => "•••".to_owned(),
        }
    }
}

/// The link `secret` is for, if it's valid and hasn't expired.
pub async fn by_token(conn: &mut PgConnection, secret: &str) -> NotifyResult<Link> {
    if !looks_valid(secret) {
        return Err(NotifyError::NotFound);
    }
    let link: Link = sqlx::query_as(
        "SELECT l.account_id, a.org_id, l.kind, a.email \
           FROM portal_email_links l JOIN portal_accounts a ON a.id = l.account_id \
          WHERE l.token_hash = $1 AND l.expires_at > now() AND a.status <> 'disabled'",
    )
    .bind(hash(secret))
    .fetch_optional(conn)
    .await?
    .ok_or(NotifyError::NotFound)?;
    // A kind that's since been retired.
    if kind(&link.kind).is_none() {
        return Err(NotifyError::NotFound);
    }
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_checked_for_shape() {
        assert!(!looks_valid("hxu_short"));
        assert!(!looks_valid(&format!("hxs_{}", "a".repeat(43))));
        assert!(looks_valid(&format!("hxu_{}", "a".repeat(43))));
        assert!(!looks_valid(&format!("hxu_{}!", "a".repeat(42))));
    }

    #[test]
    fn masks_addresses() {
        let link = Link {
            account_id: Uuid::nil(),
            org_id: Uuid::nil(),
            kind: ANNOUNCEMENTS.into(),
            email: "ada@acme.example".into(),
        };
        assert_eq!(link.masked_email(), "a•••@acme.example");
    }
}
