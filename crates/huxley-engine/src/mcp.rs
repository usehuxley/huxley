//! The `mcp.call` step and tool lists (ADR-137): a client for MCP servers
//! over Streamable HTTP.
//!
//! - **Which server:** an integration of kind MCP server (`source_format:
//!   mcp`) with the step's `server` key, nearest the run's organization;
//!   the connection as for `integration.action` (named, a pack's alias,
//!   or the nearest usable one). The connection's URL is the endpoint.
//! - **Sessions are reused** (ADR-141): `initialize` and
//!   `notifications/initialized` once, then calls on the session while it
//!   lasts. A session is only ever reused for the same connection, the
//!   same organization, the same endpoint and the same credentials, by one
//!   call at a time; see [`SessionPool`].
//! - **Answers** are a JSON body or an event stream; in a stream, events
//!   are read until the response with the request's id.
//! - **Egress:** every request goes through the engine's egress client and
//!   policy, as `http.request` does, with its response size limit.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::connections::{self, ConnectionStatus, ResolvedAuth};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

use crate::egress::Egress;
use crate::walk::error;
use crate::{Engine, EngineResult};

/// The protocol version this client asks for.
pub(crate) const PROTOCOL_VERSION: &str = "2025-06-18";

/// Versions a server may answer with that this client can work with.
const KNOWN_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How long listing a server's tools may take, all pages included.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);

/// Pages of `tools/list` followed at most.
const MAX_TOOL_PAGES: usize = 20;

/// Longest text kept in a failure, for diagnosis.
const ERROR_TEXT_CHARS: usize = 2000;

const SESSION_HEADER: &str = "mcp-session-id";
const VERSION_HEADER: &str = "mcp-protocol-version";

/// Where and how to call a server: its endpoint and the connection's
/// credentials as headers (and query parameters, for an API key there).
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub(crate) url: reqwest::Url,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) connection_id: Uuid,
    /// The connection's organization.
    pub(crate) org_id: Uuid,
    /// The organization the call is made for (a run's): sessions are
    /// never shared between organizations, even through a shared
    /// connection.
    pub(crate) for_org: Uuid,
    /// A GraphQL API's: send automatic persisted queries (sc-375).
    pub(crate) persisted_queries: bool,
    /// A GraphQL API connection's route through a Huxley Agent (ADR-162).
    pub(crate) via: Option<huxley_integrations::database::Via>,
    /// It may go through its route over `http`/`ws` (its opt-out).
    pub(crate) allow_http: bool,
    /// A GraphQL API connection's own CA bundle (PEM), and whether it's
    /// the only one trusted (sc-418).
    pub(crate) tls_ca: Option<(String, bool)>,
}

/// How long an unused session is kept.
const SESSION_IDLE: Duration = Duration::from_mins(5);
/// Idle sessions kept per key, and in all.
const SESSIONS_PER_KEY: usize = 4;
const SESSIONS_IN_ALL: usize = 256;

/// What a reusable session belongs to. Two calls share a session only
/// when all of this is the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SessionKey {
    connection_id: Uuid,
    for_org: Uuid,
    url: String,
    /// SHA-256 of the credentials sent: a refreshed token starts anew.
    credentials: [u8; 32],
}

impl SessionKey {
    fn of(endpoint: &Endpoint) -> Self {
        use sha2::Digest as _;
        let mut headers = endpoint.headers.clone();
        headers.sort();
        let mut hash = sha2::Sha256::new();
        for (name, value) in &headers {
            hash.update(name.to_ascii_lowercase().as_bytes());
            hash.update([0]);
            hash.update(value.as_bytes());
            hash.update([0]);
        }
        Self {
            connection_id: endpoint.connection_id,
            for_org: endpoint.for_org,
            url: endpoint.url.as_str().to_owned(),
            credentials: hash.finalize().into(),
        }
    }
}

/// A session not in use.
struct Idle {
    id: String,
    protocol: Option<String>,
    server_info: Json,
    capabilities: Json,
    next_id: u64,
    since: Instant,
    /// For ending it when it's dropped from the pool.
    endpoint: Endpoint,
}

/// Open sessions not in use, by what they belong to (ADR-141). Each is
/// taken out while a call uses it and put back after, so a session is
/// used by one call at a time. In memory: each process has its own.
#[derive(Clone, Default)]
pub(crate) struct SessionPool {
    idle: Arc<Mutex<HashMap<SessionKey, Vec<Idle>>>>,
}

impl std::fmt::Debug for SessionPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count: usize = self
            .idle
            .lock()
            .map_or_default(|idle| idle.values().map(Vec::len).sum());
        f.debug_struct("SessionPool").field("idle", &count).finish()
    }
}

impl SessionPool {
    /// The most recently used idle session for `key`, if one is still
    /// fresh; ends the stale ones.
    fn take(&self, egress: &Egress, key: &SessionKey) -> Option<Idle> {
        let mut stale = Vec::new();
        let found = {
            let mut idle = self.idle.lock().ok()?;
            for list in idle.values_mut() {
                let (keep, old): (Vec<_>, Vec<_>) = list
                    .drain(..)
                    .partition(|s| s.since.elapsed() < SESSION_IDLE);
                *list = keep;
                stale.extend(old);
            }
            idle.retain(|_, list| !list.is_empty());
            let found = idle.get_mut(key).and_then(Vec::pop);
            if idle.get(key).is_some_and(Vec::is_empty) {
                idle.remove(key);
            }
            found
        };
        end_all(egress, stale);
        found
    }

    /// Keeps a session for the next call, within the limits (the oldest
    /// go first).
    fn put(&self, egress: &Egress, key: SessionKey, session: Idle) {
        let mut dropped = Vec::new();
        if let Ok(mut idle) = self.idle.lock() {
            let list = idle.entry(key).or_default();
            list.push(session);
            if list.len() > SESSIONS_PER_KEY {
                dropped.push(list.remove(0));
            }
            let mut count: usize = idle.values().map(Vec::len).sum();
            while count > SESSIONS_IN_ALL {
                let oldest = idle
                    .iter()
                    .filter_map(|(k, list)| list.first().map(|s| (k.clone(), s.since)))
                    .min_by_key(|(_, since)| *since)
                    .map(|(k, _)| k);
                let Some(k) = oldest else { break };
                if let Some(list) = idle.get_mut(&k) {
                    dropped.push(list.remove(0));
                    if list.is_empty() {
                        idle.remove(&k);
                    }
                }
                count -= 1;
            }
        }
        end_all(egress, dropped);
    }

    /// Idle sessions, all keys (for tests).
    #[cfg(test)]
    fn len(&self) -> usize {
        self.idle
            .lock()
            .map_or_default(|idle| idle.values().map(Vec::len).sum())
    }
}

/// Ends sessions dropped from the pool, in the background: errors don't
/// matter, the server expires them anyway.
fn end_all(egress: &Egress, sessions: Vec<Idle>) {
    for idle in sessions {
        let egress = egress.clone();
        tokio::spawn(async move {
            let endpoint = idle.endpoint.clone();
            Session::resume(&egress, &endpoint, idle).close().await;
        });
    }
}

/// An open session with a server.
struct Session<'a> {
    egress: &'a Egress,
    endpoint: &'a Endpoint,
    id: Option<String>,
    protocol: Option<String>,
    server_info: Json,
    /// What the server said it offers (`tools`, `resources`, `prompts`).
    capabilities: Json,
    next_id: u64,
    /// Taken from the pool rather than opened for this call: a `404` then
    /// means the server forgot it, and it's opened again.
    resumed: bool,
    /// Failed in a way that may have left it unusable: not put back.
    broken: bool,
}

impl<'a> Session<'a> {
    /// Initializes a session.
    async fn open(egress: &'a Egress, endpoint: &'a Endpoint) -> Result<Self, Json> {
        let mut session = Self {
            egress,
            endpoint,
            id: None,
            protocol: None,
            server_info: Json::Null,
            capabilities: Json::Null,
            next_id: 0,
            resumed: false,
            broken: false,
        };
        match session.initialize().await {
            Ok(()) => Ok(session),
            Err(failure) => {
                session.close().await;
                Err(failure)
            }
        }
    }

    /// A session from the pool.
    fn resume(egress: &'a Egress, endpoint: &'a Endpoint, idle: Idle) -> Self {
        Self {
            egress,
            endpoint,
            id: Some(idle.id),
            protocol: idle.protocol,
            server_info: idle.server_info,
            capabilities: idle.capabilities,
            next_id: idle.next_id,
            resumed: true,
            broken: false,
        }
    }

    /// A pooled session for `endpoint` if there is one, else a new one.
    async fn checkout(
        pool: &SessionPool,
        egress: &'a Egress,
        endpoint: &'a Endpoint,
    ) -> Result<Self, Json> {
        match pool.take(egress, &SessionKey::of(endpoint)) {
            Some(idle) => Ok(Self::resume(egress, endpoint, idle)),
            None => Self::open(egress, endpoint).await,
        }
    }

    /// Puts the session back for the next call, or ends it: when the
    /// server keeps no sessions there's nothing to reuse, and a broken
    /// one isn't trusted again.
    async fn checkin(self, pool: &SessionPool) {
        if self.broken || self.id.is_none() {
            self.close().await;
            return;
        }
        let key = SessionKey::of(self.endpoint);
        let idle = Idle {
            id: self.id.unwrap_or_default(),
            protocol: self.protocol,
            server_info: self.server_info,
            capabilities: self.capabilities,
            next_id: self.next_id,
            since: Instant::now(),
            endpoint: self.endpoint.clone(),
        };
        pool.put(self.egress, key, idle);
    }

    /// `initialize` and `notifications/initialized`, for a new session.
    async fn initialize(&mut self) -> Result<(), Json> {
        self.id = None;
        self.protocol = None;
        let result = self
            .send(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "huxley", "version": env!("CARGO_PKG_VERSION") },
                }),
            )
            .await?;
        let version = result["protocolVersion"].as_str().unwrap_or_default();
        if !KNOWN_VERSIONS.contains(&version) {
            self.broken = true;
            return Err(error(
                "mcp",
                format!("the server speaks MCP version {version:?}, which Huxley doesn't"),
            ));
        }
        self.protocol = Some(version.to_owned());
        self.server_info = result["serverInfo"].clone();
        self.capabilities = result["capabilities"].clone();
        self.notify("notifications/initialized", json!({})).await
    }

    fn headers(&self) -> Result<HeaderMap, Json> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        for (name, value) in &self.endpoint.headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| error("connection", format!("{name:?} isn't a header name")))?;
            let value = HeaderValue::from_str(value)
                .map_err(|_| error("connection", "a credential isn't valid in a header"))?;
            headers.insert(name, value);
        }
        if let Some(id) = &self.id
            && let Ok(value) = HeaderValue::from_str(id)
        {
            headers.insert(SESSION_HEADER, value);
        }
        if let Some(version) = &self.protocol
            && let Ok(value) = HeaderValue::from_str(version)
        {
            headers.insert(VERSION_HEADER, value);
        }
        Ok(headers)
    }

    async fn post(&mut self, message: &Json) -> Result<reqwest::Response, Json> {
        self.egress
            .policy
            .check_url(&self.endpoint.url)
            .map_err(|b| error("egress", b.0))?;
        let response = self
            .egress
            .client
            .post(self.endpoint.url.clone())
            .headers(self.headers()?)
            .body(message.to_string())
            .send()
            .await
            .map_err(crate::http::classify)?;
        if self.id.is_none()
            && let Some(id) = response
                .headers()
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
        {
            self.id = Some(id.to_owned());
        }
        let status = response.status().as_u16();
        if status >= 400 {
            let body = read_text(response, self.egress.max_response_bytes())
                .await
                .unwrap_or_default();
            let mut failure = error("http", format!("the MCP server responded {status}"));
            failure["status"] = json!(status);
            if !body.is_empty() {
                failure["body"] = json!(clip(&body));
            }
            return Err(failure);
        }
        Ok(response)
    }

    /// Sends a request; `Ok` holds its `result`. On a reused session the
    /// server has forgotten (`404`), opens a new one and sends it again,
    /// once: the server didn't act on it.
    async fn request(&mut self, method: &str, params: Json) -> Result<Json, Json> {
        let mut result = self.send(method, params.clone()).await;
        if self.resumed
            && let Err(failure) = &result
            && failure["status"] == 404
        {
            self.resumed = false;
            self.broken = false;
            self.initialize().await?;
            result = self.send(method, params).await;
        }
        result
    }

    /// Sends a request once.
    async fn send(&mut self, method: &str, params: Json) -> Result<Json, Json> {
        let result = self.exchange(method, params).await;
        // A JSON-RPC error is an answer; anything else may have left the
        // session in a state not worth trusting again.
        if let Err(failure) = &result
            && failure.get("code").is_none()
        {
            self.broken = true;
        }
        result
    }

    async fn exchange(&mut self, method: &str, params: Json) -> Result<Json, Json> {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let response = self.post(&message).await?;
        let limit = self.egress.max_response_bytes();
        let answer = read_answer(response, id, limit).await?;
        if let Some(e) = answer.get("error").filter(|e| !e.is_null()) {
            let mut failure = error(
                "mcp",
                format!(
                    "the MCP server returned an error: {}",
                    e["message"].as_str().unwrap_or("no message")
                ),
            );
            failure["code"] = e["code"].clone();
            if let Some(data) = e.get("data") {
                failure["data"] = data.clone();
            }
            return Err(failure);
        }
        match answer.get("result") {
            Some(result) if result.is_object() => Ok(result.clone()),
            _ => Err(error(
                "mcp",
                "the MCP server's answer has no result: is the URL an MCP endpoint?",
            )),
        }
    }

    /// Sends a notification (no answer expected).
    async fn notify(&mut self, method: &str, params: Json) -> Result<(), Json> {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        let sent = self.post(&message).await.map(drop);
        if sent.is_err() {
            self.broken = true;
        }
        sent
    }

    /// Ends the session, if the server keeps them. Errors don't matter.
    async fn close(self) {
        if self.id.is_none() || self.egress.policy.check_url(&self.endpoint.url).is_err() {
            return;
        }
        if let Ok(headers) = self.headers() {
            let _ = self
                .egress
                .client
                .delete(self.endpoint.url.clone())
                .headers(headers)
                .timeout(Duration::from_secs(5))
                .send()
                .await;
        }
    }
}

fn clip(text: &str) -> String {
    text.chars().take(ERROR_TEXT_CHARS).collect()
}

/// Reads a body as text, within `limit` bytes.
async fn read_text(mut response: reqwest::Response, limit: usize) -> Result<String, Json> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(crate::http::classify)? {
        if bytes.len() + chunk.len() > limit {
            return Err(error(
                "limit",
                format!("the MCP server's answer is larger than {limit} bytes"),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The JSON-RPC response with `id`, from a JSON body (an object or a
/// batch) or an event stream.
async fn read_answer(mut response: reqwest::Response, id: u64, limit: usize) -> Result<Json, Json> {
    let is_stream = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.starts_with("text/event-stream"));
    if !is_stream {
        let text = read_text(response, limit).await?;
        let value: Json = serde_json::from_str(&text).map_err(|_| {
            error(
                "mcp",
                "the server's answer isn't JSON: is the URL an MCP endpoint?",
            )
        })?;
        return find_response(&value, id).ok_or_else(|| {
            error(
                "mcp",
                "the server's answer has no response to the request: is the URL an MCP endpoint?",
            )
        });
    }
    let mut events = EventStream::default();
    let mut read = 0;
    while let Some(chunk) = response.chunk().await.map_err(crate::http::classify)? {
        read += chunk.len();
        if read > limit {
            return Err(error(
                "limit",
                format!("the MCP server's answer is larger than {limit} bytes"),
            ));
        }
        for data in events.push(&chunk) {
            if let Ok(value) = serde_json::from_str::<Json>(&data)
                && let Some(found) = find_response(&value, id)
            {
                return Ok(found);
            }
        }
    }
    for data in events.finish() {
        if let Ok(value) = serde_json::from_str::<Json>(&data)
            && let Some(found) = find_response(&value, id)
        {
            return Ok(found);
        }
    }
    Err(error(
        "mcp",
        "the server's event stream ended without a response to the request",
    ))
}

/// The response to `id` in a message or batch: one with that id and a
/// `result` or `error` (not a request from the server).
fn find_response(value: &Json, id: u64) -> Option<Json> {
    let matches = |m: &Json| {
        m["id"].as_u64() == Some(id)
            && m.get("method").is_none()
            && (m.get("result").is_some() || m.get("error").is_some())
    };
    match value {
        Json::Array(items) => items.iter().find(|m| matches(m)).cloned(),
        other if matches(other) => Some(other.clone()),
        _ => None,
    }
}

/// Splits server-sent events into their `data`, as bytes arrive.
#[derive(Default)]
struct EventStream {
    buffer: String,
    data: Vec<String>,
}

impl EventStream {
    /// The data of every event completed by `chunk`.
    fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buffer.push_str(&String::from_utf8_lossy(chunk));
        let mut done = Vec::new();
        while let Some(end) = self.buffer.find('\n') {
            let line: String = self.buffer.drain(..=end).collect();
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if !self.data.is_empty() {
                    done.push(self.data.join("\n"));
                    self.data.clear();
                }
            } else if let Some(value) = line.strip_prefix("data:") {
                self.data
                    .push(value.strip_prefix(' ').unwrap_or(value).to_owned());
            }
            // `event:`, `id:`, `retry:` and comments don't matter here.
        }
        done
    }

    /// An event the stream ended in the middle of.
    fn finish(mut self) -> Vec<String> {
        let rest = std::mem::take(&mut self.buffer);
        let mut done = self.push(format!("{rest}\n\n").as_bytes());
        if !self.data.is_empty() {
            done.push(self.data.join("\n"));
        }
        done
    }
}

/// The step's output from a `tools/call` result, or its failure when the
/// result is an error.
pub(crate) fn interpret(result: &Json) -> Result<Json, Json> {
    let content = match &result["content"] {
        Json::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let text = content
        .iter()
        .filter(|c| c["type"] == "text")
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let structured = result
        .get("structuredContent")
        .cloned()
        .unwrap_or(Json::Null);
    if result["isError"] == json!(true) {
        let message = if text.is_empty() {
            "the tool returned an error".to_owned()
        } else {
            format!("the tool returned an error: {}", clip(&text))
        };
        let mut failure = error("tool", message);
        failure["content"] = Json::Array(content);
        failure["text"] = json!(text);
        if !structured.is_null() {
            failure["structured"] = structured;
        }
        return Err(failure);
    }
    Ok(json!({ "content": content, "structured": structured, "text": text }))
}

/// The step's output from a `resources/read` result: `{contents, text}`.
pub(crate) fn interpret_resource(result: &Json) -> Json {
    let contents = match &result["contents"] {
        Json::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let text = contents
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    json!({ "contents": contents, "text": text })
}

/// The step's output from a `prompts/get` result: `{description,
/// messages, text}`.
pub(crate) fn interpret_prompt(result: &Json) -> Json {
    let messages = match &result["messages"] {
        Json::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let text = messages
        .iter()
        .filter(|m| m["content"]["type"] == "text")
        .filter_map(|m| m["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    json!({
        "description": result.get("description").cloned().unwrap_or(Json::Null),
        "messages": messages,
        "text": text,
    })
}

/// A prompt's arguments: MCP takes text, so other values are sent as
/// JSON text (and nulls left out).
fn prompt_arguments(arguments: &Map<String, Json>) -> Json {
    let text: Map<String, Json> = arguments
        .iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| {
            let value = match v {
                Json::String(s) => s.clone(),
                other => other.to_string(),
            };
            (k.clone(), Json::String(value))
        })
        .collect();
    Json::Object(text)
}

/// What an `mcp.call` step asks for.
pub(crate) enum Ask<'a> {
    Tool(&'a str),
    Resource(&'a str),
    Prompt(&'a str),
}

/// Sends one request on a pooled session (ADR-141).
async fn ask(
    pool: &SessionPool,
    egress: &Egress,
    endpoint: &Endpoint,
    method: &str,
    params: Json,
) -> Result<Json, Json> {
    let mut session = Session::checkout(pool, egress, endpoint).await?;
    let result = session.request(method, params).await;
    session.checkin(pool).await;
    result
}

/// Reads a resource. `Ok` holds `{contents, text}`.
pub(crate) async fn read_resource(
    pool: &SessionPool,
    egress: &Egress,
    endpoint: &Endpoint,
    uri: &str,
) -> Result<Json, Json> {
    let result = ask(
        pool,
        egress,
        endpoint,
        "resources/read",
        json!({ "uri": uri }),
    )
    .await?;
    Ok(interpret_resource(&result))
}

/// Gets a prompt. `Ok` holds `{description, messages, text}`.
pub(crate) async fn get_prompt(
    pool: &SessionPool,
    egress: &Egress,
    endpoint: &Endpoint,
    name: &str,
    arguments: &Map<String, Json>,
) -> Result<Json, Json> {
    let params = json!({ "name": name, "arguments": prompt_arguments(arguments) });
    let result = ask(pool, egress, endpoint, "prompts/get", params).await?;
    Ok(interpret_prompt(&result))
}

/// Calls a tool. `Ok` holds `{content, structured, text}`.
pub(crate) async fn call_tool(
    pool: &SessionPool,
    egress: &Egress,
    endpoint: &Endpoint,
    tool: &str,
    arguments: Json,
) -> Result<Json, Json> {
    let params = json!({ "name": tool, "arguments": arguments });
    interpret(&ask(pool, egress, endpoint, "tools/call", params).await?)
}

/// What a server lists: its tools, resources, resource templates and
/// prompts, `serverInfo` and protocol version.
pub(crate) struct ToolList {
    pub(crate) tools: Vec<Json>,
    pub(crate) resources: Vec<Json>,
    pub(crate) resource_templates: Vec<Json>,
    pub(crate) prompts: Vec<Json>,
    pub(crate) server_info: Json,
    pub(crate) protocol: Option<String>,
}

/// Every page of a `*/list` method, following `nextCursor`.
async fn list_all(
    session: &mut Session<'_>,
    method: &str,
    field: &str,
    entry: fn(&Json) -> Option<Json>,
) -> Result<Vec<Json>, Json> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_TOOL_PAGES {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let page = session.request(method, params).await?;
        if let Json::Array(found) = &page[field] {
            items.extend(found.iter().filter_map(entry));
        }
        cursor = page["nextCursor"]
            .as_str()
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    Ok(items)
}

/// Lists a server's tools, and its resources, resource templates and
/// prompts when it says it has them (a failure listing those leaves them
/// empty: tools are what most servers offer).
pub(crate) async fn list_tools(
    pool: &SessionPool,
    egress: &Egress,
    endpoint: &Endpoint,
) -> Result<ToolList, Json> {
    let mut session = Session::checkout(pool, egress, endpoint).await?;
    let tools = list_all(&mut session, "tools/list", "tools", tool_entry).await;
    let offers = |what: &str| session.capabilities.get(what).is_some_and(Json::is_object);
    let (has_resources, has_prompts) = (offers("resources"), offers("prompts"));
    let mut list = ToolList {
        tools: Vec::new(),
        resources: Vec::new(),
        resource_templates: Vec::new(),
        prompts: Vec::new(),
        server_info: session.server_info.clone(),
        protocol: session.protocol.clone(),
    };
    let outcome = match tools {
        Ok(tools) => {
            list.tools = tools;
            if has_resources {
                list.resources =
                    list_all(&mut session, "resources/list", "resources", resource_entry)
                        .await
                        .unwrap_or_default();
                list.resource_templates = list_all(
                    &mut session,
                    "resources/templates/list",
                    "resourceTemplates",
                    template_entry,
                )
                .await
                .unwrap_or_default();
            }
            if has_prompts {
                list.prompts = list_all(&mut session, "prompts/list", "prompts", prompt_entry)
                    .await
                    .unwrap_or_default();
            }
            Ok(())
        }
        Err(failure) => Err(failure),
    };
    session.checkin(pool).await;
    outcome.map(|()| list)
}

/// An entry with `key` and the listed `fields`, when `key` is there.
fn entry(item: &Json, key: &str, fields: &[&str]) -> Option<Json> {
    let value = item[key].as_str().filter(|n| !n.is_empty())?;
    let mut entry = Map::new();
    entry.insert(key.into(), json!(value));
    for field in fields {
        if let Some(value) = item.get(*field).filter(|v| !v.is_null()) {
            entry.insert((*field).into(), value.clone());
        }
    }
    Some(Json::Object(entry))
}

fn resource_entry(item: &Json) -> Option<Json> {
    entry(item, "uri", &["name", "title", "description", "mimeType"])
}

fn template_entry(item: &Json) -> Option<Json> {
    entry(
        item,
        "uriTemplate",
        &["name", "title", "description", "mimeType"],
    )
}

fn prompt_entry(item: &Json) -> Option<Json> {
    entry(item, "name", &["title", "description", "arguments"])
}

/// A tool as kept: the fields people and the editor use.
fn tool_entry(tool: &Json) -> Option<Json> {
    entry(
        tool,
        "name",
        &[
            "title",
            "description",
            "inputSchema",
            "outputSchema",
            "annotations",
        ],
    )
}

/// An MCP server's tools through a connection, as cached.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct McpTools {
    /// The connection they were listed through.
    pub connection_id: Uuid,
    pub connection_key: String,
    /// Each tool: `name`, and `title`, `description`, `inputSchema`,
    /// `outputSchema` and `annotations` when the server gives them.
    #[schema(value_type = Vec<Object>)]
    pub tools: Vec<Json>,
    /// Its resources: `uri`, and `name`, `title`, `description` and
    /// `mimeType` when given (ADR-141).
    #[schema(value_type = Vec<Object>)]
    pub resources: Vec<Json>,
    /// Its resource templates: `uriTemplate` and the same.
    #[schema(value_type = Vec<Object>)]
    pub resource_templates: Vec<Json>,
    /// Its prompts: `name`, and `title`, `description` and `arguments`
    /// (`name`, `description`, `required`).
    #[schema(value_type = Vec<Object>)]
    pub prompts: Vec<Json>,
    /// The server's `serverInfo` (`name`, `version`).
    #[schema(value_type = Object)]
    pub server_info: Json,
    pub protocol_version: Option<String>,
    /// When they were listed; none when they never were (and weren't
    /// fetched now).
    #[serde(with = "time::serde::rfc3339::option")]
    pub fetched_at: Option<time::OffsetDateTime>,
}

/// A cached list: tools, resources, templates, prompts, `serverInfo`,
/// protocol version, when.
type CachedRow = (
    Json,
    Json,
    Json,
    Json,
    Json,
    Option<String>,
    time::OffsetDateTime,
);

/// When [`Engine::mcp_tools`] asks the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolsFetch {
    /// Only the cached list (empty if there's none).
    Never,
    /// When nothing is cached yet.
    IfMissing,
    /// Always (Refresh).
    Always,
}

/// The endpoint for a resolved connection: its URL, with its credentials
/// as headers (or query parameters, for an API key there).
fn endpoint(
    resolved: &connections::Resolved,
    token: Option<&str>,
    connection_id: Uuid,
    org_id: Uuid,
    for_org: Uuid,
) -> Result<Endpoint, Json> {
    let mut headers = Map::new();
    let mut query = Map::new();
    let mut cookies = Vec::new();
    crate::action::credentials(
        &resolved.auth,
        token,
        &mut headers,
        &mut query,
        &mut cookies,
    );
    let Ok(mut url) = reqwest::Url::parse(&resolved.base_url) else {
        return Err(error(
            "connection",
            format!("{:?} isn't a URL", resolved.base_url),
        ));
    };
    if !query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (name, value) in &query {
            pairs.append_pair(name, value.as_str().unwrap_or_default());
        }
    }
    let mut list: Vec<(String, String)> = headers
        .into_iter()
        .map(|(k, v)| (k, v.as_str().unwrap_or_default().to_owned()))
        .collect();
    list.extend(resolved.headers.iter().cloned());
    if !cookies.is_empty() {
        list.push(("Cookie".into(), cookies.join("; ")));
    }
    Ok(Endpoint {
        url,
        headers: list,
        connection_id,
        org_id,
        for_org,
        persisted_queries: false,
        via: None,
        allow_http: false,
        tls_ca: None,
    })
}

/// A connection's route through a Huxley Agent (ADR-162), and whether it
/// may take it over `http`: GraphQL APIs only, and never ignored (the URL
/// then names a server on the client's network, and the credentials must
/// go there through the tunnel).
fn route_of(
    settings: &Map<String, Json>,
    kind: EndpointKind,
    key: &str,
) -> Result<(Option<huxley_integrations::database::Via>, bool), Json> {
    let settings = Json::Object(settings.clone());
    let via = huxley_integrations::database::Via::from_settings(&settings)
        .map_err(|m| error("definition", format!("via: {m}")))?;
    if via.is_some() && kind != EndpointKind::Graphql {
        return Err(error(
            "definition",
            format!(
                "connection {key:?} goes through a Huxley Agent, which only database and GraphQL API connections can"
            ),
        ));
    }
    Ok((
        via,
        huxley_integrations::graphql::http_over_tunnel_allowed(&settings),
    ))
}

/// What an [`Endpoint`] is for: the integration kind it must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndpointKind {
    Mcp,
    Graphql,
}

impl EndpointKind {
    fn source_format(self) -> &'static str {
        match self {
            Self::Mcp => huxley_integrations::mcp::SOURCE_FORMAT,
            Self::Graphql => huxley_integrations::graphql::SOURCE_FORMAT,
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Self::Mcp => "MCP server",
            Self::Graphql => "GraphQL API",
        }
    }

    fn wrong_kind(self, key: &str) -> String {
        match self {
            Self::Mcp => format!(
                "{key:?} is an API, not an MCP server: call its actions with integration.action"
            ),
            Self::Graphql => format!(
                "{key:?} isn't a GraphQL API: add one under Integrations (Add a GraphQL API), \
                 or give the step a url"
            ),
        }
    }
}

impl Engine {
    /// The endpoint `server` (an MCP server's integration key) and
    /// `connection` mean from `org_id`, for a run (`run_id`, its pinned
    /// version and workflow) or not; `workflow_id` (a poll's) resolves a
    /// pack's connection aliases without a run.
    pub(crate) async fn mcp_endpoint(
        &self,
        run_id: Option<Uuid>,
        workflow_id: Option<Uuid>,
        org_id: Uuid,
        server: &str,
        connection: Option<&str>,
    ) -> EngineResult<Result<Endpoint, Json>> {
        self.integration_endpoint(
            run_id,
            workflow_id,
            org_id,
            server,
            connection,
            EndpointKind::Mcp,
        )
        .await
    }

    /// The endpoint `key` (an MCP server's or a GraphQL API's integration
    /// key, as `kind` says) and `connection` mean from `org_id`: its URL
    /// and the connection's credentials, as headers (and query
    /// parameters, in the URL).
    #[allow(clippy::too_many_lines)] // the integration, its connection, sign-in and route
    pub(crate) async fn integration_endpoint(
        &self,
        run_id: Option<Uuid>,
        workflow_id: Option<Uuid>,
        org_id: Uuid,
        server: &str,
        connection: Option<&str>,
        kind: EndpointKind,
    ) -> EngineResult<Result<Endpoint, Json>> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let found = match run_id {
            Some(run_id) => crate::action::pinned(&mut tx, run_id, org_id, server).await?,
            None => crate::action::find_integration(&mut tx, org_id, server).await?,
        };
        let Some((integration_id, version)) = found else {
            tx.commit().await?;
            return Ok(Err(error(
                "definition",
                format!("no {} {server:?} here or above", kind.noun()),
            )));
        };
        let (source_format, persisted_queries): (String, bool) = sqlx::query_as(
            "SELECT source_format, \
                    coalesce((definition -> 'graphql' ->> 'persistedQueries')::boolean, false) \
               FROM integration_versions \
              WHERE integration_id = $1 AND version = $2",
        )
        .bind(integration_id)
        .bind(version)
        .fetch_one(&mut *tx)
        .await?;
        if source_format != kind.source_format() {
            tx.commit().await?;
            return Ok(Err(error("definition", kind.wrong_kind(server))));
        }
        let workflow_id = match workflow_id {
            Some(id) => Some(id),
            None => crate::action::workflow_of(&mut tx, run_id, &Json::Null).await?,
        };
        let connection_id = match crate::action::named_connection(
            &mut tx,
            org_id,
            workflow_id,
            server,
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
        tx.commit().await?;
        if view.status == ConnectionStatus::NeedsAuth {
            return Ok(Err(error(
                "auth",
                format!(
                    "connection {:?} needs someone to sign it in{}",
                    view.key,
                    view.status_message.map_or_default(|m| format!(" ({m})"))
                ),
            )));
        }
        let token = match &resolved.auth {
            ResolvedAuth::OAuth2ClientCredentials { .. }
            | ResolvedAuth::OAuth2AuthorizationCode { .. }
            | ResolvedAuth::TokenExchange { .. } => {
                match self.connection_token_for(connection_id, Some(org_id)).await {
                    Ok(token) => token,
                    Err(e) => return Ok(Err(crate::oauth::token_error(&e))),
                }
            }
            _ => None,
        };
        let (via, allow_http) = match route_of(&resolved.settings, kind, &view.key) {
            Ok(route) => route,
            Err(failure) => return Ok(Err(failure)),
        };
        Ok(endpoint(
            &resolved,
            token.as_deref(),
            connection_id,
            view.org_id,
            org_id,
        )
        .map(|endpoint| Endpoint {
            persisted_queries: kind == EndpointKind::Graphql && persisted_queries,
            via,
            allow_http,
            tls_ca: if kind == EndpointKind::Graphql {
                huxley_integrations::graphql::tls_ca(&Json::Object(resolved.settings.clone()))
            } else {
                None
            },
            ..endpoint
        }))
    }

    /// Runs an `mcp.call` step: `Ok` holds `{content, structured, text}`
    /// for a tool, `{contents, text}` for a resource, `{description,
    /// messages, text}` for a prompt.
    pub(crate) async fn call_mcp(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let server = input["server"].as_str().unwrap_or_default();
        let wanted = if let Some(tool) = input["tool"].as_str() {
            Ask::Tool(tool)
        } else if let Some(uri) = input["resource"].as_str() {
            Ask::Resource(uri)
        } else if let Some(prompt) = input["prompt"].as_str() {
            Ask::Prompt(prompt)
        } else {
            return Ok(Err(error(
                "definition",
                "give the step a tool, a resource or a prompt",
            )));
        };
        let arguments = match &input["with"] {
            Json::Null => Map::new(),
            Json::Object(map) => map.clone(),
            _ => {
                return Ok(Err(error(
                    "definition",
                    "the arguments (with) must be an object",
                )));
            }
        };
        if let Ask::Resource(uri) = wanted
            && uri.trim().is_empty()
        {
            return Ok(Err(error("definition", "the resource's URI is empty")));
        }
        let endpoint = match self
            .mcp_endpoint(
                Some(run_id),
                None,
                org_id,
                server,
                input["connection"].as_str(),
            )
            .await?
        {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        self.touch_connection(endpoint.connection_id).await?;
        let (pool, egress) = (&self.mcp_sessions, &self.egress);
        Ok(match wanted {
            Ask::Tool(tool) => {
                call_tool(pool, egress, &endpoint, tool, Json::Object(arguments)).await
            }
            Ask::Resource(uri) => read_resource(pool, egress, &endpoint, uri.trim()).await,
            Ask::Prompt(name) => get_prompt(pool, egress, &endpoint, name, &arguments).await,
        })
    }

    /// Reads an MCP resource for a poll trigger (sc-307): `server` and
    /// `connection` as an `mcp.call` step in `workflow_id` would use them
    /// from `org_id`, outside a run. `Ok` holds `{uri, contents, text}`.
    pub async fn poll_mcp_resource(
        &self,
        org_id: Uuid,
        workflow_id: Uuid,
        server: &str,
        connection: Option<&str>,
        uri: &str,
    ) -> EngineResult<Result<Json, Json>> {
        let uri = uri.trim();
        let endpoint = match self
            .mcp_endpoint(None, Some(workflow_id), org_id, server, connection)
            .await?
        {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        self.touch_connection(endpoint.connection_id).await?;
        Ok(
            read_resource(&self.mcp_sessions, &self.egress, &endpoint, uri)
                .await
                .map(|mut read| {
                    read["uri"] = json!(uri);
                    read
                }),
        )
    }

    /// Caches what a server listed, for the editor.
    async fn keep_tool_list(
        &self,
        endpoint: &Endpoint,
        list: &ToolList,
    ) -> EngineResult<time::OffsetDateTime> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let fetched_at: time::OffsetDateTime = sqlx::query_scalar(
            "INSERT INTO mcp_tool_lists (connection_id, org_id, tools, resources, resource_templates, \
                    prompts, server_info, protocol_version, fetched_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now()) \
             ON CONFLICT (connection_id) DO UPDATE SET tools = EXCLUDED.tools, \
                 resources = EXCLUDED.resources, resource_templates = EXCLUDED.resource_templates, \
                 prompts = EXCLUDED.prompts, \
                 server_info = EXCLUDED.server_info, protocol_version = EXCLUDED.protocol_version, \
                 fetched_at = EXCLUDED.fetched_at \
             RETURNING fetched_at",
        )
        .bind(endpoint.connection_id)
        .bind(endpoint.org_id)
        .bind(Json::Array(list.tools.clone()))
        .bind(Json::Array(list.resources.clone()))
        .bind(Json::Array(list.resource_templates.clone()))
        .bind(Json::Array(list.prompts.clone()))
        .bind(&list.server_info)
        .bind(&list.protocol)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(fetched_at)
    }

    pub(crate) async fn touch_connection(&self, connection_id: Uuid) -> EngineResult<()> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        connections::touch_used(&mut tx, connection_id)
            .await
            .map_err(|e| crate::EngineError::Document(e.to_string()))?;
        tx.commit().await?;
        Ok(())
    }

    /// The tools of the MCP server `server` through the connection a
    /// workflow in `org_id` would use (`connection`, or the nearest): the
    /// cached list, or listed now as `fetch` says. `Err` inside is why it
    /// couldn't be (a step error).
    pub async fn mcp_tools(
        &self,
        org_id: Uuid,
        server: &str,
        connection: Option<&str>,
        fetch: ToolsFetch,
    ) -> EngineResult<Result<McpTools, Json>> {
        let endpoint = match self
            .mcp_endpoint(None, None, org_id, server, connection)
            .await?
        {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let key: String = sqlx::query_scalar("SELECT key FROM connections WHERE id = $1")
            .bind(endpoint.connection_id)
            .fetch_one(&mut *tx)
            .await?;
        let cached: Option<CachedRow> = sqlx::query_as(
            "SELECT tools, resources, resource_templates, prompts, server_info, protocol_version, \
                    fetched_at FROM mcp_tool_lists WHERE connection_id = $1",
        )
        .bind(endpoint.connection_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        match (fetch, cached) {
            (ToolsFetch::Never | ToolsFetch::IfMissing, Some(cached)) => {
                let (tools, resources, templates, prompts, server_info, protocol, fetched_at) =
                    cached;
                let items = |v: Json| v.as_array().cloned().unwrap_or_default();
                return Ok(Ok(McpTools {
                    connection_id: endpoint.connection_id,
                    connection_key: key,
                    tools: items(tools),
                    resources: items(resources),
                    resource_templates: items(templates),
                    prompts: items(prompts),
                    server_info,
                    protocol_version: protocol,
                    fetched_at: Some(fetched_at),
                }));
            }
            (ToolsFetch::Never, None) => {
                return Ok(Ok(McpTools {
                    connection_id: endpoint.connection_id,
                    connection_key: key,
                    tools: Vec::new(),
                    resources: Vec::new(),
                    resource_templates: Vec::new(),
                    prompts: Vec::new(),
                    server_info: json!({}),
                    protocol_version: None,
                    fetched_at: None,
                }));
            }
            _ => {}
        }
        let listing = tokio::time::timeout(
            LIST_TIMEOUT,
            list_tools(&self.mcp_sessions, &self.egress, &endpoint),
        );
        let list = match listing.await {
            Ok(Ok(list)) => list,
            Ok(Err(failure)) => return Ok(Err(failure)),
            Err(_) => {
                return Ok(Err(error(
                    "timeout",
                    format!(
                        "the MCP server didn't list its tools within {}s",
                        LIST_TIMEOUT.as_secs()
                    ),
                )));
            }
        };
        let fetched_at = self.keep_tool_list(&endpoint, &list).await?;
        Ok(Ok(McpTools {
            connection_id: endpoint.connection_id,
            connection_key: key,
            tools: list.tools,
            resources: list.resources,
            resource_templates: list.resource_templates,
            prompts: list.prompts,
            server_info: list.server_info,
            protocol_version: list.protocol,
            fetched_at: Some(fetched_at),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(token: &str, for_org: Uuid) -> Endpoint {
        Endpoint {
            url: reqwest::Url::parse("https://mcp.example.com/mcp").unwrap(),
            headers: vec![("Authorization".into(), format!("Bearer {token}"))],
            connection_id: Uuid::nil(),
            org_id: Uuid::nil(),
            for_org,
            persisted_queries: false,
            via: None,
            allow_http: false,
            tls_ca: None,
        }
    }

    fn idle(endpoint: &Endpoint, id: &str) -> Idle {
        Idle {
            id: id.into(),
            protocol: None,
            server_info: Json::Null,
            capabilities: Json::Null,
            next_id: 1,
            since: Instant::now(),
            endpoint: endpoint.clone(),
        }
    }

    #[test]
    fn sessions_belong_to_one_connection_organization_and_credential() {
        let org = Uuid::now_v7();
        let a = SessionKey::of(&endpoint("one", org));
        assert_eq!(a, SessionKey::of(&endpoint("one", org)));
        assert_ne!(a, SessionKey::of(&endpoint("two", org)));
        assert_ne!(a, SessionKey::of(&endpoint("one", Uuid::now_v7())));
        let mut other = endpoint("one", org);
        other.connection_id = Uuid::now_v7();
        assert_ne!(a, SessionKey::of(&other));
    }

    #[tokio::test]
    async fn the_pool_keeps_a_few_per_key() {
        let egress = Egress::new(&crate::EgressConfig::default());
        let pool = SessionPool::default();
        let e = endpoint("t", Uuid::now_v7());
        let key = SessionKey::of(&e);
        for i in 0..6 {
            pool.put(&egress, key.clone(), idle(&e, &format!("s{i}")));
        }
        assert_eq!(pool.len(), SESSIONS_PER_KEY);
        // The most recent first; the oldest were dropped.
        assert_eq!(pool.take(&egress, &key).unwrap().id, "s5");
        let other = SessionKey::of(&endpoint("t", Uuid::now_v7()));
        assert!(pool.take(&egress, &other).is_none());
        // Stale ones aren't handed out (when the clock goes back that far).
        if let Some(since) = Instant::now().checked_sub(SESSION_IDLE * 2) {
            let mut old = idle(&e, "old");
            old.since = since;
            let fresh = SessionPool::default();
            fresh.put(&egress, key.clone(), old);
            assert!(fresh.take(&egress, &key).is_none());
            assert_eq!(fresh.len(), 0);
        }
    }

    #[test]
    fn events_are_split_across_chunks() {
        let mut stream = EventStream::default();
        assert_eq!(
            stream.push(b"event: message\ndata: {\"a\":"),
            Vec::<String>::new()
        );
        let done = stream.push(b"1}\n\n: a comment\ndata: one\r\ndata: two\r\n\r\n");
        assert_eq!(done, vec!["{\"a\":1}".to_owned(), "one\ntwo".to_owned()]);
        assert_eq!(stream.push(b"data: last"), Vec::<String>::new());
        assert_eq!(stream.finish(), vec!["last".to_owned()]);
    }

    #[test]
    fn the_response_is_found_by_id() {
        let batch = json!([
            { "jsonrpc": "2.0", "method": "notifications/progress", "params": {} },
            { "jsonrpc": "2.0", "id": 1, "method": "sampling/createMessage", "params": {} },
            { "jsonrpc": "2.0", "id": 1, "result": { "ok": true } }
        ]);
        assert_eq!(find_response(&batch, 1).unwrap()["result"]["ok"], true);
        assert!(find_response(&batch, 2).is_none());
        let single =
            json!({ "jsonrpc": "2.0", "id": 3, "error": { "code": -32601, "message": "no" } });
        assert!(find_response(&single, 3).is_some());
    }

    #[test]
    fn results_and_errors() {
        let out = interpret(&json!({
            "content": [
                { "type": "text", "text": "line one" },
                { "type": "image", "data": "AAAA", "mimeType": "image/png" },
                { "type": "text", "text": "line two" }
            ],
            "structuredContent": { "count": 2 }
        }))
        .unwrap();
        assert_eq!(out["text"], "line one\nline two");
        assert_eq!(out["structured"]["count"], 2);
        assert_eq!(out["content"].as_array().unwrap().len(), 3);

        let plain = interpret(&json!({ "content": [] })).unwrap();
        assert_eq!(plain["structured"], Json::Null);
        assert_eq!(plain["text"], "");

        let failed = interpret(&json!({
            "content": [{ "type": "text", "text": "no such ticket" }],
            "isError": true
        }))
        .unwrap_err();
        assert_eq!(failed["kind"], "tool");
        assert_eq!(failed["text"], "no such ticket");
        assert!(
            failed["message"]
                .as_str()
                .unwrap()
                .ends_with("no such ticket")
        );
    }

    #[test]
    fn tool_entries_keep_what_people_use() {
        let entry = tool_entry(&json!({
            "name": "search", "description": "Search", "inputSchema": { "type": "object" },
            "_meta": { "x": 1 }, "title": null
        }))
        .unwrap();
        assert_eq!(entry["name"], "search");
        assert!(entry.get("_meta").is_none());
        assert!(entry.get("title").is_none());
        assert!(tool_entry(&json!({ "description": "nameless" })).is_none());
    }
}
