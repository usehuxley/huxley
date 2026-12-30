use std::any::Any;
use std::time::Duration;

use axum::Router;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use http::{HeaderName, Request, StatusCode, header};
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::sensitive_headers::SetSensitiveRequestHeadersLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::{
    ApiError, AppState, agent_routes, ai_routes, approval_routes, assistant_routes, audit_routes,
    auth_routes, cmdb_routes, connection_routes, crm_routes, csrf, dataset_routes, desk_routes,
    entity_routes, form_routes, health, hook_routes, integration_routes, kb_routes, mcp,
    mfa_routes, module_routes, notification_routes, oauth_routes, openapi, org_routes, pack_routes,
    passkey_routes, public_form_routes, runner_routes, script_routes, search_routes,
    security_routes, setup_routes, snippet_routes, sso_routes, team_routes, template_routes,
    token_routes, user_routes, variable_routes, vault_routes, workflow_routes, workforce_routes,
};

const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Sync webhooks wait up to 5 minutes for their run.
const HOOK_TIMEOUT: Duration = Duration::from_secs(310);
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Builds the full API router with the standard middleware stack.
/// The contracts, sales, inventory (and purchasing) and billing modules.
/// Routes that take files, with the upload limit (plus room for the form).
fn upload_routes(state: &AppState) -> Router<AppState> {
    let limit = usize::try_from(state.storage.max_upload_bytes())
        .unwrap_or(usize::MAX)
        .saturating_add(64 * 1024);
    entity_routes::attachment_routes(limit)
        .merge(crate::expense_routes::routes(limit))
        .merge(crate::grc_routes::upload_routes(limit))
        .merge(crate::grc_evidence_routes::upload_routes(limit))
        .merge(crate::grc_vendor_routes::upload_routes(limit))
        .merge(crate::sign_routes::routes(limit))
        .merge(crate::sign_sources::routes())
}

fn business_routes() -> Router<AppState> {
    crate::agreement_routes::routes()
        .merge(crate::sales_routes::routes())
        .nest("/storefront", crate::storefront_routes::routes())
        .merge(crate::price_book_routes::routes())
        .merge(crate::inventory_routes::routes())
        .merge(crate::purchasing_routes::routes())
        .merge(crate::vendor_routes::routes())
        .merge(crate::sales_order_routes::routes())
        .merge(crate::activity_routes::routes())
        .merge(crate::scope_routes::routes())
        .merge(crate::billing_routes::routes())
        .merge(crate::grc_routes::routes())
        .merge(crate::grc_program_routes::routes())
        .merge(crate::grc_evidence_routes::routes())
        .merge(crate::grc_risk_routes::routes())
        .merge(crate::grc_access_routes::routes())
        .merge(crate::grc_vendor_routes::routes())
        .merge(crate::advisory_routes::routes())
        .merge(crate::advisory_plan_routes::routes())
        .merge(crate::advisory_budget_routes::routes())
        .merge(crate::advisory_review_routes::routes())
        .merge(crate::advisory_dashboard_routes::routes())
        .merge(crate::grc_assessment_routes::routes())
        .merge(crate::grc_questionnaire_routes::routes())
        .merge(crate::grc_policy_routes::routes())
}

/// Instance administration: data retention, audit streaming, upload
/// scanning and the Huxley Agent.
fn platform_routes() -> Router<AppState> {
    Router::new()
        .nest(
            "/agents",
            agent_routes::routes()
                .merge(crate::agent_approval_routes::routes())
                .merge(crate::agent_binding_routes::routes())
                .merge(crate::agent_task_routes::routes())
                .merge(crate::agent_adhoc_routes::routes())
                .merge(crate::agent_task_routes::standing_routes())
                .merge(crate::agent_task_routes::update_routes()),
        )
        .merge(crate::retention_routes::routes())
        .merge(crate::backup_routes::routes())
        .merge(crate::setup_restore::routes())
        .merge(crate::email_routes::routes())
        .merge(crate::update_routes::routes())
        .merge(crate::audit_stream_routes::routes())
        .merge(crate::git_sync_routes::routes())
        .merge(crate::scan_routes::routes())
}

/// Folders and engine projects: how the engine's items are organized.
fn organizing_routes() -> Router<AppState> {
    Router::new()
        .nest("/folders", crate::folder_routes::routes())
        .nest("/engine-projects", crate::engine_project_routes::routes())
        .merge(crate::link_routes::routes())
        .merge(crate::picklist_routes::routes())
        .merge(crate::dev_routes::routes())
        .merge(crate::dev_collab_routes::routes())
        .merge(crate::dev_git_routes::routes())
        .merge(crate::marketing_routes::routes())
        .merge(crate::marketing_sender_routes::routes())
        .merge(crate::marketing_email_routes::routes())
        .merge(crate::marketing_form_routes::routes())
}

#[allow(clippy::too_many_lines)] // every route group
pub fn router(state: AppState) -> Router {
    let body_limit = MAX_BODY_BYTES
        .max(
            usize::try_from(state.storage.max_upload_bytes())
                .unwrap_or(usize::MAX)
                .saturating_add(1024 * 1024),
        )
        .max(integration_routes::MAX_IMPORT_BYTES);
    let api_v1 = Router::new()
        .route("/openapi.json", get(openapi::openapi_json))
        .nest("/auth", auth_routes::routes())
        .nest("/auth/mfa", mfa_routes::routes())
        .nest("/auth/passkeys", passkey_routes::routes())
        .nest("/auth/oidc", sso_routes::sign_in_routes())
        .nest("/auth/tokens", token_routes::own_routes())
        .nest("/auth/connected-apps", oauth_routes::connected_app_routes())
        .nest("/oauth", oauth_routes::consent_routes())
        .nest("/service-accounts", token_routes::service_account_routes())
        .nest("/security/sso/providers", sso_routes::admin_routes())
        .nest(
            "/orgs",
            org_routes::routes()
                .merge(crm_routes::org_routes())
                .merge(desk_routes::org_routes()),
        )
        .merge(crm_routes::record_routes())
        .merge(crm_routes::map_routes())
        .merge(desk_routes::routes())
        .merge(cmdb_routes::routes())
        .merge(crate::discovery_routes::routes())
        .merge(crate::discovery_scan_routes::routes())
        .nest("/catalog/products", crate::catalog_routes::routes())
        .merge(business_routes())
        .merge(crate::portal_access_routes::routes())
        .merge(crate::portal_sso_routes::staff_routes())
        .merge(crate::analytics_routes::routes())
        .merge(crate::dashboard_routes::routes())
        .merge(crate::placement_routes::routes())
        .merge(crate::home_routes::routes())
        .merge(crate::csat_routes::staff_routes())
        .nest("/workforce", workforce_routes::routes())
        .nest("/timesheets", crate::timesheet_routes::routes())
        .nest("/kb", kb_routes::routes())
        .nest("/vault", vault_routes::routes())
        .nest("/secret-links", crate::secret_link_routes::routes())
        .nest("/secret-requests", crate::secret_request_routes::routes())
        .nest("/search", search_routes::routes())
        .nest("/audit", audit_routes::routes())
        .nest("/modules", module_routes::routes())
        .nest("/teams", team_routes::routes())
        .nest("/notifications", notification_routes::routes())
        .merge(crate::ui_preference_routes::routes())
        .merge(crate::announcement_routes::routes())
        .nest("/workflows", workflow_routes::workflow_routes())
        .merge(organizing_routes())
        .nest("/runs", workflow_routes::run_routes())
        .nest("/jobs", workflow_routes::job_routes())
        .nest("/integrations", integration_routes::routes())
        .nest("/connections", connection_routes::routes())
        .nest("/approvals", approval_routes::routes())
        .nest("/forms", form_routes::routes())
        .nest("/scripts", script_routes::routes())
        .nest("/snippets", snippet_routes::routes())
        .nest("/reports", crate::report_routes::routes())
        .nest("/report-blocks", crate::report_routes::block_routes())
        .nest("/widgets", crate::report_routes::widget_routes())
        .nest("/runners", runner_routes::routes())
        .nest("/templates", template_routes::routes())
        .nest("/packs", pack_routes::routes())
        .nest("/datasets", dataset_routes::routes())
        .nest("/ai", ai_routes::routes())
        .nest("/assistant", assistant_routes::routes())
        .nest("/security", security_routes::routes())
        .merge(user_routes::routes())
        .merge(crate::impersonation_routes::routes())
        .merge(entity_routes::routes())
        .merge(module_routes::org_routes().merge(setup_routes::routes()))
        .merge(variable_routes::routes())
        .merge(upload_routes(&state))
        .merge(platform_routes())
        .route_layer(middleware::from_fn(crate::metrics::track))
        .layer(middleware::from_fn(csrf::require_header));

    let stack = ServiceBuilder::new()
        .layer(SetSensitiveRequestHeadersLayer::new([
            header::AUTHORIZATION,
            header::COOKIE,
        ]))
        .layer(SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid))
        .layer(TraceLayer::new_for_http().make_span_with(make_span))
        .layer(PropagateRequestIdLayer::new(REQUEST_ID))
        .layer(CatchPanicLayer::custom(handle_panic))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        // The hard cap fits the largest upload or spec import. JSON bodies
        // keep axum's own 2 MB extractor limit; only those routes raise it.
        .layer(RequestBodyLimitLayer::new(body_limit));

    let main = Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(health::readyz))
        .nest("/api/v1", api_v1)
        // The client portal's own API: portal sessions only (ADR-040).
        .nest("/api/portal/v1", portal_api(&state))
        .nest("/scim/v2", scim_api())
        .fallback(not_found)
        .layer(stack);

    let hooks = hook_routes();

    // Tool calls (MCP, the assistant) go through the API router itself.
    let internal = mcp::Internal(main.clone().with_state(state.clone()));
    let mcp_routes = mcp_routes();

    Router::new()
        .merge(hooks)
        .merge(oauth_public_routes())
        .merge(mcp_routes)
        .merge(main)
        .layer(axum::Extension(internal))
        .with_state(state)
}

/// The client portal's API, with the anti-forgery header required.
fn portal_api(state: &AppState) -> Router<AppState> {
    let upload_limit = usize::try_from(state.storage.max_upload_bytes())
        .unwrap_or(usize::MAX)
        .saturating_add(64 * 1024);
    crate::portal_routes::routes()
        .merge(crate::portal_compliance_routes::upload_routes(upload_limit))
        .merge(crate::portal_ticket_routes::routes())
        .merge(crate::portal_sso_routes::portal_routes())
        .merge(crate::portal_catalog_routes::routes())
        .merge(crate::portal_kb_routes::routes())
        .merge(crate::portal_device_routes::routes())
        .merge(crate::portal_site_routes::routes())
        .merge(crate::portal_agent_routes::routes())
        .merge(crate::portal_approval_routes::routes())
        .merge(crate::portal_people_routes::routes())
        .merge(crate::portal_dashboard_routes::routes())
        .merge(crate::placement_routes::portal_routes())
        .merge(crate::portal_project_routes::routes())
        .merge(crate::portal_quote_routes::routes())
        .merge(crate::portal_storefront_routes::routes())
        .merge(crate::portal_invoice_routes::routes())
        .merge(crate::portal_compliance_routes::routes())
        .merge(crate::portal_advisory_routes::routes())
        .merge(crate::csat_routes::portal_routes())
        .merge(crate::announcement_routes::portal_routes())
        .merge(crate::portal_email_routes::portal_routes())
        .merge(crate::portal_sign_routes::routes())
        .merge(crate::secret_link_routes::portal_routes())
        .merge(crate::secret_request_routes::portal_routes())
        .route_layer(middleware::from_fn(crate::metrics::track))
        .layer(middleware::from_fn(csrf::require_header))
}

/// SCIM for identity providers (ADR-088): its own token, no anti-forgery
/// header (no cookies).
fn scim_api() -> Router<AppState> {
    crate::scim_routes::routes().route_layer(middleware::from_fn(crate::metrics::track))
}

/// Webhooks, public forms and callbacks: outside /api/v1 (no sessions or
/// CSRF), with a longer timeout for sync responses and a smaller body limit.
fn hook_routes() -> Router<AppState> {
    // Webhooks: outside /api/v1 (no sessions or CSRF), with a longer timeout
    // for sync responses and a smaller body limit.
    Router::new()
        .route(
            "/hooks/{public_id}",
            axum::routing::post(hook_routes::receive),
        )
        // Git sources for development stories (ADR-131).
        .route(
            "/hooks/dev/{token}",
            axum::routing::post(crate::dev_git_routes::receive),
        )
        // Integration events, per connection (ADR-129).
        .route(
            "/hooks/c/{connection_id}/{token}",
            axum::routing::post(crate::integration_event_routes::receive)
                .get(crate::integration_event_routes::receive_get),
        )
        // One-click unsubscribe from portal emails' List-Unsubscribe
        // header (RFC 8058; ADR-135 addendum).
        .route(
            "/hooks/email/unsubscribe/{token}",
            axum::routing::post(crate::portal_email_routes::one_click)
                .get(crate::portal_email_routes::one_click_page),
        )
        // Campaign email's unsubscribe page and tracking (ADR-146).
        .merge(crate::marketing_email_routes::hook_routes())
        // Sign-up forms and their confirmation links (sc-330).
        .merge(crate::marketing_form_routes::hook_routes())
        // Forms filled in through public links.
        .route(
            "/public/forms/{token}",
            axum::routing::get(public_form_routes::form).post(public_form_routes::submit),
        )
        // Auditors' read-only links to a compliance program.
        .route(
            "/public/audit/{token}",
            axum::routing::get(crate::public_audit_routes::open),
        )
        .route(
            "/public/audit/{token}/evidence/{evidence_id}",
            axum::routing::get(crate::public_audit_routes::evidence_file),
        )
        // Callback URLs of parked wait_for_callback steps.
        .route(
            "/callbacks/{token}",
            axum::routing::post(hook_routes::callback)
                .put(hook_routes::callback)
                .get(hook_routes::callback),
        )
        .layer(
            ServiceBuilder::new()
                .layer(SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid))
                .layer(TraceLayer::new_for_http().make_span_with(make_span))
                .layer(PropagateRequestIdLayer::new(REQUEST_ID))
                .layer(CatchPanicLayer::custom(handle_panic))
                .layer(TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    HOOK_TIMEOUT,
                ))
                .layer(RequestBodyLimitLayer::new(hook_routes::MAX_BODY)),
        )
}

/// OAuth discovery, registration, token and revocation endpoints (no
/// sessions or CSRF: clients call them directly), with a small body limit.
fn oauth_public_routes() -> Router<AppState> {
    oauth_routes::public_routes().layer(
        ServiceBuilder::new()
            .layer(SetSensitiveRequestHeadersLayer::new([
                header::AUTHORIZATION,
            ]))
            .layer(SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid))
            .layer(TraceLayer::new_for_http().make_span_with(make_span))
            .layer(PropagateRequestIdLayer::new(REQUEST_ID))
            .layer(CatchPanicLayer::custom(handle_panic))
            .layer(TimeoutLayer::with_status_code(
                StatusCode::REQUEST_TIMEOUT,
                REQUEST_TIMEOUT,
            ))
            .layer(RequestBodyLimitLayer::new(64 * 1024)),
    )
}

/// `/mcp`: the MCP server (its tool calls go through the API router).
fn mcp_routes() -> Router<AppState> {
    Router::new()
        .route("/mcp", axum::routing::post(mcp::post).get(mcp::get))
        .layer(
            ServiceBuilder::new()
                .layer(SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid))
                .layer(TraceLayer::new_for_http().make_span_with(make_span))
                .layer(PropagateRequestIdLayer::new(REQUEST_ID))
                .layer(CatchPanicLayer::custom(handle_panic))
                .layer(TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    REQUEST_TIMEOUT,
                ))
                .layer(RequestBodyLimitLayer::new(4 * 1024 * 1024)),
        )
}

/// One span per request, continuing the caller's trace if it sent `traceparent`.
fn make_span<B>(request: &Request<B>) -> tracing::Span {
    let request_id = request
        .headers()
        .get(&REQUEST_ID)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let span = tracing::info_span!(
        "http.request",
        otel.name = %format!("{} {}", request.method(), request.uri().path()),
        http.request.method = %request.method(),
        url.path = %request.uri().path(),
        request_id = %request_id,
    );
    huxley_telemetry::set_parent_from_headers(&span, request.headers());
    span
}

async fn not_found() -> ApiError {
    ApiError::not_found()
}

fn handle_panic(_payload: Box<dyn Any + Send + 'static>) -> Response {
    tracing::error!("request handler panicked");
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        "Internal server error",
    )
    .into_response()
}
