//! Document signing for staff (ADR-136), under `/api/v1/sign`.
//!
//! - `sign:read` at an envelope's organization: see it, its trail and its
//!   documents. `sign:send`: create, send, remind, void and copy.
//! - `sign:template:write`: templates. `sign:configure` (instance):
//!   Settings → Signing and the sealing certificate.
//! - Anyone may list what's waiting for their own signature (`/sign/mine`)
//!   and open it.

use axum::extract::{Multipart, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use bytes::Bytes;
use huxley_authz::permissions;
use huxley_db::scans::{self, NewScan, Source as ScanSource};
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::Email;
use huxley_sign::envelopes::{
    self, Document, Envelope, FieldInput, Filter, NewEnvelope, Patch, RecipientInput, Source,
    Summary, Waiting,
};
use huxley_sign::settings::{self, SealView, Settings, SettingsInput};
use huxley_sign::templates::{self, Template, TemplateInput, UseTemplate};
use huxley_sign::trail::{self, Origin, Trail};
use huxley_sign::{MODULE, SignError, pdf};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::{require_module, require_module_at};
use crate::{ApiError, ApiResult, AppState};

pub fn routes(upload_limit: usize) -> Router<AppState> {
    let limit = upload_limit.min(pdf::MAX_BYTES + 64 * 1024);
    let body = axum::extract::DefaultBodyLimit::max(limit);
    Router::new()
        .route("/sign/envelopes", get(list_envelopes))
        .route("/sign/envelopes/upload", post(upload_envelope).layer(body))
        .route(
            "/sign/envelopes/{id}",
            get(get_envelope)
                .patch(update_envelope)
                .delete(delete_envelope),
        )
        .route("/sign/envelopes/{id}/recipients", put(set_recipients))
        .route("/sign/envelopes/{id}/fields", put(set_fields))
        .route("/sign/envelopes/{id}/send", post(send_envelope))
        .route("/sign/envelopes/{id}/void", post(void_envelope))
        .route("/sign/envelopes/{id}/remind", post(remind_envelope))
        .route("/sign/envelopes/{id}/copy", post(copy_envelope))
        .route("/sign/envelopes/{id}/reseal", post(reseal_envelope))
        .route("/sign/envelopes/{id}/save-template", post(save_template))
        .route("/sign/envelopes/{id}/document", get(envelope_document))
        .route("/sign/envelopes/{id}/final", get(envelope_final))
        .route(
            "/sign/envelopes/{id}/certificate",
            get(envelope_certificate),
        )
        .route("/sign/envelopes/{id}/audit", get(envelope_audit))
        .route("/sign/mine", get(my_signatures))
        .route("/sign/mine/{recipient}/open", post(open_mine))
        .route("/sign/templates", get(list_templates))
        .route("/sign/templates/upload", post(upload_template).layer(body))
        .route(
            "/sign/templates/{id}",
            get(get_template)
                .put(update_template)
                .delete(delete_template),
        )
        .route("/sign/templates/{id}/document", get(template_document))
        .route("/sign/templates/{id}/use", post(use_template))
        .route("/sign/settings", get(get_settings).put(update_settings))
        .route("/sign/settings/seal/generate", post(generate_seal))
        .route("/sign/settings/seal/upload", post(upload_seal).layer(body))
}

pub(crate) fn map(e: SignError) -> ApiError {
    match e {
        SignError::NotFound | SignError::Storage(huxley_storage::StorageError::NotFound) => {
            ApiError::not_found()
        }
        SignError::Invalid { field, message } => {
            ApiError::validation().with_field_error(format!("/{field}"), message)
        }
        SignError::Conflict(m) => ApiError::conflict(m),
        SignError::Pdf(e) => ApiError::validation().with_field_error("/file", e.to_string()),
        SignError::Key(e) => ApiError::validation().with_field_error("/file", e.to_string()),
        SignError::Withheld(s) => ApiError::withheld(&s),
        SignError::TooMany(m) => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many requests",
        )
        .with_detail(m),
        e @ (SignError::Seal(_)
        | SignError::Db(_)
        | SignError::Sqlx(_)
        | SignError::Storage(_)
        | SignError::Crypto(_)
        | SignError::Internal(_)) => ApiError::internal(&e),
    }
}

pub(crate) async fn scoped<T>(
    state: &AppState,
    scope: &OrgScope,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T, SignError>,
) -> ApiResult<T> {
    let mut tx = begin_scoped(&state.db, scope)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let value = f(&mut tx).await.map_err(map)?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(value)
}

/// Sends emails after the transaction that decided them committed.
pub(crate) fn send_mail(state: &AppState, mail: Vec<Email>) {
    let mailer = state.auth.mailer();
    if mailer.enabled() {
        for m in mail {
            mailer.send_later(m);
        }
    }
}

/// Seals a completed envelope in the background and emails everyone the
/// signed copy (the worker's sweeper retries if this fails).
pub(crate) fn seal_later(state: &AppState, id: Uuid) {
    let state = state.clone();
    tokio::spawn(async move {
        match huxley_sign::finalize::run(
            &state.db,
            &state.storage,
            &state.crypto,
            state.config.portal_public_url.as_deref(),
            id,
        )
        .await
        {
            Ok(mail) => send_mail(&state, mail),
            Err(e) => {
                tracing::warn!(envelope = %id, error = %e, "sealing failed; the sweeper retries");
            }
        }
    });
}

/// Checks `permission` at an envelope's organization (with the module on
/// there) and returns the organization.
async fn envelope_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Uuid> {
    let org = scoped(state, &OrgScope::System, async |tx| {
        envelopes::org_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    require_module_at(state, MODULE, org).await?;
    authed.require_at(state, permission, org).await?;
    Ok(org)
}

async fn template_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<Template> {
    let t = scoped(state, &OrgScope::System, async |tx| {
        templates::get(tx, id).await
    })
    .await?;
    require_module_at(state, MODULE, t.org_id).await?;
    authed.require_at(state, permission, t.org_id).await?;
    Ok(t)
}

pub(crate) fn pdf_response(name: &str, data: Bytes, inline: bool) -> impl IntoResponse + use<> {
    let safe: String = name
        .chars()
        .filter(|c| (c.is_ascii_graphic() || *c == ' ') && *c != '"' && *c != '\\')
        .collect();
    (
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!(
                    "{}; filename=\"{safe}\"",
                    if inline { "inline" } else { "attachment" }
                ),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
            (header::CACHE_CONTROL, "private, no-store".to_owned()),
        ],
        data,
    )
}

/// A PDF read from a multipart form, checked and measured.
pub(crate) struct Upload {
    pub name: String,
    pub data: Bytes,
    pub fields: std::collections::HashMap<String, String>,
}

pub(crate) async fn read_upload(mut multipart: Multipart) -> ApiResult<Upload> {
    let mut file = None;
    let mut fields = std::collections::HashMap::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "file" {
            let fname = field.file_name().unwrap_or("document.pdf").to_owned();
            let data = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(e.body_text()))?;
            file = Some((fname, data));
        } else if fields.len() < 20 {
            let v = field
                .text()
                .await
                .map_err(|e| ApiError::bad_request(e.body_text()))?;
            fields.insert(name, v.chars().take(4000).collect());
        }
    }
    let (name, data) =
        file.ok_or_else(|| ApiError::validation().with_field_error("/file", "Choose a PDF."))?;
    Ok(Upload { name, data, fields })
}

/// Checks a PDF off the async runtime.
pub(crate) async fn inspect(data: &Bytes) -> ApiResult<pdf::Inspected> {
    let data = data.clone();
    tokio::task::spawn_blocking(move || pdf::inspect(&data))
        .await
        .map_err(|e| ApiError::internal(&e))?
        .map_err(|e| map(SignError::Pdf(e)))
}

/// Stores a checked PDF and queues it for the malware scan.
pub(crate) async fn store_document(
    state: &AppState,
    tx: &mut sqlx::PgConnection,
    org: Uuid,
    record: Uuid,
    name: &str,
    data: &Bytes,
    inspected: &pdf::Inspected,
) -> Result<Document, SignError> {
    let key = format!("signing/documents/{}.pdf", huxley_core::new_id());
    state.storage.put(&key, data.clone()).await?;
    let name = templates::file_name(name);
    if state.storage.scans_uploads() {
        scans::queue(
            tx,
            NewScan {
                storage_key: &key,
                org_id: org,
                source: ScanSource::SignDocument,
                record_id: record,
                filename: &name,
                size_bytes: i64::try_from(data.len()).unwrap_or(i64::MAX),
            },
        )
        .await?;
    }
    Ok(Document {
        name,
        key,
        sha256: huxley_sign::sha256_hex(data),
        pages: inspected.pages.clone(),
        signed: inspected.signed,
    })
}

#[utoipa::path(get, path = "/api/v1/sign/envelopes", operation_id = "list_envelopes", tag = "signing",
    params(Filter), responses((status = 200, body = Vec<Summary>)))]
pub async fn list_envelopes(
    State(state): State<AppState>,
    authed: Authed,
    Query(filter): Query<Filter>,
) -> ApiResult<Json<Vec<Summary>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::SIGN_READ, MODULE)
        .await?;
    if let OrgScope::Orgs(ids) = &scope
        && ids.is_empty()
    {
        return Ok(Json(Vec::new()));
    }
    let me = authed.user.auth.user.id;
    Ok(Json(
        scoped(&state, &scope, async |tx| {
            envelopes::list(tx, &filter, Some(me)).await
        })
        .await?,
    ))
}

/// Uploads a PDF as a new draft: multipart `file`, `orgId`, and an
/// optional `title`.
#[utoipa::path(post, path = "/api/v1/sign/envelopes/upload", operation_id = "upload_envelope", tag = "signing",
    request_body(content_type = "multipart/form-data", description = "`file` (a PDF), `orgId`, `title`"),
    responses((status = 201, body = Envelope)))]
pub async fn upload_envelope(
    State(state): State<AppState>,
    authed: Authed,
    multipart: Multipart,
) -> ApiResult<(StatusCode, Json<Envelope>)> {
    let upload = read_upload(multipart).await?;
    let org: Uuid = upload
        .fields
        .get("orgId")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ApiError::validation().with_field_error("/orgId", "Choose who it's for."))?;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::SIGN_SEND, org)
        .await?;
    let inspected = inspect(&upload.data).await?;
    let ctx = authed.user.ctx.clone();
    let title = upload
        .fields
        .get("title")
        .filter(|t| !t.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| {
            let name = templates::file_name(&upload.name);
            name.trim_end_matches(".pdf")
                .trim_end_matches(".PDF")
                .to_owned()
        });
    let env = scoped(&state, &OrgScope::System, async |tx| {
        let record = huxley_core::new_id();
        let document = store_document(
            &state,
            tx,
            org,
            record,
            &upload.name,
            &upload.data,
            &inspected,
        )
        .await?;
        let env = envelopes::create(
            tx,
            &ctx,
            NewEnvelope {
                org_id: org,
                title,
                message: String::new(),
                source: Source::Upload,
                source_id: None,
                source_revision: None,
                source_data: serde_json::json!({}),
                template_id: None,
                document,
                require_code: None,
                reminder_days: None,
                expires_at: None,
            },
        )
        .await?;
        sqlx::query("UPDATE file_scans SET record_id = $1 WHERE record_id = $2")
            .bind(env.id)
            .bind(record)
            .execute(&mut *tx)
            .await?;
        Ok(env)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(env)))
}

#[utoipa::path(get, path = "/api/v1/sign/envelopes/{id}", operation_id = "get_envelope", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Envelope)))]
pub async fn get_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Envelope>> {
    envelope_at(&state, &authed, id, permissions::SIGN_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            envelopes::get(tx, id).await
        })
        .await?,
    ))
}

#[utoipa::path(patch, path = "/api/v1/sign/envelopes/{id}", operation_id = "update_envelope", tag = "signing",
    params(("id" = Uuid, Path)), request_body = Patch, responses((status = 200, body = Envelope)))]
pub async fn update_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(patch): Json<Patch>,
) -> ApiResult<Json<Envelope>> {
    envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            envelopes::update(tx, &ctx, id, patch).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/sign/envelopes/{id}", operation_id = "delete_envelope", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    let ctx = authed.user.ctx.clone();
    let key = scoped(&state, &OrgScope::System, async |tx| {
        envelopes::delete(tx, &ctx, id).await
    })
    .await?;
    if let Some(key) = key {
        let _ = state.storage.delete(&key).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(put, path = "/api/v1/sign/envelopes/{id}/recipients", operation_id = "set_envelope_recipients",
    tag = "signing", params(("id" = Uuid, Path)), request_body = Vec<RecipientInput>,
    responses((status = 200, body = Envelope)))]
pub async fn set_recipients(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<Vec<RecipientInput>>,
) -> ApiResult<Json<Envelope>> {
    envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            envelopes::set_recipients(tx, id, &input).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/sign/envelopes/{id}/fields", operation_id = "set_envelope_fields",
    tag = "signing", params(("id" = Uuid, Path)), request_body = Vec<FieldInput>,
    responses((status = 200, body = Envelope)))]
pub async fn set_fields(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<Vec<FieldInput>>,
) -> ApiResult<Json<Envelope>> {
    envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            envelopes::set_fields(tx, id, &input).await
        })
        .await?,
    ))
}

#[utoipa::path(post, path = "/api/v1/sign/envelopes/{id}/send", operation_id = "send_envelope", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Envelope)))]
pub async fn send_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Envelope>> {
    let org = envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    let ctx = authed.user.ctx.clone();
    let fallback = state.config.portal_public_url.clone();
    let hold = state.storage.holds_unscanned();
    let sent = scoped(&state, &OrgScope::System, async |tx| {
        let links = envelopes::links_for(tx, org, fallback.as_deref()).await?;
        let key: Option<String> =
            sqlx::query_scalar("SELECT document_key FROM sign_envelopes WHERE id = $1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        let ok = match key {
            Some(k) => scans::status(tx, &k).await?.servable(hold),
            None => true,
        };
        envelopes::send(tx, &ctx, id, &links, ok).await
    })
    .await?;
    send_mail(&state, sent.mail);
    Ok(Json(sent.envelope))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VoidInput {
    pub reason: String,
}

#[utoipa::path(post, path = "/api/v1/sign/envelopes/{id}/void", operation_id = "void_envelope", tag = "signing",
    params(("id" = Uuid, Path)), request_body = VoidInput, responses((status = 200, body = Envelope)))]
pub async fn void_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<VoidInput>,
) -> ApiResult<Json<Envelope>> {
    envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    let ctx = authed.user.ctx.clone();
    let done = scoped(&state, &OrgScope::System, async |tx| {
        envelopes::void(tx, &ctx, id, &input.reason).await
    })
    .await?;
    send_mail(&state, done.mail);
    Ok(Json(done.envelope))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemindInput {
    /// Only this recipient (else everyone due to sign now).
    pub recipient_id: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reminded {
    pub reminded: usize,
}

#[utoipa::path(post, path = "/api/v1/sign/envelopes/{id}/remind", operation_id = "remind_envelope", tag = "signing",
    params(("id" = Uuid, Path)), request_body = RemindInput, responses((status = 200, body = Reminded)))]
pub async fn remind_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<RemindInput>,
) -> ApiResult<Json<Reminded>> {
    let org = envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    let ctx = authed.user.ctx.clone();
    let fallback = state.config.portal_public_url.clone();
    let mail = scoped(&state, &OrgScope::System, async |tx| {
        let links = envelopes::links_for(tx, org, fallback.as_deref()).await?;
        envelopes::remind(tx, &Origin::staff(&ctx), id, &links, input.recipient_id).await
    })
    .await?;
    let reminded = mail.len();
    send_mail(&state, mail);
    Ok(Json(Reminded { reminded }))
}

#[utoipa::path(post, path = "/api/v1/sign/envelopes/{id}/copy", operation_id = "copy_envelope", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 201, body = Envelope)))]
pub async fn copy_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<Envelope>)> {
    envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    let ctx = authed.user.ctx.clone();
    let env = scoped(&state, &OrgScope::System, async |tx| {
        envelopes::copy(tx, &ctx, id).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(env)))
}

/// Tries sealing a completed envelope again now.
#[utoipa::path(post, path = "/api/v1/sign/envelopes/{id}/reseal", operation_id = "reseal_envelope", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Envelope)))]
pub async fn reseal_envelope(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Envelope>> {
    envelope_at(&state, &authed, id, permissions::SIGN_SEND).await?;
    scoped(&state, &OrgScope::System, async |tx| {
        sqlx::query(
            "UPDATE sign_envelopes SET seal_retry_at = now() WHERE id = $1 AND status = 'completed' AND sealed_at IS NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        Ok(())
    })
    .await?;
    let result = huxley_sign::finalize::run(
        &state.db,
        &state.storage,
        &state.crypto,
        state.config.portal_public_url.as_deref(),
        id,
    )
    .await;
    match result {
        Ok(mail) => send_mail(&state, mail),
        Err(e) => {
            return Err(ApiError::conflict(format!("Sealing failed: {e}")));
        }
    }
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            envelopes::get(tx, id).await
        })
        .await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveTemplateInput {
    pub name: String,
}

#[utoipa::path(post, path = "/api/v1/sign/envelopes/{id}/save-template", operation_id = "save_envelope_template",
    tag = "signing", params(("id" = Uuid, Path)), request_body = SaveTemplateInput,
    responses((status = 201, body = Template)))]
pub async fn save_template(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<SaveTemplateInput>,
) -> ApiResult<(StatusCode, Json<Template>)> {
    let org = envelope_at(&state, &authed, id, permissions::SIGN_READ).await?;
    authed
        .require_at(&state, permissions::SIGN_TEMPLATE_WRITE, org)
        .await?;
    let ctx = authed.user.ctx.clone();
    let t = scoped(&state, &OrgScope::System, async |tx| {
        templates::from_envelope(tx, &ctx, id, &input.name).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

/// The original document (withheld until the malware scan clears it).
#[utoipa::path(get, path = "/api/v1/sign/envelopes/{id}/document", operation_id = "envelope_document", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 200, description = "The PDF")))]
pub async fn envelope_document(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    envelope_at(&state, &authed, id, permissions::SIGN_READ).await?;
    let hold = state.storage.holds_unscanned();
    let (name, key) = scoped(&state, &OrgScope::System, async |tx| {
        let env = envelopes::get(tx, id).await?;
        let key = env.document_key.ok_or(SignError::NotFound)?;
        let status = scans::status(tx, &key).await?;
        if !status.servable(hold) {
            return Err(SignError::Withheld(status));
        }
        Ok((env.document_name, key))
    })
    .await?;
    let data = state.storage.get(&key).await.map_err(|e| map(e.into()))?;
    Ok(pdf_response(&name, data, true))
}

async fn result_file(
    state: &AppState,
    id: Uuid,
    certificate: bool,
) -> ApiResult<impl IntoResponse + use<>> {
    let (name, key) = scoped(state, &OrgScope::System, async |tx| {
        let env = envelopes::get(tx, id).await?;
        let key = if certificate {
            env.certificate_key
        } else {
            env.final_key
        };
        let base = env
            .document_name
            .trim_end_matches(".pdf")
            .trim_end_matches(".PDF")
            .to_owned();
        let name = if certificate {
            format!("{base} - certificate.pdf")
        } else {
            format!("{base} - signed.pdf")
        };
        Ok((name, key.ok_or(SignError::NotFound)?))
    })
    .await?;
    let data = state.storage.get(&key).await.map_err(|e| map(e.into()))?;
    Ok(pdf_response(&name, data, false))
}

/// The sealed, signed document with its certificate of completion.
#[utoipa::path(get, path = "/api/v1/sign/envelopes/{id}/final", operation_id = "envelope_final", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 200, description = "The PDF")))]
pub async fn envelope_final(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    envelope_at(&state, &authed, id, permissions::SIGN_READ).await?;
    result_file(&state, id, false).await
}

/// The certificate of completion on its own (sealed).
#[utoipa::path(get, path = "/api/v1/sign/envelopes/{id}/certificate", operation_id = "envelope_certificate",
    tag = "signing", params(("id" = Uuid, Path)), responses((status = 200, description = "The PDF")))]
pub async fn envelope_certificate(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    envelope_at(&state, &authed, id, permissions::SIGN_READ).await?;
    result_file(&state, id, true).await
}

/// The envelope's hash-chained audit trail, checked.
#[utoipa::path(get, path = "/api/v1/sign/envelopes/{id}/audit", operation_id = "envelope_audit", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Trail)))]
pub async fn envelope_audit(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Trail>> {
    envelope_at(&state, &authed, id, permissions::SIGN_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            trail::read(tx, id).await
        })
        .await?,
    ))
}

/// What's waiting for the caller's signature, and what they signed lately.
#[utoipa::path(get, path = "/api/v1/sign/mine", operation_id = "my_signatures", tag = "signing",
    responses((status = 200, body = Vec<Waiting>)))]
pub async fn my_signatures(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Waiting>>> {
    require_module(&state, MODULE).await?;
    let me = authed.user.auth.user.id;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            envelopes::waiting(tx, Some(me), None).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OpenLink {
    /// The signing page, with a link that lasts an hour.
    pub url: String,
}

/// Opens the signing page for one of the caller's own signatures.
#[utoipa::path(post, path = "/api/v1/sign/mine/{recipient}/open", operation_id = "open_my_signature",
    tag = "signing", params(("recipient" = Uuid, Path)), responses((status = 200, body = OpenLink)))]
pub async fn open_mine(
    State(state): State<AppState>,
    authed: Authed,
    Path(recipient): Path<Uuid>,
) -> ApiResult<Json<OpenLink>> {
    require_module(&state, MODULE).await?;
    let me = authed.user.auth.user.id;
    let fallback = state.config.portal_public_url.clone();
    let url = scoped(&state, &OrgScope::System, async |tx| {
        let row: Option<(Option<Uuid>, Uuid)> =
            sqlx::query_as("SELECT user_id, org_id FROM sign_recipients WHERE id = $1")
                .bind(recipient)
                .fetch_optional(&mut *tx)
                .await?;
        let Some((Some(user), org)) = row else {
            return Err(SignError::NotFound);
        };
        if user != me {
            return Err(SignError::NotFound);
        }
        let links = envelopes::links_for(tx, org, fallback.as_deref()).await?;
        let token = envelopes::open_link(tx, recipient, "staff").await?;
        Ok(links.sign(&token))
    })
    .await?;
    Ok(Json(OpenLink { url }))
}

#[utoipa::path(get, path = "/api/v1/sign/templates", operation_id = "list_sign_templates", tag = "signing",
    responses((status = 200, body = Vec<Template>)))]
pub async fn list_templates(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Vec<Template>>> {
    require_module(&state, MODULE).await?;
    let scope = authed
        .module_scope(&state, permissions::SIGN_READ, MODULE)
        .await?;
    if let OrgScope::Orgs(ids) = &scope
        && ids.is_empty()
    {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(
        scoped(&state, &scope, async |tx| templates::list(tx).await).await?,
    ))
}

/// Uploads a PDF as a new template: multipart `file`, `orgId`, `name`.
#[utoipa::path(post, path = "/api/v1/sign/templates/upload", operation_id = "upload_sign_template", tag = "signing",
    request_body(content_type = "multipart/form-data", description = "`file` (a PDF), `orgId`, `name`"),
    responses((status = 201, body = Template)))]
pub async fn upload_template(
    State(state): State<AppState>,
    authed: Authed,
    multipart: Multipart,
) -> ApiResult<(StatusCode, Json<Template>)> {
    let upload = read_upload(multipart).await?;
    let org: Uuid = upload
        .fields
        .get("orgId")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| {
            ApiError::validation().with_field_error("/orgId", "Choose an organization.")
        })?;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::SIGN_TEMPLATE_WRITE, org)
        .await?;
    let inspected = inspect(&upload.data).await?;
    let ctx = authed.user.ctx.clone();
    let name = upload.fields.get("name").cloned().unwrap_or_default();
    let t = scoped(&state, &OrgScope::System, async |tx| {
        let id = huxley_core::new_id();
        let document =
            store_document(&state, tx, org, id, &upload.name, &upload.data, &inspected).await?;
        let name = if name.trim().is_empty() {
            document.name.clone()
        } else {
            name
        };
        templates::create(tx, &ctx, org, &name, &document).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

#[utoipa::path(get, path = "/api/v1/sign/templates/{id}", operation_id = "get_sign_template", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 200, body = Template)))]
pub async fn get_template(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Template>> {
    Ok(Json(
        template_at(&state, &authed, id, permissions::SIGN_READ).await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/sign/templates/{id}", operation_id = "update_sign_template", tag = "signing",
    params(("id" = Uuid, Path)), request_body = TemplateInput, responses((status = 200, body = Template)))]
pub async fn update_template(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<TemplateInput>,
) -> ApiResult<Json<Template>> {
    template_at(&state, &authed, id, permissions::SIGN_TEMPLATE_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            templates::update(tx, &ctx, id, input).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/sign/templates/{id}", operation_id = "delete_sign_template", tag = "signing",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_template(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    template_at(&state, &authed, id, permissions::SIGN_TEMPLATE_WRITE).await?;
    let ctx = authed.user.ctx.clone();
    let key = scoped(&state, &OrgScope::System, async |tx| {
        templates::delete(tx, &ctx, id).await
    })
    .await?;
    if let Some(key) = key {
        let _ = state.storage.delete(&key).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/sign/templates/{id}/document", operation_id = "sign_template_document",
    tag = "signing", params(("id" = Uuid, Path)), responses((status = 200, description = "The PDF")))]
pub async fn template_document(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let t = template_at(&state, &authed, id, permissions::SIGN_READ).await?;
    let hold = state.storage.holds_unscanned();
    let key = t.document_key.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        let status = scans::status(tx, &key).await?;
        if !status.servable(hold) {
            return Err(SignError::Withheld(status));
        }
        Ok(())
    })
    .await?;
    let data = state.storage.get(&key).await.map_err(|e| map(e.into()))?;
    Ok(pdf_response(&t.document_name, data, true))
}

/// Makes a draft from a template with its roles filled.
#[utoipa::path(post, path = "/api/v1/sign/templates/{id}/use", operation_id = "use_sign_template", tag = "signing",
    params(("id" = Uuid, Path)), request_body = UseTemplate, responses((status = 201, body = Envelope)))]
pub async fn use_template(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<UseTemplate>,
) -> ApiResult<(StatusCode, Json<Envelope>)> {
    template_at(&state, &authed, id, permissions::SIGN_READ).await?;
    require_module_at(&state, MODULE, input.org_id).await?;
    authed
        .require_at(&state, permissions::SIGN_SEND, input.org_id)
        .await?;
    let ctx = authed.user.ctx.clone();
    let env = scoped(&state, &OrgScope::System, async |tx| {
        templates::use_template(tx, &ctx, id, input).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(env)))
}

#[utoipa::path(get, path = "/api/v1/sign/settings", operation_id = "get_sign_settings", tag = "signing",
    responses((status = 200, body = Settings)))]
pub async fn get_settings(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<Settings>> {
    authed.require_instance(permissions::SIGN_CONFIGURE)?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            settings::with_seal(tx).await
        })
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/sign/settings", operation_id = "update_sign_settings", tag = "signing",
    request_body = SettingsInput, responses((status = 200, body = Settings)))]
pub async fn update_settings(
    State(state): State<AppState>,
    authed: Authed,
    Json(input): Json<SettingsInput>,
) -> ApiResult<Json<Settings>> {
    authed.require_instance(permissions::SIGN_CONFIGURE)?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            settings::update(tx, &ctx, input).await
        })
        .await?,
    ))
}

/// Generates a new self-signed sealing certificate.
#[utoipa::path(post, path = "/api/v1/sign/settings/seal/generate", operation_id = "generate_sign_seal",
    tag = "signing", responses((status = 200, body = SealView)))]
pub async fn generate_seal(
    State(state): State<AppState>,
    authed: Authed,
) -> ApiResult<Json<SealView>> {
    authed.require_instance(permissions::SIGN_CONFIGURE)?;
    let ctx = authed.user.ctx.clone();
    let crypto = state.crypto.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            settings::generate(tx, &ctx, &crypto).await
        })
        .await?,
    ))
}

/// Uses an operator's PKCS#12: multipart `file` and `password`.
#[utoipa::path(post, path = "/api/v1/sign/settings/seal/upload", operation_id = "upload_sign_seal",
    tag = "signing", request_body(content_type = "multipart/form-data", description = "`file` (.p12/.pfx) and `password`"),
    responses((status = 200, body = SealView)))]
pub async fn upload_seal(
    State(state): State<AppState>,
    authed: Authed,
    multipart: Multipart,
) -> ApiResult<Json<SealView>> {
    authed.require_instance(permissions::SIGN_CONFIGURE)?;
    let upload = read_upload(multipart).await?;
    let password = upload.fields.get("password").cloned().unwrap_or_default();
    let ctx = authed.user.ctx.clone();
    let crypto = state.crypto.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            settings::upload(tx, &ctx, &crypto, &upload.data, &password).await
        })
        .await?,
    ))
}
