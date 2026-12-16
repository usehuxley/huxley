//! Reports (ADR-133): documents designed in Huxley and rendered as PDFs,
//! from analytics queries and records.
//!
//! A report renders in three steps: its template (the designer's blocks
//! compiled, or written by hand) renders with minijinja to report markup
//! ([`template`]); the markup is parsed ([`markup`]) and laid out on pages
//! ([`layout`], [`chart`]); the pages are written as a PDF ([`pdf`]).
//! Reports and report blocks are engine items with drafts and published
//! versions ([`store`]); built-in reports ([`builtin`]) reproduce the
//! invoice, quote, purchase order and business review PDFs. Dashboard
//! PDFs ([`dashboard`]) are drawn with the same pieces: the grid's
//! widgets as charts, and code visuals' SVG as shapes ([`svgdraw`]).

pub mod builtin;
pub mod builtin_dashboards;
pub mod chart;
pub mod compile;
pub mod dashboard;
pub mod doc;
pub mod image;
pub mod layout;
pub mod markup;
pub mod params;
pub mod pdf;
pub mod records;
pub mod review;
pub mod run;
pub mod store;
pub mod svg;
pub mod svgcode;
pub mod svgdraw;
pub mod template;

/// The bundled fonts and their metrics (shared with dashboard exports and
/// asset labels).
pub use huxley_pdf_fonts as fonts;

use std::collections::BTreeMap;

pub use doc::{Block, RecordKind, ReportBlockSpec, ReportSpec};
use serde_json::Value as Json;

/// Why a report didn't render.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RenderError {
    /// The template (or report block `name`) failed at `line`.
    #[error("{}{}{message}", name.as_ref().map(|n| format!("report block {n}: ")).unwrap_or_default(), line.map(|l| format!("line {l}: ")).unwrap_or_default())]
    Template {
        name: Option<String>,
        line: Option<usize>,
        message: String,
    },
    /// The markup the template wrote is wrong at `line` (of the markup).
    #[error("in the rendered markup, line {line}: {message}")]
    Markup { line: usize, message: String },
    /// Too large or too long.
    #[error("{0}")]
    Limit(String),
}

/// A rendered report.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub pdf: Vec<u8>,
    pub pages: usize,
}

/// Renders a template with `context` to a PDF on `page`. `blocks` are the
/// report blocks it may include (key → template).
///
/// # Errors
/// Where the template or its markup went wrong, or a limit.
pub fn render(
    template: &str,
    blocks: &BTreeMap<String, String>,
    context: &Json,
    page: layout::PageSetup,
    title: &str,
) -> Result<Rendered, RenderError> {
    let markup = template::render(template, blocks, context)?;
    render_markup(&markup, page, title)
}

/// Lays out and writes markup as a PDF.
///
/// # Errors
/// Where the markup is wrong, or a limit.
pub fn render_markup(
    markup: &str,
    page: layout::PageSetup,
    title: &str,
) -> Result<Rendered, RenderError> {
    let doc = lay_out(markup, page, title)?;
    Ok(Rendered {
        pages: doc.pages.len(),
        pdf: pdf::write(&doc),
    })
}

/// Lays out markup on pages.
///
/// # Errors
/// Where the markup is wrong, or a limit.
pub fn lay_out(
    markup: &str,
    page: layout::PageSetup,
    title: &str,
) -> Result<pdf::Document, RenderError> {
    let root = markup::parse(markup).map_err(|e| RenderError::Markup {
        line: e.line,
        message: e.message,
    })?;
    let doc = layout::layout(&root, page, title).map_err(|e| {
        if e.message.contains("pages") && e.message.contains("longer") {
            RenderError::Limit(e.message)
        } else {
            RenderError::Markup {
                line: e.line,
                message: e.message,
            }
        }
    })?;
    Ok(doc)
}
