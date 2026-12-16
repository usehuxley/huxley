//! Business reviews (ADR-111): templates and cadences (instance-wide,
//! `advisory:manage`), and each client's reviews, attendees and action
//! items (`advisory:read` to read, `advisory:advise` to run them).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_advisory::MODULE;
use huxley_advisory::reviews::{
    self, ActionFilter, ActionInput, ActionItem, ActionStatus, Attendee, AttendeeInput,
    BusinessReview, Cadence, CadenceInput, NewReview, ReviewChanges, ReviewFilter, ReviewTemplate,
    TemplateInput,
};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::advisory_routes::{client_at, manager, reader, scoped};
use crate::authz::Authed;
use crate::module_routes::require_module;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/advisory/review-templates",
            get(list_review_templates).post(create_review_template),
        )
        .route(
            "/advisory/review-templates/{id}",
            put(update_review_template),
        )
        .route("/advisory/cadences", get(list_cadences).put(set_cadence))
        .route(
            "/advisory/business-reviews",
            get(list_business_reviews).post(create_business_review),
        )
        .route(
            "/advisory/business-reviews/{id}",
            get(get_business_review).put(update_business_review),
        )
        .route(
            "/advisory/business-reviews/{id}/assemble",
            post(assemble_business_review),
        )
        .route(
            "/advisory/business-reviews/{id}/ready",
            post(ready_business_review),
        )
        .route(
            "/advisory/business-reviews/{id}/deliver",
            post(deliver_business_review),
        )
        .route(
            "/advisory/business-reviews/{id}/cancel",
            post(cancel_business_review),
        )
        .route(
            "/advisory/business-reviews/{id}/pdf",
            get(business_review_pdf),
        )
        .route(
            "/advisory/business-reviews/{id}/attendees",
            post(add_review_attendee),
        )
        .route(
            "/advisory/review-attendees/{id}",
            put(set_review_attendance),
        )
        .route(
            "/advisory/action-items",
            get(list_action_items).post(add_action_item),
        )
        .route("/advisory/action-items/{id}", put(set_action_item))
}

#[utoipa::path(get, path = "/api/v1/advisory/review-templates", tag = "advisory",
    responses((status = 200, body = Vec<ReviewTemplate>)))]
pub async fn list_review_templates(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<ReviewTemplate>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::templates(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/review-templates", tag = "advisory",
    request_body = TemplateInput, responses((status = 201, body = ReviewTemplate)))]
pub async fn create_review_template(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<TemplateInput>,
) -> ApiResult<(StatusCode, Json<ReviewTemplate>)> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let t = scoped(&state, &OrgScope::System, async |tx| {
        reviews::save_template(tx, &ctx, None, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

#[utoipa::path(put, path = "/api/v1/advisory/review-templates/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = TemplateInput, responses((status = 200, body = ReviewTemplate)))]
pub async fn update_review_template(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<TemplateInput>,
) -> ApiResult<Json<ReviewTemplate>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::save_template(tx, &ctx, Some(id), &body).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/advisory/cadences", tag = "advisory",
    responses((status = 200, body = Vec<Cadence>)))]
pub async fn list_cadences(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Cadence>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::cadences(tx).await
        })
        .await?,
    ))
}

/// Sets how often a tier gets a template's reviews (no `everyMonths`
/// removes it). Returns every cadence.
#[utoipa::path(put, path = "/api/v1/advisory/cadences", tag = "advisory",
    request_body = CadenceInput, responses((status = 200, body = Vec<Cadence>)))]
pub async fn set_cadence(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CadenceInput>,
) -> ApiResult<Json<Vec<Cadence>>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::set_cadence(tx, &ctx, &body).await
        })
        .await?,
    ))
}

/// Business reviews where you have `advisory:read`, upcoming first.
#[utoipa::path(get, path = "/api/v1/advisory/business-reviews", tag = "advisory",
    params(ReviewFilter), responses((status = 200, body = Vec<BusinessReview>)))]
pub async fn list_business_reviews(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<ReviewFilter>,
) -> ApiResult<Json<Vec<BusinessReview>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ADVISORY_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| reviews::list(tx, &filter).await).await?,
    ))
}

/// Starts preparing a review, assembled from live data.
#[utoipa::path(post, path = "/api/v1/advisory/business-reviews", tag = "advisory",
    request_body = NewReview, responses((status = 201, body = BusinessReview)))]
pub async fn create_business_review(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewReview>,
) -> ApiResult<(StatusCode, Json<BusinessReview>)> {
    client_at(&state, &authed, body.org_id, permissions::ADVISORY_ADVISE).await?;
    let reach = crate::advisory_routes::reach(&state, &authed, body.org_id).await;
    let ctx = authed.user.ctx.clone();
    let r = scoped(&state, &OrgScope::System, async |tx| {
        reviews::create(tx, &ctx, &body, reach).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(r)))
}

async fn review_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        reviews::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(state, authed, org, permission).await?;
    Ok(org)
}

/// A review with its snapshot, attendees and action items (those agreed
/// in it, and those still open from before).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BusinessReviewDetail {
    #[serde(flatten)]
    pub review: BusinessReview,
    /// `{ sections: [{ kind, title, data }] }`.
    #[schema(value_type = Object)]
    pub snapshot: Value,
    pub attendees: Vec<Attendee>,
    pub action_items: Vec<ActionItem>,
}

async fn detail(state: &AppState, id: Uuid) -> ApiResult<BusinessReviewDetail> {
    scoped(state, &OrgScope::System, async |tx| {
        let review = reviews::get(tx, id).await?;
        let mut items = reviews::actions(
            tx,
            &ActionFilter {
                review_id: Some(id),
                ..Default::default()
            },
        )
        .await?;
        for open in reviews::actions(
            tx,
            &ActionFilter {
                org_id: Some(review.org_id),
                open: true,
                ..Default::default()
            },
        )
        .await?
        {
            if !items.iter().any(|i| i.id == open.id) {
                items.push(open);
            }
        }
        Ok(BusinessReviewDetail {
            snapshot: reviews::snapshot(tx, id).await?,
            attendees: reviews::attendees(tx, id).await?,
            action_items: items,
            review,
        })
    })
    .await
}

#[utoipa::path(get, path = "/api/v1/advisory/business-reviews/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = BusinessReviewDetail)))]
pub async fn get_business_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BusinessReviewDetail>> {
    review_at(&state, &authed, id, permissions::ADVISORY_READ).await?;
    Ok(Json(detail(&state, id).await?))
}

#[utoipa::path(put, path = "/api/v1/advisory/business-reviews/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = ReviewChanges, responses((status = 200, body = BusinessReview)))]
pub async fn update_business_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ReviewChanges>,
) -> ApiResult<Json<BusinessReview>> {
    review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Assembles it again from live data (not once delivered).
#[utoipa::path(post, path = "/api/v1/advisory/business-reviews/{id}/assemble", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = BusinessReviewDetail)))]
pub async fn assemble_business_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BusinessReviewDetail>> {
    let org = review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let reach = crate::advisory_routes::reach(&state, &authed, org).await;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        reviews::assemble(tx, &ctx, id, reach).await
    })
    .await?;
    Ok(Json(detail(&state, id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadyInput {
    pub ready: bool,
}

#[utoipa::path(post, path = "/api/v1/advisory/business-reviews/{id}/ready", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = ReadyInput, responses((status = 200, body = BusinessReview)))]
pub async fn ready_business_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ReadyInput>,
) -> ApiResult<Json<BusinessReview>> {
    review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::set_ready(tx, &ctx, id, body.ready).await
        })
        .await?,
    ))
}

/// Delivers it: the snapshot is frozen, it shows in the portal (unless
/// not shared), and `review.delivered` carries the follow-up.
#[utoipa::path(post, path = "/api/v1/advisory/business-reviews/{id}/deliver", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = BusinessReview)))]
pub async fn deliver_business_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BusinessReview>> {
    let org = review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let reach = crate::advisory_routes::reach(&state, &authed, org).await;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::deliver(tx, &ctx, id, reach).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/business-reviews/{id}/cancel", tag = "advisory",
    params(("id" = Uuid, Path)), responses((status = 200, body = BusinessReview)))]
pub async fn cancel_business_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<BusinessReview>> {
    review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::cancel(tx, &ctx, id).await
        })
        .await?,
    ))
}

/// The review as a PDF: its summary and each section.
#[utoipa::path(get, path = "/api/v1/advisory/business-reviews/{id}/pdf", tag = "advisory",
    params(("id" = Uuid, Path)),
    responses((status = 200, description = "The PDF", content_type = "application/pdf", body = Vec<u8>)))]
pub async fn business_review_pdf(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let data = report_record(&state, &authed, id).await?;
    crate::report_render::render_record(&state, huxley_reports::RecordKind::BusinessReview, data)
        .await
}

/// A business review for a report (ADR-133), after checking `advisory:read`.
pub(crate) async fn report_record(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
) -> ApiResult<crate::report_render::RecordData> {
    review_at(state, authed, id, permissions::ADVISORY_READ).await?;
    let d = detail(state, id).await?;
    Ok(review_data(&d))
}

/// What a report sees of a review: the review, its snapshot and action
/// items, and `sections`, each section as a table (`title`, `columns`,
/// `rows` of two cells), as the built-in report shows them.
pub(crate) fn review_data(d: &BusinessReviewDetail) -> crate::report_render::RecordData {
    let mut record = serde_json::to_value(&d.review).unwrap_or_default();
    record["snapshot"] = d.snapshot.clone();
    record["actionItems"] = serde_json::to_value(&d.action_items).unwrap_or_default();
    record["sections"] = review_sections(&d.review, &d.snapshot, &d.action_items);
    crate::report_render::RecordData {
        org_id: d.review.org_id,
        record,
        file_name: format!("business-review-{}.pdf", d.review.id),
        title: format!("{}: {}", d.review.org_name, d.review.title),
    }
}

/// The review's sections as tables.
#[allow(clippy::too_many_lines)] // one arm per kind of section
fn review_sections(r: &BusinessReview, snapshot: &Value, items: &[ActionItem]) -> Value {
    use huxley_analytics::export::{Cell, Table};
    let s = |v: &Value| match v {
        Value::Null => "—".to_owned(),
        Value::String(x) => x.clone(),
        other => other.to_string(),
    };
    let pct = |v: &Value| {
        v.as_f64()
            .map_or_else(|| "—".to_owned(), |n| format!("{n:.0}%"))
    };
    let two = |rows: Vec<(String, String)>| -> Vec<Vec<Cell>> {
        rows.into_iter()
            .map(|(a, b)| vec![Cell::Text(a), Cell::Text(b)])
            .collect()
    };
    let mut tables = Vec::new();
    for sec in snapshot["sections"].as_array().into_iter().flatten() {
        let title = s(&sec["title"]);
        let d = &sec["data"];
        let (columns, rows): (Vec<&str>, Vec<Vec<Cell>>) = match sec["kind"].as_str().unwrap_or("")
        {
            // Left out when assembled (the assembler couldn't read it).
            _ if d["restricted"].as_bool() == Some(true) => (
                vec!["", ""],
                two(vec![(String::new(), "Not included in this review.".into())]),
            ),
            "summary" => {
                let mut rows = vec![("Summary".to_owned(), r.summary.clone().unwrap_or_default())];
                if let Some(t) = &r.talking_points {
                    rows.push(("Talking points".into(), t.clone()));
                }
                (vec!["", ""], two(rows))
            }
            "text" => (vec!["", ""], two(vec![(String::new(), s(&d["body"]))])),
            "service" => (
                vec!["Measure", "This period"],
                two(vec![
                    ("Tickets opened".into(), s(&d["opened"])),
                    ("Tickets resolved".into(), s(&d["resolved"])),
                    ("SLA targets met".into(), pct(&d["slaMet"])),
                    ("Satisfied (surveys)".into(), pct(&d["satisfied"])),
                ]),
            ),
            "health" => (
                vec!["Measure", "Value"],
                two(vec![
                    ("Health score".into(), s(&d["score"])),
                    ("At the period's start".into(), s(&d["before"])),
                ]),
            ),
            "alignment" => {
                let mut rows = vec![
                    ("Alignment".to_owned(), pct(&d["score"])),
                    ("At the period's start".into(), pct(&d["before"])),
                ];
                for m in d["misaligned"].as_array().into_iter().flatten() {
                    rows.push((
                        format!("Misaligned: {}", s(&m["question"])),
                        s(&m["remedy"]),
                    ));
                }
                (vec!["", ""], two(rows))
            }
            "security" => {
                let mut rows = Vec::new();
                for p in d["programs"].as_array().into_iter().flatten() {
                    for f in p["frameworks"].as_array().into_iter().flatten() {
                        rows.push((
                            format!("{}: {}", s(&p["name"]), s(&f["name"])),
                            format!("{}%", s(&f["score"])),
                        ));
                    }
                }
                rows.push(("Open risks".into(), s(&d["openRisks"])));
                rows.push(("Accepted".into(), s(&d["accepted"])));
                for risk in d["topRisks"].as_array().into_iter().flatten() {
                    rows.push((
                        format!("Risk: {}", s(&risk["title"])),
                        format!("{} ({})", s(&risk["score"]), s(&risk["band"])),
                    ));
                }
                (vec!["", ""], two(rows))
            }
            "roadmap" => {
                let mut rows: Vec<(String, String)> = d["initiatives"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| {
                        (
                            s(&i["title"]),
                            format!(
                                "{} to {} · {}",
                                s(&i["start"]),
                                s(&i["end"]),
                                s(&i["status"])
                            ),
                        )
                    })
                    .collect();
                rows.push((
                    "Budget, next 12 months".into(),
                    format!(
                        "{} {} minimum, {} recommended",
                        s(&d["budget"]["currency"]),
                        s(&d["budget"]["minimum"]),
                        s(&d["budget"]["recommended"])
                    ),
                ));
                (vec!["Initiative", "When"], two(rows))
            }
            "recommendations" => (
                vec!["Recommendation", "Cost"],
                two(d["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| {
                        (
                            s(&i["title"]),
                            format!(
                                "{} {} one-time, {}/mo",
                                s(&i["currency"]),
                                s(&i["oneTimeCost"]),
                                s(&i["recurringCost"])
                            ),
                        )
                    })
                    .collect()),
            ),
            "actions" => (
                vec!["Action", "Who"],
                two(items
                    .iter()
                    .filter(|i| i.status == ActionStatus::Open)
                    .map(|i| {
                        (
                            i.title.clone(),
                            format!(
                                "{}{}{}",
                                if i.side == reviews::ActionSide::Msp {
                                    "Us"
                                } else {
                                    "You"
                                },
                                i.owner_name
                                    .as_ref()
                                    .map(|n| format!(" ({n})"))
                                    .unwrap_or_default(),
                                i.due_on.map(|d| format!(", by {d}")).unwrap_or_default()
                            ),
                        )
                    })
                    .collect()),
            ),
            _ => continue,
        };
        tables.push(Table {
            title,
            columns: columns.into_iter().map(String::from).collect(),
            rows,
            note: None,
        });
    }
    let text = |c: &Cell| match c {
        Cell::Text(s) | Cell::Number(s) => s.clone(),
        Cell::Empty => String::new(),
    };
    Value::Array(
        tables
            .iter()
            .map(|t| {
                serde_json::json!({
                    "title": t.title,
                    "columns": t.columns,
                    "rows": t.rows.iter().map(|r| r.iter().map(text).collect::<Vec<_>>()).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

#[utoipa::path(post, path = "/api/v1/advisory/business-reviews/{id}/attendees", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = AttendeeInput, responses((status = 200, body = Vec<Attendee>)))]
pub async fn add_review_attendee(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AttendeeInput>,
) -> ApiResult<Json<Vec<Attendee>>> {
    review_at(&state, &authed, id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            reviews::add_attendee(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AttendanceInput {
    #[serde(default)]
    pub attended: Option<bool>,
    /// Takes them off the list.
    #[serde(default)]
    pub remove: bool,
}

#[utoipa::path(put, path = "/api/v1/advisory/review-attendees/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = AttendanceInput, responses((status = 204)))]
pub async fn set_review_attendance(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AttendanceInput>,
) -> ApiResult<StatusCode> {
    let review = scoped(&state, &OrgScope::System, async |tx| {
        reviews::attendee_review(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    review_at(&state, &authed, review, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        reviews::set_attendance(tx, &ctx, id, body.attended, body.remove).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/advisory/action-items", tag = "advisory",
    params(ActionFilter), responses((status = 200, body = Vec<ActionItem>)))]
pub async fn list_action_items(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<ActionFilter>,
) -> ApiResult<Json<Vec<ActionItem>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::ADVISORY_READ, MODULE)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            reviews::actions(tx, &filter).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/advisory/action-items", tag = "advisory",
    request_body = ActionInput, responses((status = 201, body = ActionItem)))]
pub async fn add_action_item(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ActionInput>,
) -> ApiResult<(StatusCode, Json<ActionItem>)> {
    client_at(&state, &authed, body.org_id, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    let a = scoped(&state, &OrgScope::System, async |tx| {
        reviews::add_action(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(a)))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionStatusInput {
    pub status: ActionStatus,
}

#[utoipa::path(put, path = "/api/v1/advisory/action-items/{id}", tag = "advisory",
    params(("id" = Uuid, Path)), request_body = ActionStatusInput, responses((status = 204)))]
pub async fn set_action_item(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ActionStatusInput>,
) -> ApiResult<StatusCode> {
    let org = scoped(&state, &OrgScope::System, async |tx| {
        reviews::action_org(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    client_at(&state, &authed, org, permissions::ADVISORY_ADVISE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        reviews::set_action_status(tx, &ctx, id, body.status).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
