//! Huxley HTTP API.
//!
//! Every route follows the conventions in `docs/api-conventions.md`:
//! RFC 9457 problem details for errors, cursor pagination, `Idempotency-Key`
//! support on unsafe methods, and OpenAPI documentation generated with `utoipa`.

pub mod activity_routes;
mod advisory_budget_routes;
mod advisory_dashboard_routes;
mod advisory_plan_routes;
mod advisory_review_routes;
mod advisory_routes;
pub mod agent_adhoc_routes;
pub mod agent_approval_routes;
pub mod agent_binding_routes;
pub mod agent_routes;
pub mod agent_task_routes;
pub mod agreement_routes;
mod ai_provider_routes;
mod ai_routes;
pub mod analytics_routes;
mod announcement_routes;
mod approval_routes;
mod assistant;
mod assistant_routes;
pub mod audit_routes;
pub mod audit_stream_routes;
pub mod auth_routes;
pub mod authz;
pub mod billing_routes;
pub mod calendar_routes;
pub mod catalog_routes;
pub mod change_routes;
pub mod cmdb_routes;
mod connection_routes;
pub mod context;
mod costs;
pub mod crm_routes;
pub mod csat_routes;
pub mod csrf;
pub mod custom_css;
mod database_routes;
pub mod discovery_routes;
pub mod discovery_scan_routes;
mod portal_email_routes;
/// Huxley's built-in dashboards (ADR-134), installed when the API starts.
pub use huxley_reports::builtin_dashboards;
pub mod backup_routes;
pub mod dashboard_routes;
mod dataset_routes;
pub mod desk_routes;
pub mod dev_collab_routes;
pub mod dev_git_routes;
pub mod dev_routes;
pub mod email_routes;
mod engine_project_pack_routes;
mod engine_project_page_routes;
mod engine_project_routes;
pub mod entity_routes;
pub mod escalation_routes;
pub mod expense_routes;
mod folder_routes;
mod form_routes;
pub mod git_sync_routes;
mod graphql_routes;
mod grc_access_routes;
mod grc_assessment_routes;
mod grc_evidence_routes;
mod grc_policy_routes;
mod grc_program_routes;
mod grc_questionnaire_routes;
mod grc_risk_routes;
mod grc_routes;
mod grc_vendor_routes;
pub mod health;
mod home_routes;
mod hook_routes;
pub mod idempotency;
pub mod impersonation_routes;
mod integration_event_routes;
mod integration_routes;
pub mod inventory_routes;
mod item_delete;
pub mod kb_routes;
pub mod link_routes;
pub mod marketing_email_routes;
pub mod marketing_form_routes;
pub mod marketing_routes;
pub mod marketing_sender_routes;
pub mod mcp;
pub mod metrics;
pub mod mfa_routes;
pub mod module_routes;
pub mod notification_routes;
pub mod oauth_routes;
pub mod openapi;
pub mod org_routes;
pub mod pack_connections;
pub mod pack_registry;
mod pack_routes;
pub mod packs;
pub mod passkey_routes;
pub mod picklist_routes;
mod placement_routes;
pub mod portal_access_routes;
mod portal_advisory_routes;
pub mod portal_agent_routes;
pub mod portal_approval_routes;
pub mod portal_catalog_routes;
mod portal_compliance_routes;
pub mod portal_dashboard_routes;
pub mod portal_device_routes;
pub mod portal_invoice_routes;
pub mod portal_kb_routes;
pub mod portal_people_routes;
pub mod portal_project_routes;
pub mod portal_quote_routes;
pub mod portal_routes;
pub mod portal_sign_routes;
pub mod portal_site_routes;
pub mod portal_sso_routes;
pub mod portal_storefront_routes;
pub mod portal_ticket_routes;
pub mod price_book_routes;
pub mod problem;
pub mod problem_routes;
pub mod project_routes;
mod public_audit_routes;
mod public_form_routes;
pub mod purchasing_routes;
pub mod quote_routes;
pub mod rate_limit;
pub mod recommend_routes;
mod report_render;
mod report_routes;
pub mod required_packs;
pub mod retention_routes;
mod router;
mod run_insight_routes;
mod runner_routes;
pub mod sales_order_routes;
pub mod sales_routes;
pub mod scan_routes;
pub mod scim_routes;
pub mod scope_routes;
mod script_routes;
pub mod search_routes;
pub mod secret_link_routes;
pub mod secret_request_routes;
pub mod security_routes;
pub mod session;
pub mod setup_restore;
pub mod setup_routes;
pub mod sign_routes;
pub mod sign_sources;
mod snippet_routes;
pub mod sso_routes;
mod storage_routes;
pub mod storefront_routes;
pub mod suggestion_routes;
pub mod team_routes;
mod template_routes;
mod timesheet_routes;
pub mod token_routes;
pub mod triage_routes;
mod ui_preference_routes;
pub mod update_routes;
pub mod user_routes;
mod variable_routes;
pub mod vault_routes;
mod vendor_routes;
mod widget_routes;
mod workflow_routes;
pub mod workforce_routes;

pub use problem::{ApiError, ApiResult};
pub use router::router;

use std::sync::Arc;
use std::time::Duration;

use huxley_auth::AuthService;
use huxley_crypto::Crypto;
use huxley_db::sqlx::PgPool;
use huxley_notify::Broadcaster;
use huxley_sso::SsoService;
use huxley_storage::Storage;
use serde::Deserialize;

use crate::rate_limit::RateLimiter;

/// HTTP behavior settings (`[http]` in `huxley.toml`, or `HUXLEY_HTTP__*`).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ApiConfig {
    /// Take the client address from `X-Forwarded-For` (see `proxy_hops`).
    /// Enable only when every request reaches the API through proxies you
    /// control (Caddy and the web apps in the compose stack).
    pub trust_forwarded_for: bool,
    /// How many proxies in front of Huxley append to `X-Forwarded-For`
    /// (ADR-090): 1 for a reverse proxy or ingress alone, 2 with a CDN
    /// (Cloudflare, Azure Front Door) in front of it. The client is that
    /// many entries from the right. Needs `trust_forwarded_for`.
    pub proxy_hops: usize,
    /// A header your CDN sets to the client's address (`CF-Connecting-IP`,
    /// `X-Azure-ClientIP`, `True-Client-IP`), used before
    /// `X-Forwarded-For` when present. Only when the origin accepts traffic
    /// from the CDN alone, or anyone could set it. Needs
    /// `trust_forwarded_for`.
    pub client_ip_header: Option<String>,
    /// Mark the session cookie `Secure`. Disable only for local HTTP development.
    pub cookie_secure: bool,
    /// Sign-in attempts allowed per client address per minute.
    pub login_attempts_per_minute: u32,
    /// The client portal's public URL (e.g. `https://support.example.com`),
    /// for the sign-in links it emails. Without it, portal links aren't
    /// sent.
    pub portal_public_url: Option<String>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            trust_forwarded_for: false,
            proxy_hops: 1,
            client_ip_header: None,
            cookie_secure: true,
            login_attempts_per_minute: 20,
            portal_public_url: None,
        }
    }
}

/// Shared state for all handlers.
#[derive(Debug, Clone)]
pub struct AppState {
    pub db: PgPool,
    pub auth: AuthService,
    pub crypto: Crypto,
    pub sso: SsoService,
    /// Real-time notification fan-out. Run it with [`Broadcaster::run`].
    pub notifications: Broadcaster,
    /// Run ids whose run or steps changed, for live run views. Run it with
    /// [`Broadcaster::run`].
    pub run_changes: Broadcaster,
    /// Object storage for attachments. In-memory until [`AppState::with_storage`].
    pub storage: Storage,
    /// Starts and cancels workflow runs (workers execute them).
    pub engine: huxley_engine::Engine,
    /// Where runners connect (`runners.public_url`), told to them at enrolment.
    pub runner_gateway_url: Option<String>,
    /// Key fingerprints (`packs.trusted_keys`) whose signed packs are trusted.
    pub trusted_pack_keys: Arc<Vec<String>>,
    /// Pack registries to browse (`packs.registries`, ADR-093).
    pub pack_registries: Arc<pack_registry::PackRegistries>,
    /// The datasets SQL console's login (`datasets.console_url`), if set.
    pub datasets_console: Option<PgPool>,
    /// Reporting queries' read replica, if any (else `db`).
    pub read_db: Option<PgPool>,
    /// The upload scanner (`uploads.scan`, ADR-094), to report on; the
    /// scheduler does the scanning.
    pub scanner: Option<Arc<huxley_scan::Scanner>>,
    /// Recent reporting results (ADR-041).
    pub analytics: Arc<huxley_analytics::Cache>,
    pub config: Arc<ApiConfig>,
    pub login_limiter: Arc<RateLimiter>,
    /// Public form links, per client address.
    pub public_limiter: Arc<RateLimiter>,
    /// OAuth registration, token and revocation requests, per client address.
    pub oauth_limiter: Arc<RateLimiter>,
    /// Integration event callbacks, per connection (ADR-129).
    pub event_limiter: Arc<RateLimiter>,
    /// The marketing sending-domain DNS check (sc-337): its rate limit
    /// and where it looks TXT records up.
    pub dns_check: Arc<marketing_sender_routes::DnsCheck>,
    /// Passkeys for portal accounts, bound to `portal_public_url` (ADR-124).
    /// `None` without a portal URL.
    pub portal_webauthn: Option<Arc<webauthn_rs::prelude::Webauthn>>,
    /// The Huxley Agent, when `agents.enabled`; its routes answer 404
    /// otherwise.
    pub agents: Option<Arc<agent_routes::AgentsApi>>,
    /// Checks for new releases (`updates`, ADR-126). Off until the server
    /// sets it from its configuration.
    pub updates: Arc<huxley_updates::Checker>,
    /// The operator's custom stylesheets (`[ui]`), read at startup.
    pub custom_css: Arc<custom_css::CustomCss>,
    /// The database owner's pool, for the setup wizard's Restore From Backup
    /// (sc-328), which replaces the database. None: that restore is
    /// `huxley backup restore` only.
    pub owner_db: Option<PgPool>,
}

/// Requests to public form links one client address may make a minute.
pub const PUBLIC_FORMS_PER_MINUTE: u32 = 30;
/// OAuth registration, token and revocation requests one client address may
/// make a minute. Clients refresh hourly; registering is once per client.
pub const OAUTH_REQUESTS_PER_MINUTE: u32 = 30;
/// Integration event callbacks one connection may receive a minute
/// (ADR-129). Microsoft Graph batches notifications, so this is requests,
/// not events.
pub const INTEGRATION_EVENTS_PER_MINUTE: u32 = 600;
/// Marketing sending-domain DNS checks one user may run a minute (each is
/// a few TXT lookups).
pub const DNS_CHECKS_PER_MINUTE: u32 = 10;

impl AppState {
    pub fn new(db: PgPool, auth: AuthService, crypto: Crypto, config: ApiConfig) -> Self {
        let login_limiter = Arc::new(RateLimiter::new(
            db.clone(),
            "login",
            config.login_attempts_per_minute,
            Duration::from_secs(60),
        ));
        let (public_db, oauth_db, event_db, dns_db) =
            (db.clone(), db.clone(), db.clone(), db.clone());
        // Workflows started from the API render callback URLs too.
        let engine = huxley_engine::Engine::new(db.clone(), crypto.clone())
            .with_public_url(auth.config().public_url.clone())
            .with_portal_url(config.portal_public_url.clone());
        let portal_webauthn = config
            .portal_public_url
            .as_deref()
            .and_then(huxley_portal::passkey::relying_party)
            .map(Arc::new);
        Self {
            agents: None,
            portal_webauthn,
            db,
            sso: SsoService::new(auth.clone(), crypto.clone())
                .expect("the HTTP client for single sign-on builds"),
            notifications: Broadcaster::new(),
            run_changes: Broadcaster::for_channel(huxley_engine::runs::RUN_CHANGES),
            storage: Storage::memory(),
            engine,
            runner_gateway_url: None,
            trusted_pack_keys: Arc::new(Vec::new()),
            pack_registries: Arc::new(pack_registry::PackRegistries::new(Vec::new())),
            datasets_console: None,
            read_db: None,
            scanner: None,
            updates: Arc::new(huxley_updates::Checker::off()),
            custom_css: Arc::new(custom_css::CustomCss::default()),
            owner_db: None,
            analytics: Arc::new(huxley_analytics::Cache::default()),
            auth,
            crypto,
            config: Arc::new(config),
            login_limiter,
            public_limiter: Arc::new(RateLimiter::new(
                public_db,
                "public_forms",
                PUBLIC_FORMS_PER_MINUTE,
                Duration::from_secs(60),
            )),
            oauth_limiter: Arc::new(RateLimiter::new(
                oauth_db,
                "oauth",
                OAUTH_REQUESTS_PER_MINUTE,
                Duration::from_secs(60),
            )),
            event_limiter: Arc::new(RateLimiter::new(
                event_db,
                "integration_events",
                INTEGRATION_EVENTS_PER_MINUTE,
                Duration::from_secs(60),
            )),
            dns_check: Arc::new(marketing_sender_routes::DnsCheck::new(
                dns_db,
                huxley_marketing::dns::Dns::System,
            )),
        }
    }

    /// Uses `storage` for attachments and spilled workflow payloads.
    #[must_use]
    pub fn with_storage(mut self, storage: Storage) -> Self {
        self.engine = self.engine.with_storage(storage.clone());
        self.storage = storage;
        self
    }

    /// Gives the setup wizard's Restore From Backup the owner's pool.
    #[must_use]
    pub fn with_owner_db(mut self, owner: PgPool) -> Self {
        self.owner_db = Some(owner);
        self
    }
}
