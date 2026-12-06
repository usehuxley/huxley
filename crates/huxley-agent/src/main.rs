//! `huxley-agent core | net | status | verify-log`.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "huxley-agent", version, about = "The Huxley endpoint agent")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// The privileged core (root): keys, state, checks. No network.
    Core {
        #[arg(long, default_value = default_config())]
        config: PathBuf,
    },
    /// The unprivileged network process.
    Net {
        /// The core's socket.
        #[arg(long, default_value = "/run/huxley-agent/core.sock")]
        socket: PathBuf,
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
}

const fn default_config() -> &'static str {
    if cfg!(target_os = "windows") {
        r"C:\ProgramData\Huxley\Agent\huxley-agent.toml"
    } else {
        "/etc/huxley-agent/agent.toml"
    }
}

fn logging() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Status { config } => status(&config),
        Command::VerifyLog { config } => {
            let config = huxley_agent::config::AgentConfig::load(&config)?;
            let path = config.state_dir.join("audit.log");
            let n = huxley_agent::audit::verify(&path).map_err(anyhow::Error::msg)?;
            println!("{}: {n} entries, chain intact", path.display());
            Ok(())
        }
        #[cfg(unix)]
        Command::Core { config } => {
            logging();
            let config = huxley_agent::config::AgentConfig::load(&config)?;
            let socket = config.socket.clone();
            let core = std::sync::Arc::new(huxley_agent::core::Core::open(config)?);
            let listener = huxley_agent::core::bind(&socket)?;
            // Everything the core needs is open: from here, no network.
            huxley_agent::sandbox::forbid_network()?;
            let stop = tokio_util::sync::CancellationToken::new();
            let on_signal = stop.clone();
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                on_signal.cancel();
            });
            huxley_agent::core::serve(core, listener, stop).await;
            Ok(())
        }
        #[cfg(unix)]
        Command::Net { socket } => {
            logging();
            if rustix::process::geteuid().is_root() {
                anyhow::bail!("the network process must not run as root");
            }
            let stop = tokio_util::sync::CancellationToken::new();
            let on_signal = stop.clone();
            tokio::spawn(async move {
                let _ = tokio::signal::ctrl_c().await;
                on_signal.cancel();
            });
            huxley_agent::net::run(socket, huxley_agent::net::Timing::default(), stop).await
        }
        #[cfg(not(unix))]
        Command::Core { .. } | Command::Net { .. } => {
            anyhow::bail!("this build of the agent doesn't run on this platform yet")
        }
    }
}

fn status(config: &std::path::Path) -> anyhow::Result<()> {
    let config = huxley_agent::config::AgentConfig::load(config)?;
    let state = huxley_agent::state::Store::open(&config.state_dir)?.load()?;
    let ca = state.ca_pem.as_deref().unwrap_or(&config.ca_pem);
    println!("gateway:   {}", config.gateway);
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
    if let Some(org) = state.org_id {
        println!("org:       {org}");
    }
    if let Some(expires) = state.cert_expires_at {
        let at = time::OffsetDateTime::from_unix_timestamp(expires)
            .map(|t| t.to_string())
            .unwrap_or_default();
        println!("cert until {at}");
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
