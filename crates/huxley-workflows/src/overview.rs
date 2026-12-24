//! The workflows list (`GET /api/v1/workflows`): each workflow with what the
//! list shows about it at a glance: its published version's triggers, its
//! last run, how many runs it had in the last 7 days, and whether its draft
//! has changes that aren't published.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value as Json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{WorkflowResult, WorkflowSummary};

/// A workflow as the list shows it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowListItem {
    #[serde(flatten)]
    pub summary: WorkflowSummary,
    /// The published version's triggers, other than manual (none until it's
    /// published).
    pub triggers: Vec<TriggerBrief>,
    /// The latest run of a published version (test runs of the draft don't
    /// count).
    pub last_run: Option<LastRun>,
    /// Runs of published versions started in the last 7 days.
    pub runs_7d: i64,
    /// The draft differs from the published version (always, before the first
    /// publish).
    pub draft_changed: bool,
}

/// One trigger, in a few words.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TriggerBrief {
    /// `schedule`, `webhook`, `event`, `poll`, `form` or `mcp_tool`.
    #[serde(rename = "type")]
    pub kind: String,
    /// False when it's switched off (`disabled: true`).
    pub enabled: bool,
    /// What sets it off: a cron expression or interval, an event type, a
    /// polled action, a form, a tool's name.
    pub detail: String,
}

/// A workflow's most recent run.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LastRun {
    pub id: Uuid,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub status: String,
    /// When it finished, or (still going) started or was queued.
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Row {
    #[sqlx(flatten)]
    summary: WorkflowSummary,
    last_run_id: Option<Uuid>,
    last_run_status: Option<String>,
    last_run_at: Option<OffsetDateTime>,
    runs_7d: i64,
    draft_changed: bool,
}

/// What a trigger's configuration says sets it off.
fn detail(kind: &str, config: &Json, trigger_id: &str) -> String {
    let text = |key: &str| config[key].as_str().map(str::to_owned);
    match kind {
        "schedule" => text("cron")
            .or_else(|| text("interval").map(|i| format!("Every {i}")))
            .unwrap_or_default(),
        "webhook" => "HTTP POST".to_owned(),
        "event" => text("event").unwrap_or_default(),
        "poll" => match (text("action").or_else(|| text("feed")), text("interval")) {
            (Some(action), Some(every)) => format!("{action} every {every}"),
            (Some(action), None) => action,
            _ => String::new(),
        },
        "form" => text("form").unwrap_or_default(),
        _ => trigger_id.to_owned(),
    }
}

/// Every workflow visible in the caller's scope, by name, with its overview.
pub async fn list(conn: &mut PgConnection) -> WorkflowResult<Vec<WorkflowListItem>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT w.id, w.org_id, w.key, w.name, w.description, w.status, w.current_version, \
                w.revision, w.run_as, u.display_name AS run_as_name, w.folder_id, w.project_id, w.system, \
                w.created_at, w.updated_at, \
                r.id AS last_run_id, r.status::text AS last_run_status, \
                coalesce(r.finished_at, r.started_at, r.created_at) AS last_run_at, \
                (SELECT count(*) FROM runs c \
                  WHERE c.workflow_id = w.id AND c.workflow_version IS NOT NULL \
                    AND c.id >= huxley_uuid7_floor(now() - interval '7 days') \
                    AND c.created_at >= now() - interval '7 days') AS runs_7d, \
                (v.document IS NULL OR v.document <> w.draft) AS draft_changed \
           FROM workflows w \
           LEFT JOIN users u ON u.id = w.run_as \
           LEFT JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
           LEFT JOIN LATERAL ( \
                SELECT id, status, created_at, started_at, finished_at FROM runs \
                 WHERE workflow_id = w.id AND workflow_version IS NOT NULL \
                 ORDER BY id DESC LIMIT 1) r ON true \
          ORDER BY lower(w.name), w.id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let triggers: Vec<(Uuid, String, String, bool, Json)> = sqlx::query_as(
        "SELECT workflow_id, trigger_id, type, enabled, config FROM workflow_triggers \
          WHERE type <> 'manual' ORDER BY workflow_id, trigger_id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut by_workflow: HashMap<Uuid, Vec<TriggerBrief>> = HashMap::new();
    for (workflow_id, trigger_id, kind, enabled, config) in triggers {
        by_workflow
            .entry(workflow_id)
            .or_default()
            .push(TriggerBrief {
                detail: detail(&kind, &config, &trigger_id),
                kind,
                enabled,
            });
    }
    Ok(rows
        .into_iter()
        .map(|row| {
            let last_run = match (row.last_run_id, row.last_run_status, row.last_run_at) {
                (Some(id), Some(status), Some(at)) => Some(LastRun { id, status, at }),
                _ => None,
            };
            WorkflowListItem {
                triggers: by_workflow.remove(&row.summary.id).unwrap_or_default(),
                last_run,
                runs_7d: row.runs_7d,
                draft_changed: row.draft_changed,
                summary: row.summary,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::detail;

    #[test]
    fn triggers_are_described_briefly() {
        assert_eq!(
            detail("schedule", &json!({"cron": "0 7 * * 1-5"}), "t"),
            "0 7 * * 1-5"
        );
        assert_eq!(
            detail("schedule", &json!({"interval": "15m"}), "t"),
            "Every 15m"
        );
        assert_eq!(
            detail("event", &json!({"event": "ticket.created"}), "t"),
            "ticket.created"
        );
        assert_eq!(
            detail(
                "poll",
                &json!({"action": "msgraph.list_users", "interval": "5m"}),
                "t"
            ),
            "msgraph.list_users every 5m"
        );
        assert_eq!(
            detail(
                "poll",
                &json!({"feed": "https://x.example/feed.xml", "interval": "15m"}),
                "t"
            ),
            "https://x.example/feed.xml every 15m"
        );
        assert_eq!(detail("webhook", &json!({}), "t"), "HTTP POST");
        assert_eq!(
            detail("form", &json!({"form": "onboarding"}), "t"),
            "onboarding"
        );
        assert_eq!(detail("mcp_tool", &json!({}), "lookup_user"), "lookup_user");
    }
}
