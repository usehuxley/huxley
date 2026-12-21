//! The `contracts` module (design doc §8.7): the **product catalog**
//! (products and services an MSP sells, and bundles of them), and
//! **agreements** (what a client has agreed to, what it covers, rates and
//! recurring lines), against which time is evaluated (ADR-039).
//!
//! Records are organization-scoped (RLS); the API checks `catalog:*`
//! permissions and that the module is on. Money is `numeric(18,4)` with an
//! explicit currency, as decimal strings in JSON.

pub mod agreements;
pub mod catalog;
pub mod coverage;
pub mod renewals;

/// Dates as `YYYY-MM-DD` in JSON.
pub(crate) mod date {
    time::serde::format_description!(ymd, Date, "[year]-[month]-[day]");
    pub(crate) use ymd::{deserialize, option, serialize};
}

/// The module's key in the registry.
pub const MODULE: &str = "contracts";

#[derive(Debug, thiserror::Error)]
pub enum ContractsError {
    #[error("not found")]
    NotFound,
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
    #[error("it was changed by someone else; reload and try again")]
    VersionConflict,
    #[error("{0}")]
    Conflict(String),
    #[error(transparent)]
    Db(#[from] huxley_db::DbError),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

impl ContractsError {
    pub(crate) fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.to_owned(),
            message: message.into(),
        }
    }
}

pub type ContractsResult<T> = Result<T, ContractsError>;

impl From<huxley_inventory::InventoryError> for ContractsError {
    fn from(e: huxley_inventory::InventoryError) -> Self {
        use huxley_inventory::InventoryError as E;
        match e {
            E::NotFound => Self::NotFound,
            E::Invalid { field, message } => Self::Invalid { field, message },
            E::Conflict(message) => Self::Conflict(message),
            E::Db(e) => Self::Db(e),
            E::Sqlx(e) => Self::Sqlx(e),
        }
    }
}
