//! How devices connect (ADR-158 §6, step 6): `network_links` built from
//! what each scan saw, mirrored into the CMDB as `connects_to`
//! relationships, and read back for the map and the asset card.
//!
//! **Building** ([`links`], pure; [`build`] stores them):
//!
//! - **LLDP and CDP:** a device's neighbour on one of its ports is a link
//!   from that port. The neighbour is found by its chassis MAC, then its
//!   management address, then its name; one nobody knows yet is kept by
//!   its chassis MAC (a "ghost" on the map).
//! - **Forwarding tables:** a MAC a switch learned on a port is a link only
//!   if that port has at most two MACs and isn't an uplink (it has no
//!   LLDP/CDP neighbour that's a bridge, router or access point). A MAC
//!   that qualifies on several switches goes with the port that has the
//!   fewest. Pairs LLDP or CDP already link aren't linked again.
//! - **Resolving MACs:** this scan's devices' own MACs, then the MACs in a
//!   router's ARP table (the address they map to is a device's), then the
//!   organization's known universal MACs.
//! - A reporter's links of one kind that its newest table no longer shows
//!   are dropped; links not seen for [`KEEP_DAYS`] are dropped too.
//!
//! **Mirroring** ([`mirror`]): links between two devices kept as assets
//! (seen within [`MIRROR_DAYS`]) become `connects_to` relationships with
//! `source = huxley_discovery` and `details {fromPort, toPort, vlan, via}`.
//! A pair someone already related by hand is left alone, and people's
//! relationships are never changed. Discovery's own relationships whose
//! links are gone are removed. A pair someone deleted discovery's
//! relationship for is blocked (`cmdb_relationship_blocks`, sc-393) and
//! isn't added again until it's allowed again. What was added and removed
//! goes in the audit log (`discovery.relationships_changed`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::IpAddr;

use huxley_agent_proto::discovery::{Mac, Neighbour, Snmp};
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::Serialize;
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::observe::Observed;
use crate::reconcile::ScanRef;
use crate::{DiscoveryResult, SOURCE, oui};

/// Links not seen for this long are dropped.
pub const KEEP_DAYS: i32 = 30;
/// Links seen within this long are mirrored into the CMDB.
pub const MIRROR_DAYS: i32 = 7;
/// A forwarding-table port with more MACs than this is a trunk or a
/// downstream switch, not one device.
pub const ACCESS_PORT_MACS: usize = 2;
/// Links kept from one scan, at most.
pub const MAX_LINKS: usize = 20_000;
/// Nodes one map shows, at most.
pub const MAX_NODES: i64 = 2000;
/// Changes one audit record lists by name, at most (the counts are whole).
pub const AUDIT_CHANGES: usize = 50;

/// Where a link was seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Via {
    Lldp,
    Cdp,
    Fdb,
    /// A controller's API said so (an import from a vendor's controller),
    /// whichever of LLDP, CDP or a forwarding table it was given as.
    Api,
}

impl Via {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lldp => "lldp",
            Self::Cdp => "cdp",
            Self::Fdb => "fdb",
            Self::Api => "api",
        }
    }
}

/// One link a scan shows: device `a`'s port to device `b` (or to a MAC no
/// device has yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub a: Uuid,
    pub a_port: Option<String>,
    pub b: Option<Uuid>,
    pub b_mac: Option<Mac>,
    pub b_port: Option<String>,
    pub via: Via,
    pub vlan: Option<u16>,
}

/// Where MACs, addresses and names point, for one scan.
#[derive(Debug, Default)]
pub struct Directory {
    macs: HashMap<Mac, Uuid>,
    ips: HashMap<IpAddr, Uuid>,
    /// Names (lower case, and their first label); `None` when two devices
    /// share one.
    names: HashMap<String, Option<Uuid>>,
}

impl Directory {
    /// From a scan's devices, and the organization's `known` universal MACs
    /// (which this scan's own MACs take precedence over).
    pub fn new(seen: &[(Uuid, &Observed)], known: &HashMap<Mac, Uuid>) -> Self {
        let mut d = Self {
            macs: known.clone(),
            ..Self::default()
        };
        for (id, o) in seen {
            for m in &o.macs {
                d.macs.insert(m.mac, *id);
            }
            for ip in &o.ips {
                d.ips.insert(*ip, *id);
            }
            for name in [o.sys_name(), o.hostname.as_deref()].into_iter().flatten() {
                d.name_is(name, *id);
            }
        }
        // A router's ARP table: MACs of the addresses this scan saw.
        for (_, o) in seen {
            for e in o.snmp().flat_map(|s| s.arp.iter()) {
                if let (Ok(mac), Ok(ip)) = (e.mac.parse::<Mac>(), e.ip.parse::<IpAddr>())
                    && let Some(id) = d.ips.get(&ip).copied()
                {
                    d.macs.entry(mac).or_insert(id);
                }
            }
        }
        d
    }

    fn name_is(&mut self, name: &str, id: Uuid) {
        let full = name.trim().trim_end_matches('.').to_ascii_lowercase();
        if full.is_empty() {
            return;
        }
        let short = full.split('.').next().unwrap_or_default().to_owned();
        for key in [full, short] {
            let slot = self.names.entry(key).or_insert(Some(id));
            if *slot != Some(id) {
                *slot = None;
            }
        }
    }

    pub fn mac(&self, mac: Mac) -> Option<Uuid> {
        self.macs.get(&mac).copied()
    }

    fn ip(&self, text: &str) -> Option<Uuid> {
        self.ips.get(&text.parse().ok()?).copied()
    }

    fn name(&self, text: &str) -> Option<Uuid> {
        let full = text.trim().trim_end_matches('.').to_ascii_lowercase();
        self.names
            .get(&full)
            .or_else(|| self.names.get(full.split('.').next()?))
            .copied()
            .flatten()
    }
}

/// The port a neighbour is on: its port ID, unless that's only a MAC (as
/// hosts send it), then its description.
fn neighbour_port(n: &Neighbour) -> Option<String> {
    let id = n
        .port_id
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    let descr = n
        .port_descr
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    match id {
        Some(p) if p.parse::<Mac>().is_err() => Some(p.to_owned()),
        _ => descr.map(str::to_owned),
    }
}

/// A neighbour that carries traffic for others: what's behind its port is
/// more than one device.
fn infrastructure(n: &Neighbour) -> bool {
    n.caps.is_empty()
        || n.caps
            .iter()
            .any(|c| matches!(c.as_str(), "bridge" | "router" | "wlan_ap" | "repeater"))
}

fn port_text(p: Option<&String>) -> Option<String> {
    p.map(|p| p.trim().chars().take(200).collect::<String>())
        .filter(|p| !p.is_empty())
}

/// A MAC on a switch's access port, before the fewest-MACs choice.
struct Candidate {
    a: Uuid,
    port: String,
    macs_on_port: usize,
    vlan: Option<u16>,
}

/// The links a scan's devices show, and which devices reported which kind
/// (so their older links of that kind can go).
#[allow(clippy::too_many_lines)] // LLDP/CDP, then the forwarding tables
pub fn links(seen: &[(Uuid, &Observed)], dir: &Directory) -> (Vec<Link>, BTreeSet<(Uuid, Via)>) {
    let mut out: Vec<Link> = Vec::new();
    let mut reporters = BTreeSet::new();
    let mut neighboured: HashSet<(Uuid, Uuid)> = HashSet::new();

    for (a, o) in seen {
        for s in o.snmp() {
            for (via, list) in [(Via::Lldp, &s.lldp), (Via::Cdp, &s.cdp)] {
                if !list.is_empty() {
                    reporters.insert((*a, via));
                }
                for n in list {
                    let chassis = n.chassis_id.as_deref().and_then(|c| c.parse::<Mac>().ok());
                    let b = chassis
                        .and_then(|m| dir.mac(m))
                        .or_else(|| n.mgmt_ip.as_deref().and_then(|ip| dir.ip(ip)))
                        .or_else(|| n.sys_name.as_deref().and_then(|s| dir.name(s)))
                        .or_else(|| {
                            // CDP's device ID is the neighbour's name.
                            (via == Via::Cdp)
                                .then(|| n.chassis_id.as_deref().and_then(|c| dir.name(c)))
                                .flatten()
                        });
                    if b == Some(*a) || (b.is_none() && chassis.is_none()) {
                        continue;
                    }
                    if let Some(b) = b {
                        neighboured.insert((*a, b));
                        neighboured.insert((b, *a));
                    }
                    out.push(Link {
                        a: *a,
                        a_port: port_text(n.local_port.as_ref()),
                        b,
                        b_mac: chassis.filter(|m| m.is_identity()),
                        b_port: neighbour_port(n).map(|p| p.chars().take(200).collect()),
                        via,
                        vlan: None,
                    });
                }
            }
        }
    }

    // Forwarding tables: per switch and port, the MACs learned there.
    let mut by_mac: BTreeMap<Mac, Vec<Candidate>> = BTreeMap::new();
    for (a, o) in seen {
        let own: HashSet<Mac> = o.macs.iter().map(|m| m.mac).collect();
        let tables: Vec<&Snmp> = o.snmp().collect();
        let uplinks: HashSet<String> = tables
            .iter()
            .flat_map(|s| s.lldp.iter().chain(s.cdp.iter()))
            .filter(|n| infrastructure(n))
            .filter_map(|n| port_text(n.local_port.as_ref()))
            .collect();
        let mut ports: BTreeMap<String, BTreeMap<Mac, Option<u16>>> = BTreeMap::new();
        for s in tables {
            if !s.fdb.is_empty() {
                reporters.insert((*a, Via::Fdb));
            }
            for e in &s.fdb {
                let (Ok(mac), Some(port)) = (e.mac.parse::<Mac>(), port_text(e.port.as_ref()))
                else {
                    continue;
                };
                if mac.is_multicast() || mac.0 == [0; 6] || own.contains(&mac) {
                    continue;
                }
                ports.entry(port).or_default().entry(mac).or_insert(e.vlan);
            }
        }
        for (port, macs) in ports {
            if uplinks.contains(&port) || macs.len() > ACCESS_PORT_MACS {
                continue;
            }
            let n = macs.len();
            for (mac, vlan) in macs {
                by_mac.entry(mac).or_default().push(Candidate {
                    a: *a,
                    port: port.clone(),
                    macs_on_port: n,
                    vlan,
                });
            }
        }
    }
    for (mac, candidates) in by_mac {
        let fewest = candidates.iter().map(|c| c.macs_on_port).min().unwrap_or(0);
        let b = dir.mac(mac);
        for c in candidates.into_iter().filter(|c| c.macs_on_port == fewest) {
            if b == Some(c.a) || b.is_some_and(|b| neighboured.contains(&(c.a, b))) {
                continue;
            }
            out.push(Link {
                a: c.a,
                a_port: Some(c.port),
                b,
                b_mac: Some(mac),
                b_port: None,
                via: Via::Fdb,
                vlan: c.vlan,
            });
        }
    }

    // One of each.
    let mut keys = HashSet::new();
    out.retain(|l| {
        keys.insert((
            l.a,
            l.a_port.clone(),
            l.b,
            if l.b.is_some() { None } else { l.b_mac },
            l.via,
        ))
    });
    out.truncate(MAX_LINKS);
    (out, reporters)
}

/// An import's links (sc-408): a vendor's API reported them, so they're
/// `api` links, each once, and its reporters' older `api` links can go.
pub fn as_api(
    links: Vec<Link>,
    reporters: BTreeSet<(Uuid, Via)>,
) -> (Vec<Link>, BTreeSet<(Uuid, Via)>) {
    let mut keys = HashSet::new();
    let links = links
        .into_iter()
        .map(|l| Link { via: Via::Api, ..l })
        .filter(|l| {
            keys.insert((
                l.a,
                l.a_port.clone(),
                l.b,
                if l.b.is_some() { None } else { l.b_mac },
            ))
        })
        .collect();
    let reporters = reporters.into_iter().map(|(a, _)| (a, Via::Api)).collect();
    (links, reporters)
}

/// Whether a scan is an import (`core.discovery.ingest`), not a
/// collector's.
async fn imported(conn: &mut PgConnection, scan: Uuid) -> DiscoveryResult<bool> {
    let source: Option<String> =
        sqlx::query_scalar("SELECT source FROM discovery_scans WHERE id = $1")
            .bind(scan)
            .fetch_optional(conn)
            .await?;
    Ok(source.is_some_and(|s| s != "agent"))
}

/// Stores what a reconciled scan shows of the topology, then mirrors it.
/// Returns the links seen.
pub async fn build(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    scan: ScanRef,
    seen: &[(Uuid, Observed)],
) -> DiscoveryResult<usize> {
    let refs: Vec<(Uuid, &Observed)> = seen.iter().map(|(id, o)| (*id, o)).collect();
    // The organization's devices for MACs this scan learned elsewhere.
    let wanted: Vec<String> = refs
        .iter()
        .flat_map(|(_, o)| o.snmp())
        .flat_map(|s| {
            s.fdb.iter().map(|e| e.mac.clone()).chain(
                s.lldp
                    .iter()
                    .chain(&s.cdp)
                    .filter_map(|n| n.chassis_id.clone()),
            )
        })
        .filter_map(|m| m.parse::<Mac>().ok())
        .filter(|m| m.is_identity())
        .map(|m| m.to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut known = HashMap::new();
    if !wanted.is_empty() {
        let rows: Vec<(String, Uuid)> = sqlx::query_as(
            "SELECT mac::text, device_id FROM discovered_device_macs \
              WHERE org_id = $1 AND universal AND mac = ANY ($2::text[]::macaddr[])",
        )
        .bind(scan.org_id)
        .bind(&wanted)
        .fetch_all(&mut *conn)
        .await?;
        for (mac, id) in rows {
            if let Ok(mac) = mac.parse::<Mac>() {
                known.insert(mac, id);
            }
        }
    }
    let dir = Directory::new(&refs, &known);
    let (mut found, mut reporters) = links(&refs, &dir);
    // An import's links came from a vendor's API, not a collector's own
    // view of the network.
    if imported(&mut *conn, scan.id).await? {
        (found, reporters) = as_api(found, reporters);
    }
    for l in &found {
        let b_mac = l.b_mac.map(|m| m.to_string());
        let vlan = l.vlan.map(i32::from);
        let updated: Option<Uuid> = sqlx::query_scalar(
            "UPDATE network_links SET last_seen = now(), b_port = $6, vlan = $7, b_mac = coalesce($5::macaddr, b_mac), \
                    site_id = coalesce($8, site_id) \
              WHERE org_id = $1 AND a_device = $2 AND via = $3 AND a_port IS NOT DISTINCT FROM $4 \
                AND (CASE WHEN $9::uuid IS NULL THEN b_device IS NULL AND b_mac = $5::macaddr ELSE b_device = $9 END) \
              RETURNING id",
        )
        .bind(scan.org_id)
        .bind(l.a)
        .bind(l.via.as_str())
        .bind(&l.a_port)
        .bind(&b_mac)
        .bind(&l.b_port)
        .bind(vlan)
        .bind(scan.site_id)
        .bind(l.b)
        .fetch_optional(&mut *conn)
        .await?;
        if updated.is_none() {
            sqlx::query(
                "INSERT INTO network_links (id, org_id, site_id, a_device, a_port, b_device, b_mac, b_port, via, vlan) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7::macaddr, $8, $9, $10)",
            )
            .bind(huxley_core::new_id())
            .bind(scan.org_id)
            .bind(scan.site_id)
            .bind(l.a)
            .bind(&l.a_port)
            .bind(l.b)
            .bind(&b_mac)
            .bind(&l.b_port)
            .bind(l.via.as_str())
            .bind(vlan)
            .execute(&mut *conn)
            .await?;
        }
    }
    // What a reporter's newest table no longer shows is gone. (Every
    // statement in this transaction sees the same now().)
    for (device, via) in &reporters {
        sqlx::query(
            "DELETE FROM network_links WHERE a_device = $1 AND via = $2 AND last_seen < now()",
        )
        .bind(device)
        .bind(via.as_str())
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query(
        "DELETE FROM network_links WHERE org_id = $1 AND last_seen < now() - make_interval(days => $2)",
    )
    .bind(scan.org_id)
    .bind(KEEP_DAYS)
    .execute(&mut *conn)
    .await?;
    mirror(conn, ctx, scan.org_id, Some(("discovery_scan", scan.id))).await?;
    Ok(found.len())
}

#[derive(sqlx::FromRow)]
struct AssetLink {
    a_asset: Uuid,
    b_asset: Uuid,
    a_port: Option<String>,
    b_port: Option<String>,
    vlan: Option<i32>,
    via: String,
    last_seen: OffsetDateTime,
}

const fn via_rank(via: &str) -> u8 {
    match via.as_bytes() {
        b"lldp" => 0,
        b"cdp" => 1,
        b"api" => 2,
        _ => 3,
    }
}

/// What a mirror changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mirrored {
    /// Discovery's relationships now.
    pub kept: usize,
    /// Pairs related, `(from, to)`.
    pub added: Vec<(Uuid, Uuid)>,
    /// Pairs no longer related, `(from, to)`.
    pub removed: Vec<(Uuid, Uuid)>,
    /// Linked pairs left out because someone removed their relationship.
    pub blocked: usize,
}

/// Mirrors an organization's links between assets into
/// `cmdb_relationships` (`connects_to`, `source = huxley_discovery`),
/// leaving out blocked pairs, and audits what it added and removed (as
/// `ctx`, about `target`: the scan or device that caused it).
#[allow(clippy::too_many_lines)] // links to pairs, then each pair, then the audit
pub async fn mirror(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    target: Option<(&str, Uuid)>,
) -> DiscoveryResult<Mirrored> {
    let rows: Vec<AssetLink> = sqlx::query_as(
        "SELECT da.asset_id AS a_asset, db.asset_id AS b_asset, l.a_port, l.b_port, l.vlan, l.via, l.last_seen \
           FROM network_links l \
           JOIN discovered_devices da ON da.id = l.a_device \
           JOIN discovered_devices db ON db.id = l.b_device \
          WHERE l.org_id = $1 AND da.asset_id IS NOT NULL AND db.asset_id IS NOT NULL \
            AND da.asset_id <> db.asset_id AND da.status <> 'ignored' AND db.status <> 'ignored' \
            AND l.last_seen > now() - make_interval(days => $2)",
    )
    .bind(org)
    .bind(MIRROR_DAYS)
    .fetch_all(&mut *conn)
    .await?;
    // Each pair once, whichever way round it was seen.
    let mut pairs: BTreeMap<(Uuid, Uuid), Vec<AssetLink>> = BTreeMap::new();
    for r in rows {
        let key = (r.a_asset.min(r.b_asset), r.a_asset.max(r.b_asset));
        pairs.entry(key).or_default().push(r);
    }
    let existing: Vec<(Uuid, Uuid, Uuid, Option<String>)> = sqlx::query_as(
        "SELECT id, from_id, to_id, source FROM cmdb_relationships WHERE org_id = $1 AND kind = 'connects_to'",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    let blocks: HashSet<(Uuid, Uuid)> = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT a_id, b_id FROM cmdb_relationship_blocks WHERE org_id = $1 AND kind = 'connects_to' AND source = $2",
    )
    .bind(org)
    .bind(SOURCE)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect();
    let mut out = Mirrored::default();
    let mut kept: Vec<Uuid> = Vec::new();
    for (pair, mut links) in pairs {
        if blocks.contains(&pair) {
            out.blocked += 1;
            continue;
        }
        links.sort_by(|x, y| {
            via_rank(&x.via)
                .cmp(&via_rank(&y.via))
                .then(y.last_seen.cmp(&x.last_seen))
        });
        let best = &links[0];
        let (from, to) = (best.a_asset, best.b_asset);
        // The far end's port: from this link, or the one seen the other way.
        let to_port = best.b_port.clone().or_else(|| {
            links
                .iter()
                .find(|l| l.a_asset == to)
                .and_then(|l| l.a_port.clone())
        });
        let last_seen = links
            .iter()
            .map(|l| l.last_seen)
            .max()
            .unwrap_or(best.last_seen);
        let details = json!({
            "fromPort": best.a_port, "toPort": to_port, "vlan": best.vlan, "via": best.via,
        });
        let same = existing
            .iter()
            .find(|(_, f, t, _)| (*f == from && *t == to) || (*f == to && *t == from));
        match same {
            Some((id, _, _, Some(source))) if source == SOURCE => {
                sqlx::query(
                    "UPDATE cmdb_relationships SET details = $2, last_seen = $3 WHERE id = $1",
                )
                .bind(id)
                .bind(&details)
                .bind(last_seen)
                .execute(&mut *conn)
                .await?;
                kept.push(*id);
            }
            // Someone related them by hand, or another source did: theirs
            // stays as it is.
            Some(_) => {}
            None => {
                let id = huxley_core::new_id();
                let added = sqlx::query(
                    "INSERT INTO cmdb_relationships (id, org_id, from_id, to_id, kind, source, details, last_seen) \
                     VALUES ($1, $2, $3, $4, 'connects_to', $5, $6, $7) ON CONFLICT (from_id, to_id, kind) DO NOTHING",
                )
                .bind(id)
                .bind(org)
                .bind(from)
                .bind(to)
                .bind(SOURCE)
                .bind(&details)
                .bind(last_seen)
                .execute(&mut *conn)
                .await?
                .rows_affected();
                if added > 0 {
                    kept.push(id);
                    out.added.push((from, to));
                }
            }
        }
    }
    out.removed = sqlx::query_as(
        "DELETE FROM cmdb_relationships WHERE org_id = $1 AND kind = 'connects_to' AND source = $2 AND id <> ALL ($3) \
         RETURNING from_id, to_id",
    )
    .bind(org)
    .bind(SOURCE)
    .bind(&kept)
    .fetch_all(&mut *conn)
    .await?;
    out.kept = kept.len();
    if !out.added.is_empty() || !out.removed.is_empty() {
        audit_changes(conn, ctx, org, target, &out).await?;
    }
    Ok(out)
}

/// One audit record for a mirror's changes: the counts, and the first
/// [`AUDIT_CHANGES`] pairs by name.
async fn audit_changes(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    target: Option<(&str, Uuid)>,
    out: &Mirrored,
) -> DiscoveryResult<()> {
    let listed: Vec<(&str, Uuid, Uuid)> = out
        .added
        .iter()
        .map(|(f, t)| ("added", *f, *t))
        .chain(out.removed.iter().map(|(f, t)| ("removed", *f, *t)))
        .take(AUDIT_CHANGES)
        .collect();
    let ids: Vec<Uuid> = listed.iter().flat_map(|(_, f, t)| [*f, *t]).collect();
    let names: HashMap<Uuid, String> =
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM assets WHERE id = ANY ($1)")
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .collect();
    let changes: Vec<serde_json::Value> = listed
        .iter()
        .map(|(change, from, to)| {
            json!({
                "change": change, "kind": "connects_to",
                "fromId": from, "fromName": names.get(from), "toId": to, "toName": names.get(to),
            })
        })
        .collect();
    let mut record = AuditRecord::new("discovery.relationships_changed")
        .org(org)
        .details(json!({
            "added": out.added.len(),
            "removed": out.removed.len(),
            "blocked": out.blocked,
            "changes": changes,
            "truncated": out.added.len() + out.removed.len() > AUDIT_CHANGES,
        }));
    if let Some((kind, id)) = target {
        record = record.target(kind, id);
    }
    audit::record(conn, ctx, record).await?;
    Ok(())
}

/// A device on the map, or a MAC no device has yet (a ghost).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryTopologyNode)]
pub struct Node {
    /// The device's id, or `mac:<mac>` for a ghost.
    pub id: String,
    pub device_id: Option<Uuid>,
    pub asset_id: Option<Uuid>,
    pub name: String,
    /// The asset's type when it's kept as one, else the suggested type
    /// (`unknown_device` for a ghost).
    pub type_key: String,
    pub type_name: Option<String>,
    /// `new`, `approved`, `ignored`, `managed`, or `ghost`.
    pub status: String,
    pub ip: Option<String>,
    pub mac: Option<String>,
    pub vendor: Option<String>,
}

/// A link on the map: `source`'s port to `target`.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryTopologyLink)]
pub struct MapLink {
    pub id: Uuid,
    pub source: String,
    pub target: String,
    pub source_port: Option<String>,
    pub target_port: Option<String>,
    pub vlan: Option<i32>,
    /// `lldp`, `cdp`, `fdb` or `api` (a controller's API said so).
    pub via: String,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen: OffsetDateTime,
    /// Someone removed this pair's CMDB relationship, so discovery doesn't
    /// add it back (see [`Topology::blocked`]).
    pub blocked: bool,
}

/// A site that has discovered devices.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryTopologySite)]
pub struct Site {
    pub id: Uuid,
    pub name: String,
}

/// An organization's (or one site's) map.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryTopology)]
pub struct Topology {
    pub nodes: Vec<Node>,
    pub links: Vec<MapLink>,
    /// The organization's sites with devices, to pick from.
    pub sites: Vec<Site>,
    /// More devices than the map shows.
    pub truncated: bool,
    /// Pairs whose discovery relationship someone removed: discovery
    /// leaves them out of the CMDB until they're allowed again (the whole
    /// organization's, newest first).
    pub blocked: Vec<huxley_cmdb::relationships::Block>,
}

#[derive(sqlx::FromRow)]
struct NodeRow {
    id: Uuid,
    asset_id: Option<Uuid>,
    name: String,
    type_key: String,
    type_name: Option<String>,
    status: String,
    ip: Option<String>,
    mac: Option<String>,
    vendor: Option<String>,
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    id: Uuid,
    a_device: Uuid,
    a_port: Option<String>,
    b_device: Option<Uuid>,
    b_mac: Option<String>,
    b_port: Option<String>,
    vlan: Option<i32>,
    via: String,
    last_seen: OffsetDateTime,
}

/// The map of an organization, or one of its sites: devices that aren't
/// ignored (most recently seen first, at most [`MAX_NODES`]), the links
/// between them seen within [`KEEP_DAYS`], and ghosts for MACs no device
/// has. In the caller's scope.
#[allow(clippy::too_many_lines)] // devices, links and ghosts, then sites
pub async fn map(
    conn: &mut PgConnection,
    org: Uuid,
    site: Option<Uuid>,
) -> DiscoveryResult<Topology> {
    let rows: Vec<NodeRow> = sqlx::query_as(
        "SELECT d.id, d.asset_id, coalesce(a.name, d.display_name) AS name, \
                coalesce(at.key, d.suggested_type) AS type_key, coalesce(at.name, st.name) AS type_name, \
                d.status, host(d.ips[1]) AS ip, d.primary_mac::text AS mac, d.vendor \
           FROM discovered_devices d \
           LEFT JOIN assets a ON a.id = d.asset_id \
           LEFT JOIN cmdb_asset_types at ON at.id = a.type_id \
           LEFT JOIN cmdb_asset_types st ON st.key = d.suggested_type \
          WHERE d.org_id = $1 AND ($2::uuid IS NULL OR d.site_id = $2) AND d.status <> 'ignored' \
          ORDER BY d.last_seen DESC, d.id LIMIT $3",
    )
    .bind(org)
    .bind(site)
    .bind(MAX_NODES + 1)
    .fetch_all(&mut *conn)
    .await?;
    let truncated = rows.len() > usize::try_from(MAX_NODES).unwrap_or(usize::MAX);
    let mut nodes: Vec<Node> = rows
        .into_iter()
        .take(usize::try_from(MAX_NODES).unwrap_or(usize::MAX))
        .map(|r| Node {
            id: r.id.to_string(),
            device_id: Some(r.id),
            asset_id: r.asset_id,
            name: r.name,
            type_key: r.type_key,
            type_name: r.type_name,
            status: r.status,
            ip: r.ip,
            mac: r.mac,
            vendor: r.vendor,
        })
        .collect();
    let shown: HashSet<Uuid> = nodes.iter().filter_map(|n| n.device_id).collect();
    let ids: Vec<Uuid> = shown.iter().copied().collect();
    let rows: Vec<LinkRow> = sqlx::query_as(
        "SELECT id, a_device, a_port, b_device, b_mac::text AS b_mac, b_port, vlan, via, last_seen \
           FROM network_links \
          WHERE org_id = $1 AND a_device = ANY ($2) AND (b_device IS NULL OR b_device = ANY ($2)) \
            AND last_seen > now() - make_interval(days => $3) \
          ORDER BY a_device, a_port NULLS LAST, id",
    )
    .bind(org)
    .bind(&ids)
    .bind(KEEP_DAYS)
    .fetch_all(&mut *conn)
    .await?;
    let mut ghosts: BTreeMap<String, Node> = BTreeMap::new();
    let mut links: Vec<MapLink> = rows
        .into_iter()
        .filter_map(|r| {
            let target = match (r.b_device, &r.b_mac) {
                (Some(b), _) => b.to_string(),
                (None, Some(mac)) => {
                    let id = format!("mac:{mac}");
                    ghosts.entry(id.clone()).or_insert_with(|| {
                        let vendor = mac
                            .parse::<Mac>()
                            .ok()
                            .and_then(oui::vendor)
                            .map(str::to_owned);
                        Node {
                            id: id.clone(),
                            device_id: None,
                            asset_id: None,
                            name: mac.clone(),
                            type_key: "unknown_device".into(),
                            type_name: None,
                            status: "ghost".into(),
                            ip: None,
                            mac: Some(mac.clone()),
                            vendor,
                        }
                    });
                    id
                }
                (None, None) => return None,
            };
            Some(MapLink {
                id: r.id,
                source: r.a_device.to_string(),
                target,
                source_port: r.a_port,
                target_port: r.b_port,
                vlan: r.vlan,
                via: r.via,
                last_seen: r.last_seen,
                blocked: false,
            })
        })
        .collect();
    nodes.extend(ghosts.into_values());
    let blocked = huxley_cmdb::relationships::blocks(&mut *conn, org, SOURCE).await?;
    let pairs: HashSet<(Uuid, Uuid)> = blocked
        .iter()
        .filter(|b| b.kind == "connects_to")
        .map(|b| (b.a_id, b.b_id))
        .collect();
    let assets: HashMap<&str, Uuid> = nodes
        .iter()
        .filter_map(|n| Some((n.id.as_str(), n.asset_id?)))
        .collect();
    for l in &mut links {
        if let (Some(a), Some(b)) = (assets.get(l.source.as_str()), assets.get(l.target.as_str())) {
            l.blocked = pairs.contains(&((*a).min(*b), (*a).max(*b)));
        }
    }
    let sites: Vec<Site> = sqlx::query_as(
        "SELECT DISTINCT s.id, s.name FROM discovered_devices d JOIN crm_sites s ON s.id = d.site_id \
          WHERE d.org_id = $1 ORDER BY s.name, s.id",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Topology {
        nodes,
        links,
        sites,
        truncated,
        blocked,
    })
}

/// One of an asset's connections, for its Network card.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryConnection)]
pub struct Connection {
    /// The device at the other end (none: a MAC no device has yet).
    pub device_id: Option<Uuid>,
    pub asset_id: Option<Uuid>,
    /// Its name, or the MAC.
    pub name: String,
    /// This device's port.
    pub local_port: Option<String>,
    /// The other end's port.
    pub remote_port: Option<String>,
    pub vlan: Option<i32>,
    /// `lldp`, `cdp`, `fdb` or `api` (a controller's API said so).
    pub via: String,
    #[serde(with = "time::serde::rfc3339")]
    pub last_seen: OffsetDateTime,
}

/// What the devices kept as `asset` connect to, either way round (each far
/// end once), seen within [`KEEP_DAYS`]. In the caller's scope.
pub async fn connections(conn: &mut PgConnection, asset: Uuid) -> DiscoveryResult<Vec<Connection>> {
    let all: Vec<Connection> = sqlx::query_as(
        "WITH mine AS (SELECT id FROM discovered_devices WHERE asset_id = $1), \
              ends AS ( \
                SELECT l.b_device AS device_id, l.b_mac::text AS mac, l.a_port AS local_port, \
                       l.b_port AS remote_port, l.vlan, l.via, l.last_seen \
                  FROM network_links l WHERE l.a_device IN (SELECT id FROM mine) \
                UNION ALL \
                SELECT l.a_device, NULL, l.b_port, l.a_port, l.vlan, l.via, l.last_seen \
                  FROM network_links l WHERE l.b_device IN (SELECT id FROM mine)) \
         SELECT e.device_id, d.asset_id, coalesce(a.name, d.display_name, e.mac, '') AS name, \
                e.local_port, e.remote_port, e.vlan, e.via, e.last_seen \
           FROM ends e LEFT JOIN discovered_devices d ON d.id = e.device_id \
           LEFT JOIN assets a ON a.id = d.asset_id \
          WHERE e.last_seen > now() - make_interval(days => $2) \
            AND (e.device_id IS NULL OR e.device_id NOT IN (SELECT id FROM mine)) \
          ORDER BY e.local_port NULLS LAST, name LIMIT 500",
    )
    .bind(asset)
    .bind(KEEP_DAYS)
    .fetch_all(conn)
    .await?;
    // A link LLDP shows from both ends is one connection.
    let mut seen = HashSet::new();
    Ok(all
        .into_iter()
        .filter(|c| c.device_id.is_none_or(|d| seen.insert(d)))
        .collect())
}

#[cfg(test)]
mod tests {
    use huxley_agent_proto::discovery::{FdbEntry, Host, MacVia};

    use super::*;
    use crate::observe::DeviceMac;

    #[test]
    fn an_imports_links_are_api_links_each_once() {
        let (sw, ap) = (Uuid::now_v7(), Uuid::now_v7());
        let link = |via| Link {
            a: sw,
            a_port: Some("24".into()),
            b: Some(ap),
            b_mac: None,
            b_port: None,
            via,
            vlan: None,
        };
        let reporters = BTreeSet::from([(sw, Via::Lldp), (sw, Via::Cdp), (sw, Via::Fdb)]);
        let (links, reporters) = as_api(vec![link(Via::Lldp), link(Via::Cdp)], reporters);
        assert_eq!(links, vec![link(Via::Api)]);
        assert_eq!(reporters, BTreeSet::from([(sw, Via::Api)]));
    }

    fn mac(s: &str) -> Mac {
        s.parse().unwrap()
    }

    fn device(ip: &str, macs: &[&str], snmp: Option<Snmp>) -> Observed {
        Observed {
            ips: [ip.parse().unwrap()].into(),
            macs: macs
                .iter()
                .map(|m| DeviceMac {
                    mac: mac(m),
                    via: MacVia::Neighbour,
                })
                .collect(),
            hosts: vec![Host {
                ip: ip.into(),
                snmp,
                ..Host::default()
            }],
            ..Observed::default()
        }
    }

    fn fdb(entries: &[(&str, &str)]) -> Vec<FdbEntry> {
        entries
            .iter()
            .map(|(m, p)| FdbEntry {
                mac: (*m).into(),
                port: Some((*p).into()),
                vlan: Some(20),
            })
            .collect()
    }

    fn lldp(local: &str, chassis: &str, port: &str, caps: &[&str]) -> Neighbour {
        Neighbour {
            local_port: Some(local.into()),
            chassis_id: Some(chassis.into()),
            port_id: Some(port.into()),
            caps: caps.iter().map(|c| (*c).to_owned()).collect(),
            ..Neighbour::default()
        }
    }

    /// A core switch with an access switch on Gi1/0/48 (LLDP both ways), a
    /// PC and a phone on the access switch's ports, a trunk with many MACs,
    /// and a printer nobody has found yet.
    #[test]
    #[allow(clippy::too_many_lines)] // the network, then what it shows
    fn links_from_lldp_and_forwarding_tables() {
        let (core, access, pc, phone, router) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let core_d = device(
            "10.0.0.2",
            &["00:1b:2c:00:00:02"],
            Some(Snmp {
                lldp: vec![lldp(
                    "Gi1/0/48",
                    "00:1b:2c:00:00:03",
                    "Gi1/0/1",
                    &["bridge"],
                )],
                fdb: fdb(&[
                    // Everything behind the access switch, on the uplink.
                    ("00:1b:2c:00:00:03", "Gi1/0/48"),
                    ("00:50:56:00:00:10", "Gi1/0/48"),
                    ("00:50:56:00:00:11", "Gi1/0/48"),
                    // The router on an access port of its own.
                    ("00:1b:2c:00:00:01", "Gi1/0/1"),
                ]),
                ..Snmp::default()
            }),
        );
        let access_d = device(
            "10.0.0.3",
            &["00:1b:2c:00:00:03"],
            Some(Snmp {
                lldp: vec![
                    lldp(
                        "Gi1/0/1",
                        "00:1b:2c:00:00:02",
                        "Gi1/0/48",
                        &["bridge", "router"],
                    ),
                    // A phone (LLDP-MED): not an uplink.
                    lldp(
                        "Gi1/0/5",
                        "00:50:56:00:00:11",
                        "00:50:56:00:00:11",
                        &["telephone"],
                    ),
                ],
                fdb: fdb(&[
                    ("00:1b:2c:00:00:02", "Gi1/0/1"),
                    ("00:50:56:00:00:10", "Gi1/0/5"),
                    ("00:50:56:00:00:11", "Gi1/0/5"),
                    // A printer no device has (yet): a ghost.
                    ("00:80:77:00:00:99", "Gi1/0/9"),
                    // A trunk: too many MACs to say anything.
                    ("00:aa:00:00:00:01", "Gi1/0/24"),
                    ("00:aa:00:00:00:02", "Gi1/0/24"),
                    ("00:aa:00:00:00:03", "Gi1/0/24"),
                ]),
                ..Snmp::default()
            }),
        );
        let pc_d = device("10.0.0.10", &["00:50:56:00:00:10"], None);
        let phone_d = device("10.0.0.11", &["00:50:56:00:00:11"], None);
        let router_d = device("10.0.0.1", &["00:1b:2c:00:00:01"], None);
        let seen = [
            (core, &core_d),
            (access, &access_d),
            (pc, &pc_d),
            (phone, &phone_d),
            (router, &router_d),
        ];
        let dir = Directory::new(&seen, &HashMap::new());
        let (links, reporters) = links(&seen, &dir);
        let find = |a: Uuid, b: Option<Uuid>, via: Via| {
            links
                .iter()
                .filter(|l| l.a == a && l.b == b && l.via == via)
                .collect::<Vec<_>>()
        };
        // LLDP, both ways.
        let up = find(core, Some(access), Via::Lldp);
        assert_eq!(up.len(), 1);
        assert_eq!(
            (up[0].a_port.as_deref(), up[0].b_port.as_deref()),
            (Some("Gi1/0/48"), Some("Gi1/0/1"))
        );
        assert_eq!(find(access, Some(core), Via::Lldp).len(), 1);
        // The phone over LLDP-MED; its MAC as a port ID gives no port.
        let ph = find(access, Some(phone), Via::Lldp);
        assert_eq!(ph[0].b_port, None);
        // The PC behind the phone, by the forwarding table; the phone isn't
        // linked again, and the core's uplink says nothing about either.
        let p = find(access, Some(pc), Via::Fdb);
        assert_eq!(p.len(), 1);
        assert_eq!(
            (p[0].a_port.as_deref(), p[0].vlan),
            (Some("Gi1/0/5"), Some(20))
        );
        assert_eq!(find(access, Some(phone), Via::Fdb), Vec::<&Link>::new());
        assert_eq!(find(core, Some(pc), Via::Fdb), Vec::<&Link>::new());
        // The router on the core's access port.
        assert_eq!(find(core, Some(router), Via::Fdb).len(), 1);
        // The printer as a ghost; nothing from the trunk.
        let ghost = find(access, None, Via::Fdb);
        assert_eq!(ghost.len(), 1);
        assert_eq!(ghost[0].b_mac, Some(mac("00:80:77:00:00:99")));
        assert!(
            !links
                .iter()
                .any(|l| l.a_port.as_deref() == Some("Gi1/0/24"))
        );
        // No switch is linked to itself or twice to the same far end over LLDP.
        assert!(!links.iter().any(|l| l.b == Some(l.a)));
        assert!(reporters.contains(&(access, Via::Fdb)));
        assert!(reporters.contains(&(core, Via::Lldp)));
        assert!(!reporters.contains(&(pc, Via::Fdb)));
    }

    /// MACs resolve through a router's ARP table and the organization's
    /// known MACs; names resolve CDP neighbours; a MAC on two access ports
    /// goes with the one that has fewer.
    #[test]
    fn resolving_and_the_fewest_macs() {
        let (sw1, sw2, host, known_dev, nas) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let sw1_d = device(
            "10.0.0.2",
            &["00:1b:2c:00:01:02"],
            Some(Snmp {
                sys_name: Some("sw1.example.com".into()),
                cdp: vec![Neighbour {
                    local_port: Some("Gi0/2".into()),
                    chassis_id: Some("SW2".into()),
                    port_id: Some("Gi0/1".into()),
                    caps: vec!["bridge".into()],
                    ..Neighbour::default()
                }],
                fdb: fdb(&[
                    // A host behind a router: only the ARP table knows it.
                    ("00:30:48:00:00:01", "Gi0/7"),
                    // A device another scan found.
                    ("00:11:32:00:00:01", "Gi0/8"),
                    // On two switches' access ports: here with another MAC.
                    ("00:11:32:00:00:77", "Gi0/9"),
                    ("00:11:32:00:00:78", "Gi0/9"),
                ]),
                arp: vec![huxley_agent_proto::discovery::ArpEntry {
                    ip: "10.9.0.5".into(),
                    mac: "00:30:48:00:00:01".into(),
                }],
                ..Snmp::default()
            }),
        );
        let sw2_d = {
            let mut d = device(
                "10.0.0.3",
                &["00:1b:2c:00:01:03"],
                Some(Snmp {
                    sys_name: Some("sw2".into()),
                    fdb: fdb(&[("00:11:32:00:00:77", "Gi0/3")]),
                    ..Snmp::default()
                }),
            );
            d.hostname = Some("sw2.example.com".into());
            d
        };
        let host_d = device("10.9.0.5", &[], None);
        let nas_d = device("10.0.0.77", &["00:11:32:00:00:77"], None);
        let seen = [(sw1, &sw1_d), (sw2, &sw2_d), (host, &host_d), (nas, &nas_d)];
        let known = HashMap::from([(mac("00:11:32:00:00:01"), known_dev)]);
        let dir = Directory::new(&seen, &known);
        let (links, _) = links(&seen, &dir);
        let to = |b: Uuid| links.iter().filter(|l| l.b == Some(b)).collect::<Vec<_>>();
        assert_eq!(to(sw2)[0].via, Via::Cdp, "by its CDP device ID");
        assert_eq!(to(host)[0].a_port.as_deref(), Some("Gi0/7"), "through ARP");
        assert_eq!(to(known_dev)[0].a, sw1, "a device another scan found");
        let n = to(nas);
        assert_eq!((n.len(), n[0].a), (1, sw2), "the port with fewer MACs");
    }
}
