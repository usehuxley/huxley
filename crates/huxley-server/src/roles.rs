//! Server roles and their lifecycle.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use clap::ValueEnum;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::shutdown;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ValueEnum)]
pub enum Role {
    /// Stateless HTTP tier: REST API, webhooks, MCP.
    Api,
    /// Executes workflow steps from the job queue.
    Worker,
    /// Cron, timers, SLA clocks. Leader-elected.
    Scheduler,
    /// Shorthand for every role in one process.
    All,
}

impl Role {
    /// Expands `all` and removes duplicates.
    pub fn expand(roles: &[Role]) -> BTreeSet<Role> {
        if roles.contains(&Role::All) {
            [Role::Api, Role::Worker, Role::Scheduler].into()
        } else {
            roles.iter().copied().collect()
        }
    }

    /// Label for the `huxley.role` telemetry attribute.
    pub fn label(roles: &BTreeSet<Role>) -> String {
        if roles.len() == 3 {
            return "all".to_owned();
        }
        roles
            .iter()
            .map(|r| match r {
                Role::Api => "api",
                Role::Worker => "worker",
                Role::Scheduler => "scheduler",
                Role::All => "all",
            })
            .collect::<Vec<_>>()
            .join(",")
    }
}

type Tasks = JoinSet<anyhow::Result<()>>;

/// Keeps vendor subscriptions for integration events alive (ADR-129).
fn spawn_subscription_keeper(
    tasks: &mut Tasks,
    engine: &huxley_engine::Engine,
    crypto: &huxley_crypto::Crypto,
    shutdown: &CancellationToken,
) {
    let (engine, crypto, stop) = (engine.clone(), crypto.clone(), shutdown.clone());
    tasks.spawn(async move {
        // Boxed: the keeper's future is large (clippy::large_futures).
        Box::pin(huxley_triggers::subscriptions::run_keeper(
            engine, crypto, stop,
        ))
        .await;
        Ok(())
    });
}

/// Starts the schedule triggers (one leader across processes) and the SLA
/// and certification sweepers (safe in several processes).
/// Workers' event dispatchers: domain events to `event` triggers, and
/// received integration events to `integration_event` triggers (ADR-129).
/// Any number of processes may run them.
fn spawn_dispatchers(
    tasks: &mut Tasks,
    engine: &huxley_engine::Engine,
    crypto: &huxley_crypto::Crypto,
    shutdown: &CancellationToken,
) {
    let events = (engine.clone(), crypto.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_triggers::events::run_event_dispatcher(events.0, events.1, events.2).await;
        Ok(())
    });
    let inbox = (engine.clone(), crypto.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_triggers::integration_events::run_dispatcher(inbox.0, inbox.1, inbox.2).await;
        Ok(())
    });
}

/// System backups (ADR-145), which read every table as the database's
/// owner.
fn spawn_backups(
    tasks: &mut Tasks,
    config: &Config,
    engine: &huxley_engine::Engine,
    storage: &huxley_storage::Storage,
    shutdown: &CancellationToken,
) {
    let owner = match config
        .database()
        .and_then(|d| huxley_db::connect_owner(d).map_err(Into::into))
    {
        Ok(owner) => owner,
        Err(e) => {
            tracing::error!(error = %e, "system backups are off: no owner connection");
            return;
        }
    };
    let (engine, storage, shutdown) = (engine.clone(), storage.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_engine::backup::run_scheduler(engine, owner, storage, shutdown).await;
        Ok(())
    });
}

fn spawn_scheduler(
    tasks: &mut Tasks,
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    crypto: &huxley_crypto::Crypto,
    storage: &huxley_storage::Storage,
    shutdown: &CancellationToken,
) {
    let engine = huxley_engine::Engine::with_config(db.clone(), crypto.clone(), &config.engine)
        .with_storage(storage.clone())
        .with_public_url(config.auth.public_url.clone())
        .with_portal_url(config.http.api.portal_public_url.clone());
    let (seal_db, seal_stop) = (db.clone(), shutdown.clone());
    tasks.spawn(async move {
        run_audit_sealer(seal_db, seal_stop).await;
        Ok(())
    });
    let (gauge_engine, gauge_stop) = (engine.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_engine::metrics::run_gauges(gauge_engine, gauge_stop).await;
        Ok(())
    });
    let (ship_engine, ship_stop) = (engine.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_engine::audit_stream::run_shipper(ship_engine, ship_stop).await;
        Ok(())
    });
    let (git_engine, git_stop) = (engine.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_engine::git_sync::run_syncer(git_engine, git_stop).await;
        Ok(())
    });
    // A broken setting is caught at startup (check_startup).
    if let Ok(Some(scanner)) = huxley_scan::Scanner::from_config(&config.uploads.scan) {
        let (scan_engine, scan_stop) = (
            engine
                .clone()
                .with_scanner(scanner.clone(), storage.clone()),
            shutdown.clone(),
        );
        tasks.spawn(async move {
            match scanner.check().await {
                Ok(version) => tracing::info!(scanner = scanner.name(), %version, "upload scanning on"),
                Err(e) => tracing::warn!(scanner = scanner.name(), error = %e, "the upload scanner isn't answering; uploads wait until it does"),
            }
            huxley_engine::scan::run_scanner(scan_engine, scan_stop).await;
            Ok(())
        });
    }
    // Site address lookup for maps (sc-259), one request a second at most.
    let (geo_engine, geo_stop) = (engine.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_engine::run_geocoder(geo_engine, geo_stop).await;
        Ok(())
    });
    spawn_backups(tasks, config, &engine, storage, shutdown);
    let (retention_engine, retention_stop) = (engine.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_engine::retention::run_sweeper(retention_engine, retention_stop).await;
        Ok(())
    });
    spawn_subscription_keeper(tasks, &engine, crypto, shutdown);
    let stop = shutdown.clone();
    tasks.spawn(async move {
        huxley_triggers::run_scheduler(engine, stop).await;
        Ok(())
    });
    let (sla_db, sla_stop) = (db.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_servicedesk::sla::run_sweeper(sla_db, sla_stop).await;
        Ok(())
    });
    let (wf_db, wf_stop) = (db.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_workforce::run_sweeper(wf_db, wf_stop).await;
        Ok(())
    });
    let (cmdb_db, cmdb_stop) = (db.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_cmdb::warranties::run_sweeper(cmdb_db, cmdb_stop).await;
        Ok(())
    });
    if config.agents.enabled {
        let (agent_db, agent_crypto, agent_stop) = (db.clone(), crypto.clone(), shutdown.clone());
        tasks.spawn(async move {
            huxley_agent_gateway::run::run_upkeep(agent_db, agent_crypto, agent_stop).await;
            Ok(())
        });
    }
    let (updates_db, updates_stop) = (db.clone(), shutdown.clone());
    let checker = huxley_updates::Checker::new(&config.updates);
    tasks.spawn(async move {
        huxley_updates::run_checker(updates_db, checker, updates_stop).await;
        Ok(())
    });
    // Secret links' payloads go when their time runs out (ADR-148).
    let (links_db, links_stop) = (db.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_secret_links::run_sweeper(links_db, links_stop).await;
        Ok(())
    });
    let (contracts_db, contracts_stop) = (db.clone(), shutdown.clone());
    tasks.spawn(async move {
        huxley_contracts::renewals::run_sweeper(contracts_db, contracts_stop).await;
        Ok(())
    });
}

/// Seals audit records into the hash chain every second (ADR-086). Any
/// number of processes may run it: one seals at a time.
async fn run_audit_sealer(db: huxley_db::sqlx::PgPool, shutdown: CancellationToken) {
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        let sealed = async {
            let mut conn = db.acquire().await?;
            huxley_db::audit::seal_if_free(&mut conn).await
        }
        .await;
        if let Err(e) = sealed {
            tracing::warn!(error = %e, "sealing the audit log failed");
        }
    }
}

/// Starts the HTTP API and its real-time notification listener.
async fn spawn_api(
    tasks: &mut Tasks,
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    listen_db: &huxley_db::sqlx::PgPool,
    crypto: &huxley_crypto::Crypto,
    mailers: &Mailers,
    shutdown: &CancellationToken,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(config.http.bind)
        .await
        .with_context(|| format!("failed to bind {}", config.http.bind))?;
    tracing::info!(addr = %config.http.bind, "api role listening");
    let auth = huxley_auth::AuthService::new(db.clone(), config.auth.clone(), crypto.clone())
        .with_live_mailer(mailers.system.clone(), mailers.system_live.clone())
        .with_marketing_mailer(mailers.marketing.clone(), mailers.marketing_live.clone());
    let storage = storage(config)?;
    storage
        .check()
        .await
        .with_context(|| format!("object storage ({}) isn't writable", storage.describe()))?;
    tracing::info!(store = storage.describe(), "object storage ready");
    // Huxley's built-in dashboards and widgets (ADR-134), at the root.
    if let Err(e) = huxley_api::builtin_dashboards::ensure(db).await {
        tracing::warn!(error = %e, "couldn't install the built-in dashboards");
    }
    // The built-in packs modules rely on, once each (sc-197, sc-333).
    Box::pin(huxley_api::required_packs::ensure(db)).await;
    let state =
        huxley_api::AppState::new(db.clone(), auth, crypto.clone(), config.http.api.clone())
            .with_storage(storage.clone());
    // The operator's custom stylesheets: a bad path stops startup.
    let custom_css =
        huxley_api::custom_css::CustomCss::load(&config.ui).map_err(|e| anyhow::anyhow!(e))?;
    if custom_css.staff.is_some() || custom_css.portal.is_some() {
        tracing::info!(
            staff = custom_css.staff.is_some(),
            portal = custom_css.portal.is_some(),
            "custom CSS loaded"
        );
    }
    let state = huxley_api::AppState {
        custom_css: std::sync::Arc::new(custom_css),
        // The setup wizard's Restore From Backup (sc-328) replaces the
        // database, as its owner. Lazy: no connection until it's used.
        owner_db: config
            .database()
            .ok()
            .and_then(|d| huxley_db::connect_owner(d).ok()),
        ..state
    };
    // The engine's settings (egress above all) apply to what the API does
    // with it too, such as fetching an integration event's signing key.
    let state = huxley_api::AppState {
        engine: huxley_engine::Engine::with_config(db.clone(), crypto.clone(), &config.engine)
            .with_storage(storage)
            .with_public_url(config.auth.public_url.clone())
            .with_portal_url(config.http.api.portal_public_url.clone()),
        ..state
    };
    let state = huxley_api::AppState {
        // Calls the API makes itself follow the same egress policy as steps.
        engine: state.engine.clone().with_egress(&config.engine.egress),
        runner_gateway_url: config.runners.public_url.clone(),
        agents: config.agents.enabled.then(|| {
            Arc::new(huxley_api::agent_routes::AgentsApi {
                gateway_address: config.agents.gateway.address(),
                gateway_server_name: config.agents.gateway.server_name(),
            })
        }),
        trusted_pack_keys: Arc::new(config.packs.trusted_keys.clone()),
        pack_registries: Arc::new(huxley_api::pack_registry::PackRegistries::new(
            config.packs.registries.clone(),
        )),
        datasets_console: datasets_console(config).await?,
        read_db: match &config.database {
            Some(database) => huxley_db::connect_read(database)?,
            None => None,
        },
        // Checked at startup, so a configured scanner builds.
        scanner: huxley_scan::Scanner::from_config(&config.uploads.scan)
            .ok()
            .flatten()
            .map(Arc::new),
        updates: Arc::new(huxley_updates::Checker::new(&config.updates)),
        ..state
    };
    spawn_runner_gateway(tasks, config, db, crypto, shutdown).await?;
    // Real-time notifications: one LISTEN connection per process.
    let broadcaster = state.notifications.clone();
    let (pool, listen_stop) = (listen_db.clone(), shutdown.clone());
    tasks.spawn(async move {
        broadcaster.run(pool, listen_stop).await;
        Ok(())
    });
    // Live run views: likewise, one LISTEN connection per process.
    let run_changes = state.run_changes.clone();
    let (pool, listen_stop) = (listen_db.clone(), shutdown.clone());
    tasks.spawn(async move {
        run_changes.run(pool, listen_stop).await;
        Ok(())
    });
    let app =
        huxley_api::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>();
    let token = shutdown.clone();
    tasks.spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(token.cancelled_owned())
            .await
            .context("api server failed")
    });
    Ok(())
}

/// Connection pool gauges (`db.client.connection.count`, by pool and
/// state): how close each process is to `database.max_connections`.
fn pool_gauges(pools: Vec<(&'static str, huxley_db::sqlx::PgPool)>) {
    use opentelemetry::KeyValue;
    let meter = opentelemetry::global::meter("huxley");
    let limits = pools.clone();
    let _ = meter
        .i64_observable_gauge("db.client.connection.max")
        .with_description("The most connections each pool may open")
        .with_callback(move |o| {
            for (name, pool) in &limits {
                o.observe(
                    i64::from(pool.options().get_max_connections()),
                    &[KeyValue::new("db.client.connection.pool.name", *name)],
                );
            }
        })
        .build();
    let _ = meter
        .i64_observable_gauge("db.client.connection.count")
        .with_description("Database connections by pool and state (used, idle)")
        .with_callback(move |o| {
            for (name, pool) in &pools {
                let size = i64::from(pool.size());
                let idle = i64::try_from(pool.num_idle()).unwrap_or(0);
                o.observe(
                    size - idle,
                    &[
                        KeyValue::new("db.client.connection.pool.name", *name),
                        KeyValue::new("db.client.connection.state", "used"),
                    ],
                );
                o.observe(
                    idle,
                    &[
                        KeyValue::new("db.client.connection.pool.name", *name),
                        KeyValue::new("db.client.connection.state", "idle"),
                    ],
                );
            }
        })
        .build();
}

/// Object storage, queueing uploads for a malware scan when a scanner is
/// configured (ADR-094).
fn storage(config: &Config) -> anyhow::Result<huxley_storage::Storage> {
    let scan = &config.uploads.scan;
    Ok(
        huxley_storage::Storage::from_config(&config.storage)?.with_scanning(
            scan.enabled(),
            scan.while_pending == huxley_scan::WhilePending::Hold,
        ),
    )
}

/// Settings that can only be checked once running: connections through a
/// transaction pooler run as the application role (ADR-089), the upload
/// scanner's settings make sense (ADR-094), and worker pools name real job
/// kinds.
async fn check_startup(
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    db_config: &huxley_db::DatabaseConfig,
) -> anyhow::Result<()> {
    huxley_db::check_pooled(db, db_config)
        .await
        .map_err(anyhow::Error::msg)?;
    // A broken scanner setting would hold every upload with nothing to scan
    // them, so it stops startup instead.
    huxley_scan::Scanner::from_config(&config.uploads.scan).map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(bad) = config
        .engine
        .kinds
        .iter()
        .find(|k| !huxley_engine::queue::kind::ALL.contains(&k.as_str()))
    {
        anyhow::bail!(
            "engine.kinds: {bad} isn't a job kind (use {})",
            huxley_engine::queue::kind::ALL.join(", ")
        );
    }
    Ok(())
}

/// Every password sign-in needs a passkey (ADR-124), and passkeys are bound
/// to the public URL: without it no one could finish signing in.
fn require_public_url(config: &Config, roles: &BTreeSet<Role>) -> anyhow::Result<()> {
    if roles.contains(&Role::Api) && config.auth.public_url.is_none() {
        anyhow::bail!(
            "auth.public_url must be set (HUXLEY_AUTH__PUBLIC_URL): sign-ins need passkeys, \
             which are bound to the URL people open Huxley at"
        );
    }
    Ok(())
}

/// The worker's mail jobs: document signing's sweeper and campaign email.
fn spawn_mail_jobs(
    tasks: &mut Tasks,
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    crypto: &huxley_crypto::Crypto,
    storage: &huxley_storage::Storage,
    mailers: &Mailers,
    shutdown: &CancellationToken,
) {
    spawn_sign_sweeper(
        tasks,
        config,
        db,
        crypto,
        storage,
        &mailers.system,
        shutdown,
    );
    // Through the marketing mailer when one is set up (sc-337).
    spawn_campaign_email(tasks, config, db, &mailers.marketing, shutdown);
}

/// Campaign email (ADR-146), at the configured rate. Several workers may
/// run: rows are claimed with SKIP LOCKED.
fn spawn_campaign_email(
    tasks: &mut Tasks,
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    mailer: &huxley_email::Mailer,
    shutdown: &CancellationToken,
) {
    let (db, mailer, stop) = (db.clone(), mailer.clone(), shutdown.clone());
    let public_url = config.auth.public_url.clone();
    tasks.spawn(async move {
        huxley_marketing::email::run_dispatcher(db, mailer, public_url, stop).await;
        Ok(())
    });
}

/// The instance's email, as saved in Settings (ADR-121): loaded now, then
/// kept up to date when it's changed in this or another process.
/// Document signing: expiry, reminders and sealing retries. Safe with
/// several workers: each step claims its rows.
fn spawn_sign_sweeper(
    tasks: &mut Tasks,
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    crypto: &huxley_crypto::Crypto,
    storage: &huxley_storage::Storage,
    mailer: &huxley_email::Mailer,
    shutdown: &CancellationToken,
) {
    let sweeper = huxley_sign::sweep::Sweeper {
        db: db.clone(),
        storage: storage.clone(),
        crypto: crypto.clone(),
        mailer: mailer.clone(),
        portal_url: config.http.api.portal_public_url.clone(),
    };
    let stop = shutdown.clone();
    tasks.spawn(async move {
        huxley_sign::sweep::run(sweeper, stop).await;
        Ok(())
    });
}

/// The instance's mailer and marketing email's (its own account, falling
/// back to the instance's; sc-337), with the handles that change them.
struct Mailers {
    system: huxley_email::Mailer,
    system_live: huxley_email::LiveMailer,
    marketing: huxley_email::Mailer,
    marketing_live: huxley_email::LiveMailer,
}

async fn start_mailer(
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    crypto: &huxley_crypto::Crypto,
    shutdown: &CancellationToken,
) -> Mailers {
    if std::env::vars().any(|(k, _)| k.starts_with("HUXLEY_EMAIL__")) {
        tracing::warn!(
            "HUXLEY_EMAIL__* settings are ignored: email is set up in the first-run wizard or Settings → Email (ADR-121)"
        );
    }
    let (mailer, live_mailer) = huxley_email::Mailer::live();
    match huxley_auth::system_email::load(db, crypto).await {
        Ok((_, loaded)) => live_mailer.set(loaded),
        Err(error) => tracing::error!(%error, "the saved email settings can't be used"),
    }
    if config.auth.public_url.is_none() {
        tracing::warn!(
            "auth.public_url isn't set: emails with links (password resets, invitations) are off"
        );
    }
    tokio::spawn(huxley_auth::system_email::watch(
        db.clone(),
        crypto.clone(),
        live_mailer.clone(),
        Duration::from_secs(15),
        shutdown.clone().cancelled_owned(),
    ));
    // Loaded now, so campaign email doesn't start out through the
    // system mailer.
    let (own, marketing_live) = huxley_email::Mailer::live();
    match huxley_auth::system_email::load_slot(
        db,
        crypto,
        huxley_auth::system_email::Slot::Marketing,
    )
    .await
    {
        Ok((_, loaded)) => marketing_live.set(loaded),
        Err(error) => {
            tracing::error!(%error, "the saved marketing mailer can't be used");
            marketing_live.set(huxley_auth::system_email::unusable(
                huxley_auth::system_email::Slot::Marketing,
                &error,
            ));
        }
    }
    tokio::spawn(huxley_auth::system_email::watch_slot(
        db.clone(),
        crypto.clone(),
        marketing_live.clone(),
        huxley_auth::system_email::Slot::Marketing,
        Duration::from_secs(15),
        shutdown.clone().cancelled_owned(),
    ));
    Mailers {
        marketing: own.or(mailer.clone()),
        system: mailer,
        system_live: live_mailer,
        marketing_live,
    }
}

/// Runs the requested roles until a shutdown signal arrives.
pub async fn serve(config: Config, roles: BTreeSet<Role>) -> anyhow::Result<()> {
    let db_config = config.database()?;
    if config.migrate_on_start {
        tracing::info!("migrate_on_start is set; applying migrations");
        let owner = huxley_db::connect_owner(db_config)?;
        huxley_db::migrate(&owner)
            .await
            .context("migrations failed")?;
        owner.close().await;
    }
    config.auth.validate()?;
    require_public_url(&config, &roles)?;
    let db = huxley_db::connect(db_config)?;
    check_startup(&config, &db, db_config).await?;
    // LISTEN needs its own session: straight to PostgreSQL past any pooler.
    let listen_db = huxley_db::connect_listen(db_config)?;
    pool_gauges(vec![("main", db.clone()), ("listen", listen_db.clone())]);
    let crypto = huxley_crypto::Crypto::new(db.clone(), config.crypto.key_ring()?);
    verify_keys(&crypto).await?;

    let shutdown = CancellationToken::new();
    shutdown::spawn_signal_listener(shutdown.clone());
    // Restore From Backup in the setup wizard replaces the database: every
    // process stops then, to be started again (sc-428).
    let replaced = shutdown::spawn_replacement_watch(listen_db.clone(), shutdown.clone());

    let mailers = start_mailer(&config, &db, &crypto, &shutdown).await;
    let mailer = mailers.system.clone();

    // Workers spill large step payloads to object storage; the scheduler
    // and event dispatcher start runs with the same engine settings.
    let storage = storage(&config)?;

    let mut tasks = JoinSet::new();
    for role in &roles {
        match role {
            Role::Api => {
                spawn_api(
                    &mut tasks, &config, &db, &listen_db, &crypto, &mailers, &shutdown,
                )
                .await?;
            }
            Role::Worker => {
                // Notification emails. Several workers may run: rows are
                // claimed with SKIP LOCKED.
                let (mail_db, mail_stop) = (db.clone(), shutdown.clone());
                let (mail, public_url) = (mailer.clone(), config.auth.public_url.clone());
                let portal_url = config.http.api.portal_public_url.clone();
                tasks.spawn(async move {
                    huxley_notify::run_email_dispatcher(
                        mail_db, mail, public_url, portal_url, mail_stop,
                    )
                    .await;
                    Ok(())
                });
                spawn_mail_jobs(
                    &mut tasks, &config, &db, &crypto, &storage, &mailers, &shutdown,
                );
                // Workflow runs: any number of worker processes share the queue.
                let engine =
                    huxley_engine::Engine::with_config(db.clone(), crypto.clone(), &config.engine)
                        .with_storage(storage.clone())
                        .with_public_url(config.auth.public_url.clone())
                        .with_portal_url(config.http.api.portal_public_url.clone())
                        .with_mailer(mailer.clone())
                        .with_listen_pool(listen_db.clone());
                let worker_config = huxley_engine::WorkerConfig::from(&config.engine);
                let stop = shutdown.clone();
                spawn_dispatchers(&mut tasks, &engine, &crypto, &shutdown);
                tasks.spawn(async move {
                    huxley_engine::run_workers(engine, worker_config, stop).await;
                    Ok(())
                });
            }
            Role::Scheduler => {
                spawn_scheduler(&mut tasks, &config, &db, &crypto, &storage, &shutdown);
            }
            Role::All => unreachable!("expanded before serve"),
        }
    }

    // If any role exits early (e.g. the API fails), stop the others too.
    let first = tasks.join_next().await;
    shutdown.cancel();
    let mut errors: Vec<anyhow::Error> = flatten(first).err().into_iter().collect();

    let grace = Duration::from_secs(config.http.shutdown_grace_secs);
    let drained = tokio::time::timeout(grace, async {
        while let Some(next) = tasks.join_next().await {
            if let Err(e) = flatten(Some(next)) {
                errors.push(e);
            }
        }
    })
    .await;
    if drained.is_err() {
        tracing::warn!(
            grace_secs = grace.as_secs(),
            "shutdown grace period elapsed; aborting remaining tasks"
        );
        tasks.abort_all();
    }

    db.close().await;
    tracing::info!("shutdown complete");
    // Report the first failure; log any others.
    let mut errors = errors.into_iter();
    let first_error = errors.next();
    for e in errors {
        tracing::error!(error = %format!("{e:#}"), "additional role failure");
    }
    shutdown::after(first_error.map_or(Ok(()), Err), &replaced)
}

fn flatten(
    joined: Option<Result<anyhow::Result<()>, tokio::task::JoinError>>,
) -> anyhow::Result<()> {
    match joined {
        None | Some(Ok(Ok(()))) => Ok(()),
        Some(Ok(Err(e))) => Err(e),
        Some(Err(e)) => Err(anyhow::Error::new(e).context("role task panicked")),
    }
}

/// The runner gateway (ADR-025), when `runners.bind` is set.
async fn spawn_runner_gateway(
    tasks: &mut Tasks,
    config: &Config,
    db: &huxley_db::sqlx::PgPool,
    crypto: &huxley_crypto::Crypto,
    shutdown: &CancellationToken,
) -> anyhow::Result<()> {
    let Some(bind) = config.runners.bind else {
        return Ok(());
    };
    let extra = match &config.runners.client_ca_file {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .with_context(|| format!("failed to read {}", path.display()))?,
        ),
        None => None,
    };
    // Bind now, so a bad address fails startup at once.
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("failed to bind the runner gateway on {bind}"))?;
    let engine = huxley_engine::Engine::with_config(db.clone(), crypto.clone(), &config.engine);
    let gateway = huxley_runners::gateway::Gateway::new(db.clone(), crypto.clone(), engine);
    let (db, crypto, hosts, token) = (
        db.clone(),
        crypto.clone(),
        config.runners.hosts.clone(),
        shutdown.clone(),
    );
    tasks.spawn(async move {
        let Some(tls) = gateway_tls(
            &db,
            &crypto,
            &hosts,
            extra.as_deref(),
            &token,
            GATEWAY_RETRY,
        )
        .await?
        else {
            return Ok(());
        };
        tracing::info!(addr = %bind, "runner gateway listening");
        let source = huxley_runners::gateway::TlsSource {
            db,
            crypto,
            hosts,
            extra_ca_pem: extra,
        };
        huxley_runners::gateway::serve_refreshing(
            gateway,
            listener,
            tls,
            source,
            GATEWAY_REFRESH,
            token,
        )
        .await
        .context("runner gateway failed")
    });
    Ok(())
}

/// How often the runner gateway checks whether the instance is set up yet.
const GATEWAY_RETRY: Duration = Duration::from_secs(5);
/// How often the runner gateway checks its certificate and the trusted CAs
/// (rotating the CA when due, ADR-120).
const GATEWAY_REFRESH: Duration = Duration::from_secs(3600);

/// The gateway's certificate. Its authority is kept under the root
/// organization's key, so before `huxley admin bootstrap` there's none yet:
/// wait for it (the rest of the server runs meanwhile, so the first start of
/// a new instance doesn't fail). `None` if shut down while waiting.
async fn gateway_tls(
    db: &huxley_db::sqlx::PgPool,
    crypto: &huxley_crypto::Crypto,
    hosts: &[String],
    extra_ca: Option<&str>,
    shutdown: &CancellationToken,
    retry: Duration,
) -> anyhow::Result<Option<huxley_runners::gateway::GatewayTls>> {
    let mut waiting = false;
    loop {
        match huxley_runners::gateway::tls(db, crypto, hosts, extra_ca).await {
            Ok(tls) => return Ok(Some(tls)),
            Err(huxley_runners::registry::RegistryError::NoRoot) => {
                if !waiting {
                    tracing::warn!(
                        "runner gateway waiting: the instance isn't set up yet (run `huxley admin bootstrap`)"
                    );
                    waiting = true;
                }
            }
            Err(e) => return Err(anyhow::Error::new(e).context("runner gateway certificate")),
        }
        tokio::select! {
            () = shutdown.cancelled() => return Ok(None),
            () = tokio::time::sleep(retry) => {}
        }
    }
}

/// The SQL console's pool, if `datasets.console_url` is set; refuses a
/// login that could do more than read datasets.
async fn datasets_console(config: &Config) -> anyhow::Result<Option<huxley_db::sqlx::PgPool>> {
    use secrecy::ExposeSecret as _;
    let Some(url) = &config.datasets.console_url else {
        return Ok(None);
    };
    let pool = huxley_db::sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(url.expose_secret())
        .await
        .context("couldn't connect with datasets.console_url")?;
    huxley_datasets::console::check_login(&pool)
        .await
        .map_err(|e| anyhow::anyhow!("datasets.console_url: {e}"))?;
    tracing::info!("datasets SQL console enabled");
    Ok(Some(pool))
}

/// Checks that every stored data key unwraps with the configured
/// key-encryption keys. A database error (e.g. a dropped connection while
/// starting) is tried again a few times, and isn't reported as a key
/// problem.
async fn verify_keys(crypto: &huxley_crypto::Crypto) -> anyhow::Result<()> {
    let mut wait = Duration::from_millis(500);
    for attempt in 1.. {
        match crypto.verify_keys().await {
            Ok(()) => return Ok(()),
            Err(huxley_crypto::CryptoError::Db(e)) if attempt < 6 => {
                tracing::warn!(error = %e, "couldn't check the stored data keys; trying again");
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
            Err(e @ huxley_crypto::CryptoError::Db(_)) => {
                return Err(anyhow::Error::new(e)
                    .context("couldn't check the stored data keys: the database didn't answer"));
            }
            Err(e) => {
                return Err(anyhow::Error::new(e).context(
                    "stored data keys cannot be unwrapped with the configured key-encryption keys",
                ));
            }
        }
    }
    unreachable!("the loop returns")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_expands_to_every_role() {
        let roles = Role::expand(&[Role::All]);
        assert_eq!(roles.len(), 3);
        assert_eq!(Role::label(&roles), "all");
    }

    #[test]
    fn explicit_roles_are_deduplicated() {
        let roles = Role::expand(&[Role::Worker, Role::Api, Role::Worker]);
        assert_eq!(Role::label(&roles), "api,worker");
    }
}
