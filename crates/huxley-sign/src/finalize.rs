//! The final PDF (ADR-136): fields stamped onto the original, the
//! certificate of completion appended, sealed (`PAdES`, with a timestamp
//! when a TSA is set), stored; then everyone is emailed.
//!
//! Sealing runs right after the last signature and, if it fails, again
//! from the sweeper. A lease (`seal_retry_at`) keeps two runs from
//! sealing the same envelope at once.

use bytes::Bytes;
use huxley_core::RequestContext;
use huxley_crypto::Crypto;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::{OrgScope, begin_scoped};
use huxley_email::Email;
use huxley_pdf_fonts::Font;
use huxley_reports::pdf::{self as rpdf, Op, Rgb, Stroke};
use huxley_storage::Storage;
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::certificate::{self, Signatures};
use crate::envelopes::{self, Envelope, FieldKind, Status};
use crate::keys::SealKey;
use crate::pdf::{self, Overlay, PageSize};
use crate::seal::{self, SealInfo};
use crate::trail::{self, Origin};
use crate::{SignError, SignResult};

/// Each recipient's adopted signature and initials (PNG).
pub type Adopted = std::collections::BTreeMap<Uuid, (Option<Vec<u8>>, Option<Vec<u8>>)>;

type AdoptedRow = (Uuid, Option<Vec<u8>>, Option<Vec<u8>>);

const INK: Rgb = Rgb(0.08, 0.10, 0.30);

/// The overlay for one page: its fields, drawn at the page's displayed
/// size.
pub fn overlay(size: PageSize, fields: &[&envelopes::Field], images: &Adopted) -> Vec<u8> {
    let (w, h) = (size.width, size.height);
    let mut doc = rpdf::Document {
        title: "overlay".into(),
        width: w,
        height: h,
        pages: vec![Vec::new()],
        images: Vec::new(),
    };
    for f in fields {
        let (x, y, fw, fh) = (f.x * w, f.y * h, f.width * w, f.height * h);
        let Some(value) = &f.value else { continue };
        match f.kind {
            FieldKind::Signature | FieldKind::Initials => {
                let png = images.get(&f.recipient_id).and_then(|(s, i)| {
                    if f.kind == FieldKind::Signature {
                        s.clone()
                    } else {
                        i.clone()
                    }
                });
                let Some(img) = png.and_then(|b| huxley_reports::image::decode(&b).ok()) else {
                    continue;
                };
                let ratio = f64::from(img.width) / f64::from(img.height.max(1));
                let (mut iw, mut ih) = (fw, fw / ratio);
                if ih > fh {
                    ih = fh;
                    iw = fh * ratio;
                }
                let index = doc.images.len();
                doc.images.push(img);
                doc.pages[0].push(Op::Image {
                    index,
                    x,
                    y: y + (fh - ih) / 2.0,
                    w: iw,
                    h: ih,
                });
            }
            FieldKind::Checkbox => {
                let edge = fw.min(fh);
                doc.pages[0].push(Op::Rect {
                    x,
                    y,
                    w: edge,
                    h: edge,
                    fill: None,
                    stroke: Some(Stroke {
                        color: INK,
                        width: 0.8,
                    }),
                });
                if value == "true" {
                    doc.pages[0].push(Op::Path {
                        points: vec![
                            (x + edge * 0.2, y + edge * 0.55),
                            (x + edge * 0.42, y + edge * 0.78),
                            (x + edge * 0.82, y + edge * 0.22),
                        ],
                        closed: false,
                        fill: None,
                        stroke: Some(Stroke {
                            color: INK,
                            width: (edge * 0.12).max(1.0),
                        }),
                    });
                }
            }
            FieldKind::Date | FieldKind::Name | FieldKind::Text => {
                let size = (fh * 0.62).clamp(5.0, 12.0);
                let text = huxley_pdf_fonts::fit(Font::SANS, size, fw, value);
                doc.pages[0].push(Op::Text {
                    x,
                    y: y + fh / 2.0 + size * 0.35,
                    font: Font::SANS,
                    size,
                    color: INK,
                    text,
                });
            }
        }
    }
    rpdf::write(&doc)
}

/// Data gathered for sealing.
struct Job {
    env: Envelope,
    original: Bytes,
    sender: String,
    trail: Vec<trail::Event>,
    signatures: Signatures,
    images: Adopted,
    key: SealKey,
    tsa: Option<String>,
    instance: String,
}

/// Builds the stamped PDF with its certificate, and the certificate on
/// its own (both unsealed).
fn build(job: &Job) -> SignResult<(Vec<u8>, Vec<u8>)> {
    let env = &job.env;
    let mut overlays = Vec::new();
    for (i, size) in env.pages.iter().enumerate() {
        let page = i32::try_from(i + 1).unwrap_or(i32::MAX);
        let fields: Vec<_> = env
            .fields
            .iter()
            .filter(|f| f.page == page && f.value.is_some())
            .collect();
        if fields.is_empty() {
            continue;
        }
        overlays.push(Overlay {
            page: i + 1,
            pdf: overlay(*size, &fields, &job.images),
        });
    }
    let cert = certificate::render(&certificate::context(
        env,
        &job.sender,
        &job.trail,
        &job.signatures,
    ))?;
    let stamped = pdf::compose(&job.original, &overlays, &[&cert])?;
    Ok((stamped, cert))
}

async fn seal_one(pdf: &[u8], job: &Job, reason: &str) -> SignResult<Vec<u8>> {
    let info = SealInfo {
        name: job.instance.clone(),
        reason: reason.to_owned(),
        location: job.instance.clone(),
        at: OffsetDateTime::now_utc(),
    };
    let prepared = seal::prepare(pdf, &info)?;
    let mut si = seal::signer_info(&job.key, &prepared.digest(job.key.digest()))?;
    if let Some(url) = &job.tsa {
        let token = crate::tsa::stamp(url, si.signature.as_bytes()).await?;
        seal::add_timestamp(&mut si, &token)?;
    }
    let cms = seal::content_info(&job.key, si)?;
    Ok(prepared.finish(&cms)?)
}

/// Seals a completed envelope, if it isn't already and nobody else is.
/// Returns the emails to send (everyone gets the signed copy), or none
/// when there was nothing to do.
///
/// # Errors
/// Sealing failed; it's recorded on the envelope and retried later.
pub async fn run(
    db: &PgPool,
    storage: &Storage,
    crypto: &Crypto,
    portal_fallback: Option<&str>,
    id: Uuid,
) -> SignResult<Vec<Email>> {
    let Some(job) = prepare(db, crypto, id).await? else {
        return Ok(Vec::new());
    };
    match produce(db, storage, portal_fallback, job).await {
        Ok(mail) => Ok(mail),
        Err(e) => {
            let message: String = e.to_string().chars().take(500).collect();
            let mut tx = begin_scoped(db, &OrgScope::System).await?;
            sqlx::query(
                "UPDATE sign_envelopes SET seal_error = $2, seal_attempts = seal_attempts + 1, \
                 seal_retry_at = now() + make_interval(mins => LEAST(5 * (seal_attempts + 1), 120)) WHERE id = $1",
            )
            .bind(id)
            .bind(&message)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            tracing::warn!(envelope = %id, error = %message, "sealing a signed document failed");
            Err(e)
        }
    }
}

async fn prepare(db: &PgPool, crypto: &Crypto, id: Uuid) -> SignResult<Option<Job>> {
    let mut tx = begin_scoped(db, &OrgScope::System).await?;
    // Take a lease: five minutes to finish.
    let claimed: Option<Uuid> = sqlx::query_scalar(
        "UPDATE sign_envelopes SET seal_retry_at = now() + interval '5 minutes' WHERE id = $1 \
         AND status = 'completed' AND sealed_at IS NULL AND (seal_retry_at IS NULL OR seal_retry_at <= now()) \
         RETURNING id",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if claimed.is_none() {
        return Ok(None);
    }
    let env = envelopes::get(&mut tx, id).await?;
    let sender = envelopes::sender_name(&mut tx, &env).await;
    let trail = trail::read(&mut tx, id).await?.events;
    let rows: Vec<AdoptedRow> = sqlx::query_as(
        "SELECT id, signature_png, initials_png FROM sign_recipients WHERE envelope_id = $1",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    let signatures = rows
        .iter()
        .filter_map(|(r, s, _)| s.clone().map(|s| (*r, s)))
        .collect();
    let images = rows.into_iter().map(|(r, s, i)| (r, (s, i))).collect();
    let settings = crate::settings::get(&mut tx).await?;
    let key = crate::settings::active_key(&mut tx, crypto).await?;
    let instance: String =
        sqlx::query_scalar("SELECT name FROM organizations WHERE parent_id IS NULL")
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or_else(|| "Huxley".into());
    tx.commit().await?;
    Ok(Some(Job {
        env,
        original: Bytes::new(),
        sender,
        trail,
        signatures,
        images,
        key,
        tsa: settings.tsa_url,
        instance,
    }))
}

async fn produce(
    db: &PgPool,
    storage: &Storage,
    portal_fallback: Option<&str>,
    mut job: Job,
) -> SignResult<Vec<Email>> {
    let key = job.env.document_key.clone().ok_or(SignError::NotFound)?;
    job.original = storage.get(&key).await?;
    let job = std::sync::Arc::new(job);
    let built = {
        let job = job.clone();
        tokio::task::spawn_blocking(move || build(&job))
            .await
            .map_err(|e| SignError::Internal(e.to_string()))??
    };
    let (stamped, cert) = built;
    let final_pdf = seal_one(&stamped, &job, "Signed by every signer; sealed by Huxley").await?;
    let cert_pdf = seal_one(&cert, &job, "Certificate of completion; sealed by Huxley").await?;
    let id = job.env.id;
    let run = huxley_core::new_id().simple().to_string();
    let final_key = format!("signing/{id}/signed-{run}.pdf");
    let cert_key = format!("signing/{id}/certificate-{run}.pdf");
    let final_sha = crate::sha256_hex(&final_pdf);
    let cert_sha = crate::sha256_hex(&cert_pdf);
    storage.put(&final_key, Bytes::from(final_pdf)).await?;
    storage.put(&cert_key, Bytes::from(cert_pdf)).await?;

    let mut tx = begin_scoped(db, &OrgScope::System).await?;
    let done = sqlx::query(
        "UPDATE sign_envelopes SET final_key = $2, final_sha256 = $3, certificate_key = $4, certificate_sha256 = $5, \
         sealed_at = now(), seal_error = NULL, seal_retry_at = NULL, updated_at = now() \
         WHERE id = $1 AND sealed_at IS NULL",
    )
    .bind(id)
    .bind(&final_key)
    .bind(&final_sha)
    .bind(&cert_key)
    .bind(&cert_sha)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if done == 0 {
        drop(tx);
        let _ = storage.delete(&final_key).await;
        let _ = storage.delete(&cert_key).await;
        return Ok(Vec::new());
    }
    let ctx = RequestContext::system(huxley_core::Via::System);
    let head = trail::append(
        &mut tx,
        id,
        "sealed",
        &Origin::system(),
        json!({"finalSha256": final_sha, "certificateSha256": cert_sha, "timestamped": job.tsa.is_some()}),
    )
    .await?;
    audit::record(
        &mut tx,
        &ctx,
        AuditRecord::new("sign_envelope.sealed")
            .org(job.env.org_id)
            .target("sign_envelope", id)
            .details(
                json!({"finalSha256": final_sha, "certificateSha256": cert_sha, "trailHead": head}),
            ),
    )
    .await?;
    let env = envelopes::get(&mut tx, id).await?;
    envelopes::emit(
        &mut tx,
        &env,
        "envelope.completed",
        None,
        Some(json!({"finalSha256": final_sha, "certificateSha256": cert_sha})),
    )
    .await?;
    let mail = match envelopes::links_for(&mut tx, env.org_id, portal_fallback).await {
        Ok(links) => crate::signer::completed_mail(&mut tx, &env, &links).await?,
        Err(_) => Vec::new(),
    };
    if let Some(sender) = env.created_by {
        crate::signer::notify_sender(
            &mut tx,
            &env,
            sender,
            &format!("Signed copy ready: {}", env.title),
            "The signed copy is sealed and ready to download.",
        )
        .await?;
    }
    tx.commit().await?;
    debug_assert_eq!(env.status, Status::Completed);
    Ok(mail)
}
