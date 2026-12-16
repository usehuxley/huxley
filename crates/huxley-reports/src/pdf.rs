//! Writing laid-out pages as a PDF 1.4 file: the standard fonts, text,
//! lines, filled and stroked shapes, and images (JPEG as is, others as
//! `FlateDecode` with an optional alpha mask). Content streams are
//! compressed. Coordinates given here are from the page's top left, in
//! points; the writer turns them into the PDF's bottom-left ones.

use std::fmt::Write as _;
use std::io::Write as _;

use crate::fonts::{self, Font};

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
        }
        op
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

/// A PDF text string for the document information (Latin-1 escaped).
fn info_string(s: &str) -> String {
    let bytes = fonts::pdf_string(s);
    bytes
        .iter()
        .map(|b| {
            if b.is_ascii() && !b.is_ascii_control() {
                char::from(*b).to_string()
            } else {
                format!("\\{b:03o}")
            }
        })
        .collect()
}

fn content(page: &[Op], height: f64) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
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
                let _ = write!(
                    out,
                    "BT {} /F{} {} Tf {} {} Td (",
                    color.ops("rg"),
                    font.number(),
                    num(*size),
                    num(*x),
                    y(*baseline)
                );
                out.extend_from_slice(&fonts::pdf_string(text));
                out.extend_from_slice(b") Tj ET\n");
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
        }
    }
    out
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
    // 1 catalog, 2 pages, 3 info, 4–11 fonts; then images; then pages.
    let pages_at = 4 + Font::ALL.len() + count_image_objects(doc);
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
            "<< /Title ({}) /Producer (Huxley) /Creator (Huxley reports) >>",
            info_string(&doc.title)
        )
        .as_bytes(),
    );
    let mut fonts = String::new();
    for (name, font) in Font::ALL {
        let n = object(
            &mut out,
            format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>"
            )
            .as_bytes(),
        );
        let _ = write!(fonts, "/F{} {n} 0 R ", font.number());
    }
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
        let data = deflate(&content(page, doc.height));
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
    use super::*;

    #[test]
    fn writes_pages_and_objects() {
        let doc = Document {
            title: "Invoice (1)".into(),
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
        assert!(text.contains("/Title (Invoice \\(1\\))"));
        assert!(text.trim_end().ends_with("%%EOF"));
        let page = content(&doc.pages[0], 842.0);
        assert!(page.windows(5).any(|w| w == b"Caf\xe9)"), "Latin-1 text");
        assert_eq!(Rgb::parse("#ff0000"), Some(Rgb(1.0, 0.0, 0.0)));
        assert_eq!(Rgb::parse("red"), None);
    }
}
