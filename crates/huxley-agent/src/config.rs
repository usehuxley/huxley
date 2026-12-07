//! `agent.toml` (design §6.10.7): written by the MSP's deployment channel,
//! readable by local admins, writable only by root. Huxley can't change it.

use std::path::{Path, PathBuf};

use serde::Deserialize;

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
}

/// The network process's user by default (`_huxleyagent` on macOS, as
/// system accounts are named there).
const DEFAULT_NET_USER: &str = if cfg!(target_os = "macos") {
    "_huxleyagent"
} else {
    "huxley-agent"
};

#[derive(Debug, Clone)]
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
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text =
            std::fs::read_to_string(path).map_err(|e| ConfigError::Read(path.to_owned(), e))?;
        Self::parse(&text).map_err(|e| match e {
            ConfigError::Parse(_, m) => ConfigError::Parse(path.to_owned(), m),
            other => other,
        })
    }

    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let raw: Raw =
            toml::from_str(text).map_err(|e| ConfigError::Parse(PathBuf::new(), e.to_string()))?;
        if raw
            .gateway
            .rsplit_once(':')
            .is_none_or(|(h, p)| h.is_empty() || p.parse::<u16>().is_err())
        {
            return Err(ConfigError::Invalid("gateway must be host:port".into()));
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
        })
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
    fn bad_configs_are_refused() {
        assert!(AgentConfig::parse("gateway = \"x\"").is_err());
        let good = config("");
        assert!(AgentConfig::parse(&good.replace("agents.example.com:8444", "nohost")).is_err());
        assert!(AgentConfig::parse(&format!("{good}\nsurprise = 1\n")).is_err());
        let no_ca = "gateway = \"a:1\"\nserver_name = \"a\"\nca_pem = \"nope\"\n";
        assert!(AgentConfig::parse(no_ca).is_err());
    }
}
