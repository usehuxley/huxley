//! `huxley-agent core`: the privileged half (§6.10.4.2). Runs as root or
//! SYSTEM with no network of its own ([`crate::sandbox`]). It holds the
//! keys and the state, builds what the network process sends, and checks
//! what it brings back. It never trusts the network process: a certificate
//! must chain to a pinned CA and carry this device's key and ID, and the
//! identity key signs nothing but TLS 1.3 client `CertificateVerify` messages.

use std::path::Path;
use std::sync::Arc;

use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::server::WebPkiClientVerifier;
use serde_json::json;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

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
/// Where the core gets the inventory: the real device, or a test's.
pub type InventorySource =
    Box<dyn Fn(&str) -> huxley_agent_proto::inventory::Inventory + Send + Sync>;

pub struct Core {
    config: AgentConfig,
    /// The network process's uid: `net_uid`, or `net_user`'s.
    net_uid: Option<u32>,
    /// `net_user`'s primary group, which the core's socket belongs to.
    net_gid: Option<u32>,
    store: Store,
    identity: rcgen::KeyPair,
    signer: EcdsaKeyPair,
    kem_public: Vec<u8>,
    state: Mutex<State>,
    log: Mutex<LocalLog>,
    facts: FactSource,
    inventory: InventorySource,
}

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

fn error(message: impl Into<String>) -> Response {
    Response::Error {
        message: message.into(),
    }
}

impl Core {
    #[allow(clippy::similar_names)] // uid and gid
    pub fn open(config: AgentConfig) -> anyhow::Result<Self> {
        let store = Store::open(&config.state_dir)?;
        let identity = store.identity_key()?;
        let pkcs8 = Zeroizing::new(identity.serialize_der());
        let signer = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &pkcs8)
            .map_err(|e| anyhow::anyhow!("identity key: {e}"))?;
        let kem_public = store.kem_key()?.public()?.to_bytes();
        let mut state = store.load()?;
        if state.ca_pem.is_none() {
            state.ca_pem = Some(config.ca_pem.clone());
        }
        let mut log = LocalLog::open(&store.path("audit.log"))?;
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
        Ok(Self {
            net_uid,
            net_gid,
            config,
            store,
            identity,
            signer,
            kem_public,
            state: Mutex::new(state),
            log: Mutex::new(log),
            facts: Box::new(crate::facts::collect),
            inventory: Box::new(crate::inventory::collect),
        })
    }

    /// Uses `facts` instead of the device's own (tests: several "devices" on
    /// one host would otherwise look like clones of each other).
    #[must_use]
    pub fn with_facts(mut self, facts: FactSource) -> Self {
        self.facts = facts;
        self
    }

    /// Uses `inventory` instead of collecting the device's own (tests).
    #[must_use]
    pub fn with_inventory(mut self, inventory: InventorySource) -> Self {
        self.inventory = inventory;
        self
    }

    async fn record(&self, kind: &str, detail: serde_json::Value) {
        if let Err(e) = self.log.lock().await.append(kind, detail) {
            tracing::error!(error = %e, "couldn't write the local audit log");
        }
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
        if parsed.public_key().subject_public_key.data.as_ref() != self.identity.public_key_raw() {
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
                if state.status.is_some() {
                    return error("already enrolled");
                }
                if !matches!(status.as_str(), "pending" | "active" | "quarantined") {
                    return error("unexpected status");
                }
                state.device_id = Some(device_id);
                state.poll_secret = Some(poll_secret);
                state.status = Some(status.clone());
                if let Err(e) = self.store.save(&state) {
                    return error(e.to_string());
                }
                drop(state);
                self.record(
                    "enrolment.sent",
                    json!({ "deviceId": device_id, "status": status }),
                )
                .await;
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
                if let Err(e) = self.store.save(&state) {
                    return error(e.to_string());
                }
                drop(state);
                self.record(
                    "certificate.stored",
                    json!({ "expiresAt": expires, "orgId": org, "caBundleChanged": bundle_changed }),
                )
                .await;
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
                if state.status.as_deref() == Some(status.as_str()) {
                    return Response::Ok;
                }
                let was = state.status.replace(status.clone());
                if let Err(e) = self.store.save(&state) {
                    return error(e.to_string());
                }
                drop(state);
                self.record("status.changed", json!({ "from": was, "to": status }))
                    .await;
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
                match self
                    .signer
                    .sign(&aws_lc_rs::rand::SystemRandom::new(), &message)
                {
                    Ok(sig) => Response::Signature {
                        signature: URL_SAFE_NO_PAD.encode(sig.as_ref()),
                    },
                    Err(_) => error("signing failed"),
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
        if let Err(e) = self.store.save(&state) {
            return error(e.to_string());
        }
        drop(state);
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
        Response::Ok
    }

    /// Checks a task against the held policy (§6.10.3.4) and records the
    /// verdict in the local audit log. An accepted task's nonce is kept
    /// until it expires, so it's accepted only once.
    async fn check_task(&self, task_json: &str) -> Response {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let reject = |task_id: Option<Uuid>, reason: String| async move {
            self.record(
                "task.rejected",
                json!({ "taskId": task_id, "reason": reason }),
            )
            .await;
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
        if let Err(e) = self.store.save(&state) {
            return error(e.to_string());
        }
        drop(state);
        let task_id = verified.envelope.task_id;
        self.record(
            "task.accepted",
            json!({
                "taskId": task_id,
                "script": verified.statement.key,
                "scriptVersion": verified.statement.version,
                "sourceSha384": verified.statement.source_sha384,
                "runAs": verified.envelope.run_as,
                "approvers": verified.approvers,
                "policyVersion": policy.version,
            }),
        )
        .await;
        Response::TaskAccepted { task_id }
    }

    /// The network process's uid (Unix), for the transport's peer check.
    pub fn net_uid(&self) -> Option<u32> {
        self.net_uid
    }

    /// The network process's group (Unix), which the socket belongs to.
    pub fn net_gid(&self) -> Option<u32> {
        self.net_gid
    }
}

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
