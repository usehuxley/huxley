//! Negotiate and NTLM for the configured proxy (sc-288): the platform's
//! side of [`huxley_agent_proto::proxy_auth`].
//!
//! - **Windows:** SSPI, as the network service (`NT SERVICE\HuxleyAgentNet`,
//!   which authenticates as the computer account on a domain-joined
//!   machine), or as `proxy_username`/`proxy_password` when the config has
//!   them. Negotiate tries Kerberos, then NTLM.
//! - **Linux and macOS:** NTLM as `proxy_username`/`proxy_password` when
//!   the config has them, with the agent's own `NTLMv2` ([`crate::ntlm`],
//!   sc-300). Negotiate through GSSAPI, when a library is installed, with
//!   its default credentials: a client keytab (`KRB5_CLIENT_KTNAME`) or a
//!   credential cache (`KRB5CCNAME`); without a username, NTLM through a
//!   GSSAPI NTLM mechanism (gss-ntlmssp) too.
//!
//! Only the proxy named in agent.toml gets these, never one found in the
//! environment or the OS settings: an NTLM exchange with a WPAD-supplied
//! proxy could be relayed to another server as this machine.

use huxley_agent_proto::proxy_auth::{AuthExchange, ProxyAuth, Scheme};

use crate::config::ProxyCredentials;

/// The platform's proxy authentication.
#[derive(Debug, Default)]
pub struct SystemAuth {
    /// Windows: an account to use instead of the service's own. Linux and
    /// macOS: the account for NTLM.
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
    /// With a username, NTLM as that account comes first: it's the one the
    /// config names, where Negotiate could only use GSSAPI's default
    /// credentials.
    fn schemes(&self) -> Vec<Scheme> {
        let gss = huxley_agent_gss::available();
        match (&self.credentials, gss) {
            (Some(_), true) => vec![Scheme::Ntlm, Scheme::Negotiate],
            (Some(_), false) => vec![Scheme::Ntlm],
            (None, true) => vec![Scheme::Negotiate, Scheme::Ntlm],
            (None, false) => Vec::new(),
        }
    }

    fn start(&self, scheme: Scheme, proxy_host: &str) -> Result<Box<dyn AuthExchange>, String> {
        if let (Scheme::Ntlm, Some(c)) = (scheme, &self.credentials) {
            return Ok(Box::new(crate::ntlm::Ntlm::new(&c.username, &c.password)));
        }
        let mech = match scheme {
            Scheme::Negotiate => huxley_agent_gss::Mech::Spnego,
            Scheme::Ntlm => huxley_agent_gss::Mech::Ntlm,
        };
        huxley_agent_gss::Context::new(mech, proxy_host)
            .map(|c| Box::new(Gss(c)) as Box<dyn AuthExchange>)
            .map_err(|e| e.to_string())
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use std::sync::Arc;

    use huxley_agent_proto::proxy_auth::{ProxyAuth, Scheme, open};

    use super::SystemAuth;
    use crate::config::ProxyCredentials;

    fn alice() -> SystemAuth {
        SystemAuth::new(Some(ProxyCredentials {
            username: "CORP\\alice".into(),
            password: "s3cret pw".into(),
        }))
    }

    #[test]
    fn a_username_puts_ntlm_first() {
        assert_eq!(alice().schemes().first(), Some(&Scheme::Ntlm));
    }

    /// The agent's `NTLMv2` against another implementation's acceptor
    /// (sc-300): pyspnego behind a `CONNECT` proxy, which
    /// `tests/proxies/ntlm_proxy.py` runs. Opt-in: set
    /// `HUXLEY_TEST_NTLM_PROXY` to its `host:port` (it knows
    /// `CORP\alice`, password `s3cret pw`).
    #[tokio::test]
    async fn ntlm_against_an_independent_acceptor() {
        let Ok(proxy) = std::env::var("HUXLEY_TEST_NTLM_PROXY") else {
            eprintln!("HUXLEY_TEST_NTLM_PROXY not set: skipped");
            return;
        };
        let auth: Arc<dyn ProxyAuth> = Arc::new(alice());
        let connect = || tokio::net::TcpStream::connect(proxy.clone());
        open(connect, "gateway.example:443", "proxy", None, Some(&auth))
            .await
            .expect("the acceptor took the NTLMv2 response");
        // And refuses a wrong password.
        let wrong: Arc<dyn ProxyAuth> = Arc::new(SystemAuth::new(Some(ProxyCredentials {
            username: "CORP\\alice".into(),
            password: "nope".into(),
        })));
        assert!(
            open(connect, "gateway.example:443", "proxy", None, Some(&wrong))
                .await
                .is_err()
        );
    }
}
