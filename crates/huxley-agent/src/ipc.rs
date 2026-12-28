//! The local channel between the network process and the core: a Unix
//! socket, length-prefixed JSON frames. The core checks the peer's uid and
//! trusts nothing the network process says (§6.10.4.2): it only answers
//! questions and records what it's told, after checking it.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use uuid::Uuid;

/// Largest frame either side accepts.
pub const MAX_FRAME: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// What phase the device is in, and how to reach the gateway.
    Hello,
    /// The enrolment request to send (the core builds it).
    EnrollRequest,
    /// The gateway accepted the enrolment.
    Enrolled {
        device_id: Uuid,
        poll_secret: String,
        status: String,
    },
    /// What to poll the enrolment with.
    PollInfo,
    /// A certificate from the gateway; the core checks it before storing.
    Certificate {
        cert_pem: String,
        ca_pem: String,
        org_id: Option<Uuid>,
    },
    /// The gateway reported a status (pending, quarantined, revoked) or
    /// refused the device.
    StatusChanged { status: String },
    /// A CSR for the same identity key, to renew the certificate.
    RenewCsr,
    /// Sign a TLS 1.3 client `CertificateVerify` (and nothing else).
    Sign { message: String },
    /// What to report in a heartbeat.
    HeartbeatInfo,
    /// The device's inventory now.
    Inventory,
    /// A policy from the gateway; the core verifies it against its pinned
    /// root before keeping it.
    Policy { signed_json: String },
    /// A task from the gateway (`huxley_agent_proto::task::Task` as JSON);
    /// the core checks it against the policy before anything else.
    Task { task_json: String },
    /// The oldest report about a task still to send to the gateway.
    NextReport,
    /// That report reached the gateway (or the gateway refused it for
    /// good): drop it.
    ReportDelivered { task_id: Uuid, status: String },
    /// What to ask the gateway for updates with.
    UpdateCheck,
    /// The gateway's update metadata (signed objects as JSON) and the
    /// release it suggests; the core checks all of it.
    UpdateMetadata {
        roots: Vec<String>,
        timestamp: String,
        snapshot: String,
        targets: String,
        target: String,
    },
    /// The relay list Huxley pushed in a heartbeat answer (sc-249), to keep
    /// in place of the last one. Empty: none.
    PushedRelays { relays: Vec<String> },
    /// A piece of the release being downloaded (base64url).
    UpdateChunk {
        target: String,
        offset: u64,
        data: String,
    },
    /// A tunnel open request from the gateway (a signed `tunnel v1` as
    /// JSON, ADR-151). The core checks it before the network process does
    /// anything with it, and records it.
    TunnelOpen { request_json: String },
    /// How a tunnel the core allowed ended (or why the network process
    /// didn't open it), for the local log. Never any bytes.
    TunnelEnded {
        tunnel_id: Uuid,
        /// `closed`, or a refusal code (`not_allowed`, `dns`, …).
        outcome: String,
        #[serde(default)]
        peer: Option<String>,
        bytes_up: u64,
        bytes_down: u64,
        millis: u64,
        #[serde(default)]
        reason: String,
    },
    /// The client's tunnel allowlist Huxley pushed, signed by the org root:
    /// the core verifies it against its pinned root before keeping it.
    TunnelAllowlist { signed_json: String },
    /// The newest pushed allowlist version the gateway serves for this
    /// device's client (its heartbeat's): the core refuses older ones
    /// from then on, and tunnels until it holds one this new.
    TunnelAllowlistFloor { version: u64 },
    /// A discovery job from the gateway (ADR-158): the core verifies it,
    /// cuts its ranges down to the local config's, and hands it to the
    /// scan process. `secrets_json`: its SNMP credentials, sealed to this
    /// device's key for this scan, when it has any.
    ScanJob {
        job_json: String,
        #[serde(default)]
        secrets_json: Option<String>,
    },
}

const fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// No enrolment yet: enrol with the token from the config.
    NeedsEnrolment,
    /// Enrolled, waiting for approval: poll.
    Pending,
    /// Has a certificate: check in.
    Active,
    /// Quarantined, revoked or refused: wait for an administrator.
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::large_enum_variant)] // one answer per IPC call, never stored
pub enum Response {
    Hello {
        phase: Phase,
        gateway: String,
        server_name: String,
        ca_pem: String,
        cert_pem: Option<String>,
        cert_expires_at: Option<i64>,
        /// The policy version held (none yet: 0).
        policy_version: u64,
        /// The device's ID, once it has enrolled.
        #[serde(default)]
        device_id: Option<Uuid>,
        /// Relays to try, in order (ADR-138): the config's own.
        #[serde(default)]
        relays: Vec<String>,
        /// Then the ones Huxley pushed (sc-249), unless the config says
        /// `pushed_relays = false` (then empty).
        #[serde(default)]
        pushed_relays: Vec<String>,
        /// An HTTP `CONNECT` proxy to try after them.
        #[serde(default)]
        proxy: Option<String>,
        /// The `Proxy-Authorization` value for `proxy` (sc-248).
        #[serde(default)]
        proxy_authorization: Option<String>,
        /// The username and password for `proxy`, for Negotiate and NTLM
        /// through SSPI (sc-288, Windows only; Basic uses the value above).
        #[serde(default)]
        proxy_credentials: Option<crate::config::ProxyCredentials>,
        /// Whether to answer `proxy`'s Negotiate and NTLM challenges.
        #[serde(default = "yes")]
        proxy_negotiate: bool,
        /// Whether to look for a system proxy after `proxy`.
        #[serde(default = "yes")]
        system_proxy: bool,
        /// A PAC file to evaluate (Windows).
        #[serde(default)]
        proxy_pac: Option<String>,
        /// Ask WPAD for a PAC file (Windows).
        #[serde(default)]
        proxy_auto_detect: bool,
        /// Whether to try the gateway directly last.
        #[serde(default = "yes")]
        direct: bool,
        /// Set when this device relays for others.
        #[serde(default)]
        relay: Option<crate::config::RelaySettings>,
        /// Where to listen for the relay process, when this device is a
        /// relay (sc-251).
        #[serde(default)]
        relay_socket: Option<std::path::PathBuf>,
        /// The relay process's uid (Unix): the one other uid that may
        /// connect to it.
        #[serde(default)]
        relay_uid: Option<u32>,
        /// Set when the local config has `[tunnels]` (ADR-151).
        #[serde(default)]
        tunnels: Option<crate::config::TunnelSettings>,
        /// The pushed allowlist the core holds, when the config takes it.
        #[serde(default)]
        pushed_tunnels: Option<PushedTunnels>,
        /// Set when the local config has `[discovery]` (ADR-158).
        #[serde(default)]
        discovery: Option<DiscoveryHello>,
    },
    EnrollRequest {
        token: String,
        csr_pem: String,
        /// base64url.
        kem_public: String,
        hostname: String,
        os: String,
        os_version: String,
        arch: String,
        serial: String,
        hardware: std::collections::BTreeMap<String, String>,
        /// base64url of the TPM endorsement key's public part; empty
        /// without one.
        #[serde(default)]
        tpm_ek: String,
        agent_version: String,
        ceiling: String,
        suites: Vec<String>,
    },
    PollInfo {
        device_id: Uuid,
        poll_secret: String,
    },
    RenewCsr {
        csr_pem: String,
    },
    /// base64url DER ECDSA signature.
    Signature {
        signature: String,
    },
    HeartbeatInfo {
        agent_version: String,
        ceiling: String,
        hostname: String,
        os_version: String,
        suites: Vec<String>,
    },
    Inventory {
        /// The inventory as JSON.
        json: String,
        /// base64url SHA-384 of `json`, to tell when it changed.
        hash: String,
    },
    Ok,
    Error {
        message: String,
    },
    /// The task passed every check (§6.10.3.4).
    TaskAccepted {
        task_id: Uuid,
    },
    /// The task was refused, and why (reported to the server).
    TaskRejected {
        task_id: Option<Uuid>,
        reason: String,
    },
    Report {
        report: Option<TaskReport>,
    },
    UpdateCheck {
        /// False without an update root pinned: don't ask.
        enabled: bool,
        root_version: u64,
        platform: String,
        agent_version: String,
    },
    /// Fetch this release from `offset`.
    UpdateFetch {
        target: String,
        offset: u64,
    },
    /// The release is verified and queued for installing.
    UpdateReady {
        version: String,
    },
    /// The tunnel request passed the core's checks: connect, if the
    /// allowlists allow the target.
    TunnelVerified {
        tunnel_id: Uuid,
        target: String,
    },
    /// The tunnel request was refused, and why.
    TunnelRefused {
        tunnel_id: Option<Uuid>,
        /// A `huxley_agent_proto::tunnels::Code`.
        code: String,
        reason: String,
    },
    /// The discovery job passed the core's checks and waits for the scan
    /// process; `refused_ranges` are the parts the local config doesn't
    /// allow (never probed).
    ScanAccepted {
        scan_id: Uuid,
        refused_ranges: Vec<String>,
    },
    /// The discovery job was refused, and why.
    ScanRefused {
        scan_id: Option<Uuid>,
        reason: String,
    },
}

/// What the network process needs to know about `[discovery]`: its size,
/// never the networks themselves (they're the scan process's and the
/// core's), and where the scan process reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryHello {
    pub allow_count: u32,
    pub exclude_count: u32,
    pub max_hosts: u32,
    pub max_rate_pps: u32,
    /// `[discovery] snmp`: `false` means never send SNMP.
    #[serde(default)]
    pub snmp: bool,
    /// Where to listen for the scan process.
    pub results_socket: std::path::PathBuf,
    /// The scan process's uid (Unix): the one other uid that may connect.
    pub scan_uid: Option<u32>,
}

/// From the scan process to the core, over the scan socket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScanRequest {
    /// Where to send results, and whether discovery is on.
    Hello,
    /// The next verified job (waits a while for one).
    Next,
    /// A job ended, for the local audit log.
    Finished {
        scan_id: Uuid,
        status: String,
        hosts: u32,
        probes: u64,
        #[serde(default)]
        notes: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScanResponse {
    Hello {
        results_socket: std::path::PathBuf,
        /// The network process's uid (Unix): the results socket must be its.
        net_uid: Option<u32>,
    },
    Job {
        job: Box<ScanJob>,
    },
    /// Nothing to scan now; ask again.
    Idle,
    Ok,
    Error {
        message: String,
    },
}

/// A job as the core verified it: the networks the local config allows,
/// and the limits (the job's, never above the local config's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanJob {
    pub scan_id: Uuid,
    /// The job's ranges cut down to the local config's.
    pub nets: Vec<String>,
    pub refused_ranges: Vec<String>,
    pub allow_public: bool,
    pub methods: Vec<String>,
    pub tcp_ports: Vec<u16>,
    pub http_head: bool,
    pub rate_pps: u32,
    pub max_duration_secs: u32,
    pub max_concurrency: u32,
    /// The job's SNMP credentials, opened by the core, in the job's
    /// order: for this scan only, never logged (their `Debug` leaves the
    /// community and keys out) and never in results.
    #[serde(default)]
    pub snmp: Vec<(String, huxley_agent_proto::scan::SnmpCredential)>,
    /// Which slot answered at an address before: tried first there.
    #[serde(default)]
    pub snmp_known: std::collections::BTreeMap<String, String>,
}

/// What the scan process can do, for the heartbeat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScannerStatus {
    /// Whether it can send ICMP echo (an unprivileged datagram socket).
    pub icmp: bool,
    /// Methods it can run.
    pub methods: Vec<String>,
    /// The scan it's running, if any.
    pub running: Option<Uuid>,
}

/// A scan's counters, as reported to the gateway.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanCounts {
    pub addresses: u32,
    pub probes: u64,
    pub hosts: u32,
    pub millis: u64,
    pub methods: Vec<String>,
    pub skipped: Vec<String>,
}

/// Something for the gateway from the scan process: a report or a piece
/// of results. The network process passes it on as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScanItem {
    Report {
        scan_id: Uuid,
        status: String,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        counts: ScanCounts,
    },
    Chunk {
        scan_id: Uuid,
        seq: u32,
        last: bool,
        json: String,
    },
}

/// From the scan process to the network process, over the results socket.
/// The network process trusts none of it: the gateway checks what it's
/// given, and the status goes into the heartbeat.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScanToNet {
    Status { status: ScannerStatus },
    Deliver { item: ScanItem },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum NetToScan {
    Ok,
    /// The gateway has it.
    Delivered,
    /// Couldn't pass it on now (no gateway connection): try again later.
    Retry {
        reason: String,
    },
    /// The gateway refused it for good: drop it.
    Refused {
        reason: String,
    },
}

/// The tunnel allowlist Huxley pushed, as the core verified it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PushedTunnels {
    pub version: u64,
    /// None: the pushed list was lifted (the local one alone applies).
    pub allow: Option<Vec<String>>,
    /// Organizations below this device's whose steps may use its tunnels.
    #[serde(default)]
    pub shares: Vec<Uuid>,
}

/// What happened to a task, for the gateway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskReport {
    pub task_id: Uuid,
    /// accepted, rejected, running, succeeded, failed or `timed_out`.
    pub status: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub output_truncated: bool,
}

/// A run the core has verified, for the exec process (over the exec
/// socket only: it carries the opened secrets).
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunJob {
    pub task_id: Uuid,
    /// `pwsh` or `python`.
    pub language: String,
    pub source: String,
    /// base64url SHA-384 the source must still have when it runs.
    pub source_sha384: String,
    pub parameters: serde_json::Value,
    /// The run's secrets as JSON, opened by the core (wiped on drop).
    pub secrets: Option<String>,
    pub timeout_secs: u32,
    pub output_bytes: u32,
    pub run_as: String,
}

impl Drop for RunJob {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        if let Some(s) = self.secrets.as_mut() {
            s.zeroize();
        }
    }
}

impl std::fmt::Debug for RunJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunJob")
            .field("task_id", &self.task_id)
            .field("language", &self.language)
            .finish_non_exhaustive()
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunOutcome {
    /// succeeded, failed or `timed_out`.
    pub status: String,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    /// Why it failed, when it didn't get to run or was stopped.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExecRequest {
    /// The next verified run (waits a while for one).
    NextRun,
    Started {
        task_id: Uuid,
    },
    Finished {
        task_id: Uuid,
        outcome: RunOutcome,
    },
    /// The installer was started (or couldn't be).
    Installing {
        version: String,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExecResponse {
    Run {
        job: Box<RunJob>,
    },
    /// Install a verified agent package.
    Install {
        path: std::path::PathBuf,
        format: String,
        version: String,
    },
    /// Nothing to run now; ask again.
    Idle,
    Ok,
    Error {
        message: String,
    },
}

/// The relay process's counters, sent to the network process (sc-251).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayCounters {
    /// Whether it's listening on the relay port.
    pub listening: bool,
    pub active: u32,
    pub accepted: u64,
    pub refused: u64,
}

/// From the relay process to the network process, over the relay socket.
/// The network process trusts none of it: counters go into the heartbeat,
/// nothing else.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RelayRequest {
    /// What to do now; carries the counters since the relay process started.
    Poll { counters: RelayCounters },
}

/// The network process's answer: what to listen on, where the gateway is,
/// and whether the gateway lets this device relay.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RelayResponse {
    State {
        settings: crate::config::RelaySettings,
        /// This device's gateway (`host:port`): the only place to forward to.
        gateway: String,
        device_id: Option<Uuid>,
        enabled: bool,
        /// The proxies to reach the gateway through, in order (sc-288):
        /// the network process's own, minus relays (relays don't chain).
        #[serde(default)]
        proxies: Vec<RelayProxy>,
        /// Whether to try the gateway directly after the proxies.
        #[serde(default = "yes")]
        direct: bool,
    },
}

/// A proxy the relay process connects to the gateway through (sc-288).
/// Debug never shows the credentials.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayProxy {
    /// `host:port`.
    pub address: String,
    /// The `Proxy-Authorization` value (HTTP Basic), if any.
    pub authorization: Option<String>,
    /// Whether to answer the proxy's Negotiate and NTLM challenges
    /// (sc-300): only for the proxy named in agent.toml, never one from
    /// the environment or the OS settings.
    #[serde(default)]
    pub negotiate: bool,
    /// The account for them (the config's `proxy_username`); without one,
    /// the relay process's own (on Windows, the computer account).
    #[serde(default)]
    pub credentials: Option<crate::config::ProxyCredentials>,
}

impl std::fmt::Debug for RelayProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayProxy")
            .field("address", &self.address)
            .field("authorization", &self.authorization.as_ref().map(|_| "…"))
            .field("negotiate", &self.negotiate)
            .field("credentials", &self.credentials)
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("frame too large")]
    TooLarge,
    #[error("bad frame: {0}")]
    Bad(#[from] serde_json::Error),
}

pub async fn read_frame<T: serde::de::DeserializeOwned>(
    stream: &mut (impl tokio::io::AsyncRead + Unpin),
) -> Result<T, IpcError> {
    let len = stream.read_u32().await? as usize;
    if len > MAX_FRAME {
        return Err(IpcError::TooLarge);
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

pub async fn write_frame<T: Serialize>(
    stream: &mut (impl tokio::io::AsyncWrite + Unpin),
    value: &T,
) -> Result<(), IpcError> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > MAX_FRAME {
        return Err(IpcError::TooLarge);
    }
    stream
        .write_u32(u32::try_from(bytes.len()).map_err(|_| IpcError::TooLarge)?)
        .await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

/// The blocking form, for the TLS signer (rustls signs synchronously).
pub fn call_blocking(
    stream: &mut crate::transport::BlockingStream,
    request: &Request,
) -> Result<Response, IpcError> {
    use std::io::{Read as _, Write as _};
    let bytes = serde_json::to_vec(request)?;
    stream.write_all(
        &u32::try_from(bytes.len())
            .map_err(|_| IpcError::TooLarge)?
            .to_be_bytes(),
    )?;
    stream.write_all(&bytes)?;
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(IpcError::TooLarge);
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

/// A connection to the core, for the network process.
#[derive(Debug)]
pub struct CoreClient {
    stream: crate::transport::Stream,
}

impl CoreClient {
    /// Connects, and checks the socket or pipe is the core's (sc-300).
    pub async fn connect(path: &std::path::Path) -> Result<Self, IpcError> {
        let stream = crate::transport::connect(path).await?;
        crate::transport::check_server_is_core(&stream)?;
        Ok(Self { stream })
    }

    pub async fn call(&mut self, request: &Request) -> Result<Response, IpcError> {
        write_frame(&mut self.stream, request).await?;
        read_frame(&mut self.stream).await
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip_and_oversized_ones_are_refused() {
        let (mut a, mut b) = tokio::net::UnixStream::pair().unwrap();
        write_frame(&mut a, &Request::Hello).await.unwrap();
        assert!(matches!(
            read_frame::<Request>(&mut b).await.unwrap(),
            Request::Hello
        ));
        a.write_u32(u32::try_from(MAX_FRAME + 1).unwrap())
            .await
            .unwrap();
        assert!(matches!(
            read_frame::<Request>(&mut b).await,
            Err(IpcError::TooLarge)
        ));
        let (mut a, mut b) = tokio::net::UnixStream::pair().unwrap();
        // Requests the core doesn't know (say, from a newer or hostile net) fail.
        write_frame(
            &mut a,
            &serde_json::json!({"type": "run_script", "script": "x"}),
        )
        .await
        .unwrap();
        assert!(read_frame::<Request>(&mut b).await.is_err());
    }
}
