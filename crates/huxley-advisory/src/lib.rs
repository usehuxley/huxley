//! The `advisory` module (design doc §8.17): the vCIO and vCISO side of
//! managed services.
//!
//! - **Tiers and profiles** ([`profiles`]): each client's service tier,
//!   goals, stakeholders and advisors (ADR-107).
//! - **Standards** ([`standards`]): the MSP's library of best practices,
//!   shipped as a pack and edited here (ADR-107).
//! - **Alignment** ([`alignment`]): each client against each standard,
//!   from reviews and automatic checks, scored per category (ADR-108).
//! - **Plans** ([`plans`]): recommendations, initiatives and the roadmap,
//!   decided by the client (ADR-109), and budgets ([`budget`], ADR-110).
//! - **Business reviews** ([`reviews`]): QBRs, EBRs and security reviews
//!   (ADR-111).

pub mod alignment;
pub mod budget;
pub mod dashboard;
pub mod plans;
pub mod profiles;
pub mod reviews;
pub mod standards;

/// The module's key in the registry.
pub const MODULE: &str = "advisory";

#[derive(Debug, thiserror::Error)]
pub enum AdvisoryError {
    #[error("not found")]
    NotFound,
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
    #[error("{0}")]
    Conflict(String),
    #[error(transparent)]
    Db(#[from] huxley_db::DbError),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

impl AdvisoryError {
    pub(crate) fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.to_owned(),
            message: message.into(),
        }
    }
}

pub type AdvisoryResult<T> = Result<T, AdvisoryError>;

/// Trims optional text; empty becomes `None`. Rejects text over `max`.
pub(crate) fn text(field: &str, value: Option<&str>, max: usize) -> AdvisoryResult<Option<String>> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if v.chars().count() > max {
        return Err(AdvisoryError::invalid(
            field,
            format!("at most {max} characters"),
        ));
    }
    Ok(Some(v.to_owned()))
}

/// Required text: trimmed, 1 to `max` characters.
pub(crate) fn required(field: &str, value: &str, max: usize) -> AdvisoryResult<String> {
    text(field, Some(value), max)?.ok_or_else(|| AdvisoryError::invalid(field, "required"))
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

/// Dates as `YYYY-MM-DD`.
pub(crate) mod date {
    time::serde::format_description!(ymd, Date, "[year]-[month]-[day]");
    pub(crate) use ymd::option;

    pub(crate) mod required {
        pub(crate) use super::ymd::{deserialize, serialize};
    }
}
