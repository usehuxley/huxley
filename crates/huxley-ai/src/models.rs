//! Listing the models a provider offers (ADR-140), for pickers. Anthropic's
//! `GET /v1/models`; `GET /v1/models` (OpenAI) or `GET /models` (Gemini and
//! OpenAI-compatible servers); Bedrock's foundation models and inference
//! profiles (`crate::bedrock`). Azure OpenAI routes by deployment and Voyage
//! has no list: their documents list the models.

use huxley_integrations::ai::{Model, Use};
use serde_json::Value as Json;

use crate::provider::{AiError, Endpoint, ProviderKind, TIMEOUT, base, bearer, failure};

/// Most pages read from a paginated list.
const MAX_PAGES: usize = 10;

/// Whether the provider has a list endpoint.
pub const fn lists(kind: ProviderKind) -> bool {
    !matches!(kind, ProviderKind::AzureOpenai | ProviderKind::Voyage)
}

/// What a listed model is for: OpenAI-style lists don't say, so by name.
fn purpose_of(kind: ProviderKind, id: &str) -> Use {
    if kind == ProviderKind::Anthropic {
        Use::Chat
    } else if id.contains("embed") {
        Use::Embeddings
    } else {
        Use::Chat
    }
}

/// The models in one page of a list.
pub(crate) fn read(kind: ProviderKind, body: &Json) -> Vec<Model> {
    let items = body["data"]
        .as_array()
        .or_else(|| body["models"].as_array())
        .cloned()
        .unwrap_or_default();
    items
        .iter()
        .filter_map(|item| {
            let raw = item["id"].as_str().or_else(|| item["name"].as_str())?;
            // Gemini names its models `models/<id>`.
            let id = raw.strip_prefix("models/").unwrap_or(raw).trim();
            if id.is_empty() || id.len() > 200 {
                return None;
            }
            let label = item["display_name"]
                .as_str()
                .or_else(|| item["displayName"].as_str())
                .map(str::to_owned)
                .filter(|l| l != id);
            Some(Model {
                id: id.to_owned(),
                purpose: purpose_of(kind, id),
                label,
            })
        })
        .collect()
}

/// Request headers: name and value.
pub(crate) type Headers = Vec<(&'static str, String)>;

/// The URL and headers of a list request.
pub(crate) fn request(endpoint: &Endpoint, key: &str) -> Result<(String, Headers), AiError> {
    Ok(match endpoint.kind {
        ProviderKind::Anthropic => (
            format!(
                "{}/v1/models?limit=1000",
                base(endpoint, "https://api.anthropic.com")?
            ),
            vec![
                ("x-api-key", key.to_owned()),
                (
                    "anthropic-version",
                    crate::provider::ANTHROPIC_VERSION.to_owned(),
                ),
            ],
        ),
        ProviderKind::Openai => (
            format!("{}/v1/models", base(endpoint, "https://api.openai.com")?),
            bearer(key),
        ),
        ProviderKind::Gemini | ProviderKind::OpenaiCompatible => (
            format!(
                "{}/models",
                base(endpoint, endpoint.kind.default_url().unwrap_or_default())?
            ),
            bearer(key),
        ),
        ProviderKind::AzureOpenai | ProviderKind::Voyage | ProviderKind::Bedrock => {
            return Err(AiError::Invalid(
                "this provider has no model list: list its models in the integration".into(),
            ));
        }
    })
}

/// The models the provider lists, through `http`.
pub async fn list(
    http: &reqwest::Client,
    endpoint: &Endpoint,
    key: &str,
) -> Result<Vec<Model>, AiError> {
    if endpoint.kind == ProviderKind::Bedrock {
        return bedrock(http, endpoint, key).await;
    }
    let (url, headers) = request(endpoint, key)?;
    let mut out: Vec<Model> = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let page_url = match &after {
            Some(id) => format!("{url}&after_id={id}"),
            None => url.clone(),
        };
        let mut call = http.get(&page_url).timeout(TIMEOUT);
        for (name, value) in &headers {
            call = call.header(*name, value);
        }
        let response = call
            .send()
            .await
            .map_err(|e| AiError::Network(e.to_string()))?;
        let status = response.status().as_u16();
        let body: Json = response.json().await.unwrap_or(Json::Null);
        if !(200..300).contains(&status) {
            return Err(failure(endpoint.kind, status, &body));
        }
        out.extend(read(endpoint.kind, &body));
        // Only Anthropic pages its list.
        match (
            endpoint.kind,
            body["has_more"].as_bool(),
            body["last_id"].as_str(),
        ) {
            (ProviderKind::Anthropic, Some(true), Some(last)) => after = Some(last.to_owned()),
            _ => break,
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id && a.purpose == b.purpose);
    Ok(out)
}

/// Bedrock's foundation models and inference profiles, signed.
async fn bedrock(
    http: &reqwest::Client,
    endpoint: &Endpoint,
    key: &str,
) -> Result<Vec<Model>, AiError> {
    let mut out: Vec<Model> = Vec::new();
    for url in crate::bedrock::list_urls(endpoint)? {
        let call = crate::bedrock::signed(http, endpoint, key, reqwest::Method::GET, &url, None)?
            .timeout(TIMEOUT);
        let response = call
            .send()
            .await
            .map_err(|e| AiError::Network(e.to_string()))?;
        let status = response.status().as_u16();
        let body: Json = response.json().await.unwrap_or(Json::Null);
        if !(200..300).contains(&status) {
            return Err(failure(endpoint.kind, status, &body));
        }
        out.extend(crate::bedrock::read_models(&body));
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id && a.purpose == b.purpose);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn endpoint(kind: ProviderKind) -> Endpoint {
        Endpoint {
            kind,
            model: String::new(),
            base_url: Some("https://example.test".into()),
            deployment: None,
            region: None,
        }
    }

    #[test]
    fn lists_are_read_and_marked() {
        let anthropic = read(
            ProviderKind::Anthropic,
            &json!({ "data": [{ "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5" }] }),
        );
        assert_eq!(anthropic[0].id, "claude-opus-5-5");
        assert_eq!(anthropic[0].label.as_deref(), Some("Claude Opus 5.5"));
        let openai = read(
            ProviderKind::Openai,
            &json!({ "data": [{ "id": "gpt-5" }, { "id": "text-embedding-3-small" }] }),
        );
        assert_eq!(openai[0].purpose, Use::Chat);
        assert_eq!(openai[1].purpose, Use::Embeddings);
        let gemini = read(
            ProviderKind::Gemini,
            &json!({ "data": [{ "id": "models/gemini-2.5-flash" }] }),
        );
        assert_eq!(gemini[0].id, "gemini-2.5-flash");
    }

    #[test]
    fn list_requests_take_each_providers_shape() {
        let (url, headers) = request(&endpoint(ProviderKind::Anthropic), "k").unwrap();
        assert_eq!(url, "https://example.test/v1/models?limit=1000");
        assert!(headers.contains(&("x-api-key", "k".into())));
        let (url, headers) = request(&endpoint(ProviderKind::Openai), "k").unwrap();
        assert_eq!(url, "https://example.test/v1/models");
        assert!(headers.contains(&("authorization", "Bearer k".into())));
        let (url, headers) = request(&endpoint(ProviderKind::OpenaiCompatible), "").unwrap();
        assert_eq!(url, "https://example.test/models");
        assert_eq!(headers, Headers::new());
        assert!(request(&endpoint(ProviderKind::AzureOpenai), "k").is_err());
        assert!(!lists(ProviderKind::Voyage) && lists(ProviderKind::Gemini));
    }
}
