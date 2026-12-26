//! Test helpers shared by Huxley's integration tests.
//!
//! Every staff password sign-in needs a passkey (ADR-124), so tests sign in
//! the way a person does: with a password, then a passkey from a software
//! device (1Password's `passkey` crate, an independent WebAuthn client). A
//! user without a passkey yet registers one first, as the web app makes them.
//!
//! Devices are kept per email for the life of the test process, so a user
//! signs in again with the passkey they registered.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use axum::body::Body;
use http_body_util::BodyExt as _;
use huxley_auth::AuthConfig;
use passkey::authenticator::{
    Authenticator, CredentialStore, DiscoverabilitySupport, StoreInfo, UiHint, UserCheck,
    UserValidationMethod,
};
use passkey::client::{Client, DefaultClientData};
use passkey::crypto::AvailableBackend;
/// COSE algorithms a test [`Device`] can make passkeys with.
pub use passkey::crypto::iana::Algorithm;
use passkey::types::Passkey as SoftPasskey;
use passkey::types::ctap2::make_credential::{
    Options, PublicKeyCredentialRpEntity, PublicKeyCredentialUserEntity,
};
use passkey::types::ctap2::{Aaguid, Ctap2Error, StatusCode};
use passkey::types::webauthn::{
    CredentialCreationOptions, CredentialRequestOptions, PublicKeyCredentialDescriptor,
};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use url::Url;

/// The staff app's origin in tests; passkeys are bound to its host.
pub const ORIGIN: &str = "https://huxley.example.com";

/// Authentication settings for tests: the defaults, with passkeys on.
pub fn auth_config() -> AuthConfig {
    AuthConfig {
        public_url: Some(ORIGIN.to_owned()),
        ..AuthConfig::default()
    }
}

/// A user who always approves, with verification (like a fingerprint).
struct AlwaysVerify;

#[async_trait::async_trait]
impl UserValidationMethod for AlwaysVerify {
    type PasskeyItem = SoftPasskey;

    async fn check_user<'a>(
        &self,
        _hint: UiHint<'a, SoftPasskey>,
        _presence: bool,
        _verification: bool,
    ) -> Result<UserCheck, Ctap2Error> {
        Ok(UserCheck {
            presence: true,
            verification: true,
        })
    }

    fn is_presence_enabled(&self) -> bool {
        true
    }

    fn is_verification_enabled(&self) -> Option<bool> {
        Some(true)
    }
}

/// Passkeys on a device. Unlike the library's `MemoryStore`, it can find
/// credentials without an allow-list, as passwordless sign-in needs.
#[derive(Default)]
struct Keychain(Vec<SoftPasskey>);

#[async_trait::async_trait]
impl CredentialStore for Keychain {
    type PasskeyItem = SoftPasskey;

    async fn find_credentials(
        &self,
        ids: Option<&[PublicKeyCredentialDescriptor]>,
        rp_id: &str,
        _user_handle: Option<&[u8]>,
    ) -> Result<Vec<SoftPasskey>, StatusCode> {
        let found: Vec<SoftPasskey> = self
            .0
            .iter()
            .filter(|p| p.rp_id == rp_id)
            .filter(|p| match ids {
                Some(ids) if !ids.is_empty() => ids.iter().any(|d| *d.id == *p.credential_id),
                _ => true,
            })
            .cloned()
            .collect();
        if found.is_empty() {
            Err(Ctap2Error::NoCredentials.into())
        } else {
            Ok(found)
        }
    }

    async fn save_credential(
        &mut self,
        cred: SoftPasskey,
        _user: PublicKeyCredentialUserEntity,
        _rp: PublicKeyCredentialRpEntity,
        _options: Options,
    ) -> Result<(), StatusCode> {
        self.0.push(cred);
        Ok(())
    }

    async fn update_credential(&mut self, cred: &SoftPasskey) -> Result<(), StatusCode> {
        for existing in &mut self.0 {
            if existing.credential_id == cred.credential_id {
                *existing = cred.clone();
            }
        }
        Ok(())
    }

    async fn get_info(&self) -> StoreInfo {
        StoreInfo {
            discoverability: DiscoverabilitySupport::Full,
        }
    }
}

/// A software device holding passkeys, as a browser would use it.
#[allow(missing_debug_implementations)]
pub struct Device {
    client: Client<Keychain, AlwaysVerify, AvailableBackend, public_suffix::PublicSuffixList, ()>,
    /// The origin the "browser" reports in the signed client data.
    pub origin: Url,
}

impl Default for Device {
    fn default() -> Self {
        Self::new()
    }
}

impl Device {
    /// A device on the staff app's origin ([`ORIGIN`]).
    pub fn new() -> Self {
        Self::at(ORIGIN)
    }

    /// A device whose pages are on `origin` (e.g. the portal's).
    ///
    /// # Panics
    /// If `origin` isn't a URL.
    pub fn at(origin: &str) -> Self {
        // ES256, like most platform authenticators: passkey-authenticator
        // 0.6.1 otherwise prefers ES384, the first one webauthn-rs offers.
        Self::with_algorithms(origin, &[Algorithm::ES256])
    }

    /// A device on `origin` that makes passkeys with the first of
    /// `algorithms` the server offers (ES256, ES384 and `EdDSA` are
    /// available), e.g. `&[Algorithm::ES384]` for a security key that
    /// prefers P-384.
    ///
    /// # Panics
    /// If `origin` isn't a URL or none of `algorithms` is available.
    pub fn with_algorithms(origin: &str, algorithms: &[Algorithm]) -> Self {
        let mut authenticator = Authenticator::new(
            Aaguid([7; 16]),
            Keychain::default(),
            AlwaysVerify,
            AvailableBackend,
        );
        authenticator
            .set_algorithms(algorithms)
            .expect("an available algorithm");
        Self {
            client: Client::new(authenticator),
            origin: Url::parse(origin).expect("a valid origin"),
        }
    }

    /// Answers registration options from the server with what
    /// `PublicKeyCredential.toJSON()` would send.
    ///
    /// # Panics
    /// If the options are malformed or the device refuses them.
    pub async fn register(&mut self, options: &Value) -> Value {
        let request: CredentialCreationOptions =
            serde_json::from_value(options.clone()).expect("creation options");
        let created = self
            .client
            .register(&self.origin, request, DefaultClientData)
            .await
            .expect("the device creates a passkey");
        browser_json(serde_json::to_value(created).expect("serializable"))
    }

    /// Answers authentication options from the server.
    ///
    /// # Panics
    /// If the options are malformed or the device has no matching passkey.
    pub async fn sign(&mut self, options: &Value) -> Value {
        let request: CredentialRequestOptions =
            serde_json::from_value(options.clone()).expect("request options");
        let signed = self
            .client
            .authenticate(&self.origin, request, DefaultClientData)
            .await
            .expect("the device signs");
        browser_json(serde_json::to_value(signed).expect("serializable"))
    }
}

/// passkey-types serializes binary fields as arrays of numbers; browsers'
/// `PublicKeyCredential.toJSON()` uses base64url strings. Convert, so the
/// server sees what a browser would send.
fn browser_json(value: Value) -> Value {
    use base64::Engine as _;
    match value {
        Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_u64) => {
            let bytes: Vec<u8> = items
                .iter()
                .map(|v| u8::try_from(v.as_u64().unwrap_or_default()).unwrap_or_default())
                .collect();
            Value::String(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
        }
        Value::Array(items) => Value::Array(items.into_iter().map(browser_json).collect()),
        Value::Object(map) => {
            Value::Object(map.into_iter().map(|(k, v)| (k, browser_json(v))).collect())
        }
        other => other,
    }
}

type Shared = Arc<tokio::sync::Mutex<Device>>;
static DEVICES: LazyLock<Mutex<HashMap<String, Shared>>> = LazyLock::new(Mutex::default);

/// Gives `email` `device` (e.g. [`Device::with_algorithms`]) instead of the
/// default one. Call it before the user signs in for the first time.
///
/// # Panics
/// If the registry's lock is poisoned.
pub fn use_device(email: &str, device: Device) {
    DEVICES.lock().expect("device registry").insert(
        email.to_lowercase(),
        Arc::new(tokio::sync::Mutex::new(device)),
    );
}

/// The device holding `email`'s passkeys in this test process.
///
/// # Panics
/// If the registry's lock is poisoned.
pub fn device_for(email: &str) -> Shared {
    DEVICES
        .lock()
        .expect("device registry")
        .entry(email.to_lowercase())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(Device::new())))
        .clone()
}

/// A response, reduced to what the sign-in flows need.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
    /// `name=value` from `Set-Cookie`, if any.
    pub cookie: Option<String>,
}

/// Something that can send `POST` requests to the API: an in-process
/// router, or a real server over HTTP.
#[allow(async_fn_in_trait)]
pub trait Transport {
    async fn post(&self, path: &str, cookie: Option<&str>, body: Value) -> Reply;
}

fn first_cookie(value: Option<&http::HeaderValue>) -> Option<String> {
    value
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(str::to_owned)
}

impl Transport for axum::Router {
    async fn post(&self, path: &str, cookie: Option<&str>, body: Value) -> Reply {
        let mut request = http::Request::post(path)
            .header("x-requested-with", "huxley")
            .header("content-type", "application/json");
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let request = request
            .body(Body::from(body.to_string()))
            .expect("a valid request");
        let response = self.clone().oneshot(request).await.expect("infallible");
        let status = response.status().as_u16();
        let cookie = first_cookie(response.headers().get(http::header::SET_COOKIE));
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("a body")
            .to_bytes();
        Reply {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            cookie,
        }
    }
}

/// A real server: `base` like `http://127.0.0.1:8080`.
#[allow(missing_debug_implementations)]
pub struct Http<'a> {
    pub client: &'a reqwest::Client,
    pub base: &'a str,
}

impl Transport for Http<'_> {
    async fn post(&self, path: &str, cookie: Option<&str>, body: Value) -> Reply {
        let mut request = self
            .client
            .post(format!("{}{path}", self.base))
            .header("x-requested-with", "huxley")
            .json(&body);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let response = request.send().await.expect("the server answers");
        let status = response.status().as_u16();
        let cookie = first_cookie(response.headers().get(http::header::SET_COOKIE));
        let body = response.json().await.unwrap_or(Value::Null);
        Reply {
            status,
            body,
            cookie,
        }
    }
}

/// Signs `email` in with their password and passkey, registering a passkey
/// first if they have none. Returns the session cookie (`name=value`).
///
/// # Panics
/// If any step fails: tests that expect a failure call the API themselves.
pub async fn sign_in(api: &impl Transport, email: &str, password: &str) -> String {
    let login = api
        .post(
            "/api/v1/auth/login",
            None,
            json!({ "email": email, "password": password }),
        )
        .await;
    assert_eq!(
        login.status, 200,
        "password sign-in for {email}: {:?}",
        login.body
    );
    if login.body["status"] == "mfaRequired" {
        return answer_challenge(api, email, &login.body["challenge"]).await;
    }
    let cookie = login.cookie.expect("a session cookie");
    register_passkey(api, &cookie, email, password).await;
    cookie
}

/// Answers an MFA challenge with `email`'s passkey. Returns the cookie.
///
/// # Panics
/// If the passkey is refused.
pub async fn answer_challenge(api: &impl Transport, email: &str, challenge: &Value) -> String {
    let options = api
        .post(
            "/api/v1/auth/login/mfa/passkey",
            None,
            json!({ "challenge": challenge }),
        )
        .await;
    assert_eq!(options.status, 200, "passkey options: {:?}", options.body);
    let credential = device_for(email)
        .lock()
        .await
        .sign(&options.body["options"])
        .await;
    let done = api
        .post(
            "/api/v1/auth/login/mfa",
            None,
            json!({
                "challenge": challenge,
                "passkey": { "ceremony": options.body["ceremony"], "credential": credential },
            }),
        )
        .await;
    assert_eq!(done.status, 200, "passkey answer: {:?}", done.body);
    done.cookie.expect("a session cookie")
}

/// Registers a passkey on `email`'s device for the signed-in session.
/// Returns the recovery codes, if this was their first.
///
/// # Panics
/// If registration fails.
pub async fn register_passkey(
    api: &impl Transport,
    cookie: &str,
    email: &str,
    password: &str,
) -> Option<Vec<String>> {
    let options = api
        .post(
            "/api/v1/auth/passkeys/options",
            Some(cookie),
            json!({ "password": password }),
        )
        .await;
    assert_eq!(
        options.status, 200,
        "registration options: {:?}",
        options.body
    );
    let credential = device_for(email)
        .lock()
        .await
        .register(&options.body["options"])
        .await;
    let done = api
        .post(
            "/api/v1/auth/passkeys",
            Some(cookie),
            json!({
                "ceremony": options.body["ceremony"],
                "name": "Test device",
                "credential": credential,
            }),
        )
        .await;
    assert!(
        done.status == 200 || done.status == 201,
        "registration: {:?}",
        done.body
    );
    done.body["recoveryCodes"].as_array().map(|codes| {
        codes
            .iter()
            .filter_map(|c| c.as_str().map(str::to_owned))
            .collect()
    })
}

// ------------------------------------------------------------------ portal

/// A portal account's authenticator app, as the tests hold it.
struct PortalTotp {
    secret: Vec<u8>,
    last_step: i64,
    recovery_codes: Vec<String>,
}

static PORTAL_TOTP: LazyLock<Mutex<HashMap<String, PortalTotp>>> = LazyLock::new(Mutex::default);

fn base32_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut buffer, mut bits, mut out) = (0u32, 0u32, Vec::new());
    for c in text.trim_end_matches('=').bytes() {
        let value = ALPHABET.iter().position(|&a| a == c).unwrap_or_default();
        buffer = (buffer << 5) | u32::try_from(value).unwrap_or_default();
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).unwrap_or_default());
        }
    }
    out
}

fn now_step() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or_default());
    huxley_auth::totp::step_at(now)
}

/// The next code for `email`'s authenticator: an unused time step near now,
/// else a recovery code (a step's code works once).
fn portal_code(email: &str) -> String {
    let mut all = PORTAL_TOTP.lock().expect("portal codes");
    let held = all
        .get_mut(&email.to_lowercase())
        .unwrap_or_else(|| panic!("no authenticator is known for {email}"));
    let step = (now_step() - 1).max(held.last_step + 1);
    if step <= now_step() + 1 {
        held.last_step = step;
        return huxley_auth::totp::code_at_step(&held.secret, step);
    }
    held.recovery_codes
        .pop()
        .unwrap_or_else(|| panic!("{email} signed in too often in this test"))
}

/// Redeems a portal sign-in link for `email`'s account. A second factor is
/// always needed (ADR-124): the first time, the account gets an
/// authenticator app; after that, its code answers the challenge. Returns
/// the portal session cookie.
///
/// # Panics
/// If any step fails.
pub async fn portal_redeem(api: &impl Transport, email: &str, token: &str) -> String {
    let redeemed = api
        .post(
            "/api/portal/v1/auth/redeem",
            None,
            json!({ "token": token }),
        )
        .await;
    portal_second_factor(api, email, redeemed).await
}

/// Finishes a portal sign-in whose first step (`/auth/redeem` or
/// `/auth/password`) answered `reply`. Returns the session cookie.
///
/// # Panics
/// If any step fails.
pub async fn portal_second_factor(api: &impl Transport, email: &str, reply: Reply) -> String {
    match reply.status {
        202 => {
            let done = api
                .post(
                    "/api/portal/v1/auth/mfa",
                    None,
                    json!({ "challenge": reply.body["challenge"], "code": portal_code(email) }),
                )
                .await;
            assert_eq!(done.status, 200, "portal code: {:?}", done.body);
            done.cookie.expect("a portal session cookie")
        }
        200 => {
            let cookie = reply.cookie.expect("a portal session cookie");
            if reply.body["mfaSetupRequired"] == true {
                portal_add_totp(api, &cookie, email).await;
            }
            cookie
        }
        other => panic!("portal sign-in: {other} {:?}", reply.body),
    }
}

/// Sets up an authenticator app for the signed-in portal session.
///
/// # Panics
/// If setup fails.
pub async fn portal_add_totp(api: &impl Transport, cookie: &str, email: &str) {
    let started = api
        .post("/api/portal/v1/me/mfa/totp", Some(cookie), json!({}))
        .await;
    assert_eq!(
        started.status, 200,
        "authenticator setup: {:?}",
        started.body
    );
    let secret = base32_decode(started.body["secret"].as_str().expect("a secret"));
    let step = now_step();
    let code = huxley_auth::totp::code_at_step(&secret, step);
    let confirmed = api
        .post(
            "/api/portal/v1/me/mfa/totp/confirm",
            Some(cookie),
            json!({ "code": code }),
        )
        .await;
    assert_eq!(
        confirmed.status, 200,
        "authenticator confirm: {:?}",
        confirmed.body
    );
    let recovery_codes = confirmed.body["recoveryCodes"]
        .as_array()
        .map_or_default(|c| {
            c.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        });
    PORTAL_TOTP.lock().expect("portal codes").insert(
        email.to_lowercase(),
        PortalTotp {
            secret,
            last_step: step,
            recovery_codes,
        },
    );
}
