//! Rendering reports (ADR-133): what a template sees (`params`, `data`,
//! `record`, `org`, `brand`, `now`), running a report's analytics queries,
//! and rendering a record kind's PDF with the report chosen for it (or the
//! built-in one).

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use huxley_analytics::{QuerySpec, Scope, Source};
use huxley_db::{OrgScope, begin_scoped};
use huxley_reports::store::{self, Kind};
use huxley_reports::{RecordKind, RenderError, ReportSpec};
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// A render error as a 422 naming where it went wrong.
pub(crate) fn render_error(e: &RenderError) -> ApiError {
    let (slug, title) = match e {
        RenderError::Template { .. } => ("report-template", "The report's template has a problem"),
        RenderError::Markup { .. } => ("report-markup", "The report's markup has a problem"),
        RenderError::Limit(_) => ("report-too-large", "The report is too large"),
    };
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, slug, title).with_detail(e.to_string())
}

pub(crate) use huxley_reports::records::RecordData;

/// Who a report's queries run for.
pub(crate) enum QueryAs<'a> {
    /// The person rendering, with their own permission to each source,
    /// narrowed to `org` and below when given.
    Viewer(&'a Authed, Option<Uuid>),
    /// A record's PDF (record org, who downloads it): the record's
    /// organization and those below it, narrowed to what the downloader
    /// can see there. A source they can't read gives no rows rather than
    /// an error: whoever may see the record can always download it.
    Record(Uuid, Downloader<'a>),
}

/// Who downloads a record's PDF.
#[derive(Clone, Copy)]
pub(crate) enum Downloader<'a> {
    /// Staff (or an API token): each source at the organizations where
    /// they hold its permission (and its module is on), as on a dashboard.
    Staff(&'a Authed),
    /// A portal account: its own company only, as every portal read.
    Portal(&'a crate::portal_routes::PortalAuthed),
}

impl Downloader<'_> {
    /// Where the downloader may read `source` (`key` is how the report
    /// named it).
    async fn scope(&self, state: &AppState, key: &str, source: &Source) -> ApiResult<OrgScope> {
        match self {
            Self::Staff(authed) => {
                let (permission, module) = if Source::is_dataset(key) {
                    (huxley_analytics::datasets::PERMISSION, None)
                } else {
                    (source.permission, source.module)
                };
                authed.permission_scope(state, permission, module).await
            }
            Self::Portal(authed) => Ok(authed.scope()),
        }
    }
}

/// `scope` within `orgs` (a record's organization and those below it).
fn within(scope: OrgScope, orgs: &[Uuid]) -> Scope {
    match scope {
        OrgScope::System => Scope::Orgs(orgs.to_vec()),
        OrgScope::Orgs(mine) => {
            Scope::Orgs(orgs.iter().copied().filter(|o| mine.contains(o)).collect())
        }
    }
}

async fn subtree(state: &AppState, org: Uuid) -> ApiResult<Vec<Uuid>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM organizations WHERE path <@ (SELECT path FROM organizations WHERE id = $1)",
    )
    .bind(org)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(ids)
}

async fn source_for_record(state: &AppState, key: &str, scope: &Scope) -> ApiResult<Source> {
    let no_source = || ApiError::validation().with_field_error("/source", "there's no such source");
    if Source::is_dataset(key) {
        let mut tx = begin_scoped(&state.db, &OrgScope::System)
            .await
            .map_err(db_err)?;
        let found = huxley_analytics::datasets::source(&mut tx, scope, key)
            .await
            .map_err(crate::analytics_routes::map)?;
        tx.commit().await.map_err(db_err)?;
        found.ok_or_else(no_source)
    } else {
        huxley_analytics::catalog::source(key)
            .cloned()
            .ok_or_else(no_source)
    }
}

/// Runs a report's queries: each one's rows (maps by column key) as
/// `data.<name>`, and its columns as `columns.<name>`.
pub(crate) async fn run_queries(
    state: &AppState,
    spec: &ReportSpec,
    context: &Json,
    who: &QueryAs<'_>,
) -> ApiResult<(Json, Json)> {
    let mut data = Map::new();
    let mut columns = Map::new();
    if spec.data.is_empty() {
        return Ok((Json::Object(data), Json::Object(columns)));
    }
    let pool = state.read_db.as_ref().unwrap_or(&state.db).clone();
    let narrow = match who {
        QueryAs::Viewer(_, Some(org)) | QueryAs::Record(org, _) => {
            Some(subtree(state, *org).await?)
        }
        QueryAs::Viewer(_, None) => None,
    };
    for (name, query) in &spec.data {
        let at =
            |m: String| ApiError::validation().with_field_error(format!("/spec/data/{name}"), m);
        let rendered = huxley_reports::template::render_value(query, context)
            .map_err(|e| at(e.to_string()))?;
        let q: QuerySpec = serde_json::from_value(rendered).map_err(|e| at(e.to_string()))?;
        let (source, scope) = match who {
            QueryAs::Viewer(authed, _) => {
                crate::analytics_routes::source_and_scope(state, authed, &q.source)
                    .await
                    .map_err(|e| {
                        if e.status == StatusCode::FORBIDDEN {
                            ApiError::new(
                                StatusCode::FORBIDDEN,
                                "forbidden",
                                "You can't see this report's data",
                            )
                            .with_detail(format!(
                                "The query {name:?} reads {:?}, which you can't see.",
                                q.source
                            ))
                        } else {
                            e
                        }
                    })?
            }
            QueryAs::Record(_, by) => {
                // The source is found over the record's organizations (a
                // dataset defined there or above); its rows are read only
                // where the downloader can see them.
                let orgs = narrow.clone().unwrap_or_default();
                let source =
                    source_for_record(state, &q.source, &Scope::Orgs(orgs.clone())).await?;
                let scope = within(by.scope(state, &q.source, &source).await?, &orgs);
                (source, scope)
            }
        };
        let scope = match (scope, &narrow) {
            (scope, None) => scope,
            (Scope::All, Some(ids)) => Scope::Orgs(ids.clone()),
            (Scope::Orgs(mine), Some(ids)) => {
                Scope::Orgs(mine.into_iter().filter(|o| ids.contains(o)).collect())
            }
        };
        let answer = huxley_analytics::run_for(&pool, &state.analytics, &source, &q, &scope)
            .await
            .map_err(|e| match e {
                huxley_analytics::AnalyticsError::Invalid(field, m) => at(format!("{field}: {m}")),
                other => crate::analytics_routes::map(other),
            })?;
        let rows: Vec<Json> = answer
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
            serde_json::to_value(&answer.columns).map_err(db_err)?,
        );
    }
    Ok((Json::Object(data), Json::Object(columns)))
}

/// `org` and `brand` for an organization.
pub(crate) async fn org_context(state: &AppState, org_id: Uuid) -> ApiResult<(Json, Json)> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM organizations WHERE id = $1")
            .bind(org_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    let mut brand = huxley_portal::branding::at(&mut tx, org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let (id, name) = org.ok_or_else(ApiError::not_found)?;
    // A report's `brand` is its name, colour and logo, not the portal's CSS.
    brand.theme_css = None;
    Ok((
        json!({ "id": id, "name": name }),
        serde_json::to_value(&brand).map_err(db_err)?,
    ))
}

fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// The base context: `params`, `org`, `brand` and `now` (and `record`).
pub(crate) async fn context(
    state: &AppState,
    org_id: Uuid,
    params: Json,
    record: Option<Json>,
) -> ApiResult<Json> {
    let (org, brand) = org_context(state, org_id).await?;
    let mut ctx = json!({
        "params": params,
        "org": org,
        "brand": brand,
        "now": now(),
    });
    if let Some(r) = record {
        ctx["record"] = r;
    }
    Ok(ctx)
}

/// Renders a spec with a context (adding its query results) as a laid-out
/// document; `blocks_org` is where report blocks are looked up from;
/// `appended` pages (a signature page) follow it, counted in its page count.
pub(crate) async fn lay_out(
    state: &AppState,
    spec: &ReportSpec,
    mut ctx: Json,
    who: &QueryAs<'_>,
    blocks_org: Uuid,
    title: &str,
    appended: usize,
) -> ApiResult<(huxley_reports::pdf::Document, String)> {
    let (data, columns) = run_queries(state, spec, &ctx, who).await?;
    ctx["data"] = data;
    ctx["columns"] = columns;
    let template = spec.template();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let blocks = store::included_blocks(&mut tx, blocks_org, &template)
        .await
        .map_err(crate::report_routes::map_store)?;
    tx.commit().await.map_err(db_err)?;
    let page = huxley_reports::layout::PageSetup {
        appended,
        ..spec.page.setup()
    };
    let title = title.to_owned();
    tokio::task::spawn_blocking(move || {
        let markup = huxley_reports::template::render(&template, &blocks, &ctx)?;
        let doc = huxley_reports::lay_out(&markup, page, &title)?;
        Ok::<_, RenderError>((doc, template))
    })
    .await
    .map_err(db_err)?
    .map_err(|e| render_error(&e))
}

/// A PDF download.
pub(crate) fn pdf_response(bytes: Vec<u8>, file_name: &str) -> Response {
    let safe: String = file_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{safe}\""),
            ),
        ],
        bytes,
    )
        .into_response()
}

/// The spec a record kind renders with at `org_id`: the chosen report's
/// published spec (and the organization it belongs to), else the built-in.
pub(crate) async fn record_spec(
    state: &AppState,
    org_id: Uuid,
    kind: RecordKind,
) -> ApiResult<ReportSpec> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let chosen = store::default_for(&mut tx, org_id, kind)
        .await
        .map_err(crate::report_routes::map_store)?;
    let spec = match chosen {
        Some(d) => {
            let item = store::get(&mut tx, Kind::Report, d.report_id)
                .await
                .map_err(crate::report_routes::map_store)?;
            item.spec
                .and_then(|s| serde_json::from_value::<ReportSpec>(s).ok())
                .filter(|s| s.record == Some(kind))
        }
        None => None,
    };
    tx.commit().await.map_err(db_err)?;
    Ok(spec.unwrap_or_else(|| huxley_reports::builtin::of(kind).spec))
}

/// A record's PDF with the report chosen for its kind (else the built-in),
/// its queries limited to what `by` can see (callers have already checked
/// that `by` may see the record).
pub(crate) async fn render_record(
    state: &AppState,
    kind: RecordKind,
    data: RecordData,
    by: Downloader<'_>,
) -> ApiResult<Response> {
    let name = data.file_name.clone();
    Ok(pdf_response(
        record_pdf(state, kind, data, by, 0).await?,
        &name,
    ))
}

/// A record's PDF, as [`render_record`] downloads it; `appended` pages (a
/// signature page) will follow it.
pub(crate) async fn record_pdf(
    state: &AppState,
    kind: RecordKind,
    data: RecordData,
    by: Downloader<'_>,
    appended: usize,
) -> ApiResult<Vec<u8>> {
    let spec = record_spec(state, data.org_id, kind).await?;
    let params = huxley_reports::params::resolve(&spec.parameters, &Map::new())
        .map_err(|(k, m)| ApiError::validation().with_field_error(format!("/params/{k}"), m))?;
    let ctx = context(state, data.org_id, params, Some(data.record)).await?;
    let (doc, _) = lay_out(
        state,
        &spec,
        ctx,
        &QueryAs::Record(data.org_id, by),
        data.org_id,
        &data.title,
        appended,
    )
    .await?;
    Ok(huxley_reports::pdf::write(&doc))
}
