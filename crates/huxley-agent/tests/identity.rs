//! The identity key's backing is fixed at enrolment: a device keeps using
//! the key its certificate is bound to, and stops if it changes.

use huxley_agent::config::AgentConfig;
use huxley_agent::core::Core;
use huxley_agent::identity::{Backing, FileKey, Hardware, IdentityKey};

fn config(dir: &std::path::Path) -> AgentConfig {
    let ca = rcgen::generate_simple_self_signed(vec!["localhost".into()])
        .unwrap()
        .cert
        .pem();
    AgentConfig::parse(&format!(
        "gateway = \"127.0.0.1:1\"\nserver_name = \"localhost\"\nenrollment_token = \"t\"\n\
         ceiling = \"inventory\"\nstate_dir = \"{}\"\nsocket = \"{}\"\nca_pem = \"\"\"\n{ca}\"\"\"\n",
        dir.join("state").display(),
        dir.join("run/core.sock").display(),
    ))
    .unwrap()
}

/// A stand-in TPM holding one key.
struct Tpm(FileKey);

impl IdentityKey for Tpm {
    fn public_key(&self) -> &[u8] {
        self.0.public_key()
    }
    fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.0.sign(message)
    }
    fn backing(&self) -> Backing {
        Backing::Tpm
    }
}

fn tpm_with_a_key() -> Hardware {
    let pkcs8 = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .unwrap()
        .serialize_der();
    Box::new(move || {
        Ok(Some(
            Box::new(Tpm(FileKey::from_pkcs8(&pkcs8)?)) as Box<dyn IdentityKey>
        ))
    })
}

fn state(dir: &std::path::Path) -> huxley_agent::state::State {
    huxley_agent::state::Store::open(&dir.join("state"))
        .unwrap()
        .load()
        .unwrap()
}

#[test]
fn a_new_device_keeps_its_hardware_key_and_stops_if_it_changes() {
    let dir = tempfile::tempdir().unwrap();
    let tpm = tpm_with_a_key();
    drop(Core::open_with_hardware(config(dir.path()), &tpm).unwrap());
    let recorded = state(dir.path());
    assert_eq!(recorded.identity_backing, Some(Backing::Tpm));
    assert!(recorded.identity_public.is_some());
    assert!(
        !dir.path().join("state/identity.key").exists(),
        "no key file"
    );
    // The same TPM key: fine.
    drop(Core::open_with_hardware(config(dir.path()), &tpm).unwrap());
    // A cleared TPM gives a new key: the core refuses to start.
    let err = Core::open_with_hardware(config(dir.path()), &tpm_with_a_key())
        .err()
        .unwrap();
    assert!(err.to_string().contains("TPM cleared"), "{err}");
    // No TPM at all: refused too, rather than a new key file.
    let none: Hardware = Box::new(|| Ok(None));
    assert!(Core::open_with_hardware(config(dir.path()), &none).is_err());
    assert!(!dir.path().join("state/identity.key").exists());
}

#[test]
fn a_device_without_hardware_uses_a_key_file() {
    let dir = tempfile::tempdir().unwrap();
    let none: Hardware = Box::new(|| Ok(None));
    drop(Core::open_with_hardware(config(dir.path()), &none).unwrap());
    assert_eq!(state(dir.path()).identity_backing, Some(Backing::File));
    assert!(dir.path().join("state/identity.key").exists());
    // Hardware that appears later doesn't change it.
    drop(Core::open_with_hardware(config(dir.path()), &tpm_with_a_key()).unwrap());
    assert_eq!(state(dir.path()).identity_backing, Some(Backing::File));
}
