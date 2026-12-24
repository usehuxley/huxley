//! Calls through AI provider integrations (ADR-140): an AI model choice
//! (integration, connection, model) is resolved from an organization to a
//! connection, its key and budget, and called like any provider.

use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::ai::{self as ai_integration, Choice, Model, Profile, Use};
use huxley_integrations::connections::{self, ResolvedAuth};
use serde::Serialize;
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::provider::{AiError, Completion, Endpoint, Request};
use crate::store::{Ai, Billing, Purpose, Ready};

/// A choice resolved from an organization.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub integration_id: Uuid,
    pub integration_key: String,
    pub connection_id: Uuid,
    pub profile: Profile,
    pub model: String,
}

fn choice_error(message: impl Into<String>) -> AiError {
    AiError::Choice(message.into())
}

/// What `choice` means from `org_id`, for `purpose`.
pub async fn resolve(
    conn: &mut PgConnection,
    org_id: Uuid,
    choice: &Choice,
    purpose: Use,
) -> Result<Resolved, AiError> {
    let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
    let key = &choice.integration;
    let (integration_id, profile) = match ai_integration::find(&mut *conn, org_id, key)
        .await
        .map_err(|e| internal(&e))?
    {
        Some(Ok(found)) => found,
        Some(Err(())) => {
            return Err(choice_error(format!(
                "the integration {key:?} isn't an AI provider"
            )));
        }
        None => {
            return Err(choice_error(format!(
                "no AI provider {key:?} here or above: add it in Integrations"
            )));
        }
    };
    if !profile.provider.can(purpose) {
        return Err(choice_error(match purpose {
            Use::Chat => format!("{} only makes embeddings", profile.provider.label()),
            Use::Embeddings => format!("{} doesn't make embeddings", profile.provider.label()),
        }));
    }
    let connection = choice.connection.as_deref();
    let connection_id = ai_integration::find_connection(
        &mut *conn,
        org_id,
        integration_id,
        connection,
    )
    .await
    .map_err(|e| internal(&e))?
    .ok_or_else(|| {
        choice_error(match connection {
            Some(c) => {
                format!("no connection {c:?} to {key:?} this organization can use")
            }
            None => format!(
                "no connection to {key:?} this organization can use: add one in Integrations"
            ),
        })
    })?;
    let model = choice
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .or_else(|| profile.default_for(purpose))
        .ok_or_else(|| choice_error(format!("choose a model for {key:?}")))?
        .to_owned();
    Ok(Resolved {
        integration_id,
        integration_key: key.clone(),
        connection_id,
        profile,
        model,
    })
}

/// The key a connection's auth gives (an empty one for none).
fn key_of(auth: &ResolvedAuth, optional: bool) -> Result<String, AiError> {
    match auth {
        // An AWS access key (Bedrock): `<access key ID>:<secret access key>`.
        ResolvedAuth::Basic { username, password }
            if !username.trim().is_empty() && !password.is_empty() =>
        {
            Ok(format!("{}:{password}", username.trim()))
        }
        ResolvedAuth::Basic { .. } => Err(choice_error(
            "the AI provider's connection needs an access key ID and a secret access key: set them in Integrations",
        )),
        ResolvedAuth::ApiKey { value, .. } if !value.is_empty() => Ok(value.clone()),
        ResolvedAuth::Bearer { token } if !token.is_empty() => Ok(token.clone()),
        ResolvedAuth::None | ResolvedAuth::ApiKey { .. } | ResolvedAuth::Bearer { .. }
            if optional =>
        {
            Ok(String::new())
        }
        ResolvedAuth::None | ResolvedAuth::ApiKey { .. } | ResolvedAuth::Bearer { .. } => Err(
            choice_error("the AI provider's connection has no API key: set it in Integrations"),
        ),
        _ => Err(choice_error(
            "AI provider connections authenticate with an API key",
        )),
    }
}

/// How a Bedrock connection's key is made (ADR-140).
enum BedrockPlan {
    /// A Bedrock API key.
    ApiKey(String),
    /// AWS credentials, maybe used to assume a role.
    Aws {
        source: crate::aws::Source,
        role: Option<crate::aws::Role>,
    },
}

fn setting<'a>(settings: &'a serde_json::Map<String, Json>, name: &str) -> Option<&'a str> {
    settings
        .get(name)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// What a Bedrock connection's auth and settings mean.
fn bedrock_plan(
    auth: &ResolvedAuth,
    settings: &serde_json::Map<String, Json>,
) -> Result<BedrockPlan, AiError> {
    let role = setting(settings, ai_integration::ROLE_ARN).map(|arn| crate::aws::Role {
        arn: arn.to_owned(),
        external_id: setting(settings, ai_integration::EXTERNAL_ID).map(str::to_owned),
    });
    let source = match auth {
        ResolvedAuth::Bearer { token } if !token.trim().is_empty() => {
            if role.is_some() {
                return Err(choice_error(
                    "a Bedrock API key can't assume a role: use an access key, or clear the role",
                ));
            }
            return Ok(BedrockPlan::ApiKey(token.trim().to_owned()));
        }
        ResolvedAuth::Bearer { .. } => {
            return Err(choice_error(
                "the Amazon Bedrock connection has no API key: set it in Integrations",
            ));
        }
        ResolvedAuth::Basic { username, password }
            if !username.trim().is_empty() && !password.trim().is_empty() =>
        {
            crate::aws::Source::AccessKey {
                id: username.trim().to_owned(),
                secret: password.trim().to_owned(),
            }
        }
        ResolvedAuth::None => crate::aws::Source::Server,
        _ => {
            return Err(choice_error(
                "the Amazon Bedrock connection needs an access key ID and a secret access key: set them in Integrations",
            ));
        }
    };
    Ok(BedrockPlan::Aws { source, role })
}

/// Where to call a resolved choice, through a connection with `base_url`.
fn endpoint(resolved: &Resolved, base_url: &str, model: String) -> Endpoint {
    Endpoint {
        kind: resolved.profile.provider,
        model,
        base_url: Some(base_url.to_owned()),
        deployment: None,
        region: resolved.profile.region.clone(),
    }
}

/// Whether a connection belongs to an MSP (provider) organization: only
/// those may use the server's own AWS role (client organizations use them
/// through shared connections).
async fn owned_by_provider(conn: &mut PgConnection, connection_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT o.kind::text = 'provider' FROM connections c JOIN organizations o ON o.id = c.org_id \
          WHERE c.id = $1",
    )
    .bind(connection_id)
    .fetch_optional(conn)
    .await
    .map(|k: Option<bool>| k.unwrap_or(false))
}

/// A connection's monthly token budget, if it has one.
pub async fn budget(conn: &mut PgConnection, connection_id: Uuid) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("SELECT monthly_token_budget FROM ai_budgets WHERE connection_id = $1")
        .bind(connection_id)
        .fetch_optional(conn)
        .await
}

/// Tokens calls through a connection have used this calendar month (UTC).
pub async fn used_this_month(conn: &mut PgConnection, connection_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT coalesce(sum(input_tokens + output_tokens), 0)::bigint FROM ai_calls \
          WHERE connection_id = $1 AND created_at >= date_trunc('month', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'",
    )
    .bind(connection_id)
    .fetch_one(conn)
    .await
}

/// A model, as offered for a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiModelList)]
pub struct ModelList {
    pub integration: String,
    /// The connection the list is for.
    pub connection_id: Uuid,
    pub connection: String,
    /// The provider's list (as last fetched) and the document's, together.
    pub models: Vec<Model>,
    /// When the provider's list was last fetched (none: never, or the
    /// provider has no list).
    #[serde(with = "time::serde::rfc3339::option")]
    pub fetched_at: Option<OffsetDateTime>,
    /// Why fetching it failed just now, if it did.
    pub error: Option<String>,
}

/// When to fetch a connection's models from the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    Always,
    IfMissing,
    Never,
}

fn merged(profile: &Profile, listed: Vec<Model>) -> Vec<Model> {
    let mut out = profile.models.clone();
    for m in listed {
        if !out.iter().any(|o| o.id == m.id && o.purpose == m.purpose) {
            out.push(m);
        }
    }
    out
}

impl Ai {
    /// The key to call `resolved`'s provider with through `connection`:
    /// for Bedrock, temporary credentials where the connection says so
    /// (`server_role_ok`: the connection's owner may use the server's own
    /// AWS role).
    async fn connection_key(
        &self,
        resolved: &Resolved,
        connection: &connections::Resolved,
        server_role_ok: bool,
    ) -> Result<String, AiError> {
        let provider = resolved.profile.provider;
        if provider != huxley_integrations::ai::Provider::Bedrock {
            return key_of(&connection.auth, provider.key_optional());
        }
        match bedrock_plan(&connection.auth, &connection.settings)? {
            BedrockPlan::ApiKey(token) => Ok(format!("{}{token}", crate::bedrock::API_KEY_PREFIX)),
            BedrockPlan::Aws { source, role } => {
                if source == crate::aws::Source::Server && !server_role_ok {
                    return Err(choice_error(
                        "only connections owned by an MSP organization may use this server's AWS role",
                    ));
                }
                let region =
                    resolved.profile.region.as_deref().ok_or_else(|| {
                        AiError::Invalid("Amazon Bedrock needs an AWS region".into())
                    })?;
                crate::aws::key(
                    &self.http,
                    &self.aws,
                    connection.connection_id,
                    region,
                    &source,
                    role.as_ref(),
                )
                .await
            }
        }
    }

    /// The choice's endpoint and key from `org_id`, or why it can't be
    /// called now (its connection's budget is spent).
    pub(crate) async fn target(
        &self,
        org_id: Uuid,
        choice: &Choice,
        purpose: Use,
    ) -> Result<(Billing, Ready), AiError> {
        let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        let resolved = resolve(&mut tx, org_id, choice, purpose).await?;
        let billing = Billing {
            integration_id: resolved.integration_id,
            connection_id: resolved.connection_id,
            model: resolved.model.clone(),
        };
        let connection =
            connections::resolve_for(&mut tx, &self.crypto, resolved.connection_id, Some(org_id))
                .await;
        let connection = match connection {
            Ok(c) => c,
            Err(e) => {
                tx.commit().await.map_err(|e| internal(&e))?;
                return Ok((
                    billing,
                    Err(choice_error(format!(
                        "the connection to {:?} can't be used: {e}",
                        resolved.integration_key
                    ))),
                ));
            }
        };
        let limit = budget(&mut tx, resolved.connection_id)
            .await
            .map_err(|e| internal(&e))?;
        let used = match limit {
            Some(_) => used_this_month(&mut tx, resolved.connection_id)
                .await
                .map_err(|e| internal(&e))?,
            None => 0,
        };
        let server_role_ok = owned_by_provider(&mut tx, resolved.connection_id)
            .await
            .map_err(|e| internal(&e))?;
        let _ = connections::touch_used(&mut tx, resolved.connection_id).await;
        tx.commit().await.map_err(|e| internal(&e))?;
        if let Some(budget) = limit.filter(|b| used >= *b) {
            return Ok((billing, Err(AiError::OverBudget { used, budget })));
        }
        let ready = self
            .connection_key(&resolved, &connection, server_role_ok)
            .await
            .map(|key| {
                (
                    endpoint(&resolved, &connection.base_url, resolved.model.clone()),
                    key,
                )
            });
        Ok((billing, ready))
    }

    /// Calls the AI provider `choice` names from `org_id` with `request`.
    /// Logged and budgeted like any call.
    pub async fn complete_with(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        choice: &Choice,
        request: &Request,
    ) -> Result<Completion, AiError> {
        let (billing, ready) = self.target(org_id, choice, Use::Chat).await?;
        self.complete_on(org_id, purpose, &billing, ready, request)
            .await
    }

    /// The next assistant turn of a conversation with tools, through the
    /// AI provider `choice` names.
    #[allow(clippy::too_many_arguments)]
    pub async fn turn_with(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        choice: &Choice,
        system: Option<&str>,
        messages: &[crate::chat::Message],
        tools: &[crate::chat::ToolDef],
        on_text: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<crate::chat::Turn, AiError> {
        let (billing, ready) = self.target(org_id, choice, Use::Chat).await?;
        self.turn_on(
            org_id, purpose, &billing, ready, system, messages, tools, on_text,
        )
        .await
    }

    /// Embeds `inputs` with the AI provider `choice` names.
    pub async fn embed_with(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        choice: &Choice,
        inputs: &[String],
        input_type: crate::embed::InputType,
    ) -> Result<crate::embed::Embeddings, AiError> {
        let (billing, ready) = self.target(org_id, choice, Use::Embeddings).await?;
        self.embed_on(org_id, purpose, &billing, ready, inputs, input_type)
            .await
    }

    /// The models offered through the connection `org_id` would use to the
    /// AI provider `integration` (or the one named `connection`): as last
    /// fetched, or fetched now (`fetch`), merged with the document's list.
    #[allow(clippy::too_many_lines)]
    pub async fn models(
        &self,
        org_id: Uuid,
        integration: &str,
        connection: Option<&str>,
        fetch: Fetch,
    ) -> Result<ModelList, AiError> {
        let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
        let choice = Choice {
            integration: integration.to_owned(),
            connection: connection.map(str::to_owned),
            model: Some("-".into()),
        };
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        // Either use will do: this is about the connection.
        let purpose = match ai_integration::find(&mut tx, org_id, integration)
            .await
            .map_err(|e| internal(&e))?
        {
            Some(Ok((_, p))) if !p.provider.chats() => Use::Embeddings,
            _ => Use::Chat,
        };
        let resolved = resolve(&mut tx, org_id, &choice, purpose).await?;
        let (key, owner): (String, Uuid) =
            sqlx::query_as("SELECT key, org_id FROM connections WHERE id = $1")
                .bind(resolved.connection_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| internal(&e))?;
        let cached: Option<(Json, OffsetDateTime)> = sqlx::query_as(
            "SELECT models, fetched_at FROM ai_model_lists WHERE connection_id = $1",
        )
        .bind(resolved.connection_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| internal(&e))?;
        let lists = crate::models::lists(resolved.profile.provider);
        let wanted = lists
            && match fetch {
                Fetch::Always => true,
                Fetch::IfMissing => cached.is_none(),
                Fetch::Never => false,
            };
        let mut list = ModelList {
            integration: integration.to_owned(),
            connection_id: resolved.connection_id,
            connection: key,
            models: Vec::new(),
            fetched_at: None,
            error: None,
        };
        let mut listed: Vec<Model> = cached
            .as_ref()
            .and_then(|(models, _)| serde_json::from_value(models.clone()).ok())
            .unwrap_or_default();
        list.fetched_at = cached.map(|(_, at)| at);
        if wanted {
            let connection = connections::resolve_for(
                &mut tx,
                &self.crypto,
                resolved.connection_id,
                Some(org_id),
            )
            .await;
            let fetched = match connection {
                Ok(connection) => {
                    let server_role_ok = owned_by_provider(&mut tx, resolved.connection_id)
                        .await
                        .map_err(|e| internal(&e))?;
                    match self
                        .connection_key(&resolved, &connection, server_role_ok)
                        .await
                    {
                        Ok(api_key) => {
                            let endpoint = endpoint(&resolved, &connection.base_url, String::new());
                            crate::models::list(&self.http, &endpoint, &api_key).await
                        }
                        Err(e) => Err(e),
                    }
                }
                Err(e) => Err(choice_error(e.to_string())),
            };
            match fetched {
                Ok(models) => {
                    let at: OffsetDateTime = sqlx::query_scalar(
                        "INSERT INTO ai_model_lists (connection_id, org_id, models, fetched_at) \
                         VALUES ($1, $2, $3, now()) \
                         ON CONFLICT (connection_id) DO UPDATE SET models = $3, fetched_at = now() \
                         RETURNING fetched_at",
                    )
                    .bind(resolved.connection_id)
                    .bind(owner)
                    .bind(json!(models))
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| internal(&e))?;
                    listed = models;
                    list.fetched_at = Some(at);
                }
                Err(e) => list.error = Some(e.to_string()),
            }
        }
        tx.commit().await.map_err(|e| internal(&e))?;
        list.models = merged(&resolved.profile, listed);
        Ok(list)
    }
}
