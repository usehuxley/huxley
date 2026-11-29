//! Compliance evidence and control tests (ADR-099, the grc module).
//!
//! - `grc:read` at the program's organization sees evidence and tests.
//! - `grc:assess` there adds evidence and keeps tests.

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_db::OrgScope;
use huxley_grc::evidence::{
    self, ControlTest, ControlTestInput, Evidence, EvidenceInput, EvidenceSource, Upload,
};
use huxley_grc::requests::{self, DecisionInput, EvidenceRequest, RequestInput};
use uuid::Uuid;

use crate::authz::Authed;
use crate::grc_program_routes::program_at;
use crate::grc_routes::scoped;
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/grc/programs/{id}/controls/{control_id}/evidence",
            get(list_evidence).post(add_evidence),
        )
        .route("/grc/evidence/{id}/file", get(evidence_file))
        .route(
            "/grc/programs/{id}/tests",
            get(list_tests).post(create_test),
        )
        .route(
            "/grc/programs/{id}/evidence-requests",
            get(list_evidence_requests).post(create_evidence_request),
        )
        .route(
            "/grc/evidence-requests/{id}/decision",
            post(decide_evidence_request),
        )
        .route(
            "/grc/evidence-requests/{id}/file",
            get(evidence_request_file),
        )
        .route(
            "/grc/control-tests/{id}",
            put(update_test).delete(delete_test),
        )
}

pub fn upload_routes(limit: usize) -> Router<AppState> {
    Router::new().route(
        "/grc/programs/{id}/controls/{control_id}/evidence/file",
        post(upload_evidence).layer(axum::extract::DefaultBodyLimit::max(limit)),
    )
}

/// The program a control test belongs to, checking `permission` there.
async fn test_at(state: &AppState, authed: &Authed, id: Uuid, permission: &str) -> ApiResult<()> {
    let program = scoped(state, &OrgScope::System, async |tx| {
        evidence::test(tx, id).await
    })
    .await?
    .program_id;
    program_at(state, authed, program, permission).await?;
    Ok(())
}

/// A control's evidence in the program, newest first (superseded and
/// expired pieces included, marked as not current).
#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/controls/{control_id}/evidence", tag = "compliance",
    params(("id" = Uuid, Path), ("control_id" = Uuid, Path)), responses((status = 200, body = Vec<Evidence>)))]
pub async fn list_evidence(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, control)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<Evidence>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            evidence::list(tx, id, control).await
        })
        .await?,
    ))
}

/// Adds a note or a link as evidence.
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/controls/{control_id}/evidence", tag = "compliance",
    params(("id" = Uuid, Path), ("control_id" = Uuid, Path)), request_body = EvidenceInput,
    responses((status = 201, body = Evidence)))]
pub async fn add_evidence(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, control)): Path<(Uuid, Uuid)>,
    Json(body): Json<EvidenceInput>,
) -> ApiResult<(StatusCode, Json<Evidence>)> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let e = scoped(&state, &OrgScope::System, async |tx| {
        evidence::add(tx, &ctx, id, control, EvidenceSource::Staff, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(e)))
}

/// Uploads a file as evidence (multipart: `file`, `title`, and optionally
/// `validUntil` as YYYY-MM-DD and `supersedes`).
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/controls/{control_id}/evidence/file", tag = "compliance",
    params(("id" = Uuid, Path), ("control_id" = Uuid, Path)),
    request_body(content_type = "multipart/form-data", description = "`file`, `title`, `validUntil`, `supersedes`"),
    responses((status = 201, body = Evidence)))]
pub async fn upload_evidence(
    State(state): State<AppState>,
    authed: Authed,
    Path((id, control)): Path<(Uuid, Uuid)>,
    multipart: axum::extract::Multipart,
) -> ApiResult<(StatusCode, Json<Evidence>)> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let form = read_upload(multipart).await?;
    let ctx = authed.user.ctx.clone();
    let storage = state.storage.clone();
    let e = scoped(&state, &OrgScope::System, async |tx| {
        evidence::add_file(
            tx,
            &storage,
            &ctx,
            id,
            control,
            EvidenceSource::Staff,
            form.upload(),
        )
        .await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(e)))
}

/// An evidence upload, read from its form.
pub(crate) struct UploadForm {
    pub title: String,
    pub valid_until: Option<time::Date>,
    pub supersedes: Option<Uuid>,
    pub file_name: String,
    pub content_type: String,
    pub data: bytes::Bytes,
}

impl UploadForm {
    pub(crate) fn upload(&self) -> Upload<'_> {
        Upload {
            title: &self.title,
            valid_until: self.valid_until,
            supersedes: self.supersedes,
            file_name: &self.file_name,
            content_type: &self.content_type,
            data: self.data.clone(),
        }
    }
}

pub(crate) async fn read_upload(mut multipart: axum::extract::Multipart) -> ApiResult<UploadForm> {
    let mut title = String::new();
    let mut valid_until = None;
    let mut supersedes = None;
    let mut file = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "file" {
            let file_name = field.file_name().unwrap_or("evidence").to_owned();
            let kind = field
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_owned();
            let data = field
                .bytes()
                .await
                .map_err(|e| ApiError::bad_request(e.body_text()))?;
            file = Some((file_name, kind, data));
            continue;
        }
        let value = field
            .text()
            .await
            .map_err(|e| ApiError::bad_request(e.body_text()))?;
        let value = value.trim();
        match name.as_str() {
            "title" => value.clone_into(&mut title),
            "validUntil" if !value.is_empty() => {
                let format = time::macros::format_description!("[year]-[month]-[day]");
                valid_until = Some(time::Date::parse(value, &format).map_err(|_| {
                    ApiError::validation().with_field_error("/validUntil", "a date, YYYY-MM-DD")
                })?);
            }
            "supersedes" if !value.is_empty() => {
                supersedes = Some(value.parse().map_err(|_| {
                    ApiError::validation().with_field_error("/supersedes", "an evidence id")
                })?);
            }
            _ => {}
        }
    }
    let (file_name, content_type, data) = file.ok_or_else(|| {
        ApiError::validation().with_field_error("/file", "Choose a file to keep as evidence.")
    })?;
    if title.is_empty() {
        title.clone_from(&file_name);
    }
    Ok(UploadForm {
        title,
        valid_until,
        supersedes,
        file_name,
        content_type,
        data,
    })
}

/// An evidence file, as a download.
#[utoipa::path(get, path = "/api/v1/grc/evidence/{id}/file", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, description = "The file's bytes")))]
pub async fn evidence_file(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let program = scoped(&state, &OrgScope::System, async |tx| {
        evidence::program_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    program_at(&state, &authed, program, permissions::GRC_READ).await?;
    let storage = state.storage.clone();
    let (name, _kind, data) = scoped(&state, &OrgScope::System, async |tx| {
        evidence::file(tx, &storage, id).await
    })
    .await?;
    let safe: String = name
        .chars()
        .filter(|c| (c.is_ascii_graphic() || *c == ' ') && *c != '"')
        .collect();
    // Always a download, never shown inline: evidence can be any file.
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{safe}\""),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        data,
    ))
}

#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/tests", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<ControlTest>)))]
pub async fn list_tests(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ControlTest>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            evidence::tests(tx, id).await
        })
        .await?,
    ))
}

/// Adds a control test: a workflow that checks the control and records
/// what it found with `core.grc.record_test` (passing this test's id).
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/tests", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = ControlTestInput, responses((status = 201, body = ControlTest)))]
pub async fn create_test(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ControlTestInput>,
) -> ApiResult<(StatusCode, Json<ControlTest>)> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let t = scoped(&state, &OrgScope::System, async |tx| {
        evidence::create_test(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

#[utoipa::path(put, path = "/api/v1/grc/control-tests/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = ControlTestInput, responses((status = 200, body = ControlTest)))]
pub async fn update_test(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<ControlTestInput>,
) -> ApiResult<Json<ControlTest>> {
    test_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            evidence::update_test(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

#[utoipa::path(delete, path = "/api/v1/grc/control-tests/{id}", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 204)))]
pub async fn delete_test(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    test_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    scoped(&state, &OrgScope::System, async |tx| {
        evidence::delete_test(tx, &ctx, id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/grc/programs/{id}/evidence-requests", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, body = Vec<EvidenceRequest>)))]
pub async fn list_evidence_requests(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<EvidenceRequest>>> {
    program_at(&state, &authed, id, permissions::GRC_READ).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            requests::list(tx, id).await
        })
        .await?,
    ))
}

/// Asks the client for evidence of a control: they answer in the portal
/// (`evidence.requested` lets a workflow email them).
#[utoipa::path(post, path = "/api/v1/grc/programs/{id}/evidence-requests", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = RequestInput, responses((status = 201, body = EvidenceRequest)))]
pub async fn create_evidence_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<RequestInput>,
) -> ApiResult<(StatusCode, Json<EvidenceRequest>)> {
    program_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    let r = scoped(&state, &OrgScope::System, async |tx| {
        requests::create(tx, &ctx, id, &body).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(r)))
}

async fn request_at(
    state: &AppState,
    authed: &Authed,
    id: Uuid,
    permission: &str,
) -> ApiResult<()> {
    let program = scoped(state, &OrgScope::System, async |tx| {
        requests::program_of(tx, id).await
    })
    .await?
    .ok_or_else(ApiError::not_found)?;
    program_at(state, authed, program, permission).await?;
    Ok(())
}

/// Accepts the client's answer as evidence, sends it back with a note, or
/// cancels the request.
#[utoipa::path(post, path = "/api/v1/grc/evidence-requests/{id}/decision", tag = "compliance",
    params(("id" = Uuid, Path)), request_body = DecisionInput, responses((status = 200, body = EvidenceRequest)))]
pub async fn decide_evidence_request(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(body): Json<DecisionInput>,
) -> ApiResult<Json<EvidenceRequest>> {
    request_at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    let ctx = authed.user.ctx.clone();
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            requests::decide(tx, &ctx, id, &body).await
        })
        .await?,
    ))
}

/// The file a client sent, as a download.
#[utoipa::path(get, path = "/api/v1/grc/evidence-requests/{id}/file", tag = "compliance",
    params(("id" = Uuid, Path)), responses((status = 200, description = "The file's bytes")))]
pub async fn evidence_request_file(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    request_at(&state, &authed, id, permissions::GRC_READ).await?;
    let storage = state.storage.clone();
    let (name, data) = scoped(&state, &OrgScope::System, async |tx| {
        requests::file(tx, &storage, id).await
    })
    .await?;
    Ok(download(&name, data))
}

/// Any file, as a download (never shown inline).
pub(crate) fn download(name: &str, data: bytes::Bytes) -> impl IntoResponse + use<> {
    let safe: String = name
        .chars()
        .filter(|c| (c.is_ascii_graphic() || *c == ' ') && *c != '"')
        .collect();
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{safe}\""),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        data,
    )
}
