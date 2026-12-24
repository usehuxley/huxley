//! Amazon Bedrock (ADR-140): the Converse API (and `ConverseStream`, read
//! by `crate::eventstream`) for chat, `InvokeModel` for embeddings, signed
//! with an IAM access key (AWS Signature Version 4, by the `aws-sigv4`
//! crate).
//!
//! A Bedrock connection holds the access key ID (`username`) and the
//! secret access key (`password`), or a Bedrock API key (`token`), or
//! nothing (the server's own role); optionally a role to assume
//! (`crate::aws`). They reach here as one key: `<access key ID>:<secret
//! access key>`, with `:<session token>` for temporary credentials (none
//! of them contains a colon), or `Bearer <API key>`.
//! Structured output is a forced tool call: one tool, `answer`, whose input
//! schema is the schema asked for. Models are listed from Bedrock's
//! control plane (`bedrock.<region>…`): the foundation models that answer
//! on demand, and the inference profiles.

use std::time::SystemTime;

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{SignableBody, SignableRequest, SigningSettings, sign as sigv4};
use aws_sigv4::sign::v4;
use aws_smithy_runtime_api::client::identity::Identity;
use huxley_integrations::ai::{Model, Use};
use serde_json::{Value as Json, json};

use crate::chat::{Message, ToolCall, ToolDef, Turn};
use crate::provider::{AiError, Attachment, Completion, Endpoint, Http, Request, base};

/// The service name Bedrock's requests are signed for (runtime and
/// control plane alike).
const SERVICE: &str = "bedrock";
/// The tool a structured answer comes back through.
const ANSWER_TOOL: &str = "answer";

/// An access key from a connection's key (with a session token, for
/// temporary credentials).
pub(crate) struct AccessKey<'a> {
    pub(crate) id: &'a str,
    pub(crate) secret: &'a str,
    pub(crate) token: Option<&'a str>,
}

/// How a request is authorized: signed with an access key, or with a
/// Bedrock API key.
enum Credential<'a> {
    Signed(AccessKey<'a>),
    ApiKey(&'a str),
}

/// The prefix of a Bedrock API key in a connection's key.
pub(crate) const API_KEY_PREFIX: &str = "Bearer ";

fn credential(key: &str) -> Result<Credential<'_>, AiError> {
    if let Some(token) = key.strip_prefix(API_KEY_PREFIX).map(str::trim)
        && !token.is_empty()
    {
        return Ok(Credential::ApiKey(token));
    }
    let parts: Vec<&str> = key.split(':').map(str::trim).collect();
    match parts.as_slice() {
        [id, secret] if !id.is_empty() && !secret.is_empty() => {
            Ok(Credential::Signed(AccessKey {
                id,
                secret,
                token: None,
            }))
        }
        [id, secret, token] if !id.is_empty() && !secret.is_empty() && !token.is_empty() => {
            Ok(Credential::Signed(AccessKey {
                id,
                secret,
                token: Some(token),
            }))
        }
        _ => Err(AiError::Choice(
            "the Amazon Bedrock connection needs an access key ID and a secret access key, or a Bedrock API key: set them in Integrations".into(),
        )),
    }
}

fn region(endpoint: &Endpoint) -> Result<&str, AiError> {
    endpoint
        .region
        .as_deref()
        .filter(|r| !r.is_empty())
        .ok_or_else(|| AiError::Invalid("Amazon Bedrock needs an AWS region".into()))
}

/// Percent-encodes a path segment (model ids and ARNs have `:` and `/`).
fn segment(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Signs a request: the headers to add (`authorization`, `x-amz-date`,
/// and `x-amz-security-token` for temporary keys).
#[allow(clippy::too_many_arguments)]
pub(crate) fn signature(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    key: &AccessKey<'_>,
    region: &str,
    service: &str,
    time: SystemTime,
) -> Result<Vec<(&'static str, String)>, AiError> {
    let fail = |e: &dyn std::fmt::Display| AiError::Internal(format!("signing for AWS: {e}"));
    let identity: Identity = Credentials::new(
        key.id,
        key.secret,
        key.token.map(str::to_owned),
        None,
        "huxley-connection",
    )
    .into();
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name(service)
        .time(time)
        .settings(SigningSettings::default())
        .build()
        .map_err(|e| fail(&e))?
        .into();
    let request = SignableRequest::new(
        method,
        url,
        headers.iter().copied(),
        SignableBody::Bytes(body),
    )
    .map_err(|e| fail(&e))?;
    let (instructions, _) = sigv4(request, &params).map_err(|e| fail(&e))?.into_parts();
    let (signed, _) = instructions.into_parts();
    Ok(signed
        .into_iter()
        .map(|h| (h.name(), h.value().to_owned()))
        .collect())
}

/// A signed HTTP request to Bedrock: `body` as JSON (none for a GET).
pub(crate) fn signed(
    http: &reqwest::Client,
    endpoint: &Endpoint,
    key: &str,
    method: reqwest::Method,
    url: &str,
    body: Option<&Json>,
) -> Result<reqwest::RequestBuilder, AiError> {
    let credential = credential(key)?;
    let bytes = body
        .map(serde_json::to_vec)
        .transpose()
        .map_err(|e| AiError::Internal(e.to_string()))?
        .unwrap_or_default();
    let content_type = [("content-type", "application/json")];
    let headers: &[(&str, &str)] = if body.is_some() { &content_type } else { &[] };
    let added = match &credential {
        Credential::Signed(key) => signature(
            method.as_str(),
            url,
            headers,
            &bytes,
            key,
            region(endpoint)?,
            SERVICE,
            SystemTime::now(),
        )?,
        Credential::ApiKey(token) => vec![("authorization", format!("Bearer {token}"))],
    };
    let mut call = http.request(method, url);
    for (name, value) in headers
        .iter()
        .map(|(n, v)| (*n, (*v).to_owned()))
        .chain(added)
    {
        call = call.header(name, value);
    }
    if body.is_some() {
        call = call.body(bytes);
    }
    Ok(call)
}

/// Converse content for an attachment, then the prompt.
fn attachment(file: &Attachment, prompt: &str) -> Json {
    let block = if file.media_type == "application/pdf" {
        json!({ "document": { "format": "pdf", "name": "attachment",
                              "source": { "bytes": file.base64 } } })
    } else {
        let format = file
            .media_type
            .strip_prefix("image/")
            .map_or("png", |f| if f == "jpg" { "jpeg" } else { f });
        json!({ "image": { "format": format, "source": { "bytes": file.base64 } } })
    };
    json!([block, { "text": prompt }])
}

fn converse_url(endpoint: &Endpoint) -> Result<String, AiError> {
    if endpoint.model.trim().is_empty() {
        return Err(AiError::Invalid("choose a Bedrock model".into()));
    }
    Ok(format!(
        "{}/model/{}/converse",
        base(endpoint, "")?,
        segment(endpoint.model.trim())
    ))
}

/// The `ConverseStream` URL for a `Converse` one.
pub(crate) fn stream_url(converse: &str) -> String {
    format!("{converse}-stream")
}

/// The Converse request for one prompt.
pub(crate) fn build(
    endpoint: &Endpoint,
    request: &Request,
    max_tokens: u32,
) -> Result<Http, AiError> {
    let content = request.attachment.as_ref().map_or_else(
        || json!([{ "text": request.prompt }]),
        |a| attachment(a, &request.prompt),
    );
    let mut body = json!({
        "messages": [{ "role": "user", "content": content }],
        "inferenceConfig": { "maxTokens": max_tokens },
    });
    if let Some(system) = &request.system {
        body["system"] = json!([{ "text": system }]);
    }
    if let Some(schema) = &request.schema {
        body["toolConfig"] = json!({
            "tools": [{ "toolSpec": {
                "name": ANSWER_TOOL,
                "description": "Give the answer, shaped as asked.",
                "inputSchema": { "json": schema },
            } }],
            "toolChoice": { "tool": { "name": ANSWER_TOOL } },
        });
    }
    Ok(Http {
        url: converse_url(endpoint)?,
        headers: Vec::new(),
        body,
    })
}

/// Why a stop reason means no answer, if it does.
fn stopped(body: &Json) -> Result<(), AiError> {
    match body["stopReason"].as_str() {
        Some("max_tokens") => Err(AiError::Truncated),
        Some("guardrail_intervened") => Err(AiError::Refused("a Bedrock guardrail".into())),
        Some("content_filtered") => Err(AiError::Refused("the provider's content filter".into())),
        _ => Ok(()),
    }
}

fn content(body: &Json) -> Vec<Json> {
    body["output"]["message"]["content"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn text_of(blocks: &[Json]) -> String {
    blocks.iter().filter_map(|b| b["text"].as_str()).collect()
}

fn usage(body: &Json) -> (i64, i64) {
    (
        body["usage"]["inputTokens"].as_i64().unwrap_or(0),
        body["usage"]["outputTokens"].as_i64().unwrap_or(0),
    )
}

/// A successful Converse response's completion.
pub(crate) fn read(endpoint: &Endpoint, body: &Json, wanted: bool) -> Result<Completion, AiError> {
    stopped(body)?;
    let blocks = content(body);
    let (input_tokens, output_tokens) = usage(body);
    let (text, data) = if wanted {
        let answer = blocks
            .iter()
            .find(|b| b["toolUse"]["name"] == ANSWER_TOOL)
            .map(|b| b["toolUse"]["input"].clone())
            .ok_or_else(|| AiError::Invalid("the answer wasn't the JSON asked for".into()))?;
        (answer.to_string(), Some(answer))
    } else {
        (text_of(&blocks), None)
    };
    Ok(Completion {
        text,
        data,
        model: endpoint.model.clone(),
        input_tokens,
        output_tokens,
    })
}

/// A conversation as Converse messages.
fn messages(messages: &[Message]) -> Vec<Json> {
    messages
        .iter()
        .map(|m| match m {
            Message::User { text } => json!({ "role": "user", "content": [{ "text": text }] }),
            Message::Assistant { raw, .. } => raw.clone(),
            Message::ToolResults { results } => json!({
                "role": "user",
                "content": results.iter().map(|r| json!({ "toolResult": {
                    "toolUseId": r.id,
                    "content": [{ "text": r.content }],
                    "status": if r.is_error { "error" } else { "success" },
                } })).collect::<Vec<_>>(),
            }),
        })
        .collect()
}

/// The Converse request for a chat turn.
pub(crate) fn chat(
    endpoint: &Endpoint,
    system: Option<&str>,
    conversation: &[Message],
    tools: &[ToolDef],
    max_tokens: u32,
) -> Result<Http, AiError> {
    let mut body = json!({
        "messages": messages(conversation),
        "inferenceConfig": { "maxTokens": max_tokens },
    });
    if let Some(system) = system {
        body["system"] = json!([{ "text": system }]);
    }
    if !tools.is_empty() {
        body["toolConfig"] = json!({ "tools": tools.iter().map(|t| json!({ "toolSpec": {
            "name": t.name, "description": t.description, "inputSchema": { "json": t.input_schema },
        } })).collect::<Vec<_>>() });
    }
    Ok(Http {
        url: converse_url(endpoint)?,
        headers: Vec::new(),
        body,
    })
}

/// The assistant turn in a successful Converse response.
pub(crate) fn read_turn(endpoint: &Endpoint, body: &Json) -> Result<Turn, AiError> {
    match body["stopReason"].as_str() {
        Some("guardrail_intervened") => {
            return Err(AiError::Refused("a Bedrock guardrail".into()));
        }
        Some("content_filtered") => {
            return Err(AiError::Refused("the provider's content filter".into()));
        }
        _ => {}
    }
    let blocks = content(body);
    let tool_calls = blocks
        .iter()
        .filter_map(|b| b.get("toolUse"))
        .map(|t| ToolCall {
            id: t["toolUseId"].as_str().unwrap_or_default().to_owned(),
            name: t["name"].as_str().unwrap_or_default().to_owned(),
            input: t["input"].clone(),
        })
        .collect();
    let (input_tokens, output_tokens) = usage(body);
    Ok(Turn {
        message: Message::Assistant {
            text: text_of(&blocks),
            tool_calls,
            raw: json!({ "role": "assistant", "content": blocks }),
        },
        model: endpoint.model.clone(),
        input_tokens,
        output_tokens,
    })
}

/// An embeddings model family: each has its own `InvokeModel` body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EmbedFamily {
    /// Amazon Titan Text Embeddings (v1, v2) and Titan Multimodal: one
    /// text per call, `{"inputText": …}`.
    Titan,
    /// Cohere Embed v3 (English, Multilingual): up to 96 texts per call,
    /// at most 2,048 characters each.
    CohereV3,
    /// Cohere Embed v4: like v3, with longer texts.
    CohereV4,
}

/// The family of an embeddings model id (a foundation model, an inference
/// profile such as `us.cohere.embed-v4:0`, or an ARN naming one).
pub(crate) fn embed_family(model: &str) -> Option<EmbedFamily> {
    let model = model.trim().to_ascii_lowercase();
    if model.contains("amazon.titan-embed") {
        Some(EmbedFamily::Titan)
    } else if model.contains("cohere.embed-v4") {
        Some(EmbedFamily::CohereV4)
    } else if model.contains("cohere.embed-") {
        Some(EmbedFamily::CohereV3)
    } else {
        None
    }
}

/// The longest text sent, in characters (Titan v2 takes 50,000; Cohere v3
/// 2,048; v4 128k tokens). Longer texts are cut, as other providers'
/// token limits cut them.
const fn embed_chars(family: EmbedFamily) -> usize {
    match family {
        EmbedFamily::Titan => 50_000,
        EmbedFamily::CohereV3 => 2_048,
        EmbedFamily::CohereV4 => 200_000,
    }
}

fn cut(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .map_or(text, |(i, _)| &text[..i])
}

/// The `InvokeModel` requests embedding `inputs`: one per text for Titan,
/// one for all of them for Cohere.
pub(crate) fn embed_requests(
    endpoint: &Endpoint,
    inputs: &[String],
    input_type: crate::embed::InputType,
) -> Result<Vec<Http>, AiError> {
    let model = endpoint.model.trim();
    if model.is_empty() {
        return Err(AiError::Invalid("choose a Bedrock embeddings model".into()));
    }
    let family = embed_family(model).ok_or_else(|| {
        AiError::Invalid(format!(
            "{model:?} isn't an embeddings model Huxley can call on Bedrock: use Amazon Titan Text Embeddings or Cohere Embed"
        ))
    })?;
    let url = format!("{}/model/{}/invoke", base(endpoint, "")?, segment(model));
    let limit = embed_chars(family);
    let request = |body: Json| Http {
        url: url.clone(),
        headers: Vec::new(),
        body,
    };
    Ok(match family {
        EmbedFamily::Titan => inputs
            .iter()
            .map(|text| request(json!({ "inputText": cut(text, limit) })))
            .collect(),
        EmbedFamily::CohereV3 | EmbedFamily::CohereV4 => {
            let texts: Vec<&str> = inputs.iter().map(|t| cut(t, limit)).collect();
            vec![request(json!({
                "texts": texts,
                "input_type": match input_type {
                    crate::embed::InputType::Document => "search_document",
                    crate::embed::InputType::Query => "search_query",
                },
                "truncate": "END",
                "embedding_types": ["float"],
            }))]
        }
    })
}

fn floats(value: &Json) -> Option<Vec<f32>> {
    let values = value.as_array()?;
    let out: Vec<f32> = values
        .iter()
        .filter_map(Json::as_f64)
        .map(|v| {
            #[allow(clippy::cast_possible_truncation)]
            let v = v as f32;
            v
        })
        .collect();
    (!out.is_empty() && out.len() == values.len()).then_some(out)
}

/// The vectors in an `InvokeModel` embeddings response, and the input
/// tokens it reports (`header_tokens`: Bedrock's
/// `x-amzn-bedrock-input-token-count`, for models whose body doesn't say).
pub(crate) fn read_embeddings(
    body: &Json,
    header_tokens: Option<i64>,
) -> Result<(Vec<Vec<f32>>, i64), AiError> {
    let bad = || AiError::Invalid("an embedding wasn't a list of numbers".into());
    if !body["embedding"].is_null() {
        let vector = floats(&body["embedding"]).ok_or_else(bad)?;
        let tokens = body["inputTextTokenCount"]
            .as_i64()
            .or(header_tokens)
            .unwrap_or(0);
        return Ok((vec![vector], tokens));
    }
    // Cohere: a list of vectors, or by type (`embedding_types`).
    let list = if body["embeddings"].is_array() {
        &body["embeddings"]
    } else {
        &body["embeddings"]["float"]
    };
    let vectors = list
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .map(|v| floats(v).ok_or_else(bad))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((vectors, header_tokens.unwrap_or(0)))
}

/// Embeds `inputs` through `InvokeModel`, signed with `key`.
pub(crate) async fn embed(
    http: &reqwest::Client,
    endpoint: &Endpoint,
    key: &str,
    inputs: &[String],
    input_type: crate::embed::InputType,
) -> Result<crate::embed::Embeddings, AiError> {
    let mut vectors = Vec::with_capacity(inputs.len());
    let mut tokens = 0;
    for request in embed_requests(endpoint, inputs, input_type)? {
        let call = signed(
            http,
            endpoint,
            key,
            reqwest::Method::POST,
            &request.url,
            Some(&request.body),
        )?
        .timeout(crate::provider::TIMEOUT);
        let response = call
            .send()
            .await
            .map_err(|e| AiError::Network(e.to_string()))?;
        let status = response.status().as_u16();
        let header_tokens = response
            .headers()
            .get("x-amzn-bedrock-input-token-count")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let body: Json = response.json().await.unwrap_or(Json::Null);
        if !(200..300).contains(&status) {
            return Err(crate::provider::failure(endpoint.kind, status, &body));
        }
        let (got, used) = read_embeddings(&body, header_tokens)?;
        vectors.extend(got);
        tokens += used;
    }
    if vectors.len() != inputs.len() {
        return Err(AiError::Invalid(format!(
            "asked for {} embeddings, got {}",
            inputs.len(),
            vectors.len()
        )));
    }
    Ok(crate::embed::Embeddings {
        vectors,
        model: endpoint.model.clone(),
        tokens,
    })
}

/// Bedrock's control plane, where models are listed: the runtime host's
/// `bedrock-runtime` swapped for `bedrock` (another URL, such as a proxy
/// or a test server, is used as it is).
fn control_plane(endpoint: &Endpoint) -> Result<String, AiError> {
    let runtime = base(endpoint, "")?;
    Ok(match url::Url::parse(&runtime) {
        Ok(mut url) => {
            let host = url.host_str().unwrap_or_default().to_owned();
            let swapped = host
                .split('.')
                .map(|l| match l {
                    "bedrock-runtime" => "bedrock",
                    "bedrock-runtime-fips" => "bedrock-fips",
                    other => other,
                })
                .collect::<Vec<_>>()
                .join(".");
            if swapped != host {
                let _ = url.set_host(Some(&swapped));
            }
            url.as_str().trim_end_matches('/').to_owned()
        }
        Err(_) => runtime,
    })
}

/// The list requests: chat and embeddings foundation models, then
/// inference profiles.
pub(crate) fn list_urls(endpoint: &Endpoint) -> Result<[String; 3], AiError> {
    let at = control_plane(endpoint)?;
    Ok([
        format!("{at}/foundation-models?byOutputModality=TEXT"),
        format!("{at}/foundation-models?byOutputModality=EMBEDDING"),
        format!("{at}/inference-profiles?maxResults=1000"),
    ])
}

/// The models in a list response: foundation models callable on demand,
/// and inference profiles (newer models are called only through one, e.g.
/// `us.anthropic.…`). Embeddings models are listed only from the families
/// Huxley can call ([`embed_family`]).
pub(crate) fn read_models(body: &Json) -> Vec<Model> {
    let mut out = Vec::new();
    for m in body["modelSummaries"].as_array().into_iter().flatten() {
        let on_demand = m["inferenceTypesSupported"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t == "ON_DEMAND"));
        let outputs = m["outputModalities"].as_array();
        let embeds = outputs.is_some_and(|o| o.iter().any(|o| o == "EMBEDDING"));
        let chats = !embeds && outputs.is_none_or(|o| o.iter().any(|o| o == "TEXT"));
        let Some(id) = m["modelId"].as_str().filter(|_| on_demand) else {
            continue;
        };
        let purpose = if chats {
            Use::Chat
        } else if embeds && embed_family(id).is_some() {
            Use::Embeddings
        } else {
            continue;
        };
        out.push(Model {
            id: id.to_owned(),
            purpose,
            label: m["modelName"].as_str().map(str::to_owned),
        });
    }
    for p in body["inferenceProfileSummaries"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(id) = p["inferenceProfileId"].as_str() {
            let purpose = if embed_family(id).is_some() {
                Use::Embeddings
            } else if id.contains("embed") {
                continue;
            } else {
                Use::Chat
            };
            out.push(Model {
                id: id.to_owned(),
                purpose,
                label: p["inferenceProfileName"].as_str().map(str::to_owned),
            });
        }
    }
    out.retain(|m| !m.id.is_empty() && m.id.len() <= 200);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::ToolResult;
    use crate::provider::ProviderKind;

    fn endpoint() -> Endpoint {
        Endpoint {
            kind: ProviderKind::Bedrock,
            model: "us.anthropic.claude-opus-5-5-v1:0".into(),
            base_url: Some("https://bedrock-runtime.eu-west-2.amazonaws.com".into()),
            deployment: None,
            region: Some("eu-west-2".into()),
        }
    }

    /// AWS's Signature Version 4 test suite, `get-vanilla`.
    #[test]
    fn signatures_match_the_aws_test_suite() {
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_mins(24_015_636); // 2015-08-30T12:36:00Z
        let key = AccessKey {
            id: "AKIDEXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            token: None,
        };
        let headers = signature(
            "GET",
            "https://example.amazonaws.com/",
            &[],
            b"",
            &key,
            "us-east-1",
            "service",
            time,
        )
        .unwrap();
        let get = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("x-amz-date"), Some("20150830T123600Z"));
        assert_eq!(
            get("authorization"),
            Some(
                "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
                 SignedHeaders=host;x-amz-date, \
                 Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
            )
        );
    }

    #[test]
    fn keys_are_an_access_key_or_an_api_key() {
        let Ok(Credential::Signed(key)) = credential("AKIA1:abc/def+g") else {
            panic!("an access key");
        };
        assert_eq!(
            (key.id, key.secret, key.token),
            ("AKIA1", "abc/def+g", None)
        );
        let Ok(Credential::Signed(key)) = credential("ASIA1:abc:tok/en=") else {
            panic!("a temporary key");
        };
        assert_eq!(key.token, Some("tok/en="));
        assert!(matches!(
            credential("Bearer ABSKQmVkcm9jaw=="),
            Ok(Credential::ApiKey("ABSKQmVkcm9jaw=="))
        ));
        for bad in ["only-a-secret", ":secret", "", "a:b:c:d", "Bearer ", "a::t"] {
            assert!(credential(bad).is_err(), "{bad}");
        }
    }

    /// AWS's Signature Version 4 test suite, `get-vanilla` with a session
    /// token (`post-sts-token/post-sts-header-after`): the token is signed.
    #[test]
    fn temporary_keys_sign_their_session_token() {
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_mins(24_015_636);
        let key = AccessKey {
            id: "AKIDEXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            token: Some(
                "AQoDYXdzEPT//////////wEXAMPLEtc764bNrC9SAPBSM22wDOk4x4HIZ8j4FZTwdQWLWsKWHGBuFqwAeMicRXmxfpSPfIeoIYRqTflfKD8YUuwthAx7mSEI/qkPpKPi/kMcGdQrmGdeehM4IC1NtBmUpp2wUE8phUZampKsburEDy0KPkyQDYwT7WZ0wq5VSXDvp75YU9HFvlRd8Tx6q6fE8YQcHNVXAkiY9q6d+xo0rKwT38xVqr7ZD0u0iPPkUL64lIZbqBAz+scqKmlzm8FDrypNC9Yjc8fPOLn9FX9KSYvKTr4rvx3iSIlTJabIQwj2ICCR/oLxBA==",
            ),
        };
        let headers = signature(
            "GET",
            "https://example.amazonaws.com/",
            &[],
            b"",
            &key,
            "us-east-1",
            "service",
            time,
        )
        .unwrap();
        let get = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("x-amz-security-token"), key.token);
        assert!(
            get("authorization")
                .unwrap()
                .contains("SignedHeaders=host;x-amz-date;x-amz-security-token")
        );
    }

    #[test]
    fn prompts_become_converse_requests() {
        let request = Request {
            system: Some("Be brief.".into()),
            prompt: "Read it".into(),
            schema: Some(json!({ "type": "object" })),
            max_tokens: 100,
            attachment: Some(Attachment {
                media_type: "image/jpeg".into(),
                base64: "/9j/".into(),
            }),
        };
        let Http { url, body, .. } = build(&endpoint(), &request, 100).unwrap();
        assert_eq!(
            url,
            "https://bedrock-runtime.eu-west-2.amazonaws.com/model/us.anthropic.claude-opus-5-5-v1%3A0/converse"
        );
        assert_eq!(body["system"][0]["text"], "Be brief.");
        assert_eq!(body["inferenceConfig"]["maxTokens"], 100);
        let content = &body["messages"][0]["content"];
        assert_eq!(content[0]["image"]["format"], "jpeg");
        assert_eq!(content[0]["image"]["source"]["bytes"], "/9j/");
        assert_eq!(content[1]["text"], "Read it");
        assert_eq!(body["toolConfig"]["toolChoice"]["tool"]["name"], "answer");
        assert_eq!(
            body["toolConfig"]["tools"][0]["toolSpec"]["inputSchema"]["json"]["type"],
            "object"
        );
    }

    #[test]
    fn answers_and_stops_are_read() {
        let ok = json!({ "output": { "message": { "role": "assistant", "content": [{ "text": "Hello" }] } },
                         "stopReason": "end_turn", "usage": { "inputTokens": 7, "outputTokens": 2 } });
        let done = read(&endpoint(), &ok, false).unwrap();
        assert_eq!(done.text, "Hello");
        assert_eq!((done.input_tokens, done.output_tokens), (7, 2));
        let structured = json!({ "output": { "message": { "role": "assistant", "content": [
            { "toolUse": { "toolUseId": "t1", "name": "answer", "input": { "label": "spam" } } }] } },
            "stopReason": "tool_use", "usage": {} });
        assert_eq!(
            read(&endpoint(), &structured, true).unwrap().data,
            Some(json!({ "label": "spam" }))
        );
        assert!(matches!(
            read(&endpoint(), &ok, true),
            Err(AiError::Invalid(_))
        ));
        assert_eq!(
            read(&endpoint(), &json!({ "stopReason": "max_tokens" }), false),
            Err(AiError::Truncated)
        );
        assert!(matches!(
            read(
                &endpoint(),
                &json!({ "stopReason": "guardrail_intervened" }),
                false
            ),
            Err(AiError::Refused(_))
        ));
    }

    #[test]
    fn chats_with_tools_round_trip() {
        let tools = [ToolDef {
            name: "find_ticket".into(),
            description: "Finds a ticket".into(),
            input_schema: json!({ "type": "object" }),
        }];
        let response = json!({ "output": { "message": { "role": "assistant", "content": [
            { "text": "Looking." },
            { "toolUse": { "toolUseId": "tu1", "name": "find_ticket", "input": { "q": "vpn" } } }] } },
            "stopReason": "tool_use", "usage": { "inputTokens": 3, "outputTokens": 4 } });
        let turn = read_turn(&endpoint(), &response).unwrap();
        assert_eq!(turn.tool_calls()[0].input, json!({ "q": "vpn" }));
        let conversation = [
            Message::User {
                text: "Find the VPN ticket".into(),
            },
            turn.message,
            Message::ToolResults {
                results: vec![ToolResult {
                    id: "tu1".into(),
                    content: "T-1".into(),
                    is_error: false,
                }],
            },
        ];
        let Http { body, .. } =
            chat(&endpoint(), Some("Help."), &conversation, &tools, 500).unwrap();
        let sent = &body["messages"];
        assert_eq!(sent[0]["content"][0]["text"], "Find the VPN ticket");
        // The assistant's message goes back as it came.
        assert_eq!(sent[1], response["output"]["message"]);
        assert_eq!(sent[2]["content"][0]["toolResult"]["toolUseId"], "tu1");
        assert_eq!(sent[2]["content"][0]["toolResult"]["status"], "success");
        assert_eq!(
            body["toolConfig"]["tools"][0]["toolSpec"]["name"],
            "find_ticket"
        );
        assert_eq!(body["system"][0]["text"], "Help.");
    }

    #[test]
    fn models_are_listed_from_the_control_plane() {
        let [models, embeddings, profiles] = list_urls(&endpoint()).unwrap();
        assert!(embeddings.ends_with("byOutputModality=EMBEDDING"));
        assert_eq!(
            models,
            "https://bedrock.eu-west-2.amazonaws.com/foundation-models?byOutputModality=TEXT"
        );
        assert!(profiles.starts_with("https://bedrock.eu-west-2.amazonaws.com/inference-profiles"));
        let mut local = endpoint();
        local.base_url = Some("http://127.0.0.1:9000/".into());
        assert!(
            list_urls(&local).unwrap()[0].starts_with("http://127.0.0.1:9000/foundation-models")
        );

        let listed = read_models(&json!({ "modelSummaries": [
            { "modelId": "amazon.nova-pro-v1:0", "modelName": "Nova Pro",
              "outputModalities": ["TEXT"], "inferenceTypesSupported": ["ON_DEMAND"] },
            { "modelId": "anthropic.claude-opus-5-5-v1:0", "outputModalities": ["TEXT"],
              "inferenceTypesSupported": ["INFERENCE_PROFILE"] }
        ] }));
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].label.as_deref(), Some("Nova Pro"));
        let listed = read_models(&json!({ "inferenceProfileSummaries": [
            { "inferenceProfileId": "us.anthropic.claude-opus-5-5-v1:0", "inferenceProfileName": "US Claude Opus" }
        ] }));
        assert_eq!(listed[0].id, "us.anthropic.claude-opus-5-5-v1:0");
    }

    #[test]
    fn embeddings_take_each_model_familys_body() {
        use crate::embed::InputType;
        let texts = vec!["printer jam".to_owned(), "vpn down".to_owned()];
        let mut titan = endpoint();
        titan.model = "amazon.titan-embed-text-v2:0".into();
        let requests = embed_requests(&titan, &texts, InputType::Query).unwrap();
        assert_eq!(requests.len(), 2, "Titan embeds one text per call");
        assert_eq!(
            requests[0].url,
            "https://bedrock-runtime.eu-west-2.amazonaws.com/model/amazon.titan-embed-text-v2%3A0/invoke"
        );
        assert_eq!(requests[1].body, json!({ "inputText": "vpn down" }));

        let mut cohere = endpoint();
        cohere.model = "us.cohere.embed-v4:0".into();
        let requests = embed_requests(&cohere, &texts, InputType::Document).unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body["texts"], json!(texts));
        assert_eq!(requests[0].body["input_type"], "search_document");
        assert_eq!(requests[0].body["embedding_types"], json!(["float"]));
        cohere.model = "cohere.embed-multilingual-v3".into();
        let long = vec!["é".repeat(3000)];
        let requests = embed_requests(&cohere, &long, InputType::Query).unwrap();
        assert_eq!(requests[0].body["input_type"], "search_query");
        assert_eq!(
            requests[0].body["texts"][0]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            2048,
            "Cohere v3 texts are cut to 2,048 characters"
        );

        let mut other = endpoint();
        other.model = "amazon.nova-pro-v1:0".into();
        assert!(embed_requests(&other, &texts, InputType::Query).is_err());
    }

    #[test]
    fn embeddings_responses_are_read() {
        let (vectors, tokens) = read_embeddings(
            &json!({ "embedding": [0.5, -0.25], "inputTextTokenCount": 3 }),
            None,
        )
        .unwrap();
        assert_eq!((vectors, tokens), (vec![vec![0.5, -0.25]], 3));
        let (vectors, tokens) = read_embeddings(
            &json!({ "id": "x", "response_type": "embeddings_by_type",
                     "embeddings": { "float": [[1.0, 0.0], [0.0, 1.0]] } }),
            Some(9),
        )
        .unwrap();
        assert_eq!(vectors.len(), 2);
        assert_eq!(tokens, 9);
        let (vectors, _) = read_embeddings(&json!({ "embeddings": [[1.0], [2.0]] }), None).unwrap();
        assert_eq!(vectors, vec![vec![1.0], vec![2.0]]);
        assert!(read_embeddings(&json!({ "embedding": ["x"] }), None).is_err());
        assert!(read_embeddings(&json!({}), None).is_err());
    }

    #[test]
    fn embeddings_models_are_listed_by_family() {
        let listed = read_models(&json!({ "modelSummaries": [
            { "modelId": "amazon.titan-embed-text-v2:0", "outputModalities": ["EMBEDDING"],
              "inferenceTypesSupported": ["ON_DEMAND"] },
            { "modelId": "amazon.nova-2-multimodal-embeddings-v1:0", "outputModalities": ["EMBEDDING"],
              "inferenceTypesSupported": ["ON_DEMAND"] }
        ], "inferenceProfileSummaries": [
            { "inferenceProfileId": "us.cohere.embed-v4:0" },
            { "inferenceProfileId": "us.twelvelabs.marengo-embed-2-7-v1:0" }
        ] }));
        let got: Vec<(&str, Use)> = listed.iter().map(|m| (m.id.as_str(), m.purpose)).collect();
        assert_eq!(
            got,
            [
                ("amazon.titan-embed-text-v2:0", Use::Embeddings),
                ("us.cohere.embed-v4:0", Use::Embeddings)
            ]
        );
    }
}
