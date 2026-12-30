//! Connections through Huxley Agents: databases (ADR-151) and GraphQL APIs
//! (ADR-162).
//!
//! A connection with `via: agent:<device>` or `via: site:<site>` reaches
//! its server through a tunnel the agent opens on its LAN. The engine
//! keeps its drivers and the credentials; the agent only copies bytes,
//! and the server's TLS runs inside the tunnel.
//!
//! Before a tunnel opens, the engine checks the device (active, tunnels on
//! in Huxley, its organization the step's or above it, holding a control
//! stream), signs a `tunnel v1` request with the provider's dispatch key
//! for that device, step organization and target, and asks the gateway
//! replica holding the device's control stream. The gateway and the agent
//! check the request again; the agent checks its allowlists.
//!
//! A site's devices are tried newest heartbeat first; a device that's
//! offline, switched off, busy or refuses the target is skipped for the
//! next. The last failure is the step's.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use huxley_agent_gateway::tunnels::{BrokerClient, Ended, OpenFailure};
use huxley_agent_proto::tunnels::{Code, TunnelRequest};
use huxley_core::{RequestContext, Via as Actor};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::database::Via;
use serde_json::{Value as Json, json};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};
use uuid::Uuid;

use super::Target;
use crate::Engine;
use crate::walk::error;

/// The longest tunnel setup may take: checks, signing, the broker, the
/// agent's checks and its LAN connection.
pub(crate) const SETUP_TIMEOUT: Duration = Duration::from_secs(15);
/// Tunnels open at once through one device, across this server, so one
/// busy workflow can't take a site's capacity.
pub(crate) const PER_DEVICE: usize = 16;
/// How long the broker client (and its certificate from the agent CA) is
/// used before it's made again from the CAs as they are then.
const CLIENT_TTL: Duration = Duration::from_hours(12);

/// The broker client, and when it was made.
type HeldClient = Arc<tokio::sync::Mutex<Option<(Instant, Arc<BrokerClient>)>>>;

/// The engine's tunnels: the broker client and open tunnels per device.
#[derive(Default, Clone)]
pub(crate) struct Routes {
    client: HeldClient,
    open: Arc<Mutex<HashMap<Uuid, usize>>>,
    /// HTTP clients for routed stores, each with its SOCKS5 proxy.
    pub(crate) http: super::seam::RoutedClients,
}

impl std::fmt::Debug for Routes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Routes").finish_non_exhaustive()
    }
}

/// A step failure of kind `route`.
pub(crate) fn route_error(code: Code, message: impl Into<String>) -> Json {
    let mut failure = error("route", message);
    failure["code"] = json!(code.as_str());
    failure
}

/// A tunnel's failure as the step's: refusals are `route`; what the
/// agent couldn't reach on its LAN is `connection`, as for direct ones.
fn failure_of(f: &OpenFailure, device: &str, target: &str) -> Json {
    let message = format!("through agent {device} to {target}: {}", f.message);
    match f.code {
        Code::Unreachable | Code::Dns => {
            let mut e = error("connection", message);
            e["code"] = json!(f.code.as_str());
            e
        }
        Code::Timeout => error("timeout", message),
        code => route_error(code, message),
    }
}

/// One counted tunnel through a device: the count goes down when it's
/// dropped.
struct Slot {
    open: Arc<Mutex<HashMap<Uuid, usize>>>,
    device: Uuid,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut open) = self.open.lock()
            && let Some(n) = open.get_mut(&self.device)
        {
            *n = n.saturating_sub(1);
            if *n == 0 {
                open.remove(&self.device);
            }
        }
    }
}

/// A byte stream to the database through a tunnel.
pub(crate) struct Tunnel {
    stream: DuplexStream,
    _slot: Slot,
    pub(crate) device_id: Uuid,
    /// Set once the target closed its side or the tunnel ended: a pooled
    /// connection over it is gone (sc-430).
    pub(crate) ended: Ended,
}

impl std::fmt::Debug for Tunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tunnel")
            .field("device", &self.device_id)
            .finish_non_exhaustive()
    }
}

impl AsyncRead for Tunnel {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Tunnel {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// A device a route may use, as the engine sees it.
#[derive(Debug, sqlx::FromRow)]
struct Candidate {
    id: Uuid,
    org_id: Uuid,
    provider_org_id: Uuid,
    status: String,
    hostname: String,
    /// Whether the device reported `[tunnels]`, and Huxley's switch.
    reported: bool,
    enabled: bool,
    /// The device's organization is the step's, or the device is shared
    /// with the step's organization (below its own).
    allowed: bool,
}

/// The target's route, from its connection's `via`.
pub(crate) fn via(target: &Target) -> Result<Option<Via>, Json> {
    Via::from_settings(&target.settings).map_err(|m| error("definition", format!("via: {m}")))
}

/// The run and step a tunnel is opened for (none for Test Connection).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct StepTag {
    pub(crate) run_id: Option<Uuid>,
    pub(crate) step_id: Option<String>,
}

impl StepTag {
    fn of(target: &Target) -> Self {
        Self {
            run_id: target.run_id,
            step_id: target.step_id.as_deref().and_then(signable_step),
        }
    }
}

/// A step ID as the tunnel request carries it: at most 200 bytes (cut at
/// a character), without control characters, which the gateway and the
/// device refuse.
fn signable_step(step: &str) -> Option<String> {
    let mut out = String::new();
    for c in step.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > 200 {
            break;
        }
        out.push(c);
    }
    (!out.is_empty()).then_some(out)
}

/// What a tunnel carries, for the audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carries {
    Database,
    Graphql,
}

impl Carries {
    fn as_str(self) -> &'static str {
        match self {
            Self::Database => "database",
            Self::Graphql => "graphql",
        }
    }
}

/// What a tunnel is opened for: the route, and the step's organization,
/// run, step and connection (in the signed request and the audit).
#[derive(Debug, Clone)]
pub(crate) struct Route {
    pub(crate) via: Via,
    pub(crate) for_org: Uuid,
    /// Shared with the clones a SOCKS proxy holds: a pooled client's
    /// proxy is retagged for each step that takes it ([`Route::retag`]).
    step: Arc<Mutex<StepTag>>,
    pub(crate) connection_id: Uuid,
    /// What the tunnels carry, for the audit.
    pub(crate) carries: Carries,
    /// The connection's TLS, for the audit: a database's mode (`verify`
    /// unless it opted in to less), or a GraphQL API's scheme (`https`
    /// unless it opted in to `http`).
    pub(crate) tls: &'static str,
    /// The connection opted out of TLS the engine verifies.
    pub(crate) unverified_tls: bool,
}

impl Route {
    /// The target's route, if it has one. A routed connection's TLS must
    /// verify the server, unless the connection opted out (checked when it
    /// was saved, and again here).
    pub(crate) fn of(target: &Target) -> Result<Option<Self>, Json> {
        use huxley_integrations::database::TlsMode;
        let Some(via) = via(target)? else {
            return Ok(None);
        };
        huxley_integrations::database::check_routed_tls(target.profile.tls, &target.settings)
            .map_err(|m| route_error(Code::BadRequest, m))?;
        Ok(Some(Self {
            via,
            for_org: target.for_org,
            step: Arc::new(Mutex::new(StepTag::of(target))),
            connection_id: target.connection_id,
            carries: Carries::Database,
            tls: match target.profile.tls {
                TlsMode::Verify => "verify",
                TlsMode::Require => "require",
                TlsMode::Disable => "disable",
            },
            unverified_tls: target.profile.tls != TlsMode::Verify,
        }))
    }

    /// A GraphQL API connection's route (ADR-162), for `run_id` and
    /// `step_id` when a step makes the call. `https` (or `wss`) is checked
    /// by the caller first; anything else got here by the connection's
    /// opt-out.
    pub(crate) fn graphql(
        via: Via,
        for_org: Uuid,
        connection_id: Uuid,
        tag: &StepTag,
        url: &reqwest::Url,
    ) -> Self {
        let secure = matches!(url.scheme(), "https" | "wss");
        Self {
            via,
            for_org,
            step: Arc::new(Mutex::new(StepTag {
                run_id: tag.run_id,
                step_id: tag.step_id.as_deref().and_then(signable_step),
            })),
            connection_id,
            carries: Carries::Graphql,
            tls: if secure { "https" } else { "http" },
            unverified_tls: !secure,
        }
    }

    /// The run and step tunnels along this route are for now.
    pub(crate) fn step(&self) -> StepTag {
        self.step.lock().map_or_default(|t| t.clone())
    }

    /// Tunnels opened from now on are for `target`'s run and step (a
    /// pooled client, taken by another step).
    pub(crate) fn retag(&self, target: &Target) {
        if let Ok(mut tag) = self.step.lock() {
            *tag = StepTag::of(target);
        }
    }
}

impl Engine {
    async fn broker_client(&self) -> Result<Arc<BrokerClient>, Json> {
        let routes = &self.databases.routes;
        let mut held = routes.client.lock().await;
        if let Some((at, client)) = held.as_ref()
            && at.elapsed() < CLIENT_TTL
        {
            return Ok(client.clone());
        }
        let offline = |m: String| route_error(Code::Offline, m);
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| offline(e.to_string()))?;
        let cas = huxley_agent_gateway::registry::cas(&mut tx, &self.crypto)
            .await
            .map_err(|e| offline(format!("the agent CA: {e}")))?;
        tx.commit().await.map_err(|e| offline(e.to_string()))?;
        let cas = Mutex::new(cas);
        let client = Arc::new(BrokerClient::new(move || {
            let cas = cas.lock().map_err(|_| "lock".to_owned())?;
            huxley_agent_gateway::tunnels::broker_client_config(&cas)
        }));
        *held = Some((Instant::now(), client.clone()));
        Ok(client)
    }

    /// The devices `via` may use, best first.
    async fn candidates(&self, via: Via, for_org: Uuid) -> Result<Vec<Candidate>, Json> {
        let select = "SELECT d.id, d.org_id, d.provider_org_id, d.status::text AS status, d.hostname, \
                    (t.device_id IS NOT NULL AND t.allows_any) AS reported, \
                    COALESCE(t.enabled, false) AS enabled, \
                    (d.org_id = $2 OR (EXISTS (SELECT 1 FROM agent_tunnel_shares sh \
                                                WHERE sh.device_id = d.id AND sh.org_id = $2) \
                                       AND huxley_org_within($2, d.org_id))) AS allowed \
               FROM agent_devices d LEFT JOIN agent_tunnels t ON t.device_id = d.id";
        let (sql, id) = match via {
            Via::Agent(id) => (format!("{select} WHERE d.id = $1"), id),
            Via::Site(id) => (
                format!(
                    "{select} WHERE d.asset_id IN (SELECT a.id FROM assets a WHERE a.site_id = $1) \
                      AND t.device_id IS NOT NULL \
                      ORDER BY d.last_seen_at DESC NULLS LAST, d.id"
                ),
                id,
            ),
        };
        let fail = |e: sqlx::Error| route_error(Code::Offline, e.to_string());
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| route_error(Code::Offline, e.to_string()))?;
        let found: Vec<Candidate> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(for_org)
            .fetch_all(&mut *tx)
            .await
            .map_err(fail)?;
        tx.commit().await.map_err(fail)?;
        if found.is_empty() {
            return Err(match via {
                Via::Agent(id) => route_error(Code::Offline, format!("no agent device {id}")),
                Via::Site(id) => route_error(
                    Code::Offline,
                    format!("site {id} has no agent devices with tunnels"),
                ),
            });
        }
        Ok(found)
    }

    /// The devices `route` may use now, best first: the checks made before
    /// each tunnel, without asking whether the device is connected. A
    /// pooled connection through a device that's no longer one of these
    /// isn't reused.
    pub(crate) async fn usable_devices(&self, route: &Route) -> Result<Vec<Uuid>, Json> {
        Ok(self
            .candidates(route.via, route.for_org)
            .await?
            .into_iter()
            .filter(|d| d.allowed && d.status == "active" && d.reported && d.enabled)
            .map(|d| d.id)
            .collect())
    }

    /// Opens a tunnel to `host:port` along `route`, within
    /// [`SETUP_TIMEOUT`].
    pub(crate) async fn open_tunnel(
        &self,
        route: &Route,
        host: &str,
        port: u16,
    ) -> Result<Tunnel, Json> {
        let endpoint = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        tokio::time::timeout(SETUP_TIMEOUT, self.open_inner(route, &endpoint))
            .await
            .unwrap_or_else(|_| {
                Err(error(
                    "timeout",
                    format!("opening a tunnel to {endpoint} took over 15 seconds"),
                ))
            })
    }

    async fn open_inner(&self, target: &Route, endpoint: &str) -> Result<Tunnel, Json> {
        let via = target.via;
        let candidates = self.candidates(via, target.for_org).await?;
        let mut last = None;
        for device in candidates {
            match self.open_on(target, &device, endpoint).await {
                Ok(tunnel) => return Ok(tunnel),
                Err(failure) => {
                    let route = failure["kind"] == "route";
                    last = Some(failure);
                    // A routing refusal on one of a site's devices: try the
                    // next. The agent's own LAN failures are the step's.
                    if !(route && matches!(via, Via::Site(_))) {
                        break;
                    }
                }
            }
        }
        Err(last.unwrap_or_else(|| route_error(Code::Offline, "no device to route through")))
    }

    #[allow(clippy::too_many_lines)] // each check, the request, the open and its audit
    async fn open_on(
        &self,
        target: &Route,
        device: &Candidate,
        endpoint: &str,
    ) -> Result<Tunnel, Json> {
        let name = device.hostname.as_str();
        if !device.allowed {
            return Err(route_error(
                Code::Forbidden,
                format!(
                    "agent {name} belongs to another organization: a step may only use its own organization's agents, or one shared with it"
                ),
            ));
        }
        if device.status != "active" {
            return Err(route_error(
                Code::Disabled,
                format!("agent {name} is {}", device.status),
            ));
        }
        if !device.reported {
            return Err(route_error(
                Code::Disabled,
                format!("agent {name} doesn't have tunnels turned on in its local config"),
            ));
        }
        if !device.enabled {
            return Err(route_error(
                Code::Disabled,
                format!("tunnels are switched off for agent {name} in Huxley"),
            ));
        }
        let slot = self.take_slot(device.id).ok_or_else(|| {
            route_error(
                Code::Busy,
                format!("agent {name} already has {PER_DEVICE} tunnels open from this server"),
            )
        })?;
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(|e| route_error(Code::Offline, e.to_string()))?;
        let replica = huxley_agent_gateway::tunnels::presence(&mut tx, device.id)
            .await
            .map_err(|e| route_error(Code::Offline, e.to_string()))?;
        let Some(replica) = replica else {
            tx.commit().await.ok();
            return Err(route_error(
                Code::Offline,
                format!("agent {name} isn't connected for tunnels"),
            ));
        };
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let tag = target.step();
        let request = TunnelRequest {
            v: 1,
            tunnel_id: Uuid::now_v7(),
            nonce: huxley_core::new_id().simple().to_string(),
            org_id: device.org_id,
            device_id: device.id,
            for_org_id: target.for_org,
            run_id: tag.run_id,
            step_id: tag.step_id.clone(),
            connection_id: target.connection_id,
            target: endpoint.to_owned(),
            not_before: now,
            expires_at: now + huxley_agent_proto::tunnels::MAX_VALIDITY_SECS,
        };
        let signed = huxley_agent_gateway::dispatch::sign_tunnel(
            &mut tx,
            &self.crypto,
            device.provider_org_id,
            &request,
        )
        .await
        .map_err(|e| route_error(Code::Disabled, format!("signing the tunnel request: {e}")))?;
        tx.commit()
            .await
            .map_err(|e| route_error(Code::Offline, e.to_string()))?;
        let client = self.broker_client().await?;
        let outcome = client.open(&replica, &signed).await;
        self.audit_open(target, device, &request, outcome.as_ref().err())
            .await;
        let opened = outcome.map_err(|f| failure_of(&f, name, endpoint))?;
        // Audit the close when it comes.
        let engine = self.clone();
        let (org, connection, tunnel_id, device_id, run_id, step_id) = (
            target.for_org,
            target.connection_id,
            request.tunnel_id,
            device.id,
            request.run_id,
            request.step_id.clone(),
        );
        let endpoint_owned = endpoint.to_owned();
        let carries = target.carries.as_str();
        let closed = opened.closed;
        tokio::spawn(async move {
            let Ok(closed) = closed.await else { return };
            engine
                .audit(
                    AuditRecord::new("tunnel.closed")
                        .org(org)
                        .target("connection", connection)
                        .details(json!({
                            "for": carries,
                            "tunnelId": tunnel_id,
                            "device": device_id,
                            "run": run_id,
                            "step": step_id,
                            "target": endpoint_owned,
                            "bytesIn": closed.bytes_in,
                            "bytesOut": closed.bytes_out,
                            "millis": closed.millis,
                        })),
                )
                .await;
        });
        Ok(Tunnel {
            stream: opened.stream,
            _slot: slot,
            device_id: device.id,
            ended: opened.ended,
        })
    }

    fn take_slot(&self, device: Uuid) -> Option<Slot> {
        let open = self.databases.routes.open.clone();
        let mut held = open.lock().ok()?;
        let n = held.entry(device).or_default();
        if *n >= PER_DEVICE {
            return None;
        }
        *n += 1;
        drop(held);
        Some(Slot { open, device })
    }

    async fn audit_open(
        &self,
        target: &Route,
        device: &Candidate,
        request: &TunnelRequest,
        refused: Option<&OpenFailure>,
    ) {
        self.audit(
            AuditRecord::new("tunnel.opened")
                .org(target.for_org)
                .target("connection", target.connection_id)
                .details(json!({
                    "for": target.carries.as_str(),
                    "tunnelId": request.tunnel_id,
                    "device": device.id,
                    "deviceName": device.hostname,
                    "run": request.run_id,
                    "step": request.step_id,
                    "target": request.target,
                    "tls": target.tls,
                    "unverifiedTlsOverTunnel": target.unverified_tls,
                    "outcome": refused.map_or("opened", |f| f.code.as_str()),
                    "message": refused.map(|f| f.message.clone()),
                })),
        )
        .await;
    }

    async fn audit(&self, record: AuditRecord<'_>) {
        let ctx = RequestContext::system(Actor::Workflow);
        let result = async {
            let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
            audit::record(&mut tx, &ctx, record).await?;
            tx.commit().await?;
            Ok::<_, huxley_db::DbError>(())
        }
        .await;
        if let Err(e) = result {
            tracing::warn!(error = %e, "couldn't audit a tunnel");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_are_route_failures_and_lan_failures_are_connection_ones() {
        let f = |code| OpenFailure {
            code,
            message: "m".into(),
        };
        for code in [
            Code::Offline,
            Code::Disabled,
            Code::NotAllowed,
            Code::Forbidden,
            Code::Busy,
        ] {
            let e = failure_of(&f(code), "sql-gw", "db:5432");
            assert_eq!(
                (e["kind"].as_str(), e["code"].as_str()),
                (Some("route"), Some(code.as_str()))
            );
        }
        assert_eq!(failure_of(&f(Code::Dns), "a", "b")["kind"], "connection");
        assert_eq!(
            failure_of(&f(Code::Unreachable), "a", "b")["kind"],
            "connection"
        );
        assert_eq!(failure_of(&f(Code::Timeout), "a", "b")["kind"], "timeout");
    }

    #[test]
    fn step_ids_are_cut_to_what_the_request_may_carry() {
        assert_eq!(signable_step("query"), Some("query".into()));
        assert_eq!(signable_step("a\nb\u{7}"), Some("ab".into()));
        assert_eq!(signable_step("\n"), None);
        let long = "é".repeat(150);
        let cut = signable_step(&long).unwrap();
        assert_eq!(cut.len(), 200);
        assert!(long.starts_with(&cut));
    }

    #[test]
    fn a_device_takes_at_most_its_share_of_tunnels() {
        let routes = Routes::default();
        let device = Uuid::now_v7();
        let take = || {
            let mut held = routes.open.lock().unwrap();
            let n = held.entry(device).or_default();
            (*n < PER_DEVICE).then(|| {
                *n += 1;
                Slot {
                    open: routes.open.clone(),
                    device,
                }
            })
        };
        let slots: Vec<Slot> = (0..PER_DEVICE).map_while(|_| take()).collect();
        assert_eq!(slots.len(), PER_DEVICE);
        assert!(take().is_none());
        drop(slots);
        assert!(routes.open.lock().unwrap().is_empty());
        assert!(take().is_some());
    }
}
