//! `huxley agent-gateway`: the agent gateway as its own process (design
//! §6.10.5.1). It connects to the database with its own login, a member of
//! `huxley_agent_gateway` only, and serves agents over TLS 1.3 with
//! post-quantum key exchange only.

use anyhow::{Context as _, bail};
use secrecy::ExposeSecret as _;
use tokio_util::sync::CancellationToken;

use crate::config::Config;

pub async fn run(config: Config) -> anyhow::Result<()> {
    if !config.agents.enabled {
        bail!("the Huxley Agent is off: set agents.enabled (HUXLEY_AGENTS__ENABLED=true)");
    }
    let gateway = &config.agents.gateway;
    let Some(url) = gateway.database_url.clone() else {
        bail!(
            "set agents.gateway.database_url (HUXLEY_AGENTS__GATEWAY__DATABASE_URL) to a login \
             that is a member of huxley_agent_gateway only; make one with \
             `huxley admin agent-gateway-login`"
        );
    };
    // The gateway's container needn't (and shouldn't) have the server's
    // database login at all; if it does, it mustn't be the one it uses.
    if config
        .database
        .as_ref()
        .is_some_and(|server| server.url.expose_secret() == url.expose_secret())
    {
        bail!(
            "agents.gateway.database_url is the server's own database login; the gateway needs \
             its own (`huxley admin agent-gateway-login`)"
        );
    }
    let db_config = huxley_db::DatabaseConfig {
        url,
        max_connections: gateway.max_connections,
        acquire_timeout_secs: 10,
        statement_timeout_ms: 10_000,
        read_url: None,
        direct_url: None,
        pooled: false,
    };
    let db = huxley_db::connect_as_role(&db_config, "huxley_agent_gateway")?;
    let crypto = huxley_crypto::Crypto::new(db.clone(), config.crypto.key_ring()?);
    let listener = tokio::net::TcpListener::bind(gateway.bind)
        .await
        .with_context(|| format!("couldn't listen on {}", gateway.bind))?;
    let broker = match (gateway.broker_bind, gateway.broker_address()) {
        (Some(bind), Some(address)) => Some(huxley_agent_gateway::run::BrokerListener {
            listener: tokio::net::TcpListener::bind(bind)
                .await
                .with_context(|| format!("couldn't listen on {bind} for the tunnel broker"))?,
            address,
            hosts: gateway.broker_hosts.clone(),
        }),
        _ => None,
    };
    let shutdown = CancellationToken::new();
    crate::shutdown::spawn_signal_listener(shutdown.clone());
    // A restore from the setup wizard replaces the database (sc-428).
    let replaced = crate::shutdown::spawn_replacement_watch(db.clone(), shutdown.clone());
    let result = huxley_agent_gateway::run::run(
        db,
        crypto,
        gateway.hosts.clone(),
        gateway.updates_dir.clone(),
        listener,
        broker,
        shutdown,
    )
    .await;
    crate::shutdown::after(result, &replaced)
}
