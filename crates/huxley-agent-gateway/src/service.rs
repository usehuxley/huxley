//! The gRPC service and its listener.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use huxley_db::{OrgScope, begin_scoped};
use sqlx::PgPool;
use tokio::sync::{RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use tonic::transport::Server;
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::proto::agent_gateway_server::{AgentGateway, AgentGatewayServer};
use crate::proto::{
    EnrollRequest, EnrollResponse, EnrollmentStatusRequest, EnrollmentStatusResponse,
    GetPolicyRequest, GetPolicyResponse, GetTunnelAllowlistRequest, GetTunnelAllowlistResponse,
    GetUpdateChunkRequest, GetUpdateChunkResponse, GetUpdateRequest, GetUpdateResponse,
    HeartbeatRequest, HeartbeatResponse, InventoryRequest, InventoryResponse, NextScanRequest,
    NextScanResponse, NextTaskRequest, NextTaskResponse, RenewRequest, RenewResponse,
    ReportScanRequest, ReportScanResponse, ReportTaskRequest, ReportTaskResponse, ScanResultsAck,
    ScanResultsChunk, TunnelControlUp, TunnelDown, TunnelOpen, TunnelUp,
};
use crate::registry::{self, Cas, DeviceIdentity, RegistryError};

/// Largest request accepted.
pub use huxley_agent_proto::MAX_MESSAGE_BYTES;
/// Handshakes in progress at once; more wait, so a flood of slow
/// handshakes can't starve the accept loop.
const MAX_HANDSHAKES: usize = 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Serves the agent protocol.
#[derive(Clone)]
pub struct Gateway {
    db: PgPool,
    cas: Arc<RwLock<Arc<Cas>>>,
    /// Inventory pushes per device in the current hour (per replica).
    inventory_counts:
        Arc<std::sync::Mutex<(std::time::Instant, std::collections::HashMap<Uuid, u32>)>>,
    /// The release repository, when updates are served.
    updates: Option<crate::updates::Repository>,
    /// Tunnels (ADR-151), when this replica runs a broker.
    tunnels: Option<Arc<crate::tunnels::Hub>>,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gateway").finish_non_exhaustive()
    }
}

fn status(e: RegistryError) -> Status {
    match e {
        RegistryError::BadToken | RegistryError::BadPoll => {
            Status::permission_denied(e.to_string())
        }
        RegistryError::Invalid(_) | RegistryError::Ca(_) => Status::invalid_argument(e.to_string()),
        RegistryError::NotFound => Status::not_found(e.to_string()),
        other => {
            tracing::error!(error = %other, "agent gateway");
            Status::internal("internal error")
        }
    }
}

fn db_status(e: impl std::fmt::Display) -> Status {
    tracing::error!(error = %e, "agent gateway database");
    Status::unavailable("try again later")
}

fn ip<T>(request: &Request<T>) -> Option<IpAddr> {
    request.remote_addr().map(|a| a.ip())
}

impl Gateway {
    pub fn new(db: PgPool, cas: Cas) -> Self {
        Self {
            db,
            cas: Arc::new(RwLock::new(Arc::new(cas))),
            inventory_counts: Arc::new(std::sync::Mutex::new((
                std::time::Instant::now(),
                std::collections::HashMap::new(),
            ))),
            updates: None,
            tunnels: None,
        }
    }

    /// Serves tunnels through `hub` (ADR-151).
    #[must_use]
    pub fn with_tunnels(mut self, hub: Arc<crate::tunnels::Hub>) -> Self {
        self.tunnels = Some(hub);
        self
    }

    /// Serves agent updates from a release repository directory.
    #[must_use]
    pub fn with_updates(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.updates = dir.map(crate::updates::Repository::new);
        self
    }

    /// Counts an inventory push; false past [`INVENTORY_PER_HOUR`].
    fn inventory_allowed(&self, device: Uuid) -> bool {
        let mut guard = self.inventory_counts.lock().expect("not poisoned");
        let (since, counts) = &mut *guard;
        if since.elapsed() > Duration::from_secs(3600) {
            *since = std::time::Instant::now();
            counts.clear();
        }
        let n = counts.entry(device).or_insert(0);
        *n += 1;
        *n <= INVENTORY_PER_HOUR
    }

    /// Swaps in freshly loaded CAs (after a rotation).
    pub async fn set_cas(&self, cas: Cas) {
        *self.cas.write().await = Arc::new(cas);
    }

    async fn cas(&self) -> Arc<Cas> {
        self.cas.read().await.clone()
    }

    /// The device calling, from its client certificate.
    async fn device<T>(&self, request: &Request<T>) -> Result<DeviceIdentity, Status> {
        let cert = request
            .peer_certs()
            .and_then(|c| c.first().cloned())
            .ok_or_else(|| Status::unauthenticated("a device certificate is required"))?;
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(db_status)?;
        let found = registry::identify(&mut tx, cert.as_ref())
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        found.ok_or_else(|| Status::permission_denied("this device is unknown, pending or revoked"))
    }

    /// A transaction scoped to the device's own organization.
    async fn scoped(
        &self,
        device: &DeviceIdentity,
    ) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, Status> {
        begin_scoped(&self.db, &OrgScope::Orgs(vec![device.org_id]))
            .await
            .map_err(db_status)
    }
}

#[tonic::async_trait]
impl AgentGateway for Gateway {
    type TunnelControlStream = tokio_stream::wrappers::ReceiverStream<Result<TunnelOpen, Status>>;
    type TunnelStream = tokio_stream::wrappers::ReceiverStream<Result<TunnelDown, Status>>;

    async fn tunnel_control(
        &self,
        request: Request<tonic::Streaming<TunnelControlUp>>,
    ) -> Result<Response<Self::TunnelControlStream>, Status> {
        let device = self.device(&request).await?;
        let hub = self
            .tunnels
            .as_ref()
            .ok_or_else(|| Status::unavailable("tunnels aren't served here"))?;
        Ok(Response::new(
            hub.control(device, request.into_inner()).await?,
        ))
    }

    async fn tunnel(
        &self,
        request: Request<tonic::Streaming<TunnelUp>>,
    ) -> Result<Response<Self::TunnelStream>, Status> {
        let device = self.device(&request).await?;
        let hub = self
            .tunnels
            .as_ref()
            .ok_or_else(|| Status::unavailable("tunnels aren't served here"))?;
        Ok(Response::new(
            hub.agent_tunnel(&device, request.into_inner()).await?,
        ))
    }

    async fn get_tunnel_allowlist(
        &self,
        request: Request<GetTunnelAllowlistRequest>,
    ) -> Result<Response<GetTunnelAllowlistResponse>, Status> {
        let device = self.device(&request).await?;
        let known = request.get_ref().known_version;
        let mut tx = self.scoped(&device).await?;
        let found = crate::tunnels::allowlist_for(&mut tx, device.org_id, known)
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(match found {
            Some((version, signed)) => GetTunnelAllowlistResponse {
                signed_json: serde_json::to_vec(&signed)
                    .map_err(|e| Status::internal(e.to_string()))?,
                version,
            },
            None => GetTunnelAllowlistResponse::default(),
        }))
    }

    async fn enroll(
        &self,
        request: Request<EnrollRequest>,
    ) -> Result<Response<EnrollResponse>, Status> {
        let ip = ip(&request);
        let r = request.into_inner();
        let input = registry::EnrollInput {
            token: r.token,
            csr_pem: r.csr_pem,
            kem_public: r.kem_public,
            hostname: r.hostname,
            os: r.os,
            os_version: r.os_version,
            arch: r.arch,
            serial: r.serial,
            hardware: r.hardware.into_iter().collect::<BTreeMap<_, _>>(),
            tpm_ek: r.tpm_ek,
            agent_version: r.agent_version,
            ceiling: r.ceiling,
            suites: r.suites,
        };
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(db_status)?;
        let enrolled = registry::enroll(&mut tx, &input, ip)
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(EnrollResponse {
            device_id: enrolled.device_id.to_string(),
            poll_secret: enrolled.poll_secret,
            status: enrolled.status.as_str().to_owned(),
        }))
    }

    async fn enrollment_status(
        &self,
        request: Request<EnrollmentStatusRequest>,
    ) -> Result<Response<EnrollmentStatusResponse>, Status> {
        let r = request.into_inner();
        let device_id: Uuid = r
            .device_id
            .parse()
            .map_err(|_| status(RegistryError::BadPoll))?;
        let cas = self.cas().await;
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(db_status)?;
        let found = registry::enrollment_status(&mut tx, &cas, device_id, &r.poll_secret)
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        let (certificate_pem, expires_at) = found.certificate.map_or((String::new(), 0), |c| {
            (c.cert_pem, c.expires_at.unix_timestamp())
        });
        Ok(Response::new(EnrollmentStatusResponse {
            status: found.status.as_str().to_owned(),
            ca_pem: if certificate_pem.is_empty() {
                String::new()
            } else {
                cas.bundle_pem.clone()
            },
            certificate_pem,
            expires_at,
            org_id: found.org_id.to_string(),
        }))
    }

    async fn renew(
        &self,
        request: Request<RenewRequest>,
    ) -> Result<Response<RenewResponse>, Status> {
        let device = self.device(&request).await?;
        let cas = self.cas().await;
        let mut tx = self.scoped(&device).await?;
        let issued = registry::renew(&mut tx, &cas, &device, &request.get_ref().csr_pem)
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(RenewResponse {
            certificate_pem: issued.cert_pem,
            expires_at: issued.expires_at.unix_timestamp(),
            ca_pem: cas.bundle_pem.clone(),
        }))
    }

    async fn push_inventory(
        &self,
        request: Request<InventoryRequest>,
    ) -> Result<Response<InventoryResponse>, Status> {
        let device = self.device(&request).await?;
        if !self.inventory_allowed(device.id) {
            return Err(Status::resource_exhausted(
                "too many inventories; try later",
            ));
        }
        let r = request.into_inner();
        let mut tx = self.scoped(&device).await?;
        let changed =
            registry::store_inventory(&mut tx, &device, &r.inventory_json, r.collected_at)
                .await
                .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(InventoryResponse { changed }))
    }

    async fn get_policy(
        &self,
        request: Request<GetPolicyRequest>,
    ) -> Result<Response<GetPolicyResponse>, Status> {
        let device = self.device(&request).await?;
        let known = request.get_ref().known_version;
        let Some(provider) = device.provider_org_id else {
            return Ok(Response::new(GetPolicyResponse::default()));
        };
        let mut tx = begin_scoped(&self.db, &OrgScope::Orgs(vec![provider]))
            .await
            .map_err(db_status)?;
        let latest = crate::policy::latest_policy(&mut tx, provider)
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(match latest {
            Some((version, signed)) if version > known => GetPolicyResponse {
                signed_json: serde_json::to_vec(&signed)
                    .map_err(|e| Status::internal(e.to_string()))?,
                version,
            },
            _ => GetPolicyResponse::default(),
        }))
    }

    async fn get_update(
        &self,
        request: Request<GetUpdateRequest>,
    ) -> Result<Response<GetUpdateResponse>, Status> {
        let device = self.device(&request).await?;
        let Some(repo) = &self.updates else {
            return Ok(Response::new(GetUpdateResponse::default()));
        };
        let repo = repo.for_provider(device.provider_org_id);
        let r = request.into_inner();
        let metadata = repo.metadata(r.root_version).map_err(|e| {
            tracing::warn!(error = %e, "couldn't read the release repository");
            Status::unavailable("updates aren't available right now")
        })?;
        let target = match &metadata.targets {
            Some(targets) => {
                let mut tx = self.scoped(&device).await?;
                let chosen = crate::updates::choose(
                    &mut tx,
                    &device,
                    &r.platform,
                    &r.agent_version,
                    targets,
                )
                .await
                .map_err(status)?;
                tx.commit().await.map_err(db_status)?;
                chosen.unwrap_or_default()
            }
            None => String::new(),
        };
        Ok(Response::new(GetUpdateResponse {
            roots: metadata.roots,
            timestamp_json: metadata.timestamp,
            snapshot_json: metadata.snapshot,
            targets_json: metadata.targets_json,
            target,
        }))
    }

    async fn get_update_chunk(
        &self,
        request: Request<GetUpdateChunkRequest>,
    ) -> Result<Response<GetUpdateChunkResponse>, Status> {
        let device = self.device(&request).await?;
        let Some(repo) = &self.updates else {
            return Err(Status::not_found("updates aren't served here"));
        };
        let repo = repo.for_provider(device.provider_org_id);
        let r = request.into_inner();
        let targets = repo
            .targets()
            .ok()
            .flatten()
            .ok_or_else(|| Status::unavailable("updates aren't available right now"))?;
        let (data, total) = repo.chunk(&targets, &r.target, r.offset).map_err(status)?;
        Ok(Response::new(GetUpdateChunkResponse { data, total }))
    }

    async fn next_task(
        &self,
        request: Request<NextTaskRequest>,
    ) -> Result<Response<NextTaskResponse>, Status> {
        let device = self.device(&request).await?;
        let mut tx = self.scoped(&device).await?;
        let task = crate::tasks::next_task(&mut tx, &device)
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(NextTaskResponse {
            task_json: task.map_or_default(String::into_bytes),
        }))
    }

    async fn report_task(
        &self,
        request: Request<ReportTaskRequest>,
    ) -> Result<Response<ReportTaskResponse>, Status> {
        let device = self.device(&request).await?;
        let r = request.into_inner();
        let task_id =
            uuid::Uuid::parse_str(&r.task_id).map_err(|_| Status::invalid_argument("task_id"))?;
        let mut tx = self.scoped(&device).await?;
        crate::tasks::report(
            &mut tx,
            &device,
            &crate::tasks::Report {
                task_id,
                status: r.status,
                reason: r.reason,
                exit_code: r.exit_code,
                stdout: r.stdout,
                stderr: r.stderr,
                output_truncated: r.output_truncated,
            },
        )
        .await
        .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(ReportTaskResponse {}))
    }

    async fn heartbeat(
        &self,
        request: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatResponse>, Status> {
        let device = self.device(&request).await?;
        let ip = ip(&request);
        let r = request.into_inner();
        let mut tx = self.scoped(&device).await?;
        let outcome = registry::heartbeat(
            &mut tx,
            &device,
            &registry::Heartbeat {
                agent_version: r.agent_version,
                ceiling: r.ceiling,
                suites: r.suites,
                hostname: r.hostname,
                os_version: r.os_version,
                relay: r.relay.map(|r| registry::RelayReport {
                    listen: r.listen,
                    max_connections: r.max_connections,
                    max_per_source: r.max_per_source,
                    idle_timeout_secs: r.idle_timeout_secs,
                    active_connections: r.active_connections,
                    accepted_connections: r.accepted_connections,
                    refused_connections: r.refused_connections,
                    listening: r.listening,
                }),
                via_relay: r.via_relay,
                tunnels: r.tunnels.map(|t| registry::TunnelReport {
                    allows_any: t.enabled,
                    local_entries: t.local_entries,
                    pushed_entries: t.pushed_entries,
                    pushed_version: t.pushed_version,
                    max_tunnels: t.max_tunnels,
                    open: t.open,
                    opened: t.opened,
                    refused: t.refused,
                    half_closed: t.half_closed,
                }),
                discovery: r.discovery.map(|d| crate::scans::DiscoveryReport {
                    enabled: d.enabled,
                    allow_count: d.allow_count,
                    exclude_count: d.exclude_count,
                    max_hosts: d.max_hosts,
                    max_rate_pps: d.max_rate_pps,
                    icmp: d.icmp,
                    methods: d.methods,
                    running_scan_id: Uuid::parse_str(d.running_scan_id.trim()).ok(),
                    scanner: d.scanner,
                }),
            },
            ip,
        )
        .await
        .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(HeartbeatResponse {
            device_id: device.id.to_string(),
            org_id: device.org_id.to_string(),
            certificate_expires_at: device
                .cert_expires_at
                .map_or(0, time::OffsetDateTime::unix_timestamp),
            relay_enabled: outcome.relay_enabled,
            relays: outcome.relays,
            tunnels_enabled: outcome.tunnels_enabled,
            tunnel_allowlist_version: outcome.tunnel_allowlist_version,
            discovery_enabled: outcome.discovery_enabled,
        }))
    }

    async fn next_scan(
        &self,
        request: Request<NextScanRequest>,
    ) -> Result<Response<NextScanResponse>, Status> {
        let device = self.device(&request).await?;
        let mut tx = self.scoped(&device).await?;
        let job = crate::scans::next_scan(&mut tx, &device)
            .await
            .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(job.map_or_default(|j| NextScanResponse {
            job_json: j.job_json.into_bytes(),
            secrets_json: j.secrets_json.map_or_default(String::into_bytes),
        })))
    }

    async fn report_scan(
        &self,
        request: Request<ReportScanRequest>,
    ) -> Result<Response<ReportScanResponse>, Status> {
        let device = self.device(&request).await?;
        let r = request.into_inner();
        let scan_id =
            Uuid::parse_str(&r.scan_id).map_err(|_| Status::invalid_argument("scan_id"))?;
        let mut tx = self.scoped(&device).await?;
        crate::scans::report(
            &mut tx,
            &device,
            &crate::scans::ScanReport {
                scan_id,
                status: r.status,
                reason: r.reason,
                stats: r.stats.map(|s| crate::scans::ScanStats {
                    addresses: s.addresses,
                    probes: s.probes,
                    hosts: s.hosts,
                    millis: s.millis,
                    methods: s.methods,
                    skipped: s.skipped,
                }),
                refused_ranges: r.refused_ranges,
            },
        )
        .await
        .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(ReportScanResponse {}))
    }

    async fn push_scan_results(
        &self,
        request: Request<ScanResultsChunk>,
    ) -> Result<Response<ScanResultsAck>, Status> {
        let device = self.device(&request).await?;
        let r = request.into_inner();
        let scan_id =
            Uuid::parse_str(&r.scan_id).map_err(|_| Status::invalid_argument("scan_id"))?;
        let mut tx = self.scoped(&device).await?;
        let duplicate = crate::scans::push_chunk(
            &mut tx,
            &device,
            &crate::scans::Chunk {
                scan_id,
                seq: r.seq,
                last: r.last,
                json: r.results_json,
            },
        )
        .await
        .map_err(status)?;
        tx.commit().await.map_err(db_status)?;
        Ok(Response::new(ScanResultsAck { duplicate }))
    }
}

/// Inventories one device may push an hour, beyond which they're refused.
const INVENTORY_PER_HOUR: u32 = 12;

/// Serves the gateway on `listener` until `shutdown`. Each new connection
/// uses the latest configuration in `config`, so a refreshed server
/// certificate or CA bundle takes effect without a restart. Handshakes run
/// concurrently (bounded, with a timeout), so one slow client can't hold up
/// the others.
pub async fn serve(
    gateway: Gateway,
    listener: tokio::net::TcpListener,
    config: tokio::sync::watch::Receiver<Arc<rustls::ServerConfig>>,
    shutdown: CancellationToken,
) -> Result<(), tonic::transport::Error> {
    let (tx, rx) = tokio::sync::mpsc::channel(256);
    let permits = Arc::new(Semaphore::new(MAX_HANDSHAKES));
    let stop = shutdown.clone();
    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                () = stop.cancelled() => break,
                accepted = listener.accept() => accepted,
            };
            let Ok((stream, _)) = accepted else { continue };
            let Ok(permit) = permits.clone().acquire_owned().await else {
                break;
            };
            let acceptor = tokio_rustls::TlsAcceptor::from(config.borrow().clone());
            let tx = tx.clone();
            tokio::spawn(async move {
                let _permit = permit;
                if let Ok(Ok(tls)) =
                    tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await
                {
                    let _ = tx.send(tls).await;
                }
            });
        }
    });
    let incoming = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|s| (Ok::<_, std::io::Error>(s), rx))
    });
    Server::builder()
        .add_service(
            AgentGatewayServer::new(gateway)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES),
        )
        .serve_with_incoming_shutdown(incoming, shutdown.cancelled_owned())
        .await
}
