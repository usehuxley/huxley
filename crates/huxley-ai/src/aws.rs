//! Temporary AWS credentials for Amazon Bedrock connections (ADR-140):
//! a role assumed with STS `AssumeRole` from a connection's access key (or
//! from the server's role), and the Huxley server's own role when it runs
//! on AWS (EKS web identity, an ECS or EKS Pod Identity task role, or an
//! EC2 instance profile through `IMDSv2`).
//!
//! Credentials are cached in memory until shortly before they expire, and
//! are never logged: [`Temporary`]'s `Debug` leaves the secrets out.
//!
//! The server's role is off unless the operator turns it on
//! ([`AwsConfig::server_role`]). Its metadata endpoints are link-local
//! addresses the egress policy blocks; they're reached by a client of their
//! own that can only call the fixed addresses below, not through a hole in
//! that policy. STS goes through the caller's (egress) client.

use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value as Json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::provider::AiError;

/// Server settings for AWS credentials (`[engine.ai.aws]`, or
/// `HUXLEY_ENGINE__AI__AWS__*`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AwsConfig {
    /// Lets Amazon Bedrock connections without credentials use this
    /// server's own AWS role (EC2 instance profile, ECS task role, EKS IRSA
    /// or Pod Identity). Off by default: any organization admin who can add
    /// a connection at an MSP organization could then call Bedrock with it.
    pub server_role: bool,
    /// The STS endpoint (default `https://sts.<region>.amazonaws.com`),
    /// e.g. a VPC endpoint.
    pub sts_endpoint: Option<String>,
    /// The EC2 instance metadata endpoint (default
    /// `http://169.254.169.254`), e.g. `http://[fd00:ec2::254]` on IPv6-only
    /// instances.
    pub imds_endpoint: Option<String>,
}

/// Credentials good for a while: an access key with a session token.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Temporary {
    pub id: String,
    pub secret: String,
    pub token: String,
    pub expires: OffsetDateTime,
}

impl std::fmt::Debug for Temporary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Temporary")
            .field("id", &self.id)
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

impl Temporary {
    /// As a connection key for `crate::bedrock`: `id:secret:token`.
    pub(crate) fn key(&self) -> String {
        format!("{}:{}:{}", self.id, self.secret, self.token)
    }
}

/// Where a Bedrock connection's credentials come from.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// A long-lived access key.
    AccessKey { id: String, secret: String },
    /// The server's own role.
    Server,
}

/// A role to assume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Role {
    pub arn: String,
    pub external_id: Option<String>,
}

/// Credentials are renewed this long before they expire.
const RENEW_BEFORE: Duration = Duration::from_mins(5);
/// How long an assumed role's credentials last (STS's default).
const ROLE_SECONDS: u32 = 3600;
/// The metadata endpoints answer at once or not at all.
const METADATA_TIMEOUT: Duration = Duration::from_secs(3);
const IMDS: &str = "http://169.254.169.254";
/// ECS task roles (`AWS_CONTAINER_CREDENTIALS_RELATIVE_URI`).
const ECS: &str = "http://169.254.170.2";

/// Keyed by the connection (none: the server's own role, the same for
/// every connection) and a hash of where its credentials come from.
type CacheKey = (Option<Uuid>, u64);

static CACHE: LazyLock<Mutex<HashMap<CacheKey, Temporary>>> = LazyLock::new(Mutex::default);

fn fresh(credentials: &Temporary) -> bool {
    credentials.expires - OffsetDateTime::now_utc() > RENEW_BEFORE
}

/// The cache key: the connection, where the credentials come from, and
/// the role (hashed: the cache never holds a long-lived secret).
fn cache_key(connection_id: Uuid, source: &Source, role: Option<&Role>, region: &str) -> CacheKey {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let connection = match source {
        Source::AccessKey { id, secret } => {
            ("key", id, secret).hash(&mut hasher);
            Some(connection_id)
        }
        // The server's own role is the same for every connection.
        Source::Server if role.is_none() => None,
        Source::Server => Some(connection_id),
    };
    if let Some(role) = role {
        (&role.arn, &role.external_id, region).hash(&mut hasher);
    }
    (connection, hasher.finish())
}

fn aws_error(status: u16, message: impl Into<String>) -> AiError {
    AiError::Provider {
        provider: "AWS STS",
        status,
        message: message.into(),
        retryable: status == 429 || status >= 500,
    }
}

/// The key a Bedrock connection signs with now: `source`'s credentials,
/// or `role`'s assumed with them. Cached until shortly before they expire.
pub(crate) async fn key(
    http: &reqwest::Client,
    config: &AwsConfig,
    connection_id: Uuid,
    region: &str,
    source: &Source,
    role: Option<&Role>,
) -> Result<String, AiError> {
    if let (Source::AccessKey { id, secret }, None) = (source, role) {
        return Ok(format!("{id}:{secret}"));
    }
    let cache = cache_key(connection_id, source, role, region);
    if let Some(found) = CACHE
        .lock()
        .ok()
        .and_then(|c| c.get(&cache).cloned())
        .filter(fresh)
    {
        return Ok(found.key());
    }
    let base = match source {
        Source::AccessKey { id, secret } => Base {
            id: id.clone(),
            secret: secret.clone(),
            token: None,
        },
        Source::Server => {
            if !config.server_role {
                return Err(AiError::Choice(
                    "this Huxley server doesn't let connections use its own AWS role: give the connection credentials, or ask whoever runs Huxley to turn on HUXLEY_ENGINE__AI__AWS__SERVER_ROLE".into(),
                ));
            }
            let server = server_credentials(http, config, region).await?;
            match role {
                None => {
                    store(cache, &server);
                    return Ok(server.key());
                }
                Some(_) => Base {
                    id: server.id,
                    secret: server.secret,
                    token: Some(server.token),
                },
            }
        }
    };
    let role = role.ok_or_else(|| AiError::Internal("no role to assume".into()))?;
    let assumed = assume_role(http, config, region, &base, role, connection_id).await?;
    store(cache, &assumed);
    Ok(assumed.key())
}

/// AWS credentials another part of Huxley signs with (database steps:
/// `DynamoDB`, RDS IAM tokens). `Debug` leaves the secrets out.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub id: String,
    pub secret: String,
    /// The session token of temporary credentials.
    pub token: Option<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The Huxley server's own role's credentials (EKS IRSA, ECS or EKS Pod
/// Identity, or the EC2 instance profile), for another part of Huxley
/// that has its own operator switch (database steps, `engine.database_identity`).
/// It doesn't look at [`AwsConfig::server_role`], Bedrock's switch, but
/// uses its STS and metadata endpoints. Cached like Bedrock's, shared
/// with it.
pub async fn server_role(
    http: &reqwest::Client,
    config: &AwsConfig,
    region: &str,
) -> Result<Credentials, AiError> {
    let cache = cache_key(Uuid::nil(), &Source::Server, None, region);
    let found = CACHE
        .lock()
        .ok()
        .and_then(|c| c.get(&cache).cloned())
        .filter(fresh);
    let server = if let Some(found) = found {
        found
    } else {
        let server = server_credentials(http, config, region).await?;
        store(cache, &server);
        server
    };
    Ok(Credentials {
        id: server.id,
        secret: server.secret,
        token: Some(server.token),
    })
}

/// `role` (an ARN, and the external ID its trust policy may ask for)
/// assumed with `base` through STS (`config`'s endpoint, or the
/// region's), for the connection `connection_id`. Cached like Bedrock's
/// until shortly before they expire, under a hash of `base` and the role.
/// `http` should be the caller's egress-checked client.
pub async fn assume(
    http: &reqwest::Client,
    config: &AwsConfig,
    connection_id: Uuid,
    region: &str,
    base: &Credentials,
    role_arn: &str,
    external_id: Option<&str>,
) -> Result<Credentials, AiError> {
    let role = Role {
        arn: role_arn.to_owned(),
        external_id: external_id.map(str::to_owned),
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("assume", &base.id, &base.secret, &base.token, &role.arn).hash(&mut hasher);
    (&role.external_id, region).hash(&mut hasher);
    let cache = (Some(connection_id), hasher.finish());
    let found = CACHE
        .lock()
        .ok()
        .and_then(|c| c.get(&cache).cloned())
        .filter(fresh);
    let assumed = if let Some(found) = found {
        found
    } else {
        let signer = Base {
            id: base.id.clone(),
            secret: base.secret.clone(),
            token: base.token.clone(),
        };
        let assumed = assume_role(http, config, region, &signer, &role, connection_id).await?;
        store(cache, &assumed);
        assumed
    };
    Ok(Credentials {
        id: assumed.id,
        secret: assumed.secret,
        token: Some(assumed.token),
    })
}

fn store(key: CacheKey, credentials: &Temporary) {
    if let Ok(mut cache) = CACHE.lock() {
        cache.retain(|_, c| fresh(c));
        cache.insert(key, credentials.clone());
    }
}

/// Credentials to sign an STS call with.
struct Base {
    id: String,
    secret: String,
    token: Option<String>,
}

fn sts_url(config: &AwsConfig, region: &str) -> String {
    config.sts_endpoint.as_deref().map_or_else(
        || format!("https://sts.{region}.amazonaws.com"),
        |u| u.trim_end_matches('/').to_owned(),
    )
}

/// `application/x-www-form-urlencoded`.
fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// STS `AssumeRole`, signed with `base`.
async fn assume_role(
    http: &reqwest::Client,
    config: &AwsConfig,
    region: &str,
    base: &Base,
    role: &Role,
    connection_id: Uuid,
) -> Result<Temporary, AiError> {
    let Base { id, secret, token } = base;
    let session = format!("huxley-{connection_id}");
    let seconds = ROLE_SECONDS.to_string();
    let mut pairs = vec![
        ("Action", "AssumeRole"),
        ("Version", "2011-06-15"),
        ("RoleArn", role.arn.as_str()),
        ("RoleSessionName", session.as_str()),
        ("DurationSeconds", seconds.as_str()),
    ];
    if let Some(external) = &role.external_id {
        pairs.push(("ExternalId", external.as_str()));
    }
    let body = form(&pairs);
    let url = format!("{}/", sts_url(config, region));
    let content_type = "application/x-www-form-urlencoded; charset=utf-8";
    let signed = crate::bedrock::signature(
        "POST",
        &url,
        &[("content-type", content_type)],
        body.as_bytes(),
        &crate::bedrock::AccessKey {
            id,
            secret,
            token: token.as_deref(),
        },
        region,
        "sts",
        std::time::SystemTime::now(),
    )?;
    let mut call = http
        .post(&url)
        .header("content-type", content_type)
        .timeout(crate::provider::TIMEOUT);
    for (name, value) in signed {
        call = call.header(name, value);
    }
    let response = call
        .body(body)
        .send()
        .await
        .map_err(|e| AiError::Network(format!("AWS STS: {e}")))?;
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        let message = xml_text(&text, "Message")
            .or_else(|| xml_text(&text, "Code"))
            .unwrap_or_else(|| "no details".into());
        return Err(aws_error(
            status,
            format!("assuming {} failed: {message}", role.arn),
        ));
    }
    sts_credentials(&text).ok_or_else(|| aws_error(status, "STS's answer had no credentials"))
}

/// The credentials in an STS `AssumeRole` (or `AssumeRoleWithWebIdentity`)
/// response.
pub(crate) fn sts_credentials(xml: &str) -> Option<Temporary> {
    let credentials = xml_text_raw(xml, "Credentials")?;
    Some(Temporary {
        id: xml_text(credentials, "AccessKeyId")?,
        secret: xml_text(credentials, "SecretAccessKey")?,
        token: xml_text(credentials, "SessionToken")?,
        expires: OffsetDateTime::parse(&xml_text(credentials, "Expiration")?, &Rfc3339).ok()?,
    })
}

/// An element's content, as written.
fn xml_text_raw<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{tag}>"))? + start;
    Some(&xml[start..end])
}

/// An element's text, entities decoded.
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let raw = xml_text_raw(xml, tag)?.trim();
    Some(
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// The client for the metadata endpoints: no proxy, no redirects, short
/// timeouts. It's only given the fixed addresses below.
fn metadata_client() -> Result<reqwest::Client, AiError> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(METADATA_TIMEOUT)
        .timeout(METADATA_TIMEOUT)
        .build()
        .map_err(|e| AiError::Internal(e.to_string()))
}

/// Where the server's role comes from, read from its environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ServerSource {
    /// EKS IRSA: a web identity token file and the role to assume with it.
    WebIdentity {
        token_file: String,
        role_arn: String,
    },
    /// An ECS task role, or EKS Pod Identity: a container credentials URL,
    /// and the authorization header's value (or the file holding it).
    Container {
        url: String,
        token: Option<String>,
        token_file: Option<String>,
    },
    /// The EC2 instance profile, through `IMDSv2`.
    Instance,
}

/// Hosts a full container credentials URL may name, as the AWS SDKs allow:
/// ECS, EKS Pod Identity, and the loopback address.
fn allowed_container_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && match u.host() {
                Some(url::Host::Ipv4(ip)) => {
                    ip.is_loopback()
                        || ip.octets() == [169, 254, 170, 2]
                        || ip.octets() == [169, 254, 170, 23]
                }
                Some(url::Host::Ipv6(ip)) => {
                    ip.is_loopback()
                        || ip == std::net::Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x23)
                }
                Some(url::Host::Domain(d)) => d == "localhost",
                None => false,
            }
    })
}

/// The server's role source, by the environment the AWS SDKs read.
pub(crate) fn server_source(env: impl Fn(&str) -> Option<String>) -> ServerSource {
    let set = |name: &str| env(name).filter(|v| !v.trim().is_empty());
    if let (Some(token_file), Some(role_arn)) =
        (set("AWS_WEB_IDENTITY_TOKEN_FILE"), set("AWS_ROLE_ARN"))
    {
        return ServerSource::WebIdentity {
            token_file,
            role_arn,
        };
    }
    if let Some(relative) = set("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI") {
        return ServerSource::Container {
            url: format!("{ECS}{relative}"),
            token: None,
            token_file: None,
        };
    }
    if let Some(url) = set("AWS_CONTAINER_CREDENTIALS_FULL_URI") {
        return ServerSource::Container {
            url,
            token: set("AWS_CONTAINER_AUTHORIZATION_TOKEN"),
            token_file: set("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE"),
        };
    }
    ServerSource::Instance
}

fn metadata_error(message: impl std::fmt::Display) -> AiError {
    AiError::Choice(format!(
        "couldn't get this server's AWS role credentials: {message}"
    ))
}

/// The JSON credentials ECS and IMDS answer with.
pub(crate) fn metadata_credentials(body: &Json) -> Option<Temporary> {
    if body["Code"].as_str().is_some_and(|c| c != "Success") {
        return None;
    }
    Some(Temporary {
        id: body["AccessKeyId"].as_str()?.to_owned(),
        secret: body["SecretAccessKey"].as_str()?.to_owned(),
        token: body["Token"].as_str()?.to_owned(),
        expires: OffsetDateTime::parse(body["Expiration"].as_str()?, &Rfc3339).ok()?,
    })
}

/// The server's own role's credentials.
async fn server_credentials(
    http: &reqwest::Client,
    config: &AwsConfig,
    region: &str,
) -> Result<Temporary, AiError> {
    match server_source(|name| std::env::var(name).ok()) {
        ServerSource::WebIdentity {
            token_file,
            role_arn,
        } => {
            let token = tokio::fs::read_to_string(&token_file)
                .await
                .map_err(|e| metadata_error(format!("reading {token_file}: {e}")))?;
            let body = form(&[
                ("Action", "AssumeRoleWithWebIdentity"),
                ("Version", "2011-06-15"),
                ("RoleArn", role_arn.as_str()),
                ("RoleSessionName", "huxley-server"),
                ("WebIdentityToken", token.trim()),
            ]);
            let response = http
                .post(format!("{}/", sts_url(config, region)))
                .header(
                    "content-type",
                    "application/x-www-form-urlencoded; charset=utf-8",
                )
                .timeout(crate::provider::TIMEOUT)
                .body(body)
                .send()
                .await
                .map_err(|e| AiError::Network(format!("AWS STS: {e}")))?;
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            if !(200..300).contains(&status) {
                let message = xml_text(&text, "Message").unwrap_or_else(|| "no details".into());
                return Err(aws_error(status, format!("web identity: {message}")));
            }
            sts_credentials(&text)
                .ok_or_else(|| aws_error(status, "STS's answer had no credentials"))
        }
        ServerSource::Container {
            url,
            token,
            token_file,
        } => {
            if !allowed_container_url(&url) {
                return Err(metadata_error(
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI must be the ECS or EKS Pod Identity address, or loopback",
                ));
            }
            let token = match token_file {
                Some(file) => Some(
                    tokio::fs::read_to_string(&file)
                        .await
                        .map_err(|e| metadata_error(format!("reading {file}: {e}")))?
                        .trim()
                        .to_owned(),
                ),
                None => token,
            };
            let mut call = metadata_client()?.get(&url);
            if let Some(token) = token {
                call = call.header("authorization", token);
            }
            let response = call.send().await.map_err(metadata_error)?;
            let status = response.status();
            let body: Json = response.json().await.unwrap_or(Json::Null);
            if !status.is_success() {
                return Err(metadata_error(format!(
                    "the container endpoint answered {status}"
                )));
            }
            metadata_credentials(&body)
                .ok_or_else(|| metadata_error("no credentials in the answer"))
        }
        ServerSource::Instance => instance_credentials(config).await,
    }
}

/// The EC2 instance profile's credentials, through `IMDSv2` (a session
/// token first, so IMDSv1-only tricks such as SSRF through a GET can't
/// work).
async fn instance_credentials(config: &AwsConfig) -> Result<Temporary, AiError> {
    let base = config
        .imds_endpoint
        .as_deref()
        .unwrap_or(IMDS)
        .trim_end_matches('/');
    let client = metadata_client()?;
    let token = client
        .put(format!("{base}/latest/api/token"))
        .header("x-aws-ec2-metadata-token-ttl-seconds", "300")
        .send()
        .await
        .map_err(|e| metadata_error(format!("the instance metadata service: {e}")))?;
    if !token.status().is_success() {
        return Err(metadata_error(format!(
            "the instance metadata service answered {}",
            token.status()
        )));
    }
    let token = token.text().await.map_err(metadata_error)?;
    let path = format!("{base}/latest/meta-data/iam/security-credentials/");
    let get = |url: String| {
        client
            .get(url)
            .header("x-aws-ec2-metadata-token", token.trim())
            .send()
    };
    let roles = get(path.clone()).await.map_err(metadata_error)?;
    if !roles.status().is_success() {
        return Err(metadata_error("the instance has no IAM role"));
    }
    let roles = roles.text().await.map_err(metadata_error)?;
    let role = roles
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .ok_or_else(|| metadata_error("the instance has no IAM role"))?;
    let response = get(format!("{path}{role}")).await.map_err(metadata_error)?;
    let body: Json = response.json().await.unwrap_or(Json::Null);
    metadata_credentials(&body).ok_or_else(|| metadata_error("no credentials in the answer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sts_answers_are_read() {
        let xml = r"<AssumeRoleResponse xmlns='https://sts.amazonaws.com/doc/2011-06-15/'>
  <AssumeRoleResult>
    <AssumedRoleUser><Arn>arn:aws:sts::123456789012:assumed-role/demo/huxley</Arn></AssumedRoleUser>
    <Credentials>
      <AccessKeyId>ASIAIOSFODNN7EXAMPLE</AccessKeyId>
      <SecretAccessKey>wJalrXUtnFEMI/K7MDENG/bPxRfiCYzEXAMPLEKEY</SecretAccessKey>
      <SessionToken>AQoDYXdzEPT//////////wEXAMPLE&amp;=</SessionToken>
      <Expiration>2026-12-24T12:00:00Z</Expiration>
    </Credentials>
  </AssumeRoleResult>
</AssumeRoleResponse>";
        let got = sts_credentials(xml).unwrap();
        assert_eq!(got.id, "ASIAIOSFODNN7EXAMPLE");
        assert_eq!(got.token, "AQoDYXdzEPT//////////wEXAMPLE&=");
        assert_eq!(got.expires.unix_timestamp(), 1_798_113_600);
        assert_eq!(
            got.key(),
            "ASIAIOSFODNN7EXAMPLE:wJalrXUtnFEMI/K7MDENG/bPxRfiCYzEXAMPLEKEY:AQoDYXdzEPT//////////wEXAMPLE&="
        );
        // Debug leaves the secrets out.
        let shown = format!("{got:?}");
        assert!(
            !shown.contains("wJalr") && !shown.contains("AQoD"),
            "{shown}"
        );
        assert!(sts_credentials("<ErrorResponse/>").is_none());
    }

    #[test]
    fn metadata_answers_are_read() {
        let body = serde_json::json!({ "Code": "Success", "Type": "AWS-HMAC",
            "AccessKeyId": "ASIA1", "SecretAccessKey": "s", "Token": "t",
            "Expiration": "2026-12-24T18:00:00Z" });
        assert_eq!(metadata_credentials(&body).unwrap().id, "ASIA1");
        // ECS answers without a Code.
        let mut ecs = body.clone();
        ecs.as_object_mut().unwrap().remove("Code");
        assert!(metadata_credentials(&ecs).is_some());
        let mut failed = body;
        failed["Code"] = "Failure".into();
        assert!(metadata_credentials(&failed).is_none());
    }

    #[test]
    fn the_server_role_source_follows_the_sdk_order() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert_eq!(server_source(env(&[])), ServerSource::Instance);
        assert_eq!(
            server_source(env(&[(
                "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
                "/v2/credentials/x"
            )])),
            ServerSource::Container {
                url: "http://169.254.170.2/v2/credentials/x".into(),
                token: None,
                token_file: None
            }
        );
        assert!(matches!(
            server_source(env(&[
                ("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "/x"),
                ("AWS_WEB_IDENTITY_TOKEN_FILE", "/var/run/token"),
                ("AWS_ROLE_ARN", "arn:aws:iam::123456789012:role/huxley"),
            ])),
            ServerSource::WebIdentity { .. }
        ));
        assert!(allowed_container_url(
            "http://169.254.170.23/v1/credentials"
        ));
        assert!(allowed_container_url(
            "http://[fd00:ec2::23]/v1/credentials"
        ));
        assert!(allowed_container_url("http://127.0.0.1:9000/creds"));
        assert!(!allowed_container_url("http://169.254.169.254/latest"));
        assert!(!allowed_container_url("https://example.com/creds"));
    }

    #[test]
    fn cache_keys_keep_connections_and_roles_apart() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let key = Source::AccessKey {
            id: "AKIA".into(),
            secret: "s".into(),
        };
        let role = Role {
            arn: "arn:aws:iam::123456789012:role/r".into(),
            external_id: None,
        };
        let with_id = Role {
            external_id: Some("x".into()),
            ..role.clone()
        };
        let k = |c, s: &Source, r: Option<&Role>| cache_key(c, s, r, "us-east-1");
        assert_ne!(k(a, &key, Some(&role)), k(b, &key, Some(&role)));
        assert_ne!(k(a, &key, Some(&role)), k(a, &key, Some(&with_id)));
        assert_ne!(k(a, &key, Some(&role)), k(a, &Source::Server, Some(&role)));
        assert_eq!(k(a, &Source::Server, None), k(b, &Source::Server, None));
    }
}
