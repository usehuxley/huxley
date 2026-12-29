//! Marketing consent and suppressions.
//!
//! - A contact's consent is **opted in**, **opted out**, or not recorded,
//!   with where it came from, when and who; every change is kept in
//!   `marketing_consent_history` and audited.
//! - **Suppressions** are by address and global: an unsubscribe or a hard
//!   bounce puts the address on the list, and campaign email never goes
//!   to it, whichever contact, campaign or organization it's for.
//! - Staff can't opt a contact back in after they unsubscribed
//!   themselves: only the person can, from an unsubscribe page.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{MarketingError, MarketingResult, normalize_email, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ConsentStatus {
    OptedIn,
    OptedOut,
}

/// Where a consent change came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ConsentSource {
    /// Set by staff.
    Manual,
    Import,
    /// A form the person filled in.
    Form,
    Api,
    Workflow,
    /// The unsubscribe page of a campaign email.
    EmailLink,
    /// A mail app's one-click unsubscribe.
    OneClick,
}

impl ConsentSource {
    /// Changes the person made themselves.
    fn by_the_person(self) -> bool {
        matches!(self, Self::EmailLink | Self::OneClick | Self::Form)
    }
}

/// Why an address is suppressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum SuppressionReason {
    Unsubscribed,
    Bounced,
    Complaint,
    Manual,
}

impl SuppressionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unsubscribed => "unsubscribed",
            Self::Bounced => "bounced",
            Self::Complaint => "complaint",
            Self::Manual => "manual",
        }
    }
}

/// A contact's consent, and whether their address is suppressed.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingConsent)]
pub struct Consent {
    pub contact_id: Uuid,
    /// Null: not recorded.
    pub status: Option<ConsentStatus>,
    pub source: Option<ConsentSource>,
    pub note: Option<String>,
    pub changed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub changed_at: Option<OffsetDateTime>,
    /// Why the contact's address gets no campaign email, if it doesn't.
    pub suppressed: Option<SuppressionReason>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingConsentChange)]
pub struct Change {
    pub status: Option<ConsentStatus>,
    pub source: String,
    pub note: Option<String>,
    pub changed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = MarketingConsentInput)]
pub struct ConsentInput {
    /// Null clears it (not recorded).
    pub status: Option<ConsentStatus>,
    /// Where it came from (default `manual`).
    #[serde(default)]
    pub source: Option<ConsentSource>,
    /// How it was given, e.g. "Asked at the QBR".
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Row {
    org_id: Uuid,
    email: Option<String>,
    status: Option<ConsentStatus>,
    source: Option<ConsentSource>,
    note: Option<String>,
    changed_by_name: Option<String>,
    changed_at: Option<OffsetDateTime>,
    suppressed: Option<SuppressionReason>,
}

async fn row(conn: &mut PgConnection, contact_id: Uuid) -> MarketingResult<Row> {
    sqlx::query_as(
        "SELECT c.org_id, c.email, k.status, k.source, k.note, u.display_name AS changed_by_name, \
                k.changed_at, marketing_suppression_reason(c.email) AS suppressed \
           FROM crm_contacts c \
           LEFT JOIN marketing_consents k ON k.contact_id = c.id \
           LEFT JOIN users u ON u.id = k.changed_by \
          WHERE c.id = $1",
    )
    .bind(contact_id)
    .fetch_optional(conn)
    .await?
    .ok_or(MarketingError::NotFound)
}

/// A contact's consent (not found if the contact can't be seen).
pub async fn get(conn: &mut PgConnection, contact_id: Uuid) -> MarketingResult<Consent> {
    let r = row(conn, contact_id).await?;
    Ok(Consent {
        contact_id,
        status: r.status,
        source: r.source,
        note: r.note,
        changed_by_name: r.changed_by_name,
        changed_at: r.changed_at,
        suppressed: r.suppressed,
    })
}

/// A contact's consent changes, newest first.
pub async fn history(conn: &mut PgConnection, contact_id: Uuid) -> MarketingResult<Vec<Change>> {
    Ok(sqlx::query_as(
        "SELECT h.status, h.source, h.note, u.display_name AS changed_by_name, h.changed_at \
           FROM marketing_consent_history h LEFT JOIN users u ON u.id = h.changed_by \
          WHERE h.contact_id = $1 ORDER BY h.changed_at DESC, h.id DESC LIMIT 200",
    )
    .bind(contact_id)
    .fetch_all(conn)
    .await?)
}

/// Records a contact's consent. Opting someone in who unsubscribed
/// themselves is refused unless the person does it (an unsubscribe page or
/// a form).
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    contact_id: Uuid,
    input: &ConsentInput,
) -> MarketingResult<Consent> {
    let note = text("note", input.note.as_deref(), 500)?;
    let source = input.source.unwrap_or(ConsentSource::Manual);
    let r = row(&mut *conn, contact_id).await?;
    if input.status == Some(ConsentStatus::OptedIn)
        && r.suppressed == Some(SuppressionReason::Unsubscribed)
        && !source.by_the_person()
    {
        return Err(MarketingError::Conflict(
            "They unsubscribed themselves, so only they can opt in again: from the \
             unsubscribe page of a campaign email, or a form."
                .into(),
        ));
    }
    if r.status == input.status && r.note == note {
        return get(conn, contact_id).await;
    }
    write(
        &mut *conn,
        ctx,
        contact_id,
        r.org_id,
        input.status,
        source,
        note.as_deref(),
    )
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.consent_changed")
            .org(r.org_id)
            .target("contact", contact_id)
            .details(json!({ "status": input.status, "previous": r.status, "source": source })),
    )
    .await?;
    // The person opting in again lifts their own unsubscribe.
    if input.status == Some(ConsentStatus::OptedIn)
        && source.by_the_person()
        && let Some(email) = r.email.as_deref().and_then(normalize_email)
    {
        lift(&mut *conn, &email).await?;
    }
    get(conn, contact_id).await
}

async fn write(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    contact_id: Uuid,
    org_id: Uuid,
    status: Option<ConsentStatus>,
    source: ConsentSource,
    note: Option<&str>,
) -> MarketingResult<()> {
    match status {
        Some(status) => {
            sqlx::query(
                "INSERT INTO marketing_consents (contact_id, org_id, status, source, note, changed_by) \
                 VALUES ($1, $2, $3, $4, $5, $6) \
                 ON CONFLICT (contact_id) DO UPDATE SET status = excluded.status, source = excluded.source, \
                    note = excluded.note, changed_by = excluded.changed_by, changed_at = now()",
            )
            .bind(contact_id)
            .bind(org_id)
            .bind(status)
            .bind(source)
            .bind(note)
            .bind(ctx.actor.id())
            .execute(&mut *conn)
            .await?;
        }
        None => {
            sqlx::query("DELETE FROM marketing_consents WHERE contact_id = $1")
                .bind(contact_id)
                .execute(&mut *conn)
                .await?;
        }
    }
    sqlx::query(
        "INSERT INTO marketing_consent_history (id, contact_id, org_id, status, source, note, changed_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(huxley_core::new_id())
    .bind(contact_id)
    .bind(org_id)
    .bind(status)
    .bind(source)
    .bind(note)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    // For workflows (sc-333): e.g. take an opted-out contact off a
    // sequence. Workflows can only opt people out, never in.
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: "marketing.consent.changed",
            org_id: Some(org_id),
            subject_type: "contact",
            subject_id: contact_id,
            payload: json!({
                "contactId": contact_id, "status": status, "source": source, "note": note,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Puts an address on the suppression list and opts out every contact with
/// it. Returns the contacts opted out. Run in system scope: it reaches
/// every contact with the address, wherever they are.
pub async fn suppress(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    email: &str,
    reason: SuppressionReason,
    source: ConsentSource,
    detail: Option<&str>,
) -> MarketingResult<Vec<Uuid>> {
    let Some(email) = normalize_email(email) else {
        return Ok(Vec::new());
    };
    sqlx::query(
        "INSERT INTO marketing_suppressions (email, reason, detail) VALUES ($1, $2, $3) \
         ON CONFLICT (email) DO UPDATE SET reason = excluded.reason, detail = excluded.detail, \
            created_at = now()",
    )
    .bind(&email)
    .bind(reason)
    .bind(detail.map(|d| d.chars().take(1000).collect::<String>()))
    .execute(&mut *conn)
    .await?;
    let contacts: Vec<(Uuid, Uuid, Option<ConsentStatus>)> = sqlx::query_as(
        "SELECT c.id, c.org_id, k.status FROM crm_contacts c \
           LEFT JOIN marketing_consents k ON k.contact_id = c.id \
          WHERE lower(btrim(c.email)) = $1",
    )
    .bind(&email)
    .fetch_all(&mut *conn)
    .await?;
    let note = match reason {
        SuppressionReason::Unsubscribed => None,
        SuppressionReason::Bounced => Some("The address bounced"),
        SuppressionReason::Complaint => Some("Marked as spam"),
        SuppressionReason::Manual => Some("Suppressed by staff"),
    };
    let mut changed = Vec::new();
    for (contact_id, org_id, status) in contacts {
        if status == Some(ConsentStatus::OptedOut) {
            continue;
        }
        write(
            &mut *conn,
            ctx,
            contact_id,
            org_id,
            Some(ConsentStatus::OptedOut),
            source,
            note,
        )
        .await?;
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("marketing.consent_changed")
                .org(org_id)
                .target("contact", contact_id)
                .details(json!({
                    "status": ConsentStatus::OptedOut,
                    "previous": status,
                    "source": source,
                    "suppressed": reason,
                })),
        )
        .await?;
        changed.push((contact_id, org_id));
    }
    // For workflows (sc-333), once for each organization whose contacts
    // it opted out (or for the instance when none).
    let mut orgs: Vec<Option<Uuid>> = changed.iter().map(|(_, o)| Some(*o)).collect();
    orgs.sort_unstable();
    orgs.dedup();
    if orgs.is_empty() {
        orgs.push(None);
    }
    for org in orgs {
        let contact_ids: Vec<Uuid> = changed
            .iter()
            .filter(|(_, o)| Some(*o) == org)
            .map(|(c, _)| *c)
            .collect();
        huxley_db::outbox::emit(
            &mut *conn,
            huxley_db::outbox::DomainEvent {
                event_type: "marketing.address.suppressed",
                org_id: org,
                subject_type: "marketing_suppression",
                subject_id: huxley_core::new_id(),
                payload: json!({
                    "email": email, "reason": reason, "source": source, "contactIds": contact_ids,
                }),
            },
        )
        .await?;
    }
    Ok(changed.into_iter().map(|(c, _)| c).collect())
}

/// Takes an address off the suppression list (the person subscribed
/// again).
async fn lift(conn: &mut PgConnection, email: &str) -> MarketingResult<()> {
    // The list is only writable in system scope; the definer below lets
    // the person's own opt-in lift it from any scope.
    sqlx::query("SELECT marketing_unsuppress($1)")
        .bind(email)
        .execute(conn)
        .await?;
    Ok(())
}

/// Why `email` is suppressed, if it is.
pub async fn suppression(
    conn: &mut PgConnection,
    email: &str,
) -> MarketingResult<Option<SuppressionReason>> {
    Ok(
        sqlx::query_scalar("SELECT marketing_suppression_reason($1)::text")
            .bind(email)
            .fetch_one(conn)
            .await
            .map(|r: Option<String>| {
                r.and_then(|r| match r.as_str() {
                    "unsubscribed" => Some(SuppressionReason::Unsubscribed),
                    "bounced" => Some(SuppressionReason::Bounced),
                    "complaint" => Some(SuppressionReason::Complaint),
                    "manual" => Some(SuppressionReason::Manual),
                    _ => None,
                })
            })?,
    )
}
