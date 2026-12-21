//! The identity key in a TPM 2.0, in safe Rust: three commands, marshalled
//! here, over the kernel's resource manager (`/dev/tpmrm0` on Linux).
//!
//! The key is a **primary** key under the owner hierarchy: an ECC P-256
//! signing key the TPM derives from its owner seed and our template
//! (including a Huxley-specific `unique` value). It's made inside the TPM
//! and can't leave it (`fixedTPM`, `fixedParent`), and the same template
//! gives the same key after every restart, so nothing is stored. Clearing
//! the TPM changes the seed, and with it the key: the core notices (the
//! public key isn't the one it enrolled with) and stops.
//!
//! Commands: `TPM2_CreatePrimary` (once per start), `TPM2_Sign` (an
//! unrestricted key signs an external SHA-256 digest, with a null
//! ticket), `TPM2_FlushContext` (on drop). The owner hierarchy's
//! authorization must be empty, as it is unless an administrator set one;
//! otherwise there's no TPM key and the agent uses a key file.
//!
//! [`endorsement_key`] reads the TPM's endorsement key for clone detection
//! (§6.10.4.4): `TPM2_CreatePrimary` under the endorsement hierarchy with
//! the TCG's standard ECC P-256 EK template (EK Credential Profile,
//! template L-2), which gives the same key every time on the same TPM, and
//! a different one on every other. Only its public point is kept; the key
//! is flushed at once.

use std::io::{Read as _, Write as _};
use std::sync::Mutex;

use anyhow::{Context as _, bail, ensure};

use crate::identity::{Backing, IdentityKey};

const TPM_ST_NO_SESSIONS: u16 = 0x8001;
const TPM_ST_SESSIONS: u16 = 0x8002;
const TPM_ST_HASHCHECK: u16 = 0x8024;
const TPM_CC_CREATE_PRIMARY: u32 = 0x0000_0131;
const TPM_CC_SIGN: u32 = 0x0000_015D;
const TPM_CC_FLUSH_CONTEXT: u32 = 0x0000_0165;
const TPM_RH_OWNER: u32 = 0x4000_0001;
const TPM_RH_NULL: u32 = 0x4000_0007;
const TPM_RH_ENDORSEMENT: u32 = 0x4000_000B;
const TPM_ALG_AES: u16 = 0x0006;
const TPM_ALG_CFB: u16 = 0x0043;
/// The EK template's attributes: fixedTPM | fixedParent |
/// sensitiveDataOrigin | adminWithPolicy | restricted | decrypt.
const EK_ATTRIBUTES: u32 = (1 << 1) | (1 << 4) | (1 << 5) | (1 << 7) | (1 << 16) | (1 << 17);
/// The EK template's policy: `PolicySecret(TPM_RH_ENDORSEMENT)`, SHA-256.
const EK_POLICY: [u8; 32] = [
    0x83, 0x71, 0x97, 0x67, 0x44, 0x84, 0xB3, 0xF8, 0x1A, 0x90, 0xCC, 0x8D, 0x46, 0xA5, 0xD7, 0x24,
    0xFD, 0x52, 0xD7, 0x6E, 0x06, 0x52, 0x0B, 0x64, 0xF2, 0xA1, 0xDA, 0x1B, 0x33, 0x14, 0x69, 0xAA,
];
const TPM_RS_PW: u32 = 0x4000_0009;
const TPM_ALG_ECC: u16 = 0x0023;
const TPM_ALG_SHA256: u16 = 0x000B;
const TPM_ALG_NULL: u16 = 0x0010;
const TPM_ALG_ECDSA: u16 = 0x0018;
const TPM_ECC_NIST_P256: u16 = 0x0003;
/// fixedTPM | fixedParent | sensitiveDataOrigin | userWithAuth | noDA | sign.
const ATTRIBUTES: u32 = (1 << 1) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 10) | (1 << 18);
/// The largest response we read.
const MAX_RESPONSE: usize = 4096;

/// Sends one command and returns the response.
pub trait Transport: Send {
    fn transmit(&mut self, command: &[u8]) -> anyhow::Result<Vec<u8>>;
}

/// The kernel's TPM resource manager. Transient objects live as long as
/// the file is open, so it stays open with the key.
#[derive(Debug)]
pub struct Device(std::fs::File);

impl Device {
    pub const PATH: &'static str = "/dev/tpmrm0";

    /// The resource manager, if this machine has one we can open.
    pub fn open() -> Option<Self> {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(Self::PATH)
            .ok()
            .map(Self)
    }
}

impl Transport for Device {
    fn transmit(&mut self, command: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.0.write_all(command)?;
        let mut buf = vec![0u8; MAX_RESPONSE];
        let n = self.0.read(&mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }
}

/// The TPM simulator's TCP protocol (`swtpm socket --server type=tcp`):
/// for tests.
#[derive(Debug)]
pub struct Simulator(std::net::TcpStream);

impl Simulator {
    pub fn connect(address: &str) -> anyhow::Result<Self> {
        let stream = std::net::TcpStream::connect(address)?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        Ok(Self(stream))
    }
}

impl Transport for Simulator {
    fn transmit(&mut self, command: &[u8]) -> anyhow::Result<Vec<u8>> {
        const TPM_SEND_COMMAND: u32 = 8;
        let mut framed = TPM_SEND_COMMAND.to_be_bytes().to_vec();
        framed.push(0); // locality
        framed.extend_from_slice(&u32::try_from(command.len())?.to_be_bytes());
        framed.extend_from_slice(command);
        self.0.write_all(&framed)?;
        let mut len = [0u8; 4];
        self.0.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        ensure!(len <= MAX_RESPONSE, "the TPM's response is too long");
        let mut response = vec![0u8; len];
        self.0.read_exact(&mut response)?;
        let mut ack = [0u8; 4];
        self.0.read_exact(&mut ack)?;
        Ok(response)
    }
}

/// A command being marshalled (big-endian).
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    /// A TPM2B: a u16 size, then the bytes.
    fn sized(&mut self, bytes: &[u8]) -> &mut Self {
        self.u16(u16::try_from(bytes.len()).unwrap_or(u16::MAX));
        self.0.extend_from_slice(bytes);
        self
    }
}

/// A command: header, handles, the password session (empty), parameters.
fn command(code: u32, handles: &[u32], with_session: bool, params: &[u8]) -> Vec<u8> {
    let mut body = Out(Vec::new());
    for h in handles {
        body.u32(*h);
    }
    if with_session {
        // TPMS_AUTH_COMMAND: TPM_RS_PW, empty nonce, no attributes, empty
        // password.
        let mut session = Out(Vec::new());
        session.u32(TPM_RS_PW).sized(&[]).u8(0).sized(&[]);
        body.u32(u32::try_from(session.0.len()).unwrap_or(0));
        body.0.extend_from_slice(&session.0);
    }
    body.0.extend_from_slice(params);
    let mut out = Out(Vec::new());
    out.u16(if with_session {
        TPM_ST_SESSIONS
    } else {
        TPM_ST_NO_SESSIONS
    })
    .u32(u32::try_from(10 + body.0.len()).unwrap_or(0))
    .u32(code);
    out.0.extend_from_slice(&body.0);
    out.0
}

/// A response being read.
struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> anyhow::Result<&'a [u8]> {
        ensure!(self.0.len() >= n, "the TPM's response is too short");
        let data: &'a [u8] = self.0;
        let (head, rest) = data.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u16(&mut self) -> anyhow::Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> anyhow::Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }
    fn sized(&mut self) -> anyhow::Result<&'a [u8]> {
        let n = self.u16()? as usize;
        self.take(n)
    }
}

/// The response's parameters after its header (and the parameter size,
/// for commands with sessions); an error for a non-zero response code.
fn check(
    response: &[u8],
    with_session: bool,
    handles: usize,
) -> anyhow::Result<(Vec<u32>, Vec<u8>)> {
    let mut r = In(response);
    let _tag = r.u16()?;
    let size = r.u32()? as usize;
    let code = r.u32()?;
    if code != 0 {
        bail!("the TPM refused (response code {code:#x})");
    }
    ensure!(
        size == response.len(),
        "the TPM's response has the wrong size"
    );
    let mut out = Vec::new();
    for _ in 0..handles {
        out.push(r.u32()?);
    }
    let params = if with_session {
        let n = r.u32()? as usize;
        r.take(n)?.to_vec()
    } else {
        r.0.to_vec()
    };
    Ok((out, params))
}

/// The Huxley-specific template's `unique` value, so the key isn't the one
/// another program gets with an otherwise identical template.
fn unique() -> [u8; 32] {
    let digest =
        aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, b"huxley-agent identity key v1");
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

fn create_primary_params() -> Vec<u8> {
    // TPM2B_SENSITIVE_CREATE: empty userAuth and data.
    let mut sensitive = Out(Vec::new());
    sensitive.sized(&[]).sized(&[]);
    // TPMT_PUBLIC: ECC P-256, ECDSA/SHA-256, an unrestricted signing key.
    let mut public = Out(Vec::new());
    public
        .u16(TPM_ALG_ECC)
        .u16(TPM_ALG_SHA256)
        .u32(ATTRIBUTES)
        .sized(&[]) // authPolicy
        .u16(TPM_ALG_NULL) // symmetric
        .u16(TPM_ALG_ECDSA)
        .u16(TPM_ALG_SHA256) // scheme
        .u16(TPM_ECC_NIST_P256)
        .u16(TPM_ALG_NULL) // kdf
        .sized(&unique())
        .sized(&[0u8; 32]);
    let mut params = Out(Vec::new());
    params
        .sized(&sensitive.0)
        .sized(&public.0)
        .sized(&[]) // outsideInfo
        .u32(0); // creationPCR: none
    params.0
}

/// `TPM2_CreatePrimary`'s parameters for the standard ECC P-256 EK.
fn create_ek_params() -> Vec<u8> {
    let mut sensitive = Out(Vec::new());
    sensitive.sized(&[]).sized(&[]);
    let mut public = Out(Vec::new());
    public
        .u16(TPM_ALG_ECC)
        .u16(TPM_ALG_SHA256)
        .u32(EK_ATTRIBUTES)
        .sized(&EK_POLICY)
        .u16(TPM_ALG_AES) // symmetric: AES-128-CFB
        .u16(128)
        .u16(TPM_ALG_CFB)
        .u16(TPM_ALG_NULL) // scheme
        .u16(TPM_ECC_NIST_P256)
        .u16(TPM_ALG_NULL) // kdf
        .sized(&[0u8; 32])
        .sized(&[0u8; 32]);
    let mut params = Out(Vec::new());
    params
        .sized(&sensitive.0)
        .sized(&public.0)
        .sized(&[]) // outsideInfo
        .u32(0); // creationPCR: none
    params.0
}

/// The point in the EK's `TPMT_PUBLIC`, as SEC1 uncompressed bytes.
fn ek_point_of(public: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut r = In(public);
    ensure!(r.u16()? == TPM_ALG_ECC, "not an ECC key");
    let _name_alg = r.u16()?;
    let _attributes = r.u32()?;
    let _policy = r.sized()?;
    ensure!(r.u16()? == TPM_ALG_AES, "unexpected symmetric algorithm");
    let _bits = r.u16()?;
    let _mode = r.u16()?;
    ensure!(r.u16()? == TPM_ALG_NULL, "unexpected scheme");
    ensure!(r.u16()? == TPM_ECC_NIST_P256, "not P-256");
    ensure!(r.u16()? == TPM_ALG_NULL, "unexpected KDF");
    let x = r.sized()?;
    let y = r.sized()?;
    ensure!(
        x.len() == 32 && y.len() == 32,
        "the point isn't P-256's size"
    );
    let mut point = vec![0x04];
    point.extend_from_slice(x);
    point.extend_from_slice(y);
    Ok(point)
}

/// The public point of the TPM's endorsement key behind `transport`. The
/// endorsement hierarchy's authorization must be empty, as it is unless an
/// administrator set one.
pub fn endorsement_key(transport: &mut dyn Transport) -> anyhow::Result<Vec<u8>> {
    let cmd = command(
        TPM_CC_CREATE_PRIMARY,
        &[TPM_RH_ENDORSEMENT],
        true,
        &create_ek_params(),
    );
    let response = transport.transmit(&cmd).context("talking to the TPM")?;
    let (handles, params) = check(&response, true, 1)?;
    let point = In(&params).sized().and_then(ek_point_of);
    let flush = command(TPM_CC_FLUSH_CONTEXT, &[], false, &handles[0].to_be_bytes());
    let _ = transport.transmit(&flush);
    point
}

/// The ECC point in a `TPMT_PUBLIC` (after the parts we asked for).
fn point_of(public: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut r = In(public);
    ensure!(r.u16()? == TPM_ALG_ECC, "not an ECC key");
    let _name_alg = r.u16()?;
    let _attributes = r.u32()?;
    let _policy = r.sized()?;
    ensure!(r.u16()? == TPM_ALG_NULL, "unexpected symmetric algorithm");
    ensure!(r.u16()? == TPM_ALG_ECDSA, "unexpected scheme");
    let _hash = r.u16()?;
    ensure!(r.u16()? == TPM_ECC_NIST_P256, "not P-256");
    ensure!(r.u16()? == TPM_ALG_NULL, "unexpected KDF");
    let x = r.sized()?;
    let y = r.sized()?;
    ensure!(
        x.len() == 32 && y.len() == 32,
        "the point isn't P-256's size"
    );
    let mut point = vec![0x04];
    point.extend_from_slice(x);
    point.extend_from_slice(y);
    Ok(point)
}

/// An ASN.1 DER INTEGER from big-endian bytes.
fn der_integer(bytes: &[u8]) -> Vec<u8> {
    let trimmed: &[u8] = {
        let start = bytes
            .iter()
            .position(|b| *b != 0)
            .unwrap_or(bytes.len().saturating_sub(1));
        &bytes[start.min(bytes.len().saturating_sub(1))..]
    };
    let mut out = vec![0x02];
    let pad = trimmed.first().is_some_and(|b| b & 0x80 != 0);
    out.push(u8::try_from(trimmed.len() + usize::from(pad)).unwrap_or(0));
    if pad {
        out.push(0);
    }
    out.extend_from_slice(trimmed);
    out
}

/// `ECDSA-Sig-Value ::= SEQUENCE { r INTEGER, s INTEGER }`.
pub(crate) fn der_signature(r: &[u8], s: &[u8]) -> Vec<u8> {
    let mut body = der_integer(r);
    body.extend(der_integer(s));
    let mut out = vec![0x30, u8::try_from(body.len()).unwrap_or(0)];
    out.extend(body);
    out
}

/// The identity key in the TPM.
pub struct TpmKey {
    tpm: Mutex<Box<dyn Transport>>,
    handle: u32,
    public: Vec<u8>,
}

impl std::fmt::Debug for TpmKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TpmKey")
            .field("handle", &self.handle)
            .finish_non_exhaustive()
    }
}

impl TpmKey {
    /// Makes (or re-derives) the identity key in the TPM behind `transport`.
    pub fn open(mut transport: Box<dyn Transport>) -> anyhow::Result<Self> {
        let cmd = command(
            TPM_CC_CREATE_PRIMARY,
            &[TPM_RH_OWNER],
            true,
            &create_primary_params(),
        );
        let response = transport.transmit(&cmd).context("talking to the TPM")?;
        let (handles, params) = check(&response, true, 1)?;
        let mut r = In(&params);
        let public = point_of(r.sized()?)?;
        Ok(Self {
            tpm: Mutex::new(transport),
            handle: handles[0],
            public,
        })
    }
}

impl IdentityKey for TpmKey {
    fn public_key(&self) -> &[u8] {
        &self.public
    }

    fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, message);
        let mut params = Out(Vec::new());
        params
            .sized(digest.as_ref())
            .u16(TPM_ALG_ECDSA)
            .u16(TPM_ALG_SHA256)
            // A null ticket: an unrestricted key signs external digests.
            .u16(TPM_ST_HASHCHECK)
            .u32(TPM_RH_NULL)
            .sized(&[]);
        let cmd = command(TPM_CC_SIGN, &[self.handle], true, &params.0);
        let response = self
            .tpm
            .lock()
            .map_err(|_| anyhow::anyhow!("the TPM is in use elsewhere"))?
            .transmit(&cmd)?;
        let (_, params) = check(&response, true, 0)?;
        let mut r = In(&params);
        ensure!(
            r.u16()? == TPM_ALG_ECDSA,
            "the TPM signed with another scheme"
        );
        let _hash = r.u16()?;
        let sig_r = r.sized()?.to_vec();
        let sig_s = r.sized()?;
        Ok(der_signature(&sig_r, sig_s))
    }

    fn backing(&self) -> Backing {
        Backing::Tpm
    }
}

impl Drop for TpmKey {
    fn drop(&mut self) {
        let cmd = command(TPM_CC_FLUSH_CONTEXT, &[], false, &self.handle.to_be_bytes());
        if let Ok(mut tpm) = self.tpm.lock() {
            let _ = tpm.transmit(&cmd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_integers_are_minimal_and_positive() {
        assert_eq!(der_integer(&[0x00, 0x01]), vec![0x02, 0x01, 0x01]);
        assert_eq!(der_integer(&[0x80]), vec![0x02, 0x02, 0x00, 0x80]);
        assert_eq!(der_integer(&[0x00, 0x00]), vec![0x02, 0x01, 0x00]);
        assert_eq!(
            der_signature(&[0x01], &[0xff]),
            vec![0x30, 0x07, 0x02, 0x01, 0x01, 0x02, 0x02, 0x00, 0xff]
        );
    }

    #[test]
    fn the_ek_template_round_trips() {
        // The template's TPMT_PUBLIC (inside the parameters, after the
        // empty sensitive part) reads back as a zero point.
        let params = create_ek_params();
        let mut r = In(&params);
        let _sensitive = r.sized().unwrap();
        let public = r.sized().unwrap();
        assert_eq!(public.len(), 2 + 2 + 4 + 34 + 6 + 2 + 2 + 2 + 34 + 34);
        let point = ek_point_of(public).unwrap();
        assert_eq!(point.len(), 65);
        assert!(point[1..].iter().all(|b| *b == 0));
    }

    #[test]
    fn commands_carry_their_size_and_an_empty_password_session() {
        let cmd = command(TPM_CC_SIGN, &[0x8000_0000], true, &[1, 2, 3]);
        assert_eq!(&cmd[0..2], &TPM_ST_SESSIONS.to_be_bytes());
        assert_eq!(
            u32::from_be_bytes(cmd[2..6].try_into().unwrap()) as usize,
            cmd.len()
        );
        assert_eq!(&cmd[6..10], &TPM_CC_SIGN.to_be_bytes());
        // handle, session size 9, TPM_RS_PW…
        assert_eq!(&cmd[14..18], &9u32.to_be_bytes());
        assert_eq!(&cmd[18..22], &TPM_RS_PW.to_be_bytes());
        assert_eq!(&cmd[cmd.len() - 3..], &[1, 2, 3]);
    }

    /// Against a TPM simulator, when one is running (`swtpm socket --tpm2
    /// --server type=tcp,port=2321 --ctrl type=tcp,port=2322 --flags
    /// not-need-init,startup-clear`): set `HUXLEY_TEST_TPM=127.0.0.1:2321`.
    #[test]
    fn a_simulated_tpm_makes_the_same_key_and_signs() {
        let Ok(address) = std::env::var("HUXLEY_TEST_TPM") else {
            assert!(
                std::env::var_os("HUXLEY_REQUIRE_TPM_TESTS").is_none(),
                "HUXLEY_REQUIRE_TPM_TESTS is set but HUXLEY_TEST_TPM isn't"
            );
            eprintln!("skipped: set HUXLEY_TEST_TPM to a TPM simulator's address");
            return;
        };
        let key = TpmKey::open(Box::new(Simulator::connect(&address).unwrap())).unwrap();
        assert_eq!(key.public_key().len(), 65);
        let sig = key.sign(b"a TLS 1.3 CertificateVerify").unwrap();
        aws_lc_rs::signature::UnparsedPublicKey::new(
            &aws_lc_rs::signature::ECDSA_P256_SHA256_ASN1,
            key.public_key(),
        )
        .verify(b"a TLS 1.3 CertificateVerify", &sig)
        .unwrap();
        // The same template gives the same key (after a restart, too). The
        // simulator serves one client at a time.
        let public = key.public_key().to_vec();
        drop(key);
        let again = TpmKey::open(Box::new(Simulator::connect(&address).unwrap())).unwrap();
        assert_eq!(again.public_key(), public.as_slice());
        // And it signs a certificate request that verifies.
        let identity = crate::identity::Identity::new(Box::new(again));
        let csr = rcgen::CertificateParams::default()
            .serialize_request(&identity)
            .unwrap();
        let (_, parsed) = <x509_parser::certification_request::X509CertificationRequest as x509_parser::prelude::FromDer<_>>::from_der(csr.der()).unwrap();
        parsed.verify_signature().unwrap();
        // The endorsement key: the same each time, and not the identity key.
        drop(identity);
        let mut tpm = Simulator::connect(&address).unwrap();
        let ek = endorsement_key(&mut tpm).unwrap();
        assert_eq!(ek.len(), 65);
        assert_eq!(endorsement_key(&mut tpm).unwrap(), ek);
        assert_ne!(ek, public);
    }
}
