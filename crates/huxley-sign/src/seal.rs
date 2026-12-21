//! `PAdES` seals (ADR-136): a certification signature over the whole final
//! PDF, as a detached CMS `SignedData` (`ETSI.CAdES.detached`): baseline
//! B-B, and B-T with an RFC 3161 timestamp on the signature value.
//!
//! Sealing is in three steps so the timestamp (network) can happen in
//! between: [`prepare`] adds the signature dictionary with placeholders
//! and fixes the byte ranges; [`signer_info`] signs their digest;
//! [`Prepared::finish`] writes the CMS into the hole.

use aws_lc_rs::signature as sig;
use der::asn1::{OctetString, SetOfVec};
use der::{Any, Decode as _, Encode as _};
use lopdf::{Dictionary, Document, Object, StringFormat, dictionary};
use time::OffsetDateTime;
use x509_cert::Certificate;
use x509_cert::attr::Attribute;
use x509_cert::spki::AlgorithmIdentifierOwned;

use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::{CmsVersion, ContentInfo};
use cms::signed_data::{
    CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo, SignerInfos,
};

use crate::keys::{Digest, SealKey};

pub mod oid {
    use der::oid::ObjectIdentifier as O;
    pub const DATA: O = O::new_unwrap("1.2.840.113549.1.7.1");
    pub const SIGNED_DATA: O = O::new_unwrap("1.2.840.113549.1.7.2");
    pub const CONTENT_TYPE: O = O::new_unwrap("1.2.840.113549.1.9.3");
    pub const MESSAGE_DIGEST: O = O::new_unwrap("1.2.840.113549.1.9.4");
    pub const SIGNING_CERTIFICATE_V2: O = O::new_unwrap("1.2.840.113549.1.9.16.2.47");
    pub const TIME_STAMP_TOKEN: O = O::new_unwrap("1.2.840.113549.1.9.16.2.14");
    pub const TST_INFO: O = O::new_unwrap("1.2.840.113549.1.9.16.1.4");
    pub const SHA256: O = O::new_unwrap("2.16.840.1.101.3.4.2.1");
    pub const SHA384: O = O::new_unwrap("2.16.840.1.101.3.4.2.2");
    pub const ECDSA_SHA256: O = O::new_unwrap("1.2.840.10045.4.3.2");
    pub const ECDSA_SHA384: O = O::new_unwrap("1.2.840.10045.4.3.3");
    pub const RSA_SHA256: O = O::new_unwrap("1.2.840.113549.1.1.11");
    pub const RSA: O = O::new_unwrap("1.2.840.113549.1.1.1");
    pub const EC_PUBLIC_KEY: O = O::new_unwrap("1.2.840.10045.2.1");
}

/// Bytes kept for the CMS (hex doubles it in the file).
const CONTENTS_BYTES: usize = 32 * 1024;
const RANGE_PLACEHOLDER: &[u8] = b"[0 1111111111 2222222222 3333333333]";

#[derive(Debug, thiserror::Error)]
pub enum SealError {
    #[error("the document can't be prepared for sealing: {0}")]
    Pdf(String),
    #[error("the signature doesn't fit in the space kept for it")]
    TooBig,
    #[error("encoding the signature failed: {0}")]
    Der(#[from] der::Error),
    #[error("timestamping failed: {0}")]
    Timestamp(String),
}

/// What the seal's dictionary says.
#[derive(Debug, Clone)]
pub struct SealInfo {
    /// Who sealed it (the instance's name).
    pub name: String,
    pub reason: String,
    pub location: String,
    pub at: OffsetDateTime,
}

/// A PDF with its signature hole.
#[derive(Debug, Clone)]
pub struct Prepared {
    pdf: Vec<u8>,
    /// Where `<` of `/Contents` is, and where the `>` after it ends.
    hole: (usize, usize),
}

impl Prepared {
    /// The digest of everything but the hole.
    pub fn digest(&self, d: Digest) -> Vec<u8> {
        d.hash(&[&self.pdf[..self.hole.0], &self.pdf[self.hole.1..]])
    }

    /// Writes the CMS into the hole.
    ///
    /// # Errors
    /// It doesn't fit.
    pub fn finish(mut self, cms: &[u8]) -> Result<Vec<u8>, SealError> {
        let hex = crate::keys::hex(cms);
        let room = self.hole.1 - self.hole.0 - 2;
        if hex.len() > room {
            return Err(SealError::TooBig);
        }
        self.pdf[self.hole.0 + 1..self.hole.0 + 1 + hex.len()].copy_from_slice(hex.as_bytes());
        Ok(self.pdf)
    }
}

fn find_all(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    hay.windows(needle.len())
        .enumerate()
        .filter_map(|(i, w)| (w == needle).then_some(i))
        .collect()
}

fn pdf_date(t: OffsetDateTime) -> String {
    let t = t.to_offset(time::UtcOffset::UTC);
    format!(
        "D:{:04}{:02}{:02}{:02}{:02}{:02}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

fn text(s: &str) -> Object {
    // UTF-16BE with a BOM, so any name prints.
    let mut bytes = vec![0xfe, 0xff];
    for u in s.encode_utf16() {
        bytes.extend(u.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

/// Adds an invisible certification signature field to `pdf` and returns
/// it with the byte ranges fixed and the hole for the CMS.
///
/// # Errors
/// The PDF can't be read or written.
#[allow(clippy::too_many_lines)]
pub fn prepare(pdf: &[u8], info: &SealInfo) -> Result<Prepared, SealError> {
    let err = |e: lopdf::Error| SealError::Pdf(e.to_string());
    let mut doc = Document::load_mem(pdf).map_err(err)?;
    let first_page = *doc
        .get_pages()
        .values()
        .next()
        .ok_or_else(|| SealError::Pdf("no pages".into()))?;

    let mut sig = Dictionary::new();
    sig.set("Type", Object::Name(b"Sig".to_vec()));
    sig.set("Filter", Object::Name(b"Adobe.PPKLite".to_vec()));
    sig.set("SubFilter", Object::Name(b"ETSI.CAdES.detached".to_vec()));
    sig.set("Name", text(&info.name));
    sig.set("Reason", text(&info.reason));
    sig.set("Location", text(&info.location));
    sig.set("M", Object::string_literal(pdf_date(info.at)));
    sig.set(
        "Reference",
        Object::Array(vec![Object::Dictionary(dictionary! {
            "Type" => "SigRef",
            "TransformMethod" => "DocMDP",
            "TransformParams" => dictionary! {
                "Type" => "TransformParams",
                "P" => 1,
                "V" => Object::Name(b"1.2".to_vec()),
            },
        })]),
    );
    sig.set(
        "ByteRange",
        Object::Array(vec![
            0.into(),
            Object::Integer(1_111_111_111),
            Object::Integer(2_222_222_222),
            Object::Integer(3_333_333_333),
        ]),
    );
    sig.set(
        "Contents",
        Object::String(vec![0; CONTENTS_BYTES], StringFormat::Hexadecimal),
    );
    let sig_id = doc.add_object(sig);

    let widget = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Sig",
        "T" => text("Huxley Seal"),
        "V" => sig_id,
        "Rect" => vec![0.into(), 0.into(), 0.into(), 0.into()],
        "F" => 132,
        "P" => first_page,
    });

    // The page's annotations.
    let annots = {
        let page = doc.get_dictionary(first_page).map_err(err)?;
        match page.get(b"Annots").ok().map(|a| doc.dereference(a)) {
            Some(Ok((_, Object::Array(a)))) => a.clone(),
            _ => Vec::new(),
        }
    };
    let mut annots = annots;
    annots.push(Object::Reference(widget));
    doc.get_dictionary_mut(first_page)
        .map_err(err)?
        .set("Annots", Object::Array(annots));

    // The form, and the catalog's permissions.
    let catalog = doc.catalog().map_err(err)?.clone();
    let mut form = match catalog.get(b"AcroForm").ok().map(|f| doc.dereference(f)) {
        Some(Ok((_, Object::Dictionary(d)))) => d.clone(),
        _ => Dictionary::new(),
    };
    let mut fields = match form.get(b"Fields").ok().map(|f| doc.dereference(f)) {
        Some(Ok((_, Object::Array(a)))) => a.clone(),
        _ => Vec::new(),
    };
    fields.push(Object::Reference(widget));
    form.set("Fields", Object::Array(fields));
    form.set("SigFlags", 3);
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(err)?;
    let cat = doc.get_dictionary_mut(root).map_err(err)?;
    cat.set("AcroForm", Object::Dictionary(form));
    cat.set("Perms", dictionary! { "DocMDP" => sig_id });

    let mut out = Vec::with_capacity(pdf.len() + CONTENTS_BYTES * 2 + 4096);
    doc.save_to(&mut out)
        .map_err(|e| SealError::Pdf(e.to_string()))?;

    let ranges = find_all(&out, RANGE_PLACEHOLDER);
    let mut zeros = vec![b'<'];
    zeros.extend(std::iter::repeat_n(b'0', CONTENTS_BYTES * 2));
    zeros.push(b'>');
    let holes = find_all(&out, &zeros);
    let ([range_at], [hole_at]) = (ranges.as_slice(), holes.as_slice()) else {
        return Err(SealError::Pdf(
            "the signature placeholders aren't unique".into(),
        ));
    };
    let hole = (*hole_at, hole_at + zeros.len());
    let range = format!("[0 {} {} {}]", hole.0, hole.1, out.len() - hole.1);
    if range.len() > RANGE_PLACEHOLDER.len() {
        return Err(SealError::Pdf("the document is too large".into()));
    }
    let padded = format!("{range:<width$}", width = RANGE_PLACEHOLDER.len());
    out[*range_at..range_at + RANGE_PLACEHOLDER.len()].copy_from_slice(padded.as_bytes());
    Ok(Prepared { pdf: out, hole })
}

fn digest_alg(d: Digest) -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid: match d {
            Digest::Sha256 => oid::SHA256,
            Digest::Sha384 => oid::SHA384,
        },
        parameters: None,
    }
}

fn attribute(oid: der::oid::ObjectIdentifier, value: Any) -> Result<Attribute, der::Error> {
    let mut values = SetOfVec::new();
    values.insert(value)?;
    Ok(Attribute { oid, values })
}

/// `SigningCertificateV2 ::= SEQUENCE { certs SEQUENCE OF ESSCertIDv2 }`
/// with one `ESSCertIDv2 { hashAlgorithm (sha256, the default, omitted),
/// certHash }`.
#[derive(der::Sequence)]
struct EssCertIdV2 {
    cert_hash: OctetString,
}
#[derive(der::Sequence)]
struct SigningCertificateV2 {
    certs: Vec<EssCertIdV2>,
}

/// Signs `digest` (of the PDF's byte ranges) with `key`: a `SignerInfo`
/// with the `PAdES` signed attributes.
///
/// # Errors
/// Encoding failed.
pub fn signer_info(key: &SealKey, digest: &[u8]) -> Result<SignerInfo, SealError> {
    let leaf = Certificate::from_der(&key.chain[0])?;
    let mut attrs = SetOfVec::new();
    attrs.insert(attribute(oid::CONTENT_TYPE, Any::encode_from(&oid::DATA)?)?)?;
    attrs.insert(attribute(
        oid::MESSAGE_DIGEST,
        Any::encode_from(&OctetString::new(digest.to_vec())?)?,
    )?)?;
    let ess = SigningCertificateV2 {
        certs: vec![EssCertIdV2 {
            cert_hash: OctetString::new(Digest::Sha256.hash(&[&key.chain[0]]))?,
        }],
    };
    attrs.insert(attribute(
        oid::SIGNING_CERTIFICATE_V2,
        Any::encode_from(&ess)?,
    )?)?;
    let signed = attrs.to_der()?;
    let signature = key.sign(&signed);
    Ok(SignerInfo {
        version: CmsVersion::V1,
        sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
            issuer: leaf.tbs_certificate().issuer().clone(),
            serial_number: leaf.tbs_certificate().serial_number().clone(),
        }),
        digest_alg: digest_alg(key.digest()),
        signed_attrs: Some(attrs),
        signature_algorithm: AlgorithmIdentifierOwned {
            oid: key.signature_oid(),
            parameters: if key.signature_oid() == oid::RSA_SHA256 {
                Some(Any::null())
            } else {
                None
            },
        },
        signature: OctetString::new(signature)?,
        unsigned_attrs: None,
    })
}

/// Adds a timestamp token (DER `ContentInfo`) as the signature's
/// `signatureTimeStampToken`.
///
/// # Errors
/// The token isn't DER.
pub fn add_timestamp(info: &mut SignerInfo, token: &[u8]) -> Result<(), SealError> {
    let mut attrs = SetOfVec::new();
    attrs.insert(attribute(oid::TIME_STAMP_TOKEN, Any::from_der(token)?)?)?;
    info.unsigned_attrs = Some(attrs);
    Ok(())
}

/// The CMS `ContentInfo` to put in the PDF.
///
/// # Errors
/// Encoding failed.
pub fn content_info(key: &SealKey, info: SignerInfo) -> Result<Vec<u8>, SealError> {
    let mut certs = Vec::new();
    for c in &key.chain {
        certs.push(CertificateChoices::Certificate(Certificate::from_der(c)?));
    }
    let mut digests = SetOfVec::new();
    digests.insert(digest_alg(key.digest()))?;
    let sd = SignedData {
        version: CmsVersion::V1,
        digest_algorithms: digests,
        encap_content_info: EncapsulatedContentInfo {
            econtent_type: oid::DATA,
            econtent: None,
        },
        certificates: Some(CertificateSet::try_from(certs)?),
        crls: None,
        signer_infos: SignerInfos::try_from(vec![info])?,
    };
    let ci = ContentInfo {
        content_type: oid::SIGNED_DATA,
        content: Any::encode_from(&sd)?,
    };
    Ok(ci.to_der()?)
}

/// Seals without a timestamp (B-B).
///
/// # Errors
/// Preparing or encoding failed.
pub fn seal(pdf: &[u8], key: &SealKey, info: &SealInfo) -> Result<Vec<u8>, SealError> {
    let prepared = prepare(pdf, info)?;
    let si = signer_info(key, &prepared.digest(key.digest()))?;
    let cms = content_info(key, si)?;
    prepared.finish(&cms)
}

/// What checking a seal found.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SealCheck {
    /// The signature covers the whole file and verifies with its
    /// certificate.
    pub valid: bool,
    /// The certificate's subject.
    pub signer: String,
    /// It carries an RFC 3161 timestamp.
    pub timestamped: bool,
}

/// Checks the last signature in `pdf`: its byte ranges cover the whole
/// file but the hole, the message digest matches, and the signature over
/// the signed attributes verifies with the embedded leaf certificate.
/// (It doesn't check the certificate's trust; readers do that.)
pub fn check(pdf: &[u8]) -> Option<SealCheck> {
    let at = find_all(pdf, b"/ByteRange").pop()?;
    let open = at + pdf[at..].iter().position(|&b| b == b'[')?;
    let close = open + pdf[open..].iter().position(|&b| b == b']')?;
    let nums: Vec<usize> = std::str::from_utf8(&pdf[open + 1..close])
        .ok()?
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let [0, a, b, c] = nums.as_slice() else {
        return None;
    };
    let (a, b, c) = (*a, *b, *c);
    if b + c != pdf.len() || a >= b || pdf.get(a) != Some(&b'<') || pdf.get(b - 1) != Some(&b'>') {
        return Some(SealCheck {
            valid: false,
            signer: String::new(),
            timestamped: false,
        });
    }
    let hex = std::str::from_utf8(&pdf[a + 1..b - 1]).ok()?;
    if hex.len() % 2 == 1 {
        return None;
    }
    let der = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<Vec<u8>, _>>()
        .ok()?;
    // The hole is zero-padded after the DER.
    let mut reader = der::SliceReader::new(&der).ok()?;
    let ci = <ContentInfo as der::Decode>::decode(&mut reader).ok()?;
    let sd: SignedData = ci.content.decode_as().ok()?;
    let si = sd.signer_infos.0.iter().next()?;
    let Some(CertificateChoices::Certificate(cert)) = sd.certificates.as_ref()?.0.iter().next()
    else {
        return None;
    };
    let signer = cert.tbs_certificate().subject().to_string();
    let digest = match si.digest_alg.oid {
        oid::SHA256 => Digest::Sha256,
        oid::SHA384 => Digest::Sha384,
        _ => return None,
    };
    let md = digest.hash(&[&pdf[..a], &pdf[b..]]);
    let attrs = si.signed_attrs.as_ref()?;
    let digest_ok = attrs.iter().any(|attr| {
        attr.oid == oid::MESSAGE_DIGEST
            && attr
                .values
                .iter()
                .next()
                .and_then(|v| v.decode_as::<OctetString>().ok())
                .is_some_and(|o| o.as_bytes() == md.as_slice())
    });
    let signed_attrs = attrs.to_der().ok()?;
    let spki = cert.tbs_certificate().subject_public_key_info();
    let public = spki.subject_public_key.raw_bytes();
    let alg: &dyn sig::VerificationAlgorithm = match si.signature_algorithm.oid {
        oid::ECDSA_SHA256 => &sig::ECDSA_P256_SHA256_ASN1,
        oid::ECDSA_SHA384 => &sig::ECDSA_P384_SHA384_ASN1,
        oid::RSA_SHA256 => &sig::RSA_PKCS1_2048_8192_SHA256,
        _ => return None,
    };
    let sig_ok = sig::UnparsedPublicKey::new(alg, public)
        .verify(&signed_attrs, si.signature.as_bytes())
        .is_ok();
    let timestamped = si
        .unsigned_attrs
        .as_ref()
        .is_some_and(|u| u.iter().any(|a| a.oid == oid::TIME_STAMP_TOKEN));
    Some(SealCheck {
        valid: digest_ok && sig_ok,
        signer,
        timestamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys;

    fn info() -> SealInfo {
        SealInfo {
            name: "Acme IT".into(),
            reason: "Signed with Huxley".into(),
            location: "huxley.example".into(),
            at: OffsetDateTime::now_utc(),
        }
    }

    #[test]
    fn a_sealed_pdf_checks_and_tampering_shows() {
        let m = keys::generate("Acme IT").unwrap();
        let key = SealKey::new(&m.pkcs8, m.chain.clone()).unwrap();
        let pdf = crate::pdf::tests::sample(&[([0.0, 0.0, 612.0, 792.0], 0)]);
        let sealed = seal(&pdf, &key, &info()).unwrap();
        let got = check(&sealed).unwrap();
        assert!(got.valid, "{got:?}");
        assert!(got.signer.contains("Acme IT Document Seal"));
        assert!(!got.timestamped);
        // Still a readable PDF with one page.
        assert_eq!(crate::pdf::inspect(&sealed).unwrap().pages.len(), 1);
        assert!(crate::pdf::inspect(&sealed).unwrap().signed);

        let mut tampered = sealed.clone();
        let i = find_all(&tampered, b"(Page 1)")[0];
        tampered[i + 1] = b'X';
        assert!(!check(&tampered).unwrap().valid);
    }

    #[test]
    fn rsa_keys_seal_too() {
        use aws_lc_rs::encoding::AsDer as _;
        let rsa = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap();
        let pkcs8 = rsa.as_der().unwrap();
        let kp = rcgen::KeyPair::try_from(pkcs8.as_ref()).unwrap();
        let cert = rcgen::CertificateParams::new(vec![])
            .unwrap()
            .self_signed(&kp)
            .unwrap();
        let key = SealKey::new(pkcs8.as_ref(), vec![cert.der().to_vec()]).unwrap();
        let pdf = crate::pdf::tests::sample(&[([0.0, 0.0, 612.0, 792.0], 0)]);
        let sealed = seal(&pdf, &key, &info()).unwrap();
        assert!(check(&sealed).unwrap().valid);
    }
}
