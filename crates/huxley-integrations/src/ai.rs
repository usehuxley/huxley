//! AI providers as integrations (ADR-140).
//!
//! An AI provider is registered with a small document instead of an
//! OpenAPI spec:
//!
//! ```yaml
//! ai:
//!   provider: anthropic           # anthropic, openai, azure_openai, gemini, voyage, bedrock, openai_compatible
//!   title: Anthropic
//!   url: https://api.anthropic.com   # optional where the provider has a default
//!   region: us-east-1             # Amazon Bedrock only: its AWS region (or say it in url)
//!   models:                       # optional: offered besides those the API lists
//!     - { id: claude-haiku-5-5, use: chat, label: Haiku }
//!   default_model: claude-opus-5-5
//!   default_embedding_model: null
//! ```
//!
//! It becomes a [`Definition`] with `source_format: ai`, the URL as its one
//! server, the provider's auth scheme (its connections hold the key), no
//! actions, and [`Definition::ai`] saying which provider it is. `huxley-ai`
//! calls it.

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::connections::ConnectionStatus;
use crate::{Definition, ImportError, Imported};

/// The `source_format` of an AI provider's versions.
pub const SOURCE_FORMAT: &str = "ai";

/// The auth scheme key of every AI provider (its connections use it).
pub const SCHEME_KEY: &str = "key";

/// Amazon Bedrock's second auth scheme: a Bedrock API key, sent as a
/// bearer token (ADR-140).
pub const BEDROCK_API_KEY_SCHEME: &str = "api_key";

/// Amazon Bedrock connection settings: an IAM role to assume (STS
/// `AssumeRole`) with the connection's credentials, and the external ID
/// its trust policy asks for. A Bedrock connection without an auth scheme
/// uses the Huxley server's own AWS role, where the server allows it.
pub const ROLE_ARN: &str = "role_arn";
pub const EXTERNAL_ID: &str = "external_id";

/// Most models a document may list.
pub const MAX_MODELS: usize = 200;

/// Which API an AI provider speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = AiProviderKind)]
pub enum Provider {
    Anthropic,
    Openai,
    AzureOpenai,
    /// Google Gemini, through its OpenAI-compatible endpoint.
    Gemini,
    /// Voyage AI: embeddings only.
    Voyage,
    /// Amazon Bedrock: the Converse API for chat and `InvokeModel` for
    /// embeddings (Titan, Cohere), signed with an IAM access key (`SigV4`).
    Bedrock,
    /// Any server that speaks OpenAI's Chat Completions: Ollama, vLLM,
    /// `LiteLLM`, `OpenRouter`, …
    OpenaiCompatible,
}

impl Provider {
    pub const ALL: [Self; 7] = [
        Self::Anthropic,
        Self::Openai,
        Self::AzureOpenai,
        Self::Gemini,
        Self::Voyage,
        Self::Bedrock,
        Self::OpenaiCompatible,
    ];

    /// Its name for people.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::Openai => "OpenAI",
            Self::AzureOpenai => "Azure OpenAI",
            Self::Gemini => "Google Gemini",
            Self::Voyage => "Voyage AI",
            Self::Bedrock => "Amazon Bedrock",
            Self::OpenaiCompatible => "OpenAI-compatible",
        }
    }

    /// Its integration key, when made for it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Openai => "openai",
            Self::AzureOpenai => "azure-openai",
            Self::Gemini => "gemini",
            Self::Voyage => "voyage",
            Self::Bedrock => "bedrock",
            Self::OpenaiCompatible => "openai-compatible",
        }
    }

    /// Its own API's base URL, if it has one (Azure and compatible servers
    /// don't: the document must give it; Bedrock's comes from its region).
    pub const fn default_url(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("https://api.anthropic.com"),
            Self::Openai => Some("https://api.openai.com"),
            Self::Gemini => Some("https://generativelanguage.googleapis.com/v1beta/openai"),
            Self::Voyage => Some("https://api.voyageai.com"),
            Self::AzureOpenai | Self::Bedrock | Self::OpenaiCompatible => None,
        }
    }

    pub const fn chats(self) -> bool {
        !matches!(self, Self::Voyage)
    }

    pub const fn embeds(self) -> bool {
        !matches!(self, Self::Anthropic)
    }

    /// Whether it can do `purpose`.
    pub const fn can(self, purpose: Use) -> bool {
        match purpose {
            Use::Chat => self.chats(),
            Use::Embeddings => self.embeds(),
        }
    }

    /// Whether a connection may leave the key out (a local Ollama has none).
    pub const fn key_optional(self) -> bool {
        matches!(self, Self::OpenaiCompatible)
    }

    /// The model used when none is chosen, where Huxley knows a good one.
    pub const fn default_model(self, purpose: Use) -> Option<&'static str> {
        match (self, purpose) {
            (Self::Anthropic, Use::Chat) => Some("claude-opus-5-5"),
            (Self::Openai, Use::Embeddings) => Some("text-embedding-3-small"),
            (Self::Gemini, Use::Embeddings) => Some("gemini-embedding-001"),
            (Self::Voyage, Use::Embeddings) => Some("voyage-3.5"),
            (Self::Bedrock, Use::Embeddings) => Some("amazon.titan-embed-text-v2:0"),
            _ => None,
        }
    }

    /// The connection secret that holds the key: `key` for an API key
    /// header, `token` for a bearer token, `password` for Bedrock's secret
    /// access key (its access key ID is the `username` setting).
    pub const fn secret_field(self) -> &'static str {
        match self {
            Self::Anthropic | Self::AzureOpenai => "key",
            Self::Bedrock => "password",
            _ => "token",
        }
    }

    /// Whether its connections hold an AWS access key: an access key ID
    /// (`username`) beside the secret access key.
    pub const fn uses_aws_keys(self) -> bool {
        matches!(self, Self::Bedrock)
    }

    /// The security schemes its connections choose from, as `OpenAPI`
    /// writes them: `key`, and for Bedrock `api_key` too.
    fn security_schemes(self) -> Json {
        let mut schemes = json!({ SCHEME_KEY: self.security_scheme() });
        if self == Self::Bedrock {
            schemes[BEDROCK_API_KEY_SCHEME] = json!({ "type": "http", "scheme": "bearer",
                "description": "Amazon Bedrock API key" });
        }
        schemes
    }

    /// Plain settings its connections may hold besides their auth
    /// scheme's (Bedrock: a role to assume).
    pub const fn connection_settings(self) -> &'static [&'static str] {
        match self {
            Self::Bedrock => &[ROLE_ARN, EXTERNAL_ID],
            _ => &[],
        }
    }

    /// The security scheme its connections use, as `OpenAPI` writes it.
    fn security_scheme(self) -> Json {
        match self {
            Self::Anthropic => {
                json!({ "type": "apiKey", "in": "header", "name": "x-api-key", "description": "API key" })
            }
            Self::AzureOpenai => {
                json!({ "type": "apiKey", "in": "header", "name": "api-key", "description": "API key" })
            }
            // Requests are signed (SigV4), not sent the key: an IAM access
            // key ID and secret access key.
            Self::Bedrock => {
                json!({ "type": "http", "scheme": "basic", "description": "AWS access key ID and secret access key" })
            }
            _ => json!({ "type": "http", "scheme": "bearer", "description": "API key" }),
        }
    }
}

/// A connection's settings and secrets holding `key`: the provider's
/// secret field, and for AWS keys the access key ID (`username`) too.
pub fn key_fields(
    provider: Provider,
    access_key_id: Option<&str>,
    key: &str,
) -> (
    serde_json::Map<String, Json>,
    std::collections::BTreeMap<String, String>,
) {
    let mut settings = serde_json::Map::new();
    let mut secrets = std::collections::BTreeMap::new();
    if let Some(id) = access_key_id.map(str::trim).filter(|id| !id.is_empty())
        && provider.uses_aws_keys()
    {
        settings.insert("username".into(), json!(id));
    }
    secrets.insert(provider.secret_field().to_owned(), key.to_owned());
    (settings, secrets)
}

/// How an Amazon Bedrock connection signs in (ADR-140).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = BedrockCredentials)]
pub enum BedrockCredentials {
    /// An IAM access key ID and secret access key (requests are signed).
    #[default]
    AccessKey,
    /// A Bedrock API key (a bearer token).
    ApiKey,
    /// The Huxley server's own AWS role (EC2 instance profile, ECS task
    /// role, EKS), where the server allows it.
    ServerRole,
}

/// A Bedrock connection's auth scheme, settings and secrets: `key` for the
/// API key or the secret access key, and an optional role to assume.
pub fn bedrock_fields(
    credentials: BedrockCredentials,
    access_key_id: Option<&str>,
    key: Option<&str>,
    role_arn: Option<&str>,
    external_id: Option<&str>,
) -> (
    Option<String>,
    serde_json::Map<String, Json>,
    std::collections::BTreeMap<String, String>,
) {
    let clean = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let mut settings = serde_json::Map::new();
    let mut secrets = std::collections::BTreeMap::new();
    let scheme = match credentials {
        BedrockCredentials::AccessKey => {
            if let Some(id) = clean(access_key_id) {
                settings.insert("username".into(), json!(id));
            }
            if let Some(key) = clean(key) {
                secrets.insert("password".into(), key);
            }
            Some(SCHEME_KEY.to_owned())
        }
        BedrockCredentials::ApiKey => {
            if let Some(key) = clean(key) {
                secrets.insert("token".into(), key);
            }
            Some(BEDROCK_API_KEY_SCHEME.to_owned())
        }
        BedrockCredentials::ServerRole => None,
    };
    if credentials != BedrockCredentials::ApiKey {
        if let Some(arn) = clean(role_arn) {
            settings.insert(ROLE_ARN.into(), json!(arn));
        }
        if let Some(id) = clean(external_id) {
            settings.insert(EXTERNAL_ID.into(), json!(id));
        }
    }
    (scheme, settings, secrets)
}

/// Whether `arn` looks like an IAM role's ARN
/// (`arn:aws:iam::123456789012:role/name`, other partitions too).
pub fn valid_role_arn(arn: &str) -> bool {
    let parts: Vec<&str> = arn.splitn(6, ':').collect();
    parts.len() == 6
        && parts[0] == "arn"
        && parts[1].starts_with("aws")
        && parts[2] == "iam"
        && parts[3].is_empty()
        && parts[4].len() == 12
        && parts[4].bytes().all(|b| b.is_ascii_digit())
        && parts[5]
            .strip_prefix("role/")
            .is_some_and(|n| !n.is_empty())
        && arn.len() <= 2048
}

/// What a model (or a choice) is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = AiUse)]
pub enum Use {
    Chat,
    Embeddings,
}

/// A model an AI provider offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiModel)]
pub struct Model {
    /// What a step's `model` says.
    pub id: String,
    #[serde(rename = "use")]
    pub purpose: Use,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// What an AI provider integration is (`Definition::ai`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiProfile)]
pub struct Profile {
    pub provider: Provider,
    /// Models the document lists (the only list for Azure and Voyage).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<Model>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_embedding_model: Option<String>,
    /// Amazon Bedrock: the AWS region requests are signed for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

/// The AWS region in a Bedrock URL's host: `bedrock-runtime.<region>.…`
/// (also `bedrock-runtime-fips.<region>.…` and VPC endpoints'
/// `….bedrock-runtime.<region>.vpce.…`).
pub fn bedrock_region(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let labels: Vec<&str> = host.split('.').collect();
    let at = labels
        .iter()
        .position(|l| *l == "bedrock-runtime" || *l == "bedrock-runtime-fips" || *l == "bedrock")?;
    labels
        .get(at + 1)
        .filter(|r| valid_region(r))
        .map(|r| (*r).to_owned())
}

/// Whether `region` looks like an AWS region (`us-east-1`, `eu-central-2`,
/// `us-gov-west-1`).
pub fn valid_region(region: &str) -> bool {
    let parts: Vec<&str> = region.split('-').collect();
    parts.len() >= 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
        && parts
            .last()
            .is_some_and(|p| p.chars().all(|c| c.is_ascii_digit()))
}

/// Bedrock's runtime URL for a region.
pub fn bedrock_url(region: &str) -> String {
    format!("https://bedrock-runtime.{region}.amazonaws.com")
}

impl Profile {
    /// The model to use for `purpose` when none is chosen.
    pub fn default_for(&self, purpose: Use) -> Option<&str> {
        match purpose {
            Use::Chat => self.default_model.as_deref(),
            Use::Embeddings => self.default_embedding_model.as_deref(),
        }
        .or_else(|| self.provider.default_model(purpose))
    }
}

/// Which AI provider, connection and model to use (ADR-140): what an
/// `ai_model` variable holds, what Settings → AI keeps, and what a step
/// with `integration` means.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = AiModelChoice)]
pub struct Choice {
    /// An AI provider integration's key (the nearest with it, at or above
    /// the organization using the choice).
    pub integration: String,
    /// A connection key. Default: the nearest connection to the
    /// integration the organization may use (its own, then shared ones
    /// above it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// Default: the integration's default model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl Choice {
    /// Reads a choice from JSON (a variable's value, a rendered step
    /// field), checking its shape: `integration` is a key, `connection`
    /// one too, `model` at most 200 characters. Empty strings are left out.
    pub fn from_json(value: &Json) -> Result<Self, String> {
        let Json::Object(map) = value else {
            return Err("an AI model is an object: { integration, connection, model }".into());
        };
        if let Some(extra) = map
            .keys()
            .find(|k| !matches!(k.as_str(), "integration" | "connection" | "model"))
        {
            return Err(format!(
                "{extra:?} isn't part of an AI model (integration, connection, model)"
            ));
        }
        let field = |name: &str| -> Result<Option<String>, String> {
            match &map.get(name) {
                None | Some(Json::Null) => Ok(None),
                Some(Json::String(s)) => Ok(Some(s.trim().to_owned()).filter(|s| !s.is_empty())),
                Some(_) => Err(format!("{name} is text")),
            }
        };
        let integration = field("integration")?
            .ok_or_else(|| "integration is required: an AI provider's key".to_owned())?;
        if !crate::store::valid_key(&integration) {
            return Err(format!("{integration:?} isn't an integration key"));
        }
        let connection = field("connection")?;
        if let Some(c) = &connection
            && !crate::store::valid_key(c)
        {
            return Err(format!("{c:?} isn't a connection key"));
        }
        let model = field("model")?;
        if model.as_ref().is_some_and(|m| m.len() > 200) {
            return Err("model is at most 200 characters".into());
        }
        Ok(Self {
            integration,
            connection,
            model,
        })
    }
}

/// Whether a definition is an AI provider's.
pub fn is_ai(definition: &Definition) -> bool {
    definition.source_format == SOURCE_FORMAT && definition.ai.is_some()
}

/// Whether a parsed document is an AI provider document.
pub(crate) fn is_document(doc: &Json) -> bool {
    doc.get("ai").is_some_and(Json::is_object) && doc.get("openapi").is_none()
}

fn bad(message: impl Into<String>) -> ImportError {
    ImportError::NotAi(message.into())
}

fn text(value: &Json) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// Reads a document's `models`.
fn models(value: &Json, provider: Provider) -> Result<Vec<Model>, ImportError> {
    let Some(items) = value.as_array() else {
        return if value.is_null() {
            Ok(Vec::new())
        } else {
            Err(bad("ai.models must be a list"))
        };
    };
    if items.len() > MAX_MODELS {
        return Err(bad(format!("ai.models lists at most {MAX_MODELS} models")));
    }
    let mut out: Vec<Model> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        // A bare string is a chat model (an embeddings one for Voyage).
        let (id, purpose, label) = match item {
            Json::String(id) => (text(&json!(id)), None, None),
            Json::Object(_) => (
                text(&item["id"]),
                item.get("use")
                    .map(|u| {
                        serde_json::from_value::<Use>(u.clone())
                            .map_err(|_| bad(format!("ai.models[{i}].use is chat or embeddings")))
                    })
                    .transpose()?,
                text(&item["label"]),
            ),
            _ => return Err(bad(format!("ai.models[{i}] is a model id or an object"))),
        };
        let id = id.ok_or_else(|| bad(format!("ai.models[{i}] has no id")))?;
        if id.len() > 200 {
            return Err(bad(format!("ai.models[{i}].id is at most 200 characters")));
        }
        let purpose = purpose.unwrap_or(if provider.chats() {
            Use::Chat
        } else {
            Use::Embeddings
        });
        if !provider.can(purpose) {
            return Err(bad(format!(
                "ai.models[{i}]: {} doesn't do {}",
                provider.label(),
                if purpose == Use::Chat {
                    "chat"
                } else {
                    "embeddings"
                }
            )));
        }
        if !out.iter().any(|m| m.id == id && m.purpose == purpose) {
            out.push(Model { id, purpose, label });
        }
    }
    Ok(out)
}

/// Imports an AI provider document.
pub(crate) fn import(doc: &Json) -> Result<Imported, ImportError> {
    let ai = &doc["ai"];
    let provider: Provider = serde_json::from_value(ai["provider"].clone()).map_err(|_| {
        bad(format!(
            "ai.provider is one of {}",
            Provider::ALL
                .iter()
                .map(|p| serde_json::to_value(p)
                    .unwrap_or_default()
                    .as_str()
                    .unwrap_or_default()
                    .to_owned())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })?;
    // Bedrock: the region, said or read from the URL; the URL from it.
    let region = if provider == Provider::Bedrock {
        let region =
            text(&ai["region"]).or_else(|| text(&ai["url"]).and_then(|u| bedrock_region(&u)));
        let region = region.ok_or_else(|| {
            bad("Amazon Bedrock needs ai.region (e.g. us-east-1), or an ai.url that names it")
        })?;
        if !valid_region(&region) {
            return Err(bad(format!("{region:?} isn't an AWS region")));
        }
        Some(region)
    } else {
        if !ai["region"].is_null() {
            return Err(bad(format!("{} has no ai.region", provider.label())));
        }
        None
    };
    let url = text(&ai["url"])
        .or_else(|| provider.default_url().map(str::to_owned))
        .or_else(|| region.as_deref().map(bedrock_url))
        .ok_or_else(|| bad(format!("{} needs ai.url, its base URL", provider.label())))?;
    let parsed = url::Url::parse(&url).map_err(|_| bad(format!("{url:?} isn't a URL")))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(bad("ai.url must be an http or https URL"));
    }
    let title = text(&ai["title"]).unwrap_or_else(|| provider.label().to_owned());
    let models = models(&ai["models"], provider)?;
    let default_model = text(&ai["default_model"]);
    let default_embedding_model = text(&ai["default_embedding_model"]);
    if default_model.is_some() && !provider.chats() {
        return Err(bad(format!(
            "{} doesn't chat: no default_model",
            provider.label()
        )));
    }
    if default_embedding_model.is_some() && !provider.embeds() {
        return Err(bad(format!(
            "{} has no embeddings: no default_embedding_model",
            provider.label()
        )));
    }
    // Through the OpenAPI importer, for its server and auth handling.
    let openapi = json!({
        "openapi": "3.1.0",
        "info": {
            "title": title,
            "version": ai["version"].as_str().unwrap_or("1"),
            "description": ai["description"],
        },
        "servers": [{ "url": url.trim_end_matches('/') }],
        "components": { "securitySchemes": provider.security_schemes() },
        "paths": {},
    });
    let mut imported = crate::import::import_value(openapi)?;
    imported.definition.source_format = SOURCE_FORMAT.into();
    imported.definition.actions.clear();
    // `key` first: new connections default to the first scheme (a JSON
    // object's order depends on serde_json's features).
    imported
        .definition
        .auth_schemes
        .sort_by_key(|s| s.key != SCHEME_KEY);
    imported.definition.ai = Some(Profile {
        provider,
        models,
        default_model,
        default_embedding_model,
        region,
    });
    Ok(imported)
}

/// What Add AI Provider asks for.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AiProviderDocument)]
pub struct DocumentInput {
    pub provider: Provider,
    /// Default: the provider's name.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The API's base URL. Required for Azure OpenAI
    /// (`https://<resource>.openai.azure.com`) and compatible servers
    /// (e.g. `http://localhost:11434/v1`).
    #[serde(default)]
    pub url: Option<String>,
    /// Amazon Bedrock: the AWS region (e.g. `us-east-1`). Required unless
    /// `url` names it.
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub models: Vec<Model>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_embedding_model: Option<String>,
}

/// The document for a new AI provider.
pub fn document(input: &DocumentInput) -> Json {
    let mut ai = json!({ "provider": input.provider });
    let mut put = |field: &str, value: Option<&String>| {
        if let Some(v) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) {
            ai[field] = json!(v);
        }
    };
    put("title", input.title.as_ref());
    put("description", input.description.as_ref());
    put("url", input.url.as_ref());
    put("region", input.region.as_ref());
    put("default_model", input.default_model.as_ref());
    put(
        "default_embedding_model",
        input.default_embedding_model.as_ref(),
    );
    if !input.models.is_empty() {
        ai["models"] = json!(input.models);
    }
    json!({ "ai": ai })
}

/// An AI provider some organization can use: for pickers.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderOption {
    pub id: Uuid,
    pub org_id: Uuid,
    /// What a choice's `integration` says.
    pub key: String,
    pub name: String,
    pub profile: Profile,
    /// The connections the organization can use: its own, then shared
    /// ones above it. The first is what a choice without `connection` uses.
    /// (The profile's default models are filled in from the provider's.)
    pub connections: Vec<AiConnectionOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AiConnectionOption {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub org_id: Uuid,
    pub shared: bool,
    pub status: ConnectionStatus,
}

/// The nearest integration with `key` at or above `org_id`, if it's an AI
/// provider: its id and profile. `Err(())` when the nearest one isn't.
pub async fn find(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> sqlx::Result<Option<Result<(Uuid, Profile), ()>>> {
    let row: Option<(Uuid, String, Json)> = sqlx::query_as(
        "SELECT i.id, v.source_format, v.definition FROM integrations i \
           JOIN organizations o ON o.id = i.org_id \
           JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
          WHERE i.key = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(key)
    .bind(org_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|(id, format, definition)| {
        if format != SOURCE_FORMAT {
            return Err(());
        }
        serde_json::from_value::<Profile>(definition["ai"].clone())
            .map(|p| (id, p))
            .map_err(|_| ())
    }))
}

/// The connection to integration `integration_id` that `org_id` uses: the
/// one with `key`, or the nearest (its own, then shared ones above).
pub async fn find_connection(
    conn: &mut PgConnection,
    org_id: Uuid,
    integration_id: Uuid,
    key: Option<&str>,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT c.id FROM connections c JOIN organizations o ON o.id = c.org_id \
          WHERE c.integration_id = $1 AND ($3::text IS NULL OR c.key = $3) \
            AND (c.org_id = $2 OR (c.shared AND \
                 o.path @> (SELECT path FROM organizations WHERE id = $2))) \
          ORDER BY nlevel(o.path) DESC, c.id LIMIT 1",
    )
    .bind(integration_id)
    .bind(org_id)
    .bind(key)
    .fetch_optional(conn)
    .await
}

/// An AI provider row: id, owner, key, name, definition.
type ProviderRow = (Uuid, Uuid, String, String, Json);

/// The AI providers `org_id` can use (for `purpose`, if given): the nearest
/// integration with each key, at or above it, when it's an AI provider.
pub async fn available(
    conn: &mut PgConnection,
    org_id: Uuid,
    purpose: Option<Use>,
) -> sqlx::Result<Vec<AiProviderOption>> {
    let rows: Vec<ProviderRow> = sqlx::query_as(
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
        let Ok(mut profile) = serde_json::from_value::<Profile>(definition["ai"].clone()) else {
            continue;
        };
        if purpose.is_some_and(|p| !profile.provider.can(p)) {
            continue;
        }
        // Pickers show the model a choice without one gets.
        let defaults = [Use::Chat, Use::Embeddings].map(|u| {
            profile
                .provider
                .can(u)
                .then(|| profile.default_for(u).map(str::to_owned))
                .flatten()
        });
        [profile.default_model, profile.default_embedding_model] = defaults;
        let connections: Vec<AiConnectionOption> = sqlx::query_as(
            "SELECT c.id, c.key, c.name, c.org_id, c.shared, c.status \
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
        out.push(AiProviderOption {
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

/// Every AI step's path and the integration (and connection) it names.
pub fn step_uses(workflow: &huxley_hwf::Workflow) -> Vec<(String, String, Option<String>)> {
    fn visit(
        path: &str,
        steps: &[huxley_hwf::Step],
        out: &mut Vec<(String, String, Option<String>)>,
    ) {
        for (i, step) in steps.iter().enumerate() {
            let here = format!("{path}[{i}]");
            if let Some((Some(integration), connection)) = step.ai_target() {
                out.push((
                    here.clone(),
                    integration.to_owned(),
                    connection.map(str::to_owned),
                ));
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

/// Problems with a workflow's AI steps as seen from `org_id`: an
/// integration they name that isn't an AI provider that chats here or
/// above, or a connection to it this organization can't use.
pub async fn check_steps(
    conn: &mut PgConnection,
    org_id: Uuid,
    workflow: &huxley_hwf::Workflow,
) -> sqlx::Result<Vec<huxley_hwf::Diagnostic>> {
    let mut problems = Vec::new();
    for (path, integration, connection) in step_uses(workflow) {
        let message = match find(&mut *conn, org_id, &integration).await? {
            None => Some(format!(
                "there is no AI provider {integration:?} in this organization or above"
            )),
            Some(Err(())) => Some(format!(
                "the integration {integration:?} isn't an AI provider"
            )),
            Some(Ok((_, profile))) if !profile.provider.chats() => Some(format!(
                "{} only makes embeddings",
                profile.provider.label()
            )),
            Some(Ok((id, _))) => match &connection {
                Some(key)
                    if find_connection(&mut *conn, org_id, id, Some(key))
                        .await?
                        .is_none() =>
                {
                    problems.push(huxley_hwf::Diagnostic {
                        path: format!("{path}.with.connection"),
                        message: format!(
                            "no connection {key:?} to {integration:?} this organization can use"
                        ),
                    });
                    None
                }
                _ => None,
            },
        };
        if let Some(message) = message {
            problems.push(huxley_hwf::Diagnostic {
                path: format!("{path}.with.integration"),
                message,
            });
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imported(doc: &Json) -> Result<Imported, ImportError> {
        crate::import_value(doc.clone())
    }

    #[test]
    fn documents_become_definitions_without_actions() {
        let doc = json!({ "ai": { "provider": "anthropic",
            "models": ["claude-haiku-5-5", { "id": "claude-opus-5-5", "label": "Opus" }],
            "default_model": "claude-opus-5-5" } });
        let d = imported(&doc).unwrap().definition;
        assert!(is_ai(&d));
        assert_eq!(d.title, "Anthropic");
        assert_eq!(d.servers[0].url, "https://api.anthropic.com");
        assert_eq!(d.actions.len(), 0);
        assert_eq!(d.auth_schemes.len(), 1);
        assert_eq!(d.auth_schemes[0].key, "key");
        let profile = d.ai.unwrap();
        assert_eq!(profile.provider, Provider::Anthropic);
        assert_eq!(profile.models.len(), 2);
        assert_eq!(profile.models[1].label.as_deref(), Some("Opus"));
        assert!(profile.models.iter().all(|m| m.purpose == Use::Chat));
        assert_eq!(profile.default_for(Use::Chat), Some("claude-opus-5-5"));
        assert_eq!(profile.default_for(Use::Embeddings), None);
    }

    #[test]
    fn providers_without_a_default_url_need_one() {
        let e = imported(&json!({ "ai": { "provider": "azure_openai" } })).unwrap_err();
        assert!(e.to_string().contains("ai.url"), "{e}");
        let d = imported(&json!({ "ai": { "provider": "openai_compatible",
            "url": "http://localhost:11434/v1/", "title": "Ollama" } }))
        .unwrap()
        .definition;
        assert_eq!(d.servers[0].url, "http://localhost:11434/v1");
        assert_eq!(d.title, "Ollama");
        assert!(imported(&json!({ "ai": { "provider": "x" } })).is_err());
        assert!(imported(&json!({ "ai": { "provider": "openai", "url": "ftp://x" } })).is_err());
    }

    #[test]
    fn bedrock_needs_a_region_and_signs_with_access_keys() {
        let d = imported(&json!({ "ai": { "provider": "bedrock", "region": "eu-west-2" } }))
            .unwrap()
            .definition;
        assert_eq!(
            d.servers[0].url,
            "https://bedrock-runtime.eu-west-2.amazonaws.com"
        );
        assert_eq!(d.title, "Amazon Bedrock");
        assert!(matches!(d.auth_schemes[0].kind, crate::AuthKind::Basic));
        assert_eq!(d.auth_schemes[1].key, BEDROCK_API_KEY_SCHEME);
        assert!(matches!(
            d.auth_schemes[1].kind,
            crate::AuthKind::Bearer { .. }
        ));
        let profile = d.ai.unwrap();
        assert_eq!(profile.region.as_deref(), Some("eu-west-2"));
        assert!(profile.provider.chats() && profile.provider.embeds());
        // The region can come from the URL (a FIPS or VPC endpoint too).
        let d = imported(&json!({ "ai": { "provider": "bedrock",
            "url": "https://vpce-0a1b.bedrock-runtime.ap-southeast-2.vpce.amazonaws.com" } }))
        .unwrap()
        .definition;
        assert_eq!(d.ai.unwrap().region.as_deref(), Some("ap-southeast-2"));
        assert_eq!(
            bedrock_region("https://bedrock-runtime-fips.us-gov-west-1.amazonaws.com"),
            Some("us-gov-west-1".into())
        );
        let e =
            imported(&json!({ "ai": { "provider": "bedrock", "url": "http://127.0.0.1:9000" } }))
                .unwrap_err();
        assert!(e.to_string().contains("ai.region"), "{e}");
        assert!(imported(&json!({ "ai": { "provider": "bedrock", "region": "Mars" } })).is_err());
        assert!(
            imported(&json!({ "ai": { "provider": "openai", "region": "us-east-1" } })).is_err()
        );
        assert!(
            imported(
                &json!({ "ai": { "provider": "bedrock", "region": "us-east-1",
                "default_embedding_model": "cohere.embed-v4:0" } })
            )
            .is_ok()
        );
        let (settings, secrets) = key_fields(Provider::Bedrock, Some(" AKIA1 "), "s3cret");
        assert_eq!(settings["username"], "AKIA1");
        assert_eq!(secrets["password"], "s3cret");
        let (settings, secrets) = key_fields(Provider::Openai, Some("ignored"), "sk");
        assert!(settings.is_empty());
        assert_eq!(secrets["token"], "sk");
    }

    #[test]
    fn capabilities_are_checked() {
        // Voyage's bare model ids are embeddings models.
        let d = imported(&json!({ "ai": { "provider": "voyage", "models": ["voyage-3.5"] } }))
            .unwrap()
            .definition;
        assert_eq!(d.ai.unwrap().models[0].purpose, Use::Embeddings);
        assert!(
            imported(&json!({ "ai": { "provider": "anthropic",
                "models": [{ "id": "x", "use": "embeddings" }] } }))
            .is_err()
        );
        assert!(
            imported(&json!({ "ai": { "provider": "voyage", "default_model": "x" } })).is_err()
        );
        assert!(Provider::Gemini.chats() && Provider::Gemini.embeds());
        assert!(!Provider::Anthropic.embeds() && !Provider::Voyage.chats());
    }

    #[test]
    fn choices_are_checked() {
        let c = Choice::from_json(
            &json!({ "integration": "openai", "connection": " ", "model": "gpt-5-mini" }),
        )
        .unwrap();
        assert_eq!(c.integration, "openai");
        assert_eq!(c.connection, None);
        assert_eq!(c.model.as_deref(), Some("gpt-5-mini"));
        assert!(Choice::from_json(&json!("gpt-5")).is_err());
        assert!(Choice::from_json(&json!({ "model": "x" })).is_err());
        assert!(Choice::from_json(&json!({ "integration": "Open AI" })).is_err());
        assert!(Choice::from_json(&json!({ "integration": "openai", "temp": 1 })).is_err());
        assert!(Choice::from_json(&json!({ "integration": "openai", "model": 3 })).is_err());
    }

    #[test]
    fn add_ai_provider_writes_a_document_that_imports() {
        let doc = document(&DocumentInput {
            provider: Provider::AzureOpenai,
            title: Some(" Contoso Azure ".into()),
            description: None,
            url: Some("https://contoso.openai.azure.com".into()),
            region: None,
            models: vec![Model {
                id: "gpt-4o-prod".into(),
                purpose: Use::Chat,
                label: None,
            }],
            default_model: Some("gpt-4o-prod".into()),
            default_embedding_model: Some(String::new()),
        });
        assert_eq!(doc["ai"]["title"], "Contoso Azure");
        assert!(doc["ai"].get("default_embedding_model").is_none());
        let d = imported(&doc).unwrap().definition;
        assert_eq!(d.auth_schemes[0].key, "key");
        assert_eq!(d.ai.unwrap().models[0].id, "gpt-4o-prod");
    }
}
