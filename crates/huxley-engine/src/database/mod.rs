//! External databases (ADR-143): which database and connection a step
//! means, connecting under the egress policy, and pooled connections.
//!
//! - **Which database:** an integration of kind database (`source_format:
//!   database`) with the step's `database` key, nearest the run's
//!   organization and pinned for the run like an action's; the connection
//!   as for `integration.action` (named, a pack's alias, or the nearest
//!   usable one). The connection's URL (or the document's, with its
//!   variables filled) says where.
//! - **Egress:** the host is resolved here and every address checked
//!   against `[engine.egress]`; drivers connect to a checked address while
//!   TLS still verifies the host name.
//! - **Pools:** a connection is only reused for the same connection, the
//!   same organization, the same route and device, the same target and
//!   the same credentials; see [`Pool`] and [`PoolKey`].
//! - **Logs** never carry credentials, parameters or rows.

pub(crate) mod aws;
pub(crate) mod azure;
pub(crate) mod cosmos;
pub(crate) mod dynamodb;
pub(crate) mod identity;
pub(crate) mod mongodb;
pub(crate) mod nosql;
pub(crate) mod redis;
pub(crate) mod route;
pub(crate) mod seam;
pub(crate) mod sql;
pub(crate) mod tables;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_db::{OrgScope, begin_scoped};
use huxley_hwf::DatabaseFamily;
use huxley_integrations::connections::{self, ResolvedAuth};
use huxley_integrations::database::{self as db, Profile, TlsMode};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::walk::error;
use crate::{Engine, EngineResult};

/// How long connecting may take.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long an unused connection is kept.
const IDLE: Duration = Duration::from_secs(60);
/// Idle connections kept per key, and in all.
const PER_KEY: usize = 4;
const IN_ALL: usize = 64;

/// Where and how to connect, with the connection's credentials.
pub(crate) struct Target {
    pub(crate) connection_id: Uuid,
    pub(crate) connection_key: String,
    /// The organization the step runs for: pooled connections are never
    /// shared between organizations, even through a shared connection.
    pub(crate) for_org: Uuid,
    /// The run and step (none for Test Connection), for a routed
    /// connection's tunnel request and audit.
    pub(crate) run_id: Option<Uuid>,
    pub(crate) step_id: Option<String>,
    /// The document's settings, with the connection's TLS overrides.
    pub(crate) profile: Profile,
    pub(crate) url: String,
    pub(crate) at: db::Target,
    pub(crate) username: String,
    pub(crate) password: Zeroizing<String>,
    /// The connection's settings (never secrets): `auth`, `tenant`, ….
    pub(crate) settings: Json,
    /// Signs in as the Huxley server's own cloud identity (`identity:
    /// server`), allowed by the operator for the connection's owner.
    pub(crate) server_identity: bool,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target")
            .field("connection", &self.connection_key)
            .field("engine", &self.profile.engine)
            .field("host", &self.at.host)
            .field("port", &self.at.port)
            .finish_non_exhaustive()
    }
}

impl Target {
    /// What a pooled connection for this target belongs to.
    pub(crate) fn pool_key(&self) -> PoolKey {
        let mut hash = Sha256::new();
        for part in [
            self.url.as_bytes(),
            self.username.as_bytes(),
            self.password.as_bytes(),
            format!("{:?}", self.profile.tls).as_bytes(),
            self.settings.to_string().as_bytes(),
            self.profile
                .tls_ca
                .as_deref()
                .unwrap_or_default()
                .as_bytes(),
        ] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        PoolKey {
            connection_id: self.connection_id,
            for_org: self.for_org,
            // A `via` that doesn't parse never connects: no key needed.
            route: route::via(self).ok().flatten(),
            device: None,
            fingerprint: hash.finalize().into(),
        }
    }
}

/// What a pooled connection belongs to. Two steps share a connection
/// only when all of this is the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PoolKey {
    connection_id: Uuid,
    for_org: Uuid,
    /// The connection's route (ADR-151), if it has one: two routes to the
    /// same target never share a connection.
    route: Option<db::Via>,
    /// The agent device a routed connection's tunnel goes through. Set
    /// for connections that are one tunnel (SQL, Redis); none for direct
    /// ones and for clients that open tunnels as they go (`MongoDB`, the
    /// HTTP stores), which check each tunnel when it opens.
    device: Option<Uuid>,
    /// SHA-256 of the URL, credentials and TLS settings.
    fingerprint: [u8; 32],
}

impl PoolKey {
    /// A key for something more specific under this one (a cluster
    /// node).
    pub(crate) fn with(&self, part: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(self.fingerprint);
        hash.update(part.as_bytes());
        Self {
            fingerprint: hash.finalize().into(),
            ..self.clone()
        }
    }

    /// This key for a connection through `device` (a tunnel's).
    pub(crate) fn through(&self, device: Option<Uuid>) -> Self {
        Self {
            device,
            ..self.clone()
        }
    }
}

/// What the pools need to know of a connection.
pub(crate) trait Pooled {
    /// Whether it's known to be gone: its tunnel's target closed it, or
    /// the tunnel ended (sc-430), or (where the socket can be looked at
    /// without waiting) the server closed it while idle (sc-434). It's
    /// dropped, never handed out; the step connects afresh.
    fn gone(&mut self) -> bool {
        false
    }
}

impl Pooled for reqwest::Client {}

/// Idle connections by key, with when each was put back.
type Idle<T> = HashMap<PoolKey, Vec<(T, Instant)>>;

/// Idle database connections, shared by the engine's clones.
pub(crate) struct Pool<T> {
    idle: Arc<Mutex<Idle<T>>>,
}

impl<T> Clone for Pool<T> {
    fn clone(&self) -> Self {
        Self {
            idle: self.idle.clone(),
        }
    }
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self {
            idle: Arc::default(),
        }
    }
}

impl<T> std::fmt::Debug for Pool<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pool").field("idle", &self.len()).finish()
    }
}

impl<T: Pooled> Pool<T> {
    /// The most recently used idle connection for `key`, if one is still
    /// fresh; drops the stale ones, and those known to be gone.
    pub(crate) fn take(&self, key: &PoolKey) -> Option<T> {
        let mut idle = self.idle.lock().ok()?;
        for list in idle.values_mut() {
            list.retain_mut(|(conn, since)| since.elapsed() < IDLE && !conn.gone());
        }
        idle.retain(|_, list| !list.is_empty());
        let found = idle.get_mut(key).and_then(Vec::pop).map(|(c, _)| c);
        if idle.get(key).is_some_and(Vec::is_empty) {
            idle.remove(key);
        }
        found
    }

    /// Like [`Pool::take`], for a target: a routed one's connections are
    /// pooled per device, and only a device the route may use now is
    /// taken from (switched off, unshared or disabled since: not reused).
    /// Returns the connection and its device.
    pub(crate) async fn take_for(
        &self,
        engine: &Engine,
        target: &Target,
        key: &PoolKey,
    ) -> Option<(T, Option<Uuid>)> {
        let Ok(Some(route)) = route::Route::of(target) else {
            return self.take(key).map(|c| (c, None));
        };
        if self.is_empty() {
            return None;
        }
        let devices = engine.usable_devices(&route).await.ok()?;
        devices
            .into_iter()
            .find_map(|d| self.take(&key.through(Some(d))).map(|c| (c, Some(d))))
    }
}

impl<T> Pool<T> {
    /// Drops every idle connection for `key`: one was found closed by the
    /// server, which usually means the rest were too (it restarted).
    pub(crate) fn forget(&self, key: &PoolKey) {
        if let Ok(mut idle) = self.idle.lock() {
            idle.remove(key);
        }
    }

    /// Keeps a connection for the next step, within the limits (the
    /// oldest go first).
    pub(crate) fn put(&self, key: PoolKey, conn: T) {
        let Ok(mut idle) = self.idle.lock() else {
            return;
        };
        let list = idle.entry(key).or_default();
        list.push((conn, Instant::now()));
        if list.len() > PER_KEY {
            list.remove(0);
        }
        let mut count: usize = idle.values().map(Vec::len).sum();
        while count > IN_ALL {
            let oldest = idle
                .iter()
                .filter_map(|(k, list)| list.first().map(|(_, since)| (k.clone(), *since)))
                .min_by_key(|(_, since)| *since)
                .map(|(k, _)| k);
            let Some(k) = oldest else { break };
            if let Some(list) = idle.get_mut(&k) {
                list.remove(0);
                if list.is_empty() {
                    idle.remove(&k);
                }
            }
            count -= 1;
        }
    }

    fn is_empty(&self) -> bool {
        self.idle.lock().map_or(true, |idle| idle.is_empty())
    }

    pub(crate) fn len(&self) -> usize {
        self.idle
            .lock()
            .map_or_default(|idle| idle.values().map(Vec::len).sum())
    }
}

/// The engine's database pools.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pools {
    pub(crate) sql: Pool<sql::Held>,
    pub(crate) redis: Pool<redis::RedisConn>,
    /// HTTP clients for cloud stores with their own TLS settings.
    pub(crate) http: Pool<reqwest::Client>,
    /// Entra access tokens, and what stores told us about their
    /// collections (key schemas, partition keys).
    pub(crate) tokens: nosql::Cache<azure::Token>,
    pub(crate) schemas: nosql::Cache<Json>,
    pub(crate) mongo: Pool<mongodb::MongoConn>,
    /// Tunnels through agents (ADR-151).
    pub(crate) routes: route::Routes,
    /// When server identity uses were last audited.
    pub(crate) identity_audited: Arc<identity::Audited>,
}

/// The addresses a connection to the target may use, under the egress
/// policy; `Err` is the step's failure.
pub(crate) async fn checked_addrs(
    engine: &Engine,
    at: &db::Target,
) -> Result<Vec<SocketAddr>, Json> {
    crate::egress::allowed_addrs(engine.egress.config(), &at.host, at.port)
        .await
        .map_err(|blocked| error("egress", blocked.0))
}

/// Opens a TCP connection to the first checked address that answers.
pub(crate) async fn connect_tcp(addrs: &[SocketAddr]) -> Result<TcpStream, Json> {
    let mut last = None;
    for addr in addrs {
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(e)) => last = Some(error("connection", format!("can't connect to {addr}: {e}"))),
            Err(_) => last = Some(error("timeout", format!("connecting to {addr} timed out"))),
        }
    }
    Err(last.unwrap_or_else(|| error("connection", "no address to connect to")))
}

/// A byte stream to a database: a TCP connection from the server, or a
/// tunnel through an agent.
#[derive(Debug)]
pub(crate) enum DbStream {
    Tcp(TcpStream),
    Tunnel(route::Tunnel),
}

impl tokio::io::AsyncRead for DbStream {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => std::pin::Pin::new(s).poll_read(cx, buf),
            Self::Tunnel(s) => std::pin::Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl tokio::io::AsyncWrite for DbStream {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => std::pin::Pin::new(s).poll_write(cx, buf),
            Self::Tunnel(s) => std::pin::Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => std::pin::Pin::new(s).poll_flush(cx),
            Self::Tunnel(s) => std::pin::Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => std::pin::Pin::new(s).poll_shutdown(cx),
            Self::Tunnel(s) => std::pin::Pin::new(s).poll_shutdown(cx),
        }
    }
}

impl DbStream {
    /// The agent device a tunnel goes through.
    pub(crate) fn device(&self) -> Option<Uuid> {
        match self {
            Self::Tcp(_) => None,
            Self::Tunnel(t) => Some(t.device_id),
        }
    }

    /// Whether a tunnel has ended (none for a direct connection).
    pub(crate) fn ended(&self) -> Option<huxley_agent_gateway::tunnels::Ended> {
        match self {
            Self::Tcp(_) => None,
            Self::Tunnel(t) => Some(t.ended.clone()),
        }
    }
}

/// Connects to `at` for `target`: through its route's agent when it has
/// one (no egress check: the target is on the client's network, and the
/// agent's allowlist plays that role), else directly to a checked address.
pub(crate) async fn connect_stream(
    engine: &Engine,
    target: &Target,
    at: &db::Target,
) -> Result<DbStream, Json> {
    if let Some(route) = route::Route::of(target)? {
        return engine
            .open_tunnel(&route, &at.host, at.port)
            .await
            .map(DbStream::Tunnel);
    }
    let addrs = checked_addrs(engine, at).await?;
    connect_tcp(&addrs).await.map(DbStream::Tcp)
}

/// How long a statement may take: the database's limit, or the step's
/// `timeout` when shorter.
pub(crate) fn statement_timeout(profile: &Profile, input: &Json) -> Duration {
    let limit = Duration::from_secs(u64::from(profile.statement_timeout));
    input["timeout"]
        .as_str()
        .and_then(huxley_hwf::duration::parse)
        .map_or(limit, |d| d.min(limit))
}

impl Engine {
    /// The database `database` (an integration key) and `connection` mean
    /// from `org_id`, for a run (its pinned version) or not; `family` is
    /// what the step needs.
    #[allow(clippy::too_many_lines)] // resolution, step by step
    pub(crate) async fn database_target(
        &self,
        run_id: Option<Uuid>,
        step_id: Option<&str>,
        org_id: Uuid,
        family: DatabaseFamily,
        database: &str,
        connection: Option<&str>,
    ) -> EngineResult<Result<Target, Json>> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let found = match run_id {
            Some(run_id) => crate::action::pinned(&mut tx, run_id, org_id, database).await?,
            None => crate::action::find_integration(&mut tx, org_id, database).await?,
        };
        let Some((integration_id, version)) = found else {
            tx.commit().await?;
            return Ok(Err(error(
                "definition",
                format!("no database {database:?} here or above"),
            )));
        };
        let (source_format, definition): (String, Json) = sqlx::query_as(
            "SELECT source_format, definition FROM integration_versions \
              WHERE integration_id = $1 AND version = $2",
        )
        .bind(integration_id)
        .bind(version)
        .fetch_one(&mut *tx)
        .await?;
        let profile = (source_format == db::SOURCE_FORMAT)
            .then(|| serde_json::from_value::<Profile>(definition["database"].clone()).ok())
            .flatten();
        let Some(mut profile) = profile else {
            tx.commit().await?;
            return Ok(Err(error(
                "definition",
                format!("{database:?} isn't a database"),
            )));
        };
        if profile.engine.family() != family {
            tx.commit().await?;
            return Ok(Err(error(
                "definition",
                format!(
                    "{database:?} is a {} database, not a {}",
                    profile.engine.label(),
                    family.label()
                ),
            )));
        }
        let workflow_id = crate::action::workflow_of(&mut tx, run_id, &Json::Null).await?;
        let connection_id = match crate::action::named_connection(
            &mut tx,
            org_id,
            workflow_id,
            database,
            integration_id,
            connection,
        )
        .await?
        {
            Ok(id) => id,
            Err(failure) => {
                tx.commit().await?;
                return Ok(Err(failure));
            }
        };
        let view = connections::get(&mut tx, connection_id)
            .await
            .map_err(|e| crate::EngineError::Document(e.to_string()))?;
        let resolved = match connections::resolve_for(
            &mut tx,
            &self.crypto,
            connection_id,
            Some(org_id),
        )
        .await
        {
            Ok(resolved) => resolved,
            Err(e) => {
                tx.commit().await?;
                return Ok(Err(error("connection", e.to_string())));
            }
        };
        connections::touch_used(&mut tx, connection_id)
            .await
            .map_err(|e| crate::EngineError::Document(e.to_string()))?;
        let server_identity = match self
            .server_identity(&mut tx, &view, &profile, run_id, org_id, database)
            .await?
        {
            Ok(on) => on,
            Err(failure) => {
                tx.commit().await?;
                return Ok(Err(failure));
            }
        };
        tx.commit().await?;
        // The connection's TLS settings win over the document's.
        if let Some(mode) = view.settings[db::TLS_MODE_SETTING]
            .as_str()
            .and_then(TlsMode::parse)
        {
            profile.tls = mode;
        }
        if let Some(ca) = view.settings[db::TLS_CA_SETTING]
            .as_str()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            profile.tls_ca = Some(ca.to_owned());
        }
        let (username, password) = match resolved.auth {
            // The server's identity: any stored login is never used.
            _ if server_identity => (String::new(), Zeroizing::new(String::new())),
            ResolvedAuth::Basic { username, password } => (username, Zeroizing::new(password)),
            ResolvedAuth::None => (String::new(), Zeroizing::new(String::new())),
            _ => {
                return Ok(Err(error(
                    "connection",
                    format!(
                        "connection {:?} doesn't hold a user name and password",
                        view.key
                    ),
                )));
            }
        };
        let at = match db::parse_url(profile.engine, &resolved.base_url) {
            Ok(at) => at,
            Err(message) => return Ok(Err(error("connection", message))),
        };
        if profile.engine.is_http()
            && let Err(message) = db::check_http_tls(&resolved.base_url, profile.tls)
        {
            return Ok(Err(error("connection", message)));
        }
        Ok(Ok(Target {
            connection_id,
            connection_key: view.key,
            for_org: org_id,
            run_id,
            step_id: step_id.map(str::to_owned),
            profile,
            url: resolved.base_url,
            at,
            username,
            password,
            settings: view.settings.clone(),
            server_identity,
        }))
    }

    /// Whether the connection signs in as the server's own cloud identity
    /// (`identity: server`): `Err` (the step's failure) unless the operator
    /// allows it for the cloud and the connection's owner. Each use is
    /// audited, at most once an hour per connection and organization.
    async fn server_identity(
        &self,
        tx: &mut sqlx::PgConnection,
        view: &connections::ConnectionView,
        profile: &Profile,
        run_id: Option<Uuid>,
        org_id: Uuid,
        database: &str,
    ) -> EngineResult<Result<bool, Json>> {
        match view.settings[db::IDENTITY_SETTING].as_str().map(str::trim) {
            None | Some("") => return Ok(Ok(false)),
            Some(db::IDENTITY_SERVER) => {}
            Some(other) => {
                return Ok(Err(error(
                    "connection",
                    format!("the connection's identity {other:?} isn't server"),
                )));
            }
        }
        let auth = view.settings[db::AUTH_SETTING]
            .as_str()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .and_then(db::Credential::parse);
        let Some(cloud) = identity::cloud_of(profile.engine, auth) else {
            return Ok(Err(error(
                "connection",
                format!(
                    "identity server signs in to DynamoDB, or with auth iam (AWS) or entra (Azure); this {} connection doesn't",
                    profile.engine.label()
                ),
            )));
        };
        if let Err(failure) = self.database_identity.allows(cloud, view.org_id) {
            return Ok(Err(failure));
        }
        if self.databases.identity_audited.due(view.id, org_id) {
            huxley_db::audit::record(
                tx,
                &huxley_core::RequestContext::system(huxley_core::Via::Workflow),
                huxley_db::audit::AuditRecord::new("database.server_identity_used")
                    .org(org_id)
                    .target("connection", view.id)
                    .details(json!({
                        "cloud": cloud.label(),
                        "database": database,
                        "connection": view.key,
                        "connection_org": view.org_id,
                        "run_id": run_id,
                    })),
            )
            .await?;
        }
        Ok(Ok(true))
    }

    /// Connects to `database` through `connection` as a workflow in
    /// `org_id` would, and checks it answers (Test Connection).
    pub async fn test_database(
        &self,
        org_id: Uuid,
        database: &str,
        connection: Option<&str>,
    ) -> EngineResult<Result<Json, Json>> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let found = crate::action::find_integration(&mut tx, org_id, database).await?;
        let format: Option<Json> = match found {
            Some((id, version)) => {
                sqlx::query_scalar(
                    "SELECT definition FROM integration_versions \
                  WHERE integration_id = $1 AND version = $2",
                )
                .bind(id)
                .bind(version)
                .fetch_optional(&mut *tx)
                .await?
            }
            None => None,
        };
        tx.commit().await?;
        let family = format
            .and_then(|d| serde_json::from_value::<Profile>(d["database"].clone()).ok())
            .map_or(DatabaseFamily::Sql, |p| p.engine.family());
        let target = match self
            .database_target(None, None, org_id, family, database, connection)
            .await?
        {
            Ok(target) => target,
            Err(failure) => return Ok(Err(failure)),
        };
        let started = Instant::now();
        let result = match family {
            DatabaseFamily::Sql => sql::ping(self, &target).await,
            DatabaseFamily::Redis => Box::pin(redis::ping(self, &target)).await,
            DatabaseFamily::Nosql => Box::pin(nosql::ping(self, &target)).await,
        };
        Ok(result.map(|server| {
            json!({
                "engine": target.profile.engine,
                "server": server,
                "millis": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            })
        }))
    }
}

/// A short form of a driver's error, for a step's failure: never the
/// connection string or credentials (drivers don't put them in errors,
/// but the password is scrubbed in case).
pub(crate) fn scrub(message: &str, target: &Target) -> String {
    let mut text: String = message.chars().take(2000).collect();
    if !target.password.is_empty() {
        text = text.replace(target.password.as_str(), "********");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use huxley_integrations::database::Engine as DbEngine;

    fn key(n: u8) -> PoolKey {
        PoolKey {
            connection_id: Uuid::nil(),
            for_org: Uuid::nil(),
            route: None,
            device: None,
            fingerprint: [n; 32],
        }
    }

    fn target(via: &str) -> Target {
        Target {
            connection_id: Uuid::nil(),
            connection_key: "c".into(),
            for_org: Uuid::nil(),
            run_id: None,
            step_id: None,
            profile: Profile {
                engine: DbEngine::Postgres,
                tls: TlsMode::Verify,
                tls_ca: None,
                read_only: false,
                max_rows: 10,
                statement_timeout: 30,
                redis: None,
            },
            url: "postgres://db.acme.local:5432/crm".into(),
            at: db::parse_url(DbEngine::Postgres, "postgres://db.acme.local:5432/crm").unwrap(),
            username: "u".into(),
            password: Zeroizing::new("p".into()),
            settings: json!({ "via": via }),
            server_identity: false,
        }
    }

    impl Pooled for &str {}
    impl Pooled for u32 {}

    #[test]
    fn pooled_connections_never_cross_routes_or_devices() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let site = Uuid::from_u128(3);
        let direct = target("").pool_key();
        let via_a = target(&format!("agent:{a}")).pool_key();
        let via_b = target(&format!("agent:{b}")).pool_key();
        let via_site = target(&format!("site:{site}")).pool_key();
        assert_eq!(via_a.route, Some(db::Via::Agent(a)));
        assert_eq!(via_site.route, Some(db::Via::Site(site)));
        assert_eq!(direct.route, None);
        let pool: Pool<&str> = Pool::default();
        pool.put(direct.clone(), "direct");
        pool.put(via_a.through(Some(a)), "a");
        pool.put(via_site.through(Some(a)), "site via a");
        // Same target and credentials, other routes: nothing shared.
        assert_eq!(pool.take(&via_b.through(Some(b))), None);
        assert_eq!(pool.take(&via_a), None, "a routed key without its device");
        // A site's connection is only for that site, through that device.
        assert_eq!(pool.take(&via_site.through(Some(b))), None);
        assert_eq!(pool.take(&via_site.through(Some(a))), Some("site via a"));
        assert_eq!(pool.take(&via_a.through(Some(a))), Some("a"));
        assert_eq!(pool.take(&direct), Some("direct"));
        // A cluster node's key keeps the route and device.
        let node = via_site.through(Some(a)).with("10.0.0.2:6379");
        assert_eq!(
            (node.route, node.device),
            (Some(db::Via::Site(site)), Some(a))
        );
    }

    #[test]
    fn pools_keep_a_few_per_key_and_never_mix_keys() {
        let pool: Pool<u32> = Pool::default();
        for i in 0..6 {
            pool.put(key(1), i);
        }
        assert_eq!(pool.len(), PER_KEY);
        assert_eq!(pool.take(&key(2)), None);
        assert_eq!(pool.take(&key(1)), Some(5));
        let other_org = PoolKey {
            for_org: Uuid::from_u128(1),
            ..key(1)
        };
        assert_eq!(pool.take(&other_org), None);
        for n in 0..100u8 {
            pool.put(key(n.wrapping_add(10)), u32::from(n));
        }
        assert_eq!(pool.len(), IN_ALL);
    }

    #[test]
    fn statement_timeouts_take_the_shorter() {
        let profile = Profile {
            engine: DbEngine::Postgres,
            tls: TlsMode::Verify,
            tls_ca: None,
            read_only: false,
            max_rows: 10,
            statement_timeout: 30,
            redis: None,
        };
        assert_eq!(
            statement_timeout(&profile, &json!({})),
            Duration::from_secs(30)
        );
        assert_eq!(
            statement_timeout(&profile, &json!({ "timeout": "5s" })),
            Duration::from_secs(5)
        );
        assert_eq!(
            statement_timeout(&profile, &json!({ "timeout": "5m" })),
            Duration::from_secs(30)
        );
    }
}
