//! Offline verification of passkey assertions (§6.10.3.3).
//!
//! The server verifies passkeys with webauthn-rs, which links OpenSSL. The
//! agent can't carry that on three platforms, and only needs the small,
//! well-defined part of WebAuthn §7.2 that applies to an assertion over a
//! known challenge with a known public key:
//!
//! 1. `clientDataJSON.type` is `webauthn.get`, its `challenge` is the
//!    expected one, its `origin` is allowed, and it isn't cross-origin;
//! 2. `authenticatorData` names the expected RP ID and has user presence
//!    (and user verification, when required);
//! 3. the signature over `authenticatorData ‖ SHA-256(clientDataJSON)`
//!    verifies with the credential's key (ES256 or `EdDSA`).
//!
//! Signature counters aren't checked: the agent can't see every use of a
//! credential, and many passkeys report zero.

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1, ED25519, UnparsedPublicKey};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::{CryptoError, CryptoResult};

/// The origin the `huxley` CLI puts in `clientDataJSON` when it talks to a
/// security key over CTAP2. A browser can't produce it, so a policy can
/// require approvals made in the CLI (§6.10.3.9).
pub const CLI_ORIGIN: &str = "huxley-cli:";

/// The `clientDataJSON` the CLI hashes for a security key (CTAP2 signs
/// only its hash): an assertion over `challenge` at [`CLI_ORIGIN`].
pub fn cli_client_data(challenge: &[u8]) -> Vec<u8> {
    serde_json::json!({
        "type": "webauthn.get",
        "challenge": URL_SAFE_NO_PAD.encode(challenge),
        "origin": CLI_ORIGIN,
        "crossOrigin": false,
    })
    .to_string()
    .into_bytes()
}

/// The CTAP2 `hmac-secret` salt for a WebAuthn PRF input, as browsers
/// derive it (`SHA-256("WebAuthn PRF" || 0x00 || input)`). With it, the CLI
/// gets the same secret from a security key that the browser's PRF got.
pub fn prf_hmac_salt(input: &[u8]) -> [u8; 32] {
    let mut data = b"WebAuthn PRF\0".to_vec();
    data.extend_from_slice(input);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest(&SHA256, &data).as_ref());
    out
}

const FLAG_USER_PRESENT: u8 = 0x01;
const FLAG_USER_VERIFIED: u8 = 0x04;
const MAX_CLIENT_DATA: usize = 4096;
const MAX_AUTH_DATA: usize = 4096;

/// A passkey's COSE algorithm, as far as the agent supports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoseAlgorithm {
    /// -7: ECDSA P-256 with SHA-256. The key is an uncompressed SEC1 point.
    #[serde(rename = "ES256")]
    Es256,
    /// -8: Ed25519. The key is 32 bytes.
    #[serde(rename = "EdDSA")]
    EdDsa,
}

/// An approver's passkey, as listed in the root-signed policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PasskeyCredential {
    /// base64url credential ID.
    pub credential_id: String,
    pub algorithm: CoseAlgorithm,
    /// base64url public key: SEC1 uncompressed for ES256, raw for `EdDSA`.
    pub public_key: String,
}

/// What a browser or the CLI returns for `navigator.credentials.get`.
/// All fields base64url.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Assertion {
    pub credential_id: String,
    pub authenticator_data: String,
    pub client_data_json: String,
    pub signature: String,
}

/// What an assertion must match.
#[derive(Debug, Clone)]
pub struct Expected<'a> {
    pub rp_id: &'a str,
    pub challenge: &'a [u8],
    /// Allowed origins, e.g. `https://huxley.example.com` and [`CLI_ORIGIN`].
    pub origins: &'a [&'a str],
    pub user_verification: bool,
}

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(rename = "crossOrigin", default)]
    cross_origin: bool,
}

/// Verifies `assertion` from `credential` against `expected`, and returns
/// the origin it was made at.
pub fn verify_assertion(
    credential: &PasskeyCredential,
    assertion: &Assertion,
    expected: &Expected<'_>,
) -> CryptoResult<String> {
    let bad = CryptoError::Assertion;
    if assertion.credential_id != credential.credential_id {
        return Err(bad("made with another credential"));
    }
    let client_data = b64(
        &assertion.client_data_json,
        MAX_CLIENT_DATA,
        "clientDataJSON",
    )?;
    let auth_data = b64(
        &assertion.authenticator_data,
        MAX_AUTH_DATA,
        "authenticatorData",
    )?;
    let signature = b64(&assertion.signature, 512, "signature")?;

    let parsed: ClientData =
        serde_json::from_slice(&client_data).map_err(|_| bad("clientDataJSON isn't valid"))?;
    if parsed.kind != "webauthn.get" {
        return Err(bad("not an assertion (type)"));
    }
    let challenge = URL_SAFE_NO_PAD
        .decode(parsed.challenge.trim_end_matches('='))
        .map_err(|_| bad("challenge isn't base64url"))?;
    if challenge != expected.challenge {
        return Err(bad("signed a different challenge"));
    }
    if parsed.cross_origin {
        return Err(bad("made cross-origin"));
    }
    if !expected.origins.contains(&parsed.origin.as_str()) {
        return Err(bad("made at an origin that isn't allowed"));
    }

    if auth_data.len() < 37 {
        return Err(bad("authenticatorData too short"));
    }
    if auth_data[..32] != *digest(&SHA256, expected.rp_id.as_bytes()).as_ref() {
        return Err(bad("made for another relying party"));
    }
    let flags = auth_data[32];
    if flags & FLAG_USER_PRESENT == 0 {
        return Err(bad("no user presence"));
    }
    if expected.user_verification && flags & FLAG_USER_VERIFIED == 0 {
        return Err(bad("no user verification"));
    }

    let mut signed = auth_data;
    signed.extend_from_slice(digest(&SHA256, &client_data).as_ref());
    let public = URL_SAFE_NO_PAD
        .decode(&credential.public_key)
        .map_err(|_| bad("credential public key isn't base64url"))?;
    let result = match credential.algorithm {
        CoseAlgorithm::Es256 => {
            if public.len() != 65 || public[0] != 0x04 {
                return Err(bad("ES256 key must be an uncompressed P-256 point"));
            }
            UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &public).verify(&signed, &signature)
        }
        CoseAlgorithm::EdDsa => {
            if public.len() != 32 {
                return Err(bad("EdDSA key must be 32 bytes"));
            }
            UnparsedPublicKey::new(&ED25519, &public).verify(&signed, &signature)
        }
    };
    result.map_err(|_| bad("signature doesn't verify"))?;
    Ok(parsed.origin)
}

fn b64(text: &str, max: usize, what: &'static str) -> CryptoResult<Vec<u8>> {
    if text.len() > max / 3 * 4 + 4 {
        return Err(CryptoError::Assertion(what));
    }
    URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .map_err(|_| CryptoError::Assertion(what))
}

/// Test helpers: a software authenticator that makes assertions the way a
/// browser and a passkey would. Public so the gateway, worker and CLI tests
/// can make approvals too.
#[doc(hidden)]
pub mod testing {
    use aws_lc_rs::rand::SystemRandom;
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};

    use super::*;

    #[allow(missing_debug_implementations)]
    pub struct SoftPasskey {
        pub id: Vec<u8>,
        key: EcdsaKeyPair,
    }

    impl Default for SoftPasskey {
        fn default() -> Self {
            Self::new()
        }
    }

    impl SoftPasskey {
        pub fn new() -> Self {
            Self {
                id: crate::random::<16>().unwrap().to_vec(),
                key: EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap(),
            }
        }

        pub fn credential(&self) -> PasskeyCredential {
            PasskeyCredential {
                credential_id: URL_SAFE_NO_PAD.encode(&self.id),
                algorithm: CoseAlgorithm::Es256,
                public_key: URL_SAFE_NO_PAD.encode(self.key.public_key().as_ref()),
            }
        }

        /// An assertion over `challenge` at `origin`, with the given flags.
        pub fn assert(&self, rp_id: &str, origin: &str, challenge: &[u8], flags: u8) -> Assertion {
            let client_data = serde_json::json!({
                "type": "webauthn.get",
                "challenge": URL_SAFE_NO_PAD.encode(challenge),
                "origin": origin,
                "crossOrigin": false,
            })
            .to_string();
            let mut auth_data = digest(&SHA256, rp_id.as_bytes()).as_ref().to_vec();
            auth_data.push(flags);
            auth_data.extend_from_slice(&0u32.to_be_bytes());
            let mut signed = auth_data.clone();
            signed.extend_from_slice(digest(&SHA256, client_data.as_bytes()).as_ref());
            let sig = self.key.sign(&SystemRandom::new(), &signed).unwrap();
            Assertion {
                credential_id: URL_SAFE_NO_PAD.encode(&self.id),
                authenticator_data: URL_SAFE_NO_PAD.encode(auth_data),
                client_data_json: URL_SAFE_NO_PAD.encode(client_data),
                signature: URL_SAFE_NO_PAD.encode(sig.as_ref()),
            }
        }
    }

    impl SoftPasskey {
        /// What a security key returns over CTAP2 for `client_data` (it
        /// signs the authenticator data and the client data's hash):
        /// the authenticator data and the signature.
        pub fn sign_client_data(
            &self,
            rp_id: &str,
            client_data: &[u8],
            flags: u8,
        ) -> (Vec<u8>, Vec<u8>) {
            let mut auth_data = digest(&SHA256, rp_id.as_bytes()).as_ref().to_vec();
            auth_data.push(flags);
            auth_data.extend_from_slice(&0u32.to_be_bytes());
            let mut signed = auth_data.clone();
            signed.extend_from_slice(digest(&SHA256, client_data).as_ref());
            let sig = self.key.sign(&SystemRandom::new(), &signed).unwrap();
            (auth_data, sig.as_ref().to_vec())
        }
    }

    /// User present and verified.
    pub const UP_UV: u8 = FLAG_USER_PRESENT | FLAG_USER_VERIFIED;
    /// User present only.
    pub const UP: u8 = FLAG_USER_PRESENT;
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    const RP: &str = "huxley.example.com";
    const ORIGIN: &str = "https://huxley.example.com";

    #[test]
    fn the_cli_signs_its_own_client_data_at_the_cli_origin() {
        let pk = SoftPasskey::new();
        let client_data = cli_client_data(b"digest");
        let (auth_data, signature) = pk.sign_client_data(RP, &client_data, UP_UV);
        let assertion = Assertion {
            credential_id: URL_SAFE_NO_PAD.encode(&pk.id),
            authenticator_data: URL_SAFE_NO_PAD.encode(auth_data),
            client_data_json: URL_SAFE_NO_PAD.encode(&client_data),
            signature: URL_SAFE_NO_PAD.encode(signature),
        };
        assert_eq!(
            verify_assertion(
                &pk.credential(),
                &assertion,
                &expected(b"digest", &[CLI_ORIGIN])
            )
            .unwrap(),
            CLI_ORIGIN
        );
        // Not where only the browser's origin is allowed.
        assert!(
            verify_assertion(
                &pk.credential(),
                &assertion,
                &expected(b"digest", &[ORIGIN])
            )
            .is_err()
        );
        // The PRF salt mapping is fixed and input-dependent.
        assert_eq!(prf_hmac_salt(b"x"), prf_hmac_salt(b"x"));
        assert_ne!(prf_hmac_salt(b"x"), prf_hmac_salt(b"y"));
    }

    fn expected<'a>(challenge: &'a [u8], origins: &'a [&'a str]) -> Expected<'a> {
        Expected {
            rp_id: RP,
            challenge,
            origins,
            user_verification: true,
        }
    }

    #[test]
    fn a_good_assertion_verifies_and_reports_its_origin() {
        let pk = SoftPasskey::new();
        let a = pk.assert(RP, ORIGIN, b"digest", UP_UV);
        let origin = verify_assertion(
            &pk.credential(),
            &a,
            &expected(b"digest", &[ORIGIN, CLI_ORIGIN]),
        )
        .unwrap();
        assert_eq!(origin, ORIGIN);
        let cli = pk.assert(RP, CLI_ORIGIN, b"digest", UP_UV);
        assert_eq!(
            verify_assertion(&pk.credential(), &cli, &expected(b"digest", &[CLI_ORIGIN])).unwrap(),
            CLI_ORIGIN
        );
    }

    #[test]
    fn mismatches_are_refused() {
        let pk = SoftPasskey::new();
        let cred = pk.credential();
        let origins = [ORIGIN];
        let cases = [
            (
                pk.assert(RP, ORIGIN, b"other", UP_UV),
                "signed a different challenge",
            ),
            (
                pk.assert("evil.example", ORIGIN, b"d", UP_UV),
                "made for another relying party",
            ),
            (
                pk.assert(RP, "https://evil.example", b"d", UP_UV),
                "made at an origin that isn't allowed",
            ),
            (pk.assert(RP, ORIGIN, b"d", UP), "no user verification"),
            (pk.assert(RP, ORIGIN, b"d", 0x04), "no user presence"),
        ];
        for (assertion, why) in cases {
            assert_eq!(
                verify_assertion(&cred, &assertion, &expected(b"d", &origins)),
                Err(CryptoError::Assertion(why))
            );
        }
        // A browser can't claim the CLI origin, and a policy requiring the
        // CLI refuses browser approvals.
        let browser = pk.assert(RP, ORIGIN, b"d", UP_UV);
        assert!(verify_assertion(&cred, &browser, &expected(b"d", &[CLI_ORIGIN])).is_err());
    }

    #[test]
    fn another_key_or_tampering_fails() {
        let pk = SoftPasskey::new();
        let other = SoftPasskey::new();
        let a = pk.assert(RP, ORIGIN, b"d", UP_UV);
        let mut swapped = other.credential();
        swapped.credential_id = pk.credential().credential_id;
        assert_eq!(
            verify_assertion(&swapped, &a, &expected(b"d", &[ORIGIN])),
            Err(CryptoError::Assertion("signature doesn't verify"))
        );
        let mut tampered = a.clone();
        let mut auth = URL_SAFE_NO_PAD.decode(&a.authenticator_data).unwrap();
        auth[36] ^= 1; // the counter: covered by the signature
        tampered.authenticator_data = URL_SAFE_NO_PAD.encode(auth);
        assert!(verify_assertion(&pk.credential(), &tampered, &expected(b"d", &[ORIGIN])).is_err());
    }

    #[test]
    fn registration_responses_are_not_assertions() {
        let pk = SoftPasskey::new();
        let mut a = pk.assert(RP, ORIGIN, b"d", UP_UV);
        let cd = String::from_utf8(URL_SAFE_NO_PAD.decode(&a.client_data_json).unwrap())
            .unwrap()
            .replace("webauthn.get", "webauthn.create");
        a.client_data_json = URL_SAFE_NO_PAD.encode(cd);
        assert_eq!(
            verify_assertion(&pk.credential(), &a, &expected(b"d", &[ORIGIN])),
            Err(CryptoError::Assertion("not an assertion (type)"))
        );
    }
}
