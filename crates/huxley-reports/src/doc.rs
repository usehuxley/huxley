//! A report's document (its spec, ADR-133): the page, parameters, data
//! queries and either the designer's blocks or a hand-written template. A
//! report block's spec is just the blocks or template.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use utoipa::ToSchema;

use crate::layout::PageSetup;

/// Longest template, and longest spec as JSON, in bytes.
pub const MAX_TEMPLATE_BYTES: usize = 256 * 1024;
/// Most data queries a report may have.
pub const MAX_QUERIES: usize = 20;
/// Most parameters a report may have.
pub const MAX_PARAMETERS: usize = 20;
/// How deep blocks may nest.
const MAX_DEPTH: usize = 12;

/// The kinds of record a report can be the PDF of.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Invoice,
    Quote,
    PurchaseOrder,
    BusinessReview,
    Ticket,
    Agreement,
    Policy,
}

impl RecordKind {
    pub const ALL: [Self; 7] = [
        Self::Invoice,
        Self::Quote,
        Self::PurchaseOrder,
        Self::BusinessReview,
        Self::Ticket,
        Self::Agreement,
        Self::Policy,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Invoice => "invoice",
            Self::Quote => "quote",
            Self::PurchaseOrder => "purchase_order",
            Self::BusinessReview => "business_review",
            Self::Ticket => "ticket",
            Self::Agreement => "agreement",
            Self::Policy => "policy",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Invoice => "Invoice",
            Self::Quote => "Quote",
            Self::PurchaseOrder => "Purchase order",
            Self::BusinessReview => "Business review",
            Self::Ticket => "Ticket",
            Self::Agreement => "Agreement",
            Self::Policy => "Policy",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

impl TryFrom<String> for RecordKind {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or_else(|| format!("unknown record kind {value:?}"))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaperSize {
    #[default]
    A4,
    Letter,
    Legal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

/// The paper.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = ReportPage)]
pub struct PageSpec {
    #[serde(default)]
    pub size: PaperSize,
    #[serde(default)]
    pub orientation: Orientation,
    /// Points on each side (default 40, about 14 mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
}

impl PageSpec {
    pub fn setup(&self) -> PageSetup {
        let (w, h) = match self.size {
            PaperSize::A4 => (595.0, 842.0),
            PaperSize::Letter => (612.0, 792.0),
            PaperSize::Legal => (612.0, 1008.0),
        };
        let (width, height) = match self.orientation {
            Orientation::Portrait => (w, h),
            Orientation::Landscape => (h, w),
        };
        PageSetup {
            width,
            height,
            margin: self.margin.unwrap_or(40.0).clamp(10.0, 144.0),
            appended: 0,
        }
    }
}

/// What a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParameterType {
    Text,
    Number,
    Boolean,
    /// `YYYY-MM-DD`.
    Date,
    /// A named range, e.g. `last_month`.
    Range,
    /// An organization's id.
    Org,
}

/// A value given when the report is rendered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = ReportParameter)]
pub struct Parameter {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "type")]
    pub kind: ParameterType,
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub default: Json,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

/// How text looks (each unset: as around it).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = ReportTextStyle)]
pub struct TextStyle {
    /// `left`, `center` or `right`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// `sans` or `mono`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
}

/// A table column: its heading and the text of each cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = ReportTableColumn)]
pub struct TableColumn {
    #[serde(default)]
    pub label: String,
    /// The cell, e.g. `{{ row.amount | money(record.currency) }}`.
    pub value: String,
    /// Relative width (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
}

/// One of a `columns` block's columns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = ReportColumn)]
pub struct Column {
    /// Relative width (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default)]
    #[schema(no_recursion)]
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    #[default]
    Bar,
    Line,
    Pie,
}

/// A designer block. Text fields are minijinja: `{{ … }}` for values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[schema(as = ReportBlockNode)]
pub enum Block {
    Heading {
        text: String,
        /// 1 to 3 (default 1).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<TextStyle>,
    },
    /// A paragraph. `**bold**` works; new lines are kept.
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<TextStyle>,
    },
    /// A row per item of `source` (e.g. `record.lines`, `data.tickets`),
    /// each item as `row`.
    Table {
        source: String,
        columns: Vec<TableColumn>,
        /// The heading row (default: shown).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        header: Option<bool>,
        /// `rows` (default), `grid` or `none`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        border: Option<String>,
        /// A `#rrggbb` background for every other row.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stripe: Option<String>,
        /// Shown when `source` is empty.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<TextStyle>,
    },
    /// A chart with a point per item of `source` (as `row`).
    Chart {
        #[serde(default)]
        chart: ChartKind,
        source: String,
        label: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
    },
    /// A PNG or JPEG: a `data:` URL, or e.g. `{{ brand.logo }}`.
    Image {
        src: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        /// Left out, rather than an error, when the image can't be used
        /// (e.g. no logo, or an SVG one).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
    },
    Columns {
        columns: Vec<Column>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<f64>,
    },
    /// A group of blocks: shown only `if` its condition holds, repeated
    /// for each item of `repeat` (as `as`, default `item`), in a box.
    Section {
        #[serde(default, rename = "if", skip_serializing_if = "Option::is_none")]
        when: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repeat: Option<String>,
        #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        border: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        padding: Option<f64>,
        /// Kept on one page if it fits.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep_together: bool,
        #[serde(default)]
        #[schema(no_recursion)]
        blocks: Vec<Block>,
    },
    Spacer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
    },
    Divider {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    PageBreak,
    /// "Page 2 of 5": `{page}` and `{pages}` in `format`.
    PageNumber {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<TextStyle>,
    },
    /// On every page (top level only).
    Header {
        #[serde(default)]
        #[schema(no_recursion)]
        blocks: Vec<Block>,
    },
    Footer {
        #[serde(default)]
        #[schema(no_recursion)]
        blocks: Vec<Block>,
    },
    /// A report block, by key.
    Block {
        key: String,
    },
    /// Report markup (a template), as is.
    Markup {
        content: String,
    },
}

/// A report's spec.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportSpec {
    /// The record kind this is the PDF of (none: a data report).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<RecordKind>,
    #[serde(default)]
    pub page: PageSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<Parameter>,
    /// Analytics queries by name (as a dashboard widget's), whose strings
    /// may use `{{ params.… }}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(value_type = Object)]
    pub data: BTreeMap<String, Json>,
    /// The designer's blocks…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Block>>,
    /// …or a template (code mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

/// A report block's spec: blocks or a template.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportBlockSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Block>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

/// A problem with a spec: where (a JSON pointer) and what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecProblem {
    pub at: String,
    pub message: String,
}

fn problem(at: impl Into<String>, message: impl Into<String>) -> SpecProblem {
    SpecProblem {
        at: at.into(),
        message: message.into(),
    }
}

pub fn valid_key(key: &str) -> bool {
    key.len() <= 64
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An expression (`source`, `if`, `repeat`): it's put into the template as
/// is, so it may not hold delimiters.
fn check_expr(at: &str, expr: &str) -> Result<(), SpecProblem> {
    let e = expr.trim();
    if e.is_empty() {
        return Err(problem(at, "is empty"));
    }
    if ["{{", "}}", "{%", "%}", "{#", "#}"]
        .iter()
        .any(|d| e.contains(d))
    {
        return Err(problem(
            at,
            "is an expression, e.g. record.lines (no {{ }})",
        ));
    }
    Ok(())
}

fn check_align(at: &str, align: Option<&String>) -> Result<(), SpecProblem> {
    match align.map(String::as_str) {
        None | Some("left" | "center" | "right") => Ok(()),
        Some(_) => Err(problem(at, "left, center or right")),
    }
}

fn check_color(at: &str, color: Option<&String>) -> Result<(), SpecProblem> {
    match color {
        Some(c) if crate::pdf::Rgb::parse(c).is_none() => Err(problem(at, "a #rrggbb color")),
        _ => Ok(()),
    }
}

fn check_style(at: &str, style: Option<&TextStyle>) -> Result<(), SpecProblem> {
    let Some(s) = style else { return Ok(()) };
    check_align(&format!("{at}/align"), s.align.as_ref())?;
    check_color(&format!("{at}/color"), s.color.as_ref())?;
    if s.size.is_some_and(|z| !(4.0..=72.0).contains(&z)) {
        return Err(problem(format!("{at}/size"), "4 to 72"));
    }
    if s.font
        .as_deref()
        .is_some_and(|f| f != "sans" && f != "mono")
    {
        return Err(problem(format!("{at}/font"), "sans or mono"));
    }
    Ok(())
}

/// Checks blocks: their fields, and that headers and footers are only at
/// the top level.
///
/// # Errors
/// The first problem, with its place.
pub fn check_blocks(at: &str, blocks: &[Block], depth: usize) -> Result<(), SpecProblem> {
    if depth > MAX_DEPTH {
        return Err(problem(at, "blocks nest too deeply"));
    }
    for (i, b) in blocks.iter().enumerate() {
        let here = format!("{at}/{i}");
        match b {
            Block::Heading { level, style, .. } => {
                if level.is_some_and(|l| !(1..=3).contains(&l)) {
                    return Err(problem(format!("{here}/level"), "1, 2 or 3"));
                }
                check_style(&format!("{here}/style"), style.as_ref())?;
            }
            Block::Text { style, .. } | Block::PageNumber { style, .. } => {
                check_style(&format!("{here}/style"), style.as_ref())?;
            }
            Block::Table {
                source,
                columns,
                border,
                stripe,
                style,
                ..
            } => {
                check_expr(&format!("{here}/source"), source)?;
                if columns.is_empty() {
                    return Err(problem(format!("{here}/columns"), "needs a column"));
                }
                for (c, col) in columns.iter().enumerate() {
                    check_align(&format!("{here}/columns/{c}/align"), col.align.as_ref())?;
                    if col.width.is_some_and(|w| w <= 0.0 || !w.is_finite()) {
                        return Err(problem(format!("{here}/columns/{c}/width"), "more than 0"));
                    }
                }
                if border
                    .as_deref()
                    .is_some_and(|b| !matches!(b, "rows" | "grid" | "none"))
                {
                    return Err(problem(format!("{here}/border"), "rows, grid or none"));
                }
                check_color(&format!("{here}/stripe"), stripe.as_ref())?;
                check_style(&format!("{here}/style"), style.as_ref())?;
            }
            Block::Chart { source, .. } => check_expr(&format!("{here}/source"), source)?,
            Block::Image { align, .. } => check_align(&format!("{here}/align"), align.as_ref())?,
            Block::Columns { columns, .. } => {
                if columns.is_empty() {
                    return Err(problem(format!("{here}/columns"), "needs a column"));
                }
                for (c, col) in columns.iter().enumerate() {
                    check_blocks(
                        &format!("{here}/columns/{c}/blocks"),
                        &col.blocks,
                        depth + 1,
                    )?;
                }
            }
            Block::Section {
                when,
                repeat,
                name,
                background,
                border,
                blocks,
                ..
            } => {
                if let Some(w) = when {
                    check_expr(&format!("{here}/if"), w)?;
                }
                if let Some(r) = repeat {
                    check_expr(&format!("{here}/repeat"), r)?;
                }
                if name.as_deref().is_some_and(|n| !valid_name(n)) {
                    return Err(problem(format!("{here}/as"), "a name like item"));
                }
                check_color(&format!("{here}/background"), background.as_ref())?;
                check_color(&format!("{here}/border"), border.as_ref())?;
                check_blocks(&format!("{here}/blocks"), blocks, depth + 1)?;
            }
            Block::Divider { color } => check_color(&format!("{here}/color"), color.as_ref())?,
            Block::Header { blocks } | Block::Footer { blocks } => {
                if depth > 0 {
                    return Err(problem(here, "headers and footers belong at the top level"));
                }
                check_blocks(&format!("{here}/blocks"), blocks, depth + 1)?;
            }
            Block::Block { key } => {
                if !valid_key(key) {
                    return Err(problem(format!("{here}/key"), "a report block's key"));
                }
            }
            Block::Spacer { .. } | Block::PageBreak | Block::Markup { .. } => {}
        }
    }
    Ok(())
}

fn check_body(blocks: Option<&Vec<Block>>, template: Option<&String>) -> Result<(), SpecProblem> {
    match (blocks, template) {
        (Some(_), Some(_)) => Err(problem("/template", "use blocks or a template, not both")),
        (None, None) => Err(problem("/blocks", "add blocks (or a template)")),
        (Some(b), None) => check_blocks("/blocks", b, 0),
        (None, Some(t)) => {
            if t.len() > MAX_TEMPLATE_BYTES {
                Err(problem("/template", "at most 256 KB"))
            } else {
                Ok(())
            }
        }
    }
}

impl ReportSpec {
    /// Checks the spec (not its template's syntax: see
    /// [`crate::template::check`]).
    ///
    /// # Errors
    /// The first problem, with its place.
    pub fn check(&self) -> Result<(), SpecProblem> {
        if serde_json::to_vec(self).map_or(true, |v| v.len() > MAX_TEMPLATE_BYTES * 2) {
            return Err(problem("", "the report is larger than 512 KB"));
        }
        if self.parameters.len() > MAX_PARAMETERS {
            return Err(problem("/parameters", "at most 20"));
        }
        for (i, p) in self.parameters.iter().enumerate() {
            if !valid_name(&p.key) {
                return Err(problem(
                    format!("/parameters/{i}/key"),
                    "letters, digits and underscores",
                ));
            }
            if self.parameters[..i].iter().any(|q| q.key == p.key) {
                return Err(problem(format!("/parameters/{i}/key"), "used twice"));
            }
            if !p.default.is_null() {
                crate::params::coerce(p, &p.default)
                    .map_err(|m| problem(format!("/parameters/{i}/default"), m))?;
            }
        }
        if self.data.len() > MAX_QUERIES {
            return Err(problem("/data", "at most 20 queries"));
        }
        for (name, q) in &self.data {
            if !valid_name(name) {
                return Err(problem(
                    format!("/data/{name}"),
                    "names are letters, digits and underscores",
                ));
            }
            if q.get("source").and_then(Json::as_str).is_none() {
                return Err(problem(format!("/data/{name}/source"), "is missing"));
            }
        }
        if self
            .page
            .margin
            .is_some_and(|m| !(10.0..=144.0).contains(&m))
        {
            return Err(problem("/page/margin", "10 to 144 points"));
        }
        check_body(self.blocks.as_ref(), self.template.as_ref())
    }

    /// The template: the blocks compiled, or the hand-written one.
    pub fn template(&self) -> String {
        match (&self.template, &self.blocks) {
            (Some(t), _) => t.clone(),
            (None, Some(b)) => crate::compile::compile(b),
            (None, None) => String::new(),
        }
    }
}

impl ReportBlockSpec {
    /// # Errors
    /// The first problem, with its place.
    pub fn check(&self) -> Result<(), SpecProblem> {
        check_body(self.blocks.as_ref(), self.template.as_ref())?;
        if let Some(b) = &self.blocks
            && b.iter()
                .any(|b| matches!(b, Block::Header { .. } | Block::Footer { .. }))
        {
            return Err(problem(
                "/blocks",
                "a report block can't hold a header or footer: put it in the report's",
            ));
        }
        Ok(())
    }

    pub fn template(&self) -> String {
        match (&self.template, &self.blocks) {
            (Some(t), _) => t.clone(),
            (None, Some(b)) => crate::compile::compile_fragment(b),
            (None, None) => String::new(),
        }
    }
}

/// The report blocks the blocks include directly (`block` blocks), and any
/// `include "block:<key>"` in templates and markup.
pub fn included(blocks: Option<&Vec<Block>>, template: Option<&String>) -> Vec<String> {
    let mut out = Vec::new();
    let text = match (template, blocks) {
        (Some(t), _) => t.clone(),
        (None, Some(b)) => crate::compile::compile_fragment(b),
        (None, None) => String::new(),
    };
    for part in text.split("block:").skip(1) {
        let key: String = part
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
            .collect();
        if valid_key(&key) && !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_read_from_yaml_and_are_checked() {
        let spec: ReportSpec = serde_saphyr::from_str(
            "record: invoice\npage: { size: letter, orientation: landscape }\nblocks:\n  - { type: heading, text: Hi }\n  - type: table\n    source: record.lines\n    columns: [{ label: Item, value: '{{ row.description }}' }]\n",
        )
        .unwrap();
        assert_eq!(spec.record, Some(RecordKind::Invoice));
        assert!((spec.page.setup().width - 792.0).abs() < f64::EPSILON);
        spec.check().unwrap();

        let bad: ReportSpec = serde_saphyr::from_str(
            "blocks:\n  - type: section\n    blocks: [{ type: header, blocks: [] }]\n",
        )
        .unwrap();
        assert_eq!(bad.check().unwrap_err().at, "/blocks/0/blocks/0");
        let bad: ReportSpec = serde_saphyr::from_str(
            "blocks:\n  - { type: table, source: '{{ x }}', columns: [] }\n",
        )
        .unwrap();
        assert_eq!(bad.check().unwrap_err().at, "/blocks/0/source");
        assert!(ReportSpec::default().check().is_err());
        assert!(serde_json::from_str::<ReportSpec>(r#"{"blocks": [{"type": "nope"}]}"#).is_err());
    }

    #[test]
    fn included_blocks_are_found() {
        let blocks = vec![
            Block::Block {
                key: "company-header".into(),
            },
            Block::Markup {
                content: "{% include \"block:cover\" %}".into(),
            },
        ];
        assert_eq!(
            included(Some(&blocks), None),
            vec!["company-header", "cover"]
        );
    }
}
