//! Writing laid-out pages as a PDF 1.4 file: text, lines, filled and
//! stroked shapes, and images (JPEG as is, others as `FlateDecode` with an
//! optional alpha mask). Text is in the bundled fonts ([`crate::fonts`]),
//! each embedded as a `CIDFontType2` subset of the glyphs the document uses
//! (`Identity-H`, with a `ToUnicode` map so the text copies and searches).
//! Content streams are compressed. Coordinates given here are from the
//! page's top left, in points; the writer turns them into the PDF's
//! bottom-left ones.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;

use subsetter::GlyphRemapper;

use crate::fonts::{self, Face, Font};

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

/// A PDF text string for the document information: UTF-16BE with a byte
/// order mark, in hex.
fn info_string(s: &str) -> String {
    s.encode_utf16().fold("<FEFF".to_owned(), |mut out, u| {
        let _ = write!(out, "{u:04X}");
        out
    }) + ">"
}

/// The glyphs a document uses from one face, renumbered for its subset
/// (the new glyph numbers are the CIDs text is written in).
#[derive(Debug, Default)]
struct Used {
    glyphs: GlyphRemapper,
    /// Each CID's character, for the `ToUnicode` map.
    unicode: BTreeMap<u16, char>,
}

impl Used {
    fn add(&mut self, face: &Face, c: char) {
        let glyph = face.glyph(c);
        let cid = self.glyphs.remap(glyph);
        if glyph == 0 {
            // Characters the font lacks copy as the replacement character.
            self.unicode.insert(cid, '\u{fffd}');
        } else if c == ' ' || !self.unicode.contains_key(&cid) {
            // Spaces of other widths may share the space's glyph.
            self.unicode.insert(cid, c);
        }
    }
}

/// The glyphs each face's text uses, by [`Font::face_index`].
type Usage = [Used; 4];

fn usage(doc: &Document) -> Usage {
    let mut used = Usage::default();
    for op in doc.pages.iter().flatten() {
        if let Op::Text { font, text, .. } = op {
            let face = font.face();
            let u = &mut used[font.face_index()];
            for c in text.chars() {
                u.add(face, c);
            }
        }
    }
    used
}

/// `text` as a hex string of its CIDs.
fn cids(font: Font, used: &Usage, text: &str) -> String {
    let face = font.face();
    let glyphs = &used[font.face_index()].glyphs;
    text.chars().fold("<".to_owned(), |mut out, c| {
        let _ = write!(out, "{:04X}", glyphs.get(face.glyph(c)).unwrap_or(0));
        out
    }) + ">"
}

fn content(page: &[Op], height: f64, used: &Usage) -> Vec<u8> {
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
                    "BT {} /F{} {} Tf {position} {} Tj ET",
                    color.ops("rg"),
                    font.face_index() + 1,
                    num(*size),
                    cids(*font, used, text)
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
    // 1 catalog, 2 pages, 3 info; then fonts; then images; then pages.
    let used = usage(doc);
    let embedded: Vec<Embedded> = used
        .iter()
        .enumerate()
        .filter(|(_, u)| !u.unicode.is_empty())
        .map(|(i, u)| Embedded::new(i, &fonts::faces()[i], u))
        .collect();
    let font_objects: usize = embedded.iter().map(Embedded::objects).sum();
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
    let mut fonts = String::new();
    for font in &embedded {
        let file = object(
            &mut out,
            &stream(
                &format!("/Filter /FlateDecode /Length1 {}", font.file_length),
                &font.file,
            ),
        );
        let [x0, y0, x1, y1] = font.face.bbox();
        let (ascent, descent) = font.face.ascent_descent();
        let descriptor = object(
            &mut out,
            format!(
                "<< /Type /FontDescriptor /FontName /{} /Flags {} /FontBBox [{} {} {} {}] \
                 /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight {} /StemV {} /FontFile2 {file} 0 R >>",
                font.base_name,
                // Nonsymbolic, and fixed-pitch for the mono face.
                if font.face.is_monospaced() { 33 } else { 32 },
                num(x0),
                num(y0),
                num(x1),
                num(y1),
                num(ascent),
                num(descent),
                num(font.face.cap_height()),
                // Bold faces (odd indexes) have heavier stems.
                if font.index % 2 == 1 { 140 } else { 80 },
            )
            .as_bytes(),
        );
        let to_unicode = object(
            &mut out,
            &stream("/Filter /FlateDecode", &deflate(&font.to_unicode)),
        );
        let cid_to_gid = match &font.cid_to_gid {
            Some(map) => {
                let n = object(&mut out, &stream("/Filter /FlateDecode", &deflate(map)));
                format!("{n} 0 R")
            }
            None => "/Identity".to_owned(),
        };
        let cid_font = object(
            &mut out,
            format!(
                "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{} \
                 /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
                 /FontDescriptor {descriptor} 0 R /DW 1000 /W [0 [{}]] /CIDToGIDMap {cid_to_gid} >>",
                font.base_name, font.widths
            )
            .as_bytes(),
        );
        let n = object(
            &mut out,
            format!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /{} /Encoding /Identity-H \
                 /DescendantFonts [{cid_font} 0 R] /ToUnicode {to_unicode} 0 R >>",
                font.base_name
            )
            .as_bytes(),
        );
        let _ = write!(fonts, "/F{} {n} 0 R ", font.index + 1);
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

/// A face ready to embed: its subset file, widths and `ToUnicode` map.
struct Embedded {
    index: usize,
    face: &'static Face,
    /// `ABCDEF+Name`: a subset's tag (from its glyphs) and the font's name.
    base_name: String,
    /// The font file, compressed, and its length before.
    file: Vec<u8>,
    file_length: usize,
    /// When subsetting failed and the whole font is embedded: each CID's
    /// glyph number, as 2-byte big-endian values.
    cid_to_gid: Option<Vec<u8>>,
    /// The `/W` array's widths, CID 0 onwards.
    widths: String,
    to_unicode: Vec<u8>,
}

impl Embedded {
    fn new(index: usize, face: &'static Face, used: &Used) -> Self {
        let glyphs: Vec<u16> = used.glyphs.remapped_gids().collect();
        let (file, cid_to_gid) = match subsetter::subset(face.data, 0, &used.glyphs) {
            Ok(file) => (file, None),
            Err(_) => (
                face.data.to_vec(),
                Some(glyphs.iter().flat_map(|g| g.to_be_bytes()).collect()),
            ),
        };
        let widths = glyphs
            .iter()
            .map(|g| num(face.advance(*g).round()))
            .collect::<Vec<_>>()
            .join(" ");
        // The subset tag: six capitals from a hash of the glyphs.
        let mut hash: u32 = 0x811c_9dc5;
        for g in &glyphs {
            for b in g.to_be_bytes() {
                hash = (hash ^ u32::from(b)).wrapping_mul(0x0100_0193);
            }
        }
        let tag: String = (0..6)
            .map(|i| char::from(b'A' + u8::try_from((hash >> (i * 5)) % 26).unwrap_or(0)))
            .collect();
        let base_name = if cid_to_gid.is_some() {
            face.name.to_owned()
        } else {
            format!("{tag}+{}", face.name)
        };
        Self {
            index,
            face,
            base_name,
            file_length: file.len(),
            file: deflate(&file),
            cid_to_gid,
            widths,
            to_unicode: to_unicode(&used.unicode),
        }
    }

    /// How many PDF objects it takes.
    fn objects(&self) -> usize {
        5 + usize::from(self.cid_to_gid.is_some())
    }
}

/// A `ToUnicode` `CMap` from CIDs to their characters.
fn to_unicode(map: &BTreeMap<u16, char>) -> Vec<u8> {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &char)> = map.iter().collect();
    // At most 100 entries a section.
    for chunk in entries.chunks(100) {
        let _ = writeln!(out, "{} beginbfchar", chunk.len());
        for (cid, c) in chunk {
            let utf16 = c
                .encode_utf16(&mut [0; 2])
                .iter()
                .fold(String::new(), |mut s, u| {
                    let _ = write!(s, "{u:04X}");
                    s
                });
            let _ = writeln!(out, "<{cid:04X}> <{utf16}>");
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out.into_bytes()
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
    use std::collections::HashMap;
    use std::io::Read as _;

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

    /// A file's objects: number → (dictionary, decompressed stream).
    type Objects = HashMap<usize, (String, Vec<u8>)>;

    /// The file's objects, through its cross-reference table: number →
    /// (dictionary, decompressed stream).
    fn objects(pdf: &[u8]) -> Objects {
        let tail = String::from_utf8_lossy(&pdf[pdf.len() - 40..]).into_owned();
        let xref: usize = tail
            .split("startxref\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let table = String::from_utf8_lossy(&pdf[xref..]).into_owned();
        let mut lines = table.lines().skip(1);
        let count: usize = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        lines.next(); // the free entry
        let mut out = HashMap::new();
        for n in 1..count {
            let offset: usize = lines.next().unwrap()[..10].parse().unwrap();
            let body = &pdf[offset..];
            let body = &body[body.iter().position(|b| *b == b'\n').unwrap() + 1..];
            let dict_end = body.iter().position(|b| *b == b'\n').unwrap();
            let dict = String::from_utf8_lossy(&body[..dict_end]).into_owned();
            let rest = &body[dict_end + 1..];
            let data = if rest.starts_with(b"stream\n") {
                let len: usize = dict
                    .split("/Length ")
                    .nth(1)
                    .unwrap()
                    .split(' ')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                let data = &rest[7..7 + len];
                if dict.contains("/FlateDecode") && !dict.contains("/Subtype /Image") {
                    let mut out = Vec::new();
                    flate2::read::ZlibDecoder::new(data)
                        .read_to_end(&mut out)
                        .unwrap();
                    out
                } else {
                    data.to_vec()
                }
            } else {
                Vec::new()
            };
            out.insert(n, (dict, data));
        }
        out
    }

    fn reference(dict: &str, key: &str) -> usize {
        dict.split(&format!("{key} "))
            .nth(1)
            .and_then(|r| r.split(' ').next())
            .unwrap_or_else(|| panic!("no {key} in {dict}"))
            .parse()
            .unwrap()
    }

    fn hex_units(hex: &str) -> Vec<u16> {
        (0..hex.len() / 4)
            .map(|i| u16::from_str_radix(&hex[i * 4..i * 4 + 4], 16).unwrap())
            .collect()
    }

    /// The `ToUnicode` `CMap`'s CID → text.
    fn cmap(data: &[u8]) -> HashMap<u16, String> {
        let text = String::from_utf8(data.to_vec()).unwrap();
        let mut map = HashMap::new();
        for section in text.split("beginbfchar").skip(1) {
            let section = section.split("endbfchar").next().unwrap();
            for line in section.lines().filter(|l| l.starts_with('<')) {
                let mut parts = line.split(['<', '>', ' ']).filter(|p| !p.is_empty());
                let cid = u16::from_str_radix(parts.next().unwrap(), 16).unwrap();
                let units = hex_units(parts.next().unwrap());
                map.insert(cid, String::from_utf16(&units).unwrap());
            }
        }
        map
    }

    /// The text of every page, as a PDF reader extracts it: each shown
    /// string's CIDs through its font's `ToUnicode` map, one line per
    /// string.
    fn extract(pdf: &[u8]) -> (Vec<String>, Objects) {
        let objects = objects(pdf);
        let pages = &objects[&2].0;
        let kids: Vec<usize> = pages
            .split("/Kids [")
            .nth(1)
            .unwrap()
            .split(" 0 R")
            .filter_map(|k| k.trim().parse().ok())
            .collect();
        let mut out = Vec::new();
        for kid in kids {
            let page = &objects[&kid].0;
            let fonts = page
                .split("/Font << ")
                .nth(1)
                .unwrap()
                .split(">>")
                .next()
                .unwrap();
            let mut maps = HashMap::new();
            let mut words = fonts.split_whitespace();
            while let Some(name) = words.next() {
                let n: usize = words.next().unwrap().parse().unwrap();
                words.next(); // 0
                words.next(); // R
                let type0 = &objects[&n].0;
                assert!(type0.contains("/Encoding /Identity-H"), "{type0}");
                maps.insert(
                    name.to_owned(),
                    cmap(&objects[&reference(type0, "/ToUnicode")].1),
                );
            }
            let content =
                String::from_utf8(objects[&reference(page, "/Contents")].1.clone()).unwrap();
            for line in content.lines().filter(|l| l.starts_with("BT ")) {
                let font = line
                    .split(" Tf")
                    .next()
                    .unwrap()
                    .rsplit(' ')
                    .nth(1)
                    .unwrap();
                let hex = line.split('<').nth(1).unwrap().split('>').next().unwrap();
                let map = &maps[font];
                out.push(hex_units(hex).iter().map(|cid| map[cid].as_str()).collect());
            }
        }
        (out, objects)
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
        let files: Vec<&(String, Vec<u8>)> = objects
            .values()
            .filter(|(d, _)| d.contains("/Length1 "))
            .collect();
        assert_eq!(files.len(), 3);
        for (_, file) in files {
            let face = ttf_parser::Face::parse(file, 0).unwrap();
            // Subsets: a few dozen glyphs of the bundled ~2,600.
            assert!(face.number_of_glyphs() < 80, "{}", face.number_of_glyphs());
            assert!(file.len() < 30_000, "{}", file.len());
        }
        let descriptors: Vec<&String> = objects
            .values()
            .map(|(d, _)| d)
            .filter(|d| d.contains("/FontDescriptor") && d.contains("/FontName"))
            .collect();
        assert_eq!(descriptors.len(), 3);
        for d in descriptors {
            let name = d
                .split("/FontName /")
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap();
            let (tag, base) = name.split_once('+').unwrap();
            assert!(
                tag.len() == 6 && tag.chars().all(|c| c.is_ascii_uppercase()),
                "{name}"
            );
            assert!(base.starts_with("NotoSans"), "{name}");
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
