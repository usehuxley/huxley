//! Script runners (design doc §6.9, ADR-025).

pub mod ca;
pub mod exec;
pub mod gateway;
pub mod kubernetes;
pub mod proxy;
pub mod registry;
pub mod sandbox;

/// The generated runner protocol.
#[allow(clippy::pedantic, clippy::nursery, missing_docs)]
pub mod proto {
    tonic::include_proto!("huxley.runner.v1");
}

/// Makes aws-lc-rs rustls's provider for this process (ADR-120). It
/// offers hybrid post-quantum key exchange (X25519MLKEM768) first, so TLS
/// recorded today can't be decrypted by a future quantum computer. Libraries
/// that build their own TLS (reqwest, lettre, tonic, kube) use it too.
/// Safe to call more than once.
pub fn install_crypto_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}
