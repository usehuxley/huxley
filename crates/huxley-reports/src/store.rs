//! Reports and report blocks in the database: like snippets (ADR-122), each
//! has a draft (its spec) saved at will and immutable published versions;
//! a library at an organization is shared with the organizations below it.
//! And the report each record kind's PDF renders with, per organization.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::doc::{self, RecordKind, ReportBlockSpec, ReportSpec};

/// Which item kind: a report, a report block, or a dashboard widget
/// (ADR-134), which is stored the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Report,
    Block,
    Widget,
}

impl Kind {
    const fn table(self) -> &'static str {
        match self {
            Self::Report => "reports",
            Self::Block => "report_blocks",
            Self::Widget => "widgets",
        }
    }

    const fn versions(self) -> &'static str {
        match self {
            Self::Report => "report_versions",
            Self::Block => "report_block_versions",
            Self::Widget => "widget_versions",
        }
    }

    const fn fk(self) -> &'static str {
        match self {
            Self::Report => "report_id",
            Self::Block => "block_id",
            Self::Widget => "widget_id",
        }
    }

    /// For audit actions and messages: `report`, `report_block`, `widget`.
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Report => "report",
            Self::Block => "report_block",
            Self::Widget => "widget",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")]
    NotFound,
    #[error("version not found")]
    VersionNotFound,
    #[error("another one in this organization already has the key {0:?}")]
    KeyTaken(String),
    /// What's wrong, and where: `(JSON pointer, message)`.
    #[error("{1}")]
    Invalid(String, String),
    #[error("it's archived")]
    Archived,
    #[error("the draft changed meanwhile (it's at revision {0}): reload it and try again")]
    RevisionConflict(i32),
    #[error("nothing to publish: the draft is version {0}")]
    Unchanged(i32),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type StoreResult<T> = Result<T, StoreError>;

fn invalid(at: &str, message: impl Into<String>) -> StoreError {
    StoreError::Invalid(at.to_owned(), message.into())
}

fn db(e: huxley_db::DbError) -> StoreError {
    match e {
        huxley_db::DbError::Sqlx(e) => StoreError::Db(e),
        other => StoreError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

/// A report or report block, without its spec.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ItemSummary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    /// The record kind a report is the PDF of (none: a data report, or a
    /// report block).
    #[sqlx(try_from = "Option<String>", default)]
    #[schema(value_type = Option<RecordKind>)]
    pub record: OptionRecord,
    pub current_version: Option<i32>,
    pub revision: i32,
    pub draft_changed: bool,
    pub archived: bool,
    pub folder_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub system: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// An optional record kind read from a nullable column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct OptionRecord(pub Option<RecordKind>);

impl TryFrom<Option<String>> for OptionRecord {
    type Error = String;

    fn try_from(value: Option<String>) -> Result<Self, Self::Error> {
        value.map(RecordKind::try_from).transpose().map(Self)
    }
}

/// A report or report block with its published spec and its draft.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(flatten)]
    pub summary: ItemSummary,
    /// The published version's spec (none: never published).
    #[schema(value_type = Option<Object>)]
    pub spec: Option<Json>,
    #[schema(value_type = Object)]
    pub draft: Json,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ItemVersion {
    pub version: i32,
    pub notes: Option<String>,
    pub created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[sqlx(json(nullable))]
    pub pack: Option<huxley_db::origin::PackOrigin>,
}

/// A new report or report block.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewItem {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[schema(value_type = Object)]
    pub spec: Json,
}

/// A name and description (not versioned).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemDetails {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// A draft to save.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemDraft {
    /// The revision the edit started from: if the draft has been saved
    /// since, nothing is saved (409).
    pub revision: i32,
    #[schema(value_type = Object)]
    pub spec: Json,
}

/// Something that uses a report or block, so it can't be deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Use {
    /// `report`, `report_block` or `organization` (a default).
    pub kind: String,
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub org_name: String,
    pub how: String,
    pub draft: bool,
}

/// Checks a spec for its kind: its shape, its fields and its template's
/// syntax. Returns the record kind (reports).
///
/// # Errors
/// What's wrong, at a JSON pointer.
pub fn check(kind: Kind, spec: &Json) -> StoreResult<Option<RecordKind>> {
    let (template, record) = match kind {
        Kind::Report => {
            let s: ReportSpec = serde_json::from_value(spec.clone())
                .map_err(|e| invalid("/spec", e.to_string()))?;
            s.check()
                .map_err(|p| invalid(&format!("/spec{}", p.at), p.message))?;
            (s.template(), s.record)
        }
        Kind::Block => {
            let s: ReportBlockSpec = serde_json::from_value(spec.clone())
                .map_err(|e| invalid("/spec", e.to_string()))?;
            s.check()
                .map_err(|p| invalid(&format!("/spec{}", p.at), p.message))?;
            (s.template(), None)
        }
        Kind::Widget => {
            let s: huxley_analytics::widgets::WidgetSpec = serde_json::from_value(spec.clone())
                .map_err(|e| invalid("/spec", e.to_string()))?;
            huxley_analytics::widgets::check(&s).map_err(|e| match e {
                huxley_analytics::AnalyticsError::Invalid(at, message) => {
                    invalid(&format!("/spec/{at}"), message)
                }
                other => invalid("/spec", other.to_string()),
            })?;
            if let Some(t) = &s.visual.template {
                crate::svgcode::check(t)
                    .map_err(|e| invalid("/spec/visual/template", e.to_string()))?;
            }
            return Ok(None);
        }
    };
    crate::template::check(&template).map_err(|e| invalid("/spec/template", e.to_string()))?;
    Ok(record)
}

fn check_details(name: &str, description: Option<&str>) -> StoreResult<()> {
    if name.trim().is_empty() || name.chars().count() > 200 {
        return Err(invalid("/name", "1 to 200 characters"));
    }
    if description.is_some_and(|d| d.chars().count() > 2000) {
        return Err(invalid("/description", "at most 2,000 characters"));
    }
    Ok(())
}

fn clean(description: Option<&str>) -> Option<&str> {
    description.map(str::trim).filter(|d| !d.is_empty())
}

fn summary_sql(kind: Kind) -> String {
    let (t, v, fk) = (kind.table(), kind.versions(), kind.fk());
    let record = if kind == Kind::Report {
        "record"
    } else {
        "NULL::text AS record"
    };
    format!(
        "id, org_id, key, name, description, {record}, current_version, revision, \
         (current_version IS NULL OR draft IS DISTINCT FROM (SELECT v.spec FROM {v} v \
           WHERE v.{fk} = {t}.id AND v.version = {t}.current_version)) AS draft_changed, \
         archived, folder_id, project_id, system, updated_at"
    )
}

fn action(kind: Kind, what: &str) -> String {
    format!("{}.{what}", kind.noun())
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: Kind,
    org_id: Uuid,
    input: &NewItem,
) -> StoreResult<Item> {
    if !doc::valid_key(&input.key) {
        return Err(invalid(
            "/key",
            "lowercase letters, digits and hyphens, starting with a letter",
        ));
    }
    check_details(&input.name, input.description.as_deref())?;
    let record = check(kind, &input.spec)?;
    let id = huxley_core::new_id();
    let inserted = if kind == Kind::Report {
        sqlx::query(
            "INSERT INTO reports (id, org_id, key, name, description, record, draft, created_by) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (org_id, key) DO NOTHING",
        )
        .bind(id)
        .bind(org_id)
        .bind(&input.key)
        .bind(input.name.trim())
        .bind(clean(input.description.as_deref()))
        .bind(record.map(RecordKind::as_str))
        .bind(&input.spec)
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await?
    } else {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {} (id, org_id, key, name, description, draft, created_by) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (org_id, key) DO NOTHING",
            kind.table()
        )))
        .bind(id)
        .bind(org_id)
        .bind(&input.key)
        .bind(input.name.trim())
        .bind(clean(input.description.as_deref()))
        .bind(&input.spec)
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await?
    };
    if inserted.rows_affected() == 0 {
        return Err(StoreError::KeyTaken(input.key.clone()));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action(kind, "created"))
            .org(org_id)
            .target(kind.noun(), id)
            .details(json!({ "key": input.key })),
    )
    .await
    .map_err(db)?;
    get(conn, kind, id).await
}

/// Saves the draft, if it's still at `revision`. Nothing is published.
pub async fn save_draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: Kind,
    id: Uuid,
    input: &ItemDraft,
) -> StoreResult<Item> {
    let item = summary(&mut *conn, kind, id).await?;
    if item.archived {
        return Err(StoreError::Archived);
    }
    let record = check(kind, &input.spec)?;
    let t = kind.table();
    let set_record = if kind == Kind::Report {
        ", record = $4"
    } else {
        ""
    };
    let mut q = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {t} SET draft = $3, revision = revision + 1, updated_at = now(){set_record} \
          WHERE id = $1 AND revision = $2"
    )))
    .bind(id)
    .bind(input.revision)
    .bind(&input.spec);
    if kind == Kind::Report {
        q = q.bind(record.map(RecordKind::as_str));
    }
    if q.execute(&mut *conn).await?.rows_affected() == 0 {
        return Err(StoreError::RevisionConflict(item.revision));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action(kind, "draft_saved"))
            .org(item.org_id)
            .target(kind.noun(), id)
            .details(json!({ "revision": input.revision + 1 })),
    )
    .await
    .map_err(db)?;
    get(conn, kind, id).await
}

/// Publishes the draft as the next version. A draft that is the published
/// version is refused.
pub async fn publish(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: Kind,
    id: Uuid,
    notes: Option<&str>,
) -> StoreResult<Item> {
    let t = kind.table();
    let row: Option<(Uuid, Option<i32>, bool, Json)> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT org_id, current_version, archived, draft FROM {t} WHERE id = $1 FOR UPDATE"
        )))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    let (org_id, current, archived, draft) = row.ok_or(StoreError::NotFound)?;
    if archived {
        return Err(StoreError::Archived);
    }
    check(kind, &draft)?;
    if let Some(current) = current
        && version_spec(&mut *conn, kind, id, current).await? == draft
    {
        return Err(StoreError::Unchanged(current));
    }
    let version = current.unwrap_or(0) + 1;
    let (v, fk) = (kind.versions(), kind.fk());
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {v} ({fk}, version, org_id, spec, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6)"
    )))
    .bind(id)
    .bind(version)
    .bind(org_id)
    .bind(&draft)
    .bind(clean(notes))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {t} SET current_version = $2, updated_at = now() WHERE id = $1"
    )))
    .bind(id)
    .bind(version)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action(kind, "published"))
            .org(org_id)
            .target(kind.noun(), id)
            .details(json!({ "version": version })),
    )
    .await
    .map_err(db)?;
    get(conn, kind, id).await
}

/// Makes `spec` the draft and publishes it, unless it's the published
/// version already (packs and file sync carry published specs).
pub async fn publish_spec(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: Kind,
    id: Uuid,
    spec: &Json,
    notes: Option<&str>,
) -> StoreResult<Item> {
    let item = get(&mut *conn, kind, id).await?;
    if item.spec.as_ref() == Some(spec) {
        return Ok(item);
    }
    let draft = ItemDraft {
        revision: item.summary.revision,
        spec: spec.clone(),
    };
    save_draft(&mut *conn, ctx, kind, id, &draft).await?;
    publish(conn, ctx, kind, id, notes).await
}

pub async fn update_details(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: Kind,
    id: Uuid,
    input: &ItemDetails,
) -> StoreResult<Item> {
    check_details(&input.name, input.description.as_deref())?;
    let item = summary(&mut *conn, kind, id).await?;
    let t = kind.table();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {t} SET name = $2, description = $3, updated_at = now() WHERE id = $1"
    )))
    .bind(id)
    .bind(input.name.trim())
    .bind(clean(input.description.as_deref()))
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action(kind, "updated"))
            .org(item.org_id)
            .target(kind.noun(), id)
            .details(json!({ "name": input.name.trim() })),
    )
    .await
    .map_err(db)?;
    get(conn, kind, id).await
}

pub async fn set_archived(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: Kind,
    id: Uuid,
    archived: bool,
) -> StoreResult<Item> {
    let item = summary(&mut *conn, kind, id).await?;
    let t = kind.table();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {t} SET archived = $2, updated_at = now() WHERE id = $1"
    )))
    .bind(id)
    .bind(archived)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action(
            kind,
            if archived { "archived" } else { "restored" },
        ))
        .org(item.org_id)
        .target(kind.noun(), id),
    )
    .await
    .map_err(db)?;
    get(conn, kind, id).await
}

/// Deletes one with its versions. The caller checks [`uses`] first.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    kind: Kind,
    id: Uuid,
) -> StoreResult<()> {
    let item = summary(&mut *conn, kind, id).await?;
    let t = kind.table();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {t} WHERE id = $1"
    )))
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(&action(kind, "deleted"))
            .org(item.org_id)
            .target(kind.noun(), id)
            .details(json!({ "key": item.key, "name": item.name })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

pub async fn summary(conn: &mut PgConnection, kind: Kind, id: Uuid) -> StoreResult<ItemSummary> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM {} WHERE id = $1",
        summary_sql(kind),
        kind.table()
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(StoreError::NotFound)
}

pub async fn get(conn: &mut PgConnection, kind: Kind, id: Uuid) -> StoreResult<Item> {
    let summary = summary(&mut *conn, kind, id).await?;
    let draft: Json = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT draft FROM {} WHERE id = $1",
        kind.table()
    )))
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    let spec = match summary.current_version {
        Some(v) => Some(version_spec(conn, kind, id, v).await?),
        None => None,
    };
    Ok(Item {
        summary,
        spec,
        draft,
    })
}

pub async fn version_spec(
    conn: &mut PgConnection,
    kind: Kind,
    id: Uuid,
    version: i32,
) -> StoreResult<Json> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT spec FROM {} WHERE {} = $1 AND version = $2",
        kind.versions(),
        kind.fk()
    )))
    .bind(id)
    .bind(version)
    .fetch_optional(conn)
    .await?
    .ok_or(StoreError::VersionNotFound)
}

pub async fn versions(
    conn: &mut PgConnection,
    kind: Kind,
    id: Uuid,
) -> StoreResult<Vec<ItemVersion>> {
    summary(&mut *conn, kind, id).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT version, notes, created_by, created_at, pack FROM {} \
          WHERE {} = $1 ORDER BY version DESC",
        kind.versions(),
        kind.fk()
    )))
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// All in the caller's scope, by name.
pub async fn list(conn: &mut PgConnection, kind: Kind) -> StoreResult<Vec<ItemSummary>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM {} ORDER BY archived, lower(name), id",
        summary_sql(kind),
        kind.table()
    )))
    .fetch_all(conn)
    .await?)
}

/// The one `key` refers to from `org_id`: its own or the nearest
/// organization above that has one (published, not archived).
pub async fn find(
    conn: &mut PgConnection,
    kind: Kind,
    org_id: Uuid,
    key: &str,
) -> StoreResult<Option<Item>> {
    let id: Option<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT i.id FROM {} i JOIN organizations o ON o.id = i.org_id \
          WHERE i.key = $1 AND NOT i.archived AND i.current_version IS NOT NULL \
            AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
        kind.table()
    )))
    .bind(key)
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await?;
    match id {
        Some(id) => Ok(Some(get(conn, kind, id).await?)),
        None => Ok(None),
    }
}

/// Most report blocks one render may include (all levels).
const MAX_BLOCKS: usize = 50;
/// How deep blocks may include blocks.
const MAX_BLOCK_DEPTH: usize = 8;

/// The published templates of the report blocks a template includes, and
/// those they include, resolved from `org_id` up (key → template). Blocks
/// that aren't found are left out: rendering says so where it includes
/// them.
///
/// # Errors
/// Blocks nest too deeply or too many.
pub async fn included_blocks(
    conn: &mut PgConnection,
    org_id: Uuid,
    template: &str,
) -> StoreResult<std::collections::BTreeMap<String, String>> {
    let mut out = std::collections::BTreeMap::new();
    let mut missing = std::collections::BTreeSet::new();
    let mut wave = doc::included(None, Some(&template.to_owned()));
    for _ in 0..=MAX_BLOCK_DEPTH {
        let mut next = Vec::new();
        for key in wave {
            if out.contains_key(&key) || missing.contains(&key) {
                continue;
            }
            if out.len() >= MAX_BLOCKS {
                return Err(invalid(
                    "/spec",
                    "a report includes at most 50 report blocks",
                ));
            }
            match find(&mut *conn, Kind::Block, org_id, &key).await? {
                Some(item) => {
                    let spec: ReportBlockSpec =
                        serde_json::from_value(item.spec.unwrap_or(Json::Null)).unwrap_or_default();
                    let t = spec.template();
                    next.extend(doc::included(None, Some(&t)));
                    out.insert(key, t);
                }
                None => {
                    missing.insert(key);
                }
            }
        }
        if next.is_empty() {
            return Ok(out);
        }
        wave = next;
    }
    Err(invalid(
        "/spec",
        "report blocks include each other more than 8 deep",
    ))
}

/// What uses the `kind` item `key` of `org_id` (apart from `except`): for
/// a block, the reports and blocks at its organization or below whose
/// draft or published spec includes it; for a report, the organizations
/// whose record PDFs use it; for a widget, the dashboards and pages that
/// place it.
pub async fn uses(
    conn: &mut PgConnection,
    kind: Kind,
    org_id: Uuid,
    key: &str,
    except: Uuid,
) -> StoreResult<Vec<Use>> {
    let mut found = Vec::new();
    match kind {
        Kind::Report => {
            let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
                "SELECT o.id, o.name, d.record FROM report_defaults d \
                   JOIN organizations o ON o.id = d.org_id WHERE d.report_id = $1 \
                  ORDER BY lower(o.name), d.record",
            )
            .bind(except)
            .fetch_all(&mut *conn)
            .await?;
            for (id, name, record) in rows {
                let label =
                    RecordKind::parse(&record).map_or(record.clone(), |r| r.label().to_lowercase());
                found.push(Use {
                    kind: "organization".into(),
                    id,
                    key: record,
                    name: name.clone(),
                    org_name: name,
                    how: format!("renders its {label} PDFs with it"),
                    draft: false,
                });
            }
            found.extend(workflow_uses(&mut *conn, org_id, key).await?);
        }
        // Dashboards and pages that place it (ADR-134).
        Kind::Widget => found.extend(widget_uses(&mut *conn, org_id, key).await?),
        Kind::Block => {
            for k in [Kind::Report, Kind::Block] {
                #[derive(sqlx::FromRow)]
                struct Row {
                    id: Uuid,
                    key: String,
                    name: String,
                    org_name: String,
                    draft: Json,
                    published: Option<Json>,
                }
                let (t, v, fk) = (k.table(), k.versions(), k.fk());
                let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                    "SELECT i.id, i.key, i.name, o.name AS org_name, i.draft, v.spec AS published \
                       FROM {t} i JOIN organizations o ON o.id = i.org_id \
                       LEFT JOIN {v} v ON v.{fk} = i.id AND v.version = i.current_version \
                      CROSS JOIN (SELECT path FROM organizations WHERE id = $1) p \
                      WHERE NOT i.archived AND i.id <> $2 AND o.path <@ p.path \
                        AND (strpos(i.draft::text, $3) > 0 OR strpos(v.spec::text, $3) > 0) \
                      ORDER BY lower(i.name), i.id"
                )))
                .bind(org_id)
                .bind(except)
                .bind(key)
                .fetch_all(&mut *conn)
                .await?;
                let includes = |spec: &Json| {
                    let blocks: Option<Vec<doc::Block>> = spec
                        .get("blocks")
                        .and_then(|b| serde_json::from_value(b.clone()).ok());
                    let template = spec
                        .get("template")
                        .and_then(Json::as_str)
                        .map(str::to_owned);
                    doc::included(blocks.as_ref(), template.as_ref())
                        .iter()
                        .any(|k| k == key)
                };
                for r in rows {
                    let published = r.published.as_ref().is_some_and(includes);
                    if published || includes(&r.draft) {
                        found.push(Use {
                            kind: k.noun().into(),
                            id: r.id,
                            key: r.key,
                            name: r.name,
                            org_name: r.org_name,
                            how: "includes it".into(),
                            draft: !published,
                        });
                    }
                }
            }
        }
    }
    Ok(found)
}

/// The dashboards and pages at `org_id` or below that place the widget
/// `key` (ADR-134).
async fn widget_uses(conn: &mut PgConnection, org_id: Uuid, key: &str) -> StoreResult<Vec<Use>> {
    let uses = huxley_analytics::dashboards::widget_uses(&mut *conn, org_id, key)
        .await
        .map_err(|e| match e {
            huxley_analytics::AnalyticsError::Db(e) => StoreError::Db(e),
            other => StoreError::Db(sqlx::Error::Protocol(other.to_string())),
        })?;
    let mut found: Vec<Use> = uses
        .into_iter()
        .map(|(kind, id, key, name, org_name, published)| Use {
            kind,
            id,
            key,
            name,
            org_name,
            how: "places it".into(),
            draft: !published,
        })
        .collect();
    let pages = huxley_analytics::placements::widget_uses(conn, org_id, key)
        .await
        .map_err(|e| StoreError::Db(sqlx::Error::Protocol(e.to_string())))?;
    for (org, org_name, place) in pages {
        use huxley_analytics::placements::Place;
        found.push(Use {
            kind: "page".into(),
            id: org,
            key: place.as_str().into(),
            name: match place {
                Place::Home => "Home page",
                Place::Company => "Client pages",
                Place::Portal => "Portal home page",
            }
            .into(),
            org_name,
            how: "places it".into(),
            draft: false,
        });
    }
    Ok(found)
}

/// Whether a workflow document sends the report `key` (a
/// `core.report.send` step with `report: <key>`, anywhere in it).
pub fn sends_report(doc: &Json, key: &str) -> bool {
    match doc {
        Json::Object(m) => {
            (m.get("type").and_then(Json::as_str) == Some("core.report.send")
                && m.get("with")
                    .and_then(|w| w.get("report"))
                    .and_then(Json::as_str)
                    .map(str::trim)
                    == Some(key))
                || m.values().any(|v| sends_report(v, key))
        }
        Json::Array(items) => items.iter().any(|v| sends_report(v, key)),
        _ => false,
    }
}

/// The active workflows at `org_id` or below whose published version or
/// draft sends the report `key`.
async fn workflow_uses(conn: &mut PgConnection, org_id: Uuid, key: &str) -> StoreResult<Vec<Use>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        key: String,
        name: String,
        org_name: String,
        draft: Json,
        published: Option<Json>,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT w.id, w.key, w.name, o.name AS org_name, w.draft, v.document AS published \
           FROM workflows w JOIN organizations o ON o.id = w.org_id \
           LEFT JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version \
          CROSS JOIN (SELECT path FROM organizations WHERE id = $1) t \
          WHERE w.status = 'active' AND o.path <@ t.path \
            AND (strpos(w.draft::text, $2) > 0 OR strpos(v.document::text, $2) > 0) \
          ORDER BY lower(w.name), w.id",
    )
    .bind(org_id)
    .bind(key)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|w| {
            let published = w.published.as_ref().is_some_and(|d| sends_report(d, key));
            (published || sends_report(&w.draft, key)).then(|| Use {
                kind: "workflow".into(),
                id: w.id,
                key: w.key,
                name: w.name,
                org_name: w.org_name,
                how: "emails it (core.report.send)".into(),
                draft: !published,
            })
        })
        .collect())
}

// ---- which report renders a record kind ----

/// A record kind's report at an organization.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ReportDefault {
    #[sqlx(try_from = "String")]
    pub record: RecordKind,
    /// Where it's set (this organization or one above it).
    pub org_id: Uuid,
    pub report_id: Uuid,
    pub report_key: String,
    pub report_name: String,
}

/// The report chosen for `record` at `org_id` or the nearest organization
/// above it (none: the built-in report).
pub async fn default_for(
    conn: &mut PgConnection,
    org_id: Uuid,
    record: RecordKind,
) -> StoreResult<Option<ReportDefault>> {
    Ok(sqlx::query_as(
        "SELECT d.record, d.org_id, d.report_id, r.key AS report_key, r.name AS report_name \
           FROM report_defaults d JOIN organizations o ON o.id = d.org_id \
           JOIN reports r ON r.id = d.report_id \
          WHERE d.record = $2 AND o.path @> (SELECT path FROM organizations WHERE id = $1) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .bind(record.as_str())
    .fetch_optional(conn)
    .await?)
}

/// Chooses `report_id` (a published report for that record kind, of
/// `org_id` or above it) for `record`'s PDFs at `org_id`.
pub async fn set_default(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    record: RecordKind,
    report_id: Uuid,
) -> StoreResult<()> {
    let ok: Option<(Option<String>, Option<i32>, bool)> = sqlx::query_as(
        "SELECT r.record, r.current_version, r.archived FROM reports r \
           JOIN organizations o ON o.id = r.org_id \
          WHERE r.id = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2)",
    )
    .bind(report_id)
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((kind, version, archived)) = ok else {
        return Err(invalid(
            "/reportId",
            "no such report here or above this organization",
        ));
    };
    if kind.as_deref() != Some(record.as_str()) {
        return Err(invalid(
            "/reportId",
            format!(
                "that report isn't a {} report",
                record.label().to_lowercase()
            ),
        ));
    }
    if version.is_none() || archived {
        return Err(invalid("/reportId", "publish the report first"));
    }
    // The published version is what renders: it must be for this kind too.
    sqlx::query(
        "INSERT INTO report_defaults (org_id, record, report_id, updated_by) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (org_id, record) DO UPDATE SET report_id = $3, updated_by = $4, updated_at = now()",
    )
    .bind(org_id)
    .bind(record.as_str())
    .bind(report_id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("report.default_set")
            .org(org_id)
            .target("report", report_id)
            .details(json!({ "record": record.as_str() })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// Goes back to the built-in report (or the one above) for `record` at
/// `org_id`.
pub async fn clear_default(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    record: RecordKind,
) -> StoreResult<()> {
    let gone = sqlx::query("DELETE FROM report_defaults WHERE org_id = $1 AND record = $2")
        .bind(org_id)
        .bind(record.as_str())
        .execute(&mut *conn)
        .await?;
    if gone.rows_affected() > 0 {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("report.default_cleared")
                .org(org_id)
                .details(json!({ "record": record.as_str() })),
        )
        .await
        .map_err(db)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflows_that_send_a_report_are_found() {
        let doc = json!({ "spec": { "steps": [
            { "id": "a", "type": "core.email", "with": { "report": "weekly" } },
            { "id": "b", "type": "core.foreach", "steps": [
                { "id": "c", "type": "core.report.send", "with": { "report": "weekly", "to": "x@example.com" } }
            ] }
        ] } });
        assert!(sends_report(&doc, "weekly"));
        assert!(!sends_report(&doc, "monthly"));
        assert!(!sends_report(
            &json!({ "type": "core.email", "with": { "report": "weekly" } }),
            "weekly"
        ));
    }
}
