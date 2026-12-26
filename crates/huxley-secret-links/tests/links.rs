//! Secret links against a real database: views, time, passphrases,
//! contacts, and that payloads are gone once a link is.

use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_db::{OrgScope, begin_scoped};
use huxley_secret_links::{
    self as links, Filter, LinkError, NewLink, Opened, Plain, PlainFile, Viewer,
};
use uuid::Uuid;

struct Harness {
    pools: TestPools,
    crypto: Crypto,
    client: Uuid,
}

async fn harness() -> Option<Harness> {
    let pools = pools().await?;
    let root = ensure_root(&pools).await;
    let client = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO organizations (id, parent_id, kind, name, path) VALUES ($1, $2, 'client', $3, '')",
    )
    .bind(client)
    .bind(root)
    .bind(unique("client"))
    .execute(&pools.owner)
    .await
    .unwrap();
    let crypto = Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring());
    Some(Harness {
        pools,
        crypto,
        client,
    })
}

impl Harness {
    async fn contact(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO crm_contacts (id, org_id, first_name, last_name) VALUES ($1, $2, 'Pat', 'Lee')",
        )
        .bind(id)
        .bind(self.client)
        .execute(&self.pools.owner)
        .await
        .unwrap();
        id
    }

    /// A portal account for a contact (a new one when `None`).
    async fn viewer(&self, contact: Option<Uuid>) -> Viewer {
        let contact = match contact {
            Some(c) => c,
            None => self.contact().await,
        };
        let account = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO portal_accounts (id, contact_id, org_id, email, role, status) \
             VALUES ($1, $2, $3, $4, 'client_user', 'active')",
        )
        .bind(account)
        .bind(contact)
        .bind(self.client)
        .bind(format!("{account}@example.test"))
        .execute(&self.pools.owner)
        .await
        .unwrap();
        Viewer {
            account_id: account,
            contact_id: contact,
        }
    }

    async fn create(&self, input: NewLink) -> Result<(Uuid, String), LinkError> {
        let ctx = RequestContext::system(Via::Api);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let created = links::create(&mut tx, &ctx, &self.crypto, &input, None).await?;
        tx.commit().await.unwrap();
        Ok((created.link.id, created.token))
    }

    async fn open(
        &self,
        token: &str,
        passphrase: Option<&str>,
        viewer: Option<Viewer>,
    ) -> Result<Opened, LinkError> {
        let ctx = RequestContext::system(Via::Api);
        let mut tx = begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap();
        let found = links::lookup(&mut tx, token).await?;
        let opened = links::open(&mut tx, &ctx, &self.crypto, found, passphrase, viewer).await;
        tx.commit().await.unwrap();
        opened
    }

    async fn sealed(&self, id: Uuid) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT payload_sealed FROM secret_links WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pools.owner)
            .await
            .unwrap()
    }

    async fn audited(&self, id: Uuid) -> Vec<String> {
        sqlx::query_scalar("SELECT action FROM audit_events WHERE target_id = $1 ORDER BY action")
            .bind(id)
            .fetch_all(&self.pools.owner)
            .await
            .unwrap()
    }
}

fn new_link(org_id: Uuid, payload: &str) -> NewLink {
    NewLink {
        org_id,
        payload: payload.to_owned(),
        label: Some("Wi-Fi for Pat".into()),
        ..NewLink::default()
    }
}

#[tokio::test]
async fn a_link_opens_its_views_then_its_payload_is_deleted() {
    let Some(h) = harness().await else { return };
    let plain = Plain {
        text: Some("hunter2".into()),
        file: Some(PlainFile {
            name: "a.txt".into(),
            content_type: "text/plain".into(),
            data: b"file".to_vec(),
        }),
    };
    let (payload, key) = links::seal_payload(&plain).unwrap();
    let (id, token) = h
        .create(NewLink {
            views: Some(2),
            has_file: true,
            ..new_link(h.client, &payload)
        })
        .await
        .unwrap();
    assert!(token.starts_with("hxl_"));
    // Only the token's hash is kept; the payload is sealed again.
    let stored: Vec<u8> = sqlx::query_scalar("SELECT token_hash FROM secret_links WHERE id = $1")
        .bind(id)
        .fetch_one(&h.pools.owner)
        .await
        .unwrap();
    assert_ne!(stored, token.as_bytes());
    assert_ne!(h.sealed(id).await.unwrap(), payload.as_bytes());

    for left in [1, 0] {
        let Opened::Payload {
            payload: got,
            views_left,
        } = h.open(&token, None, None).await.unwrap()
        else {
            panic!("not opened")
        };
        assert_eq!(views_left, left);
        assert_eq!(*got, payload);
        assert_eq!(links::open_payload(&got, &key).unwrap(), plain);
    }
    // Used up: gone, and the payload with it.
    assert!(matches!(
        h.open(&token, None, None).await,
        Err(LinkError::NotFound)
    ));
    assert_eq!(h.sealed(id).await, None);
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let view = links::get(&mut tx, id).await.unwrap();
    assert_eq!(view.expired_reason.as_deref(), Some("views"));
    assert_eq!(view.views, 2);
    assert!(view.has_file);
    let seen = links::views(&mut tx, id).await.unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|v| v.outcome == "opened"));
    tx.commit().await.unwrap();
    assert_eq!(
        h.audited(id).await,
        [
            "secret_link.created",
            "secret_link.expired",
            "secret_link.opened",
            "secret_link.opened"
        ]
    );
}

#[tokio::test]
async fn passphrases_and_contacts_are_checked_before_a_view_is_used() {
    let Some(h) = harness().await else { return };
    let (payload, _) = links::seal_payload(&Plain {
        text: Some("s3cret".into()),
        file: None,
    })
    .unwrap();
    let contact = h.contact().await;
    let (id, token) = h
        .create(NewLink {
            passphrase: Some("open sesame".into()),
            contact_id: Some(contact),
            ..new_link(h.client, &payload)
        })
        .await
        .unwrap();
    let me = h.viewer(Some(contact)).await;
    let someone_else = h.viewer(None).await;
    assert!(matches!(
        h.open(&token, Some("open sesame"), None).await.unwrap(),
        Opened::SignInRequired
    ));
    assert!(matches!(
        h.open(&token, Some("open sesame"), Some(someone_else))
            .await
            .unwrap(),
        Opened::WrongContact
    ));
    assert!(matches!(
        h.open(&token, None, Some(me)).await.unwrap(),
        Opened::PassphraseRequired
    ));
    assert!(matches!(
        h.open(&token, Some("open says me"), Some(me))
            .await
            .unwrap(),
        Opened::WrongPassphrase { tries_left: 9 }
    ));
    // Nothing used a view yet.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let found = links::lookup(&mut tx, &token).await.unwrap();
    let public = links::public_view(&mut tx, found, Some(me)).await.unwrap();
    tx.commit().await.unwrap();
    assert!(public.needs_passphrase && public.contact_only && public.signed_in_as_contact);
    assert_eq!(public.views_left, 1);
    assert!(matches!(
        h.open(&token, Some("open sesame"), Some(me)).await.unwrap(),
        Opened::Payload { views_left: 0, .. }
    ));
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    let outcomes: Vec<String> = links::views(&mut tx, id)
        .await
        .unwrap()
        .into_iter()
        .map(|v| v.outcome)
        .collect();
    tx.commit().await.unwrap();
    assert_eq!(
        outcomes,
        [
            "sign_in_required",
            "wrong_contact",
            "wrong_passphrase",
            "opened"
        ]
    );

    // Ten wrong passphrases expire a link.
    let (id, token) = h
        .create(NewLink {
            passphrase: Some("open sesame".into()),
            ..new_link(h.client, &payload)
        })
        .await
        .unwrap();
    for _ in 0..links::MAX_FAILED_PASSPHRASES {
        assert!(matches!(
            h.open(&token, Some("guess"), None).await.unwrap(),
            Opened::WrongPassphrase { .. }
        ));
    }
    assert!(matches!(
        h.open(&token, Some("open sesame"), None).await,
        Err(LinkError::NotFound)
    ));
    assert_eq!(h.sealed(id).await, None);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn expired_links_lose_their_payload_and_limits_hold() {
    let Some(h) = harness().await else { return };
    let (payload, _) = links::seal_payload(&Plain {
        text: Some("x".into()),
        file: None,
    })
    .unwrap();
    // Over the settings' limits.
    for (input, field) in [
        (
            NewLink {
                views: Some(101),
                ..new_link(h.client, &payload)
            },
            "views",
        ),
        (
            NewLink {
                expires_in_hours: Some(24 * 31),
                ..new_link(h.client, &payload)
            },
            "expiresInHours",
        ),
        (
            NewLink {
                passphrase: Some("abc".into()),
                ..new_link(h.client, &payload)
            },
            "passphrase",
        ),
        (
            NewLink {
                contact_id: Some(Uuid::now_v7()),
                ..new_link(h.client, &payload)
            },
            "contactId",
        ),
        (new_link(h.client, "not base64!"), "payload"),
    ] {
        match h.create(input).await {
            Err(LinkError::Invalid { field: f, .. }) => assert_eq!(f, field),
            other => panic!("{field}: {other:?}"),
        }
    }

    let (timed, timed_token) = h.create(new_link(h.client, &payload)).await.unwrap();
    let (manual, manual_token) = h.create(new_link(h.client, &payload)).await.unwrap();
    sqlx::query("UPDATE secret_links SET expires_at = now() - interval '1 second' WHERE id = $1")
        .bind(timed)
        .execute(&h.pools.owner)
        .await
        .unwrap();
    // Past its time it's refused at once, and the sweeper deletes the payload.
    assert!(matches!(
        h.open(&timed_token, None, None).await,
        Err(LinkError::NotFound)
    ));
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    assert!(links::purge_expired(&mut tx).await.unwrap() >= 1);
    let ctx = RequestContext::system(Via::Api);
    let view = links::expire(&mut tx, &ctx, manual).await.unwrap();
    assert_eq!(view.expired_reason.as_deref(), Some("manual"));
    assert!(!view.is_live());
    let live = links::list(
        &mut tx,
        &Filter {
            org_id: Some(h.client),
            live: true,
            limit: 100,
            ..Filter::default()
        },
    )
    .await
    .unwrap();
    assert!(live.iter().all(|l| l.id != timed && l.id != manual));
    tx.commit().await.unwrap();
    assert_eq!(h.sealed(timed).await, None);
    assert_eq!(h.sealed(manual).await, None);
    assert!(matches!(
        h.open(&manual_token, None, None).await,
        Err(LinkError::NotFound)
    ));
    assert!(
        h.audited(timed)
            .await
            .contains(&"secret_link.expired".to_owned())
    );

    // Deleting removes the record; the audit log keeps what happened.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    links::delete(&mut tx, &ctx, manual).await.unwrap();
    assert!(matches!(
        links::get(&mut tx, manual).await,
        Err(LinkError::NotFound)
    ));
    tx.commit().await.unwrap();
    assert!(
        h.audited(manual)
            .await
            .contains(&"secret_link.deleted".to_owned())
    );
    // Unknown and malformed tokens look the same.
    let mut tx = begin_scoped(&h.pools.app, &OrgScope::System).await.unwrap();
    for token in ["nope", &format!("hxl_{}", "A".repeat(43))] {
        assert!(matches!(
            links::lookup(&mut tx, token).await,
            Err(LinkError::NotFound)
        ));
    }
    tx.commit().await.unwrap();
}
