//! The Huxley workflow engine (design doc §6.4, ADR-002, ADR-003, ADR-021).
//!
//! - [`queue`]: the PostgreSQL job queue.
//! - The journal (`step_runs`) records every step attempt; an **advance**
//!   job walks the document against it and makes progress; a **step** job
//!   executes one step with side effects.
//! - [`run_workers`] runs the worker loop: claim, execute, heartbeat.
//!
//! Start runs with [`Engine::start_run`] inside the transaction that wants
//! them; they begin once it commits.

pub mod access_sync;
mod action;
mod advisory;
mod agent;
mod ai;
mod announce;
pub use ai::{fence, with_note};
pub mod approval;
pub mod audit_stream;
mod autodoc;
pub mod backup;
mod calendar;
mod callback;
mod cmdb;
mod contracts;
mod crm;
mod csat;
mod database;
mod dataset;
mod decisions;
mod desk;
mod dev;
mod discovery;
mod discovery_scan;
mod dispatch;
mod egress;
mod email;
mod expenses;
mod feed;
mod finance;
mod geocode;
pub use geocode::{geocode_next, run_geocoder};
pub mod git_sync;
mod graphql;
mod graphql_ws;
mod grc;
mod hooks;
mod http;
pub mod insights;
mod journal;
mod kb;
mod lookup;
mod marketing;
mod marketing_actions;
mod marketing_bounces;
mod mcp;
mod mcp_auth;
pub mod metrics;
mod notify;
pub mod oauth;
mod pages;
mod payload;
mod platform_actions;
mod procurement;
pub mod queue;
mod rate;
pub mod replay;
pub mod retention;
mod run;
pub mod runs;
mod sales;
mod sales_orders;
pub mod scan;
pub mod script;
mod script_credentials;
mod secret_links;
mod sign;
mod step;
mod storage;
mod tickets;
mod timesheets;
mod triage;
mod walk;
mod work_actions;
mod worker;

use std::sync::Arc;

use huxley_crypto::{Crypto, CryptoError};
use huxley_db::DbError;
use sqlx::PgPool;
use uuid::Uuid;

pub use callback::CallbackRequest;
pub use database::identity::DatabaseIdentityConfig;
pub use egress::{Blocked, EgressConfig, allowed_addrs};
pub use graphql::{
    GraphqlArgument, GraphqlOperation, GraphqlSchema, TRY_SUBSCRIPTION_EVENTS,
    TRY_SUBSCRIPTION_SECONDS,
};
pub use journal::{StepStatus, step_key};
pub use mcp::{McpTools, ToolsFetch};
pub use mcp_auth::McpAuthDiscovery;
pub use payload::{PayloadConfig, SPILLED};
pub use run::{Preview, RunStatus, StartRun, secret_input_names};
pub use walk::MAX_FOREACH_ITEMS;
pub use worker::{EngineConfig, PollConfig, WorkerConfig, run_workers};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    /// A stored document or value couldn't be read.
    #[error("{0}")]
    Document(String),
    #[error("start a run with either a published version or a draft document")]
    InvalidStart,
    #[error("organization variables: {0}")]
    Variables(#[from] huxley_variables::VariableError),
    /// Object storage (spilled payloads) failed.
    #[error("object storage: {0}")]
    Storage(String),
    /// Settings that don't fit: `field: what fits`.
    #[error("{0}")]
    Invalid(String),
}

impl From<sqlx::Error> for EngineError {
    fn from(error: sqlx::Error) -> Self {
        Self::Db(DbError::Sqlx(error))
    }
}

pub type EngineResult<T> = Result<T, EngineError>;

/// The engine. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Engine {
    db: PgPool,
    crypto: Crypto,
    expr: Arc<huxley_expr::Engine>,
    egress: egress::Egress,
    payload_config: PayloadConfig,
    payloads: payload::Payloads,
    /// `auth.public_url`: where callback URLs point.
    public_url: Option<String>,
    /// Sends `core.email` steps' mail.
    mailer: Option<huxley_email::Mailer>,
    /// The client portal's address (`http.portal_public_url`), for links in
    /// mail to contacts when their company has no portal domain.
    portal_url: Option<String>,
    /// LISTEN connections, straight to PostgreSQL (`database.direct_url`);
    /// the main pool when unset.
    listen_db: Option<PgPool>,
    /// Scans uploads (ADR-094), reading them from `files`.
    scanner: Option<Arc<huxley_scan::Scanner>>,
    /// File storage: uploads to scan, documents steps make.
    files: Option<huxley_storage::Storage>,
    /// Open MCP sessions not in use (ADR-141), shared by clones.
    mcp_sessions: mcp::SessionPool,
    /// GraphQL schemas read for the editor, by organization and
    /// connection (sc-375), shared by clones.
    graphql_schemas: graphql::SchemaCache,
    /// Idle connections to external databases (ADR-143), shared by clones.
    databases: database::Pools,
    /// AWS credentials for Bedrock AI calls (`engine.ai.aws`).
    ai_aws: Arc<huxley_ai::AwsConfig>,
    /// What poll triggers keep of the items they've seen (`engine.polls`).
    polls: PollConfig,
    /// The server's own cloud identity for database connections.
    database_identity: Arc<DatabaseIdentityConfig>,
}

impl Engine {
    /// An engine with the default settings (public egress only).
    pub fn new(db: PgPool, crypto: Crypto) -> Self {
        Self::with_config(db, crypto, &EngineConfig::default())
    }

    pub fn with_config(db: PgPool, crypto: Crypto, config: &EngineConfig) -> Self {
        Self {
            db,
            crypto,
            expr: Arc::new(huxley_expr::Engine::new()),
            egress: egress::Egress::new(&config.egress),
            payload_config: config.payload.clone(),
            payloads: payload::Payloads::new(None, &config.payload),
            public_url: None,
            mailer: None,
            portal_url: None,
            listen_db: None,
            scanner: None,
            files: None,
            mcp_sessions: mcp::SessionPool::default(),
            graphql_schemas: graphql::SchemaCache::default(),
            databases: database::Pools::default(),
            ai_aws: Arc::new(config.ai.aws.clone()),
            polls: config.polls.clamped(),
            database_identity: Arc::new(config.database_identity.clone()),
        }
    }

    /// What poll triggers keep of the items they've seen.
    pub fn poll_config(&self) -> PollConfig {
        self.polls
    }

    /// Uses the egress policy `config` for its own calls (form lookups,
    /// pagination detection), as the workers do.
    #[must_use]
    pub fn with_egress(mut self, config: &EgressConfig) -> Self {
        self.egress = egress::Egress::new(config);
        self
    }

    /// Uses `pool` for LISTEN connections (ADR-089).
    #[must_use]
    pub fn with_listen_pool(mut self, pool: PgPool) -> Self {
        self.listen_db = Some(pool);
        self
    }

    /// The client portal's address for `org_id`'s contacts: its portal
    /// domain (set there or above), else `http.portal_public_url`.
    pub(crate) async fn portal_base(
        &self,
        conn: &mut sqlx::PgConnection,
        org_id: Uuid,
    ) -> EngineResult<Option<String>> {
        let domain =
            huxley_orgs::settings::value(conn, org_id, huxley_orgs::settings::PORTAL_DOMAIN)
                .await
                .map_err(|e| EngineError::Document(e.to_string()))?;
        Ok(match domain {
            Some(d) if d == "localhost" || d.starts_with("localhost:") => {
                Some(format!("http://{d}"))
            }
            Some(d) => Some(format!("https://{d}")),
            None => self.portal_url.clone(),
        })
    }

    /// Sets the client portal's address (`http.portal_public_url`).
    #[must_use]
    pub fn with_portal_url(mut self, portal_url: Option<String>) -> Self {
        self.portal_url = portal_url;
        self
    }

    /// `auth.public_url`, if it's set: where vendors reach Huxley.
    pub fn public_url(&self) -> Option<&str> {
        self.public_url.as_deref()
    }

    /// Sets the address callback URLs point at (`auth.public_url`).
    #[must_use]
    pub fn with_public_url(mut self, public_url: Option<String>) -> Self {
        self.public_url = public_url;
        self
    }

    /// The mail server `core.email` steps send through.
    #[must_use]
    pub fn with_mailer(mut self, mailer: huxley_email::Mailer) -> Self {
        self.mailer = Some(mailer);
        self
    }

    /// Spills large step inputs and outputs to `storage` (design doc §6.4).
    /// Without it, everything stays in the database; an engine that reads
    /// runs other processes wrote needs it to load what they spilled. The
    /// documents steps make (e.g. `core.sign.send` from a quote) are kept
    /// there too.
    #[must_use]
    pub fn with_storage(mut self, storage: huxley_storage::Storage) -> Self {
        self.payloads = payload::Payloads::new(Some(storage.clone()), &self.payload_config);
        self.files = Some(storage);
        self
    }

    /// Scans uploads with `scanner`, reading them from `storage` (ADR-094).
    #[must_use]
    pub fn with_scanner(
        mut self,
        scanner: huxley_scan::Scanner,
        storage: huxley_storage::Storage,
    ) -> Self {
        self.scanner = Some(Arc::new(scanner));
        self.files = Some(storage);
        self
    }

    /// Reads a spilled step payload (an `input_ref` / `output_ref`).
    pub async fn load_payload(&self, key: &str) -> EngineResult<serde_json::Value> {
        self.payloads.load(key).await
    }

    /// Spills a received integration event's payload (ADR-129) when it's
    /// over the spill threshold, as step payloads are: `(value or marker,
    /// object key)`.
    pub async fn store_event_payload(
        &self,
        org_id: Uuid,
        event_id: Uuid,
        value: &serde_json::Value,
    ) -> EngineResult<(serde_json::Value, Option<String>)> {
        let key = format!("integration-events/{org_id}/{event_id}.json");
        Ok(match self.payloads.spill_to(&key, value).await? {
            Some(marker) => (marker, Some(key)),
            None => (value.clone(), None),
        })
    }

    /// Fetches JSON with a GET, through the egress policy (an integration
    /// event's signing key, ADR-129). The error is a step error's message.
    pub async fn fetch_json(&self, url: &str) -> Result<serde_json::Value, String> {
        let spec = serde_json::json!({ "method": "GET", "url": url });
        match http::request(&self.egress, &spec).await {
            Ok(response) => Ok(response["body"].clone()),
            Err(e) => Err(e["message"]
                .as_str()
                .unwrap_or("the request failed")
                .to_owned()),
        }
    }

    pub const fn db(&self) -> &PgPool {
        &self.db
    }

    /// The expression engine, for checking documents.
    /// AI calls for organizations, through the egress policy.
    pub fn ai(&self) -> huxley_ai::Ai {
        huxley_ai::Ai::new(
            self.db.clone(),
            self.crypto.clone(),
            self.egress.client.clone(),
        )
        .with_aws(self.ai_aws.clone())
    }

    pub fn expr(&self) -> &huxley_expr::Engine {
        &self.expr
    }

    /// Processes one job: dispatches on its kind. Handlers remove or
    /// reschedule the job themselves, in the transaction that records the
    /// result.
    pub async fn process(&self, job: &queue::Job, worker: &str) -> EngineResult<()> {
        match job.kind.as_str() {
            queue::kind::ADVANCE => self.advance(job, worker).await,
            queue::kind::STEP => self.execute_step(job, worker).await,
            queue::kind::DEADLINE => self.deadline(job, worker).await,
            other => Err(EngineError::Document(format!("unknown job kind {other:?}"))),
        }
    }

    /// Claims and processes due jobs one at a time until none are left (or
    /// `limit` were processed). Returns how many ran. For tests and tools;
    /// servers use [`run_workers`].
    pub async fn drain(&self, worker: &str, limit: usize) -> EngineResult<usize> {
        let mut done = 0;
        while done < limit {
            let Some(job) =
                worker::claim_one(self, worker, std::time::Duration::from_secs(60), &[]).await?
            else {
                break;
            };
            if let Err(error) = self.process(&job, worker).await {
                worker::record_failure(self, &job, &error).await?;
            }
            done += 1;
        }
        Ok(done)
    }
}
