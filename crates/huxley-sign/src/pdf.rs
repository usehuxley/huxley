//! Reading and rewriting PDFs (ADR-136): checking uploads, stamping
//! filled-in fields onto pages, and appending pages (certificates of
//! completion, signature pages).
//!
//! Uploaded PDFs are untrusted. They're size- and page-limited, parsed by
//! `lopdf` (which bounds nesting depth and decompressed sizes) behind
//! `catch_unwind`, and refused when encrypted with a password or carrying
//! XFA forms.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

#[cfg(test)]
use lopdf::dictionary;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

/// Largest PDF accepted, in bytes.
pub const MAX_BYTES: usize = 25 * 1024 * 1024;
/// Most pages a PDF may have.
pub const MAX_PAGES: usize = 200;
/// Deepest page tree (or `/Parent` chain) followed.
const MAX_TREE_DEPTH: usize = 32;
/// Most objects copied from one document into another.
const MAX_COPIED: usize = 200_000;

/// Why a PDF can't be used, in words a sender understands.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PdfError {
    #[error("the file isn't a PDF")]
    NotPdf,
    #[error("the PDF is larger than 25 MB")]
    TooLarge,
    #[error("the PDF has more than {MAX_PAGES} pages")]
    TooManyPages,
    #[error("the PDF has no pages")]
    NoPages,
    #[error("the PDF is protected with a password; remove the password and upload it again")]
    Encrypted,
    #[error("the PDF is an XFA form, which can't be signed here; print it to a plain PDF first")]
    Xfa,
    #[error("this PDF can't be read ({0})")]
    Unreadable(String),
}

/// A page as it's displayed: its crop box, turned by its rotation.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[schema(as = SignPageSize)]
pub struct PageSize {
    /// Width in points, as displayed.
    pub width: f64,
    /// Height in points, as displayed.
    pub height: f64,
}

/// What an upload looks like.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspected {
    pub pages: Vec<PageSize>,
    /// It already carries digital signatures (which rewriting it breaks).
    pub signed: bool,
}

/// Runs `f` and turns a panic in the PDF parser into an error.
fn guarded<T>(f: impl FnOnce() -> Result<T, PdfError>) -> Result<T, PdfError> {
    catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(PdfError::Unreadable("the parser gave up".into())))
}

/// Loads a PDF, checking the limits. A PDF encrypted with an empty user
/// password (permissions only) is opened and will be written unencrypted.
fn load(bytes: &[u8]) -> Result<Document, PdfError> {
    if bytes.len() > MAX_BYTES {
        return Err(PdfError::TooLarge);
    }
    // The header may follow up to 1 KB of junk (PDF 1.7, 7.5.2).
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return Err(PdfError::NotPdf);
    }
    let options = lopdf::LoadOptions {
        max_decompressed_size: Some(64 * 1024 * 1024),
        ..lopdf::LoadOptions::default()
    };
    let mut doc = Document::load_mem_with_options(bytes, options)
        .map_err(|e| PdfError::Unreadable(short(&e.to_string())))?;
    if doc.trailer.get(b"Encrypt").is_ok() {
        if doc.is_encrypted() && doc.decrypt("").is_err() {
            return Err(PdfError::Encrypted);
        }
        doc.trailer.remove(b"Encrypt");
        if doc.is_encrypted() {
            return Err(PdfError::Encrypted);
        }
    }
    if let Ok(catalog) = doc.catalog()
        && let Ok(form) = deref_dict(&doc, catalog.get(b"AcroForm").ok())
        && form.has(b"XFA")
    {
        return Err(PdfError::Xfa);
    }
    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err(PdfError::NoPages);
    }
    if pages.len() > MAX_PAGES {
        return Err(PdfError::TooManyPages);
    }
    Ok(doc)
}

fn short(s: &str) -> String {
    s.chars().take(120).collect()
}

/// Checks an upload and measures its pages.
///
/// # Errors
/// Why it can't be used.
pub fn inspect(bytes: &[u8]) -> Result<Inspected, PdfError> {
    guarded(|| {
        let doc = load(bytes)?;
        let pages = doc
            .get_pages()
            .values()
            .map(|&id| geometry(&doc, id).displayed())
            .collect();
        Ok(Inspected {
            pages,
            signed: has_signatures(&doc),
        })
    })
}

/// Rewrites an upload as Huxley will store it: unencrypted, with nothing
/// changed otherwise. Signing works on this copy.
///
/// # Errors
/// Why it can't be used.
pub fn normalise(bytes: &[u8]) -> Result<Vec<u8>, PdfError> {
    guarded(|| {
        let mut doc = load(bytes)?;
        save(&mut doc)
    })
}

fn save(doc: &mut Document) -> Result<Vec<u8>, PdfError> {
    let mut out = Vec::with_capacity(64 * 1024);
    doc.save_to(&mut out)
        .map_err(|e| PdfError::Unreadable(short(&e.to_string())))?;
    Ok(out)
}

fn has_signatures(doc: &Document) -> bool {
    let Ok(catalog) = doc.catalog() else {
        return false;
    };
    let Ok(form) = deref_dict(doc, catalog.get(b"AcroForm").ok()) else {
        return false;
    };
    let Ok(Object::Array(fields)) = form
        .get(b"Fields")
        .and_then(|f| doc.dereference(f).map(|(_, o)| o))
    else {
        return false;
    };
    fields.iter().take(10_000).any(|f| {
        deref_dict(doc, Some(f)).is_ok_and(|d| {
            d.get(b"FT")
                .ok()
                .and_then(|t| t.as_name().ok())
                .is_some_and(|n| n == b"Sig")
                && d.has(b"V")
        })
    })
}

fn deref_dict<'a>(doc: &'a Document, obj: Option<&'a Object>) -> Result<&'a Dictionary, ()> {
    let obj = obj.ok_or(())?;
    match doc.dereference(obj) {
        Ok((_, Object::Dictionary(d))) => Ok(d),
        Ok((_, Object::Stream(s))) => Ok(&s.dict),
        _ => Err(()),
    }
}

/// A page's boxes and rotation.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Geometry {
    /// Crop box: lower-left x, y, upper-right x, y.
    crop: [f64; 4],
    /// Clockwise, 0, 90, 180 or 270.
    rotate: i64,
}

impl Geometry {
    fn width(&self) -> f64 {
        (self.crop[2] - self.crop[0]).abs()
    }
    fn height(&self) -> f64 {
        (self.crop[3] - self.crop[1]).abs()
    }
    fn displayed(&self) -> PageSize {
        if self.rotate % 180 == 0 {
            PageSize {
                width: self.width(),
                height: self.height(),
            }
        } else {
            PageSize {
                width: self.height(),
                height: self.width(),
            }
        }
    }
    /// The matrix from displayed coordinates (origin bottom left of the
    /// page as shown) to the page's own user space.
    fn to_user(self) -> [f64; 6] {
        let [llx, lly, _, _] = self.crop;
        let (w, h) = (self.width(), self.height());
        match self.rotate {
            90 => [0.0, 1.0, -1.0, 0.0, llx + w, lly],
            180 => [-1.0, 0.0, 0.0, -1.0, llx + w, lly + h],
            270 => [0.0, -1.0, 1.0, 0.0, llx, lly + h],
            _ => [1.0, 0.0, 0.0, 1.0, llx, lly],
        }
    }
}

/// An attribute of a page, looked up the page tree.
fn inherited<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut dict = doc.get_dictionary(page).ok()?;
    for _ in 0..MAX_TREE_DEPTH {
        if let Ok(v) = dict.get(key) {
            return doc.dereference(v).ok().map(|(_, o)| o);
        }
        let parent = dict.get(b"Parent").ok()?.as_reference().ok()?;
        dict = doc.get_dictionary(parent).ok()?;
    }
    None
}

#[allow(clippy::many_single_char_names, clippy::cast_precision_loss)]
fn rect(obj: Option<&Object>) -> Option<[f64; 4]> {
    let Some(Object::Array(a)) = obj else {
        return None;
    };
    if a.len() != 4 {
        return None;
    }
    let mut r = [0.0; 4];
    for (i, v) in a.iter().enumerate() {
        r[i] = match v {
            Object::Integer(n) => *n as f64,
            Object::Real(f) => *f,
            _ => return None,
        };
    }
    let [a, b, c, d] = r;
    let r = [a.min(c), b.min(d), a.max(c), b.max(d)];
    (r[2] - r[0] > 1.0 && r[3] - r[1] > 1.0 && r.iter().all(|v| v.is_finite())).then_some(r)
}

fn geometry(doc: &Document, page: ObjectId) -> Geometry {
    let media = rect(inherited(doc, page, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let crop = rect(inherited(doc, page, b"CropBox"))
        .map(|c| {
            // The crop box is clipped to the media box.
            [
                c[0].max(media[0]),
                c[1].max(media[1]),
                c[2].min(media[2]),
                c[3].min(media[3]),
            ]
        })
        .filter(|c| c[2] - c[0] > 1.0 && c[3] - c[1] > 1.0)
        .unwrap_or(media);
    let rotate = match inherited(doc, page, b"Rotate") {
        Some(Object::Integer(n)) => n.rem_euclid(360) / 90 * 90,
        _ => 0,
    };
    Geometry { crop, rotate }
}

/// A one-page PDF drawn at a page's displayed size, to lay over it.
#[derive(Debug, Clone)]
pub struct Overlay {
    /// 1-based page number.
    pub page: usize,
    pub pdf: Vec<u8>,
}

/// Lays each overlay's page over its page (as a form `XObject`, turned to
/// the page's crop box and rotation), then appends `appendix` PDFs' pages.
///
/// # Errors
/// Why the document couldn't be rewritten.
pub fn compose(
    original: &[u8],
    overlays: &[Overlay],
    appendix: &[&[u8]],
) -> Result<Vec<u8>, PdfError> {
    guarded(|| {
        let mut doc = load(original)?;
        let pages = doc.get_pages();
        for (n, overlay) in overlays.iter().enumerate() {
            let page = u32::try_from(overlay.page)
                .ok()
                .and_then(|p| pages.get(&p))
                .copied()
                .ok_or_else(|| PdfError::Unreadable(format!("no page {}", overlay.page)))?;
            stamp(&mut doc, page, &overlay.pdf, n)?;
        }
        for extra in appendix {
            append(&mut doc, extra)?;
        }
        save(&mut doc)
    })
}

/// Copies `from`'s object `root` (and everything it refers to, but not
/// `/Parent` links) into `to`, returning its new id.
fn copy_objects(
    from: &Document,
    to: &mut Document,
    roots: &[ObjectId],
    map: &mut BTreeMap<ObjectId, ObjectId>,
) -> Result<(), PdfError> {
    let mut todo: Vec<ObjectId> = roots.to_vec();
    let mut seen: BTreeSet<ObjectId> = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > MAX_COPIED {
            return Err(PdfError::Unreadable("too many objects".into()));
        }
        to.max_id += 1;
        map.insert(id, (to.max_id, 0));
        if let Ok(obj) = from.get_object(id) {
            refs(obj, &mut todo);
        }
    }
    for (&old, &new) in map.iter() {
        if to.objects.contains_key(&new) {
            continue;
        }
        let mut obj = from.get_object(old).cloned().unwrap_or(Object::Null);
        remap(&mut obj, map);
        to.objects.insert(new, obj);
    }
    Ok(())
}

fn refs(obj: &Object, out: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => out.push(*id),
        Object::Array(a) => a.iter().for_each(|o| refs(o, out)),
        Object::Dictionary(d) => dict_refs(d, out),
        Object::Stream(s) => dict_refs(&s.dict, out),
        _ => {}
    }
}

fn dict_refs(d: &Dictionary, out: &mut Vec<ObjectId>) {
    for (k, v) in d {
        if k != b"Parent" {
            refs(v, out);
        }
    }
}

fn remap(obj: &mut Object, map: &BTreeMap<ObjectId, ObjectId>) {
    match obj {
        Object::Reference(id) => {
            *id = map.get(id).copied().unwrap_or((0, 0));
            if id.0 == 0 {
                *obj = Object::Null;
            }
        }
        Object::Array(a) => a.iter_mut().for_each(|o| remap(o, map)),
        Object::Dictionary(d) => remap_dict(d, map),
        Object::Stream(s) => remap_dict(&mut s.dict, map),
        _ => {}
    }
}

fn remap_dict(d: &mut Dictionary, map: &BTreeMap<ObjectId, ObjectId>) {
    for (k, v) in d.iter_mut() {
        if k != b"Parent" {
            remap(v, map);
        }
    }
}

/// The resources of `page` as a dictionary of `doc`.
fn resources_of(doc: &Document, page: ObjectId) -> Dictionary {
    match inherited(doc, page, b"Resources") {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    }
}

#[allow(clippy::many_single_char_names)]
fn stamp(doc: &mut Document, page: ObjectId, overlay: &[u8], n: usize) -> Result<(), PdfError> {
    let over =
        Document::load_mem(overlay).map_err(|e| PdfError::Unreadable(short(&e.to_string())))?;
    let over_page = *over.get_pages().values().next().ok_or(PdfError::NoPages)?;
    let content = over
        .get_page_content_with_limit(over_page, 16 * 1024 * 1024)
        .map_err(|e| PdfError::Unreadable(short(&e.to_string())))?;
    let over_size = geometry(&over, over_page);

    // The overlay's resources, copied in.
    let mut over_resources = resources_of(&over, over_page);
    let mut roots = Vec::new();
    dict_refs(&over_resources, &mut roots);
    let mut map = BTreeMap::new();
    copy_objects(&over, doc, &roots, &mut map)?;
    remap_dict(&mut over_resources, &map);

    let geo = geometry(doc, page);
    let shown = geo.displayed();
    // Scale the overlay to the page as displayed (they're drawn the same
    // size; this absorbs rounding).
    let sx = shown.width / over_size.width().max(1.0);
    let sy = shown.height / over_size.height().max(1.0);
    let mut form = Dictionary::new();
    form.set("Type", Object::Name(b"XObject".to_vec()));
    form.set("Subtype", Object::Name(b"Form".to_vec()));
    form.set(
        "BBox",
        Object::Array(vec![
            0.into(),
            0.into(),
            Object::Real(over_size.width()),
            Object::Real(over_size.height()),
        ]),
    );
    form.set("Resources", Object::Dictionary(over_resources));
    let mut stream = Stream::new(form, content);
    let _ = stream.compress();
    let form_id = doc.add_object(stream);

    let name = format!("HxSign{n}");
    let mut resources = resources_of(doc, page);
    let mut xobjects = match resources.get(b"XObject").ok().map(|o| doc.dereference(o)) {
        Some(Ok((_, Object::Dictionary(d)))) => d.clone(),
        _ => Dictionary::new(),
    };
    xobjects.set(name.as_bytes(), Object::Reference(form_id));
    resources.set("XObject", Object::Dictionary(xobjects));

    let [a, b, c, d, e, f] = geo.to_user();
    let draw = format!(
        "Q q {} {} {} {} {} {} cm {} 0 0 {} 0 0 cm /{name} Do Q",
        fmt(a),
        fmt(b),
        fmt(c),
        fmt(d),
        fmt(e),
        fmt(f),
        fmt(sx),
        fmt(sy)
    );
    let open_id = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let close_id = doc.add_object(Stream::new(Dictionary::new(), draw.into_bytes()));
    let existing: Vec<Object> = doc
        .get_page_contents(page)
        .into_iter()
        .map(Object::Reference)
        .collect();
    let mut contents = vec![Object::Reference(open_id)];
    contents.extend(existing);
    contents.push(Object::Reference(close_id));
    let page_dict = doc
        .get_dictionary_mut(page)
        .map_err(|e| PdfError::Unreadable(short(&e.to_string())))?;
    page_dict.set("Contents", Object::Array(contents));
    page_dict.set("Resources", Object::Dictionary(resources));
    Ok(())
}

fn fmt(n: f64) -> String {
    let s = format!("{n:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.to_owned()
    }
}

/// Appends `extra`'s pages to `doc`'s page tree.
fn append(doc: &mut Document, extra: &[u8]) -> Result<(), PdfError> {
    let other =
        Document::load_mem(extra).map_err(|e| PdfError::Unreadable(short(&e.to_string())))?;
    let root_pages = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"Pages").ok())
        .and_then(|p| p.as_reference().ok())
        .ok_or_else(|| PdfError::Unreadable("no page tree".into()))?;
    let page_ids: Vec<ObjectId> = other.get_pages().values().copied().collect();
    let mut new_pages = Vec::new();
    for page in page_ids {
        // Bring inherited attributes onto the page itself.
        let mut dict = other
            .get_dictionary(page)
            .map_err(|e| PdfError::Unreadable(short(&e.to_string())))?
            .clone();
        for key in [&b"MediaBox"[..], b"CropBox", b"Resources", b"Rotate"] {
            if !dict.has(key)
                && let Some(v) = inherited(&other, page, key)
            {
                dict.set(key, v.clone());
            }
        }
        dict.remove(b"Parent");
        let mut roots = Vec::new();
        dict_refs(&dict, &mut roots);
        let mut map = BTreeMap::new();
        copy_objects(&other, doc, &roots, &mut map)?;
        remap_dict(&mut dict, &map);
        dict.set("Parent", Object::Reference(root_pages));
        new_pages.push(doc.add_object(Object::Dictionary(dict)));
    }
    let pages = doc
        .get_dictionary_mut(root_pages)
        .map_err(|e| PdfError::Unreadable(short(&e.to_string())))?;
    let mut kids = match pages.get(b"Kids") {
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let count = pages
        .get(b"Count")
        .ok()
        .and_then(|c| c.as_i64().ok())
        .unwrap_or(0);
    kids.extend(new_pages.iter().map(|&id| Object::Reference(id)));
    pages.set("Kids", Object::Array(kids));
    pages.set(
        "Count",
        Object::Integer(count + i64::try_from(new_pages.len()).unwrap_or(0)),
    );
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal PDF with pages of the given media boxes and rotations.
    pub(crate) fn sample(pages: &[([f64; 4], i64)]) -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let mut kids = Vec::new();
        for (i, (mb, rot)) in pages.iter().enumerate() {
            let content = format!("BT /F1 24 Tf 72 700 Td (Page {}) Tj ET", i + 1);
            let c = doc.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
            let p = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => mb.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>(),
                "Rotate" => *rot,
                "Contents" => c,
                "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
            });
            kids.push(Object::Reference(p));
        }
        let count = i64::try_from(kids.len()).unwrap();
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn inspect_measures_pages_as_displayed() {
        let pdf = sample(&[
            ([0.0, 0.0, 612.0, 792.0], 0),
            ([0.0, 0.0, 612.0, 792.0], 90),
        ]);
        let got = inspect(&pdf).unwrap();
        assert_eq!(got.pages.len(), 2);
        assert_eq!(
            got.pages[0],
            PageSize {
                width: 612.0,
                height: 792.0
            }
        );
        assert_eq!(
            got.pages[1],
            PageSize {
                width: 792.0,
                height: 612.0
            }
        );
        assert!(!got.signed);
    }

    #[test]
    fn junk_is_refused() {
        assert_eq!(inspect(b"hello"), Err(PdfError::NotPdf));
        assert!(matches!(
            inspect(b"%PDF-1.7\n garbage"),
            Err(PdfError::Unreadable(_))
        ));
        let huge = vec![b' '; MAX_BYTES + 1];
        assert_eq!(inspect(&huge), Err(PdfError::TooLarge));
    }

    #[test]
    fn deep_nesting_is_refused_not_a_crash() {
        let mut pdf = b"%PDF-1.7\n1 0 obj\n".to_vec();
        pdf.extend(std::iter::repeat_n(b'[', 200_000));
        pdf.extend(b"\nendobj\ntrailer<</Root 1 0 R>>\n%%EOF");
        assert!(inspect(&pdf).is_err());
    }

    #[test]
    fn rotated_page_maps_displayed_corners_onto_the_page() {
        let apply =
            |m: [f64; 6], x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        // A 100 x 200 page turned 90°: displayed 200 wide, 100 high. The
        // displayed top left is the page's top left turned clockwise to
        // the top right... so displayed (0, 100) is user (0, 0).
        let g = Geometry {
            crop: [0.0, 0.0, 100.0, 200.0],
            rotate: 90,
        };
        assert_eq!(
            g.displayed(),
            PageSize {
                width: 200.0,
                height: 100.0
            }
        );
        assert_eq!(apply(g.to_user(), 0.0, 100.0), (0.0, 0.0));
        assert_eq!(apply(g.to_user(), 200.0, 100.0), (0.0, 200.0));
        let g = Geometry {
            crop: [10.0, 20.0, 110.0, 220.0],
            rotate: 180,
        };
        assert_eq!(apply(g.to_user(), 0.0, 0.0), (110.0, 220.0));
        let g = Geometry {
            crop: [0.0, 0.0, 100.0, 200.0],
            rotate: 270,
        };
        assert_eq!(apply(g.to_user(), 0.0, 0.0), (0.0, 200.0));
        assert_eq!(apply(g.to_user(), 200.0, 100.0), (100.0, 0.0));
    }

    #[test]
    fn compose_stamps_and_appends() {
        let pdf = sample(&[
            ([0.0, 0.0, 612.0, 792.0], 0),
            ([0.0, 0.0, 612.0, 792.0], 90),
        ]);
        let overlay = sample(&[([0.0, 0.0, 792.0, 612.0], 0)]);
        let extra = sample(&[([0.0, 0.0, 595.0, 842.0], 0)]);
        let out = compose(
            &pdf,
            &[Overlay {
                page: 2,
                pdf: overlay,
            }],
            &[&extra],
        )
        .unwrap();
        let got = inspect(&out).unwrap();
        assert_eq!(got.pages.len(), 3);
        assert_eq!(
            got.pages[2],
            PageSize {
                width: 595.0,
                height: 842.0
            }
        );
        let doc = Document::load_mem(&out).unwrap();
        let page2 = doc.get_pages()[&2];
        let content = String::from_utf8_lossy(&doc.get_page_content(page2)).into_owned();
        assert!(content.starts_with("q\n"), "{content}");
        assert!(content.contains("/HxSign0 Do"), "{content}");
        assert!(content.contains("0 1 -1 0 612 0 cm"), "{content}");
    }
}
