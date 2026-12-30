//! Matching what a scan found (ADR-158 §6, steps 2–5), in the caller's
//! transaction (system scope; the caller checks the organization is one
//! it may touch). One scan at a time per organization.
//!
//! 1. Each device the scan saw ([`observe::group`]) is matched to a device
//!    found before: SNMP engine ID, then serial number, then a universally
//!    administered MAC seen first-hand. A device with none of those is
//!    matched by IP address at the same site, to devices that have none
//!    either.
//! 2. Devices without an asset are matched to assets: the discovery id
//!    kept on the asset, then serial number, then a MAC or engine ID the
//!    asset is known by (`cmdb_asset_identifiers`, which agents fill too).
//!    A match on an agent's own asset makes the device `managed`. A
//!    hostname match is only ever offered for review.
//! 3. New devices wait for review, or with `auto` become assets when
//!    they're sure (confidence 80 or more, and a stable identity).
//! 4. Devices with an asset update it: values someone set by hand stay,
//!    and values from other sources (the agent, an RMM) are never
//!    overwritten.
//! 5. The links the scan shows are stored and mirrored into the CMDB
//!    ([`crate::topology`]).

use std::collections::{BTreeMap, BTreeSet};

use huxley_agent_proto::discovery::Host;
use huxley_cmdb::mappings::{self, FieldMap, RecordOutcome, SourceRule};
use huxley_core::RequestContext;
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::classify::{self, Classification};
use crate::observe::{self, Observed, short_vendor};
use crate::{DiscoveryError, DiscoveryResult, SOURCE};

/// The confidence `auto` needs to make an asset by itself.
pub const AUTO_CONFIDENCE: u8 = 80;

/// What happens to devices that match no asset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DiscoveryCreateMissing)]
pub enum CreateMissing {
    /// They wait in the review queue.
    #[default]
    Review,
    /// Sure ones become assets; the rest wait for review.
    Auto,
    /// Only devices already linked to assets are updated.
    Never,
}

impl CreateMissing {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "review" => Some(Self::Review),
            "auto" => Some(Self::Auto),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Auto => "auto",
            Self::Never => "never",
        }
    }
}

/// The scan being reconciled.
#[derive(Debug, Clone, Copy)]
pub struct ScanRef {
    pub id: Uuid,
    pub org_id: Uuid,
    pub site_id: Option<Uuid>,
}

/// What reconciling a scan did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryReconciled)]
pub struct Reconciled {
    /// Devices the scan saw.
    pub found: usize,
    /// Devices never seen before.
    pub new: usize,
    /// Devices whose addresses, hostname or firmware changed.
    pub changed: usize,
    /// Devices linked to an asset that already existed.
    pub linked: usize,
    /// Assets made (`auto`).
    pub created: usize,
    /// New devices waiting for review.
    pub review: usize,
    /// Every device the scan saw.
    pub device_ids: Vec<Uuid>,
    /// Links between devices the scan showed (LLDP, CDP and forwarding
    /// tables).
    #[serde(default)]
    pub links: usize,
}

#[derive(sqlx::FromRow)]
struct Existing {
    status: String,
    asset_id: Option<Uuid>,
    ips: Vec<String>,
    hostname: Option<String>,
    firmware: Option<String>,
    suggested_type: String,
    confidence: i16,
    evidence: sqlx::types::Json<Vec<classify::Evidence>>,
}

/// Reconciles a scan's host records. Raises `discovery.device_found`,
/// `discovery.device_changed` and (when anything new waits for review)
/// `discovery.review_needed`, and keeps the result on the scan.
pub async fn reconcile(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    scan: ScanRef,
    hosts: &[Host],
    mode: CreateMissing,
) -> DiscoveryResult<Reconciled> {
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('huxley_discovery:' || $1::text, 0))",
    )
    .bind(scan.org_id)
    .execute(&mut *conn)
    .await?;
    let mut result = Reconciled::default();
    let mut waiting = Vec::new();
    // Which vault item filled each SNMP slot of the scan's job.
    let slots: Option<sqlx::types::Json<BTreeMap<String, Uuid>>> =
        sqlx::query_scalar("SELECT snmp_slots FROM discovery_scans WHERE id = $1")
            .bind(scan.id)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    let slots = slots.map_or_default(|s| s.0);
    let mut seen = Vec::new();
    for o in observe::group(hosts) {
        let class = classify::classify(&o);
        let (id, outcome) = device(conn, ctx, scan, &o, class, mode).await?;
        if let Some(item) = o.snmp_credential().and_then(|slot| slots.get(slot)) {
            sqlx::query("UPDATE discovered_devices SET snmp_item_id = $2 WHERE id = $1")
                .bind(id)
                .bind(item)
                .execute(&mut *conn)
                .await?;
        }
        seen.push((id, o));
        result.found += 1;
        result.device_ids.push(id);
        match outcome {
            Outcome::New { waiting: w, .. } => {
                result.new += 1;
                if w {
                    result.review += 1;
                    waiting.push(id);
                }
            }
            Outcome::Seen { changed } => result.changed += usize::from(changed),
        }
        match outcome {
            Outcome::New {
                linked: Some(Link::Linked),
                ..
            } => result.linked += 1,
            Outcome::New {
                linked: Some(Link::Created),
                ..
            } => result.created += 1,
            _ => {}
        }
    }
    result.links = crate::topology::build(conn, ctx, scan, &seen).await?;
    if mode != CreateMissing::Never && !waiting.is_empty() {
        outbox::emit(
            conn,
            DomainEvent {
                event_type: "discovery.review_needed",
                org_id: Some(scan.org_id),
                subject_type: "discovery_scan",
                subject_id: scan.id,
                payload: json!({ "scanId": scan.id, "siteId": scan.site_id, "new": waiting.len(), "deviceIds": waiting }),
            },
        )
        .await?;
    }
    sqlx::query("UPDATE discovery_scans SET result = $2, reconciled_at = now() WHERE id = $1")
        .bind(scan.id)
        .bind(json!({
            "found": result.found, "new": result.new, "changed": result.changed,
            "linked": result.linked, "created": result.created, "review": result.review,
            "links": result.links,
        }))
        .execute(&mut *conn)
        .await?;
    Ok(result)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    Linked,
    Created,
}

#[derive(Debug, Clone, Copy)]
enum Outcome {
    New { waiting: bool, linked: Option<Link> },
    Seen { changed: bool },
}

fn ips(o: &Observed) -> Vec<String> {
    o.ips.iter().map(ToString::to_string).collect()
}

fn identity_macs(o: &Observed) -> Vec<String> {
    o.identity_macs().map(|m| m.to_string()).collect()
}

/// What a device offers, for the UI: open ports, web pages, services.
fn services(o: &Observed) -> Json {
    // Every web page, one per address and port (sc-427).
    let http: Vec<Json> = o
        .hosts
        .iter()
        .flat_map(|h| h.http.iter().map(move |w| (h.ip.as_str(), w)))
        .map(|(ip, h)| json!({ "ip": ip, "port": h.port, "server": h.server, "title": h.title, "url": h.url, "legacyTls": h.legacy_tls }))
        .take(64)
        .collect();
    let mdns: BTreeSet<&str> = o
        .hosts
        .iter()
        .flat_map(|h| h.mdns.iter().map(|m| m.service.as_str()))
        .collect();
    let ssdp: Vec<Json> = o
        .hosts
        .iter()
        .flat_map(|h| h.ssdp.iter())
        .map(|s| json!({ "deviceType": s.device_type.as_ref().or(s.st.as_ref()), "friendlyName": s.friendly_name, "server": s.server }))
        .take(8)
        .collect();
    let netbios = o.hosts.iter().find_map(|h| h.netbios.as_ref());
    let snmp = o.snmp().next().map(|s| {
        json!({
            "sysName": s.sys_name, "sysDescr": s.sys_descr, "sysObjectId": s.sys_object_id,
            "location": s.sys_location, "contact": s.sys_contact, "uptimeSecs": s.sys_uptime_secs,
            "interfaces": s.interfaces.len(),
        })
    });
    json!({
        "openTcp": o.open_tcp,
        "http": http,
        "mdns": mdns,
        "ssdp": ssdp,
        "netbios": netbios.map(|n| json!({ "name": n.name, "workgroup": n.workgroup })),
        "snmp": snmp,
    })
}

/// The device found before that this is, if any.
async fn find_device(
    conn: &mut PgConnection,
    scan: ScanRef,
    o: &Observed,
) -> DiscoveryResult<Option<Uuid>> {
    if let Some(engine) = &o.engine_id {
        let id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM discovered_devices WHERE org_id = $1 AND snmp_engine_id = $2",
        )
        .bind(scan.org_id)
        .bind(engine)
        .fetch_optional(&mut *conn)
        .await?;
        if id.is_some() {
            return Ok(id);
        }
    }
    if let Some(serial) = &o.serial {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM discovered_devices WHERE org_id = $1 AND lower(serial) = lower($2) LIMIT 2",
        )
        .bind(scan.org_id)
        .bind(serial)
        .fetch_all(&mut *conn)
        .await?;
        if let [id] = ids.as_slice() {
            return Ok(Some(*id));
        }
    }
    let macs = identity_macs(o);
    if !macs.is_empty() {
        let id: Option<Uuid> = sqlx::query_scalar(
            "SELECT device_id FROM discovered_device_macs \
              WHERE org_id = $1 AND universal AND mac = ANY ($2::text[]::macaddr[]) \
              ORDER BY last_seen DESC LIMIT 1",
        )
        .bind(scan.org_id)
        .bind(&macs)
        .fetch_optional(&mut *conn)
        .await?;
        if id.is_some() {
            return Ok(id);
        }
    }
    if !o.stable() {
        return Ok(sqlx::query_scalar(
            "SELECT d.id FROM discovered_devices d \
              WHERE d.org_id = $1 AND d.site_id IS NOT DISTINCT FROM $2 AND d.ips && $3::text[]::inet[] \
                AND d.snmp_engine_id IS NULL AND d.serial IS NULL \
                AND NOT EXISTS (SELECT 1 FROM discovered_device_macs m WHERE m.device_id = d.id AND m.universal) \
              ORDER BY d.last_seen DESC LIMIT 1",
        )
        .bind(scan.org_id)
        .bind(scan.site_id)
        .bind(ips(o))
        .fetch_optional(&mut *conn)
        .await?);
    }
    Ok(None)
}

/// One device: found or updated, its MACs, and its asset.
#[allow(clippy::too_many_lines)] // the insert names every column
async fn device(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    scan: ScanRef,
    o: &Observed,
    class: Classification,
    mode: CreateMissing,
) -> DiscoveryResult<(Uuid, Outcome)> {
    let name = o.display_name();
    let primary = o.macs.first().map(|m| m.mac.to_string());
    let evidence = serde_json::to_value(&class.evidence).unwrap_or(Json::Null);
    let existing_id = find_device(conn, scan, o).await?;
    let before: Option<Existing> = match existing_id {
        Some(id) => sqlx::query_as(
            "SELECT status, asset_id, ips::text[] AS ips, hostname, firmware, suggested_type, confidence, evidence \
               FROM discovered_devices WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?,
        None => None,
    };
    let class = class.keep_over(
        before.as_ref().map(|b| Classification {
            type_key: b.suggested_type.clone(),
            confidence: u8::try_from(b.confidence).unwrap_or(0),
            evidence: b.evidence.0.clone(),
        }),
        o.answered_snmp(),
    );
    let class = &class;
    let id = existing_id.unwrap_or_else(huxley_core::new_id);
    let snmp_text = |f: fn(&huxley_agent_proto::discovery::Snmp) -> Option<&String>| {
        o.snmp()
            .find_map(f)
            .map(|s| s.chars().take(512).collect::<String>())
    };
    sqlx::query(
        "INSERT INTO discovered_devices (id, org_id, site_id, display_name, hostname, ips, primary_mac, vendor, \
                sys_name, sys_descr, sys_object_id, snmp_engine_id, serial, model, firmware, suggested_type, \
                confidence, evidence, services, last_scan_id) \
         VALUES ($1, $2, $3, $4, $5, $6::text[]::inet[], $7::macaddr, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20) \
         ON CONFLICT (id) DO UPDATE SET \
                site_id = coalesce(EXCLUDED.site_id, discovered_devices.site_id), \
                display_name = EXCLUDED.display_name, \
                hostname = coalesce(EXCLUDED.hostname, discovered_devices.hostname), \
                ips = EXCLUDED.ips, \
                primary_mac = coalesce(EXCLUDED.primary_mac, discovered_devices.primary_mac), \
                vendor = coalesce(EXCLUDED.vendor, discovered_devices.vendor), \
                sys_name = coalesce(EXCLUDED.sys_name, discovered_devices.sys_name), \
                sys_descr = coalesce(EXCLUDED.sys_descr, discovered_devices.sys_descr), \
                sys_object_id = coalesce(EXCLUDED.sys_object_id, discovered_devices.sys_object_id), \
                snmp_engine_id = coalesce(EXCLUDED.snmp_engine_id, discovered_devices.snmp_engine_id), \
                serial = coalesce(EXCLUDED.serial, discovered_devices.serial), \
                model = coalesce(EXCLUDED.model, discovered_devices.model), \
                firmware = coalesce(EXCLUDED.firmware, discovered_devices.firmware), \
                suggested_type = EXCLUDED.suggested_type, \
                confidence = EXCLUDED.confidence, \
                evidence = EXCLUDED.evidence, \
                services = EXCLUDED.services, \
                last_seen = now(), \
                last_scan_id = EXCLUDED.last_scan_id, \
                missing_since = NULL, \
                version = discovered_devices.version + 1",
    )
    .bind(id)
    .bind(scan.org_id)
    .bind(scan.site_id)
    .bind(&name)
    .bind(o.hostname.as_deref().map(|h| h.chars().take(255).collect::<String>()))
    .bind(ips(o))
    .bind(&primary)
    .bind(&o.vendor)
    .bind(snmp_text(|s| s.sys_name.as_ref()))
    .bind(snmp_text(|s| s.sys_descr.as_ref()))
    .bind(snmp_text(|s| s.sys_object_id.as_ref()))
    .bind(&o.engine_id)
    .bind(&o.serial)
    .bind(&o.model)
    .bind(&o.firmware)
    .bind(&class.type_key)
    .bind(i16::from(class.confidence))
    .bind(&evidence)
    .bind(services(o))
    .bind(scan.id)
    .execute(&mut *conn)
    .await?;
    remember_macs(conn, scan.org_id, id, o).await?;

    let Some(before) = before else {
        let linked = link_new(conn, ctx, scan, id, o, class, mode).await?;
        let status: (String, Option<Uuid>) =
            sqlx::query_as("SELECT status, asset_id FROM discovered_devices WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *conn)
                .await?;
        outbox::emit(
            conn,
            DomainEvent {
                event_type: "discovery.device_found",
                org_id: Some(scan.org_id),
                subject_type: "discovered_device",
                subject_id: id,
                payload: json!({
                    "deviceId": id, "scanId": scan.id, "siteId": scan.site_id, "displayName": name,
                    "suggestedType": class.type_key, "confidence": class.confidence, "ips": ips(o),
                    "status": status.0, "assetId": status.1,
                }),
            },
        )
        .await?;
        let waiting = status.0 == "new" && mode != CreateMissing::Never;
        return Ok((id, Outcome::New { waiting, linked }));
    };

    let mut changes = Vec::new();
    let old_ips: BTreeSet<String> = before.ips.iter().map(|i| strip_prefix_len(i)).collect();
    if old_ips != ips(o).into_iter().collect() {
        changes.push("ips");
    }
    if o.hostname.is_some() && o.hostname != before.hostname {
        changes.push("hostname");
    }
    if o.firmware.is_some() && o.firmware != before.firmware {
        changes.push("firmware");
    }
    if before.status != "ignored" {
        match before.asset_id {
            Some(asset) => {
                update_asset(conn, ctx, scan.org_id, id, asset, o).await?;
            }
            None => {
                link_new(conn, ctx, scan, id, o, class, mode).await?;
            }
        }
    }
    if !changes.is_empty() {
        outbox::emit(
            conn,
            DomainEvent {
                event_type: "discovery.device_changed",
                org_id: Some(scan.org_id),
                subject_type: "discovered_device",
                subject_id: id,
                payload: json!({
                    "deviceId": id, "scanId": scan.id, "siteId": scan.site_id, "displayName": name,
                    "changes": changes, "ips": ips(o), "hostname": o.hostname, "firmware": o.firmware,
                    "assetId": before.asset_id,
                }),
            },
        )
        .await?;
    }
    Ok((
        id,
        Outcome::Seen {
            changed: !changes.is_empty(),
        },
    ))
}

/// `inet` shows host addresses as plain addresses, but be sure.
fn strip_prefix_len(ip: &str) -> String {
    match ip.split_once('/') {
        Some((a, "32" | "128")) => a.to_owned(),
        _ => ip.to_owned(),
    }
}

/// The device's MACs: universal ones belong to it alone (moved from any
/// other device that had them).
async fn remember_macs(
    conn: &mut PgConnection,
    org: Uuid,
    device: Uuid,
    o: &Observed,
) -> DiscoveryResult<()> {
    for m in &o.macs {
        let mac = m.mac.to_string();
        let universal = m.mac.is_identity();
        if universal {
            sqlx::query(
                "DELETE FROM discovered_device_macs WHERE org_id = $1 AND mac = $2::macaddr AND universal AND device_id <> $3",
            )
            .bind(org)
            .bind(&mac)
            .bind(device)
            .execute(&mut *conn)
            .await?;
        }
        sqlx::query(
            "INSERT INTO discovered_device_macs (device_id, org_id, mac, universal, via) VALUES ($1, $2, $3::macaddr, $4, $5) \
             ON CONFLICT (device_id, mac) DO UPDATE SET via = EXCLUDED.via, last_seen = now()",
        )
        .bind(device)
        .bind(org)
        .bind(&mac)
        .bind(universal)
        .bind(m.via.as_str())
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The asset a device without one is, by its stable identity.
async fn find_asset(
    conn: &mut PgConnection,
    org: Uuid,
    device: Uuid,
    o: &Observed,
) -> DiscoveryResult<Option<Uuid>> {
    let one = |ids: Vec<Uuid>| match ids.as_slice() {
        [id] => Some(*id),
        _ => None,
    };
    let by_id: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM assets WHERE org_id = $1 AND external_ids ->> $2 = $3 LIMIT 2",
    )
    .bind(org)
    .bind(SOURCE)
    .bind(device.to_string())
    .fetch_all(&mut *conn)
    .await?;
    if let Some(id) = one(by_id) {
        return Ok(Some(id));
    }
    if let Some(serial) = &o.serial {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM assets WHERE org_id = $1 AND lower(serial_number) = lower($2) LIMIT 2",
        )
        .bind(org)
        .bind(serial)
        .fetch_all(&mut *conn)
        .await?;
        if let Some(id) = one(ids) {
            return Ok(Some(id));
        }
    }
    let macs = identity_macs(o);
    if macs.is_empty() && o.engine_id.is_none() {
        return Ok(None);
    }
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT asset_id FROM cmdb_asset_identifiers \
          WHERE org_id = $1 AND ((kind = 'mac' AND value = ANY ($2)) OR (kind = 'snmp_engine_id' AND value = $3)) \
          LIMIT 2",
    )
    .bind(org)
    .bind(&macs)
    .bind(&o.engine_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(one(ids))
}

/// Links a device that has no asset yet: to the asset it is, or a new one
/// (`auto`), or offers a same-named asset for review.
async fn link_new(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    scan: ScanRef,
    id: Uuid,
    o: &Observed,
    class: &Classification,
    mode: CreateMissing,
) -> DiscoveryResult<Option<Link>> {
    if let Some(asset) = find_asset(conn, scan.org_id, id, o).await? {
        let agent: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM agent_devices WHERE asset_id = $1)")
                .bind(asset)
                .fetch_one(&mut *conn)
                .await?;
        sqlx::query(
            "UPDATE discovered_devices SET asset_id = $2, status = $3, possible_asset_id = NULL WHERE id = $1",
        )
        .bind(id)
        .bind(asset)
        .bind(if agent { "managed" } else { "approved" })
        .execute(&mut *conn)
        .await?;
        update_asset(conn, ctx, scan.org_id, id, asset, o).await?;
        return Ok(Some(Link::Linked));
    }
    if mode == CreateMissing::Auto
        && class.confidence >= AUTO_CONFIDENCE
        && class.type_key != classify::UNKNOWN
        && o.stable()
        && let Some(asset) = create_asset(conn, ctx, scan.org_id, id, o, &class.type_key).await?
    {
        sqlx::query(
            "UPDATE discovered_devices SET asset_id = $2, status = 'approved', possible_asset_id = NULL WHERE id = $1",
        )
        .bind(id)
        .bind(asset)
        .execute(&mut *conn)
        .await?;
        return Ok(Some(Link::Created));
    }
    // A hostname match is only a suggestion: names repeat and change.
    let names: Vec<String> = [o.sys_name().map(str::to_owned), o.hostname.clone()]
        .into_iter()
        .flatten()
        .map(|n| n.split('.').next().unwrap_or_default().to_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    let possible: Option<Uuid> = if names.is_empty() {
        None
    } else {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM assets WHERE org_id = $1 \
                AND (lower(split_part(hostname, '.', 1)) = ANY ($2) OR lower(name) = ANY ($2)) LIMIT 2",
        )
        .bind(scan.org_id)
        .bind(&names)
        .fetch_all(&mut *conn)
        .await?;
        match ids.as_slice() {
            [id] => Some(*id),
            _ => None,
        }
    };
    sqlx::query("UPDATE discovered_devices SET possible_asset_id = $2 WHERE id = $1")
        .bind(id)
        .bind(possible)
        .execute(&mut *conn)
        .await?;
    Ok(None)
}

/// The asset row a device becomes, in a mapping's terms.
pub(crate) fn row(device: Uuid, o: &Observed) -> Map<String, Json> {
    let mut row = Map::new();
    let mut put = |k: &str, v: Option<Json>| {
        if let Some(v) = v {
            row.insert(k.to_owned(), v);
        }
    };
    put("external_id", Some(json!(device.to_string())));
    put("name", Some(json!(o.display_name())));
    put(
        "hostname",
        o.hostname
            .clone()
            .or_else(|| o.sys_name().map(str::to_owned))
            .map(Json::String),
    );
    put("serial_number", o.serial.clone().map(Json::String));
    put(
        "manufacturer",
        o.vendor.as_deref().map(|v| json!(short_vendor(v))),
    );
    put("model", o.model.clone().map(Json::String));
    let ip = o
        .ips
        .iter()
        .find(|i| i.is_ipv4())
        .or_else(|| o.ips.iter().next());
    put("ip_address", ip.map(|i| json!(i.to_string())));
    put(
        "mac_address",
        o.identity_macs().next().map(|m| json!(m.to_string())),
    );
    put("firmware", o.firmware.clone().map(Json::String));
    if let Some(p) = o.snmp().find_map(|s| s.printer.as_ref()) {
        put("page_count", p.page_count.map(|n| json!(n)));
        put("toner_low", p.toner_low.map(Json::Bool));
    }
    if let Some(u) = o.snmp().find_map(|s| s.ups.as_ref()) {
        put("battery_status", u.battery_status.clone().map(Json::String));
        put("runtime_minutes", u.runtime_minutes.map(|n| json!(n)));
        put("load_percent", u.load_percent.map(|n| json!(n)));
    }
    row
}

/// Discovery's rule for an asset type: its own attributes only. It never
/// overwrites what another source (the agent, an RMM) or a person set.
pub(crate) fn rule(type_id: Uuid, type_attributes: &[String]) -> SourceRule {
    let attributes = [
        "ip_address",
        "mac_address",
        "firmware",
        "page_count",
        "toner_low",
        "battery_status",
        "runtime_minutes",
        "load_percent",
    ]
    .into_iter()
    .filter(|k| type_attributes.iter().any(|a| a == k))
    .map(|k| (k.to_owned(), k.to_owned()))
    .collect();
    SourceRule {
        source: SOURCE.to_owned(),
        type_id,
        match_keys: Vec::new(),
        fields: FieldMap {
            name: Some("name".into()),
            serial_number: Some("serial_number".into()),
            hostname: Some("hostname".into()),
            manufacturer: Some("manufacturer".into()),
            model: Some("model".into()),
            external_id: Some("external_id".into()),
            attributes,
        },
        conflict: "manual_wins".into(),
        create_missing: true,
        yields_to: vec!["*".into()],
    }
}

pub(crate) async fn type_of(
    conn: &mut PgConnection,
    sql: &str,
    bind: &str,
) -> DiscoveryResult<Option<(Uuid, Vec<String>)>> {
    let found: Option<(Uuid, sqlx::types::Json<Vec<Json>>)> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(bind)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(found.map(|(id, fields)| {
        (
            id,
            fields
                .iter()
                .filter_map(|f| f.get("key").and_then(Json::as_str).map(str::to_owned))
                .collect(),
        )
    }))
}

/// Merges what the scan saw into the device's asset, and remembers the
/// identifiers that recognise it.
pub(crate) async fn update_asset(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    device: Uuid,
    asset: Uuid,
    o: &Observed,
) -> DiscoveryResult<()> {
    let Some((type_id, keys)) = type_of(
        conn,
        "SELECT t.id, t.fields FROM assets a JOIN cmdb_asset_types t ON t.id = a.type_id WHERE a.id = $1::uuid",
        &asset.to_string(),
    )
    .await?
    else {
        return Ok(());
    };
    mappings::apply_record(conn, ctx, &rule(type_id, &keys), asset, &row(device, o)).await?;
    remember_identifiers(conn, org, asset, &identity_macs(o), o.engine_id.as_deref()).await
}

/// Makes an asset of `type_key` for a device. None if the type is gone.
pub(crate) async fn create_asset(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    device: Uuid,
    o: &Observed,
    type_key: &str,
) -> DiscoveryResult<Option<Uuid>> {
    let Some((type_id, keys)) = type_of(
        conn,
        "SELECT id, fields FROM cmdb_asset_types WHERE key = $1 AND archived_at IS NULL",
        type_key,
    )
    .await?
    else {
        return Ok(None);
    };
    match mappings::create_record(conn, ctx, &rule(type_id, &keys), org, &row(device, o)).await? {
        RecordOutcome::Created(asset) => {
            remember_identifiers(conn, org, asset, &identity_macs(o), o.engine_id.as_deref())
                .await?;
            Ok(Some(asset))
        }
        RecordOutcome::Skipped(why) => Err(DiscoveryError::Invalid(why)),
        _ => Ok(None),
    }
}

/// The MACs and engine ID that recognise the asset. Values another asset
/// already has stay with it.
pub(crate) async fn remember_identifiers(
    conn: &mut PgConnection,
    org: Uuid,
    asset: Uuid,
    macs: &[String],
    engine_id: Option<&str>,
) -> DiscoveryResult<()> {
    let mut values: Vec<(&str, &str)> = macs.iter().map(|m| ("mac", m.as_str())).collect();
    if let Some(e) = engine_id {
        values.push(("snmp_engine_id", e));
    }
    for (kind, value) in values {
        sqlx::query(
            "INSERT INTO cmdb_asset_identifiers (asset_id, org_id, kind, value, source) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (org_id, kind, value) DO UPDATE SET last_seen = now() \
              WHERE cmdb_asset_identifiers.asset_id = EXCLUDED.asset_id",
        )
        .bind(asset)
        .bind(org)
        .bind(kind)
        .bind(value)
        .bind(SOURCE)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}
