//! Envelopes made from Huxley's own documents (ADR-136): a quote,
//! agreement or policy rendered as a PDF, with a signature page added
//! where each signer's signature, name and date go.

use huxley_pdf_fonts::Font;
use huxley_reports::pdf::{self as rpdf, Op, Rgb, Stroke};

use crate::envelopes::FieldKind;
use crate::pdf::{self, PdfError};

/// A4, in points.
const WIDTH: f64 = 595.28;
const HEIGHT: f64 = 841.89;
const MARGIN: f64 = 56.0;
const TOP: f64 = 150.0;
/// Each signer's block, top to top.
const BLOCK: f64 = 160.0;
const PER_PAGE: usize = 4;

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

/// Signature pages for `signers` signers, four to a page, and where
/// their fields go. Names aren't printed (the recipients can change on a
/// draft): each signer's Name field shows theirs.
#[must_use]
pub fn signature_pages(title: &str, signers: usize) -> (Vec<u8>, Vec<PageField>) {
    let pages = signers.div_ceil(PER_PAGE).max(1);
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
        for (slot, i) in (p * PER_PAGE..signers.min((p + 1) * PER_PAGE)).enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let top = TOP + slot as f64 * BLOCK;
            // Signature (wide) and date, each over a rule with a caption.
            let sig = (MARGIN, top + 14.0, 300.0, 56.0);
            let date = (MARGIN + 330.0, top + 46.0, line_width - 330.0, 24.0);
            let printed = (MARGIN, top + 96.0, 300.0, 24.0);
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
    (rpdf::write(&doc), fields)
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
    let (page, mut fields) = signature_pages(title, signers);
    let out = pdf::compose(document, &[], &[&page])?;
    for f in &mut fields {
        f.page += before;
    }
    Ok((out, fields))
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
}
