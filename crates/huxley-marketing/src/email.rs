//! Campaign email (ADR-146): emails written for a campaign's members, sent
//! through the system mailer at the configured rate, with an unsubscribe
//! link in every one and, if turned on, open and click counts.
//!
//! - An email is a **draft** until it's sent now or **scheduled**; then
//!   **sending**, **sent**, or **cancelled**.
//! - When it starts going out, its recipients are resolved once: members
//!   with the chosen statuses, skipping those without an address,
//!   suppressed addresses, opted-out contacts and (in opt-in mode) those
//!   who haven't opted in. Each is a `marketing_email_sends` row.
//! - [`run_dispatcher`] (the worker) starts due emails and sends pending
//!   rows, re-checking suppressions; a permanent SMTP rejection marks the
//!   address bounced.
//! - Each recipient gets a random token (only its SHA-256 is kept) for the
//!   unsubscribe page and the tracking addresses.
//! - Each send also gets its own random Message-ID and, when the mailer
//!   keeps the envelope sender (SMTP) and a bounce mailbox is set, a VERP
//!   return path `<bounce mailbox>+<token>@<domain>` (only the token's
//!   SHA-256 is kept), so bounce reports can be tied to it (sc-337,
//!   [`crate::bounces`]). With a bounce mailbox set, the token also goes
//!   in an `X-Huxley-Bounce-Token` header, which Microsoft Graph keeps
//!   too: its sends get no VERP return path, but a report that returns
//!   the headers still names them (sc-376).

use std::fmt::Write as _;
use std::time::Duration as StdDuration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_core::{RequestContext, Via};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::{PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use tokio_util::sync::CancellationToken;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::consent::{self, ConsentSource, ConsentStatus, SuppressionReason};
use crate::members::{self, MemberStatus};
use crate::settings::{self, ConsentMode};
use crate::{MarketingError, MarketingResult, campaigns, invalid, required};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = CampaignEmailStatus)]
pub enum EmailStatus {
    Draft,
    Scheduled,
    Sending,
    Sent,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = CampaignEmailSendStatus)]
pub enum SendStatus {
    Pending,
    Sent,
    Failed,
    Skipped,
    Bounced,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = CampaignEmail)]
pub struct Email {
    pub id: Uuid,
    pub campaign_id: Uuid,
    pub subject: String,
    /// Markdown, with merge fields such as `{{contact.firstName}}`.
    pub body: String,
    /// Members with these statuses get it; empty: every member who hasn't
    /// unsubscribed or bounced.
    pub statuses: Vec<String>,
    pub status: EmailStatus,
    #[serde(with = "time::serde::rfc3339::option")]
    pub scheduled_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    pub track_opens: bool,
    pub track_clicks: bool,
    pub recipients: i64,
    pub sent: i64,
    pub pending: i64,
    pub failed: i64,
    pub skipped: i64,
    pub bounced: i64,
    pub opened: i64,
    pub clicked: i64,
    pub version: i32,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = CampaignEmailInput)]
pub struct EmailInput {
    pub subject: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub statuses: Vec<MemberStatus>,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

/// One recipient of an email.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = CampaignEmailRecipient)]
pub struct Recipient {
    pub contact_id: Uuid,
    pub name: String,
    pub address: Option<String>,
    pub org_name: String,
    pub status: SendStatus,
    /// Why it wasn't sent: `no_address`, `suppressed`, `opted_out`,
    /// `not_opted_in` or `cancelled`.
    pub skip_reason: Option<String>,
    pub error: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub opened_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub clicked_at: Option<OffsetDateTime>,
}

const SELECT: &str = "SELECT e.id, e.campaign_id, e.subject, e.body, e.statuses, e.status, e.scheduled_at, \
        e.started_at, e.finished_at, e.track_opens, e.track_clicks, \
        count(s.contact_id) AS recipients, \
        count(*) FILTER (WHERE s.status = 'sent') AS sent, \
        count(*) FILTER (WHERE s.status = 'pending') AS pending, \
        count(*) FILTER (WHERE s.status = 'failed') AS failed, \
        count(*) FILTER (WHERE s.status = 'skipped') AS skipped, \
        count(*) FILTER (WHERE s.status = 'bounced') AS bounced, \
        count(s.opened_at) AS opened, count(s.clicked_at) AS clicked, \
        e.version, u.display_name AS created_by_name, e.created_at, e.updated_at \
   FROM marketing_emails e \
   LEFT JOIN marketing_email_sends s ON s.email_id = e.id \
   LEFT JOIN users u ON u.id = e.created_by";

const GROUP: &str = "GROUP BY e.id, u.display_name";

pub async fn get(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Email> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE e.id = $1 {GROUP}"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(MarketingError::NotFound)
}

/// The campaign an email belongs to (run in system scope).
pub async fn campaign_of(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Uuid> {
    sqlx::query_scalar("SELECT campaign_id FROM marketing_emails WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)
}

/// A campaign's emails, newest first.
pub async fn list(conn: &mut PgConnection, campaign_id: Uuid) -> MarketingResult<Vec<Email>> {
    campaigns::get(&mut *conn, campaign_id).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE e.campaign_id = $1 {GROUP} ORDER BY e.created_at DESC"
    )))
    .bind(campaign_id)
    .fetch_all(conn)
    .await?)
}

fn check(input: &EmailInput) -> MarketingResult<(String, Vec<String>)> {
    if input.body.chars().count() > 100_000 {
        return invalid("body", "at most 100000 characters");
    }
    let mut statuses: Vec<String> = input
        .statuses
        .iter()
        .map(|s| {
            serde_json::to_value(s)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default()
        })
        .collect();
    statuses.sort();
    statuses.dedup();
    Ok((required("subject", &input.subject, 300)?, statuses))
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    campaign_id: Uuid,
    input: &EmailInput,
) -> MarketingResult<Email> {
    let campaign = campaigns::get(&mut *conn, campaign_id).await?;
    let (subject, statuses) = check(input)?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO marketing_emails (id, campaign_id, org_id, subject, body, statuses, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(campaign_id)
    .bind(campaign.org_id)
    .bind(&subject)
    .bind(&input.body)
    .bind(&statuses)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.email_created")
            .org(campaign.org_id)
            .target("campaign_email", id)
            .details(json!({ "campaignId": campaign_id, "subject": subject })),
    )
    .await?;
    get(conn, id).await
}

/// Changes a draft.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &EmailInput,
) -> MarketingResult<Email> {
    let current = get(&mut *conn, id).await?;
    if current.status != EmailStatus::Draft {
        return Err(MarketingError::Conflict(
            "Only a draft can be changed; cancel a scheduled email first.".into(),
        ));
    }
    let (subject, statuses) = check(input)?;
    let version = input
        .version
        .ok_or_else(|| MarketingError::Invalid("version", "required".into()))?;
    let done = sqlx::query(
        "UPDATE marketing_emails SET subject = $3, body = $4, statuses = $5, version = version + 1, \
            updated_at = now() WHERE id = $1 AND version = $2 AND status = 'draft'",
    )
    .bind(id)
    .bind(version)
    .bind(&subject)
    .bind(&input.body)
    .bind(&statuses)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(MarketingError::VersionConflict);
    }
    let _ = ctx;
    get(conn, id).await
}

/// Deletes a draft or a cancelled email.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> MarketingResult<()> {
    let current = get(&mut *conn, id).await?;
    if !matches!(current.status, EmailStatus::Draft | EmailStatus::Cancelled) {
        return Err(MarketingError::Conflict(
            "A sent or scheduled email stays, with its recipients; cancel it instead.".into(),
        ));
    }
    let org: Uuid =
        sqlx::query_scalar("DELETE FROM marketing_emails WHERE id = $1 RETURNING org_id")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.email_deleted")
            .org(org)
            .target("campaign_email", id)
            .details(json!({ "subject": current.subject })),
    )
    .await?;
    Ok(())
}

/// Sends it at `at` (now if `None`). Tracking follows the settings now.
pub async fn schedule(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    at: Option<OffsetDateTime>,
) -> MarketingResult<Email> {
    let current = get(&mut *conn, id).await?;
    if current.status != EmailStatus::Draft {
        return Err(MarketingError::Conflict(
            "It's already scheduled or sent.".into(),
        ));
    }
    if current.body.trim().is_empty() {
        return invalid("body", "write the email first");
    }
    if at.is_some_and(|at| at > OffsetDateTime::now_utc() + Duration::days(365)) {
        return invalid("at", "within a year");
    }
    let s = settings::get(&mut *conn).await?;
    let org: Uuid = sqlx::query_scalar(
        "UPDATE marketing_emails SET status = 'scheduled', scheduled_at = coalesce($2, now()), \
            track_opens = $3, track_clicks = $4, sent_by = $5, version = version + 1, updated_at = now() \
          WHERE id = $1 AND status = 'draft' RETURNING org_id",
    )
    .bind(id)
    .bind(at)
    .bind(s.track_opens)
    .bind(s.track_clicks)
    .bind(ctx.actor.id())
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.email_scheduled")
            .org(org)
            .target("campaign_email", id)
            .details(
                json!({ "subject": current.subject, "at": at.map(OffsetDateTime::unix_timestamp) }),
            ),
    )
    .await?;
    get(conn, id).await
}

/// Stops a scheduled or sending email; recipients not yet sent to are
/// skipped.
pub async fn cancel(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> MarketingResult<Email> {
    let current = get(&mut *conn, id).await?;
    if !matches!(
        current.status,
        EmailStatus::Scheduled | EmailStatus::Sending
    ) {
        return Err(MarketingError::Conflict(
            "Only a scheduled or sending email can be cancelled.".into(),
        ));
    }
    let org: Uuid = sqlx::query_scalar(
        "UPDATE marketing_emails SET status = 'cancelled', finished_at = now(), version = version + 1, \
            updated_at = now() WHERE id = $1 RETURNING org_id",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE marketing_email_sends SET status = 'skipped', skip_reason = 'cancelled', next_at = NULL \
          WHERE email_id = $1 AND status = 'pending'",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.email_cancelled")
            .org(org)
            .target("campaign_email", id)
            .details(json!({ "subject": current.subject })),
    )
    .await?;
    get(conn, id).await
}

/// Who it went (or goes) to.
pub async fn recipients(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Vec<Recipient>> {
    get(&mut *conn, id).await?;
    Ok(sqlx::query_as(
        "SELECT s.contact_id, \
                coalesce(nullif(btrim(c.first_name || ' ' || c.last_name), ''), s.address, '') AS name, \
                s.address, g.name AS org_name, s.status, s.skip_reason, s.error, s.sent_at, \
                s.opened_at, s.clicked_at \
           FROM marketing_email_sends s JOIN crm_contacts c ON c.id = s.contact_id \
           JOIN organizations g ON g.id = c.org_id \
          WHERE s.email_id = $1 ORDER BY s.status, lower(c.last_name), lower(c.first_name) LIMIT 50000",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

// ---------- merging and rendering ----------

/// The values merge fields take for one recipient.
#[derive(Debug, Clone, Default)]
pub struct Merge {
    pub first_name: String,
    pub last_name: String,
    pub email: String,
    pub company: String,
}

impl Merge {
    /// Replaces `{{contact.firstName}}` and the like. Values are escaped for
    /// Markdown, so a name can't add links or formatting.
    pub fn apply(&self, text: &str) -> String {
        let esc = |v: &str| {
            v.chars().fold(String::new(), |mut s, c| {
                if "\\`*_{}[]()#+-.!<>|~".contains(c) {
                    s.push('\\');
                }
                s.push(c);
                s
            })
        };
        let mut out = text.to_owned();
        for (key, value) in [
            ("contact.firstName", &self.first_name),
            ("contact.lastName", &self.last_name),
            ("contact.email", &self.email),
            ("company.name", &self.company),
        ] {
            for spelled in [format!("{{{{{key}}}}}"), format!("{{{{ {key} }}}}")] {
                out = out.replace(&spelled, &esc(value));
            }
        }
        out
    }

    /// For the subject line (plain text).
    pub fn apply_plain(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for (key, value) in [
            ("contact.firstName", &self.first_name),
            ("contact.lastName", &self.last_name),
            ("contact.email", &self.email),
            ("company.name", &self.company),
        ] {
            for spelled in [format!("{{{{{key}}}}}"), format!("{{{{ {key} }}}}")] {
                out = out.replace(&spelled, value);
            }
        }
        out
    }
}

/// The `http(s)` links in rendered HTML, in order (what click tracking
/// numbers).
pub fn links(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<a href=\"") {
        rest = &rest[at + 9..];
        let Some(end) = rest.find('"') else { break };
        let href = html_unescape(&rest[..end]);
        if href.starts_with("http://") || href.starts_with("https://") {
            out.push(href);
        }
        rest = &rest[end..];
    }
    out
}

fn html_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Points each `http(s)` link at the click address `n` of `base`.
fn track_links(html: &str, base: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let mut n = 0;
    while let Some(at) = rest.find("<a href=\"") {
        out.push_str(&rest[..at + 9]);
        rest = &rest[at + 9..];
        let Some(end) = rest.find('"') else { break };
        let href = html_unescape(&rest[..end]);
        if href.starts_with("http://") || href.starts_with("https://") {
            let _ = write!(out, "{base}/{n}");
            n += 1;
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// What the recipient's email says: subject, HTML body, and text body.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub subject: String,
    pub html: String,
    pub text: String,
}

/// Renders an email for one recipient. With a token and the API's public
/// address, it gets the unsubscribe link and (if on) tracking.
pub fn render(
    email: &Email,
    merge: &Merge,
    footer: &str,
    links_base: Option<(&str, &str)>,
) -> Rendered {
    let markdown = merge.apply(&email.body);
    let mut body = huxley_knowledge::markdown::render(&markdown);
    let unsubscribe = links_base.map(|(base, token)| {
        let base = base.trim_end_matches('/');
        if email.track_clicks {
            body = track_links(&body, &format!("{base}/hooks/marketing/c/{token}"));
        }
        (
            format!("{base}/hooks/marketing/unsubscribe/{token}"),
            email
                .track_opens
                .then(|| format!("{base}/hooks/marketing/o/{token}")),
        )
    });
    let esc = huxley_email::escape_html;
    let mut html = format!(
        "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;color:#1f2328;line-height:1.5;max-width:640px\">{body}"
    );
    let mut text = format!("{markdown}\n");
    if !footer.trim().is_empty() {
        let _ = write!(
            html,
            "<p style=\"color:#57606a;font-size:13px;white-space:pre-line\">{}</p>",
            esc(footer.trim())
        );
        let _ = write!(text, "\n{}\n", footer.trim());
    }
    if let Some((url, pixel)) = &unsubscribe {
        let _ = write!(
            html,
            "<p style=\"color:#57606a;font-size:13px\">Don't want these emails? \
             <a href=\"{u}\" style=\"color:#57606a\">Unsubscribe</a>.</p>",
            u = esc(url)
        );
        let _ = write!(text, "\nUnsubscribe: {url}\n");
        if let Some(pixel) = pixel {
            let _ = write!(
                html,
                "<img src=\"{}\" width=\"1\" height=\"1\" alt=\"\" style=\"display:block\">",
                esc(pixel)
            );
        }
    }
    html.push_str("</body></html>");
    Rendered {
        subject: merge.apply_plain(&email.subject),
        html,
        text,
    }
}

// ---------- tokens ----------

const TOKEN_PREFIX: &str = "hxm_";

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

fn looks_valid(secret: &str) -> bool {
    secret.len() == TOKEN_PREFIX.len() + 43
        && secret.starts_with(TOKEN_PREFIX)
        && secret[TOKEN_PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system RNG is available");
    format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// A send's own Message-ID and VERP return path (sc-337).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SendIds {
    /// Without angle brackets: `hxm.<random>@<From domain>`.
    pub message_id: Option<String>,
    /// The random token in the return path and the
    /// `X-Huxley-Bounce-Token` header (40 hex digits, so it survives
    /// servers that lower-case addresses). Made whenever there's a bounce
    /// mailbox.
    pub bounce_token: Option<String>,
    /// `<bounce mailbox local part>+<token>@<its domain>`, only when the
    /// mailer keeps the return path (VERP).
    pub return_path: Option<String>,
}

impl SendIds {
    /// New ones for a send from `sender` (else the mailer's `from`).
    /// With a bounce mailbox there's a token; the return path is VERP only
    /// if the mailer keeps it too.
    pub(crate) fn new(
        sender: Option<&huxley_email::Sender>,
        from: Option<&str>,
        keeps_return_path: bool,
    ) -> Self {
        let from_address = sender
            .and_then(|s| huxley_email::parse_from(&s.from).ok())
            .map(|m| m.email.to_string())
            .or_else(|| from.map(str::to_owned));
        let message_id = from_address
            .as_deref()
            .and_then(|a| a.rsplit_once('@'))
            .map(|(_, domain)| format!("hxm.{}@{}", hex_token(16), domain.to_ascii_lowercase()));
        let bounce = sender
            .and_then(|s| s.return_path.as_deref())
            .and_then(|path| path.trim().rsplit_once('@'));
        let (bounce_token, return_path) = match bounce {
            Some((local, domain)) if !local.is_empty() => {
                let token = hex_token(20);
                let path = keeps_return_path.then(|| format!("{local}+{token}@{domain}"));
                (Some(token), path)
            }
            _ => (None, None),
        };
        Self {
            message_id,
            bounce_token,
            return_path,
        }
    }
}

/// `bytes` random bytes as lower-case hex.
pub(crate) fn hex_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the operating system RNG is available");
    buf.iter()
        .fold(String::with_capacity(bytes * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// The VERP token in an address the report was sent to
/// (`local+<40 hex digits>@domain`), if there is one.
pub(crate) fn bounce_token_in(address: &str) -> Option<&str> {
    let (local, _) = address.rsplit_once('@')?;
    let (_, token) = local.rsplit_once('+')?;
    (token.len() == 40 && token.bytes().all(|b| b.is_ascii_hexdigit())).then_some(token)
}

/// The SHA-256 of a VERP token, as kept (lower-cased first).
pub(crate) fn bounce_token_hash(token: &str) -> Vec<u8> {
    hash(&token.to_ascii_lowercase())
}

/// The recipient a token is for.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Link {
    pub email_id: Uuid,
    pub contact_id: Uuid,
    pub campaign_id: Uuid,
    pub org_id: Uuid,
    pub address: String,
}

impl Link {
    /// The address with most of its local part hidden.
    pub fn masked(&self) -> String {
        match self.address.split_once('@') {
            Some((local, domain)) => {
                let first: String = local.chars().take(1).collect();
                format!("{first}•••@{domain}")
            }
            None => "•••".to_owned(),
        }
    }
}

/// The recipient `token` is for (run in system scope).
pub async fn by_token(conn: &mut PgConnection, token: &str) -> MarketingResult<Link> {
    if !looks_valid(token) {
        return Err(MarketingError::NotFound);
    }
    sqlx::query_as(
        "SELECT s.email_id, s.contact_id, e.campaign_id, s.org_id, s.address \
           FROM marketing_email_sends s JOIN marketing_emails e ON e.id = s.email_id \
          WHERE s.token_hash = $1 AND s.address IS NOT NULL",
    )
    .bind(hash(token))
    .fetch_optional(conn)
    .await?
    .ok_or(MarketingError::NotFound)
}

/// Whether the token's address is unsubscribed now.
pub async fn unsubscribed(conn: &mut PgConnection, link: &Link) -> MarketingResult<bool> {
    Ok(consent::suppression(conn, &link.address).await? == Some(SuppressionReason::Unsubscribed))
}

/// The person unsubscribes from their link (system scope): their address
/// is suppressed, every contact with it opted out, and their membership
/// marked unsubscribed.
pub async fn unsubscribe(
    conn: &mut PgConnection,
    link: &Link,
    source: ConsentSource,
) -> MarketingResult<()> {
    let ctx = RequestContext::system(Via::System);
    consent::suppress(
        &mut *conn,
        &ctx,
        &link.address,
        SuppressionReason::Unsubscribed,
        source,
        None,
    )
    .await?;
    members::apply_status(
        &mut *conn,
        link.campaign_id,
        &[link.contact_id],
        MemberStatus::Unsubscribed,
        None,
    )
    .await?;
    Ok(())
}

/// The person subscribes again from their link (system scope).
pub async fn resubscribe(conn: &mut PgConnection, link: &Link) -> MarketingResult<()> {
    let ctx = RequestContext::system(Via::System);
    consent::set(
        &mut *conn,
        &ctx,
        link.contact_id,
        &consent::ConsentInput {
            status: Some(ConsentStatus::OptedIn),
            source: Some(ConsentSource::EmailLink),
            note: None,
        },
    )
    .await?;
    Ok(())
}

/// Counts an open (the first only).
pub async fn opened(conn: &mut PgConnection, token: &str) -> MarketingResult<()> {
    if !looks_valid(token) {
        return Ok(());
    }
    sqlx::query(
        "UPDATE marketing_email_sends SET opened_at = now() WHERE token_hash = $1 AND opened_at IS NULL",
    )
    .bind(hash(token))
    .execute(conn)
    .await?;
    Ok(())
}

/// Counts a click (the first only) and returns the `n`-th link of the email
/// as the recipient got it.
pub async fn clicked(conn: &mut PgConnection, token: &str, n: usize) -> MarketingResult<String> {
    let link = by_token(&mut *conn, token).await?;
    let email = get(&mut *conn, link.email_id).await?;
    let merge = merge_for(&mut *conn, link.contact_id).await?;
    let html = huxley_knowledge::markdown::render(&merge.apply(&email.body));
    let target = links(&html)
        .into_iter()
        .nth(n)
        .ok_or(MarketingError::NotFound)?;
    sqlx::query(
        "UPDATE marketing_email_sends SET clicked_at = now(), opened_at = coalesce(opened_at, now()) \
          WHERE token_hash = $1 AND clicked_at IS NULL",
    )
    .bind(hash(token))
    .execute(conn)
    .await?;
    Ok(target)
}

async fn merge_for(conn: &mut PgConnection, contact_id: Uuid) -> MarketingResult<Merge> {
    let (first_name, last_name, email, company): (String, String, Option<String>, String) =
        sqlx::query_as(
            "SELECT c.first_name, c.last_name, c.email, g.name FROM crm_contacts c \
               JOIN organizations g ON g.id = c.org_id WHERE c.id = $1",
        )
        .bind(contact_id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)?;
    Ok(Merge {
        first_name,
        last_name,
        email: email.unwrap_or_default(),
        company,
    })
}

/// A test send to `to`, rendered for the first member (or sample values).
pub async fn test_message(
    conn: &mut PgConnection,
    id: Uuid,
    to: &str,
    public_url: &str,
) -> MarketingResult<huxley_email::Email> {
    let email = get(&mut *conn, id).await?;
    let sample: Option<Uuid> = sqlx::query_scalar(
        "SELECT contact_id FROM marketing_campaign_members WHERE campaign_id = $1 \
          ORDER BY added_at LIMIT 1",
    )
    .bind(email.campaign_id)
    .fetch_optional(&mut *conn)
    .await?;
    let merge = match sample {
        Some(c) => merge_for(&mut *conn, c).await?,
        None => Merge {
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            email: to.to_owned(),
            company: "Example Ltd".into(),
        },
    };
    let s = settings::get(&mut *conn).await?;
    let r = render(&email, &merge, &s.footer, Some((public_url, "hxm_test")));
    Ok(message(
        to,
        &format!("[Test] {}", r.subject),
        r,
        None,
        settings::sender(&s),
    ))
}

/// A preview of what it looks like (HTML), for the first member.
pub async fn preview(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Rendered> {
    let email = get(&mut *conn, id).await?;
    let sample: Option<Uuid> = sqlx::query_scalar(
        "SELECT contact_id FROM marketing_campaign_members WHERE campaign_id = $1 \
          ORDER BY added_at LIMIT 1",
    )
    .bind(email.campaign_id)
    .fetch_optional(&mut *conn)
    .await?;
    let merge = match sample {
        Some(c) => merge_for(&mut *conn, c).await?,
        None => Merge::default(),
    };
    let footer = settings::get(&mut *conn).await?.footer;
    Ok(render(&email, &merge, &footer, None))
}

fn message(
    to: &str,
    subject: &str,
    r: Rendered,
    unsubscribe: Option<String>,
    sender: Option<huxley_email::Sender>,
) -> huxley_email::Email {
    huxley_email::Email {
        to: to.to_owned(),
        subject: subject.to_owned(),
        text: r.text,
        html: r.html,
        reply: None,
        attachments: Vec::new(),
        sender,
        message_id: None,
        list_unsubscribe: unsubscribe.map(|url| huxley_email::ListUnsubscribe {
            url,
            one_click: true,
        }),
    }
}

// ---------- sending ----------

/// How many times a send is tried before it's marked failed.
const MAX_ATTEMPTS: i32 = 5;

/// Starts due emails (resolving their recipients) and sends what's pending
/// until `shutdown`. Several workers may run: rows are claimed with
/// `SKIP LOCKED`.
pub async fn run_dispatcher(
    db: PgPool,
    mailer: huxley_email::Mailer,
    public_url: Option<String>,
    shutdown: CancellationToken,
) {
    loop {
        if let Err(error) = start_due(&db).await {
            tracing::error!(%error, "starting campaign emails failed");
        }
        if mailer.enabled() && public_url.is_some() {
            match send_batch(&db, &mailer, public_url.as_deref().unwrap_or_default(), 5).await {
                Ok(sent) if sent > 0 => tracing::debug!(sent, "sent campaign emails"),
                Ok(_) => {}
                Err(error) => tracing::error!(%error, "campaign email dispatch failed"),
            }
        }
        if let Err(error) = finish(&db).await {
            tracing::error!(%error, "finishing campaign emails failed");
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(StdDuration::from_secs(5)) => {}
        }
    }
}

fn db_err(e: huxley_db::DbError) -> MarketingError {
    MarketingError::Db(e)
}

/// Resolves the recipients of scheduled emails that are due, and marks
/// them sending. Returns how many started.
pub async fn start_due(db: &PgPool) -> MarketingResult<usize> {
    let mut tx = begin_scoped(db, &OrgScope::System).await.map_err(db_err)?;
    let due: Vec<(Uuid, Uuid, Uuid, Vec<String>)> = sqlx::query_as(
        "SELECT id, campaign_id, org_id, statuses FROM marketing_emails \
          WHERE status = 'scheduled' AND scheduled_at <= now() \
          ORDER BY scheduled_at LIMIT 5 FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mode = settings::get(&mut tx).await?.consent_mode;
    for (id, campaign_id, org_id, statuses) in &due {
        // Members with the chosen statuses (or everyone still reachable),
        // with why each is skipped, if they are.
        sqlx::query(
            "INSERT INTO marketing_email_sends (email_id, contact_id, org_id, address, status, skip_reason, next_at) \
             SELECT $1, m.contact_id, $3, nullif(lower(btrim(c.email)), ''), \
                    CASE WHEN r.why IS NULL THEN 'pending' ELSE 'skipped' END, r.why, \
                    CASE WHEN r.why IS NULL THEN now() END \
               FROM marketing_campaign_members m JOIN crm_contacts c ON c.id = m.contact_id \
               LEFT JOIN marketing_consents k ON k.contact_id = c.id \
               CROSS JOIN LATERAL (SELECT CASE \
                    WHEN coalesce(btrim(c.email), '') = '' THEN 'no_address' \
                    WHEN EXISTS (SELECT 1 FROM marketing_suppressions x WHERE x.email = lower(btrim(c.email))) THEN 'suppressed' \
                    WHEN k.status = 'opted_out' THEN 'opted_out' \
                    WHEN $4 = 'opt_in' AND k.status IS DISTINCT FROM 'opted_in' THEN 'not_opted_in' \
                    END AS why) r \
              WHERE m.campaign_id = $2 AND c.archived_at IS NULL \
                AND (cardinality($5::text[]) = 0 AND m.status NOT IN ('unsubscribed', 'bounced') \
                     OR m.status = ANY($5)) \
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(campaign_id)
        .bind(org_id)
        .bind(match mode {
            ConsentMode::OptIn => "opt_in",
            ConsentMode::OptOut => "opt_out",
        })
        .bind(statuses)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE marketing_emails SET status = 'sending', started_at = now(), updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(due.len())
}

/// Marks sending emails with nothing pending as sent.
pub async fn finish(db: &PgPool) -> MarketingResult<u64> {
    let mut tx = begin_scoped(db, &OrgScope::System).await.map_err(db_err)?;
    let done: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE marketing_emails e SET status = 'sent', finished_at = now(), updated_at = now() \
          WHERE e.status = 'sending' AND NOT EXISTS (SELECT 1 FROM marketing_email_sends s \
                WHERE s.email_id = e.id AND s.status = 'pending') RETURNING e.id, e.org_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    // For workflows (sc-333): e.g. follow up those who didn't open it
    // (`core.marketing.email_recipients`) a few days later.
    for (id, org) in &done {
        let e = get(&mut tx, *id).await?;
        huxley_db::outbox::emit(
            &mut tx,
            huxley_db::outbox::DomainEvent {
                event_type: "marketing.email.sent",
                org_id: Some(*org),
                subject_type: "campaign_email",
                subject_id: *id,
                payload: json!({
                    "emailId": id, "campaignId": e.campaign_id, "subject": e.subject,
                    "sent": e.sent, "skipped": e.skipped, "failed": e.failed, "bounced": e.bounced,
                    "link": format!("/marketing/campaigns/{}", e.campaign_id),
                }),
            },
        )
        .await?;
    }
    tx.commit().await?;
    Ok(done.len() as u64)
}

#[derive(sqlx::FromRow)]
struct Due {
    email_id: Uuid,
    contact_id: Uuid,
    address: String,
    attempts: i32,
}

/// A rejection the mail server says is permanent (5xx).
fn permanent(error: &huxley_email::EmailError) -> bool {
    if matches!(error, huxley_email::EmailError::InvalidRecipient) {
        return true;
    }
    let text = error.to_string().to_ascii_lowercase();
    text.contains("permanent") || text.contains(" 550") || text.contains("(550")
}

/// Sends one batch: as many as the rate allows in `every_secs`. Returns how
/// many were sent.
pub async fn send_batch(
    db: &PgPool,
    mailer: &huxley_email::Mailer,
    public_url: &str,
    every_secs: i64,
) -> MarketingResult<usize> {
    send_batch_of(db, mailer, public_url, every_secs, None).await
}

/// [`send_batch`], only for `email`'s sends when one is given. Tests use it
/// so that, on a shared database, they send only their own email's sends.
pub async fn send_batch_of(
    db: &PgPool,
    mailer: &huxley_email::Mailer,
    public_url: &str,
    every_secs: i64,
    email: Option<Uuid>,
) -> MarketingResult<usize> {
    let mut tx = begin_scoped(db, &OrgScope::System).await.map_err(db_err)?;
    let s = settings::get(&mut tx).await?;
    let limit = ((i64::from(s.send_rate) * every_secs + 59) / 60).max(1);
    let due: Vec<Due> = sqlx::query_as(
        "SELECT s.email_id, s.contact_id, s.address, s.attempts FROM marketing_email_sends s \
           JOIN marketing_emails e ON e.id = s.email_id \
          WHERE s.status = 'pending' AND s.next_at <= now() AND e.status = 'sending' \
            AND ($2::uuid IS NULL OR s.email_id = $2) \
          ORDER BY s.next_at LIMIT $1 FOR UPDATE OF s SKIP LOCKED",
    )
    .bind(limit)
    .bind(email)
    .fetch_all(&mut *tx)
    .await?;
    let mut sent = 0;
    for d in due {
        let email = get(&mut tx, d.email_id).await?;
        let campaign = email.campaign_id;
        // Checked again: they may have unsubscribed since it was queued.
        if consent::suppression(&mut tx, &d.address).await?.is_some() {
            sqlx::query(
                "UPDATE marketing_email_sends SET status = 'skipped', skip_reason = 'suppressed', next_at = NULL \
                  WHERE email_id = $1 AND contact_id = $2",
            )
            .bind(d.email_id)
            .bind(d.contact_id)
            .execute(&mut *tx)
            .await?;
            continue;
        }
        let token = new_token();
        let merge = merge_for(&mut tx, d.contact_id).await?;
        let r = render(&email, &merge, &s.footer, Some((public_url, &token)));
        let subject = r.subject.clone();
        let unsubscribe = format!(
            "{}/hooks/marketing/unsubscribe/{token}",
            public_url.trim_end_matches('/')
        );
        let mut sender = settings::sender(&s);
        let ids = SendIds::new(
            sender.as_ref(),
            mailer.from_address().as_deref(),
            mailer.keeps_return_path(),
        );
        if let Some(sender) = sender.as_mut() {
            // The VERP path, when the mailer keeps one (Graph sends from
            // the From mailbox), and the token for the header.
            sender.return_path.clone_from(&ids.return_path);
            sender.bounce_token.clone_from(&ids.bounce_token);
        }
        let mut out = message(&d.address, &subject, r, Some(unsubscribe), sender);
        out.message_id = ids.message_id.clone();
        let result = mailer.send(out).await;
        let attempts = d.attempts + 1;
        let (status, error, backoff) = match &result {
            Ok(()) => ("sent", None, None),
            Err(e) if permanent(e) => ("bounced", Some(e.to_string()), None),
            Err(e) if attempts >= MAX_ATTEMPTS => ("failed", Some(e.to_string()), None),
            // 1, 2, 4, 8 minutes between tries.
            Err(e) => (
                "pending",
                Some(e.to_string()),
                Some(Duration::minutes(1_i64 << (attempts - 1).clamp(0, 4))),
            ),
        };
        sqlx::query(
            "UPDATE marketing_email_sends SET status = $3, attempts = $4, error = $5, token_hash = $6, \
                sent_at = CASE WHEN $3 = 'sent' THEN now() ELSE sent_at END, \
                next_at = CASE WHEN $7::interval IS NULL THEN NULL ELSE now() + $7 END, \
                message_id = $8, bounce_token_hash = $9, verp = $10 \
              WHERE email_id = $1 AND contact_id = $2",
        )
        .bind(d.email_id)
        .bind(d.contact_id)
        .bind(status)
        .bind(attempts)
        .bind(error.as_deref().map(|e| e.chars().take(1000).collect::<String>()))
        .bind(hash(&token))
        .bind(backoff)
        .bind(&ids.message_id)
        .bind(ids.bounce_token.as_deref().map(hash))
        .bind(ids.return_path.is_some())
        .execute(&mut *tx)
        .await?;
        if after_send(&mut tx, campaign, &d, status, error.as_deref(), attempts).await? {
            sent += 1;
        }
    }
    tx.commit().await?;
    Ok(sent)
}

/// Records what a send did to the member: targeted members become sent; a
/// bounce suppresses the address. True when it was sent.
async fn after_send(
    tx: &mut PgConnection,
    campaign: Uuid,
    d: &Due,
    status: &str,
    error: Option<&str>,
    attempts: i32,
) -> MarketingResult<bool> {
    match status {
        "sent" => {
            // Later responses stay as they are.
            let targeted: bool = sqlx::query_scalar(
                "SELECT status = 'targeted' FROM marketing_campaign_members \
                  WHERE campaign_id = $1 AND contact_id = $2",
            )
            .bind(campaign)
            .bind(d.contact_id)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(false);
            if targeted {
                members::apply_status(tx, campaign, &[d.contact_id], MemberStatus::Sent, None)
                    .await?;
            }
            return Ok(true);
        }
        "bounced" => {
            let ctx = RequestContext::system(Via::System);
            consent::suppress(
                &mut *tx,
                &ctx,
                &d.address,
                SuppressionReason::Bounced,
                ConsentSource::Api,
                error,
            )
            .await?;
            members::apply_status(tx, campaign, &[d.contact_id], MemberStatus::Bounced, None)
                .await?;
        }
        _ => tracing::warn!(status, attempts, "campaign email failed"),
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_fields_are_escaped_for_markdown() {
        let m = Merge {
            first_name: "[Eve](https://evil.example)".into(),
            last_name: "L".into(),
            email: "e@x.example".into(),
            company: "Acme".into(),
        };
        let out = m.apply("Hi {{contact.firstName}} of {{ company.name }}");
        assert!(!huxley_knowledge::markdown::render(&out).contains("<a href"));
        assert_eq!(
            m.apply_plain("Hi {{contact.firstName}}"),
            "Hi [Eve](https://evil.example)"
        );
    }

    #[test]
    fn links_are_numbered_and_tracked() {
        let html = huxley_knowledge::markdown::render(
            "[One](https://a.example/x?a=1&b=2) [mail](mailto:x@y.example) [Two](http://b.example)",
        );
        assert_eq!(
            links(&html),
            ["https://a.example/x?a=1&b=2", "http://b.example"]
        );
        let tracked = track_links(&html, "https://h.example/hooks/marketing/c/t");
        assert!(tracked.contains("https://h.example/hooks/marketing/c/t/0"));
        assert!(tracked.contains("https://h.example/hooks/marketing/c/t/1"));
        assert!(tracked.contains("mailto:x@y.example"));
    }

    #[test]
    fn tokens_are_checked_for_shape() {
        assert!(looks_valid(&new_token()));
        assert!(!looks_valid("hxm_short"));
        assert!(!looks_valid(&format!("hxu_{}", "a".repeat(43))));
    }

    #[test]
    fn sends_get_their_own_message_id_and_verp_return_path() {
        let sender = huxley_email::Sender {
            from: "\"Acme News\" <News@Acme.Example>".into(),
            reply_to: None,
            return_path: Some("bounces@acme.example".into()),
            bounce_token: None,
        };
        let a = SendIds::new(Some(&sender), Some("huxley@msp.example"), true);
        let b = SendIds::new(Some(&sender), Some("huxley@msp.example"), true);
        let id = a.message_id.clone().unwrap();
        assert!(
            id.starts_with("hxm.") && id.ends_with("@acme.example"),
            "{id}"
        );
        assert_ne!(a.message_id, b.message_id);
        let token = a.bounce_token.clone().unwrap();
        assert_eq!(token.len(), 40);
        assert_ne!(a.bounce_token, b.bounce_token);
        let path = a.return_path.clone().unwrap();
        assert_eq!(path, format!("bounces+{token}@acme.example"));
        assert_eq!(bounce_token_in(&path), Some(token.as_str()));
        // Servers may lower- or upper-case it.
        assert_eq!(
            bounce_token_hash(bounce_token_in(&path.to_uppercase()).unwrap()),
            bounce_token_hash(&token)
        );
        // Microsoft Graph doesn't keep the return path: no VERP, but a
        // token for the header.
        let graph = SendIds::new(Some(&sender), None, false);
        assert!(graph.message_id.is_some());
        assert_eq!(graph.bounce_token.unwrap().len(), 40);
        assert_eq!(graph.return_path, None);
        // No bounce mailbox: no token.
        let none = huxley_email::Sender {
            return_path: None,
            ..sender.clone()
        };
        let ids = SendIds::new(Some(&none), None, true);
        assert_eq!((ids.bounce_token, ids.return_path), (None, None));
        // No marketing sender: the mailer's domain, and no return path.
        let plain = SendIds::new(None, Some("huxley@msp.example"), true);
        assert!(plain.message_id.unwrap().ends_with("@msp.example"));
        assert_eq!(plain.return_path, None);
        assert_eq!(bounce_token_in("bounces@acme.example"), None);
        assert_eq!(bounce_token_in("bounces+short@acme.example"), None);
        assert_eq!(
            bounce_token_in(&format!("x+{}@a.example", "g".repeat(40))),
            None
        );
    }
}
