//! Dashboards and assistance for advisors (ADR-112): the advisor's
//! workload, the compliance overview, meeting times proposed from
//! calendars, and an AI-drafted review summary citing the review's data.

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_advisory::MODULE;
use huxley_advisory::dashboard::{self, Workload};
use huxley_advisory::reviews;
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_grc::dashboard::Overview;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::advisory_routes::{client_at, scoped};
use crate::authz::Authed;
use crate::module_routes::require_module;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/advisory/workload", get(advisor_workload))
        .route("/grc/overview", get(compliance_overview))
        .route(
            "/advisory/business-reviews/{id}/propose-times",
            post(propose_review_times),
        )
        .route(
            "/advisory/business-reviews/{id}/draft-summary",
            post(draft_review_summary),
        )
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct WorkloadQuery {
    /// Only the clients you advise.
    #[serde(default)]
    pub mine: bool,
}

/// What needs doing across the clients you advise (or every client you see).
#[utoipa::path(get, path = "/api/v1/advisory/workload", tag = "advisory",
    params(WorkloadQuery), responses((status = 200, body = Workload)))]
pub async fn advisor_workload(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<WorkloadQuery>,
) -> ApiResult<Json<Workload>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ADVISORY_READ, MODULE)
        .await?;
    let me = q.mine.then(|| authed.user.ctx.actor.id()).flatten();
    Ok(Json(
        scoped(&state, &scope, async |tx| dashboard::workload(tx, me).await).await?,
    ))
}

/// Posture and what needs attention across compliance programs, risks,
/// policies and vendors where you have `grc:read`.
#[utoipa::path(get, path = "/api/v1/grc/overview", tag = "compliance",
    responses((status = 200, body = Overview)))]
pub async fn compliance_overview(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Overview>> {
    require_module(&state, huxley_grc::MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::GRC_READ, huxley_grc::MODULE)
        .await?;
    Ok(Json(
        crate::grc_routes::scoped(&state, &scope, async |tx| {
            huxley_grc::dashboard::overview(tx).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposeTimesInput {
    /// How long the meeting is (default 60 minutes).
    #[serde(default)]
    pub minutes: Option<i64>,
    /// How far ahead to look (default 14 days).
    #[serde(default)]
    pub days: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProposedTimes {
    /// Starts when every staff attendee is free.
    #[schema(value_type = Vec<String>)]
    pub slots: Vec<String>,
    /// Whose calendars were checked.
    pub people: Vec<String>,
}

/// Proposes meeting times when the review's staff attendees (or its owner)
/// are all free: inside their working hours, not on time off, and not busy
/// in their synced calendar. Client contacts' calendars aren't read.
#[utoipa::path(post, path = "/api/v1/advisory/business-reviews/{id}/propose-times", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = ProposeTimesInput, responses((status = 200, body = ProposedTimes)))]
pub async fn propose_review_times(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ProposeTimesInput>,
) -> ApiResult<Json<ProposedTimes>> {
    let org = scoped(&state, &OrgScope::System, async |tx| {
        reviews::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(&state, &authed, org, permissions::ADVISORY_ADVISE).await?;
    let (review, people) = scoped(&state, &OrgScope::System, async |tx| {
        Ok((
            reviews::get(tx, id).await?,
            reviews::attendees(tx, id).await?,
        ))
    })
    .await?;
    let mut users: Vec<(Uuid, String)> = people
        .iter()
        .filter_map(|a| a.user_id.map(|u| (u, a.name.clone())))
        .collect();
    if users.is_empty()
        && let (Some(owner), Some(name)) = (review.owner_id, review.owner_name.clone())
    {
        users.push((owner, name));
    }
    let ids: Vec<Uuid> = users.iter().map(|u| u.0).collect();
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let slots = huxley_workforce::availability::free_slots(
        &mut tx,
        &ids,
        time::OffsetDateTime::now_utc(),
        body.minutes.unwrap_or(60),
        body.days.unwrap_or(14),
        5,
    )
    .await
    .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(Json(ProposedTimes {
        slots: slots
            .into_iter()
            .filter_map(|s| {
                s.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .collect(),
        people: users.into_iter().map(|u| u.1).collect(),
    }))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftedSummary {
    pub summary: String,
    pub talking_points: String,
    /// The numbered facts the draft cites as [n].
    pub facts: Vec<String>,
    pub model: String,
}

/// Drafts the review's executive summary and talking points with AI, from
/// its snapshot's facts, citing them as [n]. Nothing is saved: it's a draft
/// for the advisor to edit.
#[utoipa::path(post, path = "/api/v1/advisory/business-reviews/{id}/draft-summary", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = DraftedSummary)))]
pub async fn draft_review_summary(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<DraftedSummary>> {
    let org = scoped(&state, &OrgScope::System, async |tx| {
        reviews::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(&state, &authed, org, permissions::ADVISORY_ADVISE).await?;
    let (review, snapshot) = scoped(&state, &OrgScope::System, async |tx| {
        Ok((
            reviews::get(tx, id).await?,
            reviews::snapshot(tx, id).await?,
        ))
    })
    .await?;
    let facts = reviews::facts(&snapshot);
    if facts.is_empty() {
        return Err(ApiError::conflict(
            "the review has no data to summarize yet; refresh it first",
        ));
    }
    let audience = match review.audience {
        reviews::Audience::Ebr => {
            "the client's executives: short, business outcomes and decisions, no jargon"
        }
        reviews::Audience::Security => {
            "the client's leadership on security: posture, risk and what to fund"
        }
        reviews::Audience::Qbr => {
            "the client's main contacts: service, health and the plan, with some operational detail"
        }
    };
    let (fenced, note) = huxley_engine::fence(&facts.join("\n"));
    let system = huxley_engine::with_note(
        Some(format!(
            "You write the executive summary of an MSP's business review for {audience}. \
             Use only the numbered facts given. Cite each claim with its fact number, like [3]. \
             Don't add numbers, names or claims that aren't in the facts. Plain, warm, specific prose. \
             The summary is 3 to 6 sentences. The talking points are 3 to 6 short lines for the advisor, \
             each starting with \"- \", on what to raise or ask in the meeting, also cited."
        )),
        &note,
    );
    let request = huxley_ai::Request {
        system: Some(system),
        prompt: format!(
            "Business review \"{}\" for {}, {} to {}.\n\nFacts:\n{fenced}",
            review.title, review.org_name, review.period_start, review.period_end
        ),
        schema: Some(json!({
            "type": "object",
            "properties": {
                "summary": { "type": "string" },
                "talkingPoints": { "type": "string" }
            },
            "required": ["summary", "talkingPoints"],
            "additionalProperties": false
        })),
        max_tokens: 1500,
        attachment: None,
    };
    let purpose = huxley_ai::Purpose {
        feature: "business_review_summary",
        run_id: None,
    };
    let done = state
        .engine
        .ai()
        .complete(org, purpose, None, &request)
        .await
        .map_err(|e| match e {
            huxley_ai::AiError::Internal(_) => ApiError::internal(&e),
            other => ApiError::conflict(other.to_string()),
        })?;
    let data = done.data.unwrap_or_default();
    Ok(Json(DraftedSummary {
        summary: data["summary"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned(),
        talking_points: data["talkingPoints"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned(),
        facts,
        model: done.model,
    }))
}
