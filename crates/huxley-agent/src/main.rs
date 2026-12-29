//! `huxley-agent core | net | exec | relay | scan | setup | status | verify-log`.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Parser)]
#[command(name = "huxley-agent", version, about = "The Huxley endpoint agent")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// The privileged core (root or SYSTEM): keys, state, checks. No network.
    Core {
        #[arg(long, default_value = default_config())]
        config: PathBuf,
        /// Run under the Windows service manager (as `HuxleyAgentCore`).
        #[arg(long)]
        service: bool,
    },
    /// The unprivileged network process.
    Net {
        /// The core's socket (a named pipe on Windows).
        #[arg(long, default_value = default_socket())]
        socket: PathBuf,
        /// Run under the Windows service manager (as `HuxleyAgentNet`).
        #[arg(long)]
        service: bool,
    },
    /// Runs the scripts the core has verified (root or SYSTEM, with the
    /// device's network, holding no keys).
    Exec {
        /// The core's exec socket (a named pipe on Windows).
        #[arg(long, default_value = default_exec_socket())]
        socket: PathBuf,
        /// Where each run gets its own directory (root only).
        #[arg(long, default_value = default_work_dir())]
        work_dir: PathBuf,
        /// Run under the Windows service manager (as `HuxleyAgentExec`).
        #[arg(long)]
        service: bool,
    },
    /// The relay listener (ADR-138, sc-251): forwards other agents' tunnels
    /// to this device's gateway when its config has `[relay]`. Its own
    /// unprivileged account, with no access to the core; idle otherwise.
    Relay {
        /// The network process's relay socket (a named pipe on Windows).
        #[arg(long, default_value = huxley_agent::config::DEFAULT_RELAY_SOCKET)]
        socket: PathBuf,
        /// The network process's user: the relay socket must be its, and
        /// the relay refuses to run as it.
        #[arg(long, default_value = default_net_user())]
        net_user: String,
        /// Run under the Windows service manager (as `HuxleyAgentRelay`).
        #[arg(long)]
        service: bool,
    },
    /// The network scanner (ADR-158): probes the networks the config's
    /// `[discovery]` allows, when Huxley asks. Its own unprivileged account;
    /// idle otherwise.
    Scan {
        /// The core's scan socket (a named pipe on Windows).
        #[arg(long, default_value = huxley_agent::config::DEFAULT_SCAN_SOCKET)]
        socket: PathBuf,
        /// The network process's user: the scan process refuses to run as it.
        #[arg(long, default_value = default_net_user())]
        net_user: String,
        /// The relay process's user: the scan process refuses to run as it.
        #[arg(long, default_value = default_relay_user())]
        relay_user: String,
        /// Run under the Windows service manager (as `HuxleyAgentScan`).
        #[arg(long)]
        service: bool,
    },
    /// Writes local settings installers take (as root or an administrator):
    /// `--discovery-allow` puts `[discovery]` in `discovery.toml` beside the
    /// config, so Huxley may ask this device to scan those networks.
    Setup {
        #[arg(long, default_value = default_config())]
        config: PathBuf,
        /// Networks this device may scan, comma-separated (CIDR, /16 or
        /// narrower). Empty: discovery off (`discovery.toml` removed).
        #[arg(long, value_delimiter = ',')]
        discovery_allow: Option<Vec<String>>,
        /// Networks never scanned, comma-separated.
        #[arg(long, value_delimiter = ',')]
        discovery_exclude: Vec<String>,
        /// Probes a second, every method together (default 50).
        #[arg(long)]
        discovery_max_rate: Option<u32>,
    },
    /// What this device is: enrolment state, organization, certificate,
    /// ceiling, and the pinned CA's fingerprint, for checking out of band.
    Status {
        #[arg(long, default_value = default_config())]
        config: PathBuf,
    },
    /// Checks the local audit log's hash chain.
    VerifyLog {
        #[arg(long, default_value = default_config())]
        config: PathBuf,
    },
    /// Evaluates a PAC script from stdin for `url` (macOS): the network
    /// process runs this as a short-lived child, so a script that never
    /// returns can be killed (sc-288).
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    PacEval {
        #[arg(long)]
        url: String,
    },
}

const fn default_config() -> &'static str {
    if cfg!(target_os = "windows") {
        r"C:\ProgramData\Huxley\Agent\huxley-agent.toml"
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/Huxley Agent/agent.toml"
    } else {
        "/etc/huxley-agent/agent.toml"
    }
}

const fn default_net_user() -> &'static str {
    if cfg!(target_os = "macos") {
        "_huxleyagent"
    } else {
        "huxley-agent"
    }
}

const fn default_relay_user() -> &'static str {
    if cfg!(target_os = "macos") {
        "_huxleyagentrelay"
    } else {
        "huxley-agent-relay"
    }
}

const fn default_socket() -> &'static str {
    if cfg!(target_os = "windows") {
        r"\\.\pipe\huxley-agent-core"
    } else if cfg!(target_os = "macos") {
        "/var/run/huxley-agent/core.sock"
    } else {
        "/run/huxley-agent/core.sock"
    }
}

const fn default_exec_socket() -> &'static str {
    if cfg!(target_os = "windows") {
        r"\\.\pipe\huxley-agent-exec"
    } else if cfg!(target_os = "macos") {
        "/var/run/huxley-agent/exec.sock"
    } else {
        "/run/huxley-agent/exec.sock"
    }
}

const fn default_work_dir() -> &'static str {
    if cfg!(target_os = "windows") {
        r"C:\ProgramData\Huxley\Agent\runs"
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/Huxley Agent/runs"
    } else {
        "/var/lib/huxley-agent-exec"
    }
}

fn logging() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?)
}

async fn run_core(config: PathBuf, stop: CancellationToken) -> anyhow::Result<()> {
    // Installed before its config arrives (MDM, GPO, Intune): wait for it.
    let mut waited = false;
    while !config.exists() {
        if !waited {
            tracing::info!(config = %config.display(), "waiting for the agent's config");
            waited = true;
        }
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
        }
    }
    let path = config;
    let config = huxley_agent::config::AgentConfig::load(&path)?;
    warn_if_readable(&path, &config);
    for ignored in config.ignored_settings() {
        tracing::warn!("{ignored}");
    }
    let socket = config.socket.clone();
    let core = std::sync::Arc::new(huxley_agent::core::Core::open(config)?);
    core.prepare_relay_socket();
    let listener = huxley_agent::core::bind(&socket, core.net_uid(), core.net_gid())?;
    let exec_listener = huxley_agent::transport::bind_exec(&core.exec_socket())?;
    let scan_listener = core
        .scan_socket()
        .map(|path| huxley_agent::transport::bind_scan(&path, core.scan_uid()))
        .transpose()?;
    // Everything the core needs is open: from here, no network.
    huxley_agent::sandbox::forbid_network()?;
    tokio::spawn(huxley_agent::core::serve_exec(
        core.clone(),
        exec_listener,
        stop.clone(),
    ));
    if let Some(scan_listener) = scan_listener {
        tokio::spawn(huxley_agent::core::serve_scan(
            core.clone(),
            scan_listener,
            stop.clone(),
        ));
    }
    huxley_agent::core::serve(core, listener, stop).await;
    Ok(())
}

/// A proxy password in a config file anyone can read is worth a warning
/// (Unix: Windows' installer keeps the data folder to SYSTEM and admins).
fn warn_if_readable(path: &std::path::Path, config: &huxley_agent::config::AgentConfig) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if config.proxy_credentials.is_some()
            && std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o004 != 0)
        {
            tracing::warn!(
                config = %path.display(),
                "the config holds a proxy password and anyone on this device can read it: chmod 600 it"
            );
        }
    }
    #[cfg(not(unix))]
    let _ = (path, config);
}

async fn run_net(socket: PathBuf, stop: CancellationToken) -> anyhow::Result<()> {
    #[cfg(unix)]
    if rustix::process::geteuid().is_root() {
        anyhow::bail!("the network process must not run as root");
    }
    huxley_agent::net::run(socket, huxley_agent::net::Timing::default(), stop).await
}

async fn run_relay(
    socket: PathBuf,
    net_user: String,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    #[cfg(unix)]
    let net_uid = {
        let me = rustix::process::geteuid();
        if me.is_root() {
            anyhow::bail!("the relay process must not run as root");
        }
        let net_uid = huxley_agent::config::ids_of(&net_user).map(|(uid, _)| uid);
        if net_uid == Some(me.as_raw()) {
            anyhow::bail!(
                "the relay process must not run as the network process's user ({net_user}): give it its own"
            );
        }
        net_uid
    };
    #[cfg(not(unix))]
    let net_uid = {
        let _ = net_user;
        None
    };
    huxley_agent::relay::run(socket, net_uid, stop).await
}

/// The scan process refuses root and the other processes' accounts
/// (ADR-158), then confines itself and scans when the core says.
async fn run_scan(
    socket: PathBuf,
    net_user: String,
    relay_user: String,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        let me = rustix::process::geteuid();
        if me.is_root() {
            anyhow::bail!("the scan process must not run as root");
        }
        for (user, what) in [(&net_user, "network"), (&relay_user, "relay")] {
            if huxley_agent::config::ids_of(user).is_some_and(|(uid, _)| uid == me.as_raw()) {
                anyhow::bail!(
                    "the scan process must not run as the {what} process's user ({user}): give it its own"
                );
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (net_user, relay_user);
    huxley_agent::sandbox::confine_scan()?;
    huxley_agent::scan::run(socket, stop).await
}

/// `huxley-agent setup`: what installers pass on.
fn setup(
    config: &std::path::Path,
    allow: Option<Vec<String>>,
    exclude: Vec<String>,
    max_rate: Option<u32>,
) -> anyhow::Result<()> {
    let Some(allow) = allow else {
        anyhow::bail!("nothing to set: pass --discovery-allow");
    };
    let allow: Vec<String> = allow
        .into_iter()
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty())
        .collect();
    let exclude: Vec<String> = exclude
        .into_iter()
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty())
        .collect();
    let settings = (!allow.is_empty()).then(|| {
        let mut s = huxley_agent::config::DiscoverySettings::new(allow, exclude);
        if let Some(rate) = max_rate {
            s.max_rate_pps = rate;
        }
        s
    });
    let on = settings.is_some();
    let path = huxley_agent::config::write_discovery_file(config, settings)?;
    if on {
        println!(
            "{}: discovery on for these networks; restart the agent's core to apply it",
            path.display()
        );
    } else {
        println!(
            "{}: removed; discovery off once the core restarts",
            path.display()
        );
    }
    Ok(())
}

async fn run_exec(
    socket: PathBuf,
    work_dir: PathBuf,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    #[cfg(unix)]
    if !rustix::process::geteuid().is_root() {
        anyhow::bail!("the exec process runs scripts as root: start it as root");
    }
    huxley_agent::exec::run(socket, work_dir, stop).await
}

/// Runs `body` until Ctrl-C (or SIGINT), outside a service manager.
fn interactive<F, Fut>(body: F) -> anyhow::Result<()>
where
    F: FnOnce(CancellationToken) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<()>>,
{
    runtime()?.block_on(async {
        let stop = CancellationToken::new();
        let on_signal = stop.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            on_signal.cancel();
        });
        body(stop).await
    })
}

#[cfg(windows)]
fn as_service<F, Fut>(name: &str, body: F) -> anyhow::Result<()>
where
    F: Fn(CancellationToken) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = anyhow::Result<()>>,
{
    huxley_agent::winsvc::run(name, Box::new(move |stop| runtime()?.block_on(body(stop))))
}

#[cfg(not(windows))]
fn as_service<F, Fut>(_name: &str, _body: F) -> anyhow::Result<()>
where
    F: Fn(CancellationToken) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = anyhow::Result<()>>,
{
    anyhow::bail!("--service is for the Windows service manager; use systemd or launchd here")
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Status { config } => status(&config),
        Command::Setup {
            config,
            discovery_allow,
            discovery_exclude,
            discovery_max_rate,
        } => setup(
            &config,
            discovery_allow,
            discovery_exclude,
            discovery_max_rate,
        ),
        Command::Scan {
            socket,
            net_user,
            relay_user,
            service,
        } => {
            logging();
            if service {
                as_service(huxley_agent::transport::SCAN_SERVICE, move |stop| {
                    run_scan(socket.clone(), net_user.clone(), relay_user.clone(), stop)
                })
            } else {
                // One thread: Landlock confines the thread that asks and
                // the ones it starts, so none may start before it.
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async {
                    let stop = CancellationToken::new();
                    let on_signal = stop.clone();
                    tokio::spawn(async move {
                        let _ = tokio::signal::ctrl_c().await;
                        on_signal.cancel();
                    });
                    run_scan(socket, net_user, relay_user, stop).await
                })
            }
        }
        #[cfg(target_os = "macos")]
        Command::PacEval { url } => huxley_agent::pac::eval_main(&url),
        Command::VerifyLog { config } => {
            let config = huxley_agent::config::AgentConfig::load(&config)?;
            let path = config.state_dir.join("audit.log");
            let n = huxley_agent::audit::verify(&path).map_err(anyhow::Error::msg)?;
            println!("{}: {n} entries, chain intact", path.display());
            Ok(())
        }
        Command::Core { config, service } => {
            logging();
            // No TCP, by Landlock, before the runtime starts any thread:
            // its rules cover only this thread and those it starts. The
            // core opens no IP socket at all; seccomp, applied once its
            // Unix sockets are bound, covers every thread whenever it is.
            huxley_agent::sandbox::forbid_tcp();
            if service {
                as_service(huxley_agent::transport::CORE_SERVICE, move |stop| {
                    run_core(config.clone(), stop)
                })
            } else {
                interactive(|stop| run_core(config, stop))
            }
        }
        Command::Exec {
            socket,
            work_dir,
            service,
        } => {
            logging();
            if service {
                as_service(huxley_agent::transport::EXEC_SERVICE, move |stop| {
                    run_exec(socket.clone(), work_dir.clone(), stop)
                })
            } else {
                interactive(|stop| run_exec(socket, work_dir, stop))
            }
        }
        Command::Relay {
            socket,
            net_user,
            service,
        } => {
            logging();
            if service {
                as_service(huxley_agent::transport::RELAY_SERVICE, move |stop| {
                    run_relay(socket.clone(), net_user.clone(), stop)
                })
            } else {
                interactive(|stop| run_relay(socket, net_user, stop))
            }
        }
        Command::Net { socket, service } => {
            logging();
            if service {
                as_service(huxley_agent::transport::NET_SERVICE, move |stop| {
                    run_net(socket.clone(), stop)
                })
            } else {
                interactive(|stop| run_net(socket, stop))
            }
        }
    }
}

/// `[discovery]`'s networks, for whoever runs `status` on the device.
fn print_discovery(config: &huxley_agent::config::AgentConfig) {
    if let Some(d) = &config.discovery {
        println!(
            "discovery: may scan {} (excluding {}), at most {} probes a second, in the scan service",
            d.allow.join(", "),
            if d.exclude.is_empty() {
                "nothing".to_owned()
            } else {
                d.exclude.join(", ")
            },
            d.max_rate_pps
        );
    }
}

fn status(config: &std::path::Path) -> anyhow::Result<()> {
    let config = huxley_agent::config::AgentConfig::load(config)?;
    let state = huxley_agent::state::Store::open(&config.state_dir)?.load()?;
    let ca = state.ca_pem.as_deref().unwrap_or(&config.ca_pem);
    println!("gateway:   {}", config.gateway);
    let mut routes: Vec<String> = config.relays.iter().map(|r| format!("relay {r}")).collect();
    routes.extend(config.proxy.iter().map(|p| {
        if config.proxy_credentials.is_some() {
            format!("proxy {p} (with a username and password)")
        } else {
            format!("proxy {p}")
        }
    }));
    if config.system_proxy {
        let system = huxley_agent::proxy::system(
            &config.gateway,
            &huxley_agent::proxy::Lookup {
                enabled: true,
                pac_url: config.proxy_pac.clone(),
                auto_detect: config.proxy_auto_detect,
            },
        );
        if system.is_empty() {
            routes.push("system proxy (none found for this account)".into());
        }
        routes.extend(
            system
                .iter()
                .map(|p| format!("system proxy {} (as this account sees it)", p.address)),
        );
    }
    if config.direct || routes.is_empty() {
        routes.push("direct".into());
    }
    println!("routes:    {}", routes.join(", then "));
    for ignored in config.ignored_settings() {
        println!("warning:   {ignored}");
    }
    if let Some(relay) = &config.relay {
        println!(
            "relay:     listening on {} in the relay service (forwards only while Huxley allows it)",
            relay.listen
        );
    }
    print_discovery(&config);
    println!(
        "ceiling:   {}{}",
        config.ceiling.as_str(),
        if config.ceiling_defaulted {
            " (not set: defaulted)"
        } else {
            ""
        }
    );
    println!(
        "status:    {}",
        state.status.as_deref().unwrap_or("not enrolled")
    );
    if let Some(device) = state.device_id {
        println!("device:    {device}");
    }
    if let Some(backing) = state.identity_backing {
        println!(
            "key:       {}",
            match backing {
                huxley_agent::identity::Backing::Tpm => "in the TPM (can't leave it)",
                huxley_agent::identity::Backing::File => "a file in the state directory",
            }
        );
    }
    if let Some(org) = state.org_id {
        println!("org:       {org}");
    }
    if let Some(expires) = state.cert_expires_at {
        let at =
            time::OffsetDateTime::from_unix_timestamp(expires).map_or_default(|t| t.to_string());
        println!("cert until {at}");
    }
    match state
        .pinned_root
        .as_deref()
        .and_then(|t| huxley_agent_crypto::PublicKey::from_text(t).ok())
        .or(config.root_key.clone())
    {
        Some(root) => println!("root:      {}", root.fingerprint()),
        None => println!("root:      none pinned (no scripts can be approved)"),
    }
    if let Some(v) = state.policy_version {
        println!("policy:    version {v}");
    }
    for cert in huxley_agent_proto::tls::certs(ca)? {
        let digest = huxley_agent_crypto::sha384(&[cert.as_ref()]);
        let hex = digest.iter().fold(String::new(), |mut out, b| {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
            out
        });
        println!("pinned CA: sha384:{hex}");
    }
    Ok(())
}
