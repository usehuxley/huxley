//! Settings → Signing (ADR-136): defaults for new envelopes, the consent
//! wording, timestamping, and the sealing certificate.

use huxley_core::RequestContext;
use huxley_crypto::{Binding, Crypto};
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use sqlx::types::Json as SqlJson;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::keys::{self, CertInfo, KeyMaterial, SealKey};
use crate::{SignError, SignResult, invalid};

/// What signers agree to before they see the document, unless the
/// operator words it differently.
pub const DEFAULT_CONSENT: &str = "I agree to use electronic records and signatures for this document. My electronic signature is the legal equivalent of my handwritten signature, and I can download a copy of the document before and after I sign.";

const PURPOSE: &str = "sign_seal_key";

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = SignSettings)]
pub struct Settings {
    /// An RFC 3161 timestamp authority; seals are timestamped (`PAdES` B-T)
    /// when set.
    pub tsa_url: Option<String>,
    /// Remind signers every this many days (none when empty).
    pub reminder_days: Option<i32>,
    /// New envelopes expire after this many days.
    pub expiry_days: i32,
    /// New envelopes ask signers for an emailed code.
    pub require_code: bool,
    /// The consent signers give; empty means the default.
    pub consent_text: String,
    /// Clients accept quotes in the portal by signing them (a quote PDF
    /// with a signature page), not with the simple drawn signature.
    pub quote_signature: bool,
    /// The consent as shown (the default when not set).
    pub consent: String,
    pub seal: Option<SealView>,
}

/// The active sealing certificate.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SealView {
    pub id: Uuid,
    /// `generated` (self-signed by Huxley) or `uploaded`.
    pub source: String,
    pub certificate: CertInfo,
    /// Certificates in the chain, the leaf first.
    pub chain_length: usize,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Row {
    tsa_url: Option<String>,
    reminder_days: Option<i32>,
    expiry_days: i32,
    require_code: bool,
    consent_text: String,
    quote_signature: bool,
}

/// The settings (without the certificate).
///
/// # Errors
/// Database errors.
pub async fn get(conn: &mut PgConnection) -> SignResult<Settings> {
    let row: Row = sqlx::query_as(
        "SELECT tsa_url, reminder_days, expiry_days, require_code, consent_text, quote_signature \
         FROM sign_settings",
    )
    .fetch_one(&mut *conn)
    .await?;
    let consent = if row.consent_text.trim().is_empty() {
        DEFAULT_CONSENT.to_owned()
    } else {
        row.consent_text.clone()
    };
    Ok(Settings {
        tsa_url: row.tsa_url,
        reminder_days: row.reminder_days,
        expiry_days: row.expiry_days,
        require_code: row.require_code,
        consent_text: row.consent_text,
        quote_signature: row.quote_signature,
        consent,
        seal: None,
    })
}

/// The settings with the certificate.
///
/// # Errors
/// Database errors.
pub async fn with_seal(conn: &mut PgConnection) -> SignResult<Settings> {
    let mut s = get(conn).await?;
    s.seal = seal(conn).await?;
    Ok(s)
}

/// The active certificate, if there is one yet.
///
/// # Errors
/// Database errors.
pub async fn seal(conn: &mut PgConnection) -> SignResult<Option<SealView>> {
    let row: Option<(Uuid, String, SqlJson<CertInfoRow>, i32, OffsetDateTime)> = sqlx::query_as(
        "SELECT id, source, info, cardinality(chain), created_at FROM sign_seal_keys WHERE active",
    )
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|(id, source, info, n, created_at)| SealView {
        id,
        source,
        certificate: info.0.into(),
        chain_length: usize::try_from(n).unwrap_or(1),
        created_at,
    }))
}

/// `CertInfo` as stored.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CertInfoRow {
    subject: String,
    issuer: String,
    serial: String,
    #[serde(with = "time::serde::rfc3339")]
    not_before: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    not_after: OffsetDateTime,
    fingerprint: String,
    self_signed: bool,
    algorithm: String,
}

impl From<CertInfoRow> for CertInfo {
    fn from(r: CertInfoRow) -> Self {
        Self {
            subject: r.subject,
            issuer: r.issuer,
            serial: r.serial,
            not_before: r.not_before,
            not_after: r.not_after,
            fingerprint: r.fingerprint,
            self_signed: r.self_signed,
            algorithm: r.algorithm,
        }
    }
}

impl From<&CertInfo> for CertInfoRow {
    fn from(r: &CertInfo) -> Self {
        Self {
            subject: r.subject.clone(),
            issuer: r.issuer.clone(),
            serial: r.serial.clone(),
            not_before: r.not_before,
            not_after: r.not_after,
            fingerprint: r.fingerprint.clone(),
            self_signed: r.self_signed,
            algorithm: r.algorithm.clone(),
        }
    }
}

/// Changes to the settings.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SignSettingsInput)]
pub struct SettingsInput {
    pub tsa_url: Option<String>,
    pub reminder_days: Option<i32>,
    pub expiry_days: i32,
    pub require_code: bool,
    #[serde(default)]
    pub consent_text: String,
    #[serde(default)]
    pub quote_signature: bool,
}

/// Saves the settings.
///
/// # Errors
/// Invalid input or database errors.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: SettingsInput,
) -> SignResult<Settings> {
    let tsa = input
        .tsa_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned);
    if let Some(u) = &tsa
        && (!(u.starts_with("https://") || u.starts_with("http://"))
            || u.len() > 500
            || u.contains(char::is_whitespace))
    {
        return Err(invalid(
            "tsaUrl",
            "the timestamp authority's address starts with https:// or http://",
        ));
    }
    if input.reminder_days.is_some_and(|d| !(1..=30).contains(&d)) {
        return Err(invalid("reminderDays", "remind every 1 to 30 days"));
    }
    if !(1..=365).contains(&input.expiry_days) {
        return Err(invalid("expiryDays", "expire after 1 to 365 days"));
    }
    if input.consent_text.chars().count() > 4000 {
        return Err(invalid(
            "consentText",
            "the consent is longer than 4000 characters",
        ));
    }
    sqlx::query(
        "UPDATE sign_settings SET tsa_url = $1, reminder_days = $2, expiry_days = $3, require_code = $4, \
         consent_text = $5, quote_signature = $6, updated_at = now()",
    )
    .bind(&tsa)
    .bind(input.reminder_days)
    .bind(input.expiry_days)
    .bind(input.require_code)
    .bind(input.consent_text.trim())
    .bind(input.quote_signature)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_settings.updated").details(json!({
            "tsaUrl": tsa, "reminderDays": input.reminder_days, "expiryDays": input.expiry_days,
            "requireCode": input.require_code, "quoteSignature": input.quote_signature,
        })),
    )
    .await?;
    with_seal(conn).await
}

async fn root_org(conn: &mut PgConnection) -> SignResult<(Uuid, String)> {
    sqlx::query_as("SELECT id, name FROM organizations WHERE parent_id IS NULL")
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| SignError::Internal("no root organization".into()))
}

async fn store(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    source: &str,
    material: KeyMaterial,
) -> SignResult<SealView> {
    let (root, _) = root_org(conn).await?;
    let id = huxley_core::new_id();
    let key_enc = crypto
        .encrypt(
            root,
            Binding {
                purpose: PURPOSE,
                record: id,
            },
            &material.pkcs8,
        )
        .await?;
    sqlx::query("UPDATE sign_seal_keys SET active = false WHERE active")
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO sign_seal_keys (id, source, chain, key_enc, key_org_id, info, created_by) \
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(id)
    .bind(source)
    .bind(&material.chain)
    .bind(&key_enc)
    .bind(root)
    .bind(SqlJson(CertInfoRow::from(&material.info)))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sign_seal_key.created")
            .target("sign_seal_key", id)
            .details(json!({
                "source": source, "subject": material.info.subject, "issuer": material.info.issuer,
                "fingerprint": material.info.fingerprint,
            })),
    )
    .await?;
    seal(conn)
        .await?
        .ok_or_else(|| SignError::Internal("the new key isn't active".into()))
}

/// Generates a new self-signed sealing certificate and makes it active.
///
/// # Errors
/// Key generation, encryption or database errors.
pub async fn generate(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
) -> SignResult<SealView> {
    let (_, name) = root_org(conn).await?;
    let material = keys::generate(&name)?;
    store(conn, ctx, crypto, "generated", material).await
}

/// Makes an operator's PKCS#12 the active sealing certificate.
///
/// # Errors
/// The file can't be used, or encryption or database errors.
pub async fn upload(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    p12: &[u8],
    password: &str,
) -> SignResult<SealView> {
    let material = keys::from_pkcs12(p12, password)?;
    store(conn, ctx, crypto, "uploaded", material).await
}

/// The key to seal with, generating one the first time.
///
/// # Errors
/// Decryption, key or database errors.
pub async fn active_key(conn: &mut PgConnection, crypto: &Crypto) -> SignResult<SealKey> {
    let row: Option<(Uuid, Vec<Vec<u8>>, Vec<u8>)> =
        sqlx::query_as("SELECT id, chain, key_enc FROM sign_seal_keys WHERE active")
            .fetch_optional(&mut *conn)
            .await?;
    let (id, chain, key_enc) = if let Some(r) = row {
        r
    } else {
        {
            generate(
                conn,
                &RequestContext::system(huxley_core::Via::System),
                crypto,
            )
            .await?;
            sqlx::query_as("SELECT id, chain, key_enc FROM sign_seal_keys WHERE active")
                .fetch_one(&mut *conn)
                .await?
        }
    };
    let pkcs8 = crypto
        .decrypt(
            Binding {
                purpose: PURPOSE,
                record: id,
            },
            &key_enc,
        )
        .await?;
    Ok(SealKey::new(&pkcs8, chain)?)
}
