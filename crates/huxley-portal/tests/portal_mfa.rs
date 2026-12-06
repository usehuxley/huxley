//! Two-factor sign-in for portal accounts (ADR-124: always required after
//! a link or password), against a real PostgreSQL.

use huxley_auth::totp;
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, isolated};
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::signin::{self, NewSession, SignedIn};
use huxley_portal::{PortalError, PortalPrincipal, Role, accounts, mfa, passkey};
use huxley_testkit::Device;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

fn ctx() -> RequestContext {
    RequestContext::system(Via::System)
}

fn base32_decode(s: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut bits, mut value, mut out) = (0u32, 0u32, Vec::new());
    for c in s.trim_end_matches('=').bytes() {
        let i = u32::try_from(ALPHABET.iter().position(|&a| a == c).unwrap()).unwrap();
        value = (value << 5) | i;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((value >> bits) & 0xff).unwrap());
        }
    }
    out
}

/// The app's code for the next time step (the current one may be used).
fn next_code(secret: &[u8]) -> String {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    totp::code_at_step(secret, totp::step_at(now) + 1)
}

async fn contact(tx: &mut PgConnection, org: Uuid, first: &str, email: &str) -> Uuid {
    huxley_crm::contacts::create(
        tx,
        &ctx(),
        org,
        &serde_json::from_value(
            json!({ "firstName": first, "lastName": "Client", "email": email }),
        )
        .unwrap(),
    )
    .await
    .unwrap()
    .id
}

struct World {
    pools: TestPools,
    crypto: Crypto,
}

impl World {
    async fn tx(&self) -> sqlx::Transaction<'static, sqlx::Postgres> {
        begin_scoped(&self.pools.app, &OrgScope::System)
            .await
            .unwrap()
    }

    /// Signs in with a fresh link.
    async fn link(&self, account: Uuid) -> SignedIn {
        let mut tx = self.tx().await;
        let secret = signin::issue_link(&mut tx, account).await.unwrap();
        let r = signin::redeem(&mut tx, &ctx(), &secret, None, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        r
    }

    async fn complete(&self, challenge: &str, code: &str) -> Result<NewSession, PortalError> {
        let mut tx = self.tx().await;
        let r = mfa::complete(
            &mut tx,
            &self.crypto,
            &ctx(),
            challenge,
            mfa::Answer::Code(code),
            None,
            None,
        )
        .await;
        tx.commit().await.unwrap();
        r
    }
}

fn challenge_of(signed_in: SignedIn) -> String {
    match signed_in {
        SignedIn::MfaRequired { challenge, .. } => challenge,
        SignedIn::Session(_) => panic!("expected a code to be asked for"),
    }
}

#[tokio::test]
async fn codes_are_asked_for_once_set_up() {
    let Some(db) = isolated("portal_mfa").await else {
        return;
    };
    let root = ensure_root(&db.pools).await;
    let w = World {
        pools: db.pools.clone(),
        crypto: Crypto::new(db.pools.app.clone(), huxley_crypto::testing::key_ring()),
    };
    let mut tx = w.tx().await;
    let acme = huxley_orgs::create(&mut tx, &ctx(), root, huxley_orgs::OrgKind::Client, "Acme")
        .await
        .unwrap()
        .id;
    let ada = contact(&mut tx, acme, "Ada", "ada@acme.example").await;
    let account = accounts::invite(&mut tx, &ctx(), ada, Role::ClientUser)
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();

    // Without a second factor, a link gives a session that can only set one up.
    let me = w
        .link(account)
        .await
        .session()
        .expect("no code before setup")
        .principal;
    assert!(me.mfa_setup_required);
    let mut tx = w.tx().await;
    let enrollment = mfa::begin(&mut tx, &w.crypto, &ctx(), &me, "Acme support")
        .await
        .unwrap();
    assert!(
        enrollment
            .otpauth_uri
            .starts_with("otpauth://totp/Acme%20support:"),
        "{}",
        enrollment.otpauth_uri
    );
    assert!(
        enrollment
            .otpauth_uri
            .contains(&format!("secret={}", enrollment.secret))
    );
    let secret = base32_decode(&enrollment.secret);
    let wrong = mfa::confirm(&mut tx, &w.crypto, &ctx(), &me, "000000").await;
    assert!(
        matches!(wrong, Err(PortalError::Invalid { .. })),
        "{wrong:?}"
    );
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let codes = mfa::confirm(
        &mut tx,
        &w.crypto,
        &ctx(),
        &me,
        &totp::code_at_step(&secret, totp::step_at(now)),
    )
    .await
    .unwrap();
    assert_eq!(codes.len(), 10);
    let status = mfa::status(&mut tx, &me).await.unwrap();
    assert!(status.enabled && status.totp && status.recovery_codes_left == 10);
    // Confirming lifted this session's limit.
    let session_ok: bool =
        sqlx::query_scalar("SELECT NOT mfa_setup_required FROM portal_sessions WHERE id = $1")
            .bind(me.session_id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert!(session_ok);
    tx.commit().await.unwrap();

    // Now a link asks for a code.
    let challenge = challenge_of(w.link(account).await);
    assert!(matches!(
        w.complete(&challenge, "123456").await,
        Err(PortalError::BadCode)
    ));
    let session = w.complete(&challenge, &next_code(&secret)).await.unwrap();
    assert_eq!(session.principal.account_id, account);
    // The challenge is used up, and so is that code.
    assert!(matches!(
        w.complete(&challenge, &next_code(&secret)).await,
        Err(PortalError::BadCode)
    ));
    let challenge = challenge_of(w.link(account).await);
    assert!(matches!(
        w.complete(&challenge, &next_code(&secret)).await,
        Err(PortalError::BadCode)
    ));
    // A recovery code works once.
    w.complete(&challenge, &codes[0]).await.unwrap();
    let challenge = challenge_of(w.link(account).await);
    assert!(matches!(
        w.complete(&challenge, &codes[0]).await,
        Err(PortalError::BadCode)
    ));

    last_factor_and_reset(&w, account, &session.principal).await;
}

/// The only second factor can't be turned off; staff reset it.
async fn last_factor_and_reset(w: &World, ada: Uuid, ada_me: &PortalPrincipal) {
    let mut tx = w.tx().await;
    let off = mfa::disable(&mut tx, &w.crypto, &ctx(), ada_me, "123456").await;
    assert!(matches!(off, Err(PortalError::Invalid { .. })), "{off:?}");
    // Staff reset it: her sessions end, and she must set it up again.
    mfa::reset(&mut tx, &ctx(), ada).await.unwrap();
    assert!(!accounts::get(&mut tx, ada).await.unwrap().mfa_enabled);
    tx.commit().await.unwrap();
    let again = w.link(ada).await.session().expect("no code after a reset");
    assert!(again.principal.mfa_setup_required);
}

const PORTAL: &str = "https://support.example.com";

#[tokio::test]
#[allow(clippy::too_many_lines)] // one contact, start to finish
async fn a_passkey_works_as_the_second_factor() {
    let Some(db) = isolated("portal_passkey").await else {
        return;
    };
    let root = ensure_root(&db.pools).await;
    let w = World {
        pools: db.pools.clone(),
        crypto: Crypto::new(db.pools.app.clone(), huxley_crypto::testing::key_ring()),
    };
    let webauthn = passkey::relying_party(PORTAL).unwrap();
    let mut tx = w.tx().await;
    let acme = huxley_orgs::create(&mut tx, &ctx(), root, huxley_orgs::OrgKind::Client, "Acme")
        .await
        .unwrap()
        .id;
    let cy = contact(&mut tx, acme, "Cy", "cy@acme.example").await;
    let account = accounts::invite(&mut tx, &ctx(), cy, Role::ClientUser)
        .await
        .unwrap()
        .id;
    tx.commit().await.unwrap();

    // The first sign-in adds a passkey, which comes with recovery codes.
    let first = w.link(account).await.session().unwrap();
    assert!(first.principal.mfa_setup_required);
    let mut device = Device::at(PORTAL);
    let mut tx = w.tx().await;
    let ceremony = passkey::begin_registration(&mut tx, &webauthn, &first.principal)
        .await
        .unwrap();
    assert_eq!(
        ceremony.options["publicKey"]["rp"]["id"],
        "support.example.com"
    );
    let credential = serde_json::from_value(device.register(&ceremony.options).await).unwrap();
    let added = passkey::finish_registration(
        &mut tx,
        &webauthn,
        &ctx(),
        &first.principal,
        ceremony.ceremony,
        "Laptop",
        &credential,
    )
    .await
    .unwrap();
    assert_eq!(added.recovery_codes.map(|c| c.len()), Some(10));
    let me = signin::authenticate(&mut tx, &first.secret)
        .await
        .unwrap()
        .unwrap();
    assert!(!me.mfa_setup_required);
    let status = mfa::status(&mut tx, &me).await.unwrap();
    assert!(status.enabled && !status.totp && status.passkeys == 1);
    // It's the only factor, so it stays.
    let only = passkey::remove(&mut tx, &ctx(), &me, added.passkey.id).await;
    assert!(matches!(only, Err(PortalError::Conflict(_))), "{only:?}");
    tx.commit().await.unwrap();

    // Next time, a link asks for it.
    let SignedIn::MfaRequired { challenge, methods } = w.link(account).await else {
        panic!("expected a challenge");
    };
    assert_eq!(
        methods,
        vec![mfa::Method::Passkey, mfa::Method::RecoveryCode]
    );
    let mut tx = w.tx().await;
    let ceremony = mfa::begin_passkey(&mut tx, &webauthn, &challenge)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let answer = serde_json::from_value(device.sign(&ceremony.options).await).unwrap();
    let mut tx = w.tx().await;
    let session = mfa::complete(
        &mut tx,
        &w.crypto,
        &ctx(),
        &challenge,
        mfa::Answer::Passkey {
            webauthn: &webauthn,
            ceremony: ceremony.ceremony,
            credential: &answer,
        },
        None,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(session.principal.account_id, account);
    assert!(!session.principal.mfa_setup_required);

    // The answer can't be replayed.
    let SignedIn::MfaRequired { challenge, .. } = w.link(account).await else {
        panic!("expected a challenge");
    };
    let mut tx = w.tx().await;
    let replay = mfa::complete(
        &mut tx,
        &w.crypto,
        &ctx(),
        &challenge,
        mfa::Answer::Passkey {
            webauthn: &webauthn,
            ceremony: ceremony.ceremony,
            credential: &answer,
        },
        None,
        None,
    )
    .await;
    tx.commit().await.unwrap();
    assert!(matches!(replay, Err(PortalError::BadCode)), "{replay:?}");
}
