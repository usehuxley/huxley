//! `/api/v1/platform/email`: how the instance sends its own email (ADR-121),
//! SMTP or Microsoft Graph, and a test message to check settings before
//! saving them. The password or client secret is write-only. Needs
//! `platform:email:manage` (instance-wide); the first-run wizard uses the
//! same endpoints.

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use http::StatusCode;
use huxley_auth::AuthError;
use huxley_auth::system_email::{Change, GraphSettings, Settings, SmtpSettings, Stored};
use huxley_authz::permissions;
use huxley_email::SmtpSecurity;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/platform/email",
            get(get_email_settings).put(put_email_settings),
        )
        .route("/platform/email/test", post(test_email_settings))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmailTransportKind {
    Smtp,
    Graph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmtpSecurityKind {
    /// TLS from the start (usually port 465).
    Tls,
    /// STARTTLS (usually port 587).
    StartTls,
    /// Neither: only for a relay on your own network.
    None,
}

impl From<SmtpSecurityKind> for SmtpSecurity {
    fn from(k: SmtpSecurityKind) -> Self {
        match k {
            SmtpSecurityKind::Tls => Self::Tls,
            SmtpSecurityKind::StartTls => Self::StartTls,
            SmtpSecurityKind::None => Self::None,
        }
    }
}

impl From<SmtpSecurity> for SmtpSecurityKind {
    fn from(k: SmtpSecurity) -> Self {
        match k {
            SmtpSecurity::Tls => Self::Tls,
            SmtpSecurity::StartTls => Self::StartTls,
            SmtpSecurity::None => Self::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SmtpFields {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurityKind,
    /// Empty: the server takes mail without a login.
    #[serde(default)]
    pub username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphFields {
    /// The Entra tenant's ID or domain.
    pub tenant_id: String,
    /// The app registration's application (client) ID.
    pub client_id: String,
    /// Another Microsoft cloud's Graph URL, e.g. `https://graph.microsoft.us/v1.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Another cloud's sign-in URL, e.g. `https://login.microsoftonline.us`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_url: Option<String>,
}

/// The saved settings. The password or client secret is never returned.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmailSettingsView {
    /// Whether email is set up.
    pub configured: bool,
    /// Whether email can be sent with links (needs `auth.public_url` too).
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<EmailTransportKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smtp: Option<SmtpFields>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<GraphFields>,
    /// Whether a password (SMTP) or client secret (Graph) is saved.
    pub has_secret: bool,
    #[serde(
        with = "time::serde::rfc3339::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub updated_at: Option<OffsetDateTime>,
}

impl EmailSettingsView {
    pub(crate) fn new(stored: Option<Stored>, enabled: bool) -> Self {
        let Some(stored) = stored else {
            return Self {
                configured: false,
                enabled,
                transport: None,
                from: None,
                smtp: None,
                graph: None,
                has_secret: false,
                updated_at: None,
            };
        };
        let (transport, smtp, graph) = match stored.settings {
            Settings::Smtp(s) => (
                EmailTransportKind::Smtp,
                Some(SmtpFields {
                    host: s.host,
                    port: s.port,
                    security: s.security.into(),
                    username: s.username,
                }),
                None,
            ),
            Settings::Graph(g) => (
                EmailTransportKind::Graph,
                None,
                Some(GraphFields {
                    tenant_id: g.tenant_id,
                    client_id: g.client_id,
                    url: g.url,
                    login_url: g.login_url,
                }),
            ),
        };
        Self {
            configured: true,
            enabled,
            transport: Some(transport),
            from: Some(stored.from),
            smtp,
            graph,
            has_secret: stored.has_secret,
            updated_at: Some(stored.updated_at),
        }
    }
}

/// New settings.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmailSettingsRequest {
    pub transport: EmailTransportKind,
    /// The From address: `Name <address>` or a bare address. With Graph,
    /// the mailbox mail is sent as.
    pub from: String,
    /// With `transport: smtp`.
    pub smtp: Option<SmtpFields>,
    /// With `transport: graph`.
    pub graph: Option<GraphFields>,
    /// The SMTP password or Graph client secret. Leave it out to keep the
    /// saved one; empty removes it.
    pub secret: Option<String>,
}

impl EmailSettingsRequest {
    pub(crate) fn change(self) -> ApiResult<Change> {
        let settings = match self.transport {
            EmailTransportKind::Smtp => {
                let s = self.smtp.ok_or_else(|| {
                    ApiError::validation().with_field_error("/smtp", "Enter the SMTP server.")
                })?;
                Settings::Smtp(SmtpSettings {
                    host: s.host,
                    port: s.port,
                    security: s.security.into(),
                    username: s.username,
                })
            }
            EmailTransportKind::Graph => {
                let g = self.graph.ok_or_else(|| {
                    ApiError::validation().with_field_error("/graph", "Enter the app registration.")
                })?;
                Settings::Graph(GraphSettings {
                    tenant_id: g.tenant_id,
                    client_id: g.client_id,
                    url: g.url,
                    login_url: g.login_url,
                })
            }
        };
        Ok(Change {
            from: self.from,
            settings,
            secret: self.secret,
        })
    }
}

/// Settings to try, and who gets the test message.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmailTestRequest {
    #[serde(flatten)]
    pub settings: EmailSettingsRequest,
    /// Where the test message goes.
    pub to: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmailTestResult {
    /// The address the test message went to.
    pub sent_to: String,
}

/// Errors from saving, testing or sending with email settings.
pub(crate) fn map_email(error: AuthError) -> ApiError {
    match error {
        AuthError::InvalidEmailSettings(m) => ApiError::validation().with_field_error("", m),
        AuthError::SendFailed(m) => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "email-failed",
            "The email couldn't be sent",
        )
        .with_detail(m),
        AuthError::InvalidEmail => {
            ApiError::validation().with_field_error("/to", "Enter a valid email address.")
        }
        AuthError::NoRootOrg => ApiError::conflict("Run `huxley admin bootstrap` first."),
        other => crate::authz::map_auth(other),
    }
}

/// How the instance sends its email.
#[utoipa::path(get, path = "/api/v1/platform/email", operation_id = "get_email_settings", tag = "system",
    responses((status = 200, body = EmailSettingsView)))]
pub async fn get_email_settings(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<EmailSettingsView>> {
    authed.require_instance(permissions::EMAIL_MANAGE)?;
    let stored = state.auth.email_settings().await.map_err(map_email)?;
    Ok(Json(EmailSettingsView::new(
        stored,
        state.auth.email_enabled(),
    )))
}

/// Saves new settings; they're used at once.
#[utoipa::path(put, path = "/api/v1/platform/email", operation_id = "put_email_settings", tag = "system",
    request_body = EmailSettingsRequest,
    responses((status = 200, body = EmailSettingsView),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn put_email_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<EmailSettingsRequest>,
) -> ApiResult<Json<EmailSettingsView>> {
    authed.require_instance(permissions::EMAIL_MANAGE)?;
    let stored = state
        .auth
        .save_email_settings(
            &authed.user.ctx,
            Some(authed.user.auth.user.id),
            body.change()?,
        )
        .await
        .map_err(map_email)?;
    Ok(Json(EmailSettingsView::new(
        Some(stored),
        state.auth.email_enabled(),
    )))
}

/// Tries settings without saving them: connects, signs in, and sends a test
/// message. Leave `secret` out to use the saved one.
#[utoipa::path(post, path = "/api/v1/platform/email/test", operation_id = "test_email_settings", tag = "system",
    request_body = EmailTestRequest,
    responses((status = 200, body = EmailTestResult),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn test_email_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<EmailTestRequest>,
) -> ApiResult<Json<EmailTestResult>> {
    authed.require_instance(permissions::EMAIL_MANAGE)?;
    let to = body.to.trim().to_owned();
    state
        .auth
        .test_email_settings(body.settings.change()?, &to)
        .await
        .map_err(map_email)?;
    Ok(Json(EmailTestResult { sent_to: to }))
}
