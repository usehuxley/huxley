//! Advisory in the client portal (ADR-109): the company's technology
//! roadmap, and its decisions on recommendations. For approvers and admins
//! (`portal.plan:read`) when the advisory module is on.

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_advisory::plans::{self, Decider, DecisionInput, Recommendation, Roadmap};
use huxley_advisory::reviews::{self, ActionFilter, BusinessReview, ReviewFilter};
use huxley_db::{OrgScope, begin_scoped};
use huxley_portal::Perm;
use uuid::Uuid;

use crate::advisory_review_routes::BusinessReviewDetail;

use crate::advisory_plan_routes::RoadmapQuery;
use crate::advisory_routes::scoped;
use crate::portal_routes::PortalAuthed;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/plan", get(portal_roadmap))
        .route("/recommendations/{id}/decision", post(portal_decide))
        .route("/reviews", get(portal_reviews))
        .route("/reviews/{id}", get(portal_review))
        .route("/reviews/{id}/pdf", get(portal_review_pdf))
}

async fn allowed(state: &AppState, authed: &PortalAuthed) -> ApiResult<()> {
    if !authed.principal.can(Perm::Plans) {
        return Err(ApiError::forbidden());
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let on =
        huxley_modules::is_active_at(&mut tx, huxley_advisory::MODULE, authed.principal.org_id)
            .await
            .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    if on {
        Ok(())
    } else {
        Err(ApiError::not_found())
    }
}

/// The company's roadmap: initiatives by quarter and the recommendations
/// proposed to it (drafts stay with the MSP).
#[utoipa::path(get, path = "/api/portal/v1/plan", operation_id = "portal_roadmap", tag = "portal",
    params(RoadmapQuery), responses((status = 200, body = Roadmap)))]
pub async fn portal_roadmap(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Query(q): Query<RoadmapQuery>,
) -> ApiResult<Json<Roadmap>> {
    allowed(&state, &authed).await?;
    let org = authed.principal.org_id;
    Ok(Json(
        scoped(&state, &authed.scope(), async |tx| {
            plans::roadmap(tx, org, q.from.as_deref(), q.count.unwrap_or(8), true).await
        })
        .await?,
    ))
}

/// Approves, defers or declines a recommendation proposed to the company.
#[utoipa::path(post, path = "/api/portal/v1/recommendations/{id}/decision", operation_id = "portal_decide_recommendation",
    tag = "portal", params(("id" = Uuid, Path)), request_body = DecisionInput,
    responses((status = 200, body = Recommendation)))]
pub async fn portal_decide(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    Json(mut body): Json<DecisionInput>,
) -> ApiResult<Json<Recommendation>> {
    allowed(&state, &authed).await?;
    body.on_behalf_of = None;
    body.review_id = None;
    let org = authed.principal.org_id;
    let by = Decider::Contact {
        contact_id: authed.principal.contact_id,
        name: authed.principal.name.clone(),
    };
    let ctx = authed.ctx.clone();
    Ok(Json(
        scoped(&state, &authed.scope(), async |tx| {
            let r = plans::get(tx, id).await?;
            if r.org_id != org || r.status == plans::RecStatus::Draft {
                return Err(huxley_advisory::AdvisoryError::NotFound);
            }
            plans::decide(tx, &ctx, id, &by, &body).await
        })
        .await?,
    ))
}

/// The company's delivered business reviews, newest first.
#[utoipa::path(get, path = "/api/portal/v1/reviews", operation_id = "portal_business_reviews", tag = "portal",
    responses((status = 200, body = Vec<BusinessReview>)))]
pub async fn portal_reviews(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<BusinessReview>>> {
    allowed(&state, &authed).await?;
    let org = authed.principal.org_id;
    let mut list = scoped(&state, &authed.scope(), async |tx| {
        reviews::list(
            tx,
            &ReviewFilter {
                org_id: Some(org),
                ..Default::default()
            },
        )
        .await
    })
    .await?;
    list.retain(|r| r.status == reviews::Status::Delivered && r.shared);
    for r in &mut list {
        r.notes = None;
        r.talking_points = None;
    }
    Ok(Json(list))
}

async fn shared_review(
    state: &AppState,
    authed: &PortalAuthed,
    id: Uuid,
) -> ApiResult<BusinessReviewDetail> {
    allowed(state, authed).await?;
    let org = authed.principal.org_id;
    scoped(state, &authed.scope(), async |tx| {
        let mut review = reviews::get(tx, id).await?;
        if review.org_id != org || review.status != reviews::Status::Delivered || !review.shared {
            return Err(huxley_advisory::AdvisoryError::NotFound);
        }
        // Staff's own notes stay with the MSP.
        review.notes = None;
        review.talking_points = None;
        Ok(BusinessReviewDetail {
            snapshot: reviews::snapshot(tx, id).await?,
            attendees: reviews::attendees(tx, id).await?,
            action_items: reviews::actions(
                tx,
                &ActionFilter {
                    review_id: Some(id),
                    ..Default::default()
                },
            )
            .await?,
            review,
        })
    })
    .await
}

#[utoipa::path(get, path = "/api/portal/v1/reviews/{id}", operation_id = "portal_business_review", tag = "portal",
    params(("id" = Uuid, Path)), responses((status = 200, body = BusinessReviewDetail)))]
pub async fn portal_review(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BusinessReviewDetail>> {
    Ok(Json(shared_review(&state, &authed, id).await?))
}

#[utoipa::path(get, path = "/api/portal/v1/reviews/{id}/pdf", operation_id = "portal_business_review_pdf", tag = "portal",
    params(("id" = Uuid, Path)),
    responses((status = 200, description = "The PDF", content_type = "application/pdf", body = Vec<u8>)))]
pub async fn portal_review_pdf(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let d = shared_review(&state, &authed, id).await?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"business-review-{id}.pdf\""),
            ),
        ],
        crate::advisory_review_routes::render_pdf(&d.review, &d.snapshot, &d.action_items),
    ))
}
