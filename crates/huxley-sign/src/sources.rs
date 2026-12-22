//! Envelopes made from Huxley's own documents (ADR-136): a quote,
//! agreement or policy rendered as a PDF, with a signature page added
//! where each signer's signature, name and date go.

use bytes::Bytes;
use huxley_core::RequestContext;
use huxley_pdf_fonts::Font;
use huxley_reports::pdf::{self as rpdf, Op, Rgb, Stroke};
use serde_json::Value as Json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::envelopes::{
    self, Document, Envelope, FieldInput, FieldKind, NewEnvelope, RecipientInput, Role, Source,
};
use crate::pdf::{self, PdfError};
use crate::{SignError, SignResult};

/// A4, in points.
const WIDTH: f64 = 595.28;
const HEIGHT: f64 = 841.89;
/// As Huxley's reports (40 pt), so the page lines up with the document's.
const MARGIN: f64 = 40.0;
const TOP: f64 = 132.0;
/// Each signer's block, top to top.
const BLOCK: f64 = 160.0;
const PER_PAGE: usize = 4;
/// The page number's baseline: where a report's one-line footer puts it.
const FOOTER_BASELINE: f64 = HEIGHT - 45.5;

const TEXT: Rgb = Rgb(0.1, 0.1, 0.1);
const MUTED: Rgb = Rgb(0.4, 0.4, 0.4);
const RULE: Rgb = Rgb(0.55, 0.55, 0.55);

/// A field on the signature page, for the signer at `signer` (an index
/// into the names given), in fractions of the page from its top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageField {
    pub signer: usize,
    pub kind: FieldKind,
    /// 1-based, counted from the first signature page.
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// How many signature pages `signers` signature blocks take (four to a
/// page, at least one), so a document rendered to have them added can
/// count them in its own "Page 1 of n".
#[must_use]
pub fn signature_page_count(signers: usize) -> usize {
    signers.div_ceil(PER_PAGE).max(1)
}

/// Signature pages for `signers` signers, four to a page, and where
/// their fields go. Names aren't printed (the recipients can change on a
/// draft): each signer's Name field shows theirs. The pages are numbered
/// as the document's own are ("Page 3 of 4"), carrying on after the
/// `before` pages they follow.
#[must_use]
pub fn signature_pages(title: &str, signers: usize, before: usize) -> (Vec<u8>, Vec<PageField>) {
    let (doc, fields) = signature_document(title, signers, before);
    (rpdf::write(&doc), fields)
}

fn signature_document(
    title: &str,
    signers: usize,
    before: usize,
) -> (rpdf::Document, Vec<PageField>) {
    let pages = signature_page_count(signers);
    let mut doc = rpdf::Document {
        title: "Signatures".into(),
        width: WIDTH,
        height: HEIGHT,
        pages: vec![Vec::new(); pages],
        images: Vec::new(),
    };
    let mut fields = Vec::new();
    let line_width = WIDTH - 2.0 * MARGIN;
    for (p, ops) in doc.pages.iter_mut().enumerate() {
        ops.push(Op::Text {
            x: MARGIN,
            y: 80.0,
            font: Font::SANS.bold(true),
            size: 18.0,
            color: TEXT,
            text: "Signatures".into(),
        });
        ops.push(Op::Text {
            x: MARGIN,
            y: 102.0,
            font: Font::SANS,
            size: 10.0,
            color: MUTED,
            text: huxley_pdf_fonts::fit(Font::SANS, 10.0, line_width, title),
        });
        // Where Huxley's reports put "Page 1 of n": right, in the bottom
        // margin's top line, 8 pt grey; placed as they place it (as wide
        // as "Page 00 of 00"), so the numbers line up from page to page.
        let text = format!("Page {} of {}", before + p + 1, before + pages);
        ops.push(Op::Text {
            x: WIDTH - MARGIN - huxley_pdf_fonts::width(Font::SANS, 8.0, "Page 00 of 00"),
            y: FOOTER_BASELINE,
            font: Font::SANS,
            size: 8.0,
            color: MUTED,
            text,
        });
        for (slot, i) in (p * PER_PAGE..signers.min((p + 1) * PER_PAGE)).enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let top = TOP + slot as f64 * BLOCK;
            // With more than one signer, each block is numbered: the
            // sender gives block n to signer n.
            if signers > 1 {
                ops.push(Op::Text {
                    x: MARGIN,
                    y: top + 4.0,
                    font: Font::SANS.bold(true),
                    size: 9.0,
                    color: TEXT,
                    text: format!("Signer {}", i + 1),
                });
            }
            // Signature (wide) and date, each over a rule with a caption,
            // and the printed name below.
            let sig = (MARGIN, top + 16.0, 320.0, 56.0);
            let date = (MARGIN + 350.0, top + 48.0, line_width - 350.0, 24.0);
            let printed = (MARGIN, top + 100.0, 320.0, 24.0);
            for (x, y, w, h, caption) in [
                (sig.0, sig.1, sig.2, sig.3, "Signature"),
                (date.0, date.1, date.2, date.3, "Date"),
                (printed.0, printed.1, printed.2, printed.3, "Name"),
            ] {
                ops.push(Op::Path {
                    points: vec![(x, y + h), (x + w, y + h)],
                    closed: false,
                    fill: None,
                    stroke: Some(Stroke {
                        color: RULE,
                        width: 0.6,
                    }),
                });
                ops.push(Op::Text {
                    x,
                    y: y + h + 11.0,
                    font: Font::SANS,
                    size: 8.0,
                    color: MUTED,
                    text: caption.into(),
                });
            }
            for (kind, (x, y, w, h)) in [
                (FieldKind::Signature, sig),
                (FieldKind::Date, date),
                (FieldKind::Name, printed),
            ] {
                fields.push(PageField {
                    signer: i,
                    kind,
                    page: p + 1,
                    x: x / WIDTH,
                    y: y / HEIGHT,
                    width: w / WIDTH,
                    height: h / HEIGHT,
                });
            }
        }
    }
    (doc, fields)
}

/// `document` with signature pages for `signers` added at the end, and
/// where their fields are (pages counted in the whole document).
///
/// # Errors
/// The document couldn't be read or rewritten.
pub fn with_signature_pages(
    document: &[u8],
    title: &str,
    signers: usize,
) -> Result<(Vec<u8>, Vec<PageField>), PdfError> {
    let before = pdf::inspect(document)?.pages.len();
    let (page, mut fields) = signature_pages(title, signers, before);
    let out = pdf::compose(document, &[], &[&page])?;
    for f in &mut fields {
        f.page += before;
    }
    Ok((out, fields))
}

/// A PDF made by Huxley (a quote, agreement or policy), to send with a
/// signature page added.
#[derive(Debug, Clone)]
pub struct Generated {
    pub org_id: Uuid,
    pub title: String,
    pub source: Source,
    pub source_id: Uuid,
    pub source_revision: Option<i32>,
    pub source_data: Json,
    pub file_name: String,
    pub pdf: Vec<u8>,
    /// Its signers, in order; their fields go on the signature page.
    pub signers: Vec<RecipientInput>,
    /// Signature blocks on the signature page (at least one; more than
    /// the signers leaves blocks for signers added later).
    pub blocks: usize,
}

/// The document, with its signature pages, stored (Huxley made it, so
/// there's nothing to scan), and where each block's fields are.
///
/// # Errors
/// The PDF couldn't be read or rewritten, or storage failed.
pub async fn store(
    storage: &huxley_storage::Storage,
    g: &Generated,
) -> SignResult<(Document, Vec<PageField>)> {
    let blocks = g.blocks.max(g.signers.len()).max(1);
    let pdf = g.pdf.clone();
    let title = g.title.clone();
    let ((bytes, placed), inspected) = tokio::task::spawn_blocking(move || {
        let out = with_signature_pages(&pdf, &title, blocks)?;
        let inspected = pdf::inspect(&out.0)?;
        Ok::<_, PdfError>((out, inspected))
    })
    .await
    .map_err(|e| SignError::Internal(e.to_string()))??;
    let key = format!("signing/documents/{}.pdf", huxley_core::new_id());
    let sha256 = crate::sha256_hex(&bytes);
    storage.put(&key, Bytes::from(bytes)).await?;
    Ok((
        Document {
            name: g.file_name.clone(),
            key,
            sha256,
            pages: inspected.pages,
            signed: false,
        },
        placed,
    ))
}

/// A draft from a generated document: its signers, and their fields on
/// the signature page (signer `n` gets block `n`).
///
/// # Errors
/// Invalid signers, or database errors.
pub async fn draft(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    g: Generated,
    document: Document,
    fields: &[PageField],
) -> SignResult<Envelope> {
    let env = envelopes::create(
        conn,
        ctx,
        NewEnvelope {
            org_id: g.org_id,
            title: g.title,
            message: String::new(),
            source: g.source,
            source_id: Some(g.source_id),
            source_revision: g.source_revision,
            source_data: g.source_data,
            template_id: None,
            document,
            require_code: None,
            reminder_days: None,
            expires_at: None,
        },
    )
    .await?;
    if g.signers.is_empty() {
        return Ok(env);
    }
    let env = envelopes::set_recipients(conn, env.id, &g.signers).await?;
    let signers: Vec<Uuid> = env
        .recipients
        .iter()
        .filter(|r| r.role == Role::Signer)
        .map(|r| r.id)
        .collect();
    let placed: Vec<FieldInput> = fields
        .iter()
        .filter_map(|f| {
            signers.get(f.signer).map(|r| FieldInput {
                recipient_id: *r,
                kind: f.kind,
                page: i32::try_from(f.page).unwrap_or(i32::MAX),
                x: f.x,
                y: f.y,
                width: f.width,
                height: f.height,
                required: true,
                label: String::new(),
            })
        })
        .collect();
    envelopes::set_fields(conn, env.id, &placed).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_pages_are_added_with_fields_for_each_signer() {
        let original = crate::pdf::tests::sample(&[([0.0, 0.0, 612.0, 792.0], 0)]);
        let (out, fields) = with_signature_pages(&original, "Quote Q-1", 5).unwrap();
        let inspected = crate::pdf::inspect(&out).unwrap();
        assert_eq!(
            inspected.pages.len(),
            3,
            "the original and two signature pages"
        );
        assert_eq!(fields.len(), 15);
        assert!(fields.iter().all(|f| f.page >= 2));
        assert_eq!(fields.iter().filter(|f| f.page == 3).count(), 3);
        for f in &fields {
            assert!(f.x >= 0.0 && f.x + f.width <= 1.0);
            assert!(f.y >= 0.0 && f.y + f.height <= 1.0);
        }
        let first = fields
            .iter()
            .find(|f| f.signer == 0 && f.kind == FieldKind::Signature)
            .unwrap();
        assert_eq!(first.page, 2);
    }

    #[test]
    fn signature_pages_carry_on_the_documents_page_numbers() {
        let numbers = |signers, before| {
            let (doc, _) = signature_document("Quote Q-1", signers, before);
            doc.pages
                .iter()
                .map(|ops| {
                    ops.iter()
                        .find_map(|op| match op {
                            Op::Text { text, .. } if text.starts_with("Page ") => {
                                Some(text.clone())
                            }
                            _ => None,
                        })
                        .unwrap()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(numbers(1, 1), vec!["Page 2 of 2"]);
        assert_eq!(numbers(5, 3), vec!["Page 4 of 5", "Page 5 of 5"]);
        assert_eq!(signature_page_count(0), 1);
        assert_eq!(signature_page_count(4), 1);
        assert_eq!(signature_page_count(5), 2);
    }

    /// To look at signature pages: put `quote.pdf`, `agreement.pdf` (e.g.
    /// from `HUXLEY_REPORT_SAMPLES`) and a `signature.png` in a folder and
    /// run `HUXLEY_SIGN_SAMPLES=<dir> cargo test -p huxley-sign samples`.
    /// Each gets its signature page, blank and as signed.
    #[test]
    fn samples() {
        use crate::envelopes::Field;
        let Ok(dir) = std::env::var("HUXLEY_SIGN_SAMPLES") else {
            return;
        };
        let png = std::fs::read(format!("{dir}/signature.png")).unwrap();
        for (name, title, people) in [
            (
                "quote",
                "Quote 1042: Laptops for the new office",
                vec!["Ada Lovelace"],
            ),
            (
                "agreement",
                "Managed services 2027",
                vec!["Ada Lovelace", "Grace Hopper"],
            ),
            (
                "policy",
                "Acceptable use (version 3)",
                vec![
                    "Ada Lovelace",
                    "Grace Hopper",
                    "Alan Turing",
                    "Edsger Dijkstra",
                    "Barbara Liskov",
                ],
            ),
        ] {
            let signers = people.len();
            let Ok(original) = std::fs::read(format!("{dir}/{name}.pdf")) else {
                continue;
            };
            let (out, fields) = with_signature_pages(&original, title, signers).unwrap();
            std::fs::write(format!("{dir}/{name}-to-sign.pdf"), &out).unwrap();
            let pages = crate::pdf::inspect(&out).unwrap().pages;
            let ids: Vec<uuid::Uuid> = (0..signers).map(|_| uuid::Uuid::now_v7()).collect();
            let images: crate::finalize::Adopted = ids
                .iter()
                .map(|id| (*id, (Some(png.clone()), None)))
                .collect();
            let filled: Vec<Field> = fields
                .iter()
                .map(|f| Field {
                    id: uuid::Uuid::now_v7(),
                    recipient_id: ids[f.signer],
                    kind: f.kind,
                    page: i32::try_from(f.page).unwrap(),
                    x: f.x,
                    y: f.y,
                    width: f.width,
                    height: f.height,
                    required: true,
                    label: String::new(),
                    value: Some(match f.kind {
                        FieldKind::Date => "December 21, 2026".into(),
                        FieldKind::Name => people[f.signer].into(),
                        _ => "signed".into(),
                    }),
                    filled_at: None,
                })
                .collect();
            let mut overlays = Vec::new();
            for (i, size) in pages.iter().enumerate() {
                let on: Vec<&Field> = filled
                    .iter()
                    .filter(|f| usize::try_from(f.page).unwrap() == i + 1)
                    .collect();
                if !on.is_empty() {
                    overlays.push(crate::pdf::Overlay {
                        page: i + 1,
                        pdf: crate::finalize::overlay(*size, &on, &images),
                    });
                }
            }
            let signed = crate::pdf::compose(&out, &overlays, &[]).unwrap();
            std::fs::write(format!("{dir}/{name}-signed.pdf"), signed).unwrap();
        }
    }
}
