//! The `crm` module's API (design doc §8.1, ADR-035): company details,
//! sites and contacts. Every route checks that the module is active at the
//! organization concerned (404 otherwise), then `crm:read` or `crm:manage`
//! there.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_crm::companies::{self, Company, CompanyInput, CompanySummary, Listing};
use huxley_crm::contacts::{self, Contact, ContactCompany, ContactInput, ContactPage};
use huxley_crm::maps::{self, GeocodeCounts, MapSettings, MapSettingsInput, MapView};
use huxley_crm::sites::{self, Site, SiteInput};
use huxley_crm::team::{self, AccountTeamInput, AccountTeamMember, TeamRole, TeamRoleInput};
use huxley_crm::{CrmError, MODULE};
use huxley_db::{OrgScope, begin_scoped};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::require_module_at;
use crate::{ApiError, ApiResult, AppState};

/// Routes under `/api/v1/orgs/{id}`.
pub fn org_routes() -> Router<AppState> {
    Router::new()
        .route("/{id}/company", get(get_company).put(update_company))
        .route("/{id}/sites", get(list_sites).post(create_site))
        .route("/{id}/contacts", get(list_contacts).post(create_contact))
        .route(
            "/{id}/account-team",
            get(list_account_team).post(add_to_account_team),
        )
}

/// `/api/v1/companies`, `/api/v1/sites` and `/api/v1/contacts`.
pub fn record_routes() -> Router<AppState> {
    Router::new()
        .route("/companies", get(list_companies))
        .route("/companies/sites", get(client_site_map))
        .route(
            "/sites/{id}",
            get(get_site).put(update_site).delete(archive_site),
        )
        .route(
            "/contacts/{id}",
            get(get_contact).put(update_contact).delete(archive_contact),
        )
        .route("/contacts/{id}/companies", put(set_contact_companies))
        .route("/account-team/{id}", delete(remove_from_account_team))
        .route(
            "/account-team-roles",
            get(list_team_roles).post(create_team_role),
        )
        .route(
            "/account-team-roles/{id}",
            put(update_team_role).delete(archive_team_role),
        )
}

fn map(e: CrmError) -> ApiError {
    match e {
        CrmError::NotFound => ApiError::not_found(),
        CrmError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        CrmError::VersionConflict => ApiError::conflict(
            "It was changed by someone else since you loaded it. Reload and try again.",
        ),
        CrmError::Db(e) => ApiError::internal(&e),
        CrmError::Sqlx(e) => ApiError::internal(&e),
    }
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

/// The module is on at `org_id` and the caller holds `permission` there.
async fn allow(state: &AppState, authed: &Authed, permission: &str, org_id: Uuid) -> ApiResult<()> {
    require_module_at(state, MODULE, org_id).await?;
    authed.require_at(state, permission, org_id).await
}

/// The organization a site or contact belongs to (404 if there's none).
async fn owner(state: &AppState, table: &str, id: Uuid) -> ApiResult<Uuid> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let org: Option<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT org_id FROM {table} WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    org.ok_or_else(ApiError::not_found)
}

/// Runs `f` in a transaction scoped to what the caller can see.
async fn scoped<T>(
    state: &AppState,
    authed: &Authed,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, CrmError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct CompanyListParams {
    /// Matches names.
    pub search: Option<String>,
    /// Include provider organizations too (default: clients only).
    #[serde(default)]
    pub providers: bool,
    /// `client` or `provider`: only organizations of this kind. Providers
    /// include the root organization. Overrides `providers`.
    pub kind: Option<String>,
}

/// Companies you can see with `crm:read`, by name (at most 500), with
/// their details and how many contacts and sites they have. Organizations
/// where the module is turned off are left out. `openTickets` is there only
/// for organizations where you may read tickets (with the service desk).
#[utoipa::path(get, path = "/api/v1/companies", tag = "crm", params(CompanyListParams),
    responses((status = 200, body = Vec<CompanySummary>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_companies(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<CompanyListParams>,
) -> ApiResult<Json<Vec<CompanySummary>>> {
    crate::module_routes::require_module(&state, MODULE).await?;
    let listing = match (params.kind.as_deref(), params.providers) {
        (Some("client"), _) | (None, false) => Listing::Clients,
        (Some("provider"), _) => Listing::Providers,
        (None, true) => Listing::ClientsAndProviders,
        (Some(_), _) => {
            return Err(
                ApiError::validation().with_field_error("/kind", "Use `client` or `provider`.")
            );
        }
    };
    let scope = authed
        .module_scope(&state, permissions::CRM_READ, MODULE)
        .await?;
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let mut companies = companies::list(&mut tx, params.search.as_deref(), listing)
        .await
        .map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    open_tickets(&state, &authed, &mut companies).await?;
    Ok(Json(companies))
}

/// Every client's sites on one map (sc-295): those with a location, in
/// the organizations where you hold `crm:read` (with the module on), at
/// most 20,000 (with each client's own directions link), and how many have
/// no location yet.
#[utoipa::path(get, path = "/api/v1/companies/sites", tag = "crm",
    responses((status = 200, body = huxley_crm::sites::SiteMap)))]
pub async fn client_site_map(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<huxley_crm::sites::SiteMap>> {
    crate::module_routes::require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::CRM_READ, MODULE)
        .await?;
    if matches!(&scope, OrgScope::Orgs(orgs) if orgs.is_empty()) {
        return Err(ApiError::forbidden());
    }
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let found = sites::client_map(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(found))
}

/// Fills in open-ticket counts (sc-280), counted in the caller's ticket
/// read scope, and only for organizations in it: no count, not a zero,
/// where they can't read tickets.
async fn open_tickets(
    state: &AppState,
    authed: &Authed,
    companies: &mut [CompanySummary],
) -> ApiResult<()> {
    let scope = authed
        .module_scope(state, permissions::TICKET_READ, huxley_servicedesk::MODULE)
        .await?;
    let orgs: Vec<Uuid> = companies
        .iter()
        .map(|c| c.org_id)
        .filter(|o| match &scope {
            OrgScope::System => true,
            OrgScope::Orgs(readable) => readable.contains(o),
        })
        .collect();
    if orgs.is_empty() {
        return Ok(());
    }
    let mut tx = begin_scoped(&state.db, &scope).await.map_err(db_err)?;
    let counts = huxley_servicedesk::tickets::open_counts(&mut tx, &orgs)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(db_err)?;
    for c in companies.iter_mut().filter(|c| orgs.contains(&c.org_id)) {
        c.open_tickets = Some(counts.get(&c.org_id).copied().unwrap_or(0));
    }
    Ok(())
}

/// An organization's company details.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/company", tag = "crm",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Company), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_company(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Company>> {
    allow(&state, &authed, permissions::CRM_READ, id).await?;
    Ok(Json(
        scoped(&state, &authed, async |tx| companies::get(tx, id).await).await?,
    ))
}

/// Saves an organization's company details. Send back the `version` you
/// read (0 the first time).
#[utoipa::path(put, path = "/api/v1/orgs/{id}/company", tag = "crm",
    params(("id" = Uuid, Path)), request_body = CompanyInput,
    responses((status = 200, body = Company), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_company(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CompanyInput>,
) -> ApiResult<Json<Company>> {
    allow(&state, &authed, permissions::CRM_MANAGE, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &authed, async |tx| {
            companies::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedParams {
    #[serde(default)]
    pub include_archived: bool,
}

/// An organization's sites, the primary one first.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/sites", tag = "crm",
    params(("id" = Uuid, Path), ArchivedParams),
    responses((status = 200, body = Vec<Site>)))]
pub async fn list_sites(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<ArchivedParams>,
) -> ApiResult<Json<Vec<Site>>> {
    allow(&state, &authed, permissions::CRM_READ, id).await?;
    Ok(Json(
        scoped(&state, &authed, async |tx| {
            sites::list(tx, id, params.include_archived).await
        })
        .await?,
    ))
}

/// Adds a site. An organization's first site is its primary one.
#[utoipa::path(post, path = "/api/v1/orgs/{id}/sites", tag = "crm",
    params(("id" = Uuid, Path)), request_body = SiteInput,
    responses((status = 201, body = Site), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_site(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SiteInput>,
) -> ApiResult<(StatusCode, Json<Site>)> {
    allow(&state, &authed, permissions::CRM_MANAGE, id).await?;
    let ctx = authed.user.ctx.clone();
    let site = scoped(&state, &authed, async |tx| {
        sites::create(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(site)))
}

#[utoipa::path(get, path = "/api/v1/sites/{id}", tag = "crm",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Site), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_site(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Site>> {
    let org = owner(&state, "crm_sites", id).await?;
    allow(&state, &authed, permissions::CRM_READ, org).await?;
    Ok(Json(
        scoped(&state, &authed, async |tx| sites::get(tx, id).await).await?,
    ))
}

/// Changes a site. Send back the `version` you read.
#[utoipa::path(put, path = "/api/v1/sites/{id}", tag = "crm",
    params(("id" = Uuid, Path)), request_body = SiteInput,
    responses((status = 200, body = Site), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_site(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SiteInput>,
) -> ApiResult<Json<Site>> {
    let org = owner(&state, "crm_sites", id).await?;
    allow(&state, &authed, permissions::CRM_MANAGE, org).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &authed, async |tx| {
            sites::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Archives a site.
#[utoipa::path(delete, path = "/api/v1/sites/{id}", tag = "crm",
    params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn archive_site(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = owner(&state, "crm_sites", id).await?;
    allow(&state, &authed, permissions::CRM_MANAGE, org).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &authed, async |tx| {
        sites::archive(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct ContactListParams {
    /// Matches names and email addresses.
    pub search: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
    /// 1 to 200 (default 50).
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Contacts of an organization (whether it's their primary company or
/// not), by name.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/contacts", tag = "crm",
    params(("id" = Uuid, Path), ContactListParams),
    responses((status = 200, body = ContactPage)))]
pub async fn list_contacts(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(params): Query<ContactListParams>,
) -> ApiResult<Json<ContactPage>> {
    allow(&state, &authed, permissions::CRM_READ, id).await?;
    Ok(Json(
        scoped(&state, &authed, async |tx| {
            contacts::list(
                tx,
                id,
                params.search.as_deref(),
                params.include_archived,
                params.limit.unwrap_or(50),
                params.offset.unwrap_or(0),
            )
            .await
        })
        .await?,
    ))
}

/// Adds a contact whose primary company is this organization.
#[utoipa::path(post, path = "/api/v1/orgs/{id}/contacts", tag = "crm",
    params(("id" = Uuid, Path)), request_body = ContactInput,
    responses((status = 201, body = Contact), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_contact(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ContactInput>,
) -> ApiResult<(StatusCode, Json<Contact>)> {
    allow(&state, &authed, permissions::CRM_MANAGE, id).await?;
    let ctx = authed.user.ctx.clone();
    let contact = scoped(&state, &authed, async |tx| {
        contacts::create(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(contact)))
}

#[utoipa::path(get, path = "/api/v1/contacts/{id}", tag = "crm",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Contact), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn get_contact(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Contact>> {
    let org = owner(&state, "crm_contacts", id).await?;
    allow(&state, &authed, permissions::CRM_READ, org).await?;
    Ok(Json(
        scoped(&state, &authed, async |tx| contacts::get(tx, id).await).await?,
    ))
}

/// Changes a contact's details. Send back the `version` you read.
#[utoipa::path(put, path = "/api/v1/contacts/{id}", tag = "crm",
    params(("id" = Uuid, Path)), request_body = ContactInput,
    responses((status = 200, body = Contact), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_contact(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ContactInput>,
) -> ApiResult<Json<Contact>> {
    let org = owner(&state, "crm_contacts", id).await?;
    allow(&state, &authed, permissions::CRM_MANAGE, org).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &authed, async |tx| {
            contacts::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Archives a contact.
#[utoipa::path(delete, path = "/api/v1/contacts/{id}", tag = "crm",
    params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn archive_contact(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = owner(&state, "crm_contacts", id).await?;
    allow(&state, &authed, permissions::CRM_MANAGE, org).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &authed, async |tx| {
        contacts::archive(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A contact's companies.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContactCompaniesInput {
    /// Every company, exactly one of them primary.
    pub companies: Vec<ContactCompany>,
    /// The contact's version you read.
    pub version: i32,
}

/// Sets a contact's companies; the primary one becomes the company it
/// belongs to. Needs `crm:manage` at every company involved, before and
/// after.
#[utoipa::path(put, path = "/api/v1/contacts/{id}/companies", tag = "crm",
    params(("id" = Uuid, Path)), request_body = ContactCompaniesInput,
    responses((status = 200, body = Contact), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn set_contact_companies(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ContactCompaniesInput>,
) -> ApiResult<Json<Contact>> {
    let org = owner(&state, "crm_contacts", id).await?;
    allow(&state, &authed, permissions::CRM_MANAGE, org).await?;
    let current = scoped(&state, &authed, async |tx| contacts::get(tx, id).await).await?;
    let mut involved: Vec<Uuid> = current.companies.iter().map(|c| c.org_id).collect();
    involved.extend(body.companies.iter().map(|c| c.org_id));
    involved.sort();
    involved.dedup();
    for org_id in involved {
        allow(&state, &authed, permissions::CRM_MANAGE, org_id).await?;
    }
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &authed, async |tx| {
            contacts::set_companies(tx, &ctx, id, body.version, &body.companies).await
        })
        .await?,
    ))
}

/// A client's account team: who looks after it, and as what. One person
/// may hold several roles, and a role may have several people.
#[utoipa::path(get, path = "/api/v1/orgs/{id}/account-team", tag = "crm",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<AccountTeamMember>), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn list_account_team(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<AccountTeamMember>>> {
    allow(&state, &authed, permissions::CRM_READ, id).await?;
    Ok(Json(
        scoped(&state, &authed, async |tx| team::members(tx, id).await).await?,
    ))
}

/// Puts someone on a client's account team in a role (a role they hold
/// already comes back unchanged).
#[utoipa::path(post, path = "/api/v1/orgs/{id}/account-team", tag = "crm",
    params(("id" = Uuid, Path)), request_body = AccountTeamInput,
    responses((status = 201, body = AccountTeamMember), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn add_to_account_team(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<AccountTeamInput>,
) -> ApiResult<(StatusCode, Json<AccountTeamMember>)> {
    allow(&state, &authed, permissions::CRM_MANAGE, id).await?;
    let ctx = authed.user.ctx.clone();
    let added = scoped(&state, &authed, async |tx| {
        team::add(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(added)))
}

/// Takes someone off a client's account team in one role.
#[utoipa::path(delete, path = "/api/v1/account-team/{id}", tag = "crm",
    params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove_from_account_team(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = owner(&state, "crm_account_team", id).await?;
    allow(&state, &authed, permissions::CRM_MANAGE, org).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &authed, async |tx| team::remove(tx, &ctx, id).await).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct TeamRoleParams {
    /// Include archived ones.
    #[serde(default)]
    pub archived: bool,
}

/// The roles people can hold on account teams, in order. Needs `crm:read`
/// somewhere, or `crm:configure`.
#[utoipa::path(get, path = "/api/v1/account-team-roles", tag = "crm", params(TeamRoleParams),
    responses((status = 200, body = Vec<TeamRole>)))]
pub async fn list_team_roles(
    State(state): State<AppState>,
    authed: Authed,
    Query(params): Query<TeamRoleParams>,
) -> ApiResult<Json<Vec<TeamRole>>> {
    crate::module_routes::require_module(&state, MODULE).await?;
    let granted = authed.principal.granted_anywhere();
    if !granted.contains(&permissions::CRM_READ) && !granted.contains(&permissions::CRM_CONFIGURE) {
        return Err(ApiError::forbidden());
    }
    Ok(Json(
        system(&state, async |tx| team::roles(tx, params.archived).await).await?,
    ))
}

/// Adds an account team role. Needs `crm:configure`.
#[utoipa::path(post, path = "/api/v1/account-team-roles", tag = "crm", request_body = TeamRoleInput,
    responses((status = 201, body = TeamRole), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_team_role(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<TeamRoleInput>,
) -> ApiResult<(StatusCode, Json<TeamRole>)> {
    configure(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let made = system(&state, async |tx| team::create_role(tx, &ctx, &body).await).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// Renames an account team role; send back the `version` you read.
#[utoipa::path(put, path = "/api/v1/account-team-roles/{id}", tag = "crm",
    params(("id" = Uuid, Path)), request_body = TeamRoleInput,
    responses((status = 200, body = TeamRole), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_team_role(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<TeamRoleInput>,
) -> ApiResult<Json<TeamRole>> {
    configure(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        system(&state, async |tx| {
            team::update_role(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Archives an account team role: no longer offered; the people holding
/// it keep it until they're taken off.
#[utoipa::path(delete, path = "/api/v1/account-team-roles/{id}", tag = "crm",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn archive_team_role(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configure(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    system(&state, async |tx| team::archive_role(tx, &ctx, id).await).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The module is on and the caller holds `crm:configure`.
async fn configure(state: &AppState, authed: &Authed) -> ApiResult<()> {
    crate::module_routes::require_module(state, MODULE).await?;
    authed.require_instance(permissions::CRM_CONFIGURE)
}

/// Runs `f` in a system-scoped transaction (the instance's role list).
async fn system<T>(
    state: &AppState,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, CrmError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

// --- Maps (sc-259) ---

/// `/api/v1/maps`: how maps are drawn, and Settings → Maps.
pub fn map_routes() -> Router<AppState> {
    Router::new()
        .route("/maps", get(get_map_view))
        .route(
            "/maps/settings",
            get(get_map_settings).put(update_map_settings),
        )
        .route(
            "/maps/settings/relocate",
            axum::routing::post(relocate_sites),
        )
}

/// The map settings, with how site lookups stand.
#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MapSettingsView {
    #[serde(flatten)]
    pub settings: MapSettings,
    /// Where tiles load from, as the Content Security Policy allows it
    /// (`null` when maps are off).
    pub tile_origin: Option<String>,
    pub sites: GeocodeCounts,
}

/// What a page needs to draw a map: the tile server and its attribution.
/// Needs `crm:read` somewhere.
#[utoipa::path(get, path = "/api/v1/maps", tag = "crm",
    responses((status = 200, body = MapView)))]
pub async fn get_map_view(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<MapView>> {
    crate::module_routes::require_module(&state, MODULE).await?;
    let granted = authed.principal.granted_anywhere();
    if !granted.contains(&permissions::CRM_READ) && !granted.contains(&permissions::CRM_CONFIGURE) {
        return Err(ApiError::forbidden());
    }
    Ok(Json(
        system(&state, async |tx| maps::settings(tx).await)
            .await?
            .into(),
    ))
}

async fn map_settings_view(state: &AppState) -> ApiResult<MapSettingsView> {
    system(state, async |tx| {
        let settings = maps::settings(tx).await?;
        Ok(MapSettingsView {
            tile_origin: maps::tile_origin(&settings),
            sites: maps::counts(tx).await?,
            settings,
        })
    })
    .await
}

/// Settings → Maps: the tile server, and whether and where site addresses
/// are looked up. Needs `crm:configure`.
#[utoipa::path(get, path = "/api/v1/maps/settings", tag = "crm",
    responses((status = 200, body = MapSettingsView)))]
pub async fn get_map_settings(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<MapSettingsView>> {
    configure(&state, &authed).await?;
    Ok(Json(map_settings_view(&state).await?))
}

/// Changes the map settings. Turning address lookup on (or pointing it at
/// another geocoder) looks up the sites not located yet. Needs
/// `crm:configure`.
#[utoipa::path(put, path = "/api/v1/maps/settings", tag = "crm",
    request_body = MapSettingsInput, responses((status = 200, body = MapSettingsView)))]
pub async fn update_map_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<MapSettingsInput>,
) -> ApiResult<Json<MapSettingsView>> {
    configure(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    system(&state, async |tx| {
        maps::update_settings(tx, &ctx, &body).await
    })
    .await?;
    Ok(Json(map_settings_view(&state).await?))
}

/// Looks up again the sites whose address wasn't found or whose lookup
/// failed. Needs `crm:configure`.
#[utoipa::path(post, path = "/api/v1/maps/settings/relocate", tag = "crm",
    responses((status = 200, body = MapSettingsView)))]
pub async fn relocate_sites(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<MapSettingsView>> {
    configure(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    system(&state, async |tx| maps::retry_unlocated(tx, &ctx).await).await?;
    Ok(Json(map_settings_view(&state).await?))
}

/// Where map tiles load from (for the staff app's Content Security Policy).
#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MapTileOrigin {
    /// `null` when maps are off.
    pub origin: Option<String>,
}

/// The origin map tiles load from, which the staff app adds to its
/// Content Security Policy's `img-src`. Nothing else about the settings.
#[utoipa::path(get, path = "/api/v1/auth/map-tiles", tag = "auth",
    responses((status = 200, body = MapTileOrigin)))]
pub async fn map_tile_origin(State(state): State<AppState>) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let origin = system(&state, async |tx| {
        let active = huxley_modules::is_active(tx, MODULE).await?;
        Ok(if active {
            maps::tile_origin(&maps::settings(tx).await?)
        } else {
            None
        })
    })
    .await?;
    Ok((
        [(http::header::CACHE_CONTROL, "public, max-age=30")],
        Json(MapTileOrigin { origin }),
    )
        .into_response())
}
