//! Marketing (ADR-146, sc-314): **campaigns** run by a provider
//! organization, their **members** (contacts) and responses, static and
//! dynamic **lists** of contacts, marketing **consent** with its history,
//! a global **suppression** list by address, and the instance-wide
//! **settings**.
//!
//! Campaigns and lists are organization-scoped (RLS) at the provider
//! running them, and reach the contacts of organizations at and below it.
//! The API checks `marketing:*` permissions and that the module is on.
//! Money is `numeric(18,4)` with an explicit currency, as decimal strings
//! in JSON.

pub mod bounces;
pub mod campaigns;
pub mod consent;
pub mod dns;
pub mod email;
pub mod forms;
pub mod lists;
pub mod members;
pub mod plus_check;
pub mod settings;

use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer};
use serde_json::Value as Json;

/// The module's key in the registry.
pub const MODULE: &str = "marketing";

/// How campaign numbers show: `CMP-42`.
pub const PREFIX: &str = "CMP";

#[derive(Debug, thiserror::Error)]
pub enum MarketingError {
    #[error("not found")]
    NotFound,
    /// What's wrong with the input: `(field, message)`.
    #[error("{0}: {1}")]
    Invalid(&'static str, String),
    #[error("it was changed by someone else; reload and try again")]
    VersionConflict,
    /// It can't be done now: why.
    #[error("{0}")]
    Conflict(String),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error(transparent)]
    Db(#[from] huxley_db::DbError),
}

pub type MarketingResult<T> = Result<T, MarketingError>;

pub(crate) fn invalid<T>(field: &'static str, message: impl Into<String>) -> MarketingResult<T> {
    Err(MarketingError::Invalid(field, message.into()))
}

/// Trims optional text; empty becomes `None`. Rejects text over `max`
/// characters.
pub(crate) fn text(
    field: &'static str,
    value: Option<&str>,
    max: usize,
) -> MarketingResult<Option<String>> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if v.chars().count() > max {
        return invalid(field, format!("at most {max} characters"));
    }
    Ok(Some(v.to_owned()))
}

/// Required text: trimmed, 1 to `max` characters.
pub(crate) fn required(field: &'static str, value: &str, max: usize) -> MarketingResult<String> {
    text(field, Some(value), max)?.ok_or_else(|| MarketingError::Invalid(field, "required".into()))
}

/// Out as a decimal string without trailing zeros (`"1149"`, `"22.5"`).
#[allow(clippy::trivially_copy_pass_by_ref)]
pub(crate) fn plain<S: serde::Serializer>(value: &Decimal, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&value.normalize().to_string())
}

/// Out as a decimal string without trailing zeros, or null.
#[allow(clippy::ref_option)]
pub(crate) fn plain_opt<S: serde::Serializer>(
    value: &Option<Decimal>,
    s: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(d) => s.serialize_str(&d.normalize().to_string()),
        None => s.serialize_none(),
    }
}

/// Money: a decimal string (`"12.50"`) or a JSON number; missing is zero.
pub(crate) fn money<'de, D: Deserializer<'de>>(d: D) -> Result<Decimal, D::Error> {
    use serde::de::Error;
    match Option::<Json>::deserialize(d)? {
        None | Some(Json::Null) => Ok(Decimal::ZERO),
        Some(Json::String(s)) if s.trim().is_empty() => Ok(Decimal::ZERO),
        Some(Json::String(s)) => Decimal::from_str(s.trim())
            .map_err(|_| D::Error::custom(format!("{s:?} isn't a number"))),
        Some(Json::Number(n)) => Decimal::from_str(&n.to_string())
            .map_err(|_| D::Error::custom(format!("{n} isn't a number we can keep"))),
        Some(other) => Err(D::Error::custom(format!("{other} isn't a number"))),
    }
}

/// A currency code: three capital letters.
pub(crate) fn currency(value: &str) -> MarketingResult<String> {
    let v = value.trim().to_ascii_uppercase();
    if v.len() == 3 && v.chars().all(|c| c.is_ascii_uppercase()) {
        Ok(v)
    } else {
        invalid("currency", "a three-letter code, e.g. USD")
    }
}

/// Dates as `YYYY-MM-DD` in JSON.
pub(crate) mod date {
    time::serde::format_description!(ymd, Date, "[year]-[month]-[day]");
    pub(crate) use ymd::option;
}

/// A lower-cased, trimmed address, if it looks like one.
pub fn normalize_email(email: &str) -> Option<String> {
    let e = email.trim().to_lowercase();
    let (local, domain) = e.split_once('@')?;
    (!local.is_empty()
        && domain.contains('.')
        && !e.contains(char::is_whitespace)
        && e.chars().count() <= 320)
        .then_some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_addresses() {
        assert_eq!(
            normalize_email(" Ada@Example.COM ").as_deref(),
            Some("ada@example.com")
        );
        assert_eq!(normalize_email("ada"), None);
        assert_eq!(normalize_email("ada@localhost"), None);
        assert_eq!(normalize_email("a da@example.com"), None);
    }

    #[test]
    fn currency_codes() {
        assert_eq!(currency(" usd ").unwrap(), "USD");
        assert!(currency("US").is_err());
    }
}
