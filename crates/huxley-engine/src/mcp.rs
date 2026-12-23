//! The `mcp.call` step and tool lists (ADR-137): a client for MCP servers
//! over Streamable HTTP.
//!
//! - **Which server:** an integration of kind MCP server (`source_format:
//!   mcp`) with the step's `server` key, nearest the run's organization;
//!   the connection as for `integration.action` (named, a pack's alias,
//!   or the nearest usable one). The connection's URL is the endpoint.
//! - **A session per call:** `initialize`, `notifications/initialized`,
//!   the request, then `DELETE` of the session if the server gave one.
//! - **Answers** are a JSON body or an event stream; in a stream, events
//!   are read until the response with the request's id.
//! - **Egress:** every request goes through the engine's egress client and
//!   policy, as `http.request` does, with its response size limit.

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
const LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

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
    pub(crate) org_id: Uuid,
}

/// An open session with a server.
struct Session<'a> {
    egress: &'a Egress,
    endpoint: &'a Endpoint,
    id: Option<String>,
    protocol: Option<String>,
    server_info: Json,
    next_id: u64,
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
            next_id: 0,
        };
        let result = session
            .request(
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
            session.close().await;
            return Err(error(
                "mcp",
                format!("the server speaks MCP version {version:?}, which Huxley doesn't"),
            ));
        }
        session.protocol = Some(version.to_owned());
        session.server_info = result["serverInfo"].clone();
        session
            .notify("notifications/initialized", json!({}))
            .await?;
        Ok(session)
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

    /// Sends a request; `Ok` holds its `result`.
    async fn request(&mut self, method: &str, params: Json) -> Result<Json, Json> {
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
        self.post(&message).await.map(drop)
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

/// Calls a tool. `Ok` holds `{content, structured, text}`.
pub(crate) async fn call_tool(
    egress: &Egress,
    endpoint: &Endpoint,
    tool: &str,
    arguments: Json,
) -> Result<Json, Json> {
    let mut session = Session::open(egress, endpoint).await?;
    let result = session
        .request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
        .await;
    session.close().await;
    interpret(&result?)
}

/// What a server lists: its tools, `serverInfo` and protocol version.
pub(crate) struct ToolList {
    pub(crate) tools: Vec<Json>,
    pub(crate) server_info: Json,
    pub(crate) protocol: Option<String>,
}

/// Lists a server's tools, following `nextCursor`.
pub(crate) async fn list_tools(egress: &Egress, endpoint: &Endpoint) -> Result<ToolList, Json> {
    let mut session = Session::open(egress, endpoint).await?;
    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    let mut outcome = Ok(());
    for _ in 0..MAX_TOOL_PAGES {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        match session.request("tools/list", params).await {
            Ok(page) => {
                if let Json::Array(items) = &page["tools"] {
                    tools.extend(items.iter().filter_map(tool_entry));
                }
                cursor = page["nextCursor"]
                    .as_str()
                    .filter(|c| !c.is_empty())
                    .map(str::to_owned);
                if cursor.is_none() {
                    break;
                }
            }
            Err(failure) => {
                outcome = Err(failure);
                break;
            }
        }
    }
    let list = ToolList {
        tools,
        server_info: session.server_info.clone(),
        protocol: session.protocol.clone(),
    };
    session.close().await;
    outcome.map(|()| list)
}

/// A tool as kept: the fields people and the editor use.
fn tool_entry(tool: &Json) -> Option<Json> {
    let name = tool["name"].as_str().filter(|n| !n.is_empty())?;
    let mut entry = Map::new();
    entry.insert("name".into(), json!(name));
    for field in [
        "title",
        "description",
        "inputSchema",
        "outputSchema",
        "annotations",
    ] {
        if let Some(value) = tool.get(field).filter(|v| !v.is_null()) {
            entry.insert(field.into(), value.clone());
        }
    }
    Some(Json::Object(entry))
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
    /// The server's `serverInfo` (`name`, `version`).
    #[schema(value_type = Object)]
    pub server_info: Json,
    pub protocol_version: Option<String>,
    /// When they were listed; none when they never were (and weren't
    /// fetched now).
    #[serde(with = "time::serde::rfc3339::option")]
    pub fetched_at: Option<time::OffsetDateTime>,
}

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
    })
}

impl Engine {
    /// The endpoint `server` (an MCP server's integration key) and
    /// `connection` mean from `org_id`, for a run (`run_id`, its pinned
    /// version and workflow) or not.
    pub(crate) async fn mcp_endpoint(
        &self,
        run_id: Option<Uuid>,
        org_id: Uuid,
        server: &str,
        connection: Option<&str>,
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
                format!("no MCP server {server:?} here or above"),
            )));
        };
        let (source_format,): (String,) = sqlx::query_as(
            "SELECT source_format FROM integration_versions \
              WHERE integration_id = $1 AND version = $2",
        )
        .bind(integration_id)
        .bind(version)
        .fetch_one(&mut *tx)
        .await?;
        if source_format != huxley_integrations::mcp::SOURCE_FORMAT {
            tx.commit().await?;
            return Ok(Err(error(
                "definition",
                format!(
                    "{server:?} is an API, not an MCP server: call its actions with integration.action"
                ),
            )));
        }
        let workflow_id = crate::action::workflow_of(&mut tx, run_id, &Json::Null).await?;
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
                    view.status_message
                        .map(|m| format!(" ({m})"))
                        .unwrap_or_default()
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
        Ok(endpoint(
            &resolved,
            token.as_deref(),
            connection_id,
            view.org_id,
        ))
    }

    /// Runs an `mcp.call` step: `Ok` holds `{content, structured, text}`.
    pub(crate) async fn call_mcp(
        &self,
        run_id: Uuid,
        org_id: Uuid,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let server = input["server"].as_str().unwrap_or_default();
        let tool = input["tool"].as_str().unwrap_or_default();
        let arguments = match &input["with"] {
            Json::Null => json!({}),
            Json::Object(map) => Json::Object(map.clone()),
            _ => {
                return Ok(Err(error(
                    "definition",
                    "the tool's arguments (with) must be an object",
                )));
            }
        };
        let endpoint = match self
            .mcp_endpoint(Some(run_id), org_id, server, input["connection"].as_str())
            .await?
        {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        self.touch_connection(endpoint.connection_id).await?;
        Ok(call_tool(&self.egress, &endpoint, tool, arguments).await)
    }

    async fn touch_connection(&self, connection_id: Uuid) -> EngineResult<()> {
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
        let endpoint = match self.mcp_endpoint(None, org_id, server, connection).await? {
            Ok(endpoint) => endpoint,
            Err(failure) => return Ok(Err(failure)),
        };
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let key: String = sqlx::query_scalar("SELECT key FROM connections WHERE id = $1")
            .bind(endpoint.connection_id)
            .fetch_one(&mut *tx)
            .await?;
        let cached: Option<(Json, Json, Option<String>, time::OffsetDateTime)> = sqlx::query_as(
            "SELECT tools, server_info, protocol_version, fetched_at FROM mcp_tool_lists \
              WHERE connection_id = $1",
        )
        .bind(endpoint.connection_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        match (fetch, cached) {
            (ToolsFetch::Never | ToolsFetch::IfMissing, Some(cached)) => {
                let (tools, server_info, protocol_version, fetched_at) = cached;
                return Ok(Ok(McpTools {
                    connection_id: endpoint.connection_id,
                    connection_key: key,
                    tools: tools.as_array().cloned().unwrap_or_default(),
                    server_info,
                    protocol_version,
                    fetched_at: Some(fetched_at),
                }));
            }
            (ToolsFetch::Never, None) => {
                return Ok(Ok(McpTools {
                    connection_id: endpoint.connection_id,
                    connection_key: key,
                    tools: Vec::new(),
                    server_info: json!({}),
                    protocol_version: None,
                    fetched_at: None,
                }));
            }
            _ => {}
        }
        let listing = tokio::time::timeout(LIST_TIMEOUT, list_tools(&self.egress, &endpoint));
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
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let fetched_at: time::OffsetDateTime = sqlx::query_scalar(
            "INSERT INTO mcp_tool_lists (connection_id, org_id, tools, server_info, protocol_version, fetched_at) \
             VALUES ($1, $2, $3, $4, $5, now()) \
             ON CONFLICT (connection_id) DO UPDATE SET tools = EXCLUDED.tools, \
                 server_info = EXCLUDED.server_info, protocol_version = EXCLUDED.protocol_version, \
                 fetched_at = EXCLUDED.fetched_at \
             RETURNING fetched_at",
        )
        .bind(endpoint.connection_id)
        .bind(endpoint.org_id)
        .bind(Json::Array(list.tools.clone()))
        .bind(&list.server_info)
        .bind(&list.protocol)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Ok(McpTools {
            connection_id: endpoint.connection_id,
            connection_key: key,
            tools: list.tools,
            server_info: list.server_info,
            protocol_version: list.protocol,
            fetched_at: Some(fetched_at),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
