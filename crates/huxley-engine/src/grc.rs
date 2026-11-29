//! Compliance steps (ADR-099): control tests recording what they found,
//! and announcing evidence about to expire.

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_grc::GrcError;
use huxley_grc::evidence::{self, TestResult};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

fn map(e: GrcError) -> Json {
    match e {
        GrcError::NotFound => error("not_found", "no such control test here"),
        GrcError::Conflict(m) => error("conflict", &m),
        GrcError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        other => internal(other),
    }
}

impl Engine {
    async fn require_grc(&self, org_id: Uuid) -> Result<(), Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_grc::MODULE, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if on {
            Ok(())
        } else {
            Err(error("module_disabled", "Compliance is turned off"))
        }
    }

    /// `core.grc.record_test`: keeps what a control test found as the
    /// control's evidence (a test in the run's organization or below).
    pub(crate) async fn grc_record_test(
        &self,
        org_id: Uuid,
        run_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        self.require_grc(org_id).await?;
        let test = id(input, "test_id")?.ok_or_else(|| error("input", "test_id is required"))?;
        let passed = match &input["passed"] {
            Json::Bool(b) => *b,
            Json::String(s) if s == "true" || s == "false" => s == "true",
            _ => return Err(error("input", "passed is true or false")),
        };
        let summary = match &input["summary"] {
            Json::Null => None,
            Json::String(s) => Some(s.clone()),
            other => Some(other.to_string()),
        };
        let result = TestResult {
            passed,
            summary,
            data: Some(input["data"].clone()),
            run_id: Some(run_id),
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let recorded = evidence::record_test(&mut tx, &ctx, test, &result)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(recorded))
    }

    /// `core.grc.expiring_evidence`: announces current evidence about to
    /// expire, once each, in the run's organization and below.
    pub(crate) async fn grc_expiring_evidence(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        self.require_grc(org_id).await?;
        let days = match &input["days"] {
            Json::Null => 14,
            v => v
                .as_i64()
                .and_then(|d| i32::try_from(d).ok())
                .filter(|d| (0..=365).contains(d))
                .ok_or_else(|| error("input", "days is 0 to 365"))?,
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let found = evidence::announce_expiring(&mut tx, days)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "evidence": found }))
    }

    /// `core.grc.risk_reviews`: risk reviews due, and acceptances lapsing,
    /// in the run's organization and below.
    pub(crate) async fn grc_risk_reviews(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        self.require_grc(org_id).await?;
        let days = match &input["days"] {
            Json::Null => 7,
            v => v
                .as_i64()
                .and_then(|d| i32::try_from(d).ok())
                .filter(|d| (0..=365).contains(d))
                .ok_or_else(|| error("input", "days is 0 to 365"))?,
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let found = huxley_grc::risks::reminders(&mut tx, days)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "reminders": found }))
    }

    /// `core.grc.policy_reviews`: policy reviews due, in the run's
    /// organization and below.
    pub(crate) async fn grc_policy_reviews(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        self.require_grc(org_id).await?;
        let days = match &input["days"] {
            Json::Null => 14,
            v => v
                .as_i64()
                .and_then(|d| i32::try_from(d).ok())
                .filter(|d| (0..=365).contains(d))
                .ok_or_else(|| error("input", "days is 0 to 365"))?,
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let found = huxley_grc::policies::reminders(&mut tx, days)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "reminders": found }))
    }

    /// `core.grc.vendor_reviews`: vendor reviews due and documents
    /// expiring, in the run's organization and below.
    pub(crate) async fn grc_vendor_reviews(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        self.require_grc(org_id).await?;
        let days = match &input["days"] {
            Json::Null => 30,
            v => v
                .as_i64()
                .and_then(|d| i32::try_from(d).ok())
                .filter(|d| (0..=365).contains(d))
                .ok_or_else(|| error("input", "days is 0 to 365"))?,
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let found = huxley_grc::vendors::reminders(&mut tx, days)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!({ "reminders": found }))
    }
}
