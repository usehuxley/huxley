//! The post-quantum-only TLS configuration both ends use.

use std::sync::Arc;

use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ClientConfig, RootCertStore};

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("bad PEM: {0}")]
    Pem(String),
    #[error(transparent)]
    Rustls(#[from] rustls::Error),
    #[error("client verifier: {0}")]
    Verifier(String),
}

/// aws-lc-rs with only X25519MLKEM768 for key exchange.
pub fn provider() -> Arc<CryptoProvider> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768];
    Arc::new(provider)
}

/// Every certificate in a PEM bundle.
pub fn certs(pem: &str) -> Result<Vec<CertificateDer<'static>>, TlsError> {
    CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| TlsError::Pem(e.to_string()))
}

/// A root store holding every certificate in a PEM bundle.
pub fn roots(pem: &str) -> Result<RootCertStore, TlsError> {
    let mut store = RootCertStore::empty();
    for cert in certs(pem)? {
        store.add(cert)?;
    }
    Ok(store)
}

fn builder(
    ca_pem: &str,
) -> Result<rustls::ConfigBuilder<ClientConfig, rustls::client::WantsClientCert>, TlsError> {
    Ok(ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots(ca_pem)?))
}

/// An agent's configuration: trusts only the pinned agent CAs, and presents
/// `identity` (certificate and key PEM) when it has one.
pub fn client_config(
    ca_pem: &str,
    identity: Option<(&str, &str)>,
) -> Result<Arc<ClientConfig>, TlsError> {
    let builder = builder(ca_pem)?;
    let mut config = match identity {
        Some((cert, key)) => builder.with_client_auth_cert(
            certs(cert)?,
            PrivateKeyDer::from_pem_slice(key.as_bytes())
                .map_err(|e| TlsError::Pem(e.to_string()))?,
        )?,
        None => builder.with_no_client_auth(),
    };
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(config))
}

/// Like [`client_config`], but the client certificate's key is used through
/// `resolver`: the agent's network process presents a certificate whose key
/// stays in the privileged core (design §6.10.4.2).
pub fn client_config_with_resolver(
    ca_pem: &str,
    resolver: Arc<dyn rustls::client::ResolvesClientCert>,
) -> Result<Arc<ClientConfig>, TlsError> {
    let mut config = builder(ca_pem)?.with_client_cert_resolver(resolver);
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(config))
}
