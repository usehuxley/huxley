//! Negotiate and NTLM for the configured proxy (sc-288): the platform's
//! side of [`huxley_agent_proto::proxy_auth`].
//!
//! - **Windows:** SSPI, as the network service (`NT SERVICE\HuxleyAgentNet`,
//!   which authenticates as the computer account on a domain-joined
//!   machine), or as `proxy_username`/`proxy_password` when the config has
//!   them. Negotiate tries Kerberos, then NTLM.
//! - **Linux and macOS:** NTLM as `proxy_username`/`proxy_password` when
//!   the config has them, with the agent's own `NTLMv2` ([`crate::ntlm`],
//!   sc-300). Negotiate through GSSAPI, when a library is installed: as
//!   that account too, with a Kerberos ticket the agent gets from its
//!   password (sc-320), when the library can (MIT Kerberos; the ticket
//!   stays in the process, in a private in-memory cache); otherwise with
//!   GSSAPI's default credentials, a client keytab (`KRB5_CLIENT_KTNAME`)
//!   or a credential cache (`KRB5CCNAME`). With a username, Kerberos is
//!   tried first, and NTLM when no ticket can be got (sc-335). Without a
//!   username, NTLM through a GSSAPI NTLM mechanism (gss-ntlmssp) too.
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

/// Negotiate as the configured account (sc-320): its Kerberos credentials
/// are got on the first leg, which runs off the runtime (it may ask the
/// KDC).
#[cfg(not(windows))]
struct GssWithPassword {
    account: ProxyCredentials,
    proxy_host: String,
    context: Option<huxley_agent_gss::Context>,
}

#[cfg(not(windows))]
impl AuthExchange for GssWithPassword {
    fn step(&mut self, challenge: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let mut context = if let Some(c) = self.context.take() {
            c
        } else {
            huxley_agent_gss::Context::with_credentials(
                huxley_agent_gss::Mech::Spnego,
                &self.proxy_host,
                Some(kerberos::credentials(&self.account)?),
            )
            .map_err(|e| e.to_string())?
        };
        let token = context.step(challenge).map_err(|e| e.to_string());
        self.context = Some(context);
        token
    }
}

/// Kerberos credentials from the configured password (sc-320), shared by
/// the process's connections: one ticket-granting ticket, got again a few
/// minutes before it expires. A failure (a wrong password, no KDC) is kept
/// for a minute, so a reconnecting agent can't lock the account out.
#[cfg(not(windows))]
mod kerberos {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use huxley_agent_gss::Credentials;

    use crate::config::ProxyCredentials;

    /// How long credentials are kept when GSSAPI doesn't say.
    const DEFAULT_LIFE: Duration = Duration::from_hours(1);
    /// How long before they expire they're got again.
    const MARGIN: Duration = Duration::from_mins(5);
    /// How long a failure is kept.
    const RETRY: Duration = Duration::from_secs(60);

    struct Cached {
        account: ProxyCredentials,
        got: Result<Arc<Credentials>, String>,
        until: Instant,
    }

    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

    /// The credentials for `account`, from the cache or the KDC. Blocks;
    /// concurrent callers wait for one request to the KDC.
    pub(super) fn credentials(account: &ProxyCredentials) -> Result<Arc<Credentials>, String> {
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = cache.as_ref()
            && c.account == *account
            && Instant::now() < c.until
        {
            return c.got.clone();
        }
        let principal = principal(&account.username);
        let (got, until) = match Credentials::with_password(&principal, account.password.as_bytes())
        {
            Ok((credentials, lasts)) => {
                let keep = lasts.map_or(DEFAULT_LIFE, |d| d.saturating_sub(MARGIN));
                (Ok(Arc::new(credentials)), Instant::now() + keep.max(RETRY))
            }
            Err(e) => (
                Err(format!("Kerberos as {principal}: {e}")),
                Instant::now() + RETRY,
            ),
        };
        *cache = Some(Cached {
            account: account.clone(),
            got: got.clone(),
            until,
        });
        got
    }

    /// The Kerberos principal for a configured username: `user@domain`
    /// with the realm in capitals (as Active Directory's is), or, for
    /// `DOMAIN\user` (a `NetBIOS` name, not a realm), `user` in the default
    /// realm from krb5.conf.
    pub(super) fn principal(username: &str) -> String {
        if let Some((_, user)) = username.split_once('\\') {
            return user.to_owned();
        }
        match username.rsplit_once('@') {
            Some((user, realm)) => format!("{user}@{}", realm.to_ascii_uppercase()),
            None => username.to_owned(),
        }
    }
}

/// The schemes to try, best first. With a username, Kerberos as that
/// account comes first where GSSAPI can take a password (sc-335): it's the
/// stronger protocol, and many domains are turning NTLM off. When its
/// ticket can't be got (no krb5.conf, no KDC, a wrong password), the
/// proxy gets NTLM instead (`huxley_agent_proto::proxy_auth::open` moves
/// on to the next scheme), and the failure is kept for a minute
/// ([`kerberos`]), so the fallback doesn't ask the KDC on every connection.
/// Where GSSAPI can't take a password, NTLM as that account comes first:
/// Negotiate there would use the device's default credentials, not the
/// configured account.
#[cfg(not(windows))]
fn order(username: bool, gss: bool, password: bool) -> Vec<Scheme> {
    match (username, gss) {
        (true, true) if password => vec![Scheme::Negotiate, Scheme::Ntlm],
        (true, true) => vec![Scheme::Ntlm, Scheme::Negotiate],
        (true, false) => vec![Scheme::Ntlm],
        (false, true) => vec![Scheme::Negotiate, Scheme::Ntlm],
        (false, false) => Vec::new(),
    }
}

#[cfg(not(windows))]
impl ProxyAuth for SystemAuth {
    fn schemes(&self) -> Vec<Scheme> {
        order(
            self.credentials.is_some(),
            huxley_agent_gss::available(),
            huxley_agent_gss::password_supported(),
        )
    }

    fn start(&self, scheme: Scheme, proxy_host: &str) -> Result<Box<dyn AuthExchange>, String> {
        match (scheme, &self.credentials) {
            (Scheme::Ntlm, Some(c)) => {
                return Ok(Box::new(crate::ntlm::Ntlm::new(&c.username, &c.password)));
            }
            (Scheme::Negotiate, Some(c)) if huxley_agent_gss::password_supported() => {
                return Ok(Box::new(GssWithPassword {
                    account: c.clone(),
                    proxy_host: proxy_host.to_owned(),
                    context: None,
                }));
            }
            _ => {}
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
    fn a_username_puts_kerberos_first_where_gssapi_takes_a_password() {
        use super::order;
        use Scheme::{Negotiate, Ntlm};
        // A username, and GSSAPI that can get a ticket from a password.
        assert_eq!(order(true, true, true), [Negotiate, Ntlm]);
        // GSSAPI that can't: Negotiate would be the device's own identity.
        assert_eq!(order(true, true, false), [Ntlm, Negotiate]);
        assert_eq!(order(true, false, false), [Ntlm]);
        // No username: the device's own identity.
        assert_eq!(order(false, true, true), [Negotiate, Ntlm]);
        assert_eq!(order(false, false, false), Vec::<Scheme>::new());
        // And this device's actual choice.
        let first = alice().schemes().first().copied();
        if huxley_agent_gss::password_supported() {
            assert_eq!(first, Some(Negotiate));
        } else {
            assert_eq!(first, Some(Ntlm));
        }
    }

    /// With no Kerberos set up for the account (no realm here), the first
    /// leg of Negotiate fails and NTLM goes next (sc-335). Needs GSSAPI
    /// that can take a password; skipped otherwise.
    #[test]
    fn no_ticket_fails_the_first_negotiate_leg_and_is_kept() {
        if !huxley_agent_gss::password_supported() {
            eprintln!("GSSAPI can't take a password here: skipped");
            return;
        }
        let account = ProxyCredentials {
            username: "nobody@NO-SUCH-REALM.HUXLEY.INVALID".into(),
            password: "pw".into(),
        };
        let first = super::kerberos::credentials(&account).unwrap_err();
        assert!(
            first.contains("Kerberos as nobody@NO-SUCH-REALM.HUXLEY.INVALID"),
            "{first}"
        );
        // The same error, from the cache: no second KDC lookup.
        let started = std::time::Instant::now();
        assert_eq!(super::kerberos::credentials(&account).unwrap_err(), first);
        assert!(started.elapsed() < std::time::Duration::from_millis(50));
    }

    #[test]
    fn usernames_map_to_kerberos_principals() {
        use super::kerberos::principal;
        assert_eq!(
            principal("alice@corp.example.com"),
            "alice@CORP.EXAMPLE.COM"
        );
        assert_eq!(principal("CORP\\alice"), "alice");
        assert_eq!(principal("alice"), "alice");
        assert_eq!(principal("a@b@corp.test"), "a@b@CORP.TEST");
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
