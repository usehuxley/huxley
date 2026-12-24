//! Expense steps (ADR-080): reading a receipt with AI.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_ai::{Attachment, Purpose, Request};
use huxley_db::{OrgScope, begin_scoped};
use huxley_expenses::entries::{self, Reading};
use serde_json::{Value as Json, json};
use uuid::Uuid;

use crate::Engine;
use crate::triage::{id, internal};
use crate::walk::error;

/// The largest receipt sent to the AI provider.
const MAX_RECEIPT_BYTES: usize = 10 * 1024 * 1024;

const SYSTEM: &str = "You read receipts and invoices for expense claims. Give the total paid (tax included) and \
    the tax as plain decimal numbers without currency symbols, the ISO 4217 currency code, the date of purchase \
    as YYYY-MM-DD, the merchant's name, and a few words on what was bought. Use null for anything you can't \
    read with confidence; never guess.";

/// The answer's shape: every field a string or null.
fn schema() -> Json {
    let field = json!({ "type": ["string", "null"] });
    json!({
        "type": "object",
        "properties": {
            "amount": field, "tax": field, "currency": field, "spentOn": field, "vendor": field, "description": field
        },
        "required": ["amount", "tax", "currency", "spentOn", "vendor", "description"],
        "additionalProperties": false
    })
}

impl Engine {
    /// `core.expense.read_receipt`: has AI read an expense's receipt and
    /// keeps what it read beside the entry, for the person to confirm.
    /// Output: the reading.
    pub(crate) async fn read_receipt(
        &self,
        org_id: Uuid,
        run_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(internal)?;
        let on = huxley_modules::is_active_at(&mut tx, huxley_expenses::MODULE, org_id)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        if !on {
            return Err(error("module_disabled", "Expenses are turned off"));
        }
        let expense =
            id(input, "expense_id")?.ok_or_else(|| error("input", "expense_id is required"))?;
        let storage = self
            .payloads
            .storage()
            .ok_or_else(|| error("unavailable", "receipts need object storage"))?
            .clone();
        let subtree = self.subtree(org_id).await?;
        let scope = OrgScope::Orgs(subtree);
        let mut tx = begin_scoped(self.db(), &scope).await.map_err(internal)?;
        let found = entries::receipt_for_reading(&mut tx, &storage, expense)
            .await
            .map_err(|e| match e {
                huxley_expenses::ExpenseError::NotFound => {
                    error("not_found", "no such expense here")
                }
                other => internal(other),
            })?;
        tx.commit().await.map_err(internal)?;
        let Some((media_type, data)) = found else {
            return Err(error("input", "the expense has no receipt"));
        };
        if data.len() > MAX_RECEIPT_BYTES {
            return Err(error("input", "the receipt is too large to read"));
        }
        let request = Request {
            system: Some(SYSTEM.to_owned()),
            prompt: "Read this receipt.".to_owned(),
            schema: Some(schema()),
            max_tokens: 0,
            attachment: Some(Attachment {
                media_type,
                base64: STANDARD.encode(&data),
            }),
        };
        let purpose = Purpose {
            feature: "expenses",
            run_id: Some(run_id),
        };
        let read = self
            .ai_complete(org_id, purpose, input, &request)
            .await
            .map(|(done, _)| done);
        let mut tx = begin_scoped(self.db(), &scope).await.map_err(internal)?;
        let outcome = match &read {
            Ok(done) => {
                let reading: Reading = done
                    .data
                    .clone()
                    .and_then(|d| serde_json::from_value(d).ok())
                    .unwrap_or_default();
                entries::record_reading(&mut tx, expense, Ok(&reading))
                    .await
                    .map_err(internal)?;
                Ok(json!(reading))
            }
            Err(e) => {
                let message = e["message"].as_str().unwrap_or("the AI call failed");
                entries::record_reading(&mut tx, expense, Err(message))
                    .await
                    .map_err(internal)?;
                Err(e.clone())
            }
        };
        tx.commit().await.map_err(internal)?;
        outcome
    }
}

impl Engine {
    /// `core.expense.report_decide`: records the decision on a submitted
    /// expense report (one in the run's organization or below).
    pub(crate) async fn expense_report_decide(
        &self,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        use huxley_expenses::reports::{self, Decision};
        let report =
            id(input, "report_id")?.ok_or_else(|| error("input", "report_id is required"))?;
        let bad = || {
            error(
                "input",
                "decision is approved, changes_requested or rejected",
            )
        };
        let decision = match &input["decision"] {
            Json::Bool(true) => Decision::Approved,
            Json::Bool(false) => Decision::Rejected,
            Json::String(s) => Decision::parse(s).ok_or_else(bad)?,
            _ => return Err(bad()),
        };
        let by = input["by"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Expense approval");
        let subtree = self.subtree(org_id).await?;
        let mut tx = begin_scoped(self.db(), &OrgScope::Orgs(subtree))
            .await
            .map_err(internal)?;
        let ctx = huxley_core::RequestContext::system(huxley_core::Via::Workflow);
        let r = reports::decide(
            &mut tx,
            &ctx,
            report,
            decision,
            by,
            input["comment"].as_str(),
        )
        .await
        .map_err(|e| match e {
            huxley_expenses::ExpenseError::NotFound => {
                error("not_found", "no such expense report here")
            }
            huxley_expenses::ExpenseError::Conflict(m) => error("conflict", &m),
            huxley_expenses::ExpenseError::Invalid { field, message } => {
                error("input", format!("{field}: {message}"))
            }
            other => internal(other),
        })?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(r))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_field_is_required_and_nullable() {
        let s = super::schema();
        assert_eq!(s["required"].as_array().unwrap().len(), 6);
        assert_eq!(s["properties"]["vendor"]["type"][1], "null");
    }
}
