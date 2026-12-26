//! Device inventory into the CMDB (§6.10.4.7), run by the Huxley server.
//! The agent is another source, `huxley_agent`, with the same matching and
//! merging as asset sync: the device's id first, then serial number, then
//! hostname, within the device's organization; values someone set by hand
//! are kept; new devices become new assets (Server or Workstation).
//!
//! It isn't a fixed rule in the upkeep loop: the built-in Agent inventory
//! pack runs `core.agent.sync_inventory` on `agent.inventory_changed`
//! (ADR-011, sc-333), so an MSP can change or switch it off.

use huxley_agent_proto::inventory::Inventory;
use huxley_cmdb::mappings::{self, FieldMap, MatchKey, RecordOutcome, SourceRule};
use huxley_core::RequestContext;
use serde::Serialize;
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::registry::RegistryError;

/// Where agent ids and field sources are kept on assets.
pub const SOURCE: &str = "huxley_agent";

/// The row a device's inventory becomes, in a mapping's terms.
pub fn row(device: Uuid, inventory: &Inventory) -> Map<String, Json> {
    let mut row = Map::new();
    let mut put = |k: &str, v: Option<Json>| {
        if let Some(v) = v {
            row.insert(k.to_owned(), v);
        }
    };
    put("external_id", Some(json!(device.to_string())));
    put("name", Some(json!(inventory.hostname)));
    put("hostname", Some(json!(inventory.hostname)));
    let h = &inventory.hardware;
    put("serial_number", h.serial.clone().map(Json::String));
    put("manufacturer", h.manufacturer.clone().map(Json::String));
    put("model", h.model.clone().map(Json::String));
    put("os", Some(json!(inventory.os.name)));
    put("cpu", h.cpu.clone().map(Json::String));
    // Whole gigabytes, rounded.
    put(
        "memory_gb",
        h.memory_bytes.map(|b| json!((b + (1 << 29)) >> 30)),
    );
    put("virtual", h.virtual_machine.map(Json::Bool));
    put("ip_address", inventory.primary_ipv4().map(|ip| json!(ip)));
    row
}

/// The rule for a type: its own attributes only, and always these keys.
pub fn rule(type_id: Uuid, type_attributes: &[String]) -> SourceRule {
    let attributes = ["os", "cpu", "memory_gb", "virtual", "ip_address"]
        .into_iter()
        .filter(|k| type_attributes.iter().any(|a| a == k))
        .map(|k| (k.to_owned(), k.to_owned()))
        .collect();
    let key = |f: &str| MatchKey {
        field: f.to_owned(),
        column: f.to_owned(),
    };
    SourceRule {
        source: SOURCE.to_owned(),
        type_id,
        match_keys: vec![key("external_id"), key("serial_number"), key("hostname")],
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
    }
}

/// How a device's inventory is merged into the CMDB
/// (`core.agent.sync_inventory`).
#[derive(Debug, Clone)]
pub struct SyncOptions {
    /// Make an asset for a device that matches none.
    pub create_missing: bool,
    /// `manual_wins` (values someone set by hand are kept) or
    /// `source_wins`.
    pub conflict: String,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            create_missing: true,
            conflict: "manual_wins".into(),
        }
    }
}

/// What syncing a device did.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Synced {
    pub device_id: Uuid,
    /// The asset it's kept on, if any.
    pub asset_id: Option<Uuid>,
    /// `created`, `updated`, `unchanged`, `not_found` (it matched no asset
    /// and `create_missing` is off) or `skipped` (see `problem`).
    pub outcome: &'static str,
    pub problem: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Pending {
    org_id: Uuid,
    data: sqlx::types::Json<Inventory>,
}

/// Turns a device's latest inventory into its asset (§6.10.4.7), in the
/// caller's transaction (system scope: the caller checks the device is
/// one it may sync). Records when it was synced and any problem on the
/// inventory. `None`: the device has sent no inventory.
pub async fn sync_device(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    device_id: Uuid,
    options: &SyncOptions,
) -> Result<Option<Synced>, RegistryError> {
    if !matches!(options.conflict.as_str(), "manual_wins" | "source_wins") {
        return Err(RegistryError::Invalid(
            "conflict is manual_wins or source_wins".into(),
        ));
    }
    let pending: Option<Pending> =
        sqlx::query_as("SELECT org_id, data FROM agent_inventory WHERE device_id = $1 FOR UPDATE")
            .bind(device_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(p) = pending else {
        return Ok(None);
    };
    let types: Vec<(Uuid, String, sqlx::types::Json<Vec<Json>>)> = sqlx::query_as(
        "SELECT id, key, fields FROM cmdb_asset_types WHERE key = $1 AND archived_at IS NULL",
    )
    .bind(&p.data.role)
    .fetch_all(&mut *conn)
    .await?;
    let (outcome, asset_id, problem) = match types.first() {
        None => (
            "skipped",
            None,
            Some(format!("there's no {} asset type", p.data.role)),
        ),
        Some((type_id, _, fields)) => {
            let keys: Vec<String> = fields
                .iter()
                .filter_map(|f| f.get("key").and_then(Json::as_str).map(str::to_owned))
                .collect();
            let mut rule = rule(*type_id, &keys);
            rule.create_missing = options.create_missing;
            rule.conflict.clone_from(&options.conflict);
            let outcome =
                mappings::sync_record(&mut *conn, ctx, &rule, p.org_id, &row(device_id, &p.data))
                    .await
                    .map_err(|e| RegistryError::Invalid(e.to_string()))?;
            if let Some(asset) = outcome.asset_id() {
                sqlx::query("UPDATE agent_devices SET asset_id = $2 WHERE id = $1")
                    .bind(device_id)
                    .bind(asset)
                    .execute(&mut *conn)
                    .await?;
            }
            let asset = outcome.asset_id();
            match outcome {
                RecordOutcome::Created(_) => ("created", asset, None),
                RecordOutcome::Updated(_) => ("updated", asset, None),
                RecordOutcome::Unchanged(_) => ("unchanged", asset, None),
                RecordOutcome::NotFound => ("not_found", None, None),
                RecordOutcome::Skipped(why) => ("skipped", None, Some(why)),
            }
        }
    };
    sqlx::query(
        "UPDATE agent_inventory SET synced_at = now(), sync_problem = $2 WHERE device_id = $1",
    )
    .bind(device_id)
    .bind(&problem)
    .execute(&mut *conn)
    .await?;
    Ok(Some(Synced {
        device_id,
        asset_id,
        outcome,
        problem,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use huxley_agent_proto::inventory::{Hardware, Interface, Os};

    #[test]
    fn rows_carry_what_the_type_can_hold() {
        let inventory = Inventory {
            version: 1,
            role: "server".into(),
            hostname: "web-01".into(),
            os: Os {
                family: "linux".into(),
                name: "Debian 13".into(),
                arch: "x86_64".into(),
                ..Os::default()
            },
            hardware: Hardware {
                serial: Some("SN1".into()),
                memory_bytes: Some(15_800_000_000),
                virtual_machine: Some(true),
                ..Hardware::default()
            },
            network: vec![Interface {
                name: "eth0".into(),
                mac: None,
                addresses: vec!["10.1.2.3".into()],
            }],
            ..Inventory::default()
        };
        let device = Uuid::now_v7();
        let row = row(device, &inventory);
        assert_eq!(row["external_id"], device.to_string());
        assert_eq!(row["memory_gb"], 15);
        assert_eq!(row["ip_address"], "10.1.2.3");
        assert_eq!(row["virtual"], true);
        assert!(row.get("manufacturer").is_none());
        let r = rule(
            Uuid::nil(),
            &["os".into(), "memory_gb".into(), "virtual".into()],
        );
        assert_eq!(r.fields.attributes.len(), 3);
        assert!(!r.fields.attributes.contains_key("cpu"));
        assert_eq!(r.match_keys[0].field, "external_id");
    }
}
