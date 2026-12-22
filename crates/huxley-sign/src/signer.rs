//! What a signer does through their link (ADR-136): open the envelope,
//! enter an emailed code if asked, consent to electronic records, read and
//! download the document, then sign their fields or decline.
//!
//! The API looks a link up by its token's hash ([`lookup`], the only
//! query outside the envelope's organization), then works in a
//! transaction scoped to that organization.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_email::Email;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::envelopes::{
    self, Envelope, FieldKind, Recipient, RecipientStatus, Role, Source, Status,
};
use crate::mail::{self, Links};
use crate::pdf::PageSize;
use crate::trail::{self, Origin};
use crate::{SignError, SignResult, invalid};

/// Most codes emailed per link per hour.
const CODES_PER_HOUR: i32 = 5;
/// Wrong codes allowed before a new one is needed.
const CODE_TRIES: i32 = 5;
/// Largest signature or initials image, in bytes.
pub const MAX_SIGNATURE_BYTES: usize = 200 * 1024;

/// A link found by its token.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Link {
    pub id: Uuid,
    pub recipient_id: Uuid,
    pub envelope_id: Uuid,
    pub org_id: Uuid,
    pub issued_via: String,
    pub expires_at: OffsetDateTime,
    pub verified_at: Option<OffsetDateTime>,
    pub code_hash: Option<String>,
    pub code_expires_at: Option<OffsetDateTime>,
    pub code_attempts: i32,
    pub code_sent_at: Option<OffsetDateTime>,
    pub codes_sent: i32,
    pub codes_window_at: Option<OffsetDateTime>,
}

/// Finds a live link by its token (any organization). Unknown, malformed
/// and expired tokens are all `NotFound`.
///
/// # Errors
/// [`SignError::NotFound`], or database errors.
pub async fn lookup(conn: &mut PgConnection, token: &str) -> SignResult<Link> {
    if !looks_valid(token) {
        return Err(SignError::NotFound);
    }
    sqlx::query_as(
        "SELECT id, recipient_id, envelope_id, org_id, issued_via, expires_at, verified_at, code_hash, \
         code_expires_at, code_attempts, code_sent_at, codes_sent, codes_window_at \
         FROM sign_links WHERE token_hash = $1 AND expires_at > now()",
    )
    .bind(crate::sha256_hex(token.as_bytes()))
    .fetch_optional(conn)
    .await?
    .ok_or(SignError::NotFound)
}

fn looks_valid(token: &str) -> bool {
    token.len() == crate::LINK_PREFIX.len() + 43
        && token.starts_with(crate::LINK_PREFIX)
        && token[crate::LINK_PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A field as the signing page shows it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SignerField {
    pub id: Uuid,
    /// Theirs to fill.
    pub mine: bool,
    pub kind: FieldKind,
    pub page: i32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub required: bool,
    pub label: String,
    /// Another signer's filled-in value (not their signature image).
    pub value: Option<String>,
    pub filled: bool,
}

/// The signing page.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct SignerView {
    pub envelope_id: Uuid,
    pub title: String,
    pub message: String,
    pub sender: String,
    pub org_name: String,
    pub status: Status,
    pub recipient_id: Uuid,
    pub name: String,
    pub email: String,
    pub recipient_status: RecipientStatus,
    /// A code must be entered before anything else is shown.
    pub needs_code: bool,
    /// Where the code goes, masked.
    pub masked_email: String,
    pub consented: bool,
    pub consent: String,
    /// It's their turn and they can sign or decline.
    pub can_sign: bool,
    /// Signed and sealed: the signed copy can be downloaded.
    pub final_available: bool,
    pub document_name: String,
    pub document_sha256: Option<String>,
    pub pages: Vec<PageSize>,
    pub fields: Vec<SignerField>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub signed_at: Option<OffsetDateTime>,
}

fn mask(email: &str) -> String {
    match email.split_once('@') {
        Some((l, d)) => format!("{}•••@{d}", l.chars().next().unwrap_or('•')),
        None => "•••".into(),
    }
}

/// A link with its envelope and recipient (in the envelope's scope).
#[derive(Debug, Clone)]
pub struct Session {
    pub link: Link,
    pub envelope: Envelope,
    pub recipient: Recipient,
}

impl Session {
    fn locked(&self) -> bool {
        self.envelope.require_code
            && self.link.issued_via == "email"
            && self.link.verified_at.is_none()
    }

    fn can_sign(&self) -> bool {
        self.envelope.status == Status::Sent
            && self.recipient.role == Role::Signer
            && self.recipient.step == self.envelope.current_step
            && matches!(
                self.recipient.status,
                RecipientStatus::Sent | RecipientStatus::Viewed
            )
    }

    /// The document may be read: not locked by a code, and the envelope is
    /// live or finished.
    ///
    /// # Errors
    /// [`SignError::Conflict`] when locked.
    pub fn readable(&self) -> SignResult<()> {
        if self.locked() {
            return Err(SignError::Conflict(
                "enter the code we emailed you first".into(),
            ));
        }
        if !matches!(self.envelope.status, Status::Sent | Status::Completed) {
            return Err(SignError::NotFound);
        }
        Ok(())
    }

    /// The signed copy's storage key, once sealed.
    ///
    /// # Errors
    /// [`SignError::NotFound`] when it isn't ready.
    pub fn final_key(&self) -> SignResult<String> {
        self.readable()?;
        if self.envelope.status != Status::Completed || self.envelope.sealed_at.is_none() {
            return Err(SignError::NotFound);
        }
        self.envelope.final_key.clone().ok_or(SignError::NotFound)
    }
}

/// Opens a session for a link found with [`lookup`].
///
/// # Errors
/// The envelope ended (voided, declined, expired) or is gone: `NotFound`.
pub async fn session(conn: &mut PgConnection, link: Link) -> SignResult<Session> {
    let envelope = envelopes::get(conn, link.envelope_id).await?;
    let recipient = envelope
        .recipients
        .iter()
        .find(|r| r.id == link.recipient_id)
        .cloned()
        .ok_or(SignError::NotFound)?;
    if matches!(
        envelope.status,
        Status::Draft | Status::Voided | Status::Expired | Status::Declined
    ) {
        return Err(SignError::NotFound);
    }
    Ok(Session {
        link,
        envelope,
        recipient,
    })
}

/// The signing page's view; the first time a signer opens it while it's
/// their turn, records that they viewed it.
///
/// # Errors
/// Database errors.
pub async fn view(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &mut Session,
) -> SignResult<SignerView> {
    if !s.locked() && s.can_sign() && s.recipient.status == RecipientStatus::Sent {
        sqlx::query(
            "UPDATE sign_recipients SET status = 'viewed', viewed_at = now() WHERE id = $1",
        )
        .bind(s.recipient.id)
        .execute(&mut *conn)
        .await?;
        trail::append(
            conn,
            s.envelope.id,
            "viewed",
            &Origin::signer(s.recipient.id, ctx),
            json!({"via": s.link.issued_via}),
        )
        .await?;
        s.recipient.status = RecipientStatus::Viewed;
        envelopes::emit(
            conn,
            &s.envelope,
            "envelope.viewed",
            Some(&s.recipient),
            None,
        )
        .await?;
    }
    let settings = crate::settings::get(conn).await?;
    let sender = envelopes::sender_name(conn, &s.envelope).await;
    let locked = s.locked();
    let e = &s.envelope;
    Ok(SignerView {
        envelope_id: e.id,
        title: e.title.clone(),
        message: if locked {
            String::new()
        } else {
            e.message.clone()
        },
        sender,
        org_name: e.org_name.clone(),
        status: e.status,
        recipient_id: s.recipient.id,
        name: s.recipient.name.clone(),
        email: if locked {
            String::new()
        } else {
            s.recipient.email.clone()
        },
        recipient_status: s.recipient.status,
        needs_code: locked,
        masked_email: mask(&s.recipient.email),
        consented: s.recipient.consented_at.is_some(),
        consent: settings.consent,
        can_sign: !locked && s.can_sign(),
        final_available: !locked && e.status == Status::Completed && e.sealed_at.is_some(),
        document_name: e.document_name.clone(),
        document_sha256: if locked {
            None
        } else {
            e.document_sha256.clone()
        },
        pages: if locked { Vec::new() } else { e.pages.clone() },
        fields: if locked {
            Vec::new()
        } else {
            e.fields
                .iter()
                .map(|f| {
                    let mine = f.recipient_id == s.recipient.id;
                    SignerField {
                        id: f.id,
                        mine,
                        kind: f.kind,
                        page: f.page,
                        x: f.x,
                        y: f.y,
                        width: f.width,
                        height: f.height,
                        required: f.required,
                        label: f.label.clone(),
                        value: match f.kind {
                            FieldKind::Signature | FieldKind::Initials => None,
                            _ => f.value.clone(),
                        },
                        filled: f.filled_at.is_some(),
                    }
                })
                .collect()
        },
        expires_at: e.expires_at,
        signed_at: s.recipient.signed_at,
    })
}

fn code_hash(link: Uuid, code: &str) -> String {
    crate::sha256_hex(format!("{link}:{code}").as_bytes())
}

/// Emails a new six-digit code (at most one a minute, five an hour).
///
/// # Errors
/// [`SignError::TooMany`] when asked too often, or database errors.
pub async fn send_code(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &Session,
) -> SignResult<Email> {
    let now = OffsetDateTime::now_utc();
    let l = &s.link;
    if l.code_sent_at
        .is_some_and(|t| t > now - Duration::minutes(1))
    {
        return Err(SignError::TooMany(
            "wait a minute before asking for another code".into(),
        ));
    }
    let fresh_window = l
        .codes_window_at
        .is_none_or(|t| t < now - Duration::hours(1));
    if !fresh_window && l.codes_sent >= CODES_PER_HOUR {
        return Err(SignError::TooMany(
            "too many codes: try again in an hour".into(),
        ));
    }
    let code = loop {
        let mut b = [0u8; 4];
        getrandom::fill(&mut b).map_err(|e| SignError::Internal(e.to_string()))?;
        let n = u32::from_le_bytes(b);
        // Uniform below 4 294 000 000 (a multiple of 1 000 000).
        if n < 4_294_000_000 {
            break format!("{:06}", n % 1_000_000);
        }
    };
    sqlx::query(
        "UPDATE sign_links SET code_hash = $2, code_expires_at = now() + interval '10 minutes', code_attempts = 0, \
         code_sent_at = now(), codes_sent = CASE WHEN $3 THEN 1 ELSE codes_sent + 1 END, \
         codes_window_at = CASE WHEN $3 THEN now() ELSE codes_window_at END WHERE id = $1",
    )
    .bind(l.id)
    .bind(code_hash(l.id, &code))
    .bind(fresh_window)
    .execute(&mut *conn)
    .await?;
    trail::append(
        conn,
        s.envelope.id,
        "code_sent",
        &Origin::signer(s.recipient.id, ctx),
        json!({"to": mask(&s.recipient.email)}),
    )
    .await?;
    Ok(mail::code(
        &s.recipient.email,
        &s.recipient.name,
        &s.envelope.title,
        &code,
    ))
}

/// Checks a code. A right one verifies the link.
///
/// # Errors
/// [`SignError::Invalid`] for a wrong or expired code, [`SignError::TooMany`]
/// after five wrong tries, or database errors.
pub async fn verify_code(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &Session,
    code: &str,
) -> SignResult<()> {
    let l = &s.link;
    if l.verified_at.is_some() {
        return Ok(());
    }
    let (Some(hash), Some(expires)) = (&l.code_hash, l.code_expires_at) else {
        return Err(invalid("code", "ask for a code first"));
    };
    if l.code_attempts >= CODE_TRIES {
        return Err(SignError::TooMany(
            "too many wrong codes: ask for a new one".into(),
        ));
    }
    if expires < OffsetDateTime::now_utc() {
        return Err(invalid("code", "that code has expired: ask for a new one"));
    }
    let given = code_hash(l.id, code.trim());
    let same = given.len() == hash.len()
        && given
            .bytes()
            .zip(hash.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0;
    if !same {
        sqlx::query("UPDATE sign_links SET code_attempts = code_attempts + 1 WHERE id = $1")
            .bind(l.id)
            .execute(&mut *conn)
            .await?;
        return Err(invalid("code", "that code isn't right"));
    }
    sqlx::query("UPDATE sign_links SET verified_at = now(), code_hash = NULL WHERE id = $1")
        .bind(l.id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE sign_recipients SET verified_by = 'email_code' WHERE id = $1")
        .bind(s.recipient.id)
        .execute(&mut *conn)
        .await?;
    trail::append(
        conn,
        s.envelope.id,
        "code_verified",
        &Origin::signer(s.recipient.id, ctx),
        json!({"method": "email_code"}),
    )
    .await?;
    Ok(())
}

/// Records consent to electronic records and signatures.
///
/// # Errors
/// Locked, or database errors.
pub async fn consent(conn: &mut PgConnection, ctx: &RequestContext, s: &Session) -> SignResult<()> {
    s.readable()?;
    if s.recipient.consented_at.is_some() {
        return Ok(());
    }
    let text = crate::settings::get(conn).await?.consent;
    sqlx::query("UPDATE sign_recipients SET consented_at = now() WHERE id = $1")
        .bind(s.recipient.id)
        .execute(&mut *conn)
        .await?;
    trail::append(
        conn,
        s.envelope.id,
        "consented",
        &Origin::signer(s.recipient.id, ctx),
        json!({"consent": text, "consentSha256": crate::sha256_hex(text.as_bytes())}),
    )
    .await?;
    Ok(())
}

/// Records a download of the original or the signed copy.
///
/// # Errors
/// Database errors.
pub async fn downloaded(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &Session,
    which: &str,
) -> SignResult<()> {
    trail::append(
        conn,
        s.envelope.id,
        "downloaded",
        &Origin::signer(s.recipient.id, ctx),
        json!({"document": which}),
    )
    .await?;
    Ok(())
}

/// One field's value.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SignFieldValue)]
pub struct FieldValue {
    pub field_id: Uuid,
    /// Text, a name, or `true`/`false` for a checkbox. Ignored for
    /// signatures, initials and dates.
    #[serde(default)]
    pub value: String,
}

/// What a signer submits.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignInput {
    #[serde(default)]
    pub values: Vec<FieldValue>,
    /// `data:image/png;base64,…`: the adopted signature.
    pub signature: Option<String>,
    /// `drawn` or `typed`.
    #[serde(default = "drawn")]
    pub signature_kind: String,
    /// `data:image/png;base64,…`: the adopted initials.
    pub initials: Option<String>,
}

fn drawn() -> String {
    "drawn".into()
}

/// Checks a `data:` PNG and returns its bytes.
fn png(url: &str, what: &str) -> SignResult<Vec<u8>> {
    use base64::Engine as _;
    let data = url
        .trim()
        .strip_prefix("data:image/png;base64,")
        .ok_or_else(|| invalid(what, "draw or type it again"))?;
    if data.len() > MAX_SIGNATURE_BYTES * 4 / 3 + 4 {
        return Err(invalid(what, "the image is too large"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| invalid(what, "draw or type it again"))?;
    let image = huxley_reports::image::decode(&bytes).map_err(|e| invalid(what, e))?;
    if bytes.len() > MAX_SIGNATURE_BYTES || image.width > 1600 || image.height > 600 {
        return Err(invalid(what, "the image is too large"));
    }
    Ok(bytes)
}

/// What signing (or declining) did.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Everyone has signed: seal it.
    pub completed: bool,
    pub mail: Vec<Email>,
}

/// The day, as stamped in date fields.
pub fn date_text(t: OffsetDateTime) -> String {
    format!("{} {}, {}", t.month(), t.day(), t.year())
}

/// Signs: fills the signer's fields, records the signature, and moves the
/// envelope on (next step, or completed).
///
/// # Errors
/// Not their turn, consent missing, invalid or missing values, or
/// database errors.
#[allow(clippy::too_many_lines)]
pub async fn sign(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &Session,
    input: &SignInput,
    links: &Links,
) -> SignResult<Outcome> {
    s.readable()?;
    if !s.can_sign() {
        return Err(SignError::Conflict(
            "it isn't waiting for your signature".into(),
        ));
    }
    if s.recipient.consented_at.is_none() {
        return Err(invalid(
            "consent",
            "agree to use electronic records and signatures first",
        ));
    }
    let mine: Vec<_> = s
        .envelope
        .fields
        .iter()
        .filter(|f| f.recipient_id == s.recipient.id)
        .collect();
    let needs = |k: FieldKind| mine.iter().any(|f| f.kind == k);
    let signature = if needs(FieldKind::Signature) {
        Some(png(
            input
                .signature
                .as_deref()
                .ok_or_else(|| invalid("signature", "adopt a signature"))?,
            "signature",
        )?)
    } else {
        None
    };
    let initials = if needs(FieldKind::Initials) {
        Some(png(
            input
                .initials
                .as_deref()
                .ok_or_else(|| invalid("initials", "adopt your initials"))?,
            "initials",
        )?)
    } else {
        None
    };
    let kind = if input.signature_kind == "typed" {
        "typed"
    } else {
        "drawn"
    };
    let now = OffsetDateTime::now_utc();
    let mut filled = Vec::new();
    for f in &mine {
        let given = input
            .values
            .iter()
            .find(|v| v.field_id == f.id)
            .map(|v| v.value.trim().to_owned())
            .unwrap_or_default();
        let value = match f.kind {
            FieldKind::Signature => "signed".to_owned(),
            FieldKind::Initials => "initialled".to_owned(),
            FieldKind::Date => date_text(now),
            FieldKind::Name => {
                if given.is_empty() {
                    s.recipient.name.clone()
                } else {
                    given
                }
            }
            FieldKind::Text => given,
            FieldKind::Checkbox => if given == "true" { "true" } else { "false" }.to_owned(),
        };
        if value.chars().count() > 500 {
            return Err(invalid("values", "an answer is longer than 500 characters"));
        }
        let empty = value.is_empty() || (f.kind == FieldKind::Checkbox && value == "false");
        if f.required && empty {
            let what = if f.label.is_empty() {
                "a required field"
            } else {
                &f.label
            };
            return Err(invalid("values", format!("fill in {what}")));
        }
        sqlx::query("UPDATE sign_fields SET value = $2, filled_at = now() WHERE id = $1")
            .bind(f.id)
            .bind(&value)
            .execute(&mut *conn)
            .await?;
        filled.push(json!({"field": f.id, "kind": f.kind, "page": f.page, "valueSha256": crate::sha256_hex(value.as_bytes())}));
    }
    let verified = match (s.link.issued_via.as_str(), s.link.verified_at) {
        ("staff", _) => "huxley_sign_in",
        ("portal", _) => "portal_sign_in",
        (_, Some(_)) => "email_code",
        _ => "email_link",
    };
    sqlx::query(
        "UPDATE sign_recipients SET status = 'signed', signed_at = now(), signature_png = $2, signature_kind = $3, \
         initials_png = $4, verified_by = $5, ip = $6, user_agent = $7 WHERE id = $1",
    )
    .bind(s.recipient.id)
    .bind(&signature)
    .bind(signature.as_ref().map(|_| kind))
    .bind(&initials)
    .bind(verified)
    .bind(ctx.ip.map(|i| i.to_string()))
    .bind(ctx.user_agent.as_deref().map(|u| u.chars().take(512).collect::<String>()))
    .execute(&mut *conn)
    .await?;
    trail::append(
        conn,
        s.envelope.id,
        "signed",
        &Origin::signer(s.recipient.id, ctx),
        json!({
            "fields": filled,
            "signatureKind": signature.as_ref().map(|_| kind),
            "signatureSha256": signature.as_deref().map(crate::sha256_hex),
            "initialsSha256": initials.as_deref().map(crate::sha256_hex),
            "documentSha256": s.envelope.document_sha256,
            "verification": verified,
        }),
    )
    .await?;
    let env = envelopes::get(conn, s.envelope.id).await?;
    let me = env
        .recipients
        .iter()
        .find(|r| r.id == s.recipient.id)
        .cloned();
    envelopes::emit(conn, &env, "envelope.signed", me.as_ref(), None).await?;

    let step_done = !env.recipients.iter().any(|r| {
        r.role == Role::Signer && r.step == env.current_step && r.status != RecipientStatus::Signed
    });
    if !step_done {
        return Ok(Outcome::default());
    }
    let next = env
        .recipients
        .iter()
        .filter(|r| r.role == Role::Signer && r.status != RecipientStatus::Signed)
        .map(|r| r.step)
        .min();
    if let Some(step) = next {
        let mail = envelopes::start_step(conn, &env, step, links, &Origin::system()).await?;
        return Ok(Outcome {
            completed: false,
            mail,
        });
    }
    complete(conn, ctx, &env).await?;
    Ok(Outcome {
        completed: true,
        mail: Vec::new(),
    })
}

async fn complete(conn: &mut PgConnection, ctx: &RequestContext, env: &Envelope) -> SignResult<()> {
    sqlx::query(
        "UPDATE sign_envelopes SET status = 'completed', completed_at = now(), next_reminder_at = NULL, \
         seal_retry_at = now(), updated_at = now() WHERE id = $1",
    )
    .bind(env.id)
    .execute(&mut *conn)
    .await?;
    let head = trail::append(
        conn,
        env.id,
        "completed",
        &Origin::system(),
        json!({"documentSha256": env.document_sha256}),
    )
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_envelope.completed")
            .org(env.org_id)
            .target("sign_envelope", env.id)
            .details(json!({"title": env.title, "trailHead": head, "documentSha256": env.document_sha256})),
    )
    .await?;
    Ok(())
}

/// Who hears how an envelope ended: whoever made it; else, for one made
/// without a person (a client accepting a quote in the portal, or a
/// workflow sending a quote, agreement, policy or template), the quote's
/// owner, else the sending workflow's owner (whoever created it), else the
/// client's account managers (the account team's "Account Manager" role,
/// at the envelope's organization or the nearest one above with someone in
/// it), else its administrators.
///
/// # Errors
/// Database errors.
pub async fn senders(conn: &mut PgConnection, env: &Envelope) -> SignResult<Vec<Uuid>> {
    if let Some(sender) = env.created_by {
        return Ok(vec![sender]);
    }
    // The account team and administrators can be on organizations above
    // the envelope's, which a signer's transaction (scoped to the
    // envelope's organization) can't see: look them up unscoped, then put
    // the scope back.
    let scope: Option<String> =
        sqlx::query_scalar("SELECT current_setting('huxley.org_scope', true)")
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query("SELECT set_config('huxley.org_scope', '*', true)")
        .execute(&mut *conn)
        .await?;
    let found = fallback_senders(&mut *conn, env).await;
    sqlx::query("SELECT set_config('huxley.org_scope', $1, true)")
        .bind(scope.unwrap_or_default())
        .execute(&mut *conn)
        .await?;
    found
}

async fn fallback_senders(conn: &mut PgConnection, env: &Envelope) -> SignResult<Vec<Uuid>> {
    if let Some(quote) = env
        .source_id
        .filter(|_| matches!(env.source_kind, Source::Quote | Source::QuoteAcceptance))
    {
        let owner: Option<Uuid> = sqlx::query_scalar(
            "SELECT q.owner_id FROM sales_quotes q JOIN users u ON u.id = q.owner_id \
              WHERE q.id = $1 AND u.status = 'active'",
        )
        .bind(quote)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(owner) = owner {
            return Ok(vec![owner]);
        }
    }
    // Sent by a workflow: the person who owns it (workflows have no owner
    // field: whoever created it), if they're still an active person.
    let owner: Option<Uuid> = sqlx::query_scalar(
        "SELECT w.created_by FROM sign_envelopes e \
           JOIN workflows w ON w.id = e.workflow_id \
           JOIN users u ON u.id = w.created_by AND u.status = 'active' AND u.kind = 'human' \
          WHERE e.id = $1",
    )
    .bind(env.id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(owner) = owner {
        return Ok(vec![owner]);
    }
    let managers: Vec<Uuid> = sqlx::query_scalar(
        "WITH held AS ( \
            SELECT t.user_id, nlevel(o.path) AS depth \
              FROM crm_account_team t \
              JOIN crm_team_roles r ON r.id = t.role_id \
              JOIN organizations o ON o.id = t.org_id \
              JOIN organizations here ON here.id = $1 \
              JOIN users u ON u.id = t.user_id AND u.status = 'active' \
             WHERE lower(btrim(r.name)) = 'account manager' AND r.archived_at IS NULL \
               AND o.path @> here.path) \
         SELECT DISTINCT user_id FROM held WHERE depth = (SELECT max(depth) FROM held) ORDER BY user_id",
    )
    .bind(env.org_id)
    .fetch_all(&mut *conn)
    .await?;
    if !managers.is_empty() {
        return Ok(managers);
    }
    // Administrators at the organization: assigned there, or above it and
    // inherited, directly or through a team.
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT COALESCE(ra.user_id, tm.user_id) AS user_id \
           FROM role_assignments ra \
           JOIN roles r ON r.id = ra.role_id \
           JOIN organizations at ON at.id = ra.org_id \
           JOIN organizations here ON here.id = $1 \
           LEFT JOIN team_members tm ON tm.team_id = ra.team_id \
           JOIN users u ON u.id = COALESCE(ra.user_id, tm.user_id) AND u.status = 'active' \
          WHERE r.key = 'admin' \
            AND (ra.org_id = here.id OR (ra.inherit AND at.path @> here.path)) \
          ORDER BY 1",
    )
    .bind(env.org_id)
    .fetch_all(&mut *conn)
    .await?)
}

/// Tells the envelope's [`senders`] how it ended (in the app, and by email
/// as their notification settings say).
pub(crate) async fn notify_senders(
    conn: &mut PgConnection,
    env: &Envelope,
    title: &str,
    body: &str,
) -> SignResult<()> {
    let link = format!("/signing/{}", env.id);
    for user in senders(&mut *conn, env).await? {
        huxley_notify::notify(
            &mut *conn,
            huxley_notify::Notice {
                user_id: user,
                kind: huxley_notify::kinds::ENVELOPE_FINISHED,
                title,
                body,
                link: Some(&link),
            },
        )
        .await
        .map_err(|e| SignError::Internal(e.to_string()))?;
    }
    Ok(())
}

/// Declines: the envelope stops; others still due to sign, and those who
/// signed, are told; the sender is notified.
///
/// # Errors
/// Not their turn, no reason, or database errors.
pub async fn decline(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    s: &Session,
    reason: &str,
) -> SignResult<Outcome> {
    s.readable()?;
    if !s.can_sign() {
        return Err(SignError::Conflict(
            "it isn't waiting for your signature".into(),
        ));
    }
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > 2000 {
        return Err(invalid("reason", "say why you're declining"));
    }
    sqlx::query(
        "UPDATE sign_recipients SET status = 'declined', declined_at = now(), decline_reason = $2, ip = $3, \
         user_agent = $4 WHERE id = $1",
    )
    .bind(s.recipient.id)
    .bind(reason)
    .bind(ctx.ip.map(|i| i.to_string()))
    .bind(ctx.user_agent.as_deref().map(|u| u.chars().take(512).collect::<String>()))
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE sign_envelopes SET status = 'declined', declined_at = now(), next_reminder_at = NULL, \
         updated_at = now() WHERE id = $1",
    )
    .bind(s.envelope.id)
    .execute(&mut *conn)
    .await?;
    trail::append(
        conn,
        s.envelope.id,
        "declined",
        &Origin::signer(s.recipient.id, ctx),
        json!({"reason": reason}),
    )
    .await?;
    let why = format!(
        "{} declined to sign “{}”: {reason}",
        s.recipient.name, s.envelope.title
    );
    let mut mail = envelopes::stopped_mail(&s.envelope, &why, Some(s.recipient.id));
    mail.extend(
        s.envelope
            .recipients
            .iter()
            .filter(|r| r.status == RecipientStatus::Signed)
            .map(|r| mail::stopped(&r.email, &r.name, &s.envelope.title, &why)),
    );
    let env = envelopes::get(conn, s.envelope.id).await?;
    let me = env
        .recipients
        .iter()
        .find(|r| r.id == s.recipient.id)
        .cloned();
    envelopes::emit(
        conn,
        &env,
        "envelope.declined",
        me.as_ref(),
        Some(json!({"reason": reason})),
    )
    .await?;
    notify_senders(conn, &env, &format!("Declined: {}", env.title), &why).await?;
    Ok(Outcome {
        completed: false,
        mail,
    })
}

/// The emails telling everyone it's done, each with a link (30 days) to
/// download the signed copy.
///
/// # Errors
/// Database errors.
pub async fn completed_mail(
    conn: &mut PgConnection,
    env: &Envelope,
    links: &Links,
) -> SignResult<Vec<Email>> {
    let mut out = Vec::new();
    for r in &env.recipients {
        let token = envelopes::new_link(
            conn,
            r.id,
            env.id,
            env.org_id,
            "email",
            OffsetDateTime::now_utc() + Duration::days(30),
        )
        .await?;
        // A completion link doesn't need a code: the signer already
        // proved it, and CC recipients have nothing to sign.
        sqlx::query("UPDATE sign_links SET verified_at = now() WHERE token_hash = $1")
            .bind(crate::sha256_hex(token.as_bytes()))
            .execute(&mut *conn)
            .await?;
        out.push(mail::completed(
            &r.email,
            &r.name,
            &env.title,
            &links.sign(&token),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_shape_checked() {
        assert!(!looks_valid("hxd_short"));
        assert!(!looks_valid(&format!("hxs_{}", "a".repeat(43))));
        assert!(looks_valid(&format!("hxd_{}", "a".repeat(43))));
        assert_eq!(mask("alice@example.com"), "a•••@example.com");
    }
}
