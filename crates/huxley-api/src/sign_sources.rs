//! Signing Huxley's own documents (ADR-136): envelopes made from a quote
//! (by staff, or by the client accepting it in the portal) or an
//! agreement, and what happens to the quote when its envelope ends.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use huxley_authz::permissions;
use huxley_core::RequestContext;
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::Email;
use huxley_reports::RecordKind;
use huxley_sales::SalesError;
use huxley_sales::quotes::{self, Quote, Status as QuoteStatus};
use huxley_sales::signing::{self as quote_signing, SignedAcceptance, Viewer};
use huxley_sign::envelopes::{
    self, Document, Envelope, RecipientInput, RecipientStatus, Role, Source, Status,
};
use huxley_sign::sources::Generated;
use huxley_sign::{MODULE, SignError, sources};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::authz::Authed;
use crate::module_routes::require_module_at;
use crate::portal_routes::PortalAuthed;
use crate::portal_sign_routes::PortalOpen;
use crate::sign_routes::{map, scoped, send_mail};
use crate::{ApiError, ApiResult, AppState};

/// Staff routes, under `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/sign/from-quote/{id}", post(sign_quote))
        .route("/sign/from-agreement/{id}", post(sign_agreement))
        .route("/sign/from-policy/{id}", post(sign_policy))
}

/// Portal routes, under `/api/portal/v1`.
pub fn portal_routes() -> Router<AppState> {
    Router::new()
        .route("/quotes/{id}/signing", get(portal_quote_signing))
        .route("/quotes/{id}/sign", post(portal_sign_quote))
}

/// A sales error where signing code expects a signing one.
pub(crate) fn from_sales(e: SalesError) -> SignError {
    match e {
        SalesError::NotFound => SignError::NotFound,
        SalesError::Invalid { field, message } => SignError::Invalid { field, message },
        SalesError::VersionConflict => SignError::Conflict(e.to_string()),
        SalesError::Conflict(m) => SignError::Conflict(m),
        SalesError::Db(e) => SignError::Db(e),
        SalesError::Sqlx(e) => SignError::Sqlx(e),
        other => SignError::Internal(other.to_string()),
    }
}

async fn store_generated(
    state: &AppState,
    g: &Generated,
) -> Result<(Document, Vec<sources::PageField>), SignError> {
    sources::store(&state.storage, g).await
}

async fn draft_from(
    tx: &mut sqlx::PgConnection,
    ctx: &RequestContext,
    g: Generated,
    document: Document,
    fields: &[sources::PageField],
) -> Result<Envelope, SignError> {
    sources::draft(tx, ctx, g, document, fields).await
}

/// The quote's file name and title for its envelope.
fn quote_names(q: &Quote) -> (String, String) {
    (
        format!("Q-{}-r{}.pdf", q.number, q.revision),
        format!("Quote Q-{}: {}", q.number, q.title),
    )
}

/// Starts a draft envelope for a sent quote: its PDF (as sent) with a
/// signature page, the quote's contact as signer. When everyone has
/// signed, the quote is accepted (with the options selected when it was
/// sent), if it's still that revision and unanswered.
#[utoipa::path(post, path = "/api/v1/sign/from-quote/{id}", operation_id = "sign_quote", tag = "signing",
    params(("id" = Uuid, Path)),
    responses((status = 201, body = Envelope), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn sign_quote(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<Envelope>)> {
    let data = crate::quote_routes::report_record(&state, &authed, id).await?;
    let org = data.org_id;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::SIGN_SEND, org)
        .await?;
    let q = crate::sales_routes::scoped(&state, &OrgScope::Orgs(vec![org]), async |tx| {
        quotes::get(tx, id).await
    })
    .await?;
    if q.status != QuoteStatus::Sent {
        return Err(ApiError::conflict(
            "Send the quote first: it's signed as sent.",
        ));
    }
    let (file_name, title) = quote_names(&q);
    let signers: Vec<RecipientInput> = q
        .contact_id
        .map(|c| RecipientInput {
            id: None,
            role: Role::Signer,
            step: 1,
            user_id: None,
            contact_id: Some(c),
            name: None,
            email: None,
            template_role: None,
        })
        .into_iter()
        .collect();
    let pdf = crate::report_render::record_pdf(
        &state,
        RecordKind::Quote,
        data,
        crate::report_render::Downloader::Staff(&authed),
        sources::signature_page_count(signers.len()),
    )
    .await?;
    let g = Generated {
        org_id: org,
        title,
        source: Source::Quote,
        source_id: q.id,
        source_revision: Some(q.revision),
        source_data: json!({}),
        file_name,
        pdf,
        blocks: signers.len(),
        signers,
    };
    let (document, fields) = store_generated(&state, &g).await.map_err(map)?;
    let ctx = authed.user.ctx.clone();
    let env = scoped(&state, &OrgScope::System, async |tx| {
        draft_from(tx, &ctx, g, document, &fields).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(env)))
}

/// Starts a draft envelope for an agreement: its PDF with a signature page
/// of two blocks (one for each side). Add the signers and place their
/// fields on the blocks before sending.
#[utoipa::path(post, path = "/api/v1/sign/from-agreement/{id}", operation_id = "sign_agreement", tag = "signing",
    params(("id" = Uuid, Path)),
    responses((status = 201, body = Envelope), (status = 404, body = ApiError, content_type = "application/problem+json")))]
pub async fn sign_agreement(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<Envelope>)> {
    let data = crate::agreement_routes::report_record(&state, &authed, id).await?;
    let org = data.org_id;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::SIGN_SEND, org)
        .await?;
    let version = data.record["version"]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok());
    let title = data.title.clone();
    let file_name = data.file_name.clone();
    let pdf = crate::report_render::record_pdf(
        &state,
        RecordKind::Agreement,
        data,
        crate::report_render::Downloader::Staff(&authed),
        sources::signature_page_count(2),
    )
    .await?;
    let g = Generated {
        org_id: org,
        title,
        source: Source::Agreement,
        source_id: id,
        source_revision: version,
        source_data: json!({}),
        file_name,
        pdf,
        signers: Vec::new(),
        blocks: 2,
    };
    let (document, fields) = store_generated(&state, &g).await.map_err(map)?;
    let ctx = authed.user.ctx.clone();
    let env = scoped(&state, &OrgScope::System, async |tx| {
        draft_from(tx, &ctx, g, document, &fields).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(env)))
}

/// The most signers a policy can be sent to at once.
const POLICY_SIGNERS: usize = 100;

/// Starts a draft envelope for a policy's published version: its PDF with
/// a signature page, one block for each person named (all signing at
/// once). Signing it records their attestations. Asking to read the
/// policy (`grc:assess`) and sending (`sign:send`) are both needed there.
#[utoipa::path(post, path = "/api/v1/sign/from-policy/{id}", operation_id = "sign_policy", tag = "signing",
    params(("id" = Uuid, Path)), request_body = huxley_grc::policies::AttestationRequest,
    responses((status = 201, body = Envelope), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn sign_policy(
    State(state): State<AppState>,
    authed: Authed,
    Path(id): Path<Uuid>,
    Json(input): Json<huxley_grc::policies::AttestationRequest>,
) -> ApiResult<(StatusCode, Json<Envelope>)> {
    let org = crate::grc_policy_routes::at(&state, &authed, id, permissions::GRC_ASSESS).await?;
    require_module_at(&state, MODULE, org).await?;
    authed
        .require_at(&state, permissions::SIGN_SEND, org)
        .await?;
    let audience = crate::grc_routes::scoped(&state, &OrgScope::System, async |tx| {
        huxley_grc::policies::audience(tx, id, &input).await
    })
    .await?;
    if audience.contacts.len() + audience.users.len() > POLICY_SIGNERS {
        return Err(ApiError::validation().with_field_error(
            "/contactIds",
            format!("send it to at most {POLICY_SIGNERS} people at once"),
        ));
    }
    let data = crate::grc_policy_routes::report_record(&state, &authed, id).await?;
    let file_name = data.file_name.clone();
    let title = format!("{} (version {})", audience.title, audience.version);
    let person = |user_id, contact_id| RecipientInput {
        id: None,
        role: Role::Signer,
        step: 1,
        user_id,
        contact_id,
        name: None,
        email: None,
        template_role: None,
    };
    let signers: Vec<RecipientInput> = audience
        .contacts
        .iter()
        .map(|c| person(None, Some(*c)))
        .chain(audience.users.iter().map(|u| person(Some(*u), None)))
        .collect();
    let pdf = crate::report_render::record_pdf(
        &state,
        RecordKind::Policy,
        data,
        crate::report_render::Downloader::Staff(&authed),
        sources::signature_page_count(signers.len()),
    )
    .await?;
    let g = Generated {
        org_id: org,
        title,
        source: Source::Policy,
        source_id: id,
        source_revision: Some(audience.version),
        source_data: json!({}),
        file_name,
        pdf,
        blocks: signers.len().max(1),
        signers,
    };
    let (document, fields) = store_generated(&state, &g).await.map_err(map)?;
    let ctx = authed.user.ctx.clone();
    let env = scoped(&state, &OrgScope::System, async |tx| {
        draft_from(tx, &ctx, g, document, &fields).await
    })
    .await?;
    Ok((StatusCode::CREATED, Json(env)))
}

fn viewer(authed: &PortalAuthed) -> Viewer {
    Viewer {
        org_id: authed.principal.org_id,
        contact_id: authed.principal.contact_id,
        account_id: authed.principal.account_id,
        all: authed.principal.can(huxley_portal::Perm::Quotes),
    }
}

/// Whether accepting quotes in the portal means signing them.
pub(crate) async fn signature_required(state: &AppState, org: Uuid) -> ApiResult<bool> {
    let mut tx = begin_scoped(&state.db, &OrgScope::System)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let on = huxley_modules::is_active_at(&mut tx, MODULE, org)
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let required = on
        && huxley_sign::settings::get(&mut tx)
            .await
            .map_err(map)?
            .quote_signature;
    tx.commit().await.map_err(|e| ApiError::internal(&e))?;
    Ok(required)
}

/// How a quote is accepted in the portal.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuoteSigning {
    /// Accepting means signing the quote as a document, not drawing a
    /// signature on the page.
    pub required: bool,
}

#[utoipa::path(get, path = "/api/portal/v1/quotes/{id}/signing", operation_id = "portal_quote_signing", tag = "portal",
    params(("id" = Uuid, Path)), responses((status = 200, body = QuoteSigning)))]
pub async fn portal_quote_signing(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<QuoteSigning>> {
    let who = viewer(&authed);
    crate::sales_routes::scoped(&state, &authed.scope(), async |tx| {
        quote_signing::portal_get(tx, who, id).await
    })
    .await?;
    Ok(Json(QuoteSigning {
        required: signature_required(&state, authed.principal.org_id).await?,
    }))
}

/// Accepting a quote by signing it.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortalQuoteSign {
    /// The revision being accepted.
    pub revision: i32,
    /// The options taken.
    #[serde(default)]
    pub options: Vec<Uuid>,
}

/// An open acceptance envelope for this quote, revision and contact:
/// its id, the contact's recipient id, and the options it was for.
type Pending = (Uuid, Uuid, Value);

/// Starts accepting a quote by signing it: a quote PDF with a signature
/// page, the contact signing; returns a link to the signing page. Opening
/// it again with the same options reuses the envelope.
#[utoipa::path(post, path = "/api/portal/v1/quotes/{id}/sign", operation_id = "portal_sign_quote", tag = "portal",
    params(("id" = Uuid, Path)), request_body = PortalQuoteSign,
    responses((status = 200, body = PortalOpen), (status = 409, body = ApiError, content_type = "application/problem+json")))]
pub async fn portal_sign_quote(
    State(state): State<AppState>,
    authed: PortalAuthed,
    Path(id): Path<Uuid>,
    Json(input): Json<PortalQuoteSign>,
) -> ApiResult<Json<PortalOpen>> {
    let who = viewer(&authed);
    let org = authed.principal.org_id;
    if !signature_required(&state, org).await? {
        return Err(ApiError::conflict(
            "This quote is accepted on its page, without signing a document.",
        ));
    }
    let mut options = input.options.clone();
    options.sort_unstable();
    options.dedup();
    let q = crate::sales_routes::scoped(&state, &authed.scope(), async |tx| {
        quote_signing::acceptable(tx, who, id, input.revision, &options).await
    })
    .await?;
    let contact = who.contact_id;
    let ctx = authed.ctx.clone();
    // The same acceptance already under way: open it again.
    let (pending, stale_mail) = scoped(&state, &authed.scope(), async |tx| {
        let open: Vec<Pending> = sqlx::query_as(
            "SELECT e.id, r.id, e.source_data FROM sign_envelopes e \
               JOIN sign_recipients r ON r.envelope_id = e.id \
              WHERE e.source_kind = 'quote_acceptance' AND e.source_id = $1 AND e.status = 'sent' \
                AND r.contact_id = $2 AND r.role = 'signer' AND e.source_revision = $3",
        )
        .bind(id)
        .bind(contact)
        .bind(q.revision)
        .fetch_all(&mut *tx)
        .await?;
        let mut mail = Vec::new();
        let mut reuse = None;
        for (env, recipient, data) in open {
            if reuse.is_none() && data.get("options") == Some(&json!(options)) {
                reuse = Some(recipient);
            } else {
                let voided = envelopes::void(
                    tx,
                    &ctx,
                    env,
                    "The quote was opened for signing again with other options.",
                )
                .await?;
                mail.extend(voided.mail);
            }
        }
        Ok((reuse, mail))
    })
    .await?;
    send_mail(&state, stale_mail);
    let recipient = match pending {
        Some(r) => r,
        None => start_acceptance(&state, &authed, &q, options).await?,
    };
    let token = scoped(&state, &authed.scope(), async |tx| {
        envelopes::open_link(tx, recipient, "portal").await
    })
    .await?;
    Ok(Json(PortalOpen { token }))
}

/// Makes and sends the acceptance envelope; returns the contact's
/// recipient id.
async fn start_acceptance(
    state: &AppState,
    authed: &PortalAuthed,
    q: &Quote,
    options: Vec<Uuid>,
) -> ApiResult<Uuid> {
    let pdf = crate::report_render::record_pdf(
        state,
        RecordKind::Quote,
        crate::quote_routes::quote_data(q),
        crate::report_render::Downloader::Portal(authed),
        sources::signature_page_count(1),
    )
    .await?;
    let (file_name, title) = quote_names(q);
    let contact = authed.principal.contact_id;
    let g = Generated {
        org_id: q.org_id,
        title,
        source: Source::QuoteAcceptance,
        source_id: q.id,
        source_revision: Some(q.revision),
        source_data: json!({
            "options": options,
            "contactId": contact,
            "accountId": authed.principal.account_id,
        }),
        file_name,
        pdf,
        signers: vec![RecipientInput {
            id: None,
            role: Role::Signer,
            step: 1,
            user_id: None,
            contact_id: Some(contact),
            name: None,
            email: None,
            template_role: None,
        }],
        blocks: 1,
    };
    let (document, fields) = store_generated(state, &g).await.map_err(map)?;
    let ctx = authed.ctx.clone();
    let fallback = state.config.portal_public_url.clone();
    let (recipient, mail) = scoped(state, &authed.scope(), async |tx| {
        let env = draft_from(tx, &ctx, g, document, &fields).await?;
        let links = envelopes::links_for(tx, env.org_id, fallback.as_deref()).await?;
        let sent = envelopes::send(tx, &ctx, env.id, &links, true).await?;
        let recipient = sent
            .envelope
            .recipients
            .iter()
            .find(|r| r.contact_id == Some(contact))
            .map(|r| r.id)
            .ok_or(SignError::NotFound)?;
        Ok((recipient, sent.mail))
    })
    .await?;
    send_mail(state, mail);
    Ok(recipient)
}

/// What a hook leaves to do after its transaction commits.
#[derive(Debug, Default)]
pub(crate) struct After {
    pub mail: Vec<Email>,
    /// Documents of deleted drafts.
    pub delete: Vec<String>,
}

impl After {
    pub(crate) fn run(self, state: &AppState) {
        send_mail(state, self.mail);
        if !self.delete.is_empty() {
            let storage = state.storage.clone();
            tokio::spawn(async move {
                for key in self.delete {
                    if let Err(e) = storage.delete(&key).await {
                        tracing::warn!(%key, error = %e, "couldn't delete a draft envelope's document");
                    }
                }
            });
        }
    }
}

/// After the last signature, in the same transaction: a quote's envelope
/// accepts the quote (and its other envelopes are voided).
///
/// # Errors
/// Database errors.
pub(crate) async fn on_completed(
    tx: &mut sqlx::PgConnection,
    ctx: &RequestContext,
    envelope: Uuid,
) -> Result<After, SignError> {
    let env = envelopes::get(tx, envelope).await?;
    if env.source_kind == Source::Policy {
        return policy_signed(tx, ctx, &env).await;
    }
    let (Some(quote), Some(revision)) = (env.source_id, env.source_revision) else {
        return Ok(After::default());
    };
    if !matches!(env.source_kind, Source::Quote | Source::QuoteAcceptance) {
        return Ok(After::default());
    }
    let Some(signer) = env
        .recipients
        .iter()
        .filter(|r| r.role == Role::Signer && r.status == RecipientStatus::Signed)
        .max_by_key(|r| r.signed_at)
    else {
        return Ok(After::default());
    };
    let image: Option<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT signature_png FROM sign_recipients WHERE id = $1")
            .bind(signer.id)
            .fetch_optional(&mut *tx)
            .await?;
    let acceptance = env.source_kind == Source::QuoteAcceptance;
    let options = acceptance.then(|| {
        env.source_data
            .get("options")
            .and_then(|o| serde_json::from_value::<Vec<Uuid>>(o.clone()).ok())
            .unwrap_or_default()
    });
    let account = env
        .source_data
        .get("accountId")
        .and_then(|a| a.as_str())
        .and_then(|a| a.parse().ok());
    let accepted = quote_signing::accept_signed(
        tx,
        ctx,
        SignedAcceptance {
            quote_id: quote,
            revision,
            envelope_id: env.id,
            name: signer.name.clone(),
            image: image.flatten(),
            contact_id: signer.contact_id,
            account_id: if acceptance { account } else { None },
            options,
        },
    )
    .await
    .map_err(from_sales)?;
    if !accepted {
        tracing::info!(envelope = %env.id, %quote, "the quote moved on before its envelope was signed; left as it is");
    }
    quote_changed(tx, ctx, quote).await
}

/// A policy's envelope, signed by everyone: each signer who's a contact or
/// a member of staff has read that version, by signature.
async fn policy_signed(
    tx: &mut sqlx::PgConnection,
    ctx: &RequestContext,
    env: &Envelope,
) -> Result<After, SignError> {
    let (Some(policy), Some(version)) = (env.source_id, env.source_revision) else {
        return Ok(After::default());
    };
    let signers: Vec<huxley_grc::policies::SignedBy> = env
        .recipients
        .iter()
        .filter(|r| r.role == Role::Signer && r.status == RecipientStatus::Signed)
        .filter(|r| r.contact_id.is_some() || r.user_id.is_some())
        .map(|r| huxley_grc::policies::SignedBy {
            contact_id: r.contact_id,
            user_id: if r.contact_id.is_some() {
                None
            } else {
                r.user_id
            },
            name: r.name.clone(),
            ip: r.ip.clone(),
        })
        .collect();
    huxley_grc::policies::attest_signed(tx, ctx, policy, version, env.id, &signers)
        .await
        .map_err(|e| match e {
            huxley_grc::GrcError::Db(e) => SignError::Db(e),
            huxley_grc::GrcError::Sqlx(e) => SignError::Sqlx(e),
            other => SignError::Internal(other.to_string()),
        })?;
    Ok(After::default())
}

/// After a quote changes (a new revision, an answer, or deleted): its
/// envelopes for other revisions, or for a quote no longer waiting for
/// an answer, are voided (sent) or deleted (drafts).
///
/// # Errors
/// Database errors.
pub(crate) async fn quote_changed(
    tx: &mut sqlx::PgConnection,
    ctx: &RequestContext,
    quote: Uuid,
) -> Result<After, SignError> {
    let current: Option<(i32, String)> =
        sqlx::query_as("SELECT revision, status::text FROM sales_quotes WHERE id = $1")
            .bind(quote)
            .fetch_optional(&mut *tx)
            .await?;
    let open: Vec<(Uuid, Status, Option<i32>)> = sqlx::query_as(
        "SELECT id, status, source_revision FROM sign_envelopes \
          WHERE source_kind IN ('quote', 'quote_acceptance') AND source_id = $1 \
            AND status IN ('draft', 'sent')",
    )
    .bind(quote)
    .fetch_all(&mut *tx)
    .await?;
    let mut after = After::default();
    for (id, status, revision) in open {
        let stale = match &current {
            None => true,
            Some((rev, status)) => status != "sent" || revision != Some(*rev),
        };
        if !stale {
            continue;
        }
        if status == Status::Draft {
            after.delete.extend(envelopes::delete(tx, ctx, id).await?);
        } else {
            let reason = match &current {
                Some((_, s)) if s == "accepted" => "The quote was accepted.",
                Some((_, s)) if s == "declined" => "The quote was declined.",
                Some(_) => "The quote was changed: a new version will be sent.",
                None => "The quote was deleted.",
            };
            after
                .mail
                .extend(envelopes::void(tx, ctx, id, reason).await?.mail);
        }
    }
    Ok(after)
}

/// Runs [`quote_changed`] after a quote's own transaction: a failure is
/// logged (the quote's change stands; a stale envelope can still be
/// voided by hand, and won't accept the quote).
pub(crate) async fn after_quote(state: &AppState, ctx: &RequestContext, quote: Uuid) {
    let result = scoped(state, &OrgScope::System, async |tx| {
        quote_changed(tx, ctx, quote).await
    })
    .await;
    match result {
        Ok(after) => after.run(state),
        Err(e) => tracing::warn!(%quote, error = ?e, "couldn't void the quote's envelopes"),
    }
}
