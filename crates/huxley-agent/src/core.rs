//! `huxley-agent core`: the privileged half (§6.10.4.2). Runs as root or
//! SYSTEM with no network of its own ([`crate::sandbox`]). It holds the
//! keys and the state, builds what the network process sends, and checks
//! what it brings back. It never trusts the network process: a certificate
//! must chain to a pinned CA and carry this device's key and ID, and the
//! identity key signs nothing but TLS 1.3 client `CertificateVerify` messages.

use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::server::WebPkiClientVerifier;
use serde_json::json;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::audit::LocalLog;
use crate::config::{AgentConfig, Ceiling};
use crate::ipc::{self, Phase, Request, Response};
use crate::state::{State, Store};

/// The suites this agent supports (§6.10.3.8).
pub const SUITES: &[&str] = &[
    "ed25519+slh-dsa-sha2-256s",
    "p384+slh-dsa-sha2-256s",
    "ed25519+ml-dsa-87",
    "webauthn+ml-dsa-87",
    "x25519+ml-kem-1024",
];

/// The only thing the identity key signs: RFC 8446 §4.4.3, client side.
const CERTIFICATE_VERIFY_PREFIX: &[u8] = b"TLS 1.3, client CertificateVerify\0";

/// Where the core gets device facts: the real device, or a test's.
pub type FactSource = Box<dyn Fn() -> crate::facts::Facts + Send + Sync>;
/// Where the core gets the TPM endorsement key's public part (read once
/// per enrolment): the real device's, or a test's.
pub type EndorsementSource = Box<dyn Fn() -> Option<Vec<u8>> + Send + Sync>;
/// Where the core gets the inventory: the real device, or a test's.
pub type InventorySource =
    Box<dyn Fn(&str) -> huxley_agent_proto::inventory::Inventory + Send + Sync>;

pub struct Core {
    config: AgentConfig,
    /// The network process's uid: `net_uid`, or `net_user`'s.
    net_uid: Option<u32>,
    /// `net_user`'s primary group, which the core's socket belongs to.
    net_gid: Option<u32>,
    /// The relay process's uid (Unix), when this device is a relay: the
    /// network process lets it (and only it) connect to the relay socket.
    relay_uid: Option<u32>,
    /// The scan process's uid (Unix), when the config has `[discovery]`:
    /// the only one that may use the scan socket.
    scan_uid: Option<u32>,
    /// The local `[discovery]` range rules, checked when the config was read.
    scan_rules: Option<huxley_agent_proto::scan::LocalRules>,
    /// The verified job waiting for the scan process, and the one it runs.
    scans: std::sync::Mutex<Scans>,
    /// Wakes a scan process waiting for a job.
    scans_ready: tokio::sync::Notify,
    store: Store,
    identity: crate::identity::Identity,
    kem_public: Vec<u8>,
    state: Mutex<State>,
    log: Mutex<LocalLog>,
    facts: FactSource,
    endorsement: EndorsementSource,
    inventory: InventorySource,
    /// Wakes an exec process waiting for a run.
    runs_ready: tokio::sync::Notify,
    /// The release platform this device takes updates for, if any.
    platform: Option<String>,
    /// When each tunnel refusal (code and reason) was last written to the
    /// local log, and how many since went unwritten (one line each a minute).
    refusals_logged:
        std::sync::Mutex<std::collections::HashMap<String, (Option<std::time::Instant>, u64)>>,
}

/// Discovery jobs between the core and the scan process (ADR-158). Kept in
/// memory: a job the agent restarts during is timed out by the gateway.
#[derive(Debug, Default)]
struct Scans {
    waiting: Option<(crate::ipc::ScanJob, i64)>,
    running: Option<Uuid>,
}

/// How long the scan process's request for a job waits.
const SCAN_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// Reports kept at most (the oldest go first when the gateway is away for
/// long).
const MAX_REPORTS: usize = 1000;
/// How long the exec process's request for a run waits.
const RUN_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// Whether a message is a TLS 1.3 client `CertificateVerify` for a SHA-256 or
/// SHA-384 transcript.
fn is_certificate_verify(message: &[u8]) -> bool {
    let fixed = 64 + CERTIFICATE_VERIFY_PREFIX.len();
    message.len() > fixed
        && message[..64].iter().all(|&b| b == b' ')
        && &message[64..fixed] == CERTIFICATE_VERIFY_PREFIX
        && matches!(message.len() - fixed, 32 | 48)
}

fn report(task_id: Uuid, status: &str, reason: &str) -> ipc::TaskReport {
    ipc::TaskReport {
        task_id,
        status: status.into(),
        reason: reason.into(),
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        output_truncated: false,
    }
}

fn push_report(state: &mut State, r: ipc::TaskReport) {
    state.reports.push(r);
    if state.reports.len() > MAX_REPORTS {
        let extra = state.reports.len() - MAX_REPORTS;
        state.reports.drain(..extra);
    }
}

fn outcome_failed(reason: &str) -> ipc::RunOutcome {
    ipc::RunOutcome {
        status: "failed".into(),
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        truncated: false,
        reason: reason.into(),
    }
}

fn exec_error(e: impl std::fmt::Display) -> ipc::ExecResponse {
    ipc::ExecResponse::Error {
        message: e.to_string(),
    }
}

fn error(message: impl Into<String>) -> Response {
    Response::Error {
        message: message.into(),
    }
}

impl Core {
    pub fn open(config: AgentConfig) -> anyhow::Result<Self> {
        Self::open_with_hardware(config, &crate::identity::platform_hardware())
    }

    /// Opens the core with `hardware` as the place a new device's identity
    /// key goes, when there is one (tests use a stand-in).
    #[allow(clippy::similar_names)] // uid and gid
    pub fn open_with_hardware(
        config: AgentConfig,
        hardware: &crate::identity::Hardware,
    ) -> anyhow::Result<Self> {
        let store = Store::open(&config.state_dir)?;
        let mut state = store.load()?;
        let identity = crate::identity::open(&store, state.identity_backing, hardware)?;
        let public = URL_SAFE_NO_PAD.encode(identity.public_key());
        if state
            .identity_public
            .as_deref()
            .is_some_and(|known| known != public)
        {
            anyhow::bail!(
                "the identity key isn't the one this device enrolled with (was its TPM cleared?): uninstall the agent's state and enrol it again"
            );
        }
        state.identity_backing = Some(identity.backing());
        state.identity_public = Some(public);
        let kem_public = store.kem_key()?.public()?.to_bytes();
        if state.ca_pem.is_none() {
            state.ca_pem = Some(config.ca_pem.clone());
        }
        let mut log = LocalLog::open(&store.path("audit.log"))?;
        // Runs the exec process had when the agent stopped didn't finish.
        for task_id in std::mem::take(&mut state.in_flight) {
            push_report(
                &mut state,
                report(
                    task_id,
                    "failed",
                    "interrupted: the agent stopped while it ran",
                ),
            );
        }
        store.save(&state)?;
        log.append(
            "core.started",
            json!({
                "version": env!("CARGO_PKG_VERSION"),
                "ceiling": config.ceiling.as_str(),
                "ceilingDefaulted": config.ceiling_defaulted,
                "deviceId": state.device_id,
            }),
        )?;
        if config.ceiling_defaulted {
            tracing::warn!("ceiling missing or not recognised in the config: using inventory");
        }
        let ids = if cfg!(unix) {
            crate::config::ids_of(&config.net_user)
        } else {
            None
        };
        let net_uid = config.net_uid.or(ids.map(|(uid, _)| uid));
        let net_gid = ids.map(|(_, gid)| gid);
        let relay_uid = if cfg!(unix) && config.relay.is_some() {
            crate::config::ids_of(&config.relay_user).map(|(uid, _)| uid)
        } else {
            None
        };
        let scan_uid = if cfg!(unix) && config.discovery.is_some() {
            crate::config::ids_of(&config.scan_user).map(|(uid, _)| uid)
        } else {
            None
        };
        let scan_rules = config
            .discovery
            .as_ref()
            .map(crate::config::DiscoverySettings::rules)
            .transpose()
            .map_err(|e| anyhow::anyhow!("discovery: {e}"))?;
        if let Some(d) = &config.discovery {
            log.append(
                "discovery.configured",
                json!({
                    "allow": d.allow, "exclude": d.exclude, "maxHosts": d.max_hosts,
                    "maxRatePps": d.max_rate_pps, "allowPublic": d.allow_public,
                }),
            )?;
        }
        Ok(Self {
            net_uid,
            net_gid,
            relay_uid,
            scan_uid,
            scan_rules,
            scans: std::sync::Mutex::new(Scans::default()),
            scans_ready: tokio::sync::Notify::new(),
            config,
            store,
            identity,
            kem_public,
            state: Mutex::new(state),
            log: Mutex::new(log),
            facts: Box::new(crate::facts::collect),
            endorsement: Box::new(crate::identity::platform_endorsement_key),
            inventory: Box::new(crate::inventory::collect),
            runs_ready: tokio::sync::Notify::new(),
            refusals_logged: std::sync::Mutex::new(std::collections::HashMap::new()),
            platform: crate::update::platform(),
        })
    }

    /// Uses `facts` instead of the device's own (tests: several "devices" on
    /// one host would otherwise look like clones of each other). A device
    /// made up this way has no TPM endorsement key either, unless
    /// [`Self::with_endorsement_key`] gives it one.
    #[must_use]
    pub fn with_facts(mut self, facts: FactSource) -> Self {
        self.facts = facts;
        self.endorsement = Box::new(|| None);
        self
    }

    /// Uses `endorsement` instead of the device's TPM endorsement key.
    #[must_use]
    pub fn with_endorsement_key(mut self, endorsement: EndorsementSource) -> Self {
        self.endorsement = endorsement;
        self
    }

    /// Uses `inventory` instead of collecting the device's own (tests).
    #[must_use]
    pub fn with_inventory(mut self, inventory: InventorySource) -> Self {
        self.inventory = inventory;
        self
    }

    /// Takes updates for `platform` instead of this device's own (tests:
    /// the host may have no package manager the agent installs with).
    #[must_use]
    pub fn with_platform(mut self, platform: &str) -> Self {
        self.platform = Some(platform.to_owned());
        self
    }

    /// Appends to the local audit log. A change that's both logged and
    /// saved to `state.json` is logged first, with the state lock held,
    /// then saved (sc-411): whoever sees the change in `state.json`, by the
    /// core's lock or by reading the file, finds its line in the log too.
    /// A crash in between leaves a line for a change that wasn't kept,
    /// which Huxley sends again (or the agent redoes) after the restart;
    /// the other order could lose the line for a change that was kept.
    /// The lock order is state, then log.
    async fn record(&self, kind: &str, detail: serde_json::Value) {
        if let Err(e) = self.log.lock().await.append(kind, detail) {
            tracing::error!(error = %e, "couldn't write the local audit log");
        }
    }

    /// Saves `state` to `state.json`. If that fails, the state held goes
    /// back to `before`, a copy taken under the same lock before the
    /// change (sc-421): what the core holds in memory is always what it
    /// last saved, so a change that couldn't be kept isn't acted on, and
    /// isn't saved later by some other change's save either.
    fn save_or_undo(&self, state: &mut State, before: State) -> anyhow::Result<()> {
        let saved = self.store.save(state);
        if saved.is_err() {
            *state = before;
        }
        saved
    }

    fn phase(state: &State) -> Phase {
        match state.status.as_deref() {
            None => Phase::NeedsEnrolment,
            Some("active") if state.cert_pem.is_some() => Phase::Active,
            Some("pending" | "active") => Phase::Pending,
            Some(_) => Phase::Stopped,
        }
    }

    fn csr(&self) -> anyhow::Result<String> {
        Ok(rcgen::CertificateParams::default()
            .serialize_request(&self.identity)?
            .pem()?)
    }

    /// Checks a certificate from the gateway: it chains to a trusted CA,
    /// carries this device's identity key, and names this device.
    fn check_certificate(
        &self,
        state: &State,
        cert_pem: &str,
        ca_pem: &str,
    ) -> Result<(i64, Uuid), String> {
        let device = state.device_id.ok_or("not enrolled")?;
        let certs = huxley_agent_proto::tls::certs(cert_pem).map_err(|e| e.to_string())?;
        let leaf: &CertificateDer<'_> = certs.first().ok_or("no certificate")?;
        let roots = huxley_agent_proto::tls::roots(ca_pem).map_err(|e| e.to_string())?;
        let verifier = WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            huxley_agent_proto::tls::provider(),
        )
        .build()
        .map_err(|e| e.to_string())?;
        verifier
            .verify_client_cert(leaf, &certs[1..], UnixTime::now())
            .map_err(|e| format!("doesn't chain to a trusted CA: {e}"))?;
        let (_, parsed) = x509_parser::parse_x509_certificate(leaf).map_err(|e| e.to_string())?;
        if parsed.public_key().subject_public_key.data.as_ref() != self.identity.public_key() {
            return Err("isn't for this device's identity key".into());
        }
        let cn = parsed
            .subject()
            .iter_common_name()
            .next()
            .and_then(|c| c.as_str().ok());
        if cn != Some(device.to_string().as_str()) {
            return Err("names another device".into());
        }
        let org = parsed
            .subject_alternative_name()
            .ok()
            .flatten()
            .and_then(|san| {
                san.value.general_names.iter().find_map(|n| match n {
                    x509_parser::extensions::GeneralName::URI(u) => u
                        .strip_prefix("urn:huxley:agent:")
                        .and_then(|rest| rest.split_once(':'))
                        .filter(|(_, d)| *d == device.to_string())
                        .and_then(|(o, _)| o.parse::<Uuid>().ok()),
                    _ => None,
                })
            })
            .ok_or("doesn't bind this device to an organization")?;
        Ok((parsed.validity().not_after.timestamp(), org))
    }

    /// A new CA bundle is accepted only if it still holds a CA trusted now:
    /// rotations overlap (ADR-120), so a bundle sharing nothing with the
    /// pinned one isn't a rotation. Connections only decide who the agent
    /// talks to; envelopes and policy (A2) decide what runs.
    fn accept_bundle(current: &str, offered: &str) -> bool {
        let (Ok(now), Ok(new)) = (
            huxley_agent_proto::tls::certs(current),
            huxley_agent_proto::tls::certs(offered),
        ) else {
            return false;
        };
        !new.is_empty() && new.iter().any(|c| now.contains(c))
    }

    #[allow(clippy::too_many_lines)] // one arm per request
    pub async fn handle(&self, request: Request) -> Response {
        match request {
            Request::Hello => {
                let state = self.state.lock().await;
                Response::Hello {
                    phase: Self::phase(&state),
                    gateway: self.config.gateway.clone(),
                    server_name: self.config.server_name.clone(),
                    ca_pem: state.ca_pem.clone().unwrap_or_default(),
                    cert_pem: state.cert_pem.clone(),
                    cert_expires_at: state.cert_expires_at,
                    policy_version: state.policy_version.unwrap_or(0),
                    device_id: state.device_id,
                    relays: self.config.relays.clone(),
                    pushed_relays: if self.config.pushed_relays {
                        state.pushed_relays.clone()
                    } else {
                        Vec::new()
                    },
                    proxy: self.config.proxy.clone(),
                    proxy_authorization: self
                        .config
                        .proxy_credentials
                        .as_ref()
                        .map(|c| crate::proxy::basic(&c.username, &c.password)),
                    // For Negotiate and NTLM: SSPI on Windows, the
                    // agent's own NTLMv2 elsewhere (sc-300).
                    proxy_credentials: self.config.proxy_credentials.clone(),
                    proxy_negotiate: self.config.proxy_negotiate,
                    system_proxy: self.config.system_proxy,
                    proxy_pac: self.config.proxy_pac.clone(),
                    proxy_auto_detect: self.config.proxy_auto_detect,
                    direct: self.config.direct,
                    relay: self.config.relay.clone(),
                    relay_socket: self
                        .config
                        .relay
                        .as_ref()
                        .map(|_| self.config.relay_socket.clone()),
                    relay_uid: self.relay_uid,
                    tunnels: self.config.tunnels.clone(),
                    pushed_tunnels: state.pushed_tunnels.clone().filter(|_| {
                        self.config
                            .tunnels
                            .as_ref()
                            .is_some_and(|t| t.accept_pushed)
                    }),
                    discovery: self.config.discovery.as_ref().map(|d| ipc::DiscoveryHello {
                        allow_count: u32::try_from(d.allow.len()).unwrap_or(u32::MAX),
                        exclude_count: u32::try_from(d.exclude.len()).unwrap_or(u32::MAX),
                        max_hosts: d.max_hosts,
                        max_rate_pps: d.max_rate_pps,
                        snmp: d.snmp,
                        results_socket: self.config.scan_results_socket.clone(),
                        scan_uid: self.scan_uid,
                    }),
                }
            }
            Request::EnrollRequest => {
                if self.state.lock().await.status.is_some() {
                    return error("already enrolled");
                }
                let Some(token) = self.config.enrollment_token.clone() else {
                    return error("no enrollment_token in the config");
                };
                let csr_pem = match self.csr() {
                    Ok(c) => c,
                    Err(e) => return error(e.to_string()),
                };
                let facts = (self.facts)();
                let tpm_ek = (self.endorsement)().map_or_default(|ek| URL_SAFE_NO_PAD.encode(ek));
                Response::EnrollRequest {
                    token,
                    csr_pem,
                    kem_public: URL_SAFE_NO_PAD.encode(&self.kem_public),
                    hostname: facts.hostname,
                    os: facts.os,
                    os_version: facts.os_version,
                    arch: facts.arch,
                    serial: facts.serial,
                    hardware: facts.hardware,
                    tpm_ek,
                    agent_version: env!("CARGO_PKG_VERSION").to_owned(),
                    ceiling: self.config.ceiling.as_str().to_owned(),
                    suites: SUITES.iter().map(|s| (*s).to_owned()).collect(),
                }
            }
            Request::Enrolled {
                device_id,
                poll_secret,
                status,
            } => {
                let mut state = self.state.lock().await;
                let before = state.clone();
                if state.status.is_some() {
                    return error("already enrolled");
                }
                if !matches!(status.as_str(), "pending" | "active" | "quarantined") {
                    return error("unexpected status");
                }
                state.device_id = Some(device_id);
                state.poll_secret = Some(poll_secret);
                state.status = Some(status.clone());
                self.record(
                    "enrolment.sent",
                    json!({ "deviceId": device_id, "status": status }),
                )
                .await;
                if let Err(e) = self.save_or_undo(&mut state, before) {
                    return error(e.to_string());
                }
                drop(state);
                Response::Ok
            }
            Request::PollInfo => {
                let state = self.state.lock().await;
                match (state.device_id, state.poll_secret.clone()) {
                    (Some(device_id), Some(poll_secret)) => Response::PollInfo {
                        device_id,
                        poll_secret,
                    },
                    _ => error("nothing to poll"),
                }
            }
            Request::Certificate {
                cert_pem,
                ca_pem,
                org_id,
            } => {
                let mut state = self.state.lock().await;
                let before = state.clone();
                let current = state.ca_pem.clone().unwrap_or_default();
                // The certificate must chain to what's trusted now; a new
                // bundle only if it overlaps it.
                let checked = self.check_certificate(&state, &cert_pem, &current);
                let (expires, org) = match checked {
                    Ok(v) => v,
                    Err(why) => {
                        drop(state);
                        self.record("certificate.refused", json!({ "reason": why }))
                            .await;
                        return error(format!("certificate refused: {why}"));
                    }
                };
                if org_id.is_some_and(|o| o != org) {
                    return error("certificate refused: organization mismatch");
                }
                let bundle_changed = !ca_pem.is_empty() && ca_pem != current;
                if bundle_changed && Self::accept_bundle(&current, &ca_pem) {
                    state.ca_pem = Some(ca_pem);
                } else if bundle_changed {
                    tracing::warn!("ignored a CA bundle that shares no CA with the pinned one");
                }
                state.cert_pem = Some(cert_pem);
                state.cert_expires_at = Some(expires);
                state.org_id = Some(org);
                state.status = Some("active".into());
                state.poll_secret = None;
                self.record(
                    "certificate.stored",
                    json!({ "expiresAt": expires, "orgId": org, "caBundleChanged": bundle_changed }),
                )
                .await;
                if let Err(e) = self.save_or_undo(&mut state, before) {
                    return error(e.to_string());
                }
                drop(state);
                Response::Ok
            }
            Request::StatusChanged { status } => {
                if !matches!(
                    status.as_str(),
                    "pending" | "quarantined" | "revoked" | "rejected"
                ) {
                    return error("unexpected status");
                }
                let mut state = self.state.lock().await;
                let before = state.clone();
                if state.status.as_deref() == Some(status.as_str()) {
                    return Response::Ok;
                }
                let was = state.status.replace(status.clone());
                self.record("status.changed", json!({ "from": was, "to": status }))
                    .await;
                if let Err(e) = self.save_or_undo(&mut state, before) {
                    return error(e.to_string());
                }
                drop(state);
                Response::Ok
            }
            Request::PushedRelays { relays } => {
                // Routing hints only: TLS to the gateway checks the pinned
                // CA whatever relay carries it. Still, keep them sane.
                if relays.len() > MAX_PUSHED_RELAYS
                    || relays.iter().any(|r| {
                        r.len() > 255
                            || !crate::config::host_port(r)
                            || r.contains(char::is_whitespace)
                    })
                {
                    return error("bad relay list");
                }
                let mut state = self.state.lock().await;
                let before = state.clone();
                if state.pushed_relays == relays {
                    return Response::Ok;
                }
                let was = std::mem::replace(&mut state.pushed_relays, relays.clone());
                self.record("relays.pushed", json!({ "from": was, "to": relays }))
                    .await;
                if let Err(e) = self.save_or_undo(&mut state, before) {
                    return error(e.to_string());
                }
                drop(state);
                Response::Ok
            }
            Request::RenewCsr => {
                if Self::phase(&*self.state.lock().await) != Phase::Active {
                    return error("not active");
                }
                match self.csr() {
                    Ok(csr_pem) => Response::RenewCsr { csr_pem },
                    Err(e) => error(e.to_string()),
                }
            }
            Request::Sign { message } => {
                let Ok(message) = URL_SAFE_NO_PAD.decode(message) else {
                    return error("bad message");
                };
                if !is_certificate_verify(&message) {
                    self.record("signature.refused", json!({ "length": message.len() }))
                        .await;
                    return error("the identity key only signs TLS 1.3 client CertificateVerify");
                }
                match self.identity.sign(&message) {
                    Ok(sig) => Response::Signature {
                        signature: URL_SAFE_NO_PAD.encode(sig),
                    },
                    Err(e) => error(format!("signing failed: {e}")),
                }
            }
            Request::Inventory => {
                if Self::phase(&*self.state.lock().await) != Phase::Active {
                    return error("not active");
                }
                let hostname = (self.facts)().hostname;
                let inventory = (self.inventory)(&hostname);
                if let Err(e) = inventory.check() {
                    return error(format!("the collected inventory isn't valid: {e}"));
                }
                match serde_json::to_string(&inventory) {
                    Ok(json) => Response::Inventory {
                        hash: URL_SAFE_NO_PAD
                            .encode(huxley_agent_crypto::sha384(&[json.as_bytes()])),
                        json,
                    },
                    Err(e) => error(e.to_string()),
                }
            }
            Request::Policy { signed_json } => self.accept_policy(&signed_json).await,
            Request::Task { task_json } => self.check_task(&task_json).await,
            Request::UpdateCheck => self.update_check().await,
            Request::UpdateMetadata {
                roots,
                timestamp,
                snapshot,
                targets,
                target,
            } => {
                self.update_metadata(&roots, &timestamp, &snapshot, &targets, &target)
                    .await
            }
            Request::UpdateChunk {
                target,
                offset,
                data,
            } => self.update_chunk(&target, offset, &data).await,
            Request::NextReport => Response::Report {
                report: self.state.lock().await.reports.first().cloned(),
            },
            Request::ReportDelivered { task_id, status } => {
                let mut state = self.state.lock().await;
                let Some(i) = state
                    .reports
                    .iter()
                    .position(|r| r.task_id == task_id && r.status == status)
                else {
                    return Response::Ok;
                };
                let before = state.clone();
                state.reports.remove(i);
                match self.save_or_undo(&mut state, before) {
                    Ok(()) => Response::Ok,
                    Err(e) => error(e.to_string()),
                }
            }
            Request::TunnelOpen { request_json } => self.check_tunnel(&request_json).await,
            Request::TunnelEnded {
                tunnel_id,
                outcome,
                peer,
                bytes_up,
                bytes_down,
                millis,
                reason,
            } => {
                let reason: String = reason.chars().take(300).collect();
                let outcome: String = outcome.chars().take(32).collect();
                self.record(
                    "tunnel.ended",
                    json!({
                        "tunnelId": tunnel_id, "outcome": outcome,
                        "peer": peer.map(|p| p.chars().take(64).collect::<String>()),
                        "bytesUp": bytes_up, "bytesDown": bytes_down, "millis": millis,
                        "reason": reason,
                    }),
                )
                .await;
                Response::Ok
            }
            Request::TunnelAllowlist { signed_json } => {
                self.accept_tunnel_allowlist(&signed_json).await
            }
            Request::TunnelAllowlistFloor { version } => {
                self.raise_tunnel_allowlist_floor(version).await
            }
            Request::ScanJob {
                job_json,
                secrets_json,
            } => {
                self.check_scan_job(&job_json, secrets_json.as_deref())
                    .await
            }
            Request::HeartbeatInfo => {
                let facts = (self.facts)();
                Response::HeartbeatInfo {
                    agent_version: env!("CARGO_PKG_VERSION").to_owned(),
                    ceiling: self.config.ceiling.as_str().to_owned(),
                    hostname: facts.hostname,
                    os_version: facts.os_version,
                    suites: SUITES.iter().map(|s| (*s).to_owned()).collect(),
                }
            }
        }
    }

    /// Verifies and keeps a policy (§6.10.3.5): signed by the pinned root,
    /// newer than the one held. After a rotation the next root is pinned.
    async fn accept_policy(&self, signed_json: &str) -> Response {
        let mut state = self.state.lock().await;
        let before = state.clone();
        let pinned = match state.pinned_root.as_deref() {
            Some(text) => huxley_agent_crypto::PublicKey::from_text(text).ok(),
            None => self.config.root_key.clone(),
        };
        let Some(pinned) = pinned else {
            drop(state);
            self.record(
                "policy.refused",
                json!({ "reason": "no root_key in the config" }),
            )
            .await;
            return error("no root_key is pinned in the config");
        };
        let verified = serde_json::from_str::<huxley_agent_crypto::Signed>(signed_json)
            .map_err(|e| e.to_string())
            .and_then(|signed| {
                huxley_agent_proto::policy::Policy::verify(&signed, &pinned, state.policy_version)
                    .map(|(policy, pin)| (signed, policy, pin))
                    .map_err(|e| e.to_string())
            });
        let (signed, policy, pin) = match verified {
            Ok(v) => v,
            Err(why) => {
                drop(state);
                self.record("policy.refused", json!({ "reason": why }))
                    .await;
                return error(format!("policy refused: {why}"));
            }
        };
        let rotated = pin != pinned;
        state.pinned_root = Some(pin.to_text());
        state.policy = Some(signed);
        state.policy_version = Some(policy.version);
        self.record(
            "policy.accepted",
            json!({
                "version": policy.version,
                "rootRotated": rotated,
                "rootFingerprint": pin.fingerprint().to_string(),
                "dispatchKeys": policy.dispatch_keys.len(),
                "approvers": policy.approvers.len(),
                "requirePostQuantum": policy.approvals.require_post_quantum,
            }),
        )
        .await;
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        drop(state);
        Response::Ok
    }

    /// Checks a task against the held policy (§6.10.3.4) and records the
    /// verdict in the local audit log. An accepted task's nonce is kept
    /// until it expires, so it's accepted only once.
    #[allow(clippy::too_many_lines)] // the checks, the verdict and its log, in order
    async fn check_task(&self, task_json: &str) -> Response {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let reject = |task_id: Option<Uuid>, reason: String| async move {
            self.record(
                "task.rejected",
                json!({ "taskId": task_id, "reason": reason }),
            )
            .await;
            if let Some(id) = task_id {
                let mut state = self.state.lock().await;
                let before = state.clone();
                push_report(&mut state, report(id, "rejected", &reason));
                if let Err(e) = self.save_or_undo(&mut state, before) {
                    tracing::error!(error = %e, "couldn't save the state");
                }
            }
            Response::TaskRejected { task_id, reason }
        };
        let task: huxley_agent_proto::task::Task = match serde_json::from_str(task_json) {
            Ok(t) => t,
            Err(e) => return reject(None, format!("the task is malformed: {e}")).await,
        };
        // The task's ID, unverified: only to report a refusal against (the
        // gateway accepts reports only about this device's own tasks).
        let claimed = task
            .envelope
            .unverified_payload()
            .ok()
            .and_then(|b| serde_json::from_slice::<huxley_agent_proto::task::Envelope>(&b).ok())
            .map(|e| e.task_id);
        let mut state = self.state.lock().await;
        let before = state.clone();
        // The policy was verified when it was accepted.
        let policy = state
            .policy
            .as_ref()
            .and_then(|s| s.unverified_payload().ok())
            .and_then(|b| serde_json::from_slice::<huxley_agent_proto::policy::Policy>(&b).ok());
        let (Some(policy), Some(device_id), Some(org_id)) = (policy, state.device_id, state.org_id)
        else {
            drop(state);
            return reject(claimed, "no policy yet, or not enrolled".into()).await;
        };
        let device = huxley_agent_proto::task::Device {
            device_id,
            org_id,
            scripts_allowed: matches!(
                self.config.ceiling,
                Ceiling::Scripts | Ceiling::ScriptsAdhoc
            ),
            adhoc_allowed: matches!(self.config.ceiling, Ceiling::ScriptsAdhoc),
        };
        state.nonces.retain(|_, expires| *expires > now);
        let verdict = huxley_agent_proto::task::verify(&task, &policy, &device, now, |n| {
            state.nonces.contains_key(n)
        });
        let verified = match verdict {
            Ok(v) => v,
            Err(why) => {
                drop(state);
                return reject(claimed, why.to_string()).await;
            }
        };
        state.nonces.insert(
            verified.envelope.nonce.clone(),
            verified.envelope.expires_at,
        );
        // An ad-hoc approval runs once: remember it until it expires.
        if let Some((key, expires)) = &verified.single_use {
            state.nonces.insert(key.clone(), *expires);
        }
        state.pending_runs.push(crate::state::PendingRun {
            task_id: verified.envelope.task_id,
            language: verified.statement.language().to_owned(),
            source: verified.source.clone(),
            source_sha384: verified.statement.source_sha384().to_owned(),
            parameters: verified.envelope.parameters.clone(),
            secrets: verified.secrets.clone(),
            secret_slots: huxley_agent_proto::task::secret_slots(&verified.statement).to_vec(),
            limits: verified.envelope.limits,
            run_as: verified.envelope.run_as.clone(),
            expires_at: verified.envelope.expires_at,
        });
        push_report(
            &mut state,
            report(verified.envelope.task_id, "accepted", ""),
        );
        let task_id = verified.envelope.task_id;
        let mut detail = verified.statement.describe();
        if let Some(d) = detail.as_object_mut() {
            d.insert("taskId".into(), json!(task_id));
            d.insert(
                "sourceSha384".into(),
                json!(verified.statement.source_sha384()),
            );
            d.insert("runAs".into(), json!(verified.envelope.run_as));
            d.insert("approvers".into(), json!(verified.approvers));
            if !verified.bindings.is_empty() {
                // Which signed binding filled each bound slot (IDs only).
                let bindings: serde_json::Map<String, serde_json::Value> = verified
                    .bindings
                    .iter()
                    .map(|b| (b.slot.clone(), json!(b.binding_id)))
                    .collect();
                d.insert("bindings".into(), bindings.into());
            }
            d.insert("policyVersion".into(), json!(policy.version));
        }
        self.record("task.accepted", detail).await;
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        drop(state);
        self.runs_ready.notify_one();
        Response::TaskAccepted { task_id }
    }

    /// The policy held, as verified when it was accepted.
    fn held_policy(state: &State) -> Option<huxley_agent_proto::policy::Policy> {
        state
            .policy
            .as_ref()
            .and_then(|s| s.unverified_payload().ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
    }

    /// Checks a tunnel request (ADR-151): signed by a dispatch key the held
    /// policy lists, for this device and organization, within its minute,
    /// once. The verdict goes into the local log. The allowlists are the
    /// network process's to check, since it resolves the target's name.
    #[allow(clippy::too_many_lines)] // each check in turn, each refusal logged
    async fn check_tunnel(&self, request_json: &str) -> Response {
        use huxley_agent_proto::tunnels::{self as tunnels, Code};
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let refuse = |tunnel_id: Option<Uuid>,
                      code: huxley_agent_proto::tunnels::Code,
                      reason: String| async move {
            // One line per refusal (code and reason) a minute, with how many went
            // unwritten: a flood of bad requests can't fill the log. Malformed
            // input counts as one reason whatever the parser said about it
            // (its line and column would make every key new).
            let malformed = reason.contains("malformed");
            let suppressed = self.refusals_logged.lock().ok().and_then(|mut logged| {
                if logged.len() > 1000 {
                    logged.clear();
                }
                let key: String = if malformed {
                    format!("{}:malformed", code.as_str())
                } else {
                    format!("{}:{reason}", code.as_str())
                }
                .chars()
                .take(200)
                .collect();
                let entry = logged.entry(key).or_insert((None, 0));
                if entry.0.is_some_and(|at: std::time::Instant| {
                    at.elapsed() < std::time::Duration::from_secs(60)
                }) {
                    entry.1 += 1;
                    None
                } else {
                    let n = entry.1;
                    *entry = (Some(std::time::Instant::now()), 0);
                    Some(n)
                }
            });
            if let Some(suppressed) = suppressed {
                self.record(
                    "tunnel.refused",
                    json!({
                        "tunnelId": tunnel_id, "code": code.as_str(), "reason": reason,
                        "alsoRefusedUnlogged": suppressed,
                    }),
                )
                .await;
            }
            Response::TunnelRefused {
                tunnel_id,
                code: code.as_str().into(),
                reason,
            }
        };
        if request_json.len() > tunnels::MAX_REQUEST_BYTES * 2 {
            return refuse(
                None,
                Code::BadRequest,
                "the tunnel request is too large".into(),
            )
            .await;
        }
        let signed: huxley_agent_crypto::Signed = match serde_json::from_str(request_json) {
            Ok(s) => s,
            Err(e) => {
                return refuse(None, Code::BadRequest, format!("malformed: {e}")).await;
            }
        };
        // Unverified, only to say which request a refusal is about.
        let claimed = signed
            .unverified_payload()
            .ok()
            .and_then(|b| serde_json::from_slice::<tunnels::TunnelRequest>(&b).ok())
            .map(|r| r.tunnel_id);
        if self.config.tunnels.is_none() {
            return refuse(
                claimed,
                Code::NotAllowed,
                "tunnels aren't turned on in this device's config".into(),
            )
            .await;
        }
        let mut state = self.state.lock().await;
        let before = state.clone();
        let (Some(policy), Some(device_id), Some(org_id)) =
            (Self::held_policy(&state), state.device_id, state.org_id)
        else {
            drop(state);
            return refuse(
                claimed,
                Code::BadRequest,
                "no policy yet, or not enrolled".into(),
            )
            .await;
        };
        if Self::phase(&state) != Phase::Active {
            drop(state);
            return refuse(claimed, Code::Disabled, "this device isn't active".into()).await;
        }
        // Kept past expiry, so a clock stepping back can't make a used
        // nonce new again.
        state
            .tunnel_nonces
            .retain(|_, expires| *expires + tunnels::SKEW_SECS + 120 > now);
        let verdict = tunnels::verify_request(&signed, &policy, device_id, org_id, now, |n| {
            state.tunnel_nonces.contains_key(n)
        });
        let request = match verdict {
            Ok(r) => r,
            Err(why) => {
                drop(state);
                return refuse(claimed, why.code(), why.to_string()).await;
            }
        };
        state
            .tunnel_nonces
            .insert(request.nonce.clone(), request.expires_at);
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        // Only the device's own organization's steps, or an organization
        // the device's config or the root-signed allowlist shares it with.
        let shared = |org: Uuid| {
            self.config
                .tunnels
                .as_ref()
                .is_some_and(|t| t.shared_with.contains(&org))
                || state
                    .pushed_tunnels
                    .as_ref()
                    .filter(|_| {
                        self.config
                            .tunnels
                            .as_ref()
                            .is_some_and(|t| t.accept_pushed)
                    })
                    .is_some_and(|p| p.shares.contains(&org))
        };
        let allowed_org = request.for_org_id == org_id || shared(request.for_org_id);
        // Huxley serves a newer pushed list than the one held (a new or
        // wiped device, before it has fetched it): nothing opens until it
        // has, so a stale or rolled-back list can't decide in between.
        let waiting = self
            .config
            .tunnels
            .as_ref()
            .is_some_and(|t| t.accept_pushed)
            .then(|| state.tunnel_allowlist_floor.unwrap_or(0))
            .filter(|floor| *floor > state.pushed_tunnels.as_ref().map_or(0, |p| p.version));
        drop(state);
        if let Some(floor) = waiting {
            return refuse(
                Some(request.tunnel_id),
                Code::NotAllowed,
                format!("waiting for the client's tunnel allowlist version {floor} from Huxley"),
            )
            .await;
        }
        if !allowed_org {
            return refuse(
                Some(request.tunnel_id),
                Code::Forbidden,
                "this device isn't shared with the step's organization".into(),
            )
            .await;
        }
        self.record(
            "tunnel.allowed",
            json!({
                "tunnelId": request.tunnel_id,
                "target": request.target,
                "runId": request.run_id,
                "stepId": request.step_id,
                "connectionId": request.connection_id,
                "forOrgId": request.for_org_id,
                "policyVersion": policy.version,
            }),
        )
        .await;
        Response::TunnelVerified {
            tunnel_id: request.tunnel_id,
            target: request.target,
        }
    }

    /// Verifies and keeps the client's pushed tunnel allowlist (ADR-151):
    /// signed by the pinned root, for this device's organization, newer
    /// than the one held.
    async fn accept_tunnel_allowlist(&self, signed_json: &str) -> Response {
        let mut state = self.state.lock().await;
        let before = state.clone();
        let pinned = match state.pinned_root.as_deref() {
            Some(text) => huxley_agent_crypto::PublicKey::from_text(text).ok(),
            None => self.config.root_key.clone(),
        };
        let (Some(pinned), Some(org_id), Some(device_id)) = (pinned, state.org_id, state.device_id)
        else {
            drop(state);
            return error("no root is pinned, or not enrolled");
        };
        let held = state.pushed_tunnels.as_ref().map(|p| p.version);
        let floor = state.tunnel_allowlist_floor.unwrap_or(0);
        let verified = serde_json::from_str::<huxley_agent_crypto::Signed>(signed_json)
            .map_err(|e| e.to_string())
            .and_then(|signed| {
                huxley_agent_proto::tunnels::PushedAllowlist::verify(&signed, &pinned, org_id, held)
            })
            .and_then(|list| {
                if list.version < floor {
                    Err(format!(
                        "allowlist version {} is older than version {floor}, which Huxley serves",
                        list.version
                    ))
                } else {
                    Ok(list)
                }
            });
        let list = match verified {
            Ok(l) => l,
            Err(why) => {
                drop(state);
                self.record("tunnels.allowlist_refused", json!({ "reason": why }))
                    .await;
                return error(format!("tunnel allowlist refused: {why}"));
            }
        };
        state.pushed_tunnels = Some(ipc::PushedTunnels {
            version: list.version,
            allow: list.allow.clone(),
            shares: list.shares.get(&device_id).cloned().unwrap_or_default(),
        });
        // The entries' count only: the list is the client's network layout.
        self.record(
            "tunnels.allowlist_accepted",
            json!({
                "version": list.version,
                "entries": list.allow.as_ref().map(Vec::len),
                "lifted": list.allow.is_none(),
                "sharedWith": list.shares.get(&device_id),
            }),
        )
        .await;
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        drop(state);
        Response::Ok
    }

    /// Raises the pushed allowlist floor to `version`, the newest the
    /// gateway serves (sc-370). It never goes down.
    async fn raise_tunnel_allowlist_floor(&self, version: u64) -> Response {
        let mut state = self.state.lock().await;
        let before = state.clone();
        let floor = state.tunnel_allowlist_floor.unwrap_or(0);
        if version <= floor {
            return Response::Ok;
        }
        state.tunnel_allowlist_floor = Some(version);
        self.record(
            "tunnels.allowlist_floor",
            json!({ "version": version, "was": floor }),
        )
        .await;
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        drop(state);
        Response::Ok
    }

    /// The update repository's root pinned at install, if there is one.
    fn pinned_update_root(&self) -> Option<huxley_agent_crypto::Signed> {
        std::fs::read(&self.config.update_root)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
    }

    /// What the network process asks the gateway for updates with.
    async fn update_check(&self) -> Response {
        let platform = self.platform.clone();
        let (Some(pinned), Some(platform)) = (self.pinned_update_root(), platform) else {
            return Response::UpdateCheck {
                enabled: false,
                root_version: 0,
                platform: String::new(),
                agent_version: env!("CARGO_PKG_VERSION").to_owned(),
            };
        };
        let state = self.state.lock().await;
        let root_version = match &state.update {
            Some(t) => t.root.version,
            None => huxley_agent_proto::update::Trusted::from_pinned(&pinned)
                .map_or(0, |t| t.root.version),
        };
        Response::UpdateCheck {
            enabled: true,
            root_version,
            platform,
            agent_version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    /// Checks the update metadata (TUF) against what's trusted, and the
    /// release the gateway suggests: listed, for this platform, newer.
    async fn update_metadata(
        &self,
        roots: &[String],
        timestamp: &str,
        snapshot: &str,
        targets: &str,
        target: &str,
    ) -> Response {
        use huxley_agent_proto::update::{Trusted, parse_version};
        let parse = |s: &str| serde_json::from_str::<huxley_agent_crypto::Signed>(s);
        let checked = (|| -> Result<_, String> {
            let roots: Vec<_> = roots
                .iter()
                .map(|r| parse(r))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?;
            let (ts, snap, tg) = (
                parse(timestamp).map_err(|e| e.to_string())?,
                parse(snapshot).map_err(|e| e.to_string())?,
                parse(targets).map_err(|e| e.to_string())?,
            );
            Ok((roots, ts, snap, tg))
        })();
        let (roots, ts, snap, tg) = match checked {
            Ok(v) => v,
            Err(e) => return error(format!("malformed update metadata: {e}")),
        };
        let Some(pinned) = self.pinned_update_root() else {
            return error("no update root is pinned");
        };
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let mut state = self.state.lock().await;
        let before = state.clone();
        let trusted = match state.update.clone() {
            Some(t) => Ok(t),
            None => Trusted::from_pinned(&pinned),
        };
        let verified = trusted.and_then(|mut t| {
            t.update_root(&roots, now)?;
            t.refresh(&ts, &snap, &tg, now)
        });
        let (trusted, listed) = match verified {
            Ok(v) => v,
            Err(e) => {
                drop(state);
                self.record("update.refused", json!({ "reason": e.to_string() }))
                    .await;
                return error(format!("update metadata refused: {e}"));
            }
        };
        state.update = Some(trusted);
        let mut response = Response::Ok;
        if !target.is_empty() {
            let current = parse_version(env!("CARGO_PKG_VERSION"));
            let platform = self.platform.clone().unwrap_or_default();
            match listed.targets.get(target) {
                Some(t)
                    if crate::update::plain_name(target)
                        && !platform.is_empty()
                        && t.platform == platform
                        && parse_version(&t.version).is_some()
                        && parse_version(&t.version) > current =>
                {
                    let resume = state
                        .update_download
                        .as_ref()
                        .filter(|d| d.target == target && d.sha384 == t.sha384)
                        .map_or(0, |d| d.received);
                    state.update_download = Some(crate::update::Download {
                        target: target.to_owned(),
                        version: t.version.clone(),
                        length: t.length,
                        sha384: t.sha384.clone(),
                        received: resume,
                    });
                    response = Response::UpdateFetch {
                        target: target.to_owned(),
                        offset: resume,
                    };
                }
                _ => {
                    // Not for this device, or not newer: never a downgrade.
                    state.update_download = None;
                }
            }
        }
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        response
    }

    /// Appends a piece of the release; when it's all there, checks its
    /// length and SHA-384 against the verified targets and queues it for
    /// the exec process to install.
    async fn update_chunk(&self, target: &str, offset: u64, data: &str) -> Response {
        let Ok(bytes) = URL_SAFE_NO_PAD.decode(data) else {
            return error("the piece isn't base64url");
        };
        let mut state = self.state.lock().await;
        let before = state.clone();
        let Some(mut download) = state.update_download.clone() else {
            return error("no update is being downloaded");
        };
        if download.target != target || download.received != offset {
            return Response::UpdateFetch {
                target: download.target,
                offset: download.received,
            };
        }
        if offset + bytes.len() as u64 > download.length {
            state.update_download = None;
            let _ = self.save_or_undo(&mut state, before);
            return error("the release is longer than its metadata says");
        }
        let dir = self.store.path("updates");
        let part = dir.join(format!("{}.part", download.target));
        let written = std::fs::create_dir_all(&dir).and_then(|()| {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part)?;
            // Cut back to what `state.json` says was received: a piece
            // written before a failed save is sent again (sc-421). A file
            // shorter than that fails the length or digest check.
            if file.metadata()?.len() > offset {
                file.set_len(offset)?;
            }
            file.write_all(&bytes)
        });
        if let Err(e) = written {
            return error(format!("couldn't keep the release: {e}"));
        }
        download.received += bytes.len() as u64;
        if download.received < download.length {
            let next = download.received;
            let name = download.target.clone();
            state.update_download = Some(download);
            if let Err(e) = self.save_or_undo(&mut state, before) {
                return error(e.to_string());
            }
            return Response::UpdateFetch {
                target: name,
                offset: next,
            };
        }
        // All there: exactly the verified release?
        let whole = std::fs::read(&part).unwrap_or_default();
        let digest = URL_SAFE_NO_PAD.encode(huxley_agent_crypto::sha384(&[&whole]));
        state.update_download = None;
        if whole.len() as u64 != download.length || digest != download.sha384 {
            let _ = std::fs::remove_file(&part);
            self.record(
                "update.refused",
                json!({ "target": download.target, "reason": "the file isn't the verified release" }),
            )
            .await;
            let _ = self.save_or_undo(&mut state, before);
            drop(state);
            return error("the downloaded release doesn't match its metadata");
        }
        let format = self
            .platform
            .as_deref()
            .and_then(crate::update::format_of)
            .unwrap_or_default()
            .to_owned();
        let path = dir.join(&download.target);
        if let Err(e) = std::fs::rename(&part, &path) {
            return error(format!("couldn't keep the release: {e}"));
        }
        state.pending_install = Some(crate::update::PendingInstall {
            path,
            format,
            version: download.version.clone(),
        });
        self.record(
            "update.verified",
            json!({ "version": download.version, "sha384": download.sha384 }),
        )
        .await;
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        drop(state);
        self.runs_ready.notify_one();
        Response::UpdateReady {
            version: download.version,
        }
    }

    /// The next verified run for the exec process, waiting a while for
    /// one. Runs that expired while waiting are reported, not run.
    async fn next_run(&self) -> ipc::ExecResponse {
        let deadline = tokio::time::Instant::now() + RUN_WAIT;
        loop {
            let ready = self.runs_ready.notified();
            // A verified update goes first.
            {
                let mut state = self.state.lock().await;
                if let Some(install) = state.pending_install.clone() {
                    let before = state.clone();
                    state.pending_install = None;
                    self.record("update.installing", json!({ "version": install.version }))
                        .await;
                    if let Err(e) = self.save_or_undo(&mut state, before) {
                        return exec_error(e);
                    }
                    drop(state);
                    return ipc::ExecResponse::Install {
                        path: install.path,
                        format: install.format,
                        version: install.version,
                    };
                }
            }
            let next = {
                let now = time::OffsetDateTime::now_utc().unix_timestamp();
                let mut state = self.state.lock().await;
                if state.pending_runs.is_empty() {
                    None
                } else {
                    let before = state.clone();
                    let (expired, live): (Vec<_>, Vec<_>) = std::mem::take(&mut state.pending_runs)
                        .into_iter()
                        .partition(|r| r.expires_at <= now);
                    state.pending_runs = live;
                    for r in expired {
                        push_report(
                            &mut state,
                            report(r.task_id, "failed", "expired before it could run"),
                        );
                    }
                    let next = if state.pending_runs.is_empty() {
                        None
                    } else {
                        Some(state.pending_runs.remove(0))
                    };
                    if let Some(run) = &next {
                        state.in_flight.push(run.task_id);
                    }
                    if let Err(e) = self.save_or_undo(&mut state, before) {
                        return exec_error(e);
                    }
                    next
                }
            };
            if let Some(run) = next {
                return self.open_run(run).await;
            }
            if tokio::time::timeout_at(deadline, ready).await.is_err() {
                return ipc::ExecResponse::Idle;
            }
        }
    }

    /// Opens a run's secrets (sealed to this device for this task) and
    /// hands it over.
    async fn open_run(&self, run: crate::state::PendingRun) -> ipc::ExecResponse {
        let secrets = match &run.secrets {
            None => None,
            Some(sealed) => {
                let opened = self
                    .store
                    .kem_key()
                    .and_then(|k| Ok(k.open(sealed, run.task_id.as_bytes())?));
                let Ok(Ok(text)) = opened.map(|b| String::from_utf8(b.to_vec())) else {
                    self.finish(
                        run.task_id,
                        outcome_failed("the secrets couldn't be opened on this device"),
                    )
                    .await;
                    return ipc::ExecResponse::Idle;
                };
                let mut text = zeroize::Zeroizing::new(text);
                // Only the slots the approvers saw: a secret the approved
                // statement doesn't name never reaches the script.
                if let Err(why) = huxley_agent_proto::task::check_secrets(&text, &run.secret_slots)
                {
                    let reason = why.to_string();
                    self.record(
                        "task.rejected",
                        json!({ "taskId": run.task_id, "reason": reason }),
                    )
                    .await;
                    self.finish(
                        run.task_id,
                        ipc::RunOutcome {
                            status: "rejected".into(),
                            ..outcome_failed(&reason)
                        },
                    )
                    .await;
                    return ipc::ExecResponse::Idle;
                }
                Some(std::mem::take(&mut *text))
            }
        };
        self.record("task.started", json!({ "taskId": run.task_id }))
            .await;
        ipc::ExecResponse::Run {
            job: Box::new(ipc::RunJob {
                task_id: run.task_id,
                language: run.language,
                source: run.source,
                source_sha384: run.source_sha384,
                parameters: run.parameters,
                secrets,
                timeout_secs: run.limits.timeout_secs,
                output_bytes: run.limits.output_bytes,
                run_as: run.run_as,
            }),
        }
    }

    /// Records how a run ended, for the gateway and the local log.
    async fn finish(&self, task_id: Uuid, outcome: ipc::RunOutcome) -> ipc::ExecResponse {
        let mut state = self.state.lock().await;
        let before = state.clone();
        let Some(i) = state.in_flight.iter().position(|id| *id == task_id) else {
            return exec_error("not a run in progress");
        };
        state.in_flight.remove(i);
        let status = match outcome.status.as_str() {
            "succeeded" | "failed" | "timed_out" | "rejected" => outcome.status.clone(),
            _ => "failed".into(),
        };
        push_report(
            &mut state,
            ipc::TaskReport {
                task_id,
                status: status.clone(),
                reason: outcome.reason.clone(),
                exit_code: outcome.exit_code,
                stdout: outcome.stdout,
                stderr: outcome.stderr,
                output_truncated: outcome.truncated,
            },
        );
        self.record(
            "task.finished",
            json!({
                "taskId": task_id,
                "status": status,
                "exitCode": outcome.exit_code,
                "reason": outcome.reason,
            }),
        )
        .await;
        let saved = self.save_or_undo(&mut state, before);
        drop(state);
        match saved {
            Ok(()) => ipc::ExecResponse::Ok,
            Err(e) => exec_error(e),
        }
    }

    /// Requests from the exec process (over the exec socket only).
    pub async fn handle_exec(&self, request: ipc::ExecRequest) -> ipc::ExecResponse {
        match request {
            ipc::ExecRequest::NextRun => self.next_run().await,
            ipc::ExecRequest::Started { task_id } => {
                let mut state = self.state.lock().await;
                let before = state.clone();
                if !state.in_flight.contains(&task_id) {
                    return exec_error("not a run in progress");
                }
                push_report(&mut state, report(task_id, "running", ""));
                match self.save_or_undo(&mut state, before) {
                    Ok(()) => ipc::ExecResponse::Ok,
                    Err(e) => exec_error(e),
                }
            }
            ipc::ExecRequest::Finished { task_id, outcome } => self.finish(task_id, outcome).await,
            ipc::ExecRequest::Installing { version, error } => {
                self.record(
                    if error.is_some() {
                        "update.install_failed"
                    } else {
                        "update.install_started"
                    },
                    json!({ "version": version, "error": error }),
                )
                .await;
                ipc::ExecResponse::Ok
            }
        }
    }

    /// Where the exec process connects.
    /// Checks a discovery job (ADR-158): signed by a dispatch key the held
    /// policy lists, for this device and organization, within its validity,
    /// once, with discovery on in the policy for the organization. Its
    /// ranges are cut down to the local `[discovery]` config's; the parts
    /// left out are refused (never probed). The verdict goes into the local
    /// log. The job then waits for the scan process.
    #[allow(clippy::too_many_lines)] // each check in turn, each refusal logged
    async fn check_scan_job(&self, job_json: &str, secrets_json: Option<&str>) -> Response {
        use huxley_agent_proto::scan;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let refuse = |scan_id: Option<Uuid>, reason: String| async move {
            self.record(
                "discovery.refused",
                json!({ "scanId": scan_id, "reason": reason }),
            )
            .await;
            Response::ScanRefused { scan_id, reason }
        };
        if job_json.len() > scan::MAX_JOB_BYTES * 2 {
            return refuse(None, "the job is too large".into()).await;
        }
        let signed: huxley_agent_crypto::Signed = match serde_json::from_str(job_json) {
            Ok(s) => s,
            Err(_) => return refuse(None, "malformed job".into()).await,
        };
        // Unverified, only to say which job a refusal is about.
        let claimed = signed
            .unverified_payload()
            .ok()
            .and_then(|b| serde_json::from_slice::<scan::DiscoveryJob>(&b).ok())
            .map(|j| j.scan_id);
        let (Some(rules), Some(settings)) = (&self.scan_rules, &self.config.discovery) else {
            return refuse(
                claimed,
                "discovery isn't turned on in this device's config".into(),
            )
            .await;
        };
        let mut state = self.state.lock().await;
        let before = state.clone();
        let (Some(policy), Some(device_id), Some(org_id)) =
            (Self::held_policy(&state), state.device_id, state.org_id)
        else {
            drop(state);
            return refuse(claimed, "no policy yet, or not enrolled".into()).await;
        };
        if Self::phase(&state) != Phase::Active {
            drop(state);
            return refuse(claimed, "this device isn't active".into()).await;
        }
        state
            .scan_nonces
            .retain(|_, expires| *expires + scan::SKEW_SECS + 120 > now);
        let verdict = scan::verify_job(&signed, &policy, device_id, org_id, now, |n| {
            state.scan_nonces.contains_key(n)
        });
        let job = match verdict {
            Ok(j) => j,
            Err(why) => {
                drop(state);
                return refuse(claimed, why.to_string()).await;
            }
        };
        let plan = match scan::plan(&job, rules) {
            Ok(p) => p,
            Err(why) => {
                drop(state);
                return refuse(Some(job.scan_id), why).await;
            }
        };
        state.scan_nonces.insert(job.nonce.clone(), job.expires_at);
        if let Err(e) = self.save_or_undo(&mut state, before) {
            return error(e.to_string());
        }
        drop(state);
        let busy = self.scans.lock().map_or(true, |s| {
            s.running.is_some() || s.waiting.as_ref().is_some_and(|(_, exp)| *exp > now)
        });
        if busy {
            return refuse(
                Some(job.scan_id),
                "a scan is already waiting or running on this device".into(),
            )
            .await;
        }
        // The SNMP credentials: the ones the job was signed with, for its
        // slots, opened with this device's key for this scan. Never
        // logged; held in memory for the scan only.
        let sealed: Option<huxley_agent_crypto::Sealed> = match secrets_json {
            None | Some("") => None,
            Some(text) => match serde_json::from_str(text) {
                Ok(s) => Some(s),
                Err(_) => {
                    return refuse(Some(job.scan_id), "the job's secrets are malformed".into())
                        .await;
                }
            },
        };
        let mut secrets = match scan::open_secrets(&job, sealed.as_ref(), |s| {
            self.store
                .kem_key()
                .and_then(|k| Ok(k.open(s, job.scan_id.as_bytes())?))
                .map_err(|_| "the secrets couldn't be opened on this device".to_owned())
        }) {
            Ok(s) => s,
            Err(why) => return refuse(Some(job.scan_id), why).await,
        };
        let snmp_off = !settings.snmp && job.methods.contains(&scan::Method::Snmp);
        let snmp: Vec<(String, scan::SnmpCredential)> = if settings.snmp {
            job.snmp
                .iter()
                .filter_map(|s| Some((s.slot.clone(), secrets.snmp.remove(&s.slot)?)))
                .collect()
        } else {
            Vec::new()
        };
        drop(secrets);
        // Only the methods this release has, and SNMP only when the config
        // allows it.
        let methods: Vec<String> = job
            .methods
            .iter()
            .filter(|m| crate::scan::METHODS.contains(m))
            .filter(|m| **m != scan::Method::Snmp || !snmp.is_empty())
            .map(|m| m.as_str().to_owned())
            .collect();
        let verified = ipc::ScanJob {
            scan_id: job.scan_id,
            nets: plan.nets.iter().map(ToString::to_string).collect(),
            refused_ranges: plan.refused.clone(),
            allow_public: plan.allow_public,
            methods: methods.clone(),
            tcp_ports: job.ports().to_vec(),
            http_head: job.http_head,
            rate_pps: job.rate_pps.min(settings.max_rate_pps),
            max_duration_secs: job.max_duration_secs.min(settings.max_duration_secs),
            max_concurrency: settings.max_concurrency,
            snmp_known: if snmp.is_empty() {
                std::collections::BTreeMap::new()
            } else {
                job.snmp_known.clone()
            },
            snmp,
        };
        self.record(
            "discovery.accepted",
            json!({
                "scanId": job.scan_id,
                "ranges": verified.nets,
                "refusedRanges": verified.refused_ranges,
                "addresses": plan.addresses,
                "methods": methods,
                "tcpPorts": verified.tcp_ports,
                "ratePps": verified.rate_pps,
                "maxDurationSecs": verified.max_duration_secs,
                // The slots only: never what's in them.
                "snmpSlots": verified.snmp.iter().map(|(slot, _)| slot).collect::<Vec<_>>(),
                "snmpOff": snmp_off,
                "policyVersion": policy.version,
            }),
        )
        .await;
        if let Ok(mut s) = self.scans.lock() {
            s.waiting = Some((verified, job.expires_at));
        }
        self.scans_ready.notify_one();
        Response::ScanAccepted {
            scan_id: job.scan_id,
            refused_ranges: plan.refused,
        }
    }

    /// The waiting job, if it hasn't expired (it becomes the running one).
    fn take_scan(&self) -> Option<ipc::ScanJob> {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let mut scans = self.scans.lock().ok()?;
        let (job, expires) = scans.waiting.take()?;
        if expires + huxley_agent_proto::scan::SKEW_SECS < now {
            return None;
        }
        scans.running = Some(job.scan_id);
        Some(job)
    }

    /// Answers the scan process (ADR-158).
    pub async fn handle_scan(&self, request: ipc::ScanRequest) -> ipc::ScanResponse {
        match request {
            ipc::ScanRequest::Hello => {
                // The scan process says hello only when it (re)connects,
                // never mid-scan: a scan still marked running was lost
                // (the process crashed or restarted), and mustn't keep
                // the device busy.
                let lost = self.scans.lock().ok().and_then(|mut s| s.running.take());
                if let Some(scan_id) = lost {
                    self.record(
                        "discovery.finished",
                        json!({ "scanId": scan_id, "status": "lost", "notes": ["the scan process restarted mid-scan"] }),
                    )
                    .await;
                }
                ipc::ScanResponse::Hello {
                    results_socket: self.config.scan_results_socket.clone(),
                    net_uid: self.net_uid,
                }
            }
            ipc::ScanRequest::Next => {
                if let Some(job) = self.take_scan() {
                    return ipc::ScanResponse::Job { job: Box::new(job) };
                }
                let _ = tokio::time::timeout(SCAN_WAIT, self.scans_ready.notified()).await;
                match self.take_scan() {
                    Some(job) => ipc::ScanResponse::Job { job: Box::new(job) },
                    None => ipc::ScanResponse::Idle,
                }
            }
            ipc::ScanRequest::Finished {
                scan_id,
                status,
                hosts,
                probes,
                notes,
            } => {
                let ours = self.scans.lock().is_ok_and(|mut s| {
                    let ours = s.running == Some(scan_id);
                    if ours {
                        s.running = None;
                    }
                    ours
                });
                if !ours {
                    return ipc::ScanResponse::Error {
                        message: "that scan isn't running".into(),
                    };
                }
                let notes: Vec<String> = notes
                    .into_iter()
                    .take(16)
                    .map(|n| n.chars().take(200).collect())
                    .collect();
                self.record(
                    "discovery.finished",
                    json!({
                        "scanId": scan_id,
                        "status": status.chars().take(32).collect::<String>(),
                        "hosts": hosts,
                        "probes": probes,
                        "notes": notes,
                    }),
                )
                .await;
                ipc::ScanResponse::Ok
            }
        }
    }

    /// The core's socket for the scan process, when the config has
    /// `[discovery]`.
    pub fn scan_socket(&self) -> Option<std::path::PathBuf> {
        self.config
            .discovery
            .as_ref()
            .map(|_| self.config.scan_socket.clone())
    }

    /// The scan process's uid (Unix), for the scan socket's peer check.
    pub fn scan_uid(&self) -> Option<u32> {
        self.scan_uid
    }

    pub fn exec_socket(&self) -> std::path::PathBuf {
        self.config.exec_socket.clone()
    }

    /// The network process's uid (Unix), for the transport's peer check.
    pub fn net_uid(&self) -> Option<u32> {
        self.net_uid
    }

    /// The network process's group (Unix), which the socket belongs to.
    pub fn net_gid(&self) -> Option<u32> {
        self.net_gid
    }

    /// Makes the directory for the relay socket, owned by the network
    /// process, when this device is a relay and the directory isn't there
    /// yet (macOS clears `/var/run` at boot; on Linux the network service's
    /// `RuntimeDirectory` makes it instead). Best effort: the network
    /// process says so if it can't listen.
    pub fn prepare_relay_socket(&self) {
        let mut dirs = Vec::new();
        if self.config.relay.is_some() {
            dirs.push(self.config.relay_socket.clone());
        }
        // The results socket's too, for the scan process (ADR-158).
        if self.config.discovery.is_some() {
            dirs.push(self.config.scan_results_socket.clone());
        }
        for socket in dirs {
            self.prepare_socket_dir(&socket);
        }
    }

    #[cfg_attr(not(unix), allow(clippy::unused_self))] // nothing to make on Windows
    fn prepare_socket_dir(&self, socket: &Path) {
        #[cfg(not(unix))]
        let _ = socket;
        #[cfg(unix)]
        if let Some(dir) = socket.parent()
            && !dir.exists()
            && rustix::process::geteuid().is_root()
        {
            use std::os::unix::fs::PermissionsExt as _;
            let made = std::fs::create_dir_all(dir)
                .and_then(|()| {
                    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
                })
                .and_then(|()| {
                    rustix::fs::chown(
                        dir,
                        self.net_uid.map(rustix::fs::Uid::from_raw),
                        self.net_gid.map(rustix::fs::Gid::from_raw),
                    )
                    .map_err(std::io::Error::from)
                });
            if let Err(e) = made {
                tracing::debug!(dir = %dir.display(), error = %e, "couldn't make a socket's directory");
            }
        }
    }
}

/// The most relays Huxley may push to a device.
pub const MAX_PUSHED_RELAYS: usize = 16;

/// Opens the core's local endpoint (see [`crate::transport`]).
#[allow(clippy::similar_names)] // uid and gid
pub fn bind(
    path: &Path,
    net_uid: Option<u32>,
    net_gid: Option<u32>,
) -> std::io::Result<crate::transport::Listener> {
    crate::transport::bind(path, net_uid, net_gid)
}

/// Serves the network process (and the TLS signer) until `shutdown`.
pub async fn serve(
    core: Arc<Core>,
    mut listener: crate::transport::Listener,
    shutdown: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((mut stream, allowed)) = accepted else {
            continue;
        };
        if !allowed {
            tracing::warn!("refused a connection to the core from another user");
            continue;
        }
        let core = core.clone();
        tokio::spawn(async move {
            while let Ok(request) = ipc::read_frame::<Request>(&mut stream).await {
                let response = core.handle(request).await;
                if ipc::write_frame(&mut stream, &response).await.is_err() {
                    break;
                }
            }
        });
    }
}

/// Serves the exec process on the exec socket: verified runs out, outcomes
/// in. Only the core's own user (SYSTEM on Windows) can connect.
pub async fn serve_exec(
    core: Arc<Core>,
    mut listener: crate::transport::Listener,
    shutdown: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((mut stream, allowed)) = accepted else {
            continue;
        };
        if !allowed {
            tracing::warn!("refused a connection to the exec socket from another user");
            continue;
        }
        let core = core.clone();
        tokio::spawn(async move {
            while let Ok(request) = ipc::read_frame::<ipc::ExecRequest>(&mut stream).await {
                let response = core.handle_exec(request).await;
                if ipc::write_frame(&mut stream, &response).await.is_err() {
                    break;
                }
            }
        });
    }
}

/// Serves the scan process on the scan socket (ADR-158): verified jobs
/// out, endings in for the audit log. Only the scan process's user (the
/// scan service on Windows) can connect.
pub async fn serve_scan(
    core: Arc<Core>,
    mut listener: crate::transport::Listener,
    shutdown: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((mut stream, allowed)) = accepted else {
            continue;
        };
        if !allowed {
            tracing::warn!("refused a connection to the scan socket from another user");
            continue;
        }
        let core = core.clone();
        tokio::spawn(async move {
            while let Ok(request) = ipc::read_frame::<ipc::ScanRequest>(&mut stream).await {
                let response = core.handle_scan(request).await;
                if ipc::write_frame(&mut stream, &response).await.is_err() {
                    break;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_certificate_verify_messages_are_signed() {
        let mut good = vec![b' '; 64];
        good.extend_from_slice(CERTIFICATE_VERIFY_PREFIX);
        good.extend_from_slice(&[7u8; 32]);
        assert!(is_certificate_verify(&good));
        let mut sha384 = good[..98].to_vec();
        sha384.extend_from_slice(&[1u8; 48]);
        assert!(is_certificate_verify(&sha384));
        // The server's context, other lengths, arbitrary data: refused.
        let mut server = vec![b' '; 64];
        server.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
        server.extend_from_slice(&[7u8; 32]);
        assert!(!is_certificate_verify(&server));
        assert!(!is_certificate_verify(&good[..good.len() - 1]));
        assert!(!is_certificate_verify(b"an envelope to sign"));
        let mut tampered = good.clone();
        tampered[3] = b'x';
        assert!(!is_certificate_verify(&tampered));
    }

    #[test]
    fn a_bundle_must_overlap_the_pinned_one() {
        let a = crate::config::tests::ca_pem();
        let b = crate::config::tests::ca_pem();
        assert!(Core::accept_bundle(&a, &format!("{b}{a}")));
        assert!(!Core::accept_bundle(&a, &b));
        assert!(!Core::accept_bundle(&a, ""));
    }
}
