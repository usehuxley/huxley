//! What uses an engine item, so it isn't deleted from under them: the
//! workflows that call a workflow, start from a form, run a script or read a
//! snippet, and the snippets that read another snippet. A workflow counts
//! for what its published version or its draft names (`dependencies`), at
//! the item's organization or below (where its key reaches). Archived items
//! don't count: they can't run until restored.

use serde::Serialize;
use serde_json::Value as Json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::WorkflowResult;
use crate::dependencies::{Kind, snippet_refs, workflow_refs};

/// Something that uses the item being deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ItemUse {
    /// `workflow`, `form` or `snippet`.
    pub kind: String,
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub org_name: String,
    /// How it uses the item, e.g. "calls it as a sub-workflow".
    pub how: String,
    /// Only its unpublished draft uses it.
    pub draft: bool,
}

fn how(kind: Kind) -> &'static str {
    match kind {
        Kind::Workflows => "calls it as a sub-workflow",
        Kind::Forms => "starts from it (a form trigger)",
        Kind::Scripts => "runs it in a step",
        Kind::Snippets => "reads it with snippet()",
        _ => "names it",
    }
}

/// The active workflows and snippets that use the `kind` item `key` of
/// `org_id`, apart from `except` (the item itself), by name.
pub async fn uses(
    conn: &mut PgConnection,
    kind: Kind,
    org_id: Uuid,
    key: &str,
    except: Uuid,
) -> WorkflowResult<Vec<ItemUse>> {
    #[derive(sqlx::FromRow)]
    struct WorkflowRow {
        id: Uuid,
        key: String,
        name: String,
        org_name: String,
        draft: Json,
        published: Option<Json>,
    }
    let target = (kind, key.to_owned());
    let mut found = Vec::new();
    // Only documents with the key somewhere in them can name it.
    let workflows: Vec<WorkflowRow> = sqlx::query_as(
        "SELECT w.id, w.key, w.name, o.name AS org_name, w.draft, v.document AS published \
           FROM workflows w \
           JOIN organizations o ON o.id = w.org_id \
           LEFT JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          CROSS JOIN (SELECT path FROM organizations WHERE id = $1) t \
          WHERE w.status = 'active' AND w.id <> $2 AND o.path <@ t.path \
            AND (strpos(w.draft::text, $3) > 0 OR strpos(v.document::text, $3) > 0) \
          ORDER BY lower(w.name), w.id",
    )
    .bind(org_id)
    .bind(except)
    .bind(key)
    .fetch_all(&mut *conn)
    .await?;
    for w in workflows {
        let published = w
            .published
            .as_ref()
            .is_some_and(|doc| workflow_refs(doc).items.contains(&target));
        if published || workflow_refs(&w.draft).items.contains(&target) {
            found.push(ItemUse {
                kind: "workflow".into(),
                id: w.id,
                key: w.key,
                name: w.name,
                org_name: w.org_name,
                how: how(kind).into(),
                draft: !published,
            });
        }
    }
    if kind == Kind::Snippets {
        #[derive(sqlx::FromRow)]
        struct SnippetRow {
            id: Uuid,
            key: String,
            name: String,
            org_name: String,
            draft: String,
            published: Option<String>,
        }
        let snippets: Vec<SnippetRow> = sqlx::query_as(
            "SELECT s.id, s.key, s.name, o.name AS org_name, s.draft, v.content AS published \
               FROM snippets s \
               JOIN organizations o ON o.id = s.org_id \
               LEFT JOIN snippet_versions v ON v.snippet_id = s.id AND v.version = s.current_version \
              CROSS JOIN (SELECT path FROM organizations WHERE id = $1) t \
              WHERE NOT s.archived AND s.id <> $2 AND o.path <@ t.path \
                AND (strpos(s.draft, $3) > 0 OR strpos(v.content, $3) > 0) \
              ORDER BY lower(s.name), s.id",
        )
        .bind(org_id)
        .bind(except)
        .bind(key)
        .fetch_all(&mut *conn)
        .await?;
        for s in snippets {
            let published = s
                .published
                .as_deref()
                .is_some_and(|text| snippet_refs(&[text]).items.contains(&target));
            if published || snippet_refs(&[&s.draft]).items.contains(&target) {
                found.push(ItemUse {
                    kind: "snippet".into(),
                    id: s.id,
                    key: s.key,
                    name: s.name,
                    org_name: s.org_name,
                    how: how(kind).into(),
                    draft: !published,
                });
            }
        }
    }
    Ok(found)
}

/// The forms that start the workflow: its form triggers that are switched
/// on in its published version, for forms that exist.
pub async fn starting_forms(
    conn: &mut PgConnection,
    workflow_id: Uuid,
) -> WorkflowResult<Vec<ItemUse>> {
    let rows: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT DISTINCT f.id, f.key, f.name, o.name \
           FROM workflow_triggers t \
           JOIN workflows w ON w.id = t.workflow_id \
           JOIN forms f ON f.org_id = w.org_id AND f.key = t.config->>'form' \
           JOIN organizations o ON o.id = f.org_id \
          WHERE t.workflow_id = $1 AND t.type = 'form' AND t.enabled \
          ORDER BY f.name, f.id",
    )
    .bind(workflow_id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, key, name, org_name)| ItemUse {
            kind: "form".into(),
            id,
            key,
            name,
            org_name,
            how: "starts it (the workflow has an active form trigger)".into(),
            draft: false,
        })
        .collect())
}

/// Says who uses an item, for a refusal: "Used by workflow Onboarding
/// (calls it as a sub-workflow) and snippet Footer (reads it with
/// `snippet()`)."
pub fn describe(uses: &[ItemUse]) -> String {
    let named: Vec<String> = uses
        .iter()
        .take(5)
        .map(|u| {
            format!(
                "{} {} ({}{})",
                u.kind,
                u.name,
                u.how,
                if u.draft { ", in its draft" } else { "" }
            )
        })
        .collect();
    let more = uses.len().saturating_sub(named.len());
    let text = match named.as_slice() {
        _ if more > 0 => format!("{} and {more} more", named.join(", ")),
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    format!("Used by {text}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(name: &str, draft: bool) -> ItemUse {
        ItemUse {
            kind: "workflow".into(),
            id: Uuid::nil(),
            key: name.to_lowercase(),
            name: name.into(),
            org_name: "Acme".into(),
            how: "calls it as a sub-workflow".into(),
            draft,
        }
    }

    #[test]
    fn describes_who_uses_it() {
        assert_eq!(
            describe(&[usage("Onboard", false)]),
            "Used by workflow Onboard (calls it as a sub-workflow)."
        );
        assert_eq!(
            describe(&[usage("A", false), usage("B", true), usage("C", false)]),
            "Used by workflow A (calls it as a sub-workflow), workflow B (calls it as a \
             sub-workflow, in its draft) and workflow C (calls it as a sub-workflow)."
        );
        let many: Vec<ItemUse> = (0..7).map(|i| usage(&format!("W{i}"), false)).collect();
        assert!(describe(&many).ends_with(" and 2 more."));
    }
}
