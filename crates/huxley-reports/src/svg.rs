//! Laid-out pages as SVG, for quick previews in the designer (a browser
//! draws them without a PDF viewer). Helvetica is shown as the browser's
//! sans-serif, so line breaks are the PDF's but glyphs may differ slightly.

use std::fmt::Write as _;

use crate::fonts::Family;
use crate::pdf::{Document, ImageData, Op, Rgb, Stroke};

fn color(c: Rgb) -> String {
    let b = |v: f64| {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        n
    };
    format!("#{:02x}{:02x}{:02x}", b(c.0), b(c.1), b(c.2))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn image_href(doc: &Document, index: usize) -> Option<String> {
    use base64::Engine as _;
    let img = doc.images.get(index)?;
    match &img.data {
        ImageData::Jpeg { .. } => Some(format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&img.bytes)
        )),
        ImageData::Flate { .. } => img.source.as_ref().map(|s| escape(s)),
    }
}

/// Each page as an SVG document.
pub fn pages(doc: &Document) -> Vec<String> {
    doc.pages
        .iter()
        .map(|page| {
            let mut out = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\">\
                 <rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>",
                w = doc.width,
                h = doc.height
            );
            for op in page {
                write_op(&mut out, doc, op);
            }
            out.push_str("</svg>");
            out
        })
        .collect()
}

fn stroke_attrs(stroke: Option<Stroke>) -> String {
    stroke.map_or_else(String::new, |s| {
        format!(
            " stroke=\"{}\" stroke-width=\"{}\"",
            color(s.color),
            s.width
        )
    })
}

#[allow(clippy::too_many_lines)] // one arm per op
fn write_op(out: &mut String, doc: &Document, op: &Op) {
    match op {
        Op::Text {
            x,
            y,
            font,
            size,
            color: c,
            text,
        } => {
            let family = match font.family {
                Family::Sans => "'Noto Sans', Helvetica, Arial, sans-serif",
                Family::Mono => "'Noto Sans Mono', Courier, monospace",
            };
            let _ = write!(
                out,
                "<text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"{family}\" font-size=\"{size}\" fill=\"{}\"{}{} xml:space=\"preserve\">{}</text>",
                color(*c),
                if font.bold {
                    " font-weight=\"bold\""
                } else {
                    ""
                },
                if font.italic {
                    " font-style=\"italic\""
                } else {
                    ""
                },
                escape(text)
            );
        }
        Op::Rect {
            x,
            y,
            w,
            h,
            fill,
            stroke,
        } => {
            let _ = write!(
                out,
                "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"{}\"{}/>",
                fill.map_or_else(|| "none".to_owned(), color),
                stroke_attrs(*stroke)
            );
        }
        Op::Path {
            points,
            closed,
            fill,
            stroke,
        } => {
            let pts = points.iter().fold(String::new(), |mut acc, (px, py)| {
                let _ = write!(acc, "{px:.2},{py:.2} ");
                acc
            });
            let _ = write!(
                out,
                "<{} points=\"{pts}\" fill=\"{}\"{} stroke-linejoin=\"round\"/>",
                if *closed { "polygon" } else { "polyline" },
                fill.filter(|_| *closed)
                    .map_or_else(|| "none".to_owned(), color),
                stroke_attrs(*stroke)
            );
        }
        Op::Shape {
            subpaths,
            fill,
            stroke,
            even_odd,
        } => {
            let mut d = String::new();
            for (points, closed) in subpaths {
                for (i, (px, py)) in points.iter().enumerate() {
                    let _ = write!(d, "{}{px:.2},{py:.2} ", if i == 0 { "M" } else { "L" });
                }
                if *closed {
                    d.push_str("Z ");
                }
            }
            let _ = write!(
                out,
                "<path d=\"{}\" fill=\"{}\"{}{} stroke-linejoin=\"round\"/>",
                d.trim_end(),
                fill.map_or_else(|| "none".to_owned(), color),
                if *even_odd {
                    " fill-rule=\"evenodd\""
                } else {
                    ""
                },
                stroke_attrs(*stroke)
            );
        }
        Op::Clip { x, y, w, h, ops } => {
            // A nested <svg> clips to its box.
            let _ = write!(
                out,
                "<svg x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" viewBox=\"{x:.2} {y:.2} {w:.2} {h:.2}\">"
            );
            for op in ops {
                write_op(out, doc, op);
            }
            out.push_str("</svg>");
        }
        Op::Image { index, x, y, w, h } => match image_href(doc, *index) {
            Some(href) => {
                let _ = write!(
                    out,
                    "<image x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" href=\"{href}\" preserveAspectRatio=\"none\"/>"
                );
            }
            None => {
                let _ = write!(
                    out,
                    "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"#e5e7eb\"/>"
                );
            }
        },
    }
}
