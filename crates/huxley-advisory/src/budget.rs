//! Technology budgets and the asset lifecycle forecast (ADR-110).
//!
//! - **Lifecycle:** each asset type's rule says when it's due for
//!   replacement (an age, and/or its warranty's end) and what replaces it
//!   (a catalog product's price, or a set cost). The forecast lists a
//!   client's assets coming due, and can draft recommendations for them.
//! - **Budget:** computed by quarter, not stored, from the client's active
//!   agreements, the roadmap's recommendations, the lifecycle forecast and
//!   lines kept by hand; in two scenarios, *minimum* (what's committed or
//!   unavoidable) and *recommended* (also what's proposed). Actuals are
//!   what's been invoiced and what accepted quotes commit to.

use std::collections::BTreeMap;

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, Month, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::date;
use crate::plans::{check_quarter, quarter_of, quarters};
use crate::{AdvisoryError, AdvisoryResult, required, text};

/// A quarter as a number that orders and subtracts.
fn q_index(q: &str) -> i32 {
    let y: i32 = q[..4].parse().unwrap_or(0);
    let n: i32 = q[6..].parse().unwrap_or(1);
    y * 4 + n - 1
}

fn add_years(d: Date, years: i32) -> Date {
    let y = d.year() + years;
    Date::from_calendar_date(y, d.month(), d.day())
        .or_else(|_| Date::from_calendar_date(y, Month::February, 28))
        .unwrap_or(d)
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleRule {
    pub asset_type_id: Uuid,
    pub asset_type: String,
    pub replace_after_years: Option<i32>,
    pub at_warranty_end: bool,
    pub replacement_product_id: Option<Uuid>,
    pub replacement_product: Option<String>,
    #[schema(value_type = Option<String>)]
    pub replacement_cost: Option<Decimal>,
    /// What one replacement costs: the product's price, else the set cost.
    #[schema(value_type = Option<String>)]
    pub unit_cost: Option<Decimal>,
}

const RULES: &str = "SELECT t.id AS asset_type_id, t.name AS asset_type, r.replace_after_years, \
        coalesce(r.at_warranty_end, false) AS at_warranty_end, r.replacement_product_id, p.name AS replacement_product, \
        r.replacement_cost, coalesce(p.price::numeric(14, 2), r.replacement_cost) AS unit_cost \
     FROM cmdb_asset_types t LEFT JOIN adv_lifecycle_rules r ON r.asset_type_id = t.id \
       LEFT JOIN catalog_products p ON p.id = r.replacement_product_id";

pub async fn rules(conn: &mut PgConnection) -> AdvisoryResult<Vec<LifecycleRule>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{RULES} WHERE t.archived_at IS NULL ORDER BY t.position, t.name"
    )))
    .fetch_all(conn)
    .await?)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LifecycleRuleInput {
    #[serde(default)]
    pub replace_after_years: Option<i32>,
    #[serde(default)]
    pub at_warranty_end: bool,
    #[serde(default)]
    pub replacement_product_id: Option<Uuid>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub replacement_cost: Option<Decimal>,
}

/// Sets an asset type's rule (neither an age nor the warranty: never due).
pub async fn save_rule(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    asset_type: Uuid,
    input: &LifecycleRuleInput,
) -> AdvisoryResult<LifecycleRule> {
    if input
        .replace_after_years
        .is_some_and(|y| !(1..=20).contains(&y))
    {
        return Err(AdvisoryError::invalid("replaceAfterYears", "1 to 20 years"));
    }
    if input.replacement_cost.is_some_and(|c| c < Decimal::ZERO) {
        return Err(AdvisoryError::invalid("replacementCost", "zero or more"));
    }
    if let Some(p) = input.replacement_product_id {
        let ok: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM catalog_products WHERE id = $1)")
                .bind(p)
                .fetch_one(&mut *conn)
                .await?;
        if !ok {
            return Err(AdvisoryError::invalid(
                "replacementProductId",
                "no such product",
            ));
        }
    }
    let done = sqlx::query(
        "INSERT INTO adv_lifecycle_rules (asset_type_id, replace_after_years, at_warranty_end, replacement_product_id, \
            replacement_cost) SELECT id, $2, $3, $4, $5 FROM cmdb_asset_types WHERE id = $1 \
         ON CONFLICT (asset_type_id) DO UPDATE SET replace_after_years = EXCLUDED.replace_after_years, \
            at_warranty_end = EXCLUDED.at_warranty_end, replacement_product_id = EXCLUDED.replacement_product_id, \
            replacement_cost = EXCLUDED.replacement_cost, updated_at = now()",
    )
    .bind(asset_type)
    .bind(input.replace_after_years)
    .bind(input.at_warranty_end)
    .bind(input.replacement_product_id)
    .bind(input.replacement_cost)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(AdvisoryError::NotFound);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_lifecycle_rule.saved")
            .target("cmdb_asset_type", asset_type)
            .details(json!({ "years": input.replace_after_years, "atWarrantyEnd": input.at_warranty_end })),
    )
    .await?;
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{RULES} WHERE t.id = $1")))
        .bind(asset_type)
        .fetch_optional(conn)
        .await?
        .ok_or(AdvisoryError::NotFound)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DueBecause {
    Age,
    Warranty,
}

/// An asset coming due for replacement.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleItem {
    pub asset_id: Uuid,
    pub name: String,
    pub asset_type_id: Uuid,
    pub asset_type: String,
    pub model: String,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub purchased_on: Option<Date>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub warranty_ends_on: Option<Date>,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub due_on: Date,
    pub because: DueBecause,
    /// Already past due.
    pub overdue: bool,
    pub quarter: String,
    #[schema(value_type = Option<String>)]
    pub cost: Option<Decimal>,
}

#[derive(sqlx::FromRow)]
struct AssetRow {
    id: Uuid,
    name: String,
    asset_type_id: Uuid,
    asset_type: String,
    model: String,
    purchased_on: Option<Date>,
    warranty_ends_on: Option<Date>,
    replace_after_years: Option<i32>,
    at_warranty_end: bool,
    unit_cost: Option<Decimal>,
}

/// The client's assets due for replacement on or before `through`.
pub async fn forecast(
    conn: &mut PgConnection,
    org: Uuid,
    through: Date,
) -> AdvisoryResult<Vec<LifecycleItem>> {
    let rows: Vec<AssetRow> = sqlx::query_as(
        "SELECT a.id, a.name, t.id AS asset_type_id, t.name AS asset_type, a.model, a.purchased_on, a.warranty_ends_on, \
            r.replace_after_years, r.at_warranty_end, coalesce(p.price::numeric(14, 2), r.replacement_cost) AS unit_cost \
         FROM assets a JOIN cmdb_asset_types t ON t.id = a.type_id \
           JOIN adv_lifecycle_rules r ON r.asset_type_id = t.id LEFT JOIN catalog_products p ON p.id = r.replacement_product_id \
         WHERE a.org_id = $1 AND a.status IN ('active', 'maintenance', 'in_stock') LIMIT 10000",
    )
    .bind(org)
    .fetch_all(conn)
    .await?;
    let today = OffsetDateTime::now_utc().date();
    let mut out: Vec<LifecycleItem> = rows
        .into_iter()
        .filter_map(|a| {
            let by_age = a
                .replace_after_years
                .zip(a.purchased_on)
                .map(|(y, p)| (add_years(p, y), DueBecause::Age));
            let by_warranty = a
                .warranty_ends_on
                .filter(|_| a.at_warranty_end)
                .map(|w| (w, DueBecause::Warranty));
            let (due_on, because) = match (by_age, by_warranty) {
                (Some(x), Some(y)) => {
                    if y.0 < x.0 {
                        y
                    } else {
                        x
                    }
                }
                (Some(x), None) | (None, Some(x)) => x,
                (None, None) => return None,
            };
            (due_on <= through).then(|| LifecycleItem {
                asset_id: a.id,
                name: a.name,
                asset_type_id: a.asset_type_id,
                asset_type: a.asset_type,
                model: a.model,
                purchased_on: a.purchased_on,
                warranty_ends_on: a.warranty_ends_on,
                overdue: due_on < today,
                quarter: quarter_of(due_on.max(today)),
                due_on,
                because,
                cost: a.unit_cost,
            })
        })
        .collect();
    out.sort_by(|a, b| a.due_on.cmp(&b.due_on).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

/// Drafts one recommendation per asset type and quarter coming due within
/// `years`, unless an open one for it is already there. Returns how many.
pub async fn recommend_replacements(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    years: i32,
) -> AdvisoryResult<usize> {
    let today = OffsetDateTime::now_utc().date();
    let items = forecast(&mut *conn, org, add_years(today, years.clamp(1, 5))).await?;
    let mut groups: BTreeMap<(String, String), Vec<&LifecycleItem>> = BTreeMap::new();
    for i in &items {
        groups
            .entry((i.quarter.clone(), i.asset_type.clone()))
            .or_default()
            .push(i);
    }
    let mut made = 0;
    for ((quarter, kind), list) in groups {
        let n = list.len();
        let title = format!(
            "Replace {n} {} due in Q{} {}",
            if n == 1 {
                kind.to_lowercase()
            } else {
                format!("{} assets", kind.to_lowercase())
            },
            &quarter[6..],
            &quarter[..4]
        );
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM adv_recommendations WHERE org_id = $1 AND source = 'asset' AND title = $2 \
               AND status IN ('draft', 'proposed', 'approved', 'deferred'))",
        )
        .bind(org)
        .bind(&title)
        .fetch_one(&mut *conn)
        .await?;
        if exists {
            continue;
        }
        let names: Vec<&str> = list.iter().take(20).map(|i| i.name.as_str()).collect();
        let description = format!(
            "{} {} past {} or due by then: {}{}. Older equipment fails more often, runs slower and costs more to support.",
            n,
            if n == 1 { "is" } else { "are" },
            if list.iter().all(|i| i.because == DueBecause::Warranty) {
                "warranty"
            } else {
                "its planned life"
            },
            names.join(", "),
            if n > 20 { ", and others" } else { "" },
        );
        let cost: Decimal = list.iter().filter_map(|i| i.cost).sum();
        let overdue = list.iter().any(|i| i.overdue);
        sqlx::query(
            "INSERT INTO adv_recommendations (id, org_id, title, description, category, source, priority, one_time_cost, \
                target_quarter, effort, created_by) VALUES ($1, $2, $3, $4, 'Hardware replacement', 'asset', $5, $6, $7, $8, $9)",
        )
        .bind(huxley_core::new_id())
        .bind(org)
        .bind(&title)
        .bind(&description)
        .bind(if overdue { "high" } else { "medium" })
        .bind(cost)
        .bind(&quarter)
        .bind(if n > 10 { "large" } else if n > 3 { "medium" } else { "small" })
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await?;
        made += 1;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_recommendation.suggested")
            .org(org)
            .details(json!({ "fromLifecycle": made })),
    )
    .await?;
    Ok(made)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Scenario {
    Minimum,
    Recommended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = BudgetSource)]
pub enum LineSource {
    Agreement,
    Recommendation,
    Lifecycle,
    Manual,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BudgetLine {
    pub category: String,
    pub source: LineSource,
    pub title: String,
    /// The agreement, recommendation, asset type or budget item.
    pub ref_id: Uuid,
    /// The minimum scenario includes it (the recommended one always does).
    pub scenario: Scenario,
    /// One amount per quarter.
    #[schema(value_type = Vec<String>)]
    pub amounts: Vec<Decimal>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    pub quarters: Vec<String>,
    pub currency: String,
    pub lines: Vec<BudgetLine>,
    #[schema(value_type = Vec<String>)]
    pub minimum: Vec<Decimal>,
    #[schema(value_type = Vec<String>)]
    pub recommended: Vec<Decimal>,
    /// Invoiced in each quarter (approved and sent invoices).
    #[schema(value_type = Vec<String>)]
    pub invoiced: Vec<Decimal>,
    /// Committed by quotes accepted in each quarter (one-time lines, and
    /// recurring lines for the quarter).
    #[schema(value_type = Vec<String>)]
    pub committed: Vec<Decimal>,
    /// Recommendations not in any quarter, so not in the budget.
    pub unscheduled: i64,
}

fn zeros(n: usize) -> Vec<Decimal> {
    vec![Decimal::ZERO; n]
}

#[derive(sqlx::FromRow)]
struct AgreementRow {
    id: Uuid,
    name: String,
    starts_on: Date,
    ends_on: Option<Date>,
    monthly: Decimal,
}

#[derive(sqlx::FromRow)]
struct RecRow {
    id: Uuid,
    title: String,
    category: Option<String>,
    status: String,
    quarter: Option<String>,
    one_time_cost: Decimal,
    recurring_cost: Decimal,
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: Uuid,
    category: String,
    title: String,
    quarter: String,
    one_time_cost: Decimal,
    recurring_cost: Decimal,
    scenario: Scenario,
}

/// The client's budget for `years` (1 to 5) from `from` (default this
/// quarter).
#[allow(clippy::too_many_lines)] // one pass per source, in order
/// What the caller may read about a client beyond advisory itself: a budget
/// or review leaves out what draws on modules they can't read, rather than
/// showing it through advisory.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)] // one answer per module, each independent
pub struct Reach {
    /// Agreements (`agreement:read`): managed services lines.
    pub agreements: bool,
    /// Assets (`asset:read`): the replacement forecast.
    pub assets: bool,
    /// Invoices (`billing:read`): what was invoiced.
    pub invoices: bool,
    /// Quotes (`sales:read`): what accepted quotes committed.
    pub quotes: bool,
    /// Tickets (`ticket:read`): a review's service section.
    pub tickets: bool,
    /// Client health (`crm:read`): a review's health section.
    pub health: bool,
    /// Compliance and risk (`grc:read`): a review's security section.
    pub compliance: bool,
}

impl Reach {
    /// Everything (system work).
    #[must_use]
    pub const fn all() -> Self {
        Self {
            agreements: true,
            assets: true,
            invoices: true,
            quotes: true,
            tickets: true,
            health: true,
            compliance: true,
        }
    }
}

#[allow(clippy::too_many_lines)] // one query per part, in order
pub async fn budget(
    conn: &mut PgConnection,
    org: Uuid,
    from: Option<&str>,
    years: usize,
    reach: Reach,
) -> AdvisoryResult<Budget> {
    let today = OffsetDateTime::now_utc().date();
    let from = check_quarter("from", from)?.unwrap_or_else(|| quarter_of(today));
    let qs = quarters(&from, years.clamp(1, 5) * 4);
    let n = qs.len();
    let first = q_index(&qs[0]);
    let slot = |q: &str| usize::try_from(q_index(q) - first).ok().filter(|i| *i < n);
    let three = Decimal::from(3);
    let mut lines = Vec::new();

    // Agreements: their lines' monthly value, each quarter they're active.
    let agreements: Vec<AgreementRow> = if reach.agreements {
        sqlx::query_as(
        "SELECT a.id, a.name, a.starts_on, a.ends_on, \
            coalesce(sum(l.quantity * coalesce(l.unit_price, p.price, 0) \
                / CASE l.billing WHEN 'quarterly' THEN 3 WHEN 'annual' THEN 12 ELSE 1 END), 0)::numeric(14, 2) AS monthly \
         FROM contract_agreements a LEFT JOIN contract_lines l ON l.agreement_id = a.id \
           LEFT JOIN catalog_products p ON p.id = l.product_id \
         WHERE a.org_id = $1 AND a.status = 'active' GROUP BY a.id",
        )
        .bind(org)
        .fetch_all(&mut *conn)
        .await?
    } else {
        Vec::new()
    };
    for a in agreements.into_iter().filter(|a| a.monthly > Decimal::ZERO) {
        let mut amounts = zeros(n);
        let (start, end) = (
            q_index(&quarter_of(a.starts_on)),
            a.ends_on.map(|e| q_index(&quarter_of(e))),
        );
        for (i, q) in qs.iter().enumerate() {
            let at = q_index(q);
            if at >= start && end.is_none_or(|e| at <= e) {
                amounts[i] = a.monthly * three;
            }
        }
        lines.push(BudgetLine {
            category: "Managed services".into(),
            source: LineSource::Agreement,
            title: a.name,
            ref_id: a.id,
            scenario: Scenario::Minimum,
            amounts,
        });
    }

    // The roadmap: one-time in its quarter, recurring from then on.
    let recs: Vec<RecRow> = sqlx::query_as(
        "SELECT r.id, r.title, r.category, r.status, coalesce(r.target_quarter, i.start_quarter) AS quarter, \
            r.one_time_cost, r.recurring_cost \
         FROM adv_recommendations r LEFT JOIN adv_initiatives i ON i.id = r.initiative_id \
         WHERE r.org_id = $1 AND r.status IN ('proposed', 'approved', 'deferred', 'done')",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    let mut unscheduled = 0;
    for r in recs {
        let Some(q) = r.quarter.as_deref() else {
            unscheduled += 1;
            continue;
        };
        let at = q_index(q) - first;
        let mut amounts = zeros(n);
        if let Some(i) = slot(q) {
            amounts[i] += r.one_time_cost;
        }
        for (i, amount) in amounts.iter_mut().enumerate() {
            if i64::try_from(i).unwrap_or(i64::MAX) >= i64::from(at) {
                *amount += r.recurring_cost * three;
            }
        }
        if amounts.iter().all(Decimal::is_zero) {
            continue;
        }
        lines.push(BudgetLine {
            category: r.category.unwrap_or_else(|| "Projects".into()),
            source: LineSource::Recommendation,
            title: r.title,
            ref_id: r.id,
            scenario: if matches!(r.status.as_str(), "approved" | "done") {
                Scenario::Minimum
            } else {
                Scenario::Recommended
            },
            amounts,
        });
    }

    // Lifecycle: replacements due, per asset type (overdue ones now). Assets
    // already in a replacement recommendation are counted there instead.
    let end = {
        let last = &qs[n - 1];
        let y: i32 = last[..4].parse().unwrap_or(today.year());
        let m = u8::try_from(q_index(last) % 4 * 3 + 3).unwrap_or(12);
        Date::from_calendar_date(y, Month::try_from(m).unwrap_or(Month::December), 1)
            .map_or(today, |d| d.replace_day(28).unwrap_or(d))
    };
    let planned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM adv_recommendations WHERE org_id = $1 AND source = 'asset' \
           AND status IN ('proposed', 'approved', 'deferred', 'done'))",
    )
    .bind(org)
    .fetch_one(&mut *conn)
    .await?;
    if !planned && reach.assets {
        let mut by_type: BTreeMap<(String, Uuid), Vec<Decimal>> = BTreeMap::new();
        for item in forecast(&mut *conn, org, end).await? {
            let amounts = by_type
                .entry((item.asset_type.clone(), item.asset_type_id))
                .or_insert_with(|| zeros(n));
            let i = slot(&item.quarter).unwrap_or(0);
            amounts[i] += item.cost.unwrap_or_default();
        }
        for ((kind, id), amounts) in by_type {
            if amounts.iter().all(Decimal::is_zero) {
                continue;
            }
            lines.push(BudgetLine {
                category: "Hardware replacement".into(),
                source: LineSource::Lifecycle,
                title: format!("{kind} replacements"),
                ref_id: id,
                scenario: Scenario::Minimum,
                amounts,
            });
        }
    }

    // Lines kept by hand.
    let items: Vec<ItemRow> = sqlx::query_as(
        "SELECT id, category, title, quarter, one_time_cost, recurring_cost, scenario FROM adv_budget_items WHERE org_id = $1",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await?;
    for b in items {
        let at = q_index(&b.quarter) - first;
        let mut amounts = zeros(n);
        if let Some(i) = slot(&b.quarter) {
            amounts[i] += b.one_time_cost;
        }
        for (i, amount) in amounts.iter_mut().enumerate() {
            if i64::try_from(i).unwrap_or(i64::MAX) >= i64::from(at) {
                *amount += b.recurring_cost * three;
            }
        }
        lines.push(BudgetLine {
            category: b.category,
            source: LineSource::Manual,
            title: b.title,
            ref_id: b.id,
            scenario: b.scenario,
            amounts,
        });
    }

    lines.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.title.cmp(&b.title))
    });
    let mut minimum = zeros(n);
    let mut recommended = zeros(n);
    for l in &lines {
        for (i, a) in l.amounts.iter().enumerate() {
            recommended[i] += *a;
            if l.scenario == Scenario::Minimum {
                minimum[i] += *a;
            }
        }
    }

    // Actuals.
    let mut invoiced = zeros(n);
    let rows: Vec<(Date, Decimal)> = if reach.invoices {
        sqlx::query_as(
        "SELECT i.issued_on, coalesce(sum(l.quantity * l.unit_price), 0)::numeric(14, 2) FROM billing_invoices i \
           JOIN billing_invoice_lines l ON l.invoice_id = i.id \
         WHERE i.org_id = $1 AND i.status IN ('approved', 'sent') AND i.issued_on IS NOT NULL GROUP BY i.id",
        )
        .bind(org)
        .fetch_all(&mut *conn)
        .await?
    } else {
        Vec::new()
    };
    for (d, total) in rows {
        if let Some(i) = slot(&quarter_of(d)) {
            invoiced[i] += total;
        }
    }
    let mut committed = zeros(n);
    let rows: Vec<(OffsetDateTime, String, Decimal)> = if reach.quotes {
        sqlx::query_as(
        "SELECT q.decided_at, l.billing, \
            sum(l.quantity * l.unit_price * (1 - l.discount_pct / 100))::numeric(14, 2) \
         FROM sales_quotes q JOIN sales_quote_lines l ON l.quote_id = q.id \
         WHERE q.org_id = $1 AND q.status = 'accepted' AND q.decided_at IS NOT NULL AND l.kind = 'item' \
           AND (NOT l.optional OR l.selected) GROUP BY q.id, l.billing",
        )
        .bind(org)
        .fetch_all(&mut *conn)
        .await?
    } else {
        Vec::new()
    };
    for (at, billing, total) in rows {
        let Some(i) = slot(&quarter_of(at.date())) else {
            continue;
        };
        let per_quarter = match billing.as_str() {
            "monthly" => total * three,
            "annual" => total / Decimal::from(4),
            _ => total,
        };
        if billing == "one_time" {
            committed[i] += total;
        } else {
            for c in committed.iter_mut().skip(i) {
                *c += per_quarter;
            }
        }
    }

    let currency: Option<String> = sqlx::query_scalar(
        "SELECT currency FROM contract_agreements WHERE org_id = $1 AND status = 'active' LIMIT 1",
    )
    .bind(org)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(Budget {
        quarters: qs,
        currency: currency.unwrap_or_else(|| "USD".into()),
        lines,
        minimum,
        recommended,
        invoiced,
        committed,
        unscheduled,
    })
}

/// The budget as CSV: a row per line, a column per quarter.
#[must_use]
pub fn csv(b: &Budget) -> String {
    fn cell(s: &str) -> String {
        let s = if s.starts_with(['=', '+', '-', '@']) {
            format!("'{s}")
        } else {
            s.to_owned()
        };
        if s.contains([',', '"', '\n']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    }
    let mut out = String::from("Category,Source,Item,Scenario");
    for q in &b.quarters {
        out.push(',');
        out.push_str(q);
    }
    out.push_str(",Total\n");
    let row = |out: &mut String, cols: [&str; 4], amounts: &[Decimal]| {
        out.push_str(&cols.map(cell).join(","));
        for a in amounts {
            out.push(',');
            out.push_str(&a.round_dp(2).to_string());
        }
        out.push(',');
        out.push_str(
            &amounts
                .iter()
                .copied()
                .sum::<Decimal>()
                .round_dp(2)
                .to_string(),
        );
        out.push('\n');
    };
    for l in &b.lines {
        let source = match l.source {
            LineSource::Agreement => "Agreement",
            LineSource::Recommendation => "Recommendation",
            LineSource::Lifecycle => "Lifecycle",
            LineSource::Manual => "Budget item",
        };
        let scenario = match l.scenario {
            Scenario::Minimum => "Minimum",
            Scenario::Recommended => "Recommended",
        };
        row(
            &mut out,
            [&l.category, source, &l.title, scenario],
            &l.amounts,
        );
    }
    row(&mut out, ["Total", "", "Minimum", ""], &b.minimum);
    row(&mut out, ["Total", "", "Recommended", ""], &b.recommended);
    row(&mut out, ["Actual", "", "Invoiced", ""], &b.invoiced);
    row(
        &mut out,
        ["Actual", "", "Committed by accepted quotes", ""],
        &b.committed,
    );
    out
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BudgetItemInput {
    pub category: String,
    pub title: String,
    pub quarter: String,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub one_time_cost: Option<Decimal>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub recurring_cost: Option<Decimal>,
    #[serde(default)]
    pub scenario: Option<Scenario>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct BudgetItem {
    pub id: Uuid,
    pub org_id: Uuid,
    pub category: String,
    pub title: String,
    pub quarter: String,
    #[schema(value_type = String)]
    pub one_time_cost: Decimal,
    #[schema(value_type = String)]
    pub recurring_cost: Decimal,
    pub scenario: Scenario,
    pub notes: Option<String>,
}

pub async fn items(conn: &mut PgConnection, org: Uuid) -> AdvisoryResult<Vec<BudgetItem>> {
    Ok(sqlx::query_as(
        "SELECT id, org_id, category, title, quarter, one_time_cost, recurring_cost, scenario, notes \
         FROM adv_budget_items WHERE org_id = $1 ORDER BY quarter, lower(category), lower(title)",
    )
    .bind(org)
    .fetch_all(conn)
    .await?)
}

pub async fn item_org(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM adv_budget_items WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn add_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org: Uuid,
    input: &BudgetItemInput,
) -> AdvisoryResult<BudgetItem> {
    let category = required("category", &input.category, 100)?;
    let title = required("title", &input.title, 200)?;
    let quarter = check_quarter("quarter", Some(&input.quarter))?
        .ok_or_else(|| AdvisoryError::invalid("quarter", "required"))?;
    let notes = text("notes", input.notes.as_deref(), 2_000)?;
    let one = input.one_time_cost.unwrap_or_default();
    let rec = input.recurring_cost.unwrap_or_default();
    if one < Decimal::ZERO || rec < Decimal::ZERO {
        return Err(AdvisoryError::invalid("oneTimeCost", "zero or more"));
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO adv_budget_items (id, org_id, category, title, quarter, one_time_cost, recurring_cost, scenario, notes, \
            created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(org)
    .bind(&category)
    .bind(&title)
    .bind(&quarter)
    .bind(one)
    .bind(rec)
    .bind(input.scenario.unwrap_or(Scenario::Minimum))
    .bind(&notes)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_budget_item.added")
            .org(org)
            .target("advisory_budget_item", id)
            .details(json!({ "title": title, "quarter": quarter })),
    )
    .await?;
    items(conn, org)
        .await?
        .into_iter()
        .find(|i| i.id == id)
        .ok_or(AdvisoryError::NotFound)
}

pub async fn delete_item(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> AdvisoryResult<()> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM adv_budget_items WHERE id = $1 RETURNING org_id, title")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, title) = row.ok_or(AdvisoryError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_budget_item.deleted")
            .org(org)
            .target("advisory_budget_item", id)
            .details(json!({ "title": title })),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarters_index_in_order() {
        assert_eq!(q_index("2027-Q1") - q_index("2026-Q4"), 1);
        assert_eq!(q_index("2028-Q3") - q_index("2027-Q3"), 4);
        assert_eq!(
            add_years(time::macros::date!(2024 - 02 - 29), 1),
            time::macros::date!(2025 - 02 - 28)
        );
    }

    #[test]
    fn csv_escapes_and_totals() {
        let b = Budget {
            quarters: vec!["2027-Q1".into(), "2027-Q2".into()],
            currency: "USD".into(),
            lines: vec![BudgetLine {
                category: "Projects".into(),
                source: LineSource::Recommendation,
                title: "=cmd, \"quoted\"".into(),
                ref_id: Uuid::nil(),
                scenario: Scenario::Recommended,
                amounts: vec![Decimal::from(100), Decimal::from(50)],
            }],
            minimum: zeros(2),
            recommended: vec![Decimal::from(100), Decimal::from(50)],
            invoiced: zeros(2),
            committed: zeros(2),
            unscheduled: 0,
        };
        let out = csv(&b);
        let mut lines = out.lines();
        assert_eq!(
            lines.next(),
            Some("Category,Source,Item,Scenario,2027-Q1,2027-Q2,Total")
        );
        assert_eq!(
            lines.next(),
            Some("Projects,Recommendation,\"'=cmd, \"\"quoted\"\"\",Recommended,100,50,150")
        );
    }
}
