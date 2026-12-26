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
//! They talk over a local channel only they can open ([`transport`],
//! [`ipc`]): a Unix socket with peer credentials checked, or a Windows
//! named pipe restricted to SYSTEM and the network service's SID.
//! This slice (A1) enrols, checks in and renews; nothing runs code.

pub mod audit;
pub mod config;
pub mod core;
pub mod exec;
pub mod facts;
pub mod identity;
pub mod inventory;
pub mod ipc;
pub mod net;
pub mod ntlm;
#[cfg(any(target_os = "macos", all(test, unix)))]
pub mod pac;
pub mod proxy;
pub mod proxy_auth;
pub mod relay;
pub mod sandbox;
pub mod signer;
pub mod state;
pub mod tpm;
pub mod transport;
pub mod tunnels;
pub mod update;
#[cfg(windows)]
pub mod winsvc;
