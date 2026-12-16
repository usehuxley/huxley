//! Asset tag labels as a PDF (sc-136): sheets of labels for an office
//! printer (Avery and the like, with a start position for a part-used
//! sheet) or one label a page, sized for a thermal label printer (Dymo,
//! Brother, Zebra). Each label has a QR code (the asset's page), a Code 128
//! barcode (its tag) or no code, an optional logo, the tag and the fields
//! asked for. Codes are drawn as PDF vectors, so they stay sharp at any
//! printer resolution; text is in the bundled Noto Sans, embedded as a
//! subset (`huxley-pdf-fonts`), so names in Polish, Greek or Cyrillic print
//! as written.

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};

use base64::Engine as _;
use huxley_pdf_fonts::{self as fonts, Font, Usage};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Points (1/72 in) in a millimetre.
const MM: f64 = 72.0 / 25.4;
/// Points in an inch.
const IN: f64 = 72.0;
const LETTER: (f64, f64) = (8.5 * IN, 11.0 * IN);
const A4: (f64, f64) = (210.0 * MM, 297.0 * MM);

/// The most labels in one PDF.
pub const MAX_LABELS: usize = 1000;

/// A sheet of labels, or one label a page for a label printer.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AssetLabelFormat)]
pub struct LabelFormat {
    pub key: &'static str,
    pub name: &'static str,
    /// `sheet` (an office printer) or `roll` (a label printer).
    pub kind: &'static str,
    /// The page, in points.
    pub page_width: f64,
    pub page_height: f64,
    pub columns: u32,
    pub rows: u32,
    /// A label, in points.
    pub label_width: f64,
    pub label_height: f64,
    /// From the page's left and top edges to the first label.
    pub left: f64,
    pub top: f64,
    /// From one label's left (top) edge to the next one's.
    pub pitch_x: f64,
    pub pitch_y: f64,
}

#[allow(clippy::too_many_arguments)]
const fn sheet(
    key: &'static str,
    name: &'static str,
    page: (f64, f64),
    (columns, rows): (u32, u32),
    (label_width, label_height): (f64, f64),
    (left, top): (f64, f64),
    (pitch_x, pitch_y): (f64, f64),
) -> LabelFormat {
    LabelFormat {
        key,
        name,
        kind: "sheet",
        page_width: page.0,
        page_height: page.1,
        columns,
        rows,
        label_width,
        label_height,
        left,
        top,
        pitch_x,
        pitch_y,
    }
}

const fn roll(key: &'static str, name: &'static str, width: f64, height: f64) -> LabelFormat {
    LabelFormat {
        key,
        name,
        kind: "roll",
        page_width: width,
        page_height: height,
        columns: 1,
        rows: 1,
        label_width: width,
        label_height: height,
        left: 0.0,
        top: 0.0,
        pitch_x: width,
        pitch_y: height,
    }
}

/// The built-in formats.
pub const FORMATS: &[LabelFormat] = &[
    sheet(
        "avery-5160",
        "Avery 5160 (Letter, 30 a sheet, 2.625 × 1 in)",
        LETTER,
        (3, 10),
        (2.625 * IN, 1.0 * IN),
        (0.1875 * IN, 0.5 * IN),
        (2.75 * IN, 1.0 * IN),
    ),
    sheet(
        "avery-5163",
        "Avery 5163 (Letter, 10 a sheet, 4 × 2 in)",
        LETTER,
        (2, 5),
        (4.0 * IN, 2.0 * IN),
        (0.156_25 * IN, 0.5 * IN),
        (4.1875 * IN, 2.0 * IN),
    ),
    sheet(
        "avery-l7160",
        "Avery L7160 (A4, 21 a sheet, 63.5 × 38.1 mm)",
        A4,
        (3, 7),
        (63.5 * MM, 38.1 * MM),
        (7.25 * MM, 15.15 * MM),
        (66.04 * MM, 38.1 * MM),
    ),
    sheet(
        "avery-l7163",
        "Avery L7163 (A4, 14 a sheet, 99.1 × 38.1 mm)",
        A4,
        (2, 7),
        (99.1 * MM, 38.1 * MM),
        (4.65 * MM, 15.15 * MM),
        (101.6 * MM, 38.1 * MM),
    ),
    sheet(
        "avery-l7651",
        "Avery L7651 (A4, 65 a sheet, 38.1 × 21.2 mm)",
        A4,
        (5, 13),
        (38.1 * MM, 21.2 * MM),
        (4.75 * MM, 10.7 * MM),
        (40.64 * MM, 21.2 * MM),
    ),
    roll(
        "dymo-30252",
        "Dymo 30252 (89 × 28 mm, 3.5 × 1.125 in)",
        3.5 * IN,
        1.125 * IN,
    ),
    roll(
        "dymo-30334",
        "Dymo 30334 (57 × 32 mm, 2.25 × 1.25 in)",
        2.25 * IN,
        1.25 * IN,
    ),
    roll(
        "brother-dk1201",
        "Brother DK-1201 (90 × 29 mm)",
        90.0 * MM,
        29.0 * MM,
    ),
    roll(
        "brother-dk22205",
        "Brother DK-22205 (62 mm tape, 62 × 29 mm)",
        62.0 * MM,
        29.0 * MM,
    ),
    roll("zebra-2x1", "Zebra 2 × 1 in", 2.0 * IN, 1.0 * IN),
    roll(
        "zebra-2.25x1.25",
        "Zebra 2.25 × 1.25 in",
        2.25 * IN,
        1.25 * IN,
    ),
];

/// A built-in format by its key.
#[must_use]
pub fn format(key: &str) -> Option<&'static LabelFormat> {
    FORMATS.iter().find(|f| f.key == key)
}

/// A rectangle in PDF points, from its bottom-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    /// Whether `other` lies within this one (to a hundredth of a point).
    #[must_use]
    pub fn contains(&self, other: &Self) -> bool {
        const E: f64 = 0.01;
        other.x >= self.x - E
            && other.y >= self.y - E
            && other.x + other.w <= self.x + self.w + E
            && other.y + other.h <= self.y + self.h + E
    }
}

/// Where a label goes: its page (from 0) and its rectangle there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub page: usize,
    pub rect: Rect,
}

impl LabelFormat {
    /// Labels on a page.
    #[must_use]
    pub fn per_page(&self) -> usize {
        (self.columns * self.rows) as usize
    }

    /// Where `count` labels go, starting at position `start` (1 is the top
    /// left; across, then down) of the first page, for a part-used sheet.
    #[must_use]
    pub fn placements(&self, count: usize, start: usize) -> Vec<Placement> {
        let per_page = self.per_page().max(1);
        let skip = start.clamp(1, per_page) - 1;
        (0..count)
            .map(|i| {
                let slot = skip + i;
                let pos = slot % per_page;
                #[allow(clippy::cast_precision_loss)]
                let (col, row) = (
                    (pos % self.columns as usize) as f64,
                    (pos / self.columns as usize) as f64,
                );
                let top = self.top + row * self.pitch_y;
                Placement {
                    page: slot / per_page,
                    rect: Rect {
                        x: self.left + col * self.pitch_x,
                        y: self.page_height - top - self.label_height,
                        w: self.label_width,
                        h: self.label_height,
                    },
                }
            })
            .collect()
    }
}

/// Which code a label carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AssetLabelCode)]
pub enum CodeKind {
    /// A QR code of the asset's page.
    Qr,
    /// A Code 128 barcode of its tag.
    Code128,
    None,
}

/// One label's content.
#[derive(Debug, Clone, Default)]
pub struct Label {
    /// The asset tag (empty: none).
    pub tag: String,
    /// The other lines, in order (name, client, serial…).
    pub lines: Vec<String>,
    /// What the QR code holds: the asset's page.
    pub link: String,
    /// Which logo (an index into the logos given), if any.
    pub logo: Option<usize>,
}

/// A line of text: font (sans, the tag bold), size, where its baseline
/// starts, and the text, cut to fit.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub font: Font,
    pub size: f64,
    pub x: f64,
    pub y: f64,
    pub text: String,
}

/// A label's parts, inside its rectangle.
#[derive(Debug, Clone, Default)]
pub struct Arranged {
    pub code: Option<Rect>,
    pub logo: Option<Rect>,
    pub text: Vec<TextLine>,
}

const REGULAR: Font = Font::SANS;
const BOLD: Font = Font::SANS.bold(true);

/// The smallest text worth printing, in points.
const MIN_TEXT: f64 = 4.5;

/// Lays out a label's code, logo and text inside `rect`.
#[must_use]
pub fn arrange(
    rect: Rect,
    code: CodeKind,
    has_logo: bool,
    tag: &str,
    lines: &[String],
) -> Arranged {
    let pad = (rect.w.min(rect.h) * 0.07).clamp(2.5, 8.0);
    let inner = Rect {
        x: rect.x + pad,
        y: rect.y + pad,
        w: rect.w - 2.0 * pad,
        h: rect.h - 2.0 * pad,
    };
    let gap = pad * 0.8;
    let mut out = Arranged::default();
    let mut area = inner;
    match code {
        CodeKind::Qr => {
            let side = inner.h.min(inner.w * 0.45);
            let qr = Rect {
                x: inner.x,
                y: inner.y + (inner.h - side) / 2.0,
                w: side,
                h: side,
            };
            out.code = Some(qr);
            area = Rect {
                x: inner.x + side + gap,
                y: inner.y,
                w: (inner.w - side - gap).max(0.0),
                h: inner.h,
            };
        }
        CodeKind::Code128 if !tag.is_empty() => {
            let bars = inner.h * 0.42;
            out.code = Some(Rect {
                x: inner.x,
                y: inner.y,
                w: inner.w,
                h: bars,
            });
            area = Rect {
                x: inner.x,
                y: inner.y + bars + gap * 0.6,
                w: inner.w,
                h: (inner.h - bars - gap * 0.6).max(0.0),
            };
        }
        _ => {}
    }
    if has_logo {
        let h = (area.h * 0.3).min(36.0);
        out.logo = Some(Rect {
            x: area.x,
            y: area.y + area.h - h,
            w: area.w,
            h,
        });
        area.h = (area.h - h - gap * 0.5).max(0.0);
    }
    // The tag in bold, a quarter bigger than the other lines; drop lines
    // from the end until the text is big enough to read.
    let mut texts: Vec<(Font, &str)> = Vec::new();
    if !tag.is_empty() {
        texts.push((BOLD, tag));
    }
    texts.extend(
        lines
            .iter()
            .filter(|l| !l.is_empty())
            .map(|l| (REGULAR, l.as_str())),
    );
    while !texts.is_empty() {
        #[allow(clippy::cast_precision_loss)]
        let units = texts
            .iter()
            .map(|(font, _)| if font.bold { 1.25 } else { 1.0 })
            .sum::<f64>()
            * 1.2;
        let base = (area.h / units).min(10.0);
        if base >= MIN_TEXT || texts.len() == 1 {
            if base < MIN_TEXT * 0.8 {
                texts.clear();
                break;
            }
            let mut y = area.y + area.h;
            for (font, s) in &texts {
                let slot = if font.bold { base * 1.25 } else { base };
                y -= slot * 1.2;
                // The tag shrinks to fit rather than being cut.
                let size = if font.bold {
                    slot.min(area.w * 0.99 / fonts::width(BOLD, 1.0, s).max(0.01))
                        .max(MIN_TEXT * 0.8)
                } else {
                    slot
                };
                out.text.push(TextLine {
                    font: *font,
                    size,
                    x: area.x,
                    // The baseline, above the descenders.
                    y: y + size * 0.22,
                    text: fonts::fit(*font, size, area.w, s),
                });
            }
            break;
        }
        texts.pop();
    }
    out
}

// ---- Code 128 ----

/// Bar and space widths (in modules) of each Code 128 symbol, 0 to 106
/// (103-105 start A/B/C, 106 stop).
const CODE128: [&str; 107] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212",
    "221213", "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221",
    "223211", "221132", "221231", "213212", "223112", "312131", "311222", "321122", "321221",
    "312212", "322112", "322211", "212123", "212321", "232121", "111323", "131123", "131321",
    "112313", "132113", "132311", "211313", "231113", "231311", "112133", "112331", "132131",
    "113123", "113321", "133121", "313121", "211331", "231131", "213113", "213311", "213131",
    "311123", "311321", "331121", "312113", "312311", "332111", "314111", "221411", "431111",
    "111224", "111422", "121124", "121421", "141122", "141221", "112214", "112412", "122114",
    "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111", "111242",
    "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211", "212141",
    "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311",
    "113141", "114131", "311141", "411131", "211412", "211214", "211232", "2331112",
];

/// The symbols for `text` in code set B (printable ASCII; anything else
/// becomes `?`), with the start, check and stop symbols.
#[must_use]
pub fn code128_symbols(text: &str) -> Vec<usize> {
    let mut symbols = vec![104];
    for c in text.chars() {
        let b = if (' '..='~').contains(&c) {
            c as usize
        } else {
            '?' as usize
        };
        symbols.push(b - 32);
    }
    let check = symbols
        .iter()
        .enumerate()
        .map(|(i, s)| if i == 0 { *s } else { s * i })
        .sum::<usize>()
        % 103;
    symbols.push(check);
    symbols.push(106);
    symbols
}

/// The bars for `text`, as (start, width) in modules, and the total width
/// in modules (without quiet zones).
#[must_use]
pub fn code128_bars(text: &str) -> (Vec<(u32, u32)>, u32) {
    let mut bars = Vec::new();
    let mut at = 0;
    for s in code128_symbols(text) {
        for (i, w) in CODE128[s].bytes().enumerate() {
            let w = u32::from(w - b'0');
            if i % 2 == 0 {
                bars.push((at, w));
            }
            at += w;
        }
    }
    (bars, at)
}

// ---- Logos ----

/// A logo ready for the PDF: an image `XObject`'s dictionary entries and
/// data, and its soft mask (transparency), if any.
#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    dict: String,
    data: Vec<u8>,
    smask: Option<Vec<u8>>,
}

/// A logo from a `data:` URL (the branding logo setting). PNG and JPEG
/// only; `None` for anything else (WebP, SVG) or a file it can't read.
#[must_use]
pub fn decode_logo(data_url: &str) -> Option<Image> {
    let (meta, b64) = data_url.strip_prefix("data:")?.split_once(',')?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    match meta {
        "image/png;base64" => png(&bytes),
        "image/jpeg;base64" => jpeg(bytes),
        _ => None,
    }
}

fn jpeg(bytes: Vec<u8>) -> Option<Image> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut i = 2;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xff {
            return None;
        }
        let marker = bytes[i + 1];
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let height = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            let width = u32::from(u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]));
            let space = match bytes[i + 9] {
                1 => "/DeviceGray",
                3 => "/DeviceRGB",
                _ => return None,
            };
            if width == 0 || height == 0 {
                return None;
            }
            return Some(Image {
                width,
                height,
                dict: format!(
                    "/Width {width} /Height {height} /ColorSpace {space} /BitsPerComponent 8 /Filter /DCTDecode"
                ),
                data: bytes,
                smask: None,
            });
        }
        i += 2 + len;
    }
    None
}

fn deflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(data).ok()?;
    z.finish().ok()
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Undoes PNG's per-row filters (8-bit samples, `bpp` bytes a pixel).
fn unfilter(raw: &[u8], width: usize, height: usize, bpp: usize) -> Option<Vec<u8>> {
    let stride = width * bpp;
    if raw.len() < height * (stride + 1) {
        return None;
    }
    let mut out = vec![0u8; height * stride];
    for y in 0..height {
        let filter = raw[y * (stride + 1)];
        let src = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for x in 0..stride {
            let a = if x >= bpp {
                out[y * stride + x - bpp]
            } else {
                0
            };
            let b = if y > 0 { out[(y - 1) * stride + x] } else { 0 };
            let c = if x >= bpp && y > 0 {
                out[(y - 1) * stride + x - bpp]
            } else {
                0
            };
            let v = match filter {
                0 => src[x],
                1 => src[x].wrapping_add(a),
                2 => src[x].wrapping_add(b),
                3 => src[x].wrapping_add(a.midpoint(b)),
                4 => src[x].wrapping_add(paeth(a, b, c)),
                _ => return None,
            };
            out[y * stride + x] = v;
        }
    }
    Some(out)
}

fn png(bytes: &[u8]) -> Option<Image> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let mut rest = bytes.strip_prefix(SIG)?;
    let (mut width, mut height, mut depth, mut color, mut interlace) = (0u32, 0u32, 0u8, 0u8, 0u8);
    let mut palette: Vec<u8> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    while rest.len() >= 12 {
        let len = usize::try_from(u32::from_be_bytes(rest[..4].try_into().ok()?)).ok()?;
        let kind = &rest[4..8];
        let data = rest.get(8..8 + len)?;
        match kind {
            b"IHDR" if len >= 13 => {
                width = u32::from_be_bytes(data[..4].try_into().ok()?);
                height = u32::from_be_bytes(data[4..8].try_into().ok()?);
                depth = data[8];
                color = data[9];
                interlace = data[12];
            }
            b"PLTE" => palette = data.to_vec(),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        rest = rest.get(12 + len..)?;
    }
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || interlace != 0
        || idat.is_empty()
    {
        return None;
    }
    let colors = match color {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    match color {
        // No transparency: the compressed rows as they are, with PNG's
        // predictors, which PDF understands.
        0 | 2 | 3 => {
            let space = match color {
                0 => "/DeviceGray".to_owned(),
                2 => "/DeviceRGB".to_owned(),
                _ => {
                    if palette.is_empty() || !palette.len().is_multiple_of(3) {
                        return None;
                    }
                    let hex = palette.iter().fold(String::new(), |mut acc, b| {
                        let _ = write!(acc, "{b:02x}");
                        acc
                    });
                    format!("[/Indexed /DeviceRGB {} <{hex}>]", palette.len() / 3 - 1)
                }
            };
            Some(Image {
                width,
                height,
                dict: format!(
                    "/Width {width} /Height {height} /ColorSpace {space} /BitsPerComponent {depth} \
                     /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors {colors} \
                     /BitsPerComponent {depth} /Columns {width} >>"
                ),
                data: idat,
                smask: None,
            })
        }
        // With an alpha channel: split it off into a soft mask.
        _ => {
            if depth != 8 {
                return None;
            }
            let mut raw = Vec::new();
            flate2::read::ZlibDecoder::new(idat.as_slice())
                .take(64 * 1024 * 1024)
                .read_to_end(&mut raw)
                .ok()?;
            let pixels = unfilter(&raw, width as usize, height as usize, colors)?;
            let mut rgb = Vec::with_capacity(pixels.len());
            let mut alpha = Vec::with_capacity(pixels.len() / colors);
            for px in pixels.chunks_exact(colors) {
                rgb.extend_from_slice(&px[..colors - 1]);
                alpha.push(px[colors - 1]);
            }
            let space = if colors == 2 {
                "/DeviceGray"
            } else {
                "/DeviceRGB"
            };
            Some(Image {
                width,
                height,
                dict: format!(
                    "/Width {width} /Height {height} /ColorSpace {space} /BitsPerComponent 8 /Filter /FlateDecode"
                ),
                data: deflate(&rgb)?,
                smask: Some(deflate(&alpha)?),
            })
        }
    }
}

/// `image` scaled to fit `within`, keeping its shape, at the left.
#[must_use]
pub fn fit_image(width: u32, height: u32, within: Rect) -> Rect {
    let (w, h) = (f64::from(width), f64::from(height));
    let scale = (within.w / w).min(within.h / h);
    Rect {
        x: within.x,
        y: within.y + (within.h - h * scale) / 2.0,
        w: w * scale,
        h: h * scale,
    }
}

// ---- The PDF ----

/// Draws a QR code of `data` filling `rect` (with a two-module margin).
fn draw_qr(out: &mut String, data: &str, rect: Rect) {
    let Ok(code) = qrcode::QrCode::with_error_correction_level(data, qrcode::EcLevel::M) else {
        return;
    };
    let n = code.width();
    let colors = code.to_colors();
    #[allow(clippy::cast_precision_loss)]
    let module = rect.w / (n as f64 + 4.0);
    for y in 0..n {
        let mut x = 0;
        while x < n {
            if colors[y * n + x] == qrcode::Color::Dark {
                let start = x;
                while x < n && colors[y * n + x] == qrcode::Color::Dark {
                    x += 1;
                }
                #[allow(clippy::cast_precision_loss)]
                let _ = writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} re",
                    rect.x + (start as f64 + 2.0) * module,
                    rect.y + rect.h - (y as f64 + 3.0) * module,
                    (x - start) as f64 * module,
                    module
                );
            } else {
                x += 1;
            }
        }
    }
    out.push_str("f\n");
}

/// The widest a Code 128 module gets (0.4 mm): wider bars only make the
/// barcode longer.
const MAX_MODULE: f64 = 0.4 * MM;

/// Draws a Code 128 barcode of `text` in `rect` (with 10-module quiet
/// zones), centred.
fn draw_code128(out: &mut String, text: &str, rect: Rect) {
    let (bars, modules) = code128_bars(text);
    let total = f64::from(modules + 20);
    let module = (rect.w / total).min(MAX_MODULE);
    let left = rect.x + (rect.w - total * module) / 2.0;
    for (at, w) in bars {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} re",
            left + f64::from(at + 10) * module,
            rect.y,
            f64::from(w) * module,
            rect.h
        );
    }
    out.push_str("f\n");
}

/// Draws one label (its code, logo and text) onto a page's content.
fn draw_label(
    page: &mut Vec<u8>,
    usage: &mut Usage,
    label: &Label,
    rect: Rect,
    code: CodeKind,
    logos: &[Option<Image>],
) {
    let logo = label
        .logo
        .and_then(|i| logos.get(i).and_then(Option::as_ref).map(|img| (i, img)));
    let parts = arrange(rect, code, logo.is_some(), &label.tag, &label.lines);
    let mut g = String::new();
    if let Some(rect) = parts.code {
        match code {
            CodeKind::Qr => draw_qr(&mut g, &label.link, rect),
            CodeKind::Code128 => draw_code128(&mut g, &label.tag, rect),
            CodeKind::None => {}
        }
    }
    if let (Some((i, img)), Some(within)) = (logo, parts.logo) {
        let r = fit_image(img.width, img.height, within);
        let _ = writeln!(
            g,
            "q {:.3} 0 0 {:.3} {:.3} {:.3} cm /Im{i} Do Q",
            r.w, r.h, r.x, r.y
        );
    }
    page.extend_from_slice(g.as_bytes());
    for t in &parts.text {
        page.extend_from_slice(
            format!(
                "BT /{} {:.2} Tf {:.3} {:.3} Td {} Tj ET\n",
                fonts::resource(t.font),
                t.size,
                t.x,
                t.y,
                usage.show(t.font, &t.text)
            )
            .as_bytes(),
        );
    }
}

/// The labels as a PDF in `format`, from position `start` of the first
/// sheet; `logos` are the images labels point at.
#[must_use]
pub fn render(
    format: &LabelFormat,
    labels: &[Label],
    code: CodeKind,
    start: usize,
    logos: &[Option<Image>],
) -> Vec<u8> {
    let placements = format.placements(labels.len(), start);
    let pages = placements.last().map_or(1, |p| p.page + 1);
    let mut contents: Vec<Vec<u8>> = vec![Vec::new(); pages];
    let mut usage = Usage::new();
    for (label, place) in labels.iter().zip(&placements) {
        draw_label(
            &mut contents[place.page],
            &mut usage,
            label,
            place.rect,
            code,
            logos,
        );
    }
    write_pdf(format, &contents, &usage, logos)
}

/// The PDF: the fonts the text uses, the logos, and a page for each
/// content.
fn write_pdf(
    format: &LabelFormat,
    contents: &[Vec<u8>],
    usage: &Usage,
    logos: &[Option<Image>],
) -> Vec<u8> {
    let pages = contents.len();
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let object = |out: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &[u8]| -> usize {
        offsets.push(out.len());
        let n = offsets.len();
        out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
        n
    };
    let stream = |dict: &str, data: &[u8]| {
        let mut s = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        s.extend_from_slice(data);
        s.extend_from_slice(b"\nendstream");
        s
    };
    // 1 catalog, 2 pages, then the fonts, then each logo (and its mask),
    // then a page and its content for each page.
    let embedding = usage.embed();
    let mut image_refs = String::new();
    let mut next = 3 + embedding.objects();
    let mut image_objects: Vec<(usize, &Image)> = Vec::new();
    for (i, img) in logos.iter().enumerate() {
        if let Some(img) = img {
            let _ = write!(image_refs, "/Im{i} {next} 0 R ");
            image_objects.push((next, img));
            next += if img.smask.is_some() { 2 } else { 1 };
        }
    }
    let first_page = next;
    let kids = (0..pages).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, "{} 0 R ", first_page + i * 2);
        acc
    });
    object(&mut out, &mut offsets, b"<< /Type /Catalog /Pages 2 0 R >>");
    object(
        &mut out,
        &mut offsets,
        format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>").as_bytes(),
    );
    let font_refs = embedding.write(|body| object(&mut out, &mut offsets, body));
    for (n, img) in image_objects {
        let mask = if img.smask.is_some() {
            format!(" /SMask {} 0 R", n + 1)
        } else {
            String::new()
        };
        object(
            &mut out,
            &mut offsets,
            &stream(
                &format!("/Type /XObject /Subtype /Image {}{mask}", img.dict),
                &img.data,
            ),
        );
        if let Some(alpha) = &img.smask {
            object(
                &mut out,
                &mut offsets,
                &stream(
                    &format!(
                        "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray \
                         /BitsPerComponent 8 /Filter /FlateDecode",
                        img.width, img.height
                    ),
                    alpha,
                ),
            );
        }
    }
    let (w, h) = (format.page_width, format.page_height);
    for (i, content) in contents.iter().enumerate() {
        object(
            &mut out,
            &mut offsets,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.3} {h:.3}] \
                 /Resources << /Font << {font_refs}>> /XObject << {image_refs}>> >> \
                 /Contents {} 0 R >>",
                first_page + i * 2 + 1
            )
            .as_bytes(),
        );
        object(&mut out, &mut offsets, &stream("", content));
    }
    finish(out, &offsets)
}

/// Ends a PDF: the cross-reference table of its objects and the trailer.
fn finish(mut out: Vec<u8>, offsets: &[usize]) -> Vec<u8> {
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
    );
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[cfg(test)]
mod tests {
    use huxley_pdf_fonts::testing::{embedded_subsets, extract};

    use super::*;

    fn page_rect(f: &LabelFormat) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: f.page_width,
            h: f.page_height,
        }
    }

    #[test]
    fn every_format_fits_its_page_without_overlaps() {
        for f in FORMATS {
            let places = f.placements(f.per_page(), 1);
            assert!(places.iter().all(|p| p.page == 0), "{}", f.key);
            for (i, p) in places.iter().enumerate() {
                assert!(page_rect(f).contains(&p.rect), "{} label {i}", f.key);
                for q in &places[i + 1..] {
                    let apart = p.rect.x + p.rect.w <= q.rect.x + 0.01
                        || q.rect.x + q.rect.w <= p.rect.x + 0.01
                        || p.rect.y + p.rect.h <= q.rect.y + 0.01
                        || q.rect.y + q.rect.h <= p.rect.y + 0.01;
                    assert!(apart, "{} labels overlap", f.key);
                }
            }
        }
        let keys: std::collections::HashSet<_> = FORMATS.iter().map(|f| f.key).collect();
        assert_eq!(keys.len(), FORMATS.len());
    }

    #[test]
    fn avery_5160_goes_across_then_down() {
        let f = format("avery-5160").unwrap();
        assert_eq!(f.per_page(), 30);
        let p = f.placements(4, 1);
        // Top left: 3/16 in from the left, half an inch from the top.
        assert!((p[0].rect.x - 13.5).abs() < 1e-9);
        assert!((p[0].rect.y - (792.0 - 36.0 - 72.0)).abs() < 1e-9);
        // Across the row, then the next row down.
        assert!((p[1].rect.x - (13.5 + 198.0)).abs() < 1e-9);
        assert!((p[3].rect.x - 13.5).abs() < 1e-9);
        assert!((p[3].rect.y - (p[0].rect.y - 72.0)).abs() < 1e-9);
    }

    #[test]
    fn a_start_position_skips_used_labels_and_spills_onto_new_sheets() {
        let f = format("avery-l7160").unwrap();
        let all = f.placements(21, 1);
        let p = f.placements(5, 20);
        assert_eq!(p[0], all[19]);
        assert_eq!(p[1], all[20]);
        // The third goes top left on a second sheet.
        assert_eq!(p[2].page, 1);
        assert_eq!(p[2].rect, all[0].rect);
        // A start past the sheet is its last position; 0 is the first.
        assert_eq!(f.placements(1, 99)[0], all[20]);
        assert_eq!(f.placements(1, 0)[0], all[0]);
    }

    #[test]
    fn roll_formats_put_one_label_on_each_page() {
        let f = format("dymo-30252").unwrap();
        let p = f.placements(3, 1);
        assert_eq!(p.iter().map(|p| p.page).collect::<Vec<_>>(), vec![0, 1, 2]);
        assert_eq!(p[2].rect, page_rect(f));
    }

    #[test]
    fn a_label_s_parts_stay_inside_it() {
        let lines = vec![
            "LAPTOP-0042 Dell Latitude 7440 with a very long name indeed".to_owned(),
            "Acme Corporation".to_owned(),
            "SN 4XK29P3".to_owned(),
        ];
        for f in FORMATS {
            let rect = f.placements(1, 1)[0].rect;
            for code in [CodeKind::Qr, CodeKind::Code128, CodeKind::None] {
                for logo in [false, true] {
                    let a = arrange(rect, code, logo, "ACME-00042", &lines);
                    assert_eq!(a.code.is_some(), code != CodeKind::None, "{}", f.key);
                    for r in a.code.iter().chain(a.logo.iter()) {
                        assert!(rect.contains(r), "{} {code:?}", f.key);
                    }
                    assert!(!a.text.is_empty(), "{} {code:?} has no text", f.key);
                    assert_eq!(a.text[0].text, "ACME-00042", "{}", f.key);
                    for t in &a.text {
                        assert!(t.size >= MIN_TEXT * 0.8, "{} text too small", f.key);
                        assert!(t.y > rect.y && t.y + t.size <= rect.y + rect.h, "{}", f.key);
                        let width = fonts::width(t.font, t.size, &t.text);
                        assert!(
                            t.x + width <= rect.x + rect.w + 0.01,
                            "{} text too wide",
                            f.key
                        );
                        // Text doesn't run into the code.
                        if let Some(c) = a.code {
                            assert!(t.x >= c.x + c.w || t.y >= c.y + c.h, "{}", f.key);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_qr_code_is_square_and_long_text_is_cut() {
        let rect = format("avery-5160").unwrap().placements(1, 1)[0].rect;
        let a = arrange(rect, CodeKind::Qr, false, "T-1", &["x".repeat(200)]);
        let qr = a.code.unwrap();
        assert!((qr.w - qr.h).abs() < 1e-9);
        assert!(a.text[1].text.ends_with("..."));
        // No tag for a Code 128 label: no barcode.
        let a = arrange(rect, CodeKind::Code128, false, "", &["Name".to_owned()]);
        assert!(a.code.is_none());
    }

    #[test]
    fn code128_symbols_are_well_formed() {
        for (i, s) in CODE128.iter().enumerate() {
            let sum: u32 = s.bytes().map(|b| u32::from(b - b'0')).sum();
            assert_eq!(sum, if i == 106 { 13 } else { 11 }, "symbol {i}");
        }
        let unique: std::collections::HashSet<_> = CODE128.iter().collect();
        assert_eq!(unique.len(), CODE128.len());
        // Start B, P J J 1 2 3 C, the check symbol, stop.
        let s = code128_symbols("PJJ123C");
        assert_eq!(s[0], 104);
        assert_eq!(&s[1..8], &[48, 42, 42, 17, 18, 19, 35]);
        assert_eq!(
            s[8],
            (104 + 48 + 42 * 2 + 42 * 3 + 17 * 4 + 18 * 5 + 19 * 6 + 35 * 7) % 103
        );
        assert_eq!(s[9], 106);
        let (bars, modules) = code128_bars("PJJ123C");
        assert_eq!(modules, 11 * 9 + 13);
        assert_eq!(bars.len(), 3 * 9 + 4);
        // Non-ASCII is a question mark.
        assert_eq!(code128_symbols("é")[1], usize::from(b'?') - 32);
    }

    // A 2×1 PNG: one red, one transparent pixel (RGBA).
    const PNG_RGBA: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAD0lEQVR4nGP4z8AARAwMAAz8Af9c/RSVAAAAAElFTkSuQmCC";

    #[test]
    fn logos_decode_from_png_and_jpeg_but_not_svg() {
        let img = decode_logo(PNG_RGBA).expect("a png");
        assert_eq!((img.width, img.height), (2, 1));
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(img.data.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(raw, vec![255, 0, 0, 0, 0, 0]);
        assert!(img.smask.is_some());
        // The smallest JPEG header with a frame: 16×8, three components.
        let jpeg = [
            0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0x08, 0x00, 0x10, 0x03, 1, 0x22, 0, 2,
            0x11, 1, 3, 0x11, 1,
        ];
        let url = format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        );
        let img = decode_logo(&url).expect("a jpeg");
        assert_eq!((img.width, img.height), (16, 8));
        assert!(img.dict.contains("/DeviceRGB"));
        assert!(decode_logo("data:image/svg+xml;base64,PHN2Zy8+").is_none());
        assert!(decode_logo("data:image/png;base64,bm90IGEgcG5n").is_none());
    }

    #[test]
    fn a_pdf_of_labels_has_a_page_per_sheet_and_the_logo() {
        let labels: Vec<Label> = (0..35)
            .map(|i| Label {
                tag: format!("ACME-{i:05}"),
                lines: vec![format!("Laptop {i}"), "Acme (UK)".into()],
                link: format!("https://huxley.example/assets/{i}"),
                logo: Some(0),
            })
            .collect();
        let logo = decode_logo(PNG_RGBA);
        let pdf = render(
            format("avery-5160").unwrap(),
            &labels,
            CodeKind::Qr,
            1,
            &[logo],
        );
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.trim_end().ends_with("%%EOF"));
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/Im0 Do"));
        assert!(text.contains("/SMask"));
        let (lines, _) = extract(&pdf);
        assert!(lines.iter().any(|l| l == "ACME-00034"));
        assert!(lines.iter().any(|l| l == "Acme (UK)"));
        // Each object's offset in the cross-reference table is right.
        let xref = text.rfind("xref\n").unwrap();
        for (n, line) in text[xref..].lines().skip(3).take(5).enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(text[at..].starts_with(&format!("{} 0 obj", n + 1)));
        }
        let pdf = render(
            format("zebra-2x1").unwrap(),
            &labels[..2],
            CodeKind::Code128,
            1,
            &[],
        );
        assert!(String::from_utf8_lossy(&pdf).contains("/Count 2"));
    }

    #[test]
    fn label_text_in_any_script_prints_in_embedded_subset_fonts() {
        let lines = [
            "Laptop Łukasza Żółkiewskiego",
            "Γραφείο Αθήνας",
            "Сервер бухгалтерии, Київ",
        ];
        let labels: Vec<Label> = (0..3)
            .map(|i| Label {
                tag: format!("ŁÓDŹ-{i:03}"),
                lines: lines.iter().map(|l| (*l).to_owned()).collect(),
                link: format!("https://huxley.example/assets/{i}"),
                logo: None,
            })
            .collect();
        for (key, code) in [
            ("avery-l7160", CodeKind::Qr),
            ("avery-5160", CodeKind::None),
            ("zebra-2x1", CodeKind::Code128),
        ] {
            let pdf = render(format(key).unwrap(), &labels, code, 1, &[]);
            let (shown, objects) = extract(&pdf);
            let all = shown.join("\n");
            assert!(all.contains("ŁÓDŹ-002"), "{key}: {all}");
            assert!(
                !all.contains('?') && !all.contains('\u{fffd}'),
                "{key}: {all}"
            );
            // Each line is there, whole or cut to the label's width.
            for line in lines {
                let start: String = line.chars().take(4).collect();
                assert!(
                    all.contains(line) || shown.iter().any(|s| s.starts_with(&start)),
                    "{key}: {line} not in {all}"
                );
            }
            // Regular and bold, each only the glyphs used.
            let (files, names) = embedded_subsets(&objects);
            assert_eq!(names.len(), 2, "{key}");
            for file in files {
                assert!(huxley_pdf_fonts::number_of_glyphs(file).unwrap() < 100);
            }
            let text = String::from_utf8_lossy(&pdf);
            assert!(!text.contains("Helvetica") && !text.contains("WinAnsi"));
        }
        // On a small label, long lines are cut by their real width.
        let rect = format("zebra-2x1").unwrap().placements(1, 1)[0].rect;
        let long = "Сервер бухгалтерии и складского учёта".repeat(3);
        let a = arrange(rect, CodeKind::Qr, false, "ŁÓDŹ-001", &[long]);
        let cut = &a.text[1];
        assert!(cut.text.ends_with("..."), "{}", cut.text);
        assert!(cut.x + fonts::width(cut.font, cut.size, &cut.text) <= rect.x + rect.w);
    }
}
