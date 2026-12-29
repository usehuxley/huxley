//! Network discovery scans through agents (ADR-158 §3–§4).
//!
//! On the Huxley server, [`create`] signs a `discovery v1` job for one
//! collector, after every server-side gate: the device reports
//! `[discovery]` in its local config, the MSP has opted the client in, the
//! client hasn't switched discovery off, and the signed policy allows it.
//!
//! In the gateway, the device takes its job ([`next_scan`]), says what
//! happened to it ([`report`]) and sends its results in pieces
//! ([`push_chunk`]). The gateway can't make or change a job, and it can
//! only add results: everything a device sends is hostile input, checked
//! against the strict results schema. Once the scan has ended and every
//! piece is in, `discovery.scan_finished` is raised (once), and the
//! `huxley/network-discovery` pack reconciles it.
//!
//! A scan's SNMP credentials (slice D5: its profile's, or a direct
//! scan's own `snmpItems`) are revealed for each scan
//! (each reveal logged and audited by the vault, never the value), sealed
//! to the collector's own key and bound to the scan, and kept sealed until
//! the device takes the job ([`snmp_secrets`]). The job names their slots
//! and signs their digest.

use huxley_agent_proto::discovery::{MAX_CHUNK_BYTES, MAX_HOSTS, ScanResults};
use std::collections::BTreeMap;

use huxley_agent_crypto::{DeviceKemPublic, Sealed};
use huxley_agent_proto::scan::{
    self, DiscoveryJob, MAX_CHUNK_SEQ, Method, ScanSecrets, SnmpCredential, SnmpSlot,
};
use huxley_core::RequestContext;
use huxley_crypto::Crypto;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::registry::{DeviceIdentity, RegistryError, RegistryResult, announce};

/// How long a device has to take a job.
pub const JOB_VALIDITY_SECS: i64 = 600;

fn invalid(message: impl Into<String>) -> RegistryError {
    RegistryError::Invalid(message.into())
}

#[allow(clippy::needless_pass_by_value)] // used as map_err(db)
fn db(e: huxley_db::DbError) -> RegistryError {
    RegistryError::Invalid(e.to_string())
}

fn int(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

// ---------------------------------------------------------------------------
// The device's discovery status, from its heartbeat

/// What a device with `[discovery]` reports in its heartbeat: sizes of its
/// local lists, never the networks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryReport {
    pub enabled: bool,
    pub allow_count: u32,
    pub exclude_count: u32,
    pub max_hosts: u32,
    pub max_rate_pps: u32,
    pub icmp: bool,
    pub methods: Vec<String>,
    pub running_scan_id: Option<Uuid>,
    pub scanner: bool,
}

/// Records what the device reports. Returns whether Huxley may send it
/// jobs: it reported discovery on, the client is opted in, and hasn't
/// switched discovery off.
pub async fn record_discovery(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    r: &DiscoveryReport,
) -> RegistryResult<bool> {
    let methods: Vec<String> = r
        .methods
        .iter()
        .filter_map(|m| Method::parse(m))
        .map(|m| m.as_str().to_owned())
        .take(16)
        .collect();
    sqlx::query(
        "INSERT INTO agent_discovery (device_id, org_id, enabled, allow_count, exclude_count, \
                max_hosts, max_rate_pps, icmp, methods, running_scan_id, scanner) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
         ON CONFLICT (device_id) DO UPDATE SET enabled = EXCLUDED.enabled, \
                allow_count = EXCLUDED.allow_count, exclude_count = EXCLUDED.exclude_count, \
                max_hosts = EXCLUDED.max_hosts, max_rate_pps = EXCLUDED.max_rate_pps, \
                icmp = EXCLUDED.icmp, methods = EXCLUDED.methods, \
                running_scan_id = EXCLUDED.running_scan_id, scanner = EXCLUDED.scanner, \
                last_seen_at = now()",
    )
    .bind(device.id)
    .bind(device.org_id)
    .bind(r.enabled)
    .bind(int(r.allow_count))
    .bind(int(r.exclude_count))
    .bind(int(r.max_hosts))
    .bind(int(r.max_rate_pps))
    .bind(r.icmp)
    .bind(&methods)
    .bind(r.running_scan_id)
    .bind(r.scanner)
    .execute(&mut *conn)
    .await?;
    Ok(r.enabled && client_allows(&mut *conn, device.org_id).await?)
}

/// The MSP has opted the client in, and the client hasn't switched
/// discovery off.
async fn client_allows(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce((SELECT enabled FROM discovery_settings WHERE org_id = $1), false) \
            AND coalesce((SELECT discovery_allowed FROM agent_client_controls WHERE org_id = $1), true)",
    )
    .bind(org_id)
    .fetch_one(conn)
    .await?)
}

// ---------------------------------------------------------------------------
// Making a job (the Huxley server)

/// A scan for one collector, from the API (and, from D4, a profile).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = NewDiscoveryScan)]
pub struct NewScan {
    /// The collector: an agent device with `[discovery]` in its config.
    pub device_id: Uuid,
    /// Networks to scan (CIDR). The device scans only the parts its own
    /// config allows, and reports the rest as refused.
    pub ranges: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Default: neighbours, nudge, icmp and tcp.
    #[serde(default)]
    pub methods: Vec<String>,
    /// Default: the usual 14 (remote access, web, file sharing, printing).
    #[serde(default)]
    pub tcp_ports: Vec<u16>,
    /// Read the `Server` header and page title of open web ports.
    #[serde(default)]
    pub http_head: bool,
    /// Default 25.
    #[serde(default)]
    pub rate_pps: Option<u32>,
    /// Default 900.
    #[serde(default)]
    pub max_duration_secs: Option<u32>,
    #[serde(default)]
    pub profile_id: Option<Uuid>,
    /// For the `snmp` method without a profile: up to 4 SNMP vault items
    /// (kind `snmp`) of the device's organization or its provider, tried
    /// in order. A profile's scan uses the profile's instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snmp_items: Vec<Uuid>,
}

/// A scan, as the API shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryScan)]
pub struct ScanView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub site_id: Option<Uuid>,
    pub site_name: Option<String>,
    pub profile_id: Option<Uuid>,
    pub profile_name: Option<String>,
    pub device_id: Option<Uuid>,
    /// The collector's hostname.
    pub device_hostname: Option<String>,
    pub source: String,
    /// queued, delivered, accepted, running, succeeded, failed,
    /// `timed_out`, rejected or expired.
    pub status: String,
    pub reason: Option<String>,
    pub ranges: Vec<String>,
    pub methods: Vec<String>,
    pub refused_ranges: Vec<String>,
    #[schema(value_type = Object)]
    pub stats: serde_json::Value,
    #[schema(value_type = Option<Object>)]
    pub result: Option<serde_json::Value>,
    pub chunks: i32,
    pub hosts: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub picked_up_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub reconciled_at: Option<OffsetDateTime>,
    /// When it ended with every results piece in (`discovery.scan_finished`).
    #[serde(with = "time::serde::rfc3339::option")]
    pub announced_at: Option<OffsetDateTime>,
    pub max_duration_secs: Option<i32>,
    /// The collector didn't take it in time, so this scan was handed to the
    /// next one.
    pub reissued_as: Option<Uuid>,
    /// The workflow run that asked for it, if any.
    pub run_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
}

const VIEW: &str = "SELECT s.id, s.org_id, o.name AS org_name, s.site_id, c.name AS site_name, s.profile_id, \
    p.name AS profile_name, s.device_id, d.hostname AS device_hostname, s.source, s.status, s.reason, s.ranges, \
    s.methods, s.refused_ranges, s.stats, s.result, s.chunks, s.hosts, s.created_at, s.expires_at, s.picked_up_at, \
    s.finished_at, s.reconciled_at, s.announced_at, s.max_duration_secs, s.reissued_as, s.run_id, s.created_by \
    FROM discovery_scans s JOIN organizations o ON o.id = s.org_id \
    LEFT JOIN crm_sites c ON c.id = s.site_id \
    LEFT JOIN discovery_profiles p ON p.id = s.profile_id \
    LEFT JOIN agent_devices d ON d.id = s.device_id";

/// One scan (in the caller's scope).
pub async fn get(conn: &mut PgConnection, id: Uuid) -> RegistryResult<ScanView> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{VIEW} WHERE s.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(RegistryError::NotFound)
}

/// Which scans to list.
#[derive(Debug, Clone, Default)]
pub struct ScanQuery {
    pub org_id: Option<Uuid>,
    pub profile_id: Option<Uuid>,
    pub device_id: Option<Uuid>,
    pub status: Option<String>,
    /// Default 100, at most 500.
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Scans in the caller's scope, newest first.
pub async fn list(conn: &mut PgConnection, q: &ScanQuery) -> RegistryResult<Vec<ScanView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VIEW} WHERE ($1::uuid IS NULL OR s.org_id = $1) AND ($2::uuid IS NULL OR s.profile_id = $2) \
           AND ($3::uuid IS NULL OR s.device_id = $3) AND ($4::text IS NULL OR s.status = $4) \
         ORDER BY s.created_at DESC, s.id DESC LIMIT $5 OFFSET $6"
    )))
    .bind(q.org_id)
    .bind(q.profile_id)
    .bind(q.device_id)
    .bind(&q.status)
    .bind(q.limit.unwrap_or(100).clamp(1, 500))
    .bind(q.offset.unwrap_or(0).max(0))
    .fetch_all(conn)
    .await?)
}

/// The latest scan a workflow step attempt asked for (the last of its
/// chain, when collectors handed it on).
pub async fn for_step(
    conn: &mut PgConnection,
    link: &crate::dispatch::StepLink,
) -> RegistryResult<Option<ScanView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{VIEW} WHERE s.run_id = $1 AND s.step_key = $2 AND s.attempt = $3 \
         ORDER BY s.created_at DESC, s.id DESC LIMIT 1"
    )))
    .bind(link.run_id)
    .bind(&link.step_key)
    .bind(link.attempt)
    .fetch_optional(conn)
    .await?)
}

/// The methods a job runs when it names none (SNMP comes with its slice).
pub const DEFAULT_METHODS: [Method; 7] = [
    Method::Neighbours,
    Method::Nudge,
    Method::Icmp,
    Method::Tcp,
    Method::Mdns,
    Method::Ssdp,
    Method::Netbios,
];

/// The organization a device belongs to (none: not found).
pub async fn device_org(conn: &mut PgConnection, device_id: Uuid) -> RegistryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM agent_devices WHERE id = $1")
            .bind(device_id)
            .fetch_optional(conn)
            .await?,
    )
}

/// Signs and queues a job for one collector, after the server-side gates.
/// Run in system scope after the caller's permissions are checked.
///
/// # Errors
/// `NotFound` for an unknown device; `Invalid` with the reason for each
/// gate that's closed, a scan already open on the device, or a bad range.
pub async fn create(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    new: &NewScan,
) -> RegistryResult<ScanView> {
    create_with(conn, crypto, ctx, new, &Extra::default()).await
}

/// What a profile's scan adds to a scan.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    /// The profile's site (default: the collector's asset's).
    pub site_id: Option<Uuid>,
    /// Hand the scan to the next collector if it isn't taken by then.
    pub pickup_by: Option<OffsetDateTime>,
    /// The first scan of the chain this one continues.
    pub chain_id: Option<Uuid>,
    /// The workflow step attempt that asked for it.
    pub link: Option<crate::dispatch::StepLink>,
    /// Who asked (default: the context's actor).
    pub created_by: Option<Uuid>,
}

#[allow(clippy::too_many_lines)] // the gates, in the order a person reads them
async fn create_with(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    new: &NewScan,
    extra: &Extra,
) -> RegistryResult<ScanView> {
    #[derive(sqlx::FromRow)]
    struct Device {
        org_id: Uuid,
        status: String,
        site_id: Option<Uuid>,
        enabled: Option<bool>,
        hostname: String,
        kem_public: Vec<u8>,
    }
    let device: Device = sqlx::query_as(
        "SELECT d.org_id, d.status::text AS status, a.site_id, x.enabled, d.hostname, d.kem_public \
           FROM agent_devices d \
           LEFT JOIN assets a ON a.id = d.asset_id \
           LEFT JOIN agent_discovery x ON x.device_id = d.id \
          WHERE d.id = $1",
    )
    .bind(new.device_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
    let device_org = device.org_id;
    if device.status != "active" {
        return Err(invalid("the device isn't active"));
    }
    if device.enabled != Some(true) {
        return Err(invalid(
            "the device's config doesn't turn discovery on: add a [discovery] section with an allow list to its agent.toml",
        ));
    }
    let opted_in: bool = sqlx::query_scalar(
        "SELECT coalesce((SELECT enabled FROM discovery_settings WHERE org_id = $1), false)",
    )
    .bind(device.org_id)
    .fetch_one(&mut *conn)
    .await?;
    if !opted_in {
        return Err(invalid("network discovery isn't turned on for this client"));
    }
    if !client_allows(&mut *conn, device.org_id).await? {
        return Err(invalid("the client has switched network discovery off"));
    }
    let provider = crate::policy::provider_of(&mut *conn, device.org_id).await?;
    let policy = crate::approvals::current_policy(&mut *conn, provider)
        .await?
        .ok_or_else(|| invalid("the provider has no signed agent policy yet"))?;
    if !policy.discovery.allows(device.org_id) {
        return Err(invalid(
            "the signed agent policy doesn't allow network discovery for this client: turn it on in the policy rules and sign a new policy",
        ));
    }
    let open: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM discovery_scans WHERE device_id = $1 \
            AND (status IN ('accepted', 'running') \
                 OR (status IN ('queued', 'delivered') AND expires_at > now())))",
    )
    .bind(new.device_id)
    .fetch_one(&mut *conn)
    .await?;
    if open {
        return Err(invalid("the device already has a scan queued or running"));
    }
    if let Some(profile) = new.profile_id
        && profile_org(&mut *conn, profile).await? != Some(device.org_id)
    {
        return Err(invalid("the profile isn't the device's organization's"));
    }
    let methods = if new.methods.is_empty() {
        DEFAULT_METHODS.to_vec()
    } else {
        new.methods
            .iter()
            .map(|m| Method::parse(m).ok_or_else(|| invalid(format!("unknown method {m:?}"))))
            .collect::<RegistryResult<Vec<_>>>()?
    };
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let scan_id = huxley_core::new_id();
    let snmp_on = methods.contains(&Method::Snmp);
    if !new.snmp_items.is_empty() {
        if new.profile_id.is_some() {
            return Err(invalid(
                "a profile's scan uses the profile's SNMP credentials: leave snmpItems out",
            ));
        }
        if !snmp_on {
            return Err(invalid("SNMP credentials need the snmp method"));
        }
        if new.snmp_items.len() > scan::MAX_SNMP {
            return Err(invalid(format!(
                "a scan has at most {} SNMP credentials",
                scan::MAX_SNMP
            )));
        }
        if new
            .snmp_items
            .iter()
            .enumerate()
            .any(|(i, a)| new.snmp_items[..i].contains(a))
        {
            return Err(invalid("an SNMP credential is listed twice"));
        }
    }
    let snmp = if snmp_on {
        let items: Vec<Uuid> = match new.profile_id {
            Some(profile) => {
                sqlx::query_scalar(
                    "SELECT unnest(snmp_items) FROM discovery_profiles WHERE id = $1",
                )
                .bind(profile)
                .fetch_all(&mut *conn)
                .await?
            }
            None if new.snmp_items.is_empty() => {
                return Err(invalid(
                    "SNMP needs at least one SNMP credential from the vault: add one to snmpItems, or leave SNMP out",
                ));
            }
            None => new.snmp_items.clone(),
        };
        let reason = format!(
            "Network discovery scan {scan_id} by {}{}",
            device.hostname,
            extra
                .link
                .as_ref()
                .map_or_else(String::new, |l| format!(", workflow run {}", l.run_id))
        );
        let kem = DeviceKemPublic::from_bytes(&device.kem_public)
            .map_err(|e| invalid(format!("the device's key can't take secrets: {e}")))?;
        Some(
            snmp_secrets(
                &mut *conn,
                crypto,
                ctx,
                &SnmpTarget {
                    scan_id,
                    org_id: device_org,
                    kem: &kem,
                    reason: &reason,
                },
                &items,
            )
            .await?,
        )
    } else {
        None
    };
    let job = DiscoveryJob {
        v: 1,
        kind: scan::KIND.into(),
        scan_id,
        nonce: crate::dispatch::random_nonce()?,
        org_id: device.org_id,
        device_id: new.device_id,
        profile_id: new.profile_id,
        ranges: new.ranges.iter().map(|r| r.trim().to_owned()).collect(),
        exclude: new.exclude.iter().map(|r| r.trim().to_owned()).collect(),
        methods,
        tcp_ports: new.tcp_ports.clone(),
        http_head: new.http_head,
        rate_pps: new.rate_pps.unwrap_or(25),
        max_duration_secs: new.max_duration_secs.unwrap_or(900),
        snmp: snmp.as_ref().map_or_default(|s| s.slots.clone()),
        snmp_known: snmp.as_ref().map_or_default(|s| s.known.clone()),
        secrets_sha384: snmp
            .as_ref()
            .map(|s| huxley_agent_proto::task::secrets_digest(&s.sealed)),
        not_before: now,
        expires_at: now + JOB_VALIDITY_SECS,
    };
    job.check().map_err(invalid)?;
    let key =
        crate::dispatch::signing_key(&mut *conn, crypto, provider, &policy.dispatch_keys).await?;
    let signed = job.sign(&key).map_err(|e| invalid(e.to_string()))?;
    // Checked as the device will, so a job that can't verify isn't sent.
    scan::check_signed(&signed, &policy.dispatch_keys_at(now), now)
        .map_err(|e| invalid(e.to_string()))?;
    let methods: Vec<&str> = job.methods.iter().map(|m| m.as_str()).collect();
    let link = extra.link.as_ref();
    sqlx::query(
        "INSERT INTO discovery_scans (id, org_id, site_id, profile_id, device_id, source, status, \
                job, ranges, methods, expires_at, max_duration_secs, created_by, request, pickup_by, \
                chain_id, run_id, step_key, attempt, snmp_slots, secrets) \
         VALUES ($1, $2, $3, $4, $5, 'agent', 'queued', $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19)",
    )
    .bind(scan_id)
    .bind(device.org_id)
    .bind(extra.site_id.or(device.site_id))
    .bind(new.profile_id)
    .bind(new.device_id)
    .bind(sqlx::types::Json(&signed))
    .bind(&job.ranges)
    .bind(&methods)
    .bind(OffsetDateTime::from_unix_timestamp(job.expires_at).ok())
    .bind(int(job.max_duration_secs))
    .bind(extra.created_by.or_else(|| ctx.actor.id()))
    .bind(sqlx::types::Json(new))
    .bind(extra.pickup_by)
    .bind(extra.chain_id.unwrap_or(scan_id))
    .bind(link.map(|l| l.run_id))
    .bind(link.map(|l| l.step_key.clone()))
    .bind(link.map(|l| l.attempt))
    .bind(snmp.as_ref().map(|s| sqlx::types::Json(&s.items)))
    .bind(snmp.as_ref().map(|s| sqlx::types::Json(&s.sealed)))
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("discovery.scan_requested")
            .org(device.org_id)
            .details(json!({
                "scanId": scan_id,
                "deviceId": new.device_id,
                "profileId": new.profile_id,
                "handedOnFrom": extra.chain_id,
                "ranges": job.ranges,
                "exclude": job.exclude,
                "methods": methods,
                "ratePps": job.rate_pps,
                "maxDurationSecs": job.max_duration_secs,
                "snmpItems": snmp.as_ref().map(|s| &s.items),
            })),
    )
    .await
    .map_err(db)?;
    get(conn, scan_id).await
}

// ---------------------------------------------------------------------------
// SNMP credentials (slice D5)

/// Where a scan's SNMP credentials go.
struct SnmpTarget<'a> {
    scan_id: Uuid,
    org_id: Uuid,
    kem: &'a DeviceKemPublic,
    reason: &'a str,
}

/// A scan's SNMP credentials, sealed.
struct SnmpSealed {
    slots: Vec<SnmpSlot>,
    /// Slot → vault item.
    items: BTreeMap<String, Uuid>,
    /// Address → slot that answered there last time.
    known: BTreeMap<String, String>,
    sealed: Sealed,
}

/// Reveals a scan's SNMP credentials, its profile's or a direct scan's own
/// (each reveal logged and audited with `reason`), checks each is an SNMP
/// item of the scan's organization or its provider, and seals them to the
/// collector's key, bound to the scan. Slots are `snmp-1` to `snmp-4`, in
/// the order given. Also says
/// which slot to try first where one answered before.
async fn snmp_secrets(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    to: &SnmpTarget<'_>,
    items: &[Uuid],
) -> RegistryResult<SnmpSealed> {
    if items.is_empty() {
        return Err(invalid(
            "the scan uses SNMP but has no SNMP credentials: add one from the vault",
        ));
    }
    let provider = crate::policy::provider_of(&mut *conn, to.org_id).await.ok();
    let mut secrets = ScanSecrets::default();
    let mut slots = Vec::new();
    let mut by_slot = BTreeMap::new();
    for (i, id) in items.iter().take(scan::MAX_SNMP).enumerate() {
        let slot = format!("snmp-{}", i + 1);
        let item = huxley_vault::get(&mut *conn, *id).await.map_err(|_| {
            invalid(format!(
                "the SNMP credential {slot} isn't in the vault any more"
            ))
        })?;
        if item.org_id != to.org_id && Some(item.org_id) != provider {
            return Err(invalid(format!(
                "the SNMP credential {slot} belongs to another client"
            )));
        }
        let Some(settings) = item.snmp.clone().filter(|_| item.kind == "snmp") else {
            return Err(invalid(format!(
                "the vault item for {slot} isn't an SNMP credential"
            )));
        };
        let revealed = huxley_vault::reveal(&mut *conn, ctx, crypto, *id, Some(to.reason))
            .await
            .map_err(|e| match e {
                huxley_vault::VaultError::NoSecret => invalid(format!(
                    "the SNMP credential {:?} has no community or keys",
                    item.name
                )),
                other => invalid(other.to_string()),
            })?;
        let secret = huxley_vault::snmp::Secret::parse(&revealed)
            .map_err(|_| invalid(format!("the SNMP credential {:?} is damaged", item.name)))?;
        let mut credential = SnmpCredential::default();
        credential.version.clone_from(&settings.version);
        if settings.is_v3() {
            credential.user = Some(item.username.clone());
            credential.level = Some(settings.level().to_owned());
            credential.auth_protocol.clone_from(&settings.auth_protocol);
            credential.auth_key.clone_from(&secret.auth_key);
            credential.priv_protocol.clone_from(&settings.priv_protocol);
            credential.priv_key.clone_from(&secret.priv_key);
            credential.context.clone_from(&settings.context);
        } else {
            credential.community.clone_from(&secret.community);
        }
        credential
            .check()
            .map_err(|why| invalid(format!("the SNMP credential {:?}: {why}", item.name)))?;
        slots.push(SnmpSlot {
            slot: slot.clone(),
            version: settings.version,
        });
        by_slot.insert(slot.clone(), *id);
        secrets.snmp.insert(slot, credential);
    }
    let sealed = to
        .kem
        .seal(&secrets.to_json(), to.scan_id.as_bytes())
        .map_err(|e| invalid(format!("couldn't seal the SNMP credentials: {e}")))?;
    let answered: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT host(ip), snmp_item_id FROM discovered_devices, unnest(ips) AS ip \
          WHERE org_id = $1 AND snmp_item_id = ANY($2) AND status <> 'ignored' \
          ORDER BY last_seen DESC LIMIT $3",
    )
    .bind(to.org_id)
    .bind(items)
    .bind(i64::try_from(scan::MAX_SNMP_KNOWN).unwrap_or(1024))
    .fetch_all(&mut *conn)
    .await?;
    let known = answered
        .into_iter()
        .filter_map(|(ip, item)| {
            by_slot
                .iter()
                .find(|(_, i)| **i == item)
                .map(|(slot, _)| (ip, slot.clone()))
        })
        .collect();
    Ok(SnmpSealed {
        slots,
        items: by_slot,
        known,
        sealed,
    })
}

// ---------------------------------------------------------------------------
// A profile's scans: collectors in order, and handing on (ADR-158 §2)

/// A scan of a profile, from the API or `core.discovery.scan`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DiscoveryProfileScan)]
pub struct ProfileScan {
    /// One of the profile's collectors to use first (default: its first
    /// one that's ready).
    #[serde(default)]
    pub collector: Option<Uuid>,
    /// Only these networks, each inside one of the profile's.
    #[serde(default)]
    pub ranges: Vec<String>,
    /// Only these of the profile's methods.
    #[serde(default)]
    pub methods: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct ProfileRow {
    org_id: Uuid,
    site_id: Option<Uuid>,
    ranges: Vec<String>,
    exclude: Vec<String>,
    methods: Vec<String>,
    tcp_ports: Vec<i32>,
    http_head: bool,
    rate_pps: i32,
    max_duration_secs: i32,
    pickup_secs: i32,
    collectors: Vec<Uuid>,
    enabled: bool,
}

async fn profile_row(conn: &mut PgConnection, id: Uuid) -> RegistryResult<ProfileRow> {
    sqlx::query_as(
        "SELECT org_id, site_id, ranges::text[] AS ranges, exclude::text[] AS exclude, methods, tcp_ports, \
                http_head, rate_pps, max_duration_secs, pickup_secs, collectors, enabled \
           FROM discovery_profiles WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(RegistryError::NotFound)
}

/// The organization a profile belongs to (none: not found).
pub async fn profile_org(conn: &mut PgConnection, id: Uuid) -> RegistryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM discovery_profiles WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

/// Of `candidates` (in order), the first that can take a scan now: one of
/// the organization's own active devices, checked in within 3 minutes,
/// with `[discovery]` on, and no scan open.
async fn ready_collector(
    conn: &mut PgConnection,
    org_id: Uuid,
    candidates: &[Uuid],
) -> RegistryResult<Option<Uuid>> {
    if candidates.is_empty() {
        return Ok(None);
    }
    let ready: Vec<Uuid> = sqlx::query_scalar(
        "SELECT d.id FROM agent_devices d JOIN agent_discovery x ON x.device_id = d.id \
          WHERE d.id = ANY($1) AND d.org_id = $2 AND d.status::text = 'active' AND x.enabled \
            AND d.last_seen_at > now() - interval '3 minutes' \
            AND NOT EXISTS (SELECT 1 FROM discovery_scans s WHERE s.device_id = d.id \
                AND (s.status IN ('accepted', 'running') \
                     OR (s.status IN ('queued', 'delivered') AND s.expires_at > now())))",
    )
    .bind(candidates)
    .bind(org_id)
    .fetch_all(conn)
    .await?;
    Ok(candidates.iter().find(|c| ready.contains(c)).copied())
}

fn new_scan(
    p: &ProfileRow,
    profile_id: Uuid,
    device_id: Uuid,
    ranges: Vec<String>,
    methods: Vec<String>,
) -> NewScan {
    NewScan {
        device_id,
        ranges,
        exclude: p.exclude.clone(),
        methods,
        tcp_ports: p
            .tcp_ports
            .iter()
            .filter_map(|n| u16::try_from(*n).ok())
            .collect(),
        http_head: p.http_head,
        rate_pps: u32::try_from(p.rate_pps).ok(),
        max_duration_secs: u32::try_from(p.max_duration_secs).ok(),
        profile_id: Some(profile_id),
        snmp_items: Vec::new(),
    }
}

fn pickup_by(p: &ProfileRow) -> OffsetDateTime {
    OffsetDateTime::now_utc() + time::Duration::seconds(i64::from(p.pickup_secs))
}

/// Starts a scan of a profile with its first collector that's ready, after
/// the same gates as any scan. If that collector doesn't take it within
/// the profile's `pickupSecs`, [`hand_on`] gives it to the next. Run in
/// system scope after the caller's permissions are checked.
///
/// # Errors
/// `NotFound` for an unknown profile; `Invalid` when it's off, the asked-
/// for ranges or methods aren't the profile's, or no collector is ready.
pub async fn start_profile(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    profile_id: Uuid,
    ask: &ProfileScan,
    link: Option<crate::dispatch::StepLink>,
) -> RegistryResult<ScanView> {
    let p = profile_row(&mut *conn, profile_id).await?;
    if !p.enabled {
        return Err(invalid("the profile is turned off"));
    }
    let ranges = if ask.ranges.is_empty() {
        p.ranges.clone()
    } else {
        let profile: Vec<_> = p
            .ranges
            .iter()
            .filter_map(|r| scan::parse_net(r).ok())
            .collect();
        let mut out = Vec::new();
        for r in &ask.ranges {
            let net = scan::parse_net(r).map_err(invalid)?;
            if !profile.iter().any(|outer| outer.contains(&net)) {
                return Err(invalid(format!("{net} isn't inside the profile's ranges")));
            }
            out.push(net.to_string());
        }
        out
    };
    let methods = if ask.methods.is_empty() {
        p.methods.clone()
    } else {
        for m in &ask.methods {
            if !p.methods.contains(m) {
                return Err(invalid(format!("the profile doesn't use {m:?}")));
            }
        }
        ask.methods.clone()
    };
    if p.collectors.is_empty() {
        return Err(invalid(
            "the profile has no collectors: pick one of the organization's agent devices with [discovery] in its config",
        ));
    }
    let mut order = Vec::with_capacity(p.collectors.len());
    if let Some(first) = ask.collector {
        if !p.collectors.contains(&first) {
            return Err(invalid("that device isn't one of the profile's collectors"));
        }
        order.push(first);
    }
    order.extend(p.collectors.iter().filter(|c| Some(**c) != ask.collector));
    let device = ready_collector(&mut *conn, p.org_id, &order)
        .await?
        .ok_or_else(|| {
            invalid(
                "no collector is ready: each one is offline, has no [discovery] section in its config, or is busy with another scan",
            )
        })?;
    let new = new_scan(&p, profile_id, device, ranges, methods);
    create_with(
        conn,
        crypto,
        ctx,
        &new,
        &Extra {
            site_id: p.site_id,
            pickup_by: Some(pickup_by(&p)),
            chain_id: None,
            link,
            created_by: None,
        },
    )
    .await
}

/// Profile scans their collector didn't take in time go to the profile's
/// next collector that's ready and hasn't had this scan yet. The old one
/// ends `expired` (without being announced: the chain goes on). A scan
/// with no collector left is left alone, to be taken or to expire. Run in
/// system scope by the server's upkeep, which can sign jobs.
pub async fn hand_on(conn: &mut PgConnection, crypto: &Crypto) -> RegistryResult<usize> {
    #[derive(sqlx::FromRow)]
    struct Due {
        id: Uuid,
        profile_id: Uuid,
        chain_id: Option<Uuid>,
        request: Option<sqlx::types::Json<NewScan>>,
        run_id: Option<Uuid>,
        step_key: Option<String>,
        attempt: Option<i32>,
        created_by: Option<Uuid>,
    }
    let due: Vec<Due> = sqlx::query_as(
        "SELECT id, profile_id, chain_id, request, run_id, step_key, attempt, created_by \
           FROM discovery_scans \
          WHERE pickup_by < now() AND status IN ('queued', 'delivered') AND profile_id IS NOT NULL \
          ORDER BY pickup_by LIMIT 20 FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut handed = 0;
    for d in due {
        sqlx::query("UPDATE discovery_scans SET pickup_by = NULL WHERE id = $1")
            .bind(d.id)
            .execute(&mut *conn)
            .await?;
        let (Some(request), Ok(p)) = (d.request, profile_row(&mut *conn, d.profile_id).await)
        else {
            continue;
        };
        if !p.enabled {
            continue;
        }
        let chain = d.chain_id.unwrap_or(d.id);
        let tried: Vec<Uuid> = sqlx::query_scalar(
            "SELECT device_id FROM discovery_scans WHERE (chain_id = $1 OR id = $1) AND device_id IS NOT NULL",
        )
        .bind(chain)
        .fetch_all(&mut *conn)
        .await?;
        let rest: Vec<Uuid> = p
            .collectors
            .iter()
            .filter(|c| !tried.contains(c))
            .copied()
            .collect();
        let Some(device) = ready_collector(&mut *conn, p.org_id, &rest).await? else {
            continue;
        };
        let mut new = request.0;
        new.device_id = device;
        let link = match (d.run_id, d.step_key, d.attempt) {
            (Some(run_id), Some(step_key), Some(attempt)) => Some(crate::dispatch::StepLink {
                run_id,
                step_key,
                attempt,
            }),
            _ => None,
        };
        let ctx = RequestContext::system(huxley_core::Via::System);
        let next = match create_with(
            &mut *conn,
            crypto,
            &ctx,
            &new,
            &Extra {
                site_id: p.site_id,
                pickup_by: Some(pickup_by(&p)),
                chain_id: Some(chain),
                link,
                created_by: d.created_by,
            },
        )
        .await
        {
            Ok(next) => next,
            // A gate closed since (the client switched discovery off, the
            // policy changed): the scan stays as it is, and expires.
            Err(RegistryError::Invalid(why)) => {
                tracing::info!(scan = %d.id, %why, "couldn't hand a discovery scan on");
                continue;
            }
            Err(e) => return Err(e),
        };
        sqlx::query(
            "UPDATE discovery_scans SET status = 'expired', finished_at = now(), announced_at = now(), \
                    reissued_as = $2, reason = $3 WHERE id = $1",
        )
        .bind(d.id)
        .bind(next.id)
        .bind(format!(
            "the collector didn't take it within {} seconds, so it went to the next one",
            p.pickup_secs
        ))
        .execute(&mut *conn)
        .await?;
        handed += 1;
    }
    Ok(handed)
}

/// Scans whose device never took them, or never finished, end as
/// `expired` or `timed_out`, and are announced like any other. Run in
/// system scope by the server's upkeep.
pub async fn expire(conn: &mut PgConnection) -> RegistryResult<usize> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE discovery_scans SET \
                status = CASE WHEN status IN ('queued', 'delivered') THEN 'expired' ELSE 'timed_out' END, \
                reason = CASE WHEN status IN ('queued', 'delivered') THEN $1 ELSE $2 END, \
                finished_at = now() \
          WHERE id IN (SELECT id FROM discovery_scans \
                        WHERE source = 'agent' AND expires_at IS NOT NULL AND ( \
                              (status IN ('queued', 'delivered') AND expires_at < now()) \
                           OR (status IN ('accepted', 'running') \
                               AND expires_at + make_interval(secs => coalesce(max_duration_secs, 86400) + 600) < now())) \
                        LIMIT 200 FOR UPDATE SKIP LOCKED) \
          RETURNING id",
    )
    .bind("the device didn't take the job in time")
    .bind("the device stopped reporting on the scan")
    .fetch_all(&mut *conn)
    .await?;
    for (id,) in &rows {
        finish_if_done(&mut *conn, *id, true).await?;
    }
    Ok(rows.len())
}

// ---------------------------------------------------------------------------
// The gateway

/// A job for a device, and its sealed secrets (if it names SNMP
/// credentials), both as JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextScan {
    pub job_json: String,
    pub secrets_json: Option<String>,
}

/// The device's oldest queued job, marked delivered, with its sealed
/// secrets (which the server then forgets). A job the client has switched
/// off since it was queued is rejected instead of sent.
pub async fn next_scan(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
) -> RegistryResult<Option<NextScan>> {
    #[allow(clippy::type_complexity)]
    let row: Option<(
        Uuid,
        sqlx::types::Json<serde_json::Value>,
        Option<sqlx::types::Json<serde_json::Value>>,
    )> = sqlx::query_as(
        "SELECT id, job, secrets FROM discovery_scans \
          WHERE device_id = $1 AND status = 'queued' AND job IS NOT NULL AND expires_at > now() \
          ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .bind(device.id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((id, job, secrets)) = row else {
        return Ok(None);
    };
    if !client_allows(&mut *conn, device.org_id).await? {
        sqlx::query(
            "UPDATE discovery_scans SET status = 'rejected', finished_at = now(), \
                    reason = 'network discovery was switched off for this client' WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *conn)
        .await?;
        finish_if_done(&mut *conn, id, false).await?;
        return Ok(None);
    }
    sqlx::query(
        "UPDATE discovery_scans SET status = 'delivered', delivered_at = now(), secrets = NULL WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    Ok(Some(NextScan {
        job_json: job.0.to_string(),
        secrets_json: secrets.map(|s| s.0.to_string()),
    }))
}

/// What a device says about one of its scans.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub scan_id: Uuid,
    /// accepted, rejected, running, succeeded, failed or `timed_out`.
    pub status: String,
    pub reason: String,
    pub stats: Option<ScanStats>,
    pub refused_ranges: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStats {
    pub addresses: u32,
    pub probes: u64,
    pub hosts: u32,
    pub millis: u64,
    pub methods: Vec<String>,
    pub skipped: Vec<String>,
}

/// The statuses a scan may move to: a device can't rewrite a finished
/// scan, or skip being checked.
fn allowed(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        // The scan process may say it's running before the network
        // process has passed on the core's acceptance.
        ("delivered", "accepted" | "rejected" | "running")
            | (
                "accepted",
                "running" | "succeeded" | "failed" | "timed_out" | "rejected"
            )
            | ("running", "succeeded" | "failed" | "timed_out")
    )
}

fn terminal(status: &str) -> bool {
    matches!(
        status,
        "succeeded" | "failed" | "timed_out" | "rejected" | "expired"
    )
}

/// Text that's safe to store: no control characters, at most `max` chars.
fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// Records a report about one of this device's scans.
pub async fn report(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    r: &ScanReport,
) -> RegistryResult<()> {
    let current: Option<String> = sqlx::query_scalar(
        "SELECT status FROM discovery_scans WHERE id = $1 AND device_id = $2 FOR UPDATE",
    )
    .bind(r.scan_id)
    .bind(device.id)
    .fetch_optional(&mut *conn)
    .await?;
    let current = current.ok_or(RegistryError::NotFound)?;
    if current == r.status && !terminal(&current) {
        return Ok(());
    }
    if !allowed(&current, &r.status) {
        return Err(invalid(format!(
            "a {current} scan can't become {}",
            r.status
        )));
    }
    // Only networks: these come from the device and are shown to people.
    let refused: Vec<String> = r
        .refused_ranges
        .iter()
        .filter_map(|n| scan::parse_net(n).ok())
        .take(256)
        .map(|n| n.to_string())
        .collect();
    let stats = r.stats.as_ref().map(|s| {
        let names = |list: &[String]| -> Vec<String> {
            list.iter()
                .filter_map(|m| Method::parse(m))
                .map(|m| m.as_str().to_owned())
                .take(16)
                .collect()
        };
        json!({
            "addresses": s.addresses, "probes": s.probes, "hosts": s.hosts, "millis": s.millis,
            "methods": names(&s.methods), "skipped": names(&s.skipped),
        })
    });
    sqlx::query(
        "UPDATE discovery_scans SET status = $2, \
                reason = CASE WHEN $3 = '' THEN reason ELSE $3 END, \
                stats = coalesce($4, stats), \
                refused_ranges = CASE WHEN cardinality($5::text[]) > 0 THEN $5 ELSE refused_ranges END, \
                picked_up_at = CASE WHEN $2 IN ('accepted', 'running') THEN coalesce(picked_up_at, now()) \
                                    ELSE picked_up_at END, \
                finished_at = CASE WHEN $6 THEN now() ELSE finished_at END \
          WHERE id = $1",
    )
    .bind(r.scan_id)
    .bind(&r.status)
    .bind(clean(&r.reason, 2000))
    .bind(stats)
    .bind(&refused)
    .bind(terminal(&r.status))
    .execute(&mut *conn)
    .await?;
    if r.status == "running" {
        announce(
            &mut *conn,
            device.org_id,
            "discovery.scan_started",
            "discovery_scan",
            r.scan_id,
            json!({ "scanId": r.scan_id, "deviceId": device.id }),
        )
        .await?;
    }
    finish_if_done(&mut *conn, r.scan_id, false).await
}

/// One piece of a scan's results.
#[derive(Debug, Clone, Default)]
pub struct Chunk {
    pub scan_id: Uuid,
    pub seq: u32,
    pub last: bool,
    pub json: Vec<u8>,
}

/// Stores one piece of this device's scan's results: checked against the
/// results schema, kept as first received (a repeat is acknowledged and
/// ignored). Returns whether it was a repeat.
///
/// # Errors
/// `NotFound` for another device's scan; `Invalid` for a piece too large
/// or not in the schema, past the last one, too many hosts in all, or one
/// for a scan that's no longer taking results.
pub async fn push_chunk(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    c: &Chunk,
) -> RegistryResult<bool> {
    #[derive(sqlx::FromRow)]
    struct Current {
        org_id: Uuid,
        status: String,
        last_seq: Option<i32>,
        hosts: i32,
        announced_at: Option<OffsetDateTime>,
    }
    if c.json.len() > MAX_CHUNK_BYTES {
        return Err(invalid(format!(
            "a results piece is at most {MAX_CHUNK_BYTES} bytes"
        )));
    }
    if c.seq > MAX_CHUNK_SEQ {
        return Err(invalid(format!(
            "a scan has at most {} results pieces",
            MAX_CHUNK_SEQ + 1
        )));
    }
    let results = ScanResults::parse(&c.json).map_err(|e| invalid(e.to_string()))?;
    let current: Current = sqlx::query_as(
        "SELECT org_id, status, last_seq, hosts, announced_at FROM discovery_scans \
          WHERE id = $1 AND device_id = $2 FOR UPDATE",
    )
    .bind(c.scan_id)
    .bind(device.id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
    if current.announced_at.is_some()
        || matches!(
            current.status.as_str(),
            "queued" | "delivered" | "rejected" | "expired"
        )
    {
        return Err(invalid(format!(
            "the scan is {} and takes no results",
            if current.announced_at.is_some() {
                "finished"
            } else {
                current.status.as_str()
            }
        )));
    }
    let seq = i32::try_from(c.seq).unwrap_or(i32::MAX);
    if let Some(last) = current.last_seq {
        if seq > last {
            return Err(invalid(format!(
                "piece {seq} comes after the last one ({last})"
            )));
        }
        if c.last && seq != last {
            return Err(invalid(format!("the last piece was {last}, not {seq}")));
        }
    }
    let hosts = i32::try_from(results.hosts.len()).unwrap_or(i32::MAX);
    if usize::try_from(current.hosts.saturating_add(hosts)).unwrap_or(usize::MAX) > MAX_HOSTS {
        return Err(invalid(format!("a scan finds at most {MAX_HOSTS} hosts")));
    }
    let data = serde_json::to_value(&results).map_err(|e| invalid(e.to_string()))?;
    let inserted = sqlx::query(
        "INSERT INTO discovery_scan_chunks (scan_id, org_id, seq, data) VALUES ($1, $2, $3, $4) \
         ON CONFLICT DO NOTHING",
    )
    .bind(c.scan_id)
    .bind(current.org_id)
    .bind(seq)
    .bind(&data)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Ok(true);
    }
    // Any refused ranges the device puts in its results are kept too.
    let refused: Vec<String> = results
        .refused_ranges
        .iter()
        .filter_map(|n| scan::parse_net(n).ok())
        .map(|n| n.to_string())
        .collect();
    sqlx::query(
        "UPDATE discovery_scans SET chunks = chunks + 1, hosts = hosts + $2, \
                last_seq = CASE WHEN $3 THEN $4 ELSE last_seq END, \
                refused_ranges = CASE WHEN cardinality($5::text[]) > 0 \
                    THEN (SELECT array_agg(DISTINCT r) FROM unnest(refused_ranges || $5) r) \
                    ELSE refused_ranges END \
          WHERE id = $1",
    )
    .bind(c.scan_id)
    .bind(hosts)
    .bind(c.last)
    .bind(seq)
    .bind(&refused)
    .execute(&mut *conn)
    .await?;
    finish_if_done(&mut *conn, c.scan_id, false).await?;
    Ok(false)
}

/// Raises `discovery.scan_finished` once the scan has ended and every
/// results piece it said it sent is in (a scan that failed before saying
/// how many is announced as it is). `force`: announce whatever arrived (the
/// upkeep, for a scan the device stopped reporting on).
async fn finish_if_done(conn: &mut PgConnection, scan_id: Uuid, force: bool) -> RegistryResult<()> {
    #[derive(sqlx::FromRow)]
    struct Row {
        org_id: Uuid,
        profile_id: Option<Uuid>,
        site_id: Option<Uuid>,
        device_id: Option<Uuid>,
        status: String,
        hosts: i32,
        refused_ranges: Vec<String>,
        stats: serde_json::Value,
    }
    let row: Option<Row> = sqlx::query_as(
        "UPDATE discovery_scans SET announced_at = now() \
          WHERE id = $1 AND announced_at IS NULL \
            AND status IN ('succeeded', 'failed', 'timed_out', 'rejected', 'expired') \
            AND ($2 OR (last_seq IS NOT NULL AND chunks = last_seq + 1) \
                    OR (last_seq IS NULL AND status <> 'succeeded')) \
          RETURNING org_id, profile_id, site_id, device_id, status, hosts, refused_ranges, stats",
    )
    .bind(scan_id)
    .bind(force)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(());
    };
    announce(
        &mut *conn,
        row.org_id,
        "discovery.scan_finished",
        "discovery_scan",
        scan_id,
        json!({
            "scanId": scan_id,
            "profileId": row.profile_id,
            "siteId": row.site_id,
            "deviceId": row.device_id,
            "status": row.status,
            "found": row.hosts,
            "refusedRanges": row.refused_ranges,
            "stats": row.stats,
        }),
    )
    .await
}

// ---------------------------------------------------------------------------
// The MSP's opt-in for a client (ADR-158 §8)

/// Whether the MSP has opted a client in to network discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoverySettings)]
pub struct Settings {
    pub org_id: Uuid,
    /// Off by default.
    pub enabled: bool,
    /// Whether the client allows it (its portal admins can switch it off).
    pub client_allowed: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub changed_at: Option<OffsetDateTime>,
}

pub async fn settings(conn: &mut PgConnection, org_id: Uuid) -> RegistryResult<Settings> {
    Ok(sqlx::query_as(
        "SELECT $1::uuid AS org_id, \
                coalesce(s.enabled, false) AS enabled, \
                coalesce((SELECT discovery_allowed FROM agent_client_controls WHERE org_id = $1), true) AS client_allowed, \
                s.changed_at \
           FROM (SELECT 1) one LEFT JOIN discovery_settings s ON s.org_id = $1",
    )
    .bind(org_id)
    .fetch_one(conn)
    .await?)
}

/// Opts a client in or out (audited).
pub async fn set_settings(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    enabled: bool,
) -> RegistryResult<Settings> {
    let before = settings(&mut *conn, org_id).await?;
    sqlx::query(
        "INSERT INTO discovery_settings (org_id, enabled, changed_by, changed_at) \
         VALUES ($1, $2, $3, now()) \
         ON CONFLICT (org_id) DO UPDATE SET enabled = EXCLUDED.enabled, \
             changed_by = EXCLUDED.changed_by, changed_at = now()",
    )
    .bind(org_id)
    .bind(enabled)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("discovery.settings_changed")
            .org(org_id)
            .details(json!({ "enabled": { "from": before.enabled, "to": enabled } })),
    )
    .await
    .map_err(db)?;
    settings(conn, org_id).await
}

// ---------------------------------------------------------------------------
// The client's own off switch (ADR-158 §8, the portal)

/// Switches network discovery off for the client's organization, or back
/// on (its portal admin, `by`; audited). Off wins over everything the MSP
/// sets up: no new scans are made, scans not yet started are rejected at
/// once, devices stop asking for jobs, and the next signed policy refuses
/// them on the devices too. A scan already running finishes.
///
/// Switching it back on only lifts the client's own veto: the MSP's
/// opt-in still decides.
pub async fn set_client_allowed(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    allowed: bool,
    by: Option<Uuid>,
) -> RegistryResult<Settings> {
    let before = settings(&mut *conn, org_id).await?;
    sqlx::query(
        "INSERT INTO agent_client_controls (org_id, discovery_allowed, updated_by, updated_at) \
         VALUES ($1, $2, $3, now()) \
         ON CONFLICT (org_id) DO UPDATE SET discovery_allowed = EXCLUDED.discovery_allowed, \
             updated_by = EXCLUDED.updated_by, updated_at = now()",
    )
    .bind(org_id)
    .bind(allowed)
    .bind(by)
    .execute(&mut *conn)
    .await?;
    let mut rejected = 0;
    if !allowed {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "UPDATE discovery_scans SET status = 'rejected', finished_at = now(), pickup_by = NULL, \
                    reason = 'the client switched network discovery off' \
              WHERE org_id = $1 AND status IN ('queued', 'delivered') RETURNING id",
        )
        .bind(org_id)
        .fetch_all(&mut *conn)
        .await?;
        for id in &ids {
            finish_if_done(&mut *conn, *id, false).await?;
        }
        rejected = ids.len();
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("discovery.client_allowed_changed")
            .org(org_id)
            .details(json!({
                "allowed": { "from": before.client_allowed, "to": allowed },
                "scansRejected": rejected,
            })),
    )
    .await
    .map_err(db)?;
    settings(conn, org_id).await
}

/// Organizations of `orgs` where scans may run now: opted in by the MSP
/// and not switched off by the client.
pub async fn allowed_orgs(conn: &mut PgConnection, orgs: &[Uuid]) -> RegistryResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT s.org_id FROM discovery_settings s \
          WHERE s.org_id = ANY($1) AND s.enabled \
            AND coalesce((SELECT discovery_allowed FROM agent_client_controls c WHERE c.org_id = s.org_id), true)",
    )
    .bind(orgs)
    .fetch_all(conn)
    .await?)
}
