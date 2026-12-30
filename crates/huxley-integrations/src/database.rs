//! External databases as integrations (ADR-143).
//!
//! A database is registered with a small document instead of an OpenAPI
//! spec:
//!
//! ```yaml
//! database:
//!   engine: postgres
//!   title: Acme ERP
//!   url: postgres://{host}:5432/erp
//!   variables: { host: { default: erp.acme.example } }
//!   tls: { mode: verify }
//!   read_only: true
//!   limits: { max_rows: 1000, statement_timeout: 30s }
//! ```
//!
//! A Redis database may also say how to find its servers:
//!
//! ```yaml
//!   redis:
//!     sentinel: { master: mymaster, nodes: ["sentinel-2:26379"] }
//!     read_from: replica
//! ```
//!
//! It becomes a [`Definition`] with `source_format: database`, the URL as
//! its one server, one auth scheme (the engine's credentials) and no
//! actions: connections, sharing and per-client overrides then work as for
//! any integration. The `sql.*` steps use it.

use std::fmt::Write as _;

use huxley_hwf::{DatabaseFamily, Diagnostic, Step, Workflow};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::connections::ConnectionStatus;
use crate::{Definition, ImportError, Imported};

/// The `source_format` of a database's versions.
pub const SOURCE_FORMAT: &str = "database";

/// The auth scheme every database integration has.
pub const SCHEME_KEY: &str = "login";

/// Connection settings a database connection takes besides its
/// credentials: they override the document's TLS.
pub const TLS_MODE_SETTING: &str = "tls_mode";
pub const TLS_CA_SETTING: &str = "tls_ca";
/// How a connection signs in ([`Credential`]): a cloud store's key by
/// default, a SQL database's or Redis's password.
pub const AUTH_SETTING: &str = "auth";
/// The Microsoft Entra tenant (directory) ID, for `auth: entra`.
pub const TENANT_SETTING: &str = "tenant";
/// The Entra sign-in host for `auth: entra`, for national clouds.
/// Default: `https://login.microsoftonline.com`.
pub const AUTHORITY_SETTING: &str = "authority";
/// The database user to sign in as with `auth: iam` or `auth: entra` on
/// PostgreSQL, MySQL and Redis (the user name and password are then the
/// cloud credentials).
pub const DB_USER_SETTING: &str = "db_user";
/// An IAM role to assume (STS `AssumeRole`) with the connection's access
/// key, for `DynamoDB` and `auth: iam`, and the external ID its trust
/// policy may ask for.
pub const ROLE_ARN_SETTING: &str = "role_arn";
pub const EXTERNAL_ID_SETTING: &str = "external_id";
/// The AWS region RDS IAM tokens are signed for, when the host doesn't
/// name it (`<name>.<id>.<region>.rds.amazonaws.com`).
pub const REGION_SETTING: &str = "region";
/// How the engine reaches the database (ADR-151): absent for directly,
/// `agent:<device id>` or `site:<site id>` through Huxley Agents.
pub const VIA_SETTING: &str = "via";
/// `true` lets a routed connection use TLS that doesn't verify the server
/// (`require` or `disable`). Off by default: a device on the path could
/// then read the login (ADR-151). Audited, and recorded with each tunnel.
pub const UNVERIFIED_TLS_SETTING: &str = "allow_unverified_tls_over_tunnel";
/// `server`: sign in as the Huxley server's own AWS role or Azure managed
/// identity instead of the connection's credentials, where the operator
/// allows it (`engine.database_identity`).
pub const IDENTITY_SETTING: &str = "identity";
pub const IDENTITY_SERVER: &str = "server";
/// Every setting a database connection may have besides its login.
pub const SETTINGS: [&str; 12] = [
    TLS_MODE_SETTING,
    TLS_CA_SETTING,
    AUTH_SETTING,
    TENANT_SETTING,
    AUTHORITY_SETTING,
    DB_USER_SETTING,
    ROLE_ARN_SETTING,
    EXTERNAL_ID_SETTING,
    REGION_SETTING,
    VIA_SETTING,
    UNVERIFIED_TLS_SETTING,
    IDENTITY_SETTING,
];

/// Whether the connection's settings opt in to unverified TLS over a
/// tunnel (`true`, or the text `true` from a form).
pub fn unverified_tls_allowed(settings: &serde_json::Value) -> bool {
    match settings.get(UNVERIFIED_TLS_SETTING) {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// A routed connection's TLS must verify the server: a device always sits
/// on the path (ADR-151). The only way round it is
/// [`UNVERIFIED_TLS_SETTING`].
///
/// # Errors
/// Why the TLS isn't enough.
pub fn check_routed_tls(mode: TlsMode, settings: &serde_json::Value) -> Result<(), String> {
    if mode == TlsMode::Verify || unverified_tls_allowed(settings) {
        return Ok(());
    }
    let mode = match mode {
        TlsMode::Disable => "disable",
        TlsMode::Require => "require",
        TlsMode::Verify => "verify",
    };
    Err(format!(
        "a connection through a Huxley Agent needs TLS set to verify: with {mode} a \
         compromised device on the path could read the database login (set \
         {UNVERIFIED_TLS_SETTING} to true to accept that)"
    ))
}

/// A connection's route to its database (ADR-151).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Via {
    /// Through this enrolled agent device.
    Agent(uuid::Uuid),
    /// Through this site's devices with tunnels, newest heartbeat first.
    Site(uuid::Uuid),
}

impl Via {
    /// Parses `agent:<uuid>` or `site:<uuid>`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, id) = text.trim().split_once(':')?;
        let id = uuid::Uuid::parse_str(id).ok()?;
        match kind {
            "agent" => Some(Self::Agent(id)),
            "site" => Some(Self::Site(id)),
            _ => None,
        }
    }

    /// The connection's route from its settings: `Ok(None)` for direct.
    ///
    /// # Errors
    /// A `via` that doesn't parse.
    pub fn from_settings(settings: &serde_json::Value) -> Result<Option<Self>, String> {
        match &settings[VIA_SETTING] {
            serde_json::Value::Null => Ok(None),
            serde_json::Value::String(s) if s.trim().is_empty() => Ok(None),
            serde_json::Value::String(s) => Self::parse(s)
                .map(Some)
                .ok_or_else(|| "agent:<device id> or site:<site id>".to_owned()),
            _ => Err("agent:<device id> or site:<site id>".to_owned()),
        }
    }
}

impl std::fmt::Display for Via {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Agent(id) => write!(f, "agent:{id}"),
            Self::Site(id) => write!(f, "site:{id}"),
        }
    }
}

/// Default and largest row limits.
pub const DEFAULT_MAX_ROWS: u32 = 1000;
pub const MAX_ROWS: u32 = huxley_hwf::MAX_SQL_ROWS;
/// Default and longest statement time-outs, in seconds.
pub const DEFAULT_STATEMENT_TIMEOUT: u32 = 30;
pub const MAX_STATEMENT_TIMEOUT: u32 = 600;
/// Largest CA bundle accepted.
pub const MAX_CA_BYTES: usize = 64 * 1024;

/// Which database server it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DatabaseEngine)]
pub enum Engine {
    /// PostgreSQL (and RDS, Aurora, Azure, `CockroachDB`, …).
    Postgres,
    /// MySQL and MariaDB (and RDS, Aurora, Azure, …).
    Mysql,
    /// Microsoft SQL Server and Azure SQL.
    Mssql,
    /// Redis and Valkey (and `ElastiCache`, `MemoryDB`, Azure Cache for Redis).
    Redis,
    /// `MongoDB` (and Atlas, Amazon `DocumentDB`, Azure Cosmos DB for `MongoDB`).
    Mongodb,
    /// Azure Cosmos DB for `NoSQL` (its REST API).
    Cosmos,
    /// Amazon `DynamoDB` (its JSON API, signed with an IAM access key).
    Dynamodb,
    /// Azure Table Storage (and Cosmos DB for Table).
    AzureTables,
}

impl Engine {
    pub const ALL: [Self; 8] = [
        Self::Postgres,
        Self::Mysql,
        Self::Mssql,
        Self::Redis,
        Self::Mongodb,
        Self::Cosmos,
        Self::Dynamodb,
        Self::AzureTables,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL / MariaDB",
            Self::Mssql => "SQL Server",
            Self::Redis => "Redis / Valkey",
            Self::Mongodb => "MongoDB",
            Self::Cosmos => "Azure Cosmos DB",
            Self::Dynamodb => "Amazon DynamoDB",
            Self::AzureTables => "Azure Table Storage",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Mssql => "mssql",
            Self::Redis => "redis",
            Self::Mongodb => "mongodb",
            Self::Cosmos => "cosmos",
            Self::Dynamodb => "dynamodb",
            Self::AzureTables => "azure_tables",
        }
    }

    /// Whether it's reached over HTTP (a cloud store's REST API).
    pub const fn is_http(self) -> bool {
        matches!(self, Self::Cosmos | Self::Dynamodb | Self::AzureTables)
    }

    pub const fn family(self) -> DatabaseFamily {
        match self {
            Self::Postgres | Self::Mysql | Self::Mssql => DatabaseFamily::Sql,
            Self::Redis => DatabaseFamily::Redis,
            Self::Mongodb | Self::Cosmos | Self::Dynamodb | Self::AzureTables => {
                DatabaseFamily::Nosql
            }
        }
    }

    pub const fn default_port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::Mysql => 3306,
            Self::Mssql => 1433,
            Self::Redis => 6379,
            Self::Mongodb => 27017,
            Self::Cosmos | Self::Dynamodb | Self::AzureTables => 443,
        }
    }

    /// URL schemes its documents and connections may use; the first is
    /// what Add Database writes.
    pub const fn schemes(self) -> &'static [&'static str] {
        match self {
            Self::Postgres => &["postgres", "postgresql"],
            Self::Mysql => &["mysql", "mariadb"],
            Self::Mssql => &["mssql", "sqlserver"],
            // `rediss://` always uses TLS.
            Self::Redis => &["redis", "rediss"],
            // `mongodb+srv://` finds the servers through DNS (and uses TLS).
            Self::Mongodb => &["mongodb", "mongodb+srv"],
            // `http://` only for emulators, with TLS off.
            Self::Cosmos | Self::Dynamodb | Self::AzureTables => &["https", "http"],
        }
    }

    /// The placeholder for the `n`th parameter (from 1), for messages.
    pub fn placeholder(self, n: usize) -> String {
        match self {
            Self::Postgres => format!("${n}"),
            Self::Mysql => "?".into(),
            Self::Mssql => format!("@P{n}"),
            Self::Redis => format!("argument {n}"),
            Self::Mongodb | Self::Cosmos | Self::Dynamodb | Self::AzureTables => {
                format!("value {n}")
            }
        }
    }

    fn security_scheme(self) -> Json {
        let description = match self {
            Self::Mssql => "SQL login and password",
            Self::Redis => "User name (default, for a password only) and password",
            Self::Mongodb => "Database user name and password (SCRAM)",
            Self::Cosmos => {
                "The account key as the password (or, with auth: entra, an app's client ID and secret)"
            }
            Self::Dynamodb => "Access key ID (user name) and secret access key (password)",
            Self::AzureTables => {
                "Account name (optional) and account key, or a SAS token (auth: sas), or an app's client ID and secret (auth: entra)"
            }
            _ => "Database user name and password",
        };
        json!({ "type": "http", "scheme": "basic", "description": description })
    }
}

/// How connections use TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DatabaseTlsMode)]
pub enum TlsMode {
    /// No TLS.
    Disable,
    /// Encrypted, but the server's certificate isn't checked.
    Require,
    /// Encrypted, and the certificate chain and host name are checked.
    #[default]
    Verify,
}

impl TlsMode {
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_value(json!(text)).ok()
    }
}

/// How a connection signs in (its `auth` setting). Without one, a cloud
/// store's connection uses its key and a server's its password.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DatabaseCredential)]
pub enum Credential {
    /// The account key (Cosmos DB, Table Storage) or IAM access key
    /// (`DynamoDB`): the default.
    Key,
    /// A shared access signature as the password (Table Storage).
    Sas,
    /// A Microsoft Entra app (client ID and secret, and the tenant): Cosmos
    /// DB, Table Storage, Azure SQL, Azure Database for PostgreSQL and
    /// MySQL, and Azure Cache for Redis.
    Entra,
    /// An IAM database authentication token for Amazon RDS and Aurora
    /// (PostgreSQL, MySQL), signed with the connection's access key.
    Iam,
}

impl Credential {
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_value(json!(text)).ok()
    }

    /// Whether `engine` signs in this way.
    pub const fn fits(self, engine: Engine) -> bool {
        match self {
            Self::Key => engine.is_http(),
            Self::Sas => matches!(engine, Engine::AzureTables),
            Self::Entra => matches!(
                engine,
                Engine::Cosmos
                    | Engine::AzureTables
                    | Engine::Mssql
                    | Engine::Postgres
                    | Engine::Mysql
                    | Engine::Redis
            ),
            Self::Iam => matches!(engine, Engine::Postgres | Engine::Mysql),
        }
    }

    /// Whether signing in this way also needs the database user to sign
    /// in as (`db_user`): the user name and password are the cloud's.
    pub const fn needs_db_user(self, engine: Engine) -> bool {
        match self {
            Self::Iam => true,
            Self::Entra => matches!(engine, Engine::Postgres | Engine::Mysql | Engine::Redis),
            Self::Key | Self::Sas => false,
        }
    }

    /// The `auth` values `engine` takes, for messages.
    pub fn allowed(engine: Engine) -> &'static str {
        match engine {
            Engine::Cosmos => "key or entra",
            Engine::AzureTables => "key, sas or entra",
            Engine::Dynamodb => "key",
            Engine::Postgres | Engine::Mysql => "iam or entra (or none, for a password)",
            Engine::Mssql | Engine::Redis => "entra (or none, for a password)",
            Engine::Mongodb => "none (a password)",
        }
    }
}

/// Where Redis reads go (`database.redis.read_from`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DatabaseRedisReadFrom)]
pub enum ReadFrom {
    /// Every command goes to the primary (a cluster slot's master).
    #[default]
    Primary,
    /// Read-only commands go to a replica when there is one (a cluster
    /// slot's replica, after `READONLY`, or one Sentinel reports healthy);
    /// writes still go to the primary.
    Replica,
}

/// How Huxley finds a Redis database's servers (`database.redis`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DatabaseRedisOptions)]
pub struct RedisOptions {
    /// Redis Sentinel: the name of the master the Sentinels monitor. The
    /// URL's host (and `sentinels`) are then Sentinels, asked where the
    /// master (and its replicas) are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentinel_master: Option<String>,
    /// More Sentinels (`host:port`), asked in turn when the URL's doesn't
    /// answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sentinels: Vec<String>,
    #[serde(default)]
    pub read_from: ReadFrom,
}

/// The most Sentinels a database lists besides the URL's.
pub const MAX_SENTINELS: usize = 10;

/// A `host:port` (an IPv6 host in brackets), as a Sentinel's address.
pub fn host_port(text: &str) -> Option<(String, u16)> {
    let (host, port) = text.trim().rsplit_once(':')?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = port.parse::<u16>().ok().filter(|p| *p > 0)?;
    let good = !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '_'));
    good.then(|| (host.to_owned(), port))
}

/// Reads `database.redis`.
fn redis_options(engine: Engine, value: &Json) -> Result<Option<RedisOptions>, ImportError> {
    let o = match value {
        Json::Null => return Ok(None),
        Json::Object(o) if engine == Engine::Redis => o,
        Json::Object(_) => return Err(bad("database.redis is only for Redis")),
        _ => return Err(bad("database.redis must be an object")),
    };
    for key in o.keys() {
        if !["sentinel", "read_from"].contains(&key.as_str()) {
            return Err(bad(format!(
                "database.redis: {key:?} isn't sentinel or read_from"
            )));
        }
    }
    let mut out = RedisOptions::default();
    match o.get("sentinel") {
        None | Some(Json::Null) => {}
        Some(Json::Object(s)) => {
            let master = s
                .get("master")
                .and_then(text)
                .filter(|m| {
                    m.len() <= 200
                        && m.chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                })
                .ok_or_else(|| {
                    bad("database.redis.sentinel.master is the master's name (letters, digits, - _ .)")
                })?;
            out.sentinel_master = Some(master);
            match s.get("nodes") {
                None | Some(Json::Null) => {}
                Some(Json::Array(list)) if list.len() <= MAX_SENTINELS => {
                    for node in list {
                        let node = node
                            .as_str()
                            .filter(|n| host_port(n).is_some())
                            .ok_or_else(|| {
                                bad("database.redis.sentinel.nodes are host:port addresses")
                            })?;
                        out.sentinels.push(node.trim().to_owned());
                    }
                }
                Some(_) => {
                    return Err(bad(format!(
                        "database.redis.sentinel.nodes is a list of at most {MAX_SENTINELS} host:port addresses"
                    )));
                }
            }
        }
        Some(_) => return Err(bad("database.redis.sentinel must be an object")),
    }
    match o.get("read_from") {
        None | Some(Json::Null) => {}
        Some(v) => {
            out.read_from = v
                .as_str()
                .and_then(|t| serde_json::from_value(json!(t)).ok())
                .ok_or_else(|| bad("database.redis.read_from is primary or replica"))?;
        }
    }
    Ok(Some(out))
}

/// What a database integration is (`Definition::database`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DatabaseProfile)]
pub struct Profile {
    pub engine: Engine,
    #[serde(default)]
    pub tls: TlsMode,
    /// PEM certificates to trust instead of the public roots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_ca: Option<String>,
    /// Write steps are refused, and queries run read only where the
    /// server can enforce it.
    #[serde(default)]
    pub read_only: bool,
    pub max_rows: u32,
    /// Seconds.
    pub statement_timeout: u32,
    /// Redis: Sentinel and replica reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redis: Option<RedisOptions>,
}

/// Whether a definition is a database's.
pub fn is_database(definition: &Definition) -> bool {
    definition.source_format == SOURCE_FORMAT && definition.database.is_some()
}

/// Whether a parsed document is a database document.
pub(crate) fn is_document(doc: &Json) -> bool {
    doc.get("database").is_some_and(Json::is_object) && doc.get("openapi").is_none()
}

fn bad(message: impl Into<String>) -> ImportError {
    ImportError::NotDatabase(message.into())
}

fn text(value: &Json) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// Where a database URL points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    /// The database (Cosmos DB), the account (Table Storage on an
    /// emulator, whose URLs name it), or a database's name or number.
    pub database: Option<String>,
    /// The URL's query parameters (driver options), as given.
    pub options: Vec<(String, String)>,
}

/// `MongoDB` URL options a document or connection may set: the others
/// (TLS files, credentials, other auth mechanisms, proxies) are Huxley's
/// to set, or read files on the server.
pub const MONGODB_OPTIONS: &[&str] = &[
    "replicaSet",
    "authSource",
    "authMechanism",
    "retryWrites",
    "retryReads",
    "readPreference",
    "readPreferenceTags",
    "maxStalenessSeconds",
    "w",
    "journal",
    "wtimeoutMS",
    "readConcernLevel",
    "directConnection",
    "loadBalanced",
    "srvMaxHosts",
    "srvServiceName",
    "appName",
];

/// A `MongoDB` URL's hosts (`mongodb://a:27017,b:27017/db?…`), which the
/// URL parser doesn't read.
pub fn mongodb_hosts(url: &str) -> Result<(Vec<(String, u16)>, Target), String> {
    let url = url.trim();
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "a MongoDB URL starts with mongodb:// or mongodb+srv://".to_owned())?;
    if !Engine::Mongodb.schemes().contains(&scheme) {
        return Err("a MongoDB URL starts with mongodb:// or mongodb+srv://".into());
    }
    let (authority, tail) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    if authority.contains('@') {
        return Err("the URL can't hold a user name or password: they go in the connection".into());
    }
    let mut hosts = Vec::new();
    for item in authority.split(',') {
        let item = item.trim();
        if item.is_empty() {
            return Err("the URL has an empty host".into());
        }
        let default = Engine::Mongodb.default_port();
        let port_of = |p: &str| {
            p.parse::<u16>()
                .map_err(|_| format!("{item:?} has a bad port"))
        };
        let (host, port) = if let Some(inner) = item.strip_prefix('[') {
            // [IPv6] or [IPv6]:port
            let (h, after) = inner
                .split_once(']')
                .ok_or_else(|| format!("{item:?} is missing a ]"))?;
            match after.strip_prefix(':') {
                Some(p) => (h, port_of(p)?),
                None if after.is_empty() => (h, default),
                None => return Err(format!("{item:?} isn't a host")),
            }
        } else if item.matches(':').count() == 1 {
            let (h, p) = item.split_once(':').unwrap_or((item, ""));
            (h, port_of(p)?)
        } else {
            (item, default)
        };
        if host.is_empty() {
            return Err("the URL has no host".into());
        }
        hosts.push((host.to_owned(), port));
    }
    if scheme == "mongodb+srv" && hosts.len() != 1 {
        return Err("a mongodb+srv:// URL names one host".into());
    }
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let database = path.trim_start_matches('/').trim_end_matches('/');
    let database = (!database.is_empty()).then(|| percent_decode(database));
    let mut options = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if !MONGODB_OPTIONS.iter().any(|o| o.eq_ignore_ascii_case(k)) {
            return Err(format!(
                "the URL option {k:?} isn't one Huxley passes on (TLS and sign-in are set on the database and its connections)"
            ));
        }
        if k.eq_ignore_ascii_case("authMechanism") && !v.starts_with("SCRAM-SHA-") {
            return Err("authMechanism is SCRAM-SHA-256 or SCRAM-SHA-1".into());
        }
        options.push((k.to_owned(), percent_decode(v)));
    }
    let (host, port) = hosts[0].clone();
    Ok((
        hosts,
        Target {
            host,
            port,
            database,
            options,
        },
    ))
}

/// Reads a database URL for `engine`: its scheme must be the engine's, it
/// must have a host, and it must not carry credentials (they go in the
/// connection).
pub fn parse_url(engine: Engine, url: &str) -> Result<Target, String> {
    if engine == Engine::Mongodb {
        return mongodb_hosts(url).map(|(_, target)| target);
    }
    let parsed = url::Url::parse(url.trim()).map_err(|_| format!("{url:?} isn't a URL"))?;
    if !engine.schemes().contains(&parsed.scheme()) {
        return Err(format!(
            "a {} URL starts with {}://",
            engine.label(),
            engine.schemes()[0]
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("the URL can't hold a user name or password: they go in the connection".into());
    }
    let host = parsed
        .host_str()
        .map(|h| h.trim_start_matches('[').trim_end_matches(']'))
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "the URL has no host".to_owned())?
        .to_owned();
    let database = parsed
        .path()
        .trim_start_matches('/')
        .trim_end_matches('/')
        .to_owned();
    let database = if database.is_empty() {
        None
    } else {
        let decoded = percent_decode(&database);
        if decoded.contains('/') {
            return Err("the URL's path is one database name".into());
        }
        if engine == Engine::Redis && decoded.parse::<u16>().is_err() {
            return Err("a Redis URL's path is the database number, e.g. /0".into());
        }
        if engine == Engine::Dynamodb {
            return Err("a DynamoDB URL is the endpoint, without a path".into());
        }
        Some(decoded)
    };
    if engine == Engine::Cosmos && database.is_none() {
        return Err(
            "a Cosmos DB URL ends with the database, e.g. https://acme.documents.azure.com/crm"
                .into(),
        );
    }
    if engine.is_http() {
        for (name, _) in parsed.query_pairs() {
            if !(engine == Engine::Dynamodb && name == "region") {
                return Err(format!("the URL can't have the option {name:?}"));
            }
        }
        if engine == Engine::Dynamodb && dynamodb_region(&parsed).is_none() {
            return Err(
                "the URL names the region: https://dynamodb.<region>.amazonaws.com, or ?region= for another endpoint"
                    .into(),
            );
        }
    }
    Ok(Target {
        host,
        port: parsed
            .port()
            .or_else(|| {
                engine
                    .is_http()
                    .then(|| parsed.port_or_known_default())
                    .flatten()
            })
            .unwrap_or(engine.default_port()),
        database,
        options: parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect(),
    })
}

/// A `DynamoDB` endpoint's region: `?region=`, or the host's
/// (`dynamodb.<region>.amazonaws.com`).
fn dynamodb_region(url: &url::Url) -> Option<String> {
    let good = |r: &str| {
        !r.is_empty()
            && r.len() <= 32
            && r.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if let Some((_, r)) = url.query_pairs().find(|(k, _)| k == "region") {
        return good(&r).then(|| r.into_owned());
    }
    let host = url.host_str()?;
    let rest = host.strip_prefix("dynamodb.")?;
    let (region, domain) = rest.split_once('.')?;
    (domain.starts_with("amazonaws.") && good(region)).then(|| region.to_owned())
}

/// The region a `DynamoDB` URL signs for.
pub fn region_of(url: &str) -> Option<String> {
    url::Url::parse(url.trim())
        .ok()
        .and_then(|u| dynamodb_region(&u))
}

/// Whether a cloud store's URL may use `tls`: `http://` (an emulator)
/// only with TLS off, `https://` only with it on.
pub fn check_http_tls(url: &str, tls: TlsMode) -> Result<(), String> {
    let plain = url.trim().to_ascii_lowercase().starts_with("http://");
    match (plain, tls) {
        (true, TlsMode::Disable) | (false, TlsMode::Require | TlsMode::Verify) => Ok(()),
        (true, _) => Err(
            "an http:// URL sends everything unencrypted: set TLS to disable to allow it (for an emulator)"
                .into(),
        ),
        (false, TlsMode::Disable) => Err("an https:// URL uses TLS: use http:// to turn it off".into()),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Checks a CA bundle: at most [`MAX_CA_BYTES`], and nothing but PEM
/// X.509 certificates (at least one; text between them is ignored, as
/// `openssl` writes it). A CA certificate is public: it's kept as a
/// setting, never a secret. Returns how many certificates it has.
///
/// # Errors
/// What's wrong with it.
pub fn check_ca(pem: &str) -> Result<usize, String> {
    if pem.len() > MAX_CA_BYTES {
        return Err(format!(
            "a CA bundle of at most {} KiB",
            MAX_CA_BYTES / 1024
        ));
    }
    let mut count = 0;
    for (i, block) in x509_parser::pem::Pem::iter_from_buffer(pem.as_bytes()).enumerate() {
        let n = i + 1;
        let block = block.map_err(|e| format!("PEM certificate {n} doesn't parse: {e}"))?;
        if block.label != "CERTIFICATE" {
            return Err(format!(
                "only certificates (-----BEGIN CERTIFICATE-----), not {}: block {n} is one",
                block.label
            ));
        }
        block
            .parse_x509()
            .map_err(|e| format!("PEM certificate {n} isn't an X.509 certificate: {e}"))?;
        count += 1;
    }
    if count == 0 {
        return Err("PEM certificates (-----BEGIN CERTIFICATE-----)".into());
    }
    Ok(count)
}

/// A CA bundle's SHA-256, as hex, for the audit log: says which bundle
/// it was without copying it.
pub fn ca_fingerprint(pem: &str) -> String {
    let digest = <sha2::Sha256 as sha2::Digest>::digest(pem.trim().as_bytes());
    digest.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Reads a duration in seconds within the limits.
fn seconds(value: &Json, field: &str, default: u32) -> Result<u32, ImportError> {
    let secs = match value {
        Json::Null => return Ok(default),
        Json::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Json::String(s) => {
            huxley_hwf::duration::parse(s).and_then(|d| u32::try_from(d.as_secs()).ok())
        }
        _ => None,
    };
    match secs {
        Some(s) if (1..=MAX_STATEMENT_TIMEOUT).contains(&s) => Ok(s),
        _ => Err(bad(format!(
            "{field} is a duration from 1s to {}m",
            MAX_STATEMENT_TIMEOUT / 60
        ))),
    }
}

/// Imports a database document.
#[allow(clippy::too_many_lines)] // one block per field
pub(crate) fn import(doc: &Json) -> Result<Imported, ImportError> {
    let db = &doc["database"];
    let engine: Engine = serde_json::from_value(db["engine"].clone()).map_err(|_| {
        bad(format!(
            "database.engine is one of {}",
            Engine::ALL.map(Engine::key).join(", ")
        ))
    })?;
    let url = text(&db["url"]).ok_or_else(|| bad("database.url is required"))?;
    // `{variables}`: their defaults fill the URL for the checks.
    let mut variables = Map::new();
    let mut filled = url.clone();
    match &db["variables"] {
        Json::Null => {}
        Json::Object(vars) => {
            for (name, v) in vars {
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return Err(bad(format!("database.variables: bad name {name:?}")));
                }
                let (default, description) = match v {
                    Json::String(d) => (d.clone(), None),
                    Json::Object(o) => (
                        o.get("default")
                            .and_then(Json::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        o.get("description").and_then(Json::as_str),
                    ),
                    _ => {
                        return Err(bad(format!(
                            "database.variables.{name} is a default value or an object"
                        )));
                    }
                };
                filled = filled.replace(&format!("{{{name}}}"), &default);
                let mut entry = json!({ "default": default });
                if let Some(d) = description {
                    entry["description"] = json!(d);
                }
                variables.insert(name.clone(), entry);
            }
        }
        _ => return Err(bad("database.variables must be an object")),
    }
    if filled.contains('{') {
        // A variable without a default: check the rest with a stand-in.
        let stand_in = regex_free_fill(&filled);
        parse_url(engine, &stand_in).map_err(|e| bad(format!("database.url: {e}")))?;
    } else {
        parse_url(engine, &filled).map_err(|e| bad(format!("database.url: {e}")))?;
    }
    let (tls, tls_ca) = match &db["tls"] {
        Json::Null => (TlsMode::default(), None),
        Json::String(mode) => (
            TlsMode::parse(mode)
                .ok_or_else(|| bad("database.tls is disable, require or verify"))?,
            None,
        ),
        Json::Object(o) => {
            let mode = match o.get("mode") {
                None | Some(Json::Null) => TlsMode::default(),
                Some(m) => m
                    .as_str()
                    .and_then(TlsMode::parse)
                    .ok_or_else(|| bad("database.tls.mode is disable, require or verify"))?,
            };
            let ca = text(o.get("ca").unwrap_or(&Json::Null));
            if let Some(ca) = &ca {
                check_ca(ca).map_err(|e| bad(format!("database.tls.ca: {e}")))?;
            }
            (mode, ca)
        }
        _ => return Err(bad("database.tls is a mode or an object")),
    };
    if engine.is_http() {
        check_http_tls(&filled, tls).map_err(|e| bad(format!("database.tls: {e}")))?;
    }
    let redis = redis_options(engine, &db["redis"])?;
    let read_only = match &db["read_only"] {
        Json::Null => false,
        Json::Bool(b) => *b,
        _ => return Err(bad("database.read_only is true or false")),
    };
    let limits = &db["limits"];
    if !(limits.is_null() || limits.is_object()) {
        return Err(bad("database.limits must be an object"));
    }
    let max_rows = match &limits["max_rows"] {
        Json::Null => DEFAULT_MAX_ROWS,
        v => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=MAX_ROWS).contains(n))
            .ok_or_else(|| bad(format!("database.limits.max_rows is 1 to {MAX_ROWS}")))?,
    };
    let statement_timeout = seconds(
        &limits["statement_timeout"],
        "database.limits.statement_timeout",
        DEFAULT_STATEMENT_TIMEOUT,
    )?;
    let title = text(&db["title"]).unwrap_or_else(|| {
        parse_url(engine, &regex_free_fill(&filled))
            .map_or_else(|_| engine.label().to_owned(), |t| t.host)
    });
    let mut server = json!({ "url": url });
    if !variables.is_empty() {
        server["variables"] = Json::Object(variables);
    }
    // Through the OpenAPI importer, for its server and auth handling.
    let openapi = json!({
        "openapi": "3.1.0",
        "info": {
            "title": title,
            "version": db["version"].as_str().unwrap_or("1"),
            "description": db["description"],
        },
        "servers": [server],
        "components": { "securitySchemes": { SCHEME_KEY: engine.security_scheme() } },
        "paths": {},
    });
    let mut imported = crate::import::import_value(openapi)?;
    imported.definition.source_format = SOURCE_FORMAT.into();
    imported.definition.actions.clear();
    imported.definition.database = Some(Profile {
        engine,
        tls,
        tls_ca,
        read_only,
        max_rows,
        statement_timeout,
        redis,
    });
    Ok(imported)
}

/// `{name}` placeholders replaced by `x`, for checking a URL's shape.
fn regex_free_fill(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let mut inside = false;
    for c in url.chars() {
        match c {
            '{' => inside = true,
            '}' if inside => {
                inside = false;
                out.push('x');
            }
            _ if inside => {}
            _ => out.push(c),
        }
    }
    // A port placeholder became `x`: make it a number.
    out.replace(":x/", ":1/").replace(":x?", ":1?")
}

/// What Add Database asks for.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = DatabaseDocument)]
pub struct DocumentInput {
    pub engine: Engine,
    /// Default: the host.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The database's URL, e.g. `postgres://db.example.com:5432/erp`
    /// (no credentials). Or give `host` (and `port`, `database`).
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub database: Option<String>,
    /// `DynamoDB`'s region, when the host doesn't name it (`DynamoDB`
    /// Local, a VPC endpoint).
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub tls: TlsMode,
    #[serde(default)]
    pub tls_ca: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub max_rows: Option<u32>,
    /// Seconds.
    #[serde(default)]
    pub statement_timeout: Option<u32>,
    /// Redis Sentinel: the master's name (the host is then a Sentinel).
    #[serde(default)]
    pub sentinel_master: Option<String>,
    /// More Sentinels, `host:port`.
    #[serde(default)]
    pub sentinels: Vec<String>,
    /// Redis: send reads to replicas.
    #[serde(default)]
    pub read_from: ReadFrom,
}

/// Encodes a database name for a URL's path.
fn path_segment(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

impl DocumentInput {
    /// The URL: as given, or made from the host, port and database.
    pub fn url(&self) -> Option<String> {
        if let Some(url) = self.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            return Some(url.to_owned());
        }
        let host = self
            .host
            .as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())?;
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let scheme = if self.engine.is_http() && self.tls == TlsMode::Disable {
            "http"
        } else {
            self.engine.schemes()[0]
        };
        let mut url = match (self.engine.is_http(), self.port) {
            (true, None) => format!("{scheme}://{host}"),
            (_, port) => format!(
                "{scheme}://{host}:{}",
                port.unwrap_or(self.engine.default_port())
            ),
        };
        if let Some(db) = self
            .database
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            url.push('/');
            url.push_str(&path_segment(db));
        }
        if let Some(region) = self
            .region
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
        {
            url.push_str("?region=");
            url.push_str(&path_segment(region));
        }
        Some(url)
    }
}

/// The document for a new database.
pub fn document(input: &DocumentInput) -> Json {
    let mut db = json!({ "engine": input.engine });
    if let Some(url) = input.url() {
        db["url"] = json!(url);
    }
    for (field, value) in [("title", &input.title), ("description", &input.description)] {
        if let Some(v) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            db[field] = json!(v);
        }
    }
    let mut tls = json!({ "mode": input.tls });
    if let Some(ca) = input
        .tls_ca
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        tls["ca"] = json!(ca);
    }
    db["tls"] = tls;
    if input.read_only {
        db["read_only"] = json!(true);
    }
    let mut limits = Map::new();
    if let Some(n) = input.max_rows {
        limits.insert("max_rows".into(), json!(n));
    }
    if let Some(s) = input.statement_timeout {
        limits.insert("statement_timeout".into(), json!(format!("{s}s")));
    }
    if !limits.is_empty() {
        db["limits"] = Json::Object(limits);
    }
    if input.engine == Engine::Redis {
        let mut redis = Map::new();
        if let Some(master) = input
            .sentinel_master
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            let nodes: Vec<&str> = input
                .sentinels
                .iter()
                .map(|n| n.trim())
                .filter(|n| !n.is_empty())
                .collect();
            let mut sentinel = json!({ "master": master });
            if !nodes.is_empty() {
                sentinel["nodes"] = json!(nodes);
            }
            redis.insert("sentinel".into(), sentinel);
        }
        if input.read_from == ReadFrom::Replica {
            redis.insert("read_from".into(), json!("replica"));
        }
        if !redis.is_empty() {
            db["redis"] = Json::Object(redis);
        }
    }
    json!({ "database": db })
}

/// A database some organization's workflows can use: for pickers.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseOption {
    pub id: Uuid,
    pub org_id: Uuid,
    /// What a step's `database` says.
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub profile: Profile,
    /// Its URL (connections may use another).
    pub url: Option<String>,
    /// The connections the organization can use: its own, then shared
    /// ones above it. The first is what a step without `connection` uses.
    pub connections: Vec<DatabaseConnectionOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseConnectionOption {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub org_id: Uuid,
    pub shared: bool,
    pub status: ConnectionStatus,
}

/// A database row: id, owner, key, name, description, definition.
type DatabaseRow = (Uuid, Uuid, String, String, Option<String>, Json);

/// The databases workflows in `org_id` can use (of `family`, if given):
/// the nearest integration with each key, here or above, when it's a
/// database.
pub async fn available(
    conn: &mut PgConnection,
    org_id: Uuid,
    family: Option<DatabaseFamily>,
) -> sqlx::Result<Vec<DatabaseOption>> {
    let rows: Vec<DatabaseRow> = sqlx::query_as(
        "SELECT id, org_id, key, name, description, definition FROM ( \
           SELECT DISTINCT ON (i.key) i.id, i.org_id, i.key, i.name, i.description, \
                  v.source_format, v.definition \
             FROM integrations i \
             JOIN organizations o ON o.id = i.org_id \
             JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
            WHERE o.path @> (SELECT path FROM organizations WHERE id = $1) \
            ORDER BY i.key, nlevel(o.path) DESC) nearest \
          WHERE source_format = $2 ORDER BY lower(name), key",
    )
    .bind(org_id)
    .bind(SOURCE_FORMAT)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::new();
    for (id, owner, key, name, description, definition) in rows {
        let Ok(profile) = serde_json::from_value::<Profile>(definition["database"].clone()) else {
            continue;
        };
        if family.is_some_and(|f| profile.engine.family() != f) {
            continue;
        }
        let connections: Vec<DatabaseConnectionOption> = sqlx::query_as(
            "SELECT c.id, c.key, c.name, c.org_id, c.shared, c.status \
               FROM connections c JOIN organizations o ON o.id = c.org_id \
              WHERE c.integration_id = $1 \
                AND (c.org_id = $2 OR (c.shared AND \
                     o.path @> (SELECT path FROM organizations WHERE id = $2))) \
              ORDER BY nlevel(o.path) DESC, c.id",
        )
        .bind(id)
        .bind(org_id)
        .fetch_all(&mut *conn)
        .await?;
        out.push(DatabaseOption {
            id,
            org_id: owner,
            key,
            name,
            description,
            profile,
            url: definition["servers"][0]["url"].as_str().map(str::to_owned),
            connections,
        });
    }
    Ok(out)
}

/// Every database step's path, family and database key.
pub fn step_uses(workflow: &Workflow) -> Vec<(String, DatabaseFamily, String)> {
    fn visit(path: &str, steps: &[Step], out: &mut Vec<(String, DatabaseFamily, String)>) {
        for (i, step) in steps.iter().enumerate() {
            let here = format!("{path}[{i}]");
            if let Some((family, database, _)) = step.database_target() {
                out.push((here.clone(), family, database.to_owned()));
            }
            for (label, block) in step.blocks() {
                visit(&format!("{here}.{label}"), block, out);
            }
        }
    }
    let mut out = Vec::new();
    for (key, steps) in workflow.spec.blocks() {
        visit(&format!("spec.{key}"), steps, &mut out);
    }
    out
}

/// Problems with a workflow's database steps, as seen from `org_id`: a
/// database that isn't there, isn't a database, or is the wrong kind for
/// the step.
pub async fn check_steps(
    conn: &mut PgConnection,
    org_id: Uuid,
    workflow: &Workflow,
) -> sqlx::Result<Vec<Diagnostic>> {
    let mut problems = Vec::new();
    let mut cache = std::collections::BTreeMap::<String, Option<(String, Json)>>::new();
    for (path, family, database) in step_uses(workflow) {
        if !cache.contains_key(&database) {
            let found: Option<(String, Json)> = sqlx::query_as(
                "SELECT v.source_format, v.definition FROM integrations i \
                   JOIN organizations o ON o.id = i.org_id \
                   JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
                  WHERE i.key = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
                  ORDER BY nlevel(o.path) DESC LIMIT 1",
            )
            .bind(&database)
            .bind(org_id)
            .fetch_optional(&mut *conn)
            .await?;
            cache.insert(database.clone(), found);
        }
        let message = match &cache[&database] {
            None => Some(format!(
                "there is no database {database:?} in this organization or above"
            )),
            Some((format, _)) if format != SOURCE_FORMAT => {
                Some(format!("the integration {database:?} isn't a database"))
            }
            Some((_, definition)) => {
                match serde_json::from_value::<Profile>(definition["database"].clone()) {
                    Ok(p) if p.engine.family() == family => None,
                    Ok(p) => Some(format!(
                        "{database:?} is a {} database, not a {}",
                        p.engine.label(),
                        family.label()
                    )),
                    Err(_) => Some(format!("the integration {database:?} isn't a database")),
                }
            }
        };
        if let Some(message) = message {
            problems.push(Diagnostic {
                path: format!("{path}.database"),
                message,
            });
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ca_bundle_is_pem_certificates_only() {
        let pem = |_| {
            rcgen::generate_simple_self_signed(vec!["ca.example".into()])
                .unwrap()
                .cert
                .pem()
        };
        let (one, two) = (pem(1), pem(2));
        assert_eq!(check_ca(&one), Ok(1));
        // openssl's text between certificates is fine.
        assert_eq!(
            check_ca(&format!("subject=CN=a\n{one}\nsubject=CN=b\n{two}")),
            Ok(2)
        );
        let key = rcgen::KeyPair::generate().unwrap().serialize_pem();
        assert!(
            check_ca(&format!("{one}{key}"))
                .unwrap_err()
                .contains("only certificates")
        );
        assert!(check_ca("no PEM here").is_err());
        assert!(
            check_ca("-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n").is_err()
        );
        assert!(check_ca(&one.repeat(200)).unwrap_err().contains("KiB"));
        assert_eq!(ca_fingerprint(&one), ca_fingerprint(&format!("  {one}\n")));
        assert_ne!(ca_fingerprint(&one), ca_fingerprint(&two));
    }

    fn imported(doc: &Json) -> Result<Imported, ImportError> {
        crate::import_value(doc.clone())
    }

    #[test]
    fn mongodb_urls_list_hosts_and_only_safe_options() {
        let (hosts, t) = mongodb_hosts(
            "mongodb://a.example.com:27018,b.example.com/crm?replicaSet=rs0&authSource=admin",
        )
        .unwrap();
        assert_eq!(
            hosts,
            vec![
                ("a.example.com".to_owned(), 27018),
                ("b.example.com".to_owned(), 27017)
            ]
        );
        assert_eq!(t.database.as_deref(), Some("crm"));
        assert_eq!(t.options.len(), 2);
        assert!(parse_url(Engine::Mongodb, "mongodb+srv://cluster0.example.net/app").is_ok());
        for bad in [
            "mongodb://u:p@a.example.com/db",
            "mongodb://a.example.com/db?tlsCAFile=/etc/passwd",
            "mongodb://a.example.com/db?authMechanism=MONGODB-X509",
            "mongodb+srv://a.example.com,b.example.com/db",
            "postgres://a.example.com/db",
        ] {
            assert!(parse_url(Engine::Mongodb, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn redis_urls_name_a_database_number() {
        let t = parse_url(Engine::Redis, "rediss://cache.example.com/2").unwrap();
        assert_eq!((t.host.as_str(), t.port), ("cache.example.com", 6379));
        assert_eq!(t.database.as_deref(), Some("2"));
        assert!(parse_url(Engine::Redis, "redis://cache.example.com/sessions").is_err());
        assert!(parse_url(Engine::Redis, "postgres://cache.example.com").is_err());
        assert_eq!(Engine::Redis.family(), DatabaseFamily::Redis);
    }

    #[test]
    fn cloud_store_urls_name_what_they_need() {
        let t = parse_url(Engine::Cosmos, "https://acme.documents.azure.com/crm").unwrap();
        assert_eq!((t.port, t.database.as_deref()), (443, Some("crm")));
        assert!(parse_url(Engine::Cosmos, "https://acme.documents.azure.com").is_err());
        let t = parse_url(Engine::Dynamodb, "https://dynamodb.eu-west-2.amazonaws.com").unwrap();
        assert_eq!(t.port, 443);
        assert_eq!(
            region_of("https://dynamodb.eu-west-2.amazonaws.com").as_deref(),
            Some("eu-west-2")
        );
        assert_eq!(
            region_of("http://127.0.0.1:8000?region=us-east-1").as_deref(),
            Some("us-east-1")
        );
        assert!(parse_url(Engine::Dynamodb, "http://127.0.0.1:8000").is_err());
        assert!(
            parse_url(
                Engine::Dynamodb,
                "https://dynamodb.us-east-1.amazonaws.com/t"
            )
            .is_err()
        );
        assert!(
            parse_url(
                Engine::AzureTables,
                "https://acme.table.core.windows.net?sv=1"
            )
            .is_err()
        );
        let t = parse_url(
            Engine::AzureTables,
            "http://127.0.0.1:10002/devstoreaccount1",
        )
        .unwrap();
        assert_eq!(
            (t.port, t.database.as_deref()),
            (10002, Some("devstoreaccount1"))
        );
        assert_eq!(
            parse_url(Engine::AzureTables, "http://localhost")
                .unwrap()
                .port,
            80
        );
        assert!(check_http_tls("http://localhost:8081/db", TlsMode::Verify).is_err());
        assert!(check_http_tls("https://a.example/db", TlsMode::Disable).is_err());
        assert!(check_http_tls("http://localhost:8081/db", TlsMode::Disable).is_ok());
        assert!(Credential::Sas.fits(Engine::AzureTables) && !Credential::Sas.fits(Engine::Cosmos));
        assert!(!Credential::Entra.fits(Engine::Dynamodb));
        assert!(Credential::Entra.fits(Engine::Mssql) && Credential::Entra.fits(Engine::Redis));
        assert!(Credential::Iam.fits(Engine::Postgres) && !Credential::Iam.fits(Engine::Mssql));
        assert!(!Credential::Key.fits(Engine::Postgres));
        assert!(Credential::Entra.needs_db_user(Engine::Postgres));
        assert!(!Credential::Entra.needs_db_user(Engine::Mssql));
        assert_eq!(Engine::Dynamodb.family(), DatabaseFamily::Nosql);
        let input: DocumentInput = serde_json::from_value(json!({
            "engine": "dynamodb", "host": "localhost", "port": 8000,
            "region": "us-east-1", "tls": "disable" }))
        .unwrap();
        assert_eq!(
            input.url().unwrap(),
            "http://localhost:8000?region=us-east-1"
        );
    }

    #[test]
    fn documents_become_definitions_without_actions() {
        let doc = json!({ "database": {
            "engine": "postgres", "title": "ERP",
            "url": "postgres://{host}:5432/erp",
            "variables": { "host": { "default": "db.example.com" } },
            "tls": { "mode": "require" }, "read_only": true,
            "limits": { "max_rows": 50, "statement_timeout": "2m" } } });
        let d = imported(&doc).unwrap().definition;
        assert!(is_database(&d));
        assert_eq!(d.title, "ERP");
        assert_eq!(d.actions.len(), 0);
        assert_eq!(d.servers[0].url, "postgres://{host}:5432/erp");
        assert_eq!(d.servers[0].variables[0].default, "db.example.com");
        assert_eq!(d.auth_schemes.len(), 1);
        assert_eq!(d.auth_schemes[0].key, SCHEME_KEY);
        let p = d.database.unwrap();
        assert_eq!(p.engine, Engine::Postgres);
        assert_eq!(p.tls, TlsMode::Require);
        assert!(p.read_only);
        assert_eq!(p.max_rows, 50);
        assert_eq!(p.statement_timeout, 120);
    }

    #[test]
    fn redis_sentinel_and_replica_reads() {
        let doc = json!({ "database": { "engine": "redis", "url": "redis://sentinel-1:26379",
            "redis": { "sentinel": { "master": "mymaster", "nodes": ["sentinel-2:26379", "[::1]:26380"] },
                       "read_from": "replica" } } });
        let p = imported(&doc).unwrap().definition.database.unwrap();
        let r = p.redis.unwrap();
        assert_eq!(r.sentinel_master.as_deref(), Some("mymaster"));
        assert_eq!(r.sentinels, ["sentinel-2:26379", "[::1]:26380"]);
        assert_eq!(r.read_from, ReadFrom::Replica);
        assert_eq!(host_port("[::1]:26380"), Some(("::1".into(), 26380)));
        for bad in [
            json!({ "sentinel": { "master": "a b" } }),
            json!({ "sentinel": { "master": "m", "nodes": ["nohost"] } }),
            json!({ "read_from": "nearest" }),
            json!({ "cluster": true }),
        ] {
            let doc =
                json!({ "database": { "engine": "redis", "url": "redis://r:6379", "redis": bad } });
            assert!(imported(&doc).is_err(), "{bad}");
        }
        let doc = json!({ "database": { "engine": "postgres", "url": "postgres://h/db",
            "redis": { "read_from": "replica" } } });
        assert!(imported(&doc).is_err());
        let input: DocumentInput = serde_json::from_value(json!({
            "engine": "redis", "host": "s1", "port": 26379, "sentinelMaster": "mymaster",
            "sentinels": ["s2:26379", " "], "readFrom": "replica" }))
        .unwrap();
        let doc = document(&input);
        assert_eq!(
            doc["database"]["redis"],
            json!({ "sentinel": { "master": "mymaster", "nodes": ["s2:26379"] }, "read_from": "replica" })
        );
        assert!(imported(&doc).is_ok());
    }

    #[test]
    fn defaults_and_titles() {
        let d = imported(&json!({ "database": { "engine": "mssql",
            "url": "mssql://sql.acme.example/erp" } }))
        .unwrap()
        .definition;
        assert_eq!(d.title, "sql.acme.example");
        let p = d.database.unwrap();
        assert_eq!(p.tls, TlsMode::Verify);
        assert!(!p.read_only);
        assert_eq!(p.max_rows, DEFAULT_MAX_ROWS);
        assert_eq!(p.statement_timeout, DEFAULT_STATEMENT_TIMEOUT);
    }

    #[test]
    fn bad_documents_are_refused() {
        for doc in [
            json!({ "database": { "engine": "oracle", "url": "oracle://x" } }),
            json!({ "database": { "engine": "postgres" } }),
            json!({ "database": { "engine": "postgres", "url": "mysql://x/db" } }),
            json!({ "database": { "engine": "postgres", "url": "postgres://u:p@x/db" } }),
            json!({ "database": { "engine": "postgres", "url": "postgres:///db" } }),
            json!({ "database": { "engine": "mysql", "url": "mysql://x", "tls": "maybe" } }),
            json!({ "database": { "engine": "mysql", "url": "mysql://x", "tls": { "ca": "nope" } } }),
            json!({ "database": { "engine": "mysql", "url": "mysql://x", "limits": { "max_rows": 0 } } }),
            json!({ "database": { "engine": "mysql", "url": "mysql://x", "limits": { "statement_timeout": "1h" } } }),
        ] {
            assert!(
                matches!(imported(&doc), Err(ImportError::NotDatabase(_))),
                "{doc}"
            );
        }
    }

    #[test]
    fn urls_are_read() {
        let t = parse_url(
            Engine::Postgres,
            "postgresql://db.example.com/my%20db?sslmode=x",
        )
        .unwrap();
        assert_eq!(t.host, "db.example.com");
        assert_eq!(t.port, 5432);
        assert_eq!(t.database.as_deref(), Some("my db"));
        assert_eq!(t.options, vec![("sslmode".into(), "x".into())]);
        let t = parse_url(Engine::Mssql, "sqlserver://[::1]:14330").unwrap();
        assert_eq!(t.host, "::1");
        assert_eq!(t.port, 14330);
        assert_eq!(t.database, None);
        assert!(parse_url(Engine::Mysql, "https://x").is_err());
    }

    #[test]
    fn add_database_writes_a_document() {
        let input: DocumentInput = serde_json::from_value(json!({
            "engine": "mysql", "host": "db.acme.example", "database": "erp db",
            "readOnly": true, "tls": "require", "maxRows": 10
        }))
        .unwrap();
        let doc = document(&input);
        assert_eq!(
            doc["database"]["url"],
            "mysql://db.acme.example:3306/erp%20db"
        );
        let d = imported(&doc).unwrap().definition;
        let p = d.database.unwrap();
        assert!(p.read_only);
        assert_eq!(p.tls, TlsMode::Require);
        assert_eq!(p.max_rows, 10);
    }
}
