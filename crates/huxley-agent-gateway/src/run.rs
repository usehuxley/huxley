//! Running the gateway as a process (`huxley agent-gateway`), and the
//! server-side upkeep it depends on.

use std::time::Duration;

use huxley_crypto::Crypto;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::registry::{self, RegistryError};
use crate::{service, tls};

/// How often the gateway reloads the CAs and checks its certificate.
const REFRESH: Duration = Duration::from_secs(3600);
/// Replace the server certificate when it has less than this left.
const SERVER_RENEW_DAYS: i64 = 30;

async fn load_cas(db: &PgPool, crypto: &Crypto) -> Result<registry::Cas, RegistryError> {
    let mut tx = begin_scoped(db, &OrgScope::System)
        .await
        .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    let cas = registry::cas(&mut tx, crypto).await?;
    tx.commit().await?;
    Ok(cas)
}

/// The gateway's internal tunnel broker (ADR-151): where it listens, the
/// address the Huxley server dials it at, and the names its certificate
/// covers.
#[derive(Debug)]
pub struct BrokerListener {
    pub listener: tokio::net::TcpListener,
    pub address: String,
    pub hosts: Vec<String>,
}

/// Runs the gateway on `listener` until `shutdown`. `db` must run as
/// `huxley_agent_gateway`. Waits for the Huxley server to make the agent CA
/// if there isn't one yet. With `broker`, it also carries tunnels.
pub async fn run(
    db: PgPool,
    crypto: Crypto,
    hosts: Vec<String>,
    updates_dir: Option<std::path::PathBuf>,
    listener: tokio::net::TcpListener,
    broker: Option<BrokerListener>,
    shutdown: CancellationToken,
) -> anyhow::Result<()> {
    let cas = loop {
        match load_cas(&db, &crypto).await {
            Ok(cas) => break cas,
            Err(RegistryError::NoCa) => {
                tracing::info!("no agent CA yet; waiting for the Huxley server to make it");
            }
            Err(e) => tracing::warn!(error = %e, "couldn't load the agent CA"),
        }
        tokio::select! {
            () = shutdown.cancelled() => return Ok(()),
            () = tokio::time::sleep(Duration::from_secs(10)) => {}
        }
    };
    let mut material = tls::gateway_tls(&cas, &hosts)?;
    let (config_tx, config_rx) = tokio::sync::watch::channel(tls::server_config(&material)?);
    let broker = match broker {
        Some(b) => {
            let config = crate::tunnels::broker_server_config(&cas, &b.hosts)?;
            Some((b, config))
        }
        None => None,
    };
    let mut gateway = service::Gateway::new(db.clone(), cas).with_updates(updates_dir);
    let mut broker_config: Option<(Vec<String>, tokio::sync::watch::Sender<_>)> = None;
    if let Some((b, config)) = broker {
        let hub = crate::tunnels::Hub::new(db.clone(), b.address.clone());
        gateway = gateway.with_tunnels(hub.clone());
        let (tx, rx) = tokio::sync::watch::channel(config);
        tracing::info!(addr = ?b.listener.local_addr().ok(), address = %b.address, "agent tunnel broker listening (mutual TLS)");
        tokio::spawn(crate::tunnels::serve_broker(
            hub,
            b.listener,
            rx,
            shutdown.clone(),
        ));
        broker_config = Some((b.hosts, tx));
    }
    tracing::info!(addr = ?listener.local_addr().ok(), "agent gateway listening (TLS 1.3, X25519MLKEM768 only)");

    let refresher = {
        let (gateway, stop) = (gateway.clone(), shutdown.clone());
        async move {
            loop {
                tokio::select! {
                    () = stop.cancelled() => return,
                    () = tokio::time::sleep(REFRESH) => {}
                }
                let cas = match load_cas(&db, &crypto).await {
                    Ok(cas) => cas,
                    Err(e) => {
                        tracing::warn!(error = %e, "couldn't reload the agent CAs");
                        continue;
                    }
                };
                let expiring = material.server_expires_at - time::OffsetDateTime::now_utc()
                    < time::Duration::days(SERVER_RENEW_DAYS);
                if expiring || cas.bundle_pem != material.ca_bundle_pem {
                    match tls::gateway_tls(&cas, &hosts)
                        .map_err(|e| e.to_string())
                        .and_then(|m| {
                            tls::server_config(&m)
                                .map(|c| (m, c))
                                .map_err(|e| e.to_string())
                        }) {
                        Ok((fresh, config)) => {
                            material = fresh;
                            let _ = config_tx.send(config);
                            tracing::info!("agent gateway: new certificate or trusted CAs");
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "couldn't refresh the agent gateway's certificate");
                        }
                    }
                }
                // The broker's certificate and trusted CAs, refreshed with
                // the gateway's.
                if let Some((hosts, tx)) = &broker_config {
                    match crate::tunnels::broker_server_config(&cas, hosts) {
                        Ok(config) => {
                            let _ = tx.send(config);
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "couldn't refresh the tunnel broker's certificate");
                        }
                    }
                }
                gateway.set_cas(cas).await;
            }
        }
    };
    tokio::spawn(refresher);
    service::serve(gateway, listener, config_rx, shutdown).await?;
    Ok(())
}

/// How often the server forwards gateway events and checks the CA.
const FORWARD_EVERY: Duration = Duration::from_secs(5);
const CA_EVERY: Duration = Duration::from_secs(3600);
const FORWARD_BATCH: i64 = 200;

#[derive(sqlx::FromRow)]
struct EventRow {
    id: Uuid,
    org_id: Uuid,
    device_id: Option<Uuid>,
    kind: String,
    detail: serde_json::Value,
    ip: Option<String>,
}

/// Copies events the gateway recorded into the audit log. Returns how many.
/// Safe to run in several processes: rows are claimed with SKIP LOCKED.
pub async fn forward_events(db: &PgPool) -> Result<usize, RegistryError> {
    let mut tx = begin_scoped(db, &OrgScope::System)
        .await
        .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    let rows: Vec<EventRow> = sqlx::query_as(
        "SELECT id, org_id, device_id, kind, detail, host(ip) AS ip FROM agent_device_events \
          WHERE forwarded_at IS NULL ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED",
    )
    .bind(FORWARD_BATCH)
    .fetch_all(&mut *tx)
    .await?;
    for row in &rows {
        let mut ctx = huxley_core::RequestContext::system(huxley_core::Via::System);
        ctx.ip = row.ip.as_deref().and_then(|ip| ip.parse().ok());
        let mut record = AuditRecord::new(&row.kind)
            .org(row.org_id)
            .details(row.detail.clone());
        if let Some(device) = row.device_id {
            record = record.target("agent_device", device);
        }
        audit::record(&mut tx, &ctx, record)
            .await
            .map_err(|e| RegistryError::Invalid(e.to_string()))?;
        sqlx::query("UPDATE agent_device_events SET forwarded_at = now() WHERE id = $1")
            .bind(row.id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(rows.len())
}

/// The Huxley server's agent upkeep, while agents are enabled: makes and
/// rotates the agent CA, forwards gateway events to the audit log, and
/// hands discovery scans a collector didn't take to the next one.
pub async fn run_upkeep(db: PgPool, crypto: Crypto, shutdown: CancellationToken) {
    let mut last_ca: Option<std::time::Instant> = None;
    loop {
        if last_ca.is_none_or(|t| t.elapsed() >= CA_EVERY) {
            let made = async {
                let mut tx = begin_scoped(&db, &OrgScope::System)
                    .await
                    .map_err(|e| RegistryError::Invalid(e.to_string()))?;
                let made = registry::ensure_ca(&mut tx, &crypto).await?;
                tx.commit().await?;
                Ok::<_, RegistryError>(made)
            }
            .await;
            match made {
                Ok(true) => tracing::info!("made a new agent CA"),
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, "couldn't check the agent CA"),
            }
            last_ca = Some(std::time::Instant::now());
        }
        let offline = async {
            let mut tx = begin_scoped(&db, &OrgScope::System)
                .await
                .map_err(|e| RegistryError::Invalid(e.to_string()))?;
            let n = registry::mark_offline(&mut tx).await?;
            crate::scans::expire(&mut tx).await?;
            tx.commit().await?;
            Ok::<_, RegistryError>(n)
        }
        .await;
        if let Err(e) = offline {
            tracing::warn!(error = %e, "couldn't check for offline devices");
        }
        // Profile scans a collector didn't take go to the next one (ADR-158).
        let handed = async {
            let mut tx = begin_scoped(&db, &OrgScope::System)
                .await
                .map_err(|e| RegistryError::Invalid(e.to_string()))?;
            let n = crate::scans::hand_on(&mut tx, &crypto).await?;
            tx.commit().await?;
            Ok::<_, RegistryError>(n)
        }
        .await;
        if let Err(e) = handed {
            tracing::warn!(error = %e, "couldn't hand discovery scans on");
        }
        loop {
            match forward_events(&db).await {
                Ok(n) if i64::try_from(n).is_ok_and(|n| n == FORWARD_BATCH) => {}
                Ok(_) => break,
                Err(e) => {
                    tracing::warn!(error = %e, "couldn't forward agent events");
                    break;
                }
            }
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(FORWARD_EVERY) => {}
        }
    }
}
