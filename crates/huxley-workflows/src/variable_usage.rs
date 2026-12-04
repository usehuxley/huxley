//! Which workflows read which organization variables: `vars.<key>` and
//! `secrets.<key>` (or `vars['<key>']`) anywhere in an active workflow's
//! draft or published version. `run.vars.…` (a run's own variables) and
//! other dotted paths don't count.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value as Json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::WorkflowResult;

/// One variable and the workflows that read it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VariableUsage {
    /// `vars` or `secrets`.
    pub namespace: String,
    pub key: String,
    pub workflows: Vec<UsedBy>,
}

/// A workflow that reads a variable.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UsedBy {
    pub id: Uuid,
    pub name: String,
    pub org_id: Uuid,
    pub current_version: Option<i32>,
}

/// The `(namespace, key)` references in a document's text.
pub fn references(text: &str) -> BTreeSet<(&'static str, String)> {
    let mut found = BTreeSet::new();
    let bytes = text.as_bytes();
    for namespace in ["vars", "secrets"] {
        let mut from = 0;
        while let Some(at) = text[from..].find(namespace) {
            let start = from + at;
            from = start + namespace.len();
            let before = start.checked_sub(1).map(|i| bytes[i]);
            if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
                continue;
            }
            let rest = &text[from..];
            let key_start = if rest.starts_with('.') {
                1
            } else if rest.starts_with("['") || rest.starts_with("[\"") {
                2
            } else if rest.starts_with("[\\\"") {
                3
            } else {
                continue;
            };
            let key: String = rest[key_start..]
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            if key.starts_with(|c: char| c.is_ascii_lowercase()) {
                found.insert((namespace, key));
            }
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

/// Every variable read by an active workflow the caller can see, by key.
pub async fn list(conn: &mut PgConnection) -> WorkflowResult<Vec<VariableUsage>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT w.id, w.name, w.org_id, w.current_version, w.draft, v.document AS published \
           FROM workflows w \
           LEFT JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          WHERE w.status = 'active' \
          ORDER BY lower(w.name), w.id",
    )
    .fetch_all(conn)
    .await?;
    let mut usage: BTreeMap<(&'static str, String), Vec<UsedBy>> = BTreeMap::new();
    for Row {
        id,
        name,
        org_id,
        current_version,
        draft,
        published,
    } in rows
    {
        let mut refs = references(&draft.to_string());
        if let Some(doc) = published {
            refs.extend(references(&doc.to_string()));
        }
        for reference in refs {
            usage.entry(reference).or_default().push(UsedBy {
                id,
                name: name.clone(),
                org_id,
                current_version,
            });
        }
    }
    Ok(usage
        .into_iter()
        .map(|((namespace, key), workflows)| VariableUsage {
            namespace: namespace.to_owned(),
            key,
            workflows,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::references;

    #[test]
    fn finds_variable_references_and_nothing_else() {
        let doc = serde_json::json!({
            "steps": [
                { "url": "{{ vars.psa_url }}/{{ vars['ticket_path'] }}" },
                { "headers": { "Authorization": "Bearer {{ secrets.ninja_key }}" } },
                { "output": "{{ run.vars.counter }} {{ steps.a.output.vars.x }} {{ myvars.y }}" },
                { "when": "{{ vars[\"m365_domain\"] != '' }}" }
            ]
        })
        .to_string();
        let found: Vec<_> = references(&doc).into_iter().collect();
        assert_eq!(
            found,
            vec![
                ("secrets", "ninja_key".to_owned()),
                ("vars", "m365_domain".to_owned()),
                ("vars", "psa_url".to_owned()),
                ("vars", "ticket_path".to_owned()),
            ]
        );
    }
}
