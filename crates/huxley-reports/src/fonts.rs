//! The fonts reports print with: Noto Sans and Noto Sans Mono, regular and
//! bold, bundled in `fonts/` (SIL Open Font License, see `fonts/OFL.txt`)
//! and embedded in each PDF as a subset of the glyphs it uses. They cover
//! Latin (with Latin Extended and Vietnamese), Greek and Cyrillic, plus
//! common punctuation, currency signs, arrows and math operators. Italic is
//! the upright face slanted, as Helvetica-Oblique was. Line breaking
//! measures with each face's advance widths.

use std::sync::LazyLock;

use ttf_parser::GlyphId;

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
    parsed: ttf_parser::Face<'static>,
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

impl Face {
    fn load(name: &'static str, data: &'static [u8]) -> Self {
        // The files are part of the crate; a test parses every one.
        let face = ttf_parser::Face::parse(data, 0)
            .unwrap_or_else(|e| panic!("bundled font {name} doesn't parse: {e}"));
        Self {
            name,
            data,
            parsed: face,
        }
    }

    /// The glyph `c` prints as: its own, a space for spaces of other widths
    /// the font lacks, or `.notdef` (glyph 0, drawn as a box) when the font
    /// has no glyph for it.
    pub fn glyph(&self, c: char) -> u16 {
        if let Some(g) = self.parsed.glyph_index(c) {
            return g.0;
        }
        if c.is_whitespace()
            && let Some(g) = self.parsed.glyph_index(' ')
        {
            return g.0;
        }
        0
    }

    /// Whether the font has its own glyph for `c`.
    pub fn has(&self, c: char) -> bool {
        self.parsed.glyph_index(c).is_some()
    }

    fn scale(&self, units: impl Into<f64>) -> f64 {
        units.into() * 1000.0 / f64::from(self.parsed.units_per_em())
    }

    /// A glyph's advance width, in thousandths of the size.
    pub fn advance(&self, glyph: u16) -> f64 {
        self.scale(self.parsed.glyph_hor_advance(GlyphId(glyph)).unwrap_or(0))
    }

    /// Ascent and descent (negative), in thousandths of the size.
    pub fn ascent_descent(&self) -> (f64, f64) {
        (
            self.scale(self.parsed.ascender()),
            self.scale(self.parsed.descender()),
        )
    }

    /// The height of capital letters, in thousandths of the size.
    pub fn cap_height(&self) -> f64 {
        self.scale(
            self.parsed
                .capital_height()
                .unwrap_or_else(|| self.parsed.ascender()),
        )
    }

    /// The bounding box of every glyph, in thousandths of the size.
    pub fn bbox(&self) -> [f64; 4] {
        let r = self.parsed.global_bounding_box();
        [
            self.scale(r.x_min),
            self.scale(r.y_min),
            self.scale(r.x_max),
            self.scale(r.y_max),
        ]
    }

    pub fn is_monospaced(&self) -> bool {
        self.parsed.is_monospaced()
    }
}

/// How wide `text` is in `font` at `size` points.
pub fn width(font: Font, size: f64, text: &str) -> f64 {
    let face = font.face();
    let units: f64 = text.chars().map(|c| face.advance(face.glyph(c))).sum();
    units * size / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_loads_and_covers_its_scripts() {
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
}
