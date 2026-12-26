//! How the instance sends its own email (ADR-121): SMTP or Microsoft Graph,
//! kept in the `system_email` row and set up in the first-run wizard or
//! Settings. The SMTP password or the Graph client secret is sealed with
//! huxley-crypto under the root organization's data key, as integration
//! connection secrets are, and never returned once saved.
//!
//! Every process runs one live mailer ([`huxley_email::Mailer::live`]): the
//! API process that saves new settings swaps them in at once, and the others
//! notice `updated_at` change ([`watch`]).

use std::time::Duration as StdDuration;

use huxley_core::RequestContext;
use huxley_crypto::{Binding, Crypto};
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::{
    Email, EmailConfig, EmailTransport, GraphConfig, LiveMailer, Mailer, SmtpSecurity, SmtpServer,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{AuthError, AuthResult, AuthService};

/// The binding purpose of the sealed secret.
const PURPOSE: &str = "system_email";

/// The settings, without the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "snake_case")]
pub enum Settings {
    Smtp(SmtpSettings),
    Graph(GraphSettings),
}

impl Settings {
    fn transport(&self) -> &'static str {
        match self {
            Self::Smtp(_) => "smtp",
            Self::Graph(_) => "graph",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    /// Empty: the server takes mail without a login.
    #[serde(default)]
    pub username: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphSettings {
    pub tenant_id: String,
    pub client_id: String,
    /// Another Microsoft cloud's Graph URL (e.g. `https://graph.microsoft.us/v1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Another cloud's sign-in URL (e.g. `https://login.microsoftonline.us`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_url: Option<String>,
}

/// The saved settings.
#[derive(Debug, Clone)]
pub struct Stored {
    pub from: String,
    pub settings: Settings,
    /// Whether a password or client secret is saved.
    pub has_secret: bool,
    pub updated_at: OffsetDateTime,
    secret: Option<(Uuid, Vec<u8>)>,
}

#[derive(sqlx::FromRow)]
struct Row {
    transport: String,
    from_address: String,
    settings: serde_json::Value,
    secret_id: Option<Uuid>,
    secret_sealed: Option<Vec<u8>>,
    updated_at: OffsetDateTime,
}

/// The saved settings, if email is set up. Needs system scope.
pub async fn get(conn: &mut PgConnection) -> AuthResult<Option<Stored>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT transport, from_address, settings, secret_id, secret_sealed, updated_at \
           FROM system_email",
    )
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let mut value = row.settings;
    value["transport"] = json!(row.transport);
    let settings: Settings = serde_json::from_value(value)
        .map_err(|e| AuthError::InvalidEmailSettings(format!("saved settings: {e}")))?;
    let secret = row.secret_id.zip(row.secret_sealed);
    Ok(Some(Stored {
        from: row.from_address,
        settings,
        has_secret: secret.is_some(),
        updated_at: row.updated_at,
        secret,
    }))
}

/// Whether email is set up. Needs system scope.
pub async fn configured(conn: &mut PgConnection) -> AuthResult<bool> {
    let (set,): (bool,) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM system_email)")
        .fetch_one(conn)
        .await?;
    Ok(set)
}

async fn open(crypto: &Crypto, stored: &Stored) -> AuthResult<Option<Zeroizing<String>>> {
    let Some((id, sealed)) = &stored.secret else {
        return Ok(None);
    };
    let plain = crypto
        .decrypt(
            Binding {
                purpose: PURPOSE,
                record: *id,
            },
            sealed,
        )
        .await?;
    let text = String::from_utf8(plain.to_vec())
        .map_err(|_| AuthError::InvalidEmailSettings("the saved secret isn't text".into()))?;
    Ok(Some(Zeroizing::new(text)))
}

/// The mailer settings for `settings` with `secret`.
pub fn config(from: &str, settings: &Settings, secret: Option<&str>) -> EmailConfig {
    let secret = secret.unwrap_or_default().to_owned();
    let transport = match settings {
        Settings::Smtp(s) => EmailTransport::Smtp(SmtpServer {
            host: s.host.trim().to_owned(),
            port: s.port,
            security: s.security,
            username: s.username.trim().to_owned(),
            password: if s.username.trim().is_empty() {
                String::new()
            } else {
                secret
            },
        }),
        Settings::Graph(g) => EmailTransport::Graph(GraphConfig {
            tenant_id: g.tenant_id.trim().to_owned(),
            client_id: g.client_id.trim().to_owned(),
            client_secret: secret.into(),
            url: g.url.clone().filter(|u| !u.trim().is_empty()),
            login_url: g.login_url.clone().filter(|u| !u.trim().is_empty()),
        }),
    };
    EmailConfig {
        transport,
        from: from.trim().to_owned(),
    }
}

/// Checks the settings and builds a mailer with them.
pub fn mailer(from: &str, settings: &Settings, secret: Option<&str>) -> AuthResult<Mailer> {
    if let Settings::Smtp(s) = settings
        && !s.username.trim().is_empty()
        && secret.is_none_or(str::is_empty)
    {
        return Err(AuthError::InvalidEmailSettings(
            "a password is required with a username".into(),
        ));
    }
    Mailer::from_config(&config(from, settings, secret))
        .map_err(|e| AuthError::InvalidEmailSettings(e.to_string()))
}

/// The secret to use with `settings`: `new` when given (empty: none), else
/// the saved one when the saved settings use the same transport.
async fn resolve_secret(
    crypto: &Crypto,
    stored: Option<&Stored>,
    settings: &Settings,
    new: Option<&str>,
) -> AuthResult<Option<Zeroizing<String>>> {
    if let Some(new) = new {
        return Ok((!new.is_empty()).then(|| Zeroizing::new(new.to_owned())));
    }
    match stored {
        Some(s) if s.settings.transport() == settings.transport() => open(crypto, s).await,
        _ => Ok(None),
    }
}

/// The instance's mailer from the saved settings (disabled when there are
/// none, or they can't be used), and when they were saved.
pub async fn load(db: &PgPool, crypto: &Crypto) -> AuthResult<(Option<OffsetDateTime>, Mailer)> {
    let mut tx = begin_scoped(db, &OrgScope::System).await?;
    let stored = get(&mut tx).await?;
    tx.commit().await?;
    let Some(stored) = stored else {
        return Ok((None, Mailer::disabled()));
    };
    let secret = open(crypto, &stored).await?;
    let mailer = mailer(
        &stored.from,
        &stored.settings,
        secret.as_deref().map(String::as_str),
    )?;
    Ok((Some(stored.updated_at), mailer))
}

async fn saved_at(db: &PgPool) -> AuthResult<Option<OffsetDateTime>> {
    let mut tx = begin_scoped(db, &OrgScope::System).await?;
    let at: Option<(OffsetDateTime,)> = sqlx::query_as("SELECT updated_at FROM system_email")
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(at.map(|(at,)| at))
}

/// Keeps `live` on the saved settings: loads them now, then checks every
/// `every` whether they changed (in another process) until `stop` resolves.
pub async fn watch(
    db: PgPool,
    crypto: Crypto,
    live: LiveMailer,
    every: StdDuration,
    stop: impl std::future::Future<Output = ()>,
) {
    let mut loaded: Option<Option<OffsetDateTime>> = None;
    let mut stop = std::pin::pin!(stop);
    loop {
        match saved_at(&db).await {
            Ok(at) if loaded == Some(at) => {}
            Ok(_) => match load(&db, &crypto).await {
                Ok((at, mailer)) => {
                    if at.is_none() {
                        tracing::warn!(
                            "email isn't set up: set it up in Settings → Email to send password resets, invitations and notifications"
                        );
                    }
                    live.set(mailer);
                    loaded = Some(at);
                }
                Err(error) => {
                    tracing::error!(%error, "the saved email settings can't be used");
                    live.set(Mailer::disabled());
                    loaded = Some(saved_at(&db).await.ok().flatten());
                }
            },
            Err(error) => tracing::warn!(%error, "checking the email settings failed"),
        }
        tokio::select! {
            () = &mut stop => return,
            () = tokio::time::sleep(every) => {}
        }
    }
}

/// New settings. `secret` is the SMTP password or the Graph client secret:
/// none keeps the saved one (when the transport stays the same), empty
/// removes it.
#[derive(Debug, Clone)]
pub struct Change {
    pub from: String,
    pub settings: Settings,
    pub secret: Option<String>,
}

impl AuthService {
    /// Sends with `live` (whose settings this service changes) rather than a
    /// fixed mailer.
    #[must_use]
    pub fn with_live_mailer(mut self, mailer: Mailer, live: LiveMailer) -> Self {
        self.mailer = mailer;
        self.live = Some(live);
        self
    }

    /// The saved settings, if email is set up.
    pub async fn email_settings(&self) -> AuthResult<Option<Stored>> {
        let mut tx = begin_scoped(&self.db, &OrgScope::System).await?;
        let stored = get(&mut tx).await?;
        tx.commit().await?;
        Ok(stored)
    }

    /// Checks and saves new settings, and sends with them from now on.
    pub async fn save_email_settings(
        &self,
        ctx: &RequestContext,
        user: Option<Uuid>,
        change: Change,
    ) -> AuthResult<Stored> {
        let stored = self.email_settings().await?;
        let secret = resolve_secret(
            &self.crypto,
            stored.as_ref(),
            &change.settings,
            change.secret.as_deref(),
        )
        .await?;
        // An SMTP server without a login keeps no password.
        let secret = match &change.settings {
            Settings::Smtp(s) if s.username.trim().is_empty() => None,
            _ => secret,
        };
        let secret_text = secret.as_deref().map(String::as_str);
        let mailer = mailer(&change.from, &change.settings, secret_text)?;
        let from = huxley_email::parse_from(&change.from)
            .map_err(|e| AuthError::InvalidEmailSettings(e.to_string()))?
            .to_string();
        let mut settings = serde_json::to_value(&change.settings)
            .map_err(|e| AuthError::InvalidEmailSettings(e.to_string()))?;
        if let Some(map) = settings.as_object_mut() {
            map.remove("transport");
        }
        let mut tx = begin_scoped(&self.db, &OrgScope::System).await?;
        let sealed = match secret_text {
            None => None,
            Some(secret) => {
                let (root,): (Uuid,) =
                    sqlx::query_as("SELECT id FROM organizations WHERE parent_id IS NULL")
                        .fetch_optional(&mut *tx)
                        .await?
                        .ok_or(AuthError::NoRootOrg)?;
                let id = Uuid::now_v7();
                let sealed = self
                    .crypto
                    .encrypt(
                        root,
                        Binding {
                            purpose: PURPOSE,
                            record: id,
                        },
                        secret.as_bytes(),
                    )
                    .await?;
                Some((root, id, sealed))
            }
        };
        sqlx::query(
            "INSERT INTO system_email (transport, from_address, settings, secret_org_id, secret_id, \
                                       secret_sealed, updated_by, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, now()) \
             ON CONFLICT (id) DO UPDATE SET transport = $1, from_address = $2, settings = $3, \
                 secret_org_id = $4, secret_id = $5, secret_sealed = $6, updated_by = $7, \
                 updated_at = now()",
        )
        .bind(change.settings.transport())
        .bind(&from)
        .bind(&settings)
        .bind(sealed.as_ref().map(|s| s.0))
        .bind(sealed.as_ref().map(|s| s.1))
        .bind(sealed.as_ref().map(|s| s.2.clone()))
        .bind(user)
        .execute(&mut *tx)
        .await?;
        let secret_changed = change.secret.is_some()
            || stored
                .as_ref()
                .is_some_and(|s| s.has_secret != sealed.is_some());
        audit::record(
            &mut tx,
            ctx,
            AuditRecord::new("instance.email_updated").details(json!({
                "transport": change.settings.transport(),
                "from": from,
                "settings": settings,
                "secretChanged": secret_changed,
            })),
        )
        .await?;
        let saved = get(&mut tx).await?.ok_or(AuthError::EmailNotConfigured)?;
        tx.commit().await?;
        if let Some(live) = &self.live {
            live.set(mailer);
        }
        Ok(saved)
    }

    /// Tries settings without saving them: connects and signs in, then
    /// sends a test message to `to`. A missing secret is the saved one.
    /// Errors are for showing to the person testing.
    pub async fn test_email_settings(&self, change: Change, to: &str) -> AuthResult<()> {
        let stored = self.email_settings().await?;
        let secret = resolve_secret(
            &self.crypto,
            stored.as_ref(),
            &change.settings,
            change.secret.as_deref(),
        )
        .await?;
        let mailer = mailer(
            &change.from,
            &change.settings,
            secret.as_deref().map(String::as_str),
        )?;
        let fail = |e: huxley_email::EmailError| AuthError::SendFailed(e.to_string());
        let to = crate::normalize_email(to)?;
        mailer.check().await.map_err(fail)?;
        let how = match &change.settings {
            Settings::Smtp(s) => format!("the SMTP server {}:{}", s.host.trim(), s.port),
            Settings::Graph(_) => "Microsoft Graph".to_owned(),
        };
        let body = format!(
            "This is a test message from Huxley, sent through {how}. If you can read it, Huxley can send email."
        );
        mailer
            .send(Email {
                to: to.clone(),
                subject: "Huxley test email".into(),
                html: format!(
                    "<!doctype html><html><body style=\"font-family:system-ui,sans-serif;color:#1f2328\"><p>{}</p></body></html>",
                    huxley_email::escape_html(&body)
                ),
                text: format!("{body}\n"),
                reply: None,
                attachments: Vec::new(),
                sender: None,
                list_unsubscribe: None,
            })
            .await
            .map_err(fail)
    }
}
