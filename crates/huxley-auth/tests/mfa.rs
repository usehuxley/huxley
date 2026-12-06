//! Staff MFA (ADR-124): challenges answered with a passkey or a recovery
//! code, the lockout they share with passwords, and admin reset, against a
//! real PostgreSQL. Passkey ceremonies themselves are in `passkeys.rs`.

use huxley_auth::{
    AuthConfig, AuthError, AuthService, LoginOutcome, MfaChallenge, MfaMethod, SecondFactor, User,
    create_user, mfa,
};
use huxley_core::{RequestContext, Via};
use huxley_crypto::Crypto;
use huxley_db::testing::{TestPools, ensure_root, pools, unique};
use huxley_testkit::Device;
use uuid::Uuid;

const PASSWORD: &str = "a perfectly fine passphrase";

fn ctx() -> RequestContext {
    RequestContext::system(Via::Api)
}

fn service_with(pools: &TestPools, config: &AuthConfig) -> AuthService {
    AuthService::new(
        pools.app.clone(),
        AuthConfig {
            public_url: Some(huxley_testkit::ORIGIN.to_owned()),
            ..config.clone()
        },
        Crypto::new(pools.app.clone(), huxley_crypto::testing::key_ring()),
    )
}

fn service(pools: &TestPools) -> AuthService {
    service_with(pools, &AuthConfig::default())
}

async fn user(pools: &TestPools) -> User {
    ensure_root(pools).await;
    let email = format!("{}@example.com", unique("mfa").replace(' ', "."));
    let mut tx = pools.app.begin().await.unwrap();
    let user = create_user(&mut tx, &ctx(), &email, "Mfa User", PASSWORD)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    user
}

/// A user with a passkey on `device`. Returns them, their recovery codes and
/// the session they added it from.
async fn enrolled(pools: &TestPools, auth: &AuthService) -> (User, Device, Vec<String>, Uuid) {
    let user = user(pools).await;
    let session = auth
        .login(&ctx(), &user.email, PASSWORD)
        .await
        .unwrap()
        .into_session()
        .expect("no passkey yet: a session limited to adding one")
        .session_id;
    let mut device = Device::new();
    let ceremony = auth
        .begin_passkey_registration(&ctx(), &user, PASSWORD)
        .await
        .unwrap();
    let credential = serde_json::from_value(device.register(&ceremony.options).await).unwrap();
    let codes = auth
        .finish_passkey_registration(&ctx(), user.id, ceremony.id, "Laptop", &credential)
        .await
        .unwrap()
        .recovery_codes
        .expect("the first passkey comes with recovery codes");
    (user, device, codes, session)
}

async fn challenge(auth: &AuthService, email: &str) -> MfaChallenge {
    match auth.login(&ctx(), email, PASSWORD).await.unwrap() {
        LoginOutcome::MfaRequired(challenge) => challenge,
        LoginOutcome::SignedIn(_) => panic!("expected an MFA challenge"),
    }
}

/// Answers `challenge` with the passkey on `device`.
async fn with_passkey(
    auth: &AuthService,
    device: &mut Device,
    challenge: &MfaChallenge,
) -> Result<Uuid, AuthError> {
    let ceremony = auth.begin_mfa_passkey(&challenge.token).await?;
    let credential = serde_json::from_value(device.sign(&ceremony.options).await).unwrap();
    auth.complete_mfa(
        &ctx(),
        &challenge.token,
        SecondFactor::Passkey {
            ceremony: ceremony.id,
            credential: &credential,
        },
    )
    .await
    .map(|s| s.user.id)
}

#[tokio::test]
async fn a_passkey_makes_the_password_ask_for_it() {
    let Some(pools) = pools().await else { return };
    let auth = service(&pools);
    let (user, mut device, codes, _) = enrolled(&pools, &auth).await;
    assert_eq!(codes.len(), 10);

    let c = challenge(&auth, &user.email).await;
    assert!(c.token.starts_with("hxm_"));
    assert_eq!(c.methods, vec![MfaMethod::Passkey, MfaMethod::RecoveryCode]);
    assert_eq!(with_passkey(&auth, &mut device, &c).await.unwrap(), user.id);

    // A challenge works once.
    assert!(matches!(
        auth.complete_mfa(&ctx(), &c.token, SecondFactor::RecoveryCode(&codes[0]))
            .await,
        Err(AuthError::InvalidMfaChallenge)
    ));
    assert!(matches!(
        auth.complete_mfa(&ctx(), "hxm_garbage", SecondFactor::RecoveryCode(&codes[0]))
            .await,
        Err(AuthError::InvalidMfaChallenge)
    ));
}

#[tokio::test]
async fn recovery_codes_work_once() {
    let Some(pools) = pools().await else { return };
    let auth = service(&pools);
    let (user, _, codes, _) = enrolled(&pools, &auth).await;

    let c = challenge(&auth, &user.email).await;
    // Typed loosely: lower case, no dash.
    let typed = codes[0].to_lowercase().replace('-', "");
    auth.complete_mfa(&ctx(), &c.token, SecondFactor::RecoveryCode(&typed))
        .await
        .unwrap();
    assert_eq!(
        auth.mfa_status(user.id)
            .await
            .unwrap()
            .recovery_codes_remaining,
        9
    );

    let c = challenge(&auth, &user.email).await;
    assert!(matches!(
        auth.complete_mfa(&ctx(), &c.token, SecondFactor::RecoveryCode(&codes[0]))
            .await,
        Err(AuthError::InvalidMfaCode)
    ));

    // Regenerating replaces the whole set.
    let fresh = auth
        .regenerate_recovery_codes(&ctx(), user.id, PASSWORD)
        .await
        .unwrap();
    let c = challenge(&auth, &user.email).await;
    assert!(matches!(
        auth.complete_mfa(&ctx(), &c.token, SecondFactor::RecoveryCode(&codes[1]))
            .await,
        Err(AuthError::InvalidMfaCode)
    ));
    auth.complete_mfa(&ctx(), &c.token, SecondFactor::RecoveryCode(&fresh[0]))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_challenge_allows_five_attempts() {
    let Some(pools) = pools().await else { return };
    let auth = service_with(
        &pools,
        &AuthConfig {
            lockout_threshold: 100,
            ..AuthConfig::default()
        },
    );
    let (user, mut device, _, _) = enrolled(&pools, &auth).await;
    let c = challenge(&auth, &user.email).await;
    for _ in 0..5 {
        assert!(matches!(
            auth.complete_mfa(&ctx(), &c.token, SecondFactor::RecoveryCode("AAAAA-AAAAA"))
                .await,
            Err(AuthError::InvalidMfaCode)
        ));
    }
    assert!(matches!(
        with_passkey(&auth, &mut device, &c).await,
        Err(AuthError::InvalidMfaChallenge)
    ));
}

#[tokio::test]
async fn wrong_answers_count_toward_lockout() {
    let Some(pools) = pools().await else { return };
    let auth = service_with(
        &pools,
        &AuthConfig {
            lockout_threshold: 3,
            ..AuthConfig::default()
        },
    );
    let (user, _, _, _) = enrolled(&pools, &auth).await;
    // Spread across challenges: a fresh challenge doesn't reset the count.
    for _ in 0..3 {
        let c = challenge(&auth, &user.email).await;
        let _ = auth
            .complete_mfa(&ctx(), &c.token, SecondFactor::RecoveryCode("AAAAA-AAAAA"))
            .await;
    }
    // Locked: the password no longer gets a challenge.
    assert!(matches!(
        auth.login(&ctx(), &user.email, PASSWORD).await,
        Err(AuthError::InvalidCredentials)
    ));
}

#[tokio::test]
async fn a_challenge_dies_when_the_account_is_disabled() {
    let Some(pools) = pools().await else { return };
    let auth = service(&pools);
    let (user, mut device, _, _) = enrolled(&pools, &auth).await;
    let c = challenge(&auth, &user.email).await;
    let mut tx = pools.app.begin().await.unwrap();
    huxley_auth::update_user(
        &mut tx,
        &ctx(),
        user.id,
        None,
        Some(huxley_auth::UserStatus::Disabled),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(with_passkey(&auth, &mut device, &c).await.is_err());
}

#[tokio::test]
async fn the_last_passkey_stays_and_only_an_admin_reset_removes_it() {
    let Some(pools) = pools().await else { return };
    let auth = service(&pools);
    let (user, mut device, _, kept) = enrolled(&pools, &auth).await;

    // Someone with a password can't remove their only passkey.
    let id = auth.list_passkeys(user.id).await.unwrap()[0].id;
    assert!(matches!(
        auth.delete_passkey(&ctx(), user.id, id).await,
        Err(AuthError::LastPasskey)
    ));

    // An admin resets it: sessions end and pending challenges die.
    let c = challenge(&auth, &user.email).await;
    let mut tx = pools.app.begin().await.unwrap();
    assert!(mfa::reset_mfa(&mut tx, &ctx(), user.id).await.unwrap());
    tx.commit().await.unwrap();
    assert!(
        !auth
            .list_sessions(user.id)
            .await
            .unwrap()
            .iter()
            .any(|s| s.id == kept)
    );
    assert!(with_passkey(&auth, &mut device, &c).await.is_err());
    assert_eq!(
        auth.mfa_status(user.id).await.unwrap(),
        huxley_auth::MfaStatus {
            passkeys: 0,
            recovery_codes_remaining: 0
        }
    );
    // The next password sign-in gives a session limited to adding a passkey
    // (the API enforces the limit).
    assert!(
        auth.login(&ctx(), &user.email, PASSWORD)
            .await
            .unwrap()
            .into_session()
            .is_some()
    );
}
