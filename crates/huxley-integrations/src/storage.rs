//! Storage buckets and blobs as integrations (ADR-142).
//!
//! An S3 (or S3-compatible) endpoint or an Azure storage account is
//! registered with a small document instead of an OpenAPI spec:
//!
//! ```yaml
//! storage:
//!   provider: s3                # s3 or azure_blob
//!   title: Client Backups
//!   url: https://s3.eu-central-1.wasabisys.com   # S3: default AWS for the region
//!   region: eu-central-1        # S3: the region requests are signed for
//!   path_style: true            # S3: the bucket in the path (default with a url)
//!   account: contoso            # Azure: the storage account
//!   bucket: acme-backups        # optional: the default bucket or container
//! ```
//!
//! It becomes a [`Definition`] with `source_format: storage`, the endpoint
//! as its one server, the provider's auth schemes (its connections hold
//! the keys), no actions, and [`Definition::storage`] saying how to talk
//! to it. The engine's `storage.*` steps call it.

use huxley_hwf::{Diagnostic, Step, Workflow};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::connections::ConnectionStatus;
use crate::{Definition, ImportError, Imported};

/// The `source_format` of a storage integration's versions.
pub const SOURCE_FORMAT: &str = "storage";

/// S3's auth scheme: an access key ID (`username`) and secret access key
/// (`password`), used to sign requests.
pub const S3_KEYS: &str = "keys";
/// Azure's account key auth scheme (`key`).
pub const AZURE_SHARED_KEY: &str = "shared_key";
/// Azure's SAS token auth scheme (`token`).
pub const AZURE_SAS: &str = "sas";
/// Azure's Entra ID (OAuth 2.0 client credentials) auth scheme.
pub const AZURE_ENTRA: &str = "entra";

/// Which API a storage integration speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = StorageProviderKind)]
pub enum Provider {
    /// Amazon S3 and services that speak its API (`MinIO`, Wasabi, R2,
    /// Backblaze B2, `DigitalOcean` Spaces, …).
    S3,
    /// Azure Storage blobs.
    AzureBlob,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::S3, Self::AzureBlob];

    pub const fn label(self) -> &'static str {
        match self {
            Self::S3 => "Amazon S3",
            Self::AzureBlob => "Azure Blob Storage",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::S3 => "s3",
            Self::AzureBlob => "azure-blob",
        }
    }

    /// What it calls a bucket.
    pub const fn bucket_word(self) -> &'static str {
        match self {
            Self::S3 => "bucket",
            Self::AzureBlob => "container",
        }
    }
}

/// How to talk to a storage integration (`Definition::storage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = StorageProfile)]
pub struct Profile {
    pub provider: Provider,
    /// S3: the region requests are signed for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// S3: put the bucket in the path (`https://host/bucket/key`) rather
    /// than the host name (`https://bucket.host/key`).
    #[serde(default)]
    pub path_style: bool,
    /// Azure: the storage account's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The bucket (container) steps use when they don't name one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
}

/// Whether a definition is a storage integration's.
pub fn is_storage(definition: &Definition) -> bool {
    definition.source_format == SOURCE_FORMAT && definition.storage.is_some()
}

/// Whether a parsed document is a storage document.
pub(crate) fn is_document(doc: &Json) -> bool {
    doc.get("storage").is_some_and(Json::is_object) && doc.get("openapi").is_none()
}

fn bad(message: impl Into<String>) -> ImportError {
    ImportError::NotStorage(message.into())
}

fn text(value: &Json) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// Whether `region` can be an S3 signing region (`us-east-1`, R2's
/// `auto`, a `MinIO` site's own name).
pub fn valid_region(region: &str) -> bool {
    !region.is_empty()
        && region.len() <= 64
        && region
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Whether `name` can be an Azure storage account (3–24 lowercase letters
/// and digits; Azurite's `devstoreaccount1` fits).
pub fn valid_account(name: &str) -> bool {
    (3..=24).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// Whether `name` can be a bucket or container name. Lenient (services
/// differ): 1–255 characters, no slashes, spaces or control characters.
pub fn valid_bucket(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name
            .chars()
            .any(|c| c == '/' || c.is_whitespace() || c.is_control())
}

/// The account an Azure blob URL's host names: `<account>.blob.core.…`.
pub fn azure_account(url: &url::Url) -> Option<String> {
    let host = url.host_str()?;
    let (account, rest) = host.split_once('.')?;
    (rest.starts_with("blob.core.") || rest.starts_with("blob.storage."))
        .then(|| account.to_owned())
        .filter(|a| valid_account(a))
}

/// AWS's S3 endpoint for a region.
pub fn s3_url(region: &str) -> String {
    format!("https://s3.{region}.amazonaws.com")
}

/// The auth schemes a provider's connections choose from, as `OpenAPI`
/// writes them.
fn security_schemes(provider: Provider) -> Json {
    match provider {
        Provider::S3 => json!({
            S3_KEYS: { "type": "http", "scheme": "basic",
                       "description": "Access key ID and secret access key" },
        }),
        Provider::AzureBlob => json!({
            AZURE_SHARED_KEY: { "type": "apiKey", "in": "header", "name": "x-ms-account-key",
                                "description": "The storage account's access key (Shared Key)" },
            AZURE_SAS: { "type": "http", "scheme": "bearer",
                         "description": "A SAS token (the query string, sv=…&sig=…)" },
            AZURE_ENTRA: { "type": "oauth2",
                           "description": "An Entra ID app registration (client credentials) with a Storage Blob Data role",
                           "flows": { "clientCredentials": {
                               "tokenUrl": "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token",
                               "scopes": { "https://storage.azure.com/.default": "The app's role assignments on the account" } } } },
        }),
    }
}

/// Imports a storage document.
#[allow(clippy::too_many_lines)] // one branch per provider
pub(crate) fn import(doc: &Json) -> Result<Imported, ImportError> {
    let storage = &doc["storage"];
    let provider: Provider = serde_json::from_value(storage["provider"].clone())
        .map_err(|_| bad("storage.provider is s3 or azure_blob"))?;
    let url = text(&storage["url"]);
    let parsed = url
        .as_deref()
        .map(|u| url::Url::parse(u).map_err(|_| bad(format!("{u:?} isn't a URL"))))
        .transpose()?;
    if let Some(parsed) = &parsed
        && (!matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none())
    {
        return Err(bad("storage.url must be an http or https URL"));
    }
    if parsed
        .as_ref()
        .is_some_and(|p| p.query().is_some() || p.fragment().is_some())
    {
        return Err(bad(
            "storage.url can't have a query (put a SAS token in a connection)",
        ));
    }
    let bucket = text(&storage["bucket"]);
    if let Some(b) = &bucket
        && !valid_bucket(b)
    {
        return Err(bad(format!("{b:?} isn't a bucket or container name")));
    }
    let path_style = match &storage["path_style"] {
        Json::Null => None,
        Json::Bool(b) => Some(*b),
        _ => return Err(bad("storage.path_style is true or false")),
    };
    let (url, profile) = match provider {
        Provider::S3 => {
            if !storage["account"].is_null() {
                return Err(bad("S3 has no storage.account (that's for Azure)"));
            }
            let region = text(&storage["region"]);
            if let Some(r) = &region
                && !valid_region(r)
            {
                return Err(bad(format!("{r:?} isn't a region")));
            }
            let (url, region, default_path_style) = if let Some(url) = url {
                (url, region.unwrap_or_else(|| "us-east-1".into()), true)
            } else {
                let region = region.ok_or_else(|| {
                    bad("S3 needs storage.region (e.g. us-east-1), or storage.url for another service")
                })?;
                (s3_url(&region), region, false)
            };
            (
                url,
                Profile {
                    provider,
                    region: Some(region),
                    path_style: path_style.unwrap_or(default_path_style),
                    account: None,
                    bucket,
                },
            )
        }
        Provider::AzureBlob => {
            if !storage["region"].is_null() || path_style.is_some() {
                return Err(bad(
                    "Azure has no storage.region or storage.path_style (those are for S3)",
                ));
            }
            let account = text(&storage["account"])
                .or_else(|| parsed.as_ref().and_then(azure_account))
                .ok_or_else(|| {
                    bad("Azure needs storage.account, or a storage.url that names it")
                })?;
            if !valid_account(&account) {
                return Err(bad(format!(
                    "{account:?} isn't a storage account name (3 to 24 lowercase letters and digits)"
                )));
            }
            let url = url.unwrap_or_else(|| format!("https://{account}.blob.core.windows.net"));
            (
                url,
                Profile {
                    provider,
                    region: None,
                    path_style: false,
                    account: Some(account),
                    bucket,
                },
            )
        }
    };
    let title = text(&storage["title"]).unwrap_or_else(|| provider.label().to_owned());
    let mut server = json!({ "url": url.trim_end_matches('/') });
    if provider == Provider::AzureBlob {
        // Entra ID connections name their tenant (the token URL's).
        server["variables"] = json!({ "tenant": { "default": "",
            "description": "Entra ID only: the directory (tenant) ID or a verified domain" } });
    }
    // Through the OpenAPI importer, for its server and auth handling.
    let openapi = json!({
        "openapi": "3.1.0",
        "info": {
            "title": title,
            "version": storage["version"].as_str().unwrap_or("1"),
            "description": storage["description"],
        },
        "servers": [server],
        "components": { "securitySchemes": security_schemes(provider) },
        "paths": {},
    });
    let mut imported = crate::import::import_value(openapi)?;
    imported.definition.source_format = SOURCE_FORMAT.into();
    imported.definition.actions.clear();
    imported.definition.storage = Some(profile);
    Ok(imported)
}

/// What Add Storage asks for.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = StorageDocument)]
pub struct DocumentInput {
    pub provider: Provider,
    /// Default: the provider's name.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// S3: the endpoint (default: AWS for the region). Azure: the blob
    /// endpoint (default `https://<account>.blob.core.windows.net`).
    #[serde(default)]
    pub url: Option<String>,
    /// S3: the signing region (required without `url`).
    #[serde(default)]
    pub region: Option<String>,
    /// S3: the bucket in the path (default: on with `url`, off for AWS).
    #[serde(default)]
    pub path_style: Option<bool>,
    /// Azure: the storage account (required unless `url` names it).
    #[serde(default)]
    pub account: Option<String>,
    /// The default bucket or container.
    #[serde(default)]
    pub bucket: Option<String>,
}

/// The document for a new storage integration.
pub fn document(input: &DocumentInput) -> Json {
    let mut storage = json!({ "provider": input.provider });
    let mut put = |field: &str, value: Option<&String>| {
        if let Some(v) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) {
            storage[field] = json!(v);
        }
    };
    put("title", input.title.as_ref());
    put("description", input.description.as_ref());
    put("url", input.url.as_ref());
    put("region", input.region.as_ref());
    put("account", input.account.as_ref());
    put("bucket", input.bucket.as_ref());
    if let Some(path_style) = input.path_style
        && input.provider == Provider::S3
    {
        storage["path_style"] = json!(path_style);
    }
    json!({ "storage": storage })
}

/// A connection's settings and secrets for the first connection Add
/// Storage makes: S3 keys, or an Azure account key or SAS token.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[schema(as = StorageCredentials)]
pub enum Credentials {
    /// S3: an access key ID and secret access key.
    #[serde(rename_all = "camelCase")]
    Keys {
        access_key_id: String,
        secret_access_key: String,
    },
    /// Azure: the account's access key.
    #[serde(rename_all = "camelCase")]
    SharedKey { account_key: String },
    /// Azure: a SAS token.
    Sas { token: String },
}

/// A connection's auth scheme, settings and secrets.
pub type Fields = (
    &'static str,
    serde_json::Map<String, Json>,
    std::collections::BTreeMap<String, String>,
);

impl Credentials {
    /// The auth scheme, settings and secrets, if they fit `provider`.
    pub fn fields(&self, provider: Provider) -> Result<Fields, &'static str> {
        let mut settings = serde_json::Map::new();
        let mut secrets = std::collections::BTreeMap::new();
        let nonempty = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
        let scheme = match (self, provider) {
            (
                Self::Keys {
                    access_key_id,
                    secret_access_key,
                },
                Provider::S3,
            ) => {
                let (Some(id), Some(secret)) =
                    (nonempty(access_key_id), nonempty(secret_access_key))
                else {
                    return Err("an access key ID and secret access key");
                };
                settings.insert("username".into(), json!(id));
                secrets.insert("password".into(), secret);
                S3_KEYS
            }
            (Self::SharedKey { account_key }, Provider::AzureBlob) => {
                let key = nonempty(account_key).ok_or("the account key")?;
                secrets.insert("key".into(), key);
                AZURE_SHARED_KEY
            }
            (Self::Sas { token }, Provider::AzureBlob) => {
                let token = nonempty(token).ok_or("the SAS token")?;
                secrets.insert("token".into(), token.trim_start_matches('?').to_owned());
                AZURE_SAS
            }
            _ => return Err("credentials of the provider's kind"),
        };
        Ok((scheme, settings, secrets))
    }
}

/// A storage integration some organization can use: for pickers.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StorageOption {
    pub id: Uuid,
    pub org_id: Uuid,
    /// What a step's `storage` says.
    pub key: String,
    pub name: String,
    pub profile: Profile,
    /// The connections the organization can use: its own, then shared
    /// ones above it. The first is what a step without `connection` uses.
    pub connections: Vec<StorageConnectionOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct StorageConnectionOption {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub org_id: Uuid,
    pub shared: bool,
    pub status: ConnectionStatus,
    pub auth_scheme: Option<String>,
}

/// A storage integration row: id, owner, key, name, definition.
type StorageRow = (Uuid, Uuid, String, String, Json);

/// The storage integrations `org_id` can use: the nearest integration
/// with each key, at or above it, when it's a storage integration.
pub async fn available(conn: &mut PgConnection, org_id: Uuid) -> sqlx::Result<Vec<StorageOption>> {
    let rows: Vec<StorageRow> = sqlx::query_as(
        "SELECT id, org_id, key, name, definition FROM ( \
           SELECT DISTINCT ON (i.key) i.id, i.org_id, i.key, i.name, \
                  v.source_format, v.definition \
             FROM integrations i \
             JOIN organizations o ON o.id = i.org_id \
             JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
            WHERE o.path @> (SELECT path FROM organizations WHERE id = $1) \
            ORDER BY i.key, nlevel(o.path) DESC) nearest \
          WHERE source_format = $2 ORDER BY lower(name), key",
    )
    .bind(org_id)
    .bind(SOURCE_FORMAT)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::new();
    for (id, owner, key, name, definition) in rows {
        let Ok(profile) = serde_json::from_value::<Profile>(definition["storage"].clone()) else {
            continue;
        };
        let connections: Vec<StorageConnectionOption> = sqlx::query_as(
            "SELECT c.id, c.key, c.name, c.org_id, c.shared, c.status, c.auth_scheme \
               FROM connections c JOIN organizations o ON o.id = c.org_id \
              WHERE c.integration_id = $1 \
                AND (c.org_id = $2 OR (c.shared AND \
                     o.path @> (SELECT path FROM organizations WHERE id = $2))) \
              ORDER BY nlevel(o.path) DESC, c.id",
        )
        .bind(id)
        .bind(org_id)
        .fetch_all(&mut *conn)
        .await?;
        out.push(StorageOption {
            id,
            org_id: owner,
            key,
            name,
            profile,
            connections,
        });
    }
    Ok(out)
}

/// Every storage step's path and the integration it names.
pub fn step_uses(workflow: &Workflow) -> Vec<(String, String)> {
    fn visit(path: &str, steps: &[Step], out: &mut Vec<(String, String)>) {
        for (i, step) in steps.iter().enumerate() {
            let here = format!("{path}[{i}]");
            if let Some((storage, _)) = step.storage_target() {
                out.push((here.clone(), storage.to_owned()));
            }
            for (label, block) in step.blocks() {
                visit(&format!("{here}.{label}"), block, out);
            }
        }
    }
    let mut out = Vec::new();
    for (key, steps) in workflow.spec.blocks() {
        visit(&format!("spec.{key}"), steps, &mut out);
    }
    out
}

/// Problems with a workflow's storage steps as seen from `org_id`: an
/// integration they name that doesn't exist here or above, or isn't a
/// storage integration.
pub async fn check_steps(
    conn: &mut PgConnection,
    org_id: Uuid,
    workflow: &Workflow,
) -> sqlx::Result<Vec<Diagnostic>> {
    let mut problems = Vec::new();
    let mut cache = std::collections::BTreeMap::<String, Option<String>>::new();
    for (path, storage) in step_uses(workflow) {
        if !cache.contains_key(&storage) {
            let format: Option<String> = sqlx::query_scalar(
                "SELECT v.source_format FROM integrations i \
                   JOIN organizations o ON o.id = i.org_id \
                   JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
                  WHERE i.key = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
                  ORDER BY nlevel(o.path) DESC LIMIT 1",
            )
            .bind(&storage)
            .bind(org_id)
            .fetch_optional(&mut *conn)
            .await?;
            cache.insert(storage.clone(), format);
        }
        let path = format!("{path}.storage");
        match cache[&storage].as_deref() {
            None => problems.push(Diagnostic {
                path,
                message: format!(
                    "there is no storage integration {storage:?} in this organization or above"
                ),
            }),
            Some(SOURCE_FORMAT) => {}
            Some(_) => problems.push(Diagnostic {
                path,
                message: format!("the integration {storage:?} isn't a storage integration"),
            }),
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AuthKind;

    fn imported(doc: &Json) -> Result<Imported, ImportError> {
        crate::import_value(doc.clone())
    }

    #[test]
    fn s3_documents_default_to_aws_for_the_region() {
        let d = imported(
            &json!({ "storage": { "provider": "s3", "region": "eu-west-2",
            "bucket": "acme" } }),
        )
        .unwrap()
        .definition;
        assert!(is_storage(&d));
        assert_eq!(d.title, "Amazon S3");
        assert_eq!(d.servers[0].url, "https://s3.eu-west-2.amazonaws.com");
        assert_eq!(d.actions.len(), 0);
        assert_eq!(d.auth_schemes.len(), 1);
        assert_eq!(d.auth_schemes[0].key, S3_KEYS);
        assert!(matches!(d.auth_schemes[0].kind, AuthKind::Basic));
        let p = d.storage.unwrap();
        assert_eq!(p.region.as_deref(), Some("eu-west-2"));
        assert!(!p.path_style);
        assert_eq!(p.bucket.as_deref(), Some("acme"));
        let e = imported(&json!({ "storage": { "provider": "s3" } })).unwrap_err();
        assert!(e.to_string().contains("storage.region"), "{e}");
    }

    #[test]
    fn s3_compatible_endpoints_use_path_style() {
        let d = imported(&json!({ "storage": { "provider": "s3",
            "url": "http://minio.lan:9000/", "title": "MinIO" } }))
        .unwrap()
        .definition;
        assert_eq!(d.servers[0].url, "http://minio.lan:9000");
        assert_eq!(d.title, "MinIO");
        let p = d.storage.unwrap();
        assert_eq!(p.region.as_deref(), Some("us-east-1"));
        assert!(p.path_style);
        let d = imported(&json!({ "storage": { "provider": "s3", "region": "auto",
            "url": "https://abc.r2.cloudflarestorage.com", "path_style": false } }))
        .unwrap()
        .definition;
        let p = d.storage.unwrap();
        assert_eq!(p.region.as_deref(), Some("auto"));
        assert!(!p.path_style);
        for bad in [
            json!({ "storage": { "provider": "s3", "url": "ftp://x" } }),
            json!({ "storage": { "provider": "s3", "url": "https://x?sig=1" } }),
            json!({ "storage": { "provider": "s3", "region": "Mars Base" } }),
            json!({ "storage": { "provider": "s3", "region": "us-east-1", "account": "a" } }),
            json!({ "storage": { "provider": "s3", "region": "us-east-1", "bucket": "a/b" } }),
            json!({ "storage": { "provider": "s3", "region": "us-east-1", "path_style": "yes" } }),
            json!({ "storage": { "provider": "gcs" } }),
        ] {
            assert!(imported(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn azure_documents_name_the_account() {
        let d = imported(&json!({ "storage": { "provider": "azure_blob",
            "account": "contoso" } }))
        .unwrap()
        .definition;
        assert_eq!(d.servers[0].url, "https://contoso.blob.core.windows.net");
        assert_eq!(d.servers[0].variables[0].name, "tenant");
        let keys: Vec<&str> = d.auth_schemes.iter().map(|s| s.key.as_str()).collect();
        assert!(keys.contains(&AZURE_SHARED_KEY) && keys.contains(&AZURE_SAS));
        assert!(d.auth_schemes.iter().any(|s| matches!(
            &s.kind,
            AuthKind::OAuth2ClientCredentials { token_url, .. } if token_url.contains("{tenant}")
        )));
        assert_eq!(d.storage.unwrap().account.as_deref(), Some("contoso"));
        // From the URL, sovereign clouds too; Azurite names it.
        let d = imported(&json!({ "storage": { "provider": "azure_blob",
            "url": "https://fabrikam.blob.core.usgovcloudapi.net" } }))
        .unwrap()
        .definition;
        assert_eq!(d.storage.unwrap().account.as_deref(), Some("fabrikam"));
        let d = imported(&json!({ "storage": { "provider": "azure_blob",
            "url": "http://127.0.0.1:10000/devstoreaccount1", "account": "devstoreaccount1" } }))
        .unwrap()
        .definition;
        assert_eq!(d.servers[0].url, "http://127.0.0.1:10000/devstoreaccount1");
        for bad in [
            json!({ "storage": { "provider": "azure_blob" } }),
            json!({ "storage": { "provider": "azure_blob", "url": "http://127.0.0.1:10000/x" } }),
            json!({ "storage": { "provider": "azure_blob", "account": "Not_Valid" } }),
            json!({ "storage": { "provider": "azure_blob", "account": "abc", "region": "x" } }),
            json!({ "storage": { "provider": "azure_blob", "account": "abc", "path_style": true } }),
        ] {
            assert!(imported(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn add_storage_writes_a_document_that_imports() {
        let doc = document(&DocumentInput {
            provider: Provider::S3,
            title: Some(" Wasabi ".into()),
            description: None,
            url: Some("https://s3.wasabisys.com".into()),
            region: Some(String::new()),
            path_style: Some(true),
            account: None,
            bucket: Some("acme".into()),
        });
        assert_eq!(doc["storage"]["title"], "Wasabi");
        assert!(doc["storage"].get("region").is_none());
        let d = imported(&doc).unwrap().definition;
        assert_eq!(d.storage.unwrap().bucket.as_deref(), Some("acme"));
    }

    #[test]
    fn credentials_fit_their_provider() {
        let (scheme, settings, secrets) = Credentials::Keys {
            access_key_id: " AKIA1 ".into(),
            secret_access_key: "s3cret".into(),
        }
        .fields(Provider::S3)
        .unwrap();
        assert_eq!(scheme, S3_KEYS);
        assert_eq!(settings["username"], "AKIA1");
        assert_eq!(secrets["password"], "s3cret");
        let (scheme, _, secrets) = Credentials::Sas {
            token: "?sv=2022&sig=x".into(),
        }
        .fields(Provider::AzureBlob)
        .unwrap();
        assert_eq!(scheme, AZURE_SAS);
        assert_eq!(secrets["token"], "sv=2022&sig=x");
        assert!(
            Credentials::SharedKey {
                account_key: "k".into()
            }
            .fields(Provider::S3)
            .is_err()
        );
        assert!(
            Credentials::SharedKey {
                account_key: " ".into()
            }
            .fields(Provider::AzureBlob)
            .is_err()
        );
    }
}
