//! Negotiate proxy authentication on Linux and macOS (sc-288): the tokens
//! for a proxy's `Proxy-Authenticate: Negotiate` (SPNEGO, in practice
//! Kerberos) or `NTLM` challenges, from the system's GSSAPI library.
//!
//! The library is loaded at run time (`dlopen`), so the agent needs no
//! Kerberos packages to build or to start; without one, there's no Negotiate
//! and the proxy's other schemes are tried. Linux: MIT Kerberos
//! (`libgssapi_krb5.so.2`) or Heimdal (`libgssapi.so.3`). macOS: the GSS
//! framework. The credentials are GSSAPI's defaults: the credential cache
//! (`KRB5CCNAME`) or a client keytab (`KRB5_CLIENT_KTNAME`); or, where the
//! library has `gss_acquire_cred_with_password` (sc-320), a ticket got
//! with a username and password ([`Credentials`]). NTLM needs a GSSAPI
//! NTLM mechanism (`gss-ntlmssp` on Linux) with its own credentials.
//!
//! Like `huxley-agent-tpm-win`, this crate holds `unsafe` code: the few
//! GSSAPI calls, each in its own block with a SAFETY comment. Choosing when
//! to authenticate stays in `huxley-agent` and `huxley-agent-proto`.

use std::fmt;

/// A GSSAPI mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mech {
    /// SPNEGO, for `Negotiate` (Kerberos, or whatever both sides have).
    Spnego,
    /// Raw NTLMSSP, for `NTLM` (needs an NTLM mechanism, e.g. gss-ntlmssp).
    Ntlm,
}

/// A failed GSSAPI call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub doing: &'static str,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed: {}", self.doing, self.message)
    }
}

impl std::error::Error for Error {}

#[cfg(unix)]
mod gss;
#[cfg(unix)]
pub use gss::{Context, Credentials, available, password_supported};

/// Without GSSAPI (not Unix): no contexts.
#[cfg(not(unix))]
#[derive(Debug)]
pub struct Context(());

#[cfg(not(unix))]
fn unavailable() -> Error {
    Error {
        doing: "GSSAPI",
        message: "not available on this platform".into(),
    }
}

/// Without GSSAPI (not Unix): no credentials.
#[cfg(not(unix))]
#[derive(Debug)]
pub struct Credentials(());

#[cfg(not(unix))]
impl Credentials {
    pub fn with_password(
        _principal: &str,
        _password: &[u8],
    ) -> Result<(Self, Option<std::time::Duration>), Error> {
        Err(unavailable())
    }
}

#[cfg(not(unix))]
impl Context {
    pub fn new(_mech: Mech, _proxy_host: &str) -> Result<Self, Error> {
        Err(unavailable())
    }

    pub fn with_credentials(
        _mech: Mech,
        _proxy_host: &str,
        _credentials: Option<std::sync::Arc<Credentials>>,
    ) -> Result<Self, Error> {
        Err(unavailable())
    }

    pub fn step(&mut self, _input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        unreachable!("no context can be made")
    }
}

#[cfg(not(unix))]
pub fn available() -> bool {
    false
}

#[cfg(not(unix))]
pub fn password_supported() -> bool {
    false
}
