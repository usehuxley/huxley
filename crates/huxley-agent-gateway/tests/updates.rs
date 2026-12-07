//! Serving agent updates: which release a device should move to (pins,
//! canaries, the delay, a device already on it, pausing, no downgrades),
//! and release files in pieces.

use huxley_agent_crypto::{SignatureSuite, SigningKey};
use huxley_agent_gateway::registry::DeviceIdentity;
use huxley_agent_gateway::updates::{self, Repository, Settings, is_canary};
use huxley_agent_proto::update::sign;
use huxley_agent_release::{OnlineKeys, Repo, keygen, load_key};
use huxley_core::{RequestContext, Via};
use huxley_db::testing::{ensure_root, pools};
use huxley_db::{OrgScope, begin_scoped};
use uuid::Uuid;

/// A device ID that is (or isn't) one of the canaries at `percent`.
fn device(canary: bool, percent: i32) -> Uuid {
    loop {
        let id = Uuid::now_v7();
        if is_canary(id, percent) == canary {
            return id;
        }
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // the rollout rules, one after another
async fn rollout_settings_decide_who_moves_and_files_come_in_pieces() {
    let Some(pools) = pools().await else { return };
    let root_org = ensure_root(&pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let provider = huxley_orgs::create(
        &mut tx,
        &ctx,
        root_org,
        huxley_orgs::OrgKind::Provider,
        &huxley_db::testing::unique("Update MSP"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    // A release repository with 1.2.0 for Linux (a version unique to this
    // test run, so other runs' first-seen times don't interfere).
    let dir = tempfile::tempdir().unwrap();
    let repo = Repo::new(dir.path().join("repo"));
    let key = |r: &str| dir.path().join(format!("{r}.key"));
    let online: Vec<_> = ["timestamp", "snapshot", "targets"]
        .iter()
        .map(|r| (*r, keygen(&key(r)).unwrap()))
        .collect();
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
    let draft = repo.root_draft(&[root.public()], 1, &online, 365).unwrap();
    repo.root_add(&sign::root(&draft, &[&root])).unwrap();
    let minor = (Uuid::now_v7().as_u128() % 100_000) as u64 + 1000;
    let version = format!("9.{minor}.0");
    let file = dir
        .path()
        .join(format!("huxley-agent-{version}-linux-x86_64"));
    let body: Vec<u8> = (0..1_200_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&file, &body).unwrap();
    let keys = OnlineKeys {
        timestamp: load_key(&key("timestamp")).unwrap(),
        snapshot: load_key(&key("snapshot")).unwrap(),
        targets: load_key(&key("targets")).unwrap(),
    };
    let name = repo.add(&file, &version, "linux-x86_64", &keys).unwrap();
    let served = Repository::new(dir.path().join("repo"));
    let metadata = served.metadata(0).unwrap();
    assert_eq!(metadata.roots.len(), 1);
    let targets = metadata.targets.clone().unwrap();
    assert!(
        served.metadata(u64::MAX).unwrap().roots.is_empty(),
        "no overflow on hostile input"
    );

    let identity = |id: Uuid| DeviceIdentity {
        id,
        org_id: provider,
        provider_org_id: Some(provider),
        identity_key_hash: Vec::new(),
        cert_expires_at: None,
    };
    let choose = |id: Uuid, current: &'static str| {
        let (pools, targets) = (&pools, &targets);
        async move {
            let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
            let chosen = updates::choose(&mut tx, &identity(id), "linux-x86_64", current, targets)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            chosen
        }
    };
    let set = |s: Settings| {
        let pools = &pools;
        async move {
            let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
            updates::set_settings(&mut tx, provider, &s).await.unwrap();
            tx.commit().await.unwrap();
        }
    };

    // Defaults: 10% canaries, a 24-hour delay.
    let (canary, other) = (device(true, 10), device(false, 10));
    assert_eq!(choose(canary, "1.0.0").await, Some(name.clone()));
    assert_eq!(choose(other, "1.0.0").await, None, "waits for the delay");
    // No delay, but no device runs it yet: still waits.
    set(Settings {
        delay_hours: 0,
        ..Settings::default()
    })
    .await;
    assert_eq!(choose(other, "1.0.0").await, None, "until a device runs it");
    // Once a device of the provider reports it, everyone moves.
    let crypto = huxley_crypto::Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    huxley_agent_gateway::registry::ensure_ca(&mut tx, &crypto)
        .await
        .unwrap();
    let (_, secret) = huxley_agent_gateway::registry::create_token(
        &mut tx,
        &ctx,
        provider,
        &huxley_agent_gateway::registry::NewToken {
            name: "t".into(),
            expires_in: time::Duration::hours(1),
            max_uses: 1,
            auto_approve_max: Some(1),
            hostname_pattern: None,
        },
    )
    .await
    .unwrap();
    let (_, csr) = huxley_agent_gateway::ca::device_key_and_csr().unwrap();
    let enrolled = huxley_agent_gateway::registry::enroll(
        &mut tx,
        &huxley_agent_gateway::registry::EnrollInput {
            token: secret,
            csr_pem: csr,
            kem_public: huxley_agent_crypto::DeviceKemKey::generate()
                .unwrap()
                .public()
                .unwrap()
                .to_bytes(),
            hostname: "first-to-update".into(),
            os: "linux".into(),
            hardware: [("board".to_owned(), Uuid::now_v7().to_string())].into(),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE agent_devices SET agent_version = $1 WHERE id = $2")
        .bind(&version)
        .bind(enrolled.device_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(choose(other, "1.0.0").await, Some(name.clone()));
    // Without canaries there's nobody to go first: the delay alone decides.
    set(Settings {
        delay_hours: 0,
        canary_percent: 0,
        ..Settings::default()
    })
    .await;
    assert_eq!(choose(other, "1.0.0").await, Some(name.clone()));
    // A pin below the release holds everyone; at it, they move.
    set(Settings {
        pinned_version: Some("2.0.0".into()),
        canary_percent: 0,
        delay_hours: 0,
        paused: false,
    })
    .await;
    assert_eq!(choose(canary, "1.0.0").await, None);
    set(Settings {
        pinned_version: Some(version.clone()),
        canary_percent: 0,
        delay_hours: 0,
        paused: false,
    })
    .await;
    assert_eq!(choose(other, "1.0.0").await, Some(name.clone()));
    // Never a downgrade, nor a move when already on it.
    assert_eq!(choose(other, "99.0.0").await, None);
    // Paused: nobody moves.
    set(Settings {
        paused: true,
        canary_percent: 100,
        delay_hours: 0,
        pinned_version: None,
    })
    .await;
    assert_eq!(choose(canary, "1.0.0").await, None);
    // Bad settings are refused.
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    assert!(
        updates::set_settings(
            &mut tx,
            provider,
            &Settings {
                canary_percent: 101,
                ..Settings::default()
            }
        )
        .await
        .is_err()
    );
    assert!(
        updates::set_settings(
            &mut tx,
            provider,
            &Settings {
                pinned_version: Some("2".into()),
                ..Settings::default()
            }
        )
        .await
        .is_err()
    );
    tx.rollback().await.unwrap();

    // The file, in pieces, is the file.
    let mut got = Vec::new();
    loop {
        let (data, total) = served.chunk(&targets, &name, got.len() as u64).unwrap();
        assert_eq!(total, body.len() as u64);
        assert!(data.len() as u64 <= updates::CHUNK_BYTES);
        if data.is_empty() {
            break;
        }
        got.extend_from_slice(&data);
        if got.len() as u64 == total {
            break;
        }
    }
    assert_eq!(got, body);
    targets.verify_file(&name, &got).unwrap();
    // Only targets, by plain name.
    assert!(served.chunk(&targets, "../1.root.json", 0).is_err());
    assert!(served.chunk(&targets, "not-a-target", 0).is_err());
}

#[test]
fn a_provider_that_signs_its_own_releases_gets_its_own_repository() {
    let dir = tempfile::tempdir().unwrap();
    let (own, other) = (Uuid::now_v7(), Uuid::now_v7());
    let provider_dir = dir.path().join("providers").join(own.to_string());
    std::fs::create_dir_all(&provider_dir).unwrap();
    std::fs::write(dir.path().join("targets.json"), b"huxley").unwrap();
    std::fs::write(provider_dir.join("targets.json"), b"own").unwrap();
    let served = Repository::new(dir.path());
    let read = |r: &Repository| std::fs::read(r.dir().join("targets.json")).unwrap();
    assert_eq!(read(&served.for_provider(Some(own))), b"own");
    assert_eq!(read(&served.for_provider(Some(other))), b"huxley");
    assert_eq!(read(&served.for_provider(None)), b"huxley");
}
