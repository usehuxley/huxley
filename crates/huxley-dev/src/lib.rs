//! Development (ADR-131, sc-114): stories, epics and iterations for
//! software teams, on a board of workflow states.
//!
//! States, labels and iterations are instance-wide: they organize the
//! development team. Epics and stories belong to an organization: the
//! provider's own for internal work, a client's for work done for them
//! (whose time can be billed).

pub mod collab;
pub mod config;
pub mod epics;
pub mod git;
pub mod stories;

use huxley_db::DbError;

/// The module's key.
pub const MODULE: &str = "development";

/// How story numbers show: `DEV-42`.
pub const PREFIX: &str = "DEV";

#[derive(Debug, thiserror::Error)]
pub enum DevError {
    #[error("not found")]
    NotFound,
    /// What's wrong with the input: `(field, message)`.
    #[error("{0}: {1}")]
    Invalid(&'static str, String),
    #[error("it changed meanwhile")]
    VersionConflict,
    /// Not yours to change: why.
    #[error("{0}")]
    Forbidden(String),
    /// It's in use and can't be deleted: why.
    #[error("{0}")]
    InUse(String),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error(transparent)]
    Db(#[from] DbError),
}

pub type DevResult<T> = Result<T, DevError>;

pub(crate) fn invalid<T>(field: &'static str, message: impl Into<String>) -> DevResult<T> {
    Err(DevError::Invalid(field, message.into()))
}

/// Trimmed, or `None` when blank.
pub(crate) fn text(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|v| !v.is_empty())
}

/// Checks a trimmed name's length.
pub(crate) fn name<'a>(field: &'static str, v: &'a str, max: usize) -> DevResult<&'a str> {
    let v = v.trim();
    if v.is_empty() || v.chars().count() > max {
        return invalid(field, format!("1 to {max} characters"));
    }
    Ok(v)
}

/// Dates as `YYYY-MM-DD`.
pub(crate) mod date {
    time::serde::format_description!(ymd, Date, "[year]-[month]-[day]");
    pub(crate) use ymd::option;

    pub(crate) mod required {
        pub(crate) use super::ymd::{deserialize, serialize};
    }
}
