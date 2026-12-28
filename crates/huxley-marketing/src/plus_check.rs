//! The plus-addressing check (sc-376): VERP return paths
//! (`<bounce mailbox>+<token>@<domain>`, see [`crate::email`]) only work
//! if the bounce mailbox takes plus addresses. The check sends a probe to
//! such an address, through the marketing mailer, and watches the bounce
//! mailbox's mail for it:
//!
//! - it **arrived** (a message in the mailbox with the probe's
//!   Message-ID): plus addressing works;
//! - a **bounce report** for it came back to the mailbox (automatic mail
//!   that refers to the probe's Message-ID or names its token): the server
//!   refused the plus address;
//! - neither within [`WAIT`]: it didn't arrive (dropped, or the mailbox
//!   isn't being fetched).
//!
//! The probe's own return path is the bounce mailbox's plain address, so a
//! refusal comes back there. Only the latest probe matters.

use std::fmt::Write as _;

use serde::Serialize;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{MarketingError, MarketingResult, settings};

/// How long a probe may take to arrive before the check fails.
pub const WAIT: time::Duration = time::Duration::minutes(30);

/// Where the check stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = MarketingPlusCheckStatus)]
pub enum Status {
    /// Sent; not in the mailbox yet.
    Waiting,
    /// It arrived: the mailbox takes plus addresses.
    Passed,
    /// Refused, or it didn't arrive in time.
    Failed,
}

/// The latest plus-addressing check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingPlusCheck)]
pub struct PlusCheck {
    pub id: Uuid,
    /// The plus address the probe went to.
    pub address: String,
    /// The bounce mailbox it should arrive in.
    pub mailbox_id: Uuid,
    pub mailbox_name: String,
    pub mailbox_address: String,
    #[serde(with = "time::serde::rfc3339")]
    pub sent_at: OffsetDateTime,
    pub status: Status,
    /// When it arrived (passed) or the bounce report did (failed).
    #[serde(with = "time::serde::rfc3339::option")]
    pub settled_at: Option<OffsetDateTime>,
    /// What it means, and what to do.
    pub advice: String,
}

/// A probe to send: its address, token and Message-ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub address: String,
    pub token: String,
    pub message_id: String,
}

impl Probe {
    /// A new probe for the bounce mailbox at `mailbox`, with a Message-ID
    /// on `from`'s domain (the sender's, else the mailbox's).
    pub fn new(mailbox: &str, from: Option<&str>) -> MarketingResult<Self> {
        let invalid = || {
            MarketingError::Invalid(
                "bounceMailboxId",
                "the bounce mailbox's address isn't an email address".into(),
            )
        };
        let (local, domain) = mailbox.trim().rsplit_once('@').ok_or_else(invalid)?;
        // A mailbox that is itself a plus address: the probe adds its own.
        let local = local.split('+').next().unwrap_or(local);
        if local.is_empty() || domain.is_empty() {
            return Err(invalid());
        }
        let token = crate::email::hex_token(20);
        let id_domain = from
            .and_then(|f| f.rsplit_once('@'))
            .map_or(domain, |(_, d)| d)
            .to_ascii_lowercase();
        Ok(Self {
            address: format!("{local}+{token}@{domain}"),
            message_id: format!("hxp.{}@{id_domain}", crate::email::hex_token(16)),
            token,
        })
    }

    /// The message: from the marketing sender (else `mailer_from`, the
    /// mailer's own From), with the bounce mailbox's plain address as its
    /// return path, so a refusal comes back to it (SMTP; Microsoft Graph
    /// sends from the From mailbox).
    pub fn message(
        &self,
        s: &settings::Settings,
        mailbox: &str,
        mailer_from: Option<&str>,
    ) -> huxley_email::Email {
        let sender = settings::sender(s)
            .or_else(|| {
                mailer_from.map(|from| huxley_email::Sender {
                    from: from.to_owned(),
                    reply_to: None,
                    return_path: None,
                    bounce_token: None,
                })
            })
            .map(|mut sender| {
                sender.return_path = Some(mailbox.to_owned());
                sender.bounce_token = None;
                sender
            });
        let text = format!(
            "Huxley sent this to check that the marketing bounce mailbox ({mailbox}) takes plus addresses: \
             bounce reports for campaign email go to addresses like {}.\n\n\
             Huxley looks for it in the mailbox and shows the result under Settings → Marketing. \
             You can delete it.\n",
            self.address
        );
        huxley_email::Email {
            to: self.address.clone(),
            subject: "Huxley Plus-Addressing Check".into(),
            html: format!(
                "<p>{}</p>",
                huxley_email::escape_html(&text).replace("\n\n", "</p><p>")
            ),
            text,
            reply: None,
            attachments: Vec::new(),
            list_unsubscribe: None,
            sender,
            message_id: Some(self.message_id.clone()),
        }
    }
}

/// Keeps a probe that was just sent.
pub async fn record(
    conn: &mut PgConnection,
    mailbox_id: Uuid,
    probe: &Probe,
    sent_by: Option<Uuid>,
) -> MarketingResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO marketing_bounce_probes (id, mailbox_id, address, token, message_id, sent_by) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(mailbox_id)
    .bind(&probe.address)
    .bind(&probe.token)
    .bind(&probe.message_id)
    .bind(sent_by)
    .execute(conn)
    .await?;
    Ok(id)
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    address: String,
    mailbox_id: Uuid,
    mailbox_name: String,
    mailbox_address: String,
    sent_at: OffsetDateTime,
    arrived_at: Option<OffsetDateTime>,
    refused_at: Option<OffsetDateTime>,
    last_checked_at: Option<OffsetDateTime>,
    last_error: Option<String>,
    now: OffsetDateTime,
}

/// The latest check, and where it stands now. Run in system scope.
/// `keeps_return_path`: whether the marketing mailer sends with a VERP
/// return path at all (SMTP does; Microsoft Graph doesn't).
pub async fn latest(
    conn: &mut PgConnection,
    keeps_return_path: bool,
) -> MarketingResult<Option<PlusCheck>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT p.id, p.address, p.mailbox_id, m.name AS mailbox_name, m.address AS mailbox_address, \
                p.sent_at, m.last_checked_at, m.last_error, now() AS now, \
                (SELECT min(e.received_at) FROM sd_inbound_emails e \
                  WHERE e.mailbox_id = p.mailbox_id AND e.message_id = p.message_id) AS arrived_at, \
                (SELECT min(e.received_at) FROM sd_inbound_emails e \
                  WHERE e.mailbox_id = p.mailbox_id AND e.message_id <> p.message_id \
                    AND e.received_at >= p.sent_at AND e.automatic IS NOT NULL \
                    AND (p.message_id = ANY (e.in_reply_to || e.refs) \
                         OR strpos(lower(e.body_text), p.token) > 0)) AS refused_at \
           FROM marketing_bounce_probes p JOIN sd_mailboxes m ON m.id = p.mailbox_id \
          ORDER BY p.sent_at DESC, p.id DESC LIMIT 1",
    )
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|r| judge(r, keeps_return_path)))
}

fn judge(r: Row, keeps_return_path: bool) -> PlusCheck {
    let (status, settled_at, mut advice) = if let Some(at) = r.arrived_at {
        let mut advice = format!(
            "It arrived: {} takes plus addresses, so bounce reports can be matched to each send by its return address.",
            r.mailbox_address
        );
        if !keeps_return_path {
            advice.push_str(
                " Your marketing mailer is Microsoft Graph, though, which always sends from the From mailbox: \
                 its sends get no plus return address, and their bounce reports go to the From mailbox. \
                 Forward them from there to the bounce mailbox with a mail rule.",
            );
        }
        (Status::Passed, Some(at), advice)
    } else if let Some(at) = r.refused_at {
        (
            Status::Failed,
            Some(at),
            format!(
                "A bounce report came back for {}: the mail server doesn't take plus addresses. \
                 Turn plus addressing on for the mailbox (in Microsoft 365 it's on unless an administrator \
                 turned it off: Set-OrganizationConfig -DisablePlusAddressInRecipients $false; Google Workspace \
                 always takes them). Until then, bounce reports can only be matched by Message-ID.",
                r.address
            ),
        )
    } else if r.now - r.sent_at < WAIT {
        let mut advice = format!(
            "Sent. Waiting for it to arrive in {}: Huxley sees it the next time it fetches the mailbox.",
            r.mailbox_address
        );
        match r.last_checked_at {
            Some(at) if at >= r.sent_at => {
                advice.push_str(" It was fetched since, but the probe wasn't there yet.");
            }
            Some(_) | None => {}
        }
        (Status::Waiting, None, advice)
    } else {
        (
            Status::Failed,
            None,
            format!(
                "It didn't arrive in {} within {} minutes. Either the mail server doesn't take plus addresses \
                 (it may have dropped the message, or sent its bounce report somewhere else), or Huxley isn't \
                 fetching the mailbox: check it under Settings → Mailboxes. Until it works, bounce reports can \
                 only be matched by Message-ID.",
                r.mailbox_address,
                WAIT.whole_minutes()
            ),
        )
    };
    if status != Status::Passed
        && let Some(error) = r.last_error.as_deref().filter(|e| !e.is_empty())
    {
        let error: String = error.chars().take(300).collect();
        let _ = write!(advice, " The mailbox's last fetch failed: {error}");
    }
    PlusCheck {
        id: r.id,
        address: r.address,
        mailbox_id: r.mailbox_id,
        mailbox_name: r.mailbox_name,
        mailbox_address: r.mailbox_address,
        sent_at: r.sent_at,
        status,
        settled_at,
        advice,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Row {
        let now = OffsetDateTime::now_utc();
        Row {
            id: Uuid::nil(),
            address: "bounces+ab@acme.example".into(),
            mailbox_id: Uuid::nil(),
            mailbox_name: "Bounces".into(),
            mailbox_address: "bounces@acme.example".into(),
            sent_at: now - time::Duration::minutes(2),
            arrived_at: None,
            refused_at: None,
            last_checked_at: None,
            last_error: None,
            now,
        }
    }

    #[test]
    fn probes_go_to_a_plus_address() {
        let p = Probe::new("Bounces@Acme.example", Some("news@mail.acme.example")).unwrap();
        assert_eq!(p.token.len(), 40);
        assert_eq!(p.address, format!("Bounces+{}@Acme.example", p.token));
        assert!(p.message_id.starts_with("hxp."));
        assert!(p.message_id.ends_with("@mail.acme.example"));
        let p = Probe::new("bounces+x@acme.example", None).unwrap();
        assert!(p.address.starts_with("bounces+") && !p.address.contains("+x"));
        assert!(p.message_id.ends_with("@acme.example"));
        assert!(Probe::new("nobody", None).is_err());
        assert!(Probe::new("@acme.example", None).is_err());
    }

    #[test]
    fn where_a_check_stands() {
        let c = judge(row(), true);
        assert_eq!(c.status, Status::Waiting);
        assert!(c.advice.contains("Waiting"));

        let mut r = row();
        r.arrived_at = Some(r.now);
        let c = judge(r, true);
        assert_eq!(c.status, Status::Passed);
        assert!(!c.advice.contains("Graph"));
        let mut r = row();
        r.arrived_at = Some(r.now);
        assert!(judge(r, false).advice.contains("Microsoft Graph"));

        let mut r = row();
        r.refused_at = Some(r.now);
        r.last_error = Some("login failed".into());
        let c = judge(r, true);
        assert_eq!(c.status, Status::Failed);
        assert!(c.advice.contains("doesn't take plus addresses"));
        assert!(c.advice.contains("login failed"));

        let mut r = row();
        r.sent_at = r.now - WAIT - time::Duration::seconds(1);
        let c = judge(r, true);
        assert_eq!(c.status, Status::Failed);
        assert!(c.advice.contains("didn't arrive"));
    }
}
