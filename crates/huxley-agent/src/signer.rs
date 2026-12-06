//! The network process's TLS client certificate, with its key in the core
//! (§6.10.4.2): rustls asks for a `CertificateVerify` signature, and this
//! passes it to the core, which signs only that kind of message.

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rustls::client::ResolvesClientCert;
use rustls::pki_types::CertificateDer;
use rustls::sign::{CertifiedKey, Signer, SigningKey};
use rustls::{SignatureAlgorithm, SignatureScheme};

use crate::ipc::{self, Request, Response};

#[derive(Debug)]
struct CoreKey {
    socket: PathBuf,
}

#[derive(Debug)]
struct CoreSigner {
    socket: PathBuf,
}

impl SigningKey for CoreKey {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        offered
            .contains(&SignatureScheme::ECDSA_NISTP256_SHA256)
            .then(|| {
                Box::new(CoreSigner {
                    socket: self.socket.clone(),
                }) as Box<dyn Signer>
            })
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ECDSA
    }
}

impl Signer for CoreSigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        let fail = |e: String| rustls::Error::General(format!("the core didn't sign: {e}"));
        let mut stream = std::os::unix::net::UnixStream::connect(&self.socket)
            .map_err(|e| fail(e.to_string()))?;
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .map_err(|e| fail(e.to_string()))?;
        let request = Request::Sign {
            message: URL_SAFE_NO_PAD.encode(message),
        };
        match ipc::call_blocking(&mut stream, &request).map_err(|e| fail(e.to_string()))? {
            Response::Signature { signature } => URL_SAFE_NO_PAD
                .decode(signature)
                .map_err(|e| fail(e.to_string())),
            Response::Error { message } => Err(fail(message)),
            other => Err(fail(format!("unexpected answer {other:?}"))),
        }
    }

    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::ECDSA_NISTP256_SHA256
    }
}

/// Presents `chain` with the core holding its key.
#[derive(Debug)]
pub struct CoreCertResolver {
    key: Arc<CertifiedKey>,
}

impl CoreCertResolver {
    pub fn new(chain: Vec<CertificateDer<'static>>, socket: PathBuf) -> Self {
        Self {
            key: Arc::new(CertifiedKey::new(chain, Arc::new(CoreKey { socket }))),
        }
    }
}

impl ResolvesClientCert for CoreCertResolver {
    fn resolve(
        &self,
        _root_hint_subjects: &[&[u8]],
        sigschemes: &[SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        sigschemes
            .contains(&SignatureScheme::ECDSA_NISTP256_SHA256)
            .then(|| self.key.clone())
    }

    fn has_certs(&self) -> bool {
        true
    }
}
