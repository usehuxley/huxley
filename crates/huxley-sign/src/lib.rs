//! Document signing (ADR-136): envelopes of a PDF sent to signers in
//! steps, with fields placed on its pages.
//!
//! - [`envelopes`]: drafts, recipients, fields, sending, voiding,
//!   reminders.
//! - [`signer`]: what a signer does through a link: view, consent, enter a
//!   code, sign or decline.
//! - [`trail`]: each envelope's hash-chained audit trail.
//! - [`finalize`]: the final PDF: fields stamped, the certificate of
//!   completion appended, sealed.
//! - [`pdf`], [`seal`], [`keys`], [`tsa`]: reading and writing PDFs,
//!   `PAdES`, sealing keys, RFC 3161.
//! - [`settings`]: the sealing certificate, timestamping and defaults.
//! - [`templates`]: reusable documents with roles and fields.
//! - [`sweep`]: reminders, expiry and sealing retries.

pub mod certificate;
pub mod envelopes;
pub mod finalize;
pub mod keys;
pub mod mail;
pub mod pdf;
pub mod seal;
pub mod settings;
pub mod signer;
pub mod sources;
pub mod sweep;
pub mod templates;
pub mod trail;
pub mod tsa;

/// The module's key in the registry.
pub const MODULE: &str = "signing";

/// Signing links' token prefix ("Huxley document").
pub const LINK_PREFIX: &str = "hxd_";

#[derive(Debug, thiserror::Error)]
pub enum SignError {
    #[error("not found")]
    NotFound,
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Pdf(#[from] pdf::PdfError),
    #[error("{0}")]
    Key(#[from] keys::KeyError),
    #[error("{0}")]
    Seal(#[from] seal::SealError),
    /// The document is held by the malware scan (ADR-094).
    #[error("the document is withheld by the malware scan ({})", .0.as_str())]
    Withheld(huxley_db::scans::Status),
    /// Too many codes or tries.
    #[error("{0}")]
    TooMany(String),
    #[error(transparent)]
    Db(#[from] huxley_db::DbError),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error(transparent)]
    Storage(#[from] huxley_storage::StorageError),
    #[error(transparent)]
    Crypto(#[from] huxley_crypto::CryptoError),
    #[error("{0}")]
    Internal(String),
}

pub type SignResult<T> = Result<T, SignError>;

pub(crate) fn invalid(field: &str, message: impl Into<String>) -> SignError {
    SignError::Invalid {
        field: field.to_owned(),
        message: message.into(),
    }
}

/// Lowercase hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    keys::hex(bytes)
}

/// SHA-256, hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&keys::Digest::Sha256.hash(&[bytes]))
}
