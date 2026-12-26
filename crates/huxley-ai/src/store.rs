//! The AI call log, and [`Ai`]: calls for organizations through AI
//! provider integrations (ADR-140), budgeted per connection and logged.

use huxley_crypto::Crypto;
use huxley_db::{OrgScope, begin_scoped};
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::provider::{self, AiError, Completion, Endpoint, Request};

/// What a provider is for: answering (chat, structured output, tools) or
/// embeddings.
pub use huxley_integrations::ai::Use;

/// A logged call.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiCall)]
pub struct CallView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub feature: String,
    pub run_id: Option<Uuid>,
    pub model: String,
    /// The AI provider's integration key and the connection's, when they
    /// still exist.
    pub integration: Option<String>,
    pub connection: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub outcome: String,
    pub error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Recent calls made for `org_id`.
pub async fn calls(
    conn: &mut PgConnection,
    org_id: Uuid,
    limit: i64,
) -> sqlx::Result<Vec<CallView>> {
    sqlx::query_as(
        "SELECT a.id, a.org_id, a.feature, a.run_id, a.model, i.key AS integration, c.key AS connection, \
                a.input_tokens, a.output_tokens, a.outcome, a.error, a.created_at \
           FROM ai_calls a \
           LEFT JOIN integrations i ON i.id = a.integration_id \
           LEFT JOIN connections c ON c.id = a.connection_id \
          WHERE a.org_id = $1 ORDER BY a.created_at DESC LIMIT $2",
    )
    .bind(org_id)
    .bind(limit.clamp(1, 500))
    .fetch_all(conn)
    .await
}

/// Makes AI calls for organizations: resolves the AI model choice to a
/// connection, checks its budget, calls the provider, and logs the call.
#[derive(Debug, Clone)]
pub struct Ai {
    pub(crate) db: PgPool,
    pub(crate) crypto: Crypto,
    pub(crate) http: reqwest::Client,
    /// AWS credentials for Bedrock: the server's own role, STS.
    pub(crate) aws: std::sync::Arc<crate::aws::AwsConfig>,
}

/// What a successful call used.
#[derive(Debug, Clone, Copy)]
struct Usage<'a> {
    model: &'a str,
    input: i64,
    output: i64,
}

/// What a call is counted against: an AI provider integration's
/// connection (ADR-140).
#[derive(Debug, Clone)]
pub(crate) struct Billing {
    pub(crate) integration_id: Uuid,
    pub(crate) connection_id: Uuid,
    /// The model asked for (logged when the call fails).
    pub(crate) model: String,
}

/// An endpoint and its key, or why the call can't be made now.
pub(crate) type Ready = Result<(Endpoint, String), AiError>;

/// What a call is for, for the log.
#[derive(Debug, Clone, Copy)]
pub struct Purpose<'a> {
    pub feature: &'a str,
    pub run_id: Option<Uuid>,
}

impl Ai {
    /// `http` is used for every call (e.g. a client enforcing an egress policy).
    pub fn new(db: PgPool, crypto: Crypto, http: reqwest::Client) -> Self {
        Self {
            db,
            crypto,
            http,
            aws: std::sync::Arc::default(),
        }
    }

    /// Uses `config` for Bedrock's AWS credentials (whether connections may
    /// use the server's own role, the STS endpoint).
    #[must_use]
    pub fn with_aws(mut self, config: std::sync::Arc<crate::aws::AwsConfig>) -> Self {
        self.aws = config;
        self
    }

    async fn log(
        &self,
        org_id: Uuid,
        billing: &Billing,
        purpose: Purpose<'_>,
        result: Result<Usage<'_>, &AiError>,
    ) -> Result<(), AiError> {
        let (outcome, error, model, input, output) = match result {
            Ok(usage) => (
                "ok",
                None,
                usage.model.to_owned(),
                usage.input,
                usage.output,
            ),
            Err(e) => {
                let outcome = match e {
                    AiError::Refused(_) => "refused",
                    AiError::OverBudget { .. } => "over_budget",
                    _ => "failed",
                };
                (outcome, Some(e.to_string()), billing.model.clone(), 0, 0)
            }
        };
        let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        sqlx::query(
            "INSERT INTO ai_calls (id, org_id, feature, run_id, model, input_tokens, output_tokens, outcome, error, \
                                   integration_id, connection_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(huxley_core::new_id())
        .bind(org_id)
        .bind(purpose.feature)
        .bind(purpose.run_id)
        .bind(model)
        .bind(input)
        .bind(output)
        .bind(outcome)
        .bind(error)
        .bind(billing.integration_id)
        .bind(billing.connection_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| internal(&e))?;
        if input + output > 0 {
            // A failed alert mustn't lose the call's log line.
            sqlx::query("SAVEPOINT budget_alerts")
                .execute(&mut *tx)
                .await
                .map_err(|e| internal(&e))?;
            if let Err(e) = crate::budget::check_alerts(&mut tx, billing.connection_id).await {
                tracing::warn!(error = %e, connection = %billing.connection_id, "checking AI budget alerts failed");
                sqlx::query("ROLLBACK TO SAVEPOINT budget_alerts")
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| internal(&e))?;
            }
        }
        tx.commit().await.map_err(|e| internal(&e))?;
        Ok(())
    }

    /// Calls the AI the platform uses at `org_id` without a workflow
    /// (Settings → AI's chat choice, else the `ai_model` variable) with
    /// `request`, optionally with another `model`. Every call is logged.
    pub async fn complete(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        model: Option<&str>,
        request: &Request,
    ) -> Result<Completion, AiError> {
        let (billing, ready) = self.platform(org_id, Use::Chat, model).await?;
        self.complete_on(org_id, purpose, &billing, ready, request)
            .await
    }

    pub(crate) async fn complete_on(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        billing: &Billing,
        ready: Ready,
        request: &Request,
    ) -> Result<Completion, AiError> {
        let result = match ready {
            Ok((endpoint, key)) => provider::complete(&self.http, &endpoint, &key, request).await,
            Err(e) => Err(e),
        };
        let usage = result.as_ref().map(|c| Usage {
            model: &c.model,
            input: c.input_tokens,
            output: c.output_tokens,
        });
        self.log(org_id, billing, purpose, usage).await?;
        result
    }

    /// The next assistant turn of a conversation with tools, through the
    /// AI the platform uses at `org_id`. Logged and budgeted like any call. With
    /// `on_text`, the turn is streamed and the text reaches it as it's
    /// written; the turn is the same either way.
    pub async fn turn(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        system: Option<&str>,
        messages: &[crate::chat::Message],
        tools: &[crate::chat::ToolDef],
        on_text: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<crate::chat::Turn, AiError> {
        let (billing, ready) = self.platform(org_id, Use::Chat, None).await?;
        self.turn_on(
            org_id, purpose, &billing, ready, system, messages, tools, on_text,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn turn_on(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        billing: &Billing,
        ready: Ready,
        system: Option<&str>,
        messages: &[crate::chat::Message],
        tools: &[crate::chat::ToolDef],
        on_text: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> Result<crate::chat::Turn, AiError> {
        let result = match (ready, on_text) {
            (Ok((endpoint, key)), None) => {
                crate::chat::turn(&self.http, &endpoint, &key, system, messages, tools, 0).await
            }
            (Ok((endpoint, key)), Some(on_text)) => {
                crate::chat::turn_streaming(
                    &self.http, &endpoint, &key, system, messages, tools, 0, on_text,
                )
                .await
            }
            (Err(e), _) => Err(e),
        };
        let usage = result.as_ref().map(|t| Usage {
            model: &t.model,
            input: t.input_tokens,
            output: t.output_tokens,
        });
        self.log(org_id, billing, purpose, usage).await?;
        result
    }

    /// Embeds `inputs` (1 to [`crate::embed::MAX_BATCH`]) with the
    /// embeddings choice in Settings → AI at `org_id` (its own or the
    /// nearest above). Logged and budgeted like any call.
    pub async fn embed(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        inputs: &[String],
        input_type: crate::embed::InputType,
    ) -> Result<crate::embed::Embeddings, AiError> {
        let (billing, ready) = self.platform(org_id, Use::Embeddings, None).await?;
        self.embed_on(org_id, purpose, &billing, ready, inputs, input_type)
            .await
    }

    pub(crate) async fn embed_on(
        &self,
        org_id: Uuid,
        purpose: Purpose<'_>,
        billing: &Billing,
        ready: Ready,
        inputs: &[String],
        input_type: crate::embed::InputType,
    ) -> Result<crate::embed::Embeddings, AiError> {
        let result = match ready {
            Ok((endpoint, key)) => {
                crate::embed::embed(&self.http, &endpoint, &key, inputs, input_type).await
            }
            Err(e) => Err(e),
        };
        let usage = result.as_ref().map(|e| Usage {
            model: &e.model,
            input: e.tokens,
            output: 0,
        });
        self.log(org_id, billing, purpose, usage).await?;
        result
    }
}
