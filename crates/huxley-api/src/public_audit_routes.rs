//! `/public/audit/{token}`: an auditor's read-only view of one compliance
//! program (ADR-104). Outside `/api/v1`: no session or CSRF; the token is
//! the credential, requests are rate limited per client address, and every
//! view and download is audited.

use axum::Json;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use huxley_db::OrgScope;
use huxley_grc::audit_links::{self, AuditView};
use uuid::Uuid;

use crate::context::ClientInfo;
use crate::grc_routes::scoped;
use crate::public_form_routes::limited;
use crate::{ApiResult, AppState};

/// The program as the link's auditor sees it.
#[utoipa::path(get, path = "/public/audit/{token}", operation_id = "open_audit_link", tag = "compliance",
    params(("token" = String, Path)),
    responses((status = 200, body = AuditView), (status = 404, body = crate::ApiError, content_type = "application/problem+json")))]
pub async fn open(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Json<AuditView>> {
    limited(&state, &ctx).await?;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            audit_links::open(tx, &ctx, &token).await
        })
        .await?,
    ))
}

/// A current evidence file of the program, as a download.
#[utoipa::path(get, path = "/public/audit/{token}/evidence/{evidence_id}", operation_id = "audit_link_evidence_file",
    tag = "compliance", params(("token" = String, Path), ("evidence_id" = Uuid, Path)),
    responses((status = 200, description = "The file's bytes")))]
pub async fn evidence_file(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path((token, evidence)): Path<(String, Uuid)>,
) -> ApiResult<impl IntoResponse> {
    limited(&state, &ctx).await?;
    let storage = state.storage.clone();
    let (name, data) = scoped(&state, &OrgScope::System, async |tx| {
        audit_links::file(tx, &storage, &ctx, &token, evidence).await
    })
    .await?;
    Ok(crate::grc_evidence_routes::download(&name, data))
}
