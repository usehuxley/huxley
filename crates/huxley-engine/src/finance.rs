//! Finance steps (sc-333 slice 6, ADR-011): billing runs, sending invoices
//! for review and to accounting, expense reports to accounting, card
//! transactions from a bank, a person's team leads, and reading
//! agreements and their usage. Each works at the run's organization or
//! below, as a workflow. Accounting settings and mappings sit on the
//! provider, above a client, so those steps check the record is below the
//! run's organization and then work in system scope, as the API does.

use huxley_billing::BillingError;
use huxley_contracts::ContractsError;
use huxley_core::{RequestContext, Via};
use huxley_db::{OrgScope, begin_scoped};
use huxley_expenses::ExpenseError;
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::Engine;
use crate::hooks::{given, parse, required_id};
use crate::triage::internal;
use crate::walk::error;

fn billing(e: BillingError) -> Json {
    match e {
        BillingError::NotFound => error("not_found", "there's no such record here"),
        BillingError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        BillingError::Conflict(m) => error("conflict", m),
        other => internal(other),
    }
}

fn expenses(e: ExpenseError) -> Json {
    match e {
        ExpenseError::NotFound => error("not_found", "there's no such record here"),
        ExpenseError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        ExpenseError::Conflict(m) => error("conflict", m),
        other => internal(other),
    }
}

fn contracts(e: ContractsError) -> Json {
    match e {
        ContractsError::NotFound => error("not_found", "there's no such agreement here"),
        ContractsError::Invalid { field, message } => error("input", format!("{field}: {message}")),
        ContractsError::Conflict(m) => error("conflict", m),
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

impl Engine {
    /// Runs `f` in `scope`, as a workflow.
    async fn finance_tx<T: serde::Serialize>(
        &self,
        scope: OrgScope,
        f: impl AsyncFnOnce(&mut PgConnection, &RequestContext) -> Result<T, Json>,
    ) -> Result<Json, Json> {
        let mut tx = begin_scoped(self.db(), &scope).await.map_err(internal)?;
        let ctx = RequestContext::system(Via::Workflow);
        let done = f(&mut tx, &ctx).await?;
        tx.commit().await.map_err(internal)?;
        Ok(json!(done))
    }

    /// The organization of the record `sql` (selecting `org_id` by `$1`)
    /// finds, if it's at the run's organization or below.
    async fn below(&self, org_id: Uuid, sql: &'static str, id: Uuid) -> Result<Uuid, Json> {
        let subtree = self.subtree(org_id).await?;
        let found: Option<Uuid> = self
            .finance_tx(OrgScope::Orgs(subtree), async |tx, _| {
                sqlx::query_scalar::<_, Uuid>(sql)
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(internal)
            })
            .await
            .map(|v| serde_json::from_value(v).unwrap_or_default())?;
        found.ok_or_else(|| error("not_found", "there's no such record here"))
    }

    /// Runs one of the finance steps.
    #[allow(clippy::too_many_lines)] // one arm per step
    pub(crate) async fn finance_step(
        &self,
        step_type: &str,
        org_id: Uuid,
        input: &Json,
    ) -> Result<Json, Json> {
        match step_type {
            "core.invoice.request_sync" => {
                let invoice = required_id(input, "invoice_id")?;
                let at = self
                    .below(
                        org_id,
                        "SELECT org_id FROM billing_invoices WHERE id = $1",
                        invoice,
                    )
                    .await?;
                self.require_on(huxley_billing::MODULE, "Invoicing", at)
                    .await?;
                self.finance_tx(OrgScope::System, async |tx, ctx| {
                    huxley_billing::sync::request(tx, ctx, invoice)
                        .await
                        .map_err(billing)
                })
                .await
            }
            "core.invoice.submit_for_review" => {
                let invoice = required_id(input, "invoice_id")?;
                let at = self
                    .below(
                        org_id,
                        "SELECT org_id FROM billing_invoices WHERE id = $1",
                        invoice,
                    )
                    .await?;
                self.require_on(huxley_billing::MODULE, "Invoicing", at)
                    .await?;
                let subtree = self.subtree(org_id).await?;
                self.finance_tx(OrgScope::Orgs(subtree), async |tx, ctx| {
                    huxley_billing::review::submit(tx, ctx, invoice, None)
                        .await
                        .map_err(billing)
                })
                .await
            }
            "core.billing.run" => {
                let subtree = self.subtree(org_id).await?;
                let provider = Self::org_in(input, &subtree)?.unwrap_or(org_id);
                self.require_on(huxley_billing::MODULE, "Invoicing", provider)
                    .await?;
                let today = OffsetDateTime::now_utc().date();
                let from =
                    date(input, "from")?.unwrap_or_else(|| today.replace_day(1).unwrap_or(today));
                let to = date(input, "to")?.unwrap_or(today);
                let clients = match &input["client_ids"] {
                    Json::Null => None,
                    Json::Array(items) => Some(
                        items
                            .iter()
                            .map(|v| {
                                v.as_str()
                                    .and_then(|s| s.parse::<Uuid>().ok())
                                    .filter(|id| subtree.contains(id))
                                    .ok_or_else(|| {
                                        error(
                                            "input",
                                            "client_ids are clients at the run's organization or below",
                                        )
                                    })
                            })
                            .collect::<Result<Vec<_>, _>>()?,
                    ),
                    _ => return Err(error("input", "client_ids is a list of ids")),
                };
                let run = huxley_billing::generate::RunInput {
                    org_id: provider,
                    from,
                    to,
                    clients,
                };
                // As the API does: what's billable is gathered in system
                // scope, below the provider.
                self.finance_tx(OrgScope::System, async |tx, ctx| {
                    huxley_billing::generate::run(tx, ctx, &run)
                        .await
                        .map_err(billing)
                })
                .await
            }
            "core.expense.request_sync" => {
                let report = required_id(input, "report_id")?;
                let at = self
                    .below(
                        org_id,
                        "SELECT org_id FROM exp_reports WHERE id = $1",
                        report,
                    )
                    .await?;
                self.require_on(huxley_expenses::MODULE, "Expenses", at)
                    .await?;
                self.finance_tx(OrgScope::System, async |tx, ctx| {
                    huxley_billing::expense_sync::request(tx, ctx, report)
                        .await
                        .map_err(billing)
                })
                .await
            }
            "core.expense.import_card_transactions" => {
                let subtree = self.subtree(org_id).await?;
                let target = Self::org_in(input, &subtree)?.unwrap_or(org_id);
                self.require_on(huxley_expenses::MODULE, "Expenses", target)
                    .await?;
                let rows: Vec<huxley_expenses::cards::CardRow> = match &input["rows"] {
                    Json::Array(items) => items
                        .iter()
                        .map(|row| {
                            parse(given(
                                row,
                                &[
                                    "posted_on",
                                    "description",
                                    "merchant",
                                    "amount",
                                    "currency",
                                    "card_last4",
                                    "external_id",
                                    "user_id",
                                ],
                            ))
                        })
                        .collect::<Result<_, _>>()?,
                    _ => return Err(error("input", "rows is a list of transactions")),
                };
                self.finance_tx(OrgScope::System, async |tx, ctx| {
                    huxley_expenses::cards::import(tx, ctx, target, &rows)
                        .await
                        .map_err(expenses)
                })
                .await
            }
            "core.team.leads" => {
                let user = required_id(input, "user_id")?;
                let leads: Vec<Uuid> = self
                    .finance_tx(OrgScope::System, async |tx, _| {
                        sqlx::query_scalar::<_, Uuid>(
                            "SELECT DISTINCT l.user_id FROM team_members m \
                               JOIN team_members l ON l.team_id = m.team_id AND l.lead \
                               JOIN users u ON u.id = l.user_id AND u.status = 'active' \
                              WHERE m.user_id = $1 AND l.user_id <> $1 ORDER BY l.user_id",
                        )
                        .bind(user)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(internal)
                    })
                    .await
                    .map(|v| serde_json::from_value(v).unwrap_or_default())?;
                Ok(json!({
                    "leads": leads,
                    "recipients": leads.iter().map(|u| format!("user:{u}")).collect::<Vec<_>>(),
                    "total": leads.len(),
                }))
            }
            "core.contract.get" | "core.contract.usage" => {
                let agreement = required_id(input, "agreement_id")?;
                let at = self
                    .below(
                        org_id,
                        "SELECT org_id FROM contract_agreements WHERE id = $1",
                        agreement,
                    )
                    .await?;
                self.require_on(huxley_contracts::MODULE, "Agreements", at)
                    .await?;
                let subtree = self.subtree(org_id).await?;
                if step_type == "core.contract.get" {
                    return self
                        .finance_tx(OrgScope::Orgs(subtree), async |tx, _| {
                            huxley_contracts::agreements::get(tx, agreement)
                                .await
                                .map_err(contracts)
                        })
                        .await;
                }
                let today = OffsetDateTime::now_utc().date();
                let from =
                    date(input, "from")?.unwrap_or_else(|| today.replace_day(1).unwrap_or(today));
                let to = date(input, "to")?.unwrap_or(today);
                if to < from {
                    return Err(error("input", "to is before from"));
                }
                let approved_only =
                    input["approved_only"] == true || input["approved_only"] == "true";
                self.finance_tx(OrgScope::Orgs(subtree), async |tx, _| {
                    huxley_contracts::coverage::usage(tx, agreement, from, to, approved_only)
                        .await
                        .map_err(contracts)
                })
                .await
            }
            other => Err(error(
                "unsupported",
                format!("{other} isn't a finance step"),
            )),
        }
    }
}
