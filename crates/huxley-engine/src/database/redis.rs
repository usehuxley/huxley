//! Redis and Valkey (ADR-143): `redis.command`, through Huxley's own small
//! RESP client.
//!
//! - Only allowlisted commands are sent (`huxley_hwf::REDIS_COMMANDS`), as
//!   one array of bulk strings: an argument can never become a second
//!   command. None of them change the connection's state, so a pooled
//!   connection is as it was opened (signed in, its database selected).
//! - The socket is Huxley's, to a checked address (the egress policy), and
//!   so is the TLS (rustls, verifying the host name against the public
//!   roots or the database's CA).
//! - `HELLO 3` (RESP3, signing in at the same time), falling back to
//!   `AUTH` and RESP2 on servers before Redis 6.
//! - Replies are read within the instance's response size limit.
//! - **Redis Cluster** (and cluster-mode `ElastiCache`, `MemoryDB`, Azure
//!   Cache for Redis Enterprise/clustered): a server that says it's in
//!   cluster mode (`HELLO`'s `mode`) has its slot map read with
//!   `CLUSTER SLOTS` (kept a minute), and a command with a key goes to the
//!   node owning the key's hash slot. `MOVED` and `ASK` redirects are
//!   followed (a few at most); every node is connected to like the first,
//!   its address checked against the egress policy and signed in the same
//!   way, so a cluster can't send Huxley somewhere the policy refuses.
//! - **Cluster-wide `SCAN`**: on a cluster, `SCAN` walks every master's
//!   keys in turn (ordered by their first slot). Its cursor is
//!   `<slot>:<cursor>`, the node's first slot and that node's own cursor,
//!   and `0` once the last node is done.
//! - **Redis Sentinel** (`database.redis.sentinel`): the URL's host and
//!   any other Sentinels listed are asked (`SENTINEL
//!   GET-MASTER-ADDR-BY-NAME`) where the master is, kept a little while
//!   and asked again after a failover (a `READONLY` reply, or a master
//!   that can't be reached). Sentinels are signed in to without the
//!   connection's credentials, then with them if the Sentinel asks.
//! - **Replica reads** (`database.redis.read_from: replica`): read-only
//!   commands go to one of the slot's replicas (after `READONLY`) on a
//!   cluster, or to a replica Sentinel reports healthy; writes go to the
//!   master, and with no replica, so do reads. Every address a cluster or
//!   Sentinel gives is checked against the egress policy like the URL's.
//! - `auth: entra` (Azure Cache for Redis): the connection's `db_user`
//!   (the app's object ID, as the cache's access policy names it) signs in
//!   with an Entra token as the password. The cache closes a connection
//!   when its token expires, so one isn't reused past that.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_hwf::{DatabaseFamily, RedisAccess, RedisReply, redis_command};
use huxley_integrations::database::{self as db, Credential, Profile, ReadFrom, TlsMode};
use serde_json::{Map, Number, Value as Json, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufStream};
use tokio_rustls::rustls::{self, pki_types::ServerName};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{Target, scrub, statement_timeout};
use crate::walk::error;
use crate::{Engine, EngineResult};

/// The most a `SCAN`'s `COUNT` may ask for.
const MAX_SCAN_COUNT: u64 = 1000;
/// How deeply replies may nest.
const MAX_DEPTH: usize = 8;

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// A signed-in connection to a Redis server.
pub(crate) struct RedisConn {
    io: BufStream<Box<dyn Io>>,
    /// Whether the server speaks RESP3 (after `HELLO 3`).
    resp3: bool,
    /// What the server said it is, e.g. `Redis 7.4.1`.
    server: String,
    /// Whether the server said it's a cluster node.
    cluster: bool,
    /// When the token it signed in with expires (`auth: entra`).
    expires: Option<std::time::Instant>,
    /// The agent device its tunnel goes through, when routed: it's
    /// pooled for that device only.
    device: Option<Uuid>,
    /// Its tunnel's state, when routed (sc-430).
    tunnel: Option<huxley_agent_gateway::tunnels::Ended>,
}

/// How many `MOVED` or `ASK` redirects a step follows.
const MAX_REDIRECTS: usize = 5;
/// How long a cluster's slot map is kept.
const SLOTS_KEPT: std::time::Duration = std::time::Duration::from_secs(60);
/// The number of hash slots in a cluster.
const SLOTS: u16 = 16384;
/// How long where Sentinel says the master and replicas are is kept.
const SENTINEL_KEPT: std::time::Duration = std::time::Duration::from_secs(30);

/// A server's address, and whether it's a replica read from (a cluster
/// replica's connection is put in `READONLY` mode, so it's pooled apart).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Node {
    host: String,
    port: u16,
    replica: bool,
}

impl Node {
    /// The node the database's URL names.
    fn seed(target: &Target) -> Self {
        Self {
            host: target.at.host.clone(),
            port: target.at.port,
            replica: false,
        }
    }

    fn at(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            replica: false,
        }
    }

    fn into_replica(mut self) -> Self {
        self.replica = true;
        self
    }

    fn to_json(&self) -> Json {
        json!([self.host, self.port])
    }

    fn of_json(v: &Json) -> Option<Self> {
        Some(Self::at(
            v[0].as_str()?,
            u16::try_from(v[1].as_u64()?).ok()?,
        ))
    }
}

/// One of `list`, at random (to spread reads over replicas).
fn any_of(list: &[Node]) -> Option<Node> {
    if list.is_empty() {
        return None;
    }
    let mut b = [0u8; 2];
    getrandom::fill(&mut b).expect("the OS random source works");
    Some(list[usize::from(u16::from_le_bytes(b)) % list.len()].clone())
}

/// A key's hash slot: CRC16 (XMODEM) of the key, or of its `{hash tag}`
/// when it has a non-empty one, modulo 16384.
fn slot(key: &[u8]) -> u16 {
    let tagged = key.iter().position(|&b| b == b'{').and_then(|open| {
        let rest = &key[open + 1..];
        rest.iter()
            .position(|&b| b == b'}')
            .filter(|&len| len > 0)
            .map(|len| &rest[..len])
    });
    crc16(tagged.unwrap_or(key)) % SLOTS
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x1021
            };
        }
    }
    crc
}

/// The key a command is routed by in a cluster: its first argument,
/// except for commands without one.
fn routing_key(parts: &[Vec<u8>]) -> Option<&[u8]> {
    let name = std::str::from_utf8(parts.first()?).ok()?;
    if ["SCAN", "PING", "PUBLISH"]
        .iter()
        .any(|n| n.eq_ignore_ascii_case(name))
    {
        return None;
    }
    parts.get(1).map(Vec::as_slice)
}

/// A cluster redirect in an error reply.
#[derive(Debug, PartialEq, Eq)]
enum Redirect {
    /// The slot lives on another node now.
    Moved(Node),
    /// The slot is moving: ask that node, once (after `ASKING`).
    Ask(Node),
}

/// Reads `MOVED <slot> <host>:<port>` or `ASK …`. An empty host (the
/// server doesn't know its own name) means the host first connected to.
fn redirect(message: &str, seed: &Node) -> Option<Redirect> {
    let mut words = message.split_whitespace();
    let kind = words.next()?;
    words.next()?.parse::<u16>().ok()?;
    let (host, port) = words.next()?.rsplit_once(':')?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let node = Node::at(
        if host.is_empty() || host == "?" {
            seed.host.clone()
        } else {
            host.to_owned()
        },
        port.parse().ok()?,
    );
    match kind {
        "MOVED" => Some(Redirect::Moved(node)),
        "ASK" => Some(Redirect::Ask(node)),
        _ => None,
    }
}

/// A `CLUSTER SLOTS` reply as `[[first, last, host, port, [[host,
/// port], …]], …]` (each range's master and replicas), for the cache.
fn slot_map(reply: Reply, seed: &Node) -> Option<Json> {
    let address = |node: Reply| -> Option<(String, i64)> {
        let Reply::Array(node) = node else {
            return None;
        };
        let mut node = node.into_iter();
        let host = match node.next()? {
            Reply::Bytes(b) => String::from_utf8(b).ok()?,
            Reply::Status(s) => s,
            _ => return None,
        };
        let Some(Reply::Int(port)) = node.next() else {
            return None;
        };
        let host = if host.is_empty() || host == "?" {
            seed.host.clone()
        } else {
            host
        };
        Some((host, port))
    };
    let Reply::Array(ranges) = reply else {
        return None;
    };
    let mut map = Vec::new();
    for range in ranges {
        let Reply::Array(items) = range else {
            return None;
        };
        let mut items = items.into_iter();
        let (Some(Reply::Int(first)), Some(Reply::Int(last)), Some(master)) =
            (items.next(), items.next(), items.next())
        else {
            return None;
        };
        let (host, port) = address(master)?;
        let replicas: Vec<Json> = items
            .filter_map(address)
            .map(|(h, p)| json!([h, p]))
            .collect();
        map.push(json!([first, last, host, port, replicas]));
    }
    (!map.is_empty()).then_some(Json::Array(map))
}

/// The range of a cached map holding `slot`.
fn range_of(map: &Json, slot: u16) -> Option<&Json> {
    map.as_array()?.iter().find(|range| {
        let (Some(first), Some(last)) = (range[0].as_u64(), range[1].as_u64()) else {
            return false;
        };
        (first..=last).contains(&u64::from(slot))
    })
}

/// The node owning `slot` in a cached map.
fn owner(map: &Json, slot: u16) -> Option<Node> {
    let range = range_of(map, slot)?;
    Some(Node::at(
        range[2].as_str()?,
        u16::try_from(range[3].as_u64()?).ok()?,
    ))
}

/// The replicas of `slot`'s master in a cached map.
fn replicas_of(map: &Json, slot: u16) -> Vec<Node> {
    range_of(map, slot)
        .and_then(|r| r[4].as_array())
        .map_or_default(|list| list.iter().filter_map(Node::of_json).collect())
}

/// A cluster's masters in the order a `SCAN` walks them: by the first
/// slot each owns, with that slot.
fn masters(map: &Json) -> Vec<(u16, Node)> {
    let mut out: Vec<(u16, Node)> = Vec::new();
    for range in map.as_array().into_iter().flatten() {
        let Some(first) = range[0].as_u64().and_then(|f| u16::try_from(f).ok()) else {
            continue;
        };
        let Some(node) = owner(map, first) else {
            continue;
        };
        match out.iter_mut().find(|(_, n)| *n == node) {
            Some(entry) => entry.0 = entry.0.min(first),
            None => out.push((first, node)),
        }
    }
    out.sort_by_key(|(first, _)| *first);
    out
}

/// A cluster `SCAN`'s cursor: `0` (the start) or `<slot>:<cursor>`.
fn cluster_cursor(text: &str) -> Option<(Option<u16>, String)> {
    if text == "0" {
        return Some((None, "0".into()));
    }
    let (slot, cursor) = text.split_once(':')?;
    let slot = slot.parse::<u16>().ok().filter(|s| *s < SLOTS)?;
    (!cursor.is_empty() && cursor.bytes().all(|b| b.is_ascii_digit()))
        .then(|| (Some(slot), cursor.to_owned()))
}

/// The cursor a cluster `SCAN` gives back, from the node's own: the same
/// node again, the next node from its start, or `0` when the last is done.
fn next_cursor(nodes: &[(u16, Node)], at: usize, node_cursor: &str) -> String {
    if node_cursor != "0" {
        return format!("{}:{node_cursor}", nodes[at].0);
    }
    nodes
        .get(at + 1)
        .map_or_else(|| "0".to_owned(), |(first, _)| format!("{first}:0"))
}

/// A `SENTINEL REPLICAS` reply's healthy replicas: up, not flagged down
/// or disconnected, with their link to the master up.
fn healthy_replicas(reply: Reply) -> Vec<Node> {
    let Reply::Array(list) = reply else {
        return Vec::new();
    };
    list.into_iter()
        .filter_map(|entry| {
            let fields: Vec<(String, String)> = match entry {
                Reply::Map(pairs) => pairs
                    .into_iter()
                    .map(|(k, v)| (key_text(k), key_text(v)))
                    .collect(),
                Reply::Array(flat) => {
                    let mut out = Vec::new();
                    let mut flat = flat.into_iter();
                    while let (Some(k), Some(v)) = (flat.next(), flat.next()) {
                        out.push((key_text(k), key_text(v)));
                    }
                    out
                }
                _ => return None,
            };
            let field = |name: &str| {
                fields
                    .iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v.as_str())
            };
            let flags = field("flags").unwrap_or_default();
            let down = flags
                .split(',')
                .any(|f| matches!(f, "s_down" | "o_down" | "disconnected"));
            if down || field("master-link-status") != Some("ok") {
                return None;
            }
            Some(Node::at(field("ip")?, field("port")?.parse().ok()?).into_replica())
        })
        .collect()
}

impl super::Pooled for RedisConn {
    fn gone(&mut self) -> bool {
        if self
            .tunnel
            .as_ref()
            .is_some_and(huxley_agent_gateway::tunnels::Ended::is_ended)
        {
            return true;
        }
        // An idle connection is owed nothing: if anything can be read now
        // (the end of the stream after the server restarted, timed it out
        // or killed it, an error, or bytes it sent before closing), it's
        // not one to send a command on (sc-434). Looked at without waiting.
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        tokio::io::AsyncBufRead::poll_fill_buf(std::pin::Pin::new(&mut self.io), &mut cx).is_ready()
    }
}

impl RedisConn {
    /// Whether it may still be used for a step: not near its token's end.
    fn usable(&self) -> bool {
        self.expires.is_none_or(|until| {
            until > std::time::Instant::now() + std::time::Duration::from_secs(60)
        })
    }
}

/// A reply, as read.
#[derive(Debug, Clone, PartialEq)]
enum Reply {
    Nil,
    Int(i64),
    Double(f64),
    Bool(bool),
    Bytes(Vec<u8>),
    /// A simple string (`+OK`) or verbatim string.
    Status(String),
    /// An error reply: `ERR …`, `WRONGTYPE …`.
    Error(String),
    Array(Vec<Reply>),
    Map(Vec<(Reply, Reply)>),
}

/// Why reading failed.
enum ReadError {
    Io(std::io::Error),
    TooLarge,
    Protocol(String),
}

impl From<std::io::Error> for ReadError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Reads one reply, counting its bytes against `budget`.
async fn read_reply(
    io: &mut BufStream<Box<dyn Io>>,
    budget: &mut usize,
    depth: usize,
) -> Result<Reply, ReadError> {
    if depth > MAX_DEPTH {
        return Err(ReadError::Protocol("the reply nests too deeply".into()));
    }
    let mut line = Vec::new();
    // A header line is short; a bulk string's length comes first.
    let n = (&mut *io)
        .take(64 * 1024)
        .read_until(b'\n', &mut line)
        .await?;
    if n == 0 {
        return Err(ReadError::Io(std::io::ErrorKind::UnexpectedEof.into()));
    }
    spend(budget, n)?;
    if !line.ends_with(b"\r\n") || line.len() < 3 {
        return Err(ReadError::Protocol("a malformed reply".into()));
    }
    let kind = line[0];
    let rest = String::from_utf8_lossy(&line[1..line.len() - 2]).into_owned();
    let number = |text: &str| -> Result<i64, ReadError> {
        text.parse()
            .map_err(|_| ReadError::Protocol(format!("a bad number {text:?}")))
    };
    Ok(match kind {
        b'+' => Reply::Status(rest),
        b'-' => Reply::Error(rest),
        b':' => Reply::Int(number(&rest)?),
        b'(' => match rest.parse::<i64>() {
            Ok(i) => Reply::Int(i),
            // A big number past i64: as text.
            Err(_) => Reply::Status(rest),
        },
        b',' => Reply::Double(match rest.as_str() {
            "inf" => f64::INFINITY,
            "-inf" => f64::NEG_INFINITY,
            other => other
                .parse()
                .map_err(|_| ReadError::Protocol(format!("a bad double {other:?}")))?,
        }),
        b'#' => Reply::Bool(rest == "t"),
        b'_' => Reply::Nil,
        b'$' | b'=' | b'!' => {
            let len = number(&rest)?;
            if len < 0 {
                return Ok(Reply::Nil);
            }
            let len = usize::try_from(len).map_err(|_| ReadError::TooLarge)?;
            spend(budget, len + 2)?;
            let mut data = vec![0; len + 2];
            io.read_exact(&mut data).await?;
            data.truncate(len);
            match kind {
                // A verbatim string starts with its format: `txt:`.
                b'=' => Reply::Status(
                    String::from_utf8_lossy(data.get(4..).unwrap_or_default()).into_owned(),
                ),
                b'!' => Reply::Error(String::from_utf8_lossy(&data).into_owned()),
                _ => Reply::Bytes(data),
            }
        }
        b'*' | b'~' | b'>' => {
            let len = number(&rest)?;
            if len < 0 {
                return Ok(Reply::Nil);
            }
            let len = usize::try_from(len).map_err(|_| ReadError::TooLarge)?;
            spend(budget, len)?;
            let mut items = Vec::with_capacity(len.min(1024));
            for _ in 0..len {
                items.push(Box::pin(read_reply(io, budget, depth + 1)).await?);
            }
            Reply::Array(items)
        }
        b'%' | b'|' => {
            let len = number(&rest)?;
            let len = usize::try_from(len).map_err(|_| ReadError::TooLarge)?;
            spend(budget, len)?;
            let mut pairs = Vec::with_capacity(len.min(1024));
            for _ in 0..len {
                let k = Box::pin(read_reply(io, budget, depth + 1)).await?;
                let v = Box::pin(read_reply(io, budget, depth + 1)).await?;
                pairs.push((k, v));
            }
            if kind == b'|' {
                // Attributes come before the reply they describe.
                return Box::pin(read_reply(io, budget, depth)).await;
            }
            Reply::Map(pairs)
        }
        other => {
            return Err(ReadError::Protocol(format!(
                "an unknown reply type {:?}",
                char::from(other)
            )));
        }
    })
}

fn spend(budget: &mut usize, n: usize) -> Result<(), ReadError> {
    *budget = budget.checked_sub(n).ok_or(ReadError::TooLarge)?;
    Ok(())
}

/// A command as RESP: an array of bulk strings.
fn encode(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = format!("*{}\r\n", parts.len()).into_bytes();
    for part in parts {
        out.extend_from_slice(format!("${}\r\n", part.len()).as_bytes());
        out.extend_from_slice(part);
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// A step argument as the bytes Redis gets: strings as they are, numbers
/// and booleans as text, objects and lists as JSON.
fn argument(index: usize, value: &Json) -> Result<Vec<u8>, Json> {
    match value {
        Json::Null => Err(error(
            "definition",
            format!("argument {} is null: Redis arguments are text", index + 1),
        )),
        Json::String(s) => Ok(s.clone().into_bytes()),
        Json::Bool(b) => Ok(if *b { b"1".to_vec() } else { b"0".to_vec() }),
        Json::Number(n) => Ok(n.to_string().into_bytes()),
        other => Ok(other.to_string().into_bytes()),
    }
}

/// Bytes as JSON: text when it's UTF-8, else `{"base64": …}`.
fn bytes(data: Vec<u8>) -> Json {
    match String::from_utf8(data) {
        Ok(text) => Json::String(text),
        Err(e) => json!({ "base64": STANDARD.encode(e.into_bytes()) }),
    }
}

fn key_text(reply: Reply) -> String {
    match reply {
        Reply::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
        Reply::Status(s) => s,
        Reply::Int(i) => i.to_string(),
        other => to_json(other).to_string(),
    }
}

/// A reply as JSON.
fn to_json(reply: Reply) -> Json {
    match reply {
        Reply::Nil => Json::Null,
        Reply::Int(i) => json!(i),
        Reply::Double(f) => Number::from_f64(f).map_or_else(|| json!(f.to_string()), Json::Number),
        Reply::Bool(b) => json!(b),
        Reply::Bytes(b) => bytes(b),
        Reply::Status(s) | Reply::Error(s) => json!(s),
        Reply::Array(items) => Json::Array(items.into_iter().map(to_json).collect()),
        Reply::Map(pairs) => Json::Object(
            pairs
                .into_iter()
                .map(|(k, v)| (key_text(k), to_json(v)))
                .collect::<Map<_, _>>(),
        ),
    }
}

/// A flat `[field, value, …]` list as an object (RESP2's `HGETALL`).
fn pairs(reply: Reply) -> Json {
    match reply {
        Reply::Array(items) if items.len() % 2 == 0 => {
            let mut object = Map::new();
            let mut items = items.into_iter();
            while let (Some(k), Some(v)) = (items.next(), items.next()) {
                object.insert(key_text(k), to_json(v));
            }
            Json::Object(object)
        }
        other => to_json(other),
    }
}

/// The failure for an error reply.
fn reply_error(message: &str, target: &Target) -> Json {
    let code = message
        .split_whitespace()
        .next()
        .unwrap_or("ERR")
        .to_owned();
    // Redis before 6 says `ERR invalid password`.
    let kind = match code.as_str() {
        "NOAUTH" | "WRONGPASS" | "NOPERM" => "auth",
        _ if message.contains("invalid password") || message.contains("no password is set") => {
            "auth"
        }
        _ => "database",
    };
    let mut failure = error(kind, scrub(message, target));
    failure["code"] = json!(code);
    failure
}

fn read_error(e: ReadError, max_bytes: usize) -> Json {
    match e {
        ReadError::Io(e) => error("connection", format!("the connection to Redis failed: {e}")),
        ReadError::TooLarge => error(
            "too_large",
            format!("the reply is larger than the {max_bytes} bytes a step may get"),
        ),
        ReadError::Protocol(m) => error("connection", format!("Redis sent {m}")),
    }
}

impl RedisConn {
    /// Sends one command and reads its reply.
    async fn call(&mut self, parts: &[Vec<u8>], max_bytes: usize) -> Result<Reply, ReadError> {
        self.io.write_all(&encode(parts)).await?;
        self.io.flush().await?;
        let mut budget = max_bytes;
        loop {
            let reply = read_reply(&mut self.io, &mut budget, 0).await?;
            // RESP3 pushes (`>`) aren't replies; none are subscribed, but
            // skip any (e.g. client-side caching invalidations).
            if self.resp3
                && let Reply::Array(items) = &reply
                && matches!(items.first(), Some(Reply::Bytes(b)) if b == b"invalidate")
            {
                continue;
            }
            return Ok(reply);
        }
    }
}

/// The TLS client settings for a target.
fn tls_config(profile: &Profile) -> Result<rustls::ClientConfig, Json> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| error("connection", format!("TLS: {e}")))?;
    let config = if profile.tls == TlsMode::Require {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerify(provider)))
            .with_no_client_auth()
    } else {
        let roots = match &profile.tls_ca {
            Some(pem) => {
                use rustls::pki_types::{CertificateDer, pem::PemObject as _};
                let mut store = rustls::RootCertStore::empty();
                for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
                    let cert =
                        cert.map_err(|e| error("connection", format!("the CA certificate: {e}")))?;
                    store
                        .add(cert)
                        .map_err(|e| error("connection", format!("the CA certificate: {e}")))?;
                }
                store
            }
            None => {
                rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
            }
        };
        builder.with_root_certificates(roots).with_no_client_auth()
    };
    Ok(config)
}

/// TLS without checking the certificate (`tls: require`): still encrypted,
/// and still checking the handshake's signatures.
#[derive(Debug)]
struct NoVerify(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Whether the target uses TLS: `rediss://` always does.
fn uses_tls(target: &Target) -> bool {
    target.url.trim_start().starts_with("rediss:") || target.profile.tls != TlsMode::Disable
}

/// Where a Sentinel says the master and its healthy replicas are.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sentinel {
    master: Node,
    replicas: Vec<Node>,
}

/// Connects to `node` of the target (a cluster node, or the URL's host)
/// and signs in. A node given as an IP address has its certificate
/// checked against the URL's host name, as managed clusters (Azure Cache
/// for Redis) expect.
async fn connect_at(engine: &Engine, target: &Target, node: &Node) -> Result<RedisConn, Json> {
    let mut conn = open(engine, target, node).await?;
    tokio::time::timeout(
        super::CONNECT_TIMEOUT,
        sign_in(&mut conn, target, engine, true),
    )
    .await
    .map_err(|_| error("timeout", "signing in to Redis timed out"))??;
    if node.replica && conn.cluster {
        // A cluster replica serves reads only after READONLY.
        let max = engine.egress.max_response_bytes();
        if let Reply::Error(e) = conn
            .call(&[b"READONLY".to_vec()], max)
            .await
            .map_err(|e| read_error(e, max))?
        {
            return Err(reply_error(&e, target));
        }
    }
    Ok(conn)
}

/// Connects to a Sentinel: without the connection's credentials, or with
/// them (`with_login`) when the Sentinel asks for a password.
async fn connect_sentinel(
    engine: &Engine,
    target: &Target,
    node: &Node,
    with_login: bool,
) -> Result<RedisConn, Json> {
    let mut conn = open(engine, target, node).await?;
    tokio::time::timeout(
        super::CONNECT_TIMEOUT,
        sign_in(&mut conn, target, engine, with_login),
    )
    .await
    .map_err(|_| error("timeout", "signing in to Redis Sentinel timed out"))??;
    Ok(conn)
}

/// A TCP (or TLS) connection to `node`, its address checked against the
/// egress policy; not signed in yet.
async fn open(engine: &Engine, target: &Target, node: &Node) -> Result<RedisConn, Json> {
    let mut at = target.at.clone();
    at.host.clone_from(&node.host);
    at.port = node.port;
    let tcp = super::connect_stream(engine, target, &at).await?;
    let device = tcp.device();
    let tunnel = tcp.ended();
    let tls_name = if node.host.parse::<std::net::IpAddr>().is_ok() {
        target.at.host.clone()
    } else {
        node.host.clone()
    };
    let io: Box<dyn Io> = if uses_tls(target) {
        let mut profile = target.profile.clone();
        if profile.tls == TlsMode::Disable {
            profile.tls = TlsMode::Verify;
        }
        let config = tls_config(&profile)?;
        let name = ServerName::try_from(tls_name.clone())
            .map_err(|_| error("connection", format!("{tls_name:?} isn't a host name")))?;
        let tls = tokio::time::timeout(
            super::CONNECT_TIMEOUT,
            tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, tcp),
        )
        .await
        .map_err(|_| error("timeout", "the TLS handshake timed out"))?
        .map_err(|e| {
            error(
                "connection",
                format!("TLS: {}", scrub(&e.to_string(), target)),
            )
        })?;
        Box::new(tls)
    } else {
        Box::new(tcp)
    };
    Ok(RedisConn {
        io: BufStream::new(io),
        resp3: false,
        server: "Redis".into(),
        cluster: false,
        expires: None,
        device,
        tunnel,
    })
}

/// The user and password to sign in with: the connection's, or (`auth:
/// entra`) its `db_user` and an Entra token, with when that expires.
async fn credentials(
    engine: &Engine,
    target: &Target,
) -> Result<(String, Zeroizing<String>, Option<std::time::Instant>), Json> {
    match super::azure::chosen(target)? {
        None => Ok((target.username.clone(), target.password.clone(), None)),
        Some(Credential::Entra) => {
            if !uses_tls(target) {
                return Err(error(
                    "connection",
                    "signing in with a token needs TLS: set TLS to Verify (or Require)",
                ));
            }
            let user = target.settings[db::DB_USER_SETTING]
                .as_str()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .ok_or_else(|| {
                    error(
                        "connection",
                        "auth entra needs the user to sign in as: the app's object (principal) ID, in the connection's db_user setting",
                    )
                })?
                .to_owned();
            let (token, until) =
                super::azure::entra_token(engine, target, super::azure::REDIS_SCOPE).await?;
            Ok((user, token, Some(until)))
        }
        Some(other) => Err(error(
            "connection",
            format!("Redis doesn't sign in with auth {other:?}"),
        )),
    }
}

/// Signs in (`HELLO 3`, or `AUTH` before Redis 6) and selects the
/// database. Without `with_login` (a Sentinel), no credentials are sent and
/// no database is selected.
async fn sign_in(
    conn: &mut RedisConn,
    target: &Target,
    engine: &Engine,
    with_login: bool,
) -> Result<(), Json> {
    let max = engine.egress.max_response_bytes();
    let (user, password, expires) = if with_login {
        credentials(engine, target).await?
    } else {
        (String::new(), Zeroizing::new(String::new()), None)
    };
    conn.expires = expires;
    let password = password.as_str();
    let user = if user.is_empty() {
        "default"
    } else {
        user.as_str()
    };
    let mut hello = vec![b"HELLO".to_vec(), b"3".to_vec()];
    if !password.is_empty() {
        hello.extend([
            b"AUTH".to_vec(),
            user.as_bytes().to_vec(),
            password.as_bytes().to_vec(),
        ]);
    }
    hello.extend([b"SETNAME".to_vec(), b"Huxley".to_vec()]);
    match conn
        .call(&hello, max)
        .await
        .map_err(|e| read_error(e, max))?
    {
        Reply::Map(info) => {
            conn.resp3 = true;
            let field = |name: &str| {
                info.iter()
                    .find(|(k, _)| key_text(k.clone()) == name)
                    .map(|(_, v)| key_text(v.clone()))
            };
            let product = match field("server").as_deref() {
                Some("valkey") => "Valkey",
                _ => "Redis",
            };
            conn.server = match field("version") {
                Some(v) => format!("{product} {v}"),
                None => product.to_owned(),
            };
            conn.cluster = field("mode").as_deref() == Some("cluster");
        }
        // Before Redis 6: no HELLO. Sign in with AUTH, and speak RESP2.
        Reply::Error(e) if e.contains("unknown command") || e.contains("ERR unknown") => {
            if !password.is_empty() {
                let mut auth = vec![b"AUTH".to_vec()];
                if user != "default" {
                    auth.push(user.as_bytes().to_vec());
                }
                auth.push(password.as_bytes().to_vec());
                if let Reply::Error(e) = conn
                    .call(&auth, max)
                    .await
                    .map_err(|e| read_error(e, max))?
                {
                    return Err(reply_error(&e, target));
                }
            }
        }
        Reply::Error(e) => return Err(reply_error(&e, target)),
        _ => {}
    }
    if let Some(db) = &target.at.database
        && db != "0"
        && with_login
        && !is_sentinel(target)
    {
        let select = [b"SELECT".to_vec(), db.as_bytes().to_vec()];
        if let Reply::Error(e) = conn
            .call(&select, max)
            .await
            .map_err(|e| read_error(e, max))?
        {
            return Err(reply_error(&e, target));
        }
    }
    Ok(())
}

/// Whether the database's URL names Sentinels rather than a server.
fn is_sentinel(target: &Target) -> bool {
    sentinel_master(target).is_some()
}

fn sentinel_master(target: &Target) -> Option<&str> {
    target
        .profile
        .redis
        .as_ref()
        .and_then(|r| r.sentinel_master.as_deref())
}

/// What Test Connection shows: the server and its version.
pub(crate) async fn ping(engine: &Engine, target: &Target) -> Result<String, Json> {
    let node = if is_sentinel(target) {
        engine.sentinel(target, true).await?.master
    } else {
        Node::seed(target)
    };
    let mut conn = Box::pin(connect_at(engine, target, &node)).await?;
    let max = engine.egress.max_response_bytes();
    if !conn.resp3 {
        // RESP2 servers: the version from INFO.
        if let Ok(Reply::Bytes(info)) = conn
            .call(&[b"INFO".to_vec(), b"server".to_vec()], max)
            .await
        {
            let text = String::from_utf8_lossy(&info);
            let field = |name: &str| {
                text.lines()
                    .find_map(|l| l.strip_prefix(name))
                    .map(|v| v.trim().to_owned())
            };
            conn.server = match (field("valkey_version:"), field("redis_version:")) {
                (Some(v), _) => format!("Valkey {v}"),
                (None, Some(v)) => format!("Redis {v}"),
                _ => conn.server.clone(),
            };
        }
    }
    match conn.call(&[b"PING".to_vec()], max).await {
        Ok(Reply::Error(e)) => Err(reply_error(&e, target)),
        Ok(_) if conn.cluster => Ok(format!("{} (cluster)", conn.server)),
        Ok(_) if is_sentinel(target) => Ok(format!(
            "{} (Sentinel master {} at {}:{})",
            conn.server,
            sentinel_master(target).unwrap_or_default(),
            node.host,
            node.port
        )),
        Ok(_) => Ok(conn.server),
        Err(e) => Err(read_error(e, max)),
    }
}

/// Checks a `SCAN`-style command's `COUNT`.
fn scan_count(name: &str, args: &[Vec<u8>]) -> Result<(), Json> {
    if !name.ends_with("SCAN") {
        return Ok(());
    }
    for pair in args.windows(2) {
        if pair[0].eq_ignore_ascii_case(b"COUNT") {
            let count = std::str::from_utf8(&pair[1])
                .ok()
                .and_then(|c| c.parse::<u64>().ok());
            if count.is_none_or(|c| c > MAX_SCAN_COUNT) {
                return Err(error(
                    "definition",
                    format!("{name}'s COUNT is at most {MAX_SCAN_COUNT}"),
                ));
            }
        }
    }
    Ok(())
}

impl Engine {
    /// Runs a `redis.command` step.
    #[allow(clippy::too_many_lines)] // finding the server, then the reply
    pub(crate) async fn redis_step(
        &self,
        run_id: Uuid,
        step_id: &str,
        org_id: Uuid,
        input: &Json,
    ) -> EngineResult<Result<Json, Json>> {
        let database = input["database"].as_str().unwrap_or_default();
        let Some(command) = input["command"].as_str().and_then(redis_command) else {
            return Ok(Err(error(
                "definition",
                format!(
                    "Huxley doesn't run the Redis command {:?}",
                    input["command"]
                ),
            )));
        };
        let mut parts = vec![command.name.as_bytes().to_vec()];
        match &input["args"] {
            Json::Null => {}
            Json::Array(list) => {
                for (i, value) in list.iter().enumerate() {
                    match argument(i, value) {
                        Ok(bytes) => parts.push(bytes),
                        Err(failure) => return Ok(Err(failure)),
                    }
                }
            }
            _ => return Ok(Err(error("definition", "args must be a list"))),
        }
        if let Err(failure) = scan_count(command.name, &parts[1..]) {
            return Ok(Err(failure));
        }
        let target = match self
            .database_target(
                Some(run_id),
                Some(step_id),
                org_id,
                DatabaseFamily::Redis,
                database,
                input["connection"].as_str(),
            )
            .await?
        {
            Ok(target) => target,
            Err(failure) => return Ok(Err(failure)),
        };
        if command.access == RedisAccess::Write && target.profile.read_only {
            return Ok(Err(error(
                "read_only",
                format!(
                    "{database:?} is read only: {} can't run on it",
                    command.name
                ),
            )));
        }
        let timeout = statement_timeout(&target.profile, input);
        let deadline = tokio::time::Instant::now() + timeout;
        let max = self.egress.max_response_bytes();
        let replica = command.access == RedisAccess::Read
            && target
                .profile
                .redis
                .as_ref()
                .is_some_and(|r| r.read_from == ReadFrom::Replica);
        let started = std::time::Instant::now();
        let mut tries = 0;
        let (node, conn, hops, outcome) = loop {
            tries += 1;
            let ran = self
                .redis_run(&target, &parts, replica, deadline, max)
                .await;
            // After a Sentinel failover: the old master refuses writes, or
            // is gone. Ask the Sentinels again, once.
            let failed_over = match &ran {
                Err(_) => true,
                Ok((_, _, _, Ok(Ok(Reply::Error(e))))) => e.starts_with("READONLY"),
                Ok(_) => false,
            };
            if is_sentinel(&target) && failed_over {
                self.forget_sentinel(&target);
                if tries < 2 {
                    continue;
                }
            }
            match ran {
                Ok(done) => break done,
                Err(failure) => return Ok(Err(failure)),
            }
        };
        tracing::debug!(
            connection = %target.connection_key,
            command = command.name,
            redirects = hops,
            replica = node.replica,
            millis = %started.elapsed().as_millis(),
            "redis step ran"
        );
        let key = node_key(&target, &node);
        Ok(match outcome {
            Ok(Ok(Reply::Error(e))) => {
                // An error reply leaves the connection usable.
                self.put_redis(&key, conn);
                Err(reply_error(&e, &target))
            }
            Ok(Ok(reply)) => {
                self.put_redis(&key, conn);
                let result = match command.reply {
                    RedisReply::Pairs => pairs(reply),
                    RedisReply::Plain => to_json(reply),
                };
                Ok(json!({ "result": result }))
            }
            // The connection is dropped: it may be mid-reply.
            Ok(Err(e)) => Err(read_error(e, max)),
            Err(_) => Err(error(
                "timeout",
                format!("Redis didn't answer within {}s", timeout.as_secs()),
            )),
        })
    }

    /// Finds the server for a command (the URL's, Sentinel's master or a
    /// replica, a cluster slot's node) and runs it there.
    #[allow(clippy::type_complexity)]
    async fn redis_run(
        &self,
        target: &Target,
        parts: &[Vec<u8>],
        replica: bool,
        deadline: tokio::time::Instant,
        max: usize,
    ) -> Result<
        (
            Node,
            RedisConn,
            usize,
            Result<Result<Reply, ReadError>, tokio::time::error::Elapsed>,
        ),
        Json,
    > {
        let start = if is_sentinel(target) {
            let found = self.sentinel(target, replica).await?;
            if replica {
                any_of(&found.replicas).unwrap_or(found.master)
            } else {
                found.master
            }
        } else {
            Node::seed(target)
        };
        let conn = self.redis_conn(target, &start).await?;
        let is_scan = parts
            .first()
            .is_some_and(|n| n.eq_ignore_ascii_case(b"SCAN"));
        if conn.cluster && is_scan {
            let (node, conn, outcome) = self
                .cluster_scan(target, start, conn, parts, replica, deadline, max)
                .await?;
            return Ok((node, conn, 0, outcome));
        }
        // A cluster: the node owning the key's slot.
        let (node, conn) = self
            .slot_owner(target, start, conn, parts, replica, deadline, max)
            .await?;
        self.follow(target, node, conn, parts, deadline, max).await
    }

    /// The cluster's slot map: cached, or read with `CLUSTER SLOTS` on
    /// `conn` (`None` if the user may not read it).
    async fn slot_map_of(
        &self,
        target: &Target,
        conn: &mut RedisConn,
        deadline: tokio::time::Instant,
        max: usize,
    ) -> Option<Json> {
        let cache_key = target.pool_key();
        if let Some(map) = self.databases.schemas.get(&cache_key, "redis:slots") {
            return Some(map);
        }
        if !conn.cluster {
            return None;
        }
        let read = [b"CLUSTER".to_vec(), b"SLOTS".to_vec()];
        if let Ok(Ok(reply)) = tokio::time::timeout_at(deadline, conn.call(&read, max)).await
            && let Some(found) = slot_map(reply, &Node::seed(target))
        {
            self.databases
                .schemas
                .put(&cache_key, "redis:slots", found.clone(), SLOTS_KEPT);
            return Some(found);
        }
        None
    }

    /// A `SCAN` across a cluster: one page of one master's keys (or its
    /// replica's), with a cursor that says which node is next.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    async fn cluster_scan(
        &self,
        target: &Target,
        start: Node,
        mut conn: RedisConn,
        parts: &[Vec<u8>],
        replica: bool,
        deadline: tokio::time::Instant,
        max: usize,
    ) -> Result<
        (
            Node,
            RedisConn,
            Result<Result<Reply, ReadError>, tokio::time::error::Elapsed>,
        ),
        Json,
    > {
        let Some(map) = self.slot_map_of(target, &mut conn, deadline, max).await else {
            return Err(error(
                "database",
                "a SCAN across a cluster needs its slot map, and this user may not run CLUSTER SLOTS",
            ));
        };
        self.put_redis(&node_key(target, &start), conn);
        let nodes = masters(&map);
        let text = parts
            .get(1)
            .and_then(|c| std::str::from_utf8(c).ok())
            .unwrap_or_default();
        let (at, cursor) = match cluster_cursor(text) {
            Some((None, cursor)) => (0, cursor),
            Some((Some(slot), cursor)) => {
                let owner = owner(&map, slot);
                let at = nodes
                    .iter()
                    .position(|(_, n)| Some(n) == owner.as_ref())
                    .ok_or_else(|| {
                        error(
                            "database",
                            "the cluster changed during the SCAN: start again from 0",
                        )
                    })?;
                (at, cursor)
            }
            None => {
                return Err(error(
                    "definition",
                    "on a cluster, SCAN's cursor is 0 or one a SCAN gave (<slot>:<cursor>)",
                ));
            }
        };
        let Some((first, master)) = nodes.get(at).cloned() else {
            return Err(error("database", "the cluster's slot map has no masters"));
        };
        let node = if replica {
            any_of(&replicas_of(&map, first)).map_or(master, Node::into_replica)
        } else {
            master
        };
        let mut conn = self.redis_conn(target, &node).await?;
        let mut asked = parts.to_vec();
        asked[1] = cursor.into_bytes();
        let outcome = tokio::time::timeout_at(deadline, conn.call(&asked, max))
            .await
            .map(|read| {
                read.map(|reply| match reply {
                    Reply::Array(mut items) if items.len() == 2 => {
                        let keys = items.pop().unwrap_or(Reply::Nil);
                        let next = key_text(items.pop().unwrap_or(Reply::Nil));
                        Reply::Array(vec![
                            Reply::Bytes(next_cursor(&nodes, at, &next).into_bytes()),
                            keys,
                        ])
                    }
                    other => other,
                })
            });
        Ok((node, conn, outcome))
    }

    /// Where the Sentinels say the master is (and, for `replicas`, its
    /// healthy replicas): cached a little while, or asked of each
    /// Sentinel in turn.
    async fn sentinel(&self, target: &Target, replicas: bool) -> Result<Sentinel, Json> {
        let name = sentinel_master(target).unwrap_or_default().to_owned();
        let cache_key = target.pool_key();
        let cache_name = format!("redis:sentinel:{name}:{replicas}");
        if let Some(found) = self.databases.schemas.get(&cache_key, &cache_name)
            && let Some(master) = Node::of_json(&found["master"])
        {
            let replicas = found["replicas"].as_array().map_or_default(|l| {
                l.iter()
                    .filter_map(Node::of_json)
                    .map(Node::into_replica)
                    .collect()
            });
            return Ok(Sentinel { master, replicas });
        }
        let mut sentinels = vec![Node::seed(target)];
        for other in target
            .profile
            .redis
            .as_ref()
            .map_or_default(|r| r.sentinels.as_slice())
        {
            if let Some((host, port)) = db::host_port(other) {
                sentinels.push(Node::at(host, port));
            }
        }
        let mut last = error("connection", "no Sentinel answered");
        for at in &sentinels {
            match self.ask_sentinel(target, at, &name, replicas).await {
                Ok(found) => {
                    let cached = json!({
                        "master": found.master.to_json(),
                        "replicas": found.replicas.iter().map(Node::to_json).collect::<Vec<_>>(),
                    });
                    self.databases
                        .schemas
                        .put(&cache_key, &cache_name, cached, SENTINEL_KEPT);
                    return Ok(found);
                }
                // A Sentinel that doesn't know the master is as good as
                // one that's down: the next may.
                Err(failure) => last = failure,
            }
        }
        Err(last)
    }

    /// Forgets where the Sentinels said the master was.
    fn forget_sentinel(&self, target: &Target) {
        let name = sentinel_master(target).unwrap_or_default();
        for replicas in [false, true] {
            self.databases.schemas.remove(
                &target.pool_key(),
                &format!("redis:sentinel:{name}:{replicas}"),
            );
        }
    }

    /// Asks one Sentinel where `name`'s master (and replicas) are.
    async fn ask_sentinel(
        &self,
        target: &Target,
        at: &Node,
        name: &str,
        replicas: bool,
    ) -> Result<Sentinel, Json> {
        let max = self.egress.max_response_bytes();
        let needs_login = |failure: &Json| failure["kind"] == "auth";
        let mut conn = match connect_sentinel(self, target, at, false).await {
            Err(failure) if needs_login(&failure) => {
                connect_sentinel(self, target, at, true).await?
            }
            other => other?,
        };
        let mut reply = sentinel_call(&mut conn, b"GET-MASTER-ADDR-BY-NAME", name, max).await?;
        if let Reply::Error(e) = &reply
            && reply_error(e, target)["kind"] == "auth"
        {
            // RESP2 Sentinels sign in only when a command is refused.
            conn = connect_sentinel(self, target, at, true).await?;
            reply = sentinel_call(&mut conn, b"GET-MASTER-ADDR-BY-NAME", name, max).await?;
        }
        let master = match reply {
            Reply::Array(items) if items.len() == 2 => {
                let host = key_text(items[0].clone());
                let port = key_text(items[1].clone()).parse::<u16>().ok();
                match port {
                    Some(port) if !host.is_empty() => Node::at(host, port),
                    _ => return Err(error("connection", "Redis Sentinel gave a bad address")),
                }
            }
            Reply::Nil => {
                return Err(error(
                    "connection",
                    format!("Redis Sentinel doesn't know a master named {name:?}"),
                ));
            }
            Reply::Error(e) => return Err(reply_error(&e, target)),
            _ => return Err(error("connection", "Redis Sentinel gave a bad answer")),
        };
        let replicas = if replicas {
            match sentinel_call(&mut conn, b"REPLICAS", name, max).await? {
                Reply::Error(e) => return Err(reply_error(&e, target)),
                reply => healthy_replicas(reply),
            }
        } else {
            Vec::new()
        };
        Ok(Sentinel { master, replicas })
    }

    /// Where a command goes in a cluster: the connection to the node owning
    /// its key's slot (or, for `replica` reads, one of its replicas), from
    /// the slot map. Otherwise `conn`, to `start`.
    #[allow(clippy::too_many_arguments)]
    async fn slot_owner(
        &self,
        target: &Target,
        start: Node,
        mut conn: RedisConn,
        parts: &[Vec<u8>],
        replica: bool,
        deadline: tokio::time::Instant,
        max: usize,
    ) -> Result<(Node, RedisConn), Json> {
        let Some(key) = routing_key(parts) else {
            return Ok((start, conn));
        };
        // Without the map (an ACL user who may not ask), redirects still
        // get the command there.
        let Some(map) = self.slot_map_of(target, &mut conn, deadline, max).await else {
            return Ok((start, conn));
        };
        let slot = slot(key);
        let chosen = if replica {
            any_of(&replicas_of(&map, slot))
                .map(Node::into_replica)
                .or_else(|| owner(&map, slot))
        } else {
            owner(&map, slot)
        };
        match chosen {
            Some(chosen) if chosen != start => {
                self.put_redis(&node_key(target, &start), conn);
                let conn = self.redis_conn(target, &chosen).await?;
                Ok((chosen, conn))
            }
            _ => Ok((start, conn)),
        }
    }

    /// Sends the command to `node`, following `MOVED` and `ASK`
    /// redirects (a few at most) to other nodes of a cluster. Gives the
    /// node it ran on with its connection, the redirects followed, and
    /// what came back.
    #[allow(clippy::type_complexity)]
    async fn follow(
        &self,
        target: &Target,
        mut node: Node,
        mut conn: RedisConn,
        parts: &[Vec<u8>],
        deadline: tokio::time::Instant,
        max: usize,
    ) -> Result<
        (
            Node,
            RedisConn,
            usize,
            Result<Result<Reply, ReadError>, tokio::time::error::Elapsed>,
        ),
        Json,
    > {
        let mut asking = false;
        let mut hops = 0;
        loop {
            let outcome = tokio::time::timeout_at(deadline, async {
                if asking {
                    conn.call(&[b"ASKING".to_vec()], max).await?;
                }
                conn.call(parts, max).await
            })
            .await;
            if let Ok(Ok(Reply::Error(e))) = &outcome
                && hops < MAX_REDIRECTS
                && let Some(to) = redirect(e, &Node::seed(target))
            {
                hops += 1;
                self.put_redis(&node_key(target, &node), conn);
                (node, asking) = match to {
                    Redirect::Moved(to) => {
                        // The map is out of date: read it again next time.
                        self.databases
                            .schemas
                            .remove(&target.pool_key(), "redis:slots");
                        (to, false)
                    }
                    Redirect::Ask(to) => (to, true),
                };
                conn = self.redis_conn(target, &node).await?;
                continue;
            }
            return Ok((node, conn, hops, outcome));
        }
    }

    /// Keeps a connection to a node for the next step, under its device
    /// when routed.
    fn put_redis(&self, key: &super::PoolKey, conn: RedisConn) {
        self.databases.redis.put(key.through(conn.device), conn);
    }

    /// A pooled connection to `node` of the target, or a new one.
    async fn redis_conn(&self, target: &Target, node: &Node) -> Result<RedisConn, Json> {
        match self
            .databases
            .redis
            .take_for(self, target, &node_key(target, node))
            .await
            .map(|(c, _)| c)
            .filter(RedisConn::usable)
        {
            Some(conn) => Ok(conn),
            None => Box::pin(connect_at(self, target, node)).await,
        }
    }
}

/// What a connection to one node of the target is pooled under: the
/// target's key for the URL's host, and one per other cluster node.
fn node_key(target: &Target, node: &Node) -> super::PoolKey {
    let key = target.pool_key();
    if *node == Node::seed(target) {
        key
    } else if node.replica {
        key.with(&format!("replica:{}:{}", node.host, node.port))
    } else {
        key.with(&format!("{}:{}", node.host, node.port))
    }
}

/// Sends `SENTINEL <what> <name>` and reads the reply.
async fn sentinel_call(
    conn: &mut RedisConn,
    what: &[u8],
    name: &str,
    max: usize,
) -> Result<Reply, Json> {
    let command = [
        b"SENTINEL".to_vec(),
        what.to_vec(),
        name.as_bytes().to_vec(),
    ];
    tokio::time::timeout(super::CONNECT_TIMEOUT, conn.call(&command, max))
        .await
        .map_err(|_| error("timeout", "Redis Sentinel didn't answer in time"))?
        .map_err(|e| read_error(e, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn parse(bytes: &[u8], budget: usize) -> Result<Reply, ReadError> {
        let (mut client, server) = tokio::io::duplex(1 << 20);
        client.write_all(bytes).await.unwrap();
        drop(client);
        let mut io = BufStream::new(Box::new(server) as Box<dyn Io>);
        let mut budget = budget;
        read_reply(&mut io, &mut budget, 0).await
    }

    /// sc-434: a pooled connection the server closed, or sent anything
    /// on, while it sat idle isn't handed out again.
    #[tokio::test]
    async fn idle_connections_the_server_closed_are_gone() {
        use crate::database::Pooled as _;
        let conn = |server: tokio::io::DuplexStream| RedisConn {
            io: BufStream::new(Box::new(server) as Box<dyn Io>),
            resp3: false,
            server: String::new(),
            cluster: false,
            expires: None,
            device: None,
            tunnel: None,
        };
        let (other, server) = tokio::io::duplex(1024);
        let mut idle = conn(server);
        assert!(!idle.gone(), "open and quiet");
        drop(other);
        assert!(idle.gone(), "closed by the server");

        let (mut other, server) = tokio::io::duplex(1024);
        let mut idle = conn(server);
        other
            .write_all(b"-ERR closing idle client\r\n")
            .await
            .unwrap();
        assert!(idle.gone(), "the server said something unasked");
    }

    #[tokio::test]
    async fn replies_are_read_as_json() {
        let r = parse(b"*3\r\n$3\r\nabc\r\n:42\r\n$-1\r\n", 1000)
            .await
            .ok()
            .unwrap();
        assert_eq!(to_json(r), json!(["abc", 42, null]));
        let r = parse(b"%1\r\n+a\r\n,1.5\r\n", 1000).await.ok().unwrap();
        assert_eq!(to_json(r), json!({ "a": 1.5 }));
        let r = parse(b"*4\r\n$1\r\nf\r\n$1\r\nv\r\n$1\r\ng\r\n$1\r\nw\r\n", 1000)
            .await
            .ok()
            .unwrap();
        assert_eq!(pairs(r), json!({ "f": "v", "g": "w" }));
        let r = parse(b"$2\r\n\xff\xfe\r\n", 1000).await.ok().unwrap();
        assert_eq!(to_json(r), json!({ "base64": "//4=" }));
        let r = parse(b"-WRONGTYPE Operation against a key\r\n", 1000)
            .await
            .ok()
            .unwrap();
        assert_eq!(r, Reply::Error("WRONGTYPE Operation against a key".into()));
        let r = parse(b"#t\r\n", 1000).await.ok().unwrap();
        assert_eq!(to_json(r), json!(true));
    }

    #[tokio::test]
    async fn replies_are_limited_in_size_and_depth() {
        assert!(matches!(
            parse(b"$100\r\n", 50).await,
            Err(ReadError::TooLarge)
        ));
        assert!(matches!(
            parse(b"*1000000000\r\n", 1000).await,
            Err(ReadError::TooLarge)
        ));
        let deep = "*1\r\n".repeat(20);
        assert!(matches!(
            parse(deep.as_bytes(), 1000).await,
            Err(ReadError::Protocol(_))
        ));
    }

    #[test]
    fn keys_hash_to_cluster_slots() {
        assert_eq!(crc16(b"123456789"), 0x31C3);
        assert_eq!(slot(b"foo"), 12182);
        assert_eq!(slot(b"{user1000}.following"), slot(b"user1000"));
        // An empty tag isn't a tag.
        assert_eq!(slot(b"{}x"), crc16(b"{}x") % SLOTS);
        assert_eq!(
            routing_key(&[b"get".to_vec(), b"k".to_vec()]),
            Some(&b"k"[..])
        );
        assert_eq!(routing_key(&[b"SCAN".to_vec(), b"0".to_vec()]), None);
    }

    #[test]
    fn redirects_and_slot_maps_are_read() {
        let seed = Node::at("cache.example.com", 6380);
        let node = |h: &str, p| Node::at(h, p);
        assert_eq!(
            redirect("MOVED 3999 10.0.0.2:6381", &seed),
            Some(Redirect::Moved(node("10.0.0.2", 6381)))
        );
        assert_eq!(
            redirect("ASK 3999 :6382", &seed),
            Some(Redirect::Ask(node("cache.example.com", 6382)))
        );
        assert_eq!(
            redirect("MOVED 1 [::1]:7000", &seed),
            Some(Redirect::Moved(node("::1", 7000)))
        );
        assert_eq!(redirect("WRONGTYPE Operation", &seed), None);
        assert_eq!(redirect("MOVED x 10.0.0.2:6381", &seed), None);
        let reply = Reply::Array(vec![
            Reply::Array(vec![
                Reply::Int(0),
                Reply::Int(8191),
                Reply::Array(vec![Reply::Bytes(b"10.0.0.1".to_vec()), Reply::Int(6379)]),
                Reply::Array(vec![Reply::Bytes(b"10.0.0.9".to_vec()), Reply::Int(6379)]),
            ]),
            Reply::Array(vec![
                Reply::Int(8192),
                Reply::Int(16383),
                Reply::Array(vec![Reply::Bytes(Vec::new()), Reply::Int(6390)]),
            ]),
        ]);
        let map = slot_map(reply, &seed).unwrap();
        assert_eq!(owner(&map, 5), Some(node("10.0.0.1", 6379)));
        assert_eq!(owner(&map, 9000), Some(node("cache.example.com", 6390)));
        assert_eq!(slot_map(Reply::Int(1), &seed), None);
        assert_eq!(replicas_of(&map, 5), vec![node("10.0.0.9", 6379)]);
        assert_eq!(replicas_of(&map, 9000), Vec::<Node>::new());
        assert_eq!(
            masters(&map),
            vec![
                (0, node("10.0.0.1", 6379)),
                (8192, node("cache.example.com", 6390))
            ]
        );
    }

    #[test]
    fn cluster_scans_walk_every_master() {
        let nodes = vec![(0, Node::at("a", 1)), (5461, Node::at("b", 2))];
        assert_eq!(cluster_cursor("0"), Some((None, "0".into())));
        assert_eq!(cluster_cursor("5461:17"), Some((Some(5461), "17".into())));
        for bad in ["17", "x:1", "5461:", "16384:0", "1:2:3"] {
            assert_eq!(cluster_cursor(bad), None, "{bad}");
        }
        assert_eq!(next_cursor(&nodes, 0, "42"), "0:42");
        assert_eq!(next_cursor(&nodes, 0, "0"), "5461:0");
        assert_eq!(next_cursor(&nodes, 1, "0"), "0");
    }

    #[test]
    fn sentinel_replicas_must_be_healthy() {
        let entry = |ip: &str, flags: &str, link: &str| {
            Reply::Array(
                [
                    "name",
                    "x",
                    "ip",
                    ip,
                    "port",
                    "6380",
                    "flags",
                    flags,
                    "master-link-status",
                    link,
                ]
                .iter()
                .map(|t| Reply::Bytes(t.as_bytes().to_vec()))
                .collect(),
            )
        };
        let reply = Reply::Array(vec![
            entry("10.0.0.2", "slave", "ok"),
            entry("10.0.0.3", "s_down,slave", "ok"),
            entry("10.0.0.4", "slave", "err"),
            Reply::Map(vec![
                (Reply::Status("ip".into()), Reply::Status("10.0.0.5".into())),
                (Reply::Status("port".into()), Reply::Status("6381".into())),
                (Reply::Status("flags".into()), Reply::Status("slave".into())),
                (
                    Reply::Status("master-link-status".into()),
                    Reply::Status("ok".into()),
                ),
            ]),
        ]);
        assert_eq!(
            healthy_replicas(reply),
            vec![
                Node::at("10.0.0.2", 6380).into_replica(),
                Node::at("10.0.0.5", 6381).into_replica()
            ]
        );
    }

    #[test]
    fn commands_are_arrays_of_bulk_strings() {
        let parts = vec![b"SET".to_vec(), b"k".to_vec(), b"a\r\nFLUSHALL".to_vec()];
        assert_eq!(
            encode(&parts),
            b"*3\r\n$3\r\nSET\r\n$1\r\nk\r\n$11\r\na\r\nFLUSHALL\r\n".to_vec()
        );
        assert_eq!(argument(0, &json!(3)).unwrap(), b"3");
        assert_eq!(argument(0, &json!({ "a": 1 })).unwrap(), br#"{"a":1}"#);
        assert!(argument(0, &Json::Null).is_err());
        assert!(
            scan_count(
                "SCAN",
                &[b"0".to_vec(), b"COUNT".to_vec(), b"5000".to_vec()]
            )
            .is_err()
        );
        assert!(scan_count("SCAN", &[b"0".to_vec(), b"COUNT".to_vec(), b"100".to_vec()]).is_ok());
    }
}
