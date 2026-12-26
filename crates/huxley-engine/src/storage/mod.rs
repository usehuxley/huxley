//! The `storage.*` steps (ADR-142): objects in S3 (and S3-compatible)
//! buckets and Azure blob containers.
//!
//! - **Which integration:** a storage integration (`source_format:
//!   storage`) with the step's `storage` key, nearest the run's
//!   organization; the connection as for `integration.action` (named, a
//!   pack's alias, or the nearest usable one).
//! - **Requests** are made here, over REST, and signed per provider (S3:
//!   Signature Version 4; Azure: Shared Key, a SAS token, or an Entra ID
//!   token). They go through the engine's egress client and policy.
//! - **Nothing secret is kept:** failures are built from the status and
//!   the service's error code and message, never from URLs or headers.

mod azure;
mod s3;
mod transfer;
mod xml;

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::connections::{self, ConnectionStatus, ResolvedAuth};
use huxley_integrations::storage::{Profile, Provider};
use reqwest::Method;
use reqwest::header::HeaderMap;
use serde_json::{Map, Value as Json, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::egress::Egress;
use crate::walk::error;
use crate::{Engine, EngineResult};

/// The most bytes a step reads or writes.
pub(crate) const MAX_BYTES: usize = 25 * 1024 * 1024;
/// What `storage.get` reads at most when it doesn't say.
const DEFAULT_GET_BYTES: usize = 5 * 1024 * 1024;
/// The largest list page read.
const MAX_LIST_PAGE_BYTES: usize = 16 * 1024 * 1024;
/// The largest error answer read.
const MAX_ERROR_BYTES: usize = 64 * 1024;
/// Longest service message kept in a failure.
const ERROR_CHARS: usize = 500;
/// Objects a list returns at most, and when it doesn't say.
const MAX_LIST: usize = 10_000;
const DEFAULT_LIST: usize = 1000;
/// Longest a presigned URL lasts, and when it doesn't say.
const MAX_PRESIGN: Duration = Duration::from_hours(7 * 24);
const DEFAULT_PRESIGN: Duration = Duration::from_hours(1);
/// Longest object key accepted (S3's limit; Azure allows 1024 characters).
const MAX_KEY_BYTES: usize = 1024;

/// How a connection proves itself.
#[derive(Clone)]
pub(crate) enum Auth {
    /// No credentials: a public bucket.
    Anonymous,
    /// S3: requests signed with an access key (`SigV4`).
    S3Keys { id: String, secret: String },
    /// Azure: Shared Key, with the decoded account key.
    AzureKey { key: Vec<u8> },
    /// Azure: a SAS token appended to every URL.
    AzureSas { query: String },
    /// Azure: an Entra ID access token.
    Bearer { token: String },
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Anonymous => "Anonymous",
            Self::S3Keys { .. } => "S3Keys",
            Self::AzureKey { .. } => "AzureKey",
            Self::AzureSas { .. } => "AzureSas",
            Self::Bearer { .. } => "Bearer",
        })
    }
}

/// Where and how a step's requests go.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub(crate) profile: Profile,
    /// The endpoint (the connection's base URL, or the integration's).
    pub(crate) base: reqwest::Url,
    pub(crate) auth: Auth,
}

impl Target {
    /// The account Azure requests are signed for.
    fn account(&self) -> &str {
        self.profile.account.as_deref().unwrap_or_default()
    }
}

/// One request to the service, before it's addressed and signed.
#[derive(Debug, Default)]
pub(crate) struct Call<'a> {
    pub(crate) method: Method,
    pub(crate) bucket: &'a str,
    pub(crate) key: Option<&'a str>,
    /// Query parameters, unencoded.
    pub(crate) query: Vec<(String, String)>,
    /// Headers, names lowercase.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Call<'_> {
    pub(crate) fn new<'a>(method: Method, bucket: &'a str, key: Option<&'a str>) -> Call<'a> {
        Call {
            method,
            bucket,
            key,
            ..Call::default()
        }
    }
}

/// Percent-encodes everything but RFC 3986's unreserved characters (and
/// `/` when `keep_slash`), as both services sign it.
pub(crate) fn encode(text: &str, keep_slash: bool) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (keep_slash && b == b'/')
        {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// A query string from unencoded pairs.
pub(crate) fn query_string(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k, false), encode(v, false)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A step's text field (a string, or a number as text).
fn text_of(value: &Json) -> Option<String> {
    match value {
        Json::String(s) => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The step's bucket: its own, or the integration's default.
fn bucket(target: &Target, with: &Json, field: &str) -> Result<String, Json> {
    let word = target.profile.provider.bucket_word();
    let given = text_of(&with[field])
        .map(|b| b.trim().to_owned())
        .filter(|b| !b.is_empty());
    let name = match given {
        Some(name) => name,
        None if field == "bucket" => target.profile.bucket.clone().ok_or_else(|| {
            error(
                "definition",
                format!("give the step a {word}: the integration has no default {word}"),
            )
        })?,
        None => return bucket(target, with, "bucket"),
    };
    if huxley_integrations::storage::valid_bucket(&name) {
        Ok(name)
    } else {
        Err(error("definition", format!("{name:?} isn't a {word} name")))
    }
}

/// An object key from `with[field]`: not empty, at most 1024 bytes, no
/// `.` or `..` segments (they'd be resolved away from the URL).
fn object_key(with: &Json, field: &str) -> Result<String, Json> {
    let key = text_of(&with[field]).unwrap_or_default();
    if key.is_empty() {
        return Err(error(
            "definition",
            format!("{field} is required: the object's key"),
        ));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(error(
            "definition",
            format!("{field} is longer than {MAX_KEY_BYTES} bytes"),
        ));
    }
    if key.split('/').any(|s| s == "." || s == "..") || key.chars().any(char::is_control) {
        return Err(error(
            "definition",
            format!("{field} can't have . or .. segments or control characters"),
        ));
    }
    Ok(key)
}

/// A whole number from `with[field]`, from 1 to `max` (default `default`).
fn number(with: &Json, field: &str, default: usize, max: usize) -> Result<usize, Json> {
    let value = match &with[field] {
        Json::Null => return Ok(default),
        Json::Number(n) => n.as_u64(),
        Json::String(s) if s.trim().is_empty() => return Ok(default),
        Json::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    };
    value
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(|| {
            error(
                "definition",
                format!("{field} is a whole number from 1 to {max}"),
            )
        })
}

/// A boolean from `with[field]` (`true`/`false`, or the text of one).
fn flag(with: &Json, field: &str, default: bool) -> Result<bool, Json> {
    match &with[field] {
        Json::Null => Ok(default),
        Json::Bool(b) => Ok(*b),
        Json::String(s) if s == "true" => Ok(true),
        Json::String(s) if s == "false" => Ok(false),
        _ => Err(error("definition", format!("{field} is true or false"))),
    }
}

/// `metadata`: an object of text values with names the provider accepts.
fn metadata(provider: Provider, with: &Json) -> Result<Vec<(String, String)>, Json> {
    let map = match &with["metadata"] {
        Json::Null => return Ok(Vec::new()),
        Json::Object(map) => map,
        _ => return Err(error("definition", "metadata is an object of text values")),
    };
    let mut out = Vec::new();
    for (name, value) in map {
        let ok_name = !name.is_empty()
            && name.len() <= 128
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| {
                c.is_ascii_alphanumeric() || c == '_' || (c == '-' && provider == Provider::S3)
            });
        if !ok_name {
            return Err(error(
                "definition",
                format!(
                    "metadata name {name:?}: letters, digits and underscores{}, not starting with a digit",
                    if provider == Provider::S3 {
                        " (and -)"
                    } else {
                        ""
                    }
                ),
            ));
        }
        let value = text_of(value).or_else(|| value.as_bool().map(|b| b.to_string()));
        let Some(value) =
            value.filter(|v| v.chars().all(|c| c.is_ascii() && !c.is_ascii_control()))
        else {
            return Err(error(
                "definition",
                format!("metadata {name:?}: values are plain ASCII text"),
            ));
        };
        out.push((name.to_ascii_lowercase(), value));
    }
    Ok(out)
}

/// What a failed answer means: a step error with its `status`, the
/// service's `code`, and its message (clipped).
fn failure(status: u16, code: Option<String>, message: Option<String>, what: &str) -> Json {
    let kind = match (status, code.as_deref()) {
        (404, _) => "not_found",
        (412, _) | (409, Some("BlobAlreadyExists" | "PreconditionFailed")) => "exists",
        (401 | 403, _) => "denied",
        _ => "storage",
    };
    let detail = message
        .map(|m| m.chars().take(ERROR_CHARS).collect::<String>())
        .filter(|m| !m.trim().is_empty());
    let text = match (kind, &detail) {
        ("not_found", None) => format!("{what} doesn't exist"),
        ("exists", None) => format!("{what} already exists"),
        ("denied", None) => "the credentials were refused".to_owned(),
        (_, Some(d)) => format!("{what}: {d}"),
        (_, None) => format!("the service answered {status}"),
    };
    let mut e = error(kind, text);
    e["status"] = json!(status);
    if let Some(code) = code {
        e["code"] = json!(code);
    }
    e
}

/// Reads a body of at most `limit` bytes; `Err` once it's larger.
async fn read_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, Json> {
    if let Some(length) = response.content_length()
        && usize::try_from(length).unwrap_or(usize::MAX) > limit
    {
        return Err(error(
            "limit",
            format!("the object is {length} bytes, more than the {limit} allowed"),
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(classify)? {
        if bytes.len() + chunk.len() > limit {
            return Err(error(
                "limit",
                format!("the object is larger than the {limit} bytes allowed"),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// A transport error as a step error, without the URL (it can hold a SAS
/// token): `http::classify` drops it.
fn classify(e: reqwest::Error) -> Json {
    crate::http::classify(e)
}

/// A header's value as text.
fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

/// An HTTP date (`Last-Modified`) as RFC 3339.
fn http_date(text: &str) -> Option<String> {
    let parsed = time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc2822)
        .or_else(|_| {
            // "GMT" isn't RFC 2822's: say +0000.
            time::OffsetDateTime::parse(
                &text.replace(" GMT", " +0000"),
                &time::format_description::well_known::Rfc2822,
            )
        })
        .ok()?;
    parsed.format(&Rfc3339).ok()
}

/// A listing's date (ISO 8601 from S3, an HTTP date from Azure) as RFC 3339.
fn any_date(text: &str) -> Json {
    OffsetDateTime::parse(text, &Rfc3339)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .or_else(|| http_date(text))
        .map_or(Json::Null, Json::String)
}

/// An object's properties from its headers.
fn properties(provider: Provider, key: &str, headers: &HeaderMap) -> Map<String, Json> {
    let prefix = match provider {
        Provider::S3 => "x-amz-meta-",
        Provider::AzureBlob => "x-ms-meta-",
    };
    let metadata: Map<String, Json> = headers
        .iter()
        .filter_map(|(name, value)| {
            let name = name.as_str().strip_prefix(prefix)?;
            Some((
                name.to_owned(),
                json!(String::from_utf8_lossy(value.as_bytes())),
            ))
        })
        .collect();
    let mut out = Map::new();
    out.insert("key".into(), json!(key));
    out.insert(
        "size".into(),
        header(headers, "content-length")
            .and_then(|l| l.parse::<u64>().ok())
            .map_or(Json::Null, |l| json!(l)),
    );
    out.insert(
        "content_type".into(),
        header(headers, "content-type").map_or(Json::Null, Json::String),
    );
    out.insert(
        "etag".into(),
        header(headers, "etag").map_or(Json::Null, |e| json!(e.trim_matches('"'))),
    );
    out.insert(
        "modified".into(),
        header(headers, "last-modified")
            .and_then(|d| http_date(&d))
            .map_or(Json::Null, Json::String),
    );
    out.insert("metadata".into(), Json::Object(metadata));
    out
}

/// A response's failure, read from its body (an XML `<Error>`) or, for a
/// HEAD, its headers.
pub(crate) async fn failed(response: reqwest::Response, what: &str) -> Json {
    let status = response.status().as_u16();
    let header_code = header(response.headers(), "x-ms-error-code");
    let body = read_body(response, MAX_ERROR_BYTES)
        .await
        .unwrap_or_default();
    let parsed = xml::parse(&String::from_utf8_lossy(&body)).ok();
    let code = parsed
        .as_ref()
        .and_then(|e| e.child_text("Code"))
        .or(header_code);
    let message = parsed.as_ref().and_then(|e| e.child_text("Message"));
    failure(status, code, message, what)
}

/// The output for an object read with `as`.
fn content(bytes: Vec<u8>, read_as: &str) -> Result<(String, Json), Json> {
    match read_as {
        "base64" => Ok(("base64".into(), json!(STANDARD.encode(bytes)))),
        "text" => String::from_utf8(bytes)
            .map(|t| ("text".into(), json!(t)))
            .map_err(|_| {
                error(
                    "definition",
                    "the object isn't UTF-8 text: read it as base64",
                )
            }),
        "json" => serde_json::from_slice(&bytes)
            .map(|v| ("json".into(), v))
            .map_err(|e| error("definition", format!("the object isn't JSON: {e}"))),
        _ => Ok(match String::from_utf8(bytes) {
            Ok(text) => ("text".into(), json!(text)),
            Err(e) => ("base64".into(), json!(STANDARD.encode(e.into_bytes()))),
        }),
    }
}

/// What `storage.put` uploads, and its default content type.
fn body(with: &Json) -> Result<(Vec<u8>, &'static str), Json> {
    let given = [&with["text"], &with["base64"], &with["json"]]
        .iter()
        .filter(|v| !v.is_null())
        .count();
    if given != 1 {
        return Err(error(
            "definition",
            "give exactly one of text, base64, json or from_url: what to write",
        ));
    }
    let (bytes, kind) = if let Some(t) = with.get("text").filter(|v| !v.is_null()) {
        let text = match t {
            Json::String(s) => s.clone(),
            other => other.to_string(),
        };
        (text.into_bytes(), "text/plain; charset=utf-8")
    } else if let Some(b) = with.get("base64").filter(|v| !v.is_null()) {
        let encoded: String = b
            .as_str()
            .ok_or_else(|| error("definition", "base64 is text"))?
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let bytes = STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| error("definition", "base64 isn't valid base64"))?;
        (bytes, "application/octet-stream")
    } else {
        let bytes =
            serde_json::to_vec(&with["json"]).map_err(|e| error("internal", e.to_string()))?;
        (bytes, "application/json")
    };
    if bytes.len() > MAX_BYTES {
        return Err(error(
            "limit",
            format!(
                "the object is {} bytes, more than the {MAX_BYTES} allowed",
                bytes.len()
            ),
        ));
    }
    Ok((bytes, kind))
}

/// Sends a call: addressed and signed for the target's provider.
pub(crate) async fn send(
    egress: &Egress,
    target: &Target,
    call: Call<'_>,
) -> Result<reqwest::Response, Json> {
    let (url, headers, body) = match target.profile.provider {
        Provider::S3 => s3::prepare(target, call, std::time::SystemTime::now())?,
        Provider::AzureBlob => azure::prepare(target, call, OffsetDateTime::now_utc())?,
    };
    egress
        .policy
        .check_url(&url)
        .map_err(|b| error("egress", b.0))?;
    let (method, headers) = headers;
    let with_body = !body.is_empty() || method == Method::PUT;
    let mut request = egress.client.request(method, url);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    if with_body {
        request = request.body(body);
    }
    request.send().await.map_err(classify)
}

/// `(method, headers)` a prepared request sends.
pub(crate) type Prepared = (reqwest::Url, (Method, Vec<(String, String)>), Vec<u8>);

/// `what` for messages: `bucket/key`.
fn what(bucket: &str, key: Option<&str>) -> String {
    match key {
        Some(k) => format!("{bucket}/{k}"),
        None => bucket.to_owned(),
    }
}

/// Runs one storage operation against a resolved target.
#[allow(clippy::too_many_lines)] // one arm per step type
pub(crate) async fn run(
    egress: &Egress,
    target: &Target,
    op: &str,
    with: &Json,
) -> Result<Json, Json> {
    let provider = target.profile.provider;
    match op {
        "storage.list" => list(egress, target, with).await,
        "storage.get" => {
            let bucket = bucket(target, with, "bucket")?;
            let key = object_key(with, "key")?;
            let limit = number(with, "max_bytes", DEFAULT_GET_BYTES, MAX_BYTES)?;
            let read_as = with["as"].as_str().unwrap_or("auto");
            if !matches!(read_as, "auto" | "text" | "base64" | "json") {
                return Err(error("definition", "as is auto, text, base64 or json"));
            }
            let response =
                send(egress, target, Call::new(Method::GET, &bucket, Some(&key))).await?;
            if !response.status().is_success() {
                return Err(failed(response, &what(&bucket, Some(&key))).await);
            }
            let mut out = properties(provider, &key, response.headers());
            let bytes = read_body(response, limit).await?;
            out.insert("size".into(), json!(bytes.len()));
            let (encoding, value) = content(bytes, read_as)?;
            out.insert("encoding".into(), json!(encoding));
            out.insert("content".into(), value);
            Ok(Json::Object(out))
        }
        "storage.head" => {
            let bucket = bucket(target, with, "bucket")?;
            let key = object_key(with, "key")?;
            let response =
                send(egress, target, Call::new(Method::HEAD, &bucket, Some(&key))).await?;
            if response.status().as_u16() == 404 {
                return Ok(json!({ "exists": false, "key": key }));
            }
            if !response.status().is_success() {
                return Err(failed(response, &what(&bucket, Some(&key))).await);
            }
            let mut out = properties(provider, &key, response.headers());
            out.insert("exists".into(), json!(true));
            Ok(Json::Object(out))
        }
        "storage.put" => {
            let bucket = bucket(target, with, "bucket")?;
            let key = object_key(with, "key")?;
            let given_type = text_of(&with["content_type"]).filter(|t| !t.trim().is_empty());
            let written = |content_type: String| -> Result<transfer::Written, Json> {
                if content_type
                    .chars()
                    .any(|c| c.is_ascii_control() || !c.is_ascii())
                {
                    return Err(error("definition", "content_type is plain text"));
                }
                let prefix = match provider {
                    Provider::S3 => "x-amz-meta-",
                    Provider::AzureBlob => "x-ms-meta-",
                };
                Ok(transfer::Written {
                    content_type,
                    metadata: metadata(provider, with)?
                        .into_iter()
                        .map(|(name, value)| (format!("{prefix}{name}"), value))
                        .collect(),
                    overwrite: flag(with, "overwrite", true)?,
                })
            };
            if !with["from_url"].is_null() {
                if [&with["text"], &with["base64"], &with["json"]]
                    .iter()
                    .any(|v| !v.is_null())
                {
                    return Err(error(
                        "definition",
                        "give exactly one of text, base64, json or from_url: what to write",
                    ));
                }
                return transfer::put_from_url(
                    egress, target, &bucket, &key, with, given_type, written,
                )
                .await;
            }
            let (bytes, default_type) = body(with)?;
            let written = written(given_type.unwrap_or_else(|| default_type.to_owned()))?;
            let mut call = Call::new(Method::PUT, &bucket, Some(&key));
            call.headers = transfer::put_headers(provider, &written);
            let size = bytes.len();
            call.body = bytes;
            let response = send(egress, target, call).await?;
            if !response.status().is_success() {
                return Err(failed(response, &what(&bucket, Some(&key))).await);
            }
            let etag = header(response.headers(), "etag").map(|e| e.trim_matches('"').to_owned());
            Ok(json!({ "bucket": bucket, "key": key, "size": size, "etag": etag }))
        }
        "storage.delete" => {
            let bucket = bucket(target, with, "bucket")?;
            let key = object_key(with, "key")?;
            let response = send(
                egress,
                target,
                Call::new(Method::DELETE, &bucket, Some(&key)),
            )
            .await?;
            let status = response.status().as_u16();
            if status == 404 {
                // Gone already (Azure says so; S3 doesn't).
                let e = failed(response, &what(&bucket, Some(&key))).await;
                if e["code"] == "BlobNotFound" || e["code"] == "NoSuchKey" || e["code"].is_null() {
                    return Ok(json!({ "key": key, "deleted": false }));
                }
                return Err(e);
            }
            if !response.status().is_success() {
                return Err(failed(response, &what(&bucket, Some(&key))).await);
            }
            Ok(json!({ "key": key, "deleted": true }))
        }
        "storage.copy" => copy(egress, target, with).await,
        "storage.presign" => presign(egress, target, with, OffsetDateTime::now_utc()).await,
        other => Err(error(
            "unsupported",
            format!("{other} isn't a storage step"),
        )),
    }
}

async fn list(egress: &Egress, target: &Target, with: &Json) -> Result<Json, Json> {
    let bucket = bucket(target, with, "bucket")?;
    let limit = number(with, "limit", DEFAULT_LIST, MAX_LIST)?;
    let prefix = text_of(&with["prefix"]).unwrap_or_default();
    let delimiter = text_of(&with["delimiter"]).unwrap_or_default();
    let mut cursor = text_of(&with["cursor"]).filter(|c| !c.is_empty());
    let mut objects = Vec::new();
    let mut prefixes = Vec::new();
    loop {
        let page_size = (limit - objects.len()).min(match target.profile.provider {
            Provider::S3 => 1000,
            Provider::AzureBlob => 5000,
        });
        let call = match target.profile.provider {
            Provider::S3 => {
                s3::list_call(&bucket, &prefix, &delimiter, page_size, cursor.as_deref())
            }
            Provider::AzureBlob => {
                azure::list_call(&bucket, &prefix, &delimiter, page_size, cursor.as_deref())
            }
        };
        let response = send(egress, target, call).await?;
        if !response.status().is_success() {
            return Err(failed(response, &bucket).await);
        }
        let bytes = read_body(response, MAX_LIST_PAGE_BYTES).await?;
        let page = xml::parse(&String::from_utf8_lossy(&bytes))
            .map_err(|e| error("storage", format!("the list isn't one: {e}")))?;
        let next = match target.profile.provider {
            Provider::S3 => s3::read_list(&page, &mut objects, &mut prefixes),
            Provider::AzureBlob => azure::read_list(&page, &mut objects, &mut prefixes),
        };
        cursor = next.filter(|c| !c.is_empty());
        if cursor.is_none() || objects.len() >= limit {
            break;
        }
    }
    Ok(json!({
        "bucket": bucket,
        "objects": objects,
        "prefixes": prefixes,
        "truncated": cursor.is_some(),
        "cursor": cursor,
    }))
}

async fn copy(egress: &Egress, target: &Target, with: &Json) -> Result<Json, Json> {
    let from_bucket = bucket(target, with, "bucket")?;
    let from_key = object_key(with, "key")?;
    let to_bucket = bucket(target, with, "to_bucket")?;
    let to_key = object_key(with, "to_key")?;
    let mut call = Call::new(Method::PUT, &to_bucket, Some(&to_key));
    match target.profile.provider {
        Provider::S3 => call.headers.push((
            "x-amz-copy-source".into(),
            format!(
                "/{}/{}",
                encode(&from_bucket, false),
                encode(&from_key, true)
            ),
        )),
        Provider::AzureBlob => call.headers.push((
            "x-ms-copy-source".into(),
            azure::source_url(target, &from_bucket, &from_key),
        )),
    }
    let response = send(egress, target, call).await?;
    if !response.status().is_success() {
        let names = format!(
            "{} to {}",
            what(&from_bucket, Some(&from_key)),
            what(&to_bucket, Some(&to_key))
        );
        return Err(failed(response, &names).await);
    }
    let headers = response.headers().clone();
    let (etag, status) = match target.profile.provider {
        Provider::S3 => {
            // The answer is a <CopyObjectResult>, or an <Error> with a 200.
            let bytes = read_body(response, MAX_ERROR_BYTES).await?;
            let doc = xml::parse(&String::from_utf8_lossy(&bytes)).ok();
            if let Some(doc) = &doc
                && doc.name == "Error"
            {
                return Err(failure(
                    500,
                    doc.child_text("Code"),
                    doc.child_text("Message"),
                    &what(&from_bucket, Some(&from_key)),
                ));
            }
            (
                doc.and_then(|d| d.child_text("ETag"))
                    .map(|e| e.trim_matches('"').to_owned()),
                "success".to_owned(),
            )
        }
        Provider::AzureBlob => (
            header(&headers, "etag").map(|e| e.trim_matches('"').to_owned()),
            header(&headers, "x-ms-copy-status").unwrap_or_else(|| "success".into()),
        ),
    };
    Ok(json!({ "bucket": to_bucket, "key": to_key, "etag": etag, "status": status }))
}

async fn presign(
    egress: &Egress,
    target: &Target,
    with: &Json,
    now: OffsetDateTime,
) -> Result<Json, Json> {
    let bucket = bucket(target, with, "bucket")?;
    let key = object_key(with, "key")?;
    let method = with["method"]
        .as_str()
        .unwrap_or("get")
        .to_ascii_lowercase();
    if !matches!(method.as_str(), "get" | "put") {
        return Err(error("definition", "method is get or put"));
    }
    let expires = match with["expires"].as_str().filter(|e| !e.trim().is_empty()) {
        None => DEFAULT_PRESIGN,
        Some(text) => huxley_hwf::duration::parse(text)
            .filter(|d| *d <= MAX_PRESIGN && d.as_secs() >= 1)
            .ok_or_else(|| error("definition", "expires is a duration from 1s to 7d, e.g. 1h"))?,
    };
    let content_type = text_of(&with["content_type"]).filter(|t| !t.trim().is_empty());
    let (url, headers) = match target.profile.provider {
        Provider::S3 => s3::presign(
            target,
            &bucket,
            &key,
            &method,
            expires,
            content_type.as_deref(),
            std::time::SystemTime::now(),
        )?,
        Provider::AzureBlob => {
            // An Entra ID connection signs with a user delegation key
            // (sc-306), asked for just for this URL.
            let delegation = match &target.auth {
                Auth::Bearer { .. } => Some(delegation_key(egress, target, now, expires).await?),
                _ => None,
            };
            azure::presign(
                target,
                &bucket,
                &key,
                &method,
                expires,
                content_type.as_deref(),
                now,
                delegation.as_ref(),
            )?
        }
    };
    let expires_at = (now + expires)
        .replace_nanosecond(0)
        .unwrap_or(now + expires);
    Ok(json!({
        "url": url,
        "method": method.to_ascii_uppercase(),
        "headers": headers,
        "expires_at": expires_at.format(&Rfc3339).unwrap_or_default(),
    }))
}

/// A user delegation key good from a minute ago (clocks differ) until the
/// URL expires.
async fn delegation_key(
    egress: &Egress,
    target: &Target,
    now: OffsetDateTime,
    expires: Duration,
) -> Result<azure::DelegationKey, Json> {
    let call = azure::delegation_key_call(now - time::Duration::minutes(1), now + expires);
    let response = send(egress, target, call).await?;
    if !response.status().is_success() {
        let mut e = failed(response, "the user delegation key").await;
        if e["kind"] == "denied" {
            e["message"] = json!(
                "the Entra ID app may not make user delegation keys: give it the Storage Blob Delegator role on the account"
            );
        }
        return Err(e);
    }
    let bytes = read_body(response, MAX_ERROR_BYTES).await?;
    xml::parse(&String::from_utf8_lossy(&bytes))
        .ok()
        .as_ref()
        .and_then(azure::read_delegation_key)
        .ok_or_else(|| error("storage", "the user delegation key isn't one"))
}

/// The most bucket names [`list_buckets`] returns.
const MAX_BUCKETS: usize = 1000;

/// The buckets (S3) or containers (Azure) the connection can see, by name,
/// for the editor's picker (sc-306): one page, at most [`MAX_BUCKETS`].
pub(crate) async fn list_buckets(egress: &Egress, target: &Target) -> Result<Vec<String>, Json> {
    let call = match target.profile.provider {
        Provider::S3 => Call::new(Method::GET, "", None),
        Provider::AzureBlob => azure::containers_call(),
    };
    let response = send(egress, target, call).await?;
    if !response.status().is_success() {
        return Err(failed(response, target.profile.provider.bucket_word()).await);
    }
    let bytes = read_body(response, MAX_LIST_PAGE_BYTES).await?;
    let doc = xml::parse(&String::from_utf8_lossy(&bytes))
        .map_err(|e| error("storage", format!("the list isn't one: {e}")))?;
    let mut names = match target.profile.provider {
        Provider::S3 => s3::read_buckets(&doc),
        Provider::AzureBlob => azure::read_containers(&doc),
    };
    names.sort();
    names.truncate(MAX_BUCKETS);
    Ok(names)
}

impl Engine {
    /// The buckets or containers `storage`'s connection can see from
    /// `org_id`, for the workflow editor (sc-306).
    pub async fn storage_buckets(
        &self,
        org_id: Uuid,
        storage: &str,
        connection: Option<&str>,
    ) -> EngineResult<Result<Vec<String>, Json>> {
        let target = match self
            .storage_target(None, org_id, storage, connection)
            .await?
        {
            Ok(target) => target,
            Err(failure) => return Ok(Err(failure)),
        };
        Ok(list_buckets(&self.egress, &target).await)
    }

    /// Where `storage` (a storage integration's key) and `connection`
    /// lead from `org_id`, for a run (its pinned version and workflow).
    #[allow(clippy::too_many_lines)] // resolve, check, then map the auth
    pub(crate) async fn storage_target(
        &self,
        run_id: Option<Uuid>,
        org_id: Uuid,
        storage: &str,
        connection: Option<&str>,
    ) -> EngineResult<Result<Target, Json>> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        let found = match run_id {
            Some(run_id) => crate::action::pinned(&mut tx, run_id, org_id, storage).await?,
            None => crate::action::find_integration(&mut tx, org_id, storage).await?,
        };
        let Some((integration_id, version)) = found else {
            tx.commit().await?;
            return Ok(Err(error(
                "definition",
                format!("no storage integration {storage:?} here or above"),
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
        let profile = (source_format == huxley_integrations::storage::SOURCE_FORMAT)
            .then(|| serde_json::from_value::<Profile>(definition["storage"].clone()).ok())
            .flatten();
        let Some(profile) = profile else {
            tx.commit().await?;
            return Ok(Err(error(
                "definition",
                format!("{storage:?} isn't a storage integration"),
            )));
        };
        let workflow_id = crate::action::workflow_of(&mut tx, run_id, &Json::Null).await?;
        let connection_id = match crate::action::named_connection(
            &mut tx,
            org_id,
            workflow_id,
            storage,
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
        tx.commit().await?;
        if view.status == ConnectionStatus::NeedsAuth {
            return Ok(Err(error(
                "auth",
                format!("connection {:?} needs someone to sign it in", view.key),
            )));
        }
        let Ok(base) = reqwest::Url::parse(&resolved.base_url) else {
            return Ok(Err(error(
                "connection",
                format!("{:?} isn't a URL", resolved.base_url),
            )));
        };
        let auth = match (profile.provider, &resolved.auth) {
            (_, ResolvedAuth::None) => Auth::Anonymous,
            (Provider::S3, ResolvedAuth::Basic { username, password }) => Auth::S3Keys {
                id: username.clone(),
                secret: password.clone(),
            },
            (Provider::AzureBlob, ResolvedAuth::ApiKey { value, .. }) => {
                match STANDARD.decode(value.trim()) {
                    Ok(key) => Auth::AzureKey { key },
                    Err(_) => {
                        return Ok(Err(error(
                            "connection",
                            format!("connection {:?}: the account key isn't base64", view.key),
                        )));
                    }
                }
            }
            (Provider::AzureBlob, ResolvedAuth::Bearer { token }) => Auth::AzureSas {
                query: token.trim().trim_start_matches('?').to_owned(),
            },
            (Provider::AzureBlob, ResolvedAuth::OAuth2ClientCredentials { .. }) => {
                match self.connection_token_for(connection_id, Some(org_id)).await {
                    Ok(Some(token)) => Auth::Bearer { token },
                    Ok(None) => {
                        return Ok(Err(error("auth", "the connection has no access token")));
                    }
                    Err(e) => return Ok(Err(crate::oauth::token_error(&e))),
                }
            }
            _ => {
                return Ok(Err(error(
                    "connection",
                    format!(
                        "connection {:?} uses credentials {} can't sign with",
                        view.key,
                        profile.provider.label()
                    ),
                )));
            }
        };
        Ok(Ok(Target {
            profile,
            base,
            auth,
        }))
    }

    /// Runs a `storage.*` step.
    pub(crate) async fn storage_step(
        &self,
        op: &str,
        run_id: Uuid,
        org_id: Uuid,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let storage = input["storage"].as_str().unwrap_or_default();
        let target = match self
            .storage_target(Some(run_id), org_id, storage, input["connection"].as_str())
            .await?
        {
            Ok(target) => target,
            Err(failure) => return Ok(Err(failure)),
        };
        let with = match &input["with"] {
            Json::Null => json!({}),
            Json::Object(_) => input["with"].clone(),
            _ => return Ok(Err(error("definition", "with must be an object"))),
        };
        Ok(run(&self.egress, &target, op, &with).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_encoded_per_segment() {
        assert_eq!(encode("reports/2026 Q4.pdf", true), "reports/2026%20Q4.pdf");
        assert_eq!(encode("a+b=c&d", false), "a%2Bb%3Dc%26d");
        assert_eq!(encode("ü~", true), "%C3%BC~");
        assert!(object_key(&json!({ "key": "a/../b" }), "key").is_err());
        assert!(object_key(&json!({ "key": "" }), "key").is_err());
        assert!(object_key(&json!({ "key": "a\nb" }), "key").is_err());
        assert_eq!(object_key(&json!({ "key": 42 }), "key").unwrap(), "42");
    }

    #[test]
    fn failures_have_kinds_and_no_urls() {
        let e = failure(404, Some("NoSuchKey".into()), None, "b/k");
        assert_eq!(e["kind"], "not_found");
        assert_eq!(e["message"], "b/k doesn't exist");
        assert_eq!(e["status"], 404);
        let e = failure(
            412,
            None,
            Some("At least one of the pre-conditions".into()),
            "b/k",
        );
        assert_eq!(e["kind"], "exists");
        let e = failure(403, Some("SignatureDoesNotMatch".into()), None, "b/k");
        assert_eq!(e["kind"], "denied");
        let e = failure(503, Some("SlowDown".into()), Some("x".repeat(2000)), "b/k");
        assert_eq!(e["kind"], "storage");
        assert!(e["message"].as_str().unwrap().len() < 600);
    }

    #[test]
    fn content_is_text_base64_or_json() {
        assert_eq!(
            content(b"hi".to_vec(), "auto").unwrap(),
            ("text".into(), json!("hi"))
        );
        assert_eq!(
            content(vec![0xff, 0x00], "auto").unwrap(),
            ("base64".into(), json!("/wA="))
        );
        assert_eq!(
            content(br#"{"a":1}"#.to_vec(), "json").unwrap().1,
            json!({ "a": 1 })
        );
        assert!(content(vec![0xff], "text").is_err());
        assert!(content(b"nope".to_vec(), "json").is_err());
    }

    #[test]
    fn put_bodies_and_metadata_are_checked() {
        assert_eq!(
            body(&json!({ "text": "a" })).unwrap().1,
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            body(&json!({ "base64": "/w A=" })).unwrap().0,
            vec![0xff, 0]
        );
        assert_eq!(
            body(&json!({ "json": [1] })).unwrap(),
            (b"[1]".to_vec(), "application/json")
        );
        assert!(body(&json!({ "text": "a", "json": 1 })).is_err());
        assert!(body(&json!({})).is_err());
        assert!(body(&json!({ "base64": "!!" })).is_err());
        let meta = metadata(
            Provider::S3,
            &json!({ "metadata": { "Run-Id": "r1", "n": 3 } }),
        )
        .unwrap();
        assert_eq!(
            meta,
            vec![("run-id".into(), "r1".into()), ("n".into(), "3".into())]
        );
        assert!(
            metadata(
                Provider::AzureBlob,
                &json!({ "metadata": { "run-id": "x" } })
            )
            .is_err()
        );
        assert!(metadata(Provider::S3, &json!({ "metadata": { "a": "é" } })).is_err());
        assert!(metadata(Provider::S3, &json!({ "metadata": "x" })).is_err());
    }

    #[test]
    fn dates_read_both_ways() {
        assert_eq!(
            any_date("2026-12-24T10:00:00.000Z"),
            json!("2026-12-24T10:00:00Z")
        );
        assert_eq!(
            any_date("Thu, 24 Dec 2026 10:00:00 GMT"),
            json!("2026-12-24T10:00:00Z")
        );
        assert_eq!(any_date("soon"), Json::Null);
    }
}
