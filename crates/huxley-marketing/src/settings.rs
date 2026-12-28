//! Instance-wide marketing settings: the consent mode, how fast campaign
//! email goes out, tracking, the footer of every campaign email, the
//! marketing sender, and the mailbox bounce reports arrive in.
//!
//! The sender's address must be on a domain Huxley already sends or
//! receives for (the system or marketing mailer's From, or a mailbox's
//! address), or one
//! an administrator added to `senderDomains` after setting up SPF and DKIM
//! for it (sc-330).

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;

use uuid::Uuid;

use crate::{MarketingError, MarketingResult, invalid, normalize_email, text};

/// Who campaign email may go to.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ConsentMode {
    /// Everyone who hasn't opted out.
    #[default]
    OptOut,
    /// Only contacts who opted in.
    OptIn,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingSettings)]
pub struct Settings {
    pub consent_mode: ConsentMode,
    /// Campaign emails sent per minute, at most.
    pub send_rate: i32,
    /// Count opens with a tracking image.
    pub track_opens: bool,
    /// Count clicks by sending links through Huxley.
    pub track_clicks: bool,
    /// Shown at the end of every campaign email, e.g. a postal address.
    pub footer: String,
    /// Campaign email's From name and address (none: the system mailer's).
    pub from_name: Option<String>,
    pub from_address: Option<String>,
    /// Where replies to campaign email go (none: the From address).
    pub reply_to: Option<String>,
    /// More domains the sender may use, besides the system mailer's and
    /// the mailboxes'.
    pub sender_domains: Vec<String>,
    /// The mailbox bounce reports arrive in (its purpose is
    /// `marketing_bounces`); its address is campaign email's Return-Path.
    pub bounce_mailbox_id: Option<Uuid>,
    pub bounce_mailbox_name: Option<String>,
    pub bounce_mailbox_address: Option<String>,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = MarketingSettingsInput)]
pub struct SettingsInput {
    pub consent_mode: ConsentMode,
    pub send_rate: i32,
    #[serde(default)]
    pub track_opens: bool,
    #[serde(default)]
    pub track_clicks: bool,
    #[serde(default)]
    pub footer: String,
    #[serde(default)]
    pub from_name: Option<String>,
    #[serde(default)]
    pub from_address: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub sender_domains: Vec<String>,
    #[serde(default)]
    pub bounce_mailbox_id: Option<Uuid>,
    pub version: i32,
}

/// The From (and Reply-To, Return-Path) campaign email goes out with, if
/// a marketing sender is set.
pub fn sender(s: &Settings) -> Option<huxley_email::Sender> {
    let address = s.from_address.as_deref()?;
    let from = match s.from_name.as_deref() {
        // Quoted, so commas and the like in the name are safe.
        Some(name) => format!(
            "\"{}\" <{address}>",
            name.replace(['\\', '"'], "").replace(['\r', '\n'], " ")
        ),
        None => address.to_owned(),
    };
    Some(huxley_email::Sender {
        from,
        reply_to: s.reply_to.clone(),
        return_path: s.bounce_mailbox_address.clone(),
        bounce_token: None,
    })
}

/// The domain of an address, lower-cased.
pub fn domain_of(address: &str) -> Option<String> {
    address
        .rsplit_once('@')
        .map(|(_, d)| d.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|d| !d.is_empty())
}

/// A domain name: letters, digits and hyphens in dot-separated labels.
pub fn valid_domain(d: &str) -> bool {
    d.len() <= 253
        && d.contains('.')
        && d.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// The domains campaign email may come from: the mailers' (`mailer_from`,
/// their From addresses), the mailboxes', and those added.
pub async fn sender_domains_allowed(
    conn: &mut PgConnection,
    mailer_from: &[String],
    added: &[String],
) -> MarketingResult<Vec<String>> {
    let mailboxes: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT lower(split_part(address, '@', 2)) FROM sd_mailboxes \
          WHERE archived_at IS NULL AND address LIKE '%@%'",
    )
    .fetch_all(conn)
    .await?;
    let mut out: Vec<String> = mailer_from
        .iter()
        .filter_map(|a| domain_of(a))
        .chain(mailboxes)
        .chain(added.iter().cloned())
        .filter(|d| !d.is_empty())
        .collect();
    out.sort();
    out.dedup();
    Ok(out)
}

pub async fn get(conn: &mut PgConnection) -> MarketingResult<Settings> {
    Ok(sqlx::query_as(
        "SELECT s.consent_mode, s.send_rate, s.track_opens, s.track_clicks, s.footer, s.from_name, \
                s.from_address, s.reply_to, s.sender_domains, s.bounce_mailbox_id, \
                m.name AS bounce_mailbox_name, m.address AS bounce_mailbox_address, s.version \
           FROM marketing_settings s LEFT JOIN sd_mailboxes m ON m.id = s.bounce_mailbox_id",
    )
    .fetch_one(conn)
    .await?)
}

/// The sender fields, checked.
struct Sender {
    from_name: Option<String>,
    from_address: Option<String>,
    reply_to: Option<String>,
    domains: Vec<String>,
}

/// Checks the sender: addresses, domains (the From's must be allowed) and
/// the bounce mailbox.
async fn check_sender(
    conn: &mut PgConnection,
    input: &SettingsInput,
    mailer_from: &[String],
) -> MarketingResult<Sender> {
    let mut domains: Vec<String> = Vec::new();
    for d in &input.sender_domains {
        let d = d.trim().trim_end_matches('.').to_ascii_lowercase();
        if d.is_empty() {
            continue;
        }
        if !valid_domain(&d) {
            return invalid("senderDomains", format!("{d} isn't a domain name"));
        }
        if !domains.contains(&d) {
            domains.push(d);
        }
    }
    if domains.len() > 20 {
        return invalid("senderDomains", "at most 20");
    }
    let from_name = text("fromName", input.from_name.as_deref(), 100)?;
    let from_address = match text("fromAddress", input.from_address.as_deref(), 320)? {
        Some(a) => Some(normalize_email(&a).ok_or(MarketingError::Invalid(
            "fromAddress",
            "an email address".into(),
        ))?),
        None => None,
    };
    let reply_to = match text("replyTo", input.reply_to.as_deref(), 320)? {
        Some(a) => Some(normalize_email(&a).ok_or(MarketingError::Invalid(
            "replyTo",
            "an email address".into(),
        ))?),
        None => None,
    };
    if from_address.is_none() && (from_name.is_some() || reply_to.is_some()) {
        return invalid("fromAddress", "set the From address too");
    }
    if let Some(address) = &from_address {
        let allowed = sender_domains_allowed(&mut *conn, mailer_from, &domains).await?;
        let domain = domain_of(address).unwrap_or_default();
        if !allowed.contains(&domain) {
            return invalid(
                "fromAddress",
                format!(
                    "{domain} isn't a domain Huxley sends or receives for: use one of {}, or add it to the sending domains once its SPF and DKIM are set up",
                    if allowed.is_empty() {
                        "(none yet)".to_owned()
                    } else {
                        allowed.join(", ")
                    }
                ),
            );
        }
    }
    if let Some(mailbox) = input.bounce_mailbox_id {
        let purpose: Option<String> = sqlx::query_scalar(
            "SELECT purpose FROM sd_mailboxes WHERE id = $1 AND archived_at IS NULL",
        )
        .bind(mailbox)
        .fetch_optional(&mut *conn)
        .await?;
        match purpose.as_deref() {
            Some("marketing_bounces") => {}
            Some(_) => {
                return invalid(
                    "bounceMailboxId",
                    "set the mailbox's purpose to bounce reports first",
                );
            }
            None => return invalid("bounceMailboxId", "not a mailbox"),
        }
    }
    Ok(Sender {
        from_name,
        from_address,
        reply_to,
        domains,
    })
}

/// Saves the settings. `mailer_from` are the system and marketing
/// mailers' From addresses, whose domains the marketing sender may use.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &SettingsInput,
    mailer_from: &[String],
) -> MarketingResult<Settings> {
    if !(1..=6000).contains(&input.send_rate) {
        return invalid("sendRate", "1 to 6000 a minute");
    }
    let footer = input.footer.trim();
    if footer.chars().count() > 1000 {
        return invalid("footer", "at most 1000 characters");
    }
    let Sender {
        from_name,
        from_address,
        reply_to,
        domains,
    } = check_sender(&mut *conn, input, mailer_from).await?;
    let done = sqlx::query(
        "UPDATE marketing_settings SET consent_mode = $2, send_rate = $3, track_opens = $4, \
            track_clicks = $5, footer = $6, from_name = $8, from_address = $9, reply_to = $10, \
            sender_domains = $11, bounce_mailbox_id = $12, \
            version = version + 1, updated_by = $7, updated_at = now() \
          WHERE version = $1",
    )
    .bind(input.version)
    .bind(input.consent_mode)
    .bind(input.send_rate)
    .bind(input.track_opens)
    .bind(input.track_clicks)
    .bind(footer)
    .bind(ctx.actor.id())
    .bind(&from_name)
    .bind(&from_address)
    .bind(&reply_to)
    .bind(&domains)
    .bind(input.bounce_mailbox_id)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(MarketingError::VersionConflict);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.settings_changed").details(json!({
            "consentMode": input.consent_mode,
            "sendRate": input.send_rate,
            "trackOpens": input.track_opens,
            "trackClicks": input.track_clicks,
            "fromAddress": from_address,
            "replyTo": reply_to,
            "senderDomains": domains,
            "bounceMailboxId": input.bounce_mailbox_id,
        })),
    )
    .await?;
    get(conn).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_are_checked() {
        assert!(valid_domain("mail.example.com"));
        assert!(!valid_domain("example"));
        assert!(!valid_domain("-bad.example.com"));
        assert!(!valid_domain("a b.example.com"));
        assert_eq!(
            domain_of("News@Example.COM").as_deref(),
            Some("example.com")
        );
    }
}
