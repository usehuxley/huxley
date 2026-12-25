//! `/api/v1/ai` (design doc §10.1, ADR-031, ADR-140): Settings → AI's
//! choices for the platform's own AI, tests, budgets per connection, and
//! the log of AI calls. Needs `ai:manage` at the organization.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_ai::settings::{self, Setting};
use huxley_ai::store::{self, CallView, Use};
use huxley_ai::{AiError, Choice, Purpose, Request};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/settings",
            get(get_settings).put(set_setting).delete(remove_setting),
        )
        .route("/test", post(test_choice))
        .route("/budgets", get(list_budgets).put(set_budget))
        .route("/calls", get(list_calls))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct OrgQuery {
    pub org_id: Uuid,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct UseQuery {
    pub org_id: Uuid,
    /// `chat` or `embeddings`.
    #[serde(rename = "use")]
    #[param(rename = "use", value_type = Use)]
    pub purpose: Use,
}

/// One use's choice at an organization.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiUseSettings)]
pub struct UseSettings {
    /// This organization's own choice in Settings → AI.
    pub own: Option<Setting>,
    /// The choice in effect: its own, the nearest above, or (chat) the
    /// `ai_model` variable.
    pub effective: Option<Setting>,
}

/// Settings → AI at an organization.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiSettings)]
pub struct Settings {
    /// What the assistant, Explain with AI and other platform features use.
    pub chat: UseSettings,
    /// What search by meaning and similar tickets use.
    pub embeddings: UseSettings,
    /// The `ai_model` variable in effect: what workflow AI steps use when
    /// they don't name a model.
    pub workflow_default: Option<Setting>,
}

async fn settings_at(state: &AppState, org_id: Uuid) -> ApiResult<Settings> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let mut uses = Vec::new();
    for purpose in [Use::Chat, Use::Embeddings] {
        uses.push(UseSettings {
            own: settings::own(&mut tx, org_id, purpose)
                .await
                .map_err(db_err)?,
            effective: settings::effective(&mut tx, org_id, purpose)
                .await
                .map_err(db_err)?,
        });
    }
    let workflow_default = settings::workflow_default(&mut tx, org_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    let embeddings = uses.pop().expect("two uses");
    let chat = uses.pop().expect("two uses");
    Ok(Settings {
        chat,
        embeddings,
        workflow_default,
    })
}

/// Settings → AI at an organization: its own and the effective choices for
/// chat and embeddings, and the workflow default.
#[utoipa::path(get, path = "/api/v1/ai/settings", operation_id = "get_ai_settings", tag = "ai",
    params(OrgQuery), responses((status = 200, body = Settings)))]
pub async fn get_settings(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Settings>> {
    authed
        .require_at(&state, permissions::AI_MANAGE, query.org_id)
        .await?;
    Ok(Json(settings_at(&state, query.org_id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SetAiSettingRequest)]
pub struct SetSettingRequest {
    pub org_id: Uuid,
    #[serde(rename = "use")]
    #[schema(rename = "use")]
    pub purpose: Use,
    pub choice: Choice,
}

fn choice_problem(e: AiError) -> ApiError {
    match e {
        AiError::Internal(_) => db_err(e),
        e => ApiError::validation().with_field_error("choice", e.to_string()),
    }
}

/// Sets an organization's choice for chat or embeddings (for it and those
/// below without their own), once it's checked.
#[utoipa::path(put, path = "/api/v1/ai/settings", operation_id = "set_ai_setting", tag = "ai",
    request_body = SetSettingRequest,
    responses((status = 200, body = Settings), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_setting(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetSettingRequest>,
) -> ApiResult<Json<Settings>> {
    authed
        .require_at(&state, permissions::AI_MANAGE, body.org_id)
        .await?;
    let choice = Choice::from_json(&serde_json::to_value(&body.choice).map_err(db_err)?)
        .map_err(|m| ApiError::validation().with_field_error("choice", m))?;
    // Integrations usually live above the organization.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    settings::set(
        &mut tx,
        &authed.user.ctx,
        body.org_id,
        body.purpose,
        &choice,
    )
    .await
    .map_err(choice_problem)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(settings_at(&state, body.org_id).await?))
}

/// Removes an organization's own choice for chat or embeddings: it uses
/// the one above again.
#[utoipa::path(delete, path = "/api/v1/ai/settings", operation_id = "remove_ai_setting", tag = "ai",
    params(UseQuery), responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove_setting(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<UseQuery>,
) -> ApiResult<StatusCode> {
    authed
        .require_at(&state, permissions::AI_MANAGE, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let removed = settings::remove(&mut tx, &authed.user.ctx, query.org_id, query.purpose)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    if removed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiProviderTest)]
pub struct TestResult {
    pub ok: bool,
    /// The model's reply, or what went wrong.
    pub message: String,
    pub model: Option<String>,
}

/// Recent AI calls made for an organization.
#[utoipa::path(get, path = "/api/v1/ai/calls", operation_id = "list_ai_calls", tag = "ai",
    params(OrgQuery), responses((status = 200, body = Vec<CallView>)))]
pub async fn list_calls(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Vec<CallView>>> {
    authed
        .require_at(&state, permissions::AI_MANAGE, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let calls = store::calls(&mut tx, query.org_id, 100)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(calls))
}

/// A test of an AI model choice.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AiTestRequest)]
pub struct TestChoiceRequest {
    /// The organization the choice is used from.
    pub org_id: Uuid,
    /// `chat` (the default) or `embeddings`.
    #[serde(default, rename = "use")]
    #[schema(rename = "use")]
    pub purpose: Option<Use>,
    pub choice: Choice,
}

/// Sends a tiny request through an AI model choice, as `orgId` would use
/// it (logged, and counted toward the connection's budget). For
/// embeddings, one word is embedded and its dimensions reported. Needs
/// `ai:manage` there.
#[utoipa::path(post, path = "/api/v1/ai/test", operation_id = "test_ai_choice", tag = "ai",
    request_body = TestChoiceRequest, responses((status = 200, body = TestResult)))]
pub async fn test_choice(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<TestChoiceRequest>,
) -> ApiResult<Json<TestResult>> {
    authed
        .require_at(&state, permissions::AI_MANAGE, body.org_id)
        .await?;
    let purpose = Purpose {
        feature: "provider_test",
        run_id: None,
    };
    let ai = state.engine.ai();
    let outcome = if body.purpose == Some(Use::Embeddings) {
        ai.embed_with(
            body.org_id,
            purpose,
            &body.choice,
            &["ready".to_owned()],
            huxley_ai::embed::InputType::Query,
        )
        .await
        .map(|done| {
            (
                format!("{} dimensions", done.vectors.first().map_or(0, Vec::len)),
                done.model,
            )
        })
    } else {
        let request = Request {
            system: None,
            prompt: "Reply with the single word: ready".into(),
            schema: None,
            max_tokens: 1000,
            attachment: None,
        };
        ai.complete_with(body.org_id, purpose, &body.choice, &request)
            .await
            .map(|done| (done.text, done.model))
    };
    Ok(Json(match outcome {
        Ok((message, model)) => TestResult {
            ok: true,
            message,
            model: Some(model),
        },
        Err(e @ AiError::Internal(_)) => return Err(db_err(e)),
        Err(e) => TestResult {
            ok: false,
            message: e.to_string(),
            model: None,
        },
    }))
}

/// A connection to an AI provider, its budget and this month's use.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = AiBudget)]
pub struct BudgetView {
    pub connection_id: Uuid,
    pub connection: String,
    pub connection_name: String,
    pub org_id: Uuid,
    pub integration: String,
    pub integration_name: String,
    pub shared: bool,
    /// Tokens (in and out) a calendar month may use; none: no budget.
    pub monthly_token_budget: Option<i64>,
    /// Tokens used this month, by every organization calling through it.
    pub used_this_month: i64,
    /// Percentages of the budget that alert the people who manage AI here.
    pub alert_percents: Vec<i16>,
    /// Alert when use goes over the budget.
    pub alert_exceeded: bool,
    /// Refuse calls once the budget is used up (otherwise it only alerts).
    pub stop_at_budget: bool,
    /// The levels alerted this month: percentages, and `exceeded`.
    pub alerted_this_month: Vec<String>,
}

/// The connections to AI providers that belong to an organization, with
/// their budgets and this month's use.
#[utoipa::path(get, path = "/api/v1/ai/budgets", operation_id = "list_ai_budgets", tag = "ai",
    params(OrgQuery), responses((status = 200, body = Vec<BudgetView>)))]
pub async fn list_budgets(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<OrgQuery>,
) -> ApiResult<Json<Vec<BudgetView>>> {
    authed
        .require_at(&state, permissions::AI_MANAGE, query.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let budgets: Vec<BudgetView> = sqlx::query_as(
        "SELECT c.id AS connection_id, c.key AS connection, c.name AS connection_name, c.org_id, \
                i.key AS integration, i.name AS integration_name, c.shared, \
                b.monthly_token_budget, \
                (SELECT coalesce(sum(a.input_tokens + a.output_tokens), 0)::bigint FROM ai_calls a \
                  WHERE a.connection_id = c.id \
                    AND a.created_at >= date_trunc('month', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC') \
                  AS used_this_month, \
                coalesce(b.alert_percents, $3::smallint[]) AS alert_percents, \
                coalesce(b.alert_exceeded, true) AS alert_exceeded, \
                coalesce(b.stop_at_budget, false) AS stop_at_budget, \
                array(SELECT al.level FROM ai_budget_alerts al \
                       WHERE al.connection_id = c.id \
                         AND al.period_start = date_trunc('month', now() AT TIME ZONE 'UTC')::date \
                       ORDER BY al.created_at, al.level) AS alerted_this_month \
           FROM connections c \
           JOIN integrations i ON i.id = c.integration_id \
           JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
           LEFT JOIN ai_budgets b ON b.connection_id = c.id \
          WHERE c.org_id = $1 AND v.source_format = $2 \
          ORDER BY lower(i.name), lower(c.name)",
    )
    .bind(query.org_id)
    .bind(huxley_integrations::ai::SOURCE_FORMAT)
    .bind(huxley_ai::budget::DEFAULT_ALERT_PERCENTS.to_vec())
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(budgets))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SetAiBudgetRequest)]
pub struct SetBudgetRequest {
    pub connection_id: Uuid,
    /// Tokens (in and out) per calendar month; none removes the budget
    /// (and its alerts).
    #[serde(default)]
    pub monthly_token_budget: Option<i64>,
    /// Percentages of the budget (1 to 100, at most ten) to alert at.
    /// Default: 50, 80 and 100.
    #[serde(default)]
    pub alert_percents: Option<Vec<i16>>,
    /// Alert when use goes over the budget. Default: on.
    #[serde(default)]
    pub alert_exceeded: Option<bool>,
    /// Refuse calls once the budget is used up. Default: off (alerts only).
    #[serde(default)]
    pub stop_at_budget: Option<bool>,
}

/// Sets (or removes) a connection's monthly token budget, its alerts and
/// whether it stops calls. Needs `ai:manage` at the connection's
/// organization.
#[utoipa::path(put, path = "/api/v1/ai/budgets", operation_id = "set_ai_budget", tag = "ai",
    request_body = SetBudgetRequest,
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_budget(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SetBudgetRequest>,
) -> ApiResult<StatusCode> {
    if body.monthly_token_budget.is_some_and(|b| b <= 0) {
        return Err(ApiError::validation()
            .with_field_error("monthlyTokenBudget", "a positive number of tokens, or none"));
    }
    let percents = match &body.alert_percents {
        Some(p) => huxley_ai::budget::check_percents(p)
            .map_err(|m| ApiError::validation().with_field_error("alertPercents", m))?,
        None => huxley_ai::budget::DEFAULT_ALERT_PERCENTS.to_vec(),
    };
    let alert_exceeded = body.alert_exceeded.unwrap_or(true);
    let stop_at_budget = body.stop_at_budget.unwrap_or(false);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let owner: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT c.org_id, v.source_format FROM connections c \
           JOIN integrations i ON i.id = c.integration_id \
           JOIN integration_versions v ON v.integration_id = i.id AND v.version = i.current_version \
          WHERE c.id = $1",
    )
    .bind(body.connection_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    let Some((org_id, format)) = owner else {
        return Err(ApiError::not_found());
    };
    authed
        .require_at(&state, permissions::AI_MANAGE, org_id)
        .await?;
    if format != huxley_integrations::ai::SOURCE_FORMAT {
        return Err(ApiError::validation()
            .with_field_error("connectionId", "not a connection to an AI provider"));
    }
    match body.monthly_token_budget {
        Some(budget) => {
            // A budget of another size starts the month's alerts over.
            sqlx::query("DELETE FROM ai_budget_alerts WHERE connection_id = $1 AND budget <> $2")
                .bind(body.connection_id)
                .bind(budget)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            sqlx::query(
                "INSERT INTO ai_budgets (connection_id, org_id, monthly_token_budget, alert_percents, \
                                         alert_exceeded, stop_at_budget, updated_by) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (connection_id) DO UPDATE \
                    SET monthly_token_budget = $3, alert_percents = $4, alert_exceeded = $5, \
                        stop_at_budget = $6, updated_by = $7, updated_at = now()",
            )
            .bind(body.connection_id)
            .bind(org_id)
            .bind(budget)
            .bind(&percents)
            .bind(alert_exceeded)
            .bind(stop_at_budget)
            .bind(authed.user.ctx.actor.id())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        None => {
            for table in ["ai_budgets", "ai_budget_alerts"] {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "DELETE FROM {table} WHERE connection_id = $1"
                )))
                .bind(body.connection_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
    }
    huxley_db::audit::record(
        &mut tx,
        &authed.user.ctx,
        huxley_db::audit::AuditRecord::new("ai.budget_set")
            .org(org_id)
            .target("connection", body.connection_id)
            .details(match body.monthly_token_budget {
                Some(budget) => serde_json::json!({
                    "monthlyTokenBudget": budget,
                    "alertPercents": percents,
                    "alertExceeded": alert_exceeded,
                    "stopAtBudget": stop_at_budget,
                }),
                None => serde_json::json!({ "monthlyTokenBudget": null }),
            }),
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}
