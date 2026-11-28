//! Outgoing email (design doc §3: `lettre` for SMTP).
//!
//! [`Mailer`] sends plain-text + HTML messages over SMTP or through
//! Microsoft Graph, records them in memory (tests), or is disabled when
//! neither is configured: callers check [`Mailer::enabled`] to hide features
//! that need email.
//!
//! Configuration, one of:
//! - `email.smtp_url` (`HUXLEY_EMAIL__SMTP_URL[_FILE]`), e.g.
//!   `smtps://user:pass@smtp.example.com` (implicit TLS, port 465),
//!   `smtp://user:pass@smtp.example.com?tls=required` (STARTTLS, port 587), or
//!   `smtp://localhost:1025` (plain, local relays such as Mailpit);
//! - `email.graph` (`HUXLEY_EMAIL__GRAPH__TENANT_ID`, `__CLIENT_ID`,
//!   `__CLIENT_SECRET[_FILE]`): an Entra app registration with the Mail.Send
//!   application permission, sending as the From address's mailbox;
//!
//! and `email.from`, e.g. `Huxley <huxley@example.com>`.

use std::sync::{Arc, Mutex};

use lettre::message::{Mailbox, MultiPart, header::ContentType};
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Message, Tokio1Executor};
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;

/// Email settings (`[email]` in `huxley.toml`, or `HUXLEY_EMAIL__*`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EmailConfig {
    /// SMTP server URL. Unset: email is off, and features that need it
    /// (password reset, invites, verification) are hidden.
    pub smtp_url: Option<SecretString>,
    /// Send through Microsoft Graph instead of SMTP.
    pub graph: GraphConfig,
    /// The From address, e.g. `Huxley <huxley@example.com>`.
    pub from: Option<String>,
}

/// Sending through Microsoft Graph (`[email.graph]`): an Entra app
/// registration with the Mail.Send application permission. Mail goes out as
/// the From address's mailbox (or a reply's mailbox).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GraphConfig {
    /// The Entra tenant's ID (or domain). Unset: Graph isn't used.
    pub tenant_id: Option<String>,
    /// The app registration's application (client) ID.
    pub client_id: Option<String>,
    pub client_secret: Option<SecretString>,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpSecurity {
    /// TLS from the start (usually port 465).
    Tls,
    /// STARTTLS (usually port 587).
    StartTls,
    /// Neither: a server on your own network.
    None,
}

/// An SMTP server and the login to send with.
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
    #[error("invalid email.smtp_url: {0}")]
    InvalidUrl(String),
    #[error("email.from is required when email is set up, as `Name <address>`")]
    InvalidFrom,
    #[error("invalid email.graph: {0}")]
    InvalidGraph(String),
    #[error("set either email.smtp_url or email.graph, not both")]
    BothTransports,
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
            Transport::Disabled => "disabled",
        };
        f.debug_struct("Mailer")
            .field("transport", &kind)
            .field("from", &self.from.to_string())
            .finish()
    }
}

impl Mailer {
    pub fn from_config(config: &EmailConfig) -> Result<Self, EmailError> {
        // Empty counts as unset, so deployments can leave the variable blank.
        let smtp = config
            .smtp_url
            .as_ref()
            .filter(|u| !u.expose_secret().trim().is_empty());
        let graph = set(config.graph.tenant_id.as_deref());
        let from = || -> Result<Mailbox, EmailError> {
            config
                .from
                .as_deref()
                .ok_or(EmailError::InvalidFrom)?
                .parse()
                .map_err(|_| EmailError::InvalidFrom)
        };
        let url = match (smtp, graph) {
            (Some(_), Some(_)) => return Err(EmailError::BothTransports),
            (None, None) => return Ok(Self::disabled()),
            (None, Some(tenant)) => {
                return Ok(Self {
                    transport: Transport::Graph(Arc::new(GraphSender::new(&config.graph, tenant)?)),
                    from: from()?,
                });
            }
            (Some(url), None) => url,
        };
        let from = from()?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(url.expose_secret())
            .map_err(|e| EmailError::InvalidUrl(e.to_string()))?
            .timeout(Some(std::time::Duration::from_secs(15)))
            .build();
        Ok(Self {
            transport: Transport::Smtp(transport),
            from,
        })
    }

    /// A mailer for one SMTP server with its own login (a mailbox's), in
    /// place of the instance's. Messages need a `reply` (its From).
    pub fn server(server: &SmtpServer) -> Result<Self, EmailError> {
        let builder = match server.security {
            SmtpSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&server.host),
            SmtpSecurity::StartTls => {
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&server.host)
            }
            SmtpSecurity::None => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(
                &server.host,
            )),
        }
        .map_err(|e| EmailError::InvalidUrl(e.to_string()))?;
        let mut builder = builder
            .port(server.port)
            .timeout(Some(std::time::Duration::from_secs(15)));
        if !server.username.is_empty() {
            builder =
                builder.credentials(lettre::transport::smtp::authentication::Credentials::new(
                    server.username.clone(),
                    server.password.clone(),
                ));
        }
        Ok(Self {
            transport: Transport::Smtp(builder.build()),
            from: "Huxley <huxley@localhost.invalid>"
                .parse()
                .expect("valid mailbox"),
        })
    }

    pub fn disabled() -> Self {
        Self {
            transport: Transport::Disabled,
            from: "Huxley <huxley@localhost.invalid>"
                .parse()
                .expect("valid mailbox"),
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

    pub fn enabled(&self) -> bool {
        !matches!(self.transport, Transport::Disabled)
    }

    pub async fn send(&self, email: Email) -> Result<(), EmailError> {
        match &self.transport {
            Transport::Disabled => Err(EmailError::Disabled),
            Transport::Memory(store) => {
                store.lock().expect("store lock").push(email);
                Ok(())
            }
            Transport::Graph(graph) => {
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
                    .map_err(|e| EmailError::Send(e.to_string()))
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
    fn new(config: &GraphConfig, tenant: &str) -> Result<Self, EmailError> {
        let invalid = |m: &str| EmailError::InvalidGraph(m.to_owned());
        let client_id = set(config.client_id.as_deref())
            .ok_or_else(|| invalid("client_id is required with tenant_id"))?;
        let client_secret = config
            .client_secret
            .clone()
            .filter(|s| !s.expose_secret().trim().is_empty())
            .ok_or_else(|| invalid("client_secret is required with tenant_id"))?;
        if tenant.contains(['/', '?', '#']) || tenant.contains(char::is_whitespace) {
            return Err(invalid("tenant_id is a tenant's ID or domain"));
        }
        let graph_url = set(config.url.as_deref())
            .unwrap_or("https://graph.microsoft.com/v1.0")
            .trim_end_matches('/')
            .to_owned();
        let login_url = set(config.login_url.as_deref())
            .unwrap_or("https://login.microsoftonline.com")
            .trim_end_matches('/');
        let parsed = url::Url::parse(&graph_url).map_err(|_| invalid("url isn't a URL"))?;
        url::Url::parse(login_url).map_err(|_| invalid("login_url isn't a URL"))?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return Err(invalid("url must be http(s)"));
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
            .map_err(|()| EmailError::Send("email.graph.url can't have a path".into()))?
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
    let mut builder = Message::builder().to(to).subject(&email.subject);
    builder = match &email.reply {
        None => builder.from(from.clone()),
        Some(reply) => {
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
    builder
        .multipart(body)
        .map_err(|e| EmailError::Send(e.to_string()))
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

/// A simple transactional email with one call-to-action link.
pub fn action_email(
    to: &str,
    subject: &str,
    greeting: &str,
    body: &str,
    button: &str,
    link: &str,
    footer: &str,
) -> Email {
    let text = format!("{greeting}\n\n{body}\n\n{button}: {link}\n\n{footer}\n");
    let html = format!(
        "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;color:#1f2328;line-height:1.5\">\
         <p>{greeting}</p><p>{body}</p>\
         <p><a href=\"{link}\" style=\"display:inline-block;padding:10px 16px;background:#4f46e5;color:#fff;\
         border-radius:6px;text-decoration:none\">{button}</a></p>\
         <p style=\"color:#57606a;font-size:13px\">{footer}</p></body></html>",
        greeting = escape_html(greeting),
        body = escape_html(body),
        button = escape_html(button),
        link = escape_html(link),
        footer = escape_html(footer),
    );
    Email {
        to: to.to_owned(),
        subject: subject.to_owned(),
        text,
        html,
        reply: None,
        attachments: Vec::new(),
    }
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
    fn config_validation() {
        assert!(
            !Mailer::from_config(&EmailConfig::default())
                .unwrap()
                .enabled()
        );
        let no_from = EmailConfig {
            smtp_url: Some(SecretString::from("smtp://localhost:1025")),
            ..EmailConfig::default()
        };
        assert!(matches!(
            Mailer::from_config(&no_from),
            Err(EmailError::InvalidFrom)
        ));
        let bad_url = EmailConfig {
            smtp_url: Some(SecretString::from("nope://x")),
            from: Some("Huxley <h@example.com>".into()),
            ..EmailConfig::default()
        };
        assert!(matches!(
            Mailer::from_config(&bad_url),
            Err(EmailError::InvalidUrl(_))
        ));
        // Graph: needs the app's ID and secret, and isn't combined with SMTP.
        let graph = GraphConfig {
            tenant_id: Some("contoso.onmicrosoft.com".into()),
            client_id: Some("app".into()),
            client_secret: Some(SecretString::from("s3cret")),
            ..GraphConfig::default()
        };
        let with = |graph: GraphConfig, smtp: Option<&str>| EmailConfig {
            smtp_url: smtp.map(SecretString::from),
            graph,
            from: Some("Huxley <h@example.com>".into()),
        };
        let mailer = Mailer::from_config(&with(graph.clone(), None)).unwrap();
        assert!(mailer.enabled());
        assert!(format!("{mailer:?}").contains("graph"));
        assert!(!format!("{mailer:?}").contains("s3cret"));
        assert!(matches!(
            Mailer::from_config(&with(graph.clone(), Some("smtp://localhost:1025"))),
            Err(EmailError::BothTransports)
        ));
        let no_secret = GraphConfig {
            client_secret: Some(SecretString::from(" ")),
            ..graph.clone()
        };
        assert!(matches!(
            Mailer::from_config(&with(no_secret, None)),
            Err(EmailError::InvalidGraph(_))
        ));
        let bad_tenant = GraphConfig {
            tenant_id: Some("a/b".into()),
            ..graph
        };
        assert!(matches!(
            Mailer::from_config(&with(bad_tenant, None)),
            Err(EmailError::InvalidGraph(_))
        ));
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
