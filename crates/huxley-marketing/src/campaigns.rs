//! Campaigns: a marketing effort run by a provider organization, with a
//! type, a status, dates, an owner, money (budget, actual cost, expected
//! revenue) and members.
//!
//! - Numbers show as `CMP-<n>`.
//! - Leads and opportunities name their source campaign; [`results`] sums
//!   them up into the campaign's ROI.
//! - Raises `marketing.campaign.created`, `.updated` and `.status_changed`.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    MarketingError, MarketingResult, currency, invalid, money, plain, plain_opt, required,
};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = CampaignKind)]
pub enum Kind {
    #[default]
    Email,
    Event,
    Webinar,
    Advertising,
    Content,
    Other,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = CampaignStatus)]
pub enum Status {
    #[default]
    Planned,
    Active,
    Completed,
    Cancelled,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Active => "active",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Campaign {
    pub id: Uuid,
    /// The provider organization running it.
    pub org_id: Uuid,
    pub org_name: String,
    /// `CMP-` and this number.
    pub number: i64,
    pub name: String,
    pub kind: Kind,
    pub status: Status,
    #[serde(with = "crate::date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub starts_on: Option<Date>,
    #[serde(with = "crate::date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub ends_on: Option<Date>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    pub description: String,
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub budget: Decimal,
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub actual_cost: Decimal,
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub expected_revenue: Decimal,
    pub currency: String,
    /// How many contacts are in it.
    pub members: i64,
    /// How many of them responded (responded, registered, attended or converted).
    pub responded: i64,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CampaignInput {
    pub name: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub status: Status,
    #[serde(default, with = "crate::date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub starts_on: Option<Date>,
    #[serde(default, with = "crate::date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub ends_on: Option<Date>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default)]
    pub description: String,
    #[serde(default, deserialize_with = "money")]
    #[schema(value_type = Option<String>)]
    pub budget: Decimal,
    #[serde(default, deserialize_with = "money")]
    #[schema(value_type = Option<String>)]
    pub actual_cost: Decimal,
    #[serde(default, deserialize_with = "money")]
    #[schema(value_type = Option<String>)]
    pub expected_revenue: Decimal,
    #[serde(default = "usd")]
    pub currency: String,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

fn usd() -> String {
    "USD".into()
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Filter {
    pub status: Option<Status>,
    pub kind: Option<Kind>,
    pub owner_id: Option<Uuid>,
    /// In the name, or the number.
    pub q: Option<String>,
}

/// A campaign as a choice (for an opportunity's or lead's source campaign).
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = CampaignOption)]
pub struct Choice {
    pub id: Uuid,
    pub number: i64,
    pub name: String,
    pub status: Status,
}

const RESPONDED: &str = "('responded', 'registered', 'attended', 'converted')";

fn select() -> String {
    format!(
        "SELECT c.id, c.org_id, o.name AS org_name, c.number, c.name, c.kind, c.status, \
            c.starts_on, c.ends_on, c.owner_id, u.display_name AS owner_name, c.description, \
            c.budget, c.actual_cost, c.expected_revenue, c.currency, \
            (SELECT count(*) FROM marketing_campaign_members m WHERE m.campaign_id = c.id) AS members, \
            (SELECT count(*) FROM marketing_campaign_members m \
              WHERE m.campaign_id = c.id AND m.status IN {RESPONDED}) AS responded, \
            c.version, c.created_at, c.updated_at \
       FROM marketing_campaigns c \
       JOIN organizations o ON o.id = c.org_id \
       LEFT JOIN users u ON u.id = c.owner_id"
    )
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Campaign> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{} WHERE c.id = $1", select())))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)
}

/// The organization a campaign belongs to (run in system scope).
pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Uuid> {
    sqlx::query_scalar("SELECT org_id FROM marketing_campaigns WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(MarketingError::NotFound)
}

/// Campaigns you can see: active and planned first, then the rest; newest
/// first within each (at most 1000).
pub async fn list(conn: &mut PgConnection, filter: &Filter) -> MarketingResult<Vec<Campaign>> {
    let q = filter
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| {
            let n = q.trim_start_matches(['C', 'c', 'M', 'm', 'P', 'p', '-']);
            if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() {
                n.to_owned()
            } else {
                q.to_owned()
            }
        });
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{} WHERE ($1::text IS NULL OR c.status = $1) \
            AND ($2::text IS NULL OR c.kind = $2) \
            AND ($3::uuid IS NULL OR c.owner_id = $3) \
            AND ($4::text IS NULL OR c.name ILIKE '%' || $4 || '%' OR c.number::text = $4) \
          ORDER BY c.status NOT IN ('active', 'planned'), c.starts_on DESC NULLS FIRST, c.created_at DESC \
          LIMIT 1000",
        select()
    )))
    .bind(filter.status)
    .bind(filter.kind)
    .bind(filter.owner_id)
    .bind(q)
    .fetch_all(conn)
    .await?)
}

/// Campaigns to choose from as a source: not cancelled, newest first.
pub async fn choices(conn: &mut PgConnection) -> MarketingResult<Vec<Choice>> {
    Ok(sqlx::query_as(
        "SELECT id, number, name, status FROM marketing_campaigns \
          WHERE status <> 'cancelled' ORDER BY created_at DESC LIMIT 500",
    )
    .fetch_all(conn)
    .await?)
}

struct Checked {
    name: String,
    currency: String,
}

fn check(input: &CampaignInput) -> MarketingResult<Checked> {
    for (field, v) in [
        ("budget", input.budget),
        ("actualCost", input.actual_cost),
        ("expectedRevenue", input.expected_revenue),
    ] {
        if v < Decimal::ZERO {
            return invalid(field, "can't be negative");
        }
    }
    if let (Some(s), Some(e)) = (input.starts_on, input.ends_on)
        && e < s
    {
        return invalid("endsOn", "on or after the start");
    }
    if input.description.chars().count() > 8000 {
        return invalid("description", "at most 8000 characters");
    }
    Ok(Checked {
        name: required("name", &input.name, 200)?,
        currency: currency(&input.currency)?,
    })
}

async fn emit(
    conn: &mut PgConnection,
    event: &'static str,
    c: &Campaign,
    previous: Option<Status>,
) -> MarketingResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(c.org_id),
            subject_type: "campaign",
            subject_id: c.id,
            payload: json!({
                "campaignId": c.id,
                "number": c.number,
                "name": c.name,
                "kind": c.kind,
                "status": c.status,
                "previousStatus": previous,
                "ownerId": c.owner_id,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Creates a campaign run by the provider organization `org_id`.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &CampaignInput,
) -> MarketingResult<Campaign> {
    let c = check(input)?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO marketing_campaigns (id, org_id, name, kind, status, starts_on, ends_on, owner_id, \
            description, budget, actual_cost, expected_revenue, currency, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(id)
    .bind(org_id)
    .bind(&c.name)
    .bind(input.kind)
    .bind(input.status)
    .bind(input.starts_on)
    .bind(input.ends_on)
    .bind(input.owner_id.or_else(|| ctx.actor.id()))
    .bind(&input.description)
    .bind(input.budget)
    .bind(input.actual_cost)
    .bind(input.expected_revenue)
    .bind(&c.currency)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let campaign = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.campaign_created")
            .org(org_id)
            .target("campaign", id)
            .details(json!({ "name": campaign.name, "kind": campaign.kind })),
    )
    .await?;
    emit(&mut *conn, "marketing.campaign.created", &campaign, None).await?;
    Ok(campaign)
}

/// Changes a campaign.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &CampaignInput,
) -> MarketingResult<Campaign> {
    let c = check(input)?;
    let current = get(&mut *conn, id).await?;
    let version = input
        .version
        .ok_or_else(|| MarketingError::Invalid("version", "required".into()))?;
    let done = sqlx::query(
        "UPDATE marketing_campaigns SET name = $3, kind = $4, status = $5, starts_on = $6, ends_on = $7, \
            owner_id = $8, description = $9, budget = $10, actual_cost = $11, expected_revenue = $12, \
            currency = $13, version = version + 1, updated_at = now() \
          WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version)
    .bind(&c.name)
    .bind(input.kind)
    .bind(input.status)
    .bind(input.starts_on)
    .bind(input.ends_on)
    .bind(input.owner_id)
    .bind(&input.description)
    .bind(input.budget)
    .bind(input.actual_cost)
    .bind(input.expected_revenue)
    .bind(&c.currency)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(MarketingError::VersionConflict);
    }
    let campaign = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.campaign_updated")
            .org(campaign.org_id)
            .target("campaign", id)
            .details(json!({
                "name": campaign.name,
                "status": campaign.status,
                "previousStatus": current.status,
            })),
    )
    .await?;
    emit(&mut *conn, "marketing.campaign.updated", &campaign, None).await?;
    if current.status != campaign.status {
        emit(
            &mut *conn,
            "marketing.campaign.status_changed",
            &campaign,
            Some(current.status),
        )
        .await?;
    }
    Ok(campaign)
}

/// Deletes a campaign and its members. Leads and opportunities keep going
/// without a source campaign.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> MarketingResult<()> {
    let campaign = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM marketing_campaigns WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.campaign_deleted")
            .org(campaign.org_id)
            .target("campaign", id)
            .details(json!({ "name": campaign.name, "members": campaign.members })),
    )
    .await?;
    Ok(())
}

/// How many members a campaign has in each status.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct StatusCount {
    pub status: String,
    pub count: i64,
}

/// How a campaign did: its members by status, and (for those who see
/// sales) what it brought in.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = CampaignResults)]
pub struct Results {
    pub members: Vec<StatusCount>,
    /// Null without the sales module or `sales:read`.
    pub sales: Option<SalesResults>,
}

/// What a campaign brought in: its leads and opportunities, the value won,
/// and the return on what it cost.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = CampaignSalesResults)]
pub struct SalesResults {
    pub leads: i64,
    pub opportunities: i64,
    pub open: i64,
    pub won: i64,
    pub lost: i64,
    /// Won first-year value: one-time plus twelve months of recurring.
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub won_value: Decimal,
    /// Open first-year value.
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub pipeline_value: Decimal,
    #[serde(serialize_with = "plain")]
    #[schema(value_type = String)]
    pub actual_cost: Decimal,
    /// Actual cost over leads, when there are leads.
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub cost_per_lead: Option<Decimal>,
    /// (Won value − actual cost) ÷ actual cost, as a percentage, when there's a cost.
    #[serde(serialize_with = "plain_opt")]
    #[schema(value_type = Option<String>)]
    pub roi_percent: Option<Decimal>,
    pub currency: String,
    /// Opportunities in another currency than the campaign's, left out of the values.
    pub other_currency: i64,
}

/// Member counts by status (no sales figures).
pub async fn member_counts(conn: &mut PgConnection, id: Uuid) -> MarketingResult<Vec<StatusCount>> {
    Ok(sqlx::query_as(
        "SELECT status, count(*) AS count FROM marketing_campaign_members \
          WHERE campaign_id = $1 GROUP BY status ORDER BY status",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// The campaign's results; with `sales`, from the leads and opportunities
/// you can see.
pub async fn results(conn: &mut PgConnection, id: Uuid, sales: bool) -> MarketingResult<Results> {
    let campaign = get(&mut *conn, id).await?;
    let members = member_counts(&mut *conn, id).await?;
    Ok(Results {
        members,
        sales: if sales {
            Some(sales_results(conn, &campaign).await?)
        } else {
            None
        },
    })
}

async fn sales_results(
    conn: &mut PgConnection,
    campaign: &Campaign,
) -> MarketingResult<SalesResults> {
    let id = campaign.id;
    let leads: i64 = sqlx::query_scalar("SELECT count(*) FROM sales_leads WHERE campaign_id = $1")
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    let (opportunities, open, won, lost, won_value, pipeline_value, other_currency): (
        i64,
        i64,
        i64,
        i64,
        Decimal,
        Decimal,
        i64,
    ) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE currency = $2), \
                count(*) FILTER (WHERE currency = $2 AND status = 'open'), \
                count(*) FILTER (WHERE currency = $2 AND status = 'won'), \
                count(*) FILTER (WHERE currency = $2 AND status = 'lost'), \
                coalesce(sum(amount + 12 * recurring) FILTER (WHERE currency = $2 AND status = 'won'), 0), \
                coalesce(sum(amount + 12 * recurring) FILTER (WHERE currency = $2 AND status = 'open'), 0), \
                count(*) FILTER (WHERE currency <> $2) \
           FROM sales_opportunities WHERE campaign_id = $1",
    )
    .bind(id)
    .bind(&campaign.currency)
    .fetch_one(&mut *conn)
    .await?;
    let cost = campaign.actual_cost;
    Ok(SalesResults {
        leads,
        opportunities,
        open,
        won,
        lost,
        won_value,
        pipeline_value,
        actual_cost: cost,
        cost_per_lead: (leads > 0 && cost > Decimal::ZERO)
            .then(|| (cost / Decimal::from(leads)).round_dp(2)),
        roi_percent: (cost > Decimal::ZERO)
            .then(|| ((won_value - cost) / cost * Decimal::ONE_HUNDRED).round_dp(1)),
        currency: campaign.currency.clone(),
        other_currency,
    })
}
