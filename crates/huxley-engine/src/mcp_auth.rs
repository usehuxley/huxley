//! OAuth for MCP servers (ADR-141): finding a server's authorization
//! server from its protected resource metadata (RFC 9728) and that
//! server's metadata (RFC 8414 / OIDC discovery), and
//! registering Huxley as a client there (RFC 7591), deleting such a
//! client again (RFC 7592), or using Huxley's client ID metadata document
//! where the server accepts one (MCP 2025-11-25).
//!
//! Everything found is checked before it's used: the metadata must be
//! about the server that was asked (`resource`) and come from the
//! authorization server it names (`issuer`), and every URL must be
//! `https` (or loopback, for local servers). All requests go through the
//! engine's egress policy, as steps' do.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::AuthKind;
use huxley_integrations::client_registration::{self, ClientKind, Registration, is_secure_url};
use huxley_integrations::connections;
use serde::Serialize;
use serde_json::{Value as Json, json};
use std::time::Duration;
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;

use crate::oauth::TokenError;
use crate::{Engine, EngineError};

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(15);
/// Largest metadata document read.
const MAX_METADATA_BYTES: usize = 256 * 1024;

/// What discovery found: enough to fill in Add MCP Server's OAuth fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct McpAuthDiscovery {
    /// The protected resource the metadata is about.
    pub resource: String,
    /// Its `resource_name`, if it gave one.
    pub resource_name: Option<String>,
    /// The authorization server's issuer.
    pub issuer: String,
    pub authorization_url: String,
    pub token_url: String,
    /// Where Huxley can register itself; none when the server doesn't
    /// allow dynamic registration (then connections need a client ID).
    pub registration_url: Option<String>,
    /// The authorization server accepts a client ID metadata document
    /// (`client_id_metadata_document_supported`): Huxley's client ID is
    /// then the URL of its own metadata, and nothing is registered.
    pub client_id_metadata_document: bool,
    /// The scopes to ask for: from the server's 401, else the ones the
    /// resource lists.
    pub scopes: Vec<String>,
    /// Things worth knowing that didn't stop discovery.
    pub notes: Vec<String>,
}

/// Why discovery failed, as a sentence for people.
pub type DiscoveryError = String;

/// The `resource_metadata` and `scope` of a `WWW-Authenticate: Bearer`
/// challenge.
fn challenge_params(header: &str) -> (Option<String>, Option<String>) {
    let mut metadata = None;
    let mut scope = None;
    // Parameters are `name="value"` or `name=token`, comma separated.
    let mut rest = header;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq]
            .rsplit([',', ' '])
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let after = &rest[eq + 1..];
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            match quoted.find('"') {
                Some(end) => (&quoted[..end], &quoted[end + 1..]),
                None => (quoted, ""),
            }
        } else {
            let end = after.find([',', ' ']).unwrap_or(after.len());
            (&after[..end], &after[end..])
        };
        match name.as_str() {
            "resource_metadata" => metadata = Some(value.to_owned()),
            "scope" => scope = Some(value.to_owned()),
            _ => {}
        }
        rest = next;
    }
    (metadata, scope)
}

fn trimmed(url: &str) -> &str {
    url.trim_end_matches('/')
}

/// Whether protected resource metadata about `resource` covers the MCP
/// endpoint `endpoint`: the same URL, or a URL above it on the same
/// origin (a server may describe its whole origin).
fn resource_covers(resource: &str, endpoint: &Url) -> bool {
    let Ok(resource) = Url::parse(resource) else {
        return false;
    };
    if resource.origin() != endpoint.origin()
        || resource.query().is_some()
        || resource.fragment().is_some()
    {
        return false;
    }
    let (r, e) = (trimmed(resource.path()), trimmed(endpoint.path()));
    r.is_empty() || e == r || e.starts_with(&format!("{r}/"))
}

/// Where RFC 9728 puts the protected resource metadata for `endpoint`:
/// under its path first, then at the origin's root.
fn resource_metadata_urls(endpoint: &Url) -> Vec<String> {
    let origin = endpoint.origin().ascii_serialization();
    let path = trimmed(endpoint.path());
    let mut urls = Vec::new();
    if !path.is_empty() {
        urls.push(format!(
            "{origin}/.well-known/oauth-protected-resource{path}"
        ));
    }
    urls.push(format!("{origin}/.well-known/oauth-protected-resource"));
    urls
}

/// Where an issuer's metadata may be (RFC 8414 §3, then OIDC
/// discovery, both ways round for an issuer with a path).
fn issuer_metadata_urls(issuer: &Url) -> Vec<String> {
    let origin = issuer.origin().ascii_serialization();
    let path = trimmed(issuer.path());
    if path.is_empty() {
        vec![
            format!("{origin}/.well-known/oauth-authorization-server"),
            format!("{origin}/.well-known/openid-configuration"),
        ]
    } else {
        vec![
            format!("{origin}/.well-known/oauth-authorization-server{path}"),
            format!("{origin}/.well-known/openid-configuration{path}"),
            format!("{origin}{path}/.well-known/openid-configuration"),
        ]
    }
}

fn strings(value: &Json) -> Vec<String> {
    value.as_array().map_or_default(|a| {
        a.iter()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect()
    })
}

/// Checks an authorization server's metadata against the issuer it was
/// fetched for, and takes its endpoints.
fn check_issuer_metadata(
    issuer: &str,
    metadata: &Json,
    notes: &mut Vec<String>,
) -> Result<(String, String, Option<String>, bool), DiscoveryError> {
    let said = metadata["issuer"].as_str().unwrap_or_default();
    if trimmed(said) != trimmed(issuer) {
        return Err(format!(
            "the authorization server's metadata is for {said:?}, not {issuer:?}: it can't be trusted"
        ));
    }
    let endpoint = |name: &str| -> Result<String, DiscoveryError> {
        match metadata[name].as_str() {
            Some(url) if is_secure_url(url) => Ok(url.to_owned()),
            Some(url) => Err(format!(
                "the authorization server's {name} {url:?} isn't an https URL"
            )),
            None => Err(format!("the authorization server's metadata has no {name}")),
        }
    };
    let authorization = endpoint("authorization_endpoint")?;
    let token = endpoint("token_endpoint")?;
    let methods = strings(&metadata["code_challenge_methods_supported"]);
    if metadata.get("code_challenge_methods_supported").is_some()
        && !methods.iter().any(|m| m == "S256")
    {
        return Err(
            "the authorization server doesn't support PKCE with S256, which MCP requires".into(),
        );
    }
    let responses = strings(&metadata["response_types_supported"]);
    if !responses.is_empty() && !responses.iter().any(|r| r == "code") {
        return Err("the authorization server doesn't offer the authorization code flow".into());
    }
    let metadata_document = metadata["client_id_metadata_document_supported"] == true;
    let registration = match metadata["registration_endpoint"].as_str() {
        Some(url) if is_secure_url(url) => Some(url.to_owned()),
        Some(url) if !metadata_document => {
            notes.push(format!(
                "the registration endpoint {url:?} isn't an https URL, so Huxley won't register itself: give connections a client ID"
            ));
            None
        }
        None if !metadata_document => {
            notes.push(
                "the authorization server doesn't allow dynamic client registration: register Huxley with the vendor and give connections the client ID".into(),
            );
            None
        }
        _ => None,
    };
    if metadata_document && registration.is_none() {
        notes.push(
            "the authorization server takes Huxley's client ID metadata document instead of registration: that needs Huxley's address (auth.public_url) to be https and reachable by the server".into(),
        );
    }
    Ok((authorization, token, registration, metadata_document))
}

impl Engine {
    /// GETs a metadata document: `None` when it isn't there (or isn't a
    /// JSON object), `Err` when the address is refused.
    async fn metadata(&self, url: &str) -> Result<Option<Json>, DiscoveryError> {
        if !is_secure_url(url) {
            return Err(format!("{url:?} isn't an https URL"));
        }
        let parsed = Url::parse(url).map_err(|_| format!("{url:?} isn't a URL"))?;
        self.egress
            .policy
            .check_url(&parsed)
            .map_err(|b| format!("{url} is blocked: {}", b.0))?;
        let response = match self
            .egress
            .client
            .get(parsed)
            .header("accept", "application/json")
            .header("mcp-protocol-version", crate::mcp::PROTOCOL_VERSION)
            .timeout(DISCOVERY_TIMEOUT)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return Err(crate::egress::blocked_reason(&e).map_or_else(
                    || format!("{url} couldn't be reached: {e}"),
                    |b| format!("{url} is blocked: {b}"),
                ));
            }
        };
        if !response.status().is_success() {
            return Ok(None);
        }
        let body = read_limited(response).await?;
        Ok(serde_json::from_slice::<Json>(&body)
            .ok()
            .filter(Json::is_object))
    }

    /// Asks the MCP endpoint without credentials, for its 401's
    /// `WWW-Authenticate` hints.
    async fn probe(&self, endpoint: &Url) -> (Option<String>, Option<String>) {
        if self.egress.policy.check_url(endpoint).is_err() {
            return (None, None);
        }
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": crate::mcp::PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "huxley", "version": env!("CARGO_PKG_VERSION") },
            },
        });
        let Ok(response) = self
            .egress
            .client
            .post(endpoint.clone())
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(body.to_string())
            .timeout(DISCOVERY_TIMEOUT)
            .send()
            .await
        else {
            return (None, None);
        };
        if response.status().as_u16() != 401 {
            return (None, None);
        }
        response
            .headers()
            .get_all("www-authenticate")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.trim_start().to_ascii_lowercase().starts_with("bearer"))
            .map_or((None, None), challenge_params)
    }

    /// Finds how to sign in to the MCP server at `url` (ADR-141).
    pub async fn discover_mcp_auth(&self, url: &str) -> Result<McpAuthDiscovery, DiscoveryError> {
        let endpoint = Url::parse(url.trim()).map_err(|_| format!("{url:?} isn't a URL"))?;
        if !is_secure_url(endpoint.as_str()) {
            return Err(
                "the server's URL must be https for OAuth sign-in (http only to this machine)"
                    .into(),
            );
        }
        let mut notes = Vec::new();
        let (hinted, scope) = self.probe(&endpoint).await;
        let mut candidates = Vec::new();
        if let Some(hinted) = hinted {
            candidates.push(hinted);
        }
        candidates.extend(resource_metadata_urls(&endpoint));

        let mut found = None;
        for candidate in &candidates {
            if let Some(metadata) = self.metadata(candidate).await? {
                found = Some(metadata);
                break;
            }
        }
        let (resource, resource_name, issuer, mut scopes) = if let Some(prm) = found {
            let resource = prm["resource"].as_str().unwrap_or_default().to_owned();
            if !resource_covers(&resource, &endpoint) {
                return Err(format!(
                    "the server's protected resource metadata is about {resource:?}, not {}: it can't be trusted",
                    endpoint.as_str()
                ));
            }
            let servers = strings(&prm["authorization_servers"]);
            let Some(issuer) = servers.iter().find(|s| is_secure_url(s)).cloned() else {
                return Err(if servers.is_empty() {
                    "the server's protected resource metadata names no authorization server".into()
                } else {
                    "the server's authorization servers aren't https URLs".into()
                });
            };
            if servers.len() > 1 {
                notes.push(format!(
                    "the server names {} authorization servers: Huxley uses the first, {issuer}",
                    servers.len()
                ));
            }
            (
                resource,
                prm["resource_name"].as_str().map(str::to_owned),
                issuer,
                strings(&prm["scopes_supported"]),
            )
        } else {
            // Servers from before RFC 9728 (MCP 2025-03-26): the
            // authorization server is the endpoint's origin.
            notes.push(
                "the server has no protected resource metadata: its own address was taken as the authorization server".into(),
            );
            (
                endpoint.as_str().to_owned(),
                None,
                endpoint.origin().ascii_serialization(),
                Vec::new(),
            )
        };
        if let Some(scope) = scope.filter(|s| !s.trim().is_empty()) {
            scopes = scope.split_whitespace().map(str::to_owned).collect();
        }

        let issuer_url = Url::parse(&issuer).map_err(|_| format!("{issuer:?} isn't a URL"))?;
        let mut metadata = None;
        for candidate in issuer_metadata_urls(&issuer_url) {
            if let Some(found) = self.metadata(&candidate).await? {
                metadata = Some(found);
                break;
            }
        }
        let Some(metadata) = metadata else {
            return Err(format!(
                "the authorization server {issuer} doesn't publish its metadata (RFC 8414): enter the URLs yourself"
            ));
        };
        let (authorization_url, token_url, registration_url, client_id_metadata_document) =
            check_issuer_metadata(&issuer, &metadata, &mut notes)?;
        Ok(McpAuthDiscovery {
            resource,
            resource_name,
            issuer,
            authorization_url,
            token_url,
            registration_url,
            client_id_metadata_document,
            scopes,
            notes,
        })
    }

    /// Makes sure a connection that signs in without a client ID of its
    /// own has a client: Huxley's client ID metadata document where the
    /// provider accepts one and `metadata_url` (Huxley's, when its public
    /// address is https) is given, else a client registered for it (RFC
    /// 7591), unless one registered earlier still fits (same registration
    /// URL and redirect URI, not expired). A client registered before and
    /// replaced now is deleted at the provider (RFC 7592), best effort.
    /// `Ok(true)` when the connection's client changed.
    pub async fn register_connection_client(
        &self,
        ctx: &RequestContext,
        connection_id: Uuid,
        redirect_uri: &str,
        metadata_url: Option<&str>,
    ) -> Result<bool, TokenError> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System)
            .await
            .map_err(EngineError::from)?;
        let (view, kind) = auth_scheme(&mut tx, connection_id).await?;
        let Some(AuthKind::OAuth2AuthorizationCode {
            registration_url,
            client_id_metadata_document,
            scopes,
            ..
        }) = &kind
        else {
            tx.commit().await?;
            return Ok(false);
        };
        let document = metadata_url.filter(|_| *client_id_metadata_document);
        let own_client = view.settings["client_id"]
            .as_str()
            .is_some_and(|c| !c.is_empty());
        if own_client || (registration_url.is_none() && document.is_none()) {
            tx.commit().await?;
            if !own_client && *client_id_metadata_document {
                return Err(TokenError::Failed(
                    "this server's sign-in takes Huxley's client ID metadata document, which needs Huxley's address (auth.public_url) to be https: set that, or give the connection a client ID".into(),
                ));
            }
            return Ok(false);
        }
        // One registration at a time per connection.
        sqlx::query("SELECT 1 FROM connections WHERE id = $1 FOR UPDATE")
            .bind(connection_id)
            .execute(&mut *tx)
            .await?;
        let existing = client_registration::get(&mut tx, &self.crypto, connection_id).await?;
        let registration = if let Some(document) = document {
            if existing.as_ref().is_some_and(|e| {
                e.kind == ClientKind::MetadataDocument
                    && e.client_id == document
                    && e.redirect_uri == redirect_uri
            }) {
                tx.commit().await?;
                return Ok(false);
            }
            Registration {
                kind: ClientKind::MetadataDocument,
                registration_url: document.to_owned(),
                redirect_uri: redirect_uri.to_owned(),
                client_id: document.to_owned(),
                client_secret: None,
                registration_access_token: None,
                registration_client_uri: None,
                expires_at: None,
            }
        } else {
            let registration_url = registration_url.as_deref().unwrap_or_default();
            if existing
                .as_ref()
                .is_some_and(|e| e.is_current(registration_url, redirect_uri))
            {
                // Ends the transaction now: a dropped one would keep the
                // lock until its connection is next used.
                tx.commit().await?;
                return Ok(false);
            }
            let chosen: Vec<String> = view.settings["scopes"]
                .as_array()
                .map_or_else(|| scopes.clone(), |a| strings(&Json::Array(a.clone())));
            match self
                .register_client(registration_url, redirect_uri, &chosen)
                .await
            {
                Ok(registration) => registration,
                Err(message) => {
                    tx.commit().await?;
                    return Err(TokenError::Failed(message));
                }
            }
        };
        client_registration::store(
            &mut tx,
            &self.crypto,
            connection_id,
            view.org_id,
            &registration,
        )
        .await?;
        audit::record(
            &mut tx,
            ctx,
            client_audit(view.org_id, connection_id, &registration),
        )
        .await
        .map_err(EngineError::from)?;
        tx.commit().await?;
        // The client it replaces is of no more use: ask the provider to
        // forget it.
        if let Some(old) = existing
            && old.client_id != registration.client_id
        {
            self.delete_registered_client(ctx, view.org_id, connection_id, &old)
                .await;
        }
        Ok(true)
    }

    /// Asks the provider to delete a client Huxley registered (RFC 7592
    /// §2.3: `DELETE` its `registration_client_uri` with its registration
    /// access token), when it gave the means to. Best effort: the outcome
    /// is logged, and a failure changes nothing here but is recorded in
    /// the audit log (`connection.client_delete_failed`, sc-307), so an
    /// admin can delete the client at the provider. `true` if the provider
    /// deleted it.
    pub async fn delete_registered_client(
        &self,
        ctx: &RequestContext,
        org_id: Uuid,
        connection_id: Uuid,
        registration: &Registration,
    ) -> bool {
        if !registration.can_be_deleted() {
            return false;
        }
        let (Some(uri), Some(token)) = (
            registration.registration_client_uri.as_deref(),
            registration.registration_access_token.as_deref(),
        ) else {
            return false;
        };
        match self.delete_client_at(uri, token).await {
            Ok(()) => {
                tracing::info!(
                    connection = %connection_id,
                    client_id = %registration.client_id,
                    "deleted the client registered at the provider"
                );
                true
            }
            Err(message) => {
                tracing::warn!(
                    connection = %connection_id,
                    client_id = %registration.client_id,
                    "couldn't delete the client registered at the provider: {message}"
                );
                let record = AuditRecord::new("connection.client_delete_failed")
                    .org(org_id)
                    .target("connection", connection_id)
                    .details(json!({
                        "clientId": registration.client_id,
                        "registrationUrl": registration.registration_url,
                        "registrationClientUri": registration.registration_client_uri,
                        "reason": message,
                    }));
                if let Err(e) = self.record_audit(ctx, record).await {
                    tracing::error!(connection = %connection_id, error = %e,
                        "couldn't record the failed client delete in the audit log");
                }
                false
            }
        }
    }

    /// Records one audit record in a transaction of its own.
    async fn record_audit(
        &self,
        ctx: &RequestContext,
        record: AuditRecord<'_>,
    ) -> Result<(), EngineError> {
        let mut tx = begin_scoped(self.db(), &OrgScope::System).await?;
        audit::record(&mut tx, ctx, record).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn delete_client_at(&self, uri: &str, token: &str) -> Result<(), String> {
        if !is_secure_url(uri) {
            return Err(format!("the client's URI {uri:?} isn't an https URL"));
        }
        let url = Url::parse(uri).map_err(|_| format!("{uri:?} isn't a URL"))?;
        self.egress
            .policy
            .check_url(&url)
            .map_err(|b| format!("the client's URI is blocked: {}", b.0))?;
        let response = self
            .egress
            .client
            .delete(url)
            .bearer_auth(token)
            .timeout(DISCOVERY_TIMEOUT)
            .send()
            .await
            .map_err(|e| {
                crate::egress::blocked_reason(&e).map_or_else(
                    || format!("the provider couldn't be reached: {e}"),
                    |b| format!("the client's URI is blocked: {b}"),
                )
            })?;
        let status = response.status();
        // 204 deleted; 401/404: the provider has already forgotten it.
        if status.is_success() || matches!(status.as_u16(), 401 | 404) {
            Ok(())
        } else {
            Err(format!("the provider answered {status}"))
        }
    }

    /// The registration request (RFC 7591 §3): a confidential client that
    /// sends its secret in the token request's body, or a public client
    /// (PKCE only) when the server won't make confidential ones.
    async fn register_client(
        &self,
        registration_url: &str,
        redirect_uri: &str,
        scopes: &[String],
    ) -> Result<Registration, String> {
        if !is_secure_url(registration_url) {
            return Err(format!(
                "the registration URL {registration_url:?} isn't an https URL"
            ));
        }
        let url = Url::parse(registration_url)
            .map_err(|_| format!("the registration URL {registration_url:?} isn't a URL"))?;
        self.egress
            .policy
            .check_url(&url)
            .map_err(|b| format!("the registration URL is blocked: {}", b.0))?;
        let mut last = String::new();
        for method in ["client_secret_post", "none"] {
            let mut body = json!({
                "client_name": "Huxley",
                "redirect_uris": [redirect_uri],
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": method,
                "software_id": "huxley",
                "software_version": env!("CARGO_PKG_VERSION"),
            });
            if !scopes.is_empty() {
                body["scope"] = json!(scopes.join(" "));
            }
            let response = self
                .egress
                .client
                .post(url.clone())
                .header("accept", "application/json")
                .json(&body)
                .timeout(DISCOVERY_TIMEOUT)
                .send()
                .await
                .map_err(|e| {
                    crate::egress::blocked_reason(&e).map_or_else(
                        || format!("the registration endpoint couldn't be reached: {e}"),
                        |b| format!("the registration URL is blocked: {b}"),
                    )
                })?;
            let status = response.status();
            let answer: Json =
                serde_json::from_slice(&read_limited(response).await?).unwrap_or(Json::Null);
            if status.is_success() {
                return registration_from(&answer, registration_url, redirect_uri);
            }
            let code = answer["error"].as_str().unwrap_or_default();
            last = format!(
                "the registration endpoint answered {status}: {}",
                answer["error_description"]
                    .as_str()
                    .filter(|d| !d.is_empty())
                    .unwrap_or(if code.is_empty() { "no details" } else { code })
            );
            // Only a refused auth method is worth trying again as a public client.
            if status.as_u16() != 400 || code != "invalid_client_metadata" {
                break;
            }
        }
        Err(last)
    }
}

/// A connection and how it signs in (its auth scheme's kind).
async fn auth_scheme(
    conn: &mut sqlx::PgConnection,
    connection_id: Uuid,
) -> Result<(connections::ConnectionView, Option<AuthKind>), TokenError> {
    let view = connections::get(&mut *conn, connection_id).await?;
    let integration = huxley_integrations::store::get(&mut *conn, view.integration_id)
        .await
        .map_err(|e| EngineError::Document(e.to_string()))?;
    let kind = view.auth_scheme.as_deref().and_then(|k| {
        integration
            .definition
            .auth_schemes
            .iter()
            .find(|s| s.key == k)
            .map(|s| s.kind.clone())
    });
    Ok((view, kind))
}

/// The audit record of a connection's new client (no secrets).
fn client_audit(
    org_id: Uuid,
    connection_id: Uuid,
    registration: &Registration,
) -> AuditRecord<'static> {
    AuditRecord::new("connection.client_registered")
        .org(org_id)
        .target("connection", connection_id)
        .details(json!({
            "registrationUrl": registration.registration_url,
            "clientId": registration.client_id,
            "redirectUri": registration.redirect_uri,
            "method": match registration.kind {
                ClientKind::Dynamic => "dynamic_registration",
                ClientKind::MetadataDocument => "client_id_metadata_document",
            },
        }))
}

/// The client a registration endpoint issued.
fn registration_from(
    answer: &Json,
    registration_url: &str,
    redirect_uri: &str,
) -> Result<Registration, String> {
    let Some(client_id) = answer["client_id"].as_str().filter(|c| !c.is_empty()) else {
        return Err("the registration endpoint's answer has no client_id".into());
    };
    let redirects = strings(&answer["redirect_uris"]);
    if answer.get("redirect_uris").is_some() && !redirects.iter().any(|r| r == redirect_uri) {
        return Err("the registration endpoint didn't register Huxley's redirect URI".into());
    }
    let expires_at = answer["client_secret_expires_at"]
        .as_i64()
        .filter(|at| *at > 0)
        .and_then(|at| OffsetDateTime::from_unix_timestamp(at).ok());
    // Where to manage the client later (RFC 7592), if it's a URL Huxley
    // would call.
    let registration_client_uri = answer["registration_client_uri"]
        .as_str()
        .filter(|u| is_secure_url(u))
        .map(str::to_owned);
    Ok(Registration {
        kind: ClientKind::Dynamic,
        registration_client_uri,
        registration_url: registration_url.to_owned(),
        redirect_uri: redirect_uri.to_owned(),
        client_id: client_id.to_owned(),
        client_secret: answer["client_secret"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        registration_access_token: answer["registration_access_token"]
            .as_str()
            .map(str::to_owned),
        expires_at,
    })
}

async fn read_limited(mut response: reqwest::Response) -> Result<Vec<u8>, DiscoveryError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("the answer couldn't be read: {e}"))?
    {
        if bytes.len() + chunk.len() > MAX_METADATA_BYTES {
            return Err(format!(
                "the answer is larger than {} KB",
                MAX_METADATA_BYTES / 1024
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges_give_metadata_and_scope() {
        let (m, s) = challenge_params(
            r#"Bearer error="invalid_token", resource_metadata="https://mcp.example.com/.well-known/oauth-protected-resource/mcp", scope="read write""#,
        );
        assert_eq!(
            m.as_deref(),
            Some("https://mcp.example.com/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(s.as_deref(), Some("read write"));
        assert_eq!(challenge_params("Bearer realm=x"), (None, None));
        let (m, _) = challenge_params("Bearer resource_metadata=https://a.example/prm");
        assert_eq!(m.as_deref(), Some("https://a.example/prm"));
    }

    #[test]
    fn resources_cover_their_own_url_and_below() {
        let endpoint = Url::parse("https://mcp.example.com/v1/mcp").unwrap();
        for ok in [
            "https://mcp.example.com/v1/mcp",
            "https://mcp.example.com/v1/mcp/",
            "https://mcp.example.com/v1",
            "https://mcp.example.com",
            "https://mcp.example.com/",
        ] {
            assert!(resource_covers(ok, &endpoint), "{ok}");
        }
        for bad in [
            "https://evil.example.com/v1/mcp",
            "http://mcp.example.com/v1/mcp",
            "https://mcp.example.com:8443/v1/mcp",
            "https://mcp.example.com/v1/mcp-other",
            "https://mcp.example.com/v2",
            "https://mcp.example.com/v1/mcp?x=1",
            "",
        ] {
            assert!(!resource_covers(bad, &endpoint), "{bad}");
        }
    }

    #[test]
    fn well_known_urls() {
        let endpoint = Url::parse("https://mcp.example.com/v1/mcp").unwrap();
        assert_eq!(
            resource_metadata_urls(&endpoint),
            [
                "https://mcp.example.com/.well-known/oauth-protected-resource/v1/mcp",
                "https://mcp.example.com/.well-known/oauth-protected-resource"
            ]
        );
        let root = Url::parse("https://mcp.example.com/").unwrap();
        assert_eq!(
            resource_metadata_urls(&root),
            ["https://mcp.example.com/.well-known/oauth-protected-resource"]
        );
        let tenant = Url::parse("https://auth.example.com/tenant1").unwrap();
        assert_eq!(
            issuer_metadata_urls(&tenant),
            [
                "https://auth.example.com/.well-known/oauth-authorization-server/tenant1",
                "https://auth.example.com/.well-known/openid-configuration/tenant1",
                "https://auth.example.com/tenant1/.well-known/openid-configuration"
            ]
        );
    }

    #[test]
    fn issuer_metadata_is_checked() {
        let good = json!({
            "issuer": "https://auth.example.com",
            "authorization_endpoint": "https://auth.example.com/authorize",
            "token_endpoint": "https://auth.example.com/token",
            "registration_endpoint": "https://auth.example.com/register",
            "code_challenge_methods_supported": ["S256"],
            "response_types_supported": ["code"],
        });
        let mut notes = Vec::new();
        let (a, t, r, document) =
            check_issuer_metadata("https://auth.example.com/", &good, &mut notes).unwrap();
        assert!(!document);
        assert_eq!(a, "https://auth.example.com/authorize");
        assert_eq!(t, "https://auth.example.com/token");
        assert_eq!(r.as_deref(), Some("https://auth.example.com/register"));
        assert_eq!(notes, Vec::<String>::new());

        let mut wrong_issuer = good.clone();
        wrong_issuer["issuer"] = json!("https://evil.example.com");
        assert!(
            check_issuer_metadata("https://auth.example.com", &wrong_issuer, &mut notes).is_err()
        );

        let mut plain_http = good.clone();
        plain_http["token_endpoint"] = json!("http://auth.example.com/token");
        assert!(
            check_issuer_metadata("https://auth.example.com", &plain_http, &mut notes).is_err()
        );

        let mut no_pkce = good.clone();
        no_pkce["code_challenge_methods_supported"] = json!(["plain"]);
        assert!(check_issuer_metadata("https://auth.example.com", &no_pkce, &mut notes).is_err());

        let mut no_registration = good.clone();
        no_registration["registration_endpoint"] = json!("http://auth.example.com/register");
        let (_, _, r, _) =
            check_issuer_metadata("https://auth.example.com", &no_registration, &mut notes)
                .unwrap();
        assert_eq!(r, None);
        assert_eq!(notes.len(), 1);

        // A server taking client ID metadata documents needs no registration.
        let mut documents = good.clone();
        documents["client_id_metadata_document_supported"] = json!(true);
        documents
            .as_object_mut()
            .unwrap()
            .remove("registration_endpoint");
        let mut notes = Vec::new();
        let (_, _, r, document) =
            check_issuer_metadata("https://auth.example.com", &documents, &mut notes).unwrap();
        assert_eq!(r, None);
        assert!(document);
        assert!(notes[0].contains("metadata document"), "{notes:?}");
    }

    #[test]
    fn registrations_are_read() {
        let r = registration_from(
            &json!({
                "client_id": "abc", "client_secret": "s3cret",
                "client_secret_expires_at": 0, "redirect_uris": ["https://h/cb"],
                "registration_access_token": "rat"
            }),
            "https://a/register",
            "https://h/cb",
        )
        .unwrap();
        assert_eq!(r.client_id, "abc");
        assert_eq!(r.client_secret.as_deref(), Some("s3cret"));
        assert_eq!(r.expires_at, None);
        assert_eq!(r.registration_access_token.as_deref(), Some("rat"));
        assert_eq!(r.registration_client_uri, None);
        let managed = registration_from(
            &json!({ "client_id": "abc", "registration_access_token": "rat",
                     "registration_client_uri": "https://a/register/abc" }),
            "https://a/register",
            "https://h/cb",
        )
        .unwrap();
        assert!(managed.can_be_deleted());
        let plain_http = registration_from(
            &json!({ "client_id": "abc", "registration_access_token": "rat",
                     "registration_client_uri": "http://a.example/register/abc" }),
            "https://a/register",
            "https://h/cb",
        )
        .unwrap();
        assert!(!plain_http.can_be_deleted());
        let public = registration_from(
            &json!({ "client_id": "abc" }),
            "https://a/register",
            "https://h/cb",
        )
        .unwrap();
        assert_eq!(public.client_secret, None);
        assert!(registration_from(&json!({}), "https://a/register", "https://h/cb").is_err());
        assert!(
            registration_from(
                &json!({ "client_id": "abc", "redirect_uris": ["https://evil/cb"] }),
                "https://a/register",
                "https://h/cb",
            )
            .is_err()
        );
    }
}
