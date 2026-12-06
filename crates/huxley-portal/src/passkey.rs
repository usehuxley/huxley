//! Passkeys for portal accounts (ADR-124): a second factor after a link or
//! password sign-in, next to the authenticator app. Bound to the portal's
//! public URL, not the staff app's.
//!
//! As for staff (`huxley_auth::passkey`), each ceremony has two halves: the
//! first stores webauthn-rs's state in `portal_webauthn_ceremonies`, the
//! second consumes it, so an answer works once and only before it expires.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;
use webauthn_rs::prelude::{
    Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Url, Webauthn, WebauthnBuilder,
};

use crate::{PortalError, PortalPrincipal, PortalResult};

const CEREMONY_TTL: Duration = Duration::minutes(5);

/// The relying party for `portal_url` (the portal's public URL), or `None`
/// when it isn't a usable URL.
pub fn relying_party(portal_url: &str) -> Option<Webauthn> {
    let origin = Url::parse(portal_url).ok()?;
    let rp_id = origin.host_str()?.to_owned();
    WebauthnBuilder::new(&rp_id, &origin)
        .ok()?
        .rp_name("Huxley portal")
        .timeout(std::time::Duration::from_secs(
            CEREMONY_TTL.whole_seconds().unsigned_abs(),
        ))
        .build()
        .ok()
}

/// A passkey, without its key material.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = PortalPasskey)]
pub struct Info {
    pub id: Uuid,
    pub name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
}

/// The first half of a ceremony: pass `options` to the browser and send
/// `ceremony` back with its answer.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PortalPasskeyCeremony)]
pub struct Ceremony {
    pub ceremony: Uuid,
    /// For `navigator.credentials.create` or `.get`.
    #[schema(value_type = Object)]
    pub options: Value,
}

/// A new passkey and, if it was their first second factor, recovery codes.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = PortalRegisteredPasskey)]
pub struct Registered {
    pub passkey: Info,
    /// Shown once.
    pub recovery_codes: Option<Vec<String>>,
}

fn bad(message: &str) -> PortalError {
    PortalError::invalid("credential", message)
}

fn to_json<T: Serialize>(value: &T) -> PortalResult<Value> {
    serde_json::to_value(value).map_err(|_| bad("the passkey could not be read"))
}

fn from_json<T: DeserializeOwned>(value: Value) -> PortalResult<T> {
    serde_json::from_value(value).map_err(|_| bad("the passkey could not be read"))
}

async fn load(conn: &mut PgConnection, account: Uuid) -> PortalResult<Vec<(Uuid, Passkey)>> {
    let rows: Vec<(Uuid, Value)> =
        sqlx::query_as("SELECT id, passkey FROM portal_passkeys WHERE account_id = $1 ORDER BY id")
            .bind(account)
            .fetch_all(conn)
            .await?;
    rows.into_iter()
        .map(|(id, v)| Ok((id, from_json(v)?)))
        .collect()
}

pub(crate) async fn count(conn: &mut PgConnection, account: Uuid) -> PortalResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM portal_passkeys WHERE account_id = $1")
            .bind(account)
            .fetch_one(conn)
            .await?,
    )
}

async fn store(
    conn: &mut PgConnection,
    account: Uuid,
    challenge: Option<Uuid>,
    state: Value,
) -> PortalResult<Uuid> {
    sqlx::query(
        "DELETE FROM portal_webauthn_ceremonies WHERE expires_at < now() - interval '1 hour'",
    )
    .execute(&mut *conn)
    .await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO portal_webauthn_ceremonies (id, account_id, challenge_id, state, expires_at) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(account)
    .bind(challenge)
    .bind(state)
    .bind(OffsetDateTime::now_utc() + CEREMONY_TTL)
    .execute(conn)
    .await?;
    Ok(id)
}

async fn take<T: DeserializeOwned>(
    conn: &mut PgConnection,
    id: Uuid,
    account: Uuid,
    challenge: Option<Uuid>,
) -> PortalResult<Option<T>> {
    let state: Option<Value> = sqlx::query_scalar(
        "DELETE FROM portal_webauthn_ceremonies \
          WHERE id = $1 AND account_id = $2 AND challenge_id IS NOT DISTINCT FROM $3 \
            AND expires_at > now() RETURNING state",
    )
    .bind(id)
    .bind(account)
    .bind(challenge)
    .fetch_optional(conn)
    .await?;
    state.map(from_json).transpose()
}

pub async fn list(conn: &mut PgConnection, account: Uuid) -> PortalResult<Vec<Info>> {
    Ok(sqlx::query_as(
        "SELECT id, name, created_at, last_used_at FROM portal_passkeys \
          WHERE account_id = $1 ORDER BY created_at",
    )
    .bind(account)
    .fetch_all(conn)
    .await?)
}

/// Starts adding a passkey for the signed-in account.
pub async fn begin_registration(
    conn: &mut PgConnection,
    webauthn: &Webauthn,
    principal: &PortalPrincipal,
) -> PortalResult<Ceremony> {
    let existing = load(&mut *conn, principal.account_id).await?;
    let exclude = existing.iter().map(|(_, p)| p.cred_id().clone()).collect();
    let display = if principal.name.trim().is_empty() {
        principal.email.as_str()
    } else {
        principal.name.as_str()
    };
    let (options, state): (_, PasskeyRegistration) = webauthn
        .start_passkey_registration(
            principal.account_id,
            &principal.email,
            display,
            Some(exclude),
        )
        .map_err(|_| bad("a passkey can't be added now"))?;
    let ceremony = store(&mut *conn, principal.account_id, None, to_json(&state)?).await?;
    Ok(Ceremony {
        ceremony,
        options: to_json(&options)?,
    })
}

/// Finishes adding a passkey. The first second factor comes with recovery
/// codes, and lifts this session's setup-only limit.
pub async fn finish_registration(
    conn: &mut PgConnection,
    webauthn: &Webauthn,
    ctx: &RequestContext,
    principal: &PortalPrincipal,
    ceremony: Uuid,
    name: &str,
    credential: &RegisterPublicKeyCredential,
) -> PortalResult<Registered> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(PortalError::invalid(
            "name",
            "enter a name of 1 to 100 characters",
        ));
    }
    let Some(state) =
        take::<PasskeyRegistration>(&mut *conn, ceremony, principal.account_id, None).await?
    else {
        return Err(PortalError::invalid(
            "ceremony",
            "the passkey request expired; try again",
        ));
    };
    let passkey = webauthn
        .finish_passkey_registration(credential, &state)
        .map_err(|_| bad("the passkey could not be verified"))?;
    let first = !crate::mfa::has_factor(&mut *conn, principal.account_id).await?;
    let info: Info = sqlx::query_as(
        "INSERT INTO portal_passkeys (id, account_id, credential_id, name, passkey) \
         VALUES ($1, $2, $3, $4, $5) RETURNING id, name, created_at, last_used_at",
    )
    .bind(huxley_core::new_id())
    .bind(principal.account_id)
    .bind(AsRef::<[u8]>::as_ref(passkey.cred_id()))
    .bind(name)
    .bind(to_json(&passkey)?)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| match huxley_db::violated_constraint(&e) {
        Some("portal_passkeys_credential_id_key") => {
            PortalError::Conflict("this passkey is already added".into())
        }
        _ => PortalError::from(e),
    })?;
    let recovery_codes = if first {
        Some(crate::mfa::new_recovery_codes(&mut *conn, principal.account_id).await?)
    } else {
        None
    };
    sqlx::query("UPDATE portal_sessions SET mfa_setup_required = false WHERE id = $1")
        .bind(principal.session_id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("portal.passkey_added")
            .org(principal.org_id)
            .target("portal_account", principal.account_id)
            .details(json!({ "passkey": info.id, "name": name, "firstFactor": first })),
    )
    .await?;
    Ok(Registered {
        passkey: info,
        recovery_codes,
    })
}

/// Removes a passkey, unless it's their last second factor.
pub async fn remove(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    principal: &PortalPrincipal,
    id: Uuid,
) -> PortalResult<()> {
    sqlx::query("SELECT 1 FROM portal_accounts WHERE id = $1 FOR UPDATE")
        .bind(principal.account_id)
        .execute(&mut *conn)
        .await?;
    let mine: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM portal_passkeys WHERE id = $1 AND account_id = $2)",
    )
    .bind(id)
    .bind(principal.account_id)
    .fetch_one(&mut *conn)
    .await?;
    if !mine {
        return Err(PortalError::NotFound);
    }
    let totp: bool = sqlx::query_scalar(
        "SELECT totp_confirmed_at IS NOT NULL FROM portal_accounts WHERE id = $1",
    )
    .bind(principal.account_id)
    .fetch_one(&mut *conn)
    .await?;
    if !totp && count(&mut *conn, principal.account_id).await? <= 1 {
        return Err(PortalError::Conflict(
            "this is your last second factor; add another before removing it".into(),
        ));
    }
    sqlx::query("DELETE FROM portal_passkeys WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("portal.passkey_removed")
            .org(principal.org_id)
            .target("portal_account", principal.account_id)
            .details(json!({ "passkey": id })),
    )
    .await?;
    Ok(())
}

/// Options for answering a sign-in challenge with a passkey.
pub(crate) async fn begin_mfa(
    conn: &mut PgConnection,
    webauthn: &Webauthn,
    account: Uuid,
    challenge: Uuid,
) -> PortalResult<Ceremony> {
    let passkeys: Vec<Passkey> = load(&mut *conn, account)
        .await?
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    if passkeys.is_empty() {
        return Err(PortalError::Conflict("no passkey is set up".into()));
    }
    let (options, state): (_, PasskeyAuthentication) = webauthn
        .start_passkey_authentication(&passkeys)
        .map_err(|_| bad("a passkey can't be used now"))?;
    let ceremony = store(&mut *conn, account, Some(challenge), to_json(&state)?).await?;
    Ok(Ceremony {
        ceremony,
        options: to_json(&options)?,
    })
}

/// Checks a passkey answer to a sign-in challenge.
pub(crate) async fn check_mfa(
    conn: &mut PgConnection,
    webauthn: &Webauthn,
    account: Uuid,
    challenge: Uuid,
    ceremony: Uuid,
    credential: &PublicKeyCredential,
) -> PortalResult<bool> {
    let Some(state) =
        take::<PasskeyAuthentication>(&mut *conn, ceremony, account, Some(challenge)).await?
    else {
        return Ok(false);
    };
    let Ok(result) = webauthn.finish_passkey_authentication(credential, &state) else {
        return Ok(false);
    };
    let mut passkeys = load(&mut *conn, account).await?;
    let Some((row, passkey)) = passkeys
        .iter_mut()
        .find(|(_, p)| p.cred_id() == result.cred_id())
    else {
        return Ok(false);
    };
    let changed = passkey.update_credential(&result).unwrap_or(false);
    let value = changed.then(|| to_json(passkey)).transpose()?;
    sqlx::query(
        "UPDATE portal_passkeys SET last_used_at = now(), passkey = coalesce($2, passkey) WHERE id = $1",
    )
    .bind(*row)
    .bind(value)
    .execute(&mut *conn)
    .await?;
    Ok(true)
}
