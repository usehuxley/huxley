//! Writing laid-out pages as a PDF 1.4 file: text, lines, filled and
//! stroked shapes, and images (JPEG as is, others as `FlateDecode` with an
//! optional alpha mask). Text is in the bundled fonts ([`crate::fonts`]),
//! each embedded as a `CIDFontType2` subset of the glyphs the document uses
//! (`Identity-H`, with a `ToUnicode` map so the text copies and searches).
//! Content streams are compressed. Coordinates given here are from the
//! page's top left, in points; the writer turns them into the PDF's
//! bottom-left ones.

use std::fmt::Write as _;
use std::io::Write as _;

use crate::fonts::{self, Font, Usage};

/// A color, `0.0..=1.0` each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb(pub f64, pub f64, pub f64);

impl Rgb {
    pub const BLACK: Self = Self(0.0, 0.0, 0.0);

    /// `#rrggbb` or `#rgb`.
    pub fn parse(s: &str) -> Option<Self> {
        let hex = s.trim().strip_prefix('#')?;
        let digits: Vec<u8> = match hex.len() {
            6 => (0..3)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16))
                .collect::<Result<_, _>>()
                .ok()?,
            3 => hex
                .chars()
                .map(|c| u8::from_str_radix(&format!("{c}{c}"), 16))
                .collect::<Result<_, _>>()
                .ok()?,
            _ => return None,
        };
        let f = |b: u8| f64::from(b) / 255.0;
        Some(Self(f(digits[0]), f(digits[1]), f(digits[2])))
    }

    fn ops(self, op: &str) -> String {
        format!("{:.3} {:.3} {:.3} {op}", self.0, self.1, self.2)
    }
}

/// A stroke: its color and width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub color: Rgb,
    pub width: f64,
}

/// Something drawn on a page.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Text with its baseline at `y`.
    Text {
        x: f64,
        y: f64,
        font: Font,
        size: f64,
        color: Rgb,
        text: String,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        fill: Option<Rgb>,
        stroke: Option<Stroke>,
    },
    /// A line through the points (closed: a polygon, which may be filled).
    Path {
        points: Vec<(f64, f64)>,
        closed: bool,
        fill: Option<Rgb>,
        stroke: Option<Stroke>,
    },
    Image {
        /// Its index in [`Document::images`].
        index: usize,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    /// Lines through points, each `(points, closed)` a subpath of one
    /// shape: filled together (so a hole is a subpath inside another, by
    /// the nonzero rule or, with `even_odd`, the even-odd one), and
    /// stroked.
    Shape {
        subpaths: Vec<(Vec<(f64, f64)>, bool)>,
        fill: Option<Rgb>,
        stroke: Option<Stroke>,
        even_odd: bool,
    },
    /// `ops` drawn only inside the box.
    Clip {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        ops: Vec<Op>,
    },
}

impl Op {
    /// The op moved by `(dx, dy)`.
    #[must_use]
    pub fn shifted(&self, dx: f64, dy: f64) -> Self {
        let mut op = self.clone();
        match &mut op {
            Self::Text { x, y, .. } | Self::Rect { x, y, .. } | Self::Image { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Self::Path { points, .. } => {
                for p in points {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
            Self::Shape { subpaths, .. } => {
                for p in subpaths.iter_mut().flat_map(|(points, _)| points) {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
            Self::Clip { x, y, ops, .. } => {
                *x += dx;
                *y += dy;
                *ops = ops.iter().map(|o| o.shifted(dx, dy)).collect();
            }
        }
        op
    }

    /// The op and, for a clip, those inside it.
    pub fn flatten(&self) -> Box<dyn Iterator<Item = &Self> + '_> {
        match self {
            Self::Clip { ops, .. } => {
                Box::new(std::iter::once(self).chain(ops.iter().flat_map(Self::flatten)))
            }
            _ => Box::new(std::iter::once(self)),
        }
    }
}

/// How an image's pixels are stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageData {
    /// A JPEG file, as is.
    Jpeg { components: u8 },
    /// Zlib-compressed samples.
    Flate {
        /// `DeviceGray`/`DeviceRGB` (1 or 3), or an indexed palette (RGB
        /// triples).
        color: ImageColor,
        bits: u8,
        /// PNG predictors in the data (the PNG's own `IDAT`).
        png_predictor: bool,
        /// Zlib-compressed alpha samples (8 or 16 bits, no predictor).
        alpha: Option<Vec<u8>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageColor {
    Gray,
    Rgb,
    Indexed(Vec<u8>),
}

/// An image to place on pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: ImageData,
    pub bytes: Vec<u8>,
    /// The `data:` URL it came from (for SVG previews).
    pub source: Option<String>,
}

/// Pages ready to write.
#[derive(Debug, Clone, Default)]
pub struct Document {
    pub title: String,
    /// Page size in points.
    pub width: f64,
    pub height: f64,
    pub pages: Vec<Vec<Op>>,
    pub images: Vec<Image>,
}

fn num(n: f64) -> String {
    let s = format!("{n:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    // Writing to a Vec can't fail.
    let _ = z.write_all(data);
    z.finish().unwrap_or_default()
}

/// A PDF text string for the document information: UTF-16BE with a byte
/// order mark, in hex.
fn info_string(s: &str) -> String {
    s.encode_utf16().fold("<FEFF".to_owned(), |mut out, u| {
        let _ = write!(out, "{u:04X}");
        out
    }) + ">"
}

/// The glyphs the document's text uses.
fn usage(doc: &Document) -> Usage {
    let mut used = Usage::new();
    for op in doc.pages.iter().flatten().flat_map(Op::flatten) {
        if let Op::Text { font, text, .. } = op {
            used.add(*font, text);
        }
    }
    used
}

fn content(page: &[Op], height: f64, used: &Usage) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    write_ops(&mut out, page, height, used);
    out
}

#[allow(clippy::too_many_lines)] // one arm per op
fn write_ops(out: &mut Vec<u8>, page: &[Op], height: f64, used: &Usage) {
    let y = |v: f64| num(height - v);
    for op in page {
        match op {
            Op::Text {
                x,
                y: baseline,
                font,
                size,
                color,
                text,
            } => {
                let position = if font.italic {
                    format!(
                        "1 0 {} 1 {} {} Tm",
                        fonts::ITALIC_SHEAR,
                        num(*x),
                        y(*baseline)
                    )
                } else {
                    format!("{} {} Td", num(*x), y(*baseline))
                };
                let _ = writeln!(
                    out,
                    "BT {} /{} {} Tf {position} {} Tj ET",
                    color.ops("rg"),
                    fonts::resource(*font),
                    num(*size),
                    used.hex(*font, text)
                );
            }
            Op::Rect {
                x,
                y: top,
                w,
                h,
                fill,
                stroke,
            } => {
                let _ = writeln!(
                    out,
                    "q {}{} {} {} {} re {} Q",
                    paint_setup(*fill, *stroke),
                    num(*x),
                    y(*top + *h),
                    num(*w),
                    num(*h),
                    paint_op(*fill, *stroke, true)
                );
            }
            Op::Path {
                points,
                closed,
                fill,
                stroke,
            } => {
                let Some((first, rest)) = points.split_first() else {
                    continue;
                };
                let mut path = format!("{} {} m ", num(first.0), y(first.1));
                for p in rest {
                    let _ = std::fmt::Write::write_fmt(
                        &mut path,
                        format_args!("{} {} l ", num(p.0), y(p.1)),
                    );
                }
                let _ = writeln!(
                    out,
                    "q 1 j 1 J {}{path}{} Q",
                    paint_setup(*fill, *stroke),
                    paint_op(*fill, *stroke, *closed)
                );
            }
            Op::Image {
                index,
                x,
                y: top,
                w,
                h,
            } => {
                let _ = writeln!(
                    out,
                    "q {} 0 0 {} {} {} cm /Im{} Do Q",
                    num(*w),
                    num(*h),
                    num(*x),
                    y(*top + *h),
                    index + 1
                );
            }
            Op::Shape {
                subpaths,
                fill,
                stroke,
                even_odd,
            } => {
                let mut path = String::new();
                for (points, closed) in subpaths {
                    let Some((first, rest)) = points.split_first() else {
                        continue;
                    };
                    let _ = write!(path, "{} {} m ", num(first.0), y(first.1));
                    for p in rest {
                        let _ = write!(path, "{} {} l ", num(p.0), y(p.1));
                    }
                    if *closed {
                        path.push_str("h ");
                    }
                }
                if path.is_empty() {
                    continue;
                }
                let paint = match (fill.is_some(), stroke.is_some(), *even_odd) {
                    (true, true, false) => "B",
                    (true, true, true) => "B*",
                    (true, false, false) => "f",
                    (true, false, true) => "f*",
                    (false, true, _) => "S",
                    (false, false, _) => "n",
                };
                let _ = writeln!(
                    out,
                    "q 1 j 1 J {}{path}{paint} Q",
                    paint_setup(*fill, *stroke)
                );
            }
            Op::Clip {
                x,
                y: top,
                w,
                h,
                ops,
            } => {
                let _ = writeln!(
                    out,
                    "q {} {} {} {} re W n",
                    num(*x),
                    y(*top + *h),
                    num(*w),
                    num(*h)
                );
                write_ops(out, ops, height, used);
                let _ = writeln!(out, "Q");
            }
        }
    }
}

fn paint_setup(fill: Option<Rgb>, stroke: Option<Stroke>) -> String {
    let mut out = String::new();
    if let Some(f) = fill {
        let _ = write!(out, "{} ", f.ops("rg"));
    }
    if let Some(s) = stroke {
        let _ = write!(out, "{} {} w ", s.color.ops("RG"), num(s.width));
    }
    out
}

fn paint_op(fill: Option<Rgb>, stroke: Option<Stroke>, closed: bool) -> &'static str {
    match (fill.is_some() && closed, stroke.is_some(), closed) {
        (true, true, _) => "b",
        (true, false, _) => "f",
        (false, true, true) => "s",
        (false, true, false) => "S",
        (false, false, _) => "n",
    }
}

/// The document as a PDF file.
#[allow(clippy::too_many_lines)] // the file's objects in order
pub fn write(doc: &Document) -> Vec<u8> {
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let mut object = |out: &mut Vec<u8>, body: &[u8]| -> usize {
        offsets.push(out.len());
        let n = offsets.len();
        out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
        n
    };
    let stream = |dict: &str, data: &[u8]| -> Vec<u8> {
        let mut s = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        s.extend_from_slice(data);
        s.extend_from_slice(b"\nendstream");
        s
    };
    // 1 catalog, 2 pages, 3 info; then fonts; then images; then pages.
    let used = usage(doc);
    let embedding = used.embed();
    let font_objects = embedding.objects();
    let pages_at = 4 + font_objects + count_image_objects(doc);
    let kids = (0..doc.pages.len()).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, "{} 0 R ", pages_at + i * 2);
        acc
    });
    object(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    object(
        &mut out,
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            doc.pages.len()
        )
        .as_bytes(),
    );
    object(
        &mut out,
        format!(
            "<< /Title {} /Producer (Huxley) /Creator (Huxley reports) >>",
            info_string(&doc.title)
        )
        .as_bytes(),
    );
    let fonts = embedding.write(|body| object(&mut out, body));
    let mut xobjects = String::new();
    for (i, image) in doc.images.iter().enumerate() {
        let (dict, smask) = match &image.data {
            ImageData::Jpeg { components } => (
                format!(
                    "/ColorSpace /{} /BitsPerComponent 8 /Filter /DCTDecode",
                    match components {
                        1 => "DeviceGray",
                        4 => "DeviceCMYK",
                        _ => "DeviceRGB",
                    }
                ),
                None,
            ),
            ImageData::Flate {
                color,
                bits,
                png_predictor,
                alpha,
            } => {
                let (space, colors) = match color {
                    ImageColor::Gray => ("/DeviceGray".to_owned(), 1),
                    ImageColor::Rgb => ("/DeviceRGB".to_owned(), 3),
                    ImageColor::Indexed(palette) => (
                        format!(
                            "[/Indexed /DeviceRGB {} <{}>]",
                            palette.len() / 3 - 1,
                            palette.iter().fold(String::new(), |mut s, b| {
                                let _ = write!(s, "{b:02x}");
                                s
                            })
                        ),
                        1,
                    ),
                };
                let parms = if *png_predictor {
                    format!(
                        " /DecodeParms << /Predictor 15 /Colors {colors} /BitsPerComponent {bits} /Columns {} >>",
                        image.width
                    )
                } else {
                    String::new()
                };
                (
                    format!(
                        "/ColorSpace {space} /BitsPerComponent {bits} /Filter /FlateDecode{parms}"
                    ),
                    alpha.as_ref().map(|a| (a, *bits)),
                )
            }
        };
        let smask_ref = match smask {
            Some((alpha, bits)) => {
                let n = object(
                    &mut out,
                    &stream(
                        &format!(
                            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent {bits} /Filter /FlateDecode",
                            image.width, image.height
                        ),
                        alpha,
                    ),
                );
                format!(" /SMask {n} 0 R")
            }
            None => String::new(),
        };
        let n = object(
            &mut out,
            &stream(
                &format!(
                    "/Type /XObject /Subtype /Image /Width {} /Height {} {dict}{smask_ref}",
                    image.width, image.height
                ),
                &image.bytes,
            ),
        );
        let _ = write!(xobjects, "/Im{} {n} 0 R ", i + 1);
    }
    for (i, page) in doc.pages.iter().enumerate() {
        object(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] \
                 /Resources << /Font << {fonts}>> /XObject << {xobjects}>> >> /Contents {} 0 R >>",
                num(doc.width),
                num(doc.height),
                pages_at + i * 2 + 1
            )
            .as_bytes(),
        );
        let data = deflate(&content(page, doc.height, &used));
        object(&mut out, &stream("/Filter /FlateDecode", &data));
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
    );
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn count_image_objects(doc: &Document) -> usize {
    doc.images
        .iter()
        .map(|i| match &i.data {
            ImageData::Flate { alpha: Some(_), .. } => 2,
            _ => 1,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use huxley_pdf_fonts::testing::{embedded_subsets, extract};

    use super::*;

    #[test]
    fn writes_pages_and_objects() {
        let doc = Document {
            title: "Invoice (1) – Łódź".into(),
            width: 595.0,
            height: 842.0,
            pages: vec![
                vec![Op::Text {
                    x: 40.0,
                    y: 60.0,
                    font: Font::SANS,
                    size: 12.0,
                    color: Rgb::BLACK,
                    text: "Café".into(),
                }],
                vec![Op::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 10.0,
                    h: 10.0,
                    fill: Rgb::parse("#f00"),
                    stroke: None,
                }],
            ],
            images: Vec::new(),
        };
        let bytes = write(&doc);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Count 2 "));
        // "Invoice (1) – Łódź" in UTF-16.
        assert!(text.contains(
            "/Title <FEFF0049006E0076006F0069006300650020002800310029002020130020014100F30064017A>"
        ));
        assert!(text.trim_end().ends_with("%%EOF"));
        // Only the face the text uses is embedded.
        assert_eq!(text.matches("/Subtype /Type0").count(), 1);
        let page = String::from_utf8(content(&doc.pages[0], 842.0, &usage(&doc))).unwrap();
        // .notdef is CID 0; C, a, f, é are 1–4.
        assert!(
            page.contains("/F1 12 Tf 40 782 Td <0001000200030004> Tj"),
            "{page}"
        );
        assert_eq!(Rgb::parse("#ff0000"), Some(Rgb(1.0, 0.0, 0.0)));
        assert_eq!(Rgb::parse("red"), None);
    }

    #[test]
    fn non_latin_text_embeds_subsets_and_round_trips() {
        let polish = "Zażółć gęślą jaźń — Łódź, Kraków";
        let greek = "Τιμολόγιο αριθμός 42: Αθήνα";
        let cyrillic = "Счёт-фактура № 7, Київ, Ђурђевдан";
        let markup = format!(
            "<p>{polish}</p><p bold=\"true\">{greek}</p><p italic=\"true\">{cyrillic}</p>\
             <p font=\"mono\">SKU-Ж42 ✓</p>"
        );
        let out =
            crate::render_markup(&markup, crate::layout::PageSetup::A4, "Faktura Łódź").unwrap();
        // To look at it: HUXLEY_REPORT_SAMPLES=<dir> cargo test -p huxley-reports
        if let Ok(dir) = std::env::var("HUXLEY_REPORT_SAMPLES") {
            std::fs::write(format!("{dir}/unicode.pdf"), &out.pdf).unwrap();
        }
        let (lines, objects) = extract(&out.pdf);
        let all = lines.join("\n");
        for want in polish
            .split(' ')
            .chain(greek.split(' '))
            .chain(cyrillic.split(' '))
            .chain(["SKU-Ж42"])
        {
            assert!(all.contains(want), "{want} not in {all}");
        }
        assert!(!all.contains('?'), "{all}");
        // The check mark isn't in Noto Sans Mono: it prints as .notdef and
        // copies as the replacement character.
        assert!(all.contains('\u{fffd}'), "{all}");

        // Three faces (sans, sans bold, mono) — italic is the slanted sans.
        let (files, names) = embedded_subsets(&objects);
        assert_eq!(files.len(), 3);
        assert_eq!(names.len(), 3);
        for file in files {
            // Subsets: a few dozen glyphs of the bundled ~2,600.
            let glyphs = fonts::number_of_glyphs(file).unwrap();
            assert!(glyphs < 80, "{glyphs}");
            assert!(file.len() < 30_000, "{}", file.len());
        }
        // Italic text is slanted with the text matrix.
        assert!(
            objects
                .values()
                .any(|(_, data)| { String::from_utf8_lossy(data).contains(" Tf 1 0 0.2126 1 ") })
        );
        assert!(!String::from_utf8_lossy(&out.pdf).contains("WinAnsiEncoding"));
        assert!(out.pdf.len() < 80_000, "{}", out.pdf.len());
    }
}
