//! Configuration loading.
//!
//! Sources, lowest to highest precedence:
//! 1. Built-in defaults
//! 2. TOML file (`--config`, `HUXLEY_CONFIG`, or `./huxley.toml` if present)
//! 3. Environment variables: `HUXLEY_<SECTION>__<KEY>`, e.g. `HUXLEY_DATABASE__URL`
//! 4. File-backed environment variables: `HUXLEY_<SECTION>__<KEY>_FILE` holds a
//!    path whose contents become the value. This is how Docker and Kubernetes
//!    secrets are passed without putting them in the environment.
//!
//! Settings whose own names end in `_file` (see [`PATH_SETTINGS`]) are paths:
//! `HUXLEY_RUNNERS__CLIENT_CA_FILE` sets `runners.client_ca_file`, it doesn't
//! read `runners.client_ca` from a file.

use std::net::SocketAddr;
use std::path::Path;

use anyhow::{Context as _, anyhow};
use figment::Figment;
use figment::providers::{Env, Format as _, Serialized, Toml};
use huxley_api::ApiConfig;
use huxley_auth::AuthConfig;
use huxley_crypto::CryptoConfig;
use huxley_db::DatabaseConfig;
use huxley_engine::EngineConfig;
use huxley_storage::StorageConfig;
use huxley_telemetry::TelemetryConfig;
use serde::Deserialize;

const ENV_PREFIX: &str = "HUXLEY_";
const FILE_SUFFIX: &str = "_FILE";

/// Settings whose names end in `_file`, dotted and lowercase. Their
/// environment variables are plain values, not file indirection.
const PATH_SETTINGS: &[&str] = &[
    "runners.client_ca_file",
    "crypto.vault.ca_cert_file",
    "crypto.vault.kubernetes.jwt_file",
    "crypto.azure_key_vault.auth.federated_token_file",
];

/// The dotted setting an environment variable name (without the prefix) maps
/// to: `RUNNERS__CLIENT_CA_FILE` → `runners.client_ca_file`.
fn setting_path(key: &str) -> String {
    key.to_lowercase().replace("__", ".")
}

fn is_path_setting(key: &str) -> bool {
    PATH_SETTINGS.contains(&setting_path(key).as_str())
}

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub http: HttpConfig,
    /// Optional here so commands can report a clear error when it is missing.
    pub database: Option<DatabaseConfig>,
    #[serde(default)]
    pub telemetry: TelemetryConfig,
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub crypto: CryptoConfig,
    #[serde(default)]
    pub storage: StorageConfig,
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub runners: RunnersConfig,
    /// The Huxley Agent (design §6.10). Off by default.
    #[serde(default)]
    pub agents: AgentsConfig,
    /// Packs (ADR-028).
    #[serde(default)]
    pub packs: PacksConfig,
    /// Datasets (ADR-029).
    #[serde(default)]
    pub datasets: DatasetsConfig,
    /// Uploaded files: malware scanning (ADR-094).
    #[serde(default)]
    pub uploads: UploadsConfig,
    /// Checking for new releases (ADR-126). On by default.
    #[serde(default)]
    pub updates: huxley_updates::UpdatesConfig,
    /// Operator custom stylesheets for the web apps (docs/theming.md).
    #[serde(default)]
    pub ui: huxley_api::custom_css::UiConfig,
    /// Apply migrations at startup. Convenient for single-node installs; larger
    /// deployments run `huxley migrate` as a separate step before rollout.
    #[serde(default)]
    pub migrate_on_start: bool,
}

/// The Huxley Agent (design §6.10, ADR-117, ADR-123).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentsConfig {
    /// Turns the agent on: the server makes the agent CA, forwards gateway
    /// events to the audit log, and serves the agent API. Off by default.
    pub enabled: bool,
    pub gateway: AgentGatewayConfig,
}

/// `huxley agent-gateway`, a separate process and container.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AgentGatewayConfig {
    /// Where the gateway listens.
    pub bind: SocketAddr,
    /// Names (or IPs) agents use to reach the gateway: its certificate
    /// covers them.
    pub hosts: Vec<String>,
    /// A login that is a member of `huxley_agent_gateway` and nothing else
    /// (`huxley admin agent-gateway-login`). Supports `_FILE`. The gateway
    /// refuses to start with the server's own database login.
    pub database_url: Option<secrecy::SecretString>,
    /// Connections the gateway keeps to the database.
    pub max_connections: u32,
    /// Where agents connect, `host:port`, written into install configs.
    /// Default: the first of `hosts` and the port of `bind`.
    pub public_address: Option<String>,
    /// The agent release repository (TUF), kept in step with the releases;
    /// unset: no updates are served.
    pub updates_dir: Option<std::path::PathBuf>,
    /// Where the internal tunnel broker listens (ADR-151): the Huxley
    /// server opens database tunnels through agents here. Never expose it
    /// to agents or the internet. Unset: no tunnels.
    pub broker_bind: Option<SocketAddr>,
    /// The address the Huxley server dials this replica's broker at
    /// (`host:port`). Default: the first of `broker_hosts` and the port of
    /// `broker_bind`.
    pub broker_address: Option<String>,
    /// Names the broker's certificate covers (default `localhost`).
    pub broker_hosts: Vec<String>,
}

impl AgentGatewayConfig {
    /// `broker_address`, or the first broker host and the bind port.
    pub fn broker_address(&self) -> Option<String> {
        let bind = self.broker_bind?;
        Some(self.broker_address.clone().unwrap_or_else(|| {
            format!(
                "{}:{}",
                self.broker_hosts
                    .first()
                    .map_or("localhost", String::as_str),
                bind.port()
            )
        }))
    }

    /// `public_address`, or the first host and the bind port.
    pub fn address(&self) -> String {
        self.public_address.clone().unwrap_or_else(|| {
            format!(
                "{}:{}",
                self.hosts.first().map_or("localhost", String::as_str),
                self.bind.port()
            )
        })
    }

    /// The name agents check the gateway's certificate against.
    pub fn server_name(&self) -> String {
        let address = self.address();
        address
            .rsplit_once(':')
            .map_or(address.clone(), |(host, _)| host.to_owned())
    }
}

impl Default for AgentGatewayConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([0, 0, 0, 0], 8444)),
            hosts: vec!["localhost".into()],
            database_url: None,
            max_connections: 10,
            public_address: None,
            updates_dir: None,
            broker_bind: Some(SocketAddr::from(([127, 0, 0, 1], 8446))),
            broker_address: None,
            broker_hosts: vec!["localhost".into()],
        }
    }
}

/// Uploaded files (ADR-094).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UploadsConfig {
    /// Malware scanning: off, ClamAV or MetaDefender.
    pub scan: huxley_scan::ScanConfig,
}

/// Datasets (ADR-029).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DatasetsConfig {
    /// A connection URL for the SQL console: a login that is a member of
    /// `huxley_datasets_reader` and nothing else. Unset: no console.
    pub console_url: Option<secrecy::SecretString>,
}

/// Packs (ADR-028).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PacksConfig {
    /// Key fingerprints (`hxfp_…`) whose signed packs are shown as trusted.
    pub trusted_keys: Vec<String>,
    /// Pack registries to browse in Settings → Packs (ADR-093).
    pub registries: Vec<huxley_packs::registry::RegistryConfig>,
}

/// The runner gateway (ADR-025): where script runners connect with mTLS.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RunnersConfig {
    /// Where the API role serves the gateway; unset: no gateway.
    pub bind: Option<SocketAddr>,
    /// Names (or IPs) runners use to reach the gateway: its certificate
    /// covers them.
    pub hosts: Vec<String>,
    /// The gateway's address as runners see it, e.g.
    /// `https://runners.example.com:8443`, told to them at enrolment.
    pub public_url: Option<String>,
    /// A PEM bundle of your own CA(s): runners with certificates from it
    /// are accepted when registered by name.
    pub client_ca_file: Option<std::path::PathBuf>,
}

impl Default for RunnersConfig {
    fn default() -> Self {
        Self {
            bind: None,
            hosts: vec!["localhost".into()],
            public_url: None,
            client_ca_file: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct HttpConfig {
    pub bind: SocketAddr,
    /// Seconds to wait for in-flight requests and jobs on shutdown.
    pub shutdown_grace_secs: u64,
    /// Proxy trust, cookie security, and sign-in rate limits.
    #[serde(flatten)]
    pub api: ApiConfig,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([0, 0, 0, 0], 8080)),
            shutdown_grace_secs: 30,
            api: ApiConfig::default(),
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> anyhow::Result<Self> {
        Self::from_figment(&figment(path, std::env::vars())?)
    }

    fn from_figment(figment: &Figment) -> anyhow::Result<Self> {
        figment.extract().context("invalid configuration")
    }

    pub fn database(&self) -> anyhow::Result<&DatabaseConfig> {
        self.database.as_ref().ok_or_else(|| {
            anyhow!(
                "database is not configured: set HUXLEY_DATABASE__URL (or _FILE) or [database] url"
            )
        })
    }
}

fn figment(
    path: Option<&Path>,
    env: impl Iterator<Item = (String, String)>,
) -> anyhow::Result<Figment> {
    let mut figment = Figment::new();

    match path {
        Some(path) => {
            if !path.exists() {
                return Err(anyhow!("config file not found: {}", path.display()));
            }
            figment = figment.merge(Toml::file_exact(path));
        }
        None => figment = figment.merge(Toml::file("huxley.toml")),
    }

    figment = figment.merge(
        Env::prefixed(ENV_PREFIX)
            .split("__")
            .ignore(&["config", "roles"])
            .filter(|key| !key.as_str().ends_with("_file") || is_path_setting(key.as_str())),
    );

    for (name, file) in env {
        let Some(key) = name
            .strip_prefix(ENV_PREFIX)
            .filter(|k| !is_path_setting(k))
            .and_then(|k| k.strip_suffix(FILE_SUFFIX))
        else {
            continue;
        };
        let contents = std::fs::read_to_string(&file)
            .with_context(|| format!("{name}: failed to read {file}"))?;
        let path = setting_path(key);
        figment = figment.merge(Serialized::default(&path, contents.trim_end()));
    }

    Ok(figment)
}

#[cfg(test)]
#[allow(clippy::result_large_err)] // figment::Jail closures return figment::Error
mod tests {
    use super::*;
    use secrecy::ExposeSecret as _;

    #[test]
    fn defaults_apply_without_any_sources() {
        figment::Jail::expect_with(|_jail| {
            let config = Config::from_figment(&figment(None, std::iter::empty()).unwrap()).unwrap();
            assert_eq!(config.http.bind.port(), 8080);
            assert!(config.database.is_none());
            assert!(config.database().is_err());
            Ok(())
        });
    }

    #[test]
    fn env_overrides_toml() {
        figment::Jail::expect_with(|jail| {
            jail.create_file(
                "huxley.toml",
                "[http]\nbind = \"127.0.0.1:9000\"\n[database]\nurl = \"postgres://toml\"\n",
            )?;
            jail.set_env("HUXLEY_HTTP__BIND", "127.0.0.1:9100");
            let config = Config::load(None).unwrap();
            assert_eq!(config.http.bind.port(), 9100);
            assert!(config.database().is_ok());
            Ok(())
        });
    }

    #[test]
    fn http_section_includes_api_settings() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("HUXLEY_HTTP__TRUST_FORWARDED_FOR", "true");
            jail.set_env("HUXLEY_HTTP__COOKIE_SECURE", "false");
            jail.set_env("HUXLEY_AUTH__LOCKOUT_THRESHOLD", "9");
            let config = Config::load(None).unwrap();
            assert!(config.http.api.trust_forwarded_for);
            assert!(!config.http.api.cookie_secure);
            assert_eq!(config.http.api.login_attempts_per_minute, 20);
            assert_eq!(config.auth.lockout_threshold, 9);
            Ok(())
        });
    }

    #[test]
    fn pack_registries_come_from_env() {
        // The compose file's defaults: empty lists.
        figment::Jail::expect_with(|jail| {
            jail.set_env("HUXLEY_PACKS__REGISTRIES", "[]");
            jail.set_env("HUXLEY_PACKS__TRUSTED_KEYS", "[]");
            let config = Config::load(None).unwrap();
            assert_eq!(config.packs.registries.len(), 0);
            assert_eq!(config.packs.trusted_keys, Vec::<String>::new());
            Ok(())
        });
        figment::Jail::expect_with(|jail| {
            jail.set_env(
                "HUXLEY_PACKS__REGISTRIES",
                r#"[{url="https://packs.usehuxley.io/index.json", key="hxfp_r"}]"#,
            );
            jail.set_env("HUXLEY_PACKS__TRUSTED_KEYS", r#"["hxfp_p"]"#);
            let config = Config::load(None).unwrap();
            assert_eq!(
                config.packs.registries[0].url,
                "https://packs.usehuxley.io/index.json"
            );
            assert_eq!(config.packs.registries[0].key.as_deref(), Some("hxfp_r"));
            assert_eq!(config.packs.trusted_keys, vec!["hxfp_p"]);
            Ok(())
        });
    }

    #[test]
    fn runner_gateway_settings_come_from_env() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("HUXLEY_RUNNERS__BIND", "0.0.0.0:8443");
            jail.set_env("HUXLEY_RUNNERS__HOSTS", "[huxley, runners.example.com]");
            jail.set_env("HUXLEY_RUNNERS__PUBLIC_URL", "https://huxley:8443");
            let config = Config::load(None).unwrap();
            assert_eq!(config.runners.bind, Some("0.0.0.0:8443".parse().unwrap()));
            assert_eq!(config.runners.hosts, vec!["huxley", "runners.example.com"]);
            assert_eq!(
                config.runners.public_url.as_deref(),
                Some("https://huxley:8443")
            );
            Ok(())
        });
    }

    #[test]
    fn upload_scanning_comes_from_env_and_files() {
        figment::Jail::expect_with(|jail| {
            jail.create_file("md-key", "md-secret\n")?;
            let path = jail.directory().join("md-key");
            jail.set_env("HUXLEY_UPLOADS__SCAN__PROVIDER", "metadefender");
            jail.set_env("HUXLEY_UPLOADS__SCAN__WHILE_PENDING", "allow");
            let env = [(
                "HUXLEY_UPLOADS__SCAN__METADEFENDER__API_KEY_FILE".to_owned(),
                path.display().to_string(),
            )];
            let config = Config::from_figment(&figment(None, env.into_iter()).unwrap()).unwrap();
            let scan = &config.uploads.scan;
            assert_eq!(scan.provider, huxley_scan::Provider::Metadefender);
            assert_eq!(scan.while_pending, huxley_scan::WhilePending::Allow);
            assert_eq!(scan.metadefender.url, "https://api.metadefender.com/v4");
            assert_eq!(
                scan.metadefender.api_key.as_ref().unwrap().expose_secret(),
                "md-secret"
            );
            assert!(!format!("{scan:?}").contains("md-secret"));
            Ok(())
        });
    }

    #[test]
    fn update_checks_can_be_turned_off() {
        figment::Jail::expect_with(|jail| {
            let config = Config::from_figment(&figment(None, std::iter::empty()).unwrap()).unwrap();
            assert_eq!(config.updates, huxley_updates::UpdatesConfig::default());
            jail.set_env("HUXLEY_UPDATES__CHECK", "false");
            jail.set_env("HUXLEY_UPDATES__URL", "https://mirror.example.com/latest");
            let config = Config::from_figment(&figment(None, std::iter::empty()).unwrap()).unwrap();
            assert!(!config.updates.check);
            assert_eq!(config.updates.url, "https://mirror.example.com/latest");
            Ok(())
        });
    }

    #[test]
    fn file_env_vars_supply_secrets() {
        figment::Jail::expect_with(|jail| {
            jail.create_file("db-url", "postgres://from-file\n")?;
            let path = jail.directory().join("db-url");
            let env = [(
                "HUXLEY_DATABASE__URL_FILE".to_owned(),
                path.display().to_string(),
            )];
            let config = Config::from_figment(&figment(None, env.into_iter()).unwrap()).unwrap();
            let db = config.database().unwrap();
            // Trailing newline from the file is trimmed.
            assert_eq!(db.url.expose_secret(), "postgres://from-file");
            // Debug output must never reveal the secret.
            assert!(!format!("{db:?}").contains("from-file"));
            Ok(())
        });
    }

    #[test]
    fn vault_kek_settings_come_from_env_and_files() {
        figment::Jail::expect_with(|jail| {
            jail.create_file("secret-id", "approle-secret\n")?;
            let path = jail.directory().join("secret-id");
            jail.set_env("HUXLEY_CRYPTO__VAULT__ADDRESS", "https://bao.internal:8200");
            jail.set_env("HUXLEY_CRYPTO__VAULT__APPROLE__ROLE_ID", "huxley");
            let env = [(
                "HUXLEY_CRYPTO__VAULT__APPROLE__SECRET_ID_FILE".to_owned(),
                path.display().to_string(),
            )];
            let config = Config::from_figment(&figment(None, env.into_iter()).unwrap()).unwrap();
            let vault = config.crypto.vault.as_ref().unwrap();
            assert_eq!(vault.mount, "transit");
            let approle = vault.approle.as_ref().unwrap();
            assert_eq!(approle.secret_id.expose_secret(), "approle-secret");
            assert!(!format!("{vault:?}").contains("approle-secret"));
            assert_eq!(
                config.crypto.key_ring().unwrap().active_id(),
                "vault:transit/huxley"
            );
            Ok(())
        });
    }

    #[test]
    fn agent_settings_come_from_env_and_files_and_default_off() {
        figment::Jail::expect_with(|jail| {
            let config = Config::from_figment(&figment(None, std::iter::empty()).unwrap()).unwrap();
            assert!(!config.agents.enabled);
            assert_eq!(config.agents.gateway.bind.port(), 8444);
            assert!(config.agents.gateway.database_url.is_none());

            jail.create_file("gw-url", "postgres://huxley_gateway:pw@db/huxley\n")?;
            let path = jail.directory().join("gw-url");
            jail.set_env("HUXLEY_AGENTS__ENABLED", "true");
            jail.set_env("HUXLEY_AGENTS__GATEWAY__HOSTS", "[agents.example.com]");
            let env = [(
                "HUXLEY_AGENTS__GATEWAY__DATABASE_URL_FILE".to_owned(),
                path.display().to_string(),
            )];
            let config = Config::from_figment(&figment(None, env.into_iter()).unwrap()).unwrap();
            assert!(config.agents.enabled);
            assert_eq!(config.agents.gateway.hosts, ["agents.example.com"]);
            let url = config.agents.gateway.database_url.as_ref().unwrap();
            assert_eq!(
                url.expose_secret(),
                "postgres://huxley_gateway:pw@db/huxley"
            );
            assert!(!format!("{:?}", config.agents).contains("pw@"));
            Ok(())
        });
    }

    #[test]
    fn custom_css_paths_come_from_toml_and_env() {
        figment::Jail::expect_with(|jail| {
            let config = Config::from_figment(&figment(None, std::iter::empty()).unwrap()).unwrap();
            assert!(config.ui.staff_custom_css.is_none());
            assert!(config.ui.portal_custom_css.is_none());

            jail.create_file(
                "huxley.toml",
                "[ui]\nportal_custom_css = \"/etc/huxley/portal.css\"\n",
            )?;
            jail.set_env("HUXLEY_UI__STAFF_CUSTOM_CSS", "/etc/huxley/staff.css");
            let config = Config::load(None).unwrap();
            assert_eq!(
                config.ui.staff_custom_css.as_deref(),
                Some(Path::new("/etc/huxley/staff.css"))
            );
            assert_eq!(
                config.ui.portal_custom_css.as_deref(),
                Some(Path::new("/etc/huxley/portal.css"))
            );
            Ok(())
        });
    }

    /// Settings whose own names end in `_file` are paths, not secrets: their
    /// environment variables set the path, they aren't file indirection.
    #[test]
    fn settings_named_file_come_from_env() {
        figment::Jail::expect_with(|jail| {
            jail.create_file("secret-id", "approle-secret\n")?;
            let secret = jail.directory().join("secret-id");
            jail.set_env(
                "HUXLEY_RUNNERS__CLIENT_CA_FILE",
                "/etc/huxley/runner-ca.pem",
            );
            jail.set_env("HUXLEY_CRYPTO__VAULT__ADDRESS", "https://bao.internal:8200");
            jail.set_env(
                "HUXLEY_CRYPTO__VAULT__CA_CERT_FILE",
                "/etc/huxley/vault-ca.pem",
            );
            jail.set_env("HUXLEY_CRYPTO__VAULT__KUBERNETES__ROLE", "huxley");
            jail.set_env(
                "HUXLEY_CRYPTO__VAULT__KUBERNETES__JWT_FILE",
                "/var/run/token",
            );
            jail.set_env(
                "HUXLEY_CRYPTO__AZURE_KEY_VAULT__VAULT_URL",
                "https://kv.vault.azure.net",
            );
            jail.set_env(
                "HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__FEDERATED_TOKEN_FILE",
                "/var/run/azure-token",
            );
            let env = [
                (
                    "HUXLEY_RUNNERS__CLIENT_CA_FILE".to_owned(),
                    "/etc/huxley/runner-ca.pem".to_owned(),
                ),
                (
                    "HUXLEY_CRYPTO__VAULT__CA_CERT_FILE".to_owned(),
                    "/etc/huxley/vault-ca.pem".to_owned(),
                ),
                (
                    "HUXLEY_CRYPTO__VAULT__KUBERNETES__JWT_FILE".to_owned(),
                    "/var/run/token".to_owned(),
                ),
                (
                    "HUXLEY_CRYPTO__AZURE_KEY_VAULT__AUTH__FEDERATED_TOKEN_FILE".to_owned(),
                    "/var/run/azure-token".to_owned(),
                ),
                // Indirection still works for the rest.
                (
                    "HUXLEY_CRYPTO__VAULT__TOKEN_FILE".to_owned(),
                    secret.display().to_string(),
                ),
            ];
            let config = Config::from_figment(&figment(None, env.into_iter()).unwrap()).unwrap();
            assert_eq!(
                config.runners.client_ca_file.as_deref(),
                Some(Path::new("/etc/huxley/runner-ca.pem"))
            );
            let vault = config.crypto.vault.as_ref().unwrap();
            assert_eq!(
                vault.ca_cert_file.as_deref(),
                Some(Path::new("/etc/huxley/vault-ca.pem"))
            );
            let kubernetes = vault.kubernetes.as_ref().unwrap();
            assert_eq!(kubernetes.jwt_file, Path::new("/var/run/token"));
            assert_eq!(
                vault.token.as_ref().unwrap().expose_secret(),
                "approle-secret"
            );
            let azure = config.crypto.azure_key_vault.as_ref().unwrap();
            assert_eq!(
                azure.auth.federated_token_file.as_deref(),
                Some(Path::new("/var/run/azure-token"))
            );
            Ok(())
        });
    }
}
