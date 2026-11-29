//! Questionnaires (ADR-103, the grc module).
//!
//! - `grc:read` at the organization sees them; `grc:assess` there creates
//!   and answers them.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::MODULE;
use huxley_grc::questionnaires::{self, AnswerInput, Question, Questionnaire, QuestionnaireInput};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_routes::scoped;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/grc/questionnaires",
            get(list_questionnaires).post(create_questionnaire),
        )
        .route(
            "/grc/questionnaires/{id}",
            get(get_questionnaire).delete(delete_questionnaire),
        )
        .route("/grc/questionnaires/{id}/suggest", post(suggest_answers))
        .route("/grc/questionnaires/{id}/answers", put(answer_questions))
        .route(
            "/grc/questionnaires/{id}/submit",
            post(submit_questionnaire),
        )
        .route(
            "/grc/questionnaires/{id}/export.csv",
            get(export_questionnaire),
        )
}

async fn at(state: &AppState, authed: &Authed, id: Uuid, permission: &str) -> ApiResult<()> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        questionnaires::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    require_module_at(state, MODULE, org).await?;
    if authed
        .require_at(state, permissions::GRC_READ, org)
        .await
        .is_err()
    {
        return Err(ApiError::not_found());
    }
    if permission != permissions::GRC_READ {
        authed.require_at(state, permission, org).await?;
    }
    Ok(())
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct QuestionnaireFilter {
    pub org_id: Option<Uuid>,
}

#[utoipa::path(get, path = "/api/v1/grc/questionnaires", tag = "compliance",
    params(QuestionnaireFilter), responses((status = 200, body = Vec<Questionnaire>)))]
pub async fn list_questionnaires(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<QuestionnaireFilter>,
) -> ApiResult<Json<Vec<Questionnaire>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::GRC_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            questionnaires::list(tx, filter.org_id).await
        })
        .await?,
    ))
}

/// Starts a questionnaire from its questions (or a CSV of them).
#[utoipa::path(post, path = "/api/v1/grc/questionnaires", tag = "compliance",
    request_body = QuestionnaireInput, responses((status = 201, body = Questionnaire)))]
pub async fn create_questionnaire(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<QuestionnaireInput>,
) -> ApiResult<(StatusCode, Json<Questionnaire>)> {
    require_module_at(&state, MODULE, body.org_id).await?;
    authed
        .require_at(&state, permissions::GRC_ASSESS, body.org_id)
        .await?;
    let ctx = authed.user.ctx.clone();
    let q = scoped(&state, &OrgScope::System, async |tx| {
        questionnaires::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(q)))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuestionnaireDetail {
    #[serde(flatten)]
    pub questionnaire: Questionnaire,
    pub items: Vec<Question>,
}

#[utoipa::path(get, path = "/api/v1/grc/questionnaires/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = QuestionnaireDetail)))]
pub async fn get_questionnaire(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<QuestionnaireDetail>> {
    at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            Ok(QuestionnaireDetail {
                questionnaire: questionnaires::get(tx, id).await?,
                items: questionnaires::questions(tx, id).await?,
            })
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuggestResult {
    pub suggested: u64,
}

/// Suggests answers from the program's controls and evidence, for every
/// question not yet answered.
#[utoipa::path(post, path = "/api/v1/grc/questionnaires/{id}/suggest", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = SuggestResult)))]
pub async fn suggest_answers(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<SuggestResult>> {
    at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let suggested = scoped(&state, &OrgScope::System, async |tx| {
        questionnaires::suggest(tx, &ctx, id).await
    })
    .await?;
    Ok(Json(SuggestResult { suggested }))
}

#[utoipa::path(put, path = "/api/v1/grc/questionnaires/{id}/answers", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = Vec<AnswerInput>, responses((status = 200, body = Questionnaire)))]
pub async fn answer_questions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<Vec<AnswerInput>>,
) -> ApiResult<Json<Questionnaire>> {
    at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            questionnaires::answer(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/grc/questionnaires/{id}/submit", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Questionnaire)))]
pub async fn submit_questionnaire(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Questionnaire>> {
    at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            questionnaires::submit(tx, &ctx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/grc/questionnaires/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_questionnaire(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        questionnaires::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The questions and answers, as CSV.
#[utoipa::path(get, path = "/api/v1/grc/questionnaires/{id}/export.csv", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, content_type = "text/csv", body = String)))]
pub async fn export_questionnaire(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    at(&state, &authed, id, permissions::GRC_READ).await?;
    let csv = scoped(&state, &OrgScope::System, async |tx| {
        questionnaires::csv(tx, id).await
    })
    .await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"questionnaire-{id}.csv\""),
            ),
        ],
        csv,
    ))
}
