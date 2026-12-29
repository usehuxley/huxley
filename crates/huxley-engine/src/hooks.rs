//! Shared pieces of the module steps added by sc-333 slice 6 (ADR-011):
//! a step's `with` handed to a module's own input type, and the module
//! check, made in system scope (module settings live on the top
//! organization, outside a client run's scope).

use huxley_db::{OrgScope, begin_scoped};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value as Json};
use uuid::Uuid;

use crate::Engine;
use crate::triage::internal;
use crate::walk::error;

/// `snake_case` as `camelCase`.
fn camel(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper = false;
    for c in key.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// A value with its object keys in `camelCase`, all the way down, leaving
/// out nulls and empty text (what a workflow leaves blank).
fn camel_all(value: &Json) -> Json {
    match value {
        Json::Object(map) => Json::Object(
            map.iter()
                .filter(|(_, v)| !blank(v))
                .map(|(k, v)| (camel(k), camel_all(v)))
                .collect(),
        ),
        Json::Array(items) => Json::Array(items.iter().map(camel_all).collect()),
        other => other.clone(),
    }
}

fn blank(v: &Json) -> bool {
    v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty())
}

/// The `keys` of a step's `with` that it gives (not null or empty), as a
/// module's `camelCase` input.
pub(crate) fn given(input: &Json, keys: &[&str]) -> Map<String, Json> {
    keys.iter()
        .filter(|k| !blank(&input[**k]))
        .map(|k| (camel(k), camel_all(&input[*k])))
        .collect()
}

/// A module's input type, from `camelCase` fields.
pub(crate) fn parse<T: DeserializeOwned>(fields: Map<String, Json>) -> Result<T, Json> {
    serde_json::from_value(Json::Object(fields)).map_err(|e| error("input", e.to_string()))
}

/// What's given of `keys` over `current` (a record as its module shows
/// it), keeping only the fields the module's input has (`camelCase`
/// `keep`): what an update step leaves out stays as it is.
pub(crate) fn merged(
    current: &Json,
    keep: &[&str],
    input: &Json,
    keys: &[&str],
) -> Map<String, Json> {
    let mut fields: Map<String, Json> = keep
        .iter()
        .filter(|k| !current[**k].is_null())
        .map(|k| ((*k).to_owned(), current[*k].clone()))
        .collect();
    fields.extend(given(input, keys));
    fields
}

/// A required id input.
pub(crate) fn required_id(input: &Json, key: &str) -> Result<Uuid, Json> {
    crate::triage::id(input, key)?.ok_or_else(|| error("input", format!("{key} is required")))
}

impl Engine {
    /// Fails unless module `key` (`label` to people) is on at `org_id`.
    pub(crate) async fn require_on(
        &self,
        key: &str,
        label: &str,
        org_id: Uuid,
    ) -> Result<(), Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, key, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if on {
            Ok(())
        } else {
            Err(error("module_disabled", format!("{label} is turned off")))
        }
    }
}

impl Engine {
    /// The steps added by sc-333 slices 6e and 6f, by type.
    pub(crate) async fn later_hook(
        &self,
        step_type: &str,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        match step_type {
            "core.sign.remind" => self.sign_remind(org_id, input).await,
            "core.story.create" => self.story_create(org_id, input).await,
            "core.story.get" => self.story_get(org_id, input).await,
            "core.story.find" => self.story_find(org_id, input).await,
            "core.story.comment" => self.story_comment(org_id, input).await,
            "core.advisory.review.update" => self.advisory_review_update(org_id, input).await,
            "core.advisory.recommendation.convert" => {
                self.advisory_recommendation_convert(org_id, input).await
            }
            "core.project.create" => self.project_create(org_id, input).await,
            "core.project.get" => self.project_get(org_id, input).await,
            "core.project.update" => self.project_update(org_id, input).await,
            "core.project.milestone" => self.project_milestone(org_id, input).await,
            "core.vendor.find" => self.vendor_find(org_id, input).await,
            "core.vendor.upsert" => self.vendor_upsert(org_id, input).await,
            "core.secret_request.create" => self.secret_request_create(org_id, input).await,
            "core.agent.revoke_device" => self.agent_contain_device(org_id, input, true).await,
            "core.agent.quarantine_device" => self.agent_contain_device(org_id, input, false).await,
            other => Err(error("internal", format!("{other} isn't a step here"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inputs_become_camel_case_without_blanks() {
        let with = json!({ "company_name": "Acme", "first_name": "", "owner_id": null,
            "lines": [{ "unit_price": 5, "product_id": "" }] });
        assert_eq!(
            Json::Object(given(
                &with,
                &["company_name", "first_name", "owner_id", "lines"]
            )),
            json!({ "companyName": "Acme", "lines": [{ "unitPrice": 5 }] })
        );
        let current = json!({ "companyName": "Old", "email": "a@b.co", "id": "x" });
        assert_eq!(
            Json::Object(merged(
                &current,
                &["companyName", "email"],
                &with,
                &["company_name"]
            )),
            json!({ "companyName": "Acme", "email": "a@b.co" })
        );
    }
}
