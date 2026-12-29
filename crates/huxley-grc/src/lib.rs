//! The `grc` module (design doc §8.18, ADR-096): governance, risk and
//! compliance.
//!
//! - **Frameworks** are versioned catalogs of requirements (NIST CSF,
//!   SP 800-53, HIPAA…), imported from OSCAL, CSV or Huxley's own JSON
//!   format ([`format`]), or installed from the built-in set ([`builtin`]).
//!   A version, once imported, doesn't change; a new version sits beside
//!   it.
//! - **Controls** are what the MSP actually does (*MFA for all users*).
//!   The control set is instance-wide, and each control maps to
//!   requirements in any number of frameworks, so doing it once counts
//!   everywhere it maps.

pub mod access;
pub mod assessments;
pub mod audit_links;
pub mod builtin;
pub mod controls;
pub mod csv;
pub mod dashboard;
pub mod evidence;
pub mod format;
pub mod frameworks;
pub mod oscal;
pub mod policies;
pub mod programs;
pub mod questionnaires;
pub mod requests;
pub mod risks;
pub mod signoffs;
pub mod vendors;

/// The module's key in the registry.
pub const MODULE: &str = "grc";

#[derive(Debug, thiserror::Error)]
pub enum GrcError {
    #[error("not found")]
    NotFound,
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
    #[error("{0}")]
    Conflict(String),
    #[error("the file is larger than the {0} MB limit")]
    TooLarge(u64),
    /// The file isn't served: quarantined, or not scanned yet (ADR-094).
    #[error("the file is withheld by the malware scan ({})", .0.as_str())]
    Withheld(huxley_db::scans::Status),
    #[error(transparent)]
    Storage(#[from] huxley_storage::StorageError),
    #[error(transparent)]
    Db(#[from] huxley_db::DbError),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

impl GrcError {
    pub(crate) fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.to_owned(),
            message: message.into(),
        }
    }
}

pub type GrcResult<T> = Result<T, GrcError>;

/// Trims optional text; empty becomes `None`. Rejects text over `max`.
pub(crate) fn text(field: &str, value: Option<&str>, max: usize) -> GrcResult<Option<String>> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if v.chars().count() > max {
        return Err(GrcError::invalid(
            field,
            format!("at most {max} characters"),
        ));
    }
    Ok(Some(v.to_owned()))
}

/// Required text: trimmed, 1 to `max` characters.
pub(crate) fn required(field: &str, value: &str, max: usize) -> GrcResult<String> {
    text(field, Some(value), max)?.ok_or_else(|| GrcError::invalid(field, "required"))
}

/// A list search as an ILIKE pattern (`%q%`, its wildcards escaped), or
/// `None` when blank.
pub(crate) fn search_pattern(q: Option<&str>) -> Option<String> {
    let q = q.map(str::trim).filter(|q| !q.is_empty())?;
    Some(format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    ))
}

/// Whether a delete failed because something still refers to the row
/// (`ON DELETE RESTRICT` raises 23001, `NO ACTION` 23503).
pub(crate) fn in_use(e: &dyn sqlx::error::DatabaseError) -> bool {
    e.is_foreign_key_violation() || e.code().as_deref() == Some("23001")
}
