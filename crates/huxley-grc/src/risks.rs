//! Risk management (ADR-101): the register, scoring, treatment, reviews,
//! and client risk acceptance.
//!
//! - **Matrices** (instance-wide) set the likelihood and impact levels,
//!   the bands a score (likelihood × impact) falls in, and the appetite:
//!   risks scoring above it need treatment.
//! - **Risks** belong to an organization (optionally to one of its
//!   compliance programs), scored inherent (before treatment) and residual
//!   (after), with a treatment, linked controls and assets, and a review
//!   interval.
//! - **Acceptance:** a client contact accepts a risk in the portal, in the
//!   business terms staff wrote; it lapses on a date and the risk comes back
//!   for review.

use std::fmt::Write as _;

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

use crate::programs::date;
use crate::{GrcError, GrcResult, required, text};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = RiskLevel)]
pub struct Level {
    pub value: i16,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = RiskBand)]
pub struct Band {
    pub min: i32,
    pub max: i32,
    pub label: String,
    /// How it's shown: success, warning or danger.
    pub tone: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RiskMatrix {
    pub id: Uuid,
    pub name: String,
    #[sqlx(json)]
    pub likelihood: Vec<Level>,
    #[sqlx(json)]
    pub impact: Vec<Level>,
    #[sqlx(json)]
    pub bands: Vec<Band>,
    pub appetite: i32,
    pub is_default: bool,
}

impl RiskMatrix {
    fn band(&self, score: i32) -> Option<&Band> {
        self.bands.iter().find(|b| (b.min..=b.max).contains(&score))
    }

    fn score(&self, likelihood: i16, impact: i16) -> Score {
        let value = i32::from(likelihood) * i32::from(impact);
        let band = self.band(value);
        Score {
            likelihood,
            impact,
            value,
            band: band.map(|b| b.label.clone()),
            tone: band.map(|b| b.tone.clone()),
        }
    }

    fn check(&self, field: &str, likelihood: i16, impact: i16) -> GrcResult<()> {
        let ok = |levels: &[Level], v: i16| levels.iter().any(|l| l.value == v);
        if !ok(&self.likelihood, likelihood) || !ok(&self.impact, impact) {
            return Err(GrcError::invalid(
                field,
                format!(
                    "likelihood and impact must be levels of the {} matrix",
                    self.name
                ),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RiskMatrixInput {
    pub name: String,
    pub likelihood: Vec<Level>,
    pub impact: Vec<Level>,
    pub bands: Vec<Band>,
    pub appetite: i32,
    #[serde(default)]
    pub is_default: bool,
}

fn check_levels(field: &str, levels: &[Level]) -> GrcResult<()> {
    if !(2..=10).contains(&levels.len()) {
        return Err(GrcError::invalid(field, "2 to 10 levels"));
    }
    for (i, l) in levels.iter().enumerate() {
        if usize::try_from(l.value).ok() != Some(i + 1) {
            return Err(GrcError::invalid(
                field,
                "levels are numbered 1, 2, 3… in order",
            ));
        }
        required(field, &l.label, 60)?;
    }
    Ok(())
}

fn check_matrix(input: &RiskMatrixInput) -> GrcResult<String> {
    let name = required("name", &input.name, 100)?;
    check_levels("likelihood", &input.likelihood)?;
    check_levels("impact", &input.impact)?;
    let top = i32::try_from(input.likelihood.len() * input.impact.len()).unwrap_or(i32::MAX);
    if input.bands.is_empty() {
        return Err(GrcError::invalid("bands", "at least one band"));
    }
    for b in &input.bands {
        required("bands", &b.label, 40)?;
        if b.min > b.max || b.min < 1 || b.max > top {
            return Err(GrcError::invalid(
                "bands",
                format!("each band is within 1 to {top}"),
            ));
        }
        if !matches!(
            b.tone.as_str(),
            "success" | "warning" | "danger" | "info" | "neutral"
        ) {
            return Err(GrcError::invalid(
                "bands",
                "tone is success, warning, danger, info or neutral",
            ));
        }
    }
    if !(0..=top).contains(&input.appetite) {
        return Err(GrcError::invalid("appetite", format!("0 to {top}")));
    }
    Ok(name)
}

const MATRIX: &str =
    "SELECT id, name, likelihood, impact, bands, appetite, is_default FROM grc_risk_matrices";

pub async fn matrices(conn: &mut PgConnection) -> GrcResult<Vec<RiskMatrix>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{MATRIX} ORDER BY is_default DESC, name"
    )))
    .fetch_all(conn)
    .await?)
}

pub async fn matrix(conn: &mut PgConnection, id: Uuid) -> GrcResult<RiskMatrix> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{MATRIX} WHERE id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

async fn default_matrix(conn: &mut PgConnection) -> GrcResult<RiskMatrix> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{MATRIX} ORDER BY is_default DESC, name LIMIT 1"
    )))
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| GrcError::Conflict("there's no risk matrix".into()))
}

#[allow(clippy::single_match_else)] // adding and changing read better side by side
/// Adds a matrix, or (with `id`) changes one. Levels can't drop below
/// what risks on the matrix use.
pub async fn save_matrix(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Option<Uuid>,
    input: &RiskMatrixInput,
) -> GrcResult<RiskMatrix> {
    let name = check_matrix(input)?;
    let id = match id {
        Some(id) => {
            let used: (Option<i16>, Option<i16>) = sqlx::query_as(
                "SELECT max(greatest(inherent_likelihood, coalesce(residual_likelihood, 0))), \
                    max(greatest(inherent_impact, coalesce(residual_impact, 0))) FROM grc_risks WHERE matrix_id = $1",
            )
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
            let len = |v: &[Level]| i16::try_from(v.len()).unwrap_or(i16::MAX);
            if used.0.is_some_and(|m| m > len(&input.likelihood))
                || used.1.is_some_and(|m| m > len(&input.impact))
            {
                return Err(GrcError::Conflict(
                    "risks use levels this change would remove; rescore them first".into(),
                ));
            }
            let done = sqlx::query(
                "UPDATE grc_risk_matrices SET name = $2, likelihood = $3, impact = $4, bands = $5, appetite = $6 \
                 WHERE id = $1",
            )
            .bind(id)
            .bind(&name)
            .bind(json!(input.likelihood))
            .bind(json!(input.impact))
            .bind(json!(input.bands))
            .bind(input.appetite)
            .execute(&mut *conn)
            .await?;
            if done.rows_affected() == 0 {
                return Err(GrcError::NotFound);
            }
            id
        }
        None => {
            let id = huxley_core::new_id();
            sqlx::query(
                "INSERT INTO grc_risk_matrices (id, name, likelihood, impact, bands, appetite) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(id)
            .bind(&name)
            .bind(json!(input.likelihood))
            .bind(json!(input.impact))
            .bind(json!(input.bands))
            .bind(input.appetite)
            .execute(&mut *conn)
            .await?;
            id
        }
    };
    if input.is_default {
        sqlx::query("UPDATE grc_risk_matrices SET is_default = (id = $1)")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_risk_matrix.saved")
            .target("grc_risk_matrix", id)
            .details(json!({ "name": name, "appetite": input.appetite })),
    )
    .await?;
    matrix(conn, id).await
}

/// A score on a matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = RiskScore)]
pub struct Score {
    pub likelihood: i16,
    pub impact: i16,
    /// Likelihood × impact.
    pub value: i32,
    pub band: Option<String>,
    pub tone: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Treatment {
    Mitigate,
    Transfer,
    Avoid,
    Accept,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RiskStatus)]
pub enum Status {
    Identified,
    Treating,
    /// A client accepted it (set by their acceptance).
    Accepted,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RiskSource)]
pub enum Source {
    Manual,
    Finding,
    ControlTest,
    Recommendation,
    Incident,
    /// Raised from an access map node (ADR-160): `source_ref` is the node.
    AccessMap,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = RiskControlRef)]
pub struct ControlRef {
    pub id: Uuid,
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = RiskAssetRef)]
pub struct AssetRef {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = RiskAcceptanceStatus)]
pub enum AcceptanceStatus {
    Requested,
    Accepted,
    Declined,
    Withdrawn,
    Expired,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RiskAcceptance {
    pub id: Uuid,
    pub risk_id: Uuid,
    pub contact_id: Uuid,
    pub contact_name: Option<String>,
    pub statement: String,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub expires_on: Date,
    pub status: AcceptanceStatus,
    pub requested_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub signer_name: Option<String>,
    pub reason: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
}

/// A risk as stored; scored when read.
#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: Uuid,
    org_id: Uuid,
    org_name: String,
    program_id: Option<Uuid>,
    program_name: Option<String>,
    vendor_id: Option<Uuid>,
    vendor_name: Option<String>,
    matrix_id: Uuid,
    title: String,
    description: Option<String>,
    category: Option<String>,
    owner_id: Option<Uuid>,
    owner_name: Option<String>,
    inherent_likelihood: i16,
    inherent_impact: i16,
    residual_likelihood: Option<i16>,
    residual_impact: Option<i16>,
    treatment: Option<Treatment>,
    treatment_plan: Option<String>,
    transferred_to: Option<String>,
    status: Status,
    annual_loss_low: Option<Decimal>,
    annual_loss_high: Option<Decimal>,
    currency: String,
    review_interval_days: i32,
    next_review_on: Date,
    source: Source,
    source_ref: Option<Uuid>,
    version: i32,
    updated_at: OffsetDateTime,
    #[sqlx(json)]
    controls: Vec<ControlRef>,
    #[sqlx(json)]
    assets: Vec<AssetRef>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Risk {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub program_id: Option<Uuid>,
    pub program_name: Option<String>,
    /// The vendor it's about, if any.
    pub vendor_id: Option<Uuid>,
    pub vendor_name: Option<String>,
    pub matrix_id: Uuid,
    pub title: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    pub inherent: Score,
    pub residual: Option<Score>,
    /// Residual when scored, else inherent.
    pub current: Score,
    /// Whether the current score is above the matrix's appetite.
    pub over_appetite: bool,
    pub treatment: Option<Treatment>,
    pub treatment_plan: Option<String>,
    pub transferred_to: Option<String>,
    pub status: Status,
    #[schema(value_type = Option<String>)]
    pub annual_loss_low: Option<Decimal>,
    #[schema(value_type = Option<String>)]
    pub annual_loss_high: Option<Decimal>,
    pub currency: String,
    pub review_interval_days: i32,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub next_review_on: Date,
    pub review_due: bool,
    pub source: Source,
    pub source_ref: Option<Uuid>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub controls: Vec<ControlRef>,
    pub assets: Vec<AssetRef>,
}

fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

impl Row {
    fn scored(self, matrices: &[RiskMatrix]) -> Risk {
        let m = matrices.iter().find(|m| m.id == self.matrix_id);
        let score = |l: i16, i: i16| match m {
            Some(m) => m.score(l, i),
            None => Score {
                likelihood: l,
                impact: i,
                value: i32::from(l) * i32::from(i),
                band: None,
                tone: None,
            },
        };
        let inherent = score(self.inherent_likelihood, self.inherent_impact);
        let residual = self
            .residual_likelihood
            .zip(self.residual_impact)
            .map(|(l, i)| score(l, i));
        let current = residual.clone().unwrap_or_else(|| inherent.clone());
        Risk {
            over_appetite: m.is_some_and(|m| current.value > m.appetite),
            review_due: self.status != Status::Closed && self.next_review_on <= today(),
            id: self.id,
            org_id: self.org_id,
            org_name: self.org_name,
            program_id: self.program_id,
            program_name: self.program_name,
            vendor_id: self.vendor_id,
            vendor_name: self.vendor_name,
            matrix_id: self.matrix_id,
            title: self.title,
            description: self.description,
            category: self.category,
            owner_id: self.owner_id,
            owner_name: self.owner_name,
            inherent,
            residual,
            current,
            treatment: self.treatment,
            treatment_plan: self.treatment_plan,
            transferred_to: self.transferred_to,
            status: self.status,
            annual_loss_low: self.annual_loss_low,
            annual_loss_high: self.annual_loss_high,
            currency: self.currency,
            review_interval_days: self.review_interval_days,
            next_review_on: self.next_review_on,
            source: self.source,
            source_ref: self.source_ref,
            version: self.version,
            updated_at: self.updated_at,
            controls: self.controls,
            assets: self.assets,
        }
    }
}

const SELECT: &str = "SELECT r.id, r.org_id, o.name AS org_name, r.program_id, p.name AS program_name, r.vendor_id, vd.name AS vendor_name, r.matrix_id, \
        r.title, r.description, r.category, r.owner_id, u.display_name AS owner_name, r.inherent_likelihood, \
        r.inherent_impact, r.residual_likelihood, r.residual_impact, r.treatment, r.treatment_plan, r.transferred_to, \
        r.status, r.annual_loss_low, r.annual_loss_high, r.currency, r.review_interval_days, r.next_review_on, \
        r.source, r.source_ref, r.version, r.updated_at, \
        coalesce((SELECT jsonb_agg(jsonb_build_object('id', c.id, 'ref', c.ref, 'name', c.name) ORDER BY lower(c.ref)) \
            FROM grc_risk_controls rc JOIN grc_controls c ON c.id = rc.control_id WHERE rc.risk_id = r.id), '[]') AS controls, \
        coalesce((SELECT jsonb_agg(jsonb_build_object('id', a.id, 'name', a.name) ORDER BY lower(a.name)) \
            FROM grc_risk_assets ra JOIN assets a ON a.id = ra.asset_id WHERE ra.risk_id = r.id), '[]') AS assets \
     FROM grc_risks r JOIN organizations o ON o.id = r.org_id \
       LEFT JOIN grc_programs p ON p.id = r.program_id LEFT JOIN users u ON u.id = r.owner_id \
       LEFT JOIN grc_vendors vn ON vn.id = r.vendor_id LEFT JOIN vendors vd ON vd.id = vn.vendor_id";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct RiskFilter {
    pub org_id: Option<Uuid>,
    pub program_id: Option<Uuid>,
    pub vendor_id: Option<Uuid>,
    pub status: Option<Status>,
    /// Closed risks are left out unless asked for (or filtered by status).
    #[serde(default)]
    pub closed: bool,
    /// Only those above the matrix's appetite.
    #[serde(default)]
    pub over_appetite: bool,
    /// Searches the title, category and organization's name.
    pub q: Option<String>,
}

/// Risks the scope sees, highest current score first.
pub async fn list(conn: &mut PgConnection, f: &RiskFilter) -> GrcResult<Vec<Risk>> {
    let mut sql = format!("{SELECT} WHERE true");
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    if f.org_id.is_some() {
        let _ = write!(sql, " AND r.org_id = ${}", next());
    }
    if f.program_id.is_some() {
        let _ = write!(sql, " AND r.program_id = ${}", next());
    }
    if f.vendor_id.is_some() {
        let _ = write!(sql, " AND r.vendor_id = ${}", next());
    }
    if f.status.is_some() {
        let _ = write!(sql, " AND r.status = ${}", next());
    } else if !f.closed {
        sql.push_str(" AND r.status <> 'closed'");
    }
    let search = crate::search_pattern(f.q.as_deref());
    if search.is_some() {
        let n = next();
        let _ = write!(
            sql,
            " AND (r.title ILIKE ${n} OR r.category ILIKE ${n} OR o.name ILIKE ${n})"
        );
    }
    sql.push_str(" LIMIT 1000");
    let mut q = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql));
    if let Some(o) = f.org_id {
        q = q.bind(o);
    }
    if let Some(p) = f.program_id {
        q = q.bind(p);
    }
    if let Some(v) = f.vendor_id {
        q = q.bind(v);
    }
    if let Some(s) = f.status {
        q = q.bind(s);
    }
    if let Some(s) = search {
        q = q.bind(s);
    }
    let rows = q.fetch_all(&mut *conn).await?;
    let ms = matrices(conn).await?;
    let mut out: Vec<Risk> = rows
        .into_iter()
        .map(|r| r.scored(&ms))
        .filter(|r| !f.over_appetite || r.over_appetite)
        .collect();
    out.sort_by(|a, b| {
        b.current
            .value
            .cmp(&a.current.value)
            .then(a.title.cmp(&b.title))
    });
    Ok(out)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<Risk> {
    let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE r.id = $1")))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(GrcError::NotFound)?;
    let ms = matrices(conn).await?;
    Ok(row.scored(&ms))
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM grc_risks WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RiskInput {
    pub org_id: Uuid,
    #[serde(default)]
    pub program_id: Option<Uuid>,
    /// A vendor of the same organization the risk is about.
    #[serde(default)]
    pub vendor_id: Option<Uuid>,
    /// Default: the default matrix.
    #[serde(default)]
    pub matrix_id: Option<Uuid>,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    pub inherent_likelihood: i16,
    pub inherent_impact: i16,
    #[serde(default)]
    pub residual_likelihood: Option<i16>,
    #[serde(default)]
    pub residual_impact: Option<i16>,
    #[serde(default)]
    pub treatment: Option<Treatment>,
    #[serde(default)]
    pub treatment_plan: Option<String>,
    #[serde(default)]
    pub transferred_to: Option<String>,
    /// identified, treating or closed (accepted comes from the client).
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub annual_loss_low: Option<Decimal>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub annual_loss_high: Option<Decimal>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub review_interval_days: Option<i32>,
    #[serde(default)]
    pub source: Option<Source>,
    #[serde(default)]
    pub source_ref: Option<Uuid>,
    #[serde(default)]
    pub control_ids: Vec<Uuid>,
    #[serde(default)]
    pub asset_ids: Vec<Uuid>,
    /// The version read, when changing one.
    #[serde(default)]
    pub version: Option<i32>,
}

struct Clean {
    title: String,
    description: Option<String>,
    category: Option<String>,
    plan: Option<String>,
    transferred_to: Option<String>,
    currency: String,
    interval: i32,
    matrix: RiskMatrix,
}

#[allow(clippy::too_many_lines)] // one check per field, in order
async fn clean(
    conn: &mut PgConnection,
    input: &RiskInput,
    before: Option<&Risk>,
) -> GrcResult<Clean> {
    let title = required("title", &input.title, 300)?;
    let description = text("description", input.description.as_deref(), 10_000)?;
    let category = text("category", input.category.as_deref(), 100)?;
    let plan = text("treatmentPlan", input.treatment_plan.as_deref(), 10_000)?;
    let transferred_to = text("transferredTo", input.transferred_to.as_deref(), 300)?;
    let matrix = match input.matrix_id.or(before.map(|b| b.matrix_id)) {
        Some(id) => matrix(&mut *conn, id)
            .await
            .map_err(|_| GrcError::invalid("matrixId", "no such risk matrix"))?,
        None => default_matrix(&mut *conn).await?,
    };
    matrix.check(
        "inherentLikelihood",
        input.inherent_likelihood,
        input.inherent_impact,
    )?;
    match (input.residual_likelihood, input.residual_impact) {
        (Some(l), Some(i)) => matrix.check("residualLikelihood", l, i)?,
        (None, None) => {}
        _ => {
            return Err(GrcError::invalid(
                "residualLikelihood",
                "give both residual likelihood and impact, or neither",
            ));
        }
    }
    if input.treatment == Some(Treatment::Transfer) && transferred_to.is_none() {
        return Err(GrcError::invalid(
            "transferredTo",
            "say who it's transferred to",
        ));
    }
    if input.status == Some(Status::Accepted) && before.is_none_or(|b| b.status != Status::Accepted)
    {
        return Err(GrcError::invalid(
            "status",
            "a risk is accepted by the client, through a risk acceptance",
        ));
    }
    if let (Some(lo), Some(hi)) = (input.annual_loss_low, input.annual_loss_high)
        && lo > hi
    {
        return Err(GrcError::invalid(
            "annualLossHigh",
            "at least the low estimate",
        ));
    }
    if input.annual_loss_low.is_some_and(|d| d < Decimal::ZERO)
        || input.annual_loss_high.is_some_and(|d| d < Decimal::ZERO)
    {
        return Err(GrcError::invalid("annualLossLow", "zero or more"));
    }
    let currency = input
        .currency
        .as_deref()
        .map_or_else(|| "USD".to_owned(), |c| c.trim().to_ascii_uppercase());
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(GrcError::invalid(
            "currency",
            "a three-letter code, e.g. USD",
        ));
    }
    let interval = input.review_interval_days.unwrap_or(90);
    if !(7..=1095).contains(&interval) {
        return Err(GrcError::invalid("reviewIntervalDays", "7 to 1,095 days"));
    }
    if let Some(p) = input.program_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM grc_programs WHERE id = $1 AND org_id = $2)",
        )
        .bind(p)
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "programId",
                "a program of the same organization",
            ));
        }
    }
    if let Some(v) = input.vendor_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM grc_vendors WHERE id = $1 AND org_id = $2)",
        )
        .bind(v)
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "vendorId",
                "a vendor of the same organization",
            ));
        }
    }
    if input.source == Some(Source::AccessMap) {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM grc_access_nodes WHERE id = $1 AND org_id = $2)",
        )
        .bind(input.source_ref)
        .bind(input.org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(GrcError::invalid(
                "sourceRef",
                "a node of the organization's access map",
            ));
        }
    }
    if let Some(owner) = input.owner_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
            .bind(owner)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(GrcError::invalid("ownerId", "no such user"));
        }
    }
    Ok(Clean {
        title,
        description,
        category,
        plan,
        transferred_to,
        currency,
        interval,
        matrix,
    })
}

async fn link(
    conn: &mut PgConnection,
    id: Uuid,
    org: Uuid,
    controls: &[Uuid],
    assets: &[Uuid],
) -> GrcResult<()> {
    if controls.len() > 200 || assets.len() > 200 {
        return Err(GrcError::invalid(
            "controlIds",
            "at most 200 controls and 200 assets",
        ));
    }
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM grc_controls WHERE id = ANY($1)")
        .bind(controls)
        .fetch_one(&mut *conn)
        .await?;
    let mut c = controls.to_vec();
    c.sort_unstable();
    c.dedup();
    if known != i64::try_from(c.len()).unwrap_or(i64::MAX) {
        return Err(GrcError::invalid("controlIds", "no such control"));
    }
    let mut a = assets.to_vec();
    a.sort_unstable();
    a.dedup();
    let owned: i64 =
        sqlx::query_scalar("SELECT count(*) FROM assets WHERE id = ANY($1) AND org_id = $2")
            .bind(&a)
            .bind(org)
            .fetch_one(&mut *conn)
            .await?;
    if owned != i64::try_from(a.len()).unwrap_or(i64::MAX) {
        return Err(GrcError::invalid(
            "assetIds",
            "assets of the risk's organization",
        ));
    }
    sqlx::query("DELETE FROM grc_risk_controls WHERE risk_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM grc_risk_assets WHERE risk_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("INSERT INTO grc_risk_controls (risk_id, org_id, control_id) SELECT $1, $2, unnest($3::uuid[])")
        .bind(id)
        .bind(org)
        .bind(&c)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO grc_risk_assets (risk_id, org_id, asset_id) SELECT $1, $2, unnest($3::uuid[])",
    )
    .bind(id)
    .bind(org)
    .bind(&a)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn event(
    conn: &mut PgConnection,
    kind: &'static str,
    r: &Risk,
    extra: serde_json::Value,
) -> GrcResult<()> {
    let mut payload = json!({
        "riskId": r.id, "title": r.title, "score": r.current.value, "band": r.current.band,
        "overAppetite": r.over_appetite, "ownerId": r.owner_id, "programId": r.program_id,
        "link": format!("/compliance/risks/{}", r.id),
    });
    if let (Some(p), serde_json::Value::Object(e)) = (payload.as_object_mut(), extra) {
        p.extend(e);
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: kind,
            org_id: Some(r.org_id),
            subject_type: "grc_risk",
            subject_id: r.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &RiskInput,
) -> GrcResult<Risk> {
    let c = clean(&mut *conn, input, None).await?;
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_risks (id, org_id, program_id, matrix_id, title, description, category, owner_id, \
            inherent_likelihood, inherent_impact, residual_likelihood, residual_impact, treatment, treatment_plan, \
            transferred_to, status, annual_loss_low, annual_loss_high, currency, review_interval_days, next_review_on, \
            source, source_ref, created_by, vendor_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, \
            current_date + $20, $21, $22, $23, $24)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(input.program_id)
    .bind(c.matrix.id)
    .bind(&c.title)
    .bind(&c.description)
    .bind(&c.category)
    .bind(input.owner_id)
    .bind(input.inherent_likelihood)
    .bind(input.inherent_impact)
    .bind(input.residual_likelihood)
    .bind(input.residual_impact)
    .bind(input.treatment)
    .bind(&c.plan)
    .bind(&c.transferred_to)
    .bind(input.status.unwrap_or(Status::Identified))
    .bind(input.annual_loss_low)
    .bind(input.annual_loss_high)
    .bind(&c.currency)
    .bind(c.interval)
    .bind(input.source.unwrap_or(Source::Manual))
    .bind(input.source_ref)
    .bind(ctx.actor.id())
    .bind(input.vendor_id)
    .execute(&mut *conn)
    .await?;
    link(
        &mut *conn,
        id,
        input.org_id,
        &input.control_ids,
        &input.asset_ids,
    )
    .await?;
    let r = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_risk.created")
            .org(r.org_id)
            .target("grc_risk", id)
            .details(json!({ "title": r.title, "score": r.current.value })),
    )
    .await?;
    event(&mut *conn, "risk.created", &r, json!({})).await?;
    Ok(r)
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &RiskInput,
) -> GrcResult<Risk> {
    let before = get(&mut *conn, id).await?;
    if before.org_id != input.org_id {
        return Err(GrcError::invalid(
            "orgId",
            "a risk stays with its organization",
        ));
    }
    if input.version.is_some_and(|v| v != before.version) {
        return Err(GrcError::Conflict(
            "someone else changed this risk; reload it".into(),
        ));
    }
    let c = clean(&mut *conn, input, Some(&before)).await?;
    sqlx::query(
        "UPDATE grc_risks SET program_id = $2, matrix_id = $3, title = $4, description = $5, category = $6, \
            owner_id = $7, inherent_likelihood = $8, inherent_impact = $9, residual_likelihood = $10, \
            residual_impact = $11, treatment = $12, treatment_plan = $13, transferred_to = $14, status = $15, \
            annual_loss_low = $16, annual_loss_high = $17, currency = $18, review_interval_days = $19, \
            vendor_id = $20, version = version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(input.program_id)
    .bind(c.matrix.id)
    .bind(&c.title)
    .bind(&c.description)
    .bind(&c.category)
    .bind(input.owner_id)
    .bind(input.inherent_likelihood)
    .bind(input.inherent_impact)
    .bind(input.residual_likelihood)
    .bind(input.residual_impact)
    .bind(input.treatment)
    .bind(&c.plan)
    .bind(&c.transferred_to)
    .bind(input.status.unwrap_or(before.status))
    .bind(input.annual_loss_low)
    .bind(input.annual_loss_high)
    .bind(&c.currency)
    .bind(c.interval)
    .bind(input.vendor_id)
    .execute(&mut *conn)
    .await?;
    link(
        &mut *conn,
        id,
        input.org_id,
        &input.control_ids,
        &input.asset_ids,
    )
    .await?;
    let r = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_risk.updated")
            .org(r.org_id)
            .target("grc_risk", id)
            .details(json!({ "title": r.title, "score": r.current.value, "was": before.current.value, "status": r.status })),
    )
    .await?;
    if r.current.value != before.current.value {
        event(
            &mut *conn,
            "risk.score_changed",
            &r,
            json!({ "was": before.current.value }),
        )
        .await?;
    }
    Ok(r)
}

/// Records a review: the next one is due a review interval from today.
pub async fn reviewed(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    note: Option<&str>,
) -> GrcResult<Risk> {
    let note = text("note", note, 2_000)?;
    let done = sqlx::query(
        "UPDATE grc_risks SET next_review_on = current_date + review_interval_days, updated_at = now(), \
            version = version + 1 WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(GrcError::NotFound);
    }
    let r = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_risk.reviewed")
            .org(r.org_id)
            .target("grc_risk", id)
            .details(json!({ "note": note, "next": r.next_review_on.to_string() })),
    )
    .await?;
    Ok(r)
}

/// Removes a risk entirely.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> GrcResult<()> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM grc_risks WHERE id = $1 RETURNING org_id, title")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org, title) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_risk.deleted")
            .org(org)
            .target("grc_risk", id)
            .details(json!({ "title": title })),
    )
    .await?;
    Ok(())
}

/// How many risks sit in each cell (by current score).
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct HeatCell {
    pub likelihood: i16,
    pub impact: i16,
    pub count: i64,
}

pub fn heat_map(risks: &[Risk]) -> Vec<HeatCell> {
    let mut cells: Vec<HeatCell> = Vec::new();
    for r in risks {
        match cells
            .iter_mut()
            .find(|c| c.likelihood == r.current.likelihood && c.impact == r.current.impact)
        {
            Some(c) => c.count += 1,
            None => cells.push(HeatCell {
                likelihood: r.current.likelihood,
                impact: r.current.impact,
                count: 1,
            }),
        }
    }
    cells
}

const ACCEPTANCE: &str = "SELECT a.id, a.risk_id, a.contact_id, \
        nullif(btrim(coalesce(c.first_name, '') || ' ' || coalesce(c.last_name, '')), '') AS contact_name, \
        a.statement, a.expires_on, a.status, u.display_name AS requested_by_name, a.requested_at, a.signer_name, \
        a.reason, a.decided_at \
     FROM grc_risk_acceptances a LEFT JOIN crm_contacts c ON c.id = a.contact_id \
       LEFT JOIN users u ON u.id = a.requested_by";

pub async fn acceptances(conn: &mut PgConnection, risk: Uuid) -> GrcResult<Vec<RiskAcceptance>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ACCEPTANCE} WHERE a.risk_id = $1 ORDER BY a.requested_at DESC"
    )))
    .bind(risk)
    .fetch_all(conn)
    .await?)
}

async fn acceptance(conn: &mut PgConnection, id: Uuid) -> GrcResult<RiskAcceptance> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{ACCEPTANCE} WHERE a.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptanceRequest {
    /// A contact of the risk's organization.
    pub contact_id: Uuid,
    /// The risk, what it could cost, and what not fixing it means, in
    /// business terms: what the contact reads and accepts.
    pub statement: String,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub expires_on: Date,
}

/// Asks a client contact to accept a risk (one open request at a time).
pub async fn request_acceptance(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    risk: Uuid,
    input: &AcceptanceRequest,
) -> GrcResult<RiskAcceptance> {
    let r = get(&mut *conn, risk).await?;
    let statement = required("statement", &input.statement, 4_000)?;
    if input.expires_on <= today() {
        return Err(GrcError::invalid("expiresOn", "a date in the future"));
    }
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM crm_contacts WHERE id = $1 AND org_id = $2)",
    )
    .bind(input.contact_id)
    .bind(r.org_id)
    .fetch_one(&mut *conn)
    .await?;
    if !ok {
        return Err(GrcError::invalid(
            "contactId",
            "a contact of the risk's organization",
        ));
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_risk_acceptances (id, risk_id, org_id, contact_id, statement, expires_on, requested_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(risk)
    .bind(r.org_id)
    .bind(input.contact_id)
    .bind(&statement)
    .bind(input.expires_on)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            GrcError::Conflict("this risk already has an acceptance waiting on the client".into())
        }
        _ => GrcError::Sqlx(e),
    })?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_risk.acceptance_requested")
            .org(r.org_id)
            .target("grc_risk", risk)
            .details(json!({ "acceptanceId": id, "contactId": input.contact_id, "expiresOn": input.expires_on.to_string() })),
    )
    .await?;
    event(
        &mut *conn,
        "risk_acceptance.requested",
        &r,
        json!({
            "acceptanceId": id, "contactId": input.contact_id, "statement": statement,
            "expiresOn": input.expires_on.to_string(), "portalLink": "/compliance",
        }),
    )
    .await?;
    acceptance(conn, id).await
}

/// Withdraws an acceptance waiting on the client, or one already given.
pub async fn withdraw_acceptance(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<RiskAcceptance> {
    let row: Option<(Uuid, Uuid, AcceptanceStatus)> = sqlx::query_as(
        "UPDATE grc_risk_acceptances SET status = 'withdrawn', decided_at = coalesce(decided_at, now()) \
         WHERE id = $1 AND status IN ('requested', 'accepted') \
         RETURNING risk_id, org_id, (SELECT status FROM grc_risk_acceptances WHERE id = $1)",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (risk, org, was) =
        row.ok_or_else(|| GrcError::Conflict("there's nothing to withdraw".into()))?;
    if was == AcceptanceStatus::Accepted {
        sqlx::query("UPDATE grc_risks SET status = 'identified', updated_at = now() WHERE id = $1 AND status = 'accepted'")
            .bind(risk)
            .execute(&mut *conn)
            .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_risk.acceptance_withdrawn")
            .org(org)
            .target("grc_risk", risk)
            .details(json!({ "acceptanceId": id })),
    )
    .await?;
    acceptance(conn, id).await
}

/// A contact deciding, from the portal.
#[derive(Debug, Clone, Copy)]
pub struct Decider {
    pub org_id: Uuid,
    pub contact_id: Uuid,
    pub account_id: Uuid,
}

/// A risk waiting on a contact, as the portal shows it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalRiskAcceptance {
    #[serde(flatten)]
    pub acceptance: RiskAcceptance,
    pub title: String,
    pub band: Option<String>,
    pub tone: Option<String>,
}

/// Acceptances asked of this contact: waiting, and given (still in force).
pub async fn for_contact(
    conn: &mut PgConnection,
    who: Decider,
) -> GrcResult<Vec<PortalRiskAcceptance>> {
    let list: Vec<RiskAcceptance> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ACCEPTANCE} WHERE a.org_id = $1 AND a.contact_id = $2 AND a.status IN ('requested', 'accepted') \
         ORDER BY a.status DESC, a.requested_at DESC"
    )))
    .bind(who.org_id)
    .bind(who.contact_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(list.len());
    for a in list {
        let r = get(&mut *conn, a.risk_id).await?;
        out.push(PortalRiskAcceptance {
            title: r.title,
            band: r.current.band,
            tone: r.current.tone,
            acceptance: a,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptanceDecision {
    pub accept: bool,
    /// Their full name, as their signature (when accepting).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// The contact accepts or declines.
pub async fn decide(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    who: Decider,
    id: Uuid,
    input: &AcceptanceDecision,
) -> GrcResult<RiskAcceptance> {
    let row: Option<(Uuid, Uuid, Uuid, AcceptanceStatus, Date)> = sqlx::query_as(
        "SELECT risk_id, org_id, contact_id, status, expires_on FROM grc_risk_acceptances WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((risk, org, contact, status, expires_on)) = row else {
        return Err(GrcError::NotFound);
    };
    if org != who.org_id || contact != who.contact_id {
        return Err(GrcError::NotFound);
    }
    if status != AcceptanceStatus::Requested {
        return Err(GrcError::Conflict("this has already been answered".into()));
    }
    if expires_on <= today() {
        return Err(GrcError::Conflict(
            "this request has lapsed; ask for a new one".into(),
        ));
    }
    let reason = text("reason", input.reason.as_deref(), 2_000)?;
    let name = if input.accept {
        Some(required(
            "name",
            input.name.as_deref().unwrap_or_default(),
            200,
        )?)
    } else {
        text("name", input.name.as_deref(), 200)?
    };
    sqlx::query(
        "UPDATE grc_risk_acceptances SET status = $2, signer_name = $3, reason = $4, account_id = $5, ip = $6, \
            decided_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(if input.accept { AcceptanceStatus::Accepted } else { AcceptanceStatus::Declined })
    .bind(&name)
    .bind(&reason)
    .bind(who.account_id)
    .bind(ctx.ip.map(|ip| ip.to_string()))
    .execute(&mut *conn)
    .await?;
    if input.accept {
        sqlx::query(
            "UPDATE grc_risks SET status = 'accepted', treatment = 'accept', updated_at = now(), version = version + 1 \
             WHERE id = $1",
        )
        .bind(risk)
        .execute(&mut *conn)
        .await?;
    }
    let r = get(&mut *conn, risk).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if input.accept { "grc_risk.accepted" } else { "grc_risk.acceptance_declined" })
            .org(org)
            .target("grc_risk", risk)
            .details(json!({ "acceptanceId": id, "signer": name, "contactId": who.contact_id, "reason": reason })),
    )
    .await?;
    event(
        &mut *conn,
        if input.accept { "risk.accepted" } else { "risk_acceptance.declined" },
        &r,
        json!({ "acceptanceId": id, "contactId": who.contact_id, "signer": name, "expiresOn": expires_on.to_string() }),
    )
    .await?;
    acceptance(conn, id).await
}

/// Something about a risk to tell its owner.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RiskReminder {
    pub risk_id: Uuid,
    pub title: String,
    pub org_name: String,
    /// `review_due`, `acceptance_expiring` or `acceptance_expired`.
    pub kind: String,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub on: Date,
    /// The risk's owner, as a notification recipient.
    pub recipient: Option<String>,
}

/// Reviews due within `days`, acceptances expiring within `days`, and
/// acceptances that have lapsed (the risk goes back to identified). Each
/// is announced once: `risk.review_due`, `risk_acceptance.expiring`,
/// `risk_acceptance.expired`.
pub async fn reminders(conn: &mut PgConnection, days: i32) -> GrcResult<Vec<RiskReminder>> {
    let mut out = Vec::new();
    let due: Vec<(Uuid, Date)> = sqlx::query_as(
        "UPDATE grc_risks SET review_notified_for = next_review_on \
         WHERE status <> 'closed' AND next_review_on <= current_date + $1 \
           AND review_notified_for IS DISTINCT FROM next_review_on \
         RETURNING id, next_review_on",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    for (id, on) in due {
        let r = get(&mut *conn, id).await?;
        event(
            &mut *conn,
            "risk.review_due",
            &r,
            json!({ "dueOn": on.to_string() }),
        )
        .await?;
        out.push(reminder(&r, "review_due", on));
    }
    let expiring: Vec<(Uuid, Uuid, Date)> = sqlx::query_as(
        "UPDATE grc_risk_acceptances SET expiry_notified_at = now() \
         WHERE status = 'accepted' AND expiry_notified_at IS NULL AND expires_on <= current_date + $1 \
           AND expires_on > current_date \
         RETURNING id, risk_id, expires_on",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    for (id, risk, on) in expiring {
        let r = get(&mut *conn, risk).await?;
        event(
            &mut *conn,
            "risk_acceptance.expiring",
            &r,
            json!({ "acceptanceId": id, "expiresOn": on.to_string() }),
        )
        .await?;
        out.push(reminder(&r, "acceptance_expiring", on));
    }
    let lapsed: Vec<(Uuid, Uuid, Date)> = sqlx::query_as(
        "UPDATE grc_risk_acceptances SET status = 'expired' \
         WHERE status IN ('accepted', 'requested') AND expires_on <= current_date \
         RETURNING id, risk_id, expires_on",
    )
    .fetch_all(&mut *conn)
    .await?;
    for (id, risk, on) in lapsed {
        sqlx::query(
            "UPDATE grc_risks SET status = 'identified', next_review_on = least(next_review_on, current_date), \
                updated_at = now() WHERE id = $1 AND status = 'accepted'",
        )
        .bind(risk)
        .execute(&mut *conn)
        .await?;
        let r = get(&mut *conn, risk).await?;
        event(
            &mut *conn,
            "risk_acceptance.expired",
            &r,
            json!({ "acceptanceId": id, "expiredOn": on.to_string() }),
        )
        .await?;
        out.push(reminder(&r, "acceptance_expired", on));
    }
    Ok(out)
}

fn reminder(r: &Risk, kind: &str, on: Date) -> RiskReminder {
    RiskReminder {
        risk_id: r.id,
        title: r.title.clone(),
        org_name: r.org_name.clone(),
        kind: kind.to_owned(),
        on,
        recipient: r.owner_id.map(|o| format!("user:{o}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn five() -> RiskMatrix {
        let levels = |labels: [&str; 5]| {
            labels
                .iter()
                .enumerate()
                .map(|(i, l)| Level {
                    value: i16::try_from(i + 1).unwrap(),
                    label: (*l).into(),
                    description: None,
                })
                .collect()
        };
        RiskMatrix {
            id: Uuid::nil(),
            name: "5 × 5".into(),
            likelihood: levels(["a", "b", "c", "d", "e"]),
            impact: levels(["a", "b", "c", "d", "e"]),
            bands: vec![
                Band {
                    min: 1,
                    max: 4,
                    label: "Low".into(),
                    tone: "success".into(),
                },
                Band {
                    min: 5,
                    max: 9,
                    label: "Medium".into(),
                    tone: "warning".into(),
                },
                Band {
                    min: 10,
                    max: 25,
                    label: "High".into(),
                    tone: "danger".into(),
                },
            ],
            appetite: 9,
            is_default: true,
        }
    }

    #[test]
    fn scores_fall_in_bands_and_levels_are_checked() {
        let m = five();
        assert_eq!(m.score(3, 4).value, 12);
        assert_eq!(m.score(3, 4).band.as_deref(), Some("High"));
        assert_eq!(m.score(1, 3).band.as_deref(), Some("Low"));
        assert!(m.check("x", 5, 5).is_ok());
        assert!(m.check("x", 6, 1).is_err());
    }

    #[test]
    fn matrices_need_numbered_levels_and_bands_in_range() {
        let m = five();
        let mut input = RiskMatrixInput {
            name: "x".into(),
            likelihood: m.likelihood.clone(),
            impact: m.impact.clone(),
            bands: m.bands.clone(),
            appetite: 9,
            is_default: false,
        };
        assert!(check_matrix(&input).is_ok());
        input.bands[2].max = 26;
        assert!(check_matrix(&input).is_err());
        input.bands[2].max = 25;
        input.likelihood[0].value = 2;
        assert!(check_matrix(&input).is_err());
    }
}
