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
//! A provider that accepts client ID metadata documents (MCP 2025-11-25)
//! needs no registration: Huxley's client ID is the URL of its own client
//! metadata. Such a connection keeps a row too (`kind` =
//! `metadata_document`), so sign-in and token refresh find the client ID
//! the same way.
//!
//! The HTTP side (registering, and deleting a client again with RFC 7592)
//! is in the engine; this module never talks to the network.

use huxley_crypto::{Binding, Crypto};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::connections::{ConnectionError, ConnectionResult};

const PURPOSE: &str = "connection_client_registrations";

/// What kind of client a connection uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClientKind {
    /// Registered with the provider (RFC 7591).
    #[default]
    Dynamic,
    /// Huxley's client ID metadata document: `client_id` and
    /// `registration_url` are both its URL, and there's no secret.
    MetadataDocument,
}

impl ClientKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Dynamic => "dynamic",
            Self::MetadataDocument => "metadata_document",
        }
    }
}

/// A registered client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub kind: ClientKind,
    /// Where it was registered; for a metadata document, its URL.
    pub registration_url: String,
    pub redirect_uri: String,
    pub client_id: String,
    /// None for a public client (`token_endpoint_auth_method: none`).
    pub client_secret: Option<String>,
    /// Lets Huxley read, change or delete the registration later (RFC
    /// 7592), at `registration_client_uri`.
    pub registration_access_token: Option<String>,
    pub registration_client_uri: Option<String>,
    /// When the secret stops working, if the provider said.
    pub expires_at: Option<OffsetDateTime>,
}

impl Registration {
    /// Whether it can still be used for a sign-in through `redirect_uri`
    /// at `registration_url`.
    pub fn is_current(&self, registration_url: &str, redirect_uri: &str) -> bool {
        self.kind == ClientKind::Dynamic
            && self.registration_url == registration_url
            && self.redirect_uri == redirect_uri
            && self
                .expires_at
                .is_none_or(|at| at > OffsetDateTime::now_utc() + time::Duration::minutes(5))
    }
}

impl Registration {
    /// Whether it's the client to use for a scheme with this registration
    /// URL that does (or doesn't) accept a client ID metadata document.
    pub fn fits(&self, registration_url: Option<&str>, metadata_document: bool) -> bool {
        match self.kind {
            ClientKind::Dynamic => registration_url == Some(self.registration_url.as_str()),
            ClientKind::MetadataDocument => metadata_document,
        }
    }

    /// Whether the provider can be asked to delete it (RFC 7592): a
    /// registered client with a management URI and access token.
    pub fn can_be_deleted(&self) -> bool {
        self.kind == ClientKind::Dynamic
            && self.registration_client_uri.is_some()
            && self.registration_access_token.is_some()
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
        Option<String>,
        String,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT registration_url, redirect_uri, client_id, secrets_sealed, expires_at, \
                registration_client_uri, kind \
           FROM connection_client_registrations WHERE connection_id = $1",
    )
    .bind(connection_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((registration_url, redirect_uri, client_id, sealed, expires_at, client_uri, kind)) =
        row
    else {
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
        kind: if kind == "metadata_document" {
            ClientKind::MetadataDocument
        } else {
            ClientKind::Dynamic
        },
        registration_url,
        redirect_uri,
        client_id,
        client_secret: secrets.client_secret,
        registration_access_token: secrets.registration_access_token,
        registration_client_uri: client_uri,
        expires_at,
    }))
}

/// The client ID Huxley has for a connection, if it fits the scheme (see
/// [`Registration::fits`]); no decryption, for the authorization URL.
pub async fn client_id(
    conn: &mut PgConnection,
    connection_id: Uuid,
    registration_url: Option<&str>,
    metadata_document: bool,
) -> sqlx::Result<Option<String>> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT client_id, registration_url, kind FROM connection_client_registrations \
          WHERE connection_id = $1",
    )
    .bind(connection_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.and_then(|(client_id, at, kind)| {
        let fits = if kind == "metadata_document" {
            metadata_document
        } else {
            registration_url == Some(at.as_str())
        };
        fits.then_some(client_id)
    }))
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
                 expires_at, registered_at, registration_client_uri, kind) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now(), $8, $9) \
         ON CONFLICT (connection_id) DO UPDATE SET registration_url = EXCLUDED.registration_url, \
             redirect_uri = EXCLUDED.redirect_uri, client_id = EXCLUDED.client_id, \
             secrets_sealed = EXCLUDED.secrets_sealed, expires_at = EXCLUDED.expires_at, \
             registered_at = EXCLUDED.registered_at, \
             registration_client_uri = EXCLUDED.registration_client_uri, kind = EXCLUDED.kind",
    )
    .bind(connection_id)
    .bind(org_id)
    .bind(&registration.registration_url)
    .bind(&registration.redirect_uri)
    .bind(&registration.client_id)
    .bind(sealed)
    .bind(registration.expires_at)
    .bind(&registration.registration_client_uri)
    .bind(registration.kind.as_str())
    .execute(conn)
    .await?;
    Ok(())
}

/// Where Huxley serves its client ID metadata document, under its public
/// address (`auth.public_url`). The document's URL is Huxley's client ID
/// at providers that accept such documents.
pub const METADATA_DOCUMENT_PATH: &str = "/api/v1/connections/oauth-client";

/// The URL of Huxley's client ID metadata document, if it can be one: the
/// provider fetches it, so Huxley's public address must be `https`.
pub fn metadata_document_url(public_url: &str) -> Option<String> {
    let url = Url::parse(public_url.trim()).ok()?;
    (url.scheme() == "https" && url.host().is_some()).then(|| {
        format!(
            "{}{METADATA_DOCUMENT_PATH}",
            public_url.trim().trim_end_matches('/')
        )
    })
}

/// Huxley's client ID metadata document (MCP 2025-11-25,
/// draft-ietf-oauth-client-id-metadata-document): a public client (PKCE,
/// no secret) whose `client_id` is the document's own URL, sending people
/// back to `redirect_uri`.
pub fn metadata_document(document_url: &str, redirect_uri: &str) -> serde_json::Value {
    serde_json::json!({
        "client_id": document_url,
        "client_name": "Huxley",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "software_id": "huxley",
        "software_version": env!("CARGO_PKG_VERSION"),
    })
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
    fn the_metadata_document_needs_an_https_address() {
        assert_eq!(
            metadata_document_url("https://huxley.example.com/").as_deref(),
            Some("https://huxley.example.com/api/v1/connections/oauth-client")
        );
        assert_eq!(metadata_document_url("http://localhost:5173"), None);
        assert_eq!(metadata_document_url("not a url"), None);
        let doc = metadata_document(
            "https://h/api/v1/connections/oauth-client",
            "https://h/integrations/oauth/callback",
        );
        assert_eq!(
            doc["client_id"],
            "https://h/api/v1/connections/oauth-client"
        );
        assert_eq!(doc["token_endpoint_auth_method"], "none");
        assert_eq!(
            doc["redirect_uris"],
            serde_json::json!(["https://h/integrations/oauth/callback"])
        );
    }

    #[test]
    fn registrations_go_stale() {
        let r = Registration {
            kind: ClientKind::Dynamic,
            registration_client_uri: None,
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

    #[test]
    fn clients_fit_the_scheme_they_were_made_for() {
        let dynamic = Registration {
            kind: ClientKind::Dynamic,
            registration_url: "https://a/register".into(),
            redirect_uri: "https://h/cb".into(),
            client_id: "c".into(),
            client_secret: None,
            registration_access_token: Some("rat".into()),
            registration_client_uri: Some("https://a/register/c".into()),
            expires_at: None,
        };
        assert!(dynamic.fits(Some("https://a/register"), false));
        assert!(dynamic.fits(Some("https://a/register"), true));
        assert!(!dynamic.fits(Some("https://b/register"), false));
        assert!(!dynamic.fits(None, true));
        assert!(dynamic.can_be_deleted());
        let document = Registration {
            kind: ClientKind::MetadataDocument,
            registration_url: "https://h/client.json".into(),
            client_id: "https://h/client.json".into(),
            registration_access_token: None,
            registration_client_uri: None,
            ..dynamic.clone()
        };
        assert!(document.fits(None, true));
        assert!(!document.fits(Some("https://a/register"), false));
        assert!(!document.can_be_deleted());
        assert!(!document.is_current("https://h/client.json", "https://h/cb"));
        let unmanaged = Registration {
            registration_client_uri: None,
            ..dynamic
        };
        assert!(!unmanaged.can_be_deleted());
    }
}
