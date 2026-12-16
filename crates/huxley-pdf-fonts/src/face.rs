//! The bundled faces and their metrics: the `cmap`, advance widths and the
//! values a PDF font descriptor needs.

use std::sync::LazyLock;

use std::collections::HashMap;

/// A font family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    Sans,
    Mono,
}

/// A family in a weight, maybe slanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Font {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
}

impl Font {
    pub const SANS: Self = Self {
        family: Family::Sans,
        bold: false,
        italic: false,
    };

    #[must_use]
    pub const fn bold(self, bold: bool) -> Self {
        Self { bold, ..self }
    }

    /// Which of the [`faces`] it prints with (italic uses the upright face,
    /// slanted by [`ITALIC_SHEAR`]).
    pub const fn face_index(self) -> usize {
        let base = match self.family {
            Family::Sans => 0,
            Family::Mono => 2,
        };
        base + if self.bold { 1 } else { 0 }
    }

    /// The face it prints with.
    pub fn face(self) -> &'static Face {
        &faces()[self.face_index()]
    }
}

/// How far italic text leans: the text matrix's shear, `tan 12°` (what
/// Helvetica-Oblique used).
pub const ITALIC_SHEAR: f64 = 0.2126;

/// One bundled TrueType font.
#[derive(Debug)]
pub struct Face {
    /// Its PostScript name.
    pub name: &'static str,
    /// The TrueType file.
    pub data: &'static [u8],
    /// Character → glyph, from the font's Unicode `cmap`.
    cmap: HashMap<char, u16>,
    /// Advance widths by glyph, in font units (glyphs past the end use the
    /// last one).
    advances: Vec<u16>,
    units_per_em: u16,
    ascent: i16,
    descent: i16,
    cap_height: i16,
    bbox: [i16; 4],
    monospaced: bool,
}

static FACES: LazyLock<[Face; 4]> = LazyLock::new(|| {
    [
        Face::load(
            "NotoSans-Regular",
            include_bytes!("../fonts/NotoSans-Regular.ttf"),
        ),
        Face::load(
            "NotoSans-Bold",
            include_bytes!("../fonts/NotoSans-Bold.ttf"),
        ),
        Face::load(
            "NotoSansMono-Regular",
            include_bytes!("../fonts/NotoSansMono-Regular.ttf"),
        ),
        Face::load(
            "NotoSansMono-Bold",
            include_bytes!("../fonts/NotoSansMono-Bold.ttf"),
        ),
    ]
});

/// The bundled faces: sans, sans bold, mono, mono bold.
pub fn faces() -> &'static [Face; 4] {
    &FACES
}

// ---- reading the font files ----
//
// Only what layout and the PDF need: the `cmap`, advance widths and a few
// header values. The files are the bundled ones, so they're trusted, but
// every read is still bounds-checked.

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn usize_at(data: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32_at(data, at)?).ok()
}

/// A table of an `sfnt` file, by its tag.
fn table(data: &[u8], tag: [u8; 4]) -> Option<&[u8]> {
    let count = usize::from(u16_at(data, 4)?);
    (0..count).find_map(|i| {
        let record = 12 + i * 16;
        if data.get(record..record + 4)? != tag.as_slice() {
            return None;
        }
        let offset = usize_at(data, record + 8)?;
        let length = usize_at(data, record + 12)?;
        data.get(offset..offset + length)
    })
}

/// How many glyphs an `sfnt` file has (e.g. an embedded subset).
pub fn number_of_glyphs(data: &[u8]) -> Option<u16> {
    u16_at(table(data, *b"maxp")?, 4)
}

/// The Unicode `cmap` subtable: format 12 (all of Unicode) if there is one,
/// else format 4 (the Basic Multilingual Plane).
fn read_cmap(cmap: &[u8]) -> Option<HashMap<char, u16>> {
    let count = usize::from(u16_at(cmap, 2)?);
    let subtables: Vec<(u16, u16, &[u8])> = (0..count)
        .filter_map(|i| {
            let platform = u16_at(cmap, 4 + i * 8)?;
            let encoding = u16_at(cmap, 6 + i * 8)?;
            let sub = cmap.get(usize_at(cmap, 8 + i * 8)?..)?;
            Some((platform, encoding, sub))
        })
        .filter(|(platform, encoding, _)| {
            *platform == 0 || (*platform == 3 && matches!(encoding, 1 | 10))
        })
        .collect();
    let mut map = HashMap::new();
    if let Some((_, _, sub)) = subtables.iter().find(|(.., s)| u16_at(s, 0) == Some(12)) {
        for g in 0..usize_at(sub, 12)? {
            let at = 16 + g * 12;
            let (start, end, glyph) =
                (u32_at(sub, at)?, u32_at(sub, at + 4)?, u32_at(sub, at + 8)?);
            for code in start..=end {
                let (Some(c), Ok(glyph)) =
                    (char::from_u32(code), u16::try_from(glyph + (code - start)))
                else {
                    continue;
                };
                if glyph != 0 {
                    map.insert(c, glyph);
                }
            }
        }
        return Some(map);
    }
    let (_, _, sub) = subtables.iter().find(|(.., s)| u16_at(s, 0) == Some(4))?;
    let seg_x2 = usize::from(u16_at(sub, 6)?);
    let (ends, starts, deltas, offsets) = (14, 16 + seg_x2, 16 + 2 * seg_x2, 16 + 3 * seg_x2);
    for i in (0..seg_x2).step_by(2) {
        let (start, end) = (u16_at(sub, starts + i)?, u16_at(sub, ends + i)?);
        let delta = u16_at(sub, deltas + i)?;
        let range_offset = usize::from(u16_at(sub, offsets + i)?);
        for code in start..=end {
            if code == 0xffff {
                break;
            }
            let glyph = if range_offset == 0 {
                code.wrapping_add(delta)
            } else {
                let at = offsets + i + range_offset + 2 * usize::from(code - start);
                match u16_at(sub, at)? {
                    0 => 0,
                    g => g.wrapping_add(delta),
                }
            };
            if let (Some(c), true) = (char::from_u32(u32::from(code)), glyph != 0) {
                map.insert(c, glyph);
            }
        }
    }
    Some(map)
}

impl Face {
    fn load(name: &'static str, data: &'static [u8]) -> Self {
        // The files are part of the crate; a test loads every one.
        Self::read(name, data).unwrap_or_else(|| panic!("bundled font {name} doesn't parse"))
    }

    fn read(name: &'static str, data: &'static [u8]) -> Option<Self> {
        let head = table(data, *b"head")?;
        let hhea = table(data, *b"hhea")?;
        let hmtx = table(data, *b"hmtx")?;
        let metrics = usize::from(u16_at(hhea, 34)?);
        let advances = (0..metrics)
            .map(|g| u16_at(hmtx, g * 4))
            .collect::<Option<Vec<u16>>>()?;
        let ascent = i16_at(hhea, 4)?;
        let cap_height = table(data, *b"OS/2")
            .filter(|os2| u16_at(os2, 0).is_some_and(|v| v >= 2))
            .and_then(|os2| i16_at(os2, 88))
            .unwrap_or(ascent);
        Some(Self {
            name,
            data,
            cmap: read_cmap(table(data, *b"cmap")?)?,
            advances,
            units_per_em: u16_at(head, 18).filter(|u| *u > 0)?,
            ascent,
            descent: i16_at(hhea, 6)?,
            cap_height,
            bbox: [
                i16_at(head, 36)?,
                i16_at(head, 38)?,
                i16_at(head, 40)?,
                i16_at(head, 42)?,
            ],
            monospaced: table(data, *b"post")
                .and_then(|post| u32_at(post, 12))
                .is_some_and(|fixed| fixed != 0),
        })
    }

    /// The glyph `c` prints as: its own, a space for spaces of other widths
    /// the font lacks, or `.notdef` (glyph 0, drawn as a box) when the font
    /// has no glyph for it.
    pub fn glyph(&self, c: char) -> u16 {
        if let Some(g) = self.cmap.get(&c) {
            return *g;
        }
        if c.is_whitespace()
            && let Some(g) = self.cmap.get(&' ')
        {
            return *g;
        }
        0
    }

    /// Whether the font has its own glyph for `c`.
    pub fn has(&self, c: char) -> bool {
        self.cmap.contains_key(&c)
    }

    fn scale(&self, units: impl Into<f64>) -> f64 {
        units.into() * 1000.0 / f64::from(self.units_per_em)
    }

    /// A glyph's advance width, in thousandths of the size.
    pub fn advance(&self, glyph: u16) -> f64 {
        let units = self
            .advances
            .get(usize::from(glyph))
            .or(self.advances.last())
            .copied()
            .unwrap_or(0);
        self.scale(units)
    }

    /// Ascent and descent (negative), in thousandths of the size.
    pub fn ascent_descent(&self) -> (f64, f64) {
        (self.scale(self.ascent), self.scale(self.descent))
    }

    /// The height of capital letters, in thousandths of the size.
    pub fn cap_height(&self) -> f64 {
        self.scale(self.cap_height)
    }

    /// The bounding box of every glyph, in thousandths of the size.
    pub fn bbox(&self) -> [f64; 4] {
        self.bbox.map(|v| self.scale(v))
    }

    pub fn is_monospaced(&self) -> bool {
        self.monospaced
    }
}

/// How wide `text` is in `font` at `size` points.
pub fn width(font: Font, size: f64, text: &str) -> f64 {
    let face = font.face();
    let units: f64 = text.chars().map(|c| face.advance(face.glyph(c))).sum();
    units * size / 1000.0
}

/// `text` cut to fit `max` points wide in `font` at `size`, ending in
/// `...` when cut (empty when not even that fits).
pub fn fit(font: Font, size: f64, max: f64, text: &str) -> String {
    if width(font, size, text) <= max {
        return text.to_owned();
    }
    let ellipsis = width(font, size, "...");
    let mut used = 0.0;
    let mut out = String::new();
    for c in text.chars() {
        let w = width(font, size, c.encode_utf8(&mut [0; 4]));
        if used + w + ellipsis > max {
            break;
        }
        used += w;
        out.push(c);
    }
    let kept = out.trim_end();
    if kept.is_empty() {
        String::new()
    } else {
        format!("{kept}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_loads_and_covers_its_scripts() {
        // The cmap as fontTools reads it: characters, and the sum of their
        // glyph numbers.
        let expected = [
            (2580, 3_331_592),
            (2580, 3_331_592),
            (2801, 3_924_299),
            (2801, 3_924_299),
        ];
        for (face, (count, sum)) in faces().iter().zip(expected) {
            assert_eq!(face.cmap.len(), count, "{}", face.name);
            let total: u64 = face.cmap.values().map(|g| u64::from(*g)).sum();
            assert_eq!(total, sum, "{}", face.name);
        }
        for face in faces() {
            for c in "Zażółć gęślą jaźń Ελληνικά Кириллица Ђурђевдан €₽₴ “quotes” – … ✓".chars()
            {
                if c == '✓' {
                    // Not in Noto Sans: prints as `.notdef`.
                    assert_eq!(face.glyph(c), 0, "{}", face.name);
                } else {
                    assert!(face.has(c) || c == ' ', "{} lacks {c:?}", face.name);
                }
            }
            let (ascent, descent) = face.ascent_descent();
            assert!(ascent > 0.0 && descent < 0.0);
        }
    }

    #[test]
    fn widths_follow_the_metrics() {
        // Noto Sans: H 741, i 258; bold W 967; mono 600 throughout.
        assert!((width(Font::SANS, 10.0, "Hi") - (7.41 + 2.58)).abs() < 1e-9);
        assert!((width(Font::SANS.bold(true), 10.0, "W") - 9.67).abs() < 1e-9);
        let mono = Font {
            family: Family::Mono,
            bold: false,
            italic: false,
        };
        assert!((width(mono, 10.0, "abcЖ") - 24.0).abs() < 1e-9);
        // Italic is the upright face slanted, so measures the same.
        let italic = Font {
            italic: true,
            ..Font::SANS
        };
        assert!((width(italic, 10.0, "Ωmega") - width(Font::SANS, 10.0, "Ωmega")).abs() < 1e-9);
        // An ideographic space the font lacks measures as a space.
        let face = Font::SANS.face();
        assert_eq!(face.glyph('\u{3000}'), face.glyph(' '));
    }

    #[test]
    fn fit_cuts_by_width() {
        assert_eq!(fit(Font::SANS, 10.0, 100.0, "Łódź"), "Łódź");
        let cut = fit(Font::SANS, 10.0, 40.0, "Zażółć gęślą jaźń");
        assert!(cut.ends_with("...") && cut.len() > 3, "{cut}");
        assert!(width(Font::SANS, 10.0, &cut) <= 40.0);
        // Narrow letters fit more than wide ones.
        let narrow = fit(Font::SANS, 10.0, 40.0, &"i".repeat(50));
        let wide = fit(Font::SANS, 10.0, 40.0, &"W".repeat(50));
        assert!(narrow.len() > wide.len());
        assert_eq!(fit(Font::SANS, 10.0, 5.0, "Hello"), "");
    }
}
