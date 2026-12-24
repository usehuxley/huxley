//! OAuth clients Huxley registered for itself (dynamic client
//! registration, RFC 7591; ADR-141).
//!
//! A connection whose auth scheme has a registration URL and no client ID
//! of its own registers a client the first time someone signs it in. The
//! client is the connection's alone: another connection, even to the same
//! server or in the same organization, registers its own. The client ID is
//! kept in plain text (it's sent in the browser's authorization URL); its
//! secret and registration access token are sealed with the
//! organization's key, like the connection's other secrets.
//!
//! The HTTP side (the registration request through the egress policy) is
//! in the engine; this module never talks to the network.

use huxley_crypto::{Binding, Crypto};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::connections::{ConnectionError, ConnectionResult};

const PURPOSE: &str = "connection_client_registrations";

/// A registered client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub registration_url: String,
    pub redirect_uri: String,
    pub client_id: String,
    /// None for a public client (`token_endpoint_auth_method: none`).
    pub client_secret: Option<String>,
    /// Lets Huxley read or change the registration later (RFC 7592).
    pub registration_access_token: Option<String>,
    /// When the secret stops working, if the provider said.
    pub expires_at: Option<OffsetDateTime>,
}

impl Registration {
    /// Whether it can still be used for a sign-in through `redirect_uri`
    /// at `registration_url`.
    pub fn is_current(&self, registration_url: &str, redirect_uri: &str) -> bool {
        self.registration_url == registration_url
            && self.redirect_uri == redirect_uri
            && self
                .expires_at
                .is_none_or(|at| at > OffsetDateTime::now_utc() + time::Duration::minutes(5))
    }
}

#[derive(Serialize, Deserialize)]
struct Sealed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registration_access_token: Option<String>,
}

fn binding(connection_id: Uuid) -> Binding<'static> {
    Binding {
        purpose: PURPOSE,
        record: connection_id,
    }
}

/// The client registered for a connection, if any.
pub async fn get(
    conn: &mut PgConnection,
    crypto: &Crypto,
    connection_id: Uuid,
) -> ConnectionResult<Option<Registration>> {
    type Row = (
        String,
        String,
        String,
        Option<Vec<u8>>,
        Option<OffsetDateTime>,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT registration_url, redirect_uri, client_id, secrets_sealed, expires_at \
           FROM connection_client_registrations WHERE connection_id = $1",
    )
    .bind(connection_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((registration_url, redirect_uri, client_id, sealed, expires_at)) = row else {
        return Ok(None);
    };
    let secrets = match sealed {
        Some(sealed) => {
            let plain = Zeroizing::new(crypto.decrypt(binding(connection_id), &sealed).await?);
            serde_json::from_slice::<Sealed>(&plain)
                .map_err(|e| ConnectionError::Db(sqlx::Error::Decode(Box::new(e))))?
        }
        None => Sealed {
            client_secret: None,
            registration_access_token: None,
        },
    };
    Ok(Some(Registration {
        registration_url,
        redirect_uri,
        client_id,
        client_secret: secrets.client_secret,
        registration_access_token: secrets.registration_access_token,
        expires_at,
    }))
}

/// The registered client's ID, if it was registered at `registration_url`
/// (no decryption: for the authorization URL).
pub async fn client_id(
    conn: &mut PgConnection,
    connection_id: Uuid,
    registration_url: &str,
) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT client_id FROM connection_client_registrations \
          WHERE connection_id = $1 AND registration_url = $2",
    )
    .bind(connection_id)
    .bind(registration_url)
    .fetch_optional(conn)
    .await
}

/// Keeps a newly registered client, replacing an earlier one.
pub async fn store(
    conn: &mut PgConnection,
    crypto: &Crypto,
    connection_id: Uuid,
    org_id: Uuid,
    registration: &Registration,
) -> ConnectionResult<()> {
    let secrets = Sealed {
        client_secret: registration.client_secret.clone(),
        registration_access_token: registration.registration_access_token.clone(),
    };
    let sealed = if secrets.client_secret.is_none() && secrets.registration_access_token.is_none() {
        None
    } else {
        let plain = Zeroizing::new(serde_json::to_vec(&secrets).expect("strings serialize"));
        Some(
            crypto
                .encrypt(org_id, binding(connection_id), &plain)
                .await?,
        )
    };
    sqlx::query(
        "INSERT INTO connection_client_registrations \
                (connection_id, org_id, registration_url, redirect_uri, client_id, secrets_sealed, \
                 expires_at, registered_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now()) \
         ON CONFLICT (connection_id) DO UPDATE SET registration_url = EXCLUDED.registration_url, \
             redirect_uri = EXCLUDED.redirect_uri, client_id = EXCLUDED.client_id, \
             secrets_sealed = EXCLUDED.secrets_sealed, expires_at = EXCLUDED.expires_at, \
             registered_at = EXCLUDED.registered_at",
    )
    .bind(connection_id)
    .bind(org_id)
    .bind(&registration.registration_url)
    .bind(&registration.redirect_uri)
    .bind(&registration.client_id)
    .bind(sealed)
    .bind(registration.expires_at)
    .execute(conn)
    .await?;
    Ok(())
}

/// Whether a URL may be used for OAuth metadata and endpoints Huxley
/// found or was told about: `https`, or `http` to a loopback address
/// (local development and tests; the egress policy still decides whether
/// loopback can be reached at all).
pub fn is_secure_url(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    match url.scheme() {
        "https" => url.host().is_some(),
        "http" => match url.host() {
            Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_loopback_urls_are_secure() {
        for ok in [
            "https://auth.example.com/register",
            "http://localhost:8080/register",
            "http://127.0.0.1/x",
            "http://[::1]:9/x",
        ] {
            assert!(is_secure_url(ok), "{ok}");
        }
        for bad in [
            "http://auth.example.com/register",
            "http://10.0.0.1/x",
            "ftp://auth.example.com",
            "javascript:alert(1)",
            "not a url",
        ] {
            assert!(!is_secure_url(bad), "{bad}");
        }
    }

    #[test]
    fn registrations_go_stale() {
        let r = Registration {
            registration_url: "https://a/register".into(),
            redirect_uri: "https://h/cb".into(),
            client_id: "c".into(),
            client_secret: None,
            registration_access_token: None,
            expires_at: None,
        };
        assert!(r.is_current("https://a/register", "https://h/cb"));
        assert!(!r.is_current("https://b/register", "https://h/cb"));
        assert!(!r.is_current("https://a/register", "https://other/cb"));
        let expired = Registration {
            expires_at: Some(OffsetDateTime::now_utc() - time::Duration::hours(1)),
            ..r
        };
        assert!(!expired.is_current("https://a/register", "https://h/cb"));
    }
}
