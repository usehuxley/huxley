//! The fonts Huxley's PDFs print with (reports, dashboard exports and asset
//! labels): Noto Sans and Noto Sans Mono, regular and bold, bundled in
//! `fonts/` (SIL Open Font License, see `fonts/OFL.txt`) and embedded in
//! each PDF as a subset of the glyphs it uses ([`embed`]). They cover Latin
//! (with Latin Extended and Vietnamese), Greek and Cyrillic, plus common
//! punctuation, currency signs, arrows and math operators; other characters
//! print as the `.notdef` box. Italic is the upright face slanted, as
//! Helvetica-Oblique was. Text is measured with each face's advance widths
//! ([`width`], [`fit`]).

pub mod embed;
mod face;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use embed::{Embedding, Usage, resource};
pub use face::{Face, Family, Font, ITALIC_SHEAR, faces, fit, number_of_glyphs, width};
