//! Discovery profiles (ADR-158 §2, slice D4): what to scan at a client's
//! site, and with which of its agent devices (collectors, in order).
//!
//! In the caller's transaction and scope: RLS keeps profiles, sites and
//! devices to organizations the caller may touch, and the caller checks
//! `discovery:manage` (or `discovery:read` to look). Every change is
//! audited.
//!
//! A collector is always one of the profile's own organization's agent
//! devices: a provider's device is never a client's collector, so a
//! client's people can never point a scan at the provider's network.

use huxley_agent_proto::scan::{self, Method};
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::reconcile::CreateMissing;
use crate::{DiscoveryError, DiscoveryResult};

/// The methods a profile may use.
pub const METHODS: [Method; 8] = [
    Method::Neighbours,
    Method::Nudge,
    Method::Icmp,
    Method::Tcp,
    Method::Mdns,
    Method::Ssdp,
    Method::Netbios,
    Method::Snmp,
];
/// The methods a new profile uses when it names none (SNMP needs
/// credentials, so it's added by choice).
pub const DEFAULT_METHODS: [Method; 7] = [
    Method::Neighbours,
    Method::Nudge,
    Method::Icmp,
    Method::Tcp,
    Method::Mdns,
    Method::Ssdp,
    Method::Netbios,
];
/// Collectors one profile may list.
pub const MAX_COLLECTORS: usize = 8;
/// A collector is online when it checked in this recently.
pub const ONLINE_SECS: i64 = 180;

fn invalid(message: impl Into<String>) -> DiscoveryError {
    DiscoveryError::Invalid(message.into())
}

/// The last scan of a profile.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryProfileLastScan)]
pub struct LastScan {
    pub id: Uuid,
    pub status: String,
    pub device_id: Option<Uuid>,
    pub hosts: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

/// A discovery profile.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryProfile)]
pub struct Profile {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub site_id: Option<Uuid>,
    pub site_name: Option<String>,
    pub name: String,
    /// Networks to scan (CIDR).
    pub ranges: Vec<String>,
    /// Networks inside them to leave alone.
    pub exclude: Vec<String>,
    /// `neighbours`, `nudge`, `icmp`, `tcp`, `snmp`.
    pub methods: Vec<String>,
    /// Empty: the usual 14.
    pub tcp_ports: Vec<i32>,
    pub http_head: bool,
    pub rate_pps: i32,
    pub max_duration_secs: i32,
    /// How long a collector has to take a scan before the next one gets it.
    pub pickup_secs: i32,
    /// Agent devices of the organization, tried in order.
    pub collectors: Vec<Uuid>,
    /// SNMP vault items, tried in order on each host (the one that
    /// answered last time first).
    pub snmp_items: Vec<Uuid>,
    /// New devices: `review`, `auto` or `never`.
    pub create_missing: String,
    /// Off: the scheduled scans skip it, and it can't be scanned now.
    pub enabled: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub version: i32,
    #[sqlx(json(nullable))]
    pub last_scan: Option<LastScan>,
}

const SELECT: &str = "SELECT p.id, p.org_id, o.name AS org_name, p.site_id, s.name AS site_name, p.name, \
    p.ranges::text[] AS ranges, p.exclude::text[] AS exclude, p.methods, p.tcp_ports, p.http_head, p.rate_pps, \
    p.max_duration_secs, p.pickup_secs, p.collectors, p.snmp_items, p.create_missing, p.enabled, p.created_at, p.updated_at, \
    p.version, \
    (SELECT jsonb_build_object('id', x.id, 'status', x.status, 'deviceId', x.device_id, 'hosts', x.hosts, \
                               'createdAt', x.created_at, 'finishedAt', x.finished_at) \
       FROM discovery_scans x WHERE x.profile_id = p.id ORDER BY x.created_at DESC LIMIT 1) AS last_scan \
    FROM discovery_profiles p JOIN organizations o ON o.id = p.org_id \
    LEFT JOIN crm_sites s ON s.id = p.site_id";

/// Which profiles to list.
#[derive(Debug, Clone, Default)]
pub struct ProfileQuery {
    pub org_id: Option<Uuid>,
    pub site_id: Option<Uuid>,
    pub enabled: Option<bool>,
}

/// The profiles in scope, by organization and name.
pub async fn list(conn: &mut PgConnection, q: &ProfileQuery) -> DiscoveryResult<Vec<Profile>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR p.org_id = $1) AND ($2::uuid IS NULL OR p.site_id = $2) \
           AND ($3::boolean IS NULL OR p.enabled = $3) \
         ORDER BY o.name, p.name, p.id LIMIT 1000"
    )))
    .bind(q.org_id)
    .bind(q.site_id)
    .bind(q.enabled)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> DiscoveryResult<Profile> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE p.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(DiscoveryError::NotFound)
}

/// A profile to save.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DiscoveryProfileInput)]
pub struct ProfileInput {
    /// The client it scans for (required to create; a profile can't move).
    #[serde(default)]
    pub org_id: Option<Uuid>,
    /// One of the organization's sites.
    #[serde(default)]
    pub site_id: Option<Uuid>,
    pub name: String,
    /// 1 to 64 networks (CIDR, or one address).
    pub ranges: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Default: neighbours, nudge, icmp and tcp.
    #[serde(default)]
    pub methods: Vec<String>,
    /// Default (empty): the usual 14.
    #[serde(default)]
    pub tcp_ports: Vec<u16>,
    #[serde(default)]
    pub http_head: bool,
    /// Default 25, at most 1000 (the device's own limit may be lower).
    #[serde(default)]
    pub rate_pps: Option<u32>,
    /// Default 900, 30 to 86 400.
    #[serde(default)]
    pub max_duration_secs: Option<u32>,
    /// Default 120, 30 to 3600.
    #[serde(default)]
    pub pickup_secs: Option<u32>,
    /// Up to 8 of the organization's agent devices, in order.
    #[serde(default)]
    pub collectors: Vec<Uuid>,
    /// Up to 4 SNMP vault items (kind `snmp`) of the organization or its
    /// provider, tried in order. Needed for the `snmp` method. Saving them
    /// needs `vault:reveal` where each one is.
    #[serde(default)]
    pub snmp_items: Vec<Uuid>,
    /// `review` (default), `auto` or `never`.
    #[serde(default)]
    pub create_missing: Option<String>,
    /// Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// The version you read (when changing one).
    #[serde(default)]
    pub version: Option<i32>,
}

/// A profile's values, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Checked {
    name: String,
    ranges: Vec<String>,
    exclude: Vec<String>,
    methods: Vec<String>,
    tcp_ports: Vec<i32>,
    http_head: bool,
    rate_pps: i32,
    max_duration_secs: i32,
    pickup_secs: i32,
    collectors: Vec<Uuid>,
    snmp_items: Vec<Uuid>,
    create_missing: String,
    enabled: bool,
}

fn nets(list: &[String], what: &str, required: bool) -> DiscoveryResult<Vec<String>> {
    if required && list.is_empty() {
        return Err(invalid(format!("add at least one network to {what}")));
    }
    if list.len() > scan::MAX_RANGES {
        return Err(invalid(format!(
            "{what} has at most {} networks",
            scan::MAX_RANGES
        )));
    }
    let mut out: Vec<String> = Vec::new();
    for text in list {
        let net = scan::parse_net(text).map_err(invalid)?;
        let net = net.to_string();
        if !out.contains(&net) {
            out.push(net);
        }
    }
    Ok(out)
}

fn int(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// A profile's methods, each once (the usual four when none are given).
fn methods(given: &[String]) -> DiscoveryResult<Vec<String>> {
    if given.is_empty() {
        return Ok(DEFAULT_METHODS
            .iter()
            .map(|m| m.as_str().to_owned())
            .collect());
    }
    let mut out = Vec::new();
    for text in given {
        let m = METHODS
            .into_iter()
            .find(|m| m.as_str() == text.trim())
            .ok_or_else(|| {
                invalid(format!(
                    "{text:?} isn't a method a profile can use: neighbours, nudge, icmp, tcp, mdns, ssdp, netbios or snmp"
                ))
            })?;
        if !out.contains(&m.as_str().to_owned()) {
            out.push(m.as_str().to_owned());
        }
    }
    Ok(out)
}

/// A profile's SNMP credentials: up to 4, each once, given exactly when
/// it uses SNMP.
fn snmp_items(given: &[Uuid], methods: &[String]) -> DiscoveryResult<Vec<Uuid>> {
    if given.len() > scan::MAX_SNMP {
        return Err(invalid(format!(
            "a profile has at most {} SNMP credentials",
            scan::MAX_SNMP
        )));
    }
    let mut out = Vec::new();
    for i in given {
        if out.contains(i) {
            return Err(invalid("an SNMP credential is listed twice"));
        }
        out.push(*i);
    }
    let snmp = methods.iter().any(|m| m == Method::Snmp.as_str());
    if snmp && out.is_empty() {
        return Err(invalid(
            "SNMP needs at least one SNMP credential from the vault: add one, or turn SNMP off",
        ));
    }
    if !snmp && !out.is_empty() {
        return Err(invalid("SNMP credentials need the snmp method"));
    }
    Ok(out)
}

fn check(input: &ProfileInput) -> DiscoveryResult<Checked> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(invalid("the name is 1 to 100 characters"));
    }
    let ranges = nets(&input.ranges, "ranges", true)?;
    let exclude = nets(&input.exclude, "exclude", false)?;
    let methods = methods(&input.methods)?;
    if input.tcp_ports.len() > scan::MAX_TCP_PORTS || input.tcp_ports.contains(&0) {
        return Err(invalid(format!(
            "tcpPorts: up to {} ports from 1 to 65535",
            scan::MAX_TCP_PORTS
        )));
    }
    let mut tcp_ports: Vec<i32> = input.tcp_ports.iter().map(|p| i32::from(*p)).collect();
    tcp_ports.sort_unstable();
    tcp_ports.dedup();
    let rate_pps = input.rate_pps.unwrap_or(25);
    if !(1..=scan::MAX_RATE_PPS).contains(&rate_pps) {
        return Err(invalid(format!(
            "ratePps is 1 to {} probes a second",
            scan::MAX_RATE_PPS
        )));
    }
    let max_duration_secs = input.max_duration_secs.unwrap_or(900);
    if !(30..=scan::MAX_DURATION_SECS).contains(&max_duration_secs) {
        return Err(invalid("maxDurationSecs is 30 to 86400 seconds"));
    }
    let pickup_secs = input.pickup_secs.unwrap_or(120);
    if !(30..=3600).contains(&pickup_secs) {
        return Err(invalid("pickupSecs is 30 to 3600 seconds"));
    }
    if input.collectors.len() > MAX_COLLECTORS {
        return Err(invalid(format!(
            "a profile has at most {MAX_COLLECTORS} collectors"
        )));
    }
    let mut collectors = Vec::new();
    for c in &input.collectors {
        if collectors.contains(c) {
            return Err(invalid("a collector is listed twice"));
        }
        collectors.push(*c);
    }
    let snmp_items = snmp_items(&input.snmp_items, &methods)?;
    let create_missing = match input.create_missing.as_deref() {
        None => CreateMissing::default(),
        Some(s) => CreateMissing::parse(s)
            .ok_or_else(|| invalid("createMissing is review, auto or never"))?,
    };
    Ok(Checked {
        name,
        ranges,
        exclude,
        methods,
        tcp_ports,
        http_head: input.http_head,
        rate_pps: int(rate_pps),
        max_duration_secs: int(max_duration_secs),
        pickup_secs: int(pickup_secs),
        collectors,
        snmp_items,
        create_missing: create_missing.as_str().to_owned(),
        enabled: input.enabled.unwrap_or(true),
    })
}

/// Where a profile of `org_id` may take SNMP credentials from: the
/// organization itself, then its provider.
pub async fn snmp_orgs(conn: &mut PgConnection, org_id: Uuid) -> DiscoveryResult<Vec<Uuid>> {
    let provider: Option<Uuid> = sqlx::query_scalar(
        "SELECT a.id FROM organizations o \
           JOIN organizations a ON a.path @> o.path AND a.kind = 'provider' \
          WHERE o.id = $1 AND a.id <> o.id ORDER BY nlevel(a.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(std::iter::once(org_id).chain(provider).collect())
}

/// The organization of each SNMP vault item, checking it is one (kind
/// `snmp`) of the profile's organization or its provider: the caller then
/// checks it may reveal each (`vault:reveal` there). Run in system scope.
///
/// # Errors
/// An item that isn't found, isn't SNMP, or is another client's.
pub async fn snmp_item_orgs(
    conn: &mut PgConnection,
    org_id: Uuid,
    items: &[Uuid],
) -> DiscoveryResult<Vec<(Uuid, Uuid)>> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let found: Vec<(Uuid, Uuid, String, bool)> = sqlx::query_as(
        "SELECT v.id, v.org_id, v.kind, \
                (v.org_id = $2 OR v.org_id = (SELECT a.id FROM organizations o \
                    JOIN organizations a ON a.path @> o.path AND a.kind = 'provider' \
                   WHERE o.id = $2 ORDER BY nlevel(a.path) DESC LIMIT 1)) AS ours \
           FROM vault_items v WHERE v.id = ANY($1)",
    )
    .bind(items)
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::new();
    for item in items {
        let Some((id, org, kind, ours)) = found.iter().find(|f| f.0 == *item) else {
            return Err(invalid("an SNMP credential wasn't found in the vault"));
        };
        if kind != "snmp" {
            return Err(invalid(
                "each SNMP credential must be a vault item of the SNMP kind",
            ));
        }
        if !ours {
            return Err(invalid(
                "each SNMP credential must be the organization's own or its provider's",
            ));
        }
        out.push((*id, *org));
    }
    Ok(out)
}

/// The site is the organization's, every collector is one of its own
/// agent devices (never a provider's or another client's), and every SNMP
/// credential is an SNMP item of it or its provider.
async fn check_refs(
    conn: &mut PgConnection,
    org_id: Uuid,
    site_id: Option<Uuid>,
    collectors: &[Uuid],
    snmp_items: &[Uuid],
) -> DiscoveryResult<()> {
    snmp_item_orgs(&mut *conn, org_id, snmp_items).await?;
    if let Some(site) = site_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM crm_sites WHERE id = $1 AND org_id = $2)",
        )
        .bind(site)
        .bind(org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(invalid("the site isn't one of the organization's"));
        }
    }
    if !collectors.is_empty() {
        let found: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM agent_devices WHERE id = ANY($1) AND org_id = $2 \
                AND status::text <> 'revoked'",
        )
        .bind(collectors)
        .bind(org_id)
        .fetch_one(&mut *conn)
        .await?;
        if usize::try_from(found).unwrap_or(0) != collectors.len() {
            return Err(invalid(
                "each collector must be one of the organization's own agent devices",
            ));
        }
    }
    Ok(())
}

fn audit_details(c: &Checked, site_id: Option<Uuid>) -> serde_json::Value {
    json!({
        "name": c.name, "siteId": site_id, "ranges": c.ranges, "exclude": c.exclude,
        "methods": c.methods, "tcpPorts": c.tcp_ports, "httpHead": c.http_head,
        "ratePps": c.rate_pps, "maxDurationSecs": c.max_duration_secs,
        "pickupSecs": c.pickup_secs, "collectors": c.collectors, "snmpItems": c.snmp_items,
        "createMissing": c.create_missing, "enabled": c.enabled,
    })
}

/// Makes a profile (audited as `discovery.profile_created`).
///
/// # Errors
/// `Invalid` with what's wrong; `NotFound` for an organization out of
/// scope.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ProfileInput,
) -> DiscoveryResult<Profile> {
    let org_id = input
        .org_id
        .ok_or_else(|| invalid("orgId: which client the profile scans for"))?;
    let c = check(input)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM organizations WHERE id = $1)")
            .bind(org_id)
            .fetch_one(&mut *conn)
            .await?;
    if !exists {
        return Err(DiscoveryError::NotFound);
    }
    check_refs(
        &mut *conn,
        org_id,
        input.site_id,
        &c.collectors,
        &c.snmp_items,
    )
    .await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO discovery_profiles (id, org_id, site_id, name, ranges, exclude, methods, tcp_ports, \
                http_head, rate_pps, max_duration_secs, pickup_secs, collectors, create_missing, enabled, \
                created_by, updated_by, snmp_items) \
         VALUES ($1, $2, $3, $4, $5::cidr[], $6::cidr[], $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $16, $17)",
    )
    .bind(id)
    .bind(org_id)
    .bind(input.site_id)
    .bind(&c.name)
    .bind(&c.ranges)
    .bind(&c.exclude)
    .bind(&c.methods)
    .bind(&c.tcp_ports)
    .bind(c.http_head)
    .bind(c.rate_pps)
    .bind(c.max_duration_secs)
    .bind(c.pickup_secs)
    .bind(&c.collectors)
    .bind(&c.create_missing)
    .bind(c.enabled)
    .bind(ctx.actor.id())
    .bind(&c.snmp_items)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("discovery.profile_created")
            .org(org_id)
            .target("discovery_profile", id)
            .details(audit_details(&c, input.site_id)),
    )
    .await?;
    get(conn, id).await
}

/// Changes a profile (audited as `discovery.profile_updated`, with what
/// changed).
///
/// # Errors
/// `VersionConflict` when someone else changed it since `version`.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ProfileInput,
) -> DiscoveryResult<Profile> {
    let before = get(&mut *conn, id).await?;
    if input.org_id.is_some_and(|o| o != before.org_id) {
        return Err(invalid("a profile can't move to another organization"));
    }
    if input.version.is_some_and(|v| v != before.version) {
        return Err(DiscoveryError::VersionConflict);
    }
    let c = check(input)?;
    check_refs(
        &mut *conn,
        before.org_id,
        input.site_id,
        &c.collectors,
        &c.snmp_items,
    )
    .await?;
    let updated = sqlx::query(
        "UPDATE discovery_profiles SET site_id = $2, name = $3, ranges = $4::cidr[], exclude = $5::cidr[], \
                methods = $6, tcp_ports = $7, http_head = $8, rate_pps = $9, max_duration_secs = $10, \
                pickup_secs = $11, collectors = $12, create_missing = $13, enabled = $14, \
                updated_by = $15, updated_at = now(), version = version + 1, snmp_items = $17 \
          WHERE id = $1 AND version = $16",
    )
    .bind(id)
    .bind(input.site_id)
    .bind(&c.name)
    .bind(&c.ranges)
    .bind(&c.exclude)
    .bind(&c.methods)
    .bind(&c.tcp_ports)
    .bind(c.http_head)
    .bind(c.rate_pps)
    .bind(c.max_duration_secs)
    .bind(c.pickup_secs)
    .bind(&c.collectors)
    .bind(&c.create_missing)
    .bind(c.enabled)
    .bind(ctx.actor.id())
    .bind(before.version)
    .bind(&c.snmp_items)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(DiscoveryError::VersionConflict);
    }
    let old = Checked {
        name: before.name.clone(),
        ranges: before.ranges.clone(),
        exclude: before.exclude.clone(),
        methods: before.methods.clone(),
        tcp_ports: before.tcp_ports.clone(),
        http_head: before.http_head,
        rate_pps: before.rate_pps,
        max_duration_secs: before.max_duration_secs,
        pickup_secs: before.pickup_secs,
        collectors: before.collectors.clone(),
        snmp_items: before.snmp_items.clone(),
        create_missing: before.create_missing.clone(),
        enabled: before.enabled,
    };
    let (from, to) = (
        audit_details(&old, before.site_id),
        audit_details(&c, input.site_id),
    );
    let mut changes = serde_json::Map::new();
    if let (Some(from), Some(to)) = (from.as_object(), to.as_object()) {
        for (k, v) in to {
            if from.get(k) != Some(v) {
                changes.insert(k.clone(), json!({ "from": from.get(k), "to": v }));
            }
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("discovery.profile_updated")
            .org(before.org_id)
            .target("discovery_profile", id)
            .details(serde_json::Value::Object(changes)),
    )
    .await?;
    get(conn, id).await
}

/// Deletes a profile (audited). Its scans stay, without it.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> DiscoveryResult<()> {
    let before = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM discovery_profiles WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("discovery.profile_deleted")
            .org(before.org_id)
            .target("discovery_profile", id)
            .details(json!({ "name": before.name })),
    )
    .await?;
    Ok(())
}

/// One of an organization's agent devices, as a collector to pick.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryCollector)]
pub struct Collector {
    pub device_id: Uuid,
    pub org_id: Uuid,
    pub hostname: String,
    pub os: String,
    /// The device's status (`active` to scan).
    pub status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
    /// Checked in within the last 3 minutes.
    pub online: bool,
    /// Its local config has `[discovery]` (from its heartbeat).
    pub discovery: bool,
    /// How many networks its config allows (never which).
    pub allow_count: i32,
    pub max_rate_pps: i32,
    /// Whether it can ping.
    pub icmp: bool,
    pub methods: Vec<String>,
    pub running_scan_id: Option<Uuid>,
    /// Its asset's site and type (a server makes the best collector).
    pub site_id: Option<Uuid>,
    pub asset_type: Option<String>,
}

/// The organization's own agent devices, best collectors first: discovery
/// on, online, servers, then by name.
pub async fn collectors(conn: &mut PgConnection, org_id: Uuid) -> DiscoveryResult<Vec<Collector>> {
    Ok(sqlx::query_as(
        "SELECT d.id AS device_id, d.org_id, d.hostname, d.os, d.status::text AS status, d.last_seen_at, \
                coalesce(d.last_seen_at > now() - interval '3 minutes', false) AS online, \
                coalesce(x.enabled, false) AS discovery, coalesce(x.allow_count, 0) AS allow_count, \
                coalesce(x.max_rate_pps, 0) AS max_rate_pps, coalesce(x.icmp, false) AS icmp, \
                coalesce(x.methods, '{}') AS methods, x.running_scan_id, a.site_id, t.key AS asset_type \
           FROM agent_devices d \
           LEFT JOIN agent_discovery x ON x.device_id = d.id \
           LEFT JOIN assets a ON a.id = d.asset_id \
           LEFT JOIN cmdb_asset_types t ON t.id = a.type_id \
          WHERE d.org_id = $1 AND d.status::text <> 'revoked' \
          ORDER BY coalesce(x.enabled, false) DESC, \
                   coalesce(d.last_seen_at > now() - interval '3 minutes', false) DESC, \
                   (t.key = 'server') DESC NULLS LAST, d.hostname, d.id \
          LIMIT 500",
    )
    .bind(org_id)
    .fetch_all(conn)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> ProfileInput {
        ProfileInput {
            name: " Head office ".into(),
            ranges: vec![
                "192.168.10.5/24".into(),
                "192.168.10.0/24".into(),
                "10.0.0.7".into(),
            ],
            ..ProfileInput::default()
        }
    }

    #[test]
    fn values_are_checked_and_normalised() {
        let c = check(&input()).unwrap();
        assert_eq!(c.name, "Head office");
        assert_eq!(c.ranges, ["192.168.10.0/24", "10.0.0.7/32"]);
        assert_eq!(
            c.methods,
            [
                "neighbours",
                "nudge",
                "icmp",
                "tcp",
                "mdns",
                "ssdp",
                "netbios"
            ]
        );
        assert_eq!(
            (c.rate_pps, c.max_duration_secs, c.pickup_secs),
            (25, 900, 120)
        );
        assert_eq!(c.create_missing, "review");
        assert!(c.enabled);

        let snmp = ProfileInput {
            methods: vec!["tcp".into(), "snmp".into()],
            snmp_items: vec![Uuid::now_v7()],
            ..input()
        };
        assert_eq!(check(&snmp).unwrap().methods, ["tcp", "snmp"]);

        let ports = ProfileInput {
            tcp_ports: vec![443, 80, 443],
            ..input()
        };
        assert_eq!(check(&ports).unwrap().tcp_ports, [80, 443]);
    }

    #[test]
    fn bad_values_are_refused() {
        let dup = Uuid::now_v7();
        for bad in [
            ProfileInput {
                name: " ".into(),
                ..input()
            },
            ProfileInput {
                ranges: vec![],
                ..input()
            },
            ProfileInput {
                ranges: vec!["nowhere".into()],
                ..input()
            },
            ProfileInput {
                methods: vec!["snmp".into()],
                ..input()
            },
            ProfileInput {
                snmp_items: vec![dup],
                ..input()
            },
            ProfileInput {
                methods: vec!["snmp".into()],
                snmp_items: vec![dup, dup],
                ..input()
            },
            ProfileInput {
                methods: vec!["snmp".into()],
                snmp_items: (0..5).map(|_| Uuid::now_v7()).collect(),
                ..input()
            },
            ProfileInput {
                methods: vec!["exploit".into()],
                ..input()
            },
            ProfileInput {
                tcp_ports: vec![0],
                ..input()
            },
            ProfileInput {
                rate_pps: Some(0),
                ..input()
            },
            ProfileInput {
                rate_pps: Some(5000),
                ..input()
            },
            ProfileInput {
                max_duration_secs: Some(5),
                ..input()
            },
            ProfileInput {
                pickup_secs: Some(10),
                ..input()
            },
            ProfileInput {
                collectors: vec![dup, dup],
                ..input()
            },
            ProfileInput {
                collectors: (0..9).map(|_| Uuid::now_v7()).collect(),
                ..input()
            },
            ProfileInput {
                create_missing: Some("always".into()),
                ..input()
            },
        ] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
    }
}
