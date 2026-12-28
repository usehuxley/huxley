//! Settings → Marketing → Sender (sc-337): marketing email's own mailer
//! account and the sending-domain DNS check. Both need
//! `marketing:configure` (instance-wide) and Marketing on.
//!
//! - `/marketing/mailer`: an optional SMTP or Microsoft Graph account used
//!   only for marketing email (campaign email, sign-up confirmations), so
//!   bulk sends don't affect the system mailer's reputation. Kept like the
//!   system mailer (ADR-121): the password or client secret is sealed and
//!   write-only. Without one, marketing email goes through the system
//!   mailer.
//! - `/marketing/settings/dns-check`: looks up the SPF, DKIM (for a
//!   selector you give) and DMARC TXT records of the sender's domain and
//!   says what's missing. Only TXT lookups, only for a domain Huxley
//!   already sends or receives for, rate limited per user.
//! - `/marketing/settings/plus-check` (sc-376): sends a probe to
//!   `<bounce mailbox>+<token>@<domain>` and says whether it arrived in
//!   the bounce mailbox, i.e. whether VERP return paths work. Rate
//!   limited per user.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_marketing::dns::{self, Check};
use huxley_marketing::plus_check::{self, PlusCheck};
use huxley_marketing::settings;
use huxley_marketing::{MODULE, MarketingError};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::authz::Authed;
use crate::email_routes::{
    EmailSettingsRequest, EmailSettingsView, EmailTestRequest, EmailTestResult, map_email,
};
use crate::marketing_routes::{mailer_from, scoped};
use crate::module_routes::require_module;
use crate::{ApiError, ApiResult, AppState};

/// The DNS check's rate limit (per user) and resolver, and the
/// plus-addressing check's rate limit.
#[derive(Debug)]
pub struct DnsCheck {
    limiter: crate::rate_limit::RateLimiter,
    dns: dns::Dns,
    probes: crate::rate_limit::RateLimiter,
}

/// Plus-addressing probes each person may send a minute.
const PROBES_PER_MINUTE: u32 = 3;

impl DnsCheck {
    /// Looking records up with `dns` (fixed answers in tests).
    pub fn new(db: sqlx::PgPool, dns: dns::Dns) -> Self {
        Self {
            limiter: crate::rate_limit::RateLimiter::new(
                db.clone(),
                "marketing_dns_check",
                crate::DNS_CHECKS_PER_MINUTE,
                std::time::Duration::from_secs(60),
            ),
            dns,
            probes: crate::rate_limit::RateLimiter::new(
                db,
                "marketing_plus_check",
                PROBES_PER_MINUTE,
                std::time::Duration::from_secs(60),
            ),
        }
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/marketing/mailer",
            get(get_marketing_mailer)
                .put(put_marketing_mailer)
                .delete(delete_marketing_mailer),
        )
        .route("/marketing/mailer/test", post(test_marketing_mailer))
        .route("/marketing/settings/dns-check", post(check_sender_dns))
        .route(
            "/marketing/settings/plus-check",
            get(get_plus_check).post(start_plus_check),
        )
}

async fn configurer(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    authed.require_instance(permissions::MARKETING_CONFIGURE)
}

/// Marketing email's own mailer account, if one is set up. `enabled`
/// says whether marketing email can go out at all (through it, or the
/// system mailer).
#[utoipa::path(get, path = "/api/v1/marketing/mailer", operation_id = "get_marketing_mailer", tag = "marketing",
    responses((status = 200, body = EmailSettingsView)))]
pub async fn get_marketing_mailer(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<EmailSettingsView>> {
    configurer(&state, &authed).await?;
    let stored = state
        .auth
        .marketing_mailer_settings()
        .await
        .map_err(map_email)?;
    Ok(Json(EmailSettingsView::new(
        stored,
        state.auth.marketing_mailer().enabled(),
    )))
}

/// Saves marketing email's own mailer account; it's used at once.
#[utoipa::path(put, path = "/api/v1/marketing/mailer", operation_id = "put_marketing_mailer", tag = "marketing",
    request_body = EmailSettingsRequest,
    responses((status = 200, body = EmailSettingsView),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn put_marketing_mailer(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<EmailSettingsRequest>,
) -> ApiResult<Json<EmailSettingsView>> {
    configurer(&state, &authed).await?;
    let stored = state
        .auth
        .save_marketing_mailer(
            &authed.user.ctx,
            Some(authed.user.auth.user.id),
            body.change()?,
        )
        .await
        .map_err(map_email)?;
    Ok(Json(EmailSettingsView::new(
        Some(stored),
        state.auth.marketing_mailer().enabled(),
    )))
}

/// Removes it: marketing email goes through the system mailer again.
#[utoipa::path(delete, path = "/api/v1/marketing/mailer", operation_id = "delete_marketing_mailer", tag = "marketing",
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_marketing_mailer(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let gone = state
        .auth
        .remove_marketing_mailer(&authed.user.ctx)
        .await
        .map_err(map_email)?;
    if gone {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

/// Tries settings without saving them: connects, signs in, and sends a
/// test message. Leave `secret` out to use the saved one.
#[utoipa::path(post, path = "/api/v1/marketing/mailer/test", operation_id = "test_marketing_mailer", tag = "marketing",
    request_body = EmailTestRequest,
    responses((status = 200, body = EmailTestResult),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn test_marketing_mailer(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<EmailTestRequest>,
) -> ApiResult<Json<EmailTestResult>> {
    configurer(&state, &authed).await?;
    let to = body.to.trim().to_owned();
    state
        .auth
        .test_marketing_mailer(body.settings.change()?, &to)
        .await
        .map_err(map_email)?;
    Ok(Json(EmailTestResult { sent_to: to }))
}

/// What to check.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = MarketingDnsCheckRequest)]
pub struct DnsCheckRequest {
    /// The domain: one Huxley sends or receives for. Default: the saved
    /// From address's.
    #[serde(default)]
    pub domain: Option<String>,
    /// The DKIM selector your mail provider gave you (e.g. `selector1`);
    /// without one, DKIM isn't checked.
    #[serde(default)]
    pub dkim_selector: Option<String>,
}

/// Looks up the sending domain's SPF, DKIM and DMARC records and says
/// what's missing. Only for a domain Huxley sends or receives for (the
/// mailers', the mailboxes', or one added to the sending domains); 10
/// checks a minute per person.
#[utoipa::path(post, path = "/api/v1/marketing/settings/dns-check", operation_id = "check_marketing_sender_dns", tag = "marketing",
    request_body = DnsCheckRequest,
    responses((status = 200, body = Check),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 429, body = ApiError, content_type = "application/problem+json")))]
pub async fn check_sender_dns(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<DnsCheckRequest>,
) -> ApiResult<Json<Check>> {
    configurer(&state, &authed).await?;
    let selector = body
        .dkim_selector
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    if let Some(s) = &selector
        && !dns::valid_selector(s)
    {
        return Err(ApiError::validation().with_field_error(
            "/dkimSelector",
            "letters, digits, hyphens and underscores, in dot-separated labels",
        ));
    }
    let mailer_from = mailer_from(&state);
    let wanted = body
        .domain
        .as_deref()
        .map(|d| d.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|d| !d.is_empty());
    let domain = scoped(&state, &OrgScope::System, async |tx| {
        let saved = settings::get(&mut *tx).await?;
        let domain = match wanted {
            Some(d) => d,
            None => saved
                .from_address
                .as_deref()
                .and_then(settings::domain_of)
                .ok_or_else(|| {
                    MarketingError::Invalid("domain", "set the From address first".into())
                })?,
        };
        let allowed =
            settings::sender_domains_allowed(&mut *tx, &mailer_from, &saved.sender_domains).await?;
        if !settings::valid_domain(&domain) || !allowed.contains(&domain) {
            return Err(MarketingError::Invalid(
                "domain",
                "not a domain Huxley sends or receives for".into(),
            ));
        }
        Ok(domain)
    })
    .await?;
    if !state
        .dns_check
        .limiter
        .check_key(&authed.user.auth.user.id.to_string())
        .await
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many DNS checks",
        )
        .with_detail("Wait a minute and try again."));
    }
    Ok(Json(
        state
            .dns_check
            .dns
            .check(&domain, selector.as_deref())
            .await,
    ))
}

/// The latest plus-addressing check and where it stands: `waiting` for
/// the probe, `passed` (it arrived in the bounce mailbox) or `failed` (a
/// bounce report came back for it, or it didn't arrive within 30
/// minutes). 404 if none was sent.
#[utoipa::path(get, path = "/api/v1/marketing/settings/plus-check", operation_id = "get_marketing_plus_check", tag = "marketing",
    responses((status = 200, body = PlusCheck),
              (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_plus_check(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<PlusCheck>> {
    configurer(&state, &authed).await?;
    let keeps = state.auth.marketing_mailer().keeps_return_path();
    scoped(&state, &OrgScope::System, async |tx| {
        plus_check::latest(tx, keeps).await
    })
    .await?
    .map(Json)
    .ok_or_else(ApiError::not_found)
}

/// Checks that the bounce mailbox takes plus addresses, which VERP return
/// paths need: sends a probe through the marketing mailer to
/// `<bounce mailbox>+<token>@<domain>`. Get the result with
/// `GET /api/v1/marketing/settings/plus-check`: it passes once Huxley
/// fetches the probe from the mailbox. 3 a minute per person.
#[utoipa::path(post, path = "/api/v1/marketing/settings/plus-check", operation_id = "start_marketing_plus_check", tag = "marketing",
    responses((status = 200, body = PlusCheck),
              (status = 422, body = ApiError, content_type = "application/problem+json"),
              (status = 429, body = ApiError, content_type = "application/problem+json")))]
pub async fn start_plus_check(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<PlusCheck>> {
    configurer(&state, &authed).await?;
    let mailer = state.auth.marketing_mailer();
    if !mailer.enabled() {
        return Err(ApiError::validation().with_detail("Set up email first (Settings → Email)."));
    }
    let (saved, mailbox_id, mailbox) = scoped(&state, &OrgScope::System, async |tx| {
        let saved = settings::get(&mut *tx).await?;
        match (
            saved.bounce_mailbox_id,
            saved.bounce_mailbox_address.clone(),
        ) {
            (Some(id), Some(address)) => Ok((saved, id, address)),
            _ => Err(MarketingError::Invalid(
                "bounceMailboxId",
                "choose a bounce mailbox and save first".into(),
            )),
        }
    })
    .await?;
    if !state
        .dns_check
        .probes
        .check_key(&authed.user.auth.user.id.to_string())
        .await
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many checks",
        )
        .with_detail("Wait a minute and try again."));
    }
    let from = settings::sender(&saved)
        .and_then(|s| huxley_email::parse_from(&s.from).ok())
        .map(|m| m.email.to_string())
        .or_else(|| mailer.from_address());
    let probe =
        plus_check::Probe::new(&mailbox, from.as_deref()).map_err(crate::marketing_routes::map)?;
    mailer
        .send(probe.message(&saved, &mailbox, mailer.from_address().as_deref()))
        .await
        .map_err(|e| ApiError::validation().with_detail(format!("The mail server said: {e}")))?;
    let user = authed.user.auth.user.id;
    let keeps = mailer.keeps_return_path();
    scoped(&state, &OrgScope::System, async |tx| {
        plus_check::record(&mut *tx, mailbox_id, &probe, Some(user)).await?;
        plus_check::latest(&mut *tx, keeps)
            .await?
            .ok_or(MarketingError::NotFound)
    })
    .await
    .map(Json)
}
