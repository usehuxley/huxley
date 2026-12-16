//! Running widgets (ADR-134): a widget's answer for a range, and for a code
//! visual the SVG its template draws (cleaned on the server). The library
//! itself (`/api/v1/widgets`: list, create, drafts, versions) is served with
//! reports' and report blocks' (`report_routes`).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use huxley_analytics::widgets::{self, Chart, WidgetSpec};
use huxley_analytics::{Answer, Scope, Source};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

// Routed with the library in `report_routes::widget_routes`.

/// A widget's answer, or why there's none.
#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WidgetResult {
    pub answer: Option<Answer>,
    /// A code visual's drawing: an SVG cleaned of anything but drawing
    /// (show it as an image).
    pub svg: Option<String>,
    /// Why there's no answer (or no drawing), for people.
    pub problem: Option<String>,
}

impl WidgetResult {
    pub(crate) fn problem(message: impl Into<String>) -> Self {
        Self {
            problem: Some(message.into()),
            ..Self::default()
        }
    }
}

/// The range a page asked for, if it's one there is (default: last 30 days).
pub(crate) fn range_or_default(range: Option<&str>) -> String {
    range
        .filter(|r| huxley_analytics::query::ranges().any(|k| k == *r))
        .unwrap_or("last_30_days")
        .to_owned()
}

/// Runs `spec` over `source` in `scope` for `range`, and draws a code
/// visual. The caller has decided where the reader may see the source.
pub(crate) async fn answer(
    state: &AppState,
    spec: &WidgetSpec,
    title: &str,
    range: &str,
    source: &Source,
    scope: &Scope,
) -> WidgetResult {
    let query = spec.query_for(range);
    let pool = state.read_db.as_ref().unwrap_or(&state.db);
    let answer =
        match huxley_analytics::run_for(pool, &state.analytics, source, &query, scope).await {
            Ok(a) => a,
            Err(huxley_analytics::AnalyticsError::TooSlow) => {
                return WidgetResult::problem("This took too long; try a shorter range.");
            }
            Err(huxley_analytics::AnalyticsError::Invalid(at, message)) => {
                return WidgetResult::problem(format!("{at}: {message}"));
            }
            Err(e) => {
                tracing::warn!(error = %e, "a widget's query failed");
                return WidgetResult::problem("Couldn't load this.");
            }
        };
    let mut out = WidgetResult::default();
    if spec.visual.chart == Chart::Code
        && let Some(template) = &spec.visual.template
    {
        let context = huxley_reports::svgcode::context(&answer, title, range, &spec.visual.colors);
        match huxley_reports::svgcode::render(template, &context) {
            Ok(svg) => out.svg = Some(svg),
            Err(e) => out.problem = Some(format!("The drawing has a problem: {e}")),
        }
    }
    out.answer = Some(answer);
    out
}

/// Where staff may read `key`'s source: their own permission to it (and
/// its module), narrowed to `org` and below when given. `Err` is for
/// people: why it's not available.
pub(crate) async fn staff_source(
    state: &AppState,
    authed: &Authed,
    key: &str,
) -> Result<(Source, Scope), String> {
    match crate::analytics_routes::source_and_scope(state, authed, key).await {
        Ok(found) => Ok(found),
        Err(e) if e.status == StatusCode::FORBIDDEN => Err("Not available to you.".into()),
        Err(_) => Err("There's no such source here.".into()),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunWidgetRequest {
    /// The widget: a library widget's published spec, a draft, or a
    /// dashboard's one-off widget.
    pub spec: WidgetSpec,
    /// Its title (a code visual's template sees it).
    #[serde(default)]
    pub title: Option<String>,
    /// A named range, e.g. `last_30_days` (the default).
    #[serde(default)]
    pub range: Option<String>,
    /// Only this organization and those below it.
    #[serde(default)]
    pub org_id: Option<Uuid>,
}

/// Runs a widget with your own access (as a dashboard does): its answer,
/// and a code visual's SVG. A source you can't read is a `problem`, not an
/// error, so a page shows the rest; a spec that's wrong is a 422.
#[utoipa::path(post, path = "/api/v1/widgets/run", operation_id = "run_widget", tag = "analytics",
    request_body = RunWidgetRequest,
    responses((status = 200, body = WidgetResult),
        (status = 403, body = ApiError, content_type = "application/problem+json"),
        (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn run_widget(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<RunWidgetRequest>,
) -> ApiResult<Json<WidgetResult>> {
    let scope = authed
        .permission_scope(&state, permissions::DASHBOARD_READ, None)
        .await?;
    if matches!(&scope, OrgScope::Orgs(orgs) if orgs.is_empty()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "You can't see dashboards",
        ));
    }
    let mut spec = body.spec;
    widgets::check(&spec).map_err(|e| match e {
        huxley_analytics::AnalyticsError::Invalid(at, message) => {
            ApiError::validation().with_field_error(format!("/spec/{at}"), message)
        }
        other => crate::analytics_routes::map(other),
    })?;
    if let Some(t) = &spec.visual.template {
        huxley_reports::svgcode::check(t).map_err(|e| {
            ApiError::validation().with_field_error("/spec/visual/template", e.to_string())
        })?;
    }
    if body.org_id.is_some() {
        spec.query.org_id = body.org_id;
    }
    let range = range_or_default(body.range.as_deref());
    let title = body.title.unwrap_or_default();
    let result = match staff_source(&state, &authed, &spec.query.source).await {
        Err(why) => WidgetResult::problem(why),
        Ok((source, scope)) => answer(&state, &spec, &title, &range, &source, &scope).await,
    };
    Ok(Json(result))
}
