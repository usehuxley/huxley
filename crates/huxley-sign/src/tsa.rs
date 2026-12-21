//! RFC 3161 timestamps for seals (`PAdES` B-T): the SHA-256 of the
//! signature value is sent to the operator's timestamp authority, and the
//! token it returns is checked (granted, our imprint, our nonce) before
//! it's embedded.

use std::time::Duration;

use der::asn1::{GeneralizedTime, Int, OctetString};
use der::{Any, Decode as _, Encode as _, Sequence};
use x509_cert::spki::AlgorithmIdentifierOwned;

use crate::seal::{SealError, oid};

#[derive(Sequence, Clone, Debug)]
struct MessageImprint {
    hash_algorithm: AlgorithmIdentifierOwned,
    hashed_message: OctetString,
}

#[derive(Sequence)]
struct TimeStampReq {
    version: u8,
    message_imprint: MessageImprint,
    #[asn1(optional = "true")]
    req_policy: Option<der::oid::ObjectIdentifier>,
    #[asn1(optional = "true")]
    nonce: Option<Int>,
    cert_req: bool,
}

#[derive(Sequence)]
struct PkiStatusInfo {
    status: u8,
    #[asn1(optional = "true")]
    status_string: Option<Any>,
    #[asn1(optional = "true")]
    fail_info: Option<Any>,
}

#[derive(Sequence)]
struct TimeStampResp {
    status: PkiStatusInfo,
    #[asn1(optional = "true")]
    time_stamp_token: Option<Any>,
}

/// `Accuracy ::= SEQUENCE { seconds INTEGER OPTIONAL, millis [0]
/// INTEGER OPTIONAL, micros [1] INTEGER OPTIONAL }`.
#[derive(Sequence)]
struct Accuracy {
    #[asn1(optional = "true")]
    seconds: Option<Int>,
    #[asn1(context_specific = "0", tag_mode = "IMPLICIT", optional = "true")]
    millis: Option<Int>,
    #[asn1(context_specific = "1", tag_mode = "IMPLICIT", optional = "true")]
    micros: Option<Int>,
}

#[derive(Sequence)]
struct TstInfo {
    version: u8,
    policy: der::oid::ObjectIdentifier,
    message_imprint: MessageImprint,
    serial_number: Int,
    gen_time: GeneralizedTime,
    #[asn1(optional = "true")]
    accuracy: Option<Accuracy>,
    #[asn1(default = "Default::default")]
    ordering: bool,
    #[asn1(optional = "true")]
    nonce: Option<Int>,
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT", optional = "true")]
    tsa: Option<Any>,
    #[asn1(context_specific = "1", tag_mode = "IMPLICIT", optional = "true")]
    extensions: Option<Vec<Any>>,
}

/// Most bytes accepted from a timestamp authority.
const MAX_REPLY: usize = 64 * 1024;

fn request(signature: &[u8], nonce: &[u8]) -> Result<Vec<u8>, SealError> {
    let req = TimeStampReq {
        version: 1,
        message_imprint: MessageImprint {
            hash_algorithm: AlgorithmIdentifierOwned {
                oid: oid::SHA256,
                parameters: None,
            },
            hashed_message: OctetString::new(crate::keys::Digest::Sha256.hash(&[signature]))?,
        },
        req_policy: None,
        nonce: Some(Int::new(nonce)?),
        cert_req: true,
    };
    Ok(req.to_der()?)
}

/// Reads a reply: the token (`ContentInfo` DER) when it's granted and
/// stamps `signature` with `nonce`.
fn token(reply: &[u8], signature: &[u8], nonce: &[u8]) -> Result<Vec<u8>, SealError> {
    let bad = |m: &str| SealError::Timestamp(m.to_owned());
    let resp =
        TimeStampResp::from_der(reply).map_err(|_| bad("the reply isn't a timestamp response"))?;
    if resp.status.status > 1 {
        return Err(bad(&format!(
            "the authority refused (status {})",
            resp.status.status
        )));
    }
    let token = resp
        .time_stamp_token
        .ok_or_else(|| bad("the reply has no token"))?;
    let ci: cms::content_info::ContentInfo =
        token.decode_as().map_err(|_| bad("the token isn't CMS"))?;
    let sd: cms::signed_data::SignedData = ci
        .content
        .decode_as()
        .map_err(|_| bad("the token isn't signed data"))?;
    if sd.encap_content_info.econtent_type != oid::TST_INFO {
        return Err(bad("the token isn't a timestamp"));
    }
    let content = sd
        .encap_content_info
        .econtent
        .ok_or_else(|| bad("the token is empty"))?;
    let octets: OctetString = content
        .decode_as()
        .map_err(|_| bad("the token is malformed"))?;
    let tst =
        TstInfo::from_der(octets.as_bytes()).map_err(|_| bad("the timestamp is malformed"))?;
    if tst.message_imprint.hashed_message.as_bytes()
        != crate::keys::Digest::Sha256.hash(&[signature])
    {
        return Err(bad("the timestamp is for something else"));
    }
    let want = Int::new(nonce).map_err(|_| bad("nonce"))?;
    if tst.nonce.as_ref() != Some(&want) {
        return Err(bad("the timestamp's nonce doesn't match"));
    }
    Ok(token.to_der()?)
}

/// Asks the authority at `url` to timestamp `signature`.
///
/// # Errors
/// The request failed, or the reply wasn't a good token for it.
pub async fn stamp(url: &str, signature: &[u8]) -> Result<Vec<u8>, SealError> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| SealError::Timestamp(e.to_string()))?;
    nonce[0] &= 0x7f;
    nonce[0] |= 0x01;
    let body = request(signature, &nonce)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .map_err(|e| SealError::Timestamp(e.to_string()))?;
    let resp = client
        .post(url)
        .header("content-type", "application/timestamp-query")
        .body(body)
        .send()
        .await
        .map_err(|e| SealError::Timestamp(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(SealError::Timestamp(format!(
            "the authority answered {}",
            resp.status()
        )));
    }
    if resp.content_length().is_some_and(|n| n > MAX_REPLY as u64) {
        return Err(SealError::Timestamp("the reply is too large".into()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| SealError::Timestamp(e.to_string()))?;
    if bytes.len() > MAX_REPLY {
        return Err(SealError::Timestamp("the reply is too large".into()));
    }
    token(&bytes, signature, &nonce)
}

#[cfg(test)]
pub(crate) mod testing {
    //! A tiny timestamp authority for tests: signs `TSTInfo` with a
    //! generated key.
    use super::*;
    use crate::keys::SealKey;
    use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
    use cms::content_info::{CmsVersion, ContentInfo};
    use cms::signed_data::{
        CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo,
        SignerInfos,
    };
    use der::asn1::SetOfVec;
    use x509_cert::Certificate;
    use x509_cert::attr::Attribute;

    pub(crate) fn reply(req: &[u8], key: &SealKey) -> Vec<u8> {
        let req = TimeStampReq::from_der(req).unwrap();
        let tst = TstInfo {
            version: 1,
            policy: der::oid::ObjectIdentifier::new_unwrap("1.2.3.4"),
            message_imprint: req.message_imprint,
            serial_number: Int::new(&[1]).unwrap(),
            gen_time: GeneralizedTime::from_unix_duration(std::time::Duration::from_hours(500_000))
                .unwrap(),
            accuracy: None,
            ordering: false,
            nonce: req.nonce,
            tsa: None,
            extensions: None,
        };
        let tst_der = tst.to_der().unwrap();
        let mut attrs = SetOfVec::new();
        let mut v = SetOfVec::new();
        v.insert(Any::encode_from(&oid::TST_INFO).unwrap()).unwrap();
        attrs
            .insert(Attribute {
                oid: oid::CONTENT_TYPE,
                values: v,
            })
            .unwrap();
        let mut v = SetOfVec::new();
        v.insert(
            Any::encode_from(
                &OctetString::new(crate::keys::Digest::Sha256.hash(&[&tst_der])).unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        attrs
            .insert(Attribute {
                oid: oid::MESSAGE_DIGEST,
                values: v,
            })
            .unwrap();
        let sig = key.sign(&attrs.to_der().unwrap());
        let leaf = Certificate::from_der(&key.chain[0]).unwrap();
        let si = SignerInfo {
            version: CmsVersion::V1,
            sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
                issuer: leaf.tbs_certificate().issuer().clone(),
                serial_number: leaf.tbs_certificate().serial_number().clone(),
            }),
            digest_alg: AlgorithmIdentifierOwned {
                oid: oid::SHA256,
                parameters: None,
            },
            signed_attrs: Some(attrs),
            signature_algorithm: AlgorithmIdentifierOwned {
                oid: oid::ECDSA_SHA256,
                parameters: None,
            },
            signature: OctetString::new(sig).unwrap(),
            unsigned_attrs: None,
        };
        let mut digests = SetOfVec::new();
        digests
            .insert(AlgorithmIdentifierOwned {
                oid: oid::SHA256,
                parameters: None,
            })
            .unwrap();
        let sd = SignedData {
            version: CmsVersion::V3,
            digest_algorithms: digests,
            encap_content_info: EncapsulatedContentInfo {
                econtent_type: oid::TST_INFO,
                econtent: Some(Any::encode_from(&OctetString::new(tst_der).unwrap()).unwrap()),
            },
            certificates: Some(
                CertificateSet::try_from(vec![CertificateChoices::Certificate(leaf)]).unwrap(),
            ),
            crls: None,
            signer_infos: SignerInfos::try_from(vec![si]).unwrap(),
        };
        let ci = ContentInfo {
            content_type: oid::SIGNED_DATA,
            content: Any::encode_from(&sd).unwrap(),
        };
        let resp = TimeStampResp {
            status: PkiStatusInfo {
                status: 0,
                status_string: None,
                fail_info: None,
            },
            time_stamp_token: Some(Any::encode_from(&ci).unwrap()),
        };
        resp.to_der().unwrap()
    }

    #[test]
    fn a_granted_token_for_our_signature_is_accepted() {
        let m = crate::keys::generate("TSA").unwrap();
        let key = SealKey::new(&m.pkcs8, m.chain).unwrap();
        let nonce = [0x11; 8];
        let req = request(b"signature", &nonce).unwrap();
        let rep = reply(&req, &key);
        token(&rep, b"signature", &nonce).unwrap();
        assert!(token(&rep, b"other", &nonce).is_err());
        assert!(token(&rep, b"signature", &[0x12; 8]).is_err());
        assert!(token(b"junk", b"signature", &nonce).is_err());
    }

    #[test]
    fn a_real_authoritys_token_is_read() {
        // DigiCert's reply to `openssl ts -query -data digicert.data
        // -sha256 -cert` (nonce 0x50FDEA51DE772138), 2026-12-21.
        let reply = include_bytes!("../tests/fixtures/digicert.tsr");
        let data = include_bytes!("../tests/fixtures/digicert.data");
        let nonce = [0x50, 0xfd, 0xea, 0x51, 0xde, 0x77, 0x21, 0x38];
        let token = token(reply, data, &nonce).unwrap();
        assert!(token.len() > 1000);
        assert!(super::token(reply, data, &[1, 2, 3]).is_err());
    }
}
