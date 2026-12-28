//! Bounce reports read from a mailbox (sc-330, sc-337).
//!
//! Campaign email goes out with the bounce mailbox's address as its
//! envelope sender, so receiving servers send their delivery status
//! notifications (RFC 3464) there. Each message the mailbox receives is
//! read once. A permanent failure counts only if the report names a send
//! Huxley made:
//!
//! - **VERP**: the report was addressed to the send's own return path,
//!   `<bounce mailbox>+<token>@<domain>` (the token is random; it's looked
//!   up by its SHA-256, through a unique index), or
//! - **Message-ID**: the report's `Original-Message-ID`, or the returned
//!   message or headers, carry the send's own random Message-ID, or
//! - **header**: the returned message or headers carry the send's token in
//!   `X-Huxley-Bounce-Token` (sc-376; Microsoft Graph sends have no VERP
//!   return path, but keep the header).
//!
//! The failed address must be the send's (its final or original
//! recipient), or, when the report is about exactly one send and one
//! failed address, any (the send was forwarded and the forward failed).
//!
//! **Fallback**: sends made without a VERP return path (through Microsoft
//! Graph, which sends from the From mailbox, or before sc-337) can't be
//! named that way for sure: not every report returns the headers. For them
//! an address a campaign email went to in the last 30 days still counts,
//! as before. Sends with a VERP return path never match that way: a forged
//! report must carry the token or the Message-ID, which only the
//! recipient's mail system saw.
//!
//! A counted failure suppresses the address and marks the send and the
//! campaign member bounced; each suppressed address raises
//! `marketing.email.bounced`.
//!
//! The built-in Marketing bounces pack runs this, through
//! `core.marketing.process_bounce`, on `email.received` from the bounce
//! mailbox (ADR-011, sc-333); mail fetching doesn't call it itself.

use huxley_core::{RequestContext, Via};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::MarketingResult;
use crate::consent::{self, ConsentSource, SuppressionReason};
use crate::email::{bounce_token_hash, bounce_token_in};
use crate::members::{self, MemberStatus};

/// What one message said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// `bounced`, `delayed`, `unmatched` or `not_a_report`.
    pub outcome: &'static str,
    /// The addresses suppressed.
    pub bounced: Vec<String>,
    /// How it was tied to sends: `verp`, `message_id`, `header`,
    /// `recent_recipient`.
    pub matched_by: Vec<&'static str>,
}

/// A campaign send a report may be about.
#[derive(Debug, Clone, sqlx::FromRow)]
struct Send {
    email_id: Uuid,
    campaign_id: Uuid,
    contact_id: Uuid,
    address: String,
}

/// The sends with these tokens.
async fn by_tokens(conn: &mut PgConnection, tokens: &[Vec<u8>]) -> MarketingResult<Vec<Send>> {
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "SELECT s.email_id, e.campaign_id, s.contact_id, s.address \
           FROM marketing_email_sends s JOIN marketing_emails e ON e.id = s.email_id \
          WHERE s.bounce_token_hash = ANY($1) AND s.status = 'sent' AND s.address IS NOT NULL",
    )
    .bind(tokens)
    .fetch_all(&mut *conn)
    .await?)
}

/// The sends a report names: by VERP token, by Message-ID, and by the
/// token in the returned headers.
async fn named_sends(
    conn: &mut PgConnection,
    report: &huxley_mail::BounceReport,
) -> MarketingResult<Vec<(Send, &'static str)>> {
    let mut out: Vec<(Send, &'static str)> = Vec::new();
    let tokens: Vec<Vec<u8>> = report
        .addressed_to
        .iter()
        .filter_map(|a| bounce_token_in(a))
        .map(bounce_token_hash)
        .collect();
    out.extend(
        by_tokens(&mut *conn, &tokens)
            .await?
            .into_iter()
            .map(|s| (s, "verp")),
    );
    let by_id: Vec<Send> = if report.message_ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(
            "SELECT s.email_id, e.campaign_id, s.contact_id, s.address \
               FROM marketing_email_sends s JOIN marketing_emails e ON e.id = s.email_id \
              WHERE s.message_id = ANY($1) AND s.status = 'sent' AND s.address IS NOT NULL",
        )
        .bind(&report.message_ids)
        .fetch_all(&mut *conn)
        .await?
    };
    let headers: Vec<Vec<u8>> = report
        .bounce_tokens
        .iter()
        .filter(|t| t.len() == 40)
        .map(|t| bounce_token_hash(t))
        .collect();
    let by_header = by_tokens(&mut *conn, &headers).await?;
    let found = by_id
        .into_iter()
        .map(|s| (s, "message_id"))
        .chain(by_header.into_iter().map(|s| (s, "header")));
    for (s, how) in found {
        if !out
            .iter()
            .any(|(o, _)| o.email_id == s.email_id && o.contact_id == s.contact_id)
        {
            out.push((s, how));
        }
    }
    Ok(out)
}

/// Reads one message from the bounce mailbox (`raw` is the whole
/// message). Run in system scope. Reading the same message again does
/// nothing.
pub async fn process(
    conn: &mut PgConnection,
    email_id: Uuid,
    org_id: Uuid,
    raw: &[u8],
) -> MarketingResult<Report> {
    let done: Option<String> =
        sqlx::query_scalar("SELECT outcome FROM marketing_bounce_reports WHERE email_id = $1")
            .bind(email_id)
            .fetch_optional(&mut *conn)
            .await?;
    if done.is_some() {
        return Ok(Report {
            outcome: "unmatched",
            bounced: Vec::new(),
            matched_by: Vec::new(),
        });
    }
    let report = huxley_mail::bounce_report(raw);
    let named = match &report {
        Some(r) => named_sends(&mut *conn, r).await?,
        None => Vec::new(),
    };
    let failed: Vec<&huxley_mail::DsnRecipient> = report
        .iter()
        .flat_map(|r| &r.recipients)
        .filter(|r| r.permanent())
        .collect();
    let delayed = report
        .iter()
        .flat_map(|r| &r.recipients)
        .any(|r| !r.permanent() && (r.action == "delayed" || r.status.starts_with('4')));
    let mut bounced = Vec::new();
    let mut matched_by: Vec<&'static str> = Vec::new();
    let ctx = RequestContext::system(Via::System);
    for r in &failed {
        let mut sends: Vec<(&Send, &'static str)> = named
            .iter()
            .filter(|(s, _)| r.names(&s.address))
            .map(|(s, how)| (s, *how))
            .collect();
        // About exactly one send and one failure: the send was forwarded.
        if sends.is_empty() && named.len() == 1 && failed.len() == 1 {
            sends.push((&named[0].0, named[0].1));
        }
        let fallback: Vec<Send>;
        if sends.is_empty() {
            // Sends without a VERP return path: an address a campaign
            // email went to lately.
            fallback = sqlx::query_as(
                "SELECT s.email_id, e.campaign_id, s.contact_id, s.address \
                   FROM marketing_email_sends s JOIN marketing_emails e ON e.id = s.email_id \
                  WHERE lower(s.address) = $1 AND s.status = 'sent' \
                    AND NOT s.verp \
                    AND s.sent_at > now() - interval '30 days'",
            )
            .bind(&r.address)
            .fetch_all(&mut *conn)
            .await?;
            sends = fallback.iter().map(|s| (s, "recent_recipient")).collect();
        }
        if sends.is_empty() {
            continue;
        }
        for how in apply(&mut *conn, &ctx, email_id, org_id, r, &sends, &mut bounced).await? {
            if !matched_by.contains(&how) {
                matched_by.push(how);
            }
        }
    }
    let outcome = match (&report, bounced.is_empty()) {
        (None, _) => "not_a_report",
        (Some(_), false) => "bounced",
        (Some(_), true) if delayed => "delayed",
        (Some(_), true) => "unmatched",
    };
    let reported: Vec<_> = report
        .iter()
        .flat_map(|r| &r.recipients)
        .map(|r| json!({ "address": r.address, "action": r.action, "status": r.status }))
        .collect();
    sqlx::query(
        "INSERT INTO marketing_bounce_reports (email_id, org_id, outcome, recipients, matched_by) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (email_id) DO NOTHING",
    )
    .bind(email_id)
    .bind(org_id)
    .bind(outcome)
    .bind(json!(reported))
    .bind(&matched_by)
    .execute(&mut *conn)
    .await?;
    if !bounced.is_empty() {
        tracing::info!(
            count = bounced.len(),
            ?matched_by,
            "bounce report suppressed addresses"
        );
    }
    Ok(Report {
        outcome,
        bounced,
        matched_by,
    })
}

/// Suppresses the addresses of `sends` for the failure `r`, marks the sends
/// and their members bounced, and announces each address (adding it to
/// `bounced`). Returns how the sends were matched.
async fn apply(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    email_id: Uuid,
    org_id: Uuid,
    r: &huxley_mail::DsnRecipient,
    sends: &[(&Send, &'static str)],
    bounced: &mut Vec<String>,
) -> MarketingResult<Vec<&'static str>> {
    let why = format!(
        "{} {}",
        r.status,
        r.diagnostic.as_deref().unwrap_or("bounce report")
    );
    let why = why.trim();
    let mut addresses: Vec<&str> = sends.iter().map(|(s, _)| s.address.as_str()).collect();
    addresses.sort_unstable();
    addresses.dedup();
    for address in &addresses {
        consent::suppress(
            &mut *conn,
            ctx,
            address,
            SuppressionReason::Bounced,
            ConsentSource::Api,
            Some(why),
        )
        .await?;
    }
    let mut matched = Vec::new();
    for &(s, how) in sends {
        sqlx::query(
            "UPDATE marketing_email_sends SET status = 'bounced', error = $3 \
              WHERE email_id = $1 AND contact_id = $2 AND status = 'sent'",
        )
        .bind(s.email_id)
        .bind(s.contact_id)
        .bind(why)
        .execute(&mut *conn)
        .await?;
        members::apply_status(
            &mut *conn,
            s.campaign_id,
            &[s.contact_id],
            MemberStatus::Bounced,
            None,
        )
        .await?;
        matched.push(how);
    }
    for address in addresses {
        let of: Vec<&Send> = sends
            .iter()
            .map(|(s, _)| *s)
            .filter(|s| s.address == address)
            .collect();
        announce(&mut *conn, email_id, org_id, address, r, &of).await?;
        if !bounced.iter().any(|b| b == address) {
            bounced.push(address.to_owned());
        }
    }
    Ok(matched)
}

/// Whether `mailbox_id` is the marketing bounce mailbox.
pub async fn is_bounce_mailbox(conn: &mut PgConnection, mailbox_id: Uuid) -> MarketingResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM marketing_settings WHERE bounce_mailbox_id = $1)",
    )
    .bind(mailbox_id)
    .fetch_one(conn)
    .await?)
}

/// `marketing.email.bounced`, for an address a report suppressed.
async fn announce(
    conn: &mut PgConnection,
    email_id: Uuid,
    org_id: Uuid,
    address: &str,
    r: &huxley_mail::DsnRecipient,
    sends: &[&Send],
) -> MarketingResult<()> {
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: "marketing.email.bounced",
            org_id: Some(org_id),
            subject_type: "email",
            subject_id: email_id,
            payload: json!({
                "address": address,
                "status": r.status,
                "diagnostic": r.diagnostic,
                "campaignIds": sends.iter().map(|s| s.campaign_id).collect::<Vec<_>>(),
                "contactIds": sends.iter().map(|s| s.contact_id).collect::<Vec<_>>(),
            }),
        },
    )
    .await?;
    Ok(())
}
