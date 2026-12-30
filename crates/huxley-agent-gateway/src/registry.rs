//! The agent registry: the agent CA, enrolment tokens and devices
//! (§6.10.4.4, §6.10.5).
//!
//! Two kinds of caller use it:
//!
//! - **The Huxley server** (as `huxley_app`): makes and rotates the CA,
//!   creates and revokes enrolment tokens, approves, quarantines and revokes
//!   devices. Those writes are audited. Callers check `agent:manage`.
//! - **The agent gateway** (as `huxley_agent_gateway`): loads the CA,
//!   enrols devices, hands out certificates, identifies callers, renews and
//!   records heartbeats. It can't write the audit log, so it records
//!   [`agent_device_events`](event) for the engine to forward.
//!
//! The device and organization always come from the certificate, never
//! from a request.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::DeviceKemPublic;
use huxley_core::RequestContext;
use huxley_crypto::{Binding, Crypto, CryptoError};
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use std::collections::BTreeMap;
use std::net::IpAddr;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use x509_parser::prelude::{FromDer, X509Certificate};
use zeroize::Zeroizing;

use crate::ca::{self, Ca, CaError};

const CA_PURPOSE: &str = "agent_ca_key";
/// A CA is replaced once it's this old, or has this little time left.
pub const ROTATE_AFTER_DAYS: i64 = 365;
/// How long a replaced CA stays trusted, so devices learn its successor
/// when they renew (weekly).
pub const OVERLAP_DAYS: i64 = 365;
/// The gateway's certificate comes from the oldest trusted CA with at least
/// this much trust left.
pub const SERVER_MARGIN_DAYS: i64 = 120;
/// Token prefix: "huxley agent enrolment".
pub const TOKEN_PREFIX: &str = "hxae_";
/// Longest a token may live.
pub const MAX_TOKEN_DAYS: i64 = 365;
const MAX_HARDWARE_FACTS: usize = 32;
const MAX_FACT_LEN: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("not found")]
    NotFound,
    /// Deliberately vague: unknown, expired, revoked and used-up tokens look
    /// the same to the caller.
    #[error("this enrolment token can't be used")]
    BadToken,
    #[error("this enrolment can't be checked")]
    BadPoll,
    #[error("{0}")]
    Invalid(String),
    #[error("there is no agent CA yet; the Huxley server makes it on start")]
    NoCa,
    #[error("there is no root organization")]
    NoRoot,
    /// The run is large enough to need the person's passkey (§6.10.5.4).
    #[error("{0}")]
    ConfirmationRequired(String),
    #[error(transparent)]
    Ca(#[from] CaError),
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type RegistryResult<T> = Result<T, RegistryError>;

#[allow(clippy::needless_pass_by_value)] // used as map_err(db)
fn db(e: huxley_db::DbError) -> RegistryError {
    RegistryError::Invalid(e.to_string())
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes)
        .as_ref()
        .to_vec()
}

fn random_secret(prefix: &str) -> String {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut bytes = [0u8; 32];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut bytes)
        .expect("the OS random source works");
    format!("{prefix}{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// The serial of a DER certificate, as stored in `cert_serial`.
pub fn serial_of(der: &[u8]) -> Option<String> {
    X509Certificate::from_der(der)
        .ok()
        .map(|(_, c)| c.raw_serial_as_string())
}

// ---------------------------------------------------------------------------
// The CA
// ---------------------------------------------------------------------------

/// The trusted agent CAs.
#[derive(Debug)]
pub struct Cas {
    /// Issues device certificates: the newest CA.
    pub issuer: Ca,
    /// Issues the gateway's certificate.
    pub server: Ca,
    /// Every trusted CA, newest first: what the gateway trusts for devices
    /// and devices trust for the gateway.
    pub bundle_pem: String,
}

#[derive(sqlx::FromRow)]
struct CaRow {
    org_id: Uuid,
    cert_pem: String,
    key_sealed: Vec<u8>,
    not_after: OffsetDateTime,
    retire_at: Option<OffsetDateTime>,
    created_at: OffsetDateTime,
}

impl CaRow {
    fn trusted_until(&self) -> OffsetDateTime {
        self.retire_at
            .map_or(self.not_after, |r| r.min(self.not_after))
    }

    fn due(&self, now: OffsetDateTime) -> bool {
        let year = Duration::days(ROTATE_AFTER_DAYS);
        now - self.created_at >= year || self.not_after - now <= year
    }

    async fn load(&self, crypto: &Crypto) -> RegistryResult<Ca> {
        let binding = Binding {
            purpose: CA_PURPOSE,
            record: self.org_id,
        };
        let key = Zeroizing::new(crypto.decrypt(binding, &self.key_sealed).await?);
        let key = std::str::from_utf8(&key)
            .map_err(|_| RegistryError::Invalid("the agent CA key isn't text".into()))?;
        Ok(Ca::load(&self.cert_pem, key)?)
    }
}

async fn trusted(conn: &mut PgConnection) -> RegistryResult<Vec<CaRow>> {
    Ok(sqlx::query_as(
        "SELECT org_id, cert_pem, key_sealed, not_after, retire_at, created_at \
           FROM agent_ca WHERE LEAST(COALESCE(retire_at, not_after), not_after) > now() \
          ORDER BY created_at DESC",
    )
    .fetch_all(conn)
    .await?)
}

/// Makes the first agent CA, or a new one when the newest is due. Run by
/// the Huxley server (it holds the data keys) in system scope.
pub async fn ensure_ca(conn: &mut PgConnection, crypto: &Crypto) -> RegistryResult<bool> {
    let now = OffsetDateTime::now_utc();
    if !trusted(&mut *conn)
        .await?
        .first()
        .is_none_or(|r| r.due(now))
    {
        return Ok(false);
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('huxley.agent_ca'))")
        .execute(&mut *conn)
        .await?;
    if !trusted(&mut *conn)
        .await?
        .first()
        .is_none_or(|r| r.due(now))
    {
        return Ok(false);
    }
    let root: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
            .fetch_optional(&mut *conn)
            .await?;
    let root = root.ok_or(RegistryError::NoRoot)?;
    let new = ca::create()?;
    let sealed = crypto
        .encrypt(
            root,
            Binding {
                purpose: CA_PURPOSE,
                record: root,
            },
            new.key_pem.as_bytes(),
        )
        .await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "UPDATE agent_ca SET retire_at = LEAST(not_after, now() + make_interval(days => $1)) \
          WHERE retire_at IS NULL",
    )
    .bind(i32::try_from(OVERLAP_DAYS).unwrap_or(365))
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO agent_ca (id, org_id, cert_pem, key_sealed, not_after) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(root)
    .bind(&new.cert_pem)
    .bind(&sealed)
    .bind(new.not_after)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        &RequestContext::system(huxley_core::Via::System),
        AuditRecord::new("agent.ca_created").target("agent_ca", id),
    )
    .await
    .map_err(db)?;
    Ok(true)
}

/// The trusted CA certificates (no keys) as one PEM bundle, newest first:
/// what an install pins for the gateway. Empty before the first CA exists.
pub async fn ca_bundle(conn: &mut PgConnection) -> RegistryResult<String> {
    let pems: Vec<String> = sqlx::query_scalar(
        "SELECT cert_pem FROM agent_ca WHERE LEAST(COALESCE(retire_at, not_after), not_after) > now() \
          ORDER BY created_at DESC",
    )
    .fetch_all(conn)
    .await?;
    Ok(pems
        .iter()
        .map(|p| p.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        + if pems.is_empty() { "" } else { "\n" })
}

/// Loads the trusted CAs. The gateway never makes them.
pub async fn cas(conn: &mut PgConnection, crypto: &Crypto) -> RegistryResult<Cas> {
    let rows = trusted(conn).await?;
    let newest = rows.first().ok_or(RegistryError::NoCa)?;
    let margin = OffsetDateTime::now_utc() + Duration::days(SERVER_MARGIN_DAYS);
    let server = rows
        .iter()
        .rev()
        .find(|r| r.trusted_until() > margin)
        .unwrap_or(newest);
    let bundle_pem = rows
        .iter()
        .map(|r| r.cert_pem.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    Ok(Cas {
        issuer: newest.load(crypto).await?,
        server: server.load(crypto).await?,
        bundle_pem,
    })
}

// ---------------------------------------------------------------------------
// Enrolment tokens (server side)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct NewToken {
    pub name: String,
    pub expires_in: Duration,
    pub max_uses: i32,
    pub auto_approve_max: Option<i32>,
    pub hostname_pattern: Option<String>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TokenView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    pub max_uses: i32,
    pub uses: i32,
    pub auto_approve_max: Option<i32>,
    pub hostname_pattern: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const TOKEN_VIEW: &str = "id, org_id, name, expires_at, max_uses, uses, auto_approve_max, \
                          hostname_pattern, revoked_at, created_at";

/// Creates a token for devices of `org_id`; returns it and its secret,
/// which is shown once.
pub async fn create_token(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    new: &NewToken,
) -> RegistryResult<(TokenView, String)> {
    let name = new.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(RegistryError::Invalid(
            "a token needs a name of up to 200 characters".into(),
        ));
    }
    if new.expires_in <= Duration::ZERO || new.expires_in > Duration::days(MAX_TOKEN_DAYS) {
        return Err(RegistryError::Invalid(format!(
            "a token expires within {MAX_TOKEN_DAYS} days"
        )));
    }
    if !(1..=100_000).contains(&new.max_uses) {
        return Err(RegistryError::Invalid("uses must be 1 to 100000".into()));
    }
    if new
        .auto_approve_max
        .is_some_and(|n| n < 0 || n > new.max_uses)
    {
        return Err(RegistryError::Invalid(
            "auto-approval can cover at most the token's uses".into(),
        ));
    }
    let pattern = new
        .hostname_pattern
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    if pattern.is_some_and(|p| p.len() > 200) {
        return Err(RegistryError::Invalid("hostname pattern too long".into()));
    }
    let secret = random_secret(TOKEN_PREFIX);
    let id = huxley_core::new_id();
    let provider = crate::policy::provider_of(&mut *conn, org_id).await?;
    let view: TokenView = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO agent_enrollment_tokens \
            (id, org_id, name, token_hash, expires_at, max_uses, auto_approve_max, hostname_pattern, created_by, \
             provider_org_id) \
         VALUES ($1, $2, $3, $4, now() + $5, $6, $7, $8, $9, $10) RETURNING {TOKEN_VIEW}"
    )))
    .bind(id)
    .bind(org_id)
    .bind(name)
    .bind(sha256(secret.as_bytes()))
    .bind(new.expires_in)
    .bind(new.max_uses)
    .bind(new.auto_approve_max)
    .bind(pattern)
    .bind(ctx.actor.id())
    .bind(provider)
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.enrollment_token_created")
            .org(org_id)
            .target("agent_enrollment_token", id)
            .details(json!({
                "name": name, "maxUses": new.max_uses,
                "autoApproveMax": new.auto_approve_max, "hostnamePattern": pattern,
            })),
    )
    .await
    .map_err(db)?;
    Ok((view, secret))
}

pub async fn list_tokens(conn: &mut PgConnection) -> RegistryResult<Vec<TokenView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {TOKEN_VIEW} FROM agent_enrollment_tokens ORDER BY created_at DESC"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn get_token(conn: &mut PgConnection, id: Uuid) -> RegistryResult<TokenView> {
    let found: Option<TokenView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {TOKEN_VIEW} FROM agent_enrollment_tokens WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?;
    found.ok_or(RegistryError::NotFound)
}

pub async fn revoke_token(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> RegistryResult<TokenView> {
    let view: Option<TokenView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE agent_enrollment_tokens SET revoked_at = COALESCE(revoked_at, now()) \
          WHERE id = $1 RETURNING {TOKEN_VIEW}"
    )))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let view = view.ok_or(RegistryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.enrollment_token_revoked")
            .org(view.org_id)
            .target("agent_enrollment_token", id),
    )
    .await
    .map_err(db)?;
    Ok(view)
}

// ---------------------------------------------------------------------------
// Devices (server side)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema, sqlx::Type)]
#[sqlx(type_name = "agent_device_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum DeviceStatus {
    Pending,
    Active,
    Quarantined,
    Revoked,
}

impl DeviceStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Quarantined => "quarantined",
            Self::Revoked => "revoked",
        }
    }
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub status: DeviceStatus,
    pub status_reason: Option<String>,
    pub hostname: String,
    pub os: String,
    pub os_version: Option<String>,
    pub arch: Option<String>,
    pub serial: Option<String>,
    pub kem_fingerprint: String,
    pub agent_version: Option<String>,
    pub ceiling: Option<String>,
    pub suites: Vec<String>,
    /// The CMDB asset its inventory is kept on.
    pub asset_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cert_expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The relay its last check-in came through, as it reported it
    /// (ADR-138); none for a direct or proxied connection.
    pub via_relay_id: Option<Uuid>,
    /// That relay's hostname, when the caller can see it.
    pub via_relay_hostname: Option<String>,
}

const DEVICE_VIEW: &str = "id, org_id, status, status_reason, hostname, os, os_version, arch, \
                           serial, kem_fingerprint, agent_version, ceiling, suites, asset_id, \
                           cert_expires_at, last_seen_at, approved_at, created_at, via_relay_id, \
                           (SELECT r.hostname FROM agent_devices r \
                             WHERE r.id = agent_devices.via_relay_id) AS via_relay_hostname";

/// A relay (ADR-138): an agent with `[relay]` in its local config, as it
/// last reported itself.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RelayView {
    /// The relay's own device.
    pub device_id: Uuid,
    pub org_id: Uuid,
    pub hostname: String,
    /// The device's status: a relay forwards only while it's active.
    pub device_status: DeviceStatus,
    /// Switched off in Huxley when false.
    pub enabled: bool,
    pub listen: String,
    pub max_connections: i32,
    pub max_per_source: i32,
    pub idle_timeout_secs: i32,
    pub active_connections: i32,
    /// Whether its relay process (sc-251) was running and listening at the
    /// last check-in.
    pub listening: bool,
    /// Since the relay process started.
    pub accepted_connections: i64,
    pub refused_connections: i64,
    /// Devices whose last check-in, in the last 10 minutes, came through it.
    pub agents: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub first_seen_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen_at: OffsetDateTime,
    /// When someone last switched it off or on.
    #[serde(with = "time::serde::rfc3339::option")]
    pub changed_at: Option<OffsetDateTime>,
}

const RELAY_VIEW: &str = "SELECT r.device_id, r.org_id, d.hostname, d.status AS device_status, \
        r.enabled, r.listen, r.max_connections, r.max_per_source, r.idle_timeout_secs, \
        r.active_connections, r.listening, r.accepted_connections, r.refused_connections, \
        (SELECT count(*) FROM agent_devices a WHERE a.via_relay_id = r.device_id \
            AND a.via_relay_at > now() - interval '10 minutes') AS agents, \
        r.first_seen_at, r.last_seen_at, r.changed_at \
   FROM agent_relays r JOIN agent_devices d ON d.id = r.device_id";

/// Relays in the caller's scope.
pub async fn list_relays(conn: &mut PgConnection) -> RegistryResult<Vec<RelayView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{RELAY_VIEW} ORDER BY d.hostname, r.device_id"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn get_relay(conn: &mut PgConnection, device_id: Uuid) -> RegistryResult<RelayView> {
    let found: Option<RelayView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{RELAY_VIEW} WHERE r.device_id = $1"
    )))
    .bind(device_id)
    .fetch_optional(conn)
    .await?;
    found.ok_or(RegistryError::NotFound)
}

/// Switches a relay off (it stops forwarding at its next heartbeat) or back
/// on. Audited as `agent.relay_disabled` or `agent.relay_enabled`.
pub async fn set_relay_enabled(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    device_id: Uuid,
    enabled: bool,
) -> RegistryResult<RelayView> {
    let relay = get_relay(&mut *conn, device_id).await?;
    if relay.enabled == enabled {
        return Ok(relay);
    }
    sqlx::query(
        "UPDATE agent_relays SET enabled = $2, changed_by = $3, changed_at = now() \
          WHERE device_id = $1",
    )
    .bind(device_id)
    .bind(enabled)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if enabled {
            "agent.relay_enabled"
        } else {
            "agent.relay_disabled"
        })
        .org(relay.org_id)
        .target("agent_device", device_id)
        .details(json!({ "hostname": relay.hostname, "listen": relay.listen })),
    )
    .await
    .map_err(db)?;
    get_relay(conn, device_id).await
}

/// A client's relay list (sc-249): the relays its devices try after the
/// ones in their own config.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RelayListView {
    pub org_id: Uuid,
    /// `host:port`, tried in order.
    pub relays: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

/// The most relays in a list (the agent refuses longer ones).
pub const MAX_RELAY_LIST: usize = 16;

/// Checks and tidies a relay list: `host:port` each, no duplicates, at
/// most [`MAX_RELAY_LIST`].
pub fn check_relay_list(relays: &[String]) -> RegistryResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for r in relays.iter().map(|r| r.trim()).filter(|r| !r.is_empty()) {
        let ok = r.len() <= 255
            && !r.chars().any(|c| c.is_whitespace() || c.is_control())
            && r.rsplit_once(':')
                .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok_and(|p| p > 0));
        if !ok {
            return Err(RegistryError::Invalid(format!(
                "{r:?} isn't an address and port like 10.0.0.5:8445"
            )));
        }
        if !out.iter().any(|have| have.eq_ignore_ascii_case(r)) {
            out.push(r.to_owned());
        }
    }
    if out.is_empty() {
        return Err(RegistryError::Invalid("list at least one relay".into()));
    }
    if out.len() > MAX_RELAY_LIST {
        return Err(RegistryError::Invalid(format!(
            "at most {MAX_RELAY_LIST} relays"
        )));
    }
    Ok(out)
}

/// Relay lists in the caller's scope.
pub async fn list_relay_lists(conn: &mut PgConnection) -> RegistryResult<Vec<RelayListView>> {
    Ok(
        sqlx::query_as("SELECT org_id, relays, changed_at FROM agent_relay_lists ORDER BY org_id")
            .fetch_all(conn)
            .await?,
    )
}

/// The organization's relay list, if it has one.
pub async fn relay_list(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> RegistryResult<Option<Vec<String>>> {
    Ok(
        sqlx::query_scalar("SELECT relays FROM agent_relay_lists WHERE org_id = $1")
            .bind(org_id)
            .fetch_optional(conn)
            .await?,
    )
}

/// Sets (or replaces) the organization's relay list; its devices pick it
/// up at their next heartbeat. Audited as `agent.relay_list_set`.
pub async fn set_relay_list(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    relays: &[String],
) -> RegistryResult<RelayListView> {
    let relays = check_relay_list(relays)?;
    let view: RelayListView = sqlx::query_as(
        "INSERT INTO agent_relay_lists (org_id, relays, changed_by) VALUES ($1, $2, $3) \
         ON CONFLICT (org_id) DO UPDATE SET relays = EXCLUDED.relays, \
                changed_by = EXCLUDED.changed_by, changed_at = now() \
         RETURNING org_id, relays, changed_at",
    )
    .bind(org_id)
    .bind(&relays)
    .bind(ctx.actor.id())
    .fetch_one(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.relay_list_set")
            .org(org_id)
            .target("organization", org_id)
            .details(json!({ "relays": relays })),
    )
    .await
    .map_err(db)?;
    Ok(view)
}

/// Removes the organization's relay list: its devices drop it at their
/// next heartbeat. Audited as `agent.relay_list_removed`.
pub async fn remove_relay_list(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
) -> RegistryResult<()> {
    let removed: Option<Vec<String>> =
        sqlx::query_scalar("DELETE FROM agent_relay_lists WHERE org_id = $1 RETURNING relays")
            .bind(org_id)
            .fetch_optional(&mut *conn)
            .await?;
    let relays = removed.ok_or(RegistryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.relay_list_removed")
            .org(org_id)
            .target("organization", org_id)
            .details(json!({ "relays": relays })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// A site's relay list (sc-288): for the devices at that site (through
/// their CRM asset), in place of their organization's list.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SiteRelayListView {
    pub site_id: Uuid,
    pub org_id: Uuid,
    pub site_name: String,
    /// `host:port`, tried in order.
    pub relays: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

const SITE_RELAY_LIST: &str = "SELECT l.site_id, l.org_id, s.name AS site_name, l.relays, l.changed_at \
       FROM agent_site_relay_lists l JOIN crm_sites s ON s.id = l.site_id";

/// Site relay lists in the caller's scope.
pub async fn list_site_relay_lists(
    conn: &mut PgConnection,
) -> RegistryResult<Vec<SiteRelayListView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SITE_RELAY_LIST} ORDER BY l.org_id, lower(s.name), l.site_id"
    )))
    .fetch_all(conn)
    .await?)
}

/// A site with Huxley Agent devices (through their CRM assets), which a
/// relay list can be set for.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AgentSiteView {
    pub site_id: Uuid,
    pub org_id: Uuid,
    pub name: String,
    /// Devices at the site, revoked ones left out.
    pub devices: i64,
}

/// Sites in the caller's scope that have devices (not archived).
pub async fn list_agent_sites(conn: &mut PgConnection) -> RegistryResult<Vec<AgentSiteView>> {
    Ok(sqlx::query_as(
        "SELECT s.id AS site_id, s.org_id, s.name, count(*) AS devices \
           FROM agent_devices d JOIN assets a ON a.id = d.asset_id \
           JOIN crm_sites s ON s.id = a.site_id \
          WHERE s.archived_at IS NULL AND d.status <> 'revoked' \
          GROUP BY s.id, s.org_id, s.name ORDER BY s.org_id, lower(s.name), s.id",
    )
    .fetch_all(conn)
    .await?)
}

/// Sets (or replaces) a site's relay list; the site's devices pick it up
/// at their next heartbeat. The site must be in the caller's scope.
/// Audited as `agent.site_relay_list_set`.
pub async fn set_site_relay_list(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    site_id: Uuid,
    relays: &[String],
) -> RegistryResult<SiteRelayListView> {
    let relays = check_relay_list(relays)?;
    let org_id: Uuid = sqlx::query_scalar("SELECT org_id FROM crm_sites WHERE id = $1")
        .bind(site_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(RegistryError::NotFound)?;
    sqlx::query(
        "INSERT INTO agent_site_relay_lists (site_id, org_id, relays, changed_by) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (site_id) DO UPDATE SET relays = EXCLUDED.relays, \
                changed_by = EXCLUDED.changed_by, changed_at = now()",
    )
    .bind(site_id)
    .bind(org_id)
    .bind(&relays)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.site_relay_list_set")
            .org(org_id)
            .target("site", site_id)
            .details(json!({ "relays": relays })),
    )
    .await
    .map_err(db)?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SITE_RELAY_LIST} WHERE l.site_id = $1"
    )))
    .bind(site_id)
    .fetch_one(&mut *conn)
    .await?)
}

/// Removes a site's relay list: its devices go back to their
/// organization's at their next heartbeat. Audited as
/// `agent.site_relay_list_removed`.
pub async fn remove_site_relay_list(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    site_id: Uuid,
) -> RegistryResult<()> {
    let (org_id, relays): (Uuid, Vec<String>) = sqlx::query_as(
        "DELETE FROM agent_site_relay_lists WHERE site_id = $1 RETURNING org_id, relays",
    )
    .bind(site_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.site_relay_list_removed")
            .org(org_id)
            .target("site", site_id)
            .details(json!({ "relays": relays })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// The relay list for a device: its site's (through its CRM asset), else
/// its organization's, else none.
pub async fn device_relay_list(
    conn: &mut PgConnection,
    device_id: Uuid,
    org_id: Uuid,
) -> RegistryResult<Option<Vec<String>>> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE( \
           (SELECT l.relays FROM agent_devices d JOIN assets a ON a.id = d.asset_id \
              JOIN agent_site_relay_lists l ON l.site_id = a.site_id WHERE d.id = $1), \
           (SELECT relays FROM agent_relay_lists WHERE org_id = $2))",
    )
    .bind(device_id)
    .bind(org_id)
    .fetch_one(conn)
    .await?)
}

pub async fn list_devices(conn: &mut PgConnection) -> RegistryResult<Vec<DeviceView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {DEVICE_VIEW} FROM agent_devices ORDER BY hostname, created_at"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn get_device(conn: &mut PgConnection, id: Uuid) -> RegistryResult<DeviceView> {
    let found: Option<DeviceView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {DEVICE_VIEW} FROM agent_devices WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?;
    found.ok_or(RegistryError::NotFound)
}

/// A device's latest inventory, as the server keeps it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct InventoryView {
    pub device_id: Uuid,
    /// The inventory (see the agent docs for its fields).
    #[schema(value_type = Object)]
    pub data: serde_json::Value,
    #[serde(with = "time::serde::rfc3339")]
    pub collected_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    /// When it last reached the CMDB.
    #[serde(with = "time::serde::rfc3339::option")]
    pub synced_at: Option<OffsetDateTime>,
    /// Why it couldn't, if it couldn't.
    pub sync_problem: Option<String>,
}

pub async fn get_inventory(conn: &mut PgConnection, device: Uuid) -> RegistryResult<InventoryView> {
    let found: Option<InventoryView> = sqlx::query_as(
        "SELECT device_id, data, collected_at, received_at, synced_at, sync_problem \
           FROM agent_inventory WHERE device_id = $1",
    )
    .bind(device)
    .fetch_optional(conn)
    .await?;
    found.ok_or(RegistryError::NotFound)
}

/// Approves a pending or quarantined device. It gets its certificate on its
/// next poll.
pub async fn approve_device(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> RegistryResult<DeviceView> {
    let device = get_device(&mut *conn, id).await?;
    match device.status {
        DeviceStatus::Pending | DeviceStatus::Quarantined => {}
        DeviceStatus::Active => return Ok(device),
        DeviceStatus::Revoked => {
            return Err(RegistryError::Invalid(
                "a revoked device must enrol again".into(),
            ));
        }
    }
    sqlx::query(
        "UPDATE agent_devices SET status = 'active', status_reason = NULL, \
                approved_by = $2, approved_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.device_approved")
            .org(device.org_id)
            .target("agent_device", id)
            .details(json!({ "hostname": device.hostname, "was": device.status.as_str() })),
    )
    .await
    .map_err(db)?;
    get_device(conn, id).await
}

/// Quarantines a pending or active device: its certificate stops working
/// on its next call (only active devices are identified), until someone
/// approves it again. Workflows can quarantine and revoke, never approve
/// (sc-333).
pub async fn quarantine_device(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reason: Option<&str>,
) -> RegistryResult<DeviceView> {
    let device = get_device(&mut *conn, id).await?;
    match device.status {
        DeviceStatus::Pending | DeviceStatus::Active => {}
        DeviceStatus::Quarantined => return Ok(device),
        DeviceStatus::Revoked => {
            return Err(RegistryError::Invalid(
                "a revoked device can't be quarantined".into(),
            ));
        }
    }
    let reason = reason
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| r.chars().take(500).collect::<String>());
    sqlx::query(
        "UPDATE agent_devices SET status = 'quarantined', status_reason = $2 WHERE id = $1",
    )
    .bind(id)
    .bind(&reason)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.device_quarantined")
            .org(device.org_id)
            .target("agent_device", id)
            .details(json!({ "hostname": device.hostname, "reason": reason, "was": device.status.as_str() })),
    )
    .await
    .map_err(db)?;
    get_device(conn, id).await
}

/// Revokes a device: its certificate stops working on its next call.
pub async fn revoke_device(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    reason: Option<&str>,
) -> RegistryResult<DeviceView> {
    let device = get_device(&mut *conn, id).await?;
    let reason = reason
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| r.chars().take(500).collect::<String>());
    sqlx::query(
        "UPDATE agent_devices SET status = 'revoked', status_reason = $2, cert_serial = NULL, \
                pending_csr = NULL, poll_secret_hash = NULL WHERE id = $1",
    )
    .bind(id)
    .bind(&reason)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("agent.device_revoked")
            .org(device.org_id)
            .target("agent_device", id)
            .details(json!({ "hostname": device.hostname, "reason": reason })),
    )
    .await
    .map_err(db)?;
    get_device(conn, id).await
}

// ---------------------------------------------------------------------------
// The gateway side
// ---------------------------------------------------------------------------

/// Records something that happened to a device, for the engine to forward
/// to the audit log and events.
pub async fn event(
    conn: &mut PgConnection,
    org_id: Uuid,
    device_id: Option<Uuid>,
    kind: &str,
    detail: serde_json::Value,
    ip: Option<IpAddr>,
) -> RegistryResult<()> {
    sqlx::query(
        "INSERT INTO agent_device_events (id, org_id, device_id, kind, detail, ip) \
         VALUES ($1, $2, $3, $4, $5, $6::inet)",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(device_id)
    .bind(kind)
    .bind(detail)
    .bind(ip.map(|a| a.to_string()))
    .execute(conn)
    .await?;
    Ok(())
}

/// What an agent sends to enrol, checked here.
#[derive(Debug, Clone, Default)]
pub struct EnrollInput {
    pub token: String,
    pub csr_pem: String,
    pub kem_public: Vec<u8>,
    pub hostname: String,
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub serial: String,
    pub hardware: BTreeMap<String, String>,
    pub tpm_ek: Vec<u8>,
    pub agent_version: String,
    pub ceiling: String,
    pub suites: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Enrolled {
    pub device_id: Uuid,
    pub poll_secret: String,
    pub status: DeviceStatus,
}

fn short(field: &str, value: &str, max: usize) -> RegistryResult<Option<String>> {
    let v = value.trim();
    if v.chars().any(char::is_control) {
        return Err(RegistryError::Invalid(format!(
            "{field} has control characters"
        )));
    }
    if v.len() > max {
        return Err(RegistryError::Invalid(format!("{field} is too long")));
    }
    Ok((!v.is_empty()).then(|| v.to_owned()))
}

fn ceiling(value: &str) -> Option<&'static str> {
    match value {
        "inventory" => Some("inventory"),
        "scripts" => Some("scripts"),
        "scripts+adhoc" => Some("scripts+adhoc"),
        _ => None,
    }
}

fn suites(values: &[String]) -> Vec<String> {
    values
        .iter()
        .filter(|s| {
            s.len() <= 64
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-".contains(c))
        })
        .take(16)
        .cloned()
        .collect()
}

/// SHA-384 over the sorted hardware facts.
fn hardware_hash(facts: &BTreeMap<String, String>) -> RegistryResult<Option<Vec<u8>>> {
    if facts.is_empty() {
        return Ok(None);
    }
    if facts.len() > MAX_HARDWARE_FACTS
        || facts
            .iter()
            .any(|(k, v)| k.len() > MAX_FACT_LEN || v.len() > MAX_FACT_LEN)
    {
        return Err(RegistryError::Invalid(
            "too many or too long hardware facts".into(),
        ));
    }
    let mut text = String::new();
    for (k, v) in facts {
        text.push_str(k.trim());
        text.push('=');
        text.push_str(v.trim());
        text.push('\n');
    }
    Ok(Some(
        huxley_agent_crypto::sha384(&[b"huxley-agent\nhardware\n", text.as_bytes()]).to_vec(),
    ))
}

/// `*` matches any run of characters, `?` one; case-insensitive.
pub fn hostname_matches(pattern: &str, hostname: &str) -> bool {
    fn go(p: &[char], h: &[char]) -> bool {
        match p.split_first() {
            None => h.is_empty(),
            Some(('*', rest)) => (0..=h.len()).any(|i| go(rest, &h[i..])),
            Some(('?', rest)) => !h.is_empty() && go(rest, &h[1..]),
            Some((c, rest)) => h.first() == Some(c) && go(rest, &h[1..]),
        }
    }
    let p: Vec<char> = pattern.to_lowercase().chars().take(200).collect();
    let h: Vec<char> = hostname.to_lowercase().chars().take(255).collect();
    go(&p, &h)
}

#[derive(sqlx::FromRow)]
struct TokenRow {
    id: Uuid,
    org_id: Uuid,
    provider_org_id: Option<Uuid>,
    uses: i32,
    auto_approve_max: Option<i32>,
    hostname_pattern: Option<String>,
}

/// Enrols a device with a token. Run by the gateway in system scope; the
/// whole thing is one transaction, so a token's uses can't be overspent.
#[allow(clippy::too_many_lines)] // validation, token, clone check, insert, in order
pub async fn enroll(
    conn: &mut PgConnection,
    input: &EnrollInput,
    ip: Option<IpAddr>,
) -> RegistryResult<Enrolled> {
    // Check everything that doesn't need the database first.
    let csr = ca::parse_csr(&input.csr_pem)?;
    let kem = DeviceKemPublic::from_bytes(&input.kem_public)
        .map_err(|e| RegistryError::Invalid(format!("KEM public key: {e}")))?;
    let hostname = short("hostname", &input.hostname, 255)?
        .ok_or_else(|| RegistryError::Invalid("a hostname is required".into()))?;
    let os = match input.os.as_str() {
        "windows" | "macos" | "linux" => input.os.clone(),
        _ => {
            return Err(RegistryError::Invalid(
                "os must be windows, macos or linux".into(),
            ));
        }
    };
    let os_version = short("os_version", &input.os_version, 200)?;
    let arch = short("arch", &input.arch, 32)?;
    let serial = short("serial", &input.serial, 200)?;
    let agent_version = short("agent_version", &input.agent_version, 64)?;
    let hardware = hardware_hash(&input.hardware)?;
    if input.tpm_ek.len() > 4096 {
        return Err(RegistryError::Invalid(
            "TPM endorsement key too large".into(),
        ));
    }
    let tpm_ek_hash = (!input.tpm_ek.is_empty()).then(|| sha256(&input.tpm_ek));

    let token: Option<TokenRow> = sqlx::query_as(
        "SELECT id, org_id, provider_org_id, uses, auto_approve_max, hostname_pattern FROM agent_enrollment_tokens \
          WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now() AND uses < max_uses \
          FOR UPDATE",
    )
    .bind(sha256(input.token.trim().as_bytes()))
    .fetch_optional(&mut *conn)
    .await?;
    let Some(token) = token else {
        return Err(RegistryError::BadToken);
    };
    let uses = token.uses + 1;
    sqlx::query("UPDATE agent_enrollment_tokens SET uses = $2 WHERE id = $1")
        .bind(token.id)
        .bind(uses)
        .execute(&mut *conn)
        .await?;

    // The same hardware, TPM or identity key already enrolled in this org:
    // a clone or a re-image. Quarantine until an admin decides. A device
    // without a TPM endorsement key (none, or macOS) sends none: that's
    // "not known", never a match.
    let duplicate: Option<(Uuid, bool, bool)> = sqlx::query_as(
        "SELECT id, identity_key_hash = $2, \
                coalesce($4::bytea IS NOT NULL AND tpm_ek_hash = $4, false) \
           FROM agent_devices WHERE org_id = $1 AND status <> 'revoked' \
            AND (identity_key_hash = $2 OR ($3::bytea IS NOT NULL AND hardware_hash = $3) \
                 OR ($4::bytea IS NOT NULL AND tpm_ek_hash = $4)) LIMIT 1",
    )
    .bind(token.org_id)
    .bind(&csr.key_hash)
    .bind(&hardware)
    .bind(&tpm_ek_hash)
    .fetch_optional(&mut *conn)
    .await?;

    let auto = token.auto_approve_max.is_some_and(|max| uses <= max)
        && token
            .hostname_pattern
            .as_deref()
            .is_none_or(|p| hostname_matches(p, &hostname));
    let (status, reason) = match (duplicate, auto) {
        (Some((other, same_key, same_tpm)), _) => (
            DeviceStatus::Quarantined,
            Some(if same_key {
                format!("same identity key as device {other}")
            } else if same_tpm {
                format!("same TPM (endorsement key) as device {other}")
            } else {
                format!("same hardware as device {other}")
            }),
        ),
        (None, true) => (DeviceStatus::Active, None),
        (None, false) => (DeviceStatus::Pending, None),
    };

    let id = huxley_core::new_id();
    let poll_secret = random_secret("hxap_");
    sqlx::query(
        "INSERT INTO agent_devices (id, org_id, status, status_reason, hostname, os, os_version, arch, \
             serial, hardware_hash, tpm_ek_hash, kem_public, kem_fingerprint, identity_key_hash, \
             pending_csr, poll_secret_hash, agent_version, ceiling, suites, enrollment_token_id, \
             last_ip, approved_at, provider_org_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, \
                 $19, $20, $21::inet, CASE WHEN $3 = 'active'::agent_device_status THEN now() END, $22)",
    )
    .bind(id)
    .bind(token.org_id)
    .bind(status)
    .bind(&reason)
    .bind(&hostname)
    .bind(&os)
    .bind(&os_version)
    .bind(&arch)
    .bind(&serial)
    .bind(&hardware)
    .bind(&tpm_ek_hash)
    .bind(kem.to_bytes())
    .bind(kem.fingerprint().to_string())
    .bind(&csr.key_hash)
    .bind(&input.csr_pem)
    .bind(sha256(poll_secret.as_bytes()))
    .bind(&agent_version)
    .bind(ceiling(&input.ceiling))
    .bind(suites(&input.suites))
    .bind(token.id)
    .bind(ip.map(|a| a.to_string()))
    .bind(token.provider_org_id)
    .execute(&mut *conn)
    .await?;
    event(
        &mut *conn,
        token.org_id,
        Some(id),
        "agent.device_enrolled",
        json!({ "hostname": hostname, "os": os, "status": status.as_str(),
                "tokenId": token.id, "reason": reason }),
        ip,
    )
    .await?;
    announce(
        &mut *conn,
        token.org_id,
        "agent.device_enrolled",
        "agent_device",
        id,
        json!({ "deviceId": id, "hostname": hostname, "os": os, "status": status.as_str() }),
    )
    .await?;
    Ok(Enrolled {
        device_id: id,
        poll_secret,
        status,
    })
}

#[derive(Debug, Clone)]
pub struct EnrollmentStatus {
    pub status: DeviceStatus,
    pub org_id: Uuid,
    /// The first certificate, once, when the device is active.
    pub certificate: Option<ca::Issued>,
}

#[derive(sqlx::FromRow)]
struct PollRow {
    org_id: Uuid,
    status: DeviceStatus,
    pending_csr: Option<String>,
    poll_secret_hash: Option<Vec<u8>>,
}

/// A pending device asks whether it's been approved. When it has, its
/// first certificate is issued, and the poll secret stops working.
pub async fn enrollment_status(
    conn: &mut PgConnection,
    cas: &Cas,
    device_id: Uuid,
    poll_secret: &str,
) -> RegistryResult<EnrollmentStatus> {
    let row: Option<PollRow> = sqlx::query_as(
        "SELECT org_id, status, pending_csr, poll_secret_hash FROM agent_devices \
          WHERE id = $1 FOR UPDATE",
    )
    .bind(device_id)
    .fetch_optional(&mut *conn)
    .await?;
    let row = row.ok_or(RegistryError::BadPoll)?;
    let given = sha256(poll_secret.trim().as_bytes());
    let ok = row
        .poll_secret_hash
        .as_deref()
        .is_some_and(|h| aws_lc_rs::constant_time::verify_slices_are_equal(h, &given).is_ok());
    if !ok {
        return Err(RegistryError::BadPoll);
    }
    if row.status != DeviceStatus::Active {
        return Ok(EnrollmentStatus {
            status: row.status,
            org_id: row.org_id,
            certificate: None,
        });
    }
    let csr_pem = row.pending_csr.ok_or(RegistryError::BadPoll)?;
    let issued = cas
        .issuer
        .issue_device(ca::parse_csr(&csr_pem)?, row.org_id, device_id)?;
    sqlx::query(
        "UPDATE agent_devices SET cert_serial = $2, cert_expires_at = $3, pending_csr = NULL, \
                poll_secret_hash = NULL, last_seen_at = now() WHERE id = $1",
    )
    .bind(device_id)
    .bind(&issued.serial)
    .bind(issued.expires_at)
    .execute(&mut *conn)
    .await?;
    event(
        &mut *conn,
        row.org_id,
        Some(device_id),
        "agent.certificate_issued",
        json!({ "expiresAt": issued.expires_at.unix_timestamp() }),
        None,
    )
    .await?;
    Ok(EnrollmentStatus {
        status: row.status,
        org_id: row.org_id,
        certificate: Some(issued),
    })
}

/// Who a caller is, from its certificate.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DeviceIdentity {
    pub id: Uuid,
    pub org_id: Uuid,
    /// Whose root and policy the device follows.
    pub provider_org_id: Option<Uuid>,
    pub identity_key_hash: Vec<u8>,
    pub cert_expires_at: Option<OffsetDateTime>,
}

/// The active device a certificate belongs to: it must carry the device's
/// current serial and the URI binding its device and organization. `None`
/// for anything else, including revoked, pending and quarantined devices.
pub async fn identify(
    conn: &mut PgConnection,
    cert_der: &[u8],
) -> RegistryResult<Option<DeviceIdentity>> {
    let Ok((_, cert)) = X509Certificate::from_der(cert_der) else {
        return Ok(None);
    };
    let Some(id) = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|c| c.as_str().ok())
        .and_then(|c| c.parse::<Uuid>().ok())
    else {
        return Ok(None);
    };
    let uris: Vec<&str> = match cert.subject_alternative_name() {
        Ok(Some(san)) => san
            .value
            .general_names
            .iter()
            .filter_map(|n| match n {
                x509_parser::extensions::GeneralName::URI(u) => Some(*u),
                _ => None,
            })
            .collect(),
        _ => return Ok(None),
    };
    let found: Option<DeviceIdentity> = sqlx::query_as(
        "SELECT id, org_id, provider_org_id, identity_key_hash, cert_expires_at FROM agent_devices \
          WHERE id = $1 AND cert_serial = $2 AND status = 'active'",
    )
    .bind(id)
    .bind(cert.raw_serial_as_string())
    .fetch_optional(&mut *conn)
    .await?;
    Ok(found.filter(|d| uris == [ca::device_uri(d.org_id, d.id).as_str()]))
}

/// A new certificate for the device's same identity key. Older
/// certificates stop working.
pub async fn renew(
    conn: &mut PgConnection,
    cas: &Cas,
    device: &DeviceIdentity,
    csr_pem: &str,
) -> RegistryResult<ca::Issued> {
    let csr = ca::parse_csr(csr_pem)?;
    if aws_lc_rs::constant_time::verify_slices_are_equal(&csr.key_hash, &device.identity_key_hash)
        .is_err()
    {
        return Err(RegistryError::Invalid(
            "renewal must use the device's enrolled identity key".into(),
        ));
    }
    let issued = cas.issuer.issue_device(csr, device.org_id, device.id)?;
    sqlx::query(
        "UPDATE agent_devices SET cert_serial = $2, cert_expires_at = $3, last_seen_at = now() \
          WHERE id = $1 AND status = 'active'",
    )
    .bind(device.id)
    .bind(&issued.serial)
    .bind(issued.expires_at)
    .execute(&mut *conn)
    .await?;
    Ok(issued)
}

#[derive(Debug, Clone, Default)]
pub struct Heartbeat {
    pub agent_version: String,
    pub ceiling: String,
    pub suites: Vec<String>,
    pub hostname: String,
    pub os_version: String,
    /// Set when the device is a relay (ADR-138).
    pub relay: Option<RelayReport>,
    /// The relay the device says it connected through (its device ID, as
    /// the relay named itself). Unparseable: treated as none.
    pub via_relay: String,
    /// Set when the device's local config has `[tunnels]` (ADR-151).
    pub tunnels: Option<TunnelReport>,
    /// Set when the device's local config has `[discovery]` (ADR-158).
    pub discovery: Option<crate::scans::DiscoveryReport>,
}

/// What a device with `[tunnels]` reports in its heartbeat (ADR-151):
/// counters and list sizes, never the allowlist itself.
#[derive(Debug, Clone, Default)]
pub struct TunnelReport {
    pub allows_any: bool,
    pub local_entries: u32,
    pub pushed_entries: u32,
    pub pushed_version: u64,
    pub max_tunnels: u32,
    pub open: u32,
    pub opened: u64,
    pub refused: u64,
    /// Open with one side closed, waiting for the other (sc-430).
    pub half_closed: u32,
}

/// What a relay reports about itself in its heartbeat.
#[derive(Debug, Clone, Default)]
pub struct RelayReport {
    pub listen: String,
    pub max_connections: u32,
    pub max_per_source: u32,
    pub idle_timeout_secs: u32,
    pub active_connections: u32,
    pub accepted_connections: u64,
    pub refused_connections: u64,
    /// Whether its relay process is running and listening.
    pub listening: bool,
}

#[cfg(test)]
mod relay_list_tests {
    #[test]
    fn relay_lists_are_checked_and_tidied() {
        let list = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            super::check_relay_list(&list(&[
                " 10.0.0.5:8445 ",
                "",
                "relay.lan:8445",
                "RELAY.lan:8445"
            ]))
            .unwrap(),
            ["10.0.0.5:8445", "relay.lan:8445"]
        );
        for bad in [
            &["10.0.0.5"][..],
            &["a b:1"],
            &[":1"],
            &["a:0"],
            &["a:99999"],
            &[],
        ] {
            assert!(super::check_relay_list(&list(bad)).is_err(), "{bad:?}");
        }
        let many: Vec<String> = (1..=17).map(|i| format!("10.0.0.{i}:8445")).collect();
        assert!(super::check_relay_list(&many).is_err());
    }
}

fn int(v: u32) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

fn bigint(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Records a relay's report, adding it the first time (enabled, and
/// announced as `agent.relay_added`). Returns whether it may relay.
async fn record_relay(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    hostname: Option<&str>,
    r: &RelayReport,
) -> RegistryResult<bool> {
    let listen = short("relay listen", &r.listen, 255)?
        .ok_or_else(|| RegistryError::Invalid("relay listen is empty".into()))?;
    let existing: Option<bool> =
        sqlx::query_scalar("SELECT enabled FROM agent_relays WHERE device_id = $1")
            .bind(device.id)
            .fetch_optional(&mut *conn)
            .await?;
    let numbers = (
        int(r.max_connections),
        int(r.max_per_source),
        int(r.idle_timeout_secs),
        int(r.active_connections),
        bigint(r.accepted_connections),
        bigint(r.refused_connections),
    );
    if let Some(enabled) = existing {
        sqlx::query(
            "UPDATE agent_relays SET listen = $2, max_connections = $3, max_per_source = $4, \
                    idle_timeout_secs = $5, active_connections = $6, accepted_connections = $7, \
                    refused_connections = $8, listening = $9, last_seen_at = now() \
              WHERE device_id = $1",
        )
        .bind(device.id)
        .bind(&listen)
        .bind(numbers.0)
        .bind(numbers.1)
        .bind(numbers.2)
        .bind(numbers.3)
        .bind(numbers.4)
        .bind(numbers.5)
        .bind(r.listening)
        .execute(&mut *conn)
        .await?;
        return Ok(enabled);
    }
    sqlx::query(
        "INSERT INTO agent_relays (device_id, org_id, listen, max_connections, max_per_source, \
                idle_timeout_secs, active_connections, accepted_connections, refused_connections, \
                listening) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) ON CONFLICT (device_id) DO NOTHING",
    )
    .bind(device.id)
    .bind(device.org_id)
    .bind(&listen)
    .bind(numbers.0)
    .bind(numbers.1)
    .bind(numbers.2)
    .bind(numbers.3)
    .bind(numbers.4)
    .bind(numbers.5)
    .bind(r.listening)
    .execute(&mut *conn)
    .await?;
    announce(
        &mut *conn,
        device.org_id,
        "agent.relay_added",
        "agent_device",
        device.id,
        json!({ "deviceId": device.id, "hostname": hostname, "listen": listen }),
    )
    .await?;
    Ok(true)
}

/// Records a tunnel report (ADR-151), adding the device the first time
/// (enabled, announced as `agent.tunnels_added`). Returns whether Huxley
/// lets it open tunnels.
async fn record_tunnels(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    hostname: Option<&str>,
    t: &TunnelReport,
) -> RegistryResult<bool> {
    let enabled: Option<bool> = sqlx::query_scalar(
        "INSERT INTO agent_tunnels (device_id, org_id, allows_any, local_entries, pushed_entries, \
                pushed_version, max_tunnels, open_tunnels, opened, refused, half_closed_tunnels) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
         ON CONFLICT (device_id) DO UPDATE SET allows_any = EXCLUDED.allows_any, \
                local_entries = EXCLUDED.local_entries, pushed_entries = EXCLUDED.pushed_entries, \
                pushed_version = EXCLUDED.pushed_version, max_tunnels = EXCLUDED.max_tunnels, \
                open_tunnels = EXCLUDED.open_tunnels, opened = EXCLUDED.opened, \
                refused = EXCLUDED.refused, half_closed_tunnels = EXCLUDED.half_closed_tunnels, \
                last_seen_at = now() \
         RETURNING (CASE WHEN xmax = 0 THEN NULL ELSE enabled END)",
    )
    .bind(device.id)
    .bind(device.org_id)
    .bind(t.allows_any)
    .bind(int(t.local_entries))
    .bind(int(t.pushed_entries))
    .bind(bigint(t.pushed_version))
    .bind(int(t.max_tunnels))
    .bind(int(t.open))
    .bind(bigint(t.opened))
    .bind(bigint(t.refused))
    .bind(int(t.half_closed))
    .fetch_one(&mut *conn)
    .await?;
    if let Some(enabled) = enabled {
        return Ok(enabled);
    }
    announce(
        &mut *conn,
        device.org_id,
        "agent.tunnels_added",
        "agent_device",
        device.id,
        json!({ "deviceId": device.id, "hostname": hostname }),
    )
    .await?;
    Ok(true)
}

/// What a heartbeat answer tells the device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeartbeatOutcome {
    /// Whether it may relay (false unless it reported a relay).
    pub relay_enabled: bool,
    /// Its client's relay list (sc-249); none for a relay itself, which
    /// reaches the gateway on its own.
    pub relays: Vec<String>,
    /// Whether it may open tunnels (false unless it reported `[tunnels]`).
    pub tunnels_enabled: bool,
    /// The newest signed tunnel allowlist for its organization (0: none).
    pub tunnel_allowlist_version: u64,
    /// Whether it may take discovery jobs (false unless it reported
    /// `[discovery]`).
    pub discovery_enabled: bool,
}

/// Records that the device checked in, and what it reports about itself.
pub async fn heartbeat(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    beat: &Heartbeat,
    ip: Option<IpAddr>,
) -> RegistryResult<HeartbeatOutcome> {
    let hostname = short("hostname", &beat.hostname, 255)?;
    let via_relay = Uuid::parse_str(beat.via_relay.trim()).ok();
    let was_offline: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT offline_since FROM agent_devices WHERE id = $1")
            .bind(device.id)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    sqlx::query(
        "UPDATE agent_devices SET last_seen_at = now(), last_ip = $2::inet, \
                agent_version = COALESCE($3, agent_version), ceiling = COALESCE($4, ceiling), \
                suites = CASE WHEN cardinality($5::text[]) > 0 THEN $5 ELSE suites END, \
                hostname = COALESCE($6, hostname), os_version = COALESCE($7, os_version), \
                offline_since = NULL, via_relay_id = $8, \
                via_relay_at = CASE WHEN $8::uuid IS NULL THEN NULL ELSE now() END \
          WHERE id = $1",
    )
    .bind(device.id)
    .bind(ip.map(|a| a.to_string()))
    .bind(short("agent_version", &beat.agent_version, 64)?)
    .bind(ceiling(&beat.ceiling))
    .bind(suites(&beat.suites))
    .bind(&hostname)
    .bind(short("os_version", &beat.os_version, 200)?)
    .bind(via_relay)
    .execute(&mut *conn)
    .await?;
    let (relay_enabled, relays) = match &beat.relay {
        Some(r) => (
            record_relay(&mut *conn, device, hostname.as_deref(), r).await?,
            Vec::new(),
        ),
        None => (
            false,
            device_relay_list(&mut *conn, device.id, device.org_id)
                .await?
                .unwrap_or_default(),
        ),
    };
    let (tunnels_enabled, tunnel_allowlist_version) = match &beat.tunnels {
        Some(t) => (
            record_tunnels(&mut *conn, device, hostname.as_deref(), t).await?,
            crate::tunnels::allowlist_version(&mut *conn, device.org_id).await?,
        ),
        None => (false, 0),
    };
    let discovery_enabled = match &beat.discovery {
        Some(d) => crate::scans::record_discovery(&mut *conn, device, d).await?,
        None => false,
    };
    if let Some(since) = was_offline {
        announce(
            &mut *conn,
            device.org_id,
            "agent.device_online",
            "agent_device",
            device.id,
            json!({ "deviceId": device.id, "offlineSince": since.unix_timestamp() }),
        )
        .await?;
    }
    Ok(HeartbeatOutcome {
        relay_enabled,
        relays,
        tunnels_enabled,
        tunnel_allowlist_version,
        discovery_enabled,
    })
}

/// How long an active device may go without checking in before it counts
/// as offline (it checks in every minute).
pub const OFFLINE_AFTER: Duration = Duration::minutes(10);

/// Marks active devices that stopped checking in as offline, announcing
/// `agent.device_offline` once for each. Run in system scope.
pub async fn mark_offline(conn: &mut PgConnection) -> RegistryResult<usize> {
    let rows: Vec<(Uuid, Uuid, String, Option<OffsetDateTime>)> = sqlx::query_as(
        "UPDATE agent_devices SET offline_since = now() \
          WHERE id IN (SELECT id FROM agent_devices \
                        WHERE status = 'active' AND offline_since IS NULL AND last_seen_at < $1 \
                        LIMIT 200 FOR UPDATE SKIP LOCKED) \
          RETURNING id, org_id, hostname, last_seen_at",
    )
    .bind(OffsetDateTime::now_utc() - OFFLINE_AFTER)
    .fetch_all(&mut *conn)
    .await?;
    for (id, org_id, hostname, last_seen) in &rows {
        announce(
            &mut *conn,
            *org_id,
            "agent.device_offline",
            "agent_device",
            *id,
            json!({
                "deviceId": id,
                "hostname": hostname,
                "lastSeenAt": last_seen.map(OffsetDateTime::unix_timestamp),
            }),
        )
        .await?;
    }
    Ok(rows.len())
}

/// Announces an `agent.*` event for workflow triggers (design §6.10.5.5),
/// in the same transaction as the change.
pub async fn announce(
    conn: &mut PgConnection,
    org_id: Uuid,
    event_type: &str,
    subject_type: &str,
    subject_id: Uuid,
    payload: serde_json::Value,
) -> RegistryResult<()> {
    huxley_db::outbox::emit(
        conn,
        huxley_db::outbox::DomainEvent {
            event_type,
            org_id: Some(org_id),
            subject_type,
            subject_id,
            payload,
        },
    )
    .await
    .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    Ok(())
}

/// Stores a device's inventory after checking it (hostile input,
/// §6.10.5.3). Returns whether it changed since the last one.
pub async fn store_inventory(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    json_bytes: &[u8],
    collected_at: i64,
) -> RegistryResult<bool> {
    let inventory = huxley_agent_proto::inventory::Inventory::parse(json_bytes)
        .map_err(|e| RegistryError::Invalid(e.to_string()))?;
    let now = OffsetDateTime::now_utc();
    // A device's clock may be off; never in the future, never years old.
    let collected = OffsetDateTime::from_unix_timestamp(collected_at)
        .ok()
        .filter(|t| *t <= now + Duration::minutes(10) && *t > now - Duration::days(30))
        .unwrap_or(now);
    let hash = huxley_agent_crypto::sha384(&[json_bytes]).to_vec();
    let changed: Option<bool> = sqlx::query_scalar(
        "INSERT INTO agent_inventory (device_id, org_id, data, hash, collected_at) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (device_id) DO UPDATE SET \
             data = EXCLUDED.data, hash = EXCLUDED.hash, collected_at = EXCLUDED.collected_at, \
             received_at = now() \
         WHERE agent_inventory.hash <> EXCLUDED.hash \
         RETURNING true",
    )
    .bind(device.id)
    .bind(device.org_id)
    .bind(sqlx::types::Json(&inventory))
    .bind(&hash)
    .bind(collected)
    .fetch_optional(&mut *conn)
    .await?;
    let changed = changed.unwrap_or(false);
    if changed {
        announce(
            &mut *conn,
            device.org_id,
            "agent.inventory_changed",
            "agent_device",
            device.id,
            json!({ "deviceId": device.id }),
        )
        .await?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostname_globs() {
        assert!(hostname_matches("ACME-*", "acme-ws01"));
        assert!(hostname_matches("acme-??", "ACME-01"));
        assert!(!hostname_matches("acme-??", "acme-001"));
        assert!(!hostname_matches("ACME-*", "evil-acme-1"));
        assert!(hostname_matches("*", "anything"));
        assert!(hostname_matches("*-srv-*", "acme-srv-db1"));
    }

    #[test]
    fn hardware_hash_is_order_independent_and_bounded() {
        let mut a = BTreeMap::new();
        a.insert("board".to_owned(), "123".to_owned());
        a.insert("mac".to_owned(), "aa:bb".to_owned());
        let b: BTreeMap<_, _> = a.clone().into_iter().rev().collect();
        assert_eq!(hardware_hash(&a).unwrap(), hardware_hash(&b).unwrap());
        assert_eq!(hardware_hash(&BTreeMap::new()).unwrap(), None);
        let big: BTreeMap<_, _> = (0..40).map(|i| (i.to_string(), "x".to_owned())).collect();
        assert!(hardware_hash(&big).is_err());
    }
}
