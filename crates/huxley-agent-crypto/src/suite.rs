//! Suite identifiers. Every signature, ciphertext and fingerprint names its
//! suite, so algorithms can be replaced by policy (§6.10.3.8, "Agility").

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::CryptoError;

/// A hybrid signature suite: a classical half and a post-quantum half,
/// both required.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignatureSuite {
    /// Org roots in offline mode and Huxley's TUF root.
    Ed25519SlhDsaSha2_256s,
    /// Org roots held in a KMS that can't sign with Ed25519. The classical
    /// half is ECDSA P-384 with SHA-384, DER-encoded. Signing happens in the
    /// KMS, so this crate only verifies the classical half.
    P384SlhDsaSha2_256s,
    /// The dispatch key, TUF online roles and release signatures.
    Ed25519MlDsa87,
}

impl SignatureSuite {
    pub const ALL: [Self; 3] = [
        Self::Ed25519SlhDsaSha2_256s,
        Self::P384SlhDsaSha2_256s,
        Self::Ed25519MlDsa87,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Ed25519SlhDsaSha2_256s => "ed25519+slh-dsa-sha2-256s",
            Self::P384SlhDsaSha2_256s => "p384+slh-dsa-sha2-256s",
            Self::Ed25519MlDsa87 => "ed25519+ml-dsa-87",
        }
    }

    pub(crate) const fn classical(self) -> Classical {
        match self {
            Self::Ed25519SlhDsaSha2_256s | Self::Ed25519MlDsa87 => Classical::Ed25519,
            Self::P384SlhDsaSha2_256s => Classical::P384,
        }
    }

    pub(crate) const fn post_quantum(self) -> PostQuantum {
        match self {
            Self::Ed25519SlhDsaSha2_256s | Self::P384SlhDsaSha2_256s => {
                PostQuantum::SlhDsaSha2_256s
            }
            Self::Ed25519MlDsa87 => PostQuantum::MlDsa87,
        }
    }

    /// Length of the public key: both halves, concatenated.
    pub(crate) const fn public_len(self) -> usize {
        self.classical().public_len() + self.post_quantum().public_len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Classical {
    Ed25519,
    P384,
}

impl Classical {
    pub(crate) const fn public_len(self) -> usize {
        match self {
            Self::Ed25519 => 32,
            // Uncompressed SEC1 point.
            Self::P384 => 97,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PostQuantum {
    SlhDsaSha2_256s,
    MlDsa87,
}

impl PostQuantum {
    pub(crate) const fn public_len(self) -> usize {
        match self {
            Self::SlhDsaSha2_256s => 64,
            Self::MlDsa87 => 2592,
        }
    }

    pub(crate) const fn signature_len(self) -> usize {
        match self {
            Self::SlhDsaSha2_256s => 29_792,
            Self::MlDsa87 => 4627,
        }
    }

    pub(crate) const fn seed_len(self) -> usize {
        match self {
            // sk_seed, sk_prf, pk_seed (FIPS 205 slh_keygen_internal).
            Self::SlhDsaSha2_256s => 96,
            // ξ (FIPS 204 ML-DSA.KeyGen_internal).
            Self::MlDsa87 => 32,
        }
    }
}

/// A hybrid key-encapsulation suite, for secrets sealed to a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KemSuite {
    X25519MlKem1024,
}

impl KemSuite {
    pub const fn id(self) -> &'static str {
        match self {
            Self::X25519MlKem1024 => "x25519+ml-kem-1024",
        }
    }
}

macro_rules! text_id {
    ($ty:ty, $($variant:path),+) => {
        impl fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.id())
            }
        }

        impl FromStr for $ty {
            type Err = CryptoError;

            fn from_str(s: &str) -> Result<Self, CryptoError> {
                $(if s == $variant.id() { return Ok($variant); })+
                Err(CryptoError::UnknownSuite(s.chars().take(64).collect()))
            }
        }

        impl Serialize for $ty {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.id())
            }
        }

        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

text_id!(
    SignatureSuite,
    SignatureSuite::Ed25519SlhDsaSha2_256s,
    SignatureSuite::P384SlhDsaSha2_256s,
    SignatureSuite::Ed25519MlDsa87
);
text_id!(KemSuite, KemSuite::X25519MlKem1024);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for suite in SignatureSuite::ALL {
            assert_eq!(suite.id().parse::<SignatureSuite>().unwrap(), suite);
            let json = serde_json::to_string(&suite).unwrap();
            assert_eq!(
                serde_json::from_str::<SignatureSuite>(&json).unwrap(),
                suite
            );
        }
        assert_eq!(
            "x25519+ml-kem-1024".parse::<KemSuite>().unwrap(),
            KemSuite::X25519MlKem1024
        );
    }

    #[test]
    fn unknown_suites_are_refused() {
        for bad in ["ed25519+ml-dsa-65", "ed25519", "", "ED25519+ML-DSA-87"] {
            assert!(matches!(
                bad.parse::<SignatureSuite>(),
                Err(CryptoError::UnknownSuite(_))
            ));
        }
    }
}
