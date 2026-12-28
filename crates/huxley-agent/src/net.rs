//! `huxley-agent net`: the unprivileged half (§6.10.4.2). The only code
//! that talks to the network, and it holds nothing worth stealing: the
//! identity key stays in the core, which signs TLS handshakes for it.
//!
//! It asks the core what phase the device is in and acts on it: enrol,
//! poll for approval, or check in (and renew the certificate before it
//! expires). Reconnects back off with jitter, so a gateway restart doesn't
//! bring every agent back at once.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_proto::client::{Proxy, Route};
use huxley_agent_proto::proto::agent_gateway_client::AgentGatewayClient;
use huxley_agent_proto::proto::{
    DiscoveryStatus, EnrollRequest, EnrollmentStatusRequest, GetPolicyRequest,
    GetTunnelAllowlistRequest, GetUpdateChunkRequest, GetUpdateRequest, HeartbeatRequest,
    InventoryRequest, NextScanRequest, NextTaskRequest, RelayStatus, RenewRequest,
    ReportScanRequest, ReportTaskRequest,
};
use huxley_agent_proto::proxy_auth::ProxyAuth;
use huxley_agent_proto::{client, tls};
use tokio_util::sync::CancellationToken;
use tonic::Code;
use tonic::transport::Channel;

use crate::config::RelaySettings;
use crate::ipc::{CoreClient, Phase, Request, Response};
use crate::relay::RelayLink;
use crate::signer::CoreCertResolver;

/// How often the agent does things. Shorter in tests.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub poll: Duration,
    pub heartbeat: Duration,
    /// Renew when the certificate has less than this left.
    pub renew_before: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// How often to collect the inventory (sent only when it changed).
    pub inventory_check: Duration,
    /// Send it anyway after this long.
    pub inventory_resend: Duration,
    /// How often to ask for a newer policy.
    pub policy_check: Duration,
    /// How often to ask for an agent update.
    pub update_check: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(30),
            heartbeat: Duration::from_secs(60),
            renew_before: Duration::from_hours(48),
            backoff_min: Duration::from_secs(5),
            backoff_max: Duration::from_secs(300),
            inventory_check: Duration::from_mins(15),
            inventory_resend: Duration::from_hours(24),
            policy_check: Duration::from_mins(5),
            update_check: Duration::from_hours(6),
        }
    }
}

fn jitter(d: Duration) -> Duration {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut b = [0u8; 2];
    let _ = aws_lc_rs::rand::SystemRandom::new().fill(&mut b);
    // 50% to 150%.
    let factor = 0.5 + f64::from(u16::from_be_bytes(b)) / f64::from(u16::MAX);
    d.mul_f64(factor)
}

pub(crate) async fn sleep_or_stop(d: Duration, stop: &CancellationToken) -> bool {
    tokio::select! {
        () = stop.cancelled() => true,
        () = tokio::time::sleep(d) => false,
    }
}

fn expect_ok(r: Response) -> anyhow::Result<()> {
    match r {
        Response::Ok => Ok(()),
        Response::Error { message } => anyhow::bail!("the core refused: {message}"),
        other => anyhow::bail!("unexpected answer from the core: {other:?}"),
    }
}

struct Hello {
    phase: Phase,
    gateway: String,
    server_name: String,
    ca_pem: String,
    cert_pem: Option<String>,
    cert_expires_at: Option<i64>,
    policy_version: u64,
    device_id: Option<uuid::Uuid>,
    /// How to reach the gateway, in order (ADR-138).
    routes: Vec<Route>,
    /// Negotiate and NTLM for the configured proxy (sc-288).
    proxy_auth: Option<Arc<dyn ProxyAuth>>,
    /// The same for the relay process's route through it (sc-300).
    relay_negotiate: Option<crate::relay::ProxyNegotiate>,
    /// The relays Huxley pushed, as the core holds them (sc-249).
    pushed_relays: Vec<String>,
    relay: Option<RelaySettings>,
    relay_socket: Option<PathBuf>,
    relay_uid: Option<u32>,
    tunnels: Option<crate::config::TunnelSettings>,
    pushed_tunnels: Option<crate::ipc::PushedTunnels>,
    discovery: Option<crate::ipc::DiscoveryHello>,
}

/// The config's relays first, then the pushed ones it doesn't list
/// already (sc-249), then the configured proxy, then the system's proxies,
/// then direct (unless switched off). A system proxy that's also the
/// configured one is tried once, with the configured credentials.
fn routes(
    relays: Vec<String>,
    pushed: &[String],
    proxy: Option<Proxy>,
    system: Vec<Proxy>,
    direct: bool,
) -> Vec<Route> {
    let mut relays = relays;
    for r in pushed {
        if !relays.iter().any(|have| have.eq_ignore_ascii_case(r)) {
            relays.push(r.clone());
        }
    }
    let mut routes: Vec<Route> = relays.into_iter().map(Route::Relay).collect();
    let configured = proxy.as_ref().map(|p| p.address.to_ascii_lowercase());
    routes.extend(proxy.map(Route::Proxy));
    routes.extend(
        system
            .into_iter()
            .filter(|p| Some(p.address.to_ascii_lowercase()) != configured)
            .map(Route::Proxy),
    );
    if direct || routes.is_empty() {
        routes.push(Route::Direct);
    }
    routes
}

/// How long a system proxy lookup is reused (a PAC file or WPAD can take
/// seconds to answer).
const PROXY_LOOKUP_TTL: Duration = Duration::from_mins(5);

type ProxyCache = Option<(std::time::Instant, String, crate::proxy::Lookup, Vec<Proxy>)>;
static SYSTEM_PROXIES: std::sync::Mutex<ProxyCache> = std::sync::Mutex::new(None);

/// The system's proxies for `gateway`, looked up off the runtime and
/// reused for a while.
async fn system_proxies(gateway: &str, lookup: crate::proxy::Lookup) -> Vec<Proxy> {
    if !lookup.enabled {
        return Vec::new();
    }
    if let Ok(cache) = SYSTEM_PROXIES.lock()
        && let Some((at, g, l, found)) = cache.as_ref()
        && at.elapsed() < PROXY_LOOKUP_TTL
        && g == gateway
        && *l == lookup
    {
        return found.clone();
    }
    let (g, l) = (gateway.to_owned(), lookup.clone());
    let found = tokio::task::spawn_blocking(move || crate::proxy::system(&g, &l))
        .await
        .unwrap_or_default();
    if !found.is_empty() {
        tracing::info!(
            proxies = %found.iter().map(|p| p.address.as_str()).collect::<Vec<_>>().join(", "),
            "found system proxies"
        );
    }
    if let Ok(mut cache) = SYSTEM_PROXIES.lock() {
        *cache = Some((
            std::time::Instant::now(),
            gateway.to_owned(),
            lookup,
            found.clone(),
        ));
    }
    found
}

async fn hello(core: &mut CoreClient) -> anyhow::Result<Hello> {
    match core.call(&Request::Hello).await? {
        Response::Hello {
            phase,
            gateway,
            server_name,
            ca_pem,
            cert_pem,
            cert_expires_at,
            policy_version,
            device_id,
            relays,
            pushed_relays,
            proxy,
            proxy_authorization,
            proxy_credentials,
            proxy_negotiate,
            system_proxy,
            proxy_pac,
            proxy_auto_detect,
            direct,
            relay,
            relay_socket,
            relay_uid,
            tunnels,
            pushed_tunnels,
            discovery,
        } => {
            let system = system_proxies(
                &gateway,
                crate::proxy::Lookup {
                    enabled: system_proxy,
                    pac_url: proxy_pac,
                    auto_detect: proxy_auto_detect,
                },
            )
            .await;
            let relay_negotiate =
                (proxy.is_some() && proxy_negotiate).then(|| crate::relay::ProxyNegotiate {
                    credentials: proxy_credentials.clone(),
                });
            let proxy_auth = (proxy.is_some() && proxy_negotiate).then(|| {
                Arc::new(crate::proxy_auth::SystemAuth::new(proxy_credentials))
                    as Arc<dyn ProxyAuth>
            });
            let proxy = proxy.map(|address| Proxy {
                address,
                authorization: proxy_authorization,
                system: false,
            });
            Ok(Hello {
                phase,
                gateway,
                server_name,
                ca_pem,
                cert_pem,
                cert_expires_at,
                policy_version,
                device_id,
                routes: routes(relays, &pushed_relays, proxy, system, direct),
                proxy_auth,
                relay_negotiate,
                pushed_relays,
                relay,
                relay_socket,
                relay_uid,
                tunnels,
                pushed_tunnels,
                discovery,
            })
        }
        other => anyhow::bail!("unexpected answer from the core: {other:?}"),
    }
}

async fn anonymous(h: &Hello) -> anyhow::Result<AgentGatewayClient<Channel>> {
    Ok(client::connect_via_with(
        &h.gateway,
        &h.server_name,
        tls::client_config(&h.ca_pem, None)?,
        &h.routes,
        h.proxy_auth.clone(),
    )
    .await?
    .client)
}

async fn enrol(core: &mut CoreClient, h: &Hello) -> anyhow::Result<()> {
    let Response::EnrollRequest {
        token,
        csr_pem,
        kem_public,
        hostname,
        os,
        os_version,
        arch,
        serial,
        hardware,
        tpm_ek,
        agent_version,
        ceiling,
        suites,
    } = core.call(&Request::EnrollRequest).await?
    else {
        anyhow::bail!("the core has nothing to enrol with");
    };
    let reply = anonymous(h)
        .await?
        .enroll(EnrollRequest {
            token,
            csr_pem,
            kem_public: URL_SAFE_NO_PAD.decode(kem_public)?,
            hostname,
            os,
            os_version,
            arch,
            serial,
            hardware: hardware.into_iter().collect(),
            tpm_ek: URL_SAFE_NO_PAD.decode(tpm_ek)?,
            agent_version,
            ceiling,
            suites,
        })
        .await?
        .into_inner();
    tracing::info!(device = %reply.device_id, status = %reply.status, "enrolled");
    expect_ok(
        core.call(&Request::Enrolled {
            device_id: reply.device_id.parse()?,
            poll_secret: reply.poll_secret,
            status: reply.status,
        })
        .await?,
    )
}

async fn poll(core: &mut CoreClient, h: &Hello) -> anyhow::Result<()> {
    let Response::PollInfo {
        device_id,
        poll_secret,
    } = core.call(&Request::PollInfo).await?
    else {
        anyhow::bail!("the core has nothing to poll with");
    };
    let reply = anonymous(h)
        .await?
        .enrollment_status(EnrollmentStatusRequest {
            device_id: device_id.to_string(),
            poll_secret,
        })
        .await?
        .into_inner();
    if !reply.certificate_pem.is_empty() {
        tracing::info!("approved; storing the certificate");
        return expect_ok(
            core.call(&Request::Certificate {
                cert_pem: reply.certificate_pem,
                ca_pem: reply.ca_pem,
                org_id: reply.org_id.parse().ok(),
            })
            .await?,
        );
    }
    if reply.status != "pending" {
        return expect_ok(
            core.call(&Request::StatusChanged {
                status: reply.status,
            })
            .await?,
        );
    }
    Ok(())
}

async fn device_client(h: &Hello, socket: &std::path::Path) -> anyhow::Result<client::Connection> {
    let chain = tls::certs(h.cert_pem.as_deref().unwrap_or_default())?;
    let resolver = Arc::new(CoreCertResolver::new(chain, socket.to_owned()));
    let config = tls::client_config_with_resolver(&h.ca_pem, resolver)?;
    Ok(client::connect_via_with(
        &h.gateway,
        &h.server_name,
        config,
        &h.routes,
        h.proxy_auth.clone(),
    )
    .await?)
}

fn relay_status(relay: &RelayLink) -> RelayStatus {
    let r = relay.report();
    RelayStatus {
        listening: r.listening,
        listen: r.listen,
        max_connections: r.max_connections,
        max_per_source: r.max_per_source,
        idle_timeout_secs: r.idle_timeout_secs,
        active_connections: r.active,
        accepted_connections: r.accepted,
        refused_connections: r.refused,
    }
}

/// What was last sent, kept for the life of the network process.
#[derive(Debug, Default)]
struct InventoryState {
    last_check: Option<std::time::Instant>,
    sent_hash: Option<String>,
    sent_at: Option<std::time::Instant>,
}

/// Collects the inventory when due, and sends it if it changed (or the
/// last one is old).
async fn inventory(
    core: &mut CoreClient,
    gateway: &mut AgentGatewayClient<Channel>,
    state: &mut InventoryState,
    timing: Timing,
) -> anyhow::Result<()> {
    if state
        .last_check
        .is_some_and(|t| t.elapsed() < timing.inventory_check)
    {
        return Ok(());
    }
    state.last_check = Some(std::time::Instant::now());
    let Response::Inventory { json, hash } = core.call(&Request::Inventory).await? else {
        anyhow::bail!("the core has no inventory");
    };
    let resend_due = state
        .sent_at
        .is_none_or(|t| t.elapsed() >= timing.inventory_resend);
    if state.sent_hash.as_deref() == Some(hash.as_str()) && !resend_due {
        return Ok(());
    }
    let reply = gateway
        .push_inventory(InventoryRequest {
            inventory_json: json.into_bytes(),
            collected_at: time::OffsetDateTime::now_utc().unix_timestamp(),
        })
        .await?
        .into_inner();
    tracing::info!(changed = reply.changed, "sent the inventory");
    state.sent_hash = Some(hash);
    state.sent_at = Some(std::time::Instant::now());
    Ok(())
}

/// Asks for a policy newer than `known`, and hands it to the core, which
/// decides whether to keep it. Returns the version it now holds.
async fn fetch_policy(
    core: &mut CoreClient,
    gateway: &mut AgentGatewayClient<Channel>,
    known: u64,
) -> anyhow::Result<Option<u64>> {
    let reply = gateway
        .get_policy(GetPolicyRequest {
            known_version: known,
        })
        .await?
        .into_inner();
    if reply.signed_json.is_empty() {
        return Ok(None);
    }
    let signed_json = String::from_utf8(reply.signed_json)?;
    expect_ok(core.call(&Request::Policy { signed_json }).await?)?;
    tracing::info!(version = reply.version, "accepted a new policy");
    Ok(Some(reply.version))
}

/// Tasks handled per check-in, at most.
const TASKS_PER_CHECK_IN: usize = 10;

/// Hands the device's queued tasks to the core, which checks each one. The
/// network process only carries them: it can't tell the core a task is
/// valid. The core queues what happens to each, for [`reports`].
async fn tasks(
    core: &mut CoreClient,
    gateway: &mut AgentGatewayClient<Channel>,
) -> anyhow::Result<()> {
    for _ in 0..TASKS_PER_CHECK_IN {
        let reply = gateway.next_task(NextTaskRequest {}).await?.into_inner();
        if reply.task_json.is_empty() {
            return Ok(());
        }
        let task_json = String::from_utf8(reply.task_json)?;
        match core.call(&Request::Task { task_json }).await? {
            Response::TaskAccepted { task_id } => tracing::info!(%task_id, "task accepted"),
            Response::TaskRejected { task_id, reason } => {
                tracing::warn!(?task_id, reason, "task refused");
            }
            other => anyhow::bail!("the core answered a task with {other:?}"),
        }
    }
    Ok(())
}

/// Sends the core's reports (accepted, refused, running, finished) to the
/// gateway, oldest first. A report the gateway refuses for good (an
/// out-of-order status, a task it doesn't know) is dropped; on any other
/// error the rest wait for the next check-in.
async fn reports(
    core: &mut CoreClient,
    gateway: &mut AgentGatewayClient<Channel>,
) -> anyhow::Result<()> {
    for _ in 0..100 {
        let Response::Report { report } = core.call(&Request::NextReport).await? else {
            anyhow::bail!("the core has no reports");
        };
        let Some(r) = report else { return Ok(()) };
        let sent = gateway
            .report_task(ReportTaskRequest {
                task_id: r.task_id.to_string(),
                status: r.status.clone(),
                reason: r.reason,
                exit_code: r.exit_code,
                stdout: r.stdout.into_bytes(),
                stderr: r.stderr.into_bytes(),
                output_truncated: r.output_truncated,
            })
            .await;
        match sent {
            Ok(_) => {}
            Err(status) if matches!(status.code(), Code::InvalidArgument | Code::NotFound) => {
                tracing::warn!(task_id = %r.task_id, status = r.status, error = %status.message(), "the gateway refused a report");
            }
            Err(status) => return Err(status.into()),
        }
        expect_ok(
            core.call(&Request::ReportDelivered {
                task_id: r.task_id,
                status: r.status,
            })
            .await?,
        )?;
    }
    Ok(())
}

/// Checks in until something changes: the certificate is renewed (return
/// to pick it up), or the gateway refuses the device.
/// Hands a new relay list from a heartbeat answer to the core, which keeps
/// it for the next connections (sc-249).
async fn keep_pushed_relays(
    core: &mut CoreClient,
    pushed: &mut Vec<String>,
    relays: Vec<String>,
) -> anyhow::Result<()> {
    if relays == *pushed {
        return Ok(());
    }
    match core
        .call(&Request::PushedRelays {
            relays: relays.clone(),
        })
        .await?
    {
        Response::Ok => {
            tracing::info!(relays = ?relays, "Huxley sent a new relay list");
            *pushed = relays;
        }
        other => tracing::warn!(answer = ?other, "the core refused the relay list"),
    }
    Ok(())
}

#[allow(clippy::too_many_lines)] // one check-in's whole life, step by step
async fn check_in(
    core: &mut CoreClient,
    h: &Hello,
    socket: &std::path::Path,
    timing: Timing,
    relay: Option<&RelayLink>,
    scan: Option<&crate::scan::link::ScanLink>,
    stop: &CancellationToken,
) -> anyhow::Result<()> {
    let connection = device_client(h, socket).await?;
    let mut gateway = connection.client.clone();
    // The scan process's results go out on this connection while it lasts.
    if let Some(scan) = scan {
        scan.set_gateway(Some(gateway.clone())).await;
    }
    // Tunnels (ADR-151) ride this connection while it lasts.
    let tunnels = h
        .tunnels
        .clone()
        .map(|t| crate::tunnels::TunnelLink::new(t, h.pushed_tunnels.as_ref()));
    let tunnel_stop = stop.child_token();
    let _tunnel_guard = tunnel_stop.clone().drop_guard();
    if let Some(link) = &tunnels {
        tokio::spawn(crate::tunnels::control(
            gateway.clone(),
            socket.to_owned(),
            link.clone(),
            tunnel_stop.clone(),
        ));
    }
    let mut sent = InventoryState::default();
    let mut policy_version = h.policy_version;
    let mut policy_checked: Option<std::time::Instant> = None;
    let mut update_checked: Option<std::time::Instant> = None;
    let mut pushed = h.pushed_relays.clone();
    loop {
        if policy_checked.is_none_or(|t| t.elapsed() >= timing.policy_check) {
            policy_checked = Some(std::time::Instant::now());
            match fetch_policy(core, &mut gateway, policy_version).await {
                Ok(Some(v)) => policy_version = v,
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "couldn't update the policy"),
            }
        }
        let expires = h.cert_expires_at.unwrap_or(0);
        let left = expires - time::OffsetDateTime::now_utc().unix_timestamp();
        if left < i64::try_from(timing.renew_before.as_secs()).unwrap_or(i64::MAX) {
            let Response::RenewCsr { csr_pem } = core.call(&Request::RenewCsr).await? else {
                anyhow::bail!("the core can't make a renewal request");
            };
            let renewed = gateway.renew(RenewRequest { csr_pem }).await?.into_inner();
            tracing::info!("renewed the certificate");
            return expect_ok(
                core.call(&Request::Certificate {
                    cert_pem: renewed.certificate_pem,
                    ca_pem: renewed.ca_pem,
                    org_id: None,
                })
                .await?,
            );
        }
        let Response::HeartbeatInfo {
            agent_version,
            ceiling,
            hostname,
            os_version,
            suites,
        } = core.call(&Request::HeartbeatInfo).await?
        else {
            anyhow::bail!("the core has no heartbeat");
        };
        let scanner = scan.and_then(crate::scan::link::ScanLink::scanner);
        let discovery = h
            .discovery
            .as_ref()
            .map(|d| discovery_status(d, scanner.as_ref()));
        match gateway
            .heartbeat(HeartbeatRequest {
                agent_version,
                ceiling,
                suites,
                hostname,
                os_version,
                relay: relay.map(relay_status),
                via_relay: connection.relay().unwrap_or_default(),
                tunnels: tunnels.as_ref().map(|t| t.status()),
                discovery,
            })
            .await
        {
            Ok(reply) => {
                let reply = reply.into_inner();
                if let Some(relay) = relay {
                    relay.set_enabled(reply.relay_enabled);
                }
                keep_pushed_relays(core, &mut pushed, reply.relays).await?;
                // Jobs only while the gateway says so, and only for a scan
                // process that's there and idle.
                if reply.discovery_enabled
                    && scanner.as_ref().is_some_and(|s| s.running.is_none())
                    && let Err(e) = scans(core, &mut gateway).await
                {
                    tracing::warn!(error = %e, "couldn't take a discovery job");
                }
                if let Some(link) = &tunnels {
                    link.set_enabled(reply.tunnels_enabled);
                    if link.accepts_pushed()
                        && reply.tunnel_allowlist_version > link.pushed_version()
                        && let Err(e) = fetch_tunnel_allowlist(
                            core,
                            &mut gateway,
                            link,
                            reply.tunnel_allowlist_version,
                        )
                        .await
                    {
                        tracing::warn!(error = %e, "couldn't update the tunnel allowlist");
                    }
                }
            }
            Err(status) if status.code() == Code::PermissionDenied => {
                if let Some(relay) = relay {
                    relay.set_enabled(false);
                }
                if let Some(link) = &tunnels {
                    link.set_enabled(false);
                }
                tracing::warn!("the gateway refused this device: revoked or quarantined");
                return expect_ok(
                    core.call(&Request::StatusChanged {
                        status: "rejected".into(),
                    })
                    .await?,
                );
            }
            Err(status) => return Err(status.into()),
        }
        // Tasks first: they expire, inventory can wait. A failure of either
        // isn't a reason to stop checking in.
        if let Err(e) = tasks(core, &mut gateway).await {
            tracing::warn!(error = %e, "couldn't handle tasks");
        }
        if let Err(e) = reports(core, &mut gateway).await {
            tracing::warn!(error = %e, "couldn't send task reports");
        }
        if let Err(e) = inventory(core, &mut gateway, &mut sent, timing).await {
            tracing::warn!(error = %e, "couldn't send the inventory");
        }
        if update_checked.is_none_or(|t| t.elapsed() >= timing.update_check) {
            update_checked = Some(std::time::Instant::now());
            if let Err(e) = update(core, &mut gateway).await {
                tracing::warn!(error = %e, "couldn't check for an update");
            }
        }
        if sleep_or_stop(jitter(timing.heartbeat), stop).await {
            return Ok(());
        }
    }
}

/// The heartbeat's discovery status: the local config's sizes (never its
/// networks) and what the scan process says it can do.
fn discovery_status(
    d: &crate::ipc::DiscoveryHello,
    scanner: Option<&crate::ipc::ScannerStatus>,
) -> DiscoveryStatus {
    DiscoveryStatus {
        enabled: d.allow_count > 0,
        allow_count: d.allow_count,
        exclude_count: d.exclude_count,
        max_hosts: d.max_hosts,
        max_rate_pps: d.max_rate_pps,
        icmp: scanner.is_some_and(|s| s.icmp),
        // SNMP only where the config allows it.
        methods: scanner.map_or_default(|s| {
            s.methods
                .iter()
                .filter(|m| d.snmp || m.as_str() != "snmp")
                .cloned()
                .collect()
        }),
        running_scan_id: scanner
            .and_then(|s| s.running)
            .map_or_default(|id| id.to_string()),
        scanner: scanner.is_some(),
    }
}

/// Takes a discovery job, if there's one, and hands it to the core, which
/// verifies it and passes it to the scan process; tells the gateway what
/// the core decided.
async fn scans(
    core: &mut CoreClient,
    gateway: &mut AgentGatewayClient<Channel>,
) -> anyhow::Result<()> {
    let reply = gateway.next_scan(NextScanRequest {}).await?.into_inner();
    if reply.job_json.is_empty() {
        return Ok(());
    }
    let job_json = String::from_utf8(reply.job_json)?;
    // Sealed to this device's key: only the core can open them.
    let secrets_json = if reply.secrets_json.is_empty() {
        None
    } else {
        Some(String::from_utf8(reply.secrets_json)?)
    };
    let (scan_id, status, reason, refused_ranges) = match core
        .call(&Request::ScanJob {
            job_json,
            secrets_json,
        })
        .await?
    {
        Response::ScanAccepted {
            scan_id,
            refused_ranges,
        } => {
            tracing::info!(%scan_id, "discovery job accepted");
            (scan_id, "accepted", String::new(), refused_ranges)
        }
        Response::ScanRefused {
            scan_id: Some(scan_id),
            reason,
        } => {
            tracing::warn!(%scan_id, reason, "discovery job refused");
            (scan_id, "rejected", reason, Vec::new())
        }
        Response::ScanRefused {
            scan_id: None,
            reason,
        } => {
            tracing::warn!(
                reason,
                "refused a discovery job that doesn't say which it is"
            );
            return Ok(());
        }
        other => anyhow::bail!("the core answered a discovery job with {other:?}"),
    };
    gateway
        .report_scan(ReportScanRequest {
            scan_id: scan_id.to_string(),
            status: status.into(),
            reason,
            stats: None,
            refused_ranges,
        })
        .await?;
    Ok(())
}

/// Asks for the client's newer tunnel allowlist and hands it to the core,
/// which verifies it against the pinned root; then takes what the core
/// holds (never the gateway's copy). `newest` (the heartbeat's) is the
/// floor first: the core refuses anything older, and tunnels until it
/// holds a list that new.
async fn fetch_tunnel_allowlist(
    core: &mut CoreClient,
    gateway: &mut AgentGatewayClient<Channel>,
    link: &crate::tunnels::TunnelLink,
    newest: u64,
) -> anyhow::Result<()> {
    expect_ok(
        core.call(&Request::TunnelAllowlistFloor { version: newest })
            .await?,
    )?;
    let reply = gateway
        .get_tunnel_allowlist(GetTunnelAllowlistRequest {
            known_version: link.pushed_version(),
        })
        .await?
        .into_inner();
    if reply.signed_json.is_empty() {
        return Ok(());
    }
    let signed_json = String::from_utf8(reply.signed_json)?;
    expect_ok(core.call(&Request::TunnelAllowlist { signed_json }).await?)?;
    let Response::Hello { pushed_tunnels, .. } = core.call(&Request::Hello).await? else {
        anyhow::bail!("the core didn't say what it holds");
    };
    link.set_pushed(pushed_tunnels.as_ref());
    tracing::info!(
        version = link.pushed_version(),
        "took a new tunnel allowlist"
    );
    Ok(())
}

/// Carries update metadata and the release between the gateway and the
/// core, which checks all of it (§6.10.6).
async fn update(
    core: &mut CoreClient,
    gateway: &mut AgentGatewayClient<Channel>,
) -> anyhow::Result<()> {
    let Response::UpdateCheck {
        enabled,
        root_version,
        platform,
        agent_version,
    } = core.call(&Request::UpdateCheck).await?
    else {
        anyhow::bail!("the core can't say what to ask for");
    };
    if !enabled {
        return Ok(());
    }
    let reply = gateway
        .get_update(GetUpdateRequest {
            root_version,
            platform,
            agent_version,
        })
        .await?
        .into_inner();
    if reply.timestamp_json.is_empty() {
        return Ok(());
    }
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap_or_default();
    let mut next = core
        .call(&Request::UpdateMetadata {
            roots: reply.roots.into_iter().map(text).collect(),
            timestamp: text(reply.timestamp_json),
            snapshot: text(reply.snapshot_json),
            targets: text(reply.targets_json),
            target: reply.target,
        })
        .await?;
    // Fetch the release in pieces while the core asks for more.
    for _ in 0..10_000 {
        match next {
            Response::UpdateFetch { target, offset } => {
                let piece = gateway
                    .get_update_chunk(GetUpdateChunkRequest {
                        target: target.clone(),
                        offset,
                    })
                    .await?
                    .into_inner();
                if piece.data.is_empty() {
                    anyhow::bail!("the gateway sent an empty piece");
                }
                next = core
                    .call(&Request::UpdateChunk {
                        target,
                        offset,
                        data: URL_SAFE_NO_PAD.encode(&piece.data),
                    })
                    .await?;
            }
            Response::UpdateReady { version } => {
                tracing::info!(%version, "an update is verified and queued");
                return Ok(());
            }
            Response::Ok => return Ok(()),
            Response::Error { message } => anyhow::bail!("{message}"),
            other => anyhow::bail!("the core answered {other:?}"),
        }
    }
    Ok(())
}

/// Runs the network process until `stop`.
pub async fn run(socket: PathBuf, timing: Timing, stop: CancellationToken) -> anyhow::Result<()> {
    let mut backoff = timing.backoff_min;
    let mut relay: Option<Arc<RelayLink>> = None;
    let mut scan: Option<Arc<crate::scan::link::ScanLink>> = None;
    while !stop.is_cancelled() {
        let outcome = async {
            let mut core = CoreClient::connect(&socket).await?;
            let h = hello(&mut core).await?;
            if relay.is_none() {
                relay = start_relay(&h, &stop);
            }
            if scan.is_none() {
                scan = start_scan_link(&h, &stop);
            }
            if let Some(relay) = &relay {
                relay.set_device(h.device_id);
                relay.set_routes(&h.routes, h.relay_negotiate.as_ref());
                if h.phase != Phase::Active {
                    relay.set_enabled(false);
                }
            }
            match h.phase {
                Phase::NeedsEnrolment => enrol(&mut core, &h).await.map(|()| Duration::ZERO),
                Phase::Pending => poll(&mut core, &h).await.map(|()| timing.poll),
                Phase::Active => check_in(
                    &mut core,
                    &h,
                    &socket,
                    timing,
                    relay.as_deref(),
                    scan.as_deref(),
                    &stop,
                )
                .await
                .map(|()| Duration::ZERO),
                // An administrator has to act; look again now and then.
                Phase::Stopped => Ok(timing.poll * 10),
            }
        }
        .await;
        let wait = match outcome {
            Ok(wait) => {
                backoff = timing.backoff_min;
                wait
            }
            Err(e) => {
                tracing::warn!(error = %e, retry_in = ?backoff, "agent step failed");
                let wait = backoff;
                backoff = (backoff * 2).min(timing.backoff_max);
                wait
            }
        };
        if !wait.is_zero() && sleep_or_stop(jitter(wait), &stop).await {
            break;
        }
    }
    Ok(())
}

/// Opens the relay socket for the relay process when the config makes
/// this device a relay (ADR-138, sc-251). The relay forwards nothing until
/// the gateway says it may. A socket that can't be opened is tried again
/// on the next round.
fn start_relay(h: &Hello, stop: &CancellationToken) -> Option<Arc<RelayLink>> {
    let settings = h.relay.clone()?;
    let path = h.relay_socket.clone()?;
    let listener = match crate::transport::bind_relay(&path, h.relay_uid) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(socket = %path.display(), error = %e, "can't open the relay socket");
            return None;
        }
    };
    tracing::info!(socket = %path.display(), listen = %settings.listen, "waiting for the relay process");
    let link = RelayLink::new(settings, h.gateway.clone());
    tokio::spawn(crate::relay::serve_link(
        listener,
        link.clone(),
        stop.clone(),
    ));
    Some(link)
}

/// Opens the results socket for the scan process when the config has
/// `[discovery]` (ADR-158). Tried again on the next round if it can't be.
fn start_scan_link(
    h: &Hello,
    stop: &CancellationToken,
) -> Option<Arc<crate::scan::link::ScanLink>> {
    let d = h.discovery.as_ref()?;
    let listener = match crate::transport::bind_scan_results(&d.results_socket, d.scan_uid) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(socket = %d.results_socket.display(), error = %e, "can't open the results socket");
            return None;
        }
    };
    tracing::info!(socket = %d.results_socket.display(), "waiting for the scan process");
    let link = crate::scan::link::ScanLink::new();
    tokio::spawn(crate::scan::link::serve(
        listener,
        link.clone(),
        stop.clone(),
    ));
    Some(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_go_relays_then_proxy_then_system_then_direct() {
        let sys = |a: &str| Proxy {
            address: a.into(),
            authorization: None,
            system: true,
        };
        let mine = Proxy {
            address: "proxy:3128".into(),
            authorization: Some("Basic dTpw".into()),
            system: false,
        };
        let names = |r: &[Route]| r.iter().map(ToString::to_string).collect::<Vec<_>>();
        let all = routes(
            vec!["r1:8445".into(), "r2:8445".into()],
            &[],
            Some(mine.clone()),
            vec![sys("PROXY:3128"), sys("env:8080")],
            true,
        );
        assert_eq!(
            names(&all),
            [
                "relay r1:8445",
                "relay r2:8445",
                "proxy proxy:3128",
                "system proxy env:8080",
                "direct"
            ]
        );
        // The configured proxy keeps its credentials.
        assert_eq!(all[2], Route::Proxy(mine));
        assert_eq!(
            names(&routes(vec![], &[], None, vec![sys("env:8080")], false)),
            ["system proxy env:8080"]
        );
        // Nothing else to try: direct, whatever the config says.
        assert_eq!(names(&routes(vec![], &[], None, vec![], false)), ["direct"]);
    }

    #[test]
    fn pushed_relays_come_after_the_configs_own() {
        let names = |r: &[Route]| r.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            names(&routes(
                vec!["a:1".into()],
                &["B:2".into(), "A:1".into()],
                Some(Proxy {
                    address: "p:3".into(),
                    authorization: None,
                    system: false,
                }),
                vec![],
                true
            )),
            ["relay a:1", "relay B:2", "proxy p:3", "direct"]
        );
        assert_eq!(
            names(&routes(vec![], &["b:2".into()], None, vec![], false)),
            ["relay b:2"]
        );
        assert_eq!(names(&routes(vec![], &[], None, vec![], false)), ["direct"]);
    }
}
