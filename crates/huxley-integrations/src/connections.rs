//! Connections (design doc §7.2): one of an integration's auth schemes with
//! its credentials, owned by an org and optionally shared with the orgs
//! below. Secret fields are encrypted with the org's data key and never
//! returned; [`resolve`] decrypts them for the code that calls the API.

use std::collections::BTreeMap;

use huxley_core::RequestContext;
use huxley_crypto::{Binding, Crypto, CryptoError};
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::store::{self, StoreError};
use crate::{AuthKind, AuthScheme, Definition, ParamLocation};

#[derive(Debug, thiserror::Error)]
pub enum ConnectionError {
    #[error("connection not found")]
    NotFound,
    #[error("another connection in this organization already has the key {0:?}")]
    KeyTaken(String),
    /// A field is missing or wrong: `(field, message)`.
    #[error("{1}")]
    Invalid(String, String),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

pub type ConnectionResult<T> = Result<T, ConnectionError>;

pub(crate) fn invalid(field: &str, message: impl Into<String>) -> ConnectionError {
    ConnectionError::Invalid(field.to_owned(), message.into())
}

fn db(e: huxley_db::DbError) -> ConnectionError {
    match e {
        huxley_db::DbError::Sqlx(e) => ConnectionError::Db(e),
        other => ConnectionError::Db(sqlx::Error::Protocol(other.to_string())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "connection_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStatus {
    Ready,
    /// Waiting for someone to sign in (OAuth 2.0 authorization code).
    NeedsAuth,
    Error,
}

/// The fields a connection needs for an auth kind: plain settings, and
/// secrets that are encrypted and never shown again; and which of them may
/// be left empty.
#[derive(Debug)]
pub struct Fields {
    pub settings: Vec<String>,
    pub secrets: Vec<String>,
    pub optional: Vec<String>,
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// What a connection using `kind` must be given.
pub fn fields(kind: &AuthKind) -> Fields {
    match kind {
        AuthKind::ApiKey { .. } => Fields {
            settings: vec![],
            secrets: names(&["key"]),
            optional: vec![],
        },
        AuthKind::Basic => Fields {
            settings: names(&["username"]),
            secrets: names(&["password"]),
            optional: vec![],
        },
        AuthKind::Bearer { .. } => Fields {
            settings: vec![],
            secrets: names(&["token"]),
            optional: vec![],
        },
        // Huxley registers itself where the provider allows it, or uses
        // its client ID metadata document (ADR-141): a client ID and
        // secret are then only needed to use another client.
        AuthKind::OAuth2AuthorizationCode {
            registration_url: Some(_),
            ..
        }
        | AuthKind::OAuth2AuthorizationCode {
            client_id_metadata_document: true,
            ..
        } => Fields {
            settings: names(&["client_id", "scopes"]),
            secrets: names(&["client_secret"]),
            optional: names(&["client_id", "client_secret"]),
        },
        AuthKind::OAuth2ClientCredentials { .. }
        | AuthKind::OAuth2AuthorizationCode { .. }
        | AuthKind::OpenIdConnect { .. } => Fields {
            settings: names(&["client_id", "scopes"]),
            secrets: names(&["client_secret"]),
            optional: vec![],
        },
        AuthKind::TokenExchange(t) => {
            let all = t.fields();
            Fields {
                settings: all
                    .iter()
                    .filter(|f| !t.secrets.contains(f))
                    .cloned()
                    .collect(),
                secrets: all.into_iter().filter(|f| t.secrets.contains(f)).collect(),
                optional: t.optional.clone(),
            }
        }
    }
}

/// A connection as shown: settings, and which secrets are set.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub integration_id: Uuid,
    pub key: String,
    pub name: String,
    pub auth_scheme: Option<String>,
    pub base_url: Option<String>,
    #[schema(value_type = std::collections::HashMap<String, String>)]
    pub server_variables: Json,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub settings: Json,
    /// Names of the secret fields that have a value.
    pub secret_fields: Vec<String>,
    /// Usable by the organizations below this one.
    pub shared: bool,
    pub status: ConnectionStatus,
    pub status_message: Option<String>,
    /// The tenant it works in, for integrations whose sign-in reaches
    /// several (`x-huxley-tenant`): its id and name.
    pub tenant_id: Option<String>,
    pub tenant_name: Option<String>,
    /// When the OAuth access token expires (signed-in connections).
    #[serde(with = "time::serde::rfc3339::option")]
    pub token_expires_at: Option<OffsetDateTime>,
    /// When a workflow last called through it (to the minute).
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

const VIEW: &str = "id, org_id, integration_id, key, name, auth_scheme, base_url, \
                    server_variables, settings, secret_fields, shared, status, status_message, \
                    tenant_id, tenant_name, token_expires_at, last_used_at, created_at, updated_at";

/// What a connection is made from (or changed to).
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionInput {
    pub name: String,
    /// Defaults to one made from the name.
    #[serde(default)]
    pub key: Option<String>,
    /// One of the integration's auth scheme keys; none for open APIs.
    #[serde(default)]
    pub auth_scheme: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    #[schema(value_type = std::collections::HashMap<String, String>)]
    pub server_variables: Map<String, Json>,
    #[serde(default)]
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub settings: Map<String, Json>,
    /// Secret values. On update, fields left out keep their value.
    #[serde(default)]
    #[schema(value_type = std::collections::HashMap<String, String>)]
    pub secrets: BTreeMap<String, String>,
    #[serde(default)]
    pub shared: bool,
}

fn purpose() -> &'static str {
    "connection_secrets"
}

fn scheme<'a>(definition: &'a Definition, key: &str) -> ConnectionResult<&'a AuthScheme> {
    definition
        .auth_schemes
        .iter()
        .find(|s| s.key == key)
        .ok_or_else(|| {
            invalid(
                "authScheme",
                format!("the integration has no auth scheme {key:?}"),
            )
        })
}

/// What a connection using `scheme` must be given: its kind's fields,
/// plus the settings its `x-huxley-headers` send.
pub fn scheme_fields(scheme: &AuthScheme) -> Fields {
    let mut wanted = fields(&scheme.kind);
    for field in scheme.extra_headers.values() {
        if !wanted.settings.contains(field) {
            wanted.settings.push(field.clone());
        }
    }
    wanted
}

/// Checks the input against the scheme: settings and secrets it knows
/// about, every secret present (counting ones already stored).
#[allow(clippy::too_many_lines)] // one check per setting
fn check(
    definition: &Definition,
    input: &ConnectionInput,
    stored_secrets: &[String],
) -> ConnectionResult<()> {
    if input.name.trim().is_empty() || input.name.chars().count() > 200 {
        return Err(invalid("name", "a name of 1 to 200 characters"));
    }
    // A database's connections (ADR-143): a URL of its engine, and TLS
    // settings beside the scheme's fields.
    if let Some(profile) = definition
        .database
        .as_ref()
        .filter(|_| crate::database::is_database(definition))
    {
        if let Some(url) = &input.base_url {
            crate::database::parse_url(profile.engine, url).map_err(|m| invalid("baseUrl", m))?;
        } else if definition.servers.is_empty() {
            return Err(invalid("baseUrl", "give the database's URL"));
        }
        if let Some(mode) = input.settings.get(crate::database::TLS_MODE_SETTING)
            && !mode.is_null()
            && mode
                .as_str()
                .is_none_or(|m| !m.is_empty() && crate::database::TlsMode::parse(m).is_none())
        {
            return Err(invalid(
                &format!("settings.{}", crate::database::TLS_MODE_SETTING),
                "disable, require or verify",
            ));
        }
        if let Some(ca) = input.settings.get(crate::database::TLS_CA_SETTING)
            && !ca.is_null()
        {
            let pem = ca.as_str().unwrap_or_default().trim();
            if !pem.is_empty() {
                crate::database::check_ca(pem).map_err(|m| {
                    invalid(&format!("settings.{}", crate::database::TLS_CA_SETTING), m)
                })?;
            }
        }
        if let Some(auth) = input.settings.get(crate::database::AUTH_SETTING)
            && !auth.is_null()
            && auth.as_str().is_none_or(|a| {
                !a.is_empty()
                    && !crate::database::Credential::parse(a)
                        .is_some_and(|c| c.fits(profile.engine))
            })
        {
            let allowed = crate::database::Credential::allowed(profile.engine);
            return Err(invalid(
                &format!("settings.{}", crate::database::AUTH_SETTING),
                allowed,
            ));
        }
        for (field, longest) in [
            (crate::database::TENANT_SETTING, 200),
            (crate::database::AUTHORITY_SETTING, 200),
            (crate::database::DB_USER_SETTING, 200),
            (crate::database::ROLE_ARN_SETTING, 2048),
            (crate::database::EXTERNAL_ID_SETTING, 1224),
            (crate::database::REGION_SETTING, 32),
        ] {
            if let Some(v) = input.settings.get(field)
                && !(v.is_null() || v.as_str().is_some_and(|t| t.len() <= longest))
            {
                return Err(invalid(&format!("settings.{field}"), "text"));
            }
        }
        if let Some(identity) = input.settings.get(crate::database::IDENTITY_SETTING)
            && !identity.is_null()
            && !identity
                .as_str()
                .is_some_and(|i| i.is_empty() || i == crate::database::IDENTITY_SERVER)
        {
            return Err(invalid(
                &format!("settings.{}", crate::database::IDENTITY_SETTING),
                "server, or empty",
            ));
        }
        if let Some(arn) = input
            .settings
            .get(crate::database::ROLE_ARN_SETTING)
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|a| !a.is_empty())
            && !(arn.starts_with("arn:aws") && arn.contains(":role/"))
        {
            return Err(invalid(
                &format!("settings.{}", crate::database::ROLE_ARN_SETTING),
                "an IAM role ARN, e.g. arn:aws:iam::123456789012:role/huxley",
            ));
        }
        if let Some(authority) = input
            .settings
            .get(crate::database::AUTHORITY_SETTING)
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|a| !a.is_empty())
            && !authority.starts_with("https://")
        {
            return Err(invalid(
                &format!("settings.{}", crate::database::AUTHORITY_SETTING),
                "an https:// URL, e.g. https://login.microsoftonline.us",
            ));
        }
        let via_field = format!("settings.{}", crate::database::VIA_SETTING);
        let via = crate::database::Via::from_settings(&Json::Object(input.settings.clone()))
            .map_err(|m| invalid(&via_field, m))?;
        if let Some(value) = input.settings.get(crate::database::UNVERIFIED_TLS_SETTING)
            && !matches!(value, Json::Bool(_) | Json::Null)
            && !value
                .as_str()
                .is_some_and(|v| matches!(v.trim(), "" | "true" | "false"))
        {
            return Err(invalid(
                &format!("settings.{}", crate::database::UNVERIFIED_TLS_SETTING),
                "true or false",
            ));
        }
        if via.is_some() {
            let settings = Json::Object(input.settings.clone());
            let mode = input
                .settings
                .get(crate::database::TLS_MODE_SETTING)
                .and_then(Json::as_str)
                .and_then(crate::database::TlsMode::parse)
                .unwrap_or(profile.tls);
            crate::database::check_routed_tls(mode, &settings)
                .map_err(|m| invalid(&via_field, m))?;
        }
        if via.is_some()
            && profile.engine.is_http()
            && definition.servers.is_empty()
            && input.base_url.is_none()
        {
            return Err(invalid(
                &via_field,
                "a routed connection names its endpoint: give the URL as the agent reaches it",
            ));
        }
        let mut rest = input.clone();
        rest.base_url = None;
        for setting in crate::database::SETTINGS {
            rest.settings.remove(setting);
        }
        if definition.servers.is_empty() {
            rest.base_url = Some("https://placeholder.invalid".into());
        }
        return check_scheme(definition, &rest, stored_secrets);
    }
    // A GraphQL API's connections may go through a Huxley Agent too
    // (ADR-162), over https unless they opt out.
    if crate::graphql::is_graphql(definition) {
        return check_graphql_route(definition, input, stored_secrets);
    }
    let via_field = format!("settings.{}", crate::database::VIA_SETTING);
    if input
        .settings
        .get(crate::database::VIA_SETTING)
        .is_some_and(|v| !v.is_null() && v.as_str() != Some(""))
        && !input
            .auth_scheme
            .as_deref()
            .and_then(|k| definition.auth_schemes.iter().find(|s| s.key == k))
            .is_some_and(|s| {
                scheme_fields(s)
                    .settings
                    .iter()
                    .any(|f| f == crate::database::VIA_SETTING)
            })
    {
        return Err(invalid(
            &via_field,
            "only database and GraphQL API connections can go through a Huxley Agent",
        ));
    }
    check_scheme(definition, input, stored_secrets)
}

/// A GraphQL API connection's route (`via`) and its opt-out, then the
/// rest as for any connection.
fn check_graphql_route(
    definition: &Definition,
    input: &ConnectionInput,
    stored_secrets: &[String],
) -> ConnectionResult<()> {
    let via_field = format!("settings.{}", crate::database::VIA_SETTING);
    let settings = Json::Object(input.settings.clone());
    let via = crate::database::Via::from_settings(&settings).map_err(|m| invalid(&via_field, m))?;
    if let Some(value) = input.settings.get(crate::graphql::ALLOW_HTTP_SETTING)
        && !matches!(value, Json::Bool(_) | Json::Null)
        && !value
            .as_str()
            .is_some_and(|v| matches!(v.trim(), "" | "true" | "false"))
    {
        return Err(invalid(
            &format!("settings.{}", crate::graphql::ALLOW_HTTP_SETTING),
            "true or false",
        ));
    }
    let ca_field = format!("settings.{}", crate::graphql::TLS_CA_SETTING);
    match input.settings.get(crate::graphql::TLS_CA_SETTING) {
        None | Some(Json::Null) => {}
        Some(Json::String(pem)) if pem.trim().is_empty() => {}
        Some(Json::String(pem)) => {
            crate::database::check_ca(pem.trim()).map_err(|m| invalid(&ca_field, m))?;
        }
        Some(_) => return Err(invalid(&ca_field, "PEM certificates, as text")),
    }
    if let Some(value) = input.settings.get(crate::graphql::TLS_CA_ONLY_SETTING)
        && !matches!(value, Json::Bool(_) | Json::Null)
        && !value
            .as_str()
            .is_some_and(|v| matches!(v.trim(), "" | "true" | "false"))
    {
        return Err(invalid(
            &format!("settings.{}", crate::graphql::TLS_CA_ONLY_SETTING),
            "true or false",
        ));
    }
    if opt_out_on(&settings, crate::graphql::TLS_CA_ONLY_SETTING)
        && crate::graphql::tls_ca(&settings).is_none()
    {
        return Err(invalid(
            &format!("settings.{}", crate::graphql::TLS_CA_ONLY_SETTING),
            "trusting only the connection's CA needs a CA bundle: give one, or turn this off",
        ));
    }
    if via.is_some() {
        let url = input
            .base_url
            .clone()
            .or_else(|| definition.servers.first().map(|s| s.url.clone()))
            .unwrap_or_default();
        crate::graphql::check_routed_url(&url, &settings).map_err(|m| invalid(&via_field, m))?;
    }
    let mut rest = input.clone();
    for setting in crate::graphql::ROUTE_SETTINGS {
        rest.settings.remove(setting);
    }
    check_scheme(definition, &rest, stored_secrets)
}

/// The opt-outs a routed connection may set (ADR-151, ADR-162): each is
/// audited on its own when it's set or cleared.
const TUNNEL_OPT_OUTS: [&str; 2] = [
    crate::database::UNVERIFIED_TLS_SETTING,
    crate::graphql::ALLOW_HTTP_SETTING,
];

/// Whether `settings` turn on the opt-out `setting`.
fn opt_out_on(settings: &Json, setting: &str) -> bool {
    match settings.get(setting) {
        Some(Json::Bool(b)) => *b,
        Some(Json::String(s)) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Audits each tunnel opt-out that changes between `before` and `after`
/// (`connection.tunnel_opt_out_set`, with `allowed` true or false), and
/// the connection's own CA ([`audit_ca`]).
async fn audit_opt_outs(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    id: Uuid,
    before: &Json,
    after: &Json,
) -> ConnectionResult<()> {
    for setting in TUNNEL_OPT_OUTS {
        let (was, now) = (opt_out_on(before, setting), opt_out_on(after, setting));
        if was == now {
            continue;
        }
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("connection.tunnel_opt_out_set")
                .org(org_id)
                .target("connection", id)
                .details(json!({
                    "setting": setting,
                    "allowed": now,
                    "via": after.get(crate::database::VIA_SETTING).cloned().unwrap_or(Json::Null),
                })),
        )
        .await
        .map_err(db)?;
    }
    audit_ca(conn, ctx, org_id, id, before, after).await
}

/// A connection's own CA bundle and whether it's the only one trusted, as
/// the audit log shows it: whether one is set, how many certificates, and
/// its SHA-256 (never the bundle).
fn ca_state(settings: &Json) -> (Option<String>, bool) {
    let pem = settings
        .get(crate::database::TLS_CA_SETTING)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned);
    (
        pem,
        opt_out_on(settings, crate::graphql::TLS_CA_ONLY_SETTING),
    )
}

/// Audits a change to the connection's own CA (sc-418): set, replaced or
/// removed, or "only this CA" turned on or off (`connection.tls_ca_set`).
async fn audit_ca(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    id: Uuid,
    before: &Json,
    after: &Json,
) -> ConnectionResult<()> {
    let (was, now) = (ca_state(before), ca_state(after));
    if was == now {
        return Ok(());
    }
    let (pem, only) = now;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("connection.tls_ca_set")
            .org(org_id)
            .target("connection", id)
            .details(json!({
                "set": pem.is_some(),
                "only": only,
                "certificates": pem.as_deref().and_then(|p| crate::database::check_ca(p).ok()),
                "sha256": pem.as_deref().map(crate::database::ca_fingerprint),
                "previousSha256": was.0.as_deref().map(crate::database::ca_fingerprint),
                "via": after.get(crate::database::VIA_SETTING).cloned().unwrap_or(Json::Null),
            })),
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// [`check`] past the name and a database's own fields.
fn check_scheme(
    definition: &Definition,
    input: &ConnectionInput,
    stored_secrets: &[String],
) -> ConnectionResult<()> {
    if let Some(url) = &input.base_url {
        let parsed = url::Url::parse(url).map_err(|_| invalid("baseUrl", "not a URL"))?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return Err(invalid("baseUrl", "an http or https URL"));
        }
    } else if definition.servers.is_empty() {
        return Err(invalid(
            "baseUrl",
            "the integration's spec has no servers: give a base URL",
        ));
    }
    // The events' secret field (ADR-129) goes with any auth scheme, and an
    // AI provider's own settings (a Bedrock role) with any or none.
    let event_field = event_secret_field(definition);
    let own_settings = definition
        .ai
        .as_ref()
        .map_or(&[][..], |ai| ai.provider.connection_settings());
    if let Some(arn) = input.settings.get(crate::ai::ROLE_ARN)
        && !arn.as_str().is_some_and(crate::ai::valid_role_arn)
    {
        return Err(invalid(
            "settings.role_arn",
            "an IAM role's ARN, arn:aws:iam::<account>:role/<name>",
        ));
    }
    let Some(key) = &input.auth_scheme else {
        let other_secrets = input
            .secrets
            .keys()
            .any(|k| Some(k.as_str()) != event_field);
        let other_settings = input
            .settings
            .keys()
            .any(|k| !own_settings.contains(&k.as_str()));
        if other_secrets || other_settings {
            return Err(invalid(
                "authScheme",
                "choose an auth scheme for these credentials",
            ));
        }
        return Ok(());
    };
    let chosen = scheme(definition, key)?;
    let kind = &chosen.kind;
    // Placeholders in auth URLs need safe values now, not at the first call.
    match kind {
        AuthKind::OAuth2ClientCredentials { token_url, .. } => {
            // Organization variables are checked when they're used.
            let mut known = input.server_variables.clone();
            known.retain(|_, v| variable_ref(v).is_none());
            for (name, v) in &input.server_variables {
                if variable_ref(v).is_some() {
                    known.insert(name.clone(), json!("placeholder"));
                }
            }
            fill_auth_url_with(token_url, definition, &known)?;
        }
        AuthKind::OAuth2AuthorizationCode {
            authorization_url,
            token_url,
            ..
        } => {
            if let Some(name) = input
                .server_variables
                .iter()
                .find_map(|(n, v)| variable_ref(v).map(|_| n))
            {
                return Err(invalid(
                    &format!("serverVariables.{name}"),
                    "connections that sign in can't take values from organization variables",
                ));
            }
            fill_auth_url_with(authorization_url, definition, &input.server_variables)?;
            fill_auth_url_with(token_url, definition, &input.server_variables)?;
        }
        _ => {}
    }
    let mut wanted = scheme_fields(chosen);
    wanted
        .settings
        .extend(own_settings.iter().map(|s| (*s).to_owned()));
    known_fields(&wanted, input, event_field)?;
    for name in &wanted.secrets {
        if wanted.optional.contains(name) {
            continue;
        }
        let given = input.secrets.get(name).is_some_and(|v| !v.is_empty());
        if !given && !stored_secrets.iter().any(|s| s == name) {
            return Err(invalid(&format!("secrets.{name}"), "required"));
        }
    }
    required_settings(chosen, &wanted, input)
}

/// Refuses an empty user name or client ID, or an empty setting the
/// scheme sends as a header.
fn required_settings(
    scheme: &AuthScheme,
    wanted: &Fields,
    input: &ConnectionInput,
) -> ConnectionResult<()> {
    let required = ["username", "client_id"]
        .into_iter()
        .filter(|name| wanted.settings.iter().any(|s| s == name))
        .filter(|name| !wanted.optional.iter().any(|s| s == name))
        .chain(scheme.extra_headers.values().map(String::as_str));
    for name in required {
        if input
            .settings
            .get(name)
            .and_then(Json::as_str)
            .is_none_or(str::is_empty)
        {
            return Err(invalid(&format!("settings.{name}"), "required"));
        }
    }
    Ok(())
}

/// Refuses settings and secrets the auth scheme (or the events' secret
/// field) doesn't use.
fn known_fields(
    wanted: &Fields,
    input: &ConnectionInput,
    event_field: Option<&str>,
) -> ConnectionResult<()> {
    for name in input.settings.keys() {
        if !wanted.settings.contains(name) {
            return Err(invalid(
                &format!("settings.{name}"),
                "not used by this auth scheme",
            ));
        }
    }
    for name in input.secrets.keys() {
        if !wanted.secrets.contains(name) && Some(name.as_str()) != event_field {
            return Err(invalid(
                &format!("secrets.{name}"),
                "not used by this auth scheme",
            ));
        }
    }
    Ok(())
}

async fn seal(
    crypto: &Crypto,
    org_id: Uuid,
    id: Uuid,
    secrets: &BTreeMap<String, String>,
) -> ConnectionResult<Option<Vec<u8>>> {
    if secrets.is_empty() {
        return Ok(None);
    }
    let plain = Zeroizing::new(serde_json::to_vec(secrets).expect("strings serialize"));
    let binding = Binding {
        purpose: purpose(),
        record: id,
    };
    Ok(Some(crypto.encrypt(org_id, binding, &plain).await?))
}

async fn open(
    crypto: &Crypto,
    id: Uuid,
    sealed: &[u8],
) -> ConnectionResult<BTreeMap<String, String>> {
    let binding = Binding {
        purpose: purpose(),
        record: id,
    };
    let plain = Zeroizing::new(crypto.decrypt(binding, sealed).await?);
    serde_json::from_slice(&plain)
        .map_err(|e| ConnectionError::Db(sqlx::Error::Decode(Box::new(e))))
}

fn initial_status(definition: &Definition, scheme_key: Option<&str>) -> ConnectionStatus {
    let needs_sign_in = scheme_key
        .and_then(|k| definition.auth_schemes.iter().find(|s| s.key == k))
        .is_some_and(|s| {
            matches!(
                s.kind,
                AuthKind::OAuth2AuthorizationCode { .. } | AuthKind::OpenIdConnect { .. }
            )
        });
    if needs_sign_in {
        ConnectionStatus::NeedsAuth
    } else {
        ConnectionStatus::Ready
    }
}

/// Creates a connection to `integration_id` in `org_id`. Encrypts before
/// auditing: the first encryption for an org writes its data key (and an
/// audit record) in a transaction of its own.
pub async fn create(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    org_id: Uuid,
    integration_id: Uuid,
    input: &ConnectionInput,
) -> ConnectionResult<ConnectionView> {
    let integration = store::get(&mut *conn, integration_id).await?;
    check(&integration.definition, input, &[])?;
    check_via(&mut *conn, org_id, input).await?;
    let key = input
        .key
        .clone()
        .unwrap_or_else(|| store::key_from(&input.name));
    if !store::valid_key(&key) {
        return Err(invalid(
            "key",
            "lowercase letters, digits and hyphens, starting with a letter",
        ));
    }
    let id = huxley_core::new_id();
    let sealed = seal(crypto, org_id, id, &input.secrets).await?;
    let secret_fields: Vec<&String> = input.secrets.keys().collect();
    let inserted = sqlx::query(
        "INSERT INTO connections (id, org_id, integration_id, key, name, auth_scheme, base_url, \
                server_variables, settings, secrets_sealed, secret_fields, shared, status, \
                created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $14) \
         ON CONFLICT (org_id, key) DO NOTHING",
    )
    .bind(id)
    .bind(org_id)
    .bind(integration_id)
    .bind(&key)
    .bind(input.name.trim())
    .bind(&input.auth_scheme)
    .bind(&input.base_url)
    .bind(Json::Object(input.server_variables.clone()))
    .bind(Json::Object(input.settings.clone()))
    .bind(sealed)
    .bind(secret_fields)
    .bind(input.shared)
    .bind(initial_status(
        &integration.definition,
        input.auth_scheme.as_deref(),
    ))
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(ConnectionError::KeyTaken(key));
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("connection.created")
            .org(org_id)
            .target("connection", id)
            .details(json!({
                "integration": integration_id,
                "key": key,
                "authScheme": input.auth_scheme,
                "shared": input.shared,
                "via": via_of(input),
                "unverifiedTlsOverTunnel":
                    crate::database::unverified_tls_allowed(&Json::Object(input.settings.clone())),
                "httpOverTunnel":
                    crate::graphql::http_over_tunnel_allowed(&Json::Object(input.settings.clone())),
            })),
    )
    .await
    .map_err(db)?;
    audit_opt_outs(
        &mut *conn,
        ctx,
        org_id,
        id,
        &json!({}),
        &Json::Object(input.settings.clone()),
    )
    .await?;
    get(conn, id).await
}

/// The input's `via`, for the audit record.
fn via_of(input: &ConnectionInput) -> Json {
    input
        .settings
        .get(crate::database::VIA_SETTING)
        .cloned()
        .unwrap_or(Json::Null)
}

/// The organization a connection's `via` device or site belongs to, if
/// it names one that exists (the API checks `agent:read` there).
///
/// # Errors
/// A device or site that doesn't exist.
pub async fn via_owner(
    conn: &mut PgConnection,
    input: &ConnectionInput,
) -> ConnectionResult<Option<Uuid>> {
    let field = format!("settings.{}", crate::database::VIA_SETTING);
    let Ok(Some(via)) = crate::database::Via::from_settings(&Json::Object(input.settings.clone()))
    else {
        return Ok(None);
    };
    let (sql, what, id) = match via {
        crate::database::Via::Agent(id) => (
            "SELECT d.org_id FROM agent_devices d WHERE d.id = $1 AND d.status <> 'revoked'",
            "agent device",
            id,
        ),
        crate::database::Via::Site(id) => (
            "SELECT s.org_id FROM crm_sites s WHERE s.id = $1",
            "site",
            id,
        ),
    };
    let owner: Option<Uuid> = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    owner
        .map(Some)
        .ok_or_else(|| invalid(&field, format!("no {what} {id} here")))
}

/// A routed connection's device must be its organization's own, or shared
/// with it (`agent_tunnel_shares`); a site must be its organization's or
/// above it, and each of the site's devices is checked when the step runs
/// (ADR-151). Being above the connection's organization isn't enough for a
/// device: routing skips the egress policy.
async fn check_via(
    conn: &mut PgConnection,
    org_id: Uuid,
    input: &ConnectionInput,
) -> ConnectionResult<()> {
    let field = format!("settings.{}", crate::database::VIA_SETTING);
    let Ok(Some(via)) = crate::database::Via::from_settings(&Json::Object(input.settings.clone()))
    else {
        return Ok(());
    };
    let Some(owner) = via_owner(&mut *conn, input).await? else {
        return Ok(());
    };
    if owner == org_id {
        return Ok(());
    }
    let ok: bool = match via {
        crate::database::Via::Agent(device) => {
            sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM agent_tunnel_shares WHERE device_id = $1 AND org_id = $2) \
                        AND huxley_org_within($2, $3)",
            )
            .bind(device)
            .bind(org_id)
            .bind(owner)
            .fetch_one(&mut *conn)
            .await?
        }
        crate::database::Via::Site(_) => sqlx::query_scalar("SELECT huxley_org_within($1, $2)")
            .bind(org_id)
            .bind(owner)
            .fetch_one(&mut *conn)
            .await?,
    };
    if !ok {
        return Err(invalid(
            &field,
            match via {
                crate::database::Via::Agent(_) => {
                    "the agent device belongs to another organization and isn't shared with this one"
                }
                crate::database::Via::Site(_) => {
                    "the site belongs to another organization: use one of this organization's"
                }
            },
        ));
    }
    Ok(())
}

/// Changes a connection. Secret fields left out of the input keep their
/// stored value; changing the auth scheme drops them all.
pub async fn update(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    id: Uuid,
    input: &ConnectionInput,
) -> ConnectionResult<ConnectionView> {
    let current = get(&mut *conn, id).await?;
    let integration = store::get(&mut *conn, current.integration_id).await?;
    let same_scheme = current.auth_scheme == input.auth_scheme;
    let kept: Vec<String> = if same_scheme {
        current.secret_fields.clone()
    } else {
        Vec::new()
    };
    check(&integration.definition, input, &kept)?;
    check_via(&mut *conn, current.org_id, input).await?;
    let mut secrets = BTreeMap::new();
    if same_scheme && !current.secret_fields.is_empty() {
        let (sealed,): (Option<Vec<u8>>,) =
            sqlx::query_as("SELECT secrets_sealed FROM connections WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *conn)
                .await?;
        if let Some(sealed) = sealed {
            secrets = open(crypto, id, &sealed).await?;
        }
    }
    for (name, value) in &input.secrets {
        if !value.is_empty() {
            secrets.insert(name.clone(), value.clone());
        }
    }
    let sealed = seal(crypto, current.org_id, id, &secrets).await?;
    let secret_fields: Vec<&String> = secrets.keys().collect();
    let status = if same_scheme {
        current.status
    } else {
        initial_status(&integration.definition, input.auth_scheme.as_deref())
    };
    sqlx::query(
        "UPDATE connections SET name = $2, auth_scheme = $3, base_url = $4, \
                server_variables = $5, settings = $6, secrets_sealed = $7, secret_fields = $8, \
                shared = $9, status = $10, updated_by = $11, updated_at = now() \
          WHERE id = $1",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(&input.auth_scheme)
    .bind(&input.base_url)
    .bind(Json::Object(input.server_variables.clone()))
    .bind(Json::Object(input.settings.clone()))
    .bind(sealed)
    .bind(secret_fields)
    .bind(input.shared)
    .bind(status)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let changed: Vec<&String> = input
        .secrets
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, _)| k)
        .collect();
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("connection.updated")
            .org(current.org_id)
            .target("connection", id)
            .details(json!({
                "authScheme": input.auth_scheme,
                "shared": input.shared,
                // Which secrets were replaced, never their values.
                "secretsChanged": changed,
                "via": via_of(input),
                "viaChanged": current.settings.get(crate::database::VIA_SETTING)
                    .cloned()
                    .unwrap_or(Json::Null) != via_of(input),
                "unverifiedTlsOverTunnel":
                    crate::database::unverified_tls_allowed(&Json::Object(input.settings.clone())),
                "httpOverTunnel":
                    crate::graphql::http_over_tunnel_allowed(&Json::Object(input.settings.clone())),
            })),
    )
    .await
    .map_err(db)?;
    audit_opt_outs(
        &mut *conn,
        ctx,
        current.org_id,
        id,
        &current.settings,
        &Json::Object(input.settings.clone()),
    )
    .await?;
    get(conn, id).await
}

/// Deletes a connection. Returns the organization it belonged to.
pub async fn delete(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> ConnectionResult<Uuid> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("DELETE FROM connections WHERE id = $1 RETURNING org_id, key")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org_id, key) = row.ok_or(ConnectionError::NotFound)?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("connection.deleted")
            .org(org_id)
            .target("connection", id)
            .details(json!({ "key": key })),
    )
    .await
    .map_err(db)?;
    Ok(org_id)
}

/// Sets (or, with `None`, clears) the tenant a connection works in.
pub async fn set_tenant(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    tenant: Option<(&str, &str)>,
) -> ConnectionResult<ConnectionView> {
    if let Some((tenant_id, name)) = tenant
        && (tenant_id.is_empty() || tenant_id.len() > 200 || name.chars().count() > 200)
    {
        return Err(invalid(
            "tenantId",
            "a tenant's id is 1 to 200 characters and its name up to 200",
        ));
    }
    let org_id: Option<Uuid> = sqlx::query_scalar(
        "UPDATE connections SET tenant_id = $2, tenant_name = $3, updated_by = $4, updated_at = now() \
          WHERE id = $1 RETURNING org_id",
    )
    .bind(id)
    .bind(tenant.map(|t| t.0))
    .bind(tenant.map(|t| t.1).filter(|n| !n.is_empty()))
    .bind(ctx.actor.id())
    .fetch_optional(&mut *conn)
    .await?;
    let org_id = org_id.ok_or(ConnectionError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("connection.tenant_set")
            .org(org_id)
            .target("connection", id)
            .details(json!({ "tenantId": tenant.map(|t| t.0), "tenantName": tenant.map(|t| t.1) })),
    )
    .await
    .map_err(db)?;
    get(conn, id).await
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> ConnectionResult<ConnectionView> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {VIEW} FROM connections WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(ConnectionError::NotFound)
}

/// Connections in the caller's scope, optionally for one integration.
pub async fn list(
    conn: &mut PgConnection,
    integration_id: Option<Uuid>,
) -> ConnectionResult<Vec<ConnectionView>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {VIEW} FROM connections \
          WHERE ($1::uuid IS NULL OR integration_id = $1) ORDER BY lower(name), id"
    )))
    .bind(integration_id)
    .fetch_all(conn)
    .await?)
}

/// The connection secret field an integration's events are verified with
/// (`verify.secret.field`), if they use one.
pub fn event_secret_field(definition: &Definition) -> Option<&str> {
    match definition.events.as_ref()?.verify.secret() {
        crate::events::Secret::Field(name) => Some(name.as_str()),
        _ => None,
    }
}

/// One secret field's value, decrypted.
pub async fn secret_value(
    conn: &mut PgConnection,
    crypto: &Crypto,
    id: Uuid,
    name: &str,
) -> ConnectionResult<Option<Zeroizing<String>>> {
    let (sealed,): (Option<Vec<u8>>,) =
        sqlx::query_as("SELECT secrets_sealed FROM connections WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(ConnectionError::NotFound)?;
    let Some(sealed) = sealed else {
        return Ok(None);
    };
    let mut secrets = open(crypto, id, &sealed).await?;
    Ok(secrets
        .remove(name)
        .filter(|v| !v.is_empty())
        .map(Zeroizing::new))
}

/// A connection's inbound event endpoint (ADR-129): the token in its URL,
/// `/hooks/c/<id>/<token>`, and its generated verification secret.
pub struct EventEndpoint {
    pub token: String,
    pub secret: Zeroizing<String>,
}

impl std::fmt::Debug for EventEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EventEndpoint(..)")
    }
}

fn random_text(prefix: &str, bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the operating system RNG is available");
    buf.iter().fold(String::from(prefix), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn event_binding(id: Uuid) -> Binding<'static> {
    Binding {
        purpose: "connection_event_secret",
        record: id,
    }
}

/// The connection's event endpoint, made the first time it's asked for.
/// Run in a scope that can see the connection.
pub async fn event_endpoint(
    conn: &mut PgConnection,
    crypto: &Crypto,
    id: Uuid,
) -> ConnectionResult<EventEndpoint> {
    let row: Option<(Uuid, bool)> =
        sqlx::query_as("SELECT org_id, events_token IS NOT NULL FROM connections WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (org_id, made) = row.ok_or(ConnectionError::NotFound)?;
    if made {
        return stored_endpoint(conn, crypto, id).await;
    }
    let token = random_text("", 24);
    // Hex, so it also fits vendors that limit secrets to plain characters
    // (Microsoft Graph's clientState: at most 128).
    let secret = Zeroizing::new(random_text("", 32));
    let sealed = crypto
        .encrypt(org_id, event_binding(id), secret.as_bytes())
        .await?;
    sqlx::query(
        "UPDATE connections SET events_token = $2, events_secret_sealed = $3 \
          WHERE id = $1 AND events_token IS NULL",
    )
    .bind(id)
    .bind(&token)
    .bind(&sealed)
    .execute(&mut *conn)
    .await?;
    // Someone else may have made it first: theirs stands.
    stored_endpoint(conn, crypto, id).await
}

async fn stored_endpoint(
    conn: &mut PgConnection,
    crypto: &Crypto,
    id: Uuid,
) -> ConnectionResult<EventEndpoint> {
    let (token, sealed): (Option<String>, Option<Vec<u8>>) =
        sqlx::query_as("SELECT events_token, events_secret_sealed FROM connections WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    let (Some(token), Some(sealed)) = (token, sealed) else {
        return Err(ConnectionError::NotFound);
    };
    let plain = crypto.decrypt(event_binding(id), &sealed).await?;
    let secret = Zeroizing::new(String::from_utf8_lossy(&plain).into_owned());
    Ok(EventEndpoint { token, secret })
}

/// How to authenticate a request, with secrets decrypted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedAuth {
    None,
    ApiKey {
        location: ParamLocation,
        name: String,
        value: String,
    },
    Basic {
        username: String,
        password: String,
    },
    Bearer {
        token: String,
    },
    OAuth2ClientCredentials {
        token_url: String,
        client_id: String,
        client_secret: String,
        scopes: Vec<String>,
    },
    /// Needs a token from someone signing in (sign-in and refresh come
    /// with the OAuth 2.0 flows).
    OAuth2AuthorizationCode {
        token_url: String,
        client_id: String,
        client_secret: String,
    },
    /// A token from posting credentials to a login URL.
    TokenExchange {
        url: String,
        /// The login's JSON body (empty optional fields left out).
        body: Map<String, Json>,
        /// Sent with the login and with every call.
        headers: Vec<(String, String)>,
        token_field: String,
        expires_at_field: Option<String>,
        expires_in_field: Option<String>,
        lifetime_seconds: i64,
    },
}

/// What calling an action through a connection needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub connection_id: Uuid,
    pub base_url: String,
    pub auth: ResolvedAuth,
    /// Sent with every call, from the scheme's `x-huxley-headers`.
    pub headers: Vec<(String, String)>,
    /// The connection's plain settings (organization variables filled),
    /// for integrations that read their own (a Bedrock role to assume).
    pub settings: Map<String, Json>,
    /// The OAuth 2.0 resource indicator (RFC 8707) token requests send:
    /// an MCP server's URL (ADR-137), none for APIs.
    pub resource: Option<String>,
}

/// The base URL: the connection's own, or the integration's first server
/// with its `{variables}` filled from the connection (or their defaults).
pub fn base_url(definition: &Definition, view: &ConnectionView) -> Option<String> {
    if let Some(url) = &view.base_url {
        return Some(url.trim_end_matches('/').to_owned());
    }
    let server = definition.servers.first()?;
    let mut url = server.url.clone();
    for variable in &server.variables {
        let value = view
            .server_variables
            .get(&variable.name)
            .and_then(Json::as_str)
            .unwrap_or(&variable.default);
        url = url.replace(&format!("{{{}}}", variable.name), value);
    }
    Some(url.trim_end_matches('/').to_owned())
}

/// Fills `{name}` placeholders in an auth URL (e.g. a tenant in
/// `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token`) from the
/// connection's server variables, or the spec's defaults. Values are
/// limited to letters, digits, `.`, `-` and `_`, so they can't change where
/// the URL points.
pub fn fill_auth_url(
    url: &str,
    definition: &Definition,
    view: &ConnectionView,
) -> ConnectionResult<String> {
    let empty = Map::new();
    let variables = view.server_variables.as_object().unwrap_or(&empty);
    fill_auth_url_with(url, definition, variables)
}

fn fill_auth_url_with(
    url: &str,
    definition: &Definition,
    variables: &Map<String, Json>,
) -> ConnectionResult<String> {
    let mut out = String::with_capacity(url.len());
    let mut rest = url;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            return Err(invalid("authScheme", "the auth URL has an unclosed {"));
        };
        let name = &rest[start + 1..start + end];
        let value = variables
            .get(name)
            .and_then(Json::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                definition
                    .servers
                    .iter()
                    .flat_map(|s| &s.variables)
                    .find(|v| v.name == name && !v.default.is_empty())
                    .map(|v| v.default.clone())
            })
            .ok_or_else(|| {
                invalid(
                    &format!("serverVariables.{name}"),
                    "required (it's in the auth URL)",
                )
            })?;
        if !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(invalid(
                &format!("serverVariables.{name}"),
                "only letters, digits, dots, hyphens and underscores (it goes in the auth URL)",
            ));
        }
        out.push_str(&value);
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Decrypts a connection for calling its integration. Runs as the system:
/// the caller has already decided the run may use it.
pub async fn resolve(
    conn: &mut PgConnection,
    crypto: &Crypto,
    id: Uuid,
) -> ConnectionResult<Resolved> {
    resolve_for(conn, crypto, id, None).await
}

/// The organization variable a server variable refers to: its value is
/// exactly `{{ vars.<key> }}`.
pub fn variable_ref(value: &Json) -> Option<&str> {
    let inner = value
        .as_str()?
        .trim()
        .strip_prefix("{{")?
        .strip_suffix("}}")?
        .trim();
    let key = inner.strip_prefix("vars.")?;
    (!key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some(key)
}

/// Whether a connection takes values from the calling organization's
/// variables (one partner connection, a tenant per client).
pub fn per_organization(view: &ConnectionView) -> bool {
    view.server_variables
        .as_object()
        .is_some_and(|m| m.values().any(|v| variable_ref(v).is_some()))
}

/// Fills `{{ vars.<key> }}` server variables from `org_id`'s variables.
async fn with_org_variables(
    conn: &mut PgConnection,
    crypto: &Crypto,
    mut view: ConnectionView,
    org_id: Option<Uuid>,
) -> ConnectionResult<ConnectionView> {
    if !per_organization(&view) {
        return Ok(view);
    }
    let Some(org_id) = org_id else {
        return Err(invalid(
            "serverVariables",
            "this connection takes values from the calling organization's variables, so it can only be used by a run",
        ));
    };
    let vars = huxley_variables::for_run(&mut *conn, crypto, org_id)
        .await
        .map_err(|e| ConnectionError::Db(sqlx::Error::Protocol(e.to_string())))?
        .vars;
    if let Some(map) = view.server_variables.as_object_mut() {
        for (name, value) in map.iter_mut() {
            let Some(key) = variable_ref(value) else {
                continue;
            };
            let found = vars
                .get(key)
                .and_then(Json::as_str)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| {
                    invalid(
                        &format!("serverVariables.{name}"),
                        format!("this organization has no variable {key} (it's needed by this connection)"),
                    )
                })?;
            if !found
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            {
                return Err(invalid(
                    &format!("serverVariables.{name}"),
                    format!(
                        "variable {key} may only hold letters, digits, dots, hyphens and underscores"
                    ),
                ));
            }
            *value = Json::String(found.to_owned());
        }
    }
    Ok(view)
}

/// [`resolve`] for a call made for `org_id`: server variables that refer
/// to organization variables take that organization's values.
/// A token-exchange login, filled from the connection's fields.
fn exchange(
    t: &crate::TokenExchange,
    base_url: &str,
    setting: &dyn Fn(&str) -> String,
    secret: &dyn Fn(&str) -> String,
) -> ResolvedAuth {
    let value = |field: &str| {
        if t.secrets.iter().any(|s| s == field) {
            secret(field)
        } else {
            setting(field)
        }
    };
    let url = if t.path.starts_with("https://") || t.path.starts_with("http://") {
        t.path.clone()
    } else {
        format!("{}{}", base_url.trim_end_matches('/'), t.path)
    };
    let mut body = Map::new();
    for (key, field) in &t.body {
        let v = value(field);
        if v.is_empty() && t.optional.iter().any(|o| o == field) {
            continue;
        }
        body.insert(key.clone(), Json::String(v));
    }
    let headers = t
        .headers
        .iter()
        .map(|(h, field)| (h.clone(), value(field)))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    ResolvedAuth::TokenExchange {
        url,
        body,
        headers,
        token_field: t.token_field.clone(),
        expires_at_field: t.expires_at_field.clone(),
        expires_in_field: t.expires_in_field.clone(),
        lifetime_seconds: t.lifetime_seconds.unwrap_or(3600).clamp(60, 86_400),
    }
}

/// The headers a scheme sends with every call, from the connection's
/// settings (empty ones left out).
fn extra_headers(scheme: &AuthScheme, setting: &dyn Fn(&str) -> String) -> Vec<(String, String)> {
    scheme
        .extra_headers
        .iter()
        .map(|(header, field)| (header.clone(), setting(field)))
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

/// Notes that a workflow is calling through the connection: sets
/// `last_used_at`, at most once a minute so busy connections aren't rewritten
/// on every call.
pub async fn touch_used(conn: &mut PgConnection, id: Uuid) -> ConnectionResult<()> {
    sqlx::query(
        "UPDATE connections SET last_used_at = now() \
          WHERE id = $1 AND (last_used_at IS NULL OR last_used_at < now() - interval '1 minute')",
    )
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}

/// A client-credentials connection's scopes: its own, else the spec's.
/// The spec's may name server variables too, such as an instance in
/// `https://{instance}.example.com/.default`.
fn client_credentials_scopes(
    scopes: &[String],
    definition: &Definition,
    view: &ConnectionView,
) -> ConnectionResult<Vec<String>> {
    if let Some(own) = view.settings["scopes"].as_array() {
        return Ok(own
            .iter()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect());
    }
    scopes
        .iter()
        .map(|scope| {
            if scope.contains('{') {
                fill_auth_url(scope, definition, view)
            } else {
                Ok(scope.clone())
            }
        })
        .collect()
}

/// A sign-in connection's client: its own, else the one Huxley
/// registered for it at `registration_url`, or its client ID metadata
/// document (ADR-141).
async fn auth_code_client(
    conn: &mut PgConnection,
    crypto: &Crypto,
    id: Uuid,
    registration_url: Option<&str>,
    metadata_document: bool,
    own: (String, String),
) -> ConnectionResult<(String, String)> {
    if own.0.is_empty()
        && (registration_url.is_some() || metadata_document)
        && let Some(registered) = crate::client_registration::get(conn, crypto, id).await?
        && registered.fits(registration_url, metadata_document)
    {
        return Ok((
            registered.client_id,
            registered.client_secret.unwrap_or_default(),
        ));
    }
    Ok(own)
}

pub async fn resolve_for(
    conn: &mut PgConnection,
    crypto: &Crypto,
    id: Uuid,
    org_id: Option<Uuid>,
) -> ConnectionResult<Resolved> {
    let view = get(&mut *conn, id).await?;
    let view = with_org_variables(&mut *conn, crypto, view, org_id).await?;
    let integration = store::get(&mut *conn, view.integration_id).await?;
    let definition = &integration.definition;
    let base_url = base_url(definition, &view)
        .ok_or_else(|| invalid("baseUrl", "the connection has no base URL"))?;
    let (sealed,): (Option<Vec<u8>>,) =
        sqlx::query_as("SELECT secrets_sealed FROM connections WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?;
    let secrets = match sealed {
        Some(sealed) => open(crypto, id, &sealed).await?,
        None => BTreeMap::new(),
    };
    let secret = |name: &str| secrets.get(name).cloned().unwrap_or_default();
    let setting = |name: &str| {
        view.settings
            .get(name)
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let chosen = view
        .auth_scheme
        .as_deref()
        .map(|key| scheme(definition, key))
        .transpose()?;
    let headers = chosen.map_or_else(Vec::new, |s| extra_headers(s, &setting));
    let auth = match chosen {
        None => ResolvedAuth::None,
        Some(chosen) => match &chosen.kind {
            AuthKind::ApiKey { location, name } => ResolvedAuth::ApiKey {
                location: *location,
                name: name.clone(),
                value: secret("key"),
            },
            AuthKind::Basic => ResolvedAuth::Basic {
                username: setting("username"),
                password: secret("password"),
            },
            AuthKind::Bearer { .. } => ResolvedAuth::Bearer {
                token: secret("token"),
            },
            AuthKind::OAuth2ClientCredentials { token_url, scopes } => {
                let token_url = &fill_auth_url(token_url, definition, &view)?;
                let chosen = client_credentials_scopes(scopes, definition, &view)?;
                ResolvedAuth::OAuth2ClientCredentials {
                    token_url: token_url.clone(),
                    client_id: setting("client_id"),
                    client_secret: secret("client_secret"),
                    scopes: chosen,
                }
            }
            AuthKind::OAuth2AuthorizationCode {
                token_url,
                registration_url,
                client_id_metadata_document,
                ..
            } => {
                let (client_id, client_secret) = auth_code_client(
                    &mut *conn,
                    crypto,
                    id,
                    registration_url.as_deref(),
                    *client_id_metadata_document,
                    (setting("client_id"), secret("client_secret")),
                )
                .await?;
                ResolvedAuth::OAuth2AuthorizationCode {
                    token_url: fill_auth_url(token_url, definition, &view)?,
                    client_id,
                    client_secret,
                }
            }
            AuthKind::OpenIdConnect { .. } => {
                return Err(invalid(
                    "authScheme",
                    "OpenID Connect connections aren't supported yet",
                ));
            }
            AuthKind::TokenExchange(t) => exchange(t, &base_url, &setting, &secret),
        },
    };
    Ok(Resolved {
        connection_id: id,
        resource: crate::mcp::is_mcp(definition).then(|| base_url.clone()),
        base_url,
        auth,
        headers,
        settings: view.settings.as_object().cloned().unwrap_or_default(),
    })
}

#[cfg(test)]
mod auth_url_tests {
    use super::*;

    fn graph() -> Definition {
        let spec = crate::parse(include_str!(
            "../../../packs/msgraph/integrations/msgraph.yaml"
        ))
        .unwrap();
        crate::import_value(spec).unwrap().definition
    }

    fn vars(tenant: &str) -> Map<String, Json> {
        [("tenant".to_owned(), json!(tenant))].into_iter().collect()
    }

    #[test]
    fn variable_references_are_exact() {
        assert_eq!(
            variable_ref(&json!("{{ vars.m365_tenant }}")),
            Some("m365_tenant")
        );
        assert_eq!(variable_ref(&json!("{{vars.t}}")), Some("t"));
        for not in [
            json!("contoso.com"),
            json!("{{ vars.t }}.example"),
            json!("{{ secrets.t }}"),
            json!("{{ vars.a.b }}"),
            json!("{{ vars. }}"),
            json!(3),
        ] {
            assert_eq!(variable_ref(&not), None, "{not}");
        }
    }

    #[test]
    fn tenants_fill_the_token_url_safely() {
        let definition = graph();
        let url = "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token";
        assert_eq!(
            fill_auth_url_with(url, &definition, &vars("contoso.onmicrosoft.com")).unwrap(),
            "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/token"
        );
        assert_eq!(
            fill_auth_url_with(
                url,
                &definition,
                &vars("0b1c2d3e-aaaa-bbbb-cccc-1234567890ab")
            )
            .unwrap(),
            "https://login.microsoftonline.com/0b1c2d3e-aaaa-bbbb-cccc-1234567890ab/oauth2/v2.0/token"
        );
        // Nothing that could move the request elsewhere.
        for bad in ["evil.com/x", "a?b", "a@evil.com", "a#", "../x", "a b"] {
            assert!(
                fill_auth_url_with(url, &definition, &vars(bad)).is_err(),
                "{bad}"
            );
        }
        // The spec's default is empty: the tenant must be given.
        assert!(fill_auth_url_with(url, &definition, &Map::new()).is_err());
        assert_eq!(
            fill_auth_url_with("https://x/token", &definition, &Map::new()).unwrap(),
            "https://x/token"
        );
    }
}
