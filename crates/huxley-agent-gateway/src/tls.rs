//! TLS for the agent gateway (§6.10.3.8): TLS 1.3 only, and X25519MLKEM768
//! as the only key exchange, on both ends. A peer that can't do post-quantum
//! key exchange can't connect at all.
//!
//! A client certificate is optional at the TLS layer, so a new device can
//! call `Enroll` and `EnrollmentStatus` before it has one; every other call
//! requires it ([`crate::service`]). Certificates that are presented must
//! chain to a trusted agent CA.

use std::sync::Arc;

use rustls::ServerConfig;
use rustls::pki_types::PrivateKeyDer;
use rustls::pki_types::pem::PemObject as _;
use rustls::server::WebPkiClientVerifier;
use time::OffsetDateTime;

use crate::registry::{self, RegistryError};

pub use huxley_agent_proto::tls::{TlsError, certs, client_config, provider, roots};

/// The gateway's TLS material.
pub struct GatewayTls {
    pub server_cert_pem: String,
    pub server_key_pem: String,
    /// The CAs device certificates may come from (and devices trust).
    pub ca_bundle_pem: String,
    pub server_expires_at: OffsetDateTime,
}

impl std::fmt::Debug for GatewayTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayTls")
            .field("server_expires_at", &self.server_expires_at)
            .finish_non_exhaustive()
    }
}

/// A fresh server certificate for `hosts` from the trusted CAs.
pub fn gateway_tls(cas: &registry::Cas, hosts: &[String]) -> Result<GatewayTls, RegistryError> {
    let server = cas.server.issue_server(hosts)?;
    Ok(GatewayTls {
        server_cert_pem: server.cert_pem,
        server_key_pem: server.key_pem,
        ca_bundle_pem: cas.bundle_pem.clone(),
        server_expires_at: server.expires_at,
    })
}

/// The gateway's rustls configuration.
pub fn server_config(tls: &GatewayTls) -> Result<Arc<ServerConfig>, TlsError> {
    let provider = provider();
    let verifier = WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots(&tls.ca_bundle_pem)?),
        provider.clone(),
    )
    .allow_unauthenticated()
    .build()
    .map_err(|e| TlsError::Verifier(e.to_string()))?;
    let key = PrivateKeyDer::from_pem_slice(tls.server_key_pem.as_bytes())
        .map_err(|e| TlsError::Pem(e.to_string()))?;
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_single_cert(certs(&tls.server_cert_pem)?, key)?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(config))
}
