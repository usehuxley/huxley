//! Bounce reports read from a mailbox (sc-330).
//!
//! Campaign email goes out with the bounce mailbox's address as its
//! envelope sender, so receiving servers send their delivery status
//! notifications (RFC 3464) there. Each message the mailbox receives is
//! read once: a permanent failure for an address a campaign email went to
//! in the last 30 days suppresses the address and marks the contact
//! bounced on that campaign. Reports for other addresses change nothing,
//! so a forged report can only suppress someone Huxley recently emailed.
//! Each suppressed address raises `marketing.email.bounced`.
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
use crate::members::{self, MemberStatus};

/// What one message said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// `bounced`, `delayed`, `unmatched` or `not_a_report`.
    pub outcome: &'static str,
    /// The addresses suppressed.
    pub bounced: Vec<String>,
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
        });
    }
    let recipients = huxley_mail::delivery_status(raw);
    let mut bounced = Vec::new();
    let mut delayed = false;
    let ctx = RequestContext::system(Via::System);
    for r in recipients.iter().flatten() {
        if !r.permanent() {
            delayed |= r.action == "delayed" || r.status.starts_with('4');
            continue;
        }
        // Campaign email sent to the address lately, and which campaigns.
        let sends: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT e.campaign_id, s.contact_id FROM marketing_email_sends s \
               JOIN marketing_emails e ON e.id = s.email_id \
              WHERE lower(s.address) = $1 AND s.status = 'sent' \
                AND s.sent_at > now() - interval '30 days'",
        )
        .bind(&r.address)
        .fetch_all(&mut *conn)
        .await?;
        if sends.is_empty() {
            continue;
        }
        let why = format!(
            "{} {}",
            r.status,
            r.diagnostic.as_deref().unwrap_or("bounce report")
        );
        consent::suppress(
            &mut *conn,
            &ctx,
            &r.address,
            SuppressionReason::Bounced,
            ConsentSource::Api,
            Some(why.trim()),
        )
        .await?;
        for &(campaign, contact) in &sends {
            sqlx::query(
                "UPDATE marketing_email_sends s SET status = 'bounced', error = $3 \
                   FROM marketing_emails e \
                  WHERE e.id = s.email_id AND e.campaign_id = $1 AND s.contact_id = $2 \
                    AND s.status = 'sent'",
            )
            .bind(campaign)
            .bind(contact)
            .bind(why.trim())
            .execute(&mut *conn)
            .await?;
            members::apply_status(
                &mut *conn,
                campaign,
                &[contact],
                MemberStatus::Bounced,
                None,
            )
            .await?;
        }
        announce(&mut *conn, email_id, org_id, r, &sends).await?;
        bounced.push(r.address.clone());
    }
    let outcome = match (&recipients, bounced.is_empty()) {
        (None, _) => "not_a_report",
        (Some(_), false) => "bounced",
        (Some(_), true) if delayed => "delayed",
        (Some(_), true) => "unmatched",
    };
    let reported: Vec<_> = recipients
        .iter()
        .flatten()
        .map(|r| json!({ "address": r.address, "action": r.action, "status": r.status }))
        .collect();
    sqlx::query(
        "INSERT INTO marketing_bounce_reports (email_id, org_id, outcome, recipients) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (email_id) DO NOTHING",
    )
    .bind(email_id)
    .bind(org_id)
    .bind(outcome)
    .bind(json!(reported))
    .execute(&mut *conn)
    .await?;
    if !bounced.is_empty() {
        tracing::info!(count = bounced.len(), "bounce report suppressed addresses");
    }
    Ok(Report { outcome, bounced })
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
    r: &huxley_mail::DsnRecipient,
    sends: &[(Uuid, Uuid)],
) -> MarketingResult<()> {
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: "marketing.email.bounced",
            org_id: Some(org_id),
            subject_type: "email",
            subject_id: email_id,
            payload: json!({
                "address": r.address,
                "status": r.status,
                "diagnostic": r.diagnostic,
                "campaignIds": sends.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
                "contactIds": sends.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            }),
        },
    )
    .await?;
    Ok(())
}
