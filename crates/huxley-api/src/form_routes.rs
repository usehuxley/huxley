//! `/api/v1/forms`: forms people fill in to start workflows (design doc §6.8).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::{OrgScope, begin_scoped};
use huxley_forms::{
    Choice, Form, FormDetails, FormDraft, FormError, FormInput, FormVersion, LinkView, Submitted,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::workflow_routes::PublishRequest;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", get(detail).put(update).delete(remove))
        .route("/{id}/draft", put(save_draft))
        .route("/{id}/publish", post(publish))
        .route("/{id}/versions", get(versions))
        .route("/{id}/versions/{version}", get(version))
        .route("/{id}/archive", post(archive))
        .route("/{id}/restore", post(restore))
        .route("/{id}/submissions", get(submissions).post(submit))
        .route("/{id}/fields/{name}/options", get(options))
        .route("/{id}/links", get(list_links).post(create_link))
        .route("/{id}/links/{link_id}/revoke", post(revoke_link))
}

fn db_err(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(&e)
}

pub(crate) fn map_err(e: FormError) -> ApiError {
    match e {
        FormError::NotFound => ApiError::not_found(),
        FormError::KeyTaken(_)
        | FormError::Archived
        | FormError::NotPublished
        | FormError::Unchanged(_) => ApiError::conflict(e.to_string()),
        FormError::RevisionConflict(_) => ApiError::new(
            StatusCode::CONFLICT,
            "revision-conflict",
            "The draft changed",
        )
        .with_detail(e.to_string()),
        FormError::InvalidDefinition(at, message) => {
            ApiError::validation().with_field_error(at, message)
        }
        FormError::InvalidAnswers(problems) => problems.into_iter().fold(
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "answers-invalid",
                "Some answers don't fit the form",
            ),
            |error, (at, message)| error.with_field_error(format!("answers{at}"), message),
        ),
        FormError::Lookup(message) => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "lookup-failed",
            "Couldn't look up the choices",
        )
        .with_detail(message),
        other => ApiError::internal(&other),
    }
}

/// The organization a form is filled in for (its own, or one below it),
/// checked: the caller may submit there.
async fn submit_org(
    state: &AppState,
    authed: &Authed,
    form: &Form,
    org_id: Option<Uuid>,
) -> ApiResult<Uuid> {
    let org_id = org_id.unwrap_or(form.org_id);
    authed
        .require_at(state, permissions::FORM_SUBMIT, org_id)
        .await?;
    in_tree(state, form, org_id).await?;
    Ok(org_id)
}

/// `org_id` must be the form's organization or one below it.
async fn in_tree(state: &AppState, form: &Form, org_id: Uuid) -> ApiResult<()> {
    let (Some(form_path), Some(org_path)) = (
        org_path(state, form.org_id).await?,
        org_path(state, org_id).await?,
    ) else {
        return Err(ApiError::not_found());
    };
    if org_path != form_path && !org_path.starts_with(&format!("{form_path}.")) {
        return Err(ApiError::validation()
            .with_field_error("orgId", "the form's organization or one below it"));
    }
    Ok(())
}

async fn org_path(state: &AppState, org: Uuid) -> ApiResult<Option<String>> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let path: Option<String> =
        sqlx::query_scalar("SELECT path::text FROM organizations WHERE id = $1")
            .bind(org)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(path)
}

async fn load(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Form> {
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let form = huxley_forms::get(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(form)
}

/// Forms you can fill in or manage.
#[utoipa::path(get, path = "/api/v1/forms", operation_id = "list_forms", tag = "forms",
    responses((status = 200, body = Vec<Form>)))]
pub async fn list(State(state): State<AppState>, authed: Authed) -> ApiResult<Json<Vec<Form>>> {
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let all = huxley_forms::list(&mut tx).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    let mut visible = Vec::new();
    for form in all {
        if let Some(path) = org_path(&state, form.org_id).await?
            && (authed
                .principal
                .can_at_path(permissions::FORM_SUBMIT, &path)
                || authed
                    .principal
                    .can_at_path(permissions::FORM_MANAGE, &path))
        {
            visible.push(form);
        }
    }
    Ok(Json(visible))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateFormRequest {
    pub org_id: Uuid,
    pub form: FormInput,
    /// Publish it as version 1 at once (default: it starts as a draft).
    #[serde(default)]
    pub publish: bool,
    /// An engine project to put it in at once: of the same organization,
    /// not archived, and the caller manages engine projects there.
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

#[utoipa::path(post, path = "/api/v1/forms", operation_id = "create_form", tag = "forms",
    request_body = CreateFormRequest,
    responses((status = 201, body = Form), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create(
    State(state): State<AppState>,
    authed: Authed,
    Json(body): Json<CreateFormRequest>,
) -> ApiResult<(StatusCode, Json<Form>)> {
    authed
        .require_at(&state, permissions::FORM_MANAGE, body.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let mut form = huxley_forms::create(&mut tx, &authed.user.ctx, body.org_id, &body.form)
        .await
        .map_err(map_err)?;
    if body.publish {
        form = huxley_forms::publish(&mut tx, &authed.user.ctx, form.id, None)
            .await
            .map_err(map_err)?;
    }
    if let Some(project) = body.project_id {
        crate::engine_project_routes::join_new(
            &state,
            &authed,
            &mut tx,
            huxley_db::folders::FolderKind::Form,
            body.org_id,
            form.id,
            project,
        )
        .await?;
        form.project_id = Some(project);
    }
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(form)))
}

#[utoipa::path(get, path = "/api/v1/forms/{id}", operation_id = "get_form", tag = "forms",
    params(("id" = Uuid, Path)),
    responses((status = 200, body = Form), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn detail(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Form>> {
    let form = load(&state, &authed, id).await?;
    if authed
        .require_at(&state, permissions::FORM_SUBMIT, form.org_id)
        .await
        .is_err()
    {
        authed
            .require_at(&state, permissions::FORM_MANAGE, form.org_id)
            .await?;
    }
    Ok(Json(form))
}

/// Changes a form's name, description and where it's offered: at once, not
/// with the next version.
#[utoipa::path(put, path = "/api/v1/forms/{id}", operation_id = "update_form", tag = "forms",
    params(("id" = Uuid, Path)), request_body = FormDetails,
    responses((status = 200, body = Form), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn update(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<FormDetails>,
) -> ApiResult<Json<Form>> {
    let form = load(&state, &authed, id).await?;
    authed
        .require_at(&state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let form = huxley_forms::update_details(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(form))
}

/// Saves the draft fields (nothing is published). A draft saved meanwhile
/// (another `revision`) is a 409.
#[utoipa::path(put, path = "/api/v1/forms/{id}/draft", operation_id = "save_form_draft", tag = "forms",
    params(("id" = Uuid, Path)), request_body = FormDraft,
    responses((status = 200, body = Form), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn save_draft(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<FormDraft>,
) -> ApiResult<Json<Form>> {
    let form = load(&state, &authed, id).await?;
    authed
        .require_at(&state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let form = huxley_forms::save_draft(&mut tx, &authed.user.ctx, id, &body)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(form))
}

/// Publishes the draft fields as the next version: what's filled in from
/// then on. A draft that is the published version is a 409.
#[utoipa::path(post, path = "/api/v1/forms/{id}/publish", operation_id = "publish_form", tag = "forms",
    params(("id" = Uuid, Path)), request_body = PublishRequest,
    responses((status = 200, body = Form), (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn publish(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<PublishRequest>,
) -> ApiResult<Json<Form>> {
    let form = load(&state, &authed, id).await?;
    authed
        .require_at(&state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let form = huxley_forms::publish(&mut tx, &authed.user.ctx, id, body.notes.as_deref())
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(form))
}

/// Every published version, newest first.
#[utoipa::path(get, path = "/api/v1/forms/{id}/versions", operation_id = "list_form_versions", tag = "forms",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<FormVersion>)))]
pub async fn versions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<FormVersion>>> {
    let form = load(&state, &authed, id).await?;
    authed
        .require_at(&state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let versions = huxley_forms::versions(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(versions))
}

/// One published version's fields.
#[derive(Debug, Serialize, ToSchema)]
pub struct FormVersionFields {
    pub version: i32,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub schema: JsonValue,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub ui: JsonValue,
}

/// One published version's schema and UI hints.
#[utoipa::path(get, path = "/api/v1/forms/{id}/versions/{version}", operation_id = "get_form_version", tag = "forms",
    params(("id" = Uuid, Path), ("version" = i32, Path)),
    responses((status = 200, body = FormVersionFields), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn version(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, version)): Path<(Uuid, i32)>,
) -> ApiResult<Json<FormVersionFields>> {
    let form = load(&state, &authed, id).await?;
    authed
        .require_at(&state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let (schema, ui) = huxley_forms::version_fields(&mut tx, id, version)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(FormVersionFields {
        version,
        schema,
        ui,
    }))
}

async fn set_archived(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    archived: bool,
) -> ApiResult<Json<Form>> {
    let form = load(state, authed, id).await?;
    authed
        .require_at(state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(state).await?)
        .await
        .map_err(db_err)?;
    let form = huxley_forms::set_archived(&mut tx, &authed.user.ctx, id, archived)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(form))
}

/// Deletes a form with its versions, links and submissions. Refused (409,
/// with `usedBy`) while an active workflow has a form trigger on it, and
/// for built-in forms.
#[utoipa::path(delete, path = "/api/v1/forms/{id}", operation_id = "delete_form", tag = "forms",
    params(("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ApiError, content_type = "application/problem+json"),
        (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn remove(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let form = load(&state, &authed, id).await?;
    authed
        .require_at(&state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let target = crate::item_delete::Target {
        kind: huxley_workflows::dependencies::Kind::Forms,
        noun: "form",
        id,
        org_id: form.org_id,
        key: &form.key,
        system: form.system,
    };
    crate::item_delete::check(&mut tx, &target, Vec::new()).await?;
    huxley_forms::delete(&mut tx, &authed.user.ctx, id)
        .await
        .map_err(map_err)?;
    crate::item_delete::forget(&mut tx, &target).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Archives a form: it can't be submitted until restored.
#[utoipa::path(post, path = "/api/v1/forms/{id}/archive", operation_id = "archive_form", tag = "forms",
    params(("id" = Uuid, Path)), responses((status = 200, body = Form)))]
pub async fn archive(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Form>> {
    set_archived(&state, &authed, id, true).await
}

#[utoipa::path(post, path = "/api/v1/forms/{id}/restore", operation_id = "restore_form", tag = "forms",
    params(("id" = Uuid, Path)), responses((status = 200, body = Form)))]
pub async fn restore(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Form>> {
    set_archived(&state, &authed, id, false).await
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubmitRequest {
    /// The organization it's for: the form's (default) or one below it.
    pub org_id: Option<Uuid>,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub answers: JsonValue,
    /// Run as an Action on a contact or ticket (of `orgId`): its workflows
    /// get them, and the client, as `trigger.context`.
    #[serde(default)]
    pub context: Option<ActionContext>,
}

/// The record an Action is run on.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionContext {
    #[serde(default)]
    pub contact_id: Option<Uuid>,
    #[serde(default)]
    pub ticket_id: Option<Uuid>,
}

/// `trigger.context` for an Action: the client, and the contact and ticket
/// it was run on (each checked: yours to read, and of `org_id`). A ticket
/// brings its requester as the contact unless one is given. `None` for a
/// form that isn't an Action and was given no record.
async fn action_context(
    state: &AppState,
    authed: &Authed,
    form: &Form,
    org_id: Uuid,
    given: Option<&ActionContext>,
) -> ApiResult<Option<JsonValue>> {
    let none = ActionContext::default();
    let given = given.unwrap_or(&none);
    if form.action_for.is_none() && given.contact_id.is_none() && given.ticket_id.is_none() {
        return Ok(None);
    }
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let client: Option<(Uuid, String, String)> =
        sqlx::query_as("SELECT id, name, kind::text FROM organizations WHERE id = $1")
            .bind(org_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    let mut context = serde_json::Map::new();
    if let Some((id, name, kind)) = client {
        context.insert(
            "client".into(),
            serde_json::json!({ "id": id, "name": name, "kind": kind }),
        );
    }
    let mut contact_id = given.contact_id;
    if let Some(ticket_id) = given.ticket_id {
        let ticket = huxley_servicedesk::tickets::get(&mut tx, ticket_id)
            .await
            .map_err(|_| {
                ApiError::validation()
                    .with_field_error("/context/ticketId", "there's no such ticket")
            })?;
        if ticket.org_id != org_id {
            return Err(ApiError::validation()
                .with_field_error("/context/ticketId", "a ticket of the organization it's for"));
        }
        authed
            .require_at(state, permissions::TICKET_READ, ticket.org_id)
            .await?;
        contact_id = contact_id.or(ticket.requester_id);
        context.insert(
            "ticket".into(),
            serde_json::json!({
                "id": ticket.id, "reference": ticket.reference, "title": ticket.title,
                "priority": ticket.priority, "status": ticket.status_key, "type": ticket.type_key,
                "queue": ticket.queue_name, "assignee": ticket.assignee_user_name,
            }),
        );
    }
    if let Some(contact_id) = contact_id {
        let contact = huxley_crm::contacts::get(&mut tx, contact_id)
            .await
            .map_err(|_| {
                ApiError::validation()
                    .with_field_error("/context/contactId", "there's no such contact")
            })?;
        let of_org =
            contact.org_id == org_id || contact.companies.iter().any(|c| c.org_id == org_id);
        if !of_org {
            return Err(ApiError::validation().with_field_error(
                "/context/contactId",
                "a contact of the organization it's for",
            ));
        }
        authed
            .require_at(state, permissions::CRM_READ, org_id)
            .await?;
        context.insert(
            "contact".into(),
            serde_json::json!({
                "id": contact.id, "name": contact.name, "first_name": contact.first_name,
                "last_name": contact.last_name, "email": contact.email, "phone": contact.phone,
                "mobile": contact.mobile, "external_ids": contact.external_ids,
            }),
        );
    }
    tx.commit().await.map_err(db_err)?;
    Ok(Some(JsonValue::Object(context)))
}

/// Submits answers. Starts the published workflows with a form trigger
/// for this form, as you; answers that don't fit are a 422 per field.
#[utoipa::path(post, path = "/api/v1/forms/{id}/submissions", operation_id = "submit_form", tag = "forms",
    params(("id" = Uuid, Path)), request_body = SubmitRequest,
    responses((status = 201, body = Submitted),
              (status = 409, body = ApiError, content_type = "application/problem+json"),
              (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn submit(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<SubmitRequest>,
) -> ApiResult<(StatusCode, Json<Submitted>)> {
    let form = load(&state, &authed, id).await?;
    let org_id = submit_org(&state, &authed, &form, body.org_id).await?;
    let context = action_context(&state, &authed, &form, org_id, body.context.as_ref()).await?;
    // Looked-up choices are checked against a fresh (or still cached) lookup.
    let scope = authed.scope(&state).await?;
    let cache = huxley_forms::OptionCache {
        db: &state.db,
        scope: &scope,
        refresh: false,
    };
    huxley_forms::check_choices(
        &state.engine,
        cache,
        &form,
        &body.answers,
        &lookup_context(&authed, org_id, JsonValue::Null),
    )
    .await
    .map_err(map_err)?;
    // The workflows usually live above the submitter's scope.
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(db_err)?;
    let submitted = huxley_forms::submit(
        &mut tx,
        &state.engine,
        &authed.user.ctx,
        id,
        org_id,
        huxley_forms::Submitter::User(authed.user.auth.user.id),
        huxley_forms::Submission {
            answers: body.answers,
            context,
        },
    )
    .await
    .map_err(map_err)?;
    // Run from a ticket: its history says so.
    if let Some(ticket) = body.context.as_ref().and_then(|c| c.ticket_id) {
        huxley_servicedesk::tickets::record_action(
            &mut tx,
            &authed.user.ctx,
            ticket,
            &form.name,
            &submitted.runs,
        )
        .await
        .map_err(|e| ApiError::internal(&e))?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(submitted)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct OptionsQuery {
    /// The organization it's being filled in for (default: the form's).
    pub org_id: Option<Uuid>,
    /// The answers so far, as a JSON object: for lookups whose inputs read
    /// `answers.<field>`.
    pub answers: Option<String>,
    /// Look the choices up again even if the field keeps them cached.
    #[serde(default)]
    pub refresh: bool,
}

/// What a lookup's inputs can read: the person, the organization, answers.
fn lookup_context(
    authed: &Authed,
    org_id: Uuid,
    answers: JsonValue,
) -> huxley_forms::LookupContext {
    let user = &authed.user.auth.user;
    huxley_forms::LookupContext {
        org_id,
        user: Some(huxley_forms::LookupUser {
            id: user.id,
            email: user.email.clone(),
            name: user.display_name.clone(),
        }),
        answers,
    }
}

/// A field's choices, looked up through its `options_from` action for the
/// organization the form is being filled in for. A field that caches its
/// choices answers from the cache until they expire (or `refresh`).
#[utoipa::path(get, path = "/api/v1/forms/{id}/fields/{name}/options", operation_id = "form_field_options", tag = "forms",
    params(("id" = Uuid, Path), ("name" = String, Path), OptionsQuery),
    responses((status = 200, body = Vec<Choice>),
              (status = 404, body = ApiError, content_type = "application/problem+json"),
              (status = 502, body = ApiError, content_type = "application/problem+json")))]
pub async fn options(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, name)): Path<(Uuid, String)>,
    Query(query): Query<OptionsQuery>,
) -> ApiResult<Json<Vec<Choice>>> {
    let form = load(&state, &authed, id).await?;
    let org_id = submit_org(&state, &authed, &form, query.org_id).await?;
    let answers = match query.answers.as_deref().filter(|a| !a.is_empty()) {
        None => JsonValue::Object(serde_json::Map::new()),
        Some(text) => match serde_json::from_str::<JsonValue>(text) {
            Ok(object @ JsonValue::Object(_)) => object,
            _ => {
                return Err(ApiError::validation()
                    .with_field_error("/answers", "the answers so far, as a JSON object"));
            }
        },
    };
    let scope = authed.scope(&state).await?;
    let cache = huxley_forms::OptionCache {
        db: &state.db,
        scope: &scope,
        refresh: query.refresh,
    };
    let choices = huxley_forms::options(
        &state.engine,
        cache,
        &form,
        &name,
        &lookup_context(&authed, org_id, answers),
    )
    .await
    .map_err(map_err)?;
    Ok(Json(choices))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateLinkRequest {
    /// What it's for, e.g. "Contoso staff".
    pub name: String,
    /// The organization submissions are for: the form's (default) or one
    /// below it.
    #[serde(default)]
    pub org_id: Option<Uuid>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// Also a marketing sign-up (sc-337): people who tick the sign-up
    /// form's consent box are signed up on it, with its double opt-in.
    /// Needs `marketing:manage` where the sign-up form is.
    #[serde(default)]
    pub signup: Option<LinkSignup>,
}

/// A sign-up form, and which of this form's fields it takes.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkSignup {
    pub form_id: Uuid,
    pub fields: huxley_forms::SignupFields,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatedLink {
    /// Shown once: the link is `<web app>/f/<token>`.
    pub token: String,
    pub link: LinkView,
}

/// Links managed here need `form:manage` at the form's organization and
/// the link's.
async fn manage(state: &AppState, authed: &Authed, id: Uuid) -> ApiResult<Form> {
    let form = load(state, authed, id).await?;
    authed
        .require_at(state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    Ok(form)
}

/// A public link: anyone with it can fill the form in for one
/// organization, without signing in. Their runs act as each workflow's
/// run-as account. Forms that look choices up can't have one.
#[utoipa::path(post, path = "/api/v1/forms/{id}/links", operation_id = "create_form_link", tag = "forms",
    params(("id" = Uuid, Path)), request_body = CreateLinkRequest,
    responses((status = 201, body = CreatedLink), (status = 422, body = ApiError, content_type = "application/problem+json")))]
pub async fn create_link(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<CreateLinkRequest>,
) -> ApiResult<(StatusCode, Json<CreatedLink>)> {
    let form = manage(&state, &authed, id).await?;
    let org_id = body.org_id.unwrap_or(form.org_id);
    authed
        .require_at(&state, permissions::FORM_MANAGE, org_id)
        .await?;
    in_tree(&state, &form, org_id).await?;
    if let Some(signup) = &body.signup {
        // The sign-up form must be one the caller manages marketing for.
        let at = crate::marketing_routes::org_of(&state, async |tx| {
            huxley_marketing::forms::org_of(tx, signup.form_id).await
        })
        .await
        .map_err(|_| {
            ApiError::validation().with_field_error("signup/formId", "not a sign-up form")
        })?;
        crate::marketing_routes::manager_at(&state, &authed, at).await?;
    }
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let (token, link) = huxley_forms::create_link(
        &mut tx,
        &authed.user.ctx,
        &form,
        org_id,
        &body.name,
        body.expires_at,
        body.signup.as_ref().map(|s| (s.form_id, &s.fields)),
    )
    .await
    .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok((StatusCode::CREATED, Json(CreatedLink { token, link })))
}

#[utoipa::path(get, path = "/api/v1/forms/{id}/links", operation_id = "list_form_links", tag = "forms",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<LinkView>)))]
pub async fn list_links(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<LinkView>>> {
    manage(&state, &authed, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let links = huxley_forms::links(&mut tx, id).await.map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(links))
}

/// Stops a public link working at once.
#[utoipa::path(post, path = "/api/v1/forms/{id}/links/{link_id}/revoke", operation_id = "revoke_form_link", tag = "forms",
    params(("id" = Uuid, Path), ("link_id" = Uuid, Path)), responses((status = 200, body = LinkView)))]
pub async fn revoke_link(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, link_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<LinkView>> {
    manage(&state, &authed, id).await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let link = huxley_forms::revoke_link(&mut tx, &authed.user.ctx, id, link_id)
        .await
        .map_err(map_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(link))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub submitted_by: Option<Uuid>,
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub data: JsonValue,
    pub run_ids: Vec<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// The latest submissions, for people who manage the form.
#[utoipa::path(get, path = "/api/v1/forms/{id}/submissions", operation_id = "list_form_submissions", tag = "forms",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<SubmissionView>)))]
pub async fn submissions(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<SubmissionView>>> {
    let form = load(&state, &authed, id).await?;
    authed
        .require_at(&state, permissions::FORM_MANAGE, form.org_id)
        .await?;
    let mut tx = begin_scoped(&state.db, &authed.scope(&state).await?)
        .await
        .map_err(db_err)?;
    let rows: Vec<SubmissionView> = sqlx::query_as(
        "SELECT id, org_id, submitted_by, data, run_ids, created_at FROM form_submissions \
          WHERE form_id = $1 ORDER BY created_at DESC LIMIT 50",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Json(rows))
}
