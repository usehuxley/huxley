//! Secret requests (sc-325, ADR-148 amendment): the reverse of a link.
//! Staff send a client a link to a portal page where they type a password
//! (or pick a small file); the page encrypts it in their browser and the
//! person who asked reveals it, or saves it to the vault, from Huxley.
//!
//! - **A one-time key pair per request.** Making a request makes an ECDH
//!   P-256 key pair. The public key goes to the request's page; the
//!   private key is sealed with the organization's data key (purpose
//!   `secret_request_key`, bound to the row) and deleted when the request
//!   ends. The browser encrypts to the public key (ECIES: an ephemeral
//!   P-256 key, ECDH, HKDF-SHA256, AES-256-GCM; see [`seal_for_request`]),
//!   so the secret never travels or rests as plain text, not even in a
//!   request body a proxy might log.
//! - **Opened only when someone asks.** The submission is kept as it came
//!   (sealed again with the data key, purpose `secret_request_payload`)
//!   and decrypted only when a person reveals it or saves it to the
//!   vault; each is audited. Huxley can decrypt it (it must, to show it
//!   to staff later), like the vault: the browser encryption keeps it out
//!   of transit and logs, not out of Huxley.
//! - **One answer.** A request takes one submission, then its link stops
//!   working. Unanswered, it ends at `expires_at`; answered, the
//!   submission is kept until it's saved to the vault, the request is
//!   closed or deleted, or the days the settings keep it for pass
//!   (`keep_received_days`, 30 unless changed, sc-344). Ending deletes the
//!   key and the submission (set to NULL), not just a flag.
//! - Tokens are like links' (`hxr_` + 256 random bits, only the SHA-256
//!   kept); a contact restriction works the same way.

use aws_lc_rs::agreement::{self, ECDH_P256, PrivateKey, UnparsedPublicKey};
use aws_lc_rs::encoding::{AsBigEndian as _, EcPrivateKeyBin};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use huxley_core::RequestContext;
use huxley_crypto::{Binding, Crypto};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{LinkError, LinkResult, Plain, PlainJson, Viewer};

/// What a request's token starts with.
pub const TOKEN_PREFIX: &str = "hxr_";

const KEY_PURPOSE: &str = "secret_request_key";
const PAYLOAD_PURPOSE: &str = "secret_request_payload";

/// HKDF's `info`: the scheme and its version.
const INFO: &[u8] = b"huxley secret request v1";

/// An uncompressed P-256 point: `0x04`, then x and y.
const POINT_LEN: usize = 65;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

/// The most days the settings may keep a received submission for
/// (`keep_received_days`) before it's deleted, unless saved to the vault
/// (or the request closed) first.
pub const MAX_KEEP_RECEIVED_DAYS: i32 = 90;

/// The longest message to the client, in characters.
pub const MAX_MESSAGE_CHARS: usize = 1000;

fn binding(purpose: &'static str, id: Uuid) -> Binding<'static> {
    Binding {
        purpose,
        record: id,
    }
}

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn looks_valid(token: &str) -> bool {
    token.len() == TOKEN_PREFIX.len() + 43
        && token.starts_with(TOKEN_PREFIX)
        && token[TOKEN_PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn new_token() -> LinkResult<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| LinkError::Crypto(e.to_string()))?;
    Ok(format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

fn crypto_err(what: &str) -> LinkError {
    LinkError::Crypto(what.to_owned())
}

/// The AES-256-GCM key both sides derive: HKDF-SHA256 of the ECDH secret,
/// salted with the ephemeral public key then the request's.
fn derive_key(
    private: &PrivateKey,
    peer: &[u8],
    ephemeral: &[u8],
    request: &[u8],
) -> LinkResult<Zeroizing<[u8; 32]>> {
    let bad = || crypto_err("the submission's key isn't right");
    let shared = agreement::agree(
        private,
        UnparsedPublicKey::new(&ECDH_P256, peer),
        bad(),
        |secret| Ok(Zeroizing::new(secret.to_vec())),
    )?;
    let mut salt = Vec::with_capacity(ephemeral.len() + request.len());
    salt.extend_from_slice(ephemeral);
    salt.extend_from_slice(request);
    let prk = aws_lc_rs::hkdf::Salt::new(aws_lc_rs::hkdf::HKDF_SHA256, &salt).extract(&shared);
    let mut key = Zeroizing::new([0u8; 32]);
    prk.expand(&[INFO], aws_lc_rs::hkdf::HKDF_SHA256)
        .and_then(|okm| okm.fill(key.as_mut()))
        .map_err(|_| bad())?;
    Ok(key)
}

/// A request's key pair: (public key, private key's 32 bytes).
fn new_key_pair() -> LinkResult<(Vec<u8>, Zeroizing<Vec<u8>>)> {
    let private = PrivateKey::generate(&ECDH_P256).map_err(|_| crypto_err("key generation"))?;
    let public = private
        .compute_public_key()
        .map_err(|_| crypto_err("key generation"))?;
    let bytes: EcPrivateKeyBin<'static> = private
        .as_be_bytes()
        .map_err(|_| crypto_err("key generation"))?;
    Ok((
        public.as_ref().to_vec(),
        Zeroizing::new(bytes.as_ref().to_vec()),
    ))
}

/// Encrypts `plain` to a request's public key, as the browser does
/// (`packages/ui/src/secret-links.ts`, `encryptForRequest`): `(ephemeral
/// key, payload)`, both base64, the payload the 12-byte nonce then the
/// AES-256-GCM ciphertext and tag of the same JSON as a link's.
///
/// # Errors
/// [`LinkError::Crypto`] if `public_key` isn't a P-256 point.
pub fn seal_for_request(public_key: &[u8], plain: &Plain) -> LinkResult<(String, String)> {
    use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    let ephemeral = PrivateKey::generate(&ECDH_P256).map_err(|_| crypto_err("key generation"))?;
    let ephemeral_public = ephemeral
        .compute_public_key()
        .map_err(|_| crypto_err("key generation"))?;
    let key = derive_key(
        &ephemeral,
        public_key,
        ephemeral_public.as_ref(),
        public_key,
    )?;
    let json = Zeroizing::new(
        serde_json::to_vec(&PlainJson::from(plain))
            .map_err(|e| LinkError::Crypto(e.to_string()))?,
    );
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|e| LinkError::Crypto(e.to_string()))?;
    let sealing = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, key.as_ref()).map_err(|_| crypto_err("key"))?,
    );
    let mut buffer = json.to_vec();
    sealing
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut buffer,
        )
        .map_err(|_| crypto_err("encrypting failed"))?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&buffer);
    Ok((
        STANDARD.encode(ephemeral_public.as_ref()),
        STANDARD.encode(out),
    ))
}

/// Decrypts a submission with the request's private key.
fn open_submission(
    private_key: &[u8],
    public_key: &[u8],
    ephemeral: &[u8],
    payload: &[u8],
) -> LinkResult<Plain> {
    use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    let bad = || crypto_err("the submission couldn't be decrypted");
    let private = PrivateKey::from_private_key(&ECDH_P256, private_key).map_err(|_| bad())?;
    let key = derive_key(&private, ephemeral, ephemeral, public_key)?;
    if payload.len() < NONCE_LEN + TAG_LEN {
        return Err(bad());
    }
    let (nonce, sealed) = payload.split_at(NONCE_LEN);
    let opening = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key.as_ref()).map_err(|_| bad())?);
    let mut buffer = Zeroizing::new(sealed.to_vec());
    let plain = opening
        .open_in_place(
            Nonce::try_assume_unique_for_key(nonce).map_err(|_| bad())?,
            Aad::empty(),
            &mut buffer,
        )
        .map_err(|_| bad())?;
    let json: PlainJson = serde_json::from_slice(plain).map_err(|_| bad())?;
    json.into_plain().map_err(|()| bad())
}

/// Decrypts a submission as Huxley does, for tests: `private_key` is the
/// request's 32-byte P-256 scalar.
///
/// # Errors
/// [`LinkError::Crypto`] if it doesn't fit the key.
#[doc(hidden)]
pub fn open_with(
    private_key: &[u8],
    public_key: &[u8],
    ephemeral_b64: &str,
    payload_b64: &str,
) -> LinkResult<Plain> {
    let bad = || crypto_err("not base64");
    open_submission(
        private_key,
        public_key,
        &STANDARD.decode(ephemeral_b64).map_err(|_| bad())?,
        &STANDARD.decode(payload_b64).map_err(|_| bad())?,
    )
}

// ---------------------------------------------------------------------------
// Making requests

/// A new request.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewSecretRequest)]
pub struct NewRequest {
    /// The organization it's for (a client, or the provider itself).
    pub org_id: Uuid,
    /// For staff: what it's for. Never shown on the request's page.
    #[serde(default)]
    pub label: Option<String>,
    /// Shown to the client: what to send, e.g. "The Wi-Fi password for the
    /// front office". At most 1,000 characters.
    #[serde(default)]
    pub message: Option<String>,
    /// Whether they may send a file (when the settings allow files).
    #[serde(default)]
    pub allow_file: bool,
    /// Only this contact, signed in to the portal, may answer.
    #[serde(default)]
    pub contact_id: Option<Uuid>,
    /// The ticket it's for.
    #[serde(default)]
    pub ticket_id: Option<Uuid>,
    /// The vault item it's for: saving the answer replaces its secret.
    #[serde(default)]
    pub vault_item_id: Option<Uuid>,
    /// Hours it waits for an answer. Default: the settings' for links.
    #[serde(default)]
    pub expires_in_hours: Option<i32>,
}

/// A request, as staff see it (never what was sent).
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SecretRequest)]
pub struct RequestView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub label: String,
    pub message: String,
    pub allow_file: bool,
    pub contact_id: Option<Uuid>,
    pub contact_name: Option<String>,
    pub ticket_id: Option<Uuid>,
    pub vault_item_id: Option<Uuid>,
    pub vault_item_name: Option<String>,
    /// `open` (waiting for an answer), `received` (an answer is waiting
    /// for you) or `closed`.
    pub state: String,
    /// Closed: `time` (no answer in time), `manual`, `saved` (to the
    /// vault) or `purged` (kept too long after it came).
    pub closed_reason: Option<String>,
    /// The answer has a file.
    pub has_file: bool,
    /// When an answer waiting here is deleted, unless it's saved to the
    /// vault or the request is closed first (the settings'
    /// `keepReceivedDays` after it came).
    #[serde(with = "time::serde::rfc3339::option")]
    pub keep_until: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub received_at: Option<OffsetDateTime>,
    /// The portal account that answered, if signed in.
    pub received_portal_account_id: Option<Uuid>,
    pub received_ip: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    /// The vault item the answer was saved to.
    pub saved_vault_item_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl RequestView {
    /// Whether its link still takes an answer.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.state == "open"
    }
}

const VIEW_SELECT: &str = "SELECT r.id, r.org_id, o.name AS org_name, r.label, r.message, r.allow_file, \
        r.contact_id, NULLIF(btrim(c.first_name || ' ' || c.last_name), '') AS contact_name, \
        r.ticket_id, r.vault_item_id, v.name AS vault_item_name, \
        CASE WHEN r.closed_at IS NOT NULL THEN 'closed' \
             WHEN r.received_at IS NOT NULL THEN 'received' \
             WHEN r.expires_at <= now() THEN 'closed' ELSE 'open' END AS state, \
        CASE WHEN r.closed_at IS NULL AND r.received_at IS NULL AND r.expires_at <= now() \
             THEN 'time' ELSE r.closed_reason END AS closed_reason, \
        r.has_file, \
        CASE WHEN r.closed_at IS NULL AND r.received_at IS NOT NULL \
             THEN r.received_at + make_interval(days => (SELECT keep_received_days FROM secret_link_settings)) \
        END AS keep_until, \
        r.expires_at, r.received_at, r.received_portal_account_id, \
        host(r.received_ip) AS received_ip, r.closed_at, r.saved_vault_item_id, \
        r.created_by, u.display_name AS created_by_name, r.created_at \
   FROM secret_requests r JOIN organizations o ON o.id = r.org_id \
   LEFT JOIN crm_contacts c ON c.id = r.contact_id \
   LEFT JOIN vault_items v ON v.id = r.vault_item_id \
   LEFT JOIN users u ON u.id = r.created_by";

/// A new request and its token (given out once; only its hash is kept).
#[derive(Debug)]
pub struct CreatedRequest {
    pub request: RequestView,
    pub token: String,
}

/// Raises `secret_request.created` for workflows (sc-333): what was asked
/// for, never a way to answer it (the token) or the answer.
async fn created(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    label: &str,
    input: &NewRequest,
    expires_at: OffsetDateTime,
) -> LinkResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "secret_request.created",
            org_id: Some(input.org_id),
            subject_type: "secret_request",
            subject_id: id,
            payload: json!({
                "requestId": id, "label": label, "createdById": ctx.actor.id(),
                "contactId": input.contact_id, "ticketId": input.ticket_id,
                "vaultItemId": input.vault_item_id, "allowFile": input.allow_file,
                "expiresAt": expires_at.format(&time::format_description::well_known::Rfc3339).ok(),
                "link": format!("/secret-links/requests/{id}"),
            }),
        },
    )
    .await?;
    Ok(())
}

/// Makes a request.
///
/// # Errors
/// [`LinkError::Invalid`] naming the field that doesn't fit.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    input: &NewRequest,
) -> LinkResult<CreatedRequest> {
    let limits = crate::settings(&mut *conn).await?;
    let hours = input.expires_in_hours.unwrap_or(limits.default_hours);
    if !(1..=limits.max_days * 24).contains(&hours) {
        return Err(LinkError::invalid(
            "expiresInHours",
            format!(
                "1 to {} hours ({} days)",
                limits.max_days * 24,
                limits.max_days
            ),
        ));
    }
    let label = input.label.as_deref().map_or_default(str::trim);
    if label.chars().count() > 200 || label.chars().any(char::is_control) {
        return Err(LinkError::invalid(
            "label",
            "at most 200 characters, on one line",
        ));
    }
    let message = input.message.as_deref().map_or_default(str::trim);
    if message.chars().count() > MAX_MESSAGE_CHARS
        || message.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(LinkError::invalid(
            "message",
            format!("at most {MAX_MESSAGE_CHARS} characters"),
        ));
    }
    if input.allow_file && !limits.allow_files {
        return Err(LinkError::invalid("allowFile", "files aren't allowed"));
    }
    crate::check_targets(
        &mut *conn,
        input.org_id,
        input.contact_id,
        input.ticket_id,
        input.vault_item_id,
    )
    .await?;
    let id = huxley_core::new_id();
    let (public_key, private_key) = new_key_pair()?;
    let sealed = crypto
        .encrypt(input.org_id, binding(KEY_PURPOSE, id), &private_key)
        .await
        .map_err(|e| LinkError::Crypto(e.to_string()))?;
    let token = new_token()?;
    let expires_at = OffsetDateTime::now_utc() + time::Duration::hours(i64::from(hours));
    sqlx::query(
        "INSERT INTO secret_requests (id, org_id, token_hash, label, message, allow_file, \
                contact_id, ticket_id, vault_item_id, public_key, private_key_sealed, \
                expires_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(token_hash(&token))
    .bind(label)
    .bind(message)
    .bind(input.allow_file)
    .bind(input.contact_id)
    .bind(input.ticket_id)
    .bind(input.vault_item_id)
    .bind(&public_key)
    .bind(&sealed)
    .bind(expires_at)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("secret_request.created")
            .org(input.org_id)
            .target("secret_request", id)
            .details(json!({
                "label": label,
                "expiresAt": expires_at.format(&time::format_description::well_known::Rfc3339).ok(),
                "file": input.allow_file,
                "contactId": input.contact_id,
                "ticketId": input.ticket_id,
                "vaultItemId": input.vault_item_id,
            })),
    )
    .await?;
    created(&mut *conn, ctx, id, label, input, expires_at).await?;
    Ok(CreatedRequest {
        request: get(conn, id).await?,
        token,
    })
}

/// Which requests to list.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub org_id: Option<Uuid>,
    pub ticket_id: Option<Uuid>,
    pub vault_item_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub limit: i64,
}

/// Requests in scope, newest first.
pub async fn list(conn: &mut PgConnection, filter: &Filter) -> LinkResult<Vec<RequestView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VIEW_SELECT} WHERE ($1::uuid IS NULL OR r.org_id = $1) \
            AND ($2::uuid IS NULL OR r.ticket_id = $2) \
            AND ($3::uuid IS NULL OR r.vault_item_id = $3) \
            AND ($4::uuid IS NULL OR r.created_by = $4) \
          ORDER BY r.created_at DESC LIMIT $5"
    )))
    .bind(filter.org_id)
    .bind(filter.ticket_id)
    .bind(filter.vault_item_id)
    .bind(filter.created_by)
    .bind(filter.limit.clamp(1, 1000))
    .fetch_all(conn)
    .await?)
}

/// A request.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> LinkResult<RequestView> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VIEW_SELECT} WHERE r.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(LinkError::NotFound)
}

/// Ends a request: its key and any answer are deleted. Recorded once.
async fn finish(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reason: &str,
    saved_to: Option<Uuid>,
) -> LinkResult<bool> {
    let org: Option<Uuid> = sqlx::query_scalar(
        "UPDATE secret_requests SET private_key_sealed = NULL, ephemeral_key = NULL, \
                payload_sealed = NULL, closed_at = now(), closed_reason = $2, \
                saved_vault_item_id = $3 \
          WHERE id = $1 AND closed_at IS NULL RETURNING org_id",
    )
    .bind(id)
    .bind(reason)
    .bind(saved_to)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(org) = org else { return Ok(false) };
    audit::record(
        conn,
        ctx,
        AuditRecord::new("secret_request.closed")
            .org(org)
            .target("secret_request", id)
            .details(json!({ "reason": reason, "vaultItemId": saved_to })),
    )
    .await?;
    Ok(true)
}

/// Closes a request now (by hand): its link stops working and any answer
/// is deleted.
pub async fn close(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> LinkResult<RequestView> {
    get(&mut *conn, id).await?;
    finish(&mut *conn, ctx, id, "manual", None).await?;
    get(conn, id).await
}

/// Deletes a request; the audit log keeps what happened.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> LinkResult<()> {
    let request = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM secret_requests WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("secret_request.deleted")
            .org(request.org_id)
            .target("secret_request", id)
            .details(json!({ "label": request.label, "state": request.state })),
    )
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Held {
    org_id: Uuid,
    public_key: Vec<u8>,
    private_key_sealed: Option<Vec<u8>>,
    ephemeral_key: Option<Vec<u8>>,
    payload_sealed: Option<Vec<u8>>,
}

/// Decrypts the answer waiting in request `id` (locking it).
async fn answer(conn: &mut PgConnection, crypto: &Crypto, id: Uuid) -> LinkResult<(Uuid, Plain)> {
    let held: Option<Held> = sqlx::query_as(
        "SELECT org_id, public_key, private_key_sealed, ephemeral_key, payload_sealed \
           FROM secret_requests WHERE id = $1 AND closed_at IS NULL AND received_at IS NOT NULL \
            FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(Held {
        org_id,
        public_key,
        private_key_sealed: Some(key),
        ephemeral_key: Some(ephemeral),
        payload_sealed: Some(payload),
    }) = held
    else {
        return Err(LinkError::NotFound);
    };
    let private = crypto
        .decrypt(binding(KEY_PURPOSE, id), &key)
        .await
        .map_err(|e| LinkError::Crypto(e.to_string()))?;
    let payload = crypto
        .decrypt(binding(PAYLOAD_PURPOSE, id), &payload)
        .await
        .map_err(|e| LinkError::Crypto(e.to_string()))?;
    let plain = open_submission(&private, &public_key, &ephemeral, &payload)?;
    Ok((org_id, plain))
}

/// Reveals the answer to staff. Audited (`secret_request.revealed`); the
/// answer stays until it's saved, closed, deleted or kept too long.
pub async fn reveal(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    id: Uuid,
) -> LinkResult<Plain> {
    let (org_id, plain) = answer(&mut *conn, crypto, id).await?;
    // Kept on the request for as long as it lasts (sc-380), so saving it
    // doesn't hang on the audit log's retention.
    if let Some(user) = ctx.actor.id() {
        sqlx::query(
            "INSERT INTO secret_request_reveals (request_id, org_id, user_id) VALUES ($1, $2, $3) \
             ON CONFLICT (request_id, user_id) DO UPDATE SET last_revealed_at = now()",
        )
        .bind(id)
        .bind(org_id)
        .bind(user)
        .execute(&mut *conn)
        .await?;
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("secret_request.revealed")
            .org(org_id)
            .target("secret_request", id)
            .details(json!({ "file": plain.file.is_some() })),
    )
    .await?;
    Ok(plain)
}

/// Whether `user` has revealed request `id`'s answer (sc-378), as the
/// request records it (sc-380; not the audit log, whose retention may
/// prune the reveal). Someone else's reveal doesn't count. A request takes
/// one answer, so any reveal of it was of this answer.
pub async fn revealed_by(conn: &mut PgConnection, id: Uuid, user: Uuid) -> LinkResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM secret_request_reveals \
          WHERE request_id = $1 AND user_id = $2)",
    )
    .bind(id)
    .bind(user)
    .fetch_one(conn)
    .await?)
}

/// The answer, for saving to the vault: the caller writes it there and
/// then calls [`saved`] in the same transaction.
pub async fn take(conn: &mut PgConnection, crypto: &Crypto, id: Uuid) -> LinkResult<Plain> {
    Ok(answer(conn, crypto, id).await?.1)
}

/// Records that the answer went to vault item `item`, and deletes it here.
pub async fn saved(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    item: Uuid,
) -> LinkResult<()> {
    finish(conn, ctx, id, "saved", Some(item)).await?;
    Ok(())
}

/// The link to request `token`'s page at the portal address `base`.
#[must_use]
pub fn url(base: &str, token: &str) -> String {
    format!("{}/r/{token}", base.trim_end_matches('/'))
}

// ---------------------------------------------------------------------------
// Answering (no staff session: the link is the credential)

/// An open request found by its token.
#[derive(Debug, Clone, Copy)]
pub struct Found {
    pub id: Uuid,
    pub org_id: Uuid,
}

/// Finds an open request by its token (any organization; run it unscoped).
/// Unknown, malformed, answered and ended tokens are all `NotFound`.
pub async fn lookup(conn: &mut PgConnection, token: &str) -> LinkResult<Found> {
    if !looks_valid(token) {
        return Err(LinkError::NotFound);
    }
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, org_id FROM secret_requests \
          WHERE token_hash = $1 AND closed_at IS NULL AND received_at IS NULL \
            AND expires_at > now()",
    )
    .bind(token_hash(token))
    .fetch_optional(conn)
    .await?;
    row.map(|(id, org_id)| Found { id, org_id })
        .ok_or(LinkError::NotFound)
}

/// What the request's page shows.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = SecretRequestPublic)]
#[allow(clippy::struct_excessive_bools)] // independent facts the page shows
pub struct PublicView {
    /// Who's asking: the provider above the request's organization.
    pub from: String,
    /// What they're asking for.
    pub message: String,
    /// A file may be sent, up to `maxFileKb`.
    pub allow_file: bool,
    pub max_file_kb: i32,
    /// Only a particular contact may answer, signed in to the portal.
    pub contact_only: bool,
    pub signed_in: bool,
    pub signed_in_as_contact: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// The request's P-256 public key (uncompressed, base64url): encrypt
    /// the answer to it.
    pub public_key: String,
}

#[derive(sqlx::FromRow)]
struct Open {
    org_id: Uuid,
    message: String,
    allow_file: bool,
    contact_id: Option<Uuid>,
    public_key: Vec<u8>,
    expires_at: OffsetDateTime,
    created_by: Option<Uuid>,
    label: String,
    ticket_id: Option<Uuid>,
}

async fn open_row(conn: &mut PgConnection, id: Uuid, lock: bool) -> LinkResult<Open> {
    let row: Option<Open> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT org_id, message, allow_file, contact_id, public_key, expires_at, created_by, \
                label, ticket_id \
           FROM secret_requests WHERE id = $1 AND closed_at IS NULL AND received_at IS NULL \
            AND expires_at > now(){}",
        if lock { " FOR UPDATE" } else { "" }
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?;
    row.ok_or(LinkError::NotFound)
}

/// The request's page.
pub async fn public_view(
    conn: &mut PgConnection,
    found: Found,
    viewer: Option<Viewer>,
) -> LinkResult<PublicView> {
    let request = open_row(&mut *conn, found.id, false).await?;
    let limits = crate::settings(&mut *conn).await?;
    Ok(PublicView {
        from: crate::provider_name(&mut *conn, request.org_id).await?,
        message: request.message,
        allow_file: request.allow_file && limits.allow_files,
        max_file_kb: limits.max_file_kb,
        contact_only: request.contact_id.is_some(),
        signed_in: viewer.is_some(),
        signed_in_as_contact: request
            .contact_id
            .is_some_and(|c| viewer.is_some_and(|v| v.contact_id == c)),
        expires_at: request.expires_at,
        public_key: URL_SAFE_NO_PAD.encode(&request.public_key),
    })
}

/// An answer, as the browser encrypted it.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SecretRequestAnswer)]
pub struct Answer {
    /// The browser's ephemeral P-256 public key (uncompressed, base64).
    pub ephemeral_key: String,
    /// Base64: the 12-byte nonce, then the AES-256-GCM ciphertext and tag.
    pub payload: String,
    /// Whether it has a file.
    #[serde(default)]
    pub has_file: bool,
}

/// What answering gave.
#[derive(Debug, PartialEq, Eq)]
pub enum Answered {
    Received,
    /// Only a particular contact, signed in to the portal, may answer.
    SignInRequired,
    /// Signed in as someone else.
    WrongContact,
}

/// Takes the answer to a request: checks the contact and the answer's
/// shape and size, keeps it (sealed again), and stops the link. Raises
/// `secret_request.answered` (without the answer), for the person who
/// asked to be told. Nothing is decrypted here.
pub async fn submit(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    found: Found,
    answer: &Answer,
    viewer: Option<Viewer>,
) -> LinkResult<Answered> {
    let request = open_row(&mut *conn, found.id, true).await?;
    if let Some(contact) = request.contact_id {
        match viewer {
            None => return Ok(Answered::SignInRequired),
            Some(v) if v.contact_id != contact => return Ok(Answered::WrongContact),
            Some(_) => {}
        }
    }
    let limits = crate::settings(&mut *conn).await?;
    let ephemeral = STANDARD
        .decode(answer.ephemeral_key.trim())
        .ok()
        .filter(|k| k.len() == POINT_LEN && k[0] == 0x04)
        .ok_or_else(|| LinkError::invalid("ephemeralKey", "an uncompressed P-256 point, base64"))?;
    let payload = STANDARD
        .decode(answer.payload.trim())
        .map_err(|_| LinkError::invalid("payload", "base64 of the encrypted answer"))?;
    if payload.len() < NONCE_LEN + TAG_LEN + 1 {
        return Err(LinkError::invalid("payload", "too short to be encrypted"));
    }
    let files = request.allow_file && limits.allow_files;
    if answer.has_file && !files {
        return Err(LinkError::invalid(
            "hasFile",
            "this request doesn't take files",
        ));
    }
    let most = if files {
        limits.max_payload_bytes()
    } else {
        crate::Settings {
            allow_files: false,
            ..limits.clone()
        }
        .max_payload_bytes()
    };
    if payload.len() > most {
        return Err(LinkError::invalid(
            "payload",
            if files {
                format!("too large: files may be at most {} KiB", limits.max_file_kb)
            } else {
                "too large".to_owned()
            },
        ));
    }
    let sealed = crypto
        .encrypt(found.org_id, binding(PAYLOAD_PURPOSE, found.id), &payload)
        .await
        .map_err(|e| LinkError::Crypto(e.to_string()))?;
    sqlx::query(
        "UPDATE secret_requests SET ephemeral_key = $2, payload_sealed = $3, payload_bytes = $4, \
                has_file = $5, received_at = now(), received_ip = $6::inet, \
                received_user_agent = $7, received_portal_account_id = $8 \
          WHERE id = $1",
    )
    .bind(found.id)
    .bind(&ephemeral)
    .bind(&sealed)
    .bind(i32::try_from(payload.len()).unwrap_or(i32::MAX))
    .bind(answer.has_file)
    .bind(ctx.ip.map(|ip| ip.to_string()))
    .bind(ctx.user_agent_truncated())
    .bind(viewer.map(|v| v.account_id))
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("secret_request.received")
            .org(request.org_id)
            .target("secret_request", found.id)
            .details(json!({
                "file": answer.has_file,
                "portalAccountId": viewer.map(|v| v.account_id),
            })),
    )
    .await?;
    answered(conn, found.id, &request, answer.has_file, viewer).await?;
    Ok(Answered::Received)
}

/// Raises `secret_request.answered`: that it came, for workflows (the
/// Secret links pack tells whoever asked). Never the answer, which stays
/// sealed until a person reveals it or saves it to the vault.
async fn answered(
    conn: &mut PgConnection,
    id: Uuid,
    request: &Open,
    has_file: bool,
    viewer: Option<Viewer>,
) -> LinkResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: "secret_request.answered",
            org_id: Some(request.org_id),
            subject_type: "secret_request",
            subject_id: id,
            payload: json!({
                "requestId": id,
                "label": request.label,
                "createdById": request.created_by,
                "contactId": request.contact_id,
                "ticketId": request.ticket_id,
                "hasFile": has_file,
                "portalAccountId": viewer.map(|v| v.account_id),
                "link": format!("/secret-links/requests/{id}"),
            }),
        },
    )
    .await?;
    Ok(())
}

/// Ends requests nobody answered in time, and deletes answers kept longer
/// than the settings' `keep_received_days`, a batch at a time, auditing
/// each.
pub async fn sweep(conn: &mut PgConnection, batch: i64) -> LinkResult<usize> {
    let ended: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "UPDATE secret_requests r SET private_key_sealed = NULL, ephemeral_key = NULL, \
                payload_sealed = NULL, closed_at = now(), \
                closed_reason = CASE WHEN r.received_at IS NULL THEN 'time' ELSE 'purged' END \
          WHERE r.id IN (SELECT id FROM secret_requests WHERE closed_at IS NULL \
                           AND ((received_at IS NULL AND expires_at <= now()) \
                             OR received_at <= now() - make_interval(days => \
                                  (SELECT keep_received_days FROM secret_link_settings))) \
                         LIMIT $1 FOR UPDATE SKIP LOCKED) \
          RETURNING r.id, r.org_id, r.closed_reason",
    )
    .bind(batch)
    .fetch_all(&mut *conn)
    .await?;
    let ctx = RequestContext::system(huxley_core::Via::System);
    for (id, org_id, reason) in &ended {
        audit::record(
            &mut *conn,
            &ctx,
            AuditRecord::new("secret_request.closed")
                .org(*org_id)
                .target("secret_request", *id)
                .details(json!({ "reason": reason })),
        )
        .await?;
        if reason == "time" {
            outbox::emit(
                &mut *conn,
                DomainEvent {
                    event_type: "secret_request.expired",
                    org_id: Some(*org_id),
                    subject_type: "secret_request",
                    subject_id: *id,
                    payload: json!({
                        "requestId": id, "link": format!("/secret-links/requests/{id}"),
                    }),
                },
            )
            .await?;
        }
    }
    Ok(ended.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlainFile;

    #[test]
    fn answers_round_trip_and_need_the_requests_key() {
        let (public, private) = new_key_pair().unwrap();
        assert_eq!(public.len(), POINT_LEN);
        let plain = Plain {
            text: Some("wifi: correct horse".into()),
            file: Some(PlainFile {
                name: "key.pem".into(),
                content_type: "application/x-pem-file".into(),
                data: vec![0, 1, 2, 255],
            }),
        };
        let (ephemeral, payload) = seal_for_request(&public, &plain).unwrap();
        assert_eq!(
            open_with(&private, &public, &ephemeral, &payload).unwrap(),
            plain
        );
        let (other_public, other_private) = new_key_pair().unwrap();
        assert!(open_with(&other_private, &other_public, &ephemeral, &payload).is_err());
        assert!(seal_for_request(b"not a point", &plain).is_err());
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn answers_the_browser_made_open() {
        // Made with Web Crypto by `encryptForRequest` in
        // packages/ui/src/secret-links.ts, to a key pair made there too.
        let private = hex("11d85d5c9c978128f14e9be87fbf6197f3341aaa24e0273939a15a146afcd60d");
        let public = hex(
            "04c0f10892eabc6d1b4c427fd90e102b9e569df2a5d3c8a222dc6457a454eeae59e543f87cb69a855d3f29f1d4c92f6396f2358b557d25ffc9bac0ca67cf4a451e",
        );
        let ephemeral = "BPkjrjN1XL+w747dDYs9Ywe1soIfmwXuCPZDklxAgSE46XeQZuwYq23cszs+NZtBxgd3V84GdZQbymT8k9C9a90=";
        let payload = "rmuUFwkehjy2NT5alH/KJYMYtSPKuLIGblQjtlGt3ETUIeWi5omRyQmYZ4Svek86CJtkBXP8qiTg4u/pqF3yMJ8RmrgosV5Is3jdffp/9CU9UPlkzMIJXZcIIvYYeTzBmUQe3Lt8E4iTtuLz60YzQVbh7rN9cUE=";
        let plain = open_with(&private, &public, ephemeral, payload).unwrap();
        assert_eq!(plain.text.as_deref(), Some("from the browser"));
        let file = plain.file.unwrap();
        assert_eq!(
            (file.name.as_str(), file.data.as_slice()),
            ("a.txt", &b"hi"[..])
        );
    }

    #[test]
    fn tokens_are_shape_checked() {
        let token = new_token().unwrap();
        assert!(looks_valid(&token), "{token}");
        assert!(!looks_valid(&format!("hxl_{}", &token[4..])));
    }
}
