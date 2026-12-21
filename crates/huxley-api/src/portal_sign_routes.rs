//! Signing links and the Verify page (ADR-136), under `/api/portal/v1`.
//!
//! - `/sign/{token}…`: no session; the link is the credential. Unknown,
//!   expired and ended links all answer 404. Requests are rate limited per
//!   client address; codes have their own limits. The link is looked up
//!   by its hash (any organization); everything else runs scoped to the
//!   envelope's organization.
//! - `/sign/verify`: is this SHA-256 a document Huxley signed and sealed?
//! - `/sign/mine`: a signed-in contact's documents to sign.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_db::{OrgScope, begin_scoped};
use huxley_sign::envelopes::{self, Waiting};
use huxley_sign::signer::{self, Session, SignInput, SignerView};
use huxley_sign::{MODULE, SignError};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::context::ClientInfo;
use crate::portal_routes::PortalAuthed;
use crate::public_form_routes::limited;
use crate::sign_routes::{map, pdf_response, scoped, seal_later, send_mail};
use crate::{ApiError, ApiResult, AppState};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/sign/verify", post(verify_document))
        .route("/sign/mine", get(portal_signatures))
        .route("/sign/mine/{recipient}/open", post(portal_open_signature))
        .route("/sign/{token}", get(open_signing))
        .route("/sign/{token}/code", post(send_signing_code))
        .route("/sign/{token}/code/verify", post(verify_signing_code))
        .route("/sign/{token}/consent", post(consent_signing))
        .route("/sign/{token}/document", get(signing_document))
        .route("/sign/{token}/final", get(signing_final))
        .route("/sign/{token}/sign", post(sign_document))
        .route("/sign/{token}/decline", post(decline_signing))
}

/// Finds the link, checks the module is on for its organization, and
/// runs `f` in a transaction scoped to it.
async fn with_session<T>(
    state: &AppState,
    ctx: &huxley_core::RequestContext,
    token: &str,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection, &mut Session) -> Result<T, SignError>,
) -> ApiResult<T> {
    limited(state, ctx).await?;
    let link = scoped(state, &OrgScope::System, async |tx| {
        signer::lookup(tx, token).await
    })
    .await?;
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let on = huxley_modules::is_active_at(&mut tx, MODULE, link.org_id)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    if !on {
        return Err(ApiError::not_found());
    }
    scoped(state, &OrgScope::Orgs(vec![link.org_id]), async |tx| {
        let mut session = signer::session(tx, link).await?;
        f(tx, &mut session).await
    })
    .await
}

/// The signing page: what to sign, and what's needed first.
#[utoipa::path(get, path = "/api/portal/v1/sign/{token}", operation_id = "open_signing", tag = "signing",
    params(("token" = String, Path)),
    responses((status = 200, body = SignerView), (status = 404, body = crate::ApiError, content_type = "application/problem+json")))]
pub async fn open_signing(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Json<SignerView>> {
    Ok(Json(
        with_session(&state, &ctx, &token, async |tx, s| {
            signer::view(tx, &ctx, s).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeSent {
    pub sent: bool,
}

/// Emails a six-digit code to the signer.
#[utoipa::path(post, path = "/api/portal/v1/sign/{token}/code", operation_id = "send_signing_code", tag = "signing",
    params(("token" = String, Path)), responses((status = 200, body = CodeSent)))]
pub async fn send_signing_code(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Json<CodeSent>> {
    let mail = with_session(&state, &ctx, &token, async |tx, s| {
        signer::send_code(tx, &ctx, s).await
    })
    .await?;
    send_mail(&state, vec![mail]);
    Ok(Json(CodeSent { sent: true }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeInput {
    pub code: String,
}

/// Checks the code.
#[utoipa::path(post, path = "/api/portal/v1/sign/{token}/code/verify", operation_id = "verify_signing_code",
    tag = "signing", params(("token" = String, Path)), request_body = CodeInput,
    responses((status = 200, body = SignerView)))]
pub async fn verify_signing_code(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
    Json(input): Json<CodeInput>,
) -> ApiResult<Json<SignerView>> {
    with_session(&state, &ctx, &token, async |tx, s| {
        signer::verify_code(tx, &ctx, s, &input.code).await
    })
    .await?;
    open_signing(State(state), ClientInfo(ctx), Path(token)).await
}

/// Records consent to electronic records and signatures.
#[utoipa::path(post, path = "/api/portal/v1/sign/{token}/consent", operation_id = "consent_signing", tag = "signing",
    params(("token" = String, Path)), responses((status = 200, body = SignerView)))]
pub async fn consent_signing(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Json<SignerView>> {
    with_session(&state, &ctx, &token, async |tx, s| {
        signer::consent(tx, &ctx, s).await
    })
    .await?;
    open_signing(State(state), ClientInfo(ctx), Path(token)).await
}

#[derive(Debug, Default, Deserialize, ToSchema, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct DownloadQuery {
    /// A download the signer asked for (recorded), not the page's preview.
    #[serde(default)]
    pub download: bool,
}

/// The document to sign.
#[utoipa::path(get, path = "/api/portal/v1/sign/{token}/document", operation_id = "signing_document", tag = "signing",
    params(("token" = String, Path), DownloadQuery), responses((status = 200, description = "The PDF")))]
pub async fn signing_document(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
    Query(q): Query<DownloadQuery>,
) -> ApiResult<impl IntoResponse> {
    let hold = state.storage.holds_unscanned();
    let (name, key) = with_session(&state, &ctx, &token, async |tx, s| {
        s.readable()?;
        let key = s.envelope.document_key.clone().ok_or(SignError::NotFound)?;
        let status = huxley_db::scans::status(tx, &key).await?;
        if !status.servable(hold) {
            return Err(SignError::Withheld(status));
        }
        if q.download {
            signer::downloaded(tx, &ctx, s, "original").await?;
        }
        Ok((s.envelope.document_name.clone(), key))
    })
    .await?;
    let data = state.storage.get(&key).await.map_err(|e| map(e.into()))?;
    Ok(pdf_response(&name, data, !q.download))
}

/// The signed copy with its certificate, once sealed.
#[utoipa::path(get, path = "/api/portal/v1/sign/{token}/final", operation_id = "signing_final", tag = "signing",
    params(("token" = String, Path)), responses((status = 200, description = "The PDF")))]
pub async fn signing_final(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let (name, key) = with_session(&state, &ctx, &token, async |tx, s| {
        let key = s.final_key()?;
        signer::downloaded(tx, &ctx, s, "signed").await?;
        let base = s
            .envelope
            .document_name
            .trim_end_matches(".pdf")
            .trim_end_matches(".PDF");
        Ok((format!("{base} - signed.pdf"), key))
    })
    .await?;
    let data = state.storage.get(&key).await.map_err(|e| map(e.into()))?;
    Ok(pdf_response(&name, data, false))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Signed {
    /// Everyone has signed; the sealed copy follows by email.
    pub completed: bool,
}

/// Signs: the signer's field values and adopted signature.
#[utoipa::path(post, path = "/api/portal/v1/sign/{token}/sign", operation_id = "sign_document", tag = "signing",
    params(("token" = String, Path)), request_body = SignInput, responses((status = 200, body = Signed)))]
pub async fn sign_document(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
    Json(input): Json<SignInput>,
) -> ApiResult<Json<Signed>> {
    let fallback = state.config.portal_public_url.clone();
    let (outcome, envelope, after) = with_session(&state, &ctx, &token, async |tx, s| {
        let links = envelopes::links_for(tx, s.envelope.org_id, fallback.as_deref()).await?;
        let outcome = signer::sign(tx, &ctx, s, &input, &links).await?;
        let after = if outcome.completed {
            crate::sign_sources::on_completed(tx, &ctx, s.envelope.id).await?
        } else {
            crate::sign_sources::After::default()
        };
        Ok((outcome, s.envelope.id, after))
    })
    .await?;
    send_mail(&state, outcome.mail);
    after.run(&state);
    if outcome.completed {
        seal_later(&state, envelope);
    }
    Ok(Json(Signed {
        completed: outcome.completed,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeclineInput {
    pub reason: String,
}

/// Declines to sign, with a reason.
#[utoipa::path(post, path = "/api/portal/v1/sign/{token}/decline", operation_id = "decline_signing", tag = "signing",
    params(("token" = String, Path)), request_body = DeclineInput, responses((status = 204)))]
pub async fn decline_signing(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Path(token): Path<String>,
    Json(input): Json<DeclineInput>,
) -> ApiResult<StatusCode> {
    let outcome = with_session(&state, &ctx, &token, async |tx, s| {
        let o = signer::decline(tx, &ctx, s, &input.reason).await?;
        Ok(o)
    })
    .await?;
    send_mail(&state, outcome.mail);
    Ok(StatusCode::NO_CONTENT)
}

/// An envelope found by Verify: id, title, completed, sealed, trail
/// head, and whether the hash is the signed document's.
type Found = (
    Uuid,
    String,
    Option<OffsetDateTime>,
    Option<OffsetDateTime>,
    Option<String>,
    bool,
);

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerifyInput {
    /// The file's SHA-256, in hex (worked out in the browser).
    pub sha256: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedSigner {
    pub name: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub signed_at: Option<OffsetDateTime>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Verified {
    pub found: bool,
    /// `signed` (the signed document) or `certificate`.
    pub document: Option<String>,
    pub title: Option<String>,
    pub envelope_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sealed_at: Option<OffsetDateTime>,
    pub signers: Vec<VerifiedSigner>,
    pub trail_head: Option<String>,
}

/// Is this a document Huxley signed and sealed, unchanged?
#[utoipa::path(post, path = "/api/portal/v1/sign/verify", operation_id = "verify_signed_document", tag = "signing",
    request_body = VerifyInput, responses((status = 200, body = Verified)))]
pub async fn verify_document(
    State(state): State<AppState>,
    ClientInfo(ctx): ClientInfo,
    Json(input): Json<VerifyInput>,
) -> ApiResult<Json<Verified>> {
    limited(&state, &ctx).await?;
    let hash = input.sha256.trim().to_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::validation().with_field_error("/sha256", "That isn't a SHA-256."));
    }
    let found = scoped(&state, &OrgScope::System, async |tx| {
        let row: Option<Found> =
            sqlx::query_as(
                "SELECT id, title, completed_at, sealed_at, audit_hash, final_sha256 = $1 FROM sign_envelopes \
                 WHERE status = 'completed' AND (final_sha256 = $1 OR certificate_sha256 = $1) LIMIT 1",
            )
            .bind(&hash)
            .fetch_optional(&mut *tx)
            .await?;
        let Some((id, title, completed_at, sealed_at, head, is_final)) = row else {
            return Ok(None);
        };
        let signers: Vec<(String, Option<OffsetDateTime>)> = sqlx::query_as(
            "SELECT name, signed_at FROM sign_recipients WHERE envelope_id = $1 AND role = 'signer' \
             ORDER BY step, position",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        Ok(Some(Verified {
            found: true,
            document: Some(if is_final { "signed" } else { "certificate" }.into()),
            title: Some(title),
            envelope_id: Some(id),
            completed_at,
            sealed_at,
            signers: signers
                .into_iter()
                .map(|(name, signed_at)| VerifiedSigner { name, signed_at })
                .collect(),
            trail_head: head,
        }))
    })
    .await?;
    Ok(Json(found.unwrap_or(Verified {
        found: false,
        document: None,
        title: None,
        envelope_id: None,
        completed_at: None,
        sealed_at: None,
        signers: Vec::new(),
        trail_head: None,
    })))
}

/// The signed-in contact's documents to sign, and recently signed ones.
#[utoipa::path(get, path = "/api/portal/v1/sign/mine", operation_id = "portal_signatures", tag = "portal",
    responses((status = 200, body = Vec<Waiting>)))]
pub async fn portal_signatures(
    State(state): State<AppState>,
    authed: PortalAuthed,
) -> ApiResult<Json<Vec<Waiting>>> {
    let contact = authed.principal.contact_id;
    Ok(Json(
        scoped(&state, &OrgScope::System, async |tx| {
            if !huxley_modules::is_active_at(tx, MODULE, authed.principal.org_id)
                .await
                .map_err(|e| SignError::Internal(e.to_string()))?
            {
                return Ok(Vec::new());
            }
            envelopes::waiting(tx, None, Some(contact)).await
        })
        .await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PortalOpen {
    /// For `/sign/{token}` in the portal; lasts an hour.
    pub token: String,
}

/// Opens the signing page for one of the contact's own signatures.
#[utoipa::path(post, path = "/api/portal/v1/sign/mine/{recipient}/open", operation_id = "portal_open_signature",
    tag = "portal", params(("recipient" = Uuid, Path)), responses((status = 200, body = PortalOpen)))]
pub async fn portal_open_signature(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(recipient): Path<Uuid>,
) -> ApiResult<Json<PortalOpen>> {
    let contact = authed.principal.contact_id;
    let token = scoped(&state, &OrgScope::System, async |tx| {
        let owner: Option<Option<Uuid>> =
            sqlx::query_scalar("SELECT contact_id FROM sign_recipients WHERE id = $1")
                .bind(recipient)
                .fetch_optional(&mut *tx)
                .await?;
        if owner.flatten() != Some(contact) {
            return Err(SignError::NotFound);
        }
        envelopes::open_link(tx, recipient, "portal").await
    })
    .await?;
    Ok(Json(PortalOpen { token }))
}
