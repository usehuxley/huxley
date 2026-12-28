//! The credential vault against a real PostgreSQL: secrets sealed at rest,
//! never listed, revealed with a trail, and scoped to organizations.

use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_vault::snmp::{Secret, SnmpInput};
use huxley_vault::{Filter, ItemChanges, ItemInput, NewFile, VaultError};
use uuid::Uuid;

async fn client(pools: &TestPools, crypto: &Crypto) -> Uuid {
    let root = ensure_root(pools).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let org = huxley_orgs::create(
        &mut tx,
        &ctx,
        root,
        huxley_orgs::OrgKind::Client,
        &unique("Vault client"),
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();
    // The org's first data key audits on its own: make it first.
    crypto
        .encrypt(
            org,
            huxley_crypto::Binding {
                purpose: "test",
                record: org,
            },
            b"x",
        )
        .await
        .unwrap();
    org
}

fn input(org_id: Uuid, name: &str, secret: Option<&str>) -> ItemInput {
    ItemInput {
        org_id,
        name: name.into(),
        kind: None,
        username: Some("admin@contoso.example".into()),
        url: Some("https://portal.azure.com".into()),
        notes: Some("Break-glass account".into()),
        tags: Some(vec!["Entra".into(), "entra".into()]),
        secret: secret.map(str::to_owned),
        snmp: None,
    }
}

#[tokio::test]
async fn secrets_are_sealed_revealed_with_a_trail_and_changed() {
    let Some(pools) = pools().await else { return };
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let org = client(&pools, &crypto).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();

    let item = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &input(org, "Global admin", Some("Tr0ub4dor&3")),
    )
    .await
    .unwrap();
    assert!(item.has_secret && item.secret_changed_at.is_some());
    assert_eq!(
        (item.kind.as_str(), item.tags.clone()),
        ("login", vec!["entra".to_owned()])
    );
    // Never listed or stored in clear.
    assert!(!serde_json::to_string(&item).unwrap().contains("Tr0ub4dor"));
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT secret_sealed FROM vault_items WHERE id = $1")
        .bind(item.id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("Tr0ub4dor"));
    let found = huxley_vault::list(
        &mut tx,
        &Filter {
            q: Some("contoso".into()),
            org_id: Some(org),
            kind: None,
            limit: 50,
        },
    )
    .await
    .unwrap();
    assert_eq!(found.iter().map(|i| i.id).collect::<Vec<_>>(), [item.id]);

    // Revealed, with who and why kept.
    let secret = huxley_vault::reveal(&mut tx, &ctx, &crypto, item.id, Some("Ticket T-1042"))
        .await
        .unwrap();
    assert_eq!(secret.as_str(), "Tr0ub4dor&3");
    let log = huxley_vault::reveals(&mut tx, Some(item.id), 10)
        .await
        .unwrap();
    assert_eq!((log.len(), log[0].reason.as_str()), (1, "Ticket T-1042"));
    assert!(
        huxley_vault::get(&mut tx, item.id)
            .await
            .unwrap()
            .last_revealed_at
            .is_some()
    );
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'vault.secret_revealed' AND target_id = $1",
    )
    .bind(item.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    let item = change_and_clear(&mut tx, &ctx, &crypto, item).await;

    // Deleted: the reveal trail stays.
    huxley_vault::delete(&mut tx, &ctx, item.id).await.unwrap();
    let trail: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM vault_reveals WHERE org_id = $1 AND item_name = 'Global admin'",
    )
    .bind(org)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(trail, 2);
    tx.commit().await.unwrap();
}

/// A new secret replaces the old; a stale version is refused; other
/// changes keep the secret; clearing removes it.
async fn change_and_clear(
    tx: &mut sqlx::PgConnection,
    ctx: &RequestContext,
    crypto: &Crypto,
    item: huxley_vault::Item,
) -> huxley_vault::Item {
    // A new secret replaces it; a stale version is refused; clearing removes it.
    let item = huxley_vault::update(
        &mut *tx,
        ctx,
        crypto,
        item.id,
        &ItemChanges {
            version: item.version,
            secret: Some("correct horse".into()),
            ..ItemChanges::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        huxley_vault::reveal(&mut *tx, ctx, crypto, item.id, None)
            .await
            .unwrap()
            .as_str(),
        "correct horse"
    );
    let stale = ItemChanges {
        version: item.version - 1,
        name: Some("x".into()),
        ..ItemChanges::default()
    };
    assert!(matches!(
        huxley_vault::update(&mut *tx, ctx, crypto, item.id, &stale).await,
        Err(VaultError::VersionConflict)
    ));
    // Changing other fields keeps the secret.
    let item = huxley_vault::update(
        &mut *tx,
        ctx,
        crypto,
        item.id,
        &ItemChanges {
            version: item.version,
            notes: Some("Rotated".into()),
            ..ItemChanges::default()
        },
    )
    .await
    .unwrap();
    assert!(item.has_secret);
    let item = huxley_vault::update(
        &mut *tx,
        ctx,
        crypto,
        item.id,
        &ItemChanges {
            version: item.version,
            clear_secret: true,
            ..ItemChanges::default()
        },
    )
    .await
    .unwrap();
    assert!(!item.has_secret);
    assert!(matches!(
        huxley_vault::reveal(&mut *tx, ctx, crypto, item.id, None).await,
        Err(VaultError::NoSecret)
    ));
    item
}

#[tokio::test]
async fn items_are_scoped_to_their_organization() {
    let Some(pools) = pools().await else { return };
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let org = client(&pools, &crypto).await;
    let other = client(&pools, &crypto).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let item = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &input(org, "Firewall", Some("s3cret")),
    )
    .await
    .unwrap();
    // A bad kind is refused.
    let mut bad = input(org, "x", None);
    bad.kind = Some("bitcoin".into());
    assert!(matches!(
        huxley_vault::create(&mut tx, &ctx, &crypto, &bad).await,
        Err(VaultError::Invalid { .. })
    ));
    tx.commit().await.unwrap();

    let mut tx = begin_scoped(&pools.app, &OrgScope::Orgs(vec![other]))
        .await
        .unwrap();
    assert!(matches!(
        huxley_vault::get(&mut tx, item.id).await,
        Err(VaultError::NotFound)
    ));
    assert!(matches!(
        huxley_vault::reveal(&mut tx, &ctx, &crypto, item.id, None).await,
        Err(VaultError::NotFound)
    ));
    let all = huxley_vault::list(
        &mut tx,
        &Filter {
            limit: 500,
            ..Filter::default()
        },
    )
    .await
    .unwrap();
    assert!(all.iter().all(|i| i.org_id == other));
    tx.commit().await.unwrap();
}

/// A file on an item (sc-344): sealed, listed by name and size only,
/// downloaded with a trail like a secret, refused when too large, and
/// removable.
#[tokio::test]
#[allow(clippy::too_many_lines)] // one file through its whole life
async fn files_are_sealed_and_revealed_with_a_trail() {
    let Some(pools) = pools().await else { return };
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let org = client(&pools, &crypto).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let item = huxley_vault::create(&mut tx, &ctx, &crypto, &input(org, "VPN cert", None))
        .await
        .unwrap();
    assert!(item.file_name.is_none());
    assert!(matches!(
        huxley_vault::reveal_file(&mut tx, &ctx, &crypto, item.id, None).await,
        Err(VaultError::NoFile)
    ));
    let data = b"-----BEGIN PRIVATE KEY----- very secret".to_vec();
    let file = NewFile {
        name: "C:\\Users\\pat\\vpn.pem",
        content_type: "application/x-pem-file",
        data: &data,
    };
    let item = huxley_vault::set_file(&mut tx, &ctx, &crypto, item.id, file)
        .await
        .unwrap();
    assert_eq!(item.file_name.as_deref(), Some("vpn.pem"));
    assert_eq!(item.file_size, Some(i32::try_from(data.len()).unwrap()));
    assert!(!item.has_secret && item.file_changed_at.is_some());
    assert!(
        !serde_json::to_string(&item)
            .unwrap()
            .contains("very secret")
    );
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT file_sealed FROM vault_items WHERE id = $1")
        .bind(item.id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("very secret"));

    let got = huxley_vault::reveal_file(&mut tx, &ctx, &crypto, item.id, Some("T-7"))
        .await
        .unwrap();
    assert_eq!(
        (
            got.name.as_str(),
            got.content_type.as_str(),
            got.data.as_slice()
        ),
        ("vpn.pem", "application/x-pem-file", data.as_slice())
    );
    let log = huxley_vault::reveals(&mut tx, Some(item.id), 10)
        .await
        .unwrap();
    assert_eq!(
        (log[0].what.as_str(), log[0].reason.as_str()),
        ("file", "T-7")
    );
    let trail: Vec<String> = sqlx::query_scalar(
        "SELECT details::text FROM audit_events WHERE target_id = $1 \
         UNION ALL SELECT payload::text FROM events_outbox WHERE subject_id = $1",
    )
    .bind(item.id)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert!(trail.iter().any(|t| t.contains("vpn.pem")));
    assert!(
        trail.iter().all(|t| !t.contains("very secret")),
        "{trail:?}"
    );

    // Too large is refused.
    let big = vec![0_u8; huxley_vault::MAX_FILE_BYTES + 1];
    assert!(matches!(
        huxley_vault::set_file(
            &mut tx,
            &ctx,
            &crypto,
            item.id,
            NewFile {
                name: "big.bin",
                content_type: "",
                data: &big
            }
        )
        .await,
        Err(VaultError::Invalid { .. })
    ));

    // Removed by an update; other fields keep it otherwise.
    let item = huxley_vault::update(
        &mut tx,
        &ctx,
        &crypto,
        item.id,
        &ItemChanges {
            version: item.version,
            notes: Some("Renewed yearly".into()),
            ..ItemChanges::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(item.file_name.as_deref(), Some("vpn.pem"));
    let item = huxley_vault::update(
        &mut tx,
        &ctx,
        &crypto,
        item.id,
        &ItemChanges {
            version: item.version,
            clear_file: true,
            ..ItemChanges::default()
        },
    )
    .await
    .unwrap();
    assert!(item.file_name.is_none() && item.file_size.is_none());
    tx.commit().await.unwrap();
}

/// SNMP credentials (ADR-158 §5): settings shown, the community or keys
/// sealed as one secret; v3 keys must match the level; a new level needs
/// the keys again; listed by kind.
#[tokio::test]
#[allow(clippy::too_many_lines)] // every shape of SNMP item, one story
async fn snmp_credentials_are_checked_and_sealed() {
    let Some(pools) = pools().await else { return };
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    let org = client(&pools, &crypto).await;
    let ctx = RequestContext::system(Via::System);
    let mut tx = begin_scoped(&pools.app, &OrgScope::System).await.unwrap();
    let snmp_item = |name: &str, snmp: SnmpInput, user: Option<&str>| ItemInput {
        org_id: org,
        name: name.into(),
        kind: Some("snmp".into()),
        username: user.map(str::to_owned),
        snmp: Some(snmp),
        ..ItemInput::default()
    };
    let v3 = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &snmp_item(
            "Core switches",
            SnmpInput {
                version: "v3".into(),
                auth_key: Some("authpass-123".into()),
                priv_key: Some("privpass-456".into()),
                ..SnmpInput::default()
            },
            Some("huxley"),
        ),
    )
    .await
    .unwrap();
    let settings = v3.snmp.clone().unwrap();
    assert_eq!(
        (
            settings.level(),
            settings.auth_protocol.as_deref(),
            settings.priv_protocol.as_deref(),
            v3.username.as_str()
        ),
        ("authPriv", Some("sha256"), Some("aes128"), "huxley")
    );
    let shown = serde_json::to_string(&v3).unwrap();
    assert!(!shown.contains("authpass") && !shown.contains("privpass"));
    let revealed = huxley_vault::reveal(&mut tx, &ctx, &crypto, v3.id, None)
        .await
        .unwrap();
    let secret = Secret::parse(&revealed).unwrap();
    assert_eq!(
        (secret.auth_key.as_deref(), secret.priv_key.as_deref()),
        (Some("authpass-123"), Some("privpass-456"))
    );

    // A v2c community, as the plain secret too (a secret request's answer).
    let v2 = huxley_vault::create(
        &mut tx,
        &ctx,
        &crypto,
        &ItemInput {
            secret: Some("n0t-public".into()),
            ..snmp_item(
                "Printers",
                SnmpInput {
                    version: "v2c".into(),
                    ..SnmpInput::default()
                },
                Some("ignored"),
            )
        },
    )
    .await
    .unwrap();
    assert_eq!(v2.username, "", "v2c has no user");
    let revealed = huxley_vault::reveal(&mut tx, &ctx, &crypto, v2.id, None)
        .await
        .unwrap();
    assert_eq!(
        Secret::parse(&revealed).unwrap().community.as_deref(),
        Some("n0t-public")
    );

    // Refused: no keys, a short key, a v3 user missing, SNMP settings on a
    // login.
    for bad in [
        snmp_item(
            "No keys",
            SnmpInput {
                version: "v3".into(),
                ..SnmpInput::default()
            },
            Some("u"),
        ),
        snmp_item(
            "Short",
            SnmpInput {
                version: "v3".into(),
                security_level: Some("authNoPriv".into()),
                auth_key: Some("short".into()),
                ..SnmpInput::default()
            },
            Some("u"),
        ),
        snmp_item(
            "No user",
            SnmpInput {
                version: "v3".into(),
                security_level: Some("authNoPriv".into()),
                auth_key: Some("long-enough".into()),
                ..SnmpInput::default()
            },
            None,
        ),
        ItemInput {
            kind: Some("login".into()),
            ..snmp_item(
                "Login",
                SnmpInput {
                    version: "v2c".into(),
                    community: Some("c".into()),
                    ..SnmpInput::default()
                },
                None,
            )
        },
    ] {
        let err = huxley_vault::create(&mut tx, &ctx, &crypto, &bad).await;
        assert!(
            matches!(err, Err(VaultError::Invalid { .. })),
            "{}: {err:?}",
            bad.name
        );
    }

    // A new protocol keeps the keys; a new level needs them again.
    let v3 = huxley_vault::update(
        &mut tx,
        &ctx,
        &crypto,
        v3.id,
        &ItemChanges {
            version: v3.version,
            snmp: Some(SnmpInput {
                version: "v3".into(),
                auth_protocol: Some("sha512".into()),
                priv_protocol: Some("aes256".into()),
                ..SnmpInput::default()
            }),
            ..ItemChanges::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        v3.snmp.as_ref().unwrap().auth_protocol.as_deref(),
        Some("sha512")
    );
    assert!(v3.has_secret);
    let level = ItemChanges {
        version: v3.version,
        snmp: Some(SnmpInput {
            version: "v3".into(),
            security_level: Some("authNoPriv".into()),
            ..SnmpInput::default()
        }),
        ..ItemChanges::default()
    };
    assert!(matches!(
        huxley_vault::update(&mut tx, &ctx, &crypto, v3.id, &level).await,
        Err(VaultError::Invalid { .. })
    ));

    // Listed by kind.
    let found = huxley_vault::list(
        &mut tx,
        &Filter {
            q: None,
            org_id: Some(org),
            kind: Some("snmp".into()),
            limit: 50,
        },
    )
    .await
    .unwrap();
    assert_eq!(found.len(), 2);
    tx.rollback().await.unwrap();
}
