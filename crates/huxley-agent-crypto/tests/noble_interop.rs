//! The browser makes approvals' post-quantum half with `@noble/post-quantum`
//! (`ML-DSA-87`) and wraps the seed with `WebCrypto`
//! (`apps/web/src/lib/agent-crypto.ts`). Against fixtures that code made,
//! this checks the Rust side agrees: the same key from the same seed, its
//! signatures accepted, its wrapped seeds unwrapped.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::approval::{Approval, ApproverKey, ApproverPqKey, Check, digest, verify};
use huxley_agent_crypto::webauthn::testing::{SoftPasskey, UP_UV};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct Fixture {
    note: String,
    seed: String,
    public_key: String,
    statement: String,
    digest: String,
    signature: String,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/noble-ml-dsa-87.json")).unwrap()
}

#[test]
fn aws_lc_derives_the_same_key_from_the_seed() {
    let f = fixture();
    let seed = URL_SAFE_NO_PAD.decode(&f.seed).unwrap();
    let key = ApproverPqKey::from_seed(&seed).unwrap();
    assert_eq!(key.public(), f.public_key);
}

#[test]
fn a_browser_made_signature_completes_an_approval() {
    let f = fixture();
    let statement = URL_SAFE_NO_PAD.decode(&f.statement).unwrap();
    // The browser's digest is the agent's.
    assert_eq!(URL_SAFE_NO_PAD.encode(digest(&statement)), f.digest);
    // A whole approval verifies with the browser's post-quantum half.
    let passkey = SoftPasskey::new();
    let approval = Approval {
        statement: f.statement.clone(),
        assertion: passkey.assert(
            "huxley.example.com",
            "https://huxley.example.com",
            &digest(&statement),
            UP_UV,
        ),
        ml_dsa_87: Some(f.signature.clone()),
    };
    let approver = ApproverKey {
        passkey: passkey.credential(),
        ml_dsa_87: Some(f.public_key.clone()),
    };
    let check = Check {
        rp_id: "huxley.example.com",
        origins: &["https://huxley.example.com"],
        user_verification: true,
        require_post_quantum: true,
    };
    let verified = verify(&approver, &approval, &check).unwrap();
    assert!(verified.post_quantum);
    // And not for another statement.
    let mut other = approval.clone();
    other.statement = URL_SAFE_NO_PAD.encode(b"{}");
    assert!(verify(&approver, &other, &check).is_err());
}

#[derive(serde::Deserialize)]
#[allow(dead_code)]
struct WrapFixture {
    note: String,
    prf: String,
    salt: String,
    seed: String,
    wrapped: huxley_agent_crypto::wrap::Wrapped,
}

#[test]
fn a_seed_the_browser_wrapped_unwraps_here() {
    use huxley_agent_crypto::wrap::{Purpose, prf_salt, unwrap};
    let f: WrapFixture =
        serde_json::from_str(include_str!("fixtures/webcrypto-wrap.json")).unwrap();
    // Same PRF salt for the purpose.
    assert_eq!(
        URL_SAFE_NO_PAD.encode(prf_salt(Purpose::ApproverKey)),
        f.salt
    );
    let prf = URL_SAFE_NO_PAD.decode(&f.prf).unwrap();
    let seed = unwrap(&prf, Purpose::ApproverKey, &f.wrapped).unwrap();
    assert_eq!(URL_SAFE_NO_PAD.encode(&*seed), f.seed);
    // Bound to the credential: moved to another, it fails.
    let mut moved = f.wrapped.clone();
    moved.credential_id = "cred-2".into();
    assert!(unwrap(&prf, Purpose::ApproverKey, &moved).is_err());
}
