//! Negotiate and NTLM for the configured proxy (sc-288): the platform's
//! side of [`huxley_agent_proto::proxy_auth`].
//!
//! - **Windows:** SSPI, as the network service (`NT SERVICE\HuxleyAgentNet`,
//!   which authenticates as the computer account on a domain-joined
//!   machine), or as `proxy_username`/`proxy_password` when the config has
//!   them. Negotiate tries Kerberos, then NTLM.
//! - **Linux and macOS:** GSSAPI, when a library is installed, with its
//!   default credentials: a client keytab (`KRB5_CLIENT_KTNAME`) or a
//!   credential cache (`KRB5CCNAME`). NTLM only through a GSSAPI NTLM
//!   mechanism (gss-ntlmssp); `proxy_username` is used for Basic only.
//!
//! Only the proxy named in agent.toml gets these, never one found in the
//! environment or the OS settings: an NTLM exchange with a WPAD-supplied
//! proxy could be relayed to another server as this machine.

use huxley_agent_proto::proxy_auth::{AuthExchange, ProxyAuth, Scheme};

use crate::config::ProxyCredentials;

/// The platform's proxy authentication.
#[derive(Debug, Default)]
pub struct SystemAuth {
    /// Windows: an account to use instead of the service's own.
    #[cfg_attr(not(windows), allow(dead_code))]
    credentials: Option<ProxyCredentials>,
}

impl SystemAuth {
    pub fn new(credentials: Option<ProxyCredentials>) -> Self {
        Self { credentials }
    }
}

#[cfg(windows)]
struct Sspi(huxley_agent_tpm_win::sspi::Context);

#[cfg(windows)]
impl AuthExchange for Sspi {
    fn step(&mut self, challenge: Option<&[u8]>) -> Result<Vec<u8>, String> {
        self.0.step(challenge).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
impl ProxyAuth for SystemAuth {
    fn schemes(&self) -> Vec<Scheme> {
        vec![Scheme::Negotiate, Scheme::Ntlm]
    }

    fn start(&self, scheme: Scheme, proxy_host: &str) -> Result<Box<dyn AuthExchange>, String> {
        use huxley_agent_tpm_win::sspi::{Context, Identity};
        let identity = self.credentials.as_ref().map(|c| Identity {
            username: &c.username,
            password: &c.password,
        });
        Context::new(scheme.name(), proxy_host, identity.as_ref())
            .map(|c| Box::new(Sspi(c)) as Box<dyn AuthExchange>)
            .map_err(|e| e.to_string())
    }
}

#[cfg(not(windows))]
struct Gss(huxley_agent_gss::Context);

#[cfg(not(windows))]
impl AuthExchange for Gss {
    fn step(&mut self, challenge: Option<&[u8]>) -> Result<Vec<u8>, String> {
        self.0.step(challenge).map_err(|e| e.to_string())
    }
}

#[cfg(not(windows))]
impl ProxyAuth for SystemAuth {
    fn schemes(&self) -> Vec<Scheme> {
        if huxley_agent_gss::available() {
            vec![Scheme::Negotiate, Scheme::Ntlm]
        } else {
            Vec::new()
        }
    }

    fn start(&self, scheme: Scheme, proxy_host: &str) -> Result<Box<dyn AuthExchange>, String> {
        let mech = match scheme {
            Scheme::Negotiate => huxley_agent_gss::Mech::Spnego,
            Scheme::Ntlm => huxley_agent_gss::Mech::Ntlm,
        };
        huxley_agent_gss::Context::new(mech, proxy_host)
            .map(|c| Box::new(Gss(c)) as Box<dyn AuthExchange>)
            .map_err(|e| e.to_string())
    }
}
