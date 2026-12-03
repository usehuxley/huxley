//! Every TLS connection Huxley makes or takes negotiates hybrid
//! post-quantum key exchange, X25519MLKEM768 (ADR-120).
//!
//! The clients are checked against a server that offers nothing else: a
//! client without ML-KEM can't complete the handshake. The runner gateway
//! is checked with a client that offers nothing else.

use std::sync::Arc;

use huxley_db::testing::{ensure_root, isolated};
use huxley_runners::gateway::{self, ClientTls, Gateway, GatewayTls};
use rustls::crypto::aws_lc_rs::{self, kx_group::X25519MLKEM768};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// aws-lc-rs, offering only X25519MLKEM768.
fn post_quantum_only() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::CryptoProvider {
        kx_groups: vec![X25519MLKEM768],
        ..aws_lc_rs::default_provider()
    })
}

/// A TLS server for `localhost` that only accepts X25519MLKEM768. Reports
/// each handshake's outcome (the group, or the error) and answers HTTP/1.1
/// requests with an empty 200.
async fn strict_server() -> (u16, String, mpsc::UnboundedReceiver<Result<String, String>>) {
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".into()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let config = rustls::ServerConfig::builder_with_provider(post_quantum_only())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivateKeyDer::from_pem_slice(key.serialize_pem().as_bytes()).unwrap(),
        )
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                match acceptor.accept(stream).await {
                    Ok(mut tls) => {
                        let group = tls
                            .get_ref()
                            .1
                            .negotiated_key_exchange_group()
                            .map(|g| format!("{:?}", g.name()));
                        let _ = tx.send(Ok(group.unwrap_or_default()));
                        let mut buf = [0u8; 4096];
                        let _ = tls.read(&mut buf).await;
                        let _ = tls
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                            .await;
                        let _ = tls.shutdown().await;
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                    }
                }
            });
        }
    });
    (port, cert.pem(), rx)
}

fn roots(pem: &str) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
        roots.add(cert.unwrap()).unwrap();
    }
    roots
}

async fn handshake(rx: &mut mpsc::UnboundedReceiver<Result<String, String>>) -> String {
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
        .await
        .expect("a handshake")
        .expect("the server is running");
    outcome.unwrap_or_else(|e| panic!("the handshake failed: {e}"))
}

#[tokio::test]
async fn outbound_https_is_post_quantum() {
    huxley_runners::install_crypto_provider();
    let (port, ca, mut rx) = strict_server().await;
    let url = format!("https://localhost:{port}/");

    // The server really is strict: a classical-only client is refused.
    let classical = rustls::crypto::CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519],
        ..aws_lc_rs::default_provider()
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(classical))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots(&ca))
        .with_no_client_auth();
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let refused = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from("localhost").unwrap(), stream)
        .await;
    assert!(refused.is_err());
    assert!(rx.recv().await.unwrap().is_err());

    // Integrations, AI providers, KMS, registries, scanners: reqwest 0.13.
    let client = reqwest::Client::builder()
        .tls_certs_only([reqwest::Certificate::from_pem(ca.as_bytes()).unwrap()])
        .build()
        .unwrap();
    client
        .get(&url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(handshake(&mut rx).await, "X25519MLKEM768");

    // Single sign-on: openidconnect's reqwest 0.12.
    let client = oidc_reqwest::Client::builder()
        .tls_built_in_root_certs(false)
        .add_root_certificate(oidc_reqwest::Certificate::from_pem(ca.as_bytes()).unwrap())
        .build()
        .unwrap();
    client
        .get(&url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(handshake(&mut rx).await, "X25519MLKEM768");
}

#[tokio::test]
async fn runners_connect_with_post_quantum_key_exchange() {
    huxley_runners::install_crypto_provider();
    let (port, ca, mut rx) = strict_server().await;
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["runner".into()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let tls = ClientTls {
        ca_pem: ca,
        cert_pem: cert.pem(),
        key_pem: key.serialize_pem(),
        domain: "localhost".into(),
    };
    // The strict server doesn't speak gRPC, so only the handshake counts.
    let _ = gateway::connect(&format!("https://localhost:{port}"), &tls).await;
    assert_eq!(handshake(&mut rx).await, "X25519MLKEM768");
}

#[tokio::test]
async fn the_gateway_accepts_post_quantum_key_exchange() {
    let Some(db) = isolated("runners_pq").await else {
        return;
    };
    huxley_runners::install_crypto_provider();
    ensure_root(&db.pools).await;
    let crypto =
        huxley_crypto::Crypto::new(db.pools.app.clone(), huxley_crypto::testing::key_ring());
    let tls: GatewayTls = gateway::tls(&db.pools.app, &crypto, &["localhost".into()], None)
        .await
        .unwrap();
    let ca_pem = tls.client_ca_pem.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = CancellationToken::new();
    let engine = huxley_engine::Engine::new(db.pools.app.clone(), crypto.clone());
    let server = Gateway::new(db.pools.app.clone(), crypto, engine);
    let token = stop.clone();
    tokio::spawn(async move { gateway::serve(server, listener, &tls, token).await });

    let config = rustls::ClientConfig::builder_with_provider(post_quantum_only())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots(&ca_pem))
        .with_no_client_auth();
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    // TLS 1.3: the client finishes before the server asks for its
    // certificate's verdict, so no runner needs enrolling.
    let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from("localhost").unwrap(), stream)
        .await
        .expect("the gateway completes a post-quantum-only handshake");
    let group = tls.get_ref().1.negotiated_key_exchange_group().unwrap();
    assert_eq!(group.name(), X25519MLKEM768.name());
    stop.cancel();
}
