//! Envelopes (ADR-136): a PDF, its recipients in steps, and the fields
//! each signer fills. Drafts are edited freely; sending fixes them.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use huxley_email::Email;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use sqlx::types::Json as SqlJson;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::mail::{self, Links};
use crate::pdf::PageSize;
use crate::trail::{self, Origin};
use crate::{SignError, SignResult, invalid};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = EnvelopeStatus)]
pub enum Status {
    Draft,
    Sent,
    Completed,
    Declined,
    Voided,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = EnvelopeSource)]
pub enum Source {
    Upload,
    Template,
    Quote,
    QuoteAcceptance,
    Agreement,
    Policy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RecipientRole)]
pub enum Role {
    Signer,
    Cc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RecipientKind)]
pub enum Kind {
    Staff,
    Contact,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RecipientStatus)]
pub enum RecipientStatus {
    Waiting,
    Sent,
    Viewed,
    Signed,
    Declined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = SignFieldKind)]
pub enum FieldKind {
    Signature,
    Initials,
    Date,
    Name,
    Text,
    Checkbox,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignRecipient)]
pub struct Recipient {
    pub id: Uuid,
    pub role: Role,
    pub step: i32,
    pub kind: Kind,
    pub user_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    pub name: String,
    pub email: String,
    pub template_role: Option<String>,
    pub status: RecipientStatus,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub viewed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub consented_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub signed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub declined_at: Option<OffsetDateTime>,
    pub decline_reason: Option<String>,
    pub verified_by: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub signature_kind: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_reminded_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignField)]
pub struct Field {
    pub id: Uuid,
    pub recipient_id: Uuid,
    pub kind: FieldKind,
    pub page: i32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub required: bool,
    pub label: String,
    pub value: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub filled_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: Uuid,
    org_id: Uuid,
    org_name: String,
    title: String,
    message: String,
    status: Status,
    source_kind: Source,
    source_id: Option<Uuid>,
    source_revision: Option<i32>,
    source_data: Json,
    template_id: Option<Uuid>,
    document_name: String,
    document_key: Option<String>,
    document_sha256: Option<String>,
    pages: SqlJson<Vec<PageSize>>,
    document_signed: bool,
    require_code: bool,
    reminder_days: Option<i32>,
    expires_at: Option<OffsetDateTime>,
    current_step: i32,
    sent_at: Option<OffsetDateTime>,
    completed_at: Option<OffsetDateTime>,
    declined_at: Option<OffsetDateTime>,
    voided_at: Option<OffsetDateTime>,
    void_reason: Option<String>,
    expired_at: Option<OffsetDateTime>,
    final_key: Option<String>,
    final_sha256: Option<String>,
    certificate_key: Option<String>,
    certificate_sha256: Option<String>,
    sealed_at: Option<OffsetDateTime>,
    seal_error: Option<String>,
    audit_hash: Option<String>,
    created_by: Option<Uuid>,
    created_by_name: Option<String>,
    created_at: OffsetDateTime,
}

/// An envelope with its recipients and fields.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub title: String,
    pub message: String,
    pub status: Status,
    pub source_kind: Source,
    pub source_id: Option<Uuid>,
    pub source_revision: Option<i32>,
    #[schema(value_type = Object)]
    pub source_data: Json,
    pub template_id: Option<Uuid>,
    pub document_name: String,
    #[serde(skip)]
    pub document_key: Option<String>,
    pub document_sha256: Option<String>,
    pub pages: Vec<PageSize>,
    /// The upload carried signatures, which signing here replaces.
    pub document_signed: bool,
    pub require_code: bool,
    pub reminder_days: Option<i32>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub current_step: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub declined_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub voided_at: Option<OffsetDateTime>,
    pub void_reason: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expired_at: Option<OffsetDateTime>,
    #[serde(skip)]
    pub final_key: Option<String>,
    pub final_sha256: Option<String>,
    #[serde(skip)]
    pub certificate_key: Option<String>,
    pub certificate_sha256: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sealed_at: Option<OffsetDateTime>,
    pub seal_error: Option<String>,
    /// The audit trail's head hash.
    pub audit_hash: Option<String>,
    pub created_by: Option<Uuid>,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub recipients: Vec<Recipient>,
    pub fields: Vec<Field>,
}

const SELECT: &str = "SELECT e.id, e.org_id, o.name AS org_name, e.title, e.message, e.status, e.source_kind, \
    e.source_id, e.source_revision, e.source_data, e.template_id, e.document_name, e.document_key, \
    e.document_sha256, e.pages, e.document_signed, e.require_code, e.reminder_days, e.expires_at, \
    e.current_step, e.sent_at, e.completed_at, e.declined_at, e.voided_at, e.void_reason, e.expired_at, \
    e.final_key, e.final_sha256, e.certificate_key, e.certificate_sha256, e.sealed_at, e.seal_error, \
    e.audit_hash, e.created_by, u.display_name AS created_by_name, e.created_at \
    FROM sign_envelopes e JOIN organizations o ON o.id = e.org_id LEFT JOIN users u ON u.id = e.created_by";

const RECIPIENTS: &str = "SELECT id, role, step, kind, user_id, contact_id, name, email, template_role, status, \
    sent_at, viewed_at, consented_at, signed_at, declined_at, decline_reason, verified_by, ip, user_agent, \
    signature_kind, last_reminded_at FROM sign_recipients WHERE envelope_id = $1 ORDER BY step, position, created_at";

const FIELDS: &str = "SELECT id, recipient_id, kind, page, x, y, width, height, required, label, value, filled_at \
    FROM sign_fields WHERE envelope_id = $1 ORDER BY page, position, y, x";

/// An envelope by id.
///
/// # Errors
/// [`SignError::NotFound`] when it doesn't exist or is out of scope.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> SignResult<Envelope> {
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE e.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(SignError::NotFound)?;
    let recipients = sqlx::query_as(RECIPIENTS)
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
    let fields = sqlx::query_as(FIELDS)
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
    Ok(Envelope {
        id: row.id,
        org_id: row.org_id,
        org_name: row.org_name,
        title: row.title,
        message: row.message,
        status: row.status,
        source_kind: row.source_kind,
        source_id: row.source_id,
        source_revision: row.source_revision,
        source_data: row.source_data,
        template_id: row.template_id,
        document_name: row.document_name,
        document_key: row.document_key,
        document_sha256: row.document_sha256,
        pages: row.pages.0,
        document_signed: row.document_signed,
        require_code: row.require_code,
        reminder_days: row.reminder_days,
        expires_at: row.expires_at,
        current_step: row.current_step,
        sent_at: row.sent_at,
        completed_at: row.completed_at,
        declined_at: row.declined_at,
        voided_at: row.voided_at,
        void_reason: row.void_reason,
        expired_at: row.expired_at,
        final_key: row.final_key,
        final_sha256: row.final_sha256,
        certificate_key: row.certificate_key,
        certificate_sha256: row.certificate_sha256,
        sealed_at: row.sealed_at,
        seal_error: row.seal_error,
        audit_hash: row.audit_hash,
        created_by: row.created_by,
        created_by_name: row.created_by_name,
        created_at: row.created_at,
        recipients,
        fields,
    })
}

/// The organization an envelope belongs to (for permission checks).
///
/// # Errors
/// Database errors.
pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> SignResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM sign_envelopes WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

/// An envelope in a list.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = EnvelopeSummary)]
pub struct Summary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub title: String,
    pub status: Status,
    pub source_kind: Source,
    pub source_id: Option<Uuid>,
    pub document_name: String,
    pub signers: i64,
    pub signed: i64,
    /// Names of the signers who still have to sign now.
    pub waiting_on: Vec<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub sealed: bool,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// What to list.
#[derive(Debug, Clone, Default, Deserialize, ToSchema, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Filter {
    pub status: Option<Status>,
    pub org_id: Option<Uuid>,
    pub source_kind: Option<Source>,
    pub source_id: Option<Uuid>,
    /// Words in the title or a recipient's name or email.
    pub q: Option<String>,
    /// Only those this person created.
    pub mine: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Envelopes in scope, newest first.
///
/// # Errors
/// Database errors.
pub async fn list(
    conn: &mut PgConnection,
    filter: &Filter,
    me: Option<Uuid>,
) -> SignResult<Vec<Summary>> {
    let q = filter
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            format!(
                "%{}%",
                s.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
    Ok(sqlx::query_as(
        "SELECT e.id, e.org_id, o.name AS org_name, e.title, e.status, e.source_kind, e.source_id, e.document_name, \
         (SELECT count(*) FROM sign_recipients r WHERE r.envelope_id = e.id AND r.role = 'signer') AS signers, \
         (SELECT count(*) FROM sign_recipients r WHERE r.envelope_id = e.id AND r.role = 'signer' AND r.status = 'signed') AS signed, \
         COALESCE((SELECT array_agg(r.name ORDER BY r.position) FROM sign_recipients r WHERE r.envelope_id = e.id \
           AND e.status = 'sent' AND r.role = 'signer' AND r.step = e.current_step AND r.status IN ('sent', 'viewed')), '{}') AS waiting_on, \
         e.sent_at, e.completed_at, e.expires_at, e.sealed_at IS NOT NULL AS sealed, u.display_name AS created_by_name, e.created_at \
         FROM sign_envelopes e JOIN organizations o ON o.id = e.org_id LEFT JOIN users u ON u.id = e.created_by \
         WHERE ($1::text IS NULL OR e.status = $1) \
           AND ($2::uuid IS NULL OR e.org_id IN (SELECT id FROM organizations WHERE path <@ (SELECT path FROM organizations WHERE id = $2))) \
           AND ($3::text IS NULL OR e.source_kind = $3) \
           AND ($4::uuid IS NULL OR e.source_id = $4) \
           AND ($5::text IS NULL OR e.title ILIKE $5 OR EXISTS (SELECT 1 FROM sign_recipients r WHERE r.envelope_id = e.id \
                AND (r.name ILIKE $5 OR r.email ILIKE $5))) \
           AND ($6::uuid IS NULL OR e.created_by = $6) \
         ORDER BY e.created_at DESC, e.id LIMIT $7 OFFSET $8",
    )
    .bind(filter.status)
    .bind(filter.org_id)
    .bind(filter.source_kind)
    .bind(filter.source_id)
    .bind(q)
    .bind(if filter.mine == Some(true) { me } else { None })
    .bind(filter.limit.unwrap_or(100).clamp(1, 500))
    .bind(filter.offset.unwrap_or(0).max(0))
    .fetch_all(conn)
    .await?)
}

/// The document of a new envelope, already stored.
#[derive(Debug, Clone)]
pub struct Document {
    pub name: String,
    pub key: String,
    pub sha256: String,
    pub pages: Vec<PageSize>,
    pub signed: bool,
}

/// A new draft.
#[derive(Debug, Clone)]
pub struct NewEnvelope {
    pub org_id: Uuid,
    pub title: String,
    pub message: String,
    pub source: Source,
    pub source_id: Option<Uuid>,
    pub source_revision: Option<i32>,
    pub source_data: Json,
    pub template_id: Option<Uuid>,
    pub document: Document,
    pub require_code: Option<bool>,
    pub reminder_days: Option<i32>,
    pub expires_at: Option<OffsetDateTime>,
}

fn title(t: &str) -> SignResult<String> {
    let t = t.trim();
    if t.is_empty() || t.chars().count() > 200 {
        return Err(invalid("title", "give it a title of up to 200 characters"));
    }
    Ok(t.to_owned())
}

fn check_options(
    message: &str,
    reminder_days: Option<i32>,
    expires_at: Option<OffsetDateTime>,
) -> SignResult<()> {
    if message.chars().count() > 4000 {
        return Err(invalid(
            "message",
            "the message is longer than 4000 characters",
        ));
    }
    if reminder_days.is_some_and(|d| !(1..=30).contains(&d)) {
        return Err(invalid("reminderDays", "remind every 1 to 30 days"));
    }
    if let Some(e) = expires_at {
        let now = OffsetDateTime::now_utc();
        if e <= now || e > now + Duration::days(366) {
            return Err(invalid(
                "expiresAt",
                "the expiry must be within the next year",
            ));
        }
    }
    Ok(())
}

/// Creates a draft.
///
/// # Errors
/// Invalid input or database errors.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    new: NewEnvelope,
) -> SignResult<Envelope> {
    let title = title(&new.title)?;
    check_options(&new.message, new.reminder_days, new.expires_at)?;
    let defaults = crate::settings::get(conn).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sign_envelopes (id, org_id, title, message, source_kind, source_id, source_revision, \
         source_data, template_id, document_name, document_key, document_sha256, pages, document_signed, \
         require_code, reminder_days, expires_at, created_by) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)",
    )
    .bind(id)
    .bind(new.org_id)
    .bind(&title)
    .bind(new.message.trim())
    .bind(new.source)
    .bind(new.source_id)
    .bind(new.source_revision)
    .bind(&new.source_data)
    .bind(new.template_id)
    .bind(crate::templates::file_name(&new.document.name))
    .bind(&new.document.key)
    .bind(&new.document.sha256)
    .bind(SqlJson(&new.document.pages))
    .bind(new.document.signed)
    .bind(new.require_code.unwrap_or(defaults.require_code))
    .bind(new.reminder_days.or(defaults.reminder_days))
    .bind(new.expires_at)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    trail::append(
        conn,
        id,
        "created",
        &Origin::staff(ctx),
        json!({"document": new.document.name, "documentSha256": new.document.sha256, "pages": new.document.pages.len(), "source": new.source}),
    )
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_envelope.created")
            .org(new.org_id)
            .target("sign_envelope", id)
            .details(json!({"title": title, "source": new.source, "sourceId": new.source_id})),
    )
    .await?;
    get(conn, id).await
}

fn draft(env: &Envelope) -> SignResult<()> {
    if env.status != Status::Draft {
        return Err(SignError::Conflict(
            "it has been sent: void it and make a copy to change it".into(),
        ));
    }
    Ok(())
}

/// Changes to a draft.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = EnvelopePatch)]
pub struct Patch {
    pub title: Option<String>,
    pub message: Option<String>,
    pub require_code: Option<bool>,
    /// `0` turns reminders off.
    pub reminder_days: Option<i32>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
}

/// Changes a draft.
///
/// # Errors
/// It isn't a draft, invalid input, or database errors.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    patch: Patch,
) -> SignResult<Envelope> {
    let env = get(conn, id).await?;
    draft(&env)?;
    let title = match &patch.title {
        Some(t) => self::title(t)?,
        None => env.title.clone(),
    };
    let message = patch.message.unwrap_or(env.message);
    let reminder_days = match patch.reminder_days {
        Some(0) => None,
        Some(d) => Some(d),
        None => env.reminder_days,
    };
    let expires_at = patch.expires_at.or(env.expires_at);
    check_options(&message, reminder_days, patch.expires_at)?;
    sqlx::query(
        "UPDATE sign_envelopes SET title = $2, message = $3, require_code = $4, reminder_days = $5, \
         expires_at = $6, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&title)
    .bind(message.trim())
    .bind(patch.require_code.unwrap_or(env.require_code))
    .bind(reminder_days)
    .bind(expires_at)
    .execute(&mut *conn)
    .await?;
    let _ = ctx;
    get(conn, id).await
}

/// A recipient as the sender gives it.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SignRecipientInput)]
pub struct RecipientInput {
    /// Keep this recipient (and its fields); omit for a new one.
    pub id: Option<Uuid>,
    #[serde(default = "signer")]
    pub role: Role,
    #[serde(default = "one")]
    pub step: i32,
    /// A person in Huxley.
    pub user_id: Option<Uuid>,
    /// A contact of the envelope's organization or one below it.
    pub contact_id: Option<Uuid>,
    /// For someone outside Huxley: their name and email.
    pub name: Option<String>,
    pub email: Option<String>,
    pub template_role: Option<String>,
}

fn signer() -> Role {
    Role::Signer
}
fn one() -> i32 {
    1
}

pub(crate) fn email_ok(e: &str) -> bool {
    let e = e.trim();
    e.len() <= 320
        && e.split_once('@').is_some_and(|(l, d)| {
            !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
        })
        && !e
            .chars()
            .any(|c| c.is_whitespace() || c == '<' || c == '>' || c == ',')
}

/// Resolves who a recipient is: name and email, from Huxley's records for
/// staff and contacts.
async fn resolve(
    conn: &mut PgConnection,
    org_id: Uuid,
    r: &RecipientInput,
) -> SignResult<(Kind, String, String)> {
    if let Some(user) = r.user_id {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT display_name, email FROM users WHERE id = $1 AND status = 'active' AND kind = 'human'",
        )
        .bind(user)
        .fetch_optional(&mut *conn)
        .await?;
        let (name, email) =
            row.ok_or_else(|| invalid("userId", "that person isn't an active user"))?;
        return Ok((Kind::Staff, name, email));
    }
    if let Some(contact) = r.contact_id {
        let row: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT btrim(first_name || ' ' || last_name), email FROM crm_contacts c \
             WHERE c.id = $1 AND c.archived_at IS NULL AND c.org_id IN \
             (SELECT id FROM organizations WHERE path <@ (SELECT path FROM organizations WHERE id = $2))",
        )
        .bind(contact)
        .bind(org_id)
        .fetch_optional(&mut *conn)
        .await?;
        let (name, email) = row.ok_or_else(|| {
            invalid(
                "contactId",
                "that contact isn't at this organization or one below it",
            )
        })?;
        let email = email
            .filter(|e| email_ok(e))
            .ok_or_else(|| invalid("contactId", format!("{name} has no email address")))?;
        return Ok((Kind::Contact, name, email));
    }
    let name = r.name.as_deref().map_or_default(str::trim);
    let email = r.email.as_deref().map_or_default(str::trim);
    if name.is_empty() || name.chars().count() > 200 {
        return Err(invalid("name", "give the recipient's name"));
    }
    if !email_ok(email) {
        return Err(invalid("email", format!("{email} isn't an email address")));
    }
    Ok((Kind::External, name.to_owned(), email.to_lowercase()))
}

/// Replaces a draft's recipients. Ones given with their `id` are kept
/// (with their fields); others are removed with theirs.
///
/// # Errors
/// It isn't a draft, invalid input, or database errors.
pub async fn set_recipients(
    conn: &mut PgConnection,
    id: Uuid,
    input: &[RecipientInput],
) -> SignResult<Envelope> {
    let env = get(conn, id).await?;
    draft(&env)?;
    if input.len() > 50 {
        return Err(invalid("recipients", "at most 50 recipients"));
    }
    let keep: Vec<Uuid> = input.iter().filter_map(|r| r.id).collect();
    if keep
        .iter()
        .any(|k| !env.recipients.iter().any(|r| r.id == *k))
    {
        return Err(invalid("recipients", "a recipient isn't on this envelope"));
    }
    sqlx::query("DELETE FROM sign_recipients WHERE envelope_id = $1 AND NOT (id = ANY($2))")
        .bind(id)
        .bind(&keep)
        .execute(&mut *conn)
        .await?;
    for (position, r) in input.iter().enumerate() {
        if !(1..=20).contains(&r.step) {
            return Err(invalid("step", "steps are 1 to 20"));
        }
        let (kind, name, email) = resolve(conn, env.org_id, r).await?;
        let position = i32::try_from(position).unwrap_or(0);
        if let Some(rid) = r.id {
            sqlx::query(
                "UPDATE sign_recipients SET role = $2, step = $3, position = $4, kind = $5, user_id = $6, \
                 contact_id = $7, name = $8, email = $9, template_role = $10 WHERE id = $1",
            )
            .bind(rid)
            .bind(r.role)
            .bind(r.step)
            .bind(position)
            .bind(kind)
            .bind(r.user_id)
            .bind(r.contact_id)
            .bind(&name)
            .bind(&email)
            .bind(&r.template_role)
            .execute(&mut *conn)
            .await?;
            if r.role == Role::Cc {
                sqlx::query("DELETE FROM sign_fields WHERE recipient_id = $1")
                    .bind(rid)
                    .execute(&mut *conn)
                    .await?;
            }
        } else {
            sqlx::query(
                "INSERT INTO sign_recipients (id, envelope_id, org_id, role, step, position, kind, user_id, \
                 contact_id, name, email, template_role) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
            )
            .bind(huxley_core::new_id())
            .bind(id)
            .bind(env.org_id)
            .bind(r.role)
            .bind(r.step)
            .bind(position)
            .bind(kind)
            .bind(r.user_id)
            .bind(r.contact_id)
            .bind(&name)
            .bind(&email)
            .bind(&r.template_role)
            .execute(&mut *conn)
            .await?;
        }
    }
    get(conn, id).await
}

/// A field as the sender places it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SignFieldInput)]
pub struct FieldInput {
    pub recipient_id: Uuid,
    pub kind: FieldKind,
    /// 1-based.
    pub page: i32,
    /// Fractions of the page as displayed, from its top left.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub label: String,
}

fn yes() -> bool {
    true
}

/// Checks a field's place on `pages`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_field(
    kind: FieldKind,
    page: i32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    label: &str,
    pages: usize,
) -> SignResult<()> {
    if page < 1 || usize::try_from(page).unwrap_or(usize::MAX) > pages {
        return Err(invalid("page", format!("the document has {pages} pages")));
    }
    let ok = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
    if !(ok(x) && ok(y) && ok(width) && ok(height))
        || width < 0.005
        || height < 0.005
        || x + width > 1.0001
        || y + height > 1.0001
    {
        return Err(invalid("fields", "a field is off the page"));
    }
    if label.chars().count() > 200 {
        return Err(invalid("label", "labels are up to 200 characters"));
    }
    let _ = kind;
    Ok(())
}

/// Replaces a draft's fields.
///
/// # Errors
/// It isn't a draft, invalid input, or database errors.
pub async fn set_fields(
    conn: &mut PgConnection,
    id: Uuid,
    input: &[FieldInput],
) -> SignResult<Envelope> {
    let env = get(conn, id).await?;
    draft(&env)?;
    if input.len() > 500 {
        return Err(invalid("fields", "at most 500 fields"));
    }
    sqlx::query("DELETE FROM sign_fields WHERE envelope_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    for (position, f) in input.iter().enumerate() {
        let Some(r) = env.recipients.iter().find(|r| r.id == f.recipient_id) else {
            return Err(invalid(
                "recipientId",
                "a field's recipient isn't on this envelope",
            ));
        };
        if r.role != Role::Signer {
            return Err(invalid("recipientId", "only signers have fields"));
        }
        check_field(
            f.kind,
            f.page,
            f.x,
            f.y,
            f.width,
            f.height,
            &f.label,
            env.pages.len(),
        )?;
        sqlx::query(
            "INSERT INTO sign_fields (id, envelope_id, org_id, recipient_id, kind, page, x, y, width, height, \
             required, label, position) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
        )
        .bind(huxley_core::new_id())
        .bind(id)
        .bind(env.org_id)
        .bind(f.recipient_id)
        .bind(f.kind)
        .bind(f.page)
        .bind(f.x)
        .bind(f.y)
        .bind(f.width)
        .bind(f.height)
        .bind(f.required || f.kind == FieldKind::Signature)
        .bind(f.label.trim())
        .bind(i32::try_from(position).unwrap_or(0))
        .execute(&mut *conn)
        .await?;
    }
    get(conn, id).await
}

/// Generates a signing link's token and stores its hash.
pub(crate) async fn new_link(
    conn: &mut PgConnection,
    recipient: Uuid,
    envelope: Uuid,
    org_id: Uuid,
    via: &str,
    expires_at: OffsetDateTime,
) -> SignResult<String> {
    use base64::Engine as _;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| SignError::Internal(e.to_string()))?;
    let token = format!(
        "{}{}",
        crate::LINK_PREFIX,
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    );
    sqlx::query(
        "INSERT INTO sign_links (id, recipient_id, envelope_id, org_id, token_hash, issued_via, expires_at) \
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(huxley_core::new_id())
    .bind(recipient)
    .bind(envelope)
    .bind(org_id)
    .bind(crate::sha256_hex(token.as_bytes()))
    .bind(via)
    .bind(expires_at)
    .execute(conn)
    .await?;
    Ok(token)
}

/// The portal's address for an envelope's organization.
///
/// # Errors
/// [`SignError::Conflict`] when no portal address is set.
pub async fn links_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    fallback: Option<&str>,
) -> SignResult<Links> {
    let base = huxley_notify::announcements::portal_base(conn, org_id, fallback)
        .await
        .ok_or_else(|| {
            SignError::Conflict(
                "signing links go to the client portal: set its address (the portal domain, or http.portal_public_url) first"
                    .into(),
            )
        })?;
    Ok(Links { base })
}

/// The sender's name as signers see it: the person and their company.
pub(crate) async fn sender_name(conn: &mut PgConnection, env: &Envelope) -> String {
    let company: Option<String> =
        sqlx::query_scalar("SELECT name FROM organizations WHERE parent_id IS NULL")
            .fetch_optional(&mut *conn)
            .await
            .ok()
            .flatten();
    match (&env.created_by_name, company) {
        (Some(p), Some(c)) => format!("{p} ({c})"),
        (Some(p), None) => p.clone(),
        (None, Some(c)) => c,
        (None, None) => "Huxley".into(),
    }
}

/// The event payload for workflows.
pub(crate) fn event_payload(env: &Envelope, recipient: Option<&Recipient>) -> Json {
    let mut p = json!({
        "envelopeId": env.id,
        "title": env.title,
        "orgId": env.org_id,
        "status": env.status,
        "sourceKind": env.source_kind,
        "sourceId": env.source_id,
        "templateId": env.template_id,
    });
    if let Some(r) = recipient {
        p["recipient"] = json!({
            "id": r.id, "name": r.name, "email": r.email, "kind": r.kind, "step": r.step,
            "userId": r.user_id, "contactId": r.contact_id,
        });
    }
    p
}

pub(crate) async fn emit(
    conn: &mut PgConnection,
    env: &Envelope,
    event: &str,
    recipient: Option<&Recipient>,
    extra: Option<Json>,
) -> SignResult<()> {
    let mut payload = event_payload(env, recipient);
    if let (Some(Json::Object(extra)), Json::Object(p)) = (extra, &mut payload) {
        p.extend(extra);
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(env.org_id),
            subject_type: "sign_envelope",
            subject_id: env.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

/// Emails a step's signers their links, and tells staff signers in the
/// app. Returns the emails to send.
pub(crate) async fn start_step(
    conn: &mut PgConnection,
    env: &Envelope,
    step: i32,
    links: &Links,
    origin: &Origin,
) -> SignResult<Vec<Email>> {
    sqlx::query("UPDATE sign_envelopes SET current_step = $2, updated_at = now() WHERE id = $1")
        .bind(env.id)
        .bind(step)
        .execute(&mut *conn)
        .await?;
    let sender = sender_name(conn, env).await;
    let expires = env
        .expires_at
        .unwrap_or_else(|| OffsetDateTime::now_utc() + Duration::days(30));
    let mut out = Vec::new();
    for r in env.recipients.iter().filter(|r| {
        r.role == Role::Signer && r.step == step && r.status == RecipientStatus::Waiting
    }) {
        let token = new_link(conn, r.id, env.id, env.org_id, "email", expires).await?;
        sqlx::query("UPDATE sign_recipients SET status = 'sent', sent_at = now() WHERE id = $1")
            .bind(r.id)
            .execute(&mut *conn)
            .await?;
        out.push(mail::invite(
            &r.email,
            &r.name,
            &sender,
            &env.title,
            &env.message,
            &links.sign(&token),
            env.expires_at,
            false,
        ));
        trail::append(
            conn,
            env.id,
            "emailed",
            origin,
            json!({"recipient": r.id, "name": r.name, "email": r.email, "step": step}),
        )
        .await?;
        if let Some(user) = r.user_id {
            let link = format!("/signing/mine?open={}", r.id);
            huxley_notify::notify(
                conn,
                huxley_notify::Notice {
                    user_id: user,
                    kind: huxley_notify::kinds::ENVELOPE_TO_SIGN,
                    title: &format!("Waiting for your signature: {}", env.title),
                    body: &format!("{sender} sent it to you to sign."),
                    link: Some(&link),
                },
            )
            .await
            .map_err(|e| SignError::Internal(e.to_string()))?;
        }
    }
    Ok(out)
}

/// What sending did.
#[derive(Debug)]
pub struct Sent {
    pub envelope: Envelope,
    pub mail: Vec<Email>,
}

/// Sends a draft: checks it, gives signers without fields a signature
/// field on the last page, fixes the document's hash in the trail, and
/// emails the first step.
///
/// # Errors
/// Not a draft, nothing to send, or database errors.
pub async fn send(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    links: &Links,
    scanned_ok: bool,
) -> SignResult<Sent> {
    let env = get(conn, id).await?;
    draft(&env)?;
    if env.document_key.is_none() || env.pages.is_empty() {
        return Err(SignError::Conflict("add a document first".into()));
    }
    if !scanned_ok {
        return Err(SignError::Conflict(
            "the document hasn't passed the malware scan yet".into(),
        ));
    }
    let signers: Vec<&Recipient> = env
        .recipients
        .iter()
        .filter(|r| r.role == Role::Signer)
        .collect();
    if signers.is_empty() {
        return Err(SignError::Conflict("add at least one signer".into()));
    }
    let defaults = crate::settings::get(conn).await?;
    let expires_at = env.expires_at.unwrap_or_else(|| {
        OffsetDateTime::now_utc() + Duration::days(i64::from(defaults.expiry_days))
    });
    // Signers without fields sign on the last page.
    let last_page = i32::try_from(env.pages.len()).unwrap_or(1);
    for (i, s) in signers
        .iter()
        .filter(|s| {
            !env.fields
                .iter()
                .any(|f| f.recipient_id == s.id && f.kind == FieldKind::Signature)
        })
        .enumerate()
    {
        let row = f64::from(u32::try_from(i % 8).unwrap_or(0));
        sqlx::query(
            "INSERT INTO sign_fields (id, envelope_id, org_id, recipient_id, kind, page, x, y, width, height, \
             required, label, position) VALUES ($1,$2,$3,$4,'signature',$5,0.55,$6,0.35,0.06,true,'',1000)",
        )
        .bind(huxley_core::new_id())
        .bind(id)
        .bind(env.org_id)
        .bind(s.id)
        .bind(last_page)
        .bind(0.86 - row * 0.08)
        .execute(&mut *conn)
        .await?;
    }
    let first = signers.iter().map(|s| s.step).min().unwrap_or(1);
    let next_reminder = env
        .reminder_days
        .map(|d| OffsetDateTime::now_utc() + Duration::days(i64::from(d)));
    sqlx::query(
        "UPDATE sign_envelopes SET status = 'sent', sent_at = now(), sent_by = $2, expires_at = $3, \
         next_reminder_at = $4, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(ctx.actor.id())
    .bind(expires_at)
    .bind(next_reminder)
    .execute(&mut *conn)
    .await?;
    let origin = Origin::staff(ctx);
    trail::append(
        conn,
        id,
        "sent",
        &origin,
        json!({
            "documentSha256": env.document_sha256,
            "signers": signers.iter().map(|s| json!({"id": s.id, "name": s.name, "email": s.email, "step": s.step, "kind": s.kind})).collect::<Vec<_>>(),
            "expiresAt": expires_at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default(),
            "requireCode": env.require_code,
        }),
    )
    .await?;
    let env = get(conn, id).await?;
    let mail = start_step(conn, &env, first, links, &origin).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_envelope.sent")
            .org(env.org_id)
            .target("sign_envelope", id)
            .details(json!({"title": env.title, "documentSha256": env.document_sha256, "signers": signers.len()})),
    )
    .await?;
    let env = get(conn, id).await?;
    emit(conn, &env, "envelope.sent", None, None).await?;
    Ok(Sent {
        envelope: env,
        mail,
    })
}

fn open(env: &Envelope) -> SignResult<()> {
    if env.status != Status::Sent {
        return Err(SignError::Conflict(
            "it isn't waiting for signatures".into(),
        ));
    }
    Ok(())
}

/// Emails to tell people still due to sign that the envelope stopped.
pub(crate) fn stopped_mail(env: &Envelope, why: &str, except: Option<Uuid>) -> Vec<Email> {
    env.recipients
        .iter()
        .filter(|r| {
            r.role == Role::Signer
                && matches!(r.status, RecipientStatus::Sent | RecipientStatus::Viewed)
                && Some(r.id) != except
        })
        .map(|r| mail::stopped(&r.email, &r.name, &env.title, why))
        .collect()
}

/// Voids a sent envelope.
///
/// # Errors
/// It isn't waiting for signatures, or database errors.
pub async fn void(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reason: &str,
) -> SignResult<Sent> {
    let env = get(conn, id).await?;
    open(&env)?;
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > 2000 {
        return Err(invalid("reason", "say why it's voided"));
    }
    sqlx::query(
        "UPDATE sign_envelopes SET status = 'voided', voided_at = now(), void_reason = $2, \
         next_reminder_at = NULL, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(reason)
    .execute(&mut *conn)
    .await?;
    trail::append(
        conn,
        id,
        "voided",
        &Origin::staff(ctx),
        json!({"reason": reason}),
    )
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_envelope.voided")
            .org(env.org_id)
            .target("sign_envelope", id)
            .details(json!({"title": env.title, "reason": reason})),
    )
    .await?;
    let mail = stopped_mail(
        &env,
        &format!("“{}” was withdrawn by the sender: {reason}", env.title),
        None,
    );
    let env = get(conn, id).await?;
    emit(
        conn,
        &env,
        "envelope.voided",
        None,
        Some(json!({"reason": reason})),
    )
    .await?;
    Ok(Sent {
        envelope: env,
        mail,
    })
}

/// Reminds the current step's signers now (each at most once an hour).
///
/// # Errors
/// It isn't waiting for signatures, or database errors.
pub async fn remind(
    conn: &mut PgConnection,
    origin: &Origin,
    id: Uuid,
    links: &Links,
    only: Option<Uuid>,
) -> SignResult<Vec<Email>> {
    let env = get(conn, id).await?;
    open(&env)?;
    let sender = sender_name(conn, &env).await;
    let now = OffsetDateTime::now_utc();
    let expires = env.expires_at.unwrap_or(now + Duration::days(30));
    let mut out = Vec::new();
    for r in env.recipients.iter().filter(|r| {
        r.role == Role::Signer
            && r.step == env.current_step
            && matches!(r.status, RecipientStatus::Sent | RecipientStatus::Viewed)
            && only.is_none_or(|o| o == r.id)
            && r.last_reminded_at
                .or(r.sent_at)
                .is_none_or(|t| t < now - Duration::hours(1))
    }) {
        let token = new_link(conn, r.id, env.id, env.org_id, "email", expires).await?;
        sqlx::query("UPDATE sign_recipients SET last_reminded_at = now() WHERE id = $1")
            .bind(r.id)
            .execute(&mut *conn)
            .await?;
        out.push(mail::invite(
            &r.email,
            &r.name,
            &sender,
            &env.title,
            &env.message,
            &links.sign(&token),
            env.expires_at,
            true,
        ));
        trail::append(
            conn,
            env.id,
            "reminded",
            origin,
            json!({"recipient": r.id, "name": r.name}),
        )
        .await?;
    }
    if out.is_empty() && only.is_some() {
        return Err(SignError::Conflict(
            "they were reminded less than an hour ago, or don't need to sign now".into(),
        ));
    }
    if !out.is_empty() {
        // For workflows (sc-333): who was reminded (by hand, on schedule
        // or by `core.sign.remind`).
        let reminded: Vec<&str> = out.iter().map(|m| m.to.as_str()).collect();
        emit(
            conn,
            &env,
            "envelope.reminded",
            None,
            Some(json!({ "reminded": reminded.len(), "emails": reminded })),
        )
        .await?;
    }
    Ok(out)
}

/// Deletes a draft. Returns the document's storage key when nothing else
/// uses it.
///
/// # Errors
/// It isn't a draft, or database errors.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> SignResult<Option<String>> {
    let env = get(conn, id).await?;
    draft(&env)?;
    sqlx::query("DELETE FROM sign_envelopes WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_envelope.deleted")
            .org(env.org_id)
            .target("sign_envelope", id)
            .details(json!({"title": env.title})),
    )
    .await?;
    let Some(key) = env.document_key else {
        return Ok(None);
    };
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sign_envelopes WHERE document_key = $1) \
         OR EXISTS (SELECT 1 FROM sign_templates WHERE document_key = $1)",
    )
    .bind(&key)
    .fetch_one(&mut *conn)
    .await?;
    Ok((!used).then_some(key))
}

/// A new draft with the same document, recipients and fields.
///
/// # Errors
/// Database errors.
pub async fn copy(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> SignResult<Envelope> {
    let env = get(conn, id).await?;
    let new = create(
        conn,
        ctx,
        NewEnvelope {
            org_id: env.org_id,
            title: env.title.clone(),
            message: env.message.clone(),
            source: env.source_kind,
            source_id: env.source_id,
            source_revision: env.source_revision,
            source_data: env.source_data.clone(),
            template_id: env.template_id,
            document: Document {
                name: env.document_name.clone(),
                key: env.document_key.clone().ok_or(SignError::NotFound)?,
                sha256: env.document_sha256.clone().unwrap_or_default(),
                pages: env.pages.clone(),
                signed: env.document_signed,
            },
            require_code: Some(env.require_code),
            reminder_days: env.reminder_days,
            expires_at: None,
        },
    )
    .await?;
    let mut map = std::collections::HashMap::new();
    for r in &env.recipients {
        let rid = huxley_core::new_id();
        map.insert(r.id, rid);
        sqlx::query(
            "INSERT INTO sign_recipients (id, envelope_id, org_id, role, step, position, kind, user_id, \
             contact_id, name, email, template_role) \
             SELECT $1, $2, org_id, role, step, position, kind, user_id, contact_id, name, email, template_role \
             FROM sign_recipients WHERE id = $3",
        )
        .bind(rid)
        .bind(new.id)
        .bind(r.id)
        .execute(&mut *conn)
        .await?;
    }
    for f in &env.fields {
        sqlx::query(
            "INSERT INTO sign_fields (id, envelope_id, org_id, recipient_id, kind, page, x, y, width, height, \
             required, label, position) \
             SELECT $1, $2, org_id, $3, kind, page, x, y, width, height, required, label, position \
             FROM sign_fields WHERE id = $4",
        )
        .bind(huxley_core::new_id())
        .bind(new.id)
        .bind(map[&f.recipient_id])
        .bind(f.id)
        .execute(&mut *conn)
        .await?;
    }
    get(conn, new.id).await
}

/// Something waiting for a person's signature.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignWaiting)]
pub struct Waiting {
    pub recipient_id: Uuid,
    pub envelope_id: Uuid,
    pub title: String,
    pub org_name: String,
    pub sender: Option<String>,
    pub status: RecipientStatus,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// Signed and sealed: the signed copy can be downloaded.
    pub completed: bool,
}

/// What's waiting for a staff member (`user`) or a contact (`contact`),
/// and what they signed recently.
///
/// # Errors
/// Database errors.
pub async fn waiting(
    conn: &mut PgConnection,
    user: Option<Uuid>,
    contact: Option<Uuid>,
) -> SignResult<Vec<Waiting>> {
    Ok(sqlx::query_as(
        "SELECT r.id AS recipient_id, e.id AS envelope_id, e.title, o.name AS org_name, u.display_name AS sender, \
         r.status, r.sent_at, e.expires_at, (e.status = 'completed' AND e.sealed_at IS NOT NULL) AS completed \
         FROM sign_recipients r JOIN sign_envelopes e ON e.id = r.envelope_id JOIN organizations o ON o.id = e.org_id \
         LEFT JOIN users u ON u.id = e.created_by \
         WHERE (($1::uuid IS NOT NULL AND r.user_id = $1) OR ($2::uuid IS NOT NULL AND r.contact_id = $2)) \
           AND ((e.status = 'sent' AND r.role = 'signer' AND r.step = e.current_step AND r.status IN ('sent', 'viewed')) \
             OR (e.status = 'completed' AND e.completed_at > now() - interval '30 days')) \
         ORDER BY e.status = 'completed', r.sent_at DESC NULLS LAST LIMIT 200",
    )
    .bind(user)
    .bind(contact)
    .fetch_all(conn)
    .await?)
}

/// A short-lived link (one hour) for a recipient signing from inside the
/// app or the portal; the caller has checked it's them.
///
/// # Errors
/// Nothing for them to open, or database errors.
pub async fn open_link(conn: &mut PgConnection, recipient: Uuid, via: &str) -> SignResult<String> {
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT e.id, e.org_id FROM sign_recipients r JOIN sign_envelopes e ON e.id = r.envelope_id \
         WHERE r.id = $1 AND (e.status = 'sent' OR (e.status = 'completed' AND e.sealed_at IS NOT NULL))",
    )
    .bind(recipient)
    .fetch_optional(&mut *conn)
    .await?;
    let (envelope, org) = row.ok_or(SignError::NotFound)?;
    new_link(
        conn,
        recipient,
        envelope,
        org,
        via,
        OffsetDateTime::now_utc() + Duration::hours(1),
    )
    .await
}

/// The malware scanner's operator deleted a document: a draft envelope
/// or template goes with it, an envelope out for signature is voided.
/// Returns emails to send and storage keys to delete.
pub async fn drop_document(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    record: Uuid,
    key: &str,
) -> SignResult<(Vec<Email>, Vec<String>)> {
    if let Some(env) = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM sign_envelopes WHERE id = $1 AND document_key = $2",
    )
    .bind(record)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?
    {
        let e = get(conn, env).await?;
        return match e.status {
            Status::Draft => Ok((
                Vec::new(),
                delete(conn, ctx, env).await?.into_iter().collect(),
            )),
            Status::Sent => {
                let sent = void(
                    conn,
                    ctx,
                    env,
                    "The document was removed by the malware scanner.",
                )
                .await?;
                Ok((sent.mail, vec![key.to_owned()]))
            }
            _ => Ok((Vec::new(), Vec::new())),
        };
    }
    let template: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM sign_templates WHERE id = $1 AND document_key = $2")
            .bind(record)
            .bind(key)
            .fetch_optional(&mut *conn)
            .await?;
    if let Some(t) = template {
        return Ok((
            Vec::new(),
            crate::templates::delete(conn, ctx, t)
                .await?
                .into_iter()
                .collect(),
        ));
    }
    Ok((Vec::new(), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_are_checked() {
        assert!(email_ok("a@b.co"));
        assert!(!email_ok("a@b"));
        assert!(!email_ok("a b@c.de"));
        assert!(!email_ok("<a@b.co>"));
    }

    #[test]
    fn fields_must_be_on_the_page() {
        assert!(check_field(FieldKind::Text, 1, 0.1, 0.1, 0.2, 0.05, "", 1).is_ok());
        assert!(check_field(FieldKind::Text, 2, 0.1, 0.1, 0.2, 0.05, "", 1).is_err());
        assert!(check_field(FieldKind::Text, 1, 0.9, 0.1, 0.2, 0.05, "", 1).is_err());
        assert!(check_field(FieldKind::Text, 1, f64::NAN, 0.1, 0.2, 0.05, "", 1).is_err());
    }
}
