//! Costs and margins are behind `cost:read` (decided 2026-12-05): product
//! costs, quote and order line costs, quote margins, estimate costs, and
//! purchase and stock costs. Whoever lacks it at a record's organization
//! gets the record without them, from every endpoint that returns it (and so
//! from MCP and the assistant, which go through the API).
//!
//! Redaction works on the serialized response: [`COST_KEYS`] are removed,
//! at any depth, from each item whose organization (`orgId`, or the one the
//! endpoint names) the caller can't see costs at. The schemas mark those
//! fields optional for that reason.

use std::collections::HashSet;

use huxley_authz::permissions;
use huxley_db::OrgScope;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

/// The keys that carry costs or margins.
pub const COST_KEYS: &[&str] = &["unitCost", "cost", "firstYearCost", "marginPct"];

/// Where the caller may see costs.
#[derive(Debug, Clone)]
pub struct CostView {
    /// `None`: everywhere (system work).
    orgs: Option<HashSet<Uuid>>,
}

impl CostView {
    pub async fn load(state: &AppState, authed: &Authed) -> ApiResult<Self> {
        Ok(
            match authed
                .permission_scope(state, permissions::COST_READ, None)
                .await?
            {
                OrgScope::System => Self { orgs: None },
                OrgScope::Orgs(orgs) => Self {
                    orgs: Some(orgs.into_iter().collect()),
                },
            },
        )
    }

    /// Whether the caller sees costs at this organization.
    #[must_use]
    pub fn sees(&self, org: Uuid) -> bool {
        self.orgs.as_ref().is_none_or(|o| o.contains(&org))
    }

    /// One record of `org`, as JSON, without costs unless the caller sees
    /// them there.
    pub fn one<T: Serialize>(&self, org: Uuid, value: &T) -> ApiResult<Value> {
        let mut v = serde_json::to_value(value).map_err(|e| ApiError::internal(&e))?;
        if !self.sees(org) {
            strip(&mut v);
        }
        Ok(v)
    }

    /// Records that each carry an `orgId`, as JSON: each without costs unless
    /// the caller sees them at its organization. One without an `orgId`
    /// loses them, to be safe.
    pub fn each<T: Serialize>(&self, values: &[T]) -> ApiResult<Value> {
        let mut v = serde_json::to_value(values).map_err(|e| ApiError::internal(&e))?;
        if let Value::Array(items) = &mut v {
            for item in items {
                let org = item
                    .get("orgId")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<Uuid>().ok());
                if !org.is_some_and(|o| self.sees(o)) {
                    strip(item);
                }
            }
        }
        Ok(v)
    }
}

/// A response of records that each carry an `orgId` (one, or a list), as
/// JSON without the costs the caller can't see there.
pub async fn costed<T: Serialize>(
    state: &AppState,
    authed: &Authed,
    value: &T,
) -> ApiResult<axum::Json<Value>> {
    costed_with(state, authed, value, &[]).await
}

/// Purchase orders: every amount on them is a cost, totals included.
pub async fn costed_purchase<T: Serialize>(
    state: &AppState,
    authed: &Authed,
    value: &T,
) -> ApiResult<axum::Json<Value>> {
    costed_with(state, authed, value, &["total"]).await
}

async fn costed_with<T: Serialize>(
    state: &AppState,
    authed: &Authed,
    value: &T,
    extra: &[&str],
) -> ApiResult<axum::Json<Value>> {
    let view = CostView::load(state, authed).await?;
    let mut v = serde_json::to_value(value).map_err(|e| ApiError::internal(&e))?;
    let mut apply = |item: &mut Value| {
        let org = item
            .get("orgId")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<Uuid>().ok());
        if !org.is_some_and(|o| view.sees(o)) {
            strip_keys(item, COST_KEYS);
            strip_keys(item, extra);
        }
    };
    match &mut v {
        Value::Array(items) => items.iter_mut().for_each(&mut apply),
        other => apply(other),
    }
    Ok(axum::Json(v))
}

/// Removes [`COST_KEYS`] at every depth.
pub fn strip(value: &mut Value) {
    strip_keys(value, COST_KEYS);
}

/// Removes these keys at every depth.
fn strip_keys(value: &mut Value, keys: &[&str]) {
    match value {
        Value::Object(map) => {
            for key in keys {
                map.remove(*key);
            }
            for v in map.values_mut() {
                strip_keys(v, keys);
            }
        }
        Value::Array(items) => {
            for v in items {
                strip_keys(v, keys);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn costs_go_at_every_depth_and_nothing_else_does() {
        let mut v = json!({
            "orgId": "x", "title": "Q", "cost": "1",
            "totals": { "firstYear": "10", "firstYearCost": "4", "marginPct": "60" },
            "lines": [{ "name": "A", "unitCost": "2", "unitPrice": "5" }]
        });
        strip(&mut v);
        assert_eq!(
            v,
            json!({ "orgId": "x", "title": "Q", "totals": { "firstYear": "10" },
                    "lines": [{ "name": "A", "unitPrice": "5" }] })
        );
    }

    #[test]
    fn each_record_follows_its_own_organization() {
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let view = CostView {
            orgs: Some([a].into_iter().collect()),
        };
        let out = view
            .each(&[
                json!({ "orgId": a, "cost": "1" }),
                json!({ "orgId": b, "cost": "2" }),
                json!({ "cost": "3" }),
            ])
            .unwrap();
        assert_eq!(
            out,
            json!([{ "orgId": a, "cost": "1" }, { "orgId": b }, {}])
        );
    }
}
