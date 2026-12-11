//! Integration events at runtime (ADR-129).
//!
//! - [`receive`]: a callback on a connection's URL,
//!   `/hooks/c/<connection id>/<token>`. It answers the declared handshake,
//!   verifies the request, splits a batch into events, drops duplicates and
//!   records the rest in the event inbox (`integration_events`). Nothing is
//!   dispatched here, so the vendor gets its answer quickly.
//! - [`dispatch`] (any number of workers): starts runs of published
//!   workflows whose `integration_event` trigger matches each new event.
//!   The run happens in the connection's organization.
//! - [`replay`]: dispatches a recorded event again.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use huxley_crypto::Crypto;
use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, StartRun};
use huxley_hwf::{HmacAlgorithm, Trigger};
use huxley_integrations::connections;
use huxley_integrations::events::{self, Events, Secret, Verify};
use ring::hmac;
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use subtle::ConstantTimeEq as _;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::TriggerResult;
use crate::webhook::{REPLAY_WINDOW_SECS, Refused, decode_signature, secret_name};

/// Most events one request may carry.
pub const MAX_ITEMS: usize = 100;
/// Longest handshake token echoed back.
pub const MAX_HANDSHAKE_CHARS: usize = 4096;
/// How long a fetched signing key is reused.
const KEY_TTL: Duration = Duration::from_secs(600);
/// Most signing keys kept.
const KEY_CACHE: usize = 256;
const POLL: Duration = Duration::from_secs(1);
/// Events one dispatcher pass takes.
const BATCH: usize = 50;

/// A callback, as far as [`receive`] needs it.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub query: &'a BTreeMap<String, String>,
    /// Header names lowercased.
    pub headers: &'a BTreeMap<String, String>,
    pub body: &'a [u8],
    /// Unix seconds.
    pub now: i64,
}

/// What became of a callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// No such connection, a wrong token, or an integration without
    /// events: all look the same.
    NotFound,
    /// Answer with this token, as `text/plain`.
    Handshake(String),
    /// Verification failed (recorded, not dispatched).
    Refused(&'static str),
    /// The body can't be read as the declaration says.
    Invalid(String),
    Accepted {
        received: usize,
        duplicates: usize,
    },
}

/// A connection's endpoint, with its integration's events.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub connection_id: Uuid,
    pub org_id: Uuid,
    pub connection_key: String,
    pub connection_name: String,
    pub integration_key: String,
    pub base_url: Option<String>,
    pub events: Events,
}

/// The endpoint behind `/hooks/c/<id>/<token>`, if the token is right and
/// the integration declares events.
pub async fn endpoint(
    engine: &Engine,
    connection_id: Uuid,
    token: &str,
) -> TriggerResult<Option<Endpoint>> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let stored: Option<Option<String>> =
        sqlx::query_scalar("SELECT events_token FROM connections WHERE id = $1")
            .bind(connection_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(Some(stored)) = stored else {
        tx.commit().await?;
        return Ok(None);
    };
    if !bool::from(stored.as_bytes().ct_eq(token.as_bytes())) {
        tx.commit().await?;
        return Ok(None);
    }
    let found = load_endpoint(&mut tx, connection_id).await?;
    tx.commit().await?;
    Ok(found)
}

/// A connection's endpoint, without checking a token (system scope).
pub async fn load_endpoint(
    conn: &mut PgConnection,
    connection_id: Uuid,
) -> TriggerResult<Option<Endpoint>> {
    let Ok(view) = connections::get(&mut *conn, connection_id).await else {
        return Ok(None);
    };
    let Ok(integration) = huxley_integrations::store::get(&mut *conn, view.integration_id).await
    else {
        return Ok(None);
    };
    let Some(events) = integration.definition.events.clone() else {
        return Ok(None);
    };
    Ok(Some(Endpoint {
        connection_id,
        org_id: view.org_id,
        base_url: connections::base_url(&integration.definition, &view),
        connection_key: view.key,
        connection_name: view.name,
        integration_key: integration.summary.key,
        events,
    }))
}

/// What paths and expressions read.
struct Ctx<'a> {
    body: &'a Json,
    headers: &'a Json,
    query: &'a Json,
    item: Option<&'a Json>,
}

fn lookup(path: &str, ctx: &Ctx<'_>) -> Option<Json> {
    let (head, rest) = path.split_once('.').unwrap_or((path, ""));
    let base = match head {
        // A batch's events don't see the whole body (it could be large).
        "body" if ctx.item.is_none() => ctx.body,
        "headers" => ctx.headers,
        "query" => ctx.query,
        "item" => ctx.item.unwrap_or(ctx.body),
        _ => return None,
    };
    events::at(base, rest).cloned()
}

/// A declared path or expression's value.
fn value_of(expr: &huxley_expr::Engine, text: &str, ctx: &Ctx<'_>) -> Option<Json> {
    if !events::is_expression(text) {
        return lookup(text.trim(), ctx);
    }
    let mut scope = huxley_expr::Scope::new()
        .with("headers", ctx.headers)
        .with("query", ctx.query)
        .with("item", ctx.item.unwrap_or(ctx.body));
    if ctx.item.is_none() {
        scope = scope.with("body", ctx.body);
    }
    expr.eval_str(text, &scope).ok().map(|e| e.value)
}

fn text_of(expr: &huxley_expr::Engine, text: &str, ctx: &Ctx<'_>) -> Option<String> {
    value_of(expr, text, ctx).as_ref().and_then(events::as_text)
}

/// Checks a callback against its declaration with the secret already
/// found. `items` are the batch's events (or the body).
pub fn verify(
    verify: &Verify,
    secret: &str,
    request: &Request<'_>,
    items: &[Json],
) -> Result<(), Refused> {
    if secret.is_empty() {
        return Err(Refused("no verification secret is set"));
    }
    let header = |name: &str| request.headers.get(&name.to_ascii_lowercase()).cloned();
    match verify {
        Verify::Hmac {
            algorithm,
            header: name,
            prefix,
            timestamp_header,
            hash_key,
            ..
        } => {
            let signature = header(name).ok_or(Refused("missing signature"))?;
            let signature = match prefix {
                Some(p) => signature
                    .strip_prefix(p.as_str())
                    .ok_or(Refused("malformed signature"))?
                    .to_owned(),
                None => signature,
            };
            let tag = decode_signature(&signature).ok_or(Refused("malformed signature"))?;
            let mut message = Vec::with_capacity(request.body.len() + 16);
            if let Some(stamp_header) = timestamp_header {
                let stamp = header(stamp_header).ok_or(Refused("missing timestamp"))?;
                let at: i64 = stamp
                    .trim()
                    .parse()
                    .map_err(|_| Refused("malformed timestamp"))?;
                if (request.now - at).abs() > REPLAY_WINDOW_SECS {
                    return Err(Refused("the timestamp is too old"));
                }
                message.extend_from_slice(stamp.trim().as_bytes());
                message.push(b'.');
            }
            message.extend_from_slice(request.body);
            let algorithm = match algorithm {
                HmacAlgorithm::Sha256 => hmac::HMAC_SHA256,
                HmacAlgorithm::Sha512 => hmac::HMAC_SHA512,
                HmacAlgorithm::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            };
            let key = if *hash_key {
                hmac::Key::new(
                    algorithm,
                    ring::digest::digest(&ring::digest::SHA256, secret.as_bytes()).as_ref(),
                )
            } else {
                hmac::Key::new(algorithm, secret.as_bytes())
            };
            hmac::verify(&key, &message, &tag).map_err(|_| Refused("bad signature"))
        }
        Verify::Header { header: name, .. } => {
            let given = header(name).unwrap_or_default();
            crate::webhook::equal(given.as_bytes(), secret.as_bytes())
                .then_some(())
                .ok_or(Refused("bad secret"))
        }
        Verify::ClientState { path, .. } => {
            if items.is_empty() {
                return Err(Refused("no events to check"));
            }
            let empty = json!({});
            for item in items {
                let ctx = Ctx {
                    body: &empty,
                    headers: &empty,
                    query: &empty,
                    item: Some(item),
                };
                let given = lookup(path.trim(), &ctx)
                    .as_ref()
                    .and_then(events::as_text)
                    .unwrap_or_default();
                if !crate::webhook::equal(given.as_bytes(), secret.as_bytes()) {
                    return Err(Refused("bad client state"));
                }
            }
            Ok(())
        }
    }
}

/// Whether a key URL may be fetched: `https`, on the connection's host or
/// one the declaration allows (`*.example.com` for subdomains).
pub fn key_url_allowed(url: &str, base_url: Option<&str>, hosts: &[String]) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let own = base_url
        .and_then(|b| url::Url::parse(b).ok())
        .and_then(|b| b.host_str().map(str::to_ascii_lowercase));
    if own.as_deref() == Some(host.as_str()) {
        return true;
    }
    hosts.iter().any(|allowed| {
        let allowed = allowed.to_ascii_lowercase();
        match allowed.strip_prefix("*.") {
            Some(domain) => host
                .strip_suffix(domain)
                .is_some_and(|rest| rest.ends_with('.') && rest.len() > 1),
            None => host == allowed,
        }
    })
}

type KeyCache = Mutex<HashMap<String, (Instant, Arc<Zeroizing<String>>)>>;

fn key_cache() -> &'static KeyCache {
    static CACHE: OnceLock<KeyCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A signing key from the URL a callback names, through the egress policy.
async fn fetch_key(
    engine: &Engine,
    url: &str,
    field: &str,
) -> Result<Arc<Zeroizing<String>>, Refused> {
    let cache_key = format!("{field}\u{0}{url}");
    if let Ok(cache) = key_cache().lock()
        && let Some((at, key)) = cache.get(&cache_key)
        && at.elapsed() < KEY_TTL
    {
        return Ok(key.clone());
    }
    let answer = match engine.fetch_json(url).await {
        Ok(answer) => answer,
        Err(e) => {
            tracing::info!(error = %e, "couldn't fetch an integration event's signing key");
            return Err(Refused("the signing key couldn't be fetched"));
        }
    };
    // Some vendors answer JSON as text.
    let answer = match answer {
        Json::String(text) => serde_json::from_str(&text).unwrap_or(Json::Null),
        other => other,
    };
    let key = events::at(&answer, field)
        .and_then(Json::as_str)
        .filter(|k| !k.is_empty())
        .ok_or(Refused("the signing key answer has no key"))?;
    let key = Arc::new(Zeroizing::new(key.to_owned()));
    if let Ok(mut cache) = key_cache().lock() {
        if cache.len() >= KEY_CACHE {
            cache.retain(|_, (at, _)| at.elapsed() < KEY_TTL);
            if cache.len() >= KEY_CACHE {
                cache.clear();
            }
        }
        cache.insert(cache_key, (Instant::now(), key.clone()));
    }
    Ok(key)
}

/// The verification secret for a callback.
async fn secret_for(
    engine: &Engine,
    crypto: &Crypto,
    endpoint: &Endpoint,
    ctx: &Ctx<'_>,
) -> TriggerResult<Result<Arc<Zeroizing<String>>, Refused>> {
    match endpoint.events.verify.secret() {
        Secret::Generated => {
            let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
            let made = connections::event_endpoint(&mut tx, crypto, endpoint.connection_id).await;
            tx.commit().await?;
            Ok(made
                .map(|e| Arc::new(e.secret))
                .map_err(|_| Refused("the connection's secret can't be read")))
        }
        Secret::Field(name) => {
            let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
            let value =
                connections::secret_value(&mut tx, crypto, endpoint.connection_id, name).await;
            tx.commit().await?;
            Ok(match value {
                Ok(Some(value)) => Ok(Arc::new(value)),
                Ok(None) => Err(Refused("the connection's event secret isn't set")),
                Err(_) => Err(Refused("the connection's secret can't be read")),
            })
        }
        Secret::KeyUrl(k) => {
            let Some(url) = lookup(k.path.trim(), ctx).and_then(|v| v.as_str().map(str::to_owned))
            else {
                return Ok(Err(Refused("no key URL")));
            };
            if !key_url_allowed(&url, endpoint.base_url.as_deref(), &k.hosts) {
                return Ok(Err(Refused("the key URL isn't on an allowed host")));
            }
            Ok(fetch_key(engine, &url, &k.field).await)
        }
    }
}

/// Request headers to keep with an event: credentials redacted.
fn kept_headers(headers: &BTreeMap<String, String>, verify: &Verify) -> Json {
    let signature = match verify {
        Verify::Hmac { header, .. } | Verify::Header { header, .. } => Some(header.as_str()),
        Verify::ClientState { .. } => None,
    };
    Json::Object(
        headers
            .iter()
            .filter(|(name, _)| {
                !matches!(
                    name.as_str(),
                    "authorization" | "cookie" | "proxy-authorization"
                )
            })
            .map(|(name, value)| {
                let value = if secret_name(name, signature) {
                    huxley_expr::REDACTED.to_owned()
                } else {
                    value.clone()
                };
                (name.clone(), Json::String(value))
            })
            .collect(),
    )
}

/// One event read from a callback.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadEvent {
    pub event_type: Option<String>,
    pub dedupe_key: Option<String>,
    pub payload: Json,
}

/// Splits a parsed body into events with their types and ids.
pub fn read_events(
    expr: &huxley_expr::Engine,
    events: &Events,
    body: &Json,
    headers: &Json,
    query: &Json,
) -> Result<Vec<ReadEvent>, String> {
    let base = Ctx {
        body,
        headers,
        query,
        item: None,
    };
    let items: Vec<Json> = match &events.items {
        None => vec![body.clone()],
        Some(path) => match lookup(path.trim(), &base) {
            Some(Json::Array(items)) => items,
            _ => return Err(format!("the body has no list at {path:?}")),
        },
    };
    if items.len() > MAX_ITEMS {
        return Err(format!("at most {MAX_ITEMS} events in one request"));
    }
    Ok(items
        .into_iter()
        .map(|item| {
            let batched = events.items.is_some();
            let ctx = Ctx {
                body,
                headers,
                query,
                item: batched.then_some(&item),
            };
            ReadEvent {
                event_type: text_of(expr, &events.event_type, &ctx),
                dedupe_key: events
                    .dedupe
                    .as_deref()
                    .and_then(|d| text_of(expr, d, &ctx))
                    .map(|k| k.chars().take(500).collect()),
                payload: item.clone(),
            }
        })
        .collect())
}

/// Handles a callback on `/hooks/c/<connection_id>/<token>`.
pub async fn receive(
    engine: &Engine,
    crypto: &Crypto,
    connection_id: Uuid,
    token: &str,
    request: &Request<'_>,
) -> TriggerResult<Outcome> {
    let Some(endpoint) = endpoint(engine, connection_id, token).await? else {
        return Ok(Outcome::NotFound);
    };
    let declared = &endpoint.events;
    if let Some(handshake) = &declared.handshake
        && let Some(value) = request.query.get(&handshake.query)
    {
        if value.chars().count() > MAX_HANDSHAKE_CHARS {
            return Ok(Outcome::Invalid("the handshake token is too long".into()));
        }
        return Ok(Outcome::Handshake(value.clone()));
    }

    let body: Json = if request.body.is_empty() {
        Json::Null
    } else {
        match serde_json::from_slice(request.body) {
            Ok(body) => body,
            Err(_) => Json::String(String::from_utf8_lossy(request.body).into_owned()),
        }
    };
    let headers = Json::Object(
        request
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), Json::String(v.clone())))
            .collect(),
    );
    let query = serde_json::to_value(request.query).unwrap_or(Json::Null);
    let read = read_events(engine.expr(), declared, &body, &headers, &query);
    let items: Vec<Json> = read
        .as_ref()
        .map(|events| events.iter().map(|e| e.payload.clone()).collect())
        .unwrap_or_default();
    let ctx = Ctx {
        body: &body,
        headers: &headers,
        query: &query,
        item: None,
    };
    let verified = match secret_for(engine, crypto, &endpoint, &ctx).await? {
        Ok(secret) => verify(&declared.verify, &secret, request, &items),
        Err(refused) => Err(refused),
    };
    let kept = kept_headers(request.headers, &declared.verify);
    if let Err(refused) = verified {
        tracing::info!(connection = %connection_id, reason = %refused, "integration event refused");
        record_refused(engine, &endpoint, &kept, refused.0).await?;
        return Ok(Outcome::Refused(refused.0));
    }
    let read = match read {
        Ok(read) => read,
        Err(message) => return Ok(Outcome::Invalid(message)),
    };
    let (received, duplicates) = record(engine, &endpoint, read, &kept).await?;
    Ok(Outcome::Accepted {
        received,
        duplicates,
    })
}

async fn record_refused(
    engine: &Engine,
    endpoint: &Endpoint,
    headers: &Json,
    reason: &str,
) -> TriggerResult<()> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    sqlx::query(
        "INSERT INTO integration_events (id, org_id, connection_id, integration_key, headers, \
                verified, verification, status) \
         VALUES ($1, $2, $3, $4, $5, false, $6, 'rejected')",
    )
    .bind(huxley_core::new_id())
    .bind(endpoint.org_id)
    .bind(endpoint.connection_id)
    .bind(&endpoint.integration_key)
    .bind(headers)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Records verified events. Returns `(recorded, duplicates)`.
async fn record(
    engine: &Engine,
    endpoint: &Endpoint,
    read: Vec<ReadEvent>,
    headers: &Json,
) -> TriggerResult<(usize, usize)> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let (mut received, mut duplicates) = (0, 0);
    let mut recorded_types = Vec::new();
    for event in read {
        if let Some(key) = &event.dedupe_key {
            let seen: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM integration_events \
                                 WHERE connection_id = $1 AND dedupe_key = $2)",
            )
            .bind(endpoint.connection_id)
            .bind(key)
            .fetch_one(&mut *tx)
            .await?;
            if seen {
                duplicates += 1;
                continue;
            }
        }
        let id = huxley_core::new_id();
        let (payload, payload_ref) = engine
            .store_event_payload(endpoint.org_id, id, &event.payload)
            .await?;
        let inserted = sqlx::query(
            "INSERT INTO integration_events (id, org_id, connection_id, integration_key, \
                    event_type, payload, payload_ref, headers, verified, verification, \
                    dedupe_key, status) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, true, $9, $10, 'pending') \
             ON CONFLICT (connection_id, dedupe_key) DO NOTHING",
        )
        .bind(id)
        .bind(endpoint.org_id)
        .bind(endpoint.connection_id)
        .bind(&endpoint.integration_key)
        .bind(&event.event_type)
        .bind(&payload)
        .bind(&payload_ref)
        .bind(headers)
        .bind(endpoint.events.verify.kind())
        .bind(&event.dedupe_key)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if inserted == 1 {
            received += 1;
            recorded_types.extend(event.event_type);
        } else {
            duplicates += 1;
        }
    }
    // Lifecycle events renew, or subscribe again (Microsoft Graph's).
    crate::subscriptions::on_events(&mut tx, endpoint, &recorded_types).await?;
    tx.commit().await?;
    Ok((received, duplicates))
}

// ------------------------------------------------------------------ dispatch

#[derive(Debug, Clone, sqlx::FromRow)]
struct Recorded {
    id: Uuid,
    org_id: Uuid,
    connection_id: Uuid,
    connection_key: String,
    connection_name: String,
    integration_key: String,
    event_type: Option<String>,
    payload: Option<Json>,
    payload_ref: Option<String>,
    received_at: OffsetDateTime,
    verified: bool,
}

const RECEIVED: &str = "SELECT e.id, e.org_id, e.connection_id, c.key AS connection_key, \
        c.name AS connection_name, e.integration_key, e.event_type, e.payload, e.payload_ref, \
        e.received_at, e.verified \
   FROM integration_events e JOIN connections c ON c.id = e.connection_id";

#[derive(sqlx::FromRow)]
struct Candidate {
    workflow_id: Uuid,
    trigger_id: String,
    config: Json,
    current_version: i32,
}

/// The event as triggers and runs see it.
async fn event_json(engine: &Engine, event: &Recorded) -> TriggerResult<Json> {
    let payload = match &event.payload_ref {
        Some(key) => engine.load_payload(key).await?,
        None => event.payload.clone().unwrap_or(Json::Null),
    };
    Ok(json!({
        "id": event.id,
        "type": event.event_type,
        "integration": event.integration_key,
        "connection": {
            "id": event.connection_id,
            "key": event.connection_key,
            "name": event.connection_name,
        },
        "payload": payload,
        "received_at": event.received_at.format(&Rfc3339).unwrap_or_default(),
    }))
}

/// Starts the runs an event matches. `replay` ignores when triggers were
/// published (normally only events after that count).
async fn dispatch_event(
    engine: &Engine,
    crypto: &Crypto,
    conn: &mut PgConnection,
    event: &Recorded,
    replay: bool,
) -> TriggerResult<Vec<Uuid>> {
    // Published workflows of the connection's org and the orgs above it
    // with an integration_event trigger for this integration.
    let candidates: Vec<Candidate> = sqlx::query_as(
        "SELECT t.workflow_id, t.trigger_id, t.config, w.current_version \
           FROM workflow_triggers t \
           JOIN workflows w ON w.id = t.workflow_id \
           JOIN organizations o ON o.id = w.org_id \
          WHERE t.type = 'integration_event' AND t.enabled AND w.status = 'active' \
            AND w.current_version IS NOT NULL \
            AND t.config->>'integration' = $1 \
            AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
            AND ($3 OR t.created_at <= $4) \
          ORDER BY t.workflow_id, t.trigger_id",
    )
    .bind(&event.integration_key)
    .bind(event.org_id)
    .bind(replay)
    .bind(event.received_at)
    .fetch_all(&mut *conn)
    .await?;
    let event_type = event.event_type.clone().unwrap_or_default();
    let matching: Vec<(Candidate, Option<String>)> = candidates
        .into_iter()
        .filter_map(
            |c| match serde_json::from_value::<Trigger>(c.config.clone()) {
                Ok(Trigger::IntegrationEvent(t))
                    if t.event.matches(&event_type)
                        && t.connection
                            .as_deref()
                            .is_none_or(|k| k == event.connection_key) =>
                {
                    Some((c, t.filter))
                }
                _ => None,
            },
        )
        .collect();
    if matching.is_empty() {
        return Ok(Vec::new());
    }
    let event_json = event_json(engine, event).await?;
    let mut started = Vec::new();
    for (candidate, filter) in matching {
        if let Some(filter) = filter
            && !passes(
                engine,
                crypto,
                conn,
                &candidate,
                event.org_id,
                &filter,
                &event_json,
            )
            .await?
        {
            continue;
        }
        let Some(actor) = runnable(conn, &candidate).await? else {
            continue;
        };
        let mut trigger = event_json.clone();
        trigger["trigger_id"] = json!(candidate.trigger_id);
        let run = engine
            .start_run(
                &mut *conn,
                StartRun {
                    org_id: event.org_id,
                    workflow_id: Some(candidate.workflow_id),
                    version: Some(candidate.current_version),
                    document: None,
                    trigger_type: "integration_event".into(),
                    trigger,
                    inputs: json!({}),
                    actor_id: actor,
                },
            )
            .await?;
        started.push(run);
    }
    Ok(started)
}

/// `Some(actor)` if the workflow can start: it needs no inputs (the event
/// is in `trigger`) and its run-as account is usable.
async fn runnable(
    conn: &mut PgConnection,
    candidate: &Candidate,
) -> TriggerResult<Option<Option<Uuid>>> {
    let document =
        huxley_workflows::version(&mut *conn, candidate.workflow_id, candidate.current_version)
            .await?
            .document;
    if let Err(e) = huxley_workflows::check_inputs(&document, &json!({})) {
        tracing::warn!(
            workflow = %candidate.workflow_id, error = %e,
            "integration event run skipped: the workflow needs inputs (the event is in trigger)"
        );
        return Ok(None);
    }
    match huxley_workflows::trigger_actor(conn, candidate.workflow_id).await? {
        Ok(actor) => Ok(Some(actor)),
        Err(reason) => {
            tracing::warn!(workflow = %candidate.workflow_id, "integration event run skipped: {reason}");
            Ok(None)
        }
    }
}

/// Evaluates a trigger's filter; a failing filter is logged and is false.
async fn passes(
    engine: &Engine,
    crypto: &Crypto,
    conn: &mut PgConnection,
    candidate: &Candidate,
    run_org: Uuid,
    filter: &str,
    event: &Json,
) -> TriggerResult<bool> {
    let variables = huxley_variables::for_run(conn, crypto, run_org).await?;
    let scope = huxley_expr::Scope::new()
        .with("event", event)
        .with("org", &json!({ "id": run_org }))
        .with("vars", &Json::Object(variables.vars))
        .with("env", &json!({}))
        .with_secrets(variables.secrets);
    match engine.expr().eval_condition(filter, &scope) {
        Ok(yes) => Ok(yes),
        Err(e) => {
            tracing::warn!(
                workflow = %candidate.workflow_id, trigger = %candidate.trigger_id,
                error = %e, "integration event trigger filter failed; skipping"
            );
            Ok(false)
        }
    }
}

/// Dispatches one batch of new events, each in its own transaction.
/// Returns how many runs started.
pub async fn dispatch(engine: &Engine, crypto: &Crypto) -> TriggerResult<usize> {
    let mut started = 0;
    for _ in 0..BATCH {
        let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
        let event: Option<Recorded> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{RECEIVED} WHERE e.status = 'pending' ORDER BY e.received_at \
             LIMIT 1 FOR UPDATE OF e SKIP LOCKED"
        )))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(event) = event else {
            tx.commit().await?;
            break;
        };
        sqlx::query("SAVEPOINT dispatch").execute(&mut *tx).await?;
        let outcome = dispatch_event(engine, crypto, &mut tx, &event, false).await;
        let (runs, error) = match outcome {
            Ok(runs) => (runs, None),
            Err(e) => {
                sqlx::query("ROLLBACK TO SAVEPOINT dispatch")
                    .execute(&mut *tx)
                    .await?;
                tracing::error!(event = %event.id, error = %e, "integration event dispatch failed");
                (Vec::new(), Some(e.to_string()))
            }
        };
        started += runs.len();
        sqlx::query(
            "UPDATE integration_events SET status = 'dispatched', dispatched_at = now(), \
                    run_ids = run_ids || $2, last_error = $3 WHERE id = $1",
        )
        .bind(event.id)
        .bind(&runs)
        .bind(error)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    Ok(started)
}

/// Dispatches events until `shutdown`. Any number of processes may run it.
pub async fn run_dispatcher(engine: Engine, crypto: Crypto, shutdown: CancellationToken) {
    loop {
        match dispatch(&engine, &crypto).await {
            Ok(0) => {}
            Ok(started) => tracing::info!(started, "started runs from integration events"),
            Err(e) => tracing::error!(error = %e, "integration event dispatch failed"),
        }
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(POLL) => {}
        }
    }
}

/// Why an event can't be replayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReplayable {
    NotFound,
    /// It failed verification.
    Refused,
}

/// Dispatches a recorded event again, as if it had just arrived (but to
/// triggers published since too). Returns the runs it started.
pub async fn replay(
    engine: &Engine,
    crypto: &Crypto,
    event_id: Uuid,
) -> TriggerResult<Result<Vec<Uuid>, NotReplayable>> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let event: Option<Recorded> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{RECEIVED} WHERE e.id = $1 FOR UPDATE OF e"
    )))
    .bind(event_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(event) = event else {
        tx.commit().await?;
        return Ok(Err(NotReplayable::NotFound));
    };
    if !event.verified {
        tx.commit().await?;
        return Ok(Err(NotReplayable::Refused));
    }
    let runs = dispatch_event(engine, crypto, &mut tx, &event, true).await?;
    sqlx::query(
        "UPDATE integration_events SET status = 'dispatched', \
                dispatched_at = COALESCE(dispatched_at, now()), run_ids = run_ids || $2, \
                replays = replays + 1, last_error = NULL WHERE id = $1",
    )
    .bind(event.id)
    .bind(&runs)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Ok(runs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn request<'a>(
        headers: &'a BTreeMap<String, String>,
        query: &'a BTreeMap<String, String>,
        body: &'a [u8],
        now: i64,
    ) -> Request<'a> {
        Request {
            query,
            headers,
            body,
            now,
        }
    }

    fn headers(pairs: &[(&str, String)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
            .collect()
    }

    fn sign(key: &[u8], message: &[u8], algorithm: hmac::Algorithm) -> Vec<u8> {
        hmac::sign(&hmac::Key::new(algorithm, key), message)
            .as_ref()
            .to_vec()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    fn hmac_verify(timestamp: bool, hash_key: bool) -> Verify {
        Verify::Hmac {
            algorithm: HmacAlgorithm::Sha256,
            header: "X-Signature".into(),
            prefix: Some("sha256=".into()),
            timestamp_header: timestamp.then(|| "X-Timestamp".into()),
            hash_key,
            secret: Secret::Generated,
        }
    }

    #[test]
    fn hmac_good_and_bad() {
        let body = br#"{"Action":"updated"}"#;
        let none = BTreeMap::new();
        let good = headers(&[(
            "X-Signature",
            format!("sha256={}", hex(&sign(b"s3cret", body, hmac::HMAC_SHA256))),
        )]);
        assert_eq!(
            verify(
                &hmac_verify(false, false),
                "s3cret",
                &request(&good, &none, body, 0),
                &[]
            ),
            Ok(())
        );
        // Another secret, a changed body, no signature: refused.
        assert!(
            verify(
                &hmac_verify(false, false),
                "other",
                &request(&good, &none, body, 0),
                &[]
            )
            .is_err()
        );
        assert!(
            verify(
                &hmac_verify(false, false),
                "s3cret",
                &request(&good, &none, b"{}", 0),
                &[]
            )
            .is_err()
        );
        assert_eq!(
            verify(
                &hmac_verify(false, false),
                "s3cret",
                &request(&none, &none, body, 0),
                &[]
            ),
            Err(Refused("missing signature"))
        );
        // No secret at all is never a pass.
        assert!(
            verify(
                &hmac_verify(false, false),
                "",
                &request(&good, &none, body, 0),
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn hmac_timestamp_window() {
        let body = b"hello";
        let none = BTreeMap::new();
        let signed = |at: i64| {
            headers(&[
                ("X-Timestamp", at.to_string()),
                (
                    "X-Signature",
                    format!(
                        "sha256={}",
                        hex(&sign(
                            b"s3cret",
                            format!("{at}.hello").as_bytes(),
                            hmac::HMAC_SHA256
                        ))
                    ),
                ),
            ])
        };
        let h = signed(1_000);
        assert_eq!(
            verify(
                &hmac_verify(true, false),
                "s3cret",
                &request(&h, &none, body, 1_200),
                &[]
            ),
            Ok(())
        );
        assert_eq!(
            verify(
                &hmac_verify(true, false),
                "s3cret",
                &request(&h, &none, body, 1_000 + REPLAY_WINDOW_SECS + 1),
                &[]
            ),
            Err(Refused("the timestamp is too old"))
        );
        assert_eq!(
            verify(
                &hmac_verify(true, false),
                "s3cret",
                &request(&h, &none, body, 1_000 - REPLAY_WINDOW_SECS - 1),
                &[]
            ),
            Err(Refused("the timestamp is too old"))
        );
    }

    /// `ConnectWise` Manage: base64 HMAC-SHA256 of the body, keyed with the
    /// SHA-256 digest of the signing key, in `x-content-signature`.
    #[test]
    fn connectwise_style_signatures() {
        let body = br#"{"Action":"updated","Type":"ticket","ID":42}"#;
        let key = ring::digest::digest(&ring::digest::SHA256, b"cw-signing-key");
        let tag = base64::engine::general_purpose::STANDARD.encode(sign(
            key.as_ref(),
            body,
            hmac::HMAC_SHA256,
        ));
        let h = headers(&[("x-content-signature", tag)]);
        let none = BTreeMap::new();
        let cw = Verify::Hmac {
            algorithm: HmacAlgorithm::Sha256,
            header: "x-content-signature".into(),
            prefix: None,
            timestamp_header: None,
            hash_key: true,
            secret: Secret::Generated,
        };
        assert_eq!(
            verify(&cw, "cw-signing-key", &request(&h, &none, body, 0), &[]),
            Ok(())
        );
        assert!(verify(&cw, "another-key", &request(&h, &none, body, 0), &[]).is_err());
    }

    #[test]
    fn shared_secret_header() {
        let v = Verify::Header {
            header: "X-Webhook-Secret".into(),
            secret: Secret::Generated,
        };
        let none = BTreeMap::new();
        let ok = headers(&[("X-Webhook-Secret", "abc".into())]);
        let bad = headers(&[("X-Webhook-Secret", "abd".into())]);
        assert_eq!(verify(&v, "abc", &request(&ok, &none, b"", 0), &[]), Ok(()));
        assert!(verify(&v, "abc", &request(&bad, &none, b"", 0), &[]).is_err());
    }

    fn graph_events() -> Events {
        serde_json::from_value(json!({
            "verify": { "type": "client_state", "path": "item.clientState", "secret": "generated" },
            "handshake": { "query": "validationToken" },
            "items": "body.value",
            "type": "{{ item.lifecycleEvent or item.changeType }}",
            "dedupe": "item.id",
            "types": [{ "name": "updated" }, { "name": "reauthorizationRequired" }]
        }))
        .unwrap()
    }

    /// Microsoft Graph: every notification of a batch carries the
    /// subscription's clientState.
    #[test]
    fn client_state() {
        let events = graph_events();
        let none = BTreeMap::new();
        let body = json!({ "value": [
            { "id": "1", "clientState": "abc", "changeType": "updated" },
            { "id": "2", "clientState": "abc", "lifecycleEvent": "reauthorizationRequired" },
        ]});
        let read = read_events(
            &huxley_expr::Engine::new(),
            &events,
            &body,
            &json!({}),
            &json!({}),
        )
        .unwrap();
        let items: Vec<Json> = read.iter().map(|e| e.payload.clone()).collect();
        assert_eq!(
            read.iter()
                .map(|e| e.event_type.clone().unwrap())
                .collect::<Vec<_>>(),
            ["updated", "reauthorizationRequired"]
        );
        assert_eq!(read[1].dedupe_key.as_deref(), Some("2"));
        let r = request(&none, &none, b"", 0);
        assert_eq!(verify(&events.verify, "abc", &r, &items), Ok(()));
        assert!(verify(&events.verify, "abd", &r, &items).is_err());
        // One forged notification spoils the batch.
        let mut forged = items.clone();
        forged[1]["clientState"] = json!("nope");
        assert!(verify(&events.verify, "abc", &r, &forged).is_err());
        assert!(verify(&events.verify, "abc", &r, &[]).is_err());
    }

    #[test]
    fn event_types_from_paths_and_expressions() {
        let mut cw: Events = serde_json::from_value(json!({
            "verify": { "type": "header", "header": "x", "secret": "generated" },
            "type": "{{ body.Type | lower }}.{{ body.Action | lower }}",
            "dedupe": "{{ body.ID }}-{{ body.Action }}"
        }))
        .unwrap();
        let body = json!({ "Action": "Updated", "Type": "Ticket", "ID": 42 });
        let expr = huxley_expr::Engine::new();
        let read = read_events(&expr, &cw, &body, &json!({}), &json!({})).unwrap();
        assert_eq!(read[0].event_type.as_deref(), Some("ticket.updated"));
        assert_eq!(read[0].dedupe_key.as_deref(), Some("42-Updated"));
        cw.event_type = "body.Action".into();
        let read = read_events(&expr, &cw, &body, &json!({}), &json!({})).unwrap();
        assert_eq!(read[0].event_type.as_deref(), Some("Updated"));
        // A batch path that isn't a list.
        cw.items = Some("body.value".into());
        assert!(read_events(&expr, &cw, &body, &json!({}), &json!({})).is_err());
    }

    #[test]
    fn key_urls_stay_on_allowed_hosts() {
        let base = Some("https://api-na.myconnectwise.net/v4_6_release/apis/3.0");
        let hosts = vec!["*.myconnectwise.net".to_owned()];
        assert!(key_url_allowed(
            "https://api-na.myconnectwise.net/callback/key/1",
            base,
            &[]
        ));
        assert!(key_url_allowed(
            "https://api-eu.myconnectwise.net/key",
            base,
            &hosts
        ));
        assert!(!key_url_allowed("https://evil.example/key", base, &hosts));
        assert!(!key_url_allowed(
            "https://myconnectwise.net.evil.example/key",
            base,
            &hosts
        ));
        assert!(!key_url_allowed(
            "http://api-na.myconnectwise.net/key",
            base,
            &[]
        ));
        assert!(!key_url_allowed(
            "https://u:p@api-na.myconnectwise.net/key",
            base,
            &[]
        ));
        assert!(!key_url_allowed("not a url", base, &hosts));
    }

    #[test]
    fn credentials_are_not_kept() {
        let h = headers(&[
            ("Authorization", "Bearer x".into()),
            ("X-Signature", "abc".into()),
            ("Content-Type", "application/json".into()),
        ]);
        let kept = kept_headers(&h, &hmac_verify(false, false));
        assert!(kept.get("authorization").is_none());
        assert_eq!(kept["x-signature"], json!(huxley_expr::REDACTED));
        assert_eq!(kept["content-type"], json!("application/json"));
    }
}
