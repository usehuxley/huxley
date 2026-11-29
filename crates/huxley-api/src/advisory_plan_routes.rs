//! Advisory planning (ADR-109): recommendations, initiatives, the roadmap,
//! and turning approved work into an opportunity, a project or a ticket.
//!
//! - `advisory:read` at the client reads them; `advisory:advise` keeps
//!   them and records decisions made in meetings.
//! - Converting also needs the target module and its permission there
//!   (`sales:write`, `project:manage`, `ticket:write`).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_advisory::MODULE;
use huxley_advisory::plans::{
    self, Decider, DecisionInput, Initiative, InitiativeInput, Recommendation,
    RecommendationFilter, RecommendationInput, Roadmap, Work,
};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::advisory_routes::{client_at, scoped};
use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/advisory/recommendations",
            get(list_recommendations).post(create_recommendation),
        )
        .route(
            "/advisory/recommendations/{id}",
            get(get_recommendation)
                .put(update_recommendation)
                .delete(delete_recommendation),
        )
        .route(
            "/advisory/recommendations/{id}/decision",
            post(decide_recommendation),
        )
        .route(
            "/advisory/recommendations/{id}/done",
            post(finish_recommendation),
        )
        .route(
            "/advisory/recommendations/{id}/convert",
            post(convert_recommendation),
        )
        .route(
            "/advisory/recommendations/{id}/risk",
            post(recommendation_risk),
        )
        .route(
            "/advisory/clients/{id}/recommendations/suggest",
            post(suggest_recommendations),
        )
        .route(
            "/advisory/initiatives",
            get(list_initiatives).post(create_initiative),
        )
        .route(
            "/advisory/initiatives/{id}",
            get(get_initiative)
                .put(update_initiative)
                .delete(delete_initiative),
        )
        .route(
            "/advisory/initiatives/{id}/convert",
            post(convert_initiative),
        )
        .route("/advisory/clients/{id}/roadmap", get(get_roadmap))
}

async fn rec_at(state: &AppState, authed: &Authed, id: Uuid, permission: &str) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        plans::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(state, authed, org, permission).await?;
    Ok(org)
}

async fn initiative_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        plans::initiative_org(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(state, authed, org, permission).await?;
    Ok(org)
}

/// Recommendations where you have `advisory:read`, most important first.
#[utoipa::path(get, path = "/api/v1/advisory/recommendations", tag = "advisory",
    params(RecommendationFilter), responses((status = 200, body = Vec<Recommendation>)))]
pub async fn list_recommendations(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<RecommendationFilter>,
) -> ApiResult<Json<Vec<Recommendation>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ADVISORY_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| plans::list(tx, &filter).await).await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/recommendations", tag = "advisory",
    request_body = RecommendationInput, responses((status = 201, body = Recommendation)))]
pub async fn create_recommendation(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<RecommendationInput>,
) -> ApiResult<(StatusCode, Json<Recommendation>)> {
    client_at(&state, &authed, body.org_id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    let r = scoped(&state, &OrgScope::System, async |tx| {
        plans::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(r)))
}

#[utoipa::path(get, path = "/api/v1/advisory/recommendations/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = Recommendation)))]
pub async fn get_recommendation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Recommendation>> {
    rec_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            plans::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/advisory/recommendations/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = RecommendationInput, responses((status = 200, body = Recommendation)))]
pub async fn update_recommendation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RecommendationInput>,
) -> ApiResult<Json<Recommendation>> {
    rec_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            plans::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes a draft or proposed recommendation (decided ones stay).
#[utoipa::path(delete, path = "/api/v1/advisory/recommendations/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_recommendation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    rec_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        plans::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Records the client's decision, made in a meeting (`onBehalfOf` names
/// who decided). Clients decide in the portal themselves.
#[utoipa::path(post, path = "/api/v1/advisory/recommendations/{id}/decision", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = DecisionInput, responses((status = 200, body = Recommendation)))]
pub async fn decide_recommendation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DecisionInput>,
) -> ApiResult<Json<Recommendation>> {
    rec_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    let by = Decider::Staff {
        user_id: ctx.actor.id(),
        name: authed.user.auth.user.display_name.clone(),
    };
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            plans::decide(tx, &ctx, id, &by, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/recommendations/{id}/done", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = Recommendation)))]
pub async fn finish_recommendation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Recommendation>> {
    rec_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            plans::done(tx, &ctx, id).await
        })
        .await?,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConvertInto {
    Opportunity,
    Project,
    Ticket,
}

/// What to make from approved work.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = ConvertWorkInput)]
pub struct ConvertInput {
    pub into: ConvertInto,
    /// A project's start, YYYY-MM-DD (default today).
    #[serde(default)]
    pub start_on: Option<String>,
    /// A project template to lay it out from.
    #[serde(default)]
    pub template_id: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ConvertedWork)]
pub struct Converted {
    pub into: String,
    pub id: Uuid,
    /// Where to open it in the app.
    pub link: String,
}

/// What's to be made into work.
struct Spec<'a> {
    title: &'a str,
    description: &'a str,
    one_time: rust_decimal::Decimal,
    recurring: rust_decimal::Decimal,
    currency: &'a str,
}

/// Makes `spec` into the work asked for, for the client `org`.
async fn make_work(
    state: &AppState,
    authed: &Authed,
    org: Uuid,
    spec: &Spec<'_>,
    input: &ConvertInput,
) -> ApiResult<(Work, Converted)> {
    let ctx = authed.user.ctx.clone();
    let bad = |e: serde_json::Error| ApiError::validation().with_detail(e.to_string());
    match input.into {
        ConvertInto::Opportunity => {
            require_module_at(state, huxley_sales::MODULE, org).await?;
            authed
                .require_at(state, permissions::SALES_WRITE, org)
                .await?;
            let body: huxley_sales::opportunities::OpportunityInput = serde_json::from_value(json!({
                "name": spec.title, "description": spec.description, "amount": spec.one_time.to_string(),
                "recurring": spec.recurring.to_string(), "currency": spec.currency, "ownerId": ctx.actor.id(),
                "source": "advisory",
            }))
            .map_err(bad)?;
            let o = crate::sales_routes::scoped(state, &OrgScope::System, async |tx| {
                huxley_sales::opportunities::create(tx, &ctx, org, &body, None).await
            })
            .await?;
            Ok((
                Work::Opportunity(o.id),
                Converted {
                    into: "opportunity".into(),
                    id: o.id,
                    link: format!("/sales/opportunities/{}", o.id),
                },
            ))
        }
        ConvertInto::Project => {
            require_module_at(state, crate::project_routes::MODULE, org).await?;
            authed
                .require_at(state, permissions::PROJECT_MANAGE, org)
                .await?;
            let start = input
                .start_on
                .clone()
                .unwrap_or_else(|| time::OffsetDateTime::now_utc().date().to_string());
            let body: huxley_servicedesk::projects::NewProject = serde_json::from_value(json!({
                "orgId": org, "name": spec.title, "description": spec.description, "managerUserId": ctx.actor.id(),
                "startOn": start, "templateId": input.template_id,
            }))
            .map_err(bad)?;
            let mut tx = huxley_db::begin_scoped(&state.db, &OrgScope::System)
                .await
                .map_err(|e| ApiError::internal(&e))?;
            let p = huxley_servicedesk::projects::create(&mut tx, &ctx, &body)
                .await
                .map_err(crate::desk_routes::map)?;
            tx.commit().await.map_err(|e| ApiError::internal(&e))?;
            Ok((
                Work::Project(p.id),
                Converted {
                    into: "project".into(),
                    id: p.id,
                    link: format!("/projects/{}", p.id),
                },
            ))
        }
        ConvertInto::Ticket => {
            require_module_at(state, huxley_servicedesk::MODULE, org).await?;
            authed
                .require_at(state, permissions::TICKET_WRITE, org)
                .await?;
            let body: huxley_servicedesk::tickets::NewTicket = serde_json::from_value(json!({
                "orgId": org, "title": spec.title, "description": spec.description,
            }))
            .map_err(bad)?;
            let mut tx = huxley_db::begin_scoped(&state.db, &OrgScope::System)
                .await
                .map_err(|e| ApiError::internal(&e))?;
            let prefix = huxley_servicedesk::tickets::prefix_for(&mut tx, org)
                .await
                .map_err(crate::desk_routes::map)?;
            let plan = huxley_servicedesk::sla::plan_for(&mut tx, org)
                .await
                .map_err(crate::desk_routes::map)?;
            let t =
                huxley_servicedesk::tickets::create(&mut tx, &ctx, &body, &prefix, plan.as_ref())
                    .await
                    .map_err(crate::desk_routes::map)?;
            tx.commit().await.map_err(|e| ApiError::internal(&e))?;
            Ok((
                Work::Ticket(t.id),
                Converted {
                    into: "ticket".into(),
                    id: t.id,
                    link: format!("/tickets/{}", t.id),
                },
            ))
        }
    }
}

/// Turns an approved recommendation into an opportunity (and quote), a
/// project, or a ticket.
#[utoipa::path(post, path = "/api/v1/advisory/recommendations/{id}/convert", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = ConvertInput, responses((status = 201, body = Converted)))]
pub async fn convert_recommendation(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ConvertInput>,
) -> ApiResult<(StatusCode, Json<Converted>)> {
    let org = rec_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let r = scoped(&state, &OrgScope::System, async |tx| {
        plans::get(tx, id).await
    })
    .await?;
    if r.status != plans::RecStatus::Approved {
        return Err(ApiError::conflict(
            "only approved recommendations become work",
        ));
    }
    if r.opportunity_id.is_some() || r.project_id.is_some() || r.ticket_id.is_some() {
        return Err(ApiError::conflict("it's already been turned into work"));
    }
    let (work, made) = make_work(
        &state,
        &authed,
        org,
        &Spec {
            title: &r.title,
            description: r.description.as_deref().unwrap_or_default(),
            one_time: r.one_time_cost,
            recurring: r.recurring_cost,
            currency: &r.currency,
        },
        &body,
    )
    .await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        plans::link_work(tx, &ctx, &[id], work).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// Turns an initiative (its approved recommendations) into an opportunity
/// or a project, and starts it.
#[utoipa::path(post, path = "/api/v1/advisory/initiatives/{id}/convert", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = ConvertInput, responses((status = 201, body = Converted)))]
pub async fn convert_initiative(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ConvertInput>,
) -> ApiResult<(StatusCode, Json<Converted>)> {
    let org = initiative_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    if body.into == ConvertInto::Ticket {
        return Err(ApiError::validation().with_field_error("/into", "an opportunity or a project"));
    }
    let i = scoped(&state, &OrgScope::System, async |tx| {
        plans::initiative(tx, id).await
    })
    .await?;
    if i.opportunity_id.is_some() || i.project_id.is_some() {
        return Err(ApiError::conflict("it's already been turned into work"));
    }
    if i.approved == 0 {
        return Err(ApiError::conflict(
            "the client hasn't approved any of its recommendations",
        ));
    }
    let (work, made) = make_work(
        &state,
        &authed,
        org,
        &Spec {
            title: &i.title,
            description: i.description.as_deref().unwrap_or_default(),
            one_time: i.one_time_cost,
            recurring: i.recurring_cost,
            currency: "USD",
        },
        &body,
    )
    .await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        plans::link_initiative(tx, &ctx, id, work).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// Records a declined recommendation as a risk in the register (the grc
/// module), so the client can be asked to accept it.
#[utoipa::path(post, path = "/api/v1/advisory/recommendations/{id}/risk", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 201, body = Converted)))]
pub async fn recommendation_risk(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<Converted>)> {
    let org = rec_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    require_module_at(&state, huxley_grc::MODULE, org).await?;
    authed
        .require_at(&state, permissions::RISK_MANAGE, org)
        .await?;
    let r = scoped(&state, &OrgScope::System, async |tx| {
        plans::get(tx, id).await
    })
    .await?;
    if r.status != plans::RecStatus::Declined {
        return Err(ApiError::conflict(
            "only declined recommendations become risks",
        ));
    }
    if let Some(risk) = r.risk_id {
        return Ok((
            StatusCode::OK,
            Json(Converted {
                into: "risk".into(),
                id: risk,
                link: format!("/compliance/risks/{risk}"),
            }),
        ));
    }
    let level = match r.priority {
        huxley_advisory::standards::Priority::Critical => 5,
        huxley_advisory::standards::Priority::High => 4,
        huxley_advisory::standards::Priority::Medium => 3,
        huxley_advisory::standards::Priority::Low => 2,
    };
    let input: huxley_grc::risks::RiskInput = serde_json::from_value(json!({
        "orgId": org,
        "title": format!("Not done: {}", r.title),
        "description": format!(
            "{}\n\nDeclined by {} on {}.{}",
            r.description.clone().unwrap_or_default(),
            r.decided_by_name.clone().unwrap_or_else(|| "the client".into()),
            r.decided_at.map(|d| d.date().to_string()).unwrap_or_default(),
            r.decision_note.as_ref().map(|n| format!(" \u{201c}{n}\u{201d}")).unwrap_or_default(),
        ).trim().to_owned(),
        "category": r.category,
        "inherentLikelihood": 3,
        "inherentImpact": level,
        "treatment": "accept",
        "source": "recommendation",
        "sourceRef": id,
    }))
    .map_err(|e| ApiError::validation().with_detail(e.to_string()))?;
    let ctx = authed.user.ctx.clone();
    let risk = crate::grc_routes::scoped(&state, &OrgScope::System, async |tx| {
        huxley_grc::risks::create(tx, &ctx, &input).await
    })
    .await?;
    scoped(&state, &OrgScope::System, async |tx| {
        sqlx::query(
            "UPDATE adv_recommendations SET risk_id = $2, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(risk.id)
        .execute(&mut *tx)
        .await?;
        Ok(())
    })
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(Converted {
            into: "risk".into(),
            id: risk.id,
            link: format!("/compliance/risks/{}", risk.id),
        }),
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Suggested {
    /// Drafted now.
    pub drafted: usize,
}

/// Drafts recommendations from the client's misaligned standards and open
/// risks that don't have one yet.
#[utoipa::path(post, path = "/api/v1/advisory/clients/{id}/recommendations/suggest", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = Suggested)))]
pub async fn suggest_recommendations(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Suggested>> {
    client_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    let drafted = scoped(&state, &OrgScope::System, async |tx| {
        plans::suggest(tx, &ctx, id).await
    })
    .await?;
    Ok(Json(Suggested { drafted }))
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct InitiativeFilter {
    pub org_id: Option<Uuid>,
}

#[utoipa::path(get, path = "/api/v1/advisory/initiatives", tag = "advisory",
    params(InitiativeFilter), responses((status = 200, body = Vec<Initiative>)))]
pub async fn list_initiatives(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<InitiativeFilter>,
) -> ApiResult<Json<Vec<Initiative>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ADVISORY_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            plans::initiatives(tx, filter.org_id).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/initiatives", tag = "advisory",
    request_body = InitiativeInput, responses((status = 201, body = Initiative)))]
pub async fn create_initiative(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<InitiativeInput>,
) -> ApiResult<(StatusCode, Json<Initiative>)> {
    client_at(&state, &authed, body.org_id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    let i = scoped(&state, &OrgScope::System, async |tx| {
        plans::save_initiative(tx, &ctx, None, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(i)))
}

#[utoipa::path(get, path = "/api/v1/advisory/initiatives/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = Initiative)))]
pub async fn get_initiative(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Initiative>> {
    initiative_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            plans::initiative(tx, id).await
        })
        .await?,
    ))
}

/// Changes an initiative: reschedule it by changing its quarters.
#[utoipa::path(put, path = "/api/v1/advisory/initiatives/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = InitiativeInput, responses((status = 200, body = Initiative)))]
pub async fn update_initiative(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<InitiativeInput>,
) -> ApiResult<Json<Initiative>> {
    initiative_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            plans::save_initiative(tx, &ctx, Some(id), &body).await
        })
        .await?,
    ))
}

/// Deletes an initiative; its recommendations stay, ungrouped.
#[utoipa::path(delete, path = "/api/v1/advisory/initiatives/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_initiative(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    initiative_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        plans::delete_initiative(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct RoadmapQuery {
    /// The first quarter, YYYY-Qn (default this one).
    pub from: Option<String>,
    /// How many quarters (default 8, at most 20).
    pub count: Option<usize>,
}

#[utoipa::path(get, path = "/api/v1/advisory/clients/{id}/roadmap", tag = "advisory",
    params(("id" = Uuid, Path), RoadmapQuery), responses((status = 200, body = Roadmap)))]
pub async fn get_roadmap(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(q): Query<RoadmapQuery>,
) -> ApiResult<Json<Roadmap>> {
    client_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            plans::roadmap(tx, id, q.from.as_deref(), q.count.unwrap_or(8), false).await
        })
        .await?,
    ))
}
