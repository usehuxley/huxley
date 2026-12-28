//! How the instance sends its own email (ADR-121): SMTP or Microsoft Graph,
//! kept in the `system_email` row and set up in the first-run wizard or
//! Settings. The SMTP password or the Graph client secret is sealed with
//! huxley-crypto under the root organization's data key, as integration
//! connection secrets are, and never returned once saved.
//!
//! Every process runs one live mailer ([`huxley_email::Mailer::live`]): the
//! API process that saves new settings swaps them in at once, and the others
//! notice `updated_at` change ([`watch`]).
//!
//! Marketing email may have an account of its own (sc-337), kept the same
//! way in the `marketing_mailer` row (purpose `marketing_mailer`), so bulk
//! sends don't affect the system mailer's reputation; without one,
//! marketing email goes through the system mailer ([`Slot`]).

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

/// Which mailer account: the instance's own, or marketing email's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// `system_email`: everything the instance sends (ADR-121).
    System,
    /// `marketing_mailer`: campaign email and sign-up confirmations, when
    /// set (sc-337).
    Marketing,
}

impl Slot {
    fn table(self) -> &'static str {
        match self {
            Self::System => "system_email",
            Self::Marketing => "marketing_mailer",
        }
    }

    /// The binding purpose of the sealed secret.
    fn purpose(self) -> &'static str {
        match self {
            Self::System => "system_email",
            Self::Marketing => "marketing_mailer",
        }
    }

    fn audit_action(self) -> &'static str {
        match self {
            Self::System => "instance.email_updated",
            Self::Marketing => "marketing.mailer_updated",
        }
    }
}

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
    slot: Slot,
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
    get_slot(conn, Slot::System).await
}

/// The saved settings of a mailer account, if it's set up. Needs system
/// scope.
pub async fn get_slot(conn: &mut PgConnection, slot: Slot) -> AuthResult<Option<Stored>> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT transport, from_address, settings, secret_id, secret_sealed, updated_at \
           FROM {}",
        slot.table()
    )))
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
        slot,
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
                purpose: stored.slot.purpose(),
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
    load_slot(db, crypto, Slot::System).await
}

/// [`load`] for a mailer account.
pub async fn load_slot(
    db: &PgPool,
    crypto: &Crypto,
    slot: Slot,
) -> AuthResult<(Option<OffsetDateTime>, Mailer)> {
    let mut tx = begin_scoped(db, &OrgScope::System).await?;
    let stored = get_slot(&mut tx, slot).await?;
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

async fn saved_at(db: &PgPool, slot: Slot) -> AuthResult<Option<OffsetDateTime>> {
    let mut tx = begin_scoped(db, &OrgScope::System).await?;
    let at: Option<(OffsetDateTime,)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT updated_at FROM {}",
        slot.table()
    )))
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
    watch_slot(db, crypto, live, Slot::System, every, stop).await;
}

/// What a mailer account whose saved settings can't be used sends with:
/// nothing for the system mailer; for the marketing mailer, a mailer that
/// fails, so marketing email doesn't fall back to the system mailer.
pub fn unusable(slot: Slot, error: &AuthError) -> Mailer {
    match slot {
        Slot::System => Mailer::disabled(),
        Slot::Marketing => Mailer::broken(&format!("the marketing mailer can't be used: {error}")),
    }
}

/// [`watch`] for a mailer account.
pub async fn watch_slot(
    db: PgPool,
    crypto: Crypto,
    live: LiveMailer,
    slot: Slot,
    every: StdDuration,
    stop: impl std::future::Future<Output = ()>,
) {
    let mut loaded: Option<Option<OffsetDateTime>> = None;
    let mut stop = std::pin::pin!(stop);
    loop {
        match saved_at(&db, slot).await {
            Ok(at) if loaded == Some(at) => {}
            Ok(_) => match load_slot(&db, &crypto, slot).await {
                Ok((at, mailer)) => {
                    if at.is_none() && slot == Slot::System {
                        tracing::warn!(
                            "email isn't set up: set it up in Settings → Email to send password resets, invitations and notifications"
                        );
                    }
                    live.set(mailer);
                    loaded = Some(at);
                }
                Err(error) => {
                    tracing::error!(%error, table = slot.table(), "the saved email settings can't be used");
                    live.set(unusable(slot, &error));
                    loaded = Some(saved_at(&db, slot).await.ok().flatten());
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
        self.save_slot(ctx, user, change, Slot::System).await
    }

    /// The marketing mailer's saved settings, if it's set up (sc-337).
    pub async fn marketing_mailer_settings(&self) -> AuthResult<Option<Stored>> {
        let mut tx = begin_scoped(&self.db, &OrgScope::System).await?;
        let stored = get_slot(&mut tx, Slot::Marketing).await?;
        tx.commit().await?;
        Ok(stored)
    }

    /// Checks and saves the marketing mailer; marketing email goes through
    /// it from now on.
    pub async fn save_marketing_mailer(
        &self,
        ctx: &RequestContext,
        user: Option<Uuid>,
        change: Change,
    ) -> AuthResult<Stored> {
        self.save_slot(ctx, user, change, Slot::Marketing).await
    }

    /// Removes the marketing mailer: marketing email goes through the
    /// system mailer again. True if there was one.
    pub async fn remove_marketing_mailer(&self, ctx: &RequestContext) -> AuthResult<bool> {
        let mut tx = begin_scoped(&self.db, &OrgScope::System).await?;
        let gone = sqlx::query("DELETE FROM marketing_mailer")
            .execute(&mut *tx)
            .await?
            .rows_affected()
            > 0;
        if gone {
            audit::record(&mut tx, ctx, AuditRecord::new("marketing.mailer_removed")).await?;
        }
        tx.commit().await?;
        if let Some(m) = &self.marketing {
            m.1.set(Mailer::disabled());
        }
        Ok(gone)
    }

    /// [`Self::test_email_settings`] for the marketing mailer: a missing
    /// secret is its saved one.
    pub async fn test_marketing_mailer(&self, change: Change, to: &str) -> AuthResult<()> {
        self.test_slot(change, to, Slot::Marketing).await
    }

    async fn save_slot(
        &self,
        ctx: &RequestContext,
        user: Option<Uuid>,
        change: Change,
        slot: Slot,
    ) -> AuthResult<Stored> {
        let stored = {
            let mut tx = begin_scoped(&self.db, &OrgScope::System).await?;
            let stored = get_slot(&mut tx, slot).await?;
            tx.commit().await?;
            stored
        };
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
                            purpose: slot.purpose(),
                            record: id,
                        },
                        secret.as_bytes(),
                    )
                    .await?;
                Some((root, id, sealed))
            }
        };
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {} (transport, from_address, settings, secret_org_id, secret_id, \
                             secret_sealed, updated_by, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, now()) \
             ON CONFLICT (id) DO UPDATE SET transport = $1, from_address = $2, settings = $3, \
                 secret_org_id = $4, secret_id = $5, secret_sealed = $6, updated_by = $7, \
                 updated_at = now()",
            slot.table()
        )))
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
            AuditRecord::new(slot.audit_action()).details(json!({
                "transport": change.settings.transport(),
                "from": from,
                "settings": settings,
                "secretChanged": secret_changed,
            })),
        )
        .await?;
        let saved = get_slot(&mut tx, slot)
            .await?
            .ok_or(AuthError::EmailNotConfigured)?;
        tx.commit().await?;
        let live = match slot {
            Slot::System => self.live.as_ref(),
            Slot::Marketing => self.marketing.as_ref().map(|m| &m.1),
        };
        if let Some(live) = live {
            live.set(mailer);
        }
        Ok(saved)
    }

    /// Tries settings without saving them: connects and signs in, then
    /// sends a test message to `to`. A missing secret is the saved one.
    /// Errors are for showing to the person testing.
    pub async fn test_email_settings(&self, change: Change, to: &str) -> AuthResult<()> {
        self.test_slot(change, to, Slot::System).await
    }

    async fn test_slot(&self, change: Change, to: &str, slot: Slot) -> AuthResult<()> {
        let stored = {
            let mut tx = begin_scoped(&self.db, &OrgScope::System).await?;
            let stored = get_slot(&mut tx, slot).await?;
            tx.commit().await?;
            stored
        };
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
        let body = match slot {
            Slot::System => format!(
                "This is a test message from Huxley, sent through {how}. If you can read it, Huxley can send email."
            ),
            Slot::Marketing => format!(
                "This is a test message from Huxley's marketing mailer, sent through {how}. If you can read it, Huxley can send marketing email with it."
            ),
        };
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
                message_id: None,
            })
            .await
            .map_err(fail)
    }
}
