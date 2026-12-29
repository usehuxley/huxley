//! Secret links (sc-319, ADR-148): one-time links for sending a password
//! or a small file, in the manner of Password Pusher.
//!
//! - **Encrypted twice.** The browser encrypts the payload (AES-256-GCM)
//!   with a random key that only ever travels in the link's `#fragment`,
//!   which browsers never send to a server. Huxley gets the ciphertext and
//!   seals it again at rest with the organization's data key (purpose
//!   `secret_link_payload`, bound to the row). Links made on the server
//!   (the `core.secret_link.create` workflow step) do the browser's part
//!   in [`seal_payload`] and hand out the key once, in the link.
//! - **Tokens** are 256 random bits (`hxl_` + 43 base64url characters);
//!   only their SHA-256 is kept. Unknown, used up and expired links all
//!   look the same.
//! - **Views and time:** a link opens at most `max_views` times and until
//!   `expires_at`. When either runs out, or someone expires it, the
//!   payload is deleted (set to NULL), not just flagged; what's left is
//!   the record of who made it and who opened it.
//! - **Passphrase** (optional, Argon2id): checked before the payload is
//!   handed out. Ten wrong tries expire the link.
//! - **Contact** (optional): only that contact, signed in to the portal,
//!   can open it.
//! - Every opening (and refused try) is kept in `secret_link_views` with
//!   the address and browser; creating, opening, expiring and deleting are
//!   audited. The payload is never in either.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use huxley_core::RequestContext;
use huxley_crypto::{Binding, Crypto};
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;
use zeroize::Zeroizing;

pub mod requests;
mod sweep;
pub use sweep::{purge_expired, run_sweeper};

/// The feature module.
pub const MODULE: &str = "secret_links";

/// What a link's token starts with.
pub const TOKEN_PREFIX: &str = "hxl_";

const PURPOSE: &str = "secret_link_payload";

/// Wrong passphrases a link takes before it's expired.
pub const MAX_FAILED_PASSPHRASES: i32 = 10;

/// The longest text a link holds, in characters.
pub const MAX_TEXT_CHARS: usize = 20_000;

/// Room in a payload for its text and the JSON around it, on top of the
/// file (base64, a third larger) when files are allowed.
const PAYLOAD_OVERHEAD: usize = 96 * 1024;

/// AES-GCM's nonce and tag.
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("not found")]
    NotFound,
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
    #[error("{0}")]
    Crypto(String),
    #[error(transparent)]
    Db(#[from] huxley_db::DbError),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

impl LinkError {
    fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.to_owned(),
            message: message.into(),
        }
    }
}

pub type LinkResult<T> = Result<T, LinkError>;

// ---------------------------------------------------------------------------
// Settings

/// Instance-wide defaults and limits (Settings → Secret Links).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SecretLinkSettings)]
pub struct Settings {
    /// Views a new link allows unless its maker says otherwise.
    pub default_views: i32,
    /// The most views a link may allow (1 to 100).
    pub max_views: i32,
    /// Hours a new link lasts unless its maker says otherwise.
    pub default_hours: i32,
    /// The longest a link may last, in days (1 to 90).
    pub max_days: i32,
    /// Whether links may carry a file.
    pub allow_files: bool,
    /// The largest file, in KiB (1 to 10,240).
    pub max_file_kb: i32,
    /// Whether new links ask for a click before revealing, by default.
    pub retrieval_step: bool,
    /// Days an answered secret request keeps what the client sent, unless
    /// it's saved to the vault or the request is closed first (1 to
    /// [`requests::MAX_KEEP_RECEIVED_DAYS`], sc-344).
    pub keep_received_days: i32,
}

impl Settings {
    /// The largest payload (as the browser encrypted it) a link may hold.
    #[must_use]
    pub fn max_payload_bytes(&self) -> usize {
        let file = if self.allow_files {
            // Base64 inside the JSON before encrypting: 4 bytes per 3.
            usize::try_from(self.max_file_kb).unwrap_or(0) * 1024 * 4 / 3 + 4
        } else {
            0
        };
        file + PAYLOAD_OVERHEAD
    }

    fn validate(&self) -> LinkResult<()> {
        if !(1..=100).contains(&self.max_views) {
            return Err(LinkError::invalid("maxViews", "1 to 100"));
        }
        if !(1..=self.max_views).contains(&self.default_views) {
            return Err(LinkError::invalid(
                "defaultViews",
                format!("1 to the most views ({})", self.max_views),
            ));
        }
        if !(1..=90).contains(&self.max_days) {
            return Err(LinkError::invalid("maxDays", "1 to 90 days"));
        }
        if !(1..=self.max_days * 24).contains(&self.default_hours) {
            return Err(LinkError::invalid(
                "defaultHours",
                format!(
                    "1 to {} hours (the longest a link may last)",
                    self.max_days * 24
                ),
            ));
        }
        if !(1..=10_240).contains(&self.max_file_kb) {
            return Err(LinkError::invalid("maxFileKb", "1 to 10240 KiB"));
        }
        if !(1..=requests::MAX_KEEP_RECEIVED_DAYS).contains(&self.keep_received_days) {
            return Err(LinkError::invalid(
                "keepReceivedDays",
                format!("1 to {} days", requests::MAX_KEEP_RECEIVED_DAYS),
            ));
        }
        Ok(())
    }
}

/// The settings.
pub async fn settings(conn: &mut PgConnection) -> LinkResult<Settings> {
    Ok(sqlx::query_as(
        "SELECT default_views, max_views, default_hours, max_days, allow_files, max_file_kb, \
                retrieval_step, keep_received_days FROM secret_link_settings",
    )
    .fetch_one(conn)
    .await?)
}

/// Changes the settings (audited).
pub async fn update_settings(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    new: &Settings,
) -> LinkResult<Settings> {
    new.validate()?;
    let before = settings(&mut *conn).await?;
    sqlx::query(
        "UPDATE secret_link_settings SET default_views = $1, max_views = $2, default_hours = $3, \
                max_days = $4, allow_files = $5, max_file_kb = $6, retrieval_step = $7, \
                keep_received_days = $8, updated_at = now()",
    )
    .bind(new.default_views)
    .bind(new.max_views)
    .bind(new.default_hours)
    .bind(new.max_days)
    .bind(new.allow_files)
    .bind(new.max_file_kb)
    .bind(new.retrieval_step)
    .bind(new.keep_received_days)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("secret_link.settings_changed")
            .details(json!({ "before": before, "after": new })),
    )
    .await?;
    settings(conn).await
}

// ---------------------------------------------------------------------------
// The payload

/// A file in a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlainFile {
    pub name: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// What a link holds, before it's encrypted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plain {
    pub text: Option<String>,
    pub file: Option<PlainFile>,
}

/// The JSON the browser (or [`seal_payload`]) encrypts.
#[derive(Serialize, Deserialize)]
pub(crate) struct PlainJson {
    v: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<FileJson>,
}

#[derive(Serialize, Deserialize)]
struct FileJson {
    name: String,
    #[serde(rename = "type")]
    content_type: String,
    /// Base64.
    data: String,
}

impl From<&Plain> for PlainJson {
    fn from(plain: &Plain) -> Self {
        Self {
            v: 1,
            text: plain.text.clone(),
            file: plain.file.as_ref().map(|f| FileJson {
                name: f.name.clone(),
                content_type: f.content_type.clone(),
                data: STANDARD.encode(&f.data),
            }),
        }
    }
}

impl PlainJson {
    /// What it holds, or `Err` when its file isn't base64.
    pub(crate) fn into_plain(self) -> Result<Plain, ()> {
        Ok(Plain {
            text: self.text,
            file: match self.file {
                Some(f) => Some(PlainFile {
                    name: f.name,
                    content_type: f.content_type,
                    data: STANDARD.decode(f.data).map_err(|_| ())?,
                }),
                None => None,
            },
        })
    }
}

/// A payload encrypted as the browser does it: `(payload, key)`, the
/// payload base64 (nonce, then ciphertext and tag) for [`NewLink`] and the
/// key base64url for the link's `#fragment`.
///
/// # Errors
/// [`LinkError::Crypto`] if the system's random generator fails.
pub fn seal_payload(plain: &Plain) -> LinkResult<(String, Zeroizing<String>)> {
    use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    let json = Zeroizing::new(
        serde_json::to_vec(&PlainJson::from(plain))
            .map_err(|e| LinkError::Crypto(e.to_string()))?,
    );
    let mut key = Zeroizing::new([0u8; 32]);
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(key.as_mut()).map_err(|e| LinkError::Crypto(e.to_string()))?;
    getrandom::fill(&mut nonce).map_err(|e| LinkError::Crypto(e.to_string()))?;
    let sealing = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, key.as_ref()).map_err(|_| LinkError::Crypto("key".into()))?,
    );
    let mut buffer = json.to_vec();
    sealing
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut buffer,
        )
        .map_err(|_| LinkError::Crypto("encrypting failed".into()))?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&buffer);
    Ok((
        STANDARD.encode(out),
        Zeroizing::new(URL_SAFE_NO_PAD.encode(key.as_ref())),
    ))
}

/// Decrypts a payload with the key from a link, as the browser does.
///
/// # Errors
/// [`LinkError::Crypto`] if it isn't one, or the key doesn't fit.
pub fn open_payload(payload: &str, key: &str) -> LinkResult<Plain> {
    use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    let bad = || LinkError::Crypto("the payload or key isn't right".into());
    let bytes = STANDARD.decode(payload).map_err(|_| bad())?;
    let key = Zeroizing::new(URL_SAFE_NO_PAD.decode(key).map_err(|_| bad())?);
    if bytes.len() < NONCE_LEN + TAG_LEN || key.len() != 32 {
        return Err(bad());
    }
    let (nonce, sealed) = bytes.split_at(NONCE_LEN);
    let opening = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).map_err(|_| bad())?);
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

fn binding(id: Uuid) -> Binding<'static> {
    Binding {
        purpose: PURPOSE,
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

fn hasher() -> argon2::Argon2<'static> {
    let params = argon2::Params::new(19_456, 2, 1, None).expect("valid Argon2 parameters");
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
}

fn hash_passphrase(passphrase: &str) -> String {
    use argon2::PasswordHasher as _;
    hasher()
        .hash_password(passphrase.as_bytes())
        .expect("Argon2 hashing with valid parameters cannot fail")
        .to_string()
}

fn passphrase_matches(passphrase: &str, phc: &str) -> bool {
    use argon2::PasswordVerifier as _;
    passphrase.chars().count() <= 200
        && hasher().verify_password(passphrase.as_bytes(), phc).is_ok()
}

// ---------------------------------------------------------------------------
// Making links

/// A new link.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewSecretLink)]
pub struct NewLink {
    /// The organization it's for (a client, or the provider itself).
    pub org_id: Uuid,
    /// The payload as the browser encrypted it: base64 of the 12-byte
    /// nonce, then the AES-256-GCM ciphertext and tag. The key stays in
    /// the browser (it goes in the link's `#fragment`).
    pub payload: String,
    /// Whether the payload has a file (for the list; the file's name is
    /// only inside the payload).
    #[serde(default)]
    pub has_file: bool,
    /// For staff: what it is and who it's for. Never shown on the link.
    #[serde(default)]
    pub label: Option<String>,
    /// How many times it may be opened. Default: the settings'.
    #[serde(default)]
    pub views: Option<i32>,
    /// How many hours it lasts. Default: the settings'.
    #[serde(default)]
    pub expires_in_hours: Option<i32>,
    /// A passphrase the person must type to open it, told to them another
    /// way.
    #[serde(default)]
    pub passphrase: Option<String>,
    /// Only this contact, signed in to the portal, may open it.
    #[serde(default)]
    pub contact_id: Option<Uuid>,
    /// Ask for a click before revealing (so link scanners and previews
    /// don't use up a view). Default: the settings'.
    #[serde(default)]
    pub retrieval_step: Option<bool>,
    /// The ticket it was made for.
    #[serde(default)]
    pub ticket_id: Option<Uuid>,
    /// The vault item it was made from.
    #[serde(default)]
    pub vault_item_id: Option<Uuid>,
}

/// A link, as staff see it (never its payload).
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SecretLink)]
pub struct LinkView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub label: String,
    pub has_file: bool,
    pub has_passphrase: bool,
    pub contact_id: Option<Uuid>,
    pub contact_name: Option<String>,
    pub retrieval_step: bool,
    pub max_views: i32,
    pub views: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expired_at: Option<OffsetDateTime>,
    /// `views`, `time`, `manual` or `passphrase` (too many wrong ones).
    pub expired_reason: Option<String>,
    pub ticket_id: Option<Uuid>,
    pub vault_item_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl LinkView {
    /// Whether it can still be opened.
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.expired_at.is_none() && self.expires_at > OffsetDateTime::now_utc()
    }
}

const VIEW_SELECT: &str = "SELECT l.id, l.org_id, o.name AS org_name, l.label, l.has_file, \
        l.passphrase_hash IS NOT NULL AS has_passphrase, l.contact_id, \
        NULLIF(btrim(c.first_name || ' ' || c.last_name), '') AS contact_name, l.retrieval_step, \
        l.max_views, l.views, l.expires_at, l.expired_at, l.expired_reason, l.ticket_id, \
        l.vault_item_id, l.run_id, l.created_by, u.display_name AS created_by_name, l.created_at \
   FROM secret_links l JOIN organizations o ON o.id = l.org_id \
   LEFT JOIN crm_contacts c ON c.id = l.contact_id \
   LEFT JOIN users u ON u.id = l.created_by";

/// A new link and its token (given out once; only its hash is kept).
#[derive(Debug)]
pub struct Created {
    pub link: LinkView,
    pub token: String,
}

/// Makes a link. `run_id` is the workflow run making it, if any.
///
/// # Errors
/// [`LinkError::Invalid`] naming the field that doesn't fit the settings.
#[allow(clippy::too_many_lines)] // checks each option against the settings in turn
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    input: &NewLink,
    run_id: Option<Uuid>,
) -> LinkResult<Created> {
    let limits = settings(&mut *conn).await?;
    let payload = STANDARD
        .decode(input.payload.trim())
        .map_err(|_| LinkError::invalid("payload", "base64 of the encrypted payload"))?;
    if payload.len() < NONCE_LEN + TAG_LEN + 1 {
        return Err(LinkError::invalid("payload", "too short to be encrypted"));
    }
    if payload.len() > limits.max_payload_bytes() {
        return Err(LinkError::invalid(
            "payload",
            if limits.allow_files {
                format!("too large: files may be at most {} KiB", limits.max_file_kb)
            } else {
                "too large (files aren't allowed)".to_owned()
            },
        ));
    }
    if input.has_file && !limits.allow_files {
        return Err(LinkError::invalid("hasFile", "files aren't allowed"));
    }
    let views = input.views.unwrap_or(limits.default_views);
    if !(1..=limits.max_views).contains(&views) {
        return Err(LinkError::invalid(
            "views",
            format!("1 to {}", limits.max_views),
        ));
    }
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
    let passphrase = match input.passphrase.as_deref().filter(|p| !p.is_empty()) {
        Some(p) if p.chars().count() < 4 || p.chars().count() > 200 => {
            return Err(LinkError::invalid("passphrase", "4 to 200 characters"));
        }
        Some(p) => Some(hash_passphrase(p)),
        None => None,
    };
    check_targets(
        &mut *conn,
        input.org_id,
        input.contact_id,
        input.ticket_id,
        input.vault_item_id,
    )
    .await?;
    let id = huxley_core::new_id();
    let sealed = crypto
        .encrypt(input.org_id, binding(id), &payload)
        .await
        .map_err(|e| LinkError::Crypto(e.to_string()))?;
    let token = new_token()?;
    let expires_at = OffsetDateTime::now_utc() + time::Duration::hours(i64::from(hours));
    sqlx::query(
        "INSERT INTO secret_links (id, org_id, token_hash, label, payload_sealed, payload_bytes, \
                has_file, passphrase_hash, contact_id, retrieval_step, max_views, expires_at, \
                ticket_id, vault_item_id, run_id, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(token_hash(&token))
    .bind(label)
    .bind(&sealed)
    .bind(i32::try_from(payload.len()).unwrap_or(i32::MAX))
    .bind(input.has_file)
    .bind(&passphrase)
    .bind(input.contact_id)
    .bind(input.retrieval_step.unwrap_or(limits.retrieval_step))
    .bind(views)
    .bind(expires_at)
    .bind(input.ticket_id)
    .bind(input.vault_item_id)
    .bind(run_id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("secret_link.created")
            .org(input.org_id)
            .target("secret_link", id)
            .details(json!({
                "label": label,
                "views": views,
                "expiresAt": expires_at.format(&time::format_description::well_known::Rfc3339).ok(),
                "passphrase": passphrase.is_some(),
                "contactId": input.contact_id,
                "ticketId": input.ticket_id,
                "vaultItemId": input.vault_item_id,
                "runId": run_id,
                "file": input.has_file,
            })),
    )
    .await?;
    Ok(Created {
        link: get(conn, id).await?,
        token,
    })
}

/// Checks that the contact, ticket and vault item a link or request names
/// are at `org_id` (the contact may be below it).
pub(crate) async fn check_targets(
    conn: &mut PgConnection,
    org_id: Uuid,
    contact_id: Option<Uuid>,
    ticket_id: Option<Uuid>,
    vault_item_id: Option<Uuid>,
) -> LinkResult<()> {
    if let Some(contact) = contact_id {
        let found: Option<bool> = sqlx::query_scalar(
            "SELECT true FROM crm_contacts c WHERE c.id = $1 AND c.archived_at IS NULL AND c.org_id IN \
             (SELECT id FROM organizations WHERE path <@ (SELECT path FROM organizations WHERE id = $2))",
        )
        .bind(contact)
        .bind(org_id)
        .fetch_optional(&mut *conn)
        .await?;
        if found.is_none() {
            return Err(LinkError::invalid(
                "contactId",
                "that contact isn't at this organization or one below it",
            ));
        }
    }
    if let Some(ticket) = ticket_id {
        let org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM sd_tickets WHERE id = $1")
            .bind(ticket)
            .fetch_optional(&mut *conn)
            .await?;
        if org != Some(org_id) {
            return Err(LinkError::invalid(
                "ticketId",
                "that ticket isn't at this organization",
            ));
        }
    }
    if let Some(item) = vault_item_id {
        let org: Option<Uuid> = sqlx::query_scalar("SELECT org_id FROM vault_items WHERE id = $1")
            .bind(item)
            .fetch_optional(&mut *conn)
            .await?;
        if org != Some(org_id) {
            return Err(LinkError::invalid(
                "vaultItemId",
                "that vault item isn't at this organization",
            ));
        }
    }
    Ok(())
}

/// The name of the provider the client knows for `org_id`: the
/// organization itself when it's a provider, else the nearest above it.
pub(crate) async fn provider_name(conn: &mut PgConnection, org_id: Uuid) -> LinkResult<String> {
    let from: Option<String> = sqlx::query_scalar(
        "SELECT p.name FROM organizations o JOIN organizations p ON o.path <@ p.path \
          WHERE o.id = $1 AND p.kind = 'provider' ORDER BY nlevel(p.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(from.unwrap_or_default())
}

/// Which links to list.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub org_id: Option<Uuid>,
    pub ticket_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    /// Only links that can still be opened.
    pub live: bool,
    pub limit: i64,
}

/// Links in scope, newest first.
pub async fn list(conn: &mut PgConnection, filter: &Filter) -> LinkResult<Vec<LinkView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VIEW_SELECT} WHERE ($1::uuid IS NULL OR l.org_id = $1) \
            AND ($2::uuid IS NULL OR l.ticket_id = $2) \
            AND ($3::uuid IS NULL OR l.created_by = $3) \
            AND (NOT $4 OR (l.expired_at IS NULL AND l.expires_at > now())) \
          ORDER BY l.created_at DESC LIMIT $5"
    )))
    .bind(filter.org_id)
    .bind(filter.ticket_id)
    .bind(filter.created_by)
    .bind(filter.live)
    .bind(filter.limit.clamp(1, 1000))
    .fetch_all(conn)
    .await?)
}

/// A link.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> LinkResult<LinkView> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VIEW_SELECT} WHERE l.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(LinkError::NotFound)
}

/// One opening of a link, or a try.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SecretLinkView)]
pub struct View {
    /// `opened`, `wrong_passphrase`, `sign_in_required` or `wrong_contact`.
    pub outcome: String,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub portal_account_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
}

/// A link's openings and tries, oldest first.
pub async fn views(conn: &mut PgConnection, id: Uuid) -> LinkResult<Vec<View>> {
    Ok(sqlx::query_as(
        "SELECT outcome, host(ip) AS ip, user_agent, portal_account_id, at \
           FROM secret_link_views WHERE link_id = $1 ORDER BY at LIMIT 500",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// Deletes a live link's payload: it can't be opened any more.
/// Raises a secret link event for workflows (sc-333). Never with the
/// secret: only which link, and what happened.
pub(crate) async fn announce(
    conn: &mut PgConnection,
    event: &'static str,
    id: Uuid,
    org_id: Uuid,
    details: serde_json::Value,
) -> LinkResult<()> {
    let mut payload = json!({ "linkId": id, "link": format!("/secret-links/{id}") });
    if let (Some(p), serde_json::Value::Object(more)) = (payload.as_object_mut(), details) {
        p.extend(more);
    }
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type: event,
            org_id: Some(org_id),
            subject_type: "secret_link",
            subject_id: id,
            payload,
        },
    )
    .await?;
    Ok(())
}

async fn burn(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    org_id: Uuid,
    reason: &str,
) -> LinkResult<()> {
    let done = sqlx::query(
        "UPDATE secret_links SET payload_sealed = NULL, expired_at = now(), expired_reason = $2 \
          WHERE id = $1 AND expired_at IS NULL",
    )
    .bind(id)
    .bind(reason)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if done == 1 {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("secret_link.expired")
                .org(org_id)
                .target("secret_link", id)
                .details(json!({ "reason": reason })),
        )
        .await?;
        announce(
            conn,
            "secret_link.burned",
            id,
            org_id,
            json!({ "reason": reason }),
        )
        .await?;
    }
    Ok(())
}

/// Expires a link now: its payload is deleted.
pub async fn expire(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> LinkResult<LinkView> {
    let link = get(&mut *conn, id).await?;
    burn(&mut *conn, ctx, id, link.org_id, "manual").await?;
    get(conn, id).await
}

/// Deletes a link and its record of openings (the audit log keeps what
/// happened).
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> LinkResult<()> {
    let link = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM secret_links WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("secret_link.deleted")
            .org(link.org_id)
            .target("secret_link", id)
            .details(json!({ "label": link.label, "views": link.views })),
    )
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Opening links (no staff session: the link is the credential)

/// A live link found by its token.
#[derive(Debug, Clone, Copy)]
pub struct Found {
    pub id: Uuid,
    pub org_id: Uuid,
}

/// Finds a live link by its token (any organization; run it unscoped).
/// Unknown, malformed, used up and expired tokens are all `NotFound`.
pub async fn lookup(conn: &mut PgConnection, token: &str) -> LinkResult<Found> {
    if !looks_valid(token) {
        return Err(LinkError::NotFound);
    }
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, org_id FROM secret_links \
          WHERE token_hash = $1 AND expired_at IS NULL AND expires_at > now()",
    )
    .bind(token_hash(token))
    .fetch_optional(conn)
    .await?;
    row.map(|(id, org_id)| Found { id, org_id })
        .ok_or(LinkError::NotFound)
}

/// Who's opening a link, when they're signed in to the portal.
#[derive(Debug, Clone, Copy)]
pub struct Viewer {
    pub account_id: Uuid,
    pub contact_id: Uuid,
}

/// What the link's page shows before anything is revealed.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = SecretLinkPublic)]
#[allow(clippy::struct_excessive_bools)] // independent facts the page shows
pub struct PublicView {
    /// Who sent it: the organization the link belongs to's provider.
    pub from: String,
    pub needs_passphrase: bool,
    /// Only a particular contact may open it, signed in to the portal.
    pub contact_only: bool,
    /// The visitor is signed in to the portal (as anyone).
    pub signed_in: bool,
    /// The visitor is signed in as that contact.
    pub signed_in_as_contact: bool,
    /// Ask for a click before revealing.
    pub retrieval_step: bool,
    pub has_file: bool,
    pub views_left: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Live {
    org_id: Uuid,
    payload_sealed: Option<Vec<u8>>,
    passphrase_hash: Option<String>,
    failed_passphrases: i32,
    contact_id: Option<Uuid>,
    retrieval_step: bool,
    has_file: bool,
    max_views: i32,
    views: i32,
    expires_at: OffsetDateTime,
}

async fn live(conn: &mut PgConnection, id: Uuid, lock: bool) -> LinkResult<Live> {
    let row: Option<Live> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT org_id, payload_sealed, passphrase_hash, failed_passphrases, contact_id, \
                retrieval_step, has_file, max_views, views, expires_at \
           FROM secret_links WHERE id = $1 AND expired_at IS NULL AND expires_at > now(){}",
        if lock { " FOR UPDATE" } else { "" }
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?;
    row.ok_or(LinkError::NotFound)
}

/// The link's page, before anything is revealed (uses no view).
pub async fn public_view(
    conn: &mut PgConnection,
    found: Found,
    viewer: Option<Viewer>,
) -> LinkResult<PublicView> {
    let link = live(&mut *conn, found.id, false).await?;
    Ok(PublicView {
        from: provider_name(&mut *conn, link.org_id).await?,
        needs_passphrase: link.passphrase_hash.is_some(),
        contact_only: link.contact_id.is_some(),
        signed_in: viewer.is_some(),
        signed_in_as_contact: link
            .contact_id
            .is_some_and(|c| viewer.is_some_and(|v| v.contact_id == c)),
        retrieval_step: link.retrieval_step,
        has_file: link.has_file,
        views_left: (link.max_views - link.views).max(0),
        expires_at: link.expires_at,
    })
}

/// What opening a link gave. Refusals are recorded too, so commit either way.
#[derive(Debug)]
pub enum Opened {
    /// The payload as the browser encrypted it (base64), and views left.
    Payload {
        payload: Zeroizing<String>,
        views_left: i32,
    },
    /// No passphrase given, though one is needed (not counted as a try).
    PassphraseRequired,
    /// A wrong passphrase; the link is expired once tries run out.
    WrongPassphrase { tries_left: i32 },
    /// Only a particular contact, signed in to the portal, may open it.
    SignInRequired,
    /// Signed in as someone else.
    WrongContact,
}

/// Opens a link: checks the contact and passphrase, records the view,
/// and hands out the payload, deleting it when that was the last view.
pub async fn open(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    found: Found,
    passphrase: Option<&str>,
    viewer: Option<Viewer>,
) -> LinkResult<Opened> {
    let link = live(&mut *conn, found.id, true).await?;
    let record = async |conn: &mut PgConnection, outcome: &str| -> LinkResult<()> {
        sqlx::query(
            "INSERT INTO secret_link_views (id, link_id, org_id, outcome, ip, user_agent, portal_account_id) \
             VALUES ($1, $2, $3, $4, $5::inet, $6, $7)",
        )
        .bind(huxley_core::new_id())
        .bind(found.id)
        .bind(link.org_id)
        .bind(outcome)
        .bind(ctx.ip.map(|ip| ip.to_string()))
        .bind(ctx.user_agent_truncated())
        .bind(viewer.map(|v| v.account_id))
        .execute(conn)
        .await?;
        Ok(())
    };
    if let Some(contact) = link.contact_id {
        match viewer {
            None => {
                record(&mut *conn, "sign_in_required").await?;
                return Ok(Opened::SignInRequired);
            }
            Some(v) if v.contact_id != contact => {
                record(&mut *conn, "wrong_contact").await?;
                return Ok(Opened::WrongContact);
            }
            Some(_) => {}
        }
    }
    if let Some(phc) = &link.passphrase_hash {
        let Some(given) = passphrase.filter(|p| !p.is_empty()) else {
            return Ok(Opened::PassphraseRequired);
        };
        if !passphrase_matches(given, phc) {
            record(&mut *conn, "wrong_passphrase").await?;
            let failed = link.failed_passphrases + 1;
            sqlx::query("UPDATE secret_links SET failed_passphrases = $2 WHERE id = $1")
                .bind(found.id)
                .bind(failed)
                .execute(&mut *conn)
                .await?;
            if failed >= MAX_FAILED_PASSPHRASES {
                burn(&mut *conn, ctx, found.id, link.org_id, "passphrase").await?;
            }
            return Ok(Opened::WrongPassphrase {
                tries_left: (MAX_FAILED_PASSPHRASES - failed).max(0),
            });
        }
    }
    let sealed = link.payload_sealed.ok_or(LinkError::NotFound)?;
    let inner = crypto
        .decrypt(binding(found.id), &sealed)
        .await
        .map_err(|e| LinkError::Crypto(e.to_string()))?;
    let views = link.views + 1;
    sqlx::query("UPDATE secret_links SET views = $2 WHERE id = $1")
        .bind(found.id)
        .bind(views)
        .execute(&mut *conn)
        .await?;
    record(&mut *conn, "opened").await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("secret_link.opened")
            .org(link.org_id)
            .target("secret_link", found.id)
            .details(json!({
                "view": views,
                "of": link.max_views,
                "portalAccountId": viewer.map(|v| v.account_id),
            })),
    )
    .await?;
    announce(
        &mut *conn,
        "secret_link.viewed",
        found.id,
        link.org_id,
        json!({
            "view": views,
            "of": link.max_views,
            "viewsLeft": (link.max_views - views).max(0),
            "portalAccountId": viewer.map(|v| v.account_id),
        }),
    )
    .await?;
    if views >= link.max_views {
        burn(&mut *conn, ctx, found.id, link.org_id, "views").await?;
    }
    Ok(Opened::Payload {
        payload: Zeroizing::new(STANDARD.encode(&*inner)),
        views_left: (link.max_views - views).max(0),
    })
}

/// The link for `token` at the portal address `base`, with the key in its
/// fragment.
#[must_use]
pub fn url(base: &str, token: &str, key: Option<&str>) -> String {
    let mut url = format!("{}/s/{token}", base.trim_end_matches('/'));
    if let Some(key) = key {
        url.push('#');
        url.push_str(key);
    }
    url
}

/// The portal's address for links at `org_id`: its portal domain (there
/// or above), else `fallback` (`http.portal_public_url`).
pub async fn portal_base(
    conn: &mut PgConnection,
    org_id: Uuid,
    fallback: Option<&str>,
) -> Option<String> {
    huxley_notify::announcements::portal_base(conn, org_id, fallback).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_round_trip_and_need_the_key() {
        let plain = Plain {
            text: Some("hunter2 🔑".into()),
            file: Some(PlainFile {
                name: "key.pem".into(),
                content_type: "application/x-pem-file".into(),
                data: vec![0, 1, 2, 255],
            }),
        };
        let (payload, key) = seal_payload(&plain).unwrap();
        assert_eq!(key.len(), 43);
        assert_eq!(open_payload(&payload, &key).unwrap(), plain);
        let (_, other) = seal_payload(&plain).unwrap();
        assert!(open_payload(&payload, &other).is_err());
        assert!(open_payload("bm9wZQ", &key).is_err());
    }

    #[test]
    fn payloads_the_browser_made_open() {
        // Made with Web Crypto as packages/ui/src/secret-links.ts does.
        let payload = "W7ZHBXlxmOY4UOrSGx9FRYo/Y61BFAB12kB0oxwAn0fYG3pWBmcXo6+rU1do26BfX1kBwI0Jit4Fc4oLsEko8TeV8WNtkSs8m2yzhxbqfjKQiC3L8Ce6OLbhayyXH8VUJLUrzezdEjBttNJPqD21jEGRYD8KU6w=";
        let key = "WlCGxuJskhxXTYDeDIaAwlQmRuYYWHI5qXv0XdzLkNQ";
        let plain = open_payload(payload, key).unwrap();
        assert_eq!(plain.text.as_deref(), Some("from the browser"));
        let file = plain.file.unwrap();
        assert_eq!(
            (file.name.as_str(), file.data.as_slice()),
            ("a.txt", &b"hi"[..])
        );
    }

    #[test]
    fn tokens_are_long_and_shape_checked() {
        let token = new_token().unwrap();
        assert!(looks_valid(&token), "{token}");
        assert!(!looks_valid("hxl_short"));
        assert!(!looks_valid(&format!("hxd_{}", "a".repeat(43))));
        assert!(!looks_valid(&format!("hxl_{}", "a/".repeat(21) + "a")));
    }

    #[test]
    fn passphrases_are_hashed() {
        let phc = hash_passphrase("correct horse");
        assert!(phc.starts_with("$argon2id$"));
        assert!(passphrase_matches("correct horse", &phc));
        assert!(!passphrase_matches("Correct horse", &phc));
    }

    #[test]
    fn settings_are_checked() {
        let good = Settings {
            default_views: 1,
            max_views: 10,
            default_hours: 24,
            max_days: 30,
            allow_files: true,
            max_file_kb: 1024,
            retrieval_step: true,
            keep_received_days: 30,
        };
        assert!(good.validate().is_ok());
        // An answer is kept 1 to 90 days (sc-344).
        for days in [0, 91] {
            assert!(
                Settings {
                    keep_received_days: days,
                    ..good.clone()
                }
                .validate()
                .is_err(),
                "{days}"
            );
        }
        assert!(
            Settings {
                default_views: 11,
                ..good.clone()
            }
            .validate()
            .is_err()
        );
        assert!(
            Settings {
                default_hours: 24 * 31,
                ..good.clone()
            }
            .validate()
            .is_err()
        );
        assert!(good.max_payload_bytes() > 1024 * 1024 * 4 / 3);
        assert_eq!(
            Settings {
                allow_files: false,
                ..good
            }
            .max_payload_bytes(),
            PAYLOAD_OVERHEAD
        );
    }
}
