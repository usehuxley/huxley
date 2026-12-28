//! Reading discovered devices, in the caller's scope (RLS keeps each
//! organization's own).

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::classify::Evidence;
use crate::{DiscoveryError, DiscoveryResult};

/// The most devices one list returns.
pub const MAX_LIMIT: i64 = 1000;

/// A MAC address seen on a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveredDeviceMac)]
pub struct DeviceMac {
    pub mac: String,
    /// Assigned by its maker (randomised ones are never matched on).
    pub universal: bool,
    /// `neighbour`, `snmp_if`, `fdb`, `nbstat`, `dhcp` or `api`.
    pub via: String,
}

/// A device network discovery found.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredDevice {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub site_id: Option<Uuid>,
    pub site_name: Option<String>,
    /// `new` (waiting for review), `approved` (kept as an asset),
    /// `ignored`, or `managed` (an agent's own asset).
    pub status: String,
    pub asset_id: Option<Uuid>,
    pub asset_name: Option<String>,
    /// An asset with the same name, offered for review (never merged by
    /// itself).
    pub possible_asset_id: Option<Uuid>,
    pub possible_asset_name: Option<String>,
    pub display_name: String,
    pub hostname: Option<String>,
    pub ips: Vec<String>,
    pub primary_mac: Option<String>,
    #[schema(value_type = Vec<DeviceMac>)]
    pub macs: sqlx::types::Json<Vec<DeviceMac>>,
    pub vendor: Option<String>,
    pub sys_name: Option<String>,
    pub sys_descr: Option<String>,
    pub sys_object_id: Option<String>,
    pub snmp_engine_id: Option<String>,
    pub serial: Option<String>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    /// The asset type key it looks like, e.g. `switch`.
    pub suggested_type: String,
    pub suggested_type_name: Option<String>,
    /// 0 to 100.
    pub confidence: i16,
    /// Why it looks like that type.
    #[schema(value_type = Vec<Evidence>)]
    pub evidence: sqlx::types::Json<Vec<Evidence>>,
    /// What it offers: `{ openTcp, http, mdns, ssdp, netbios, snmp }`.
    #[schema(value_type = Object)]
    pub services: sqlx::types::Json<Json>,
    #[serde(with = "time::serde::rfc3339")]
    pub first_seen: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen: OffsetDateTime,
    pub last_scan_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub missing_since: Option<OffsetDateTime>,
    pub ignored_reason: Option<String>,
    pub version: i32,
}

const SELECT: &str = "SELECT d.id, d.org_id, o.name AS org_name, d.site_id, s.name AS site_name, d.status, d.asset_id, \
    a.name AS asset_name, d.possible_asset_id, p.name AS possible_asset_name, d.display_name, d.hostname, \
    ARRAY(SELECT host(i) FROM unnest(d.ips) AS i) AS ips, d.primary_mac::text AS primary_mac, \
    COALESCE((SELECT jsonb_agg(jsonb_build_object('mac', m.mac::text, 'universal', m.universal, 'via', m.via) \
                               ORDER BY m.universal DESC, m.mac) \
                FROM discovered_device_macs m WHERE m.device_id = d.id), '[]'::jsonb) AS macs, \
    d.vendor, d.sys_name, d.sys_descr, d.sys_object_id, d.snmp_engine_id, d.serial, d.model, d.firmware, \
    d.suggested_type, t.name AS suggested_type_name, d.confidence, d.evidence, d.services, d.first_seen, d.last_seen, \
    d.last_scan_id, d.missing_since, d.ignored_reason, d.version \
    FROM discovered_devices d JOIN organizations o ON o.id = d.org_id \
    LEFT JOIN crm_sites s ON s.id = d.site_id LEFT JOIN assets a ON a.id = d.asset_id \
    LEFT JOIN assets p ON p.id = d.possible_asset_id LEFT JOIN cmdb_asset_types t ON t.key = d.suggested_type";

/// Which devices to list.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DiscoveredDeviceQuery)]
pub struct DeviceQuery {
    /// `new`, `approved`, `ignored` or `managed`.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub org_id: Option<Uuid>,
    #[serde(default)]
    pub site_id: Option<Uuid>,
    /// A suggested asset type's key.
    #[serde(default, rename = "type")]
    pub type_key: Option<String>,
    /// Only devices not seen lately (`missing_since` set).
    #[serde(default)]
    pub missing: Option<bool>,
    /// Name, hostname, IP, MAC, vendor or model contains this.
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

pub const STATUSES: &[&str] = &["new", "approved", "ignored", "managed"];

/// Devices, most recently seen first.
pub async fn list(
    conn: &mut PgConnection,
    query: &DeviceQuery,
) -> DiscoveryResult<Vec<DiscoveredDevice>> {
    if let Some(s) = &query.status
        && !STATUSES.contains(&s.as_str())
    {
        return Err(DiscoveryError::Invalid(
            "status is new, approved, ignored or managed".into(),
        ));
    }
    let limit = query.limit.unwrap_or(200).clamp(1, MAX_LIMIT);
    let q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| {
            format!(
                "%{}%",
                q.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::text IS NULL OR d.status = $1) AND ($2::uuid IS NULL OR d.org_id = $2) \
           AND ($3::uuid IS NULL OR d.site_id = $3) AND ($4::text IS NULL OR d.suggested_type = $4) \
           AND ($5::boolean IS NULL OR (d.missing_since IS NOT NULL) = $5) \
           AND ($6::text IS NULL OR d.display_name ILIKE $6 OR d.hostname ILIKE $6 OR d.vendor ILIKE $6 \
                OR d.model ILIKE $6 OR array_to_string(d.ips::text[], ' ') ILIKE $6 \
                OR EXISTS (SELECT 1 FROM discovered_device_macs m WHERE m.device_id = d.id AND m.mac::text ILIKE $6)) \
         ORDER BY d.last_seen DESC, d.id LIMIT $7 OFFSET $8"
    )))
    .bind(&query.status)
    .bind(query.org_id)
    .bind(query.site_id)
    .bind(&query.type_key)
    .bind(query.missing)
    .bind(q)
    .bind(limit)
    .bind(query.offset.unwrap_or(0).max(0))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> DiscoveryResult<DiscoveredDevice> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE d.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(DiscoveryError::NotFound)
}

/// The devices kept as an asset (usually one).
pub async fn for_asset(
    conn: &mut PgConnection,
    asset_id: Uuid,
) -> DiscoveryResult<Vec<DiscoveredDevice>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE d.asset_id = $1 ORDER BY d.last_seen DESC"
    )))
    .bind(asset_id)
    .fetch_all(conn)
    .await?)
}

/// A device newly found missing.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MissingDiscoveredDevice)]
pub struct Missing {
    pub id: Uuid,
    pub org_id: Uuid,
    pub site_id: Option<Uuid>,
    pub status: String,
    pub asset_id: Option<Uuid>,
    pub display_name: String,
    pub ips: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen: OffsetDateTime,
}

/// Marks devices of `orgs` that no scan has seen for `days` as missing,
/// and raises `discovery.device_missing` for each, once: a device seen
/// again is no longer missing, and can go missing again later. Ignored
/// devices and agents' own (which report going offline themselves) are
/// left out. At most 1000 at a time; returns them.
pub async fn mark_missing(
    conn: &mut PgConnection,
    orgs: &[Uuid],
    days: i32,
) -> DiscoveryResult<Vec<Missing>> {
    if !(1..=365).contains(&days) {
        return Err(DiscoveryError::Invalid("days is 1 to 365".into()));
    }
    let found: Vec<Missing> = sqlx::query_as(
        "UPDATE discovered_devices d SET missing_since = now() \
          WHERE d.id IN (SELECT id FROM discovered_devices \
                          WHERE org_id = ANY($1) AND missing_since IS NULL \
                            AND status IN ('new', 'approved') \
                            AND last_seen < now() - make_interval(days => $2) \
                          ORDER BY last_seen LIMIT 1000 FOR UPDATE SKIP LOCKED) \
          RETURNING d.id, d.org_id, d.site_id, d.status, d.asset_id, d.display_name, \
                    ARRAY(SELECT host(i) FROM unnest(d.ips) AS i) AS ips, d.last_seen",
    )
    .bind(orgs)
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    for d in &found {
        huxley_db::outbox::emit(
            &mut *conn,
            huxley_db::outbox::DomainEvent {
                event_type: "discovery.device_missing",
                org_id: Some(d.org_id),
                subject_type: "discovered_device",
                subject_id: d.id,
                payload: serde_json::json!({
                    "deviceId": d.id, "siteId": d.site_id, "displayName": d.display_name,
                    "status": d.status, "assetId": d.asset_id, "ips": d.ips,
                    "lastSeen": d.last_seen.format(&time::format_description::well_known::Rfc3339).ok(),
                    "days": days,
                }),
            },
        )
        .await?;
    }
    Ok(found)
}
