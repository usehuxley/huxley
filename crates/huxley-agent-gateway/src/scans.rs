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

use huxley_agent_proto::discovery::{MAX_CHUNK_BYTES, MAX_HOSTS, ScanResults};
use huxley_agent_proto::scan::{self, DiscoveryJob, MAX_CHUNK_SEQ, Method};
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
}

/// A scan, as the API shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryScan)]
pub struct ScanView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub site_id: Option<Uuid>,
    pub profile_id: Option<Uuid>,
    pub device_id: Option<Uuid>,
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
}

const VIEW: &str = "id, org_id, site_id, profile_id, device_id, source, status, reason, ranges, methods, \
    refused_ranges, stats, result, chunks, hosts, created_at, expires_at, picked_up_at, finished_at, \
    reconciled_at";

pub async fn get(conn: &mut PgConnection, id: Uuid) -> RegistryResult<ScanView> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {VIEW} FROM discovery_scans WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(RegistryError::NotFound)
}

/// The methods a job runs when it names none (SNMP and the rest come with
/// their slices).
pub const DEFAULT_METHODS: [Method; 4] =
    [Method::Neighbours, Method::Nudge, Method::Icmp, Method::Tcp];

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
#[allow(clippy::too_many_lines)] // the gates, in the order a person reads them
pub async fn create(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    new: &NewScan,
) -> RegistryResult<ScanView> {
    #[derive(sqlx::FromRow)]
    struct Device {
        org_id: Uuid,
        status: String,
        site_id: Option<Uuid>,
        enabled: Option<bool>,
    }
    let device: Device = sqlx::query_as(
        "SELECT d.org_id, d.status::text AS status, a.site_id, x.enabled FROM agent_devices d \
           LEFT JOIN assets a ON a.id = d.asset_id \
           LEFT JOIN agent_discovery x ON x.device_id = d.id \
          WHERE d.id = $1",
    )
    .bind(new.device_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(RegistryError::NotFound)?;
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
        snmp: Vec::new(),
        secrets_sha384: None,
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
    sqlx::query(
        "INSERT INTO discovery_scans (id, org_id, site_id, profile_id, device_id, source, status, \
                job, ranges, methods, expires_at, max_duration_secs, created_by) \
         VALUES ($1, $2, $3, $4, $5, 'agent', 'queued', $6, $7, $8, $9, $10, $11)",
    )
    .bind(scan_id)
    .bind(device.org_id)
    .bind(device.site_id)
    .bind(new.profile_id)
    .bind(new.device_id)
    .bind(sqlx::types::Json(&signed))
    .bind(&job.ranges)
    .bind(&methods)
    .bind(OffsetDateTime::from_unix_timestamp(job.expires_at).ok())
    .bind(int(job.max_duration_secs))
    .bind(ctx.actor.id())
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
                "ranges": job.ranges,
                "exclude": job.exclude,
                "methods": methods,
                "ratePps": job.rate_pps,
                "maxDurationSecs": job.max_duration_secs,
            })),
    )
    .await
    .map_err(db)?;
    get(conn, scan_id).await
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

/// The device's oldest queued job, marked delivered. A job the client has
/// switched off since it was queued is rejected instead of sent.
pub async fn next_scan(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
) -> RegistryResult<Option<String>> {
    let row: Option<(Uuid, sqlx::types::Json<serde_json::Value>)> = sqlx::query_as(
        "SELECT id, job FROM discovery_scans \
          WHERE device_id = $1 AND status = 'queued' AND job IS NOT NULL AND expires_at > now() \
          ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED",
    )
    .bind(device.id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((id, job)) = row else {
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
        "UPDATE discovery_scans SET status = 'delivered', delivered_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    Ok(Some(job.0.to_string()))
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
