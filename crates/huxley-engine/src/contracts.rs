//! The `contracts` module's steps (`core.contract.*`): renewing an
//! agreement whose term has ended, and changing its status and terms.

use huxley_contracts::ContractsError;
use huxley_contracts::agreements::AgreementStatus;
use huxley_contracts::renewals::{self, TermsChange};
use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Value as Json, json};
use time::Date;
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

fn map(e: ContractsError) -> Json {
    match e {
        ContractsError::NotFound => error("not_found", "there's no such agreement here"),
        ContractsError::Conflict(m) => error("conflict", &m),
        ContractsError::VersionConflict => error("conflict", e.to_string()),
        ContractsError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        other => internal(other),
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

/// A true-or-false input, if given.
fn flag(input: &Json, key: &str) -> Result<Option<bool>, Json> {
    match &input[key] {
        Json::Null => Ok(None),
        Json::Bool(b) => Ok(Some(*b)),
        Json::String(s) if s == "true" || s == "false" => Ok(Some(s == "true")),
        Json::String(s) if s.trim().is_empty() => Ok(None),
        _ => Err(error("input", format!("{key} is true or false"))),
    }
}

impl Engine {
    async fn require_contracts(&self, org_id: Uuid) -> Result<(), Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_contracts::MODULE, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if on {
            Ok(())
        } else {
            Err(error("module_disabled", "Agreements are turned off"))
        }
    }

    /// `core.contract.renew`: rolls an agreement whose term has ended on to
    /// its next term (an agreement at the run's organization or below).
    pub(crate) async fn contract_renew(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        self.require_contracts(org_id).await?;
        let agreement =
            id(input, "agreement_id")?.ok_or_else(|| error("input", "agreement_id is required"))?;
        let ends_on = date(input, "ends_on")?;
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let today = time::OffsetDateTime::now_utc().date();
        let renewed = renewals::renew(&mut tx, &ctx, agreement, today, ends_on)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(renewed))
    }

    /// `core.contract.update`: changes an agreement's status and terms (an
    /// agreement at the run's organization or below).
    pub(crate) async fn contract_update(&self, org_id: Uuid, input: &Json) -> Result<Json, Json> {
        self.require_contracts(org_id).await?;
        let agreement =
            id(input, "agreement_id")?.ok_or_else(|| error("input", "agreement_id is required"))?;
        let bad_status = || error("input", "status is draft, active or cancelled");
        let status = match &input["status"] {
            Json::Null => None,
            Json::String(s) => match s.trim() {
                "" => None,
                "draft" => Some(AgreementStatus::Draft),
                "active" => Some(AgreementStatus::Active),
                "cancelled" => Some(AgreementStatus::Cancelled),
                _ => return Err(bad_status()),
            },
            _ => return Err(bad_status()),
        };
        let renewal_notice_days = match &input["renewal_notice_days"] {
            Json::Null => None,
            Json::String(s) if s.trim().is_empty() => None,
            v => Some(
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                    .and_then(|d| i32::try_from(d).ok())
                    .ok_or_else(|| error("input", "renewal_notice_days is 0 to 365"))?,
            ),
        };
        let notes = match &input["notes"] {
            Json::Null => None,
            Json::String(s) => Some(s.clone()),
            other => Some(other.to_string()),
        };
        let change = TermsChange {
            status,
            ends_on: date(input, "ends_on")?,
            auto_renew: flag(input, "auto_renew")?,
            renewal_notice_days,
            notes,
        };
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let updated = renewals::update_terms(&mut tx, &ctx, agreement, &change)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(updated))
    }
}
