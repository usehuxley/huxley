//! Embedding the faces a PDF uses: each as a `Type0` font with `Identity-H`
//! encoding over a `CIDFontType2` descendant whose `FontFile2` is a subset
//! of only the glyphs the document uses, with a `ToUnicode` map so the text
//! copies and searches.
//!
//! A writer collects its text in a [`Usage`] (which also turns text into
//! the CIDs it's shown with), then writes the font objects with
//! [`Usage::embed`] and [`Embedding::write`], and names each face in its
//! pages' `/Font` resources as [`resource`] does.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;

use subsetter::GlyphRemapper;

use crate::{Face, Font, faces};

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

/// The name a face goes by in a page's `/Font` resources: `F1` sans, `F2`
/// sans bold, `F3` mono, `F4` mono bold (italic shares the upright face).
pub fn resource(font: Font) -> String {
    format!("F{}", font.face_index() + 1)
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

/// The glyphs each face's text uses.
#[derive(Debug, Default)]
pub struct Usage([Used; 4]);

impl Usage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Notes the glyphs `text` uses in `font`.
    pub fn add(&mut self, font: Font, text: &str) {
        let face = font.face();
        let used = &mut self.0[font.face_index()];
        for c in text.chars() {
            used.add(face, c);
        }
    }

    /// `text` as a hex string of its CIDs, for `Tj`. Its glyphs must have
    /// been [added](Self::add) (a CID, once given, doesn't change, so text
    /// can be added and shown as it comes: see [`Self::show`]).
    pub fn hex(&self, font: Font, text: &str) -> String {
        let face = font.face();
        let glyphs = &self.0[font.face_index()].glyphs;
        text.chars().fold("<".to_owned(), |mut out, c| {
            let _ = write!(out, "{:04X}", glyphs.get(face.glyph(c)).unwrap_or(0));
            out
        }) + ">"
    }

    /// Adds `text` and returns it as [`Self::hex`] does.
    pub fn show(&mut self, font: Font, text: &str) -> String {
        self.add(font, text);
        self.hex(font, text)
    }

    /// The faces used, subset and ready to write.
    pub fn embed(&self) -> Embedding {
        Embedding(
            self.0
                .iter()
                .enumerate()
                .filter(|(_, u)| !u.unicode.is_empty())
                .map(|(i, u)| Embedded::new(i, &faces()[i], u))
                .collect(),
        )
    }
}

/// The faces a document uses, ready to write.
#[derive(Debug)]
pub struct Embedding(Vec<Embedded>);

impl Embedding {
    /// How many PDF objects [`Self::write`] writes.
    pub fn objects(&self) -> usize {
        self.0.iter().map(Embedded::objects).sum()
    }

    /// Writes the fonts' objects, one after another through `object`
    /// (which writes an object's body and returns its number), and returns
    /// the entries for the pages' `/Font` dictionary (`/F1 7 0 R …`).
    pub fn write(&self, mut object: impl FnMut(&[u8]) -> usize) -> String {
        let stream = |dict: &str, data: &[u8]| -> Vec<u8> {
            let mut s = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
            s.extend_from_slice(data);
            s.extend_from_slice(b"\nendstream");
            s
        };
        let mut fonts = String::new();
        for font in &self.0 {
            let file = object(&stream(
                &format!("/Filter /FlateDecode /Length1 {}", font.file_length),
                &font.file,
            ));
            let [x0, y0, x1, y1] = font.face.bbox();
            let (ascent, descent) = font.face.ascent_descent();
            let descriptor = object(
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
            let to_unicode = object(&stream("/Filter /FlateDecode", &deflate(&font.to_unicode)));
            let cid_to_gid = match &font.cid_to_gid {
                Some(map) => {
                    let n = object(&stream("/Filter /FlateDecode", &deflate(map)));
                    format!("{n} 0 R")
                }
                None => "/Identity".to_owned(),
            };
            let cid_font = object(
                format!(
                    "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{} \
                     /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
                     /FontDescriptor {descriptor} 0 R /DW 1000 /W [0 [{}]] /CIDToGIDMap {cid_to_gid} >>",
                    font.base_name, font.widths
                )
                .as_bytes(),
            );
            let n = object(
                format!(
                    "<< /Type /Font /Subtype /Type0 /BaseFont /{} /Encoding /Identity-H \
                     /DescendantFonts [{cid_font} 0 R] /ToUnicode {to_unicode} 0 R >>",
                    font.base_name
                )
                .as_bytes(),
            );
            let _ = write!(fonts, "/F{} {n} 0 R ", font.index + 1);
        }
        fonts
    }
}

/// A face ready to embed: its subset file, widths and `ToUnicode` map.
#[derive(Debug)]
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
