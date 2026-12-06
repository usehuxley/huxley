//! Fingerprints: SHA-384 over a domain label, the suite and the public key.
//! What people compare out of band (the root fingerprint in the install
//! config, the UI, the portal and `huxley-agent status`) and what signatures
//! name their key by.

use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{CryptoError, DOMAIN, DeviceKemPublic, PublicKey, sha384};

/// Text prefix: "huxley agent fingerprint".
pub const PREFIX: &str = "hxaf_";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 48]);

impl Fingerprint {
    fn of(kind: &str, suite: &str, bytes: &[u8]) -> Self {
        Self(sha384(&[
            DOMAIN.as_bytes(),
            b"\nfingerprint ",
            kind.as_bytes(),
            b"\n",
            suite.as_bytes(),
            b"\n",
            bytes,
        ]))
    }

    pub(crate) fn of_signature_key(key: &PublicKey) -> Self {
        Self::of("signature", key.suite().id(), key.as_bytes())
    }

    pub(crate) fn of_kem_key(key: &DeviceKemPublic) -> Self {
        Self::of("kem", key.suite().id(), &key.to_bytes())
    }

    pub(crate) fn of_approver(json: &[u8]) -> Self {
        Self::of("approver", crate::approval::SUITE, json)
    }

    pub fn as_bytes(&self) -> &[u8; 48] {
        &self.0
    }

    /// Hex in groups of four, for reading aloud or comparing by eye.
    pub fn grouped_hex(&self) -> String {
        let hex = self.0.iter().fold(String::with_capacity(96), |mut out, b| {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
            out
        });
        hex.as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).expect("hex is ASCII"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PREFIX}{}", URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for Fingerprint {
    type Err = CryptoError;

    fn from_str(s: &str) -> Result<Self, CryptoError> {
        let raw = s
            .trim()
            .strip_prefix(PREFIX)
            .ok_or(CryptoError::Malformed("fingerprint (expected hxaf_…)"))?;
        let bytes = URL_SAFE_NO_PAD
            .decode(raw)
            .map_err(|_| CryptoError::Malformed("fingerprint"))?;
        let arr: [u8; 48] = bytes
            .try_into()
            .map_err(|_| CryptoError::Malformed("fingerprint length"))?;
        Ok(Self(arr))
    }
}

impl Serialize for Fingerprint {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use crate::{SignatureSuite, SigningKey};

    use super::*;

    #[test]
    fn round_trips_and_differs_per_key() {
        let a = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let b = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let fa = a.public().fingerprint();
        assert_ne!(fa, b.public().fingerprint());
        assert_eq!(fa.to_string().parse::<Fingerprint>().unwrap(), fa);
        assert!(fa.to_string().starts_with(PREFIX));
        assert_eq!(fa.grouped_hex().split(' ').count(), 24);
        assert!("hxfp_abc".parse::<Fingerprint>().is_err());
    }

    #[test]
    fn same_bytes_under_another_suite_fingerprint_differently() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let bytes = key.public().as_bytes().to_vec();
        let a = Fingerprint::of("signature", "ed25519+ml-dsa-87", &bytes);
        let b = Fingerprint::of("signature", "other", &bytes);
        let c = Fingerprint::of("kem", "ed25519+ml-dsa-87", &bytes);
        assert_ne!(a, b);
        assert_ne!(a, c);
    }
}
