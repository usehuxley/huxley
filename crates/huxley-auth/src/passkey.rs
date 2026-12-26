//! Passkeys (WebAuthn) via `webauthn-rs`: registration, use as a second factor
//! after the password, and passwordless sign-in (design doc §11.2).
//!
//! Every ceremony has two halves. The first returns options for the browser's
//! `navigator.credentials` call and stores the server-side state (which holds
//! the challenge) in `webauthn_ceremonies`; the second consumes that row, so a
//! response can be used once, and only before it expires.
//!
//! Passkeys always require user verification (a PIN or biometric on the
//! device), so a passkey sign-in is multi-factor on its own.

use huxley_core::{Actor, RequestContext};
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey, PasskeyAuthentication, PasskeyRegistration,
    PublicKeyCredential, RegisterPublicKeyCredential, Url, Webauthn, WebauthnBuilder,
};

use crate::{AuthConfig, AuthError, AuthResult, AuthService, LoginSuccess, User, UserStatus, mfa};

/// How long the browser has to answer a ceremony.
const CEREMONY_TTL: Duration = Duration::minutes(5);
/// Expired ceremonies and challenges are swept this long after expiry.
const SWEEP_AFTER: Duration = Duration::hours(1);
/// How recent a single sign-on must be to add a passkey without a password.
pub const RECENT_SIGN_IN: Duration = Duration::minutes(5);
/// The relying party name shown by some authenticators.
const RP_NAME: &str = "Huxley";

/// Builds the WebAuthn relying party from `auth.public_url`, or `None` when
/// passkeys aren't configured.
pub(crate) fn relying_party(config: &AuthConfig) -> AuthResult<Option<Webauthn>> {
    let Some(public_url) = config.public_url.as_deref() else {
        return Ok(None);
    };
    let origin = Url::parse(public_url).map_err(|_| AuthError::InvalidPublicUrl)?;
    let rp_id = origin
        .host_str()
        .ok_or(AuthError::InvalidPublicUrl)?
        .to_owned();
    let webauthn = WebauthnBuilder::new(&rp_id, &origin)
        .and_then(|b| {
            b.rp_name(RP_NAME)
                .timeout(std::time::Duration::from_secs(
                    CEREMONY_TTL.whole_seconds().unsigned_abs(),
                ))
                .build()
        })
        .map_err(|_| AuthError::InvalidPublicUrl)?;
    Ok(Some(webauthn))
}

/// A registered passkey, without its key material.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PasskeyInfo {
    pub id: Uuid,
    pub name: String,
    pub created_at: OffsetDateTime,
    pub last_used_at: Option<OffsetDateTime>,
}

/// The first half of a ceremony: pass `options` to the browser and send
/// `id` back with its answer.
#[derive(Debug)]
pub struct Ceremony {
    pub id: Uuid,
    /// `CreationChallengeResponse` or `RequestChallengeResponse` JSON.
    pub options: Value,
}

/// A new passkey and, if it was the user's first second factor, their
/// recovery codes (shown once).
#[derive(Debug)]
pub struct RegisteredPasskey {
    pub passkey: PasskeyInfo,
    pub recovery_codes: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "webauthn_ceremony_kind", rename_all = "lowercase")]
enum CeremonyKind {
    Registration,
    Mfa,
    Login,
    /// A signed-in user proving it's them before something sensitive
    /// (impersonating, ADR-144). Signs nobody in.
    Verify,
}

fn normalize_name(name: &str) -> AuthResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(AuthError::InvalidPasskeyName);
    }
    Ok(name.to_owned())
}

fn to_json<T: Serialize>(value: &T) -> AuthResult<Value> {
    serde_json::to_value(value).map_err(|_| AuthError::InvalidPasskey)
}

fn from_json<T: DeserializeOwned>(value: Value) -> AuthResult<T> {
    serde_json::from_value(value).map_err(|_| AuthError::InvalidPasskey)
}

/// The user's passkeys as webauthn-rs values, with their row ids.
async fn load_passkeys(conn: &mut PgConnection, user_id: Uuid) -> AuthResult<Vec<(Uuid, Passkey)>> {
    let rows: Vec<(Uuid, Value)> =
        sqlx::query_as("SELECT id, passkey FROM user_passkeys WHERE user_id = $1 ORDER BY id")
            .bind(user_id)
            .fetch_all(conn)
            .await?;
    rows.into_iter()
        .map(|(id, value)| Ok((id, from_json(value)?)))
        .collect()
}

pub(crate) async fn has_passkeys(conn: &mut PgConnection, user_id: Uuid) -> AuthResult<bool> {
    let row: Option<(bool,)> =
        sqlx::query_as("SELECT true FROM user_passkeys WHERE user_id = $1 LIMIT 1")
            .bind(user_id)
            .fetch_optional(conn)
            .await?;
    Ok(row.is_some())
}

pub(crate) async fn passkey_count(conn: &mut PgConnection, user_id: Uuid) -> AuthResult<i64> {
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM user_passkeys WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(conn)
        .await?;
    Ok(count)
}

async fn store_ceremony(
    conn: &mut PgConnection,
    kind: CeremonyKind,
    user_id: Option<Uuid>,
    mfa_challenge_id: Option<Uuid>,
    state: Value,
) -> AuthResult<Uuid> {
    sqlx::query("DELETE FROM webauthn_ceremonies WHERE expires_at < $1")
        .bind(OffsetDateTime::now_utc() - SWEEP_AFTER)
        .execute(&mut *conn)
        .await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO webauthn_ceremonies (id, kind, user_id, mfa_challenge_id, state, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(kind)
    .bind(user_id)
    .bind(mfa_challenge_id)
    .bind(state)
    .bind(OffsetDateTime::now_utc() + CEREMONY_TTL)
    .execute(conn)
    .await?;
    Ok(id)
}

/// Consumes a ceremony. `user_id` and `mfa_challenge_id` must match what it
/// was started for. Returns its state, or `InvalidCeremony`.
async fn take_ceremony<T: DeserializeOwned>(
    conn: &mut PgConnection,
    id: Uuid,
    kind: CeremonyKind,
    user_id: Option<Uuid>,
    mfa_challenge_id: Option<Uuid>,
) -> AuthResult<T> {
    let row: Option<(Value,)> = sqlx::query_as(
        "DELETE FROM webauthn_ceremonies \
          WHERE id = $1 AND kind = $2 AND expires_at > now() \
            AND user_id IS NOT DISTINCT FROM $3 AND mfa_challenge_id IS NOT DISTINCT FROM $4 \
         RETURNING state",
    )
    .bind(id)
    .bind(kind)
    .bind(user_id)
    .bind(mfa_challenge_id)
    .fetch_optional(conn)
    .await?;
    let (state,) = row.ok_or(AuthError::InvalidCeremony)?;
    from_json(state)
}

/// Stores an updated passkey (signature counter, backup state) after use.
async fn record_use(
    conn: &mut PgConnection,
    row_id: Uuid,
    passkey: &mut Passkey,
    result: &webauthn_rs::prelude::AuthenticationResult,
) -> AuthResult<()> {
    let changed = passkey.update_credential(result).unwrap_or(false);
    let value = changed.then(|| to_json(passkey)).transpose()?;
    sqlx::query(
        "UPDATE user_passkeys SET last_used_at = now(), passkey = coalesce($2, passkey) WHERE id = $1",
    )
    .bind(row_id)
    .bind(value)
    .execute(conn)
    .await?;
    Ok(())
}

impl AuthService {
    fn webauthn(&self) -> AuthResult<&Webauthn> {
        self.webauthn
            .as_deref()
            .ok_or(AuthError::PasskeysNotConfigured)
    }

    /// Whether `auth.public_url` is set, so passkeys can be used.
    pub fn passkeys_enabled(&self) -> bool {
        self.webauthn.is_some()
    }

    pub async fn list_passkeys(&self, user_id: Uuid) -> AuthResult<Vec<PasskeyInfo>> {
        Ok(sqlx::query_as(
            "SELECT id, name, created_at, last_used_at FROM user_passkeys \
              WHERE user_id = $1 ORDER BY created_at",
        )
        .bind(user_id)
        .fetch_all(&self.db)
        .await?)
    }

    /// Starts adding a passkey after re-checking the password.
    pub async fn begin_passkey_registration(
        &self,
        ctx: &RequestContext,
        user: &User,
        password: &str,
    ) -> AuthResult<Ceremony> {
        self.webauthn()?;
        let mut tx = self.db.begin().await?;
        self.reauthenticate(&mut tx, ctx, user.id, password).await?;
        self.start_registration(tx, user, None).await
    }

    /// Starts adding a passkey with no password, for a single sign-on
    /// session that began less than [`RECENT_SIGN_IN`] ago: the sign-in at
    /// the identity provider stands in for re-checking a password the user
    /// may not have. An older single sign-on session may use an
    /// administrator's [passkey grant](crate::passkey_grants) instead, if it
    /// began after the grant. A password session, or an older one without a
    /// grant, gets [`AuthError::SignInTooOld`].
    pub async fn begin_passkey_registration_after_sign_in(
        &self,
        user: &User,
        session_id: Uuid,
    ) -> AuthResult<Ceremony> {
        self.webauthn()?;
        let mut tx = self.db.begin().await?;
        let recent: Option<bool> = sqlx::query_scalar(
            "SELECT created_at > now() - make_interval(secs => $3) \
                    AND NOT coalesce(auth_method LIKE 'password%', false) \
               FROM sessions WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
        )
        .bind(session_id)
        .bind(user.id)
        .bind(RECENT_SIGN_IN.as_seconds_f64())
        .fetch_optional(&mut *tx)
        .await?;
        let grant = match recent {
            Some(true) => None,
            Some(false) => Some(
                crate::passkey_grants::usable(&mut tx, user.id, session_id)
                    .await?
                    .ok_or(AuthError::SignInTooOld)?,
            ),
            None => return Err(AuthError::SignInTooOld),
        };
        self.start_registration(tx, user, grant).await
    }

    /// The key of the identity provider a session signed in with, when it
    /// was single sign-on (`auth_method` `sso:<key>`).
    pub async fn session_sso_provider(&self, session_id: Uuid) -> AuthResult<Option<String>> {
        let method: Option<Option<String>> =
            sqlx::query_scalar("SELECT auth_method FROM sessions WHERE id = $1")
                .bind(session_id)
                .fetch_optional(&self.db)
                .await?;
        Ok(method
            .flatten()
            .and_then(|m| m.strip_prefix("sso:").map(str::to_owned)))
    }

    /// `grant`: the passkey grant it's under, used up when it finishes.
    async fn start_registration(
        &self,
        mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
        user: &User,
        grant: Option<Uuid>,
    ) -> AuthResult<Ceremony> {
        let webauthn = self.webauthn()?;
        let existing = load_passkeys(&mut tx, user.id).await?;
        let exclude = existing.iter().map(|(_, p)| p.cred_id().clone()).collect();
        let (options, state): (_, PasskeyRegistration) = webauthn
            .start_passkey_registration(user.id, &user.email, &user.display_name, Some(exclude))
            .map_err(|_| AuthError::InvalidPasskey)?;
        let mut options = to_json(&options)?;
        // Require a discoverable credential so every passkey also works for
        // passwordless sign-in (as passkeys.dev recommends). Platform
        // authenticators and current security keys all support it.
        if let Some(selection) = options.pointer_mut("/publicKey/authenticatorSelection") {
            selection["residentKey"] = json!("required");
            selection["requireResidentKey"] = json!(true);
        }
        let id = store_ceremony(
            &mut tx,
            CeremonyKind::Registration,
            Some(user.id),
            None,
            to_json(&state)?,
        )
        .await?;
        if let Some(grant) = grant {
            sqlx::query("UPDATE webauthn_ceremonies SET passkey_grant_id = $2 WHERE id = $1")
                .bind(id)
                .bind(grant)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(Ceremony { id, options })
    }

    /// Finishes adding a passkey with the browser's answer.
    pub async fn finish_passkey_registration(
        &self,
        ctx: &RequestContext,
        user_id: Uuid,
        ceremony: Uuid,
        name: &str,
        credential: &RegisterPublicKeyCredential,
    ) -> AuthResult<RegisteredPasskey> {
        let webauthn = self.webauthn()?;
        let name = normalize_name(name)?;
        let mut tx = self.db.begin().await?;
        let grant: Option<Uuid> = sqlx::query_scalar(
            "SELECT passkey_grant_id FROM webauthn_ceremonies \
              WHERE id = $1 AND kind = 'registration' AND user_id = $2",
        )
        .bind(ceremony)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        let state: PasskeyRegistration = take_ceremony(
            &mut tx,
            ceremony,
            CeremonyKind::Registration,
            Some(user_id),
            None,
        )
        .await?;
        let passkey = webauthn
            .finish_passkey_registration(credential, &state)
            .map_err(|_| AuthError::InvalidPasskey)?;
        let first_factor = !mfa::has_mfa(&mut tx, user_id).await?;
        let id = huxley_core::new_id();
        let info: PasskeyInfo = sqlx::query_as(
            "INSERT INTO user_passkeys (id, user_id, credential_id, name, passkey) \
             VALUES ($1, $2, $3, $4, $5) RETURNING id, name, created_at, last_used_at",
        )
        .bind(id)
        .bind(user_id)
        .bind(AsRef::<[u8]>::as_ref(passkey.cred_id()))
        .bind(&name)
        .bind(to_json(&passkey)?)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match huxley_db::violated_constraint(&e) {
            Some("user_passkeys_credential_id_key") => AuthError::PasskeyAlreadyRegistered,
            _ => AuthError::from(e),
        })?;
        if let Some(grant) = grant {
            crate::passkey_grants::use_up(&mut tx, ctx, user_id, grant, id).await?;
        }
        let recovery_codes = if first_factor {
            Some(mfa::replace_recovery_codes(&mut tx, user_id).await?)
        } else {
            None
        };
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new("auth.passkey_added")
                .target("user", user_id)
                .details(json!({ "passkey": id, "name": name, "firstFactor": first_factor })),
        )
        .await?;
        crate::notify_security(
            &mut tx,
            user_id,
            huxley_notify::kinds::MFA_CHANGED,
            &format!("A passkey was added: {name}"),
        )
        .await?;
        tx.commit().await?;
        Ok(RegisteredPasskey {
            passkey: info,
            recovery_codes,
        })
    }

    pub async fn rename_passkey(
        &self,
        ctx: &RequestContext,
        user_id: Uuid,
        id: Uuid,
        name: &str,
    ) -> AuthResult<PasskeyInfo> {
        let name = normalize_name(name)?;
        let mut tx = self.db.begin().await?;
        let info: PasskeyInfo = sqlx::query_as(
            "UPDATE user_passkeys SET name = $3 WHERE id = $1 AND user_id = $2 \
             RETURNING id, name, created_at, last_used_at",
        )
        .bind(id)
        .bind(user_id)
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthError::PasskeyNotFound)?;
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new("auth.passkey_renamed")
                .target("user", user_id)
                .details(json!({ "passkey": id, "name": name })),
        )
        .await?;
        tx.commit().await?;
        Ok(info)
    }

    /// Removes a passkey. A user who signs in with a password can't remove
    /// their last one (ADR-124): only an administrator's MFA reset does that.
    /// If it was the last, their recovery codes go too.
    pub async fn delete_passkey(
        &self,
        ctx: &RequestContext,
        user_id: Uuid,
        id: Uuid,
    ) -> AuthResult<()> {
        let mut tx = self.db.begin().await?;
        // Serializes removals, so two at once can't both pass the check below.
        sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        // (passkeys, whether this one is theirs and they have a password)
        let (count, has_password): (i64, bool) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM user_passkeys WHERE user_id = $1), \
                    EXISTS (SELECT 1 FROM user_passkeys k WHERE k.user_id = $1 AND k.id = $2) \
                    AND EXISTS (SELECT 1 FROM user_passwords p WHERE p.user_id = $1)",
        )
        .bind(user_id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if count == 1 && has_password {
            return Err(AuthError::LastPasskey);
        }
        let deleted = sqlx::query("DELETE FROM user_passkeys WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Err(AuthError::PasskeyNotFound);
        }
        let last_factor = !mfa::has_mfa(&mut tx, user_id).await?;
        if last_factor {
            mfa::delete_recovery_codes(&mut tx, user_id).await?;
        }
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new("auth.passkey_removed")
                .target("user", user_id)
                .details(json!({ "passkey": id, "mfaRemaining": !last_factor })),
        )
        .await?;
        crate::notify_security(
            &mut tx,
            user_id,
            huxley_notify::kinds::MFA_CHANGED,
            "A passkey was removed",
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Options for answering an MFA challenge with one of the user's passkeys.
    pub async fn begin_mfa_passkey(&self, challenge: &str) -> AuthResult<Ceremony> {
        let webauthn = self.webauthn()?;
        let mut tx = self.db.begin().await?;
        let (challenge_id, user_id) = mfa::find_open_challenge(&mut tx, challenge).await?;
        let passkeys: Vec<Passkey> = load_passkeys(&mut tx, user_id)
            .await?
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        if passkeys.is_empty() {
            return Err(AuthError::MfaNotEnabled);
        }
        let (options, state): (_, PasskeyAuthentication) = webauthn
            .start_passkey_authentication(&passkeys)
            .map_err(|_| AuthError::InvalidPasskey)?;
        let id = store_ceremony(
            &mut tx,
            CeremonyKind::Mfa,
            Some(user_id),
            Some(challenge_id),
            to_json(&state)?,
        )
        .await?;
        tx.commit().await?;
        Ok(Ceremony {
            id,
            options: to_json(&options)?,
        })
    }

    /// Verifies a passkey answer to an MFA challenge. Returns `Ok(false)` for
    /// a wrong or unknown credential so the caller counts the failure.
    pub(crate) async fn check_mfa_passkey(
        &self,
        conn: &mut PgConnection,
        user_id: Uuid,
        challenge_id: Uuid,
        ceremony: Uuid,
        credential: &PublicKeyCredential,
    ) -> AuthResult<bool> {
        let webauthn = self.webauthn()?;
        let state: PasskeyAuthentication = match take_ceremony(
            conn,
            ceremony,
            CeremonyKind::Mfa,
            Some(user_id),
            Some(challenge_id),
        )
        .await
        {
            Ok(state) => state,
            Err(AuthError::InvalidCeremony) => return Ok(false),
            Err(e) => return Err(e),
        };
        let Ok(result) = webauthn.finish_passkey_authentication(credential, &state) else {
            return Ok(false);
        };
        let mut passkeys = load_passkeys(conn, user_id).await?;
        let Some((row_id, passkey)) = passkeys
            .iter_mut()
            .find(|(_, p)| p.cred_id() == result.cred_id())
        else {
            return Ok(false);
        };
        record_use(conn, *row_id, passkey, &result).await?;
        Ok(true)
    }

    /// Options for a signed-in user's passkey check (ADR-144): proof that
    /// it's them, at the device now, with user verification (a PIN or
    /// biometric). Signs nobody in. A password or code never stands in.
    pub async fn begin_passkey_check(&self, user_id: Uuid) -> AuthResult<Ceremony> {
        let webauthn = self.webauthn()?;
        let mut tx = self.db.begin().await?;
        let passkeys: Vec<Passkey> = load_passkeys(&mut tx, user_id)
            .await?
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        if passkeys.is_empty() {
            return Err(AuthError::MfaNotEnabled);
        }
        let (options, state): (_, PasskeyAuthentication) = webauthn
            .start_passkey_authentication(&passkeys)
            .map_err(|_| AuthError::InvalidPasskey)?;
        let id = store_ceremony(
            &mut tx,
            CeremonyKind::Verify,
            Some(user_id),
            None,
            to_json(&state)?,
        )
        .await?;
        tx.commit().await?;
        Ok(Ceremony {
            id,
            options: to_json(&options)?,
        })
    }

    /// Checks the answer to [`Self::begin_passkey_check`], using the
    /// ceremony up (once, within five minutes, for that user only).
    /// `InvalidPasskey` when it doesn't verify.
    pub(crate) async fn check_passkey(
        &self,
        conn: &mut PgConnection,
        user_id: Uuid,
        ceremony: Uuid,
        credential: &PublicKeyCredential,
    ) -> AuthResult<()> {
        let webauthn = self.webauthn()?;
        let state: PasskeyAuthentication =
            take_ceremony(conn, ceremony, CeremonyKind::Verify, Some(user_id), None)
                .await
                .map_err(|_| AuthError::InvalidPasskey)?;
        let result = webauthn
            .finish_passkey_authentication(credential, &state)
            .map_err(|_| AuthError::InvalidPasskey)?;
        if !result.user_verified() {
            return Err(AuthError::InvalidPasskey);
        }
        let mut passkeys = load_passkeys(conn, user_id).await?;
        let (row_id, passkey) = passkeys
            .iter_mut()
            .find(|(_, p)| p.cred_id() == result.cred_id())
            .ok_or(AuthError::InvalidPasskey)?;
        record_use(conn, *row_id, passkey, &result).await
    }

    /// Options for passwordless sign-in. The browser lets the user pick any
    /// passkey they have for this site.
    pub async fn begin_passkey_login(&self) -> AuthResult<Ceremony> {
        let webauthn = self.webauthn()?;
        let (options, state): (_, DiscoverableAuthentication) = webauthn
            .start_discoverable_authentication()
            .map_err(|_| AuthError::InvalidPasskey)?;
        let mut options = to_json(&options)?;
        // webauthn-rs asks for conditional mediation (autofill). The client
        // decides how to present the prompt, so leave that to it.
        if let Some(object) = options.as_object_mut() {
            object.remove("mediation");
        }
        let mut conn = self.db.acquire().await?;
        let id =
            store_ceremony(&mut conn, CeremonyKind::Login, None, None, to_json(&state)?).await?;
        Ok(Ceremony { id, options })
    }

    /// Finishes passwordless sign-in. Every failure is `InvalidPasskey`, so
    /// responses don't reveal whether an account exists.
    pub async fn finish_passkey_login(
        &self,
        ctx: &RequestContext,
        ceremony: Uuid,
        credential: &PublicKeyCredential,
    ) -> AuthResult<LoginSuccess> {
        let webauthn = self.webauthn()?;
        let mut tx = self.db.begin().await?;
        let state: DiscoverableAuthentication =
            take_ceremony(&mut tx, ceremony, CeremonyKind::Login, None, None)
                .await
                .map_err(|_| AuthError::InvalidPasskey)?;
        let (user_id, cred_id) = webauthn
            .identify_discoverable_authentication(credential)
            .map_err(|_| AuthError::InvalidPasskey)?;
        let row: Option<(Uuid, Value, UserStatus, Option<OffsetDateTime>)> = sqlx::query_as(
            "SELECT p.id, p.passkey, u.status, u.locked_until \
               FROM user_passkeys p JOIN users u ON u.id = p.user_id \
              WHERE p.credential_id = $1 AND p.user_id = $2 \
              FOR UPDATE OF p, u",
        )
        .bind(cred_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
        let now = OffsetDateTime::now_utc();
        let failure = match &row {
            None => Some("unknown_passkey"),
            Some((_, _, UserStatus::Disabled, _)) => Some("disabled"),
            Some((_, _, _, Some(until))) if *until > now => Some("locked"),
            Some(_) => None,
        };
        let verified = match (&row, failure) {
            (Some((row_id, value, _, _)), None) => {
                let mut passkey: Passkey = from_json(value.clone())?;
                match webauthn.finish_discoverable_authentication_v2(credential, state, &passkey) {
                    Ok(result) => {
                        record_use(&mut tx, *row_id, &mut passkey, &result).await?;
                        Ok(())
                    }
                    Err(_) => Err("bad_signature"),
                }
            }
            (_, Some(reason)) => Err(reason),
            (None, None) => Err("unknown_passkey"),
        };
        if let Err(reason) = verified {
            let mut record = AuditRecord::new("auth.login_failed")
                .details(json!({ "method": "passkey", "reason": reason }));
            if row.is_some() {
                record = record.target("user", user_id);
            }
            audit::record(&mut tx, &ctx.clone().with_actor(Actor::Anonymous), record).await?;
            tx.commit().await?;
            return Err(AuthError::InvalidPasskey);
        }
        let success = self
            .finish_login(&mut tx, ctx, user_id, now, "passkey", true)
            .await?;
        tx.commit().await?;
        Ok(success)
    }
}

/// A passkey's public key in the form the Huxley Agent's own assertion
/// verifier takes (design §6.10.3.3): the agent checks approvals offline
/// and doesn't link webauthn-rs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPasskeyKey {
    pub credential_id: Vec<u8>,
    /// `ES256` (P-256, uncompressed SEC1), `ES384` (P-384, uncompressed
    /// SEC1), `RS256` (a DER `RSAPublicKey`) or `EdDSA` (Ed25519, 32 bytes).
    pub algorithm: &'static str,
    pub public_key: Vec<u8>,
}

/// The raw public key of one of `user_id`'s passkeys, or `None` if the
/// credential isn't theirs or uses an algorithm agents don't verify.
pub async fn raw_public_key(
    conn: &mut sqlx::PgConnection,
    user_id: Uuid,
    credential_id: &[u8],
) -> AuthResult<Option<RawPasskeyKey>> {
    let row: Option<(sqlx::types::Json<Passkey>,)> = sqlx::query_as(
        "SELECT passkey FROM user_passkeys WHERE user_id = $1 AND credential_id = $2",
    )
    .bind(user_id)
    .bind(credential_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.and_then(|(passkey,)| raw_key_of(&passkey.0, credential_id)))
}

/// A webauthn-rs passkey's raw public key (ES256, ES384, RS256 or
/// Ed25519), for the agent's assertion verifier; `None` for other
/// algorithms. Portal passkeys use it too.
pub fn raw_key_of(passkey: &Passkey, credential_id: &[u8]) -> Option<RawPasskeyKey> {
    use webauthn_rs::prelude::{COSEAlgorithm, COSEKeyType, ECDSACurve, EDDSACurve};
    let key = passkey.get_public_key();
    let (algorithm, public_key) = match (&key.key, key.type_) {
        (COSEKeyType::EC_EC2(ec), COSEAlgorithm::ES256) if ec.curve == ECDSACurve::SECP256R1 => {
            ("ES256", sec1_point(&ec.x, &ec.y))
        }
        (COSEKeyType::EC_EC2(ec), COSEAlgorithm::ES384) if ec.curve == ECDSACurve::SECP384R1 => {
            ("ES384", sec1_point(&ec.x, &ec.y))
        }
        (COSEKeyType::RSA(rsa), COSEAlgorithm::RS256) => {
            ("RS256", rsa_public_key_der(&rsa.n, &rsa.e))
        }
        (COSEKeyType::EC_OKP(okp), _) if okp.curve == EDDSACurve::ED25519 => {
            ("EdDSA", okp.x.clone())
        }
        _ => return None,
    };
    Some(RawPasskeyKey {
        credential_id: credential_id.to_vec(),
        algorithm,
        public_key,
    })
}

/// An uncompressed SEC1 point.
fn sec1_point(x: &[u8], y: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(1 + x.len() + y.len());
    raw.push(0x04);
    raw.extend_from_slice(x);
    raw.extend_from_slice(y);
    raw
}

/// The DER `RSAPublicKey` (RFC 8017 A.1.1) for modulus `n` and exponent `e`,
/// both big-endian.
fn rsa_public_key_der(n: &[u8], e: &[u8]) -> Vec<u8> {
    let mut body = der_unsigned_integer(n);
    body.extend(der_unsigned_integer(e));
    let mut out = vec![0x30];
    out.extend(der_length(body.len()));
    out.extend(body);
    out
}

fn der_unsigned_integer(bytes: &[u8]) -> Vec<u8> {
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    let mut value = bytes[start..].to_vec();
    if value.first().is_none_or(|b| b & 0x80 != 0) {
        value.insert(0, 0);
    }
    let mut out = vec![0x02];
    out.extend(der_length(value.len()));
    out.extend(value);
    out
}

fn der_length(len: usize) -> Vec<u8> {
    if len < 0x80 {
        return vec![u8::try_from(len).expect("short form")];
    }
    let bytes: Vec<u8> = len
        .to_be_bytes()
        .into_iter()
        .skip_while(|b| *b == 0)
        .collect();
    let mut out = vec![0x80 | u8::try_from(bytes.len()).expect("a few bytes")];
    out.extend(bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rsa_keys_encode_as_minimal_der() {
        // A leading zero goes on a high-bit modulus; the exponent's padding
        // in webauthn-rs's three bytes comes off.
        assert_eq!(
            rsa_public_key_der(&[0x80, 0x01], &[0, 1, 0]),
            [
                0x30, 0x09, 0x02, 0x03, 0x00, 0x80, 0x01, 0x02, 0x02, 0x01, 0x00
            ]
        );
        assert_eq!(
            rsa_public_key_der(&[0x01], &[0x01, 0x00, 0x01]),
            [0x30, 0x08, 0x02, 0x01, 0x01, 0x02, 0x03, 0x01, 0x00, 0x01]
        );
        // A 2048-bit modulus takes long-form lengths.
        let der = rsa_public_key_der(&[0xff; 256], &[0x01, 0x00, 0x01]);
        assert_eq!(&der[..4], [0x30, 0x82, 0x01, 0x0a]);
        assert_eq!(&der[4..9], [0x02, 0x82, 0x01, 0x01, 0x00]);
        assert_eq!(der.len(), 4 + 0x010a);
    }
}
