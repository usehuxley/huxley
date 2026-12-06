//! Quotes (design doc §8.10, ADR-064): drafting, sending (each send kept
//! as a revision), the client's answer, and a PDF.
//!
//! - `sales:read` at the client: its quotes, their revisions and PDFs.
//! - `sales:write`: create, change, send, record the answer and delete.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_sales::MODULE;
use huxley_sales::quotes::{self, DecisionInput, Quote, QuoteInput, Revision};
use huxley_sales::review::{self, Comment, CommentInput, ReviewState};
use huxley_sales::signing::{self, Signature};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use serde_json::Value;

use crate::authz::Authed;
use crate::costs::CostView;
use crate::module_routes::require_module;
use crate::sales_routes::{access_at, org_of, scoped};
use crate::{ApiError, ApiResult, AppState};

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list_quotes).post(create_quote))
        .route(
            "/{id}",
            get(get_quote).put(update_quote).delete(delete_quote),
        )
        .route("/{id}/send", post(send_quote))
        .route("/{id}/decision", post(decide_quote))
        .route("/{id}/revisions", get(quote_revisions))
        .route("/{id}/pdf", get(quote_pdf))
        .route("/{id}/signature", get(quote_signature))
        .route("/{id}/signature.png", get(quote_signature_image))
        .route("/{id}/review", get(quote_review).post(submit_review))
        .route("/{id}/comments", get(quote_comments).post(add_comment))
        .route("/{id}/comments/{comment}/resolve", post(resolve_comment))
}

async fn quote_access(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<OrgScope> {
    let org = org_of(state, async |tx| quotes::org_of(tx, id).await).await?;
    access_at(state, authed, org, permission).await
}

/// Quotes you can see, newest first.
#[utoipa::path(get, path = "/api/v1/quotes", operation_id = "list_quotes", tag = "sales",
    params(quotes::Filter), responses((status = 200, body = Vec<Quote>)))]
pub async fn list_quotes(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<quotes::Filter>,
) -> ApiResult<Json<Value>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::SALES_READ, MODULE)
        .await?;
    let list = scoped(&state, &scope, async |tx| quotes::list(tx, &filter).await).await?;
    Ok(Json(CostView::load(&state, &authed).await?.each(&list)?))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateQuoteRequest {
    /// The client it's for.
    pub org_id: Uuid,
    pub quote: QuoteInput,
}

/// Drafts a quote.
#[utoipa::path(post, path = "/api/v1/quotes", operation_id = "create_quote", tag = "sales",
    request_body = CreateQuoteRequest,
    responses((status = 201, body = Quote), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_quote(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateQuoteRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let scope = access_at(&state, &authed, body.org_id, permissions::SALES_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let costs = CostView::load(&state, &authed).await?;
    let mut input = body.quote;
    // Lines take their catalog cost unless someone who sees costs set one.
    if !costs.sees(body.org_id) {
        for line in &mut input.lines {
            line.unit_cost = None;
        }
    }
    let q = scoped(&state, &scope, async |tx| {
        quotes::create(tx, &ctx, body.org_id, &input).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(costs.one(q.org_id, &q)?)))
}

#[utoipa::path(get, path = "/api/v1/quotes/{id}", operation_id = "get_quote", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 200, body = Quote)))]
pub async fn get_quote(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_READ).await?;
    let q = scoped(&state, &scope, async |tx| quotes::get(tx, id).await).await?;
    Ok(Json(
        CostView::load(&state, &authed).await?.one(q.org_id, &q)?,
    ))
}

/// Saves the quote and all its lines (send the version you read). A sent
/// quote goes back to draft as its next revision.
#[utoipa::path(put, path = "/api/v1/quotes/{id}", operation_id = "update_quote", tag = "sales",
    params(("id" = Uuid, Path)), request_body = QuoteInput,
    responses((status = 200, body = Quote), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_quote(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<QuoteInput>,
) -> ApiResult<Json<Value>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let costs = CostView::load(&state, &authed).await?;
    let mut input = body;
    let q = scoped(&state, &scope, async |tx| {
        let current = quotes::get(tx, id).await?;
        // Someone who can't see costs keeps each line's cost as it is (a new
        // line takes its catalog cost).
        if !costs.sees(current.org_id) {
            for line in &mut input.lines {
                line.unit_cost = line
                    .id
                    .and_then(|l| current.lines.iter().find(|c| c.id == l))
                    .map(|c| c.unit_cost);
            }
        }
        quotes::update(tx, &ctx, id, &input).await
    })
    .await?;
    Ok(Json(costs.one(q.org_id, &q)?))
}

/// Deletes a quote that was never sent.
#[utoipa::path(delete, path = "/api/v1/quotes/{id}", operation_id = "delete_quote", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 204), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_quote(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        quotes::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendQuoteRequest {
    pub version: i32,
    /// Send it though it needs an approved review (`sales:review:override`;
    /// recorded).
    #[serde(default)]
    pub override_review: bool,
}

/// Marks a draft sent, keeping what was sent as its revision. A quote that
/// needs review takes an approved review of this revision first (409
/// otherwise), unless sent with `overrideReview`.
#[utoipa::path(post, path = "/api/v1/quotes/{id}/send", operation_id = "send_quote", tag = "sales",
    params(("id" = Uuid, Path)), request_body = SendQuoteRequest,
    responses((status = 200, body = Quote), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn send_quote(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SendQuoteRequest>,
) -> ApiResult<Json<Value>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_WRITE).await?;
    if body.override_review {
        let org = org_of(&state, async |tx| quotes::org_of(tx, id).await).await?;
        authed
            .require_at(&state, permissions::SALES_OVERRIDE, org)
            .await?;
    }
    let ctx = authed.user.ctx.clone();
    let q = scoped(&state, &scope, async |tx| {
        quotes::send(tx, &ctx, id, body.version, body.override_review).await
    })
    .await?;
    Ok(Json(
        CostView::load(&state, &authed).await?.one(q.org_id, &q)?,
    ))
}

/// Records the client's acceptance (with the options taken) or decline.
/// Accepting wins its open opportunity.
#[utoipa::path(post, path = "/api/v1/quotes/{id}/decision", operation_id = "decide_quote", tag = "sales",
    params(("id" = Uuid, Path)), request_body = DecisionInput,
    responses((status = 200, body = Quote), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn decide_quote(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DecisionInput>,
) -> ApiResult<Json<Value>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let q = scoped(&state, &scope, async |tx| {
        quotes::decide(tx, &ctx, id, &body).await
    })
    .await?;
    Ok(Json(
        CostView::load(&state, &authed).await?.one(q.org_id, &q)?,
    ))
}

/// What was sent each time, newest first.
#[utoipa::path(get, path = "/api/v1/quotes/{id}/revisions", operation_id = "quote_revisions", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Revision>)))]
pub async fn quote_revisions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_READ).await?;
    let org = org_of(&state, async |tx| quotes::org_of(tx, id).await).await?;
    let list = scoped(&state, &scope, async |tx| quotes::revisions(tx, id).await).await?;
    Ok(Json(
        CostView::load(&state, &authed).await?.one(org, &list)?,
    ))
}

/// The quote as a PDF: its lines, options and totals.
#[utoipa::path(get, path = "/api/v1/quotes/{id}/pdf", operation_id = "quote_pdf", tag = "sales",
    params(("id" = Uuid, Path)),
    responses((status = 200, description = "The PDF", content_type = "application/pdf", body = Vec<u8>)))]
pub async fn quote_pdf(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_READ).await?;
    let q = scoped(&state, &scope, async |tx| quotes::get(tx, id).await).await?;
    let bytes = render_pdf(&q);
    Response::builder()
        .header(axum::http::header::CONTENT_TYPE, "application/pdf")
        .header(
            axum::http::header::CONTENT_DISPOSITION,
            format!(
                "attachment; filename=\"Q-{}-r{}.pdf\"",
                q.number, q.revision
            ),
        )
        .body(axum::body::Body::from(bytes))
        .map_err(|e| ApiError::internal(&e))
}

/// The Scope of Work a quote carries, as a table for its PDF.
fn scope_table(q: &Quote) -> Option<huxley_analytics::export::Table> {
    use huxley_analytics::export::{Cell, Table};
    let sow = q.scope.as_ref()?;
    Some(Table {
        title: format!("Scope of work (version {})", sow.number),
        columns: vec![String::new(), String::new()],
        rows: sow
            .sections
            .iter()
            .map(|x| vec![Cell::Text(x.title.clone()), Cell::Text(x.body.clone())])
            .collect(),
        note: None,
    })
}

fn render_pdf(q: &Quote) -> Vec<u8> {
    use huxley_analytics::export::{Cell, Table, pdf};
    use huxley_sales::quotes::{Billing, LineKind};
    let money = |d: rust_decimal::Decimal| format!("{} {}", q.currency, d.round_dp(2));
    let billing = |b: Billing| match b {
        Billing::OneTime => "one-time",
        Billing::Monthly => "monthly",
        Billing::Quarterly => "quarterly",
        Billing::Annual => "annual",
    };
    let row = |l: &huxley_sales::quotes::Line| {
        vec![
            Cell::Text(match &l.sku {
                Some(sku) => format!("{} ({sku})", l.name),
                None => l.name.clone(),
            }),
            Cell::Number(format!("{} {}", l.quantity.normalize(), l.unit)),
            Cell::Number(money(l.unit_price)),
            Cell::Number(if l.discount_pct.is_zero() {
                String::new()
            } else {
                format!("{}%", l.discount_pct.normalize())
            }),
            Cell::Text(billing(l.billing).into()),
            Cell::Number(money(l.total)),
        ]
    };
    let columns: Vec<String> = [
        "Item",
        "Quantity",
        "Unit price",
        "Discount",
        "Billing",
        "Total",
    ]
    .map(String::from)
    .to_vec();
    let mut tables = Vec::new();
    let mut current = Table {
        title: "Quote".into(),
        columns: columns.clone(),
        rows: Vec::new(),
        note: None,
    };
    let mut options = Vec::new();
    for l in &q.lines {
        if l.kind == LineKind::Heading {
            if !current.rows.is_empty() {
                tables.push(current);
            }
            current = Table {
                title: l.name.clone(),
                columns: columns.clone(),
                rows: Vec::new(),
                note: None,
            };
        } else if l.optional {
            options.push(row(l));
        } else {
            current.rows.push(row(l));
        }
    }
    if !current.rows.is_empty() {
        tables.push(current);
    }
    if !options.is_empty() {
        tables.push(Table {
            title: "Options".into(),
            columns,
            rows: options,
            note: Some("Not in the totals unless taken.".into()),
        });
    }
    tables.extend(scope_table(q));
    let t = &q.totals;
    tables.push(Table {
        title: "Totals".into(),
        columns: vec![String::new(), String::new()],
        rows: vec![
            vec![
                Cell::Text("One-time".into()),
                Cell::Number(money(t.one_time)),
            ],
            vec![Cell::Text("Monthly".into()), Cell::Number(money(t.monthly))],
            vec![
                Cell::Text("First year".into()),
                Cell::Number(money(t.first_year)),
            ],
        ],
        note: (!q.terms.is_empty()).then(|| q.terms.clone()),
    });
    let sub = format!(
        "{} · revision {}{}",
        q.org_name,
        q.revision,
        q.valid_until
            .map(|d| format!(" · valid until {d}"))
            .unwrap_or_default()
    );
    pdf(&format!("Quote Q-{}: {}", q.number, q.title), &sub, &tables)
}

/// How the client answered in the portal: who, what (the revision's
/// SHA-256), from where and when. 404 if not answered there.
#[utoipa::path(get, path = "/api/v1/quotes/{id}/signature", operation_id = "quote_signature", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 200, body = Signature), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn quote_signature(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Signature>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_READ).await?;
    scoped(&state, &scope, async |tx| signing::signature(tx, id).await)
        .await?
        .map(Json)
        .ok_or_else(ApiError::not_found)
}

/// The signature drawn when the quote was accepted in the portal.
#[utoipa::path(get, path = "/api/v1/quotes/{id}/signature.png", operation_id = "quote_signature_image", tag = "sales",
    params(("id" = Uuid, Path)),
    responses((status = 200, description = "The signature", content_type = "image/png", body = Vec<u8>)))]
pub async fn quote_signature_image(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_READ).await?;
    let png = scoped(&state, &scope, async |tx| {
        signing::signature_image(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    Response::builder()
        .header(axum::http::header::CONTENT_TYPE, "image/png")
        .header(axum::http::header::CACHE_CONTROL, "private, max-age=3600")
        .body(axum::body::Body::from(png))
        .map_err(|e| ApiError::internal(&e))
}

/// Its review state, with the open approval for the caller to decide.
#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuoteReviewView {
    #[serde(flatten)]
    pub state: ReviewState,
    /// The review workflow's open approval, if any.
    pub approval_id: Option<Uuid>,
    /// The caller is one of its approvers.
    pub can_decide: bool,
    /// The caller may send it without an approved review.
    pub can_override: bool,
}

async fn review_view(
    state: &AppState,
    authed: &Authed,
    scope: &OrgScope,
    id: Uuid,
) -> ApiResult<QuoteReviewView> {
    let user = authed.user.auth.user.id;
    let (review, open) = scoped(state, scope, async |tx| {
        let review = review::state(tx, id).await?;
        let open = review::open_approval(tx, id, user).await?;
        Ok((review, open))
    })
    .await?;
    let org = org_of(state, async |tx| quotes::org_of(tx, id).await).await?;
    let mut review = review;
    if !CostView::load(state, authed).await?.sees(org) {
        review.hide_costs();
    }
    let can_override = authed
        .require_at(state, permissions::SALES_OVERRIDE, org)
        .await
        .is_ok();
    Ok(QuoteReviewView {
        state: review,
        approval_id: open.map(|(a, _)| a),
        can_decide: open.is_some_and(|(_, me)| me),
        can_override,
    })
}

#[utoipa::path(get, path = "/api/v1/quotes/{id}/review", operation_id = "quote_review", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 200, body = QuoteReviewView)))]
pub async fn quote_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<QuoteReviewView>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_READ).await?;
    Ok(Json(review_view(&state, &authed, &scope, id).await?))
}

/// Submits a draft for review (send the version you read). Raises
/// `quote.submitted_for_review` for the review workflow (the Quote review
/// pack).
#[utoipa::path(post, path = "/api/v1/quotes/{id}/review", operation_id = "submit_quote_review", tag = "sales",
    params(("id" = Uuid, Path)), request_body = SendQuoteRequest,
    responses((status = 200, body = QuoteReviewView), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn submit_review(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SendQuoteRequest>,
) -> ApiResult<Json<QuoteReviewView>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        review::submit(tx, &ctx, id, body.version).await
    })
    .await?;
    Ok(Json(review_view(&state, &authed, &scope, id).await?))
}

/// The quote's comments, oldest first (replies point at their thread).
#[utoipa::path(get, path = "/api/v1/quotes/{id}/comments", operation_id = "quote_comments", tag = "sales",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<Comment>)))]
pub async fn quote_comments(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Comment>>> {
    let scope = quote_access(&state, &authed, id, permissions::SALES_READ).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| review::comments(tx, id).await).await?,
    ))
}

/// Commenting is part of editing or reviewing a quote: `sales:write`
/// there, or deciding its open review. Reading isn't enough.
async fn may_comment(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    let scope = quote_access(state, authed, id, permissions::SALES_READ).await?;
    if quote_access(state, authed, id, permissions::SALES_WRITE)
        .await
        .is_ok()
    {
        return Ok(scope);
    }
    let me = authed.user.auth.user.id;
    let review = scoped(state, &OrgScope::System, async |tx| {
        huxley_sales::review::open_approval(tx, id, me).await
    })
    .await?;
    if matches!(review, Some((_, true))) {
        Ok(scope)
    } else {
        Err(ApiError::forbidden())
    }
}

/// Comments on the quote or one of its lines, telling anyone @mentioned.
#[utoipa::path(post, path = "/api/v1/quotes/{id}/comments", operation_id = "add_quote_comment", tag = "sales",
    params(("id" = Uuid, Path)), request_body = CommentInput,
    responses((status = 201, body = Comment), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_comment(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CommentInput>,
) -> ApiResult<(StatusCode, Json<Comment>)> {
    let scope = may_comment(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    let c = scoped(&state, &scope, async |tx| {
        review::comment(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(c)))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveRequest {
    pub resolved: bool,
}

/// Resolves a comment thread, or opens it again.
#[utoipa::path(post, path = "/api/v1/quotes/{id}/comments/{comment}/resolve", operation_id = "resolve_quote_comment",
    tag = "sales", params(("id" = Uuid, Path), ("comment" = Uuid, Path)), request_body = ResolveRequest,
    responses((status = 204)))]
pub async fn resolve_comment(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, comment)): Path<(Uuid, Uuid)>,
    Json(body): Json<ResolveRequest>,
) -> ApiResult<StatusCode> {
    let scope = may_comment(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        review::resolve(tx, &ctx, id, comment, body.resolved).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
