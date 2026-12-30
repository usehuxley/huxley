//! Tunnels through agents (ADR-151), on the gateway, and the Huxley
//! server's client for them.
//!
//! - An agent with `[tunnels]` keeps a **control stream** open
//!   (`TunnelControl`). The replica holding it records that in
//!   `agent_tunnel_presence`, so the server dials the right replica.
//! - The server opens a tunnel on the replica's internal **broker**
//!   listener ([`serve_broker`]): mutual TLS with a certificate only the
//!   server can get ([`crate::ca::BROKER_CLIENT_URI`]), and a `tunnel v1`
//!   request signed by the provider's dispatch key. The gateway has no
//!   dispatch key, so it can't open a tunnel by itself.
//! - The gateway checks the request (signature, device, organization,
//!   time, replay, the device's switch), passes it down the control
//!   stream, and pairs the agent's `Tunnel` call with the server's `Open`
//!   call by tunnel ID, only for the device the request names. Then it
//!   copies frames. The agent checks everything again, and the allowlists.
//!
//! Each tunnel is its own HTTP/2 stream on both hops, so HTTP/2's flow
//! control is the backpressure: nobody reads faster than the other side
//! takes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_agent_crypto::{PublicKey, Signed};
use huxley_agent_proto::proto::tunnel_broker_client::TunnelBrokerClient;
use huxley_agent_proto::proto::tunnel_broker_server::{TunnelBroker, TunnelBrokerServer};
use huxley_agent_proto::proto::{
    BrokerDown, BrokerUp, TunnelClose, TunnelControlUp, TunnelDown, TunnelOpen, TunnelOpened,
    TunnelRefused, TunnelUp, broker_down, broker_up, tunnel_down, tunnel_up,
};
use huxley_agent_proto::tunnels::{self, Code, TunnelRequest};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::{mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;
use tonic::{Request, Response, Status, Streaming};
use uuid::Uuid;

use crate::registry::{self, DeviceIdentity, RegistryResult};

/// How long the agent has to answer an open request (core check, DNS,
/// LAN connect), and the broker to hear the first message.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
/// Presence rows not refreshed for this long are stale (agents send a
/// keepalive every 30 seconds).
pub const PRESENCE_FRESH: Duration = Duration::from_secs(90);
/// How long a provider's dispatch keys are reused before reading the
/// policy again.
const KEYS_TTL: Duration = Duration::from_secs(30);
/// How often a control stream's keepalive refreshes its presence row at
/// most (agents send one every 30 seconds, but a chatty one can't make
/// the gateway write more).
const PRESENCE_EVERY: Duration = Duration::from_secs(20);
/// Open requests checked at once (each verifies a post-quantum
/// signature): more are refused as busy.
const VERIFYING: usize = 32;
/// How often open tunnels are checked against the devices' switches and
/// statuses, to close those switched off or revoked.
const SWEEP_EVERY: Duration = Duration::from_secs(5);
/// Nonces are kept this long past a request's expiry, so a clock stepping
/// back can't make a used one new again.
const NONCE_MARGIN_SECS: i64 = tunnels::SKEW_SECS + 120;

type OpenTx = mpsc::Sender<Result<TunnelOpen, Status>>;

struct Control {
    stream_id: Uuid,
    tx: OpenTx,
}

/// The agent's side of a tunnel, once its `Tunnel` call arrives.
struct AgentSide {
    first: tunnel_up::Msg,
    up: Streaming<TunnelUp>,
    down: mpsc::Sender<Result<TunnelDown, Status>>,
}

struct Pending {
    device_id: Uuid,
    tx: oneshot::Sender<AgentSide>,
}

/// One replica's tunnels: control streams, tunnels waiting for their
/// agent, and the request nonces it has seen.
pub struct Hub {
    db: PgPool,
    /// This replica's broker address, as the server dials it.
    replica: String,
    controls: Mutex<HashMap<Uuid, Control>>,
    pending: Mutex<HashMap<Uuid, Pending>>,
    nonces: Mutex<HashMap<String, i64>>,
    keys: Mutex<HashMap<Uuid, (Instant, Vec<PublicKey>)>>,
    /// Per device with open tunnels: cancelled to close them all (the
    /// device switched off or no longer active).
    /// Per device: the token, how many tunnels hold it, and which
    /// registration it is (so a tunnel closed by [`Self::close_device`]
    /// never releases a newer registration's count).
    closers: Mutex<HashMap<Uuid, Closer>>,
    registrations: std::sync::atomic::AtomicU64,
    verifying: Arc<tokio::sync::Semaphore>,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub")
            .field("replica", &self.replica)
            .finish_non_exhaustive()
    }
}

fn db_status(e: impl std::fmt::Display) -> Status {
    tracing::error!(error = %e, "agent gateway database (tunnels)");
    Status::unavailable("try again later")
}

/// A refusal: the code, a message, and the request when it was readable.
struct Refusal {
    code: Code,
    message: String,
}

fn refusal(code: Code, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

impl Hub {
    pub fn new(db: PgPool, replica: String) -> Arc<Self> {
        Arc::new(Self {
            db,
            replica,
            controls: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            nonces: Mutex::new(HashMap::new()),
            keys: Mutex::new(HashMap::new()),
            closers: Mutex::new(HashMap::new()),
            registrations: std::sync::atomic::AtomicU64::new(0),
            verifying: Arc::new(tokio::sync::Semaphore::new(VERIFYING)),
        })
    }

    /// The token that closes `device`'s open tunnels, counted while one
    /// is open ([`Self::release`] with the returned registration when it
    /// closes).
    fn closer(&self, device: Uuid) -> (CancellationToken, u64) {
        let Ok(mut closers) = self.closers.lock() else {
            return (CancellationToken::new(), u64::MAX);
        };
        let entry = closers.entry(device).or_insert_with(|| Closer {
            token: CancellationToken::new(),
            open: 0,
            registration: self
                .registrations
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        });
        entry.open += 1;
        (entry.token.clone(), entry.registration)
    }

    /// One tunnel of `registration` closed. A registration already closed
    /// by [`Self::close_device`] is gone: a newer one is left alone.
    fn release(&self, device: Uuid, registration: u64) {
        if let Ok(mut closers) = self.closers.lock()
            && let Some(entry) = closers.get_mut(&device)
            && entry.registration == registration
        {
            entry.open = entry.open.saturating_sub(1);
            if entry.open == 0 {
                closers.remove(&device);
            }
        }
    }

    /// Closes every open tunnel of `device` now.
    pub fn close_device(&self, device: Uuid) {
        if let Ok(mut closers) = self.closers.lock()
            && let Some(closer) = closers.remove(&device)
        {
            tracing::info!(%device, "closing the device's open tunnels");
            closer.token.cancel();
        }
    }

    /// Closes the open tunnels of devices switched off or no longer active,
    /// every few seconds until `stop`.
    pub async fn sweep(self: Arc<Self>, stop: CancellationToken) {
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(SWEEP_EVERY) => {}
            }
            let open: Vec<Uuid> = self
                .closers
                .lock()
                .map_or_else(|_| Vec::new(), |c| c.keys().copied().collect());
            if open.is_empty() {
                continue;
            }
            let closed: Result<Vec<Uuid>, String> = async {
                let mut tx = begin_scoped(&self.db, &OrgScope::System)
                    .await
                    .map_err(|e| e.to_string())?;
                let ids: Vec<Uuid> = sqlx::query_scalar(
                    "SELECT d.id FROM agent_devices d \
                       LEFT JOIN agent_tunnels t ON t.device_id = d.id \
                      WHERE d.id = ANY($1) AND (d.status <> 'active' OR t.enabled IS NOT TRUE) \
                     UNION SELECT u FROM unnest($1::uuid[]) u \
                      WHERE NOT EXISTS (SELECT 1 FROM agent_devices d WHERE d.id = u)",
                )
                .bind(&open)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
                tx.commit().await.map_err(|e| e.to_string())?;
                Ok(ids)
            }
            .await;
            match closed {
                Ok(ids) => ids.into_iter().for_each(|d| self.close_device(d)),
                Err(e) => tracing::warn!(error = %e, "couldn't check open tunnels' devices"),
            }
        }
    }

    /// Whether this replica holds a control stream for `device`.
    pub fn has_control(&self, device: Uuid) -> bool {
        self.controls
            .lock()
            .is_ok_and(|c| c.get(&device).is_some_and(|c| !c.tx.is_closed()))
    }

    async fn presence(
        &self,
        device: &DeviceIdentity,
        stream_id: Uuid,
        sql: &'static str,
    ) -> Result<(), Status> {
        let mut tx = begin_scoped(&self.db, &OrgScope::Orgs(vec![device.org_id]))
            .await
            .map_err(db_status)?;
        sqlx::query(sql)
            .bind(device.id)
            .bind(device.org_id)
            .bind(&self.replica)
            .bind(stream_id)
            .execute(&mut *tx)
            .await
            .map_err(db_status)?;
        tx.commit().await.map_err(db_status)
    }

    /// An agent's control stream: open requests go down it while the agent
    /// keeps sending keepalives up.
    pub async fn control(
        self: &Arc<Self>,
        device: DeviceIdentity,
        mut up: Streaming<TunnelControlUp>,
    ) -> Result<ReceiverStream<Result<TunnelOpen, Status>>, Status> {
        let stream_id = Uuid::now_v7();
        let (tx, rx) = mpsc::channel(16);
        self.presence(
            &device,
            stream_id,
            "INSERT INTO agent_tunnel_presence (device_id, org_id, replica, stream_id) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (device_id) DO UPDATE SET org_id = EXCLUDED.org_id, \
                 replica = EXCLUDED.replica, stream_id = EXCLUDED.stream_id, since = now(), \
                 seen_at = now()",
        )
        .await?;
        if let Ok(mut controls) = self.controls.lock() {
            controls.insert(device.id, Control { stream_id, tx });
        }
        tracing::info!(device = %device.id, "tunnel control stream open");
        let hub = self.clone();
        tokio::spawn(async move {
            // Keepalives refresh the presence row (at most every
            // PRESENCE_EVERY); the stream ending (or failing) removes it.
            let mut refreshed = Instant::now();
            while let Ok(Some(TunnelControlUp {})) = up.message().await {
                if refreshed.elapsed() < PRESENCE_EVERY {
                    continue;
                }
                refreshed = Instant::now();
                let _ = hub
                    .presence(
                        &device,
                        stream_id,
                        "UPDATE agent_tunnel_presence SET seen_at = now() \
                          WHERE device_id = $1 AND org_id = $2 AND replica = $3 AND stream_id = $4",
                    )
                    .await;
            }
            if let Ok(mut controls) = hub.controls.lock()
                && controls
                    .get(&device.id)
                    .is_some_and(|c| c.stream_id == stream_id)
            {
                controls.remove(&device.id);
            }
            let _ = hub
                .presence(
                    &device,
                    stream_id,
                    "DELETE FROM agent_tunnel_presence \
                      WHERE device_id = $1 AND org_id = $2 AND replica = $3 AND stream_id = $4",
                )
                .await;
            tracing::info!(device = %device.id, "tunnel control stream closed");
        });
        Ok(ReceiverStream::new(rx))
    }

    /// An agent's `Tunnel` call: paired with the broker call waiting for
    /// it, only if the tunnel was opened for this device.
    pub async fn agent_tunnel(
        &self,
        device: &DeviceIdentity,
        mut up: Streaming<TunnelUp>,
    ) -> Result<ReceiverStream<Result<TunnelDown, Status>>, Status> {
        let first = tokio::time::timeout(OPEN_TIMEOUT, up.message())
            .await
            .map_err(|_| Status::deadline_exceeded("no first message"))??
            .and_then(|m| m.msg)
            .ok_or_else(|| Status::invalid_argument("the first message names the tunnel"))?;
        let tunnel_id = match &first {
            tunnel_up::Msg::Opened(o) => &o.tunnel_id,
            tunnel_up::Msg::Refused(r) => &r.tunnel_id,
            _ => {
                return Err(Status::invalid_argument(
                    "the first message names the tunnel",
                ));
            }
        };
        let tunnel_id: Uuid = tunnel_id
            .parse()
            .map_err(|_| Status::invalid_argument("tunnel_id"))?;
        let pending = {
            let mut pending = self.pending.lock().map_err(|_| Status::internal("lock"))?;
            match pending.get(&tunnel_id) {
                Some(p) if p.device_id == device.id => pending.remove(&tunnel_id),
                // Another device's tunnel: it can't take it over.
                Some(_) => {
                    tracing::warn!(device = %device.id, %tunnel_id, "a device answered another device's tunnel");
                    return Err(Status::permission_denied("not this device's tunnel"));
                }
                None => None,
            }
        };
        let pending = pending.ok_or_else(|| Status::not_found("no such tunnel waiting"))?;
        let (down, rx) = mpsc::channel(2);
        pending
            .tx
            .send(AgentSide { first, up, down })
            .map_err(|_| Status::cancelled("the tunnel was given up"))?;
        Ok(ReceiverStream::new(rx))
    }

    /// The provider's live dispatch keys, from its newest policy.
    async fn dispatch_keys(
        &self,
        conn: &mut PgConnection,
        provider: Uuid,
    ) -> RegistryResult<Vec<PublicKey>> {
        if let Ok(keys) = self.keys.lock()
            && let Some((at, keys)) = keys.get(&provider)
            && at.elapsed() < KEYS_TTL
        {
            return Ok(keys.clone());
        }
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        // Verified against the registered root when it was uploaded.
        let keys: Vec<PublicKey> = crate::policy::latest_policy(conn, provider)
            .await?
            .and_then(|(_, signed)| signed.unverified_payload().ok())
            .and_then(|b| serde_json::from_slice::<huxley_agent_proto::policy::Policy>(&b).ok())
            .map_or_else(Vec::new, |p| {
                p.dispatch_keys_at(now).into_iter().cloned().collect()
            });
        if let Ok(mut cache) = self.keys.lock() {
            cache.insert(provider, (Instant::now(), keys.clone()));
        }
        Ok(keys)
    }

    /// The gateway's checks of an open request.
    async fn check_open(&self, signed: &Signed) -> Result<(TunnelRequest, Uuid), Refusal> {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        // Which device, unverified: only to find whose keys to check with.
        let claimed = signed
            .unverified_payload()
            .ok()
            .and_then(|b| serde_json::from_slice::<TunnelRequest>(&b).ok())
            .ok_or_else(|| refusal(Code::BadRequest, "the tunnel request is malformed"))?;
        let internal = |e: &dyn std::fmt::Display| {
            tracing::error!(error = %e, "tunnel check");
            refusal(Code::Offline, "the gateway can't check the request now")
        };
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        let device: Option<(Uuid, Option<Uuid>, String)> = sqlx::query_as(
            "SELECT org_id, provider_org_id, status::text FROM agent_devices WHERE id = $1",
        )
        .bind(claimed.device_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| internal(&e))?;
        let Some((org_id, Some(provider), status)) = device else {
            return Err(refusal(Code::Disabled, "no such device"));
        };
        let keys = self
            .dispatch_keys(&mut tx, provider)
            .await
            .map_err(|e| internal(&e))?;
        let key_refs: Vec<&PublicKey> = keys.iter().collect();
        let request = tunnels::check_signed(signed, &key_refs, now)
            .map_err(|e| refusal(e.code(), e.to_string()))?;
        if request.org_id != org_id {
            return Err(refusal(
                Code::Forbidden,
                "the request names another organization",
            ));
        }
        if status != "active" {
            return Err(refusal(Code::Disabled, format!("the device is {status}")));
        }
        // The device's own organization's steps, or those of an
        // organization below it the device is shared with.
        if request.for_org_id != org_id {
            // SECURITY DEFINER: the share is still to an organization below
            // the device's (the gateway reads neither table).
            let shared: bool = sqlx::query_scalar("SELECT huxley_tunnel_shared($1, $2)")
                .bind(request.device_id)
                .bind(request.for_org_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| internal(&e))?;
            if !shared {
                return Err(refusal(
                    Code::Forbidden,
                    "the device isn't shared with the step's organization",
                ));
            }
        }
        let enabled: Option<bool> =
            sqlx::query_scalar("SELECT enabled FROM agent_tunnels WHERE device_id = $1")
                .bind(request.device_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| internal(&e))?;
        tx.commit().await.map_err(|e| internal(&e))?;
        match enabled {
            Some(true) => {}
            Some(false) => {
                return Err(refusal(
                    Code::Disabled,
                    "tunnels are switched off for the device",
                ));
            }
            None => {
                return Err(refusal(
                    Code::Disabled,
                    "the device hasn't reported [tunnels] in its config",
                ));
            }
        }
        let mut nonces = self
            .nonces
            .lock()
            .map_err(|_| refusal(Code::Offline, "lock"))?;
        nonces.retain(|_, expires| *expires + NONCE_MARGIN_SECS > now);
        if nonces.contains_key(&request.nonce) {
            return Err(refusal(
                Code::BadRequest,
                "the tunnel request was already used (replay)",
            ));
        }
        nonces.insert(request.nonce.clone(), request.expires_at);
        drop(nonces);
        Ok((request, org_id))
    }

    async fn record(&self, org_id: Uuid, device: Uuid, kind: &str, detail: serde_json::Value) {
        let done = async {
            let mut tx = begin_scoped(&self.db, &OrgScope::System)
                .await
                .map_err(|e| e.to_string())?;
            registry::event(&mut tx, org_id, Some(device), kind, detail, None)
                .await
                .map_err(|e| e.to_string())?;
            tx.commit().await.map_err(|e| e.to_string())
        }
        .await;
        if let Err(e) = done {
            tracing::warn!(error = %e, "couldn't record a tunnel event");
        }
    }

    /// One broker call: check, ask the agent, then copy frames.
    #[allow(clippy::too_many_lines)] // the call's whole life, step by step
    async fn broker(
        self: Arc<Self>,
        mut up: Streaming<BrokerUp>,
        out: mpsc::Sender<Result<BrokerDown, Status>>,
    ) {
        let started = Instant::now();
        let refuse = |tunnel_id: Option<Uuid>, r: &Refusal| BrokerDown {
            msg: Some(broker_down::Msg::Refused(TunnelRefused {
                tunnel_id: tunnel_id.map_or_else(String::new, |t| t.to_string()),
                code: r.code.as_str().into(),
                message: r.message.clone(),
            })),
        };
        let Ok(Ok(Some(BrokerUp {
            msg: Some(broker_up::Msg::OpenJson(open_json)),
        }))) = tokio::time::timeout(OPEN_TIMEOUT, up.message()).await
        else {
            let _ = out
                .send(Ok(refuse(
                    None,
                    &refusal(Code::BadRequest, "the first message opens the tunnel"),
                )))
                .await;
            return;
        };
        let signed: Option<Signed> = (open_json.len() <= tunnels::MAX_REQUEST_BYTES * 2)
            .then(|| serde_json::from_slice(&open_json).ok())
            .flatten();
        let Some(signed) = signed else {
            let _ = out
                .send(Ok(refuse(
                    None,
                    &refusal(Code::BadRequest, "the tunnel request is malformed"),
                )))
                .await;
            return;
        };
        let Ok(verifying) = self.verifying.clone().try_acquire_owned() else {
            let _ = out
                .send(Ok(refuse(
                    None,
                    &refusal(
                        Code::Busy,
                        "the gateway is checking too many tunnel requests",
                    ),
                )))
                .await;
            return;
        };
        let checked = self.check_open(&signed).await;
        drop(verifying);
        let (request, org_id) = match checked {
            Ok(v) => v,
            Err(r) => {
                tracing::warn!(code = %r.code, reason = r.message, "tunnel refused at the gateway");
                let _ = out.send(Ok(refuse(None, &r))).await;
                return;
            }
        };
        let detail = |outcome: &str, message: &str, up: u64, down: u64| {
            json!({
                "tunnelId": request.tunnel_id, "target": request.target,
                "runId": request.run_id, "stepId": request.step_id,
                "connectionId": request.connection_id, "forOrgId": request.for_org_id,
                "outcome": outcome, "message": message,
                "bytesUp": up, "bytesDown": down,
                "millis": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            })
        };
        let side = match self.ask_agent(&request, open_json).await {
            Ok(side) => side,
            Err(r) => {
                self.record(
                    org_id,
                    request.device_id,
                    "agent.tunnel_refused",
                    detail(r.code.as_str(), &r.message, 0, 0),
                )
                .await;
                let _ = out.send(Ok(refuse(Some(request.tunnel_id), &r))).await;
                return;
            }
        };
        let AgentSide {
            first,
            up: agent_up,
            down,
        } = side;
        match first {
            tunnel_up::Msg::Opened(opened) => {
                let peer = opened.peer.chars().take(64).collect::<String>();
                if out
                    .send(Ok(BrokerDown {
                        msg: Some(broker_down::Msg::Opened(TunnelOpened {
                            tunnel_id: request.tunnel_id.to_string(),
                            peer,
                        })),
                    }))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            tunnel_up::Msg::Refused(r) => {
                let r = refusal(
                    Code::parse(&r.code),
                    r.message.chars().take(300).collect::<String>(),
                );
                self.record(
                    org_id,
                    request.device_id,
                    "agent.tunnel_refused",
                    detail(r.code.as_str(), &r.message, 0, 0),
                )
                .await;
                let _ = out.send(Ok(refuse(Some(request.tunnel_id), &r))).await;
                return;
            }
            _ => return,
        }
        let (closer, registration) = self.closer(request.device_id);
        let (sent_up, sent_down, why) = copy(up, agent_up, out, down, &closer).await;
        self.release(request.device_id, registration);
        self.record(
            org_id,
            request.device_id,
            "agent.tunnel_closed",
            detail("closed", why, sent_up, sent_down),
        )
        .await;
    }

    /// Sends the request down the device's control stream and waits for
    /// its agent to answer on a `Tunnel` call.
    async fn ask_agent(
        &self,
        request: &TunnelRequest,
        open_json: Vec<u8>,
    ) -> Result<AgentSide, Refusal> {
        let control = self
            .controls
            .lock()
            .ok()
            .and_then(|c| c.get(&request.device_id).map(|c| c.tx.clone()))
            .ok_or_else(|| {
                refusal(
                    Code::Offline,
                    "the device has no tunnel control stream here",
                )
            })?;
        let (tx, rx) = oneshot::channel();
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(
                request.tunnel_id,
                Pending {
                    device_id: request.device_id,
                    tx,
                },
            );
        }
        let forget = || {
            if let Ok(mut pending) = self.pending.lock() {
                pending.remove(&request.tunnel_id);
            }
        };
        // Never wait on a slow control stream: a full one is busy.
        match control.try_send(Ok(TunnelOpen {
            request_json: open_json,
        })) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                forget();
                return Err(refusal(
                    Code::Busy,
                    "the device has too many tunnel requests waiting",
                ));
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                forget();
                return Err(refusal(Code::Offline, "the device's control stream closed"));
            }
        }
        if let Ok(Ok(side)) = tokio::time::timeout(OPEN_TIMEOUT, rx).await {
            Ok(side)
        } else {
            forget();
            Err(refusal(Code::Timeout, "the device didn't answer in time"))
        }
    }
}

/// The struct behind [`Hub::closer`].
struct Closer {
    token: CancellationToken,
    open: usize,
    registration: u64,
}

/// How long the server's end of a tunnel, done with it, waits for the
/// gateway to end the call, so frames already queued reach it.
const LINGER: Duration = Duration::from_secs(5);

/// How long one side may refuse a frame before the tunnel is closed.
const SEND_STALL: Duration = Duration::from_secs(60);

/// Why [`bounded`] gave up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stalled {
    /// The receiver went away.
    Gone,
    /// The device was switched off or isn't active.
    Closed,
    /// The receiver took nothing for [`SEND_STALL`].
    Slow,
}

/// Sends `msg`, giving up when `closer` fires or the receiver stalls: a
/// side that stops reading never holds a tunnel past a switch-off.
async fn bounded<T>(
    tx: &mpsc::Sender<T>,
    msg: T,
    closer: &CancellationToken,
) -> Result<(), Stalled> {
    tokio::select! {
        () = closer.cancelled() => Err(Stalled::Closed),
        r = tokio::time::timeout(SEND_STALL, tx.send(msg)) => match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(Stalled::Gone),
            Err(_) => Err(Stalled::Slow),
        },
    }
}

/// Tells both sides a tunnel ended without waiting on either, and says
/// why (`gone` when the receiver went away).
fn switched_off(
    why: Stalled,
    to_agent: &mpsc::Sender<Result<TunnelDown, Status>>,
    to_server: &mpsc::Sender<Result<BrokerDown, Status>>,
    gone: &'static str,
) -> &'static str {
    let why = match why {
        Stalled::Gone => return gone,
        Stalled::Closed => "the device's tunnels were switched off or it isn't active",
        Stalled::Slow => "a side stopped reading",
    };
    let close = || TunnelClose { reason: why.into() };
    let _ = to_agent.try_send(Ok(TunnelDown {
        msg: Some(tunnel_down::Msg::Close(close())),
    }));
    let _ = to_server.try_send(Ok(BrokerDown {
        msg: Some(broker_down::Msg::Close(close())),
    }));
    why
}

/// Copies frames between the server's call and the agent's until both
/// have closed, or either ends. Returns bytes up (agent to server), down,
/// and why it ended.
///
/// A `Close` is a half-close (sc-423): that side sends nothing more, and
/// the other direction carries on, as a TCP connection's does after a FIN.
/// Once both have closed, returning ends both calls, after every frame
/// queued on them. A side whose stream ends without a `Close`, or whose
/// call goes away, aborts the tunnel: both calls end.
async fn copy(
    mut server: Streaming<BrokerUp>,
    mut agent: Streaming<TunnelUp>,
    to_server: mpsc::Sender<Result<BrokerDown, Status>>,
    to_agent: mpsc::Sender<Result<TunnelDown, Status>>,
    closer: &CancellationToken,
) -> (u64, u64, &'static str) {
    let (mut up, mut down) = (0u64, 0u64);
    // Whether each side may still send: cleared by its Close.
    let (mut from_server, mut from_agent) = (true, true);
    let mut first: Option<&'static str> = None;
    let why = loop {
        if !from_server && !from_agent {
            break first.unwrap_or("closed");
        }
        tokio::select! {
            () = closer.cancelled() => {
                break switched_off(Stalled::Closed, &to_agent, &to_server, "");
            }
            // A call reset by its client (after its own Close too) ends
            // the tunnel at once, not only at the next frame for it.
            () = to_agent.closed() => break "the agent's stream closed",
            () = to_server.closed() => break "the server's stream closed",
            m = server.message(), if from_server => match m {
                Ok(Some(BrokerUp { msg: Some(broker_up::Msg::Data(bytes)) })) => {
                    if bytes.len() > tunnels::MAX_FRAME {
                        break "a frame from the server was too large";
                    }
                    down += bytes.len() as u64;
                    if let Err(why) = bounded(&to_agent, Ok(TunnelDown { msg: Some(tunnel_down::Msg::Data(bytes)) }), closer).await {
                        break switched_off(why, &to_agent, &to_server, "the agent's stream closed");
                    }
                }
                Ok(Some(BrokerUp { msg: Some(broker_up::Msg::Close(c)) })) => {
                    if let Err(why) = bounded(&to_agent, Ok(TunnelDown { msg: Some(tunnel_down::Msg::Close(c)) }), closer).await {
                        break switched_off(why, &to_agent, &to_server, "the agent's stream closed");
                    }
                    from_server = false;
                    first.get_or_insert("the server closed the tunnel");
                }
                Ok(Some(_)) => break "the server sent something unexpected",
                // Ending the agent's call (by returning) tells it.
                Ok(None) | Err(_) => break "the server's stream ended",
            },
            m = agent.message(), if from_agent => match m {
                Ok(Some(TunnelUp { msg: Some(tunnel_up::Msg::Data(bytes)) })) => {
                    if bytes.len() > tunnels::MAX_FRAME {
                        break "a frame from the agent was too large";
                    }
                    up += bytes.len() as u64;
                    if let Err(why) = bounded(&to_server, Ok(BrokerDown { msg: Some(broker_down::Msg::Data(bytes)) }), closer).await {
                        break switched_off(why, &to_agent, &to_server, "the server's stream closed");
                    }
                }
                Ok(Some(TunnelUp { msg: Some(tunnel_up::Msg::Close(c)) })) => {
                    if let Err(why) = bounded(&to_server, Ok(BrokerDown { msg: Some(broker_down::Msg::Close(c)) }), closer).await {
                        break switched_off(why, &to_agent, &to_server, "the server's stream closed");
                    }
                    from_agent = false;
                    first.get_or_insert("the agent closed the tunnel");
                }
                Ok(Some(_)) => break "the agent sent something unexpected",
                Ok(None) | Err(_) => break "the agent's stream ended",
            },
        }
    };
    (up, down, why)
}

/// The newest signed tunnel allowlist's version for `org_id` (0: none).
pub async fn allowlist_version(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<u64> {
    let v: Option<i64> = sqlx::query_scalar(
        "SELECT version FROM agent_tunnel_allowlists WHERE org_id = $1 AND signed IS NOT NULL",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(v.and_then(|v| u64::try_from(v).ok()).unwrap_or(0))
}

/// The signed tunnel allowlist for `org_id`, if newer than `known`.
pub async fn allowlist_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    known: u64,
) -> RegistryResult<Option<(u64, Signed)>> {
    let row: Option<(i64, sqlx::types::Json<Signed>)> = sqlx::query_as(
        "SELECT version, signed FROM agent_tunnel_allowlists WHERE org_id = $1 AND signed IS NOT NULL",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(row
        .map(|(v, s)| (u64::try_from(v).unwrap_or(0), s.0))
        .filter(|(v, _)| *v > known))
}

// ---------------------------------------------------------------------------
// The broker listener

#[derive(Clone)]
struct Broker {
    hub: Arc<Hub>,
}

/// Whether the peer presented the server's broker client certificate.
fn is_server<T>(request: &Request<T>) -> bool {
    let Some(certs) = request.peer_certs() else {
        return false;
    };
    let Some(leaf) = certs.first() else {
        return false;
    };
    let Ok((_, cert)) = x509_parser::parse_x509_certificate(leaf.as_ref()) else {
        return false;
    };
    let uris: Vec<&str> = match cert.subject_alternative_name() {
        Ok(Some(san)) => san
            .value
            .general_names
            .iter()
            .filter_map(|n| match n {
                x509_parser::extensions::GeneralName::URI(u) => Some(*u),
                _ => None,
            })
            .collect(),
        _ => return false,
    };
    uris == [crate::ca::BROKER_CLIENT_URI]
}

#[tonic::async_trait]
impl TunnelBroker for Broker {
    type OpenStream = ReceiverStream<Result<BrokerDown, Status>>;

    async fn open(
        &self,
        request: Request<Streaming<BrokerUp>>,
    ) -> Result<Response<Self::OpenStream>, Status> {
        if !is_server(&request) {
            return Err(Status::permission_denied(
                "the tunnel broker is for the Huxley server only",
            ));
        }
        let (out, rx) = mpsc::channel(2);
        tokio::spawn(self.hub.clone().broker(request.into_inner(), out));
        Ok(Response::new(ReceiverStream::new(rx)))
    }
}

/// The broker's rustls configuration: a server certificate for `hosts`,
/// and a client certificate required (checked for the server's URI in
/// each call).
pub fn broker_server_config(
    cas: &registry::Cas,
    hosts: &[String],
) -> Result<Arc<rustls::ServerConfig>, registry::RegistryError> {
    use rustls::pki_types::PrivateKeyDer;
    use rustls::pki_types::pem::PemObject as _;
    let server = cas.server.issue_server(hosts)?;
    let provider = crate::tls::provider();
    let tls =
        |e: &dyn std::fmt::Display| registry::RegistryError::Invalid(format!("broker TLS: {e}"));
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(crate::tls::roots(&cas.bundle_pem).map_err(|e| tls(&e))?),
        provider.clone(),
    )
    .build()
    .map_err(|e| tls(&e))?;
    let key = PrivateKeyDer::from_pem_slice(server.key_pem.as_bytes()).map_err(|e| tls(&e))?;
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| tls(&e))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            crate::tls::certs(&server.cert_pem).map_err(|e| tls(&e))?,
            key,
        )
        .map_err(|e| tls(&e))?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(config))
}

/// Serves the broker on `listener` until `shutdown`.
pub async fn serve_broker(
    hub: Arc<Hub>,
    listener: tokio::net::TcpListener,
    config: tokio::sync::watch::Receiver<Arc<rustls::ServerConfig>>,
    shutdown: CancellationToken,
) -> Result<(), tonic::transport::Error> {
    tokio::spawn(hub.clone().sweep(shutdown.clone()));
    let (tx, rx) = mpsc::channel(64);
    let stop = shutdown.clone();
    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                () = stop.cancelled() => break,
                accepted = listener.accept() => accepted,
            };
            let Ok((stream, _)) = accepted else { continue };
            let acceptor = tokio_rustls::TlsAcceptor::from(config.borrow().clone());
            let tx = tx.clone();
            tokio::spawn(async move {
                if let Ok(Ok(tls)) =
                    tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await
                {
                    let _ = tx.send(tls).await;
                }
            });
        }
    });
    let incoming = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|s| (Ok::<_, std::io::Error>(s), rx))
    });
    tonic::transport::Server::builder()
        .add_service(
            TunnelBrokerServer::new(Broker { hub })
                .max_decoding_message_size(tunnels::MAX_REQUEST_BYTES * 2)
                .max_encoding_message_size(tunnels::MAX_REQUEST_BYTES * 2),
        )
        .serve_with_incoming_shutdown(incoming, shutdown.cancelled_owned())
        .await
}

// ---------------------------------------------------------------------------
// The server's side

/// Where a device's control stream is now: the replica's broker address,
/// if a replica refreshed it lately. Run with the server's role.
pub async fn presence(conn: &mut PgConnection, device_id: Uuid) -> RegistryResult<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT replica FROM agent_tunnel_presence WHERE device_id = $1 \
          AND seen_at > now() - make_interval(secs => $2)",
    )
    .bind(device_id)
    .bind(PRESENCE_FRESH.as_secs_f64())
    .fetch_optional(conn)
    .await?)
}

/// How a tunnel open failed, for the step's failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFailure {
    pub code: Code,
    pub message: String,
}

impl std::fmt::Display for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

/// What came of a tunnel once it closed: bytes each way and how long.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Closed {
    /// From the database (through the agent) to the server.
    pub bytes_in: u64,
    /// From the server to the database.
    pub bytes_out: u64,
    pub millis: u64,
}

/// Set once a tunnel's target has closed its side, or the tunnel has
/// ended (sc-430): a connection kept for later over it is gone, and a pool
/// should drop it rather than hand it out.
#[derive(Debug, Clone, Default)]
pub struct Ended(Arc<std::sync::atomic::AtomicBool>);

impl Ended {
    pub fn is_ended(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    fn set(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// An open tunnel: a byte stream to the target, the address the agent
/// connected to, whether it has ended, and what happened once it closes.
pub struct Opened {
    pub stream: tokio::io::DuplexStream,
    pub peer: String,
    pub ended: Ended,
    pub closed: oneshot::Receiver<Closed>,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

/// The server's TLS identity for the broker, and channels to replicas.
pub struct BrokerClient {
    tls: Mutex<Option<(Instant, Arc<rustls::ClientConfig>)>>,
    channels: tokio::sync::Mutex<HashMap<String, tonic::transport::Channel>>,
    /// Makes a fresh client configuration (the agent CA's bundle and a new
    /// broker client certificate).
    make: Box<dyn Fn() -> Result<Arc<rustls::ClientConfig>, String> + Send + Sync>,
}

impl std::fmt::Debug for BrokerClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrokerClient").finish_non_exhaustive()
    }
}

/// How long a broker client configuration is used before a fresh
/// certificate is made (well inside its 7 days).
const CLIENT_TLS_TTL: Duration = Duration::from_hours(24);

/// A client configuration for the broker from the agent CAs.
///
/// # Errors
/// A certificate that can't be made.
pub fn broker_client_config(cas: &registry::Cas) -> Result<Arc<rustls::ClientConfig>, String> {
    let identity = cas
        .issuer
        .issue_broker_client()
        .map_err(|e| e.to_string())?;
    crate::tls::client_config(
        &cas.bundle_pem,
        Some((&identity.cert_pem, &identity.key_pem)),
    )
    .map_err(|e| e.to_string())
}

impl BrokerClient {
    pub fn new(
        make: impl Fn() -> Result<Arc<rustls::ClientConfig>, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            tls: Mutex::new(None),
            channels: tokio::sync::Mutex::new(HashMap::new()),
            make: Box::new(make),
        }
    }

    fn tls(&self) -> Result<(bool, Arc<rustls::ClientConfig>), String> {
        let mut held = self.tls.lock().map_err(|_| "lock".to_owned())?;
        if let Some((at, config)) = held.as_ref()
            && at.elapsed() < CLIENT_TLS_TTL
        {
            return Ok((false, config.clone()));
        }
        let config = (self.make)()?;
        *held = Some((Instant::now(), config.clone()));
        Ok((true, config))
    }

    async fn channel(&self, replica: &str) -> Result<tonic::transport::Channel, OpenFailure> {
        let offline = |m: String| OpenFailure {
            code: Code::Offline,
            message: m,
        };
        let (fresh, tls) = self.tls().map_err(offline)?;
        let mut channels = self.channels.lock().await;
        if fresh {
            channels.clear();
        }
        if let Some(c) = channels.get(replica) {
            return Ok(c.clone());
        }
        let host = replica
            .rsplit_once(':')
            .map_or(replica, |(h, _)| h)
            .trim_start_matches('[')
            .trim_end_matches(']');
        let channel = huxley_agent_proto::client::channel(replica, host, tls)
            .await
            .map_err(|e| {
                offline(format!(
                    "can't reach the gateway's tunnel broker at {replica}: {e}"
                ))
            })?;
        channels.insert(replica.to_owned(), channel.clone());
        Ok(channel)
    }

    /// Opens a tunnel on `replica` with a signed request, within
    /// [`OPEN_TIMEOUT`] plus a little.
    ///
    /// # Errors
    /// The gateway's or the agent's refusal, or an unreachable broker.
    pub async fn open(&self, replica: &str, signed: &Signed) -> Result<Opened, OpenFailure> {
        let result = tokio::time::timeout(
            OPEN_TIMEOUT + Duration::from_secs(5),
            self.open_inner(replica, signed),
        )
        .await
        .unwrap_or_else(|_| {
            Err(OpenFailure {
                code: Code::Timeout,
                message: "opening the tunnel timed out".into(),
            })
        });
        if result.as_ref().is_err_and(|f| f.code == Code::Offline) {
            // A broken channel shouldn't stick.
            self.channels.lock().await.remove(replica);
        }
        result
    }

    async fn open_inner(&self, replica: &str, signed: &Signed) -> Result<Opened, OpenFailure> {
        let channel = self.channel(replica).await?;
        let mut client = TunnelBrokerClient::new(channel)
            .max_decoding_message_size(tunnels::MAX_REQUEST_BYTES * 2)
            .max_encoding_message_size(tunnels::MAX_REQUEST_BYTES * 2);
        let (tx, rx) = mpsc::channel::<BrokerUp>(2);
        let json = serde_json::to_vec(signed).map_err(|e| OpenFailure {
            code: Code::BadRequest,
            message: e.to_string(),
        })?;
        let _ = tx
            .send(BrokerUp {
                msg: Some(broker_up::Msg::OpenJson(json)),
            })
            .await;
        let offline = |e: Status| OpenFailure {
            code: Code::Offline,
            message: format!("the gateway's tunnel broker: {}", e.message()),
        };
        let mut down = client
            .open(ReceiverStream::new(rx))
            .await
            .map_err(offline)?
            .into_inner();
        let first = down.message().await.map_err(offline)?;
        let peer = match first.and_then(|m| m.msg) {
            Some(broker_down::Msg::Opened(o)) => o.peer,
            Some(broker_down::Msg::Refused(r)) => {
                return Err(OpenFailure {
                    code: Code::parse(&r.code),
                    message: r.message.chars().take(300).collect(),
                });
            }
            _ => {
                return Err(OpenFailure {
                    code: Code::Offline,
                    message: "the gateway ended the tunnel before it opened".into(),
                });
            }
        };
        let (ours, theirs) = tokio::io::duplex(2 * tunnels::MAX_FRAME);
        let (done, closed) = oneshot::channel();
        let ended = Ended::default();
        tokio::spawn(pump(theirs, tx, down, ended.clone(), done));
        Ok(Opened {
            stream: ours,
            peer,
            ended,
            closed,
        })
    }
}

/// Copies between the caller's end of the duplex and the broker call,
/// until the gateway ends the call.
///
/// The caller's EOF (a `shutdown`, or dropping its end) is a `Close` up
/// after every byte before it, and the target's answer still comes back
/// (sc-423). The target's `Close` is EOF on the caller's end, and closes
/// the caller's side too (sc-430): a target that closed takes nothing
/// more, and a pooled connection would otherwise hold the tunnel
/// half-closed until it's next used or dropped. The gateway ends the
/// call once both have closed; the call isn't dropped before, since
/// dropping it resets the stream and h2 drops the frames it hasn't
/// written yet.
async fn pump(
    stream: tokio::io::DuplexStream,
    tx: mpsc::Sender<BrokerUp>,
    mut down: Streaming<BrokerDown>,
    ended_flag: Ended,
    done: oneshot::Sender<Closed>,
) {
    let started = Instant::now();
    let (mut read, mut write) = tokio::io::split(stream);
    let mut buf = vec![0u8; tunnels::MAX_FRAME];
    let (mut bytes_in, mut bytes_out) = (0u64, 0u64);
    // `None` once the caller's EOF has gone up.
    let mut tx = Some(tx);
    // Whether the caller can still be written to: the target's Close, or
    // a caller that dropped its end, clears it.
    let mut writable = true;
    // The caller dropped its end: nothing more can reach it.
    let mut gone = false;
    let mut ended = false;
    loop {
        if gone && tx.is_none() {
            // Nothing can reach the caller, and it sends nothing more:
            // give the frames sent a moment to go, then end the call.
            break;
        }
        tokio::select! {
            n = read.read(&mut buf), if tx.is_some() => {
                let Some(up) = tx.as_ref() else { continue };
                match n {
                    Ok(0) | Err(_) => {
                        let _ = up.send(BrokerUp { msg: Some(broker_up::Msg::Close(TunnelClose {
                            reason: "closed by Huxley".into(),
                        })) }).await;
                        // Ends the request stream after the Close.
                        tx = None;
                    }
                    Ok(n) => {
                        bytes_out += n as u64;
                        if up.send(BrokerUp { msg: Some(broker_up::Msg::Data(buf[..n].to_vec())) }).await.is_err() {
                            break;
                        }
                    }
                }
            },
            m = down.message() => match m {
                Ok(Some(BrokerDown { msg: Some(broker_down::Msg::Data(bytes)) })) => {
                    if bytes.len() > tunnels::MAX_FRAME {
                        break;
                    }
                    bytes_in += bytes.len() as u64;
                    if writable && write.write_all(&bytes).await.is_err() {
                        writable = false;
                        gone = true;
                    }
                }
                Ok(Some(BrokerDown { msg: Some(broker_down::Msg::Close(_)) })) => {
                    ended_flag.set();
                    if writable {
                        writable = false;
                        let _ = write.shutdown().await;
                    }
                    // Bytes the caller writes from now on have nowhere to
                    // go, as on a TCP connection the peer closed.
                    if let Some(up) = tx.take() {
                        let _ = up.send(BrokerUp { msg: Some(broker_up::Msg::Close(TunnelClose {
                            reason: "the target closed the connection".into(),
                        })) }).await;
                    }
                }
                Ok(Some(_)) => break,
                Ok(None) | Err(_) => {
                    ended = true;
                    break;
                }
            },
        }
    }
    ended_flag.set();
    drop(tx);
    let _ = write.shutdown().await;
    // The caller's reads end and its writes fail from now on.
    drop((read, write));
    if !ended {
        let _ = tokio::time::timeout(LINGER, async {
            while let Ok(Some(_)) = down.message().await {}
        })
        .await;
    }
    let _ = done.send(Closed {
        bytes_in,
        bytes_out,
        millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> Arc<Hub> {
        // Never connects: the closers don't touch the database.
        Hub::new(
            PgPool::connect_lazy("postgres://nobody@127.0.0.1:1/none").unwrap(),
            "test".into(),
        )
    }

    #[tokio::test]
    async fn a_closed_registration_never_releases_a_newer_one() {
        let hub = hub();
        let device = Uuid::now_v7();
        let (old, old_reg) = hub.closer(device);
        hub.close_device(device);
        assert!(old.is_cancelled());
        // A tunnel opened after the switch-off, then the old one's release.
        let (new, new_reg) = hub.closer(device);
        assert_ne!(old_reg, new_reg);
        hub.release(device, old_reg);
        assert!(
            hub.closers.lock().unwrap().contains_key(&device),
            "the newer registration is still counted"
        );
        // So closing the device again still reaches the newer tunnel.
        hub.close_device(device);
        assert!(new.is_cancelled());
        // And its own release, once closed, is a no-op.
        hub.release(device, new_reg);
        assert!(hub.closers.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn releases_count_down_one_registration() {
        let hub = hub();
        let device = Uuid::now_v7();
        let (_, a) = hub.closer(device);
        let (_, b) = hub.closer(device);
        assert_eq!(a, b);
        hub.release(device, a);
        assert!(hub.closers.lock().unwrap().contains_key(&device));
        hub.release(device, b);
        assert!(hub.closers.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_send_to_a_side_that_stopped_reading_ends_on_switch_off() {
        let (tx, _rx) = mpsc::channel::<u8>(1);
        tx.send(0).await.unwrap(); // full, and never read
        let closer = CancellationToken::new();
        let stop = closer.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            stop.cancel();
        });
        let r = tokio::time::timeout(Duration::from_secs(5), bounded(&tx, 1, &closer)).await;
        assert_eq!(r, Ok(Err(Stalled::Closed)));
    }
}
