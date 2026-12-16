//! The PDF's standard fonts: Helvetica and Courier, each regular, bold,
//! oblique and bold oblique, in `WinAnsiEncoding`. Their widths (from the
//! Adobe font metrics, in thousandths of the size) are what line breaking
//! measures with.

/// A font family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    Sans,
    Mono,
}

/// One of the eight fonts.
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

    /// Its resource number in the PDF: `/F1` … `/F8`.
    pub const fn number(self) -> u8 {
        let base = match self.family {
            Family::Sans => 1,
            Family::Mono => 5,
        };
        base + if self.bold { 1 } else { 0 } + if self.italic { 2 } else { 0 }
    }

    /// Every font, by [`Font::number`] order, with its PostScript name.
    pub const ALL: [(&'static str, Self); 8] = [
        ("Helvetica", Self::of(Family::Sans, false, false)),
        ("Helvetica-Bold", Self::of(Family::Sans, true, false)),
        ("Helvetica-Oblique", Self::of(Family::Sans, false, true)),
        ("Helvetica-BoldOblique", Self::of(Family::Sans, true, true)),
        ("Courier", Self::of(Family::Mono, false, false)),
        ("Courier-Bold", Self::of(Family::Mono, true, false)),
        ("Courier-Oblique", Self::of(Family::Mono, false, true)),
        ("Courier-BoldOblique", Self::of(Family::Mono, true, true)),
    ];

    const fn of(family: Family, bold: bool, italic: bool) -> Self {
        Self {
            family,
            bold,
            italic,
        }
    }
}

/// Helvetica's widths for ASCII 32 to 126.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278,
    278, // ' '…'/'
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // digits
    278, 278, 584, 584, 584, 556, 1015, // ':'…'@'
    667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, // A…M
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // N…Z
    278, 278, 278, 469, 556, 333, // '['…'`'
    556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, // a…m
    556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, // n…z
    334, 260, 334, 584, // '{'…'~'
];

/// Helvetica-Bold's widths for ASCII 32 to 126.
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278,
    278, // ' '…'/'
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // digits
    333, 333, 584, 584, 584, 611, 975, // ':'…'@'
    722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, // A…M
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // N…Z
    333, 278, 333, 584, 556, 333, // '['…'`'
    556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, // a…m
    611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, // n…z
    389, 280, 389, 584, // '{'…'~'
];

/// A character as a `WinAnsiEncoding` byte: Latin-1 as is, the common
/// typographic characters in their slots, anything else `None`.
pub fn encode(c: char) -> Option<u8> {
    let b = match c {
        '\u{20}'..='\u{7e}' | '\u{a0}'..='\u{ff}' => u8::try_from(u32::from(c)).ok()?,
        '€' => 0x80,
        '‚' => 0x82,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        '‰' => 0x89,
        'Š' => 0x8a,
        '‹' => 0x8b,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '™' => 0x99,
        'š' => 0x9a,
        '›' => 0x9b,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        // Spaces of other widths print as a space.
        '\u{2000}'..='\u{200a}' | '\u{202f}' => b' ',
        _ => return None,
    };
    Some(b)
}

/// The letter an accented Latin-1 letter is measured as.
fn base_letter(b: u8) -> Option<u8> {
    Some(match b {
        0xc0..=0xc5 => b'A',
        0xc7 => b'C',
        0xc8..=0xcb => b'E',
        0xcc..=0xcf => b'I',
        0xd0 => b'D',
        0xd1 => b'N',
        0xd2..=0xd6 | 0xd8 => b'O',
        0xd9..=0xdc => b'U',
        0xdd | 0x9f => b'Y',
        0xde => b'P',
        0xe0..=0xe5 => b'a',
        0xe7 => b'c',
        0xe8..=0xeb => b'e',
        0xec..=0xef => b'i',
        0xf0 | 0xf2..=0xf6 | 0xf8 => b'o',
        0xf1 => b'n',
        0xf9..=0xfc => b'u',
        0xfd | 0xff => b'y',
        0xfe => b'p',
        0x8a => b'S',
        0x9a => b's',
        0x8e => b'Z',
        0x9e => b'z',
        _ => return None,
    })
}

/// The width of one encoded byte, in thousandths of the size.
fn byte_width(font: Font, b: u8) -> u16 {
    if font.family == Family::Mono {
        return 600;
    }
    let table = if font.bold {
        &HELVETICA_BOLD
    } else {
        &HELVETICA
    };
    if (32..=126).contains(&b) {
        return table[usize::from(b - 32)];
    }
    if let Some(base) = base_letter(b) {
        return table[usize::from(base - 32)];
    }
    match b {
        0xa0 | 0xb7 => 278,
        0x85 | 0x97 | 0x99 | 0x89 | 0xc6 | 0x8c => 1000,
        0xe6 | 0x9c => 889,
        0x91 | 0x92 | 0x82 | 0x8b | 0x9b => {
            if font.bold {
                278
            } else {
                222
            }
        }
        0x93 | 0x94 | 0x84 | 0xab | 0xbb => {
            if font.bold {
                500
            } else {
                333
            }
        }
        0x95 => 350,
        0xa9 | 0xae => 737,
        0xb0 => 400,
        0xbc..=0xbe => 834,
        0xa6 => 260,
        0xd7 | 0xf7 | 0xb1 | 0xac => 584,
        0xa1 | 0xa8 | 0xaf | 0xb2 | 0xb3 | 0xb4 | 0xb8 | 0xb9 | 0xad => 333,
        0xdf => 611,
        _ => 556,
    }
}

/// How wide `text` is in `font` at `size` points.
pub fn width(font: Font, size: f64, text: &str) -> f64 {
    let units: u32 = text
        .chars()
        .map(|c| u32::from(byte_width(font, encode(c).unwrap_or(b'?'))))
        .sum();
    f64::from(units) * size / 1000.0
}

/// `text` for a PDF string literal: encoded, with `(`, `)` and `\`
/// escaped; characters the encoding lacks print as `?`.
pub fn pdf_string(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let b = encode(c).unwrap_or(b'?');
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_follow_the_metrics() {
        assert!((width(Font::SANS, 10.0, "Hi") - (7.22 + 2.22)).abs() < 1e-9);
        assert!((width(Font::SANS.bold(true), 10.0, "W") - 9.44).abs() < 1e-9);
        let mono = Font {
            family: Family::Mono,
            bold: false,
            italic: false,
        };
        assert!((width(mono, 10.0, "abc") - 18.0).abs() < 1e-9);
        // Accented letters measure as their letter.
        assert!((width(Font::SANS, 10.0, "é") - width(Font::SANS, 10.0, "e")).abs() < 1e-9);
    }

    #[test]
    fn text_is_encoded_and_escaped() {
        assert_eq!(pdf_string("a(b)\\"), b"a\\(b\\)\\\\".to_vec());
        assert_eq!(pdf_string("€ – ✓"), vec![0x80, b' ', 0x96, b' ', b'?']);
        assert_eq!(Font::SANS.number(), 1);
        assert_eq!(
            Font {
                family: Family::Mono,
                bold: true,
                italic: true
            }
            .number(),
            8
        );
    }
}
