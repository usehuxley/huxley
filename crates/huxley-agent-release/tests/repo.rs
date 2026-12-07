//! The update repository end to end: an offline root, online keys, a
//! release, checks as an agent would make them, tampering, a root
//! rotation, and detached release signatures.

use huxley_agent_crypto::{SignatureSuite, SigningKey};
use huxley_agent_proto::update::sign;
use huxley_agent_release::{OnlineKeys, Repo, keygen, load_key, sign_file, verify_file};

#[test]
fn a_repository_is_built_checked_and_rotated() {
    let dir = tempfile::tempdir().unwrap();
    let keys_dir = dir.path().join("keys");
    std::fs::create_dir_all(&keys_dir).unwrap();
    let repo = Repo::new(dir.path().join("repo"));
    let online: Vec<_> = ["timestamp", "snapshot", "targets"]
        .iter()
        .map(|r| (*r, keygen(&keys_dir.join(format!("{r}.key"))).unwrap()))
        .collect();
    let load = |r: &str| load_key(&keys_dir.join(format!("{r}.key"))).unwrap();
    // Key files are private.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(keys_dir.join("targets.key"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // The first root, signed offline.
    let root1 = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let draft = repo.root_draft(&[root1.public()], 1, &online, 365).unwrap();
    assert_eq!(draft.version, 1);
    assert_eq!(repo.root_add(&sign::root(&draft, &[&root1])).unwrap(), 1);

    // A release, checked as an agent would check it.
    let file = dir.path().join("huxley-agent-1.2.0-linux-x86_64");
    std::fs::write(&file, b"agent binary").unwrap();
    let keys = OnlineKeys {
        timestamp: load("timestamp"),
        snapshot: load("snapshot"),
        targets: load("targets"),
    };
    repo.add(&file, "1.2.0", "linux-x86_64", &keys).unwrap();
    let targets = repo.check().unwrap();
    assert_eq!(
        targets.newest_for("linux-x86_64").unwrap().1.version,
        "1.2.0"
    );
    repo.timestamp(&keys.timestamp).unwrap();
    repo.check().unwrap();
    assert!(
        repo.add(&file, "1.2", "linux-x86_64", &keys).is_err(),
        "versions are major.minor.patch"
    );

    // A file changed in the repository is caught.
    let stored = repo.dir.join("targets/huxley-agent-1.2.0-linux-x86_64");
    std::fs::write(&stored, b"evil binary").unwrap();
    assert!(repo.check().is_err());
    std::fs::write(&stored, b"agent binary").unwrap();

    // Rotating the root: the new one alone can't, both together can.
    let root2 = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let draft2 = repo.root_draft(&[root2.public()], 1, &online, 365).unwrap();
    assert_eq!(draft2.version, 2);
    assert!(repo.root_add(&sign::root(&draft2, &[&root2])).is_err());
    assert_eq!(
        repo.root_add(&sign::root(&draft2, &[&root1, &root2]))
            .unwrap(),
        2
    );
    repo.check().unwrap();
}

#[test]
fn detached_signatures_cover_exactly_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("release.key");
    let public = keygen(&key_path).unwrap();
    let file = dir.path().join("huxley-agent.msi");
    std::fs::write(&file, b"installer").unwrap();
    let sig = sign_file(&file, &load_key(&key_path).unwrap()).unwrap();
    assert!(sig.ends_with("huxley-agent.msi.hxsig"));
    assert_eq!(verify_file(&file, &public).unwrap().length, 9);
    // Another key, or a changed file, fails.
    let other = SigningKey::generate(SignatureSuite::Ed25519MlDsa87)
        .unwrap()
        .public();
    assert!(verify_file(&file, &other).is_err());
    std::fs::write(&file, b"installer!").unwrap();
    assert!(verify_file(&file, &public).is_err());
}
