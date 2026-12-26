//! AWS credentials for database steps: `DynamoDB` and RDS/Aurora IAM
//! database authentication.
//!
//! - **Keys:** the connection's user name is the access key ID and its
//!   password the secret access key, or `<secret>:<session token>` for
//!   temporary credentials (AWS secrets never hold a `:`).
//! - **Roles:** with a `role_arn` setting (and `external_id`, if the trust
//!   policy asks), the role is assumed with those keys through STS
//!   (`huxley_ai::aws::assume`, shared with Amazon Bedrock and cached the
//!   same way), through the engine's egress-checked client.
//! - **The server's own role** (`identity: server`, when the operator
//!   allows it: see [`super::identity`]) instead of keys, also to assume a
//!   `role_arn` with.
//! - **RDS IAM tokens** are `SigV4` presigned `connect` URLs for the
//!   `rds-db` service, good for 15 minutes, made fresh for every new
//!   connection and sent as the password (TLS required).

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials as SdkCredentials;
use aws_sigv4::http_request::{
    SignableBody, SignableRequest, SignatureLocation, SigningSettings, sign as sigv4,
};
use aws_sigv4::sign::v4;
use aws_smithy_runtime_api::client::identity::Identity;
use huxley_ai::aws::Credentials;
use huxley_integrations::database as db;
use serde_json::Value as Json;

use super::Target;
use crate::Engine;
use crate::walk::error;

/// How long an RDS IAM token is good for (the most RDS takes).
const TOKEN_LIFETIME: Duration = Duration::from_mins(15);

/// A setting's text, trimmed, if it's there.
fn setting<'a>(target: &'a Target, name: &str) -> Option<&'a str> {
    target.settings[name]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// The connection's own access key: its user name and password.
fn login_keys(target: &Target) -> Result<Credentials, Json> {
    let id = target.username.trim();
    let password = target.password.trim();
    if id.is_empty() || password.is_empty() {
        return Err(error(
            "connection",
            "the connection needs an access key ID (user name) and a secret access key (password)",
        ));
    }
    let (secret, token) = match password.split_once(':') {
        Some((secret, token)) if !token.trim().is_empty() => {
            (secret.to_owned(), Some(token.trim().to_owned()))
        }
        _ => (password.to_owned(), None),
    };
    Ok(Credentials {
        id: id.to_owned(),
        secret,
        token,
    })
}

/// The keys to sign with for `region`: the connection's, or its
/// `role_arn` assumed with them.
pub(crate) async fn keys(
    engine: &Engine,
    target: &Target,
    region: &str,
) -> Result<Credentials, Json> {
    let base = if target.server_identity {
        // The operator allowed it for this connection's owner (checked
        // when the target was made).
        huxley_ai::aws::server_role(&engine.egress.client, &engine.ai_aws, region)
            .await
            .map_err(|e| {
                let text = super::scrub(&e.to_string(), target);
                match &e {
                    huxley_ai::provider::AiError::Network(_) => error("connection", text),
                    _ => error("auth", text),
                }
            })?
    } else {
        login_keys(target)?
    };
    let Some(role) = setting(target, db::ROLE_ARN_SETTING) else {
        return Ok(base);
    };
    huxley_ai::aws::assume(
        &engine.egress.client,
        &engine.ai_aws,
        target.connection_id,
        region,
        &base,
        role,
        setting(target, db::EXTERNAL_ID_SETTING),
    )
    .await
    .map_err(|e| {
        let text = super::scrub(&e.to_string(), target);
        let kind = match &e {
            huxley_ai::provider::AiError::Network(_) => "connection",
            _ => "auth",
        };
        error(kind, text)
    })
}

/// The `aws-sigv4` identity for `keys`.
pub(crate) fn identity(keys: &Credentials) -> Identity {
    SdkCredentials::new(
        keys.id.clone(),
        keys.secret.clone(),
        keys.token.clone(),
        None,
        "huxley-connection",
    )
    .into()
}

/// The region an RDS or Aurora host signs for: its `region` setting, or
/// the host's (`<name>.<id>.<region>.rds.amazonaws.com`, also `.com.cn`).
pub(crate) fn rds_region(target: &Target) -> Result<String, Json> {
    if let Some(region) = setting(target, db::REGION_SETTING) {
        return Ok(region.to_owned());
    }
    let host = target.at.host.to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    labels
        .iter()
        .position(|l| *l == "rds")
        .filter(|&i| i > 0 && labels.get(i + 1) == Some(&"amazonaws"))
        .map(|i| labels[i - 1].to_owned())
        .filter(|r| r.contains('-') && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .ok_or_else(|| {
            error(
                "connection",
                "auth iam needs the AWS region: the host isn't an RDS endpoint (<name>.<id>.<region>.rds.amazonaws.com), so give the connection a region setting",
            )
        })
}

/// An RDS IAM authentication token for `user` at `host:port`: the
/// presigned `connect` URL without its scheme.
pub(crate) fn rds_token(
    host: &str,
    port: u16,
    user: &str,
    region: &str,
    keys: &Credentials,
    now: SystemTime,
) -> Result<String, String> {
    let user = uri_encode(user);
    let url = format!("https://{host}:{port}/?Action=connect&DBUser={user}");
    let identity = identity(keys);
    let mut settings = SigningSettings::default();
    settings.signature_location = SignatureLocation::QueryParams;
    settings.expires_in = Some(TOKEN_LIFETIME);
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name("rds-db")
        .time(now)
        .settings(settings)
        .build()
        .map_err(|e| e.to_string())?
        .into();
    let signable = SignableRequest::new("GET", &url, std::iter::empty(), SignableBody::Bytes(&[]))
        .map_err(|e| e.to_string())?;
    let (instructions, _) = sigv4(signable, &params)
        .map_err(|e| e.to_string())?
        .into_parts();
    let (_, query) = instructions.into_parts();
    let mut token = format!("{host}:{port}/?Action=connect&DBUser={user}");
    for (name, value) in query {
        token.push('&');
        token.push_str(name);
        token.push('=');
        token.push_str(&uri_encode(&value));
    }
    Ok(token)
}

/// Percent-encodes all but RFC 3986's unreserved characters, as `SigV4`
/// does.
fn uri_encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(token: Option<&str>) -> Credentials {
        Credentials {
            id: "AKIDEXAMPLE".into(),
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            token: token.map(str::to_owned),
        }
    }

    #[test]
    fn rds_tokens_are_presigned_connect_urls() {
        // 2024-08-27T00:00:00Z.
        let now = SystemTime::UNIX_EPOCH + Duration::from_hours(479_088);
        let token = rds_token(
            "prod.abc123.us-east-1.rds.amazonaws.com",
            5432,
            "app user",
            "us-east-1",
            &keys(None),
            now,
        )
        .unwrap();
        assert!(
            token.starts_with(
                "prod.abc123.us-east-1.rds.amazonaws.com:5432/?Action=connect&DBUser=app%20user&X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIDEXAMPLE%2F20240827%2Fus-east-1%2Frds-db%2Faws4_request&X-Amz-Date=20240827T000000Z&X-Amz-Expires=900&X-Amz-SignedHeaders=host&X-Amz-Signature="
            ),
            "{token}"
        );
        // Checked against an independent SigV4 implementation.
        assert!(
            token.ends_with(
                "X-Amz-Signature=aeca8757a5b1172b9c250513d0a257bf438cc23a4590c578995f2f05b37430d3"
            ),
            "{token}"
        );
        let with_session = rds_token(
            "db.example.internal",
            3306,
            "app",
            "eu-west-1",
            &keys(Some("tok/en=")),
            now,
        )
        .unwrap();
        assert!(
            with_session.contains("&X-Amz-Security-Token=tok%2Fen%3D"),
            "{with_session}"
        );
    }
}
