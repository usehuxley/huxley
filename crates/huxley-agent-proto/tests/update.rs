//! The TUF client (§6.10.6): a happy path, then rollback, freeze,
//! mix-and-match, wrong keys, root rotation and bad files.

use std::collections::BTreeMap;

use huxley_agent_crypto::{SignatureSuite, Signed, SigningKey, sha384};
use huxley_agent_proto::update::{
    MetaRef, RoleKeys, Roles, Root, Snapshot, Target, Targets, Timestamp, Trusted, UpdateError,
    meta_ref, sign,
};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;
const FILE: &[u8] = b"huxley-agent 1.2.0 for linux";

fn fp(k: &SigningKey) -> String {
    k.public().fingerprint().to_string()
}

fn role(k: &SigningKey) -> RoleKeys {
    RoleKeys {
        keys: vec![fp(k)],
        threshold: 1,
    }
}

struct Keys {
    root: SigningKey,
    timestamp: SigningKey,
    snapshot: SigningKey,
    targets: SigningKey,
}

fn keys() -> Keys {
    Keys {
        root: SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap(),
        timestamp: SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap(),
        snapshot: SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap(),
        targets: SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap(),
    }
}

fn root_doc(k: &Keys, version: u64) -> Root {
    let mut map = BTreeMap::new();
    for key in [&k.root, &k.timestamp, &k.snapshot, &k.targets] {
        map.insert(fp(key), key.public());
    }
    Root {
        kind: "root".into(),
        version,
        expires: NOW + 365 * DAY,
        keys: map,
        roles: Roles {
            root: role(&k.root),
            timestamp: role(&k.timestamp),
            snapshot: role(&k.snapshot),
            targets: role(&k.targets),
        },
    }
}

/// A timestamp/snapshot/targets set at `version`.
fn set(k: &Keys, version: u64, expires: i64) -> (Signed, Signed, Signed) {
    let mut files = BTreeMap::new();
    files.insert(
        "huxley-agent-1.2.0-linux-x86_64".to_owned(),
        Target {
            length: FILE.len() as u64,
            sha384: base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                sha384(&[FILE]),
            ),
            version: "1.2.0".into(),
            platform: "linux-x86_64".into(),
        },
    );
    files.insert(
        "huxley-agent-1.1.9-linux-x86_64".to_owned(),
        Target {
            length: 1,
            sha384: "x".into(),
            version: "1.1.9".into(),
            platform: "linux-x86_64".into(),
        },
    );
    let targets = sign::targets(
        &Targets {
            kind: "targets".into(),
            version,
            expires,
            targets: files,
        },
        &[&k.targets],
    );
    let snapshot = sign::snapshot(
        &Snapshot {
            kind: "snapshot".into(),
            version,
            expires,
            targets: meta_ref(version, &targets),
        },
        &[&k.snapshot],
    );
    let timestamp = sign::timestamp(
        &Timestamp {
            kind: "timestamp".into(),
            version,
            expires,
            snapshot: meta_ref(version, &snapshot),
        },
        &[&k.timestamp],
    );
    (timestamp, snapshot, targets)
}

#[test]
fn updates_verify_and_the_protections_hold() {
    let k = keys();
    let pinned = sign::root(&root_doc(&k, 1), &[&k.root]);
    let trusted = Trusted::from_pinned(&pinned).unwrap();

    // The happy path, and the file.
    let (ts, snap, tg) = set(&k, 5, NOW + DAY);
    let (next, targets) = trusted.refresh(&ts, &snap, &tg, NOW).unwrap();
    assert_eq!((next.timestamp, next.snapshot, next.targets), (5, 5, 5));
    let (name, target) = targets.newest_for("linux-x86_64").unwrap();
    assert_eq!(
        (name.as_str(), target.version.as_str()),
        ("huxley-agent-1.2.0-linux-x86_64", "1.2.0")
    );
    targets.verify_file(name, FILE).unwrap();
    assert_eq!(
        targets.verify_file(name, b"tampered").unwrap_err(),
        UpdateError::BadTarget(name.clone())
    );
    assert!(targets.newest_for("windows-x86_64").is_none());

    // Rollback: an older set once a newer one is trusted.
    let (stale_timestamp, stale_snapshot, stale_targets) = set(&k, 4, NOW + DAY);
    assert!(matches!(
        next.refresh(&stale_timestamp, &stale_snapshot, &stale_targets, NOW)
            .unwrap_err(),
        UpdateError::Rollback {
            role: "timestamp",
            offered: 4,
            trusted: 5
        }
    ));

    // Freeze: expired metadata.
    let (frozen_timestamp, frozen_snapshot, frozen_targets) = set(&k, 6, NOW - 1);
    assert_eq!(
        next.refresh(&frozen_timestamp, &frozen_snapshot, &frozen_targets, NOW)
            .unwrap_err(),
        UpdateError::Expired("timestamp")
    );

    // Mix and match: another snapshot than the timestamp names, or other
    // targets than the snapshot names.
    let (_, mixed_snapshot, mixed_targets) = set(&k, 7, NOW + DAY);
    assert_eq!(
        trusted.refresh(&ts, &mixed_snapshot, &tg, NOW).unwrap_err(),
        UpdateError::Mismatch("snapshot")
    );
    assert_eq!(
        trusted
            .refresh(&ts, &snap, &mixed_targets, NOW)
            .unwrap_err(),
        UpdateError::Mismatch("targets")
    );

    // A timestamp signed by a key the root doesn't give that role.
    let stranger = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
    let forged = sign::timestamp(
        &Timestamp {
            kind: "timestamp".into(),
            version: 9,
            expires: NOW + DAY,
            snapshot: meta_ref(5, &snap),
        },
        &[&stranger],
    );
    assert!(matches!(
        trusted.refresh(&forged, &snap, &tg, NOW).unwrap_err(),
        UpdateError::Signature {
            role: "timestamp",
            ..
        }
    ));
    // Nor by the snapshot key (each role's own keys only).
    let wrong_role = sign::timestamp(
        &Timestamp {
            kind: "timestamp".into(),
            version: 9,
            expires: NOW + DAY,
            snapshot: meta_ref(5, &snap),
        },
        &[&k.snapshot],
    );
    assert!(matches!(
        trusted.refresh(&wrong_role, &snap, &tg, NOW).unwrap_err(),
        UpdateError::Signature { .. }
    ));
    // A snapshot's signed object can't pass as a timestamp (labels differ).
    assert!(matches!(
        trusted.refresh(&snap, &snap, &tg, NOW).unwrap_err(),
        UpdateError::Signature { .. }
    ));
}

#[test]
fn roots_rotate_only_when_both_roots_sign_one_version_at_a_time() {
    let k = keys();
    let mut trusted = Trusted::from_pinned(&sign::root(&root_doc(&k, 1), &[&k.root])).unwrap();
    let (ts, snap, tg) = set(&k, 10, NOW + DAY);
    trusted = trusted.refresh(&ts, &snap, &tg, NOW).unwrap().0;

    // Version 2 with a new root key and a new timestamp key.
    let k2 = Keys {
        root: SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap(),
        timestamp: SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap(),
        snapshot: SigningKey::from_seeds(SignatureSuite::Ed25519MlDsa87, k.snapshot.seeds())
            .unwrap(),
        targets: SigningKey::from_seeds(SignatureSuite::Ed25519MlDsa87, k.targets.seeds()).unwrap(),
    };
    let doc2 = root_doc(&k2, 2);
    // Signed by the new root only: refused.
    let only_new = sign::root(&doc2, &[&k2.root]);
    assert!(trusted.clone().update_root(&[only_new], NOW).is_err());
    // Skipping a version: refused.
    let skip = sign::root(&root_doc(&k2, 3), &[&k.root, &k2.root]);
    assert!(matches!(
        trusted.clone().update_root(&[skip], NOW).unwrap_err(),
        UpdateError::RootChain(_)
    ));
    // Both sign: accepted, and the timestamp's trusted version starts over
    // (its key changed), so a lower timestamp version from the new key is
    // fine.
    let both = sign::root(&doc2, &[&k.root, &k2.root]);
    trusted.update_root(&[both], NOW).unwrap();
    assert_eq!(
        (trusted.root.version, trusted.timestamp, trusted.snapshot),
        (2, 0, 10)
    );
    let targets = sign::targets(
        &Targets {
            kind: "targets".into(),
            version: 10,
            expires: NOW + DAY,
            targets: BTreeMap::new(),
        },
        &[&k.targets],
    );
    let _ = (ts, tg);
    let snap2 = sign::snapshot(
        &Snapshot {
            kind: "snapshot".into(),
            version: 10,
            expires: NOW + DAY,
            targets: meta_ref(10, &targets),
        },
        &[&k.snapshot],
    );
    let ts2 = sign::timestamp(
        &Timestamp {
            kind: "timestamp".into(),
            version: 1,
            expires: NOW + DAY,
            snapshot: MetaRef {
                ..meta_ref(10, &snap2)
            },
        },
        &[&k2.timestamp],
    );
    trusted.refresh(&ts2, &snap2, &targets, NOW).unwrap();
    // The old timestamp key no longer counts.
    let old_key_ts = sign::timestamp(
        &Timestamp {
            kind: "timestamp".into(),
            version: 2,
            expires: NOW + DAY,
            snapshot: meta_ref(10, &snap2),
        },
        &[&k.timestamp],
    );
    assert!(trusted.refresh(&old_key_ts, &snap2, &targets, NOW).is_err());
    // An expired root stops everything.
    assert_eq!(
        trusted
            .refresh(&ts2, &snap2, &targets, NOW + 400 * DAY)
            .unwrap_err(),
        UpdateError::Expired("root")
    );
}

#[test]
fn versions_compare_as_numbers() {
    use huxley_agent_proto::update::parse_version;
    assert!(parse_version("1.10.0") > parse_version("1.9.9"));
    assert_eq!(parse_version("1.2"), None);
    assert_eq!(parse_version("1.2.x"), None);
}
