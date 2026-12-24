//! The semantic data layer's API (ADR-041): the sources you can query, and
//! queries over them. Each source is read with its own permission, in the
//! organizations where you hold it and its module is on.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_analytics::catalog::Requires;
use huxley_analytics::{Answer, QuerySpec, Scope, Source};
use huxley_db::{OrgScope, begin_scoped};
use serde::Serialize;
use utoipa::ToSchema;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/analytics/sources", get(list_sources))
        .route("/analytics/query", post(query))
}

/// The organizations where the caller can read `source`.
pub(crate) async fn scope_for(
    state: &AppState,
    authed: &Authed,
    source: &Source,
) -> ApiResult<Scope> {
    match authed
        .permission_scope(state, source.permission, source.module)
        .await?
    {
        OrgScope::System => Ok(Scope::All),
        OrgScope::Orgs(orgs) if orgs.is_empty() => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "You can't see this data",
        )),
        OrgScope::Orgs(orgs) => Ok(Scope::Orgs(orgs)),
    }
}

/// A source (from the catalog, or a dataset's) and where the caller may
/// read it.
pub(crate) async fn source_and_scope(
    state: &AppState,
    authed: &Authed,
    key: &str,
) -> ApiResult<(Source, Scope)> {
    let no_source = || ApiError::validation().with_field_error("/source", "there's no such source");
    if huxley_analytics::Source::is_dataset(key) {
        let scope = dataset_scope(state, authed).await?;
        let mut tx = begin_scoped(&state.db, &OrgScope::System)
            .await
            .map_err(db_err)?;
        let found = huxley_analytics::datasets::source(&mut tx, &scope, key)
            .await
            .map_err(map)?;
        tx.commit().await.map_err(db_err)?;
        Ok((found.ok_or_else(no_source)?, scope))
    } else {
        let source = huxley_analytics::catalog::source(key).ok_or_else(no_source)?;
        let scope = scope_for(state, authed, source).await?;
        let mut source = source.clone();
        restrict(state, authed, &mut source, &scope, Uncovered::Empty).await?;
        Ok((source, scope))
    }
}

/// Narrows the fields of `source` that need another permission (such as a
/// ticket's project, which needs `project:read`) to where the caller holds
/// it. Held everywhere in `scope`: the field is as it is. Held in some of
/// those organizations: the field reads as empty (`NULL`) on rows of the
/// others. Held nowhere there (or its module is off): see [`Uncovered`].
pub(crate) async fn restrict(
    state: &AppState,
    authed: &Authed,
    source: &mut Source,
    scope: &Scope,
    uncovered: Uncovered,
) -> ApiResult<()> {
    let mut needs: Vec<Requires> = Vec::new();
    for need in source.fields.iter().filter_map(|f| f.requires) {
        if !needs.contains(&need) {
            needs.push(need);
        }
    }
    for need in needs {
        let on = match need.module {
            None => true,
            Some(module) => crate::module_routes::require_module(state, module)
                .await
                .is_ok(),
        };
        let held = if on {
            authed
                .permission_scope(state, need.permission, need.module)
                .await?
        } else {
            OrgScope::Orgs(Vec::new())
        };
        match coverage(&held, scope) {
            Coverage::All => {}
            Coverage::None if uncovered == Uncovered::Hide => {
                source.fields.to_mut().retain(|f| f.requires != Some(need));
            }
            Coverage::None => {
                for field in source.fields.to_mut() {
                    if field.requires == Some(need) {
                        field.sql = format!("NULL::{}", sql_type(field.kind)).into();
                    }
                }
            }
            Coverage::Some(orgs) => {
                let list = orgs
                    .iter()
                    .map(uuid::Uuid::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                for field in source.fields.to_mut() {
                    if field.requires == Some(need) {
                        // Ids are uuids we format ourselves: safe to inline.
                        field.sql = format!(
                            "(CASE WHEN o.id = ANY('{{{list}}}'::uuid[]) THEN {} END)",
                            field.sql
                        )
                        .into();
                    }
                }
            }
        }
    }
    Ok(())
}

/// What becomes of a field whose second permission the caller holds
/// nowhere they read its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Uncovered {
    /// Left out (the catalog of sources, so builders don't offer it).
    Hide,
    /// Always empty (queries, so saved widgets and dashboards that use it
    /// still load, with nothing in it).
    Empty,
}

fn sql_type(kind: huxley_analytics::catalog::Kind) -> &'static str {
    use huxley_analytics::catalog::Kind;
    match kind {
        Kind::Text => "text",
        Kind::Number => "numeric",
        Kind::Bool => "boolean",
        Kind::Date => "date",
        Kind::Time => "timestamptz",
    }
}

/// Where a second permission is held, of the organizations a source is read in.
#[derive(Debug, PartialEq)]
enum Coverage {
    All,
    None,
    /// Only these (sorted, so equal callers share cached results).
    Some(Vec<uuid::Uuid>),
}

fn coverage(held: &OrgScope, scope: &Scope) -> Coverage {
    match (held, scope) {
        (OrgScope::System, _) => Coverage::All,
        (OrgScope::Orgs(held), Scope::All) => {
            if held.is_empty() {
                Coverage::None
            } else {
                let mut orgs = held.clone();
                orgs.sort();
                orgs.dedup();
                Coverage::Some(orgs)
            }
        }
        (OrgScope::Orgs(held), Scope::Orgs(want)) => {
            let mut orgs: Vec<uuid::Uuid> =
                want.iter().filter(|o| held.contains(o)).copied().collect();
            orgs.sort();
            orgs.dedup();
            if orgs.is_empty() {
                Coverage::None
            } else if want.iter().all(|o| held.contains(o)) {
                Coverage::All
            } else {
                Coverage::Some(orgs)
            }
        }
    }
}

/// The organizations where the caller can read datasets.
async fn dataset_scope(state: &AppState, authed: &Authed) -> ApiResult<Scope> {
    match authed
        .permission_scope(state, huxley_analytics::datasets::PERMISSION, None)
        .await?
    {
        OrgScope::System => Ok(Scope::All),
        OrgScope::Orgs(orgs) if orgs.is_empty() => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "You can't see datasets",
        )),
        OrgScope::Orgs(orgs) => Ok(Scope::Orgs(orgs)),
    }
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsCatalog {
    pub sources: Vec<Source>,
    /// What `within` filters accept, e.g. `last_30_days`.
    pub ranges: Vec<&'static str>,
}

/// The data sources you can query, with their fields.
#[utoipa::path(get, path = "/api/v1/analytics/sources", operation_id = "list_analytics_sources", tag = "analytics",
    responses((status = 200, body = AnalyticsCatalog)))]
pub async fn list_sources(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<AnalyticsCatalog>> {
    let mut sources = Vec::new();
    for source in huxley_analytics::SOURCES {
        if let Ok(scope) = scope_for(&state, &authed, source).await {
            let mut source = source.clone();
            restrict(&state, &authed, &mut source, &scope, Uncovered::Hide).await?;
            sources.push(source);
        }
    }
    if let Ok(scope) = dataset_scope(&state, &authed).await {
        let mut tx = begin_scoped(&state.db, &OrgScope::System)
            .await
            .map_err(db_err)?;
        sources.extend(
            huxley_analytics::datasets::sources(&mut tx, &scope)
                .await
                .map_err(map)?,
        );
        tx.commit().await.map_err(db_err)?;
    }
    Ok(Json(AnalyticsCatalog {
        sources,
        ranges: huxley_analytics::query::ranges().collect(),
    }))
}

pub(crate) fn map(e: huxley_analytics::AnalyticsError) -> ApiError {
    match e {
        huxley_analytics::AnalyticsError::Invalid(at, message) => {
            ApiError::validation().with_field_error(format!("/{at}"), message)
        }
        huxley_analytics::AnalyticsError::TooSlow => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "query-too-slow",
            "That took too long",
        )
        .with_detail("Narrow it down: a shorter time range, fewer groupings, or a filter."),
        huxley_analytics::AnalyticsError::Db(e) => ApiError::internal(&e),
    }
}

/// Runs a query: measures by dimensions over a source, filtered. Numbers
/// cover only the organizations where you can read the source. Results are
/// reused for up to a minute.
#[utoipa::path(post, path = "/api/v1/analytics/query", operation_id = "run_analytics_query", tag = "analytics",
    request_body = QuerySpec,
    responses(
        (status = 200, body = Answer),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json"),
    ))]
pub async fn query(
    State(state): State<AppState>,
    authed: Authed,
    Json(spec): Json<QuerySpec>,
) -> ApiResult<Json<Answer>> {
    let (source, scope) = source_and_scope(&state, &authed, &spec.source).await?;
    let pool = state.read_db.as_ref().unwrap_or(&state.db);
    let answer = huxley_analytics::run_for(pool, &state.analytics, &source, &spec, &scope)
        .await
        .map_err(map)?;
    Ok(Json(answer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn coverage_narrows_to_the_orgs_held() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(coverage(&OrgScope::System, &Scope::All), Coverage::All);
        assert_eq!(
            coverage(&OrgScope::Orgs(vec![a, b]), &Scope::Orgs(vec![a])),
            Coverage::All
        );
        assert_eq!(
            coverage(&OrgScope::Orgs(vec![a]), &Scope::Orgs(vec![a, b])),
            Coverage::Some(vec![a])
        );
        assert_eq!(
            coverage(&OrgScope::Orgs(vec![b]), &Scope::All),
            Coverage::Some(vec![b])
        );
        assert_eq!(
            coverage(&OrgScope::Orgs(vec![]), &Scope::Orgs(vec![a])),
            Coverage::None
        );
        assert_eq!(
            coverage(&OrgScope::Orgs(vec![b]), &Scope::Orgs(vec![a])),
            Coverage::None
        );
    }
}
