//! `NoSQL` steps (ADR-143): `nosql.find`, `nosql.get`, `nosql.insert`,
//! `nosql.update` and `nosql.delete`, on cloud document and key-value
//! stores reached over HTTP: Azure Cosmos DB for `NoSQL` ([`super::cosmos`]),
//! Amazon `DynamoDB` ([`super::dynamodb`]) and Azure Table Storage
//! ([`super::tables`]).
//!
//! What's shared is here: the operations, the portable filter and update
//! forms each store translates (always into its own parameters or escaped
//! literals, never by pasting text), limits, HTTP and failures.
//!
//! - **Filter:** `{field: value}` (equal), or `{field: {$op: value}}` with
//!   `$eq $ne $gt $gte $lt $lte $in $exists`; all must hold. `a.b` is a
//!   nested field where the store has them.
//! - **Update:** `$set`, `$unset` and `$inc`, as far as the store can.
//! - **Key:** `key` is the item's key fields (`DynamoDB`'s key attributes,
//!   `{PartitionKey, RowKey}`, Cosmos DB's `id` and partition key field);
//!   `id` is the short form where one value is enough.
//! - **Egress:** every request goes through a client whose resolver
//!   checks the policy; nothing follows redirects.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_hwf::DatabaseFamily;
use huxley_integrations::database::{Engine as DbEngine, TlsMode};
use reqwest::header::HeaderMap;
use reqwest::{Method, StatusCode};
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

use super::{PoolKey, Target, scrub, statement_timeout};
use crate::walk::error;
use crate::{Engine, EngineResult};

/// What a `NoSQL` step does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Find,
    Get,
    Insert,
    Update,
    Delete,
}

impl Operation {
    pub(crate) fn of(step_type: &str) -> Option<Self> {
        Some(match step_type {
            "nosql.find" => Self::Find,
            "nosql.get" => Self::Get,
            "nosql.insert" => Self::Insert,
            "nosql.update" => Self::Update,
            "nosql.delete" => Self::Delete,
            _ => return None,
        })
    }

    pub(crate) const fn writes(self) -> bool {
        matches!(self, Self::Insert | Self::Update | Self::Delete)
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Find => "nosql.find",
            Self::Get => "nosql.get",
            Self::Insert => "nosql.insert",
            Self::Update => "nosql.update",
            Self::Delete => "nosql.delete",
        }
    }
}

/// Values kept a while per pooled target and name: access tokens, and
/// what a store said about a collection.
/// Cached values by target and name, with when each expires.
type Entries<T> = HashMap<(PoolKey, String), (T, Instant)>;

pub(crate) struct Cache<T> {
    entries: Arc<Mutex<Entries<T>>>,
}

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            entries: Arc::default(),
        }
    }
}

impl<T> Clone for Cache<T> {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
        }
    }
}

impl<T> std::fmt::Debug for Cache<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cache").finish_non_exhaustive()
    }
}

/// Most entries a cache keeps.
const CACHE_ENTRIES: usize = 256;

impl<T: Clone> Cache<T> {
    pub(crate) fn get(&self, key: &PoolKey, name: &str) -> Option<T> {
        let mut entries = self.entries.lock().ok()?;
        let now = Instant::now();
        entries.retain(|_, (_, until)| *until > now);
        entries
            .get(&(key.clone(), name.to_owned()))
            .map(|(v, _)| v.clone())
    }

    pub(crate) fn remove(&self, key: &PoolKey, name: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(&(key.clone(), name.to_owned()));
        }
    }

    pub(crate) fn put(&self, key: &PoolKey, name: &str, value: T, keep: Duration) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        if entries.len() >= CACHE_ENTRIES {
            let now = Instant::now();
            entries.retain(|_, (_, until)| *until > now);
            if entries.len() >= CACHE_ENTRIES {
                entries.clear();
            }
        }
        entries.insert(
            (key.clone(), name.to_owned()),
            (value, Instant::now() + keep),
        );
    }
}

/// A comparison in a filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cmp {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
    /// The value is a list; the field equals one of them.
    In,
    /// The value is true or false.
    Exists,
}

impl Cmp {
    fn of(op: &str) -> Option<Self> {
        Some(match op {
            "$eq" => Self::Eq,
            "$ne" => Self::Ne,
            "$gt" => Self::Gt,
            "$gte" => Self::Gte,
            "$lt" => Self::Lt,
            "$lte" => Self::Lte,
            "$in" => Self::In,
            "$exists" => Self::Exists,
            _ => return None,
        })
    }

    /// The infix operator, for those that have one.
    pub(crate) const fn infix(self) -> Option<&'static str> {
        match self {
            Self::Eq => Some("="),
            Self::Ne => Some("<>"),
            Self::Gt => Some(">"),
            Self::Gte => Some(">="),
            Self::Lt => Some("<"),
            Self::Lte => Some("<="),
            Self::In | Self::Exists => None,
        }
    }
}

/// One condition of a filter: `path` compared with `value`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cond {
    pub(crate) path: Vec<String>,
    pub(crate) cmp: Cmp,
    pub(crate) value: Json,
}

/// Most values in an `$in`.
const MAX_IN: usize = 100;
/// Most conditions in a filter, and fields in an update.
const MAX_PARTS: usize = 100;

/// A field's path: `a.b` is `b` inside `a`.
pub(crate) fn path_of(field: &str, at: &str) -> Result<Vec<String>, Json> {
    let parts: Vec<String> = field.split('.').map(str::to_owned).collect();
    if field.len() > 1024
        || parts
            .iter()
            .any(|p| p.is_empty() || p.chars().any(|c| c.is_control() || c == '"' || c == '\\'))
    {
        return Err(error(
            "definition",
            format!("{at}: {field:?} isn't a field name"),
        ));
    }
    if parts[0].starts_with('$') {
        return Err(error(
            "definition",
            format!("{at}: {field:?} isn't supported here (only field conditions)"),
        ));
    }
    Ok(parts)
}

/// Reads a portable filter.
pub(crate) fn conditions(filter: Option<&Json>) -> Result<Vec<Cond>, Json> {
    let object = match filter {
        None | Some(Json::Null) => return Ok(Vec::new()),
        Some(Json::Object(o)) => o,
        Some(_) => return Err(error("definition", "with.filter must be an object")),
    };
    let mut out = Vec::new();
    for (field, value) in object {
        let path = path_of(field, "with.filter")?;
        match value {
            // `{"$date": …}` is a value (a date), not an operator.
            Json::Object(ops)
                if ops.keys().any(|k| k.starts_with('$'))
                    && !(ops.len() == 1 && ops.contains_key("$date")) =>
            {
                for (op, operand) in ops {
                    let cmp = Cmp::of(op).ok_or_else(|| {
                        error(
                            "definition",
                            format!(
                                "with.filter.{field}: {op:?} isn't one of $eq, $ne, $gt, $gte, $lt, $lte, $in, $exists"
                            ),
                        )
                    })?;
                    match (cmp, operand) {
                        (Cmp::In, Json::Array(list))
                            if !list.is_empty() && list.len() <= MAX_IN => {}
                        (Cmp::In, _) => {
                            return Err(error(
                                "definition",
                                format!(
                                    "with.filter.{field}.$in is a list of 1 to {MAX_IN} values"
                                ),
                            ));
                        }
                        (Cmp::Exists, Json::Bool(_)) => {}
                        (Cmp::Exists, _) => {
                            return Err(error(
                                "definition",
                                format!("with.filter.{field}.$exists is true or false"),
                            ));
                        }
                        _ => {}
                    }
                    out.push(Cond {
                        path: path.clone(),
                        cmp,
                        value: operand.clone(),
                    });
                }
            }
            _ => out.push(Cond {
                path,
                cmp: Cmp::Eq,
                value: value.clone(),
            }),
        }
    }
    if out.len() > MAX_PARTS {
        return Err(error(
            "definition",
            format!("with.filter: at most {MAX_PARTS} conditions"),
        ));
    }
    Ok(out)
}

/// What an update changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Changes {
    pub(crate) set: Vec<(Vec<String>, Json)>,
    pub(crate) unset: Vec<Vec<String>>,
    /// Numbers to add.
    pub(crate) inc: Vec<(Vec<String>, Json)>,
}

impl Changes {
    pub(crate) fn len(&self) -> usize {
        self.set.len() + self.unset.len() + self.inc.len()
    }
}

/// Reads an update: operators only (a whole replacement isn't one).
pub(crate) fn changes(update: Option<&Json>) -> Result<Changes, Json> {
    let Some(Json::Object(ops)) = update else {
        return Err(error(
            "definition",
            "with.update is an object of update operators, e.g. {\"$set\": {\"status\": \"done\"}}",
        ));
    };
    let mut out = Changes::default();
    for (op, fields) in ops {
        let Json::Object(fields) = fields else {
            return Err(error(
                "definition",
                format!("with.update.{op} must be an object of fields"),
            ));
        };
        for (field, value) in fields {
            let at = format!("with.update.{op}");
            let path = path_of(field, &at)?;
            match op.as_str() {
                "$set" => out.set.push((path, value.clone())),
                "$unset" => out.unset.push(path),
                "$inc" if value.is_number() => out.inc.push((path, value.clone())),
                "$inc" => {
                    return Err(error(
                        "definition",
                        format!("{at}.{field} is a number to add"),
                    ));
                }
                _ => {
                    return Err(error(
                        "definition",
                        format!(
                            "with.update: {op:?} isn't one of $set, $unset, $inc (a whole document can't replace one)"
                        ),
                    ));
                }
            }
        }
    }
    if out.len() == 0 {
        return Err(error("definition", "with.update changes nothing"));
    }
    if out.len() > MAX_PARTS {
        return Err(error(
            "definition",
            format!("with.update: at most {MAX_PARTS} fields"),
        ));
    }
    Ok(out)
}

/// A find's sort: fields, ascending or not.
pub(crate) fn sort_of(with: &Map<String, Json>) -> Result<Vec<(Vec<String>, bool)>, Json> {
    match with.get("sort") {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::Object(fields)) => fields
            .iter()
            .map(|(field, order)| {
                let path = path_of(field, "with.sort")?;
                match order.as_i64() {
                    Some(1) => Ok((path, true)),
                    Some(-1) => Ok((path, false)),
                    _ => Err(error(
                        "definition",
                        format!("with.sort.{field} is 1 (ascending) or -1 (descending)"),
                    )),
                }
            })
            .collect(),
        Some(_) => Err(error("definition", "with.sort must be an object")),
    }
}

/// A projection's fields (top level, included): `{"name": 1}`.
pub(crate) fn projection_of(with: &Map<String, Json>) -> Result<Vec<String>, Json> {
    match with.get("projection") {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::Object(fields)) => fields
            .iter()
            .filter(|(field, _)| field.as_str() != "_id")
            .map(|(field, keep)| {
                let path = path_of(field, "with.projection")?;
                if path.len() != 1 || !(keep.as_i64() == Some(1) || keep.as_bool() == Some(true)) {
                    return Err(error(
                        "definition",
                        format!(
                            "with.projection lists top-level fields to keep, e.g. {{\"{}\": 1}}",
                            path[0]
                        ),
                    ));
                }
                Ok(field.clone())
            })
            .collect(),
        Some(_) => Err(error("definition", "with.projection must be an object")),
    }
}

/// The value at `path` in a document.
pub(crate) fn at_path<'a>(document: &'a Json, path: &[String]) -> Option<&'a Json> {
    path.iter().try_fold(document, |v, p| v.get(p))
}

/// What a step works on, and how much it may take.
pub(crate) struct Ctx<'a> {
    pub(crate) engine: &'a Engine,
    pub(crate) target: &'a Target,
    pub(crate) http: reqwest::Client,
    pub(crate) collection: String,
    pub(crate) with: Map<String, Json>,
    pub(crate) operation: Operation,
    /// Documents a find returns at most (and a filter's update or delete
    /// works on), and bytes of documents.
    pub(crate) max_rows: u64,
    pub(crate) max_bytes: usize,
}

impl Ctx<'_> {
    /// How many documents the step may return: its `limit`, within the
    /// database's.
    pub(crate) fn limit(&self) -> u64 {
        self.with
            .get("limit")
            .and_then(Json::as_u64)
            .map_or(self.max_rows, |n| n.clamp(1, self.max_rows))
    }

    /// Whether an update or delete by filter may touch more than one.
    pub(crate) fn many(&self) -> bool {
        self.with.get("many").and_then(Json::as_bool) == Some(true)
    }

    pub(crate) fn upsert(&self) -> bool {
        self.with.get("upsert").and_then(Json::as_bool) == Some(true)
    }

    /// Fields only some stores have: refused where this one hasn't.
    pub(crate) fn refuse(&self, fields: &[&str], why: &str) -> Result<(), Json> {
        for field in fields {
            if self.with.get(*field).is_some_and(|v| !v.is_null()) {
                return Err(error(
                    "definition",
                    format!(
                        "with.{field} isn't supported on {}: {why}",
                        self.target.profile.engine.label()
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Sends a request and reads its answer, within the size limit.
    pub(crate) async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<(StatusCode, HeaderMap, Vec<u8>), Json> {
        let request = request.build().map_err(|e| self.http_error(&e))?;
        // The resolver checks names; addresses in URLs are checked here.
        // Through an agent (ADR-151), its allowlist checks them instead.
        if super::route::via(self.target)?.is_none() {
            self.engine
                .egress
                .policy
                .check_url(request.url())
                .map_err(|blocked| error("egress", blocked.0))?;
        }
        let mut response = self
            .http
            .execute(request)
            .await
            .map_err(|e| self.http_error(&e))?;
        let status = response.status();
        let headers = response.headers().clone();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| self.http_error(&e))? {
            if body.len() + chunk.len() > self.max_bytes {
                return Err(error(
                    "too_large",
                    format!("the answer is over {} bytes", self.max_bytes),
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok((status, headers, body))
    }

    fn http_error(&self, e: &reqwest::Error) -> Json {
        if let Some(reason) = crate::egress::blocked_reason(e) {
            return error("egress", reason);
        }
        if e.is_timeout() {
            return error("timeout", "the database didn't answer in time");
        }
        let mut text = e.to_string();
        let mut source = std::error::Error::source(e);
        while let Some(s) = source {
            text = format!("{text}: {s}");
            source = s.source();
        }
        error("connection", scrub(&text, self.target))
    }

    /// A failure from an answer that wasn't a success.
    pub(crate) fn failure(&self, status: StatusCode, body: &[u8]) -> Json {
        failure(status, body, self.target)
    }
}

/// A store's error answer as a step's failure: `auth` for sign-in
/// problems, `timeout`, or `database` with the store's `code`.
pub(crate) fn failure(status: StatusCode, body: &[u8], target: &Target) -> Json {
    let parsed: Json = serde_json::from_slice(body).unwrap_or(Json::Null);
    let odata = &parsed["odata.error"];
    let code = parsed["code"]
        .as_str()
        .or_else(|| {
            parsed["__type"]
                .as_str()
                .map(|t| t.rsplit('#').next().unwrap_or(t))
        })
        .or_else(|| odata["code"].as_str())
        .or_else(|| parsed["error"]["code"].as_str())
        .map(str::to_owned);
    let message = parsed["message"]
        .as_str()
        .or_else(|| parsed["Message"].as_str())
        .or_else(|| odata["message"]["value"].as_str())
        .or_else(|| parsed["error"]["message"].as_str())
        .map_or_else(
            || {
                String::from_utf8_lossy(body)
                    .chars()
                    .take(300)
                    .collect::<String>()
            },
            str::to_owned,
        );
    // Cosmos DB puts a request's diagnostics after the first line.
    let message: String = message
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(500)
        .collect();
    let code_text = code.as_deref().unwrap_or_default();
    let auth = matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
        || [
            "UnrecognizedClient",
            "InvalidSignature",
            "AccessDenied",
            "MissingAuthenticationToken",
            "AuthenticationFailed",
            "AuthorizationFailure",
            "IncompleteSignature",
            "ExpiredToken",
        ]
        .iter()
        .any(|c| code_text.contains(c));
    let kind = if auth {
        "auth"
    } else if matches!(
        status,
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT
    ) {
        "timeout"
    } else {
        "database"
    };
    let text = if message.is_empty() {
        format!("the database answered {status}")
    } else {
        format!("{message} ({status})")
    };
    let mut out = error(kind, scrub(&text, target));
    out["code"] = json!(code.unwrap_or_else(|| status.as_u16().to_string()));
    out
}

/// A JSON body, or a `database` failure.
pub(crate) fn json_body(body: &[u8]) -> Result<Json, Json> {
    if body.is_empty() {
        return Ok(Json::Null);
    }
    serde_json::from_slice(body).map_err(|_| error("database", "the database's answer isn't JSON"))
}

/// The HTTP client for a target: its own when the TLS settings differ
/// from the public roots, else a fresh one under the same policy.
async fn client(
    engine: &Engine,
    target: &Target,
    timeout: Duration,
) -> Result<(reqwest::Client, Option<Arc<super::seam::Socks>>), Json> {
    if let Some(route) = super::route::Route::of(target)? {
        return engine
            .routed_http(target, route, timeout)
            .await
            .map(|(c, s)| (c, Some(s)));
    }
    let key = target.pool_key();
    if let Some(client) = engine.databases.http.take(&key) {
        return Ok((client, None));
    }
    engine
        .egress
        .database_client(
            target.profile.tls != TlsMode::Require,
            target.profile.tls_ca.as_deref(),
            // Each request may take the longest time-out; steps time out
            // themselves.
            Duration::from_secs(u64::from(
                huxley_integrations::database::MAX_STATEMENT_TIMEOUT,
            ))
            .max(timeout),
            None,
        )
        .map(|c| (c, None))
        .map_err(|e| error("connection", e))
}

/// Checks the store answers (Test Connection): its kind and account.
pub(crate) async fn ping(engine: &Engine, target: &Target) -> Result<String, Json> {
    if target.profile.engine == DbEngine::Mongodb {
        return Box::pin(super::mongodb::ping(engine, target)).await;
    }
    let timeout = Duration::from_secs(u64::from(target.profile.statement_timeout));
    let (http, socks) = client(engine, target, timeout).await?;
    let ctx = Ctx {
        engine,
        target,
        http: http.clone(),
        collection: String::new(),
        with: Map::new(),
        operation: Operation::Find,
        max_rows: 1,
        max_bytes: engine.egress.max_response_bytes(),
    };
    let run = async {
        match target.profile.engine {
            DbEngine::Cosmos => super::cosmos::ping(&ctx).await,
            DbEngine::Dynamodb => super::dynamodb::ping(&ctx).await,
            DbEngine::AzureTables => super::tables::ping(&ctx).await,
            _ => Err(error("definition", "not a NoSQL database")),
        }
    };
    let result = tokio::time::timeout(timeout, run)
        .await
        .unwrap_or_else(|_| Err(error("timeout", "the database didn't answer in time")));
    match &socks {
        None => engine.databases.http.put(target.pool_key(), http),
        Some(s) => engine.put_routed_http(target, http, s.clone()),
    }
    result.map_err(|f| super::seam::or_route_failure(socks.as_deref(), f))
}

impl Engine {
    /// Runs a `nosql.*` step.
    pub(crate) async fn nosql_step(
        &self,
        run_id: Uuid,
        step_id: &str,
        org_id: Uuid,
        operation: Operation,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let database = input["database"].as_str().unwrap_or_default();
        let with = match &input["with"] {
            Json::Null => Map::new(),
            Json::Object(o) => o.clone(),
            _ => return Ok(Err(error("definition", "with must be an object"))),
        };
        let target = match self
            .database_target(
                Some(run_id),
                Some(step_id),
                org_id,
                DatabaseFamily::Nosql,
                database,
                input["connection"].as_str(),
            )
            .await?
        {
            Ok(target) => target,
            Err(failure) => return Ok(Err(failure)),
        };
        if operation.writes() && target.profile.read_only {
            return Ok(Err(error(
                "read_only",
                format!(
                    "{database:?} is read only: {} can't run on it",
                    operation.name()
                ),
            )));
        }
        let timeout = statement_timeout(&target.profile, input);
        if target.profile.engine == DbEngine::Mongodb {
            return Ok(Box::pin(self.mongodb_step(&target, operation, input, with, timeout)).await);
        }
        let (http, socks) = match client(self, &target, timeout).await {
            Ok(found) => found,
            Err(failure) => return Ok(Err(failure)),
        };
        let ctx = Ctx {
            engine: self,
            target: &target,
            http: http.clone(),
            collection: input["collection"].as_str().unwrap_or_default().to_owned(),
            with,
            operation,
            max_rows: u64::from(target.profile.max_rows),
            max_bytes: self.egress.max_response_bytes(),
        };
        let run = async {
            match target.profile.engine {
                DbEngine::Cosmos => Box::pin(super::cosmos::run(&ctx)).await,
                DbEngine::Dynamodb => Box::pin(super::dynamodb::run(&ctx)).await,
                DbEngine::AzureTables => Box::pin(super::tables::run(&ctx)).await,
                other => Err(error(
                    "definition",
                    format!("{} doesn't run NoSQL steps", other.label()),
                )),
            }
        };
        let result = tokio::time::timeout(timeout, run)
            .await
            .unwrap_or_else(|_| {
                Err(error(
                    "timeout",
                    format!(
                        "{} took longer than {}s",
                        operation.name(),
                        timeout.as_secs()
                    ),
                ))
            });
        match &socks {
            None => self.databases.http.put(target.pool_key(), http),
            Some(s) => self.put_routed_http(&target, http, s.clone()),
        }
        Ok(result.map_err(|f| super::seam::or_route_failure(socks.as_deref(), f)))
    }
}

/// A find's output.
pub(crate) fn found(documents: &[Json], truncated: bool) -> Json {
    json!({ "count": documents.len(), "documents": documents, "truncated": truncated })
}

/// Collects documents within the limits; `true` when one didn't fit.
pub(crate) fn keep(
    documents: &mut Vec<Json>,
    bytes: &mut usize,
    document: Json,
    limit: u64,
    max_bytes: usize,
) -> bool {
    let size = document.to_string().len();
    if documents.len() as u64 >= limit || *bytes + size > max_bytes {
        return true;
    }
    *bytes += size;
    documents.push(document);
    false
}

/// An insert's output: one key, or several.
pub(crate) fn inserted(ids: Vec<Json>, many: bool) -> Json {
    if many {
        json!({ "count": ids.len(), "inserted_ids": ids })
    } else {
        json!({ "inserted_id": ids.into_iter().next().unwrap_or(Json::Null) })
    }
}

/// Requests a store's paged search may make for one step.
pub(crate) const MAX_PAGES: usize = 1000;

/// An HTTP method by name (`MERGE` for Table Storage).
pub(crate) fn method(name: &str) -> Method {
    Method::from_bytes(name.as_bytes()).unwrap_or(Method::GET)
}

/// Percent-encodes text for a URL path segment.
pub(crate) fn segment(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The collection's name, checked for a store: `ok` says which
/// characters it allows.
pub(crate) fn collection(
    ctx: &Ctx<'_>,
    ok: impl Fn(char) -> bool,
    rule: &str,
) -> Result<String, Json> {
    let name = ctx.collection.trim();
    if name.is_empty() || name.len() > 255 || !name.chars().all(ok) {
        return Err(error(
            "definition",
            format!(
                "{name:?} isn't a {} name: {rule}",
                collection_word(ctx.target.profile.engine)
            ),
        ));
    }
    Ok(name.to_owned())
}

const fn collection_word(engine: DbEngine) -> &'static str {
    match engine {
        DbEngine::Cosmos => "container",
        _ => "table",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_are_conditions_on_fields() {
        let conds = conditions(Some(&json!({
            "status": "open",
            "a.b": { "$gte": 2, "$lt": 9 },
            "tags": { "$in": ["x", "y"] },
            "gone": { "$exists": false },
        })))
        .unwrap();
        assert_eq!(conds.len(), 5);
        assert!(
            conds
                .iter()
                .any(|c| c.path == ["a", "b"] && c.cmp == Cmp::Gte)
        );
        // An object without operators is a value to equal.
        let conds = conditions(Some(&json!({ "address": { "city": "Oslo" } }))).unwrap();
        assert_eq!(conds[0].cmp, Cmp::Eq);
        for bad in [
            json!({ "$where": "1" }),
            json!({ "a": { "$regex": "x" } }),
            json!({ "a": { "$in": [] } }),
            json!({ "a": { "$exists": 1 } }),
            json!({ "a\"b": 1 }),
            json!({ "a..b": 1 }),
            json!([1]),
        ] {
            assert!(conditions(Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn updates_are_operators() {
        let c = changes(Some(&json!({
            "$set": { "status": "done", "meta.by": "ops" },
            "$unset": { "draft": "" },
            "$inc": { "visits": 1 },
        })))
        .unwrap();
        assert_eq!((c.set.len(), c.unset.len(), c.inc.len()), (2, 1, 1));
        assert!(changes(Some(&json!({ "status": "done" }))).is_err());
        assert!(changes(Some(&json!({ "$inc": { "n": "1" } }))).is_err());
        assert!(changes(Some(&json!({}))).is_err());
        assert!(changes(None).is_err());
    }

    #[test]
    fn sorts_and_projections_are_simple() {
        let with = json!({ "sort": { "created": -1 }, "projection": { "_id": 0, "name": 1 } });
        let with = with.as_object().unwrap();
        assert_eq!(
            sort_of(with).unwrap(),
            vec![(vec!["created".to_owned()], false)]
        );
        assert_eq!(projection_of(with).unwrap(), vec!["name".to_owned()]);
        let bad = json!({ "projection": { "secret": 0 } });
        assert!(projection_of(bad.as_object().unwrap()).is_err());
    }

    #[test]
    fn store_errors_become_failures() {
        let target = Target {
            connection_id: Uuid::nil(),
            connection_key: "c".into(),
            run_id: None,
            step_id: None,
            for_org: Uuid::nil(),
            profile: huxley_integrations::database::Profile {
                engine: DbEngine::Dynamodb,
                tls: TlsMode::Verify,
                tls_ca: None,
                read_only: false,
                max_rows: 10,
                statement_timeout: 5,
                redis: None,
            },
            url: String::new(),
            at: huxley_integrations::database::Target {
                host: "h".into(),
                port: 443,
                database: None,
                options: Vec::new(),
            },
            username: "AKIA".into(),
            password: zeroize::Zeroizing::new("s3cret".into()),
            settings: json!({}),
            server_identity: false,
        };
        let f = failure(
            StatusCode::BAD_REQUEST,
            br#"{"__type":"com.amazon.coral.service#UnrecognizedClientException","message":"bad s3cret"}"#,
            &target,
        );
        assert_eq!(
            (f["kind"].as_str(), f["code"].as_str()),
            (Some("auth"), Some("UnrecognizedClientException"))
        );
        assert!(!f.to_string().contains("s3cret"));
        let f = failure(
            StatusCode::CONFLICT,
            br#"{"odata.error":{"code":"EntityAlreadyExists","message":{"value":"The specified entity already exists.\nRequestId:1"}}}"#,
            &target,
        );
        assert_eq!(f["kind"], "database");
        assert_eq!(f["code"], "EntityAlreadyExists");
        assert_eq!(
            f["message"],
            "The specified entity already exists. (409 Conflict)"
        );
        let f = failure(StatusCode::NOT_FOUND, b"", &target);
        assert_eq!(f["code"], "404");
    }
}
