//! The Huxley server's own cloud identity for database connections
//! (sc-340): its AWS role (EKS IRSA, ECS or EKS Pod Identity, the EC2
//! instance profile) or its Azure managed identity (AKS workload identity,
//! App Service, the VM's), with no keys or secret stored in Huxley.
//!
//! It's for self-hosted servers, and off unless the operator turns it on
//! for a cloud and names the organizations that may use it
//! ([`DatabaseIdentityConfig`]): a connection opts in with `identity:
//! server`, and works only if the organization that owns it is listed.
//! Organizations below see it only through a connection such an
//! organization shared. Every use is audited (`database.server_identity_used`,
//! at most once an hour per connection and organization a step runs for).
//!
//! The metadata endpoints are link-local or loopback addresses the egress
//! policy blocks for workflows. They're reached by a client of their own
//! (no proxy, no redirects, short timeouts) that's only given those fixed
//! addresses; token exchanges with public sign-in hosts go through the
//! egress-checked client.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use huxley_integrations::database::{Credential, Engine as DbEngine};
use serde_json::Value as Json;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::Engine;
use crate::walk::error;

/// Operator settings (`[engine.database_identity]`, or
/// `HUXLEY_ENGINE__DATABASE_IDENTITY__*`). Everything is off by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct DatabaseIdentityConfig {
    /// Let opted-in connections sign in with this server's AWS role.
    pub aws: bool,
    /// Let opted-in connections sign in with this server's Azure managed
    /// identity.
    pub azure: bool,
    /// The organizations whose connections may use it. Empty: none, even
    /// with `aws` or `azure` on. There's no wildcard: list each one.
    pub orgs: Vec<Uuid>,
    /// The Azure instance metadata endpoint (default
    /// `http://169.254.169.254`).
    pub azure_imds_endpoint: Option<String>,
}

/// Which cloud's identity a connection signs in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cloud {
    Aws,
    Azure,
}

impl Cloud {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Aws => "aws",
            Self::Azure => "azure",
        }
    }
}

/// The cloud whose identity an engine signs in with under `auth`, if the
/// server's identity can stand in for the connection's credentials there:
/// `DynamoDB` (AWS keys), `auth: iam` (RDS IAM tokens) and `auth: entra`.
pub(crate) fn cloud_of(engine: DbEngine, auth: Option<Credential>) -> Option<Cloud> {
    match (engine, auth) {
        (DbEngine::Dynamodb, None | Some(Credential::Key)) | (_, Some(Credential::Iam)) => {
            Some(Cloud::Aws)
        }
        (_, Some(Credential::Entra)) => Some(Cloud::Azure),
        _ => None,
    }
}

impl DatabaseIdentityConfig {
    /// Whether a connection owned by `owner` may sign in with the server's
    /// `cloud` identity; `Err` is the step's failure.
    pub(crate) fn allows(&self, cloud: Cloud, owner: Uuid) -> Result<(), Json> {
        let on = match cloud {
            Cloud::Aws => self.aws,
            Cloud::Azure => self.azure,
        };
        let what = match cloud {
            Cloud::Aws => "AWS role",
            Cloud::Azure => "Azure managed identity",
        };
        if !on {
            return Err(error(
                "connection",
                format!(
                    "this Huxley server doesn't let database connections use its own {what}: give the connection credentials, or ask whoever runs Huxley about engine.database_identity"
                ),
            ));
        }
        if !self.orgs.contains(&owner) {
            return Err(error(
                "connection",
                format!(
                    "the organization that owns this connection may not use this server's {what}: whoever runs Huxley lists the organizations that may in engine.database_identity.orgs"
                ),
            ));
        }
        Ok(())
    }
}

/// When each (connection, organization) last had its use audited.
#[derive(Debug, Default)]
pub(crate) struct Audited(Mutex<HashMap<(Uuid, Uuid), Instant>>);

/// How often one connection's use for one organization is audited.
const AUDIT_EVERY: Duration = Duration::from_hours(1);

impl Audited {
    /// Whether this use should be audited: the first in an hour.
    pub(crate) fn due(&self, connection: Uuid, org: Uuid) -> bool {
        let Ok(mut seen) = self.0.lock() else {
            return true;
        };
        let now = Instant::now();
        seen.retain(|_, at| now.duration_since(*at) < AUDIT_EVERY);
        if seen.contains_key(&(connection, org)) {
            return false;
        }
        seen.insert((connection, org), now);
        true
    }
}

/// The metadata endpoints answer at once or not at all.
const METADATA_TIMEOUT: Duration = Duration::from_secs(3);
const AZURE_IMDS: &str = "http://169.254.169.254";
/// The Entra sign-in host for workload identity by default.
const AUTHORITY: &str = "https://login.microsoftonline.com";

/// Where the server's managed identity comes from, read from its
/// environment (as the Azure SDKs do).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AzureSource {
    /// AKS workload identity: a federated token file for an app.
    Workload {
        token_file: String,
        client_id: String,
        tenant_id: String,
        authority: String,
    },
    /// App Service and Functions: a local endpoint and its header.
    AppService {
        endpoint: String,
        header: String,
        client_id: Option<String>,
    },
    /// The VM's (or scale set's, or AKS node's) identity, through IMDS.
    Instance { client_id: Option<String> },
}

pub(crate) fn azure_source(env: impl Fn(&str) -> Option<String>) -> AzureSource {
    let set = |name: &str| env(name).filter(|v| !v.trim().is_empty());
    let client_id = set("AZURE_CLIENT_ID");
    if let (Some(token_file), Some(client), Some(tenant_id)) = (
        set("AZURE_FEDERATED_TOKEN_FILE"),
        client_id.clone(),
        set("AZURE_TENANT_ID"),
    ) {
        return AzureSource::Workload {
            token_file,
            client_id: client,
            tenant_id,
            authority: set("AZURE_AUTHORITY_HOST").unwrap_or_else(|| AUTHORITY.to_owned()),
        };
    }
    if let (Some(endpoint), Some(header)) = (set("IDENTITY_ENDPOINT"), set("IDENTITY_HEADER")) {
        return AzureSource::AppService {
            endpoint,
            header,
            client_id,
        };
    }
    AzureSource::Instance { client_id }
}

/// An App Service identity endpoint must be local: loopback or link-local.
fn local_endpoint(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "http"
            && match u.host() {
                Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_link_local(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                Some(url::Host::Domain(d)) => d == "localhost",
                None => false,
            }
    })
}

fn identity_error(message: impl std::fmt::Display) -> Json {
    error(
        "auth",
        format!("couldn't get this server's Azure managed identity token: {message}"),
    )
}

/// The client for metadata endpoints: no proxy, no redirects, short
/// timeouts.
fn metadata_client() -> Result<reqwest::Client, Json> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(METADATA_TIMEOUT)
        .timeout(METADATA_TIMEOUT)
        .build()
        .map_err(identity_error)
}

/// A token answer's lifetime in seconds: `expires_in` (a number or text),
/// or `expires_on` (Unix seconds).
pub(crate) fn lifetime(answer: &Json) -> u64 {
    let number = |v: &Json| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok());
    if let Some(n) = number(&answer["expires_in"]) {
        return n;
    }
    if let Some(on) = number(&answer["expires_on"]) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        return on.saturating_sub(now);
    }
    300
}

/// A managed identity access token for `scope` (`…/.default`), and how
/// many seconds it's good for.
pub(crate) async fn azure_token(
    engine: &Engine,
    scope: &str,
) -> Result<(Zeroizing<String>, u64), Json> {
    let resource = scope.trim_end_matches("/.default");
    let source = azure_source(|name| std::env::var(name).ok());
    let answer: Json = match source {
        AzureSource::Workload {
            token_file,
            client_id,
            tenant_id,
            authority,
        } => {
            if !tenant_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
            {
                return Err(identity_error("AZURE_TENANT_ID isn't a tenant ID"));
            }
            let assertion = Zeroizing::new(
                tokio::fs::read_to_string(&token_file)
                    .await
                    .map_err(|e| identity_error(format!("reading {token_file}: {e}")))?,
            );
            let form = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("grant_type", "client_credentials"),
                    ("client_id", client_id.as_str()),
                    (
                        "client_assertion_type",
                        "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
                    ),
                    ("client_assertion", assertion.trim()),
                    ("scope", scope),
                ])
                .finish();
            let form = Zeroizing::new(form);
            let url = format!(
                "{}/{tenant_id}/oauth2/v2.0/token",
                authority.trim_end_matches('/')
            );
            let (status, body) = super::azure::token_call(engine, &url, form.as_str()).await?;
            let answer: Json = serde_json::from_slice(&body).unwrap_or(Json::Null);
            if !status.is_success() {
                return Err(identity_error(format!(
                    "Microsoft Entra answered {status}: {}",
                    answer["error"].as_str().unwrap_or_default()
                )));
            }
            answer
        }
        AzureSource::AppService {
            endpoint,
            header,
            client_id,
        } => {
            if !local_endpoint(&endpoint) {
                return Err(identity_error(
                    "IDENTITY_ENDPOINT must be a loopback or link-local address",
                ));
            }
            let mut query = vec![("api-version", "2019-08-01"), ("resource", resource)];
            if let Some(id) = &client_id {
                query.push(("client_id", id.as_str()));
            }
            metadata_get(
                metadata_client()?
                    .get(with_query(&endpoint, &query)?)
                    .header("x-identity-header", header),
            )
            .await?
        }
        AzureSource::Instance { client_id } => {
            let base = engine
                .database_identity
                .azure_imds_endpoint
                .as_deref()
                .unwrap_or(AZURE_IMDS)
                .trim_end_matches('/');
            let mut query = vec![("api-version", "2018-02-01"), ("resource", resource)];
            if let Some(id) = &client_id {
                query.push(("client_id", id.as_str()));
            }
            metadata_get(
                metadata_client()?
                    .get(with_query(
                        &format!("{base}/metadata/identity/oauth2/token"),
                        &query,
                    )?)
                    .header("metadata", "true"),
            )
            .await?
        }
    };
    let token = answer["access_token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| identity_error("the answer had no token"))?;
    Ok((Zeroizing::new(token.to_owned()), lifetime(&answer)))
}

/// `url` with `query` added.
fn with_query(url: &str, query: &[(&str, &str)]) -> Result<url::Url, Json> {
    let mut url = url::Url::parse(url).map_err(identity_error)?;
    url.query_pairs_mut().extend_pairs(query);
    Ok(url)
}

/// A metadata endpoint's JSON answer, read within a small limit.
async fn metadata_get(request: reqwest::RequestBuilder) -> Result<Json, Json> {
    let mut response = request.send().await.map_err(identity_error)?;
    let status = response.status();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(identity_error)? {
        if body.len() + chunk.len() > 64 * 1024 {
            return Err(identity_error("the answer is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    let answer: Json = serde_json::from_slice(&body).unwrap_or(Json::Null);
    if !status.is_success() {
        let said = answer["error_description"]
            .as_str()
            .or_else(|| answer["error"].as_str())
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect::<String>();
        return Err(identity_error(format!(
            "the endpoint answered {status} {said}"
        )));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_organizations_may_use_it() {
        let msp = Uuid::now_v7();
        let client = Uuid::now_v7();
        let off = DatabaseIdentityConfig::default();
        assert!(off.allows(Cloud::Aws, msp).is_err());
        let aws = DatabaseIdentityConfig {
            aws: true,
            orgs: vec![msp],
            ..DatabaseIdentityConfig::default()
        };
        assert!(aws.allows(Cloud::Aws, msp).is_ok());
        assert!(aws.allows(Cloud::Aws, client).is_err());
        assert!(aws.allows(Cloud::Azure, msp).is_err());
        // On, but no organization listed: nobody.
        let nobody = DatabaseIdentityConfig {
            aws: true,
            azure: true,
            ..DatabaseIdentityConfig::default()
        };
        assert!(nobody.allows(Cloud::Aws, msp).is_err());
    }

    #[test]
    fn clouds_by_engine_and_auth() {
        assert_eq!(cloud_of(DbEngine::Dynamodb, None), Some(Cloud::Aws));
        assert_eq!(
            cloud_of(DbEngine::Postgres, Some(Credential::Iam)),
            Some(Cloud::Aws)
        );
        assert_eq!(
            cloud_of(DbEngine::Cosmos, Some(Credential::Entra)),
            Some(Cloud::Azure)
        );
        assert_eq!(cloud_of(DbEngine::Postgres, None), None);
        assert_eq!(cloud_of(DbEngine::AzureTables, Some(Credential::Key)), None);
        assert_eq!(cloud_of(DbEngine::AzureTables, Some(Credential::Sas)), None);
    }

    #[test]
    fn azure_sources_come_from_the_environment() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert!(matches!(
            azure_source(env(&[
                ("AZURE_FEDERATED_TOKEN_FILE", "/var/run/token"),
                ("AZURE_CLIENT_ID", "c"),
                ("AZURE_TENANT_ID", "t")
            ])),
            AzureSource::Workload { .. }
        ));
        assert!(matches!(
            azure_source(env(&[
                ("IDENTITY_ENDPOINT", "http://127.0.0.1:41000/msi/token"),
                ("IDENTITY_HEADER", "h")
            ])),
            AzureSource::AppService { .. }
        ));
        assert_eq!(
            azure_source(env(&[("AZURE_CLIENT_ID", "c")])),
            AzureSource::Instance {
                client_id: Some("c".into())
            }
        );
        assert!(local_endpoint("http://127.0.0.1:41000/msi/token"));
        assert!(local_endpoint("http://169.254.129.2:8081/msi/token"));
        assert!(!local_endpoint("http://10.0.0.1/msi/token"));
        assert!(!local_endpoint("https://evil.example/token"));
        assert_eq!(lifetime(&serde_json::json!({ "expires_in": "3599" })), 3599);
        assert_eq!(lifetime(&serde_json::json!({ "expires_in": 60 })), 60);
    }

    #[test]
    fn uses_are_audited_once_an_hour() {
        let audited = Audited::default();
        let (c, o) = (Uuid::now_v7(), Uuid::now_v7());
        assert!(audited.due(c, o));
        assert!(!audited.due(c, o));
        assert!(audited.due(c, Uuid::now_v7()));
    }
}
