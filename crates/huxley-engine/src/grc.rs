//! Compliance steps (ADR-099): control tests recording what they found,
//! announcing evidence about to expire, and asking a client for evidence,
//! a sign-off, a risk acceptance or a policy attestation (each raises the
//! event the `compliance-requests` pack emails the client from).

use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_grc::GrcError;
use huxley_grc::evidence::{self, TestResult};
use serde_json::{Value as Json, json};
use time::Date;
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

fn map(e: GrcError) -> Json {
    match e {
        GrcError::NotFound => error("not_found", "there's no such record here"),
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

    /// `core.grc.access_map_sync`: the access map's Import From Huxley, for
    /// `org_id` (the run's organization or below), or for every
    /// organization there whose map has been started; with each one's
    /// identity-provider connections read (ADR-161).
    pub(crate) async fn grc_access_map_sync(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        self.require_grc(org_id).await?;
        let subtree = self.subtree(org_id).await?;
        let orgs: Vec<Uuid> = match id(input, "org_id")? {
            Some(one) if subtree.contains(&one) => vec![one],
            Some(_) => {
                return Err(error(
                    "input",
                    "org_id is the run's organization or one below it",
                ));
            }
            None => {
                let mut tx = begin_scoped(self.db(), &OrgScope::System)
                    .await
                    .map_err(internal)?;
                let started: Vec<Uuid> = sqlx::query_scalar(
                    "SELECT DISTINCT org_id FROM grc_access_nodes WHERE org_id = ANY ($1) ORDER BY org_id",
                )
                .bind(&subtree)
                .fetch_all(&mut *tx)
                .await
                .map_err(internal)?;
                tx.commit().await.map_err(internal)?;
                started
            }
        };
        let ctx = RequestContext::system(Via::Workflow);
        let mut done = Vec::new();
        for org in orgs {
            // The import reads connections shared from above: system scope,
            // as the Import From Huxley button runs it.
            let mut tx = begin_scoped(self.db(), &OrgScope::System)
                .await
                .map_err(internal)?;
            if !huxley_modules::is_active_at(&mut tx, huxley_grc::MODULE, org)
                .await
                .map_err(internal)?
            {
                continue;
            }
            let name: String = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
                .bind(org)
                .fetch_one(&mut *tx)
                .await
                .map_err(internal)?;
            let mut summary = huxley_grc::access::import::run(&mut tx, &ctx, org)
                .await
                .map_err(map)?;
            tx.commit().await.map_err(internal)?;
            // Then what its identity providers report (ADR-161).
            summary.providers = self
                .access_map_provider_sync(&ctx, org)
                .await
                .map_err(internal)?;
            let mut row = json!(summary);
            row["orgId"] = json!(org);
            row["orgName"] = json!(name);
            done.push(row);
        }
        Ok(json!({ "synced": done.len(), "organizations": done }))
    }

    /// Runs `f` in the run's organization and below, as a workflow, once
    /// Compliance is on there.
    async fn grc_write<T: serde::Serialize>(
        &self,
        org_id: Uuid,
        f: impl AsyncFnOnce(&mut sqlx::PgConnection, &RequestContext) -> Result<T, GrcError>,
    ) -> Result<Json, Json> {
        self.require_grc(org_id).await?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let done = f(&mut tx, &ctx).await.map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(done))
    }

    /// `core.grc.request_evidence`: asks a client for evidence of a
    /// control (`evidence.requested`).
    pub(crate) async fn grc_request_evidence(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let program = required_id(input, "program_id")?;
        let request = huxley_grc::requests::RequestInput {
            control_id: required_id(input, "control_id")?,
            title: words(input, "title")?.unwrap_or_default(),
            instructions: words(input, "instructions")?,
            contact_id: id(input, "contact_id")?,
            due_on: date(input, "due_on")?,
        };
        self.grc_write(org_id, async |tx, ctx| {
            huxley_grc::requests::create(tx, ctx, program, &request).await
        })
        .await
    }

    /// `core.grc.request_signoff`: asks a client to sign off a program's
    /// matrix (`grc.signoff_requested`).
    pub(crate) async fn grc_request_signoff(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let program = required_id(input, "program_id")?;
        self.grc_write(org_id, async |tx, ctx| {
            huxley_grc::signoffs::request(tx, ctx, program).await?;
            huxley_grc::signoffs::status(tx, program).await
        })
        .await
    }

    /// `core.grc.request_risk_acceptance`: asks a client contact to accept
    /// a risk (`risk_acceptance.requested`).
    pub(crate) async fn grc_request_risk_acceptance(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let risk = required_id(input, "risk_id")?;
        let request = huxley_grc::risks::AcceptanceRequest {
            contact_id: required_id(input, "contact_id")?,
            statement: words(input, "statement")?.unwrap_or_default(),
            expires_on: date(input, "expires_on")?
                .ok_or_else(|| error("input", "expires_on is required"))?,
        };
        self.grc_write(org_id, async |tx, ctx| {
            huxley_grc::risks::request_acceptance(tx, ctx, risk, &request).await
        })
        .await
    }

    /// `core.grc.request_attestation`: asks people to read a published
    /// policy and confirm it (`policy.attestation_requested`).
    pub(crate) async fn grc_request_attestation(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let policy = required_id(input, "policy_id")?;
        let request = huxley_grc::policies::AttestationRequest {
            contact_ids: ids(input, "contact_ids")?,
            all_portal_contacts: input["all_portal_contacts"] == true
                || input["all_portal_contacts"] == "true",
            user_ids: ids(input, "user_ids")?,
            team_ids: ids(input, "team_ids")?,
        };
        if request.contact_ids.is_empty()
            && !request.all_portal_contacts
            && request.user_ids.is_empty()
            && request.team_ids.is_empty()
        {
            return Err(error(
                "input",
                "name someone to ask: contact_ids, all_portal_contacts, user_ids or team_ids",
            ));
        }
        self.grc_write(org_id, async |tx, ctx| {
            let asked =
                huxley_grc::policies::request_attestations(tx, ctx, policy, &request).await?;
            Ok(json!({ "asked": asked }))
        })
        .await
    }
}

fn required_id(input: &Json, key: &str) -> Result<Uuid, Json> {
    id(input, key)?.ok_or_else(|| error("input", format!("{key} is required")))
}

/// Ids: a list of them, or one.
fn ids(input: &Json, key: &str) -> Result<Vec<Uuid>, Json> {
    let items: Vec<&Json> = match &input[key] {
        Json::Null => return Ok(Vec::new()),
        Json::Array(items) => items.iter().collect(),
        one => vec![one],
    };
    items
        .into_iter()
        .filter(|v| v.as_str().is_none_or(|s| !s.trim().is_empty()))
        .map(|v| {
            v.as_str()
                .and_then(|s| s.trim().parse().ok())
                .ok_or_else(|| error("input", format!("{key} is a list of ids")))
        })
        .collect()
}

/// An optional text input.
fn words(input: &Json, key: &str) -> Result<Option<String>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::String(s) if s.trim().is_empty() => Ok(None),
        Json::String(s) => Ok(Some(s.clone())),
        _ => Err(error("input", format!("{key} is text"))),
    }
}

/// A `YYYY-MM-DD` date input, if given.
fn date(input: &Json, key: &str) -> Result<Option<Date>, Json> {
    let bad = || error("input", format!("{key} is a date, YYYY-MM-DD"));
    match &input[key] {
        Json::Null => Ok(None),
        Json::String(s) if s.trim().is_empty() => Ok(None),
        Json::String(s) => {
            let format = time::macros::format_description!("[year]-[month]-[day]");
            Date::parse(s.trim(), &format).map(Some).map_err(|_| bad())
        }
        _ => Err(bad()),
    }
}
