//! The Huxley endpoint agent (design §6.10.4, ADR-117, ADR-123).
//!
//! Two processes from one binary:
//!
//! - **`huxley-agent core`** ([`core`]) runs as root or SYSTEM with no
//!   network ([`sandbox`]). It holds the identity and KEM keys, the state
//!   and the local audit log ([`audit`]), and checks everything it's given.
//! - **`huxley-agent net`** ([`net`]) runs unprivileged and is the only code
//!   on the network. Its TLS client key stays in the core ([`signer`]).
//!
//! They talk over a Unix socket with peer credentials checked ([`ipc`]).
//! This slice (A1) enrols, checks in and renews; nothing runs code.

pub mod audit;
pub mod config;
#[cfg(unix)]
pub mod core;
pub mod facts;
pub mod inventory;
#[cfg(unix)]
pub mod ipc;
#[cfg(unix)]
pub mod net;
pub mod sandbox;
#[cfg(unix)]
pub mod signer;
pub mod state;
