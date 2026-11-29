//! Advisory steps (ADR-108): automatic checks recording a client's
//! alignment with a standard.

use huxley_advisory::AdvisoryError;
use huxley_advisory::alignment::{self, CheckResult};
use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

fn map(e: AdvisoryError) -> Json {
    match e {
        AdvisoryError::NotFound => error("not_found", "no such client here"),
        AdvisoryError::Conflict(m) => error("conflict", &m),
        AdvisoryError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        other => internal(other),
    }
}

impl Engine {
    /// `core.advisory.record_check`: keeps what a check found as the
    /// client's alignment with a standard (the client is `org_id`, in the
    /// run's organization or below; default the run's organization).
    pub(crate) async fn advisory_record_check(
        &self,
        org_id: Uuid,
        run_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let client = id(input, "org_id")?.unwrap_or(org_id);
        let standard = match &input["standard"] {
            Json::String(s) if !s.trim().is_empty() => s.clone(),
            _ => return Err(error("input", "standard (its key or id) is required")),
        };
        let aligned = match &input["aligned"] {
            Json::Bool(b) => *b,
            Json::String(s) if s == "true" || s == "false" => s == "true",
            _ => return Err(error("input", "aligned is true or false")),
        };
        let summary = match &input["summary"] {
            Json::Null => None,
            Json::String(s) => Some(s.clone()),
            other => Some(other.to_string()),
        };
        let subtree = self.subtree(org_id).await?;
        if !subtree.contains(&client) {
            return Err(error("not_found", "no such client here"));
        }
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_advisory::MODULE, client)
            .await
            .map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Advisory is turned off"));
        }
        let workflow: Option<Uuid> =
            sqlx::query_scalar("SELECT workflow_id FROM runs WHERE id = $1")
                .bind(run_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(internal)?
                .flatten();
        let ctx = RequestContext::system(Via::Workflow);
        let result = CheckResult {
            aligned,
            summary,
            data: Some(input["data"].clone()),
        };
        let recorded = alignment::record_check(
            &mut tx,
            &ctx,
            client,
            &standard,
            &result,
            workflow,
            Some(run_id),
        )
        .await
        .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(recorded))
    }

    /// `core.advisory.reviews_due`: business reviews due by cadence, and
    /// overdue action items, in the run's organization and below.
    pub(crate) async fn advisory_reviews_due(&self, org_id: Uuid) -> Result<Json, Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_advisory::MODULE, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Advisory is turned off"));
        }
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let found = huxley_advisory::reviews::reminders(&mut tx, &ctx)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "reminders": found }))
    }
}
