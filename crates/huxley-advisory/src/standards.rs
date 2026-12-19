//! The standards library (ADR-107): the MSP's best practices, each a
//! question in business language, how to check it and the usual remedy.
//! Instance-wide; packs add them (`standards/<key>.json`, a [`Library`])
//! and edits made here survive reinstalling.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{AdvisoryError, AdvisoryResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = StandardPriority)]
pub enum Priority {
    Low,
    Medium,
    High,
    Critical,
}

impl Priority {
    /// How much it counts toward the alignment score.
    #[must_use]
    pub fn weight(self) -> f64 {
        match self {
            Self::Low => 1.0,
            Self::Medium => 2.0,
            Self::High => 3.0,
            Self::Critical => 4.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Standard {
    pub id: Uuid,
    pub key: String,
    pub category: String,
    pub question: String,
    pub why: Option<String>,
    pub how_to_check: Option<String>,
    pub remedy: Option<String>,
    pub priority: Priority,
    pub review_interval_days: i32,
    /// Only for clients on these tiers; empty means every client.
    pub tier_ids: Vec<Uuid>,
    pub active: bool,
    pub pack_key: Option<String>,
    /// Changed here since the pack installed it.
    pub edited: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

const SELECT: &str = "SELECT id, key, category, question, why, how_to_check, remedy, priority, review_interval_days, \
        tier_ids, active, pack_key, edited, updated_at FROM adv_standards";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct StandardFilter {
    pub category: Option<String>,
    /// Searches the question, key and category.
    pub q: Option<String>,
    /// Retired standards are left out unless asked for.
    #[serde(default)]
    pub inactive: bool,
}

pub async fn list(conn: &mut PgConnection, f: &StandardFilter) -> AdvisoryResult<Vec<Standard>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::text IS NULL OR category = $1) AND ($2 OR active) \
           AND ($3::text IS NULL OR question ILIKE $3 OR key ILIKE $3 OR category ILIKE $3) \
         ORDER BY lower(category), key"
    )))
    .bind(f.category.as_deref())
    .bind(f.inactive)
    .bind(crate::search_pattern(f.q.as_deref()))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> AdvisoryResult<Standard> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdvisoryError::NotFound)
}

pub async fn by_key(conn: &mut PgConnection, key: &str) -> AdvisoryResult<Option<Standard>> {
    Ok(
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE key = $1")))
            .bind(key)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StandardInput {
    /// Lowercase letters, digits, `.`, `_` and `-`, e.g. `identity.mfa-everyone`.
    pub key: String,
    pub category: String,
    pub question: String,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub how_to_check: Option<String>,
    #[serde(default)]
    pub remedy: Option<String>,
    pub priority: Priority,
    #[serde(default)]
    pub review_interval_days: Option<i32>,
    #[serde(default)]
    pub tier_ids: Vec<Uuid>,
    #[serde(default)]
    pub active: Option<bool>,
}

struct Clean {
    key: String,
    category: String,
    question: String,
    why: Option<String>,
    how: Option<String>,
    remedy: Option<String>,
    interval: i32,
}

fn clean(input: &StandardInput) -> AdvisoryResult<Clean> {
    let key = input.key.trim().to_owned();
    let ok_key = !key.is_empty()
        && key.len() <= 100
        && key
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if !ok_key {
        return Err(AdvisoryError::invalid(
            "key",
            "lowercase letters, digits, '.', '_' and '-', starting with a letter or digit",
        ));
    }
    let interval = input.review_interval_days.unwrap_or(365);
    if !(30..=1095).contains(&interval) {
        return Err(AdvisoryError::invalid(
            "reviewIntervalDays",
            "30 to 1,095 days",
        ));
    }
    if input.tier_ids.len() > 50 {
        return Err(AdvisoryError::invalid("tierIds", "at most 50 tiers"));
    }
    Ok(Clean {
        key,
        category: required("category", &input.category, 100)?,
        question: required("question", &input.question, 500)?,
        why: text("why", input.why.as_deref(), 4_000)?,
        how: text("howToCheck", input.how_to_check.as_deref(), 4_000)?,
        remedy: text("remedy", input.remedy.as_deref(), 4_000)?,
        interval,
    })
}

async fn check_tiers(conn: &mut PgConnection, tiers: &[Uuid]) -> AdvisoryResult<()> {
    if tiers.is_empty() {
        return Ok(());
    }
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM adv_tiers WHERE id = ANY($1)")
        .bind(tiers)
        .fetch_one(conn)
        .await?;
    if usize::try_from(known).unwrap_or(0) != tiers.len() {
        return Err(AdvisoryError::invalid("tierIds", "no such tier"));
    }
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &StandardInput,
) -> AdvisoryResult<Standard> {
    let c = clean(input)?;
    check_tiers(&mut *conn, &input.tier_ids).await?;
    let id = huxley_core::new_id();
    let done = sqlx::query(
        "INSERT INTO adv_standards (id, key, category, question, why, how_to_check, remedy, priority, \
            review_interval_days, tier_ids, active) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(id)
    .bind(&c.key)
    .bind(&c.category)
    .bind(&c.question)
    .bind(&c.why)
    .bind(&c.how)
    .bind(&c.remedy)
    .bind(input.priority)
    .bind(c.interval)
    .bind(&input.tier_ids)
    .bind(input.active.unwrap_or(true))
    .execute(&mut *conn)
    .await;
    if let Err(sqlx::Error::Database(e)) = &done
        && e.is_unique_violation()
    {
        return Err(AdvisoryError::invalid(
            "key",
            "another standard has that key",
        ));
    }
    done?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_standard.created")
            .target("advisory_standard", id)
            .details(json!({ "key": c.key, "question": c.question })),
    )
    .await?;
    get(conn, id).await
}

/// Changes a standard. One from a pack is marked edited, so reinstalling
/// the pack leaves it as it is now. The key doesn't change.
pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &StandardInput,
) -> AdvisoryResult<Standard> {
    let before = get(&mut *conn, id).await?;
    let mut input = input.clone();
    input.key.clone_from(&before.key);
    let c = clean(&input)?;
    check_tiers(&mut *conn, &input.tier_ids).await?;
    sqlx::query(
        "UPDATE adv_standards SET category = $2, question = $3, why = $4, how_to_check = $5, remedy = $6, \
            priority = $7, review_interval_days = $8, tier_ids = $9, active = coalesce($10, active), \
            edited = pack_key IS NOT NULL, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&c.category)
    .bind(&c.question)
    .bind(&c.why)
    .bind(&c.how)
    .bind(&c.remedy)
    .bind(input.priority)
    .bind(c.interval)
    .bind(&input.tier_ids)
    .bind(input.active)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_standard.updated")
            .target("advisory_standard", id)
            .details(json!({ "key": before.key, "active": input.active })),
    )
    .await?;
    get(conn, id).await
}

/// A pack's standards (`standards/<key>.json`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StandardsLibrary)]
pub struct Library {
    pub standards: Vec<LibraryStandard>,
}

/// A standard as a pack ships it (no tiers: those are the MSP's).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryStandard {
    pub key: String,
    pub category: String,
    pub question: String,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub how_to_check: Option<String>,
    #[serde(default)]
    pub remedy: Option<String>,
    pub priority: Priority,
    #[serde(default)]
    pub review_interval_days: Option<i32>,
}

/// Reads a library, checking every standard.
pub fn read(text: &str) -> AdvisoryResult<Library> {
    let lib: Library = serde_json::from_str(text)
        .map_err(|e| AdvisoryError::invalid("standards", e.to_string()))?;
    if lib.standards.is_empty() || lib.standards.len() > 2_000 {
        return Err(AdvisoryError::invalid("standards", "1 to 2,000 standards"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for s in &lib.standards {
        clean(&as_input(s))
            .map_err(|e| AdvisoryError::invalid("standards", format!("{}: {e}", s.key)))?;
        if !seen.insert(s.key.as_str()) {
            return Err(AdvisoryError::invalid(
                "standards",
                format!("{} is there twice", s.key),
            ));
        }
    }
    Ok(lib)
}

fn as_input(s: &LibraryStandard) -> StandardInput {
    StandardInput {
        key: s.key.clone(),
        category: s.category.clone(),
        question: s.question.clone(),
        why: s.why.clone(),
        how_to_check: s.how_to_check.clone(),
        remedy: s.remedy.clone(),
        priority: s.priority,
        review_interval_days: s.review_interval_days,
        tier_ids: Vec::new(),
        active: None,
    }
}

/// What installing a library did.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = StandardsInstalled)]
pub struct Installed {
    pub added: usize,
    pub updated: usize,
    /// Edited here, so left as they are.
    pub kept: usize,
}

/// Installs a pack's library: new keys are added, those from the same
/// pack updated unless edited here; a key someone else made is kept.
pub async fn install(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    pack_key: &str,
    lib: &Library,
) -> AdvisoryResult<Installed> {
    let mut out = Installed::default();
    for s in &lib.standards {
        let c = clean(&as_input(s))?;
        match by_key(&mut *conn, &c.key).await? {
            None => {
                sqlx::query(
                    "INSERT INTO adv_standards (id, key, category, question, why, how_to_check, remedy, priority, \
                        review_interval_days, pack_key) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                )
                .bind(huxley_core::new_id())
                .bind(&c.key)
                .bind(&c.category)
                .bind(&c.question)
                .bind(&c.why)
                .bind(&c.how)
                .bind(&c.remedy)
                .bind(s.priority)
                .bind(c.interval)
                .bind(pack_key)
                .execute(&mut *conn)
                .await?;
                out.added += 1;
            }
            Some(have) if have.pack_key.as_deref() == Some(pack_key) && !have.edited => {
                sqlx::query(
                    "UPDATE adv_standards SET category = $2, question = $3, why = $4, how_to_check = $5, remedy = $6, \
                        priority = $7, review_interval_days = $8, updated_at = now() WHERE id = $1",
                )
                .bind(have.id)
                .bind(&c.category)
                .bind(&c.question)
                .bind(&c.why)
                .bind(&c.how)
                .bind(&c.remedy)
                .bind(s.priority)
                .bind(c.interval)
                .execute(&mut *conn)
                .await?;
                out.updated += 1;
            }
            Some(_) => out.kept += 1,
        }
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("advisory_standards.installed")
            .details(json!({ "pack": pack_key, "added": out.added, "updated": out.updated, "kept": out.kept })),
    )
    .await?;
    Ok(out)
}
