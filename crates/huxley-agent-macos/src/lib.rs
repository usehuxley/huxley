//! The Huxley agent's macOS system calls (sc-288).
//!
//! For now, one thing: evaluating a proxy auto-config (PAC) script with
//! CFNetwork, the same engine Safari and the system use, so the agent
//! needs no JavaScript engine of its own (the WinHTTP counterpart is in
//! `huxley-agent-tpm-win`). The caller fetches the script and runs this in
//! a short-lived child process with a deadline, since a script can loop
//! forever: see `huxley_agent::proxy`.
//!
//! Like `huxley-agent-tpm-win` and `huxley-agent-gss`, this crate holds
//! `unsafe` code: the few CoreFoundation and CFNetwork calls, each in its
//! own block with a SAFETY comment.

use std::fmt;

/// One entry of a PAC script's answer, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// `DIRECT`.
    Direct,
    /// `PROXY host:port`: an HTTP proxy. (CFNetwork doesn't take Chrome's
    /// and Firefox's `HTTPS host:port`.)
    Proxy(String),
    /// `SOCKS host:port`, which the agent doesn't speak.
    Socks(String),
}

/// A PAC script that couldn't be evaluated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

#[cfg(target_os = "macos")]
mod pac;
#[cfg(target_os = "macos")]
pub use pac::evaluate;

/// Without CFNetwork (not macOS): nothing is evaluated.
#[cfg(not(target_os = "macos"))]
pub fn evaluate(
    _script: &str,
    _url: &str,
    _timeout: std::time::Duration,
) -> Result<Vec<Entry>, Error> {
    Err(Error(
        "PAC files are evaluated only on macOS and Windows".into(),
    ))
}
