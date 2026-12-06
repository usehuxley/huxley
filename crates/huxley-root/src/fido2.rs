//! A real FIDO2 security key over USB HID (CTAP2), with the `hmac-secret`
//! extension. Needs the key's PIN for user verification; the touch is the
//! user's presence.

use ctap_hid_fido2::fidokey::get_assertion::get_assertion_params::Extension as Gext;
use ctap_hid_fido2::fidokey::make_credential::make_credential_params::Extension as Mext;
use ctap_hid_fido2::fidokey::{GetAssertionArgsBuilder, MakeCredentialArgsBuilder};
use ctap_hid_fido2::{FidoKeyHidFactory, LibCfg};

use crate::RP_ID;

/// The security key plugged in now. Asks for its PIN when needed.
pub struct UsbKey {
    pin: zeroize::Zeroizing<String>,
}

impl std::fmt::Debug for UsbKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsbKey").finish_non_exhaustive()
    }
}

impl UsbKey {
    pub fn new(pin: String) -> Self {
        Self {
            pin: zeroize::Zeroizing::new(pin),
        }
    }

    fn device() -> anyhow::Result<ctap_hid_fido2::FidoKeyHid> {
        FidoKeyHidFactory::create(&LibCfg::init())
            .map_err(|e| anyhow::anyhow!("no security key found: {e}"))
    }
}

fn challenge() -> [u8; 32] {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut c = [0u8; 32];
    let _ = aws_lc_rs::rand::SystemRandom::new().fill(&mut c);
    c
}

impl crate::SecurityKey for UsbKey {
    fn enroll(&mut self, label: &str) -> anyhow::Result<Vec<u8>> {
        eprintln!("Touch the security key \"{label}\" to enrol it...");
        let args = MakeCredentialArgsBuilder::new(RP_ID, &challenge())
            .pin(&self.pin)
            .extensions(&[Mext::HmacSecret(Some(true))])
            .build();
        let attestation = Self::device()?
            .make_credential_with_args(&args)
            .map_err(|e| anyhow::anyhow!("the security key refused: {e}"))?;
        anyhow::ensure!(
            attestation
                .extensions
                .iter()
                .any(|e| matches!(e, Mext::HmacSecret(Some(true)))),
            "this security key doesn't support hmac-secret"
        );
        Ok(attestation.credential_descriptor.id)
    }

    fn hmac_secret(
        &mut self,
        credential_ids: &[Vec<u8>],
        salt: &[u8; 32],
    ) -> anyhow::Result<(Vec<u8>, [u8; 32])> {
        eprintln!("Touch an enrolled security key to unlock the root...");
        let device = Self::device()?;
        let mut last = anyhow::anyhow!("no enrolled credential on this key");
        // Try each credential: a key only answers for its own.
        for id in credential_ids {
            let args = GetAssertionArgsBuilder::new(RP_ID, &challenge())
                .pin(&self.pin)
                .credential_id(id)
                .extensions(&[Gext::HmacSecret(Some(*salt))])
                .build();
            match device.get_assertion_with_args(&args) {
                Ok(assertions) => {
                    let secret = assertions
                        .iter()
                        .flat_map(|a| a.extensions.iter())
                        .find_map(|e| match e {
                            Gext::HmacSecret(Some(s)) => Some(*s),
                            _ => None,
                        })
                        .ok_or_else(|| anyhow::anyhow!("the key returned no hmac-secret"))?;
                    return Ok((id.clone(), secret));
                }
                Err(e) => last = anyhow::anyhow!("{e}"),
            }
        }
        Err(last)
    }
}
