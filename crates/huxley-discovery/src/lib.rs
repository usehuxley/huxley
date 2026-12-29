//! Network discovery on the server (ADR-158): what collectors (agents with
//! `[discovery]` in their local config) and imports find on clients'
//! networks, turned into discovered devices and, after review, assets.
//!
//! - [`oui`]: MAC vendors from the IEEE registry.
//! - [`observe`]: one scan's host records merged into devices.
//! - [`classify`]: what kind of device each one is, with the evidence.
//! - [`reconcile`]: matching them to devices found before and to assets,
//!   in one transaction per scan.
//! - [`devices`]: reading what was found.
//! - [`decide`]: the review queue's approve, merge and ignore.
//! - [`profiles`]: what to scan at a site, and with which collectors.
//! - [`topology`]: how devices connect, mirrored into the CMDB.
//!
//! Discovery is part of the `cmdb` module: its steps and pages need
//! Assets and CMDB on.

pub mod classify;
pub mod decide;
pub mod devices;
pub mod observe;
pub mod oui;
pub mod profiles;
pub mod reconcile;
pub mod topology;

/// Where discovered devices' ids and field sources are kept on assets.
pub const SOURCE: &str = "huxley_discovery";

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
    #[error("it was changed by someone else; reload and try again")]
    VersionConflict,
    #[error(transparent)]
    Cmdb(#[from] huxley_cmdb::CmdbError),
    #[error(transparent)]
    Db(#[from] huxley_db::DbError),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

pub type DiscoveryResult<T> = Result<T, DiscoveryError>;
