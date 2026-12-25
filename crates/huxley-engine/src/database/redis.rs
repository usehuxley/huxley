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

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use huxley_hwf::{DatabaseFamily, RedisAccess, RedisReply, redis_command};
use huxley_integrations::database::{Profile, TlsMode};
use serde_json::{Map, Number, Value as Json, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufStream};
use tokio_rustls::rustls::{self, pki_types::ServerName};
use uuid::Uuid;

use super::{Target, checked_addrs, connect_tcp, scrub, statement_timeout};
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

/// Connects, signs in and selects the database.
pub(crate) async fn connect(engine: &Engine, target: &Target) -> Result<RedisConn, Json> {
    let addrs = checked_addrs(engine, &target.at).await?;
    let tcp = connect_tcp(&addrs).await?;
    let io: Box<dyn Io> = if uses_tls(target) {
        let mut profile = target.profile.clone();
        if profile.tls == TlsMode::Disable {
            profile.tls = TlsMode::Verify;
        }
        let config = tls_config(&profile)?;
        let name = ServerName::try_from(target.at.host.clone()).map_err(|_| {
            error(
                "connection",
                format!("{:?} isn't a host name", target.at.host),
            )
        })?;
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
    let mut conn = RedisConn {
        io: BufStream::new(io),
        resp3: false,
        server: "Redis".into(),
    };
    tokio::time::timeout(super::CONNECT_TIMEOUT, sign_in(&mut conn, target, engine))
        .await
        .map_err(|_| error("timeout", "signing in to Redis timed out"))??;
    Ok(conn)
}

async fn sign_in(conn: &mut RedisConn, target: &Target, engine: &Engine) -> Result<(), Json> {
    let max = engine.egress.max_response_bytes();
    let password = target.password.as_str();
    let user = if target.username.is_empty() {
        "default"
    } else {
        target.username.as_str()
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
        }
        // Before Redis 6: no HELLO. Sign in with AUTH, and speak RESP2.
        Reply::Error(e) if e.contains("unknown command") || e.contains("ERR unknown") => {
            if !password.is_empty() {
                let mut auth = vec![b"AUTH".to_vec()];
                if !target.username.is_empty() && target.username != "default" {
                    auth.push(target.username.as_bytes().to_vec());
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

/// What Test Connection shows: the server and its version.
pub(crate) async fn ping(engine: &Engine, target: &Target) -> Result<String, Json> {
    let mut conn = Box::pin(connect(engine, target)).await?;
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
    pub(crate) async fn redis_step(
        &self,
        run_id: Uuid,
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
        let max = self.egress.max_response_bytes();
        let key = target.pool_key();
        let mut conn = match self.databases.redis.take(&key) {
            Some(conn) => conn,
            None => match Box::pin(connect(self, &target)).await {
                Ok(conn) => conn,
                Err(failure) => return Ok(Err(failure)),
            },
        };
        let started = std::time::Instant::now();
        let outcome = tokio::time::timeout(timeout, conn.call(&parts, max)).await;
        tracing::debug!(
            connection = %target.connection_key,
            command = command.name,
            millis = %started.elapsed().as_millis(),
            "redis step ran"
        );
        Ok(match outcome {
            Ok(Ok(Reply::Error(e))) => {
                // An error reply leaves the connection usable.
                self.databases.redis.put(key, conn);
                Err(reply_error(&e, &target))
            }
            Ok(Ok(reply)) => {
                self.databases.redis.put(key, conn);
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
