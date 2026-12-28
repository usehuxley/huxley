//! Outgoing email (design doc §3: `lettre` for SMTP).
//!
//! [`Mailer`] sends plain-text + HTML messages over SMTP or through
//! Microsoft Graph, records them in memory (tests), or is disabled when
//! email isn't set up: callers check [`Mailer::enabled`] to hide features
//! that need email.
//!
//! The instance's own email is set up in the first-run wizard or Settings
//! and kept in the database (ADR-121), not in the server's configuration:
//! [`Mailer::live`] gives a mailer whose settings can be swapped while it
//! runs, shared by every part of the server that sends email.

use std::sync::{Arc, Mutex, RwLock};

use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::message::{Mailbox, MultiPart};
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Message, Tokio1Executor};
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};

/// How the instance sends its email, and as whom.
#[derive(Debug, Clone)]
pub struct EmailConfig {
    pub transport: EmailTransport,
    /// The From address, e.g. `Huxley <huxley@example.com>`.
    pub from: String,
}

/// SMTP, or Microsoft Graph.
#[derive(Debug, Clone)]
pub enum EmailTransport {
    Smtp(SmtpServer),
    Graph(GraphConfig),
}

/// Sending through Microsoft Graph: an Entra app registration with the
/// Mail.Send application permission. Mail goes out as the From address's
/// mailbox (or a reply's mailbox).
#[derive(Debug, Clone, Default)]
pub struct GraphConfig {
    /// The Entra tenant's ID (or domain).
    pub tenant_id: String,
    /// The app registration's application (client) ID.
    pub client_id: String,
    pub client_secret: SecretString,
    /// Microsoft Graph's base URL; another cloud's (e.g.
    /// `https://graph.microsoft.us/v1.0`), or a test server.
    pub url: Option<String>,
    /// Where tokens come from (e.g. `https://login.microsoftonline.us`).
    pub login_url: Option<String>,
}

/// A set, non-blank value.
fn set(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// How to reach an SMTP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmtpSecurity {
    /// TLS from the start (usually port 465).
    Tls,
    /// STARTTLS (usually port 587).
    StartTls,
    /// Neither: a server on your own network.
    None,
}

/// An SMTP server and the login to send with (no login when the username
/// is empty).
#[derive(Clone)]
pub struct SmtpServer {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for SmtpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpServer")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EmailError {
    #[error("invalid SMTP server: {0}")]
    InvalidUrl(String),
    #[error("the From address must be an email address, optionally as `Name <address>`")]
    InvalidFrom,
    #[error("invalid Microsoft Graph settings: {0}")]
    InvalidGraph(String),
    #[error("invalid recipient address")]
    InvalidRecipient,
    #[error("email is not configured")]
    Disabled,
    #[error("sending failed: {0}")]
    Send(String),
}

/// One message, as sent (or recorded in tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    pub to: String,
    pub subject: String,
    pub text: String,
    pub html: String,
    /// Sent as a reply from a mailbox, rather than from the instance.
    pub reply: Option<Reply>,
    /// Files attached to it.
    pub attachments: Vec<Attachment>,
    /// A `List-Unsubscribe` header (RFC 2369), for email people can turn
    /// off.
    pub list_unsubscribe: Option<ListUnsubscribe>,
    /// Sent from another address than the instance's (campaign email's
    /// marketing sender). Ignored for replies, which bring their own.
    pub sender: Option<Sender>,
    /// The message's own Message-ID, without angle brackets (campaign
    /// email, so bounce reports can be matched to it). None: one is made
    /// up. Ignored for replies, which bring their own.
    pub message_id: Option<String>,
}

/// Who a message is from, in place of the instance's From.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    /// `Name <address>` or a bare address.
    pub from: String,
    /// Where replies go, if not to `from`.
    pub reply_to: Option<String>,
    /// The envelope sender (`Return-Path`), where bounce reports go. SMTP
    /// only: Microsoft Graph sends from the From mailbox (see
    /// [`Mailer::keeps_return_path`]).
    pub return_path: Option<String>,
    /// Sent as an `X-Huxley-Bounce-Token` header (campaign email's bounce
    /// token, sc-376): kept by every transport, Microsoft Graph included,
    /// so a bounce report that returns the headers names the send. Letters
    /// and digits only.
    pub bounce_token: Option<String>,
}

/// The header a [`Sender::bounce_token`] goes in.
pub const BOUNCE_TOKEN_HEADER: &str = "X-Huxley-Bounce-Token";

/// Where a recipient unsubscribes from the kind of email it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListUnsubscribe {
    /// An `https://` address (or `http://` on a local instance).
    pub url: String,
    /// The address takes a one-click `POST` (RFC 8058): adds
    /// `List-Unsubscribe-Post: List-Unsubscribe=One-Click`.
    pub one_click: bool,
}

/// A file attached to an email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// A message sent from a mailbox, threaded into a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The display name, e.g. "Acme Support".
    pub from_name: String,
    /// The mailbox's address (also where replies go).
    pub from_address: String,
    /// Without angle brackets.
    pub message_id: String,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
}

#[derive(Clone)]
enum Transport {
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    Graph(Arc<GraphSender>),
    Memory(Arc<Mutex<Vec<Email>>>),
    /// Whatever mailer was last set on its [`LiveMailer`].
    Live(Arc<RwLock<Mailer>>),
    /// The first while it's enabled, else the second ([`Mailer::or`]).
    Fallback(Arc<(Mailer, Mailer)>),
    /// Set up, but its settings can't be used: every send fails, rather
    /// than falling back ([`Mailer::broken`]).
    Broken(Arc<String>),
    Disabled,
}

/// Sends email. Cheap to clone.
#[derive(Clone)]
pub struct Mailer {
    transport: Transport,
    from: Mailbox,
}

impl std::fmt::Debug for Mailer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.transport {
            Transport::Smtp(_) => "smtp",
            Transport::Graph(_) => "graph",
            Transport::Memory(_) => "memory",
            Transport::Live(_) => "live",
            Transport::Fallback(_) => "fallback",
            Transport::Broken(_) => "broken",
            Transport::Disabled => "disabled",
        };
        f.debug_struct("Mailer")
            .field("transport", &kind)
            .field("from", &self.from.to_string())
            .finish()
    }
}

/// Changes what a [`Mailer::live`] mailer (and every clone of it) sends
/// with. Cheap to clone.
#[derive(Clone)]
pub struct LiveMailer(Arc<RwLock<Mailer>>);

impl std::fmt::Debug for LiveMailer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("LiveMailer").field(&self.current()).finish()
    }
}

impl LiveMailer {
    /// From now on, send with `mailer`.
    pub fn set(&self, mailer: Mailer) {
        // A live mailer inside a live mailer would never resolve.
        let mailer = match mailer.transport {
            Transport::Live(_) | Transport::Fallback(_) => Mailer::disabled(),
            _ => mailer,
        };
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = mailer;
    }

    fn current(&self) -> Mailer {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// The From address: `Name <address>` or a bare address.
pub fn parse_from(from: &str) -> Result<Mailbox, EmailError> {
    from.trim().parse().map_err(|_| EmailError::InvalidFrom)
}

impl Mailer {
    pub fn from_config(config: &EmailConfig) -> Result<Self, EmailError> {
        let from = parse_from(&config.from)?;
        let transport = match &config.transport {
            EmailTransport::Graph(graph) => Transport::Graph(Arc::new(GraphSender::new(graph)?)),
            EmailTransport::Smtp(server) => Transport::Smtp(smtp_transport(server)?),
        };
        Ok(Self { transport, from })
    }

    /// A mailer whose settings can be changed while it runs, through the
    /// returned handle; it starts disabled.
    pub fn live() -> (Self, LiveMailer) {
        let shared = Arc::new(RwLock::new(Self::disabled()));
        let mailer = Self {
            transport: Transport::Live(shared.clone()),
            from: unused_from(),
        };
        (mailer, LiveMailer(shared))
    }

    /// A mailer for one SMTP server with its own login (a mailbox's), in
    /// place of the instance's. Messages need a `reply` (its From).
    pub fn server(server: &SmtpServer) -> Result<Self, EmailError> {
        Ok(Self {
            transport: Transport::Smtp(smtp_transport(server)?),
            from: unused_from(),
        })
    }

    /// A mailer that's set up but can't be used (`why`): it counts as
    /// enabled, so a [`Mailer::or`] doesn't fall back, and every send fails.
    pub fn broken(why: &str) -> Self {
        Self {
            transport: Transport::Broken(Arc::new(why.to_owned())),
            from: unused_from(),
        }
    }

    pub fn disabled() -> Self {
        Self {
            transport: Transport::Disabled,
            from: unused_from(),
        }
    }

    /// A mailer that keeps messages in memory. For tests.
    pub fn memory() -> (Self, Arc<Mutex<Vec<Email>>>) {
        let store = Arc::new(Mutex::new(Vec::new()));
        let mailer = Self {
            transport: Transport::Memory(store.clone()),
            from: "Huxley <huxley@example.com>"
                .parse()
                .expect("valid mailbox"),
        };
        (mailer, store)
    }

    /// Sends with `self` while it's enabled, else with `fallback`: e.g. a
    /// marketing mailer that falls back to the instance's (sc-337).
    #[must_use]
    pub fn or(self, fallback: Mailer) -> Self {
        Self {
            transport: Transport::Fallback(Arc::new((self, fallback))),
            from: unused_from(),
        }
    }

    /// The mailer that actually sends: a live mailer's current one, a
    /// fallback's enabled one.
    fn resolved(&self) -> Mailer {
        match &self.transport {
            Transport::Live(shared) => LiveMailer(shared.clone()).current().resolved(),
            Transport::Fallback(pair) => {
                let first = pair.0.resolved();
                if first.enabled() {
                    first
                } else {
                    pair.1.resolved()
                }
            }
            _ => self.clone(),
        }
    }

    /// The address it sends from (a live mailer's current one); none when
    /// it doesn't send.
    pub fn from_address(&self) -> Option<String> {
        let m = self.resolved();
        match &m.transport {
            Transport::Disabled | Transport::Broken(_) => None,
            _ => Some(m.from.email.to_string()),
        }
    }

    pub fn enabled(&self) -> bool {
        match &self.transport {
            Transport::Disabled => false,
            Transport::Live(shared) => LiveMailer(shared.clone()).current().enabled(),
            Transport::Fallback(pair) => pair.0.enabled() || pair.1.enabled(),
            _ => true,
        }
    }

    /// Whether messages go out with their [`Sender::return_path`] as the
    /// envelope sender: SMTP does; Microsoft Graph sends from the From
    /// mailbox, so bounce reports go there instead.
    pub fn keeps_return_path(&self) -> bool {
        matches!(
            self.resolved().transport,
            Transport::Smtp(_) | Transport::Memory(_)
        )
    }

    /// Checks that the server accepts a connection and the login (SMTP),
    /// or that Microsoft signs the app in (Graph), without sending.
    pub async fn check(&self) -> Result<(), EmailError> {
        match &self.transport {
            Transport::Disabled => Err(EmailError::Disabled),
            Transport::Broken(why) => Err(EmailError::Send(why.to_string())),
            Transport::Memory(_) => Ok(()),
            Transport::Live(_) | Transport::Fallback(_) => {
                let current = self.resolved();
                Box::pin(current.check()).await
            }
            Transport::Graph(graph) => graph.token().await.map(|_| ()),
            Transport::Smtp(smtp) => match smtp.test_connection().await {
                Ok(true) => Ok(()),
                Ok(false) => Err(EmailError::Send(
                    "the server didn't answer as an SMTP server".into(),
                )),
                Err(e) => Err(EmailError::Send(smtp_error(&e))),
            },
        }
    }

    pub async fn send(&self, email: Email) -> Result<(), EmailError> {
        match &self.transport {
            Transport::Disabled => Err(EmailError::Disabled),
            Transport::Broken(why) => Err(EmailError::Send(why.to_string())),
            Transport::Live(_) | Transport::Fallback(_) => {
                let current = self.resolved();
                Box::pin(current.send(email)).await
            }
            Transport::Memory(store) => {
                store.lock().expect("store lock").push(email);
                Ok(())
            }
            Transport::Graph(graph) => {
                let mut email = email;
                if let Some(sender) = email.sender.as_mut() {
                    sender.return_path = None;
                }
                let message = build(&self.from, email)?;
                let sender = message
                    .envelope()
                    .from()
                    .map(ToString::to_string)
                    .ok_or(EmailError::InvalidFrom)?;
                graph.send(&sender, &message.formatted()).await
            }
            Transport::Smtp(smtp) => {
                let message = build(&self.from, email)?;
                smtp.send(message)
                    .await
                    .map(|_| ())
                    .map_err(|e| EmailError::Send(smtp_error(&e)))
            }
        }
    }

    /// Sends in the background and logs failures. For messages where the
    /// caller must respond the same way whether or not one was sent.
    pub fn send_later(&self, email: Email) {
        let mailer = self.clone();
        tokio::spawn(async move {
            let to_domain = email.to.rsplit_once('@').map(|(_, d)| d.to_owned());
            if let Err(error) = mailer.send(email).await {
                tracing::error!(%error, to_domain, "failed to send email");
            }
        });
    }
}

/// The From of mailers whose messages bring their own (replies).
fn unused_from() -> Mailbox {
    "Huxley <huxley@localhost.invalid>"
        .parse()
        .expect("valid mailbox")
}

fn smtp_transport(server: &SmtpServer) -> Result<AsyncSmtpTransport<Tokio1Executor>, EmailError> {
    let host = server.host.trim();
    if host.is_empty() || host.contains(['/', '?', '#', '@']) || host.contains(char::is_whitespace)
    {
        return Err(EmailError::InvalidUrl(
            "the host is a server name or address".into(),
        ));
    }
    if server.port == 0 {
        return Err(EmailError::InvalidUrl("the port is 1–65535".into()));
    }
    let builder = match server.security {
        SmtpSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host),
        SmtpSecurity::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host),
        SmtpSecurity::None => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(
            host,
        )),
    }
    .map_err(|e| EmailError::InvalidUrl(e.to_string()))?;
    let mut builder = builder
        .port(server.port)
        .timeout(Some(std::time::Duration::from_secs(15)));
    if !server.username.is_empty() {
        builder = builder.credentials(lettre::transport::smtp::authentication::Credentials::new(
            server.username.clone(),
            server.password.clone(),
        ));
    }
    Ok(builder.build())
}

/// An SMTP error with its causes (lettre's own message is often just
/// "Connection error").
fn smtp_error(e: &lettre::transport::smtp::Error) -> String {
    let mut message = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        let text = s.to_string();
        if !message.contains(&text) {
            message = format!("{message}: {text}");
        }
        source = s.source();
    }
    message
}

/// Sends whole messages through Microsoft Graph (`sendMail` with MIME),
/// with an app's client-credentials token, kept until shortly before it
/// expires.
struct GraphSender {
    http: reqwest::Client,
    token_url: String,
    graph_url: String,
    scope: String,
    client_id: String,
    client_secret: SecretString,
    token: tokio::sync::Mutex<Option<(String, std::time::Instant)>>,
}

impl GraphSender {
    fn new(config: &GraphConfig) -> Result<Self, EmailError> {
        let invalid = |m: &str| EmailError::InvalidGraph(m.to_owned());
        let tenant =
            set(Some(&config.tenant_id)).ok_or_else(|| invalid("the tenant ID is required"))?;
        let client_id =
            set(Some(&config.client_id)).ok_or_else(|| invalid("the client ID is required"))?;
        let client_secret = Some(config.client_secret.clone())
            .filter(|s| !s.expose_secret().trim().is_empty())
            .ok_or_else(|| invalid("the client secret is required"))?;
        if tenant.contains(['/', '?', '#']) || tenant.contains(char::is_whitespace) {
            return Err(invalid("the tenant ID is a tenant's ID or domain"));
        }
        let graph_url = set(config.url.as_deref())
            .unwrap_or("https://graph.microsoft.com/v1.0")
            .trim_end_matches('/')
            .to_owned();
        let login_url = set(config.login_url.as_deref())
            .unwrap_or("https://login.microsoftonline.com")
            .trim_end_matches('/');
        let parsed =
            url::Url::parse(&graph_url).map_err(|_| invalid("the Graph URL isn't a URL"))?;
        url::Url::parse(login_url).map_err(|_| invalid("the sign-in URL isn't a URL"))?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return Err(invalid("the Graph URL must be http(s)"));
        }
        // The token is for Graph's own host: .default asks for the
        // permissions granted to the app.
        let scope = format!("{}/.default", parsed.origin().ascii_serialization());
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| invalid(&e.to_string()))?;
        Ok(Self {
            http,
            token_url: format!("{login_url}/{tenant}/oauth2/v2.0/token"),
            graph_url,
            scope,
            client_id: client_id.to_owned(),
            client_secret,
            token: tokio::sync::Mutex::new(None),
        })
    }

    async fn token(&self) -> Result<String, EmailError> {
        let mut cached = self.token.lock().await;
        if let Some((token, until)) = cached.as_ref()
            && std::time::Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "client_credentials")
            .append_pair("client_id", &self.client_id)
            .append_pair("client_secret", self.client_secret.expose_secret())
            .append_pair("scope", &self.scope)
            .finish();
        let response = self
            .http
            .post(&self.token_url)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(form)
            .send()
            .await
            .map_err(|e| EmailError::Send(format!("Microsoft sign-in: {}", without_url(&e))))?;
        let status = response.status();
        let body: serde_json::Value = response.json().await.unwrap_or_default();
        let Some(token) = body["access_token"]
            .as_str()
            .filter(|_| status.is_success())
        else {
            let why = body["error_description"]
                .as_str()
                .or(body["error"].as_str())
                .unwrap_or("no token");
            let why = why.lines().next().unwrap_or(why);
            return Err(EmailError::Send(format!(
                "Microsoft sign-in failed ({status}): {why}"
            )));
        };
        let lifetime = body["expires_in"].as_u64().unwrap_or(3600).max(120);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(lifetime - 60);
        *cached = Some((token.to_owned(), until));
        Ok(token.to_owned())
    }

    async fn send(&self, sender: &str, mime: &[u8]) -> Result<(), EmailError> {
        let token = self.token().await?;
        let mut url =
            url::Url::parse(&self.graph_url).map_err(|e| EmailError::Send(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|()| EmailError::Send("the Graph URL can't be used as a base".into()))?
            .extend(["users", sender, "sendMail"]);
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, mime);
        let response = self
            .http
            .post(url)
            .bearer_auth(&token)
            .header(reqwest::header::CONTENT_TYPE, "text/plain")
            .body(encoded)
            .send()
            .await
            .map_err(|e| EmailError::Send(format!("Microsoft Graph: {}", without_url(&e))))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            // Revoked or expired early: get a new one next time.
            *self.token.lock().await = None;
        }
        let body: serde_json::Value = response.json().await.unwrap_or_default();
        let why = body["error"]["message"].as_str().unwrap_or("no details");
        Err(EmailError::Send(format!(
            "Microsoft Graph refused to send as {sender} ({status}): {why}"
        )))
    }
}

/// A request error's cause, without its URL.
fn without_url(e: &reqwest::Error) -> String {
    let mut message = if e.is_timeout() {
        "timed out".to_owned()
    } else if e.is_connect() {
        "couldn't connect".to_owned()
    } else {
        "request failed".to_owned()
    };
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        message = format!("{message}: {s}");
        source = s.source();
    }
    message
}

/// The message, from `from` (or the reply's mailbox).
fn build(from: &Mailbox, email: Email) -> Result<Message, EmailError> {
    let to: Mailbox = email.to.parse().map_err(|_| EmailError::InvalidRecipient)?;
    let to_address = to.email.clone();
    let mut builder = Message::builder().to(to).subject(&email.subject);
    if let (Some(id), None) = (&email.message_id, &email.reply) {
        if id.contains(['<', '>', '\r', '\n', ' ', '\t']) || !id.contains('@') {
            return Err(EmailError::Send("invalid Message-ID".into()));
        }
        builder = builder.message_id(Some(format!("<{id}>")));
    }
    builder = match (&email.reply, &email.sender) {
        (None, None) => builder.from(from.clone()),
        (None, Some(sender)) => {
            let from = parse_from(&sender.from)?;
            let mut b = builder.from(from.clone());
            if let Some(reply_to) = &sender.reply_to {
                b = b.reply_to(parse_from(reply_to)?);
            }
            if let Some(path) = &sender.return_path {
                let path: lettre::Address =
                    path.trim().parse().map_err(|_| EmailError::InvalidFrom)?;
                b = b.envelope(
                    lettre::address::Envelope::new(Some(path), vec![to_address])
                        .map_err(|e| EmailError::Send(e.to_string()))?,
                );
            }
            b
        }
        (Some(reply), _) => {
            let from = Mailbox::new(
                Some(reply.from_name.clone()),
                reply
                    .from_address
                    .parse()
                    .map_err(|_| EmailError::InvalidFrom)?,
            );
            let ids = |list: &[String]| {
                list.iter()
                    .map(|id| format!("<{id}>"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let mut b = builder
                .from(from.clone())
                .reply_to(from)
                .message_id(Some(format!("<{}>", reply.message_id)));
            if !reply.in_reply_to.is_empty() {
                b = b.in_reply_to(ids(&reply.in_reply_to));
            }
            if !reply.references.is_empty() {
                b = b.references(ids(&reply.references));
            }
            b
        }
    };
    let body = MultiPart::alternative()
        .singlepart(
            lettre::message::SinglePart::builder()
                .header(ContentType::TEXT_PLAIN)
                .body(email.text),
        )
        .singlepart(
            lettre::message::SinglePart::builder()
                .header(ContentType::TEXT_HTML)
                .body(email.html),
        );
    let body = if email.attachments.is_empty() {
        body
    } else {
        let mut mixed = MultiPart::mixed().multipart(body);
        for a in email.attachments {
            let kind = ContentType::parse(&a.content_type).unwrap_or(
                ContentType::parse("application/octet-stream")
                    .map_err(|e| EmailError::Send(e.to_string()))?,
            );
            mixed =
                mixed.singlepart(lettre::message::Attachment::new(a.filename).body(a.bytes, kind));
        }
        mixed
    };
    let bounce_token = match (&email.reply, &email.sender) {
        (None, Some(sender)) => sender.bounce_token.clone(),
        _ => None,
    };
    let mut message = builder
        .multipart(body)
        .map_err(|e| EmailError::Send(e.to_string()))?;
    extra_headers(&mut message, email.list_unsubscribe, bounce_token)?;
    Ok(message)
}

/// `List-Unsubscribe` (and one-click) and `X-Huxley-Bounce-Token`, checked
/// so no other header can be smuggled in.
fn extra_headers(
    message: &mut Message,
    list_unsubscribe: Option<ListUnsubscribe>,
    bounce_token: Option<String>,
) -> Result<(), EmailError> {
    if let Some(token) = bounce_token {
        if token.is_empty()
            || token.len() > 100
            || !token.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(EmailError::Send("invalid bounce token".into()));
        }
        message.headers_mut().insert_raw(HeaderValue::new(
            HeaderName::new_from_ascii_str(BOUNCE_TOKEN_HEADER),
            token,
        ));
    }
    if let Some(unsubscribe) = list_unsubscribe {
        // Angle brackets delimit it; a URL can't hold them or line breaks.
        if unsubscribe.url.contains(['<', '>', '\r', '\n', ',']) {
            return Err(EmailError::Send("invalid unsubscribe address".into()));
        }
        let headers = message.headers_mut();
        headers.insert_raw(HeaderValue::new(
            HeaderName::new_from_ascii_str("List-Unsubscribe"),
            format!("<{}>", unsubscribe.url),
        ));
        if unsubscribe.one_click {
            headers.insert_raw(HeaderValue::new(
                HeaderName::new_from_ascii_str("List-Unsubscribe-Post"),
                "List-Unsubscribe=One-Click".to_owned(),
            ));
        }
    }
    Ok(())
}

/// A reply from a mailbox as MIME (RFC 5322), for sending through an API
/// that takes whole messages, such as Microsoft Graph. Its From is the
/// reply's mailbox, so `email.reply` is required.
pub fn reply_mime(email: Email) -> Result<Vec<u8>, EmailError> {
    if email.reply.is_none() {
        return Err(EmailError::InvalidFrom);
    }
    let unused: Mailbox = "Huxley <huxley@localhost.invalid>"
        .parse()
        .expect("valid mailbox");
    Ok(build(&unused, email)?.formatted())
}

/// Escapes text for HTML element content and attribute values.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A simple transactional email with one call-to-action link. An empty
/// `greeting` or `footer` is left out.
pub fn action_email(
    to: &str,
    subject: &str,
    greeting: &str,
    body: &str,
    button: &str,
    link: &str,
    footer: &str,
) -> Email {
    // An empty greeting or footer is left out.
    let (greeting_text, greeting_html) = if greeting.is_empty() {
        (String::new(), String::new())
    } else {
        (
            format!("{greeting}\n\n"),
            format!("<p>{}</p>", escape_html(greeting)),
        )
    };
    let (footer_text, footer_html) = if footer.is_empty() {
        (String::new(), String::new())
    } else {
        (
            format!("\n{footer}\n"),
            format!(
                "<p style=\"color:#57606a;font-size:13px\">{}</p>",
                escape_html(footer)
            ),
        )
    };
    let text = format!("{greeting_text}{body}\n\n{button}: {link}\n{footer_text}");
    let html = format!(
        "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;color:#1f2328;line-height:1.5\">\
         {greeting_html}<p>{body}</p>\
         <p><a href=\"{link}\" style=\"display:inline-block;padding:10px 16px;background:#4f46e5;color:#fff;\
         border-radius:6px;text-decoration:none\">{button}</a></p>\
         {footer_html}</body></html>",
        body = escape_html(body),
        button = escape_html(button),
        link = escape_html(link),
    );
    Email {
        to: to.to_owned(),
        subject: subject.to_owned(),
        text,
        html,
        reply: None,
        attachments: Vec::new(),
        sender: None,
        list_unsubscribe: None,
        message_id: None,
    }
}

/// Adds a "manage these emails" line at the end of `email`, linking to
/// `url`, and a `List-Unsubscribe` header for `unsubscribe`.
pub fn with_manage_link(
    mut email: Email,
    label: &str,
    url: &str,
    unsubscribe: Option<ListUnsubscribe>,
) -> Email {
    for part in ["\n", label, ": ", url, "\n"] {
        email.text.push_str(part);
    }
    let line = format!(
        "<p style=\"color:#57606a;font-size:13px\"><a href=\"{url}\" style=\"color:#57606a\">{label}</a></p>",
        url = escape_html(url),
        label = escape_html(label),
    );
    match email.html.rfind("</body>") {
        Some(at) => email.html.insert_str(at, &line),
        None => email.html.push_str(&line),
    }
    email.list_unsubscribe = unsubscribe;
    email
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_html() {
        assert_eq!(
            escape_html("<a href=\"x\">&'"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;"
        );
    }

    #[test]
    fn action_emails_escape_user_text() {
        let e = action_email(
            "a@example.com",
            "S",
            "Hi <b>Eve</b>",
            "Body",
            "Go",
            "https://x/?a=1&b=2",
            "F",
        );
        assert!(e.html.contains("Hi &lt;b&gt;Eve&lt;/b&gt;"));
        assert!(e.html.contains("https://x/?a=1&amp;b=2"));
        assert!(e.text.contains("https://x/?a=1&b=2"));
    }

    #[test]
    fn manage_links_and_list_unsubscribe_headers() {
        let e = with_manage_link(
            action_email("a@example.com", "S", "Hi", "Body", "Go", "https://x/", "F"),
            "Unsubscribe",
            "https://p.example/email-preferences/t?a=1&b=2",
            Some(ListUnsubscribe {
                url: "https://h.example/hooks/email/unsubscribe/t".into(),
                one_click: true,
            }),
        );
        assert!(
            e.text
                .ends_with("Unsubscribe: https://p.example/email-preferences/t?a=1&b=2\n")
        );
        assert!(
            e.html
                .contains("href=\"https://p.example/email-preferences/t?a=1&amp;b=2\"")
        );
        assert!(e.html.ends_with("</p></body></html>"));
        let from = parse_from("Huxley <huxley@example.com>").unwrap();
        let mime = String::from_utf8(build(&from, e.clone()).unwrap().formatted()).unwrap();
        assert!(
            mime.contains("List-Unsubscribe: <https://h.example/hooks/email/unsubscribe/t>"),
            "{mime}"
        );
        assert!(mime.contains("List-Unsubscribe-Post: List-Unsubscribe=One-Click"));
        // Without one-click, only the address.
        let mut plain = e.clone();
        plain.list_unsubscribe = Some(ListUnsubscribe {
            url: "https://p.example/x".into(),
            one_click: false,
        });
        let mime = String::from_utf8(build(&from, plain).unwrap().formatted()).unwrap();
        assert!(mime.contains("List-Unsubscribe: <https://p.example/x>"));
        assert!(!mime.contains("List-Unsubscribe-Post"));
        // A header can't be smuggled in.
        let mut bad = e;
        bad.list_unsubscribe = Some(ListUnsubscribe {
            url: "https://x/\r\nBcc: eve@example.com".into(),
            one_click: false,
        });
        assert!(build(&from, bad).is_err());
    }

    #[test]
    fn a_sender_replaces_the_from_and_sets_the_envelope() {
        let from = parse_from("Huxley <huxley@example.com>").unwrap();
        let mut e = action_email("a@example.org", "S", "Hi", "Body", "Go", "https://x/", "F");
        e.sender = Some(Sender {
            from: "\"Acme, News\" <news@acme.example>".into(),
            reply_to: Some("hello@acme.example".into()),
            return_path: Some("bounces+ab12@acme.example".into()),
            bounce_token: Some("ab12".into()),
        });
        e.message_id = Some("hxm.ab12@acme.example".into());
        let message = build(&from, e.clone()).unwrap();
        assert_eq!(
            message
                .envelope()
                .from()
                .map(ToString::to_string)
                .as_deref(),
            Some("bounces+ab12@acme.example")
        );
        let mime = String::from_utf8(message.formatted()).unwrap();
        assert!(
            mime.contains("Message-ID: <hxm.ab12@acme.example>"),
            "{mime}"
        );
        assert!(mime.contains("news@acme.example"), "{mime}");
        assert!(mime.contains("Reply-To: hello@acme.example"), "{mime}");
        assert!(!mime.contains("huxley@example.com"), "{mime}");
        assert!(mime.contains("X-Huxley-Bounce-Token: ab12\r\n"), "{mime}");
        // A header can't be smuggled in through the bounce token.
        let mut bad = e.clone();
        bad.sender.as_mut().unwrap().bounce_token = Some("ab\r\nBcc: eve@example.com".into());
        assert!(build(&from, bad).is_err());
        // A header can't be smuggled in through the Message-ID.
        let mut bad = e.clone();
        bad.message_id = Some("x@y\r\nBcc: eve@example.com".into());
        assert!(build(&from, bad).is_err());
        // A bad address is refused, not sent from the instance's.
        e.sender.as_mut().unwrap().from = "not an address".into();
        assert!(build(&from, e).is_err());
    }

    #[tokio::test]
    async fn a_fallback_sends_with_the_first_while_it_is_set() {
        let (first, first_live) = Mailer::live();
        let (system, sent) = Mailer::memory();
        let mailer = first.or(system);
        assert!(mailer.enabled());
        assert_eq!(mailer.from_address().as_deref(), Some("huxley@example.com"));
        assert!(mailer.keeps_return_path());
        let e = action_email("a@example.org", "S", "Hi", "Body", "Go", "https://x/", "F");
        mailer.send(e.clone()).await.unwrap();
        assert_eq!(sent.lock().unwrap().len(), 1);
        // Once the first is set up, it sends instead.
        let (own, own_sent) = Mailer::memory();
        first_live.set(own);
        mailer.send(e.clone()).await.unwrap();
        assert_eq!(sent.lock().unwrap().len(), 1);
        assert_eq!(own_sent.lock().unwrap().len(), 1);
        // Turned off again: back to the second.
        first_live.set(Mailer::disabled());
        mailer.send(e).await.unwrap();
        assert_eq!(sent.lock().unwrap().len(), 2);
        assert!(!Mailer::disabled().or(Mailer::disabled()).enabled());
        assert!(!Mailer::disabled().keeps_return_path());
        // Set up but unusable: no falling back, every send fails.
        first_live.set(Mailer::broken("the saved secret can't be read"));
        assert!(mailer.enabled());
        assert!(mailer.from_address().is_none());
        assert!(
            mailer
                .send(action_email(
                    "a@example.org",
                    "S",
                    "Hi",
                    "B",
                    "Go",
                    "https://x/",
                    "F"
                ))
                .await
                .is_err()
        );
        assert_eq!(sent.lock().unwrap().len(), 2);
    }

    // lettre's connection pool needs a runtime to drop in.
    #[tokio::test]
    async fn config_validation() {
        let smtp = |host: &str, port: u16, from: &str| EmailConfig {
            transport: EmailTransport::Smtp(SmtpServer {
                host: host.into(),
                port,
                security: SmtpSecurity::None,
                username: String::new(),
                password: String::new(),
            }),
            from: from.into(),
        };
        assert!(Mailer::from_config(&smtp("localhost", 1025, "Huxley <h@example.com>")).is_ok());
        assert!(Mailer::from_config(&smtp("localhost", 1025, "h@example.com")).is_ok());
        assert!(matches!(
            Mailer::from_config(&smtp("localhost", 1025, "not an address")),
            Err(EmailError::InvalidFrom)
        ));
        assert!(matches!(
            Mailer::from_config(&smtp("smtp://x", 25, "h@example.com")),
            Err(EmailError::InvalidUrl(_))
        ));
        assert!(matches!(
            Mailer::from_config(&smtp("localhost", 0, "h@example.com")),
            Err(EmailError::InvalidUrl(_))
        ));
        // Graph: needs the app's ID and secret.
        let graph = GraphConfig {
            tenant_id: "contoso.onmicrosoft.com".into(),
            client_id: "app".into(),
            client_secret: SecretString::from("s3cret"),
            ..GraphConfig::default()
        };
        let with = |graph: GraphConfig| EmailConfig {
            transport: EmailTransport::Graph(graph),
            from: "Huxley <h@example.com>".into(),
        };
        let mailer = Mailer::from_config(&with(graph.clone())).unwrap();
        assert!(mailer.enabled());
        assert!(format!("{mailer:?}").contains("graph"));
        assert!(!format!("{mailer:?}").contains("s3cret"));
        let no_secret = GraphConfig {
            client_secret: SecretString::from(" "),
            ..graph.clone()
        };
        assert!(matches!(
            Mailer::from_config(&with(no_secret)),
            Err(EmailError::InvalidGraph(_))
        ));
        let bad_tenant = GraphConfig {
            tenant_id: "a/b".into(),
            ..graph
        };
        assert!(matches!(
            Mailer::from_config(&with(bad_tenant)),
            Err(EmailError::InvalidGraph(_))
        ));
    }

    #[tokio::test]
    async fn a_live_mailer_follows_its_settings() {
        let (live, handle) = Mailer::live();
        let copy = live.clone();
        assert!(!copy.enabled());
        let email = || action_email("a@example.com", "S", "G", "B", "Go", "https://x", "F");
        assert!(matches!(
            copy.send(email()).await,
            Err(EmailError::Disabled)
        ));
        let (memory, store) = Mailer::memory();
        handle.set(memory);
        assert!(copy.enabled());
        copy.send(email()).await.unwrap();
        copy.check().await.unwrap();
        assert_eq!(store.lock().unwrap().len(), 1);
        // Setting a live mailer inside itself turns it off rather than looping.
        handle.set(live.clone());
        assert!(!copy.enabled());
        handle.set(Mailer::disabled());
        assert!(!live.enabled());
    }

    #[tokio::test]
    async fn memory_mailer_records() {
        let (mailer, store) = Mailer::memory();
        mailer
            .send(action_email(
                "a@example.com",
                "S",
                "G",
                "B",
                "Go",
                "https://x",
                "F",
            ))
            .await
            .unwrap();
        assert_eq!(store.lock().unwrap().len(), 1);
        assert!(matches!(
            Mailer::disabled()
                .send(action_email(
                    "a@example.com",
                    "S",
                    "G",
                    "B",
                    "Go",
                    "https://x",
                    "F"
                ))
                .await,
            Err(EmailError::Disabled)
        ));
    }
}
