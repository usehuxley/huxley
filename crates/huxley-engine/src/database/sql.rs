//! The `sql.query` and `sql.execute` steps (ADR-143): PostgreSQL and
//! MySQL/MariaDB through `sqlx`, SQL Server through `tiberius`.
//!
//! Values are always bound as parameters: the statement is fixed text
//! (validation refuses expressions in it), and `params` are sent apart from
//! it. On PostgreSQL the statement is prepared first so each value can be
//! converted to the type the server expects for it.
//!
//! Besides a password, a connection may sign in with a token made for each
//! new connection: an RDS IAM token (`auth: iam`, PostgreSQL and MySQL on
//! Amazon RDS and Aurora) or a Microsoft Entra token (`auth: entra`, Azure
//! SQL and Azure Database for PostgreSQL and MySQL). Tokens need TLS.

use std::borrow::Cow;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::{StreamExt as _, TryStreamExt as _};
use huxley_agent_gateway::tunnels::Ended;
use huxley_hwf::DatabaseFamily;
use huxley_integrations::database::{self as db, Credential, Engine as DbEngine, TlsMode};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;
use serde_json::{Map, Number, Value as Json, json};
use sqlx::mysql::{MySqlArguments, MySqlConnectOptions, MySqlConnection, MySqlSslMode};
use sqlx::postgres::{PgArguments, PgConnectOptions, PgConnection, PgSslMode, PgTypeKind};
use sqlx::{
    Arguments as _, AssertSqlSafe, Column as _, ConnectOptions as _, Executor as _, Row as _,
    SqlSafeStr as _, Statement as _, TypeInfo as _, ValueRef as _,
};
use time::{Date, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt as _};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{Target, checked_addrs, scrub, statement_timeout};
use crate::walk::error;
use crate::{Engine, EngineResult};

/// An open connection to a SQL database.
pub(crate) enum SqlConn {
    Postgres(PgConnection),
    Mysql(MySqlConnection),
    Mssql(Box<tiberius::Client<Compat<super::DbStream>>>),
}

/// A connection as the pool keeps it: with its tunnel's state, when
/// routed, so one whose target closed it isn't handed out (sc-430).
pub(crate) struct Held {
    pub(crate) conn: SqlConn,
    tunnel: Option<Ended>,
}

impl super::Pooled for Held {
    fn gone(&mut self) -> bool {
        self.tunnel.as_ref().is_some_and(Ended::is_ended)
    }
}

/// A statement's limits.
struct Limits {
    max_rows: usize,
    max_bytes: usize,
    timeout: Duration,
    read_only: bool,
}

/// What a statement produced, and whether its connection can be reused.
struct Ran {
    output: Json,
    reusable: bool,
}

/// What the step asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Query,
    Execute,
}

// ------------------------------------------------------------ connecting

fn tls_ca(target: &Target) -> Option<Vec<u8>> {
    target
        .profile
        .tls_ca
        .as_deref()
        .map(|pem| pem.as_bytes().to_vec())
}

fn is_ip(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
}

/// Who a new connection signs in as, and with what.
struct Login {
    user: String,
    password: Zeroizing<String>,
    /// The password is a token (`auth: iam` or `entra`).
    token: bool,
}

/// The connection's `db_user` setting, which token sign-ins need.
fn db_user(target: &Target, auth: &str) -> Result<String, Json> {
    target.settings[db::DB_USER_SETTING]
        .as_str()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            error(
                "connection",
                format!("auth {auth} needs the database user to sign in as (the connection's db_user setting)"),
            )
        })
}

/// The login for a new connection: the connection's user name and
/// password, or a fresh token.
async fn login(engine: &Engine, target: &Target) -> Result<Login, Json> {
    let chosen = super::azure::chosen(target)?;
    if chosen.is_some() && target.profile.tls == TlsMode::Disable {
        return Err(error(
            "connection",
            "signing in with a token needs TLS: set TLS to Verify (or Require)",
        ));
    }
    match chosen {
        None => Ok(Login {
            user: target.username.clone(),
            password: target.password.clone(),
            token: false,
        }),
        Some(Credential::Iam) => {
            let user = db_user(target, "iam")?;
            let region = super::aws::rds_region(target)?;
            let keys = super::aws::keys(engine, target, &region).await?;
            let token = super::aws::rds_token(
                &target.at.host,
                target.at.port,
                &user,
                &region,
                &keys,
                std::time::SystemTime::now(),
            )
            .map_err(|e| error("connection", format!("signing the RDS token: {e}")))?;
            Ok(Login {
                user,
                password: Zeroizing::new(token),
                token: true,
            })
        }
        Some(Credential::Entra) => {
            let (scope, user) = match target.profile.engine {
                DbEngine::Mssql => (super::azure::SQL_SCOPE, String::new()),
                _ => (super::azure::OSS_RDBMS_SCOPE, db_user(target, "entra")?),
            };
            let (token, _) = super::azure::entra_token(engine, target, scope).await?;
            Ok(Login {
                user,
                password: token,
                token: true,
            })
        }
        Some(other) => Err(error(
            "connection",
            format!("SQL databases don't sign in with auth {other:?}"),
        )),
    }
}

/// Connects to the target: to a checked address, with TLS verifying the
/// host name. With the agent device a routed connection goes through.
pub(crate) async fn connect(
    engine: &Engine,
    target: &Target,
) -> Result<(Held, Option<Uuid>), Json> {
    if let Some(route) = super::route::Route::of(target)? {
        let login = login(engine, target).await?;
        return Box::pin(connect_routed(engine, target, &route, &login))
            .await
            .map(|(conn, d, ended)| {
                (
                    Held {
                        conn,
                        tunnel: Some(ended),
                    },
                    Some(d),
                )
            });
    }
    Box::pin(connect_direct(engine, target))
        .await
        .map(|conn| (Held { conn, tunnel: None }, None))
}

async fn connect_direct(engine: &Engine, target: &Target) -> Result<SqlConn, Json> {
    let addrs = checked_addrs(engine, &target.at).await?;
    let login = login(engine, target).await?;
    match target.profile.engine {
        DbEngine::Postgres => {
            let mut last = None;
            for addr in &addrs {
                let mut options = PgConnectOptions::new_without_pgpass()
                    .host(&target.at.host)
                    .hostaddr(addr.ip())
                    .port(addr.port())
                    .username(&login.user)
                    .password(&login.password)
                    .application_name("Huxley")
                    .ssl_mode(match target.profile.tls {
                        TlsMode::Disable => PgSslMode::Disable,
                        TlsMode::Require => PgSslMode::Require,
                        TlsMode::Verify => PgSslMode::VerifyFull,
                    })
                    .log_statements(tracing::log::LevelFilter::Off);
                if let Some(db) = &target.at.database {
                    options = options.database(db);
                }
                if let Some(ca) = tls_ca(target) {
                    options = options.ssl_root_cert_from_pem(ca);
                }
                match tokio::time::timeout(super::CONNECT_TIMEOUT, options.connect()).await {
                    Ok(Ok(conn)) => return Ok(SqlConn::Postgres(conn)),
                    Ok(Err(e)) if is_io(&e) => last = Some(sqlx_error(&e, target)),
                    Ok(Err(e)) => return Err(sqlx_error(&e, target)),
                    Err(_) => {
                        last = Some(error("timeout", format!("connecting to {addr} timed out")));
                    }
                }
            }
            Err(last.unwrap_or_else(|| error("connection", "no address to connect to")))
        }
        DbEngine::Mysql => {
            let mut last = None;
            for addr in &addrs {
                let mut options = MySqlConnectOptions::new()
                    .host(&addr.ip().to_string())
                    .port(addr.port())
                    .username(&login.user)
                    .password(&login.password)
                    // RDS and Azure take tokens as clear text (over TLS).
                    .enable_cleartext_plugin(login.token)
                    .ssl_mode(match target.profile.tls {
                        TlsMode::Disable => MySqlSslMode::Disabled,
                        TlsMode::Require => MySqlSslMode::Required,
                        TlsMode::Verify => MySqlSslMode::VerifyIdentity,
                    })
                    .log_statements(tracing::log::LevelFilter::Off);
                if !is_ip(&target.at.host) {
                    options = options.tls_sni_servername(&target.at.host);
                }
                if let Some(db) = &target.at.database {
                    options = options.database(db);
                }
                if let Some(ca) = tls_ca(target) {
                    options = options.ssl_ca_from_pem(ca);
                }
                match tokio::time::timeout(super::CONNECT_TIMEOUT, options.connect()).await {
                    Ok(Ok(conn)) => return Ok(SqlConn::Mysql(conn)),
                    Ok(Err(e)) if is_io(&e) => last = Some(sqlx_error(&e, target)),
                    Ok(Err(e)) => return Err(sqlx_error(&e, target)),
                    Err(_) => {
                        last = Some(error("timeout", format!("connecting to {addr} timed out")));
                    }
                }
            }
            Err(last.unwrap_or_else(|| error("connection", "no address to connect to")))
        }
        DbEngine::Mssql => Box::pin(connect_mssql(engine, target, &login))
            .await
            .map(|(c, _)| c),
        DbEngine::Redis | DbEngine::Mongodb => Err(error(
            "definition",
            "this database runs its own steps, not SQL",
        )),
        DbEngine::Cosmos | DbEngine::Dynamodb | DbEngine::AzureTables => Err(error(
            "definition",
            "this database runs NoSQL steps, not SQL",
        )),
    }
}

/// PostgreSQL and MySQL options, without where to connect.
fn pg_options(target: &Target, login: &Login) -> PgConnectOptions {
    let mut options = PgConnectOptions::new_without_pgpass()
        .host(&target.at.host)
        .port(target.at.port)
        .username(&login.user)
        .password(&login.password)
        .application_name("Huxley")
        .ssl_mode(match target.profile.tls {
            TlsMode::Disable => PgSslMode::Disable,
            TlsMode::Require => PgSslMode::Require,
            TlsMode::Verify => PgSslMode::VerifyFull,
        })
        .log_statements(tracing::log::LevelFilter::Off);
    if let Some(db) = &target.at.database {
        options = options.database(db);
    }
    if let Some(ca) = tls_ca(target) {
        options = options.ssl_root_cert_from_pem(ca);
    }
    options
}

fn mysql_options(target: &Target, login: &Login) -> MySqlConnectOptions {
    let mut options = MySqlConnectOptions::new()
        .host(&target.at.host)
        .port(target.at.port)
        .username(&login.user)
        .password(&login.password)
        // RDS and Azure take tokens as clear text (over TLS).
        .enable_cleartext_plugin(login.token)
        .ssl_mode(match target.profile.tls {
            TlsMode::Disable => MySqlSslMode::Disabled,
            TlsMode::Require => MySqlSslMode::Required,
            TlsMode::Verify => MySqlSslMode::VerifyIdentity,
        })
        .log_statements(tracing::log::LevelFilter::Off);
    if !is_ip(&target.at.host) {
        options = options.tls_sni_servername(&target.at.host);
    }
    if let Some(db) = &target.at.database {
        options = options.database(db);
    }
    if let Some(ca) = tls_ca(target) {
        options = options.ssl_ca_from_pem(ca);
    }
    options
}

/// Connects through an agent (ADR-151): SQL Server over the tunnel
/// itself; PostgreSQL and MySQL through a private Unix socket piped into
/// it, with the database's host name still the TLS name.
async fn connect_routed(
    engine: &Engine,
    target: &Target,
    route: &super::route::Route,
    login: &Login,
) -> Result<(SqlConn, Uuid, Ended), Json> {
    let engine_kind = target.profile.engine;
    if engine_kind == DbEngine::Mssql {
        let (conn, through) = Box::pin(connect_mssql(engine, target, login)).await?;
        return through
            .map(|(d, ended)| (conn, d, ended))
            .ok_or_else(|| error("connection", "SQL Server didn't connect through the agent"));
    }
    let tunnel = engine
        .open_tunnel(route, &target.at.host, target.at.port)
        .await?;
    let device = tunnel.device_id;
    let ended = tunnel.ended.clone();
    let result = match engine_kind {
        DbEngine::Postgres => {
            let seam = super::seam::unix_seam(tunnel, &format!(".s.PGSQL.{}", target.at.port))?;
            let options = pg_options(target, login).socket(&seam.dir);
            tokio::time::timeout(super::CONNECT_TIMEOUT, options.connect())
                .await
                .map(|r| r.map(SqlConn::Postgres))
        }
        DbEngine::Mysql => {
            let seam = super::seam::unix_seam(tunnel, "mysql.sock")?;
            let options = mysql_options(target, login).socket(&seam.path);
            tokio::time::timeout(super::CONNECT_TIMEOUT, options.connect())
                .await
                .map(|r| r.map(SqlConn::Mysql))
        }
        _ => return Err(error("definition", "not a SQL database")),
    };
    match result {
        Ok(Ok(conn)) => Ok((conn, device, ended)),
        Ok(Err(e)) => Err(sqlx_error(&e, target)),
        Err(_) => Err(error("timeout", "signing in through the tunnel timed out")),
    }
}

fn mssql_config(target: &Target, login: &Login, host: &str, port: u16) -> tiberius::Config {
    let mut config = tiberius::Config::new();
    config.host(host);
    config.port(port);
    if let Some(db) = &target.at.database {
        config.database(db);
    }
    config.application_name("Huxley");
    config.authentication(if login.token {
        tiberius::AuthMethod::aad_token(login.password.as_str())
    } else {
        tiberius::AuthMethod::sql_server(&login.user, login.password.as_str())
    });
    match target.profile.tls {
        TlsMode::Disable => config.encryption(tiberius::EncryptionLevel::NotSupported),
        TlsMode::Require => {
            config.encryption(tiberius::EncryptionLevel::Required);
            config.trust_cert();
        }
        TlsMode::Verify => {
            config.encryption(tiberius::EncryptionLevel::Required);
            match tls_ca(target) {
                Some(ca) => config.trust_cert_ca_bundle(ca),
                None => config.trust_webpki_roots(),
            }
            config.hostname_in_certificate(host);
        }
    }
    config
}

/// SQL Server, with the agent device it went through and its tunnel (if
/// routed).
async fn connect_mssql(
    engine: &Engine,
    target: &Target,
    login: &Login,
) -> Result<(SqlConn, Option<(Uuid, Ended)>), Json> {
    let mut host = target.at.host.clone();
    let mut port = target.at.port;
    // Azure SQL may send the client on to another address (once): through
    // an agent, that's a tunnel of its own, checked like any other.
    for _ in 0..2 {
        let at = huxley_integrations::database::Target {
            host: host.clone(),
            port,
            database: None,
            options: Vec::new(),
        };
        let tcp = super::connect_stream(engine, target, &at).await?;
        let through = tcp.device().zip(tcp.ended());
        let config = mssql_config(target, login, &host, port);
        match tokio::time::timeout(
            super::CONNECT_TIMEOUT,
            Box::pin(tiberius::Client::connect(config, tcp.compat_write())),
        )
        .await
        {
            Ok(Ok(client)) => return Ok((SqlConn::Mssql(Box::new(client)), through)),
            Ok(Err(tiberius::error::Error::Routing { host: to, port: p })) => {
                host = to;
                port = p;
            }
            Ok(Err(e)) => return Err(mssql_error(&e, target)),
            Err(_) => return Err(error("timeout", "signing in to SQL Server timed out")),
        }
    }
    Err(error(
        "connection",
        "SQL Server redirected the connection more than once",
    ))
}

fn is_io(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Io(_))
}

/// A step failure for a `sqlx` error.
fn sqlx_error(e: &sqlx::Error, target: &Target) -> Json {
    match e {
        sqlx::Error::Database(d) => {
            // The SQLSTATE; MySQL and MariaDB also number each error,
            // which is the more precise of the two.
            let code = d.code().map(Cow::into_owned);
            let number = d
                .try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>()
                .map(sqlx::mysql::MySqlDatabaseError::number);
            // Wrong password, unknown user (PostgreSQL 28xxx; MySQL 1045, 1044).
            let auth = code.as_deref().is_some_and(|c| c.starts_with("28"))
                || matches!(number, Some(1045 | 1044));
            // Cancelled for taking too long (PostgreSQL 57014, MySQL 3024,
            // MariaDB 1969).
            let timed_out = code.as_deref() == Some("57014") || matches!(number, Some(3024 | 1969));
            let kind = if auth {
                "auth"
            } else if timed_out {
                "timeout"
            } else {
                "database"
            };
            let mut failure = error(kind, scrub(d.message(), target));
            // The server ended the session (PostgreSQL 57P01–57P05, and
            // connection exceptions 08xxx on both; MySQL 1053 shutting
            // down, MariaDB 1927 connection killed): it can't be reused.
            if code
                .as_deref()
                .is_some_and(|c| c.starts_with("57P") || c.starts_with("08"))
                || matches!(number, Some(1053 | 1927))
            {
                failure["broken"] = json!(true);
            }
            failure["code"] = json!(code);
            failure
        }
        sqlx::Error::Io(io) => error("connection", format!("can't reach the database: {io}")),
        sqlx::Error::Tls(tls) => error(
            "connection",
            format!("TLS: {}", scrub(&tls.to_string(), target)),
        ),
        sqlx::Error::PoolTimedOut => error("timeout", "the database didn't answer in time"),
        // MySQL 8's caching_sha2_password sends the password RSA-encrypted
        // without TLS, which Huxley doesn't do: only over TLS.
        sqlx::Error::Configuration(c) if c.to_string().contains("RSA") => error(
            "connection",
            "this MySQL login (caching_sha2_password) needs TLS: set TLS to Require or Verify",
        ),
        other => error("database", scrub(&other.to_string(), target)),
    }
}

/// A step failure for a `tiberius` error.
fn mssql_error(e: &tiberius::error::Error, target: &Target) -> Json {
    match e {
        tiberius::error::Error::Server(token) => {
            // 18456: login failed; 4060: can't open the database.
            let kind = if matches!(token.code(), 18456 | 4060) {
                "auth"
            } else {
                "database"
            };
            let mut failure = error(kind, scrub(token.message(), target));
            // Severity 20 and above: SQL Server closed the connection.
            if token.class() >= 20 {
                failure["broken"] = json!(true);
            }
            failure["code"] = json!(token.code());
            failure
        }
        tiberius::error::Error::Io { message, .. } => {
            error("connection", format!("can't reach the database: {message}"))
        }
        tiberius::error::Error::Tls(message) => {
            error("connection", format!("TLS: {}", scrub(message, target)))
        }
        other => error("database", scrub(&other.to_string(), target)),
    }
}

/// Connects and asks for the server's version (Test Connection).
pub(crate) async fn ping(engine: &Engine, target: &Target) -> Result<String, Json> {
    let (Held { mut conn, .. }, _) = Box::pin(connect(engine, target)).await?;
    let version = match &mut conn {
        SqlConn::Postgres(c) => sqlx::query_scalar::<_, String>("SELECT version()")
            .fetch_one(&mut *c)
            .await
            .map_err(|e| sqlx_error(&e, target))?,
        SqlConn::Mysql(c) => sqlx::query_scalar::<_, String>("SELECT VERSION()")
            .fetch_one(&mut *c)
            .await
            .map_err(|e| sqlx_error(&e, target))?,
        SqlConn::Mssql(c) => {
            let row = c
                .simple_query("SELECT @@VERSION")
                .await
                .map_err(|e| mssql_error(&e, target))?
                .into_row()
                .await
                .map_err(|e| mssql_error(&e, target))?;
            row.and_then(|r| r.get::<&str, _>(0).map(str::to_owned))
                .unwrap_or_default()
        }
    };
    Ok(version
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect())
}

// ------------------------------------------------------------ the steps

impl Engine {
    /// Runs a `sql.query` (`execute` false) or `sql.execute` step.
    pub(crate) async fn sql_step(
        &self,
        run_id: Uuid,
        step_id: &str,
        org_id: Uuid,
        execute: bool,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let mode = if execute { Mode::Execute } else { Mode::Query };
        let database = input["database"].as_str().unwrap_or_default();
        let Some(sql) = input["sql"].as_str().filter(|s| !s.trim().is_empty()) else {
            return Ok(Err(error("definition", "the step has no SQL")));
        };
        let params = match &input["params"] {
            Json::Null => Vec::new(),
            Json::Array(list) => list.clone(),
            _ => return Ok(Err(error("definition", "params must be a list"))),
        };
        let target = match self
            .database_target(
                Some(run_id),
                Some(step_id),
                org_id,
                DatabaseFamily::Sql,
                database,
                input["connection"].as_str(),
            )
            .await?
        {
            Ok(target) => target,
            Err(failure) => return Ok(Err(failure)),
        };
        if mode == Mode::Execute && target.profile.read_only {
            return Ok(Err(error(
                "read_only",
                format!("{database:?} is read only: sql.execute can't run on it"),
            )));
        }
        let profile_rows = usize::try_from(target.profile.max_rows).unwrap_or(usize::MAX);
        let max_rows = input["max_rows"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map_or(profile_rows, |n| n.clamp(1, profile_rows));
        let limits = Limits {
            max_rows,
            max_bytes: self.egress.max_response_bytes(),
            timeout: statement_timeout(&target.profile, input),
            read_only: target.profile.read_only,
        };
        let pooled = self.pooled_sql(&target, limits.timeout).await;
        let (Held { conn, tunnel }, device) = match pooled {
            Some(found) => found,
            None => match Box::pin(connect(self, &target)).await {
                Ok(found) => found,
                Err(failure) => return Ok(Err(failure)),
            },
        };
        // Pooled per device: a routed one only for the device it goes
        // through.
        let key = target.pool_key().through(device);
        let started = std::time::Instant::now();
        let outcome = tokio::time::timeout(
            limits.timeout + Duration::from_secs(1),
            run(conn, sql, &params, mode, &limits, &target),
        )
        .await;
        let elapsed = started.elapsed().as_millis();
        Ok(match outcome {
            Ok((conn, Ok(ran))) => {
                tracing::debug!(
                    connection = %target.connection_key,
                    engine = ?target.profile.engine,
                    millis = %elapsed,
                    rows = ran.output["row_count"].as_u64().unwrap_or_default(),
                    "sql step ran"
                );
                if ran.reusable
                    && let Some(conn) = conn
                {
                    self.databases.sql.put(key, Held { conn, tunnel });
                }
                Ok(ran.output)
            }
            Ok((conn, Err(failure))) => {
                // A statement error leaves the connection usable.
                if let Some(conn) = conn {
                    self.databases.sql.put(key, Held { conn, tunnel });
                }
                Err(failure)
            }
            Err(_) => Err(error(
                "timeout",
                format!(
                    "the statement didn't finish within {}s",
                    limits.timeout.as_secs()
                ),
            )),
        })
    }

    /// A pooled connection for the target, if one is idle and still
    /// good. A direct one the server may have closed while it sat idle
    /// (restarted, idle timeout, a killed session) is checked with a round
    /// trip that runs nothing of the step's, so a fresh connection can take
    /// its place (sc-434). A routed one's tunnel already says when its
    /// target closed it.
    async fn pooled_sql(&self, target: &Target, timeout: Duration) -> Option<(Held, Option<Uuid>)> {
        let mut pooled = self
            .databases
            .sql
            .take_for(self, target, &target.pool_key())
            .await?;
        if pooled.0.tunnel.is_none() && !alive(&mut pooled.0.conn, timeout).await {
            tracing::debug!(
                connection = %target.connection_key,
                "a pooled connection was closed by the server: connecting afresh"
            );
            self.databases.sql.forget(&target.pool_key());
            return None;
        }
        Some(pooled)
    }
}

/// How long a pooled connection's liveness check may take at most.
const ALIVE_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether a pooled connection still answers: the cheapest round trip
/// each server has (PostgreSQL's Sync, MySQL's `COM_PING`, `SELECT 1` on
/// SQL Server). None of the step's SQL has been sent yet, so a fresh
/// connection may take its place; nothing is ever retried once it has.
async fn alive(conn: &mut SqlConn, timeout: Duration) -> bool {
    use sqlx::Connection as _;
    let check = async {
        match conn {
            SqlConn::Postgres(c) => c.ping().await.is_ok(),
            SqlConn::Mysql(c) => c.ping().await.is_ok(),
            SqlConn::Mssql(c) => match c.simple_query("SELECT 1").await {
                Ok(stream) => stream.into_results().await.is_ok(),
                Err(_) => false,
            },
        }
    };
    tokio::time::timeout(timeout.min(ALIVE_TIMEOUT), check)
        .await
        .unwrap_or(false)
}

/// Runs the statement; hands the connection back when it's still good.
async fn run(
    conn: SqlConn,
    sql: &str,
    params: &[Json],
    mode: Mode,
    limits: &Limits,
    target: &Target,
) -> (Option<SqlConn>, Result<Ran, Json>) {
    match conn {
        SqlConn::Postgres(mut c) => {
            let result = postgres(&mut c, sql, params, mode, limits, target).await;
            healthy(SqlConn::Postgres(c), result)
        }
        SqlConn::Mysql(mut c) => {
            let result = mysql(&mut c, sql, params, mode, limits, target).await;
            healthy(SqlConn::Mysql(c), result)
        }
        SqlConn::Mssql(mut c) => {
            let result = mssql(&mut c, sql, params, mode, limits, target).await;
            healthy(SqlConn::Mssql(c), result)
        }
    }
}

/// Keeps the connection unless the failure was the connection's.
fn healthy(conn: SqlConn, result: Result<Ran, Json>) -> (Option<SqlConn>, Result<Ran, Json>) {
    match &result {
        Err(f)
            if !matches!(
                f["kind"].as_str(),
                Some("database" | "definition" | "timeout" | "read_only")
            ) =>
        {
            (None, result)
        }
        Err(f) if f["broken"] == true => (None, result),
        _ => (Some(conn), result),
    }
}

// ------------------------------------------------------------ results

/// Rows as they're read, within the limits.
struct Collector {
    rows: Vec<Json>,
    bytes: usize,
    truncated: bool,
    max_rows: usize,
    max_bytes: usize,
    unsupported: Vec<String>,
}

impl Collector {
    fn new(limits: &Limits) -> Self {
        Self {
            rows: Vec::new(),
            bytes: 0,
            truncated: false,
            max_rows: limits.max_rows,
            max_bytes: limits.max_bytes,
            unsupported: Vec::new(),
        }
    }

    /// Adds a row; `false` once the limits are reached (the row is left
    /// out and the result marked truncated).
    fn push(&mut self, row: Json) -> bool {
        let size = row.to_string().len();
        if self.rows.len() >= self.max_rows || self.bytes + size > self.max_bytes {
            self.truncated = true;
            return false;
        }
        self.bytes += size;
        self.rows.push(row);
        true
    }

    fn unsupported(&mut self, column: &str) {
        if !self.unsupported.iter().any(|c| c == column) {
            self.unsupported.push(column.to_owned());
        }
    }

    fn output(self, columns: &[(String, String)]) -> Json {
        let mut out = json!({
            "rows": self.rows,
            "columns": columns.iter().map(|(n, t)| json!({ "name": n, "type": t })).collect::<Vec<_>>(),
            "row_count": self.rows.len(),
            "truncated": self.truncated,
        });
        if !self.unsupported.is_empty() {
            out["unsupported"] = json!(self.unsupported);
        }
        out
    }
}

/// Column names made unique: a repeated name gets `_2`, `_3`, ….
fn unique_names(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        let name = if name.is_empty() {
            "column".to_owned()
        } else {
            name
        };
        let mut candidate = name.clone();
        let mut n = 2;
        while out.contains(&candidate) {
            candidate = format!("{name}_{n}");
            n += 1;
        }
        out.push(candidate);
    }
    out
}

/// A decimal as a JSON number when that's exact, else a string.
fn decimal(d: Decimal) -> Json {
    let text = d.normalize().to_string();
    let digits = text
        .trim_start_matches('-')
        .replace('.', "")
        .trim_start_matches('0')
        .len();
    if digits <= 15
        && let Some(n) = d.to_f64().and_then(Number::from_f64)
    {
        return Json::Number(n);
    }
    Json::String(text)
}

fn float(f: f64) -> Json {
    Number::from_f64(f).map_or(Json::Null, Json::Number)
}

fn datetime(dt: PrimitiveDateTime) -> String {
    format!("{}T{}", date(dt.date()), clock(dt.time()))
}

fn date(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

fn clock(t: Time) -> String {
    let nanos = t.nanosecond();
    let mut out = format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second());
    if nanos != 0 {
        let frac = format!("{nanos:09}");
        out.push('.');
        out.push_str(frac.trim_end_matches('0'));
    }
    out
}

fn offset_datetime(dt: OffsetDateTime) -> String {
    dt.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

// ------------------------------------------------------------ parameters

/// A parameter value that doesn't fit the type the statement expects.
fn bad_param(index: usize, expected: &str, value: &Json) -> Json {
    let shown = match value {
        Json::String(s) => format!("{:?}", s.chars().take(40).collect::<String>()),
        other => other.to_string().chars().take(40).collect(),
    };
    error(
        "definition",
        format!("parameter {} should be {expected}, not {shown}", index + 1),
    )
}

fn as_text(value: &Json) -> String {
    match value {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[allow(clippy::cast_possible_truncation)] // whole numbers only
fn as_i64(value: &Json) -> Option<i64> {
    match value {
        Json::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        Json::String(s) => s.trim().parse().ok(),
        Json::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn as_f64(value: &Json) -> Option<f64> {
    match value {
        Json::Number(n) => n.as_f64(),
        Json::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn as_bool(value: &Json) -> Option<bool> {
    match value {
        Json::Bool(b) => Some(*b),
        Json::Number(n) => n.as_i64().filter(|n| *n == 0 || *n == 1).map(|n| n == 1),
        Json::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "t" | "yes" | "1" => Some(true),
            "false" | "f" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn as_decimal(value: &Json) -> Option<Decimal> {
    match value {
        Json::Number(n) => n
            .to_string()
            .parse()
            .ok()
            .or_else(|| n.as_f64().and_then(Decimal::from_f64_retain)),
        Json::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn parse_offset_datetime(value: &Json) -> Option<OffsetDateTime> {
    match value {
        Json::String(s) => {
            OffsetDateTime::parse(s.trim(), &time::format_description::well_known::Rfc3339).ok()
        }
        Json::Number(n) => n
            .as_i64()
            .and_then(|secs| OffsetDateTime::from_unix_timestamp(secs).ok()),
        _ => None,
    }
}

fn parse_datetime(value: &Json) -> Option<PrimitiveDateTime> {
    if let Some(dt) = parse_offset_datetime(value) {
        let utc = dt.to_offset(UtcOffset::UTC);
        return Some(PrimitiveDateTime::new(utc.date(), utc.time()));
    }
    let s = value.as_str()?.trim();
    let (d, t) = s.split_once(['T', ' ']).unwrap_or((s, "00:00:00"));
    Some(PrimitiveDateTime::new(
        parse_date_text(d)?,
        parse_time_text(t)?,
    ))
}

fn parse_date_text(s: &str) -> Option<Date> {
    let mut parts = s.trim().splitn(3, '-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    Date::from_calendar_date(year, time::Month::try_from(month).ok()?, day).ok()
}

fn parse_time_text(s: &str) -> Option<Time> {
    let s = s.trim().trim_end_matches('Z');
    let (hms, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut parts = hms.splitn(3, ':');
    let h: u8 = parts.next()?.parse().ok()?;
    let m: u8 = parts.next()?.parse().ok()?;
    let sec: u8 = parts.next().unwrap_or("0").parse().ok()?;
    let nanos: u32 = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().take(9).collect();
        format!("{digits:0<9}").parse().ok()?
    };
    Time::from_hms_nano(h, m, sec, nanos).ok()
}

fn parse_date(value: &Json) -> Option<Date> {
    parse_offset_datetime(value)
        .map(OffsetDateTime::date)
        .or_else(|| parse_date_text(value.as_str()?.split(['T', ' ']).next()?))
}

// ------------------------------------------------------------ PostgreSQL

/// Adds `value` to `args` as the type `ty` (a PostgreSQL type name).
#[allow(clippy::too_many_lines)] // one arm per type
fn pg_bind(
    args: &mut PgArguments,
    index: usize,
    ty: &sqlx::postgres::PgTypeInfo,
    value: &Json,
) -> Result<(), Json> {
    macro_rules! add {
        ($v:expr) => {
            args.add($v)
                .map_err(|e| error("definition", format!("parameter {}: {e}", index + 1)))
        };
    }
    macro_rules! list {
        ($conv:expr, $expected:expr) => {{
            let Json::Array(items) = value else {
                return Err(bad_param(index, $expected, value));
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(if item.is_null() {
                    None
                } else {
                    Some($conv(item).ok_or_else(|| bad_param(index, $expected, value))?)
                });
            }
            out
        }};
    }
    if value.is_null() {
        return add!(None::<String>);
    }
    let name = ty.name().to_ascii_uppercase();
    match name.as_str() {
        "BOOL" => add!(as_bool(value).ok_or_else(|| bad_param(index, "true or false", value))?),
        "INT2" => add!(
            as_i64(value)
                .and_then(|n| i16::try_from(n).ok())
                .ok_or_else(|| bad_param(index, "a small integer", value))?
        ),
        "INT4" => add!(
            as_i64(value)
                .and_then(|n| i32::try_from(n).ok())
                .ok_or_else(|| bad_param(index, "an integer", value))?
        ),
        "INT8" => add!(as_i64(value).ok_or_else(|| bad_param(index, "an integer", value))?),
        "FLOAT4" => {
            #[allow(clippy::cast_possible_truncation)]
            let f = as_f64(value).ok_or_else(|| bad_param(index, "a number", value))? as f32;
            add!(f)
        }
        "FLOAT8" => add!(as_f64(value).ok_or_else(|| bad_param(index, "a number", value))?),
        "NUMERIC" => add!(as_decimal(value).ok_or_else(|| bad_param(index, "a number", value))?),
        "UUID" => add!(
            value
                .as_str()
                .and_then(|s| s.trim().parse::<Uuid>().ok())
                .ok_or_else(|| bad_param(index, "a UUID", value))?
        ),
        "JSONB" => add!(sqlx::types::Json(value.clone())),
        "TIMESTAMPTZ" => add!(parse_offset_datetime(value).ok_or_else(|| bad_param(
            index,
            "an RFC 3339 time",
            value
        ))?),
        "TIMESTAMP" => {
            add!(parse_datetime(value).ok_or_else(|| bad_param(index, "a date and time", value))?)
        }
        "DATE" => add!(parse_date(value).ok_or_else(|| bad_param(index, "a date", value))?),
        "TIME" => add!(
            value
                .as_str()
                .and_then(parse_time_text)
                .ok_or_else(|| bad_param(index, "a time (HH:MM:SS)", value))?
        ),
        "BYTEA" => add!(
            value
                .as_str()
                .and_then(|s| STANDARD.decode(s.trim()).ok())
                .ok_or_else(|| bad_param(index, "base64 bytes", value))?
        ),
        "TEXT[]" | "VARCHAR[]" | "BPCHAR[]" | "NAME[]" => {
            add!(list!(|v: &Json| Some(as_text(v)), "a list of text"))
        }
        "INT2[]" => add!(list!(
            |v: &Json| as_i64(v).and_then(|n| i16::try_from(n).ok()),
            "a list of small integers"
        )),
        "INT4[]" => add!(list!(
            |v: &Json| as_i64(v).and_then(|n| i32::try_from(n).ok()),
            "a list of integers"
        )),
        "INT8[]" => add!(list!(as_i64, "a list of integers")),
        "FLOAT8[]" => add!(list!(as_f64, "a list of numbers")),
        "NUMERIC[]" => add!(list!(as_decimal, "a list of numbers")),
        "BOOL[]" => add!(list!(as_bool, "a list of true or false")),
        "UUID[]" => add!(list!(
            |v: &Json| v.as_str().and_then(|s| s.trim().parse::<Uuid>().ok()),
            "a list of UUIDs"
        )),
        // Text and everything sent as text (JSON, enums, citext, …).
        _ => add!(as_text(value)),
    }
}

/// A PostgreSQL value as JSON; `None` when the type isn't known.
#[allow(clippy::too_many_lines)] // one arm per type
fn pg_value(row: &sqlx::postgres::PgRow, i: usize) -> Result<Option<Json>, sqlx::Error> {
    let raw = row.try_get_raw(i)?;
    if raw.is_null() {
        return Ok(Some(Json::Null));
    }
    let info = raw.type_info().into_owned();
    macro_rules! get {
        ($t:ty) => {
            row.try_get_unchecked::<$t, _>(i)?
        };
    }
    let name = info.name().to_ascii_uppercase();
    let value = match name.as_str() {
        "BOOL" => json!(get!(bool)),
        "INT2" => json!(get!(i16)),
        "INT4" => json!(get!(i32)),
        "INT8" => json!(get!(i64)),
        "OID" => json!(get!(sqlx::postgres::types::Oid).0),
        "FLOAT4" => float(f64::from(get!(f32))),
        "FLOAT8" => float(get!(f64)),
        "NUMERIC" => match row.try_get_unchecked::<Decimal, _>(i) {
            Ok(d) => decimal(d),
            Err(_) => return Ok(None),
        },
        "MONEY" => json!(get!(sqlx::postgres::types::PgMoney).0),
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CITEXT" | "XML" | "UNKNOWN" | "JSONPATH" => {
            json!(get!(String))
        }
        "\"CHAR\"" | "CHAR" => json!(get!(i8)),
        "UUID" => json!(get!(Uuid).to_string()),
        "JSON" | "JSONB" => get!(sqlx::types::Json<Json>).0,
        "TIMESTAMPTZ" => json!(offset_datetime(get!(OffsetDateTime))),
        "TIMESTAMP" => json!(datetime(get!(PrimitiveDateTime))),
        "DATE" => json!(date(get!(Date))),
        "TIME" => json!(clock(get!(Time))),
        "INTERVAL" => {
            let iv = get!(sqlx::postgres::types::PgInterval);
            json!({ "months": iv.months, "days": iv.days, "microseconds": iv.microseconds })
        }
        "BYTEA" => json!(STANDARD.encode(get!(Vec<u8>))),
        "TEXT[]" | "VARCHAR[]" | "BPCHAR[]" | "NAME[]" => json!(get!(Vec<Option<String>>)),
        "INT2[]" => json!(get!(Vec<Option<i16>>)),
        "INT4[]" => json!(get!(Vec<Option<i32>>)),
        "INT8[]" => json!(get!(Vec<Option<i64>>)),
        "FLOAT4[]" => json!(get!(Vec<Option<f32>>)),
        "FLOAT8[]" => json!(get!(Vec<Option<f64>>)),
        "BOOL[]" => json!(get!(Vec<Option<bool>>)),
        "UUID[]" => json!(
            get!(Vec<Option<Uuid>>)
                .into_iter()
                .map(|u| u.map(|u| u.to_string()))
                .collect::<Vec<_>>()
        ),
        "NUMERIC[]" => Json::Array(
            get!(Vec<Option<Decimal>>)
                .into_iter()
                .map(|d| d.map_or(Json::Null, decimal))
                .collect(),
        ),
        "JSONB[]" | "JSON[]" => Json::Array(
            get!(Vec<Option<sqlx::types::Json<Json>>>)
                .into_iter()
                .map(|v| v.map_or(Json::Null, |j| j.0))
                .collect(),
        ),
        "TIMESTAMPTZ[]" => json!(
            get!(Vec<Option<OffsetDateTime>>)
                .into_iter()
                .map(|d| d.map(offset_datetime))
                .collect::<Vec<_>>()
        ),
        "DATE[]" => json!(
            get!(Vec<Option<Date>>)
                .into_iter()
                .map(|d| d.map(date))
                .collect::<Vec<_>>()
        ),
        _ => match info.kind() {
            // Enums travel as their label's text.
            PgTypeKind::Enum(_) => json!(get!(String)),
            _ => return Ok(None),
        },
    };
    Ok(Some(value))
}

async fn postgres(
    conn: &mut PgConnection,
    sql: &str,
    params: &[Json],
    mode: Mode,
    limits: &Limits,
    target: &Target,
) -> Result<Ran, Json> {
    let fail = |e: sqlx::Error| sqlx_error(&e, target);
    let begin = if limits.read_only {
        "BEGIN READ ONLY"
    } else {
        "BEGIN"
    };
    sqlx::raw_sql(begin)
        .execute(&mut *conn)
        .await
        .map_err(fail)?;
    let millis = limits.timeout.as_millis();
    let result = async {
        sqlx::raw_sql(AssertSqlSafe(format!(
            "SET LOCAL statement_timeout = {millis}"
        )))
        .execute(&mut *conn)
        .await
        .map_err(fail)?;
        let statement = conn
            .prepare(AssertSqlSafe(sql.to_owned()).into_sql_str())
            .await
            .map_err(fail)?;
        let types: Vec<sqlx::postgres::PgTypeInfo> = match statement.parameters() {
            Some(sqlx::Either::Left(types)) => types.to_vec(),
            Some(sqlx::Either::Right(n)) => vec![sqlx::postgres::PgTypeInfo::with_name("TEXT"); n],
            None => Vec::new(),
        };
        if types.len() != params.len() {
            return Err(count_mismatch(
                DbEngine::Postgres,
                types.len(),
                params.len(),
            ));
        }
        let mut args = PgArguments::default();
        for (i, (ty, value)) in types.iter().zip(params).enumerate() {
            pg_bind(&mut args, i, ty, value)?;
        }
        if mode == Mode::Execute {
            let done = statement
                .query_with(args)
                .execute(&mut *conn)
                .await
                .map_err(fail)?;
            return Ok(json!({ "rows_affected": done.rows_affected() }));
        }
        let names = unique_names(statement.columns().iter().map(|c| c.name().to_owned()));
        let columns: Vec<(String, String)> = names
            .iter()
            .zip(statement.columns())
            .map(|(n, c)| (n.clone(), c.type_info().name().to_owned()))
            .collect();
        let mut collector = Collector::new(limits);
        let mut rows = statement.query_with(args).fetch(&mut *conn);
        while let Some(row) = rows.try_next().await.map_err(fail)? {
            let mut object = Map::new();
            for (i, name) in names.iter().enumerate() {
                let value = if let Ok(Some(v)) = pg_value(&row, i) {
                    v
                } else {
                    collector.unsupported(name);
                    Json::Null
                };
                object.insert(name.clone(), value);
            }
            if !collector.push(Json::Object(object)) {
                break;
            }
        }
        drop(rows);
        Ok(collector.output(&columns))
    }
    .await;
    // Finish the transaction (a failed one can only roll back).
    let end = if result.is_ok() && !limits.read_only {
        "COMMIT"
    } else {
        "ROLLBACK"
    };
    match sqlx::raw_sql(end).execute(&mut *conn).await {
        Ok(_) => result.map(|output| Ran {
            output,
            reusable: true,
        }),
        Err(e) => {
            let mut failure = result.err().unwrap_or_else(|| fail(e));
            failure["broken"] = json!(true);
            Err(failure)
        }
    }
}

fn count_mismatch(engine: DbEngine, wanted: usize, given: usize) -> Json {
    let placeholders = if wanted == 0 {
        "none".to_owned()
    } else {
        (1..=wanted.min(3))
            .map(|n| engine.placeholder(n))
            .collect::<Vec<_>>()
            .join(", ")
            + if wanted > 3 { ", …" } else { "" }
    };
    error(
        "definition",
        format!(
            "the statement takes {wanted} parameter{} ({placeholders}), and the step gives {given}",
            if wanted == 1 { "" } else { "s" }
        ),
    )
}

// ------------------------------------------------------------ MySQL

fn mysql_bind(args: &mut MySqlArguments, index: usize, value: &Json) -> Result<(), Json> {
    let added = match value {
        Json::Null => args.add(None::<String>),
        Json::Bool(b) => args.add(*b),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                args.add(i)
            } else if let Some(u) = n.as_u64() {
                args.add(u)
            } else {
                args.add(n.as_f64().unwrap_or_default())
            }
        }
        Json::String(s) => args.add(s.clone()),
        other => args.add(other.to_string()),
    };
    added.map_err(|e| error("definition", format!("parameter {}: {e}", index + 1)))
}

/// A MySQL value as JSON; `None` when the type isn't known.
fn mysql_value(row: &sqlx::mysql::MySqlRow, i: usize) -> Result<Option<Json>, sqlx::Error> {
    let raw = row.try_get_raw(i)?;
    if raw.is_null() {
        return Ok(Some(Json::Null));
    }
    let name = raw.type_info().name().to_ascii_uppercase();
    macro_rules! get {
        ($t:ty) => {
            row.try_get_unchecked::<$t, _>(i)?
        };
    }
    let unsigned = name.contains("UNSIGNED");
    let base = name.split_whitespace().next().unwrap_or_default();
    let value = match base {
        "BOOLEAN" => json!(get!(bool)),
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" | "YEAR" => {
            if unsigned {
                json!(get!(u64))
            } else {
                json!(get!(i64))
            }
        }
        "BIT" => json!(get!(u64)),
        "FLOAT" => float(f64::from(get!(f32))),
        "DOUBLE" | "REAL" => float(get!(f64)),
        "DECIMAL" | "NUMERIC" => decimal(get!(Decimal)),
        "CHAR" | "VARCHAR" | "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM" | "SET" => {
            json!(get!(String))
        }
        "JSON" => get!(sqlx::types::Json<Json>).0,
        "DATETIME" | "TIMESTAMP" => json!(datetime(get!(PrimitiveDateTime))),
        "DATE" => json!(date(get!(Date))),
        "TIME" => match row.try_get_unchecked::<Time, _>(i) {
            Ok(t) => json!(clock(t)),
            Err(_) => return Ok(None),
        },
        "BINARY" | "VARBINARY" => json!(STANDARD.encode(get!(Vec<u8>))),
        // Blobs often hold text (MariaDB's JSON is one): text when it's
        // UTF-8, else base64.
        "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" => match String::from_utf8(get!(Vec<u8>)) {
            Ok(text) => json!(text),
            Err(e) => json!(STANDARD.encode(e.into_bytes())),
        },
        _ => return Ok(None),
    };
    Ok(Some(value))
}

async fn mysql(
    conn: &mut MySqlConnection,
    sql: &str,
    params: &[Json],
    mode: Mode,
    limits: &Limits,
    target: &Target,
) -> Result<Ran, Json> {
    let fail = |e: sqlx::Error| sqlx_error(&e, target);
    // The server stops long reads too: MySQL's max_execution_time
    // (milliseconds), else MariaDB's max_statement_time (seconds).
    let millis = limits.timeout.as_millis();
    if sqlx::raw_sql(AssertSqlSafe(format!(
        "SET SESSION max_execution_time = {millis}"
    )))
    .execute(&mut *conn)
    .await
    .is_err()
    {
        let _ = sqlx::raw_sql(AssertSqlSafe(format!(
            "SET SESSION max_statement_time = {}",
            limits.timeout.as_secs_f64()
        )))
        .execute(&mut *conn)
        .await;
    }
    let begin = if limits.read_only {
        "START TRANSACTION READ ONLY"
    } else {
        "START TRANSACTION"
    };
    sqlx::raw_sql(begin)
        .execute(&mut *conn)
        .await
        .map_err(fail)?;
    let result = async {
        let statement = conn
            .prepare(AssertSqlSafe(sql.to_owned()).into_sql_str())
            .await
            .map_err(fail)?;
        let wanted = match statement.parameters() {
            Some(sqlx::Either::Right(n)) => n,
            Some(sqlx::Either::Left(types)) => types.len(),
            None => 0,
        };
        if wanted != params.len() {
            return Err(count_mismatch(DbEngine::Mysql, wanted, params.len()));
        }
        let mut args = MySqlArguments::default();
        for (i, value) in params.iter().enumerate() {
            mysql_bind(&mut args, i, value)?;
        }
        if mode == Mode::Execute {
            let done = statement
                .query_with(args)
                .execute(&mut *conn)
                .await
                .map_err(fail)?;
            return Ok(json!({ "rows_affected": done.rows_affected() }));
        }
        let names = unique_names(statement.columns().iter().map(|c| c.name().to_owned()));
        let columns: Vec<(String, String)> = names
            .iter()
            .zip(statement.columns())
            .map(|(n, c)| (n.clone(), c.type_info().name().to_owned()))
            .collect();
        let mut collector = Collector::new(limits);
        let mut rows = statement.query_with(args).fetch(&mut *conn);
        while let Some(row) = rows.try_next().await.map_err(fail)? {
            let mut object = Map::new();
            for (i, name) in names.iter().enumerate() {
                let value = if let Ok(Some(v)) = mysql_value(&row, i) {
                    v
                } else {
                    collector.unsupported(name);
                    Json::Null
                };
                object.insert(name.clone(), value);
            }
            if !collector.push(Json::Object(object)) {
                break;
            }
        }
        drop(rows);
        Ok(collector.output(&columns))
    }
    .await;
    let end = if result.is_ok() && !limits.read_only {
        "COMMIT"
    } else {
        "ROLLBACK"
    };
    match sqlx::raw_sql(end).execute(&mut *conn).await {
        Ok(_) => result.map(|output| Ran {
            output,
            reusable: true,
        }),
        Err(e) => {
            let mut failure = result.err().unwrap_or_else(|| fail(e));
            failure["broken"] = json!(true);
            Err(failure)
        }
    }
}

// ------------------------------------------------------------ SQL Server

fn mssql_param(value: &Json) -> tiberius::ColumnData<'static> {
    use tiberius::ColumnData as C;
    match value {
        Json::Null => C::String(None),
        Json::Bool(b) => C::Bit(Some(*b)),
        Json::Number(n) => match n.as_i64() {
            Some(i) => C::I64(Some(i)),
            None => C::F64(n.as_f64()),
        },
        Json::String(s) => C::String(Some(Cow::Owned(s.clone()))),
        other => C::String(Some(Cow::Owned(other.to_string()))),
    }
}

/// A SQL Server value as JSON; `None` when the type isn't known.
fn mssql_value(data: &tiberius::ColumnData<'static>) -> Option<Json> {
    use tiberius::ColumnData as C;
    use tiberius::FromSql as _;
    Some(match data {
        C::U8(v) => json!(v),
        C::I16(v) => json!(v),
        C::I32(v) => json!(v),
        C::I64(v) => json!(v),
        C::F32(v) => v.map_or(Json::Null, |f| float(f64::from(f))),
        C::F64(v) => v.map_or(Json::Null, float),
        C::Bit(v) => json!(v),
        C::String(v) => json!(v.as_deref()),
        C::Guid(v) => json!(v.map(|u| u.to_string())),
        C::Binary(v) => json!(v.as_deref().map(|b| STANDARD.encode(b))),
        C::Numeric(v) => v.map_or(Json::Null, |n| {
            decimal(Decimal::from_i128_with_scale(
                n.value(),
                u32::from(n.scale()),
            ))
        }),
        C::Xml(v) => json!(v.as_deref().map(ToString::to_string)),
        C::DateTime(_) | C::SmallDateTime(_) | C::DateTime2(_) => PrimitiveDateTime::from_sql(data)
            .ok()?
            .map_or(Json::Null, |dt| json!(datetime(dt))),
        C::Date(_) => Date::from_sql(data)
            .ok()?
            .map_or(Json::Null, |d| json!(date(d))),
        C::Time(_) => Time::from_sql(data)
            .ok()?
            .map_or(Json::Null, |t| json!(clock(t))),
        C::DateTimeOffset(_) => OffsetDateTime::from_sql(data)
            .ok()?
            .map_or(Json::Null, |dt| json!(offset_datetime(dt))),
    })
}

async fn mssql(
    client: &mut tiberius::Client<Compat<super::DbStream>>,
    sql: &str,
    params: &[Json],
    mode: Mode,
    limits: &Limits,
    target: &Target,
) -> Result<Ran, Json> {
    let fail = |e: tiberius::error::Error| mssql_error(&e, target);
    // No read-only transactions: read only rolls everything back (best
    // effort; a read-only login is the guarantee).
    if limits.read_only {
        client
            .simple_query("BEGIN TRANSACTION")
            .await
            .map_err(fail)?
            .into_results()
            .await
            .map_err(fail)?;
    }
    let mut query = tiberius::Query::new(sql.to_owned());
    for value in params {
        query.bind(mssql_param(value));
    }
    let result = if mode == Mode::Execute {
        query
            .execute(&mut *client)
            .await
            .map_err(fail)
            .map(|done| Ran {
                output: json!({ "rows_affected": done.total() }),
                reusable: true,
            })
    } else {
        async {
            let stream = query.query(&mut *client).await.map_err(fail)?;
            let mut rows = stream.into_row_stream();
            let mut collector = Collector::new(limits);
            let mut columns: Vec<(String, String)> = Vec::new();
            let mut names: Vec<String> = Vec::new();
            let mut finished = true;
            while let Some(row) = rows.next().await {
                let row = row.map_err(fail)?;
                // The first result set only.
                if row.result_index() > 0 {
                    continue;
                }
                if names.is_empty() {
                    names = unique_names(row.columns().iter().map(|c| c.name().to_owned()));
                    columns = names
                        .iter()
                        .zip(row.columns())
                        .map(|(n, c)| (n.clone(), format!("{:?}", c.column_type())))
                        .collect();
                }
                let mut object = Map::new();
                for (name, (_, data)) in names.iter().zip(row.cells()) {
                    let value = mssql_value(data).unwrap_or_else(|| {
                        collector.unsupported(name);
                        Json::Null
                    });
                    object.insert(name.clone(), value);
                }
                if !collector.push(Json::Object(object)) {
                    finished = false;
                    break;
                }
            }
            drop(rows);
            Ok(Ran {
                output: collector.output(&columns),
                // A result left unread leaves the connection mid-stream.
                reusable: finished,
            })
        }
        .await
    };
    if limits.read_only {
        let rolled_back = match client.simple_query("IF @@TRANCOUNT > 0 ROLLBACK").await {
            Ok(stream) => stream.into_results().await.is_ok(),
            Err(_) => false,
        };
        if !rolled_back {
            return match result {
                Ok(_) => {
                    let mut failure =
                        error("connection", "couldn't roll back the read-only transaction");
                    failure["broken"] = json!(true);
                    Err(failure)
                }
                Err(mut failure) => {
                    failure["broken"] = json!(true);
                    Err(failure)
                }
            };
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_unique() {
        assert_eq!(
            unique_names(["id", "id", "", "id"].map(String::from)),
            ["id", "id_2", "column", "id_3"]
        );
    }

    #[test]
    fn decimals_are_numbers_when_exact() {
        assert_eq!(decimal("12.50".parse().unwrap()), json!(12.5));
        assert_eq!(
            decimal("12345678901234567.89".parse().unwrap()),
            json!("12345678901234567.89")
        );
    }

    #[test]
    fn times_are_read_and_written() {
        let dt = parse_datetime(&json!("2026-12-24T10:30:00+01:00")).unwrap();
        assert_eq!(datetime(dt), "2026-12-24T09:30:00");
        let dt = parse_datetime(&json!("2026-12-24 10:30:05.25")).unwrap();
        assert_eq!(datetime(dt), "2026-12-24T10:30:05.25");
        assert_eq!(
            date(parse_date(&json!("2026-02-03")).unwrap()),
            "2026-02-03"
        );
        assert!(parse_date(&json!("2026-02-30")).is_none());
    }

    #[test]
    fn collectors_stop_at_the_limits() {
        let limits = Limits {
            max_rows: 2,
            max_bytes: 1000,
            timeout: Duration::from_secs(1),
            read_only: false,
        };
        let mut c = Collector::new(&limits);
        assert!(c.push(json!({ "a": 1 })));
        assert!(c.push(json!({ "a": 2 })));
        assert!(!c.push(json!({ "a": 3 })));
        let out = c.output(&[("a".into(), "INT4".into())]);
        assert_eq!(out["row_count"], 2);
        assert_eq!(out["truncated"], true);
        let limits = Limits {
            max_bytes: 10,
            ..limits
        };
        let mut c = Collector::new(&limits);
        assert!(!c.push(json!({ "a": "a long value" })));
    }

    #[test]
    fn mismatched_counts_name_the_placeholders() {
        let e = count_mismatch(DbEngine::Postgres, 2, 1);
        assert!(e["message"].as_str().unwrap().contains("$1, $2"), "{e}");
        let e = count_mismatch(DbEngine::Mssql, 1, 0);
        assert!(e["message"].as_str().unwrap().contains("@P1"), "{e}");
    }
}
