//! `huxley agent sign`: only a genuine release is re-signed, the signing
//! command signs a copy, and the result carries the implementor's own
//! detached signature.

use std::path::Path;

use huxley_agent_crypto::{SignatureSuite, SigningKey};
use huxley_agent_proto::update::sign;
use huxley_agent_release::resign::{Upstream, resign};
use huxley_agent_release::{OnlineKeys, Repo, keygen, load_key, sign_file, verify_file};

const NAME: &str = "huxley-agent_1.4.0_amd64.deb";

/// An upstream repository with one release; returns its pinned root and the
/// release file (outside the repository, as a download would be).
fn upstream_release(dir: &Path) -> (huxley_agent_crypto::Signed, std::path::PathBuf) {
    let repo = Repo::new(dir.join("repo"));
    let key = |r: &str| dir.join(format!("{r}.key"));
    let online: Vec<_> = ["timestamp", "snapshot", "targets"]
        .iter()
        .map(|r| (*r, keygen(&key(r)).unwrap()))
        .collect();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let draft = repo.root_draft(&[root.public()], 1, &online, 365).unwrap();
    let signed_root = sign::root(&draft, &[&root]);
    repo.root_add(&signed_root).unwrap();
    std::fs::create_dir_all(dir.join("download")).unwrap();
    let file = dir.join("download").join(NAME);
    std::fs::write(&file, b"the genuine release").unwrap();
    let keys = OnlineKeys {
        timestamp: load_key(&key("timestamp")).unwrap(),
        snapshot: load_key(&key("snapshot")).unwrap(),
        targets: load_key(&key("targets")).unwrap(),
    };
    repo.add(&file, "1.4.0", "linux-x86_64-deb", &keys).unwrap();
    (signed_root, file)
}

#[test]
fn a_genuine_release_from_the_upstream_repository_is_re_signed() {
    let dir = tempfile::tempdir().unwrap();
    let (root, file) = upstream_release(dir.path());
    let own = dir.path().join("own.key");
    let own_public = keygen(&own).unwrap();
    let upstream = Upstream::Repo {
        dir: dir.path().join("repo"),
        root: root.clone(),
    };
    let out = dir.path().join("out");

    let (signed, genuine) = resign(&file, &upstream, None, &load_key(&own).unwrap(), &out).unwrap();
    assert_eq!(genuine.name, NAME);
    assert_eq!(genuine.version.as_deref(), Some("1.4.0"));
    assert_eq!(genuine.platform.as_deref(), Some("linux-x86_64-deb"));
    assert_eq!(std::fs::read(&signed).unwrap(), b"the genuine release");
    // The detached signature is the implementor's.
    assert_eq!(verify_file(&signed, &own_public).unwrap().name, NAME);

    // Anything else is refused, before any signing.
    let fake = dir.path().join("download").join("fake.deb");
    std::fs::write(&fake, b"not the release").unwrap();
    let err = resign(&fake, &upstream, None, &load_key(&own).unwrap(), &out).unwrap_err();
    assert!(err.to_string().contains("isn't a release"), "{err}");
    // So is a repository that doesn't chain to the pinned root.
    let other = tempfile::tempdir().unwrap();
    let (other_root, _) = upstream_release(other.path());
    let wrong = Upstream::Repo {
        dir: dir.path().join("repo"),
        root: other_root,
    };
    assert!(resign(&file, &wrong, None, &load_key(&own).unwrap(), &out).is_err());
    // And signing into the original's own folder would overwrite it.
    let err = resign(
        &file,
        &upstream,
        None,
        &load_key(&own).unwrap(),
        &dir.path().join("download"),
    )
    .unwrap_err();
    assert!(err.to_string().contains("--out"), "{err}");
}

#[cfg(unix)]
#[test]
fn the_signing_command_signs_a_copy_and_must_change_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_, file) = upstream_release(dir.path());
    // A detached upstream signature this time.
    let upstream_key = dir.path().join("upstream-release.key");
    let upstream_public = keygen(&upstream_key).unwrap();
    sign_file(&file, &load_key(&upstream_key).unwrap()).unwrap();
    let own = dir.path().join("own.key");
    let own_public = keygen(&own).unwrap();
    let upstream = Upstream::Key(upstream_public);
    let out = dir.path().join("out");

    // A stand-in for signtool: appends a "signature" in place.
    let (signed, genuine) = resign(
        &file,
        &upstream,
        Some(r#"printf ' +own-signature' >> "$HUXLEY_SIGN_FILE""#),
        &load_key(&own).unwrap(),
        &out,
    )
    .unwrap();
    assert_eq!(genuine.version, None, "a detached signature doesn't say");
    assert_eq!(
        std::fs::read(&signed).unwrap(),
        b"the genuine release +own-signature"
    );
    assert_eq!(
        std::fs::read(&file).unwrap(),
        b"the genuine release",
        "the original is untouched"
    );
    // The implementor's signature covers the signed bytes.
    verify_file(&signed, &own_public).unwrap();

    // A command that fails, or changes nothing, stops it.
    let own_key = load_key(&own).unwrap();
    assert!(resign(&file, &upstream, Some("exit 3"), &own_key, &out).is_err());
    let err = resign(&file, &upstream, Some("true"), &own_key, &out).unwrap_err();
    assert!(err.to_string().contains("didn't change"), "{err}");
    // A file whose upstream signature doesn't match is refused.
    std::fs::write(&file, b"the genuine release, changed").unwrap();
    assert!(resign(&file, &upstream, Some("true"), &own_key, &out).is_err());
}
