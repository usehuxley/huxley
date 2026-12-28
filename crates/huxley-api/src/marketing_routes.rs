//! Marketing (ADR-146): campaigns, members and responses, lists, consent
//! and settings.
//!
//! - `marketing:read` where a campaign or list is: see it, its members and
//!   results. Contacts show where the caller can see them.
//! - `marketing:manage` there: create and change campaigns and lists, add
//!   and remove members, set their status. At a contact's organization (or
//!   `crm:manage` there): record their consent.
//! - `marketing:configure` (instance): Settings → Marketing.
//! - A campaign's sales results also need the sales module and
//!   `sales:read`.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_marketing::campaigns::{self, Campaign, CampaignInput, Choice, Filter, Results};
use huxley_marketing::consent::{self, Change, Consent, ConsentInput};
use huxley_marketing::lists::{self, Audience, Contact, ContactQuery, List, ListInput};
use huxley_marketing::members::{
    self, AddMembers, Added, ContactCampaign, Member, MemberFilter, SetStatus,
};
use huxley_marketing::settings::{self, Settings, SettingsInput};
use huxley_marketing::{MODULE, MarketingError};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/marketing/campaigns",
            get(list_campaigns).post(create_campaign),
        )
        .route(
            "/marketing/campaigns/{id}",
            get(get_campaign)
                .put(update_campaign)
                .delete(delete_campaign),
        )
        .route("/marketing/campaigns/{id}/results", get(campaign_results))
        .route(
            "/marketing/campaigns/{id}/members",
            get(list_members).post(add_members),
        )
        .route(
            "/marketing/campaigns/{id}/members/status",
            post(set_member_status),
        )
        .route(
            "/marketing/campaigns/{id}/members/remove",
            post(remove_members),
        )
        .route("/marketing/campaign-options", get(campaign_options))
        .route("/marketing/lists", get(list_lists).post(create_list))
        .route(
            "/marketing/lists/{id}",
            get(get_list).put(update_list).delete(delete_list),
        )
        .route(
            "/marketing/lists/{id}/contacts",
            get(list_contacts).post(add_list_contacts),
        )
        .route(
            "/marketing/lists/{id}/contacts/remove",
            post(remove_list_contacts),
        )
        .route("/marketing/audience", post(preview_audience))
        .route("/marketing/contacts", get(search_contacts))
        .route(
            "/marketing/settings",
            get(get_settings).put(update_settings),
        )
        .route("/contacts/{id}/marketing", get(contact_marketing))
        .route(
            "/contacts/{id}/marketing/consent",
            axum::routing::put(set_consent),
        )
}

pub(crate) fn map(e: MarketingError) -> ApiError {
    match e {
        MarketingError::NotFound => ApiError::not_found(),
        MarketingError::Invalid(field, message) => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        MarketingError::VersionConflict => ApiError::conflict(
            "It was changed by someone else since you loaded it. Reload and try again.",
        ),
        MarketingError::Conflict(message) => ApiError::conflict(message),
        MarketingError::Sqlx(e) => ApiError::internal(&e),
        MarketingError::Db(e) => ApiError::internal(&e),
    }
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub(crate) async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, MarketingError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope).await.map_err(db_err)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

/// Where the caller reads marketing; 403 when nowhere.
pub(crate) async fn reader(state: &AppState, authed: &Authed) -> ApiResult<OrgScope> {
    require_module(state, MODULE).await?;
    let scope = authed
        .module_scope(state, permissions::MARKETING_READ, MODULE)
        .await?;
    if matches!(&scope, OrgScope::Orgs(orgs) if orgs.is_empty()) {
        return Err(ApiError::forbidden());
    }
    Ok(scope)
}

/// `marketing:manage` at an organization with the module on there; the
/// scope to work in.
pub(crate) async fn manager_at(
    state: &AppState,
    authed: &Authed,
    org: Uuid,
) -> ApiResult<OrgScope> {
    require_module_at(state, MODULE, org).await?;
    authed
        .require_at(state, permissions::MARKETING_MANAGE, org)
        .await?;
    reader(state, authed).await
}

/// A record's organization, in system scope (404 when there's none).
pub(crate) async fn org_of(
    state: &AppState,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<Uuid, MarketingError>,
) -> ApiResult<Uuid> {
    scoped(state, &OrgScope::System, f).await
}

/// A campaign the caller may read: its scope (404 when they can't see it).
pub(crate) async fn campaign_reader(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
) -> ApiResult<OrgScope> {
    let scope = reader(state, authed).await?;
    scoped(state, &scope, async |tx| campaigns::get(tx, id).await).await?;
    Ok(scope)
}

/// A campaign the caller may change.
pub(crate) async fn campaign_manager(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
) -> ApiResult<OrgScope> {
    campaign_reader(state, authed, id).await?;
    let org = org_of(state, async |tx| campaigns::org_of(tx, id).await).await?;
    manager_at(state, authed, org).await
}

async fn list_reader(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    let scope = reader(state, authed).await?;
    scoped(state, &scope, async |tx| lists::get(tx, id).await).await?;
    Ok(scope)
}

async fn list_manager(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<OrgScope> {
    list_reader(state, authed, id).await?;
    let org = org_of(state, async |tx| lists::org_of(tx, id).await).await?;
    manager_at(state, authed, org).await
}

/// Campaigns and lists are run by providers.
pub(crate) async fn require_provider(state: &AppState, org: Uuid) -> ApiResult<()> {
    let provider = scoped(state, &OrgScope::System, async |tx| {
        Ok(sqlx::query_scalar::<_, bool>(
            "SELECT kind = 'provider' FROM organizations WHERE id = $1",
        )
        .bind(org)
        .fetch_optional(tx)
        .await?)
    })
    .await?;
    match provider {
        Some(true) => Ok(()),
        Some(false) => Err(ApiError::validation()
            .with_field_error("/orgId", "campaigns and lists belong to a provider")),
        None => Err(ApiError::not_found()),
    }
}

// ---------- campaigns ----------

/// Campaigns you can see.
#[utoipa::path(get, path = "/api/v1/marketing/campaigns", operation_id = "list_campaigns", tag = "marketing",
    params(Filter), responses((status = 200, body = Vec<Campaign>)))]
pub async fn list_campaigns(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<Filter>,
) -> ApiResult<Json<Vec<Campaign>>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            campaigns::list(tx, &filter).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewCampaign {
    /// The provider organization running it.
    pub org_id: Uuid,
    pub campaign: CampaignInput,
}

#[utoipa::path(post, path = "/api/v1/marketing/campaigns", operation_id = "create_campaign", tag = "marketing",
    request_body = NewCampaign,
    responses((status = 201, body = Campaign), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_campaign(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewCampaign>,
) -> ApiResult<(StatusCode, Json<Campaign>)> {
    let scope = manager_at(&state, &authed, body.org_id).await?;
    require_provider(&state, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let c = scoped(&state, &scope, async |tx| {
        campaigns::create(tx, &ctx, body.org_id, &body.campaign).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(c)))
}

#[utoipa::path(get, path = "/api/v1/marketing/campaigns/{id}", operation_id = "get_campaign", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Campaign)))]
pub async fn get_campaign(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Campaign>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| campaigns::get(tx, id).await).await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/marketing/campaigns/{id}", operation_id = "update_campaign", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = CampaignInput,
    responses((status = 200, body = Campaign), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_campaign(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CampaignInput>,
) -> ApiResult<Json<Campaign>> {
    let scope = campaign_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            campaigns::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/marketing/campaigns/{id}", operation_id = "delete_campaign", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_campaign(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let scope = campaign_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| {
        campaigns::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Members by status and, with the sales module and `sales:read`, the
/// leads, opportunities, value won and ROI.
#[utoipa::path(get, path = "/api/v1/marketing/campaigns/{id}/results", operation_id = "campaign_results", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Results)))]
pub async fn campaign_results(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Results>> {
    let scope = campaign_reader(&state, &authed, id).await?;
    let sales = sales_scope(&state, &authed).await?;
    let members_only = scoped(&state, &scope, async |tx| {
        campaigns::results(tx, id, false).await
    })
    .await?;
    let Some(sales) = sales else {
        return Ok(Json(members_only));
    };
    // Leads and opportunities as the caller sees them in sales.
    let with_sales = scoped(&state, &sales, async |tx| {
        campaigns::results(tx, id, true).await
    })
    .await;
    Ok(Json(match with_sales {
        Ok(r) => Results {
            members: members_only.members,
            sales: r.sales,
        },
        // The campaign is outside their sales reach.
        Err(_) => members_only,
    }))
}

/// Where the caller reads sales, if the module is on and they do anywhere.
async fn sales_scope(state: &AppState, authed: &Authed) -> ApiResult<Option<OrgScope>> {
    if require_module(state, huxley_sales::MODULE).await.is_err() {
        return Ok(None);
    }
    let scope = authed
        .module_scope(state, permissions::SALES_READ, huxley_sales::MODULE)
        .await?;
    Ok(match scope {
        OrgScope::Orgs(orgs) if orgs.is_empty() => None,
        scope => Some(scope),
    })
}

/// Campaigns to pick as a lead's or opportunity's source.
#[utoipa::path(get, path = "/api/v1/marketing/campaign-options", operation_id = "campaign_options", tag = "marketing",
    responses((status = 200, body = Vec<Choice>)))]
pub async fn campaign_options(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Choice>>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| campaigns::choices(tx).await).await?,
    ))
}

// ---------- members ----------

#[utoipa::path(get, path = "/api/v1/marketing/campaigns/{id}/members", operation_id = "list_campaign_members", tag = "marketing",
    params(("id" = Uuid, Path), MemberFilter), responses((status = 200, body = Vec<Member>)))]
pub async fn list_members(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(filter): Query<MemberFilter>,
) -> ApiResult<Json<Vec<Member>>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            members::list(tx, id, &filter).await
        })
        .await?,
    ))
}

/// Adds contacts, or everyone on a list now, to a campaign.
#[utoipa::path(post, path = "/api/v1/marketing/campaigns/{id}/members", operation_id = "add_campaign_members", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = AddMembers,
    responses((status = 200, body = Added), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_members(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AddMembers>,
) -> ApiResult<Json<Added>> {
    let scope = campaign_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            members::add(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MarketingChanged {
    /// How many changed.
    pub changed: u64,
}

/// Sets members' status (responded, registered, attended…).
#[utoipa::path(post, path = "/api/v1/marketing/campaigns/{id}/members/status", operation_id = "set_campaign_member_status", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = SetStatus, responses((status = 200, body = MarketingChanged)))]
pub async fn set_member_status(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SetStatus>,
) -> ApiResult<Json<MarketingChanged>> {
    let scope = campaign_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    let changed = scoped(&state, &scope, async |tx| {
        members::set_status(tx, &ctx, id, &body).await
    })
    .await?;
    Ok(Json(MarketingChanged { changed }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MarketingContactIds {
    pub contact_ids: Vec<Uuid>,
}

#[utoipa::path(post, path = "/api/v1/marketing/campaigns/{id}/members/remove", operation_id = "remove_campaign_members", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = MarketingContactIds, responses((status = 200, body = MarketingChanged)))]
pub async fn remove_members(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<MarketingContactIds>,
) -> ApiResult<Json<MarketingChanged>> {
    let scope = campaign_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    let changed = scoped(&state, &scope, async |tx| {
        members::remove(tx, &ctx, id, &body.contact_ids).await
    })
    .await?;
    Ok(Json(MarketingChanged { changed }))
}

// ---------- lists ----------

#[utoipa::path(get, path = "/api/v1/marketing/lists", operation_id = "list_marketing_lists", tag = "marketing",
    responses((status = 200, body = Vec<List>)))]
pub async fn list_lists(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<List>>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| lists::list(tx).await).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewMarketingList {
    /// The provider organization it belongs to.
    pub org_id: Uuid,
    pub list: ListInput,
}

#[utoipa::path(post, path = "/api/v1/marketing/lists", operation_id = "create_marketing_list", tag = "marketing",
    request_body = NewMarketingList,
    responses((status = 201, body = List), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_list(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewMarketingList>,
) -> ApiResult<(StatusCode, Json<List>)> {
    let scope = manager_at(&state, &authed, body.org_id).await?;
    require_provider(&state, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let l = scoped(&state, &scope, async |tx| {
        lists::create(tx, &ctx, body.org_id, &body.list).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(l)))
}

#[utoipa::path(get, path = "/api/v1/marketing/lists/{id}", operation_id = "get_marketing_list", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = List)))]
pub async fn get_list(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<List>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| lists::get(tx, id).await).await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/marketing/lists/{id}", operation_id = "update_marketing_list", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = ListInput, responses((status = 200, body = List)))]
pub async fn update_list(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ListInput>,
) -> ApiResult<Json<List>> {
    let scope = list_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            lists::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/marketing/lists/{id}", operation_id = "delete_marketing_list", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_list(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let scope = list_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &scope, async |tx| lists::delete(tx, &ctx, id).await).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Who's on a list now (a dynamic list's filter, resolved).
#[utoipa::path(get, path = "/api/v1/marketing/lists/{id}/contacts", operation_id = "list_marketing_list_contacts", tag = "marketing",
    params(("id" = Uuid, Path), ContactQuery), responses((status = 200, body = Vec<Contact>)))]
pub async fn list_contacts(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(query): Query<ContactQuery>,
) -> ApiResult<Json<Vec<Contact>>> {
    let scope = list_reader(&state, &authed, id).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            lists::contacts(tx, id, &query).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/marketing/lists/{id}/contacts", operation_id = "add_marketing_list_contacts", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = MarketingContactIds, responses((status = 200, body = MarketingChanged)))]
pub async fn add_list_contacts(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<MarketingContactIds>,
) -> ApiResult<Json<MarketingChanged>> {
    let scope = list_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    let changed = scoped(&state, &scope, async |tx| {
        lists::add(tx, &ctx, id, &body.contact_ids).await
    })
    .await?;
    Ok(Json(MarketingChanged { changed }))
}

#[utoipa::path(post, path = "/api/v1/marketing/lists/{id}/contacts/remove", operation_id = "remove_marketing_list_contacts", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = MarketingContactIds, responses((status = 200, body = MarketingChanged)))]
pub async fn remove_list_contacts(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<MarketingContactIds>,
) -> ApiResult<Json<MarketingChanged>> {
    let scope = list_manager(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    let changed = scoped(&state, &scope, async |tx| {
        lists::remove(tx, &ctx, id, &body.contact_ids).await
    })
    .await?;
    Ok(Json(MarketingChanged { changed }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudiencePreviewRequest {
    /// The provider organization whose contacts (and those below) it reaches.
    pub org_id: Uuid,
    #[serde(default)]
    pub filter: Audience,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AudiencePreview {
    /// How many contacts match.
    pub count: i64,
    /// The first 50 of them.
    pub sample: Vec<Contact>,
}

/// How many contacts a dynamic list's filter matches, and some of them.
#[utoipa::path(post, path = "/api/v1/marketing/audience", operation_id = "preview_marketing_audience", tag = "marketing",
    request_body = AudiencePreviewRequest, responses((status = 200, body = AudiencePreview)))]
pub async fn preview_audience(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<AudiencePreviewRequest>,
) -> ApiResult<Json<AudiencePreview>> {
    let scope = reader(&state, &authed).await?;
    authed
        .require_at(&state, permissions::MARKETING_READ, body.org_id)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            let count = lists::count(tx, body.org_id, &body.filter).await?;
            let sample = lists::resolve(
                tx,
                body.org_id,
                &body.filter,
                &ContactQuery {
                    q: None,
                    limit: Some(50),
                },
            )
            .await?;
            Ok(AudiencePreview { count, sample })
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct MarketingContactSearch {
    /// Contacts of this organization and those below it.
    pub org_id: Uuid,
    /// In the name, the email or the company.
    pub q: Option<String>,
    /// At most this many (default 50).
    pub limit: Option<i64>,
}

/// Contacts to add to a campaign or list.
#[utoipa::path(get, path = "/api/v1/marketing/contacts", operation_id = "search_marketing_contacts", tag = "marketing",
    params(MarketingContactSearch), responses((status = 200, body = Vec<Contact>)))]
pub async fn search_contacts(
    State(state): State<AppState>,
    authed: Authed,
    Query(query): Query<MarketingContactSearch>,
) -> ApiResult<Json<Vec<Contact>>> {
    let scope = reader(&state, &authed).await?;
    authed
        .require_at(&state, permissions::MARKETING_READ, query.org_id)
        .await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            lists::resolve(
                tx,
                query.org_id,
                &Audience::default(),
                &ContactQuery {
                    q: query.q.clone(),
                    limit: Some(query.limit.unwrap_or(50).clamp(1, 500)),
                },
            )
            .await
        })
        .await?,
    ))
}

// ---------- contacts ----------

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContactMarketing {
    pub consent: Consent,
    pub history: Vec<Change>,
    pub campaigns: Vec<ContactCampaign>,
    /// Whether the caller may record the contact's consent.
    pub can_manage: bool,
}

/// The contact's organization, if the caller can see the contact there
/// with `marketing:read`.
async fn contact_org(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<(OrgScope, Uuid)> {
    let scope = reader(state, authed).await?;
    let org = scoped(state, &scope, async |tx| {
        sqlx::query_scalar::<_, Uuid>("SELECT org_id FROM crm_contacts WHERE id = $1")
            .bind(id)
            .fetch_optional(tx)
            .await?
            .ok_or(MarketingError::NotFound)
    })
    .await?;
    Ok((scope, org))
}

async fn can_manage_contact(state: &AppState, authed: &Authed, org: Uuid) -> bool {
    authed
        .require_at(state, permissions::MARKETING_MANAGE, org)
        .await
        .is_ok()
        || authed
            .require_at(state, permissions::CRM_MANAGE, org)
            .await
            .is_ok()
}

/// A contact's consent (and its history), and the campaigns they're in.
#[utoipa::path(get, path = "/api/v1/contacts/{id}/marketing", operation_id = "get_contact_marketing", tag = "marketing",
    params(("id" = Uuid, Path)), responses((status = 200, body = ContactMarketing)))]
pub async fn contact_marketing(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ContactMarketing>> {
    let (scope, org) = contact_org(&state, &authed, id).await?;
    let can_manage = can_manage_contact(&state, &authed, org).await;
    let (consent, history, campaigns) = scoped(&state, &scope, async |tx| {
        Ok((
            consent::get(tx, id).await?,
            consent::history(tx, id).await?,
            members::for_contact(tx, id).await?,
        ))
    })
    .await?;
    Ok(Json(ContactMarketing {
        consent,
        history,
        campaigns,
        can_manage,
    }))
}

/// Records a contact's marketing consent.
#[utoipa::path(put, path = "/api/v1/contacts/{id}/marketing/consent", operation_id = "set_contact_consent", tag = "marketing",
    params(("id" = Uuid, Path)), request_body = ConsentInput,
    responses((status = 200, body = Consent), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_consent(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ConsentInput>,
) -> ApiResult<Json<Consent>> {
    let (scope, org) = contact_org(&state, &authed, id).await?;
    require_module_at(&state, MODULE, org).await?;
    if !can_manage_contact(&state, &authed, org).await {
        return Err(ApiError::forbidden());
    }
    // Only people's own changes come in through their links and forms.
    if matches!(
        body.source,
        Some(consent::ConsentSource::EmailLink | consent::ConsentSource::OneClick)
    ) {
        return Err(ApiError::validation()
            .with_field_error("/source", "set by the person, from a campaign email"));
    }
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            consent::set(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

// ---------- settings ----------

/// The From addresses of the system mailer and the marketing mailer,
/// whose domains the marketing sender may use.
pub(crate) fn mailer_from(state: &AppState) -> Vec<String> {
    let mut out: Vec<String> = [state.auth.mailer(), state.auth.marketing_mailer()]
        .iter()
        .filter_map(|m| m.from_address())
        .collect();
    out.dedup();
    out
}

#[utoipa::path(get, path = "/api/v1/marketing/settings", operation_id = "get_marketing_settings", tag = "marketing",
    responses((status = 200, body = Settings)))]
pub async fn get_settings(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Settings>> {
    require_module(&state, MODULE).await?;
    if !authed
        .principal
        .can_instance(permissions::MARKETING_CONFIGURE)
    {
        reader(&state, &authed).await?;
    }
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            settings::get(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/marketing/settings", operation_id = "update_marketing_settings", tag = "marketing",
    request_body = SettingsInput, responses((status = 200, body = Settings)))]
pub async fn update_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<SettingsInput>,
) -> ApiResult<Json<Settings>> {
    require_module(&state, MODULE).await?;
    authed.require_instance(permissions::MARKETING_CONFIGURE)?;
    let ctx = authed.user.ctx.clone();
    let mailer_from = mailer_from(&state);
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            settings::update(tx, &ctx, &body, &mailer_from).await
        })
        .await?,
    ))
}
