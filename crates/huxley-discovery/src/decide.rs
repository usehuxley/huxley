//! The review queue's decisions (ADR-158 §9): approve a found device as a
//! new asset, merge it into an existing one, ignore it, or bring an
//! ignored one back. In the caller's transaction and scope (RLS keeps
//! devices and assets to organizations the caller may touch; the caller
//! checks `discovery:review`).

use huxley_cmdb::mappings::{self, RecordOutcome};
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::devices::{self, DiscoveredDevice};
use crate::observe::short_vendor;
use crate::reconcile::{remember_identifiers, rule, type_of};
use crate::{DiscoveryError, DiscoveryResult};

/// How to keep a device.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DiscoveryApproveInput)]
pub struct ApproveInput {
    /// The asset type to make (a key, e.g. `switch`); default: the
    /// suggested one.
    #[serde(default)]
    pub type_key: Option<String>,
    /// Keep it as this existing asset instead of making one.
    #[serde(default)]
    pub merge_into: Option<Uuid>,
    /// The version you read.
    #[serde(default)]
    pub version: Option<i32>,
}

/// Why a device is set aside.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DiscoveryIgnoreInput)]
pub struct IgnoreInput {
    /// e.g. "Guest phone".
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub version: Option<i32>,
}

fn check_version(d: &DiscoveredDevice, version: Option<i32>) -> DiscoveryResult<()> {
    match version {
        Some(v) if v != d.version => Err(DiscoveryError::VersionConflict),
        _ => Ok(()),
    }
}

/// The asset row a stored device becomes.
fn row(d: &DiscoveredDevice) -> Map<String, Json> {
    let mut row = Map::new();
    let mut put = |k: &str, v: Option<Json>| {
        if let Some(v) = v {
            row.insert(k.to_owned(), v);
        }
    };
    put("external_id", Some(json!(d.id.to_string())));
    put("name", Some(json!(d.display_name)));
    put(
        "hostname",
        d.hostname
            .clone()
            .or_else(|| d.sys_name.clone())
            .map(Json::String),
    );
    put("serial_number", d.serial.clone().map(Json::String));
    put(
        "manufacturer",
        d.vendor.as_deref().map(|v| json!(short_vendor(v))),
    );
    put("model", d.model.clone().map(Json::String));
    let ip = d
        .ips
        .iter()
        .find(|i| !i.contains(':'))
        .or_else(|| d.ips.first());
    put("ip_address", ip.map(|i| json!(i)));
    put("mac_address", universal_macs(d).first().map(|m| json!(m)));
    put("firmware", d.firmware.clone().map(Json::String));
    row
}

fn universal_macs(d: &DiscoveredDevice) -> Vec<String> {
    d.macs
        .iter()
        .filter(|m| m.universal)
        .map(|m| m.mac.clone())
        .collect()
}

async fn decided(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    d: &DiscoveredDevice,
    event: &'static str,
    details: Json,
) -> DiscoveryResult<()> {
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(event)
            .org(d.org_id)
            .target("discovered_device", d.id)
            .details(details.clone()),
    )
    .await?;
    let mut payload = details;
    payload["deviceId"] = json!(d.id);
    payload["displayName"] = json!(d.display_name);
    payload["siteId"] = json!(d.site_id);
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(d.org_id),
            subject_type: "discovered_device",
            subject_id: d.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

/// Keeps a device as an asset: a new one of `type_key` (default the
/// suggested type), or `merge_into` an existing asset of its organization
/// (values someone set by hand there stay). Raises
/// `discovery.device_approved`.
pub async fn approve(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ApproveInput,
) -> DiscoveryResult<DiscoveredDevice> {
    let d = devices::get(conn, id).await?;
    check_version(&d, input.version)?;
    if d.asset_id.is_some() {
        if d.status == "ignored" && input.merge_into.is_none() {
            // It has its asset already: keep it as that again.
            return restore(conn, ctx, id).await;
        }
        return Err(DiscoveryError::Invalid(
            "it's already kept as an asset".into(),
        ));
    }
    let macs = universal_macs(&d);
    let (asset, merged, type_key) = if let Some(target) = input.merge_into {
        let found: Option<(Uuid, Uuid, sqlx::types::Json<Vec<Json>>, String)> = sqlx::query_as(
            "SELECT a.org_id, t.id, t.fields, t.key FROM assets a JOIN cmdb_asset_types t ON t.id = a.type_id WHERE a.id = $1",
        )
        .bind(target)
        .fetch_optional(&mut *conn)
        .await?;
        let Some((org, type_id, fields, key)) = found else {
            return Err(DiscoveryError::Invalid("there's no such asset".into()));
        };
        if org != d.org_id {
            return Err(DiscoveryError::Invalid(
                "the asset belongs to another organization".into(),
            ));
        }
        let keys: Vec<String> = fields
            .iter()
            .filter_map(|f| f.get("key").and_then(Json::as_str).map(str::to_owned))
            .collect();
        if let RecordOutcome::Skipped(why) =
            mappings::apply_record(conn, ctx, &rule(type_id, &keys), target, &row(&d)).await?
        {
            return Err(DiscoveryError::Invalid(why));
        }
        (target, true, key)
    } else {
        let key = input
            .type_key
            .clone()
            .filter(|k| !k.trim().is_empty())
            .unwrap_or_else(|| d.suggested_type.clone());
        let Some((type_id, keys)) = type_of(
            conn,
            "SELECT id, fields FROM cmdb_asset_types WHERE key = $1 AND archived_at IS NULL",
            &key,
        )
        .await?
        else {
            return Err(DiscoveryError::Invalid(format!(
                "there's no asset type {key}"
            )));
        };
        match mappings::create_record(conn, ctx, &rule(type_id, &keys), d.org_id, &row(&d)).await? {
            RecordOutcome::Created(asset) => {
                if let Some(site) = d.site_id {
                    sqlx::query("UPDATE assets SET site_id = $2 WHERE id = $1")
                        .bind(asset)
                        .bind(site)
                        .execute(&mut *conn)
                        .await?;
                }
                (asset, false, key)
            }
            RecordOutcome::Skipped(why) => return Err(DiscoveryError::Invalid(why)),
            _ => return Err(DiscoveryError::Invalid("no asset was made".into())),
        }
    };
    remember_identifiers(conn, d.org_id, asset, &macs, d.snmp_engine_id.as_deref()).await?;
    let agent: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM agent_devices WHERE asset_id = $1)")
            .bind(asset)
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query(
        "UPDATE discovered_devices SET status = $2, asset_id = $3, possible_asset_id = NULL, ignored_reason = NULL, \
                decided_by = $4, decided_at = now(), version = version + 1 WHERE id = $1",
    )
    .bind(id)
    .bind(if agent { "managed" } else { "approved" })
    .bind(asset)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    decided(
        conn,
        ctx,
        &d,
        "discovery.device_approved",
        json!({ "assetId": asset, "merged": merged, "typeKey": type_key }),
    )
    .await?;
    // Its links to other assets go into the CMDB now, not at the next scan.
    crate::topology::mirror(conn, ctx, d.org_id, Some(("discovered_device", d.id))).await?;
    devices::get(conn, id).await
}

/// Sets a device aside: it stays out of the review queue, and scans stop
/// updating its asset. Raises `discovery.device_ignored`.
pub async fn ignore(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &IgnoreInput,
) -> DiscoveryResult<DiscoveredDevice> {
    let d = devices::get(conn, id).await?;
    check_version(&d, input.version)?;
    if d.status == "managed" {
        return Err(DiscoveryError::Invalid(
            "it's a Huxley Agent device's own asset".into(),
        ));
    }
    let reason = input
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| r.chars().take(500).collect::<String>());
    if reason
        .as_deref()
        .is_some_and(|r| r.chars().any(char::is_control))
    {
        return Err(DiscoveryError::Invalid(
            "the reason has control characters".into(),
        ));
    }
    sqlx::query(
        "UPDATE discovered_devices SET status = 'ignored', ignored_reason = $2, decided_by = $3, decided_at = now(), \
                version = version + 1 WHERE id = $1",
    )
    .bind(id)
    .bind(&reason)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    decided(
        conn,
        ctx,
        &d,
        "discovery.device_ignored",
        json!({ "reason": reason }),
    )
    .await?;
    crate::topology::mirror(conn, ctx, d.org_id, Some(("discovered_device", d.id))).await?;
    devices::get(conn, id).await
}

/// Brings an ignored device back: to review, or kept as its asset again.
pub async fn restore(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> DiscoveryResult<DiscoveredDevice> {
    let d = devices::get(conn, id).await?;
    if d.status != "ignored" {
        return Err(DiscoveryError::Invalid("it isn't ignored".into()));
    }
    sqlx::query(
        "UPDATE discovered_devices SET status = CASE WHEN asset_id IS NULL THEN 'new' ELSE 'approved' END, \
                ignored_reason = NULL, decided_by = $2, decided_at = now(), version = version + 1 WHERE id = $1",
    )
    .bind(id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("discovery.device_restored")
            .org(d.org_id)
            .target("discovered_device", d.id),
    )
    .await?;
    crate::topology::mirror(conn, ctx, d.org_id, Some(("discovered_device", d.id))).await?;
    devices::get(conn, id).await
}
