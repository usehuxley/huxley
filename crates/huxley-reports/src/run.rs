//! Rendering a report for an organization without a person: a workflow
//! step, and so scheduled sends (ADR-133). It runs with the run's scope,
//! as every workflow step does: the report is found by key from the
//! organization up; the record is read at the organization and below (one
//! elsewhere isn't found); its queries cover the organization and those
//! below it (a record's report: the record's organization and below).

use std::collections::BTreeMap;

use huxley_db::{OrgScope, begin_scoped};
use serde_json::{Map, Value as Json, json};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::records::{self, RecordData};
use crate::store::{self, Kind};
use crate::{RecordKind, RenderError, ReportSpec};

/// Why a report couldn't be rendered for a run.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// No published report with that key here or above.
    #[error("no published report {0:?} here")]
    NotFound(String),
    /// A parameter, the record or a query is wrong: `(where, what)`.
    #[error("{0}: {1}")]
    Input(String, String),
    #[error(transparent)]
    Render(#[from] RenderError),
    #[error("{0}")]
    Internal(String),
}

fn internal(e: impl std::fmt::Display) -> RunError {
    RunError::Internal(e.to_string())
}

/// A rendered report: the PDF, its file name and title.
#[derive(Debug, Clone)]
pub struct RenderedFile {
    pub pdf: Vec<u8>,
    pub file_name: String,
    pub title: String,
}

/// The organizations at `org_id` and below.
pub async fn subtree(conn: &mut PgConnection, org_id: Uuid) -> Result<Vec<Uuid>, RunError> {
    sqlx::query_scalar(
        "SELECT id FROM organizations WHERE path <@ (SELECT path FROM organizations WHERE id = $1)",
    )
    .bind(org_id)
    .fetch_all(conn)
    .await
    .map_err(internal)
}

/// What a report sees of the organization it's for: `org` (its name, and
/// from its company details its address, phone and website), `brand`
/// (name, accent color and logo from the branding settings) and `provider`
/// (the nearest provider organization at or above it, the one sending the
/// invoice or quote, with the same details as `org`).
#[derive(Debug, Clone)]
pub struct OrgContext {
    pub org: Json,
    pub brand: Json,
    pub provider: Json,
}

/// An organization's name and contact details: `address` is its primary
/// site's address as lines (`addressLines`) and as one text with a line
/// each (for the `lines` filter).
async fn org_details(conn: &mut PgConnection, org_id: Uuid) -> Result<Option<Json>, RunError> {
    type Row = (
        Uuid,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT o.id, o.name, coalesce(nullif(c.phone, ''), s.phone), c.website, \
                s.address_line1, s.address_line2, s.city, s.region, s.postal_code, s.country \
           FROM organizations o \
           LEFT JOIN crm_companies c ON c.org_id = o.id \
           LEFT JOIN crm_sites s ON s.org_id = o.id AND s.is_primary AND s.archived_at IS NULL \
          WHERE o.id = $1",
    )
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(internal)?;
    let Some((id, name, phone, website, street, street2, city, region, postal, country)) = row
    else {
        return Ok(None);
    };
    let filled = |v: Option<String>| v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let place = [filled(city), filled(region), filled(postal)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    let address: Vec<String> = [
        filled(street),
        filled(street2),
        filled(Some(place)),
        filled(country),
    ]
    .into_iter()
    .flatten()
    .collect();
    Ok(Some(json!({
        "id": id,
        "name": name,
        "address": address.join("\n"),
        "addressLines": address,
        "phone": filled(phone),
        "website": filled(website),
    })))
}

/// `org`, `brand` and `provider` for an organization.
pub async fn org_context(conn: &mut PgConnection, org_id: Uuid) -> Result<OrgContext, RunError> {
    let org = org_details(&mut *conn, org_id)
        .await?
        .ok_or_else(|| RunError::Input("org".into(), "no such organization".into()))?;
    let provider_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT a.id FROM organizations a, organizations o \
          WHERE o.id = $1 AND a.path @> o.path AND a.kind = 'provider' \
          ORDER BY nlevel(a.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(internal)?;
    let provider = match provider_id {
        Some(p) if p == org_id => org.clone(),
        Some(p) => org_details(&mut *conn, p).await?.unwrap_or(Json::Null),
        None => Json::Null,
    };
    let mut brand = huxley_portal::branding::at(conn, org_id)
        .await
        .map_err(internal)?;
    // A report's `brand` is its name, colour and logo, not the portal's CSS.
    brand.theme_css = None;
    Ok(OrgContext {
        org,
        brand: serde_json::to_value(&brand).map_err(internal)?,
        provider,
    })
}

/// Runs a spec's queries over `scope`: rows (maps by column key) as
/// `data.<name>`, columns as `columns.<name>`.
pub async fn queries(
    pool: &PgPool,
    cache: &huxley_analytics::Cache,
    conn: &mut PgConnection,
    spec: &ReportSpec,
    context: &Json,
    scope: &huxley_analytics::Scope,
) -> Result<(Json, Json), RunError> {
    let mut data = Map::new();
    let mut columns = Map::new();
    for (name, query) in &spec.data {
        let at = || format!("data.{name}");
        let rendered = crate::template::render_value(query, context)
            .map_err(|e| RunError::Input(at(), e.to_string()))?;
        let q: huxley_analytics::QuerySpec =
            serde_json::from_value(rendered).map_err(|e| RunError::Input(at(), e.to_string()))?;
        let source = if huxley_analytics::Source::is_dataset(&q.source) {
            huxley_analytics::datasets::source(&mut *conn, scope, &q.source)
                .await
                .map_err(internal)?
        } else {
            huxley_analytics::catalog::source(&q.source).cloned()
        }
        .ok_or_else(|| RunError::Input(at(), format!("there's no source {:?}", q.source)))?;
        let answer = huxley_analytics::run_for(pool, cache, &source, &q, scope)
            .await
            .map_err(|e| RunError::Input(at(), e.to_string()))?;
        let rows = answer
            .rows
            .iter()
            .map(|r| {
                Json::Object(
                    answer
                        .columns
                        .iter()
                        .zip(r)
                        .map(|(c, v)| (c.key.clone(), v.clone()))
                        .collect(),
                )
            })
            .collect();
        data.insert(name.clone(), Json::Array(rows));
        columns.insert(
            name.clone(),
            serde_json::to_value(&answer.columns).map_err(internal)?,
        );
    }
    Ok((Json::Object(data), Json::Object(columns)))
}

/// A report to render: its spec, name and the organization its report
/// blocks are found from.
struct Found {
    spec: ReportSpec,
    name: String,
    org_id: Uuid,
}

/// The published report `key` from `org_id` up; else, when `key` is a
/// record kind's name, the report that kind's PDFs use there (chosen or
/// built in).
async fn resolve(conn: &mut PgConnection, org_id: Uuid, key: &str) -> Result<Found, RunError> {
    if let Some(item) = store::find(&mut *conn, Kind::Report, org_id, key)
        .await
        .map_err(internal)?
    {
        return Ok(Found {
            spec: serde_json::from_value(item.spec.unwrap_or(Json::Null)).map_err(internal)?,
            name: item.summary.name,
            org_id: item.summary.org_id,
        });
    }
    let Some(kind) = RecordKind::parse(key) else {
        return Err(RunError::NotFound(key.to_owned()));
    };
    for_kind(conn, org_id, kind).await
}

/// The report `kind`'s PDFs use at `org_id`: chosen there, or built in.
async fn for_kind(
    conn: &mut PgConnection,
    org_id: Uuid,
    kind: RecordKind,
) -> Result<Found, RunError> {
    if let Some(chosen) = store::default_for(&mut *conn, org_id, kind)
        .await
        .map_err(internal)?
    {
        let item = store::get(&mut *conn, Kind::Report, chosen.report_id)
            .await
            .map_err(internal)?;
        if let Some(spec) = item
            .spec
            .and_then(|s| serde_json::from_value::<ReportSpec>(s).ok())
            .filter(|s| s.record == Some(kind))
        {
            return Ok(Found {
                spec,
                name: item.summary.name,
                org_id: item.summary.org_id,
            });
        }
    }
    let builtin = crate::builtin::of(kind);
    Ok(Found {
        spec: builtin.spec,
        name: builtin.name,
        org_id,
    })
}

/// Renders the published report `key` (found from `org_id` up) for
/// `org_id`, with `params`, or for the record `record_id` (which must be
/// at `org_id` or below).
pub async fn render(
    pool: &PgPool,
    cache: &huxley_analytics::Cache,
    org_id: Uuid,
    key: &str,
    record_id: Option<Uuid>,
    params: &Map<String, Json>,
) -> Result<RenderedFile, RunError> {
    // Reports, report blocks, branding and datasets are found from the
    // organization up: those reads are system scope.
    let mut tx = begin_scoped(pool, &OrgScope::System)
        .await
        .map_err(internal)?;
    let found = resolve(&mut tx, org_id, key).await?;
    tx.commit().await.map_err(internal)?;
    render_found(pool, cache, org_id, key, found, record_id, params, 0).await
}

/// Renders record `record_id` of `kind` (at `org_id` or below) with the
/// report its PDFs use, as its PDF button does. `appended` pages (a
/// signature page) will follow it: its page count includes them.
pub async fn render_record(
    pool: &PgPool,
    cache: &huxley_analytics::Cache,
    org_id: Uuid,
    kind: RecordKind,
    record_id: Uuid,
    appended: usize,
) -> Result<RenderedFile, RunError> {
    let mut tx = begin_scoped(pool, &OrgScope::System)
        .await
        .map_err(internal)?;
    let found = for_kind(&mut tx, org_id, kind).await?;
    tx.commit().await.map_err(internal)?;
    render_found(
        pool,
        cache,
        org_id,
        kind.as_str(),
        found,
        Some(record_id),
        &Map::new(),
        appended,
    )
    .await
}

#[allow(clippy::too_many_arguments)] // what to render, and the pages after it
async fn render_found(
    pool: &PgPool,
    cache: &huxley_analytics::Cache,
    org_id: Uuid,
    key: &str,
    found: Found,
    record_id: Option<Uuid>,
    params: &Map<String, Json>,
    appended: usize,
) -> Result<RenderedFile, RunError> {
    let mut tx = begin_scoped(pool, &OrgScope::System)
        .await
        .map_err(internal)?;
    let spec = found.spec;
    let params = crate::params::resolve(&spec.parameters, params)
        .map_err(|(k, m)| RunError::Input(format!("params.{k}"), m))?;
    let orgs = subtree(&mut tx, org_id).await?;
    let record: Option<RecordData> = match (spec.record, record_id) {
        (Some(kind), Some(id)) => {
            // The record is read as the run reads everything else: at its
            // organization and below, so one elsewhere isn't found.
            let mut scoped = begin_scoped(pool, &OrgScope::Orgs(orgs.clone()))
                .await
                .map_err(internal)?;
            let data = records::load(&mut scoped, kind, id)
                .await
                .map_err(internal)?;
            scoped.commit().await.map_err(internal)?;
            let data =
                data.ok_or_else(|| RunError::Input("record_id".into(), "no such record".into()))?;
            if !orgs.contains(&data.org_id) {
                return Err(RunError::Input(
                    "record_id".into(),
                    "the record isn't at the run's organization or below".into(),
                ));
            }
            Some(data)
        }
        (Some(kind), None) => {
            return Err(RunError::Input(
                "record_id".into(),
                format!(
                    "the report is for a {}: give its id",
                    kind.label().to_lowercase()
                ),
            ));
        }
        (None, _) => None,
    };
    let (for_org, title, file_name) = match &record {
        Some(r) => (r.org_id, r.title.clone(), r.file_name.clone()),
        None => (org_id, found.name.clone(), format!("{key}.pdf")),
    };
    let OrgContext {
        org,
        brand,
        provider,
    } = org_context(&mut tx, for_org).await?;
    let mut ctx = json!({
        "params": params,
        "org": org,
        "brand": brand,
        "provider": provider,
        "now": time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
    });
    if let Some(r) = record {
        ctx["record"] = r.record;
    }
    // Queries cover the run's organization and those below it (a record's
    // report: the record's organization and below, within that).
    let scope = huxley_analytics::Scope::Orgs(if for_org == org_id {
        orgs
    } else {
        let below = subtree(&mut tx, for_org).await?;
        below.into_iter().filter(|o| orgs.contains(o)).collect()
    });
    let (data, columns) = queries(pool, cache, &mut tx, &spec, &ctx, &scope).await?;
    ctx["data"] = data;
    ctx["columns"] = columns;
    let template = spec.template();
    let blocks: BTreeMap<String, String> = store::included_blocks(&mut tx, found.org_id, &template)
        .await
        .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    let page = crate::layout::PageSetup {
        appended,
        ..spec.page.setup()
    };
    let doc_title = title.clone();
    let rendered = tokio::task::spawn_blocking(move || {
        crate::render(&template, &blocks, &ctx, page, &doc_title)
    })
    .await
    .map_err(internal)??;
    Ok(RenderedFile {
        pdf: rendered.pdf,
        file_name,
        title,
    })
}
