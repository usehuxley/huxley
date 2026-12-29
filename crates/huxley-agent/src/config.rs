//! `agent.toml` (design §6.10.7): written by the MSP's deployment channel,
//! readable by local admins, writable only by root. Huxley can't change it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the agent may do on this device (§6.10.3.6). Set at install; only a
/// local administrator (or a root-signed policy, later) can raise it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ceiling {
    /// Inventory and health only: no code execution of any kind.
    Inventory,
    Scripts,
    ScriptsAdhoc,
}

impl Ceiling {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inventory => "inventory",
            Self::Scripts => "scripts",
            Self::ScriptsAdhoc => "scripts+adhoc",
        }
    }

    /// Anything unknown or missing means `inventory` (decided 2026-12-02):
    /// a typo must never raise the ceiling.
    pub fn parse_or_inventory(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("scripts") => Self::Scripts,
            Some("scripts+adhoc") => Self::ScriptsAdhoc,
            _ => Self::Inventory,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    gateway: String,
    server_name: String,
    #[serde(default)]
    enrollment_token: Option<String>,
    #[serde(default)]
    root_key: Option<String>,
    #[serde(default)]
    ceiling: Option<String>,
    ca_pem: String,
    #[serde(default)]
    state_dir: Option<PathBuf>,
    #[serde(default)]
    socket: Option<PathBuf>,
    #[serde(default)]
    exec_socket: Option<PathBuf>,
    #[serde(default)]
    update_root: Option<PathBuf>,
    #[serde(default)]
    net_uid: Option<u32>,
    #[serde(default)]
    net_user: Option<String>,
    #[serde(default)]
    relays: Vec<String>,
    #[serde(default)]
    pushed_relays: Option<bool>,
    #[serde(default)]
    proxy: Option<String>,
    #[serde(default)]
    proxy_username: Option<String>,
    #[serde(default)]
    proxy_password: Option<String>,
    #[serde(default)]
    proxy_negotiate: Option<bool>,
    #[serde(default)]
    system_proxy: Option<bool>,
    #[serde(default)]
    proxy_pac: Option<String>,
    #[serde(default)]
    proxy_auto_detect: Option<bool>,
    #[serde(default)]
    direct: Option<bool>,
    #[serde(default)]
    relay: Option<RelaySettings>,
    #[serde(default)]
    relay_socket: Option<PathBuf>,
    #[serde(default)]
    relay_user: Option<String>,
    #[serde(default)]
    tunnels: Option<TunnelSettings>,
    #[serde(default)]
    discovery: Option<DiscoverySettings>,
    #[serde(default)]
    scan_socket: Option<PathBuf>,
    #[serde(default)]
    scan_results_socket: Option<PathBuf>,
    #[serde(default)]
    scan_user: Option<String>,
}

/// `discovery.toml` beside `agent.toml`: where installers put `[discovery]`
/// (`huxley-agent setup --discovery-allow`), so it can be set before the
/// MSP's config arrives. `agent.toml`'s own `[discovery]` wins.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscoveryFile {
    discovery: DiscoverySettings,
}

/// The file installers write `[discovery]` to, beside `config`.
pub fn discovery_file(config: &Path) -> PathBuf {
    config.with_file_name("discovery.toml")
}

/// Writes `discovery.toml` beside `config` with `settings`, checked first;
/// `None` removes it (discovery off, unless `agent.toml` has its own).
///
/// # Errors
/// Settings that don't pass [`DiscoverySettings::check`], or the file
/// can't be written.
pub fn write_discovery_file(
    config: &Path,
    settings: Option<DiscoverySettings>,
) -> Result<PathBuf, ConfigError> {
    let path = discovery_file(config);
    let Some(settings) = settings else {
        match std::fs::remove_file(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(ConfigError::Read(path, e)),
        }
    };
    settings.check()?;
    let text = toml::to_string(&DiscoveryFile {
        discovery: settings,
    })
    .map_err(|e| ConfigError::Invalid(e.to_string()))?;
    let text = format!(
        "# Written by `huxley-agent setup` (ADR-158): the networks Huxley may ask\n# this device to scan. agent.toml's own [discovery] section wins over it.\n{text}"
    );
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| ConfigError::Read(dir.to_owned(), e))?;
    }
    std::fs::write(&path, text).map_err(|e| ConfigError::Read(path.clone(), e))?;
    Ok(path)
}

/// `[tunnels]`: Huxley may open TCP tunnels through this device to targets
/// on its network, for database steps (ADR-151). Only the local config can
/// switch it on; Huxley can only switch it off, or narrow what's allowed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TunnelSettings {
    /// Targets: `name:port`, `ip:port` or `cidr:port` (IPv6 in brackets).
    #[serde(default)]
    pub allow: Vec<String>,
    /// Whether to take the allowlist Huxley pushes for this device's
    /// client, signed by the org root (default on). With a local `allow`
    /// too, a target must be in both; without one, the pushed list alone
    /// decides.
    #[serde(default = "TunnelSettings::default_accept_pushed")]
    pub accept_pushed: bool,
    /// Tunnels open at once.
    #[serde(default = "TunnelSettings::default_max_tunnels")]
    pub max_tunnels: u32,
    /// A tunnel with no bytes either way for this long is closed. Longer
    /// than the engine keeps an idle pooled connection (60 seconds).
    #[serde(default = "TunnelSettings::default_idle_timeout")]
    pub idle_timeout_secs: u32,
    /// The longest a tunnel lives.
    #[serde(default = "TunnelSettings::default_max_lifetime")]
    pub max_lifetime_secs: u32,
    /// Organizations below this device's whose steps may use its tunnels
    /// too (by default only the device's own organization's may). Huxley's
    /// signed allowlist can add more; Huxley checks its own sharing too.
    #[serde(default)]
    pub shared_with: Vec<uuid::Uuid>,
}

impl TunnelSettings {
    const fn default_accept_pushed() -> bool {
        true
    }
    const fn default_max_tunnels() -> u32 {
        // A MongoDB replica set alone holds two monitoring connections per
        // member besides its pool.
        32
    }
    const fn default_idle_timeout() -> u32 {
        120
    }
    const fn default_max_lifetime() -> u32 {
        900
    }

    /// Whether the settings make sense.
    pub fn check(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Invalid(format!("tunnels: {m}")));
        if let Err(e) = huxley_agent_proto::tunnels::Allowlist::parse(&self.allow) {
            return bad(&format!("allow: {e}"));
        }
        if self.shared_with.len() > huxley_agent_proto::tunnels::MAX_SHARES {
            return bad("shared_with has too many organizations");
        }
        if !(1..=256).contains(&self.max_tunnels) {
            return bad("max_tunnels must be between 1 and 256");
        }
        if !(70..=3600).contains(&self.idle_timeout_secs) {
            return bad("idle_timeout_secs must be between 70 and 3600");
        }
        if !(60..=86_400).contains(&self.max_lifetime_secs) {
            return bad("max_lifetime_secs must be between 60 and 86400");
        }
        Ok(())
    }

    /// The local allowlist (checked when the config was read).
    pub fn local(&self) -> huxley_agent_proto::tunnels::Allowlist {
        huxley_agent_proto::tunnels::Allowlist::parse(&self.allow).unwrap_or_default()
    }

    /// Whether any target could ever be allowed: a local list, or the
    /// pushed one taken.
    pub fn may_open(&self) -> bool {
        !self.allow.is_empty() || self.accept_pushed
    }
}

/// `[relay]`: this device also forwards other agents' connections to the
/// gateway (ADR-138). Only the local config can switch it on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelaySettings {
    /// Where to listen, e.g. `0.0.0.0:8445`.
    pub listen: String,
    /// Tunnels open at once.
    #[serde(default = "RelaySettings::default_max_connections")]
    pub max_connections: u32,
    /// Tunnels open at once from one source address.
    #[serde(default = "RelaySettings::default_max_per_source")]
    pub max_per_source: u32,
    /// A tunnel with no traffic either way for this long is closed.
    #[serde(default = "RelaySettings::default_idle_timeout")]
    pub idle_timeout_secs: u32,
    /// Source networks (CIDR, e.g. `10.0.0.0/8`) allowed to connect. Empty:
    /// any.
    #[serde(default)]
    pub allow: Vec<String>,
}

impl RelaySettings {
    const fn default_max_connections() -> u32 {
        512
    }
    const fn default_max_per_source() -> u32 {
        16
    }
    const fn default_idle_timeout() -> u32 {
        300
    }

    /// Whether the settings make sense (also checked by the relay process,
    /// which gets them from the network process).
    pub fn check(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Invalid(format!("relay: {m}")));
        if self.listen.parse::<std::net::SocketAddr>().is_err() {
            return bad("listen must be an IP address and port, e.g. 0.0.0.0:8445");
        }
        if self.max_connections == 0 || self.max_per_source == 0 {
            return bad("max_connections and max_per_source must be at least 1");
        }
        if self.idle_timeout_secs < 10 {
            return bad("idle_timeout_secs must be at least 10");
        }
        if let Some(c) = self
            .allow
            .iter()
            .find(|c| crate::relay::Cidr::parse(c).is_none())
        {
            return bad(&format!("{c:?} in allow isn't a network like 10.0.0.0/8"));
        }
        Ok(())
    }
}

/// `[discovery]`: Huxley may ask this device to scan its network for
/// devices that can't run the agent (ADR-158). Only the local config can
/// switch it on, and only for the networks in `allow`; Huxley can never
/// widen them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoverySettings {
    /// Networks it may probe (CIDR, /16 or narrower; IPv6 /112 or
    /// narrower). Required: nothing is allowed by default.
    pub allow: Vec<String>,
    /// Networks never probed.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Addresses in one job, after `allow` and `exclude`.
    #[serde(default = "DiscoverySettings::default_max_hosts")]
    pub max_hosts: u32,
    /// Probes a second, every method together.
    #[serde(default = "DiscoverySettings::default_max_rate")]
    pub max_rate_pps: u32,
    /// Probes in flight at once.
    #[serde(default = "DiscoverySettings::default_max_concurrency")]
    pub max_concurrency: u32,
    /// A job running longer than this stops and reports what it has.
    #[serde(default = "DiscoverySettings::default_max_duration")]
    pub max_duration_secs: u32,
    /// `false`: never send SNMP, even with a job's credentials (the core
    /// leaves SNMP out of the job, and the heartbeat doesn't offer it).
    #[serde(default = "DiscoverySettings::default_snmp")]
    pub snmp: bool,
    /// Public addresses may be probed too, when an `allow` entry names
    /// them (default: private, CGNAT, ULA and link-local only).
    #[serde(default)]
    pub allow_public: bool,
}

impl DiscoverySettings {
    const fn default_max_hosts() -> u32 {
        4096
    }
    const fn default_max_rate() -> u32 {
        50
    }
    const fn default_max_concurrency() -> u32 {
        64
    }
    const fn default_max_duration() -> u32 {
        1800
    }
    const fn default_snmp() -> bool {
        true
    }

    /// The settings for `allow` and `exclude`, with the defaults.
    pub fn new(allow: Vec<String>, exclude: Vec<String>) -> Self {
        Self {
            allow,
            exclude,
            max_hosts: Self::default_max_hosts(),
            max_rate_pps: Self::default_max_rate(),
            max_concurrency: Self::default_max_concurrency(),
            max_duration_secs: Self::default_max_duration(),
            snmp: Self::default_snmp(),
            allow_public: false,
        }
    }

    /// Whether the settings make sense.
    pub fn check(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Invalid(format!("discovery: {m}")));
        if self.allow.is_empty() {
            return bad("allow must list the networks this device may scan");
        }
        if self.allow.len() > 256 || self.exclude.len() > 256 {
            return bad("allow and exclude take at most 256 networks each");
        }
        if let Err(e) = self.rules() {
            return bad(&e);
        }
        let max_addresses = huxley_agent_proto::scan::MAX_ADDRESSES;
        if !(1..=max_addresses).contains(&self.max_hosts) {
            return bad(&format!("max_hosts must be between 1 and {max_addresses}"));
        }
        if !(1..=huxley_agent_proto::scan::MAX_RATE_PPS).contains(&self.max_rate_pps) {
            return bad(&format!(
                "max_rate_pps must be between 1 and {}",
                huxley_agent_proto::scan::MAX_RATE_PPS
            ));
        }
        if !(1..=1024).contains(&self.max_concurrency) {
            return bad("max_concurrency must be between 1 and 1024");
        }
        if !(10..=huxley_agent_proto::scan::MAX_DURATION_SECS).contains(&self.max_duration_secs) {
            return bad(&format!(
                "max_duration_secs must be between 10 and {}",
                huxley_agent_proto::scan::MAX_DURATION_SECS
            ));
        }
        Ok(())
    }

    /// The range rules jobs are cut down with.
    ///
    /// # Errors
    /// An entry that isn't allowed (see [`huxley_agent_proto::scan::LocalRules::parse`]).
    pub fn rules(&self) -> Result<huxley_agent_proto::scan::LocalRules, String> {
        huxley_agent_proto::scan::LocalRules::parse(
            &self.allow,
            &self.exclude,
            self.allow_public,
            self.max_hosts,
        )
    }
}

/// Whether `value` is a `host:port` (a relay or proxy address).
pub fn host_port(value: &str) -> bool {
    value
        .rsplit_once(':')
        .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok())
}

/// The network process's user by default (`_huxleyagent` on macOS, as
/// system accounts are named there).
const DEFAULT_NET_USER: &str = if cfg!(target_os = "macos") {
    "_huxleyagent"
} else {
    "huxley-agent"
};

/// The relay process's user by default (sc-251): its own account, not the
/// network process's, so it can't reach the core.
const DEFAULT_RELAY_USER: &str = if cfg!(target_os = "macos") {
    "_huxleyagentrelay"
} else {
    "huxley-agent-relay"
};

/// Where the network process listens for the relay process: a directory
/// the relay's account can reach but that isn't the core's.
#[cfg(target_os = "macos")]
pub const DEFAULT_RELAY_SOCKET: &str = "/var/run/huxley-agent-relay/relay.sock";
#[cfg(windows)]
pub const DEFAULT_RELAY_SOCKET: &str = r"\\.\pipe\huxley-agent-relay";
#[cfg(not(any(target_os = "macos", windows)))]
pub const DEFAULT_RELAY_SOCKET: &str = "/run/huxley-agent-relay/relay.sock";

/// The scan process's user by default (ADR-158): its own account, apart
/// from the network and relay processes'.
pub const DEFAULT_SCAN_USER: &str = if cfg!(target_os = "macos") {
    "_huxleyagentscan"
} else {
    "huxley-agent-scan"
};

/// Where the core hands the scan process its verified jobs: beside the
/// core's own socket, owned by the scan process's user and 0600.
#[cfg(target_os = "macos")]
pub const DEFAULT_SCAN_SOCKET: &str = "/var/run/huxley-agent/scan.sock";
#[cfg(windows)]
pub const DEFAULT_SCAN_SOCKET: &str = r"\\.\pipe\huxley-agent-scan";
#[cfg(not(any(target_os = "macos", windows)))]
pub const DEFAULT_SCAN_SOCKET: &str = "/run/huxley-agent/scan.sock";

/// Where the network process takes the scan process's results: a directory
/// of the network process's that the scan process can reach.
#[cfg(target_os = "macos")]
pub const DEFAULT_SCAN_RESULTS_SOCKET: &str = "/var/run/huxley-agent-scan/results.sock";
#[cfg(windows)]
pub const DEFAULT_SCAN_RESULTS_SOCKET: &str = r"\\.\pipe\huxley-agent-scan-results";
#[cfg(not(any(target_os = "macos", windows)))]
pub const DEFAULT_SCAN_RESULTS_SOCKET: &str = "/run/huxley-agent-scan/results.sock";

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // independent switches in agent.toml
pub struct AgentConfig {
    /// `host:port` of the agent gateway.
    pub gateway: String,
    /// The name the gateway's certificate must carry.
    pub server_name: String,
    /// Needed only until the device has enrolled.
    pub enrollment_token: Option<String>,
    /// The org root's public key (`<suite>:<base64url>`), pinned at install
    /// (§6.10.7.2): the only key that can sign this device's policy. Without
    /// it the agent accepts no policy, so it can run no scripts.
    pub root_key: Option<huxley_agent_crypto::PublicKey>,
    pub ceiling: Ceiling,
    /// Whether `ceiling` was missing or unrecognised (so `inventory` was used).
    pub ceiling_defaulted: bool,
    /// The agent CAs pinned at install, for the gateway.
    pub ca_pem: String,
    /// Keys, state and the local audit log. Root only.
    pub state_dir: PathBuf,
    /// The core's socket, which the network process connects to.
    pub socket: PathBuf,
    /// The core's root-only socket (SYSTEM-only pipe on Windows), which the
    /// exec process connects to for verified runs. Never the network
    /// process's.
    pub exec_socket: PathBuf,
    /// The update repository's root (signed TUF root JSON), pinned at
    /// install: without it the agent never updates itself.
    pub update_root: PathBuf,
    /// The uid the network process runs as; the core accepts only it (and
    /// its own uid). Unset: looked up from `net_user`.
    pub net_uid: Option<u32>,
    /// The user the network process runs as (default `huxley-agent`), used
    /// when `net_uid` isn't set and the user exists.
    pub net_user: String,
    /// Relays to reach the gateway through (`host:port`), tried in order
    /// (ADR-138).
    pub relays: Vec<String>,
    /// Whether to also try the relays Huxley pushes for this device's
    /// client, after `relays` (sc-249; default on).
    pub pushed_relays: bool,
    /// An HTTP proxy that accepts `CONNECT`, tried after the relays.
    pub proxy: Option<String>,
    /// HTTP Basic credentials for `proxy` (sc-248), sent only to it.
    pub proxy_credentials: Option<ProxyCredentials>,
    /// Whether to answer `proxy`'s Negotiate (Kerberos) and NTLM
    /// challenges with this machine's credentials, or on Windows with
    /// `proxy_credentials` (sc-288; default on).
    pub proxy_negotiate: bool,
    /// Whether to look for a proxy in the environment (`HTTPS_PROXY`) and
    /// the OS settings, tried after `proxy` (default on).
    pub system_proxy: bool,
    /// A proxy auto-config (PAC) file's URL, evaluated by WinHTTP on
    /// Windows and CFNetwork on macOS (sc-288); not on Linux.
    pub proxy_pac: Option<String>,
    /// Ask WPAD for a PAC file (Windows only; default off).
    pub proxy_auto_detect: bool,
    /// Whether to try the gateway directly after the relays and proxy.
    pub direct: bool,
    /// Set when this device is a relay for others.
    pub relay: Option<RelaySettings>,
    /// Where the network process listens for the relay process (sc-251).
    pub relay_socket: PathBuf,
    /// The user the relay process runs as (default `huxley-agent-relay`):
    /// the only one, besides the network process's own, that may connect.
    pub relay_user: String,
    /// Set when Huxley may open tunnels through this device (ADR-151).
    pub tunnels: Option<TunnelSettings>,
    /// Set when Huxley may ask this device to scan its network (ADR-158).
    pub discovery: Option<DiscoverySettings>,
    /// The core's socket for the scan process (its user only).
    pub scan_socket: PathBuf,
    /// Where the network process listens for the scan process's results.
    pub scan_results_socket: PathBuf,
    /// The user the scan process runs as (default `huxley-agent-scan`).
    pub scan_user: String,
}

/// A username and password for the configured proxy. Debug never shows
/// the password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyCredentials {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for ProxyCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyCredentials")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl Drop for ProxyCredentials {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.password.zeroize();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("can't read {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("{0} isn't valid: {1}")]
    Parse(PathBuf, String),
    #[error("{0}")]
    Invalid(String),
}

#[cfg(target_os = "windows")]
const DEFAULT_STATE: &str = r"C:\ProgramData\Huxley\Agent";
#[cfg(target_os = "macos")]
const DEFAULT_STATE: &str = "/Library/Application Support/Huxley Agent";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const DEFAULT_STATE: &str = "/var/lib/huxley-agent";

#[cfg(target_os = "macos")]
const DEFAULT_SOCKET: &str = "/var/run/huxley-agent/core.sock";
#[cfg(windows)]
const DEFAULT_SOCKET: &str = r"\\.\pipe\huxley-agent-core";
#[cfg(not(any(target_os = "macos", windows)))]
const DEFAULT_SOCKET: &str = "/run/huxley-agent/core.sock";

#[cfg(target_os = "windows")]
const DEFAULT_UPDATE_ROOT: &str = r"C:\ProgramData\Huxley\Agent\update-root.json";
#[cfg(target_os = "macos")]
const DEFAULT_UPDATE_ROOT: &str = "/Library/Application Support/Huxley Agent/update-root.json";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const DEFAULT_UPDATE_ROOT: &str = "/etc/huxley-agent/update-root.json";

/// The exec socket beside the core's (a pipe of its own on Windows).
pub fn default_exec_socket(socket: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"\\.\pipe\huxley-agent-exec")
    } else {
        socket.with_file_name("exec.sock")
    }
}

impl AgentConfig {
    /// Reads `path`, and `[discovery]` from `discovery.toml` beside it
    /// when `path` has none (see [`discovery_file`]).
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text =
            std::fs::read_to_string(path).map_err(|e| ConfigError::Read(path.to_owned(), e))?;
        let mut config = Self::parse(&text).map_err(|e| match e {
            ConfigError::Parse(_, m) => ConfigError::Parse(path.to_owned(), m),
            other => other,
        })?;
        let extra = discovery_file(path);
        if config.discovery.is_none() && extra.exists() {
            let text =
                std::fs::read_to_string(&extra).map_err(|e| ConfigError::Read(extra.clone(), e))?;
            let file: DiscoveryFile = toml::from_str(&text)
                .map_err(|e| ConfigError::Parse(extra.clone(), e.to_string()))?;
            file.discovery.check()?;
            config.discovery = Some(file.discovery);
        }
        Ok(config)
    }

    /// Settings this config has that do nothing here, as warnings for the
    /// core's log and `huxley-agent status`, so they aren't silently
    /// ignored.
    pub fn ignored_settings(&self) -> Vec<&'static str> {
        let mut ignored = Vec::new();
        if self.proxy_pac.is_some() {
            if cfg!(not(any(windows, target_os = "macos"))) {
                ignored.push(
                    "proxy_pac is ignored: the agent doesn't evaluate PAC files on Linux. Set proxy to the proxy the PAC file names for the gateway",
                );
            } else if !self.system_proxy {
                ignored.push("proxy_pac is ignored with system_proxy = false");
            }
        }
        if self.proxy_auto_detect {
            if cfg!(not(windows)) {
                ignored.push(
                    "proxy_auto_detect is ignored: WPAD is looked for only on Windows. Set proxy_pac (macOS) or proxy",
                );
            } else if !self.system_proxy {
                ignored.push("proxy_auto_detect is ignored with system_proxy = false");
            }
        }
        ignored
    }

    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let raw: Raw =
            toml::from_str(text).map_err(|e| ConfigError::Parse(PathBuf::new(), e.to_string()))?;
        if !host_port(&raw.gateway) {
            return Err(ConfigError::Invalid("gateway must be host:port".into()));
        }
        if let Some(r) = raw.relays.iter().find(|r| !host_port(r)) {
            return Err(ConfigError::Invalid(format!(
                "relays: {r:?} must be host:port"
            )));
        }
        if raw.proxy.as_deref().is_some_and(|p| !host_port(p)) {
            return Err(ConfigError::Invalid("proxy must be host:port".into()));
        }
        let proxy_credentials = proxy_credentials(&raw)?;
        if raw
            .proxy_pac
            .as_deref()
            .is_some_and(|u| !(u.starts_with("http://") || u.starts_with("https://")))
        {
            return Err(ConfigError::Invalid(
                "proxy_pac must be an http:// or https:// URL".into(),
            ));
        }
        let direct = raw.direct.unwrap_or(true);
        if !direct && raw.relays.is_empty() && raw.proxy.is_none() {
            return Err(ConfigError::Invalid(
                "direct = false needs relays or a proxy to reach the gateway".into(),
            ));
        }
        if let Some(relay) = &raw.relay {
            relay.check()?;
        }
        if let Some(tunnels) = &raw.tunnels {
            tunnels.check()?;
        }
        if let Some(discovery) = &raw.discovery {
            discovery.check()?;
        }
        if huxley_agent_proto::tls::certs(&raw.ca_pem).map_or(true, |c| c.is_empty()) {
            return Err(ConfigError::Invalid(
                "ca_pem must hold the agent CA certificate(s)".into(),
            ));
        }
        let root_key = raw
            .root_key
            .as_deref()
            .map(huxley_agent_crypto::PublicKey::from_text)
            .transpose()
            .map_err(|e| ConfigError::Invalid(format!("root_key: {e}")))?;
        let ceiling = Ceiling::parse_or_inventory(raw.ceiling.as_deref());
        let ceiling_defaulted = raw.ceiling.as_deref().map(str::trim) != Some(ceiling.as_str());
        Ok(Self {
            gateway: raw.gateway,
            server_name: raw.server_name,
            enrollment_token: raw.enrollment_token.filter(|t| !t.trim().is_empty()),
            root_key,
            ceiling,
            ceiling_defaulted,
            ca_pem: raw.ca_pem,
            state_dir: raw
                .state_dir
                .unwrap_or_else(|| PathBuf::from(DEFAULT_STATE)),
            exec_socket: raw.exec_socket.unwrap_or_else(|| {
                default_exec_socket(raw.socket.as_deref().unwrap_or(Path::new(DEFAULT_SOCKET)))
            }),
            update_root: raw
                .update_root
                .unwrap_or_else(|| PathBuf::from(DEFAULT_UPDATE_ROOT)),
            socket: raw.socket.unwrap_or_else(|| PathBuf::from(DEFAULT_SOCKET)),
            net_uid: raw.net_uid,
            net_user: raw.net_user.unwrap_or_else(|| DEFAULT_NET_USER.into()),
            relays: raw.relays,
            pushed_relays: raw.pushed_relays.unwrap_or(true),
            proxy: raw.proxy,
            proxy_credentials,
            proxy_negotiate: raw.proxy_negotiate.unwrap_or(true),
            system_proxy: raw.system_proxy.unwrap_or(true),
            proxy_pac: raw.proxy_pac.filter(|u| !u.trim().is_empty()),
            proxy_auto_detect: raw.proxy_auto_detect.unwrap_or(false),
            direct,
            relay: raw.relay,
            relay_socket: raw
                .relay_socket
                .unwrap_or_else(|| PathBuf::from(DEFAULT_RELAY_SOCKET)),
            relay_user: raw.relay_user.unwrap_or_else(|| DEFAULT_RELAY_USER.into()),
            tunnels: raw.tunnels,
            discovery: raw.discovery,
            scan_socket: raw
                .scan_socket
                .unwrap_or_else(|| PathBuf::from(DEFAULT_SCAN_SOCKET)),
            scan_results_socket: raw
                .scan_results_socket
                .unwrap_or_else(|| PathBuf::from(DEFAULT_SCAN_RESULTS_SOCKET)),
            scan_user: raw.scan_user.unwrap_or_else(|| DEFAULT_SCAN_USER.into()),
        })
    }
}

/// The proxy's credentials from agent.toml, checked.
fn proxy_credentials(raw: &Raw) -> Result<Option<ProxyCredentials>, ConfigError> {
    match (raw.proxy_username.clone(), raw.proxy_password.clone()) {
        (None, None) => Ok(None),
        (Some(username), password) => {
            if raw.proxy.is_none() {
                return Err(ConfigError::Invalid(
                    "proxy_username needs a proxy: credentials go only to it".into(),
                ));
            }
            if username.is_empty() || username.contains(':') {
                return Err(ConfigError::Invalid(
                    "proxy_username can't be empty or contain ':'".into(),
                ));
            }
            let password = password.unwrap_or_default();
            if username
                .chars()
                .chain(password.chars())
                .any(char::is_control)
            {
                return Err(ConfigError::Invalid(
                    "proxy_username and proxy_password can't contain control characters".into(),
                ));
            }
            Ok(Some(ProxyCredentials { username, password }))
        }
        (None, Some(_)) => Err(ConfigError::Invalid(
            "proxy_password needs a proxy_username".into(),
        )),
    }
}

/// A user's uid and primary gid from `/etc/passwd` text.
pub fn ids_in_passwd(user: &str, passwd: &str) -> Option<(u32, u32)> {
    passwd.lines().find_map(|line| {
        let f: Vec<&str> = line.split(':').collect();
        (f.len() >= 4 && f[0] == user).then_some(())?;
        Some((f[2].parse().ok()?, f[3].parse().ok()?))
    })
}

/// A local user's uid and primary gid: `/etc/passwd` first, then
/// `/usr/bin/id` (macOS keeps accounts in Directory Services, not there).
pub fn ids_of(user: &str) -> Option<(u32, u32)> {
    if let Some(ids) = std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|p| ids_in_passwd(user, &p))
    {
        return Some(ids);
    }
    let id = |flag: &str| {
        std::process::Command::new("/usr/bin/id")
            .args([flag, user])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .parse::<u32>()
                    .ok()
            })
    };
    Some((id("-u")?, id("-g")?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn ca_pem() -> String {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::default();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.self_signed(&key).unwrap().pem()
    }

    fn config(ceiling: &str) -> String {
        format!(
            "gateway = \"agents.example.com:8444\"\nserver_name = \"agents.example.com\"\n{ceiling}\nca_pem = \"\"\"\n{}\"\"\"\n",
            ca_pem()
        )
    }

    /// `[discovery]` (ADR-158): off without it, its checks at load, and
    /// the installers' `discovery.toml` beside agent.toml when agent.toml
    /// has none.
    #[test]
    fn discovery_needs_the_local_config() {
        let base = config("");
        assert!(AgentConfig::parse(&base).unwrap().discovery.is_none());
        let with = |section: &str| AgentConfig::parse(&format!("{base}\n[discovery]\n{section}"));
        let d = with("allow = [\"192.168.10.0/24\"]")
            .unwrap()
            .discovery
            .unwrap();
        assert_eq!(
            (d.max_hosts, d.max_rate_pps, d.max_concurrency),
            (4096, 50, 64)
        );
        assert_eq!(
            (d.max_duration_secs, d.snmp, d.allow_public),
            (1800, true, false)
        );
        for bad in [
            "allow = []",
            "allow = [\"10.0.0.0/8\"]",
            "allow = [\"8.8.8.0/24\"]",
            "allow = [\"192.168.10.1\"]",
            "allow = [\"192.168.10.0/24\"]\nmax_rate_pps = 0",
            "allow = [\"192.168.10.0/24\"]\nmax_rate_pps = 100000",
            "allow = [\"192.168.10.0/24\"]\nmax_duration_secs = 1",
            "allow = [\"192.168.10.0/24\"]\nmax_hosts = 1000000",
            "allow = [\"192.168.10.0/24\"]\nmax_concurrency = 0",
            "allow = [\"192.168.10.0/24\"]\nexclude = [\"nonsense\"]",
            "allow = [\"192.168.10.0/24\"]\nturbo = true",
        ] {
            assert!(with(bad).is_err(), "{bad}");
        }
        assert!(
            with("allow = [\"8.8.8.0/24\"]\nallow_public = true").is_ok(),
            "public only when the config says so"
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.toml");
        std::fs::write(&path, &base).unwrap();
        assert!(AgentConfig::load(&path).unwrap().discovery.is_none());
        assert!(
            write_discovery_file(
                &path,
                Some(DiscoverySettings::new(vec!["10.0.0.0/8".into()], vec![]))
            )
            .is_err(),
            "checked before it's written"
        );
        assert!(!discovery_file(&path).exists());
        write_discovery_file(
            &path,
            Some(DiscoverySettings::new(
                vec!["192.168.10.0/24".into()],
                vec!["192.168.10.128/25".into()],
            )),
        )
        .unwrap();
        let d = AgentConfig::load(&path).unwrap().discovery.unwrap();
        assert_eq!(d.allow, ["192.168.10.0/24"]);
        assert_eq!(d.exclude, ["192.168.10.128/25"]);
        // agent.toml's own section wins.
        std::fs::write(
            &path,
            format!("{base}\n[discovery]\nallow = [\"10.1.0.0/24\"]\n"),
        )
        .unwrap();
        assert_eq!(
            AgentConfig::load(&path).unwrap().discovery.unwrap().allow,
            ["10.1.0.0/24"]
        );
        std::fs::write(&path, &base).unwrap();
        write_discovery_file(&path, None).unwrap();
        assert!(AgentConfig::load(&path).unwrap().discovery.is_none());
        write_discovery_file(&path, None).unwrap();
    }

    #[test]
    fn a_missing_or_mistyped_ceiling_means_inventory() {
        for (line, expected, defaulted) in [
            ("", Ceiling::Inventory, true),
            ("ceiling = \"inventory\"", Ceiling::Inventory, false),
            ("ceiling = \"scripts\"", Ceiling::Scripts, false),
            ("ceiling = \"scripts+adhoc\"", Ceiling::ScriptsAdhoc, false),
            ("ceiling = \"script\"", Ceiling::Inventory, true),
            ("ceiling = \"SCRIPTS\"", Ceiling::Inventory, true),
        ] {
            let c = AgentConfig::parse(&config(line)).unwrap();
            assert_eq!(c.ceiling, expected, "{line}");
            assert_eq!(c.ceiling_defaulted, defaulted, "{line}");
        }
    }

    #[test]
    fn users_are_found_in_passwd() {
        let passwd =
            "root:x:0:0:root:/root:/bin/sh\nhuxley-agent:x:987:987::/var/empty:/usr/sbin/nologin\n";
        assert_eq!(ids_in_passwd("huxley-agent", passwd), Some((987, 987)));
        assert_eq!(ids_in_passwd("root", passwd), Some((0, 0)));
        assert_eq!(ids_in_passwd("huxley", passwd), None);
        #[cfg(unix)]
        assert_eq!(ids_of("root"), Some((0, 0)));
    }

    #[test]
    fn settings_that_do_nothing_here_are_named() {
        let good = config("");
        assert_eq!(
            AgentConfig::parse(&good).unwrap().ignored_settings(),
            Vec::<&str>::new()
        );
        let pac = |extra: &str| {
            AgentConfig::parse(&format!("{good}\n{extra}\n"))
                .unwrap()
                .ignored_settings()
        };
        let linux = cfg!(not(any(windows, target_os = "macos")));
        assert_eq!(
            pac("proxy_pac = \"http://wpad/wpad.dat\"").len(),
            usize::from(linux),
            "a PAC file says so where it does nothing"
        );
        assert_eq!(
            pac("proxy_pac = \"http://wpad/wpad.dat\"\nsystem_proxy = false").len(),
            1
        );
        assert_eq!(
            pac("proxy_auto_detect = true").len(),
            usize::from(cfg!(not(windows)))
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one line per bad config
    fn bad_configs_are_refused() {
        assert!(AgentConfig::parse("gateway = \"x\"").is_err());
        let good = config("");
        assert!(AgentConfig::parse(&good.replace("agents.example.com:8444", "nohost")).is_err());
        assert!(AgentConfig::parse(&format!("{good}\nsurprise = 1\n")).is_err());
        for (extra, ok) in [
            ("relays = [\"10.0.0.5:8445\"]", true),
            ("relays = [\"10.0.0.5\"]", false),
            ("proxy = \"proxy:3128\"", true),
            ("proxy = \"proxy\"", false),
            ("direct = false", false),
            (
                "proxy = \"p:1\"\nproxy_username = \"u\"\nproxy_password = \"p\"",
                true,
            ),
            ("proxy = \"p:1\"\nproxy_username = \"u\"", true),
            ("proxy_username = \"u\"\nproxy_password = \"p\"", false),
            ("proxy = \"p:1\"\nproxy_password = \"p\"", false),
            ("proxy = \"p:1\"\nproxy_username = \"a:b\"", false),
            (
                "proxy = \"p:1\"\nproxy_username = \"u\"\nproxy_password = \"a\\nb\"",
                false,
            ),
            ("system_proxy = false", true),
            ("proxy = \"p:1\"\nproxy_negotiate = false", true),
            ("proxy_negotiate = \"no\"", false),
            ("proxy_pac = \"http://wpad.corp/wpad.dat\"", true),
            ("proxy_pac = \"wpad.dat\"", false),
            ("proxy_auto_detect = true", true),
            ("direct = false\nrelays = [\"r:1\"]", true),
            ("[relay]\nlisten = \"0.0.0.0:8445\"", true),
            ("[relay]\nlisten = \"relay.lan:8445\"", false),
            (
                "[relay]\nlisten = \"0.0.0.0:8445\"\nmax_connections = 0",
                false,
            ),
            (
                "[relay]\nlisten = \"0.0.0.0:8445\"\nidle_timeout_secs = 1",
                false,
            ),
            (
                "[relay]\nlisten = \"0.0.0.0:8445\"\nallow = [\"10.0.0.0/8\", \"fd00::/8\"]",
                true,
            ),
            (
                "[relay]\nlisten = \"0.0.0.0:8445\"\nallow = [\"10.0.0.0/33\"]",
                false,
            ),
            ("[relay]\nlisten = \"0.0.0.0:8445\"\nsurprise = 1", false),
            ("[tunnels]", true),
            (
                "[tunnels]\nallow = [\"sql.acme.local:1433\", \"10.1.2.0/24:6379\", \"[fd00::5]:5432\"]",
                true,
            ),
            ("[tunnels]\nallow = [\"sql.acme.local\"]", false),
            ("[tunnels]\nallow = [\"0.0.0.0:5432\"]", false),
            ("[tunnels]\nmax_tunnels = 0", false),
            ("[tunnels]\nidle_timeout_secs = 30", false),
            ("[tunnels]\nmax_lifetime_secs = 10", false),
            ("[tunnels]\nsurprise = 1", false),
        ] {
            assert_eq!(
                AgentConfig::parse(&format!("{good}\n{extra}\n")).is_ok(),
                ok,
                "{extra}"
            );
        }
        let defaults = AgentConfig::parse(&good).unwrap();
        assert!(defaults.system_proxy && !defaults.proxy_auto_detect);
        assert!(defaults.proxy_negotiate, "Negotiate is on by default");
        assert!(defaults.proxy_credentials.is_none() && defaults.proxy_pac.is_none());
        let with = AgentConfig::parse(&format!(
            "{good}\nproxy = \"p:1\"\nproxy_username = \"u\"\nproxy_password = \"secret\"\n"
        ))
        .unwrap();
        let creds = with.proxy_credentials.clone().unwrap();
        assert_eq!(
            (creds.username.as_str(), creds.password.as_str()),
            ("u", "secret")
        );
        assert!(
            !format!("{with:?}").contains("secret"),
            "Debug hides the password"
        );
        let relayed =
            AgentConfig::parse(&format!("{good}\nrelays = [\"a:1\", \"b:2\"]\n")).unwrap();
        assert_eq!(relayed.relays, ["a:1", "b:2"]);
        assert!(relayed.pushed_relays, "pushed relays are on by default");
        assert!(
            !AgentConfig::parse(&format!("{good}\npushed_relays = false\n"))
                .unwrap()
                .pushed_relays
        );
        assert!(relayed.direct);
        assert!(relayed.relay.is_none());
        let relay = AgentConfig::parse(&format!("{good}\n[relay]\nlisten = \"0.0.0.0:8445\"\n"))
            .unwrap()
            .relay
            .unwrap();
        assert_eq!(
            (
                relay.max_connections,
                relay.max_per_source,
                relay.idle_timeout_secs
            ),
            (512, 16, 300)
        );
        let tunnels = AgentConfig::parse(&format!("{good}\n[tunnels]\nallow = [\"a.lan:1\"]\n"))
            .unwrap()
            .tunnels
            .unwrap();
        assert_eq!(
            (
                tunnels.max_tunnels,
                tunnels.idle_timeout_secs,
                tunnels.max_lifetime_secs,
                tunnels.accept_pushed
            ),
            (32, 120, 900, true)
        );
        assert!(defaults.tunnels.is_none(), "no [tunnels]: no tunnels");
        let no_ca = "gateway = \"a:1\"\nserver_name = \"a\"\nca_pem = \"nope\"\n";
        assert!(AgentConfig::parse(no_ca).is_err());
    }
}
