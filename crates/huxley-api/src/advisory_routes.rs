//! Advisory (ADR-107, ADR-108, the advisory module): tiers, client
//! profiles, the standards library and alignment.
//!
//! - Tiers and standards are instance-wide: anyone with `advisory:read`
//!   somewhere reads them, and `advisory:manage` keeps them.
//! - A client's profile and alignment: `advisory:read` there reads them,
//!   and `advisory:advise` there changes them and runs reviews.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use huxley_advisory::alignment::{
    self, Alignment, AlignmentInput, AlignmentReview, ReviewFilter, ReviewInput, ReviewItem, Score,
};
use huxley_advisory::profiles::{
    self, AdvisedClient, Profile, ProfileInput, StakeholderInput, Tier, TierInput,
};
use huxley_advisory::standards::{self, Standard, StandardFilter, StandardInput};
use huxley_advisory::{AdvisoryError, MODULE};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/advisory/tiers", get(list_tiers).post(create_tier))
        .route("/advisory/tiers/{id}", put(update_tier).delete(delete_tier))
        .route(
            "/advisory/standards",
            get(list_standards).post(create_standard),
        )
        .route(
            "/advisory/standards/{id}",
            get(get_standard).put(update_standard),
        )
        .route("/advisory/clients", get(list_advised_clients))
        .route(
            "/advisory/clients/{id}/profile",
            get(get_advisory_profile).put(save_advisory_profile),
        )
        .route("/advisory/clients/{id}/stakeholders", post(add_stakeholder))
        .route("/advisory/stakeholders/{id}", delete(remove_stakeholder))
        .route("/advisory/clients/{id}/alignment", get(get_alignment))
        .route(
            "/advisory/clients/{id}/alignment/{standard_id}",
            put(set_alignment),
        )
        .route("/advisory/clients/{id}/checks", post(run_alignment_checks))
        .route(
            "/advisory/alignment-reviews",
            get(list_alignment_reviews).post(start_alignment_review),
        )
        .route(
            "/advisory/alignment-reviews/{id}",
            get(get_alignment_review),
        )
        .route(
            "/advisory/alignment-reviews/{id}/items/{standard_id}",
            put(answer_alignment_review_item),
        )
        .route(
            "/advisory/alignment-reviews/{id}/complete",
            post(complete_alignment_review),
        )
        .route(
            "/advisory/alignment-reviews/{id}/cancel",
            post(cancel_alignment_review),
        )
}

pub(crate) fn map(e: AdvisoryError) -> ApiError {
    match e {
        AdvisoryError::NotFound => ApiError::not_found(),
        AdvisoryError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        AdvisoryError::Conflict(message) => ApiError::conflict(message),
        AdvisoryError::Db(e) => ApiError::internal(&e),
        AdvisoryError::Sqlx(e) => ApiError::internal(&e),
    }
}

pub(crate) async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, AdvisoryError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(value)
}

/// Anyone with `advisory:read` somewhere (or `advisory:manage`).
pub(crate) async fn reader(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    if authed.principal.can_instance(permissions::ADVISORY_MANAGE) {
        return Ok(());
    }
    match authed
        .module_scope(state, permissions::ADVISORY_READ, MODULE)
        .await?
    {
        OrgScope::Orgs(orgs) if orgs.is_empty() => Err(ApiError::forbidden()),
        _ => Ok(()),
    }
}

pub(crate) async fn manager(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    authed.require_instance(permissions::ADVISORY_MANAGE)
}

/// What the caller may read about a client beyond advisory: budgets and
/// reviews leave the rest out instead of showing it through advisory.
pub(crate) async fn reach(
    state: &AppState,
    authed: &Authed,
    org: Uuid,
) -> huxley_advisory::budget::Reach {
    let can = async |permission: &str| authed.require_at(state, permission, org).await.is_ok();
    huxley_advisory::budget::Reach {
        agreements: can(permissions::AGREEMENT_READ).await,
        assets: can(permissions::ASSET_READ).await,
        invoices: can(permissions::BILLING_READ).await,
        quotes: can(permissions::SALES_READ).await,
        tickets: can(permissions::TICKET_READ).await,
        health: can(permissions::CRM_READ).await,
        compliance: can(permissions::GRC_READ).await,
    }
}

/// Checks `permission` at the client (404 when it can't be read).
pub(crate) async fn client_at(
    state: &AppState,
    authed: &Authed,
    org: Uuid,
    permission: &str,
) -> ApiResult<()> {
    require_module_at(state, MODULE, org).await?;
    if authed
        .require_at(state, permissions::ADVISORY_READ, org)
        .await
        .is_err()
    {
        return Err(ApiError::not_found());
    }
    if permission != permissions::ADVISORY_READ {
        authed.require_at(state, permission, org).await?;
    }
    Ok(())
}

#[utoipa::path(get, path = "/api/v1/advisory/tiers", tag = "advisory",
    responses((status = 200, body = Vec<Tier>)))]
pub async fn list_tiers(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Tier>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            profiles::tiers(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/tiers", tag = "advisory",
    request_body = TierInput, responses((status = 201, body = Tier)))]
pub async fn create_tier(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<TierInput>,
) -> ApiResult<(StatusCode, Json<Tier>)> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let t = scoped(&state, &OrgScope::System, async |tx| {
        profiles::save_tier(tx, &ctx, None, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

#[utoipa::path(put, path = "/api/v1/advisory/tiers/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = TierInput, responses((status = 200, body = Tier)))]
pub async fn update_tier(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<TierInput>,
) -> ApiResult<Json<Tier>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let exists = scoped(&state, &OrgScope::System, async |tx| {
        Ok(profiles::tiers(tx).await?.iter().any(|t| t.id == id))
    })
    .await?;
    if !exists {
        return Err(ApiError::not_found());
    }
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            profiles::save_tier(tx, &ctx, Some(id), &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/advisory/tiers/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_tier(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        profiles::delete_tier(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/advisory/standards", tag = "advisory",
    params(StandardFilter), responses((status = 200, body = Vec<Standard>)))]
pub async fn list_standards(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<StandardFilter>,
) -> ApiResult<Json<Vec<Standard>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            standards::list(tx, &filter).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/advisory/standards/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = Standard)))]
pub async fn get_standard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Standard>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            standards::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/standards", tag = "advisory",
    request_body = StandardInput, responses((status = 201, body = Standard)))]
pub async fn create_standard(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<StandardInput>,
) -> ApiResult<(StatusCode, Json<Standard>)> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let s = scoped(&state, &OrgScope::System, async |tx| {
        standards::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(s)))
}

/// Changes a standard (its key stays). One from a pack is then kept as it
/// is when the pack is reinstalled.
#[utoipa::path(put, path = "/api/v1/advisory/standards/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = StandardInput, responses((status = 200, body = Standard)))]
pub async fn update_standard(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<StandardInput>,
) -> ApiResult<Json<Standard>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            standards::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ClientsQuery {
    /// Only the clients you advise (as vCIO, vCISO or account manager on
    /// their account team).
    #[serde(default)]
    pub mine: bool,
    /// Searches the client's name.
    pub q: Option<String>,
}

/// Client companies where you have `advisory:read`, with their tier,
/// advisors and alignment.
#[utoipa::path(get, path = "/api/v1/advisory/clients", tag = "advisory",
    params(ClientsQuery), responses((status = 200, body = Vec<AdvisedClient>)))]
pub async fn list_advised_clients(
    State(state): State<AppState>,
    authed: Authed,
    Query(q): Query<ClientsQuery>,
) -> ApiResult<Json<Vec<AdvisedClient>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ADVISORY_READ, MODULE)
        .await?;
    let me = q.mine.then(|| authed.user.ctx.actor.id()).flatten();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            profiles::clients(tx, me, q.q.as_deref()).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/advisory/clients/{id}/profile", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = Profile)))]
pub async fn get_advisory_profile(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Profile>> {
    client_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            profiles::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/advisory/clients/{id}/profile", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = ProfileInput, responses((status = 200, body = Profile)))]
pub async fn save_advisory_profile(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ProfileInput>,
) -> ApiResult<Json<Profile>> {
    client_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            profiles::save(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/clients/{id}/stakeholders", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = StakeholderInput, responses((status = 200, body = Profile)))]
pub async fn add_stakeholder(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<StakeholderInput>,
) -> ApiResult<Json<Profile>> {
    client_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            profiles::add_stakeholder(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/advisory/stakeholders/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn remove_stakeholder(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = scoped(&state, &OrgScope::System, async |tx| {
        profiles::stakeholder_org(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(&state, &authed, org, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        profiles::remove_stakeholder(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A client's alignment: the score and each standard that applies.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClientAlignment {
    pub score: Score,
    pub standards: Vec<Alignment>,
}

#[utoipa::path(get, path = "/api/v1/advisory/clients/{id}/alignment", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = ClientAlignment)))]
pub async fn get_alignment(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ClientAlignment>> {
    client_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            Ok(ClientAlignment {
                score: alignment::score(tx, id).await?,
                standards: alignment::for_client(tx, id).await?,
            })
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/advisory/clients/{id}/alignment/{standard_id}", tag = "advisory",
    params(("id" = Uuid, Path), ("standard_id" = Uuid, Path)), request_body = AlignmentInput,
    responses((status = 200, body = Alignment)))]
pub async fn set_alignment(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, standard)): Path<(Uuid, Uuid)>,
    Json(body): Json<AlignmentInput>,
) -> ApiResult<Json<Alignment>> {
    client_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            alignment::set(tx, &ctx, id, standard, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChecksStarted {
    /// Runs started.
    pub started: usize,
    /// Check workflows that couldn't run (archived, unpublished, or
    /// needing inputs).
    pub skipped: usize,
}

/// Runs the client's check workflows again (those that have recorded its
/// standards), so a review starts from current data.
#[utoipa::path(post, path = "/api/v1/advisory/clients/{id}/checks", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = ChecksStarted)))]
pub async fn run_alignment_checks(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ChecksStarted>> {
    client_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    Ok(Json(run_checks(&state, &authed, id).await?))
}

async fn run_checks(state: &AppState, authed: &Authed, org: Uuid) -> ApiResult<ChecksStarted> {
    let db = |e: &dyn std::fmt::Display| ApiError::internal(e);
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| db(&e))?;
    let workflows = alignment::check_workflows(&mut tx, org)
        .await
        .map_err(map)?;
    let (mut started, mut skipped) = (0, 0);
    for w in workflows {
        let row: Option<(Uuid, Option<i32>, String)> = sqlx::query_as(
            "SELECT org_id, current_version, status::text FROM workflows WHERE id = $1",
        )
        .bind(w)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| db(&e))?;
        let Some((wf_org, Some(version), status)) = row else {
            skipped += 1;
            continue;
        };
        if status == "archived" {
            skipped += 1;
            continue;
        }
        let Ok(v) = huxley_workflows::version(&mut tx, w, version).await else {
            skipped += 1;
            continue;
        };
        let inputs = json!({});
        if huxley_workflows::check_inputs(&v.document, &inputs).is_err() {
            skipped += 1;
            continue;
        }
        let run = state
            .engine
            .start_run(
                &mut tx,
                huxley_engine::StartRun {
                    org_id: wf_org,
                    workflow_id: Some(w),
                    version: Some(version),
                    document: None,
                    trigger_type: "manual".into(),
                    trigger: json!({ "reason": "alignment checks", "orgId": org }),
                    inputs,
                    actor_id: authed.user.ctx.actor.id(),
                },
            )
            .await
            .map_err(|e| db(&e))?;
        huxley_db::audit::record(
            &mut tx,
            &authed.user.ctx,
            huxley_db::audit::AuditRecord::new("workflow.run_started")
                .org(wf_org)
                .target("run", run)
                .details(json!({ "workflow": w, "version": version, "for": "alignment checks", "client": org })),
        )
        .await
        .map_err(|e| db(&e))?;
        started += 1;
    }
    tx.commit().await.map_err(|e| db(&e))?;
    Ok(ChecksStarted { started, skipped })
}

/// Alignment reviews where you have `advisory:read`, open first.
#[utoipa::path(get, path = "/api/v1/advisory/alignment-reviews", tag = "advisory",
    params(ReviewFilter), responses((status = 200, body = Vec<AlignmentReview>)))]
pub async fn list_alignment_reviews(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<ReviewFilter>,
) -> ApiResult<Json<Vec<AlignmentReview>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ADVISORY_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            alignment::reviews(tx, &filter).await
        })
        .await?,
    ))
}

/// Starts a review, optionally running the client's checks again first
/// (`runChecks`; their results land as the runs finish).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartReview {
    pub org_id: Uuid,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub assignee_id: Option<Uuid>,
    /// YYYY-MM-DD.
    #[serde(default)]
    pub due_on: Option<String>,
    /// Every standard that applies, not only those due.
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub run_checks: bool,
}

#[utoipa::path(post, path = "/api/v1/advisory/alignment-reviews", tag = "advisory",
    request_body = StartReview, responses((status = 201, body = AlignmentReview)))]
pub async fn start_alignment_review(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<StartReview>,
) -> ApiResult<(StatusCode, Json<AlignmentReview>)> {
    client_at(&state, &authed, body.org_id, permissions::ADVISORY_ADVISE).await?;
    let due_on = match body
        .due_on
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        None => None,
        Some(d) => Some(
            time::Date::parse(d, time::macros::format_description!("[year]-[month]-[day]"))
                .map_err(|_| {
                    ApiError::validation().with_field_error("/dueOn", "a date, YYYY-MM-DD")
                })?,
        ),
    };
    let review = ReviewInput {
        org_id: body.org_id,
        title: body.title,
        assignee_id: body.assignee_id,
        due_on,
        all: body.all,
    };
    if body.run_checks {
        run_checks(&state, &authed, review.org_id).await?;
    }
    let ctx = authed.user.ctx.clone();
    let r = scoped(&state, &OrgScope::System, async |tx| {
        alignment::start(tx, &ctx, &review).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(r)))
}

async fn review_at(state: &AppState, authed: &Authed, id: Uuid, permission: &str) -> ApiResult<()> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        alignment::review_org(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(state, authed, org, permission).await
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AlignmentReviewDetail {
    #[serde(flatten)]
    pub review: AlignmentReview,
    /// Each standard's answer (`items` on the review is how many).
    pub answers: Vec<ReviewItem>,
}

#[utoipa::path(get, path = "/api/v1/advisory/alignment-reviews/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = AlignmentReviewDetail)))]
pub async fn get_alignment_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AlignmentReviewDetail>> {
    review_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            Ok(AlignmentReviewDetail {
                review: alignment::review(tx, id).await?,
                answers: alignment::items(tx, id).await?,
            })
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/advisory/alignment-reviews/{id}/items/{standard_id}", tag = "advisory",
    params(("id" = Uuid, Path), ("standard_id" = Uuid, Path)), request_body = AlignmentInput,
    responses((status = 200, body = ReviewItem)))]
pub async fn answer_alignment_review_item(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, standard)): Path<(Uuid, Uuid)>,
    Json(body): Json<AlignmentInput>,
) -> ApiResult<Json<ReviewItem>> {
    review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            alignment::answer(tx, &ctx, id, standard, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/alignment-reviews/{id}/complete", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = AlignmentReview)))]
pub async fn complete_alignment_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AlignmentReview>> {
    review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            alignment::complete(tx, &ctx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/alignment-reviews/{id}/cancel", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = AlignmentReview)))]
pub async fn cancel_alignment_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<AlignmentReview>> {
    review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            alignment::cancel(tx, &ctx, id).await
        })
        .await?,
    ))
}
