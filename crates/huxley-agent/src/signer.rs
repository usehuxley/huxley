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
        // rustls signs synchronously, mid-handshake, on a runtime worker:
        // tell the runtime this thread is about to wait for the core, so
        // the tasks queued on it move to other workers. Without that, a
        // core served in the same runtime (the tests) can be queued behind
        // this very wait and only answer when the read times out (10 s).
        let multi_thread = tokio::runtime::Handle::try_current()
            .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
        if multi_thread {
            tokio::task::block_in_place(|| self.sign_now(message))
        } else {
            self.sign_now(message)
        }
    }

    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::ECDSA_NISTP256_SHA256
    }
}

impl CoreSigner {
    /// Asks the core to sign, over a blocking connection.
    fn sign_now(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        let fail = |e: String| rustls::Error::General(format!("the core didn't sign: {e}"));
        let mut stream =
            crate::transport::connect_blocking(&self.socket).map_err(|e| fail(e.to_string()))?;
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
