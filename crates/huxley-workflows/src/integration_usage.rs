//! Which workflows call which integrations: every `"action":
//! "<integration>/<action>"` in an active workflow's draft or published
//! version (`integration.action` steps, poll triggers, callback steps).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value as Json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::WorkflowResult;

/// One integration (by key) and the workflows that call it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationUsage {
    pub integration_key: String,
    pub workflows: Vec<CallingWorkflow>,
}

/// A workflow that calls an integration.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CallingWorkflow {
    pub id: Uuid,
    pub name: String,
    pub org_id: Uuid,
    pub current_version: Option<i32>,
}

/// The integration keys a document's actions name.
pub fn integration_keys(doc: &Json) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut stack = vec![doc];
    while let Some(value) = stack.pop() {
        match value {
            Json::Object(map) => {
                if let Some(Json::String(action)) = map.get("action")
                    && let Some((key, rest)) = action.split_once('/')
                    && !rest.is_empty()
                    && key.starts_with(|c: char| c.is_ascii_lowercase())
                    && key
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                {
                    found.insert(key.to_owned());
                }
                stack.extend(map.values());
            }
            Json::Array(items) => stack.extend(items),
            _ => {}
        }
    }
    found
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    name: String,
    org_id: Uuid,
    current_version: Option<i32>,
    draft: Json,
    published: Option<Json>,
}

/// Every integration called by an active workflow the caller can see.
pub async fn list(conn: &mut PgConnection) -> WorkflowResult<Vec<IntegrationUsage>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT w.id, w.name, w.org_id, w.current_version, w.draft, v.document AS published \
           FROM workflows w \
           LEFT JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          WHERE w.status = 'active' \
          ORDER BY lower(w.name), w.id",
    )
    .fetch_all(conn)
    .await?;
    let mut usage: BTreeMap<String, Vec<CallingWorkflow>> = BTreeMap::new();
    for row in rows {
        let mut keys = integration_keys(&row.draft);
        if let Some(doc) = &row.published {
            keys.extend(integration_keys(doc));
        }
        for key in keys {
            usage.entry(key).or_default().push(CallingWorkflow {
                id: row.id,
                name: row.name.clone(),
                org_id: row.org_id,
                current_version: row.current_version,
            });
        }
    }
    Ok(usage
        .into_iter()
        .map(|(integration_key, workflows)| IntegrationUsage {
            integration_key,
            workflows,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::integration_keys;

    #[test]
    fn finds_the_integrations_actions_name() {
        let doc = json!({
            "spec": {
                "triggers": [{ "type": "poll", "action": "ninjaone/listAlerts", "interval": "5m" }],
                "steps": [
                    { "id": "a", "type": "integration.action", "action": "msgraph/createUser" },
                    { "id": "b", "type": "parallel", "branches": [[
                        { "id": "c", "type": "integration.action", "action": "msgraph/assignLicense" }
                    ]] },
                    { "id": "d", "type": "transform", "output": { "action": "not an/action" } },
                    { "id": "e", "type": "approval", "action": "approve" }
                ]
            }
        });
        let keys: Vec<_> = integration_keys(&doc).into_iter().collect();
        assert_eq!(keys, vec!["msgraph", "ninjaone"]);
    }
}
