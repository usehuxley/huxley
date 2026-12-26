//! Settings → AI (ADR-140): the AI model choices the platform uses without
//! a workflow (the assistant, Explain with AI, embeddings, …), one per
//! organization and use, inherited down the tree. Chat falls back to the
//! `ai_model` variable.

use huxley_core::RequestContext;
use huxley_crypto::Crypto;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use huxley_integrations::ai::{self as ai_integration, Choice, Provider, Use};
use huxley_integrations::connections::{self, ConnectionInput};
use serde::Serialize;
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::provider::AiError;
use crate::store::{Ai, Billing, Ready};

/// Where a choice in effect comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AiChoiceSource)]
pub enum Source {
    /// Settings → AI, at `org_id`.
    Settings,
    /// The `ai_model` variable (chat only, when Settings has none).
    Variable,
}

/// A choice and where it's set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiSetting)]
pub struct Setting {
    pub choice: Choice,
    pub source: Source,
    /// The organization it's set at.
    pub org_id: Uuid,
    pub org_name: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
}

type Row = (
    String,
    Option<String>,
    Option<String>,
    Uuid,
    String,
    OffsetDateTime,
);

fn setting(row: Row) -> Setting {
    let (integration, connection, model, org_id, org_name, updated_at) = row;
    Setting {
        choice: Choice {
            integration,
            connection,
            model,
        },
        source: Source::Settings,
        org_id,
        org_name,
        updated_at: Some(updated_at),
    }
}

/// `org_id`'s own choice for `purpose`.
pub async fn own(
    conn: &mut PgConnection,
    org_id: Uuid,
    purpose: Use,
) -> sqlx::Result<Option<Setting>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT s.integration, s.connection, s.model, s.org_id, o.name, s.updated_at \
           FROM ai_settings s JOIN organizations o ON o.id = s.org_id \
          WHERE s.org_id = $1 AND s.purpose = $2",
    )
    .bind(org_id)
    .bind(purpose)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(setting))
}

/// The choice in effect at `org_id` for `purpose`: Settings → AI's (its
/// own or the nearest above), else, for chat, the `ai_model` variable.
pub async fn effective(
    conn: &mut PgConnection,
    org_id: Uuid,
    purpose: Use,
) -> sqlx::Result<Option<Setting>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT s.integration, s.connection, s.model, s.org_id, o.name, s.updated_at \
           FROM ai_settings s JOIN organizations o ON o.id = s.org_id \
          WHERE o.path @> (SELECT path FROM organizations WHERE id = $1) AND s.purpose = $2 \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .bind(purpose)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(row) = row {
        return Ok(Some(setting(row)));
    }
    if purpose == Use::Embeddings {
        return Ok(None);
    }
    workflow_default(conn, org_id).await
}

/// The `ai_model` variable in effect at `org_id`, when it's a valid choice.
pub async fn workflow_default(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> sqlx::Result<Option<Setting>> {
    let variables = match huxley_variables::resolve(conn, org_id).await {
        Ok(v) => v,
        Err(huxley_variables::VariableError::Db(e)) => return Err(e),
        Err(_) => return Ok(None),
    };
    Ok(variables
        .into_iter()
        .find(|v| v.key == huxley_variables::DEFAULT_AI_MODEL)
        .and_then(|v| {
            let choice = Choice::from_json(v.value.as_ref()?).ok()?;
            Some(Setting {
                choice,
                source: Source::Variable,
                org_id: v.source.id,
                org_name: v.source.name,
                updated_at: Some(v.updated_at),
            })
        }))
}

/// Sets `org_id`'s choice for `purpose`, once it's checked: the integration
/// is an AI provider that can do it, the organization can use a connection
/// to it, and there's a model (the integration's default when none is
/// given, kept as chosen so a changed default doesn't re-embed).
pub async fn set(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    purpose: Use,
    choice: &Choice,
) -> Result<Setting, AiError> {
    let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
    let resolved = crate::choice::resolve(&mut *conn, org_id, choice, purpose).await?;
    sqlx::query(
        "INSERT INTO ai_settings (org_id, purpose, integration, connection, model, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (org_id, purpose) DO UPDATE \
            SET integration = $3, connection = $4, model = $5, updated_by = $6, updated_at = now()",
    )
    .bind(org_id)
    .bind(purpose)
    .bind(&choice.integration)
    .bind(&choice.connection)
    .bind(&resolved.model)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await
    .map_err(|e| internal(&e))?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("ai.setting_set")
            .org(org_id)
            .details(json!({
                "use": purpose,
                "integration": choice.integration,
                "connection": choice.connection,
                "model": resolved.model,
            })),
    )
    .await
    .map_err(|e| internal(&e))?;
    own(conn, org_id, purpose)
        .await
        .map_err(|e| internal(&e))?
        .ok_or_else(|| AiError::Internal("the setting wasn't saved".into()))
}

/// Removes `org_id`'s own choice for `purpose` (it inherits again).
/// Whether there was one.
pub async fn remove(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    purpose: Use,
) -> sqlx::Result<bool> {
    let removed = sqlx::query("DELETE FROM ai_settings WHERE org_id = $1 AND purpose = $2")
        .bind(org_id)
        .bind(purpose)
        .execute(&mut *conn)
        .await?;
    if removed.rows_affected() == 0 {
        return Ok(false);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("ai.setting_removed")
            .org(org_id)
            .details(json!({ "use": purpose })),
    )
    .await
    .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    Ok(true)
}

/// An AI provider to set up in one go: an integration, a connection with
/// its key (shared below), and the choices that use it. For tests and
/// seeding.
#[derive(Debug, Clone)]
pub struct Provision<'a> {
    pub provider: Provider,
    /// The integration's key (made unique if taken by another document).
    pub key: &'a str,
    pub url: Option<&'a str>,
    /// The API key (none: an OpenAI-compatible server without one).
    pub api_key: Option<&'a str>,
    /// The model for the choices.
    pub model: Option<&'a str>,
    /// A budget that stops calls once it's used up.
    pub monthly_token_budget: Option<i64>,
    /// Settings → AI's choice for this use (and, for chat, the `ai_model`
    /// variable when the organization has none of its own).
    pub uses: &'a [Use],
}

/// What [`provision`] made (or reused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provisioned {
    pub integration_id: Uuid,
    pub integration: String,
    pub connection_id: Uuid,
    pub connection: String,
}

/// The nearest integration at or above `org_id` with `key`: its id, org
/// and current document.
async fn nearest_with_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    key: &str,
) -> sqlx::Result<Option<(Uuid, Uuid, Json)>> {
    sqlx::query_as(
        "SELECT i.id, i.org_id, v.spec FROM integrations i \
           JOIN organizations o ON o.id = i.org_id \
           JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
          WHERE i.key = $1 AND o.path @> (SELECT path FROM organizations WHERE id = $2) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(key)
    .bind(org_id)
    .fetch_optional(conn)
    .await
}

/// The connection's settings and secrets for a provision's key (for AWS
/// keys, `api_key` is `<access key ID>:<secret access key>`).
fn key_fields(
    p: &Provision<'_>,
) -> (
    serde_json::Map<String, Json>,
    std::collections::BTreeMap<String, String>,
) {
    match p.api_key.filter(|k| !k.is_empty()) {
        Some(k) if p.provider.uses_aws_keys() => {
            let (id, secret) = k.split_once(':').unwrap_or(("", k));
            ai_integration::key_fields(p.provider, Some(id), secret)
        }
        Some(k) => ai_integration::key_fields(p.provider, None, k),
        None => Default::default(),
    }
}

/// Sets up an AI provider at `org_id` (see [`Provision`]). An integration
/// with the same key and document at or above it is reused; another with
/// the key gets a suffix (`anthropic-2`).
pub async fn provision(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    org_id: Uuid,
    p: &Provision<'_>,
) -> Result<Provisioned, AiError> {
    let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
    let document = ai_integration::document(&ai_integration::DocumentInput {
        provider: p.provider,
        title: None,
        description: None,
        url: p.url.map(str::to_owned),
        region: None,
        models: Vec::new(),
        default_model: None,
        default_embedding_model: None,
    });
    let mut key = p.key.to_owned();
    let mut n = 1;
    let integration_id = loop {
        let found = nearest_with_key(&mut *conn, org_id, &key)
            .await
            .map_err(|e| internal(&e))?;
        let taken = match found {
            // The same provider at or above: use it.
            Some((id, _, spec)) if spec == document => break id,
            // Another integration has the key here.
            Some((_, owner, _)) => owner == org_id,
            None => false,
        };
        if !taken {
            // (One above with another document is shadowed here and below,
            // as a client's own provider should be.)
            match huxley_integrations::store::create(
                &mut *conn,
                ctx,
                org_id,
                Some(&key),
                &document.to_string(),
            )
            .await
            {
                Ok(created) => break created.summary.id,
                Err(huxley_integrations::store::StoreError::KeyTaken(_)) => {}
                Err(e) => return Err(internal(&e)),
            }
        }
        n += 1;
        if n > 50 {
            return Err(AiError::Internal("no free integration key".into()));
        }
        key = format!("{}-{n}", p.key);
    };
    let (settings, secrets) = key_fields(p);
    let mut connection_key = key.clone();
    let mut m = 1;
    let connection = loop {
        let input = ConnectionInput {
            name: format!("{} key", p.provider.label()),
            key: Some(connection_key.clone()),
            auth_scheme: (!secrets.is_empty()).then(|| ai_integration::SCHEME_KEY.to_owned()),
            secrets: secrets.clone(),
            settings: settings.clone(),
            shared: true,
            ..ConnectionInput::default()
        };
        match connections::create(&mut *conn, crypto, ctx, org_id, integration_id, &input).await {
            Ok(view) => break view,
            Err(connections::ConnectionError::KeyTaken(_)) if m < 50 => {
                m += 1;
                connection_key = format!("{key}-{m}");
            }
            Err(e) => return Err(internal(&e)),
        }
    };
    if let Some(budget) = p.monthly_token_budget {
        sqlx::query(
            "INSERT INTO ai_budgets (connection_id, org_id, monthly_token_budget, stop_at_budget, updated_by) \
             VALUES ($1, $2, $3, true, $4)",
        )
        .bind(connection.id)
        .bind(org_id)
        .bind(budget)
        .bind(ctx.actor.id())
        .execute(&mut *conn)
        .await
        .map_err(|e| internal(&e))?;
    }
    let choice = Choice {
        integration: key.clone(),
        connection: Some(connection.key.clone()),
        model: p.model.map(str::to_owned),
    };
    for purpose in p.uses {
        set(&mut *conn, ctx, org_id, *purpose, &choice).await?;
        if *purpose == Use::Chat {
            default_unless_set(&mut *conn, crypto, ctx, org_id, &choice).await?;
        }
    }
    Ok(Provisioned {
        integration_id,
        integration: key,
        connection_id: connection.id,
        connection: connection.key,
    })
}

/// Sets `org_id`'s `ai_model` variable to `choice` (its model filled in)
/// unless it has its own.
async fn default_unless_set(
    conn: &mut PgConnection,
    crypto: &Crypto,
    ctx: &RequestContext,
    org_id: Uuid,
    choice: &Choice,
) -> Result<(), AiError> {
    let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
    let has_own = huxley_variables::resolve(&mut *conn, org_id)
        .await
        .map_err(|e| internal(&e))?
        .iter()
        .any(|v| v.key == huxley_variables::DEFAULT_AI_MODEL && v.set_here);
    if has_own {
        return Ok(());
    }
    let resolved = crate::choice::resolve(&mut *conn, org_id, choice, Use::Chat).await?;
    let value = json!({
        "integration": choice.integration,
        "connection": choice.connection,
        "model": resolved.model,
    });
    huxley_variables::set(
        &mut *conn,
        ctx,
        crypto,
        org_id,
        huxley_variables::DEFAULT_AI_MODEL,
        &huxley_variables::VariableInput {
            kind: huxley_variables::VariableType::AiModel,
            value,
            description: Some(
                "The AI provider and model AI steps use when they don't name one".into(),
            ),
            locked: false,
        },
    )
    .await
    .map_err(|e| internal(&e))?;
    Ok(())
}

impl Ai {
    /// The choice the platform uses at `org_id` for `purpose` (see
    /// [`effective`]), optionally with another `model`, resolved.
    pub(crate) async fn platform(
        &self,
        org_id: Uuid,
        purpose: Use,
        model: Option<&str>,
    ) -> Result<(Billing, Ready), AiError> {
        let internal = |e: &dyn std::fmt::Display| AiError::Internal(e.to_string());
        let mut tx = begin_scoped(&self.db, &OrgScope::System)
            .await
            .map_err(|e| internal(&e))?;
        let found = effective(&mut tx, org_id, purpose)
            .await
            .map_err(|e| internal(&e))?;
        tx.commit().await.map_err(|e| internal(&e))?;
        let Some(setting) = found else {
            return Err(match purpose {
                Use::Chat => AiError::NotConfigured,
                Use::Embeddings => AiError::NoEmbeddings,
            });
        };
        let mut choice = setting.choice;
        if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
            choice.model = Some(m.to_owned());
        }
        self.target(org_id, &choice, purpose).await
    }
}
