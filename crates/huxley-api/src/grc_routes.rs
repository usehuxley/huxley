//! Governance, risk and compliance (ADR-096, the grc module): frameworks
//! and the control set.
//!
//! - Frameworks and controls are instance-wide. Anyone with `grc:read`
//!   somewhere can read them; `grc:manage` (instance) imports frameworks
//!   and keeps the control set and its mappings.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_grc::builtin::{self, BuiltIn};
use huxley_grc::controls::{self, Control, ControlDetail, ControlFilter, ControlInput, MapInput};
use huxley_grc::format::Overrides;
use huxley_grc::frameworks::{
    self, FrameworkInfo, Imported, RequirementDetail, RequirementFilter, RequirementHit,
    RequirementRow, Source,
};
use huxley_grc::{GrcError, MODULE};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::require_module;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/grc/frameworks", get(list_frameworks))
        .route("/grc/frameworks/builtin", get(list_builtin_frameworks))
        .route(
            "/grc/frameworks/builtin/{key}",
            post(install_builtin_framework),
        )
        .route(
            "/grc/frameworks/{id}",
            get(get_framework).delete(delete_framework),
        )
        .route(
            "/grc/framework-versions/{id}/current",
            post(make_framework_version_current),
        )
        .route(
            "/grc/framework-versions/{id}/requirements",
            get(list_requirements),
        )
        .route("/grc/requirements", get(search_requirements))
        .route("/grc/requirements/{id}", get(get_requirement))
        .route("/grc/controls", get(list_controls).post(create_control))
        .route(
            "/grc/controls/{id}",
            get(get_control).put(update_control).delete(delete_control),
        )
        .route("/grc/controls/{id}/mappings", post(map_control))
        .route(
            "/grc/controls/{id}/mappings/{requirement_id}",
            delete(unmap_control),
        )
}

/// Routes that take files (framework imports can be large: SP 800-53 in
/// OSCAL is about 10 MB).
pub fn upload_routes(limit: usize) -> Router<AppState> {
    Router::new().route(
        "/grc/frameworks/import",
        post(import_framework).layer(axum::extract::DefaultBodyLimit::max(limit)),
    )
}

pub(crate) fn map(e: GrcError) -> ApiError {
    match e {
        GrcError::NotFound | GrcError::Storage(huxley_storage::StorageError::NotFound) => {
            ApiError::not_found()
        }
        GrcError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        GrcError::Conflict(message) => ApiError::conflict(message),
        GrcError::TooLarge(mb) => {
            ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too-large", "File too large")
                .with_detail(format!("Evidence files can be up to {mb} MB."))
        }
        GrcError::Withheld(scan) => ApiError::withheld(&scan),
        GrcError::Storage(e) => ApiError::internal(&e),
        GrcError::Db(e) => ApiError::internal(&e),
        GrcError::Sqlx(e) => ApiError::internal(&e),
    }
}

pub(crate) async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, GrcError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(value)
}

/// Anyone with `grc:read` somewhere (or `grc:manage`) reads the
/// instance-wide catalog.
pub(crate) async fn reader(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    if authed.principal.can_instance(permissions::GRC_MANAGE) {
        return Ok(());
    }
    match authed
        .module_scope(state, permissions::GRC_READ, MODULE)
        .await?
    {
        OrgScope::Orgs(orgs) if orgs.is_empty() => Err(ApiError::forbidden()),
        _ => Ok(()),
    }
}

async fn manager(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    authed.require_instance(permissions::GRC_MANAGE)
}

#[utoipa::path(get, path = "/api/v1/grc/frameworks", tag = "compliance",
    responses((status = 200, body = Vec<FrameworkInfo>)))]
pub async fn list_frameworks(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<FrameworkInfo>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            frameworks::list(tx).await
        })
        .await?,
    ))
}

/// A built-in framework, and whether this version is installed.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuiltInFramework {
    #[serde(flatten)]
    pub framework: BuiltIn,
    pub installed: bool,
}

#[utoipa::path(get, path = "/api/v1/grc/frameworks/builtin", tag = "compliance",
    responses((status = 200, body = Vec<BuiltInFramework>)))]
pub async fn list_builtin_frameworks(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<BuiltInFramework>>> {
    reader(&state, &authed).await?;
    let have = scoped(&state, &OrgScope::System, async |tx| {
        frameworks::installed(tx).await
    })
    .await?;
    Ok(Json(
        builtin::list()
            .into_iter()
            .map(|framework| BuiltInFramework {
                installed: have
                    .iter()
                    .any(|(k, v)| k == framework.key && v == framework.version),
                framework,
            })
            .collect(),
    ))
}

/// Installs a built-in framework (doing nothing when it's already there).
#[utoipa::path(post, path = "/api/v1/grc/frameworks/builtin/{key}", tag = "compliance",
    params(("key" = String, Path)), responses((status = 200, body = Imported)))]
pub async fn install_builtin_framework(
    State(state): State<AppState>,
    authed: Authed,
    Path(key): Path<String>,
) -> ApiResult<Json<Imported>> {
    manager(&state, &authed).await?;
    let (framework, flat) = tokio::task::spawn_blocking(move || builtin::load(&key))
        .await
        .map_err(|e| ApiError::internal(&e))?
        .map_err(map)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            frameworks::import(tx, &ctx, &framework, &flat, Source::Builtin).await
        })
        .await?,
    ))
}

/// Imports a framework (multipart: a `file` part, OSCAL catalog JSON, a
/// Huxley framework JSON, or CSV; and optional `key`, `name`, `version`,
/// `publisher` and `licence` parts, which a CSV needs).
#[utoipa::path(post, path = "/api/v1/grc/frameworks/import", tag = "compliance",
    request_body(content_type = "multipart/form-data", description = "A `file` part, and identity parts for CSV"),
    responses((status = 200, body = Imported)))]
pub async fn import_framework(
    State(state): State<AppState>,
    authed: Authed,
    mut multipart: axum::extract::Multipart,
) -> ApiResult<Json<Imported>> {
    manager(&state, &authed).await?;
    let mut file = None;
    let mut overrides = Overrides::default();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "file" {
            file = Some(
                field
                    .bytes()
                    .await
                    .map_err(|e| ApiError::bad_request(e.body_text()))?,
            );
            continue;
        }
        let value = field
            .text()
            .await
            .map_err(|e| ApiError::bad_request(e.body_text()))?;
        let slot = match name.as_str() {
            "key" => &mut overrides.key,
            "name" => &mut overrides.name,
            "version" => &mut overrides.version,
            "publisher" => &mut overrides.publisher,
            "licence" => &mut overrides.licence,
            _ => continue,
        };
        *slot = Some(value);
    }
    let bytes = file.ok_or_else(|| {
        ApiError::validation().with_field_error("/file", "Choose an OSCAL, JSON or CSV file.")
    })?;
    let (framework, flat) =
        tokio::task::spawn_blocking(move || huxley_grc::format::read(&bytes, &overrides))
            .await
            .map_err(|e| ApiError::internal(&e))?
            .map_err(map)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            frameworks::import(tx, &ctx, &framework, &flat, Source::Import).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/frameworks/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = FrameworkInfo)))]
pub async fn get_framework(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<FrameworkInfo>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            frameworks::get(tx, id).await
        })
        .await?,
    ))
}

/// Removes a framework, its versions, and the control mappings to it.
#[utoipa::path(delete, path = "/api/v1/grc/frameworks/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_framework(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        frameworks::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Makes a version the one new programs use.
#[utoipa::path(post, path = "/api/v1/grc/framework-versions/{id}/current", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn make_framework_version_current(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        frameworks::make_current(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A version's requirements in document order, with the controls mapped
/// to each.
#[utoipa::path(get, path = "/api/v1/grc/framework-versions/{id}/requirements", tag = "compliance",
    params(("id" = Uuid, Path), RequirementFilter), responses((status = 200, body = Vec<RequirementRow>)))]
pub async fn list_requirements(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Query(filter): Query<RequirementFilter>,
) -> ApiResult<Json<Vec<RequirementRow>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            frameworks::requirements(tx, id, &filter).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct RequirementSearch {
    /// Text in the ref, title or statement.
    pub q: String,
    /// One framework version (otherwise every framework's current one).
    pub version_id: Option<Uuid>,
}

/// Requirements to map a control to: assessable ones matching the text.
#[utoipa::path(get, path = "/api/v1/grc/requirements", tag = "compliance",
    params(RequirementSearch), responses((status = 200, body = Vec<RequirementHit>)))]
pub async fn search_requirements(
    State(state): State<AppState>,
    authed: Authed,
    Query(search): Query<RequirementSearch>,
) -> ApiResult<Json<Vec<RequirementHit>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            frameworks::search(tx, &search.q, search.version_id).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/requirements/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = RequirementDetail)))]
pub async fn get_requirement(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RequirementDetail>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            frameworks::requirement(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/controls", tag = "compliance",
    params(ControlFilter), responses((status = 200, body = Vec<Control>)))]
pub async fn list_controls(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<ControlFilter>,
) -> ApiResult<Json<Vec<Control>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            controls::list(tx, &filter).await
        })
        .await?,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/controls/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = ControlDetail)))]
pub async fn get_control(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ControlDetail>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            controls::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/grc/controls", tag = "compliance",
    request_body = ControlInput, responses((status = 201, body = ControlDetail)))]
pub async fn create_control(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<ControlInput>,
) -> ApiResult<(StatusCode, Json<ControlDetail>)> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let c = scoped(&state, &OrgScope::System, async |tx| {
        controls::create(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(c)))
}

/// Changes a control (send the `version` you read).
#[utoipa::path(put, path = "/api/v1/grc/controls/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = ControlInput, responses((status = 200, body = ControlDetail)))]
pub async fn update_control(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ControlInput>,
) -> ApiResult<Json<ControlDetail>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            controls::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/grc/controls/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_control(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        controls::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Maps the control to requirements (adding to its mappings).
#[utoipa::path(post, path = "/api/v1/grc/controls/{id}/mappings", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = MapInput, responses((status = 200, body = ControlDetail)))]
pub async fn map_control(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<MapInput>,
) -> ApiResult<Json<ControlDetail>> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            controls::map(tx, &ctx, id, &body.requirement_ids).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/grc/controls/{id}/mappings/{requirement_id}", tag = "compliance",
    params(("id" = Uuid, Path), ("requirement_id" = Uuid, Path)), responses((status = 204)))]
pub async fn unmap_control(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, requirement)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    manager(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        controls::unmap(tx, &ctx, id, requirement).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
