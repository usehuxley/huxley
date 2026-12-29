//! GraphQL subscriptions (sc-375): a `graphql.request` step with
//! `subscription` listens over a WebSocket, speaking graphql-transport-ws,
//! until it has `events` events or `seconds` have passed.
//!
//! The handshake is an HTTP/1.1 upgrade sent by an egress-guarded reqwest
//! client, so the step's URL, its DNS answers and its credentials (headers)
//! get the same policy as any other request. tungstenite only frames the
//! upgraded connection: it never resolves or connects anything itself.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt as _, StreamExt as _};
use huxley_hwf::{GraphqlRequest, GraphqlSubscription};
use serde_json::{Value as Json, json};
use tokio::time::{Duration, Instant, timeout_at};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::egress::Egress;
use crate::walk::error;

/// The subprotocol spoken: graphql-ws's graphql-transport-ws.
const PROTOCOL: &str = "graphql-transport-ws";
/// The GUID a server hashes with the key to accept (RFC 6455).
const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// Events collected when the step doesn't say.
const DEFAULT_EVENTS: u32 = 1;
/// Seconds listened for when the step doesn't say.
const DEFAULT_SECONDS: u32 = 30;
/// Longest wait for the server to accept the connection.
const ACK_SECONDS: u64 = 10;
/// Longest list of errors kept, for diagnosis.
const MAX_ERRORS: usize = 20;

/// Runs a subscription. `Ok` holds `{events, count, ended, errors}`:
/// `events` each event's `data`, `ended` why it stopped (`events`, `time`
/// or `complete`, the server having ended it). `Err` a step error: as an
/// HTTP request fails, `graphql` for the server's errors (an `error`
/// message, or events with errors unless `allow_errors`), `timeout` when
/// the server doesn't accept the connection in time.
pub(crate) async fn subscribe(egress: &Egress, spec: &GraphqlRequest) -> Result<Json, Json> {
    let Some(sub) = &spec.subscription else {
        return Err(error("definition", "not a subscription"));
    };
    if spec.query.trim().is_empty() {
        return Err(error("definition", "the query is empty"));
    }
    let (events, seconds) = bounds(sub);
    let deadline = Instant::now() + Duration::from_secs(u64::from(seconds));
    let mut socket = connect(egress, spec).await?;

    let init = match &sub.init {
        Some(Json::Object(payload)) => json!({ "type": "connection_init", "payload": payload }),
        _ => json!({ "type": "connection_init" }),
    };
    send(&mut socket, &init).await?;
    let ack_by = Instant::now() + Duration::from_secs(ACK_SECONDS);
    loop {
        let Some(message) =
            next(&mut socket, ack_by.min(deadline + Duration::from_secs(1))).await?
        else {
            return Err(error(
                "timeout",
                "the server didn't accept the subscription's connection in time",
            ));
        };
        match message["type"].as_str() {
            Some("connection_ack") => break,
            Some("ping") => send(&mut socket, &json!({ "type": "pong" })).await?,
            Some("pong") => {}
            _ => return Err(unexpected(&message)),
        }
    }

    let mut payload = json!({ "query": spec.query });
    match &spec.variables {
        None | Some(Json::Null) => {}
        Some(Json::Object(v)) => payload["variables"] = Json::Object(v.clone()),
        Some(_) => return Err(error("definition", "variables must be an object")),
    }
    if let Some(name) = spec.operation_name.as_ref().filter(|n| !n.is_empty()) {
        payload["operationName"] = json!(name);
    }
    send(
        &mut socket,
        &json!({ "id": "1", "type": "subscribe", "payload": payload }),
    )
    .await?;

    let limit = egress.max_response_bytes();
    let mut collected = Vec::new();
    let mut errors = Vec::new();
    let mut bytes = 0usize;
    let ended = loop {
        if collected.len() >= events as usize {
            break "events";
        }
        let Some(message) = next(&mut socket, deadline).await? else {
            break "time";
        };
        match message["type"].as_str() {
            Some("next") if message["id"] == "1" => {
                bytes += message.to_string().len();
                if bytes > limit {
                    return Err(error(
                        "http",
                        format!("the events came to more than {limit} bytes"),
                    ));
                }
                let event = &message["payload"];
                if let Some(e) = event["errors"].as_array() {
                    errors.extend(e.iter().cloned());
                }
                collected.push(event.get("data").cloned().unwrap_or(Json::Null));
            }
            Some("error") if message["id"] == "1" => {
                let list = message["payload"].as_array().cloned().unwrap_or_default();
                return Err(failure(&list, "the server refused the subscription"));
            }
            Some("complete") if message["id"] == "1" => break "complete",
            Some("ping") => send(&mut socket, &json!({ "type": "pong" })).await?,
            Some("pong") => {}
            _ => return Err(unexpected(&message)),
        }
    };
    // Done: tell the server, then close; it doesn't matter if it's gone.
    if ended != "complete" {
        let _ = send(&mut socket, &json!({ "id": "1", "type": "complete" })).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), socket.close(None)).await;

    if !errors.is_empty() && !spec.allow_errors {
        return Err(failure(&errors, "an event had errors"));
    }
    errors.truncate(MAX_ERRORS);
    Ok(json!({
        "count": collected.len(),
        "events": collected,
        "ended": ended,
        "errors": errors,
    }))
}

/// How many events and seconds, within the limits.
fn bounds(sub: &GraphqlSubscription) -> (u32, u32) {
    (
        sub.events
            .unwrap_or(DEFAULT_EVENTS)
            .clamp(1, huxley_hwf::MAX_SUBSCRIPTION_EVENTS),
        sub.seconds
            .unwrap_or(DEFAULT_SECONDS)
            .clamp(1, huxley_hwf::MAX_SUBSCRIPTION_SECONDS),
    )
}

type Socket = WebSocketStream<reqwest::Upgraded>;

/// Opens the WebSocket: an HTTP/1.1 GET to the URL asking to upgrade,
/// with the step's headers, under the egress policy.
async fn connect(egress: &Egress, spec: &GraphqlRequest) -> Result<Socket, Json> {
    let mut url = reqwest::Url::parse(&spec.url)
        .map_err(|e| error("definition", format!("invalid URL: {e}")))?;
    // ws(s):// is the same endpoint: the upgrade starts as HTTP(S).
    let scheme = match url.scheme() {
        "ws" => Some("http"),
        "wss" => Some("https"),
        _ => None,
    };
    if let Some(scheme) = scheme {
        url.set_scheme(scheme)
            .map_err(|()| error("definition", "invalid URL"))?;
    }
    egress
        .policy
        .check_url(&url)
        .map_err(|b| error("egress", b.0))?;
    let client = egress
        .websocket_client()
        .map_err(|e| error("http", format!("the WebSocket client didn't start: {e}")))?;

    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).expect("the OS random source works");
    let key = STANDARD.encode(nonce);
    let mut request = client.get(url);
    for (name, value) in &spec.headers {
        // The handshake's own headers are ours to set.
        if is_handshake_header(name) {
            continue;
        }
        request = request.header(name.as_str(), value.as_str());
    }
    let response = request
        .header(reqwest::header::CONNECTION, "Upgrade")
        .header(reqwest::header::UPGRADE, "websocket")
        .header(reqwest::header::SEC_WEBSOCKET_VERSION, "13")
        .header(reqwest::header::SEC_WEBSOCKET_KEY, &key)
        .header(reqwest::header::SEC_WEBSOCKET_PROTOCOL, PROTOCOL)
        .timeout(Duration::from_secs(ACK_SECONDS + 5))
        .send()
        .await
        .map_err(crate::http::classify)?;

    let status = response.status().as_u16();
    if status != 101 {
        let mut failure = error(
            "http",
            format!("the server responded {status}, not upgrading to a WebSocket"),
        );
        failure["status"] = json!(status);
        return Err(failure);
    }
    let header = |name: reqwest::header::HeaderName| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    if header(reqwest::header::SEC_WEBSOCKET_ACCEPT).as_deref() != Some(&accept_of(&key)) {
        return Err(error(
            "http",
            "the server's WebSocket handshake is invalid (Sec-WebSocket-Accept)",
        ));
    }
    let protocol = header(reqwest::header::SEC_WEBSOCKET_PROTOCOL);
    if protocol.as_deref() != Some(PROTOCOL) {
        return Err(error(
            "graphql",
            format!(
                "the server doesn't speak {PROTOCOL} (it chose {}): older servers' \
                 subscriptions-transport-ws isn't supported",
                protocol.as_deref().unwrap_or("none")
            ),
        ));
    }
    let upgraded = response
        .upgrade()
        .await
        .map_err(|e| error("http", format!("the WebSocket didn't open: {e}")))?;
    let limit = egress.max_response_bytes();
    let config = WebSocketConfig::default()
        .max_message_size(Some(limit))
        .max_frame_size(Some(limit));
    Ok(WebSocketStream::from_raw_socket(upgraded, Role::Client, Some(config)).await)
}

/// Whether a header is one the handshake sets itself.
fn is_handshake_header(name: &str) -> bool {
    [
        "connection",
        "upgrade",
        "sec-websocket-version",
        "sec-websocket-key",
        "sec-websocket-protocol",
        "sec-websocket-extensions",
        "accept",
        "content-type",
        "content-length",
    ]
    .iter()
    .any(|h| name.eq_ignore_ascii_case(h))
}

/// The Sec-WebSocket-Accept a server must answer `key` with.
fn accept_of(key: &str) -> String {
    let digest = <sha1::Sha1 as sha1::Digest>::digest(format!("{key}{ACCEPT_GUID}").as_bytes());
    STANDARD.encode(digest)
}

async fn send(socket: &mut Socket, message: &Json) -> Result<(), Json> {
    socket
        .send(Message::text(message.to_string()))
        .await
        .map_err(|e| error("http", format!("the WebSocket closed: {e}")))
}

/// The next protocol message, or `None` at `deadline`. The connection
/// closing is an error, unless it's after a `complete`.
async fn next(socket: &mut Socket, deadline: Instant) -> Result<Option<Json>, Json> {
    loop {
        let Ok(frame) = timeout_at(deadline, socket.next()).await else {
            return Ok(None);
        };
        let text = match frame {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Binary(_))) => {
                return Err(error("graphql", "the server sent a binary message"));
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => continue,
            Some(Ok(Message::Close(frame))) => {
                let why = frame.map_or_else(String::new, |f| {
                    format!("{} {}", u16::from(f.code), f.reason)
                });
                return Err(error(
                    "graphql",
                    format!("the server closed the subscription {why}")
                        .trim_end()
                        .to_owned(),
                ));
            }
            Some(Err(e)) => return Err(error("http", format!("the WebSocket failed: {e}"))),
            None => return Err(error("graphql", "the server closed the subscription")),
        };
        return serde_json::from_str(text.as_str())
            .map(Some)
            .map_err(|_| error("graphql", "the server sent a message that isn't JSON"));
    }
}

fn unexpected(message: &Json) -> Json {
    let kind = message["type"].as_str().unwrap_or("untyped");
    error(
        "graphql",
        format!("the server sent an unexpected {kind} message"),
    )
}

/// A `graphql` failure with the server's errors.
fn failure(errors: &[Json], fallback: &str) -> Json {
    let message = errors
        .first()
        .and_then(|e| e["message"].as_str())
        .map_or_else(|| fallback.to_owned(), |m| format!("{fallback}: {m}"));
    let mut failure = error("graphql", message);
    failure["errors"] = Json::Array(errors.iter().take(MAX_ERRORS).cloned().collect());
    failure
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accept_is_rfc_6455s() {
        // The RFC's own example.
        assert_eq!(
            accept_of("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn bounds_default_and_clamp() {
        let sub = |events, seconds| GraphqlSubscription {
            events,
            seconds,
            init: None,
        };
        assert_eq!(bounds(&sub(None, None)), (1, 30));
        assert_eq!(bounds(&sub(Some(5000), Some(999))), (1000, 120));
        assert_eq!(bounds(&sub(Some(0), Some(0))), (1, 1));
    }

    #[test]
    fn handshake_headers_are_ours() {
        assert!(is_handshake_header("Sec-WebSocket-Key"));
        assert!(is_handshake_header("upgrade"));
        assert!(!is_handshake_header("Authorization"));
    }
}
