//! Development (ADR-131): stories, epics, iterations, workflow states and
//! labels. `dev:read` sees stories and epics where it's held; `dev:write`
//! there creates and changes them (and, held anywhere, plans iterations);
//! `dev:configure` (instance-wide) sets up states and labels.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_dev::config::{
    self, Iteration, IterationInput, Label, LabelInput, Person, State as DevState, StateInput,
};
use huxley_dev::epics::{self, Epic, EpicInput};
use huxley_dev::stories::{self, Move, Story, StoryFilter, StoryInput};
use huxley_dev::{DevError, MODULE};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/dev/stories", get(list_stories).post(create_story))
        .route(
            "/dev/stories/{id}",
            get(get_story).put(update_story).delete(delete_story),
        )
        .route("/dev/stories/{id}/move", post(move_story))
        .route("/dev/epics", get(list_epics).post(create_epic))
        .route(
            "/dev/epics/{id}",
            get(get_epic).put(update_epic).delete(delete_epic),
        )
        .route(
            "/dev/iterations",
            get(list_iterations).post(create_iteration),
        )
        .route(
            "/dev/iterations/{id}",
            put(update_iteration).delete(delete_iteration),
        )
        .route("/dev/states", get(list_states).post(create_state))
        .route("/dev/states/order", post(order_states))
        .route("/dev/states/{id}", put(update_state).delete(delete_state))
        .route("/dev/labels", get(list_labels).post(create_label))
        .route("/dev/labels/{id}", put(update_label).delete(delete_label))
        .route("/dev/people", get(list_people))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub(crate) fn map(e: DevError) -> ApiError {
    match e {
        DevError::NotFound => ApiError::not_found(),
        DevError::Invalid(field, message) => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        DevError::VersionConflict => {
            ApiError::conflict("Someone changed it meanwhile; reload and try again.")
        }
        DevError::InUse(why) => ApiError::conflict(&why),
        DevError::Forbidden(why) => forbidden(&why),
        DevError::Sqlx(e) => ApiError::internal(&e),
        DevError::Db(e) => ApiError::internal(&e),
    }
}

async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, DevError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope).await.map_err(db_err)?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(db_err)?;
    Ok(value)
}

fn forbidden(what: &str) -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "forbidden", what)
}

fn nowhere(scope: &OrgScope) -> bool {
    matches!(scope, OrgScope::Orgs(orgs) if orgs.is_empty())
}

/// Where the caller reads development work; 403 when nowhere.
pub(crate) async fn reader(state: &AppState, authed: &Authed) -> ApiResult<OrgScope> {
    require_module(state, MODULE).await?;
    let scope = authed
        .module_scope(state, permissions::DEV_READ, MODULE)
        .await?;
    if nowhere(&scope) {
        return Err(forbidden("You can't see development work"));
    }
    Ok(scope)
}

/// `dev:write` at an organization, with the module on there.
pub(crate) async fn writer_at(state: &AppState, authed: &Authed, org: Uuid) -> ApiResult<()> {
    require_module_at(state, MODULE, org).await?;
    authed.require_at(state, permissions::DEV_WRITE, org).await
}

/// The organization a record belongs to (404 if there's none).
async fn org_of(state: &AppState, table: &str, id: Uuid) -> ApiResult<Uuid> {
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

/// A story the caller may change: `dev:write` where it is (404 when they
/// can't see it).
pub(crate) async fn story_writer(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Uuid> {
    let scope = reader(state, authed).await?;
    scoped(state, &scope, async |tx| stories::get(tx, id).await).await?;
    let org = org_of(state, "dev_stories", id).await?;
    writer_at(state, authed, org).await?;
    Ok(org)
}

/// Planning iterations: `dev:write` anywhere.
async fn planner(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    let scope = authed
        .module_scope(state, permissions::DEV_WRITE, MODULE)
        .await?;
    if nowhere(&scope) {
        return Err(forbidden("You can't plan development work"));
    }
    Ok(())
}

async fn configurer(state: &AppState, authed: &Authed) -> ApiResult<()> {
    require_module(state, MODULE).await?;
    authed.require_instance(permissions::DEV_CONFIGURE)
}

// ---------- stories ----------

/// Stories you can see, in board order. `ownerId=me` for yours.
#[utoipa::path(get, path = "/api/v1/dev/stories", operation_id = "list_dev_stories", tag = "development",
    params(StoryFilter), responses((status = 200, body = Vec<Story>)))]
pub async fn list_stories(
    State(state): State<AppState>,
    authed: Authed,
    Query(mut filter): Query<StoryFilter>,
) -> ApiResult<Json<Vec<Story>>> {
    let scope = reader(&state, &authed).await?;
    if filter.owner_id.as_deref() == Some("me") {
        filter.owner_id = Some(authed.user.auth.user.id.to_string());
    }
    Ok(Json(
        scoped(&state, &scope, async |tx| stories::list(tx, &filter).await).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewDevStory {
    /// Whose work it is: your own organization (internal) or a client's.
    pub org_id: Uuid,
    pub story: StoryInput,
}

#[utoipa::path(post, path = "/api/v1/dev/stories", operation_id = "create_dev_story", tag = "development",
    request_body = NewDevStory,
    responses((status = 201, body = Story), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_story(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewDevStory>,
) -> ApiResult<(StatusCode, Json<Story>)> {
    writer_at(&state, &authed, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let story = scoped(&state, &OrgScope::Orgs(vec![body.org_id]), async |tx| {
        stories::create(tx, &ctx, body.org_id, &body.story).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(story)))
}

/// One story, with its description as HTML and its suggested branch name.
#[utoipa::path(get, path = "/api/v1/dev/stories/{id}", operation_id = "get_dev_story", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 200, body = Story)))]
pub async fn get_story(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Story>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| stories::get(tx, id).await).await?,
    ))
}

/// Replaces a story's fields (send the `version` you read).
#[utoipa::path(put, path = "/api/v1/dev/stories/{id}", operation_id = "update_dev_story", tag = "development",
    params(("id" = Uuid, Path)), request_body = StoryInput,
    responses((status = 200, body = Story), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_story(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<StoryInput>,
) -> ApiResult<Json<Story>> {
    let org = story_writer(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::Orgs(vec![org]), async |tx| {
            stories::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Moves a story on the board: to a state, between two of its stories.
#[utoipa::path(post, path = "/api/v1/dev/stories/{id}/move", operation_id = "move_dev_story", tag = "development",
    params(("id" = Uuid, Path)), request_body = Move, responses((status = 200, body = Story)))]
pub async fn move_story(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<Move>,
) -> ApiResult<Json<Story>> {
    story_writer(&state, &authed, id).await?;
    // Its neighbours on the board may be other organizations' stories.
    let scope = reader(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            stories::move_to(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes a story for good (archive it to keep it).
#[utoipa::path(delete, path = "/api/v1/dev/stories/{id}", operation_id = "delete_dev_story", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_story(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = story_writer(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::Orgs(vec![org]), async |tx| {
        stories::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- epics ----------

#[utoipa::path(get, path = "/api/v1/dev/epics", operation_id = "list_dev_epics", tag = "development",
    responses((status = 200, body = Vec<Epic>)))]
pub async fn list_epics(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Epic>>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| epics::list(tx).await).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewDevEpic {
    pub org_id: Uuid,
    pub epic: EpicInput,
}

#[utoipa::path(post, path = "/api/v1/dev/epics", operation_id = "create_dev_epic", tag = "development",
    request_body = NewDevEpic,
    responses((status = 201, body = Epic), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_epic(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<NewDevEpic>,
) -> ApiResult<(StatusCode, Json<Epic>)> {
    writer_at(&state, &authed, body.org_id).await?;
    let ctx = authed.user.ctx.clone();
    let epic = scoped(&state, &OrgScope::Orgs(vec![body.org_id]), async |tx| {
        epics::create(tx, &ctx, body.org_id, &body.epic).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(epic)))
}

#[utoipa::path(get, path = "/api/v1/dev/epics/{id}", operation_id = "get_dev_epic", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 200, body = Epic)))]
pub async fn get_epic(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Epic>> {
    let scope = reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &scope, async |tx| epics::get(tx, id).await).await?,
    ))
}

async fn epic_writer(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Uuid> {
    let scope = reader(state, authed).await?;
    scoped(state, &scope, async |tx| epics::get(tx, id).await).await?;
    let org = org_of(state, "dev_epics", id).await?;
    writer_at(state, authed, org).await?;
    Ok(org)
}

#[utoipa::path(put, path = "/api/v1/dev/epics/{id}", operation_id = "update_dev_epic", tag = "development",
    params(("id" = Uuid, Path)), request_body = EpicInput,
    responses((status = 200, body = Epic), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn update_epic(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<EpicInput>,
) -> ApiResult<Json<Epic>> {
    let org = epic_writer(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::Orgs(vec![org]), async |tx| {
            epics::update(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes an epic; its stories stay, in no epic.
#[utoipa::path(delete, path = "/api/v1/dev/epics/{id}", operation_id = "delete_dev_epic", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_epic(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let org = epic_writer(&state, &authed, id).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::Orgs(vec![org]), async |tx| {
        epics::delete(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- iterations ----------

#[utoipa::path(get, path = "/api/v1/dev/iterations", operation_id = "list_dev_iterations", tag = "development",
    responses((status = 200, body = Vec<Iteration>)))]
pub async fn list_iterations(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Iteration>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::iterations(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/dev/iterations", operation_id = "create_dev_iteration", tag = "development",
    request_body = IterationInput,
    responses((status = 201, body = Iteration), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_iteration(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<IterationInput>,
) -> ApiResult<(StatusCode, Json<Iteration>)> {
    planner(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let it = scoped(&state, &OrgScope::System, async |tx| {
        config::create_iteration(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(it)))
}

#[utoipa::path(put, path = "/api/v1/dev/iterations/{id}", operation_id = "update_dev_iteration", tag = "development",
    params(("id" = Uuid, Path)), request_body = IterationInput, responses((status = 200, body = Iteration)))]
pub async fn update_iteration(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<IterationInput>,
) -> ApiResult<Json<Iteration>> {
    planner(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::update_iteration(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/dev/iterations/{id}", operation_id = "delete_dev_iteration", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_iteration(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    planner(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        config::delete_iteration(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- states ----------

#[utoipa::path(get, path = "/api/v1/dev/states", operation_id = "list_dev_states", tag = "development",
    responses((status = 200, body = Vec<DevState>)))]
pub async fn list_states(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<DevState>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::states(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/dev/states", operation_id = "create_dev_state", tag = "development",
    request_body = StateInput, responses((status = 201, body = DevState)))]
pub async fn create_state(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<StateInput>,
) -> ApiResult<(StatusCode, Json<DevState>)> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let s = scoped(&state, &OrgScope::System, async |tx| {
        config::create_state(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(s)))
}

#[utoipa::path(put, path = "/api/v1/dev/states/{id}", operation_id = "update_dev_state", tag = "development",
    params(("id" = Uuid, Path)), request_body = StateInput, responses((status = 200, body = DevState)))]
pub async fn update_state(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<StateInput>,
) -> ApiResult<Json<DevState>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::update_state(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DevStateOrder {
    /// Every state's id, in the new order.
    pub ids: Vec<Uuid>,
}

#[utoipa::path(post, path = "/api/v1/dev/states/order", operation_id = "order_dev_states", tag = "development",
    request_body = DevStateOrder, responses((status = 200, body = Vec<DevState>)))]
pub async fn order_states(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<DevStateOrder>,
) -> ApiResult<Json<Vec<DevState>>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::order_states(tx, &ctx, &body.ids).await
        })
        .await?,
    ))
}

/// Deletes a state no story is in (`409` otherwise).
#[utoipa::path(delete, path = "/api/v1/dev/states/{id}", operation_id = "delete_dev_state", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 204), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn delete_state(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        config::delete_state(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- labels ----------

#[utoipa::path(get, path = "/api/v1/dev/labels", operation_id = "list_dev_labels", tag = "development",
    responses((status = 200, body = Vec<Label>)))]
pub async fn list_labels(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Label>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::labels(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/dev/labels", operation_id = "create_dev_label", tag = "development",
    request_body = LabelInput, responses((status = 201, body = Label)))]
pub async fn create_label(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<LabelInput>,
) -> ApiResult<(StatusCode, Json<Label>)> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    let l = scoped(&state, &OrgScope::System, async |tx| {
        config::create_label(tx, &ctx, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(l)))
}

#[utoipa::path(put, path = "/api/v1/dev/labels/{id}", operation_id = "update_dev_label", tag = "development",
    params(("id" = Uuid, Path)), request_body = LabelInput, responses((status = 200, body = Label)))]
pub async fn update_label(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<LabelInput>,
) -> ApiResult<Json<Label>> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::update_label(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// Deletes a label, taking it off every story.
#[utoipa::path(delete, path = "/api/v1/dev/labels/{id}", operation_id = "delete_dev_label", tag = "development",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_label(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    configurer(&state, &authed).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        config::delete_label(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// People stories can go to (active, not service accounts).
#[utoipa::path(get, path = "/api/v1/dev/people", operation_id = "list_dev_people", tag = "development",
    responses((status = 200, body = Vec<Person>)))]
pub async fn list_people(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Person>>> {
    reader(&state, &authed).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            config::people(tx).await
        })
        .await?,
    ))
}
