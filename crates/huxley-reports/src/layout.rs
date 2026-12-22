//! Laying report markup out on pages. Each block element becomes one or
//! more *slices*: strips the full content width, with what to draw on
//! them, that are stacked down pages. A paragraph is a slice per line and
//! a table a slice per row, so both break across pages; a table's header
//! rows repeat at the top of each page it continues on. The page header
//! and footer are laid out once and drawn on every page, with the page
//! number and count filled in at the end.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_lines
)]

use std::rc::Rc;

use crate::fonts::{self, Family, Font};
use crate::markup::{Element, MarkupError, Node};
use crate::pdf::{Document, Image, Op, Rgb, Stroke};

/// Most pages a report may have.
pub const MAX_PAGES: usize = 500;
/// Most images a report may hold.
const MAX_IMAGES: usize = 100;

/// Placeholders for the page number and count, replaced per page.
const PAGE_NUMBER: char = '\u{e000}';
const PAGE_COUNT: char = '\u{e001}';

/// Paper sizes, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSetup {
    pub width: f64,
    pub height: f64,
    pub margin: f64,
    /// Pages added after this document (a signature page), counted in
    /// "Page 1 of n".
    pub appended: usize,
}

impl PageSetup {
    pub const A4: Self = Self {
        width: 595.0,
        height: 842.0,
        margin: 40.0,
        appended: 0,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Style {
    font: Font,
    size: f64,
    color: Rgb,
    align: Align,
}

impl Style {
    fn line_height(self) -> f64 {
        self.size * 1.3
    }
}

/// A strip of the page: what to draw, from its top left.
#[derive(Debug, Clone, Default)]
struct Slice {
    height: f64,
    ops: Vec<Op>,
    /// Start a new page before it.
    page_break: bool,
    /// The table header rows to repeat above it on a new page.
    repeat: Option<Rc<Vec<Slice>>>,
}

impl Slice {
    fn space(height: f64) -> Self {
        Self {
            height,
            ..Self::default()
        }
    }
}

struct Ctx {
    images: Vec<Image>,
}

type Result<T> = std::result::Result<T, MarkupError>;

fn fail(el: &Element, message: impl Into<String>) -> MarkupError {
    MarkupError {
        line: el.line,
        message: message.into(),
    }
}

fn number(el: &Element, name: &str) -> Result<Option<f64>> {
    match el.attr(name).map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => v
            .trim_end_matches("pt")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .map(Some)
            .ok_or_else(|| fail(el, format!("{name}=\"{v}\" isn't a number"))),
    }
}

fn flag(el: &Element, name: &str) -> Option<bool> {
    el.attr(name)
        .map(|v| !matches!(v.trim(), "false" | "no" | "0"))
}

fn color(el: &Element, name: &str) -> Result<Option<Rgb>> {
    match el.attr(name).map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => Rgb::parse(v)
            .map(Some)
            .ok_or_else(|| fail(el, format!("{name}=\"{v}\" isn't a #rrggbb color"))),
    }
}

/// The style for an element's content: its attributes over the parent's.
fn styled(el: &Element, parent: Style) -> Result<Style> {
    let mut s = parent;
    if let Some(size) = number(el, "size")? {
        s.size = size.clamp(4.0, 72.0);
    }
    if let Some(c) = color(el, "color")? {
        s.color = c;
    }
    if let Some(b) = flag(el, "bold") {
        s.font.bold = b;
    }
    if let Some(i) = flag(el, "italic") {
        s.font.italic = i;
    }
    match el.attr("font") {
        None => {}
        Some("sans") => s.font.family = Family::Sans,
        Some("mono") => s.font.family = Family::Mono,
        Some(other) => return Err(fail(el, format!("font=\"{other}\": sans or mono"))),
    }
    match el.attr("align") {
        None => {}
        Some("left") => s.align = Align::Left,
        Some("center") => s.align = Align::Center,
        Some("right") => s.align = Align::Right,
        Some(other) => {
            return Err(fail(
                el,
                format!("align=\"{other}\": left, center or right"),
            ));
        }
    }
    Ok(s)
}

// ---- inline text ----

#[derive(Debug, Clone)]
enum Piece {
    Word(Style, String),
    Space(Style),
    Break,
}

fn is_inline(node: &Node) -> bool {
    match node {
        Node::Text(_) => true,
        Node::Element(e) => crate::markup::ELEMENTS
            .iter()
            .any(|(n, inline)| *inline && *n == e.name),
    }
}

fn pieces(nodes: &[Node], style: Style, out: &mut Vec<Piece>) -> Result<()> {
    for node in nodes {
        match node {
            Node::Text(text) => {
                let mut word = String::new();
                for c in text.chars() {
                    if c.is_whitespace() && c != '\u{a0}' {
                        if !word.is_empty() {
                            out.push(Piece::Word(style, std::mem::take(&mut word)));
                        }
                        if !matches!(out.last(), Some(Piece::Space(_))) {
                            out.push(Piece::Space(style));
                        }
                    } else {
                        word.push(c);
                    }
                }
                if !word.is_empty() {
                    out.push(Piece::Word(style, word));
                }
            }
            Node::Element(el) => match el.name.as_str() {
                "br" => out.push(Piece::Break),
                "page-number" => out.push(Piece::Word(style, PAGE_NUMBER.to_string())),
                "page-count" => out.push(Piece::Word(style, PAGE_COUNT.to_string())),
                "b" => {
                    let mut s = styled(el, style)?;
                    s.font.bold = true;
                    pieces(&el.children, s, out)?;
                }
                "i" => {
                    let mut s = styled(el, style)?;
                    s.font.italic = true;
                    pieces(&el.children, s, out)?;
                }
                "span" => pieces(&el.children, styled(el, style)?, out)?,
                other => {
                    return Err(fail(el, format!("<{other}> can't be inside text")));
                }
            },
        }
    }
    Ok(())
}

fn measure(style: Style, text: &str) -> f64 {
    // Placeholders measure as two digits.
    let shown = text.replace([PAGE_NUMBER, PAGE_COUNT], "00");
    fonts::width(style.font, style.size, &shown)
}

/// A laid-out line: its segments (style, x, text) and width.
struct Line {
    segments: Vec<(Style, f64, String)>,
    width: f64,
    height: f64,
    ascent: f64,
}

fn break_lines(pieces: &[Piece], width: f64, base: Style) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut current = Line {
        segments: Vec::new(),
        width: 0.0,
        height: 0.0,
        ascent: 0.0,
    };
    let mut pending_space: Option<Style> = None;
    let finish = |current: &mut Line, lines: &mut Vec<Line>| {
        if current.height == 0.0 {
            current.height = base.line_height();
            current.ascent = base.size;
        }
        lines.push(std::mem::replace(
            current,
            Line {
                segments: Vec::new(),
                width: 0.0,
                height: 0.0,
                ascent: 0.0,
            },
        ));
    };
    let add = |current: &mut Line, style: Style, text: &str, w: f64| {
        current.height = current.height.max(style.line_height());
        current.ascent = current.ascent.max(style.size);
        if let Some(last) = current.segments.last_mut()
            && last.0 == style
        {
            last.2.push_str(text);
        } else {
            current
                .segments
                .push((style, current.width, text.to_owned()));
        }
        current.width += w;
    };
    for piece in pieces {
        match piece {
            Piece::Break => {
                pending_space = None;
                finish(&mut current, &mut lines);
            }
            Piece::Space(style) => {
                if !current.segments.is_empty() {
                    pending_space = Some(*style);
                }
            }
            Piece::Word(style, word) => {
                let space_w = pending_space.map_or(0.0, |s| measure(s, " "));
                let w = measure(*style, word);
                if !current.segments.is_empty() && current.width + space_w + w > width {
                    finish(&mut current, &mut lines);
                    pending_space = None;
                }
                if let Some(s) = pending_space.take() {
                    add(&mut current, s, " ", space_w);
                }
                if w <= width || !current.segments.is_empty() {
                    add(&mut current, *style, word, w);
                } else {
                    // Longer than a line: broken where it must be.
                    let mut part = String::new();
                    for c in word.chars() {
                        let mut next = part.clone();
                        next.push(c);
                        if !part.is_empty() && measure(*style, &next) > width {
                            let pw = measure(*style, &part);
                            add(&mut current, *style, &part, pw);
                            finish(&mut current, &mut lines);
                            part = c.to_string();
                        } else {
                            part = next;
                        }
                    }
                    let pw = measure(*style, &part);
                    add(&mut current, *style, &part, pw);
                }
            }
        }
    }
    if !current.segments.is_empty() || lines.is_empty() {
        finish(&mut current, &mut lines);
    }
    lines
}

/// Inline content as a slice per line.
fn paragraph(nodes: &[Node], style: Style, width: f64) -> Result<Vec<Slice>> {
    let mut ps = Vec::new();
    pieces(nodes, style, &mut ps)?;
    // Spaces at the start and end don't count.
    while matches!(ps.first(), Some(Piece::Space(_))) {
        ps.remove(0);
    }
    while matches!(ps.last(), Some(Piece::Space(_))) {
        ps.pop();
    }
    if ps.is_empty() {
        return Ok(Vec::new());
    }
    Ok(break_lines(&ps, width, style)
        .into_iter()
        .map(|line| {
            let offset = match style.align {
                Align::Left => 0.0,
                Align::Center => (width - line.width) / 2.0,
                Align::Right => width - line.width,
            }
            .max(0.0);
            let baseline = line.ascent + (line.height - line.ascent) * 0.35;
            Slice {
                height: line.height,
                ops: line
                    .segments
                    .into_iter()
                    .filter(|(_, _, t)| !t.trim().is_empty())
                    .map(|(s, x, text)| Op::Text {
                        x: offset + x,
                        y: baseline,
                        font: s.font,
                        size: s.size,
                        color: s.color,
                        text,
                    })
                    .collect(),
                ..Slice::default()
            }
        })
        .collect())
}

// ---- blocks ----

fn stack(slices: Vec<Slice>) -> Slice {
    let mut out = Slice::default();
    for s in slices {
        out.ops
            .extend(s.ops.iter().map(|op| op.shifted(0.0, out.height)));
        out.height += s.height;
    }
    out
}

fn margins(el: &Element, slices: &mut Vec<Slice>, before: f64, after: f64) -> Result<()> {
    let before = number(el, "margin-top")?.unwrap_or(before);
    let after = number(el, "margin-bottom")?.unwrap_or(after);
    if before > 0.0 {
        slices.insert(0, Slice::space(before));
    }
    if after > 0.0 {
        slices.push(Slice::space(after));
    }
    Ok(())
}

/// An element's children, block by block (inline runs become paragraphs).
fn blocks(nodes: &[Node], style: Style, width: f64, ctx: &mut Ctx) -> Result<Vec<Slice>> {
    let mut out = Vec::new();
    let mut inline: Vec<Node> = Vec::new();
    for node in nodes {
        if is_inline(node) {
            inline.push(node.clone());
            continue;
        }
        if !inline.is_empty() {
            out.extend(paragraph(&std::mem::take(&mut inline), style, width)?);
        }
        if let Node::Element(el) = node {
            out.extend(block(el, style, width, ctx)?);
        }
    }
    if !inline.is_empty() {
        out.extend(paragraph(&inline, style, width)?);
    }
    Ok(out)
}

fn block(el: &Element, parent: Style, width: f64, ctx: &mut Ctx) -> Result<Vec<Slice>> {
    let style = styled(el, parent)?;
    let mut slices = match el.name.as_str() {
        "h1" | "h2" | "h3" => {
            let (size, before, after) = match el.name.as_str() {
                "h1" => (18.0, 4.0, 8.0),
                "h2" => (14.0, 12.0, 4.0),
                _ => (11.0, 8.0, 2.0),
            };
            let mut s = style;
            if el.attr("size").is_none() {
                s.size = size;
            }
            if el.attr("bold").is_none() {
                s.font.bold = true;
            }
            let mut lines = paragraph(&el.children, s, width)?;
            margins(el, &mut lines, before, after)?;
            lines
        }
        "p" => {
            let mut lines = blocks(&el.children, style, width, ctx)?;
            margins(el, &mut lines, 0.0, style.size * 0.5)?;
            lines
        }
        "div" => div(el, style, width, ctx)?,
        "table" => table(el, style, width, ctx)?,
        "img" => vec![image(el, style, width, ctx)?],
        "chart" => {
            let (height, ops) = crate::chart::chart(el, style.size, width)?;
            let mut s = vec![Slice {
                height,
                ops,
                ..Slice::default()
            }];
            margins(el, &mut s, 4.0, 8.0)?;
            s
        }
        "columns" => columns(el, style, width, ctx)?,
        "hr" => {
            let c = color(el, "color")?.unwrap_or(Rgb(0.8, 0.8, 0.8));
            let w = number(el, "thickness")?.unwrap_or(0.5);
            let mut s = vec![Slice {
                height: w,
                ops: vec![Op::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: width,
                    h: w,
                    fill: Some(c),
                    stroke: None,
                }],
                ..Slice::default()
            }];
            margins(el, &mut s, 6.0, 6.0)?;
            s
        }
        "spacer" => vec![Slice::space(number(el, "height")?.unwrap_or(12.0))],
        "page-break" => vec![Slice {
            page_break: true,
            ..Slice::default()
        }],
        "header" | "footer" => {
            return Err(fail(
                el,
                format!("<{}> belongs at the top level of the report", el.name),
            ));
        }
        "report" => blocks(&el.children, style, width, ctx)?,
        other => {
            return Err(fail(
                el,
                format!("<{other}> can't be here (it belongs inside another element)"),
            ));
        }
    };
    if el.name == "report" {
        return Ok(slices);
    }
    if flag(el, "keep-together") == Some(true) && slices.len() > 1 {
        slices = vec![stack(slices)];
    }
    Ok(slices)
}

fn div(el: &Element, style: Style, width: f64, ctx: &mut Ctx) -> Result<Vec<Slice>> {
    let padding = number(el, "padding")?.unwrap_or(0.0).min(width / 3.0);
    let background = color(el, "background")?;
    let border = color(el, "border")?;
    let inner = blocks(&el.children, style, width - 2.0 * padding, ctx)?;
    let mut slices: Vec<Slice> = Vec::with_capacity(inner.len() + 2);
    if padding > 0.0 {
        slices.push(Slice::space(padding));
    }
    for s in inner {
        slices.push(Slice {
            ops: s.ops.iter().map(|op| op.shifted(padding, 0.0)).collect(),
            ..s
        });
    }
    if padding > 0.0 {
        slices.push(Slice::space(padding));
    }
    if flag(el, "keep-together") == Some(true) && slices.len() > 1 {
        slices = vec![stack(slices)];
    }
    if background.is_some() || border.is_some() {
        let last = slices.len().saturating_sub(1);
        for (i, s) in slices.iter_mut().enumerate() {
            let mut decor = Vec::new();
            if let Some(bg) = background {
                decor.push(Op::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: width,
                    h: s.height,
                    fill: Some(bg),
                    stroke: None,
                });
            }
            if let Some(b) = border {
                let line = |x1: f64, y1: f64, x2: f64, y2: f64| Op::Path {
                    points: vec![(x1, y1), (x2, y2)],
                    closed: false,
                    fill: None,
                    stroke: Some(Stroke {
                        color: b,
                        width: 0.75,
                    }),
                };
                decor.push(line(0.0, 0.0, 0.0, s.height));
                decor.push(line(width, 0.0, width, s.height));
                if i == 0 {
                    decor.push(line(0.0, 0.0, width, 0.0));
                }
                if i == last {
                    decor.push(line(0.0, s.height, width, s.height));
                }
            }
            decor.append(&mut s.ops);
            s.ops = decor;
        }
    }
    margins(el, &mut slices, 0.0, 6.0)?;
    Ok(slices)
}

fn weights(el: &Element, attr: &str, count: usize) -> Result<Vec<f64>> {
    let given: Vec<f64> = match el.attr(attr) {
        None => Vec::new(),
        Some(v) => v
            .split(',')
            .map(|w| w.trim().parse::<f64>().ok().filter(|n| *n > 0.0))
            .collect::<Option<_>>()
            .ok_or_else(|| fail(el, format!("{attr}=\"{v}\": positive numbers, e.g. 3,1,1")))?,
    };
    let mut out: Vec<f64> = (0..count)
        .map(|i| given.get(i).copied().unwrap_or(1.0))
        .collect();
    let total: f64 = out.iter().sum();
    for w in &mut out {
        *w /= total;
    }
    Ok(out)
}

fn columns(el: &Element, style: Style, width: f64, ctx: &mut Ctx) -> Result<Vec<Slice>> {
    let cols: Vec<&Element> = el
        .children
        .iter()
        .filter_map(|n| match n {
            Node::Element(c) if c.name == "column" => Some(Ok(c)),
            Node::Element(c) => Some(Err(fail(c, "<columns> holds <column> elements"))),
            Node::Text(t) if t.trim().is_empty() => None,
            Node::Text(_) => Some(Err(fail(el, "<columns> holds <column> elements"))),
        })
        .collect::<Result<_>>()?;
    if cols.is_empty() {
        return Ok(Vec::new());
    }
    let gap = number(el, "gap")?.unwrap_or(16.0);
    let usable = width - gap * (cols.len() - 1) as f64;
    let mut given = Vec::new();
    for c in &cols {
        given.push(number(c, "width")?.unwrap_or(1.0).max(0.01));
    }
    let total: f64 = given.iter().sum();
    let mut out = Slice::default();
    let mut x = 0.0;
    for (c, w) in cols.iter().zip(given) {
        let cw = usable * w / total;
        let cs = styled(c, style)?;
        let content = stack(blocks(&c.children, cs, cw, ctx)?);
        out.ops
            .extend(content.ops.iter().map(|op| op.shifted(x, 0.0)));
        out.height = out.height.max(content.height);
        x += cw + gap;
    }
    let mut slices = vec![out];
    margins(el, &mut slices, 0.0, 6.0)?;
    Ok(slices)
}

struct Cell<'a> {
    el: &'a Element,
    span: usize,
    header: bool,
}

fn table(el: &Element, style: Style, width: f64, ctx: &mut Ctx) -> Result<Vec<Slice>> {
    let rows: Vec<&Element> = el
        .children
        .iter()
        .filter_map(|n| match n {
            Node::Element(r) if r.name == "tr" => Some(Ok(r)),
            Node::Element(r) => Some(Err(fail(r, "<table> holds <tr> rows"))),
            Node::Text(t) if t.trim().is_empty() => None,
            Node::Text(_) => Some(Err(fail(el, "<table> holds <tr> rows, not text"))),
        })
        .collect::<Result<_>>()?;
    let mut grid: Vec<(&Element, Vec<Cell<'_>>)> = Vec::new();
    let mut count = 0;
    for r in &rows {
        let mut cells = Vec::new();
        for n in &r.children {
            match n {
                Node::Element(c) if c.name == "td" || c.name == "th" => {
                    let span = number(c, "colspan")?.unwrap_or(1.0).max(1.0) as usize;
                    cells.push(Cell {
                        el: c,
                        span,
                        header: c.name == "th",
                    });
                }
                Node::Element(c) => return Err(fail(c, "<tr> holds <td> and <th> cells")),
                Node::Text(t) if t.trim().is_empty() => {}
                Node::Text(_) => return Err(fail(r, "<tr> holds <td> and <th> cells, not text")),
            }
        }
        count = count.max(cells.iter().map(|c| c.span).sum::<usize>());
        grid.push((r, cells));
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let widths: Vec<f64> = weights(el, "widths", count)?
        .into_iter()
        .map(|w| w * width)
        .collect();
    let pad = number(el, "padding")?.unwrap_or(3.0);
    let border = el.attr("border").unwrap_or("rows");
    if !matches!(border, "rows" | "grid" | "none") {
        return Err(fail(el, "border: rows, grid or none"));
    }
    let line_color = color(el, "border-color")?.unwrap_or(Rgb(0.75, 0.75, 0.75));
    let header_bg = color(el, "header-background")?;
    let stripe = color(el, "stripe")?;
    let table_style = styled(el, style)?;
    let mut header: Vec<Slice> = Vec::new();
    let mut body: Vec<Slice> = Vec::new();
    let mut in_header = true;
    for (index, (r, cells)) in grid.iter().enumerate() {
        let row_style = styled(r, table_style)?;
        let heading_row = flag(r, "header")
            .unwrap_or_else(|| in_header && !cells.is_empty() && cells.iter().all(|c| c.header));
        in_header = in_header && heading_row;
        let mut slice = Slice::default();
        let mut x = 0.0;
        let mut col = 0;
        let mut drawn: Vec<(f64, f64, Option<Rgb>, Slice)> = Vec::new();
        for cell in cells {
            let span_w: f64 = widths[col..(col + cell.span).min(count)].iter().sum();
            let mut cs = row_style;
            if cell.header {
                cs.font.bold = true;
            }
            let cs = styled(cell.el, cs)?;
            let content = stack(blocks(&cell.el.children, cs, span_w - 2.0 * pad, ctx)?);
            slice.height = slice.height.max(content.height + 2.0 * pad);
            drawn.push((x, span_w, color(cell.el, "background")?, content));
            x += span_w;
            col += cell.span;
        }
        if slice.height == 0.0 {
            slice.height = row_style.line_height() + 2.0 * pad;
        }
        let row_bg = color(r, "background")?
            .or(if heading_row { header_bg } else { None })
            .or(if !heading_row && index % 2 == 0 {
                stripe
            } else {
                None
            });
        if let Some(bg) = row_bg {
            slice.ops.push(Op::Rect {
                x: 0.0,
                y: 0.0,
                w: width,
                h: slice.height,
                fill: Some(bg),
                stroke: None,
            });
        }
        for (cx, cw, bg, content) in drawn {
            if let Some(bg) = bg {
                slice.ops.push(Op::Rect {
                    x: cx,
                    y: 0.0,
                    w: cw,
                    h: slice.height,
                    fill: Some(bg),
                    stroke: None,
                });
            }
            slice
                .ops
                .extend(content.ops.iter().map(|op| op.shifted(cx + pad, pad)));
            if border == "grid" {
                slice.ops.push(Op::Rect {
                    x: cx,
                    y: 0.0,
                    w: cw,
                    h: slice.height,
                    fill: None,
                    stroke: Some(Stroke {
                        color: line_color,
                        width: 0.5,
                    }),
                });
            }
        }
        if border == "rows" {
            slice.ops.push(Op::Path {
                points: vec![(0.0, slice.height), (width, slice.height)],
                closed: false,
                fill: None,
                stroke: Some(Stroke {
                    color: if heading_row {
                        Rgb(0.4, 0.4, 0.4)
                    } else {
                        line_color
                    },
                    width: if heading_row { 0.75 } else { 0.4 },
                }),
            });
        }
        if heading_row {
            header.push(slice);
        } else {
            body.push(slice);
        }
    }
    let header = Rc::new(header);
    let mut out: Vec<Slice> = header.iter().cloned().collect();
    // The first row keeps the header company on its page.
    if let (Some(first), false) = (body.first_mut(), header.is_empty()) {
        let all = std::mem::take(&mut out);
        let mut joined: Vec<Slice> = all;
        joined.push(std::mem::take(first));
        out = vec![stack(joined)];
        body.remove(0);
    }
    for mut row in body {
        if !header.is_empty() {
            row.repeat = Some(Rc::clone(&header));
        }
        out.push(row);
    }
    margins(el, &mut out, 2.0, 8.0)?;
    Ok(out)
}

fn image(el: &Element, style: Style, width: f64, ctx: &mut Ctx) -> Result<Slice> {
    let src = el.attr("src").unwrap_or("").trim();
    if src.is_empty() {
        // An image whose source is empty (no logo set): nothing.
        return Ok(Slice::default());
    }
    let img = match crate::image::from_data_url(src) {
        Ok(img) => img,
        Err(_) if flag(el, "optional") == Some(true) => return Ok(Slice::default()),
        Err(e) => return Err(fail(el, e)),
    };
    if ctx.images.len() >= MAX_IMAGES {
        return Err(fail(el, "a report holds at most 100 images"));
    }
    let natural = (f64::from(img.width) * 0.75, f64::from(img.height) * 0.75);
    let (w, h) = match (number(el, "width")?, number(el, "height")?) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * natural.1 / natural.0),
        (None, Some(h)) => (h * natural.0 / natural.1, h),
        (None, None) => natural,
    };
    let scale = if w > width { width / w } else { 1.0 };
    let (w, h) = (w * scale, h * scale);
    let x = match styled(el, style)?.align {
        Align::Left => 0.0,
        Align::Center => (width - w) / 2.0,
        Align::Right => width - w,
    };
    let index = ctx.images.len();
    ctx.images.push(img);
    Ok(Slice {
        height: h + 4.0,
        ops: vec![Op::Image {
            index,
            x,
            y: 0.0,
            w,
            h,
        }],
        ..Slice::default()
    })
}

// ---- pages ----

/// Lays out a parsed report on pages.
///
/// # Errors
/// What can't be laid out, at its line, or too many pages.
pub fn layout(root: &Element, page: PageSetup, title: &str) -> Result<Document> {
    let base = Style {
        font: Font::SANS,
        size: 9.0,
        color: Rgb(0.1, 0.1, 0.1),
        align: Align::Left,
    };
    let base = styled(root, base)?;
    let width = page.width - 2.0 * page.margin;
    let mut ctx = Ctx { images: Vec::new() };
    let mut header = Slice::default();
    let mut footer = Slice::default();
    let mut body_nodes = Vec::new();
    for node in &root.children {
        match node {
            Node::Element(el) if el.name == "header" => {
                let s = styled(el, base)?;
                header = stack(blocks(&el.children, s, width, &mut ctx)?);
            }
            Node::Element(el) if el.name == "footer" => {
                let s = styled(el, base)?;
                footer = stack(blocks(&el.children, s, width, &mut ctx)?);
            }
            other => body_nodes.push(other.clone()),
        }
    }
    let body = blocks(&body_nodes, base, width, &mut ctx)?;
    let gap = 10.0;
    let top = page.margin
        + if header.height > 0.0 {
            header.height + gap
        } else {
            0.0
        };
    let bottom = page.height
        - page.margin
        - if footer.height > 0.0 {
            footer.height + gap
        } else {
            0.0
        };
    if bottom - top < 72.0 {
        return Err(MarkupError {
            line: 1,
            message: "the header and footer leave no room for the report".into(),
        });
    }
    let mut pages: Vec<Vec<Op>> = vec![Vec::new()];
    let mut y = top;
    let mut fresh = true;
    let place = |pages: &mut Vec<Vec<Op>>, y: &mut f64, s: &Slice| {
        let page = pages.last_mut().expect("a page");
        page.extend(s.ops.iter().map(|op| op.shifted(0.0, *y)));
        *y += s.height;
    };
    for s in &body {
        if s.page_break {
            if !fresh {
                pages.push(Vec::new());
                y = top;
                fresh = true;
            }
            continue;
        }
        if !fresh && y + s.height > bottom + 0.01 {
            pages.push(Vec::new());
            if pages.len() > MAX_PAGES {
                return Err(MarkupError {
                    line: 1,
                    message: format!("the report is longer than {MAX_PAGES} pages"),
                });
            }
            y = top;
            if let Some(h) = &s.repeat {
                for hs in h.iter() {
                    place(&mut pages, &mut y, hs);
                }
            }
        }
        // Space at the top of a page is dropped.
        if fresh && s.ops.is_empty() && !s.page_break && (y - top).abs() < 0.01 {
            continue;
        }
        place(&mut pages, &mut y, s);
        fresh = false;
    }
    let count = pages.len() + page.appended;
    let pages = pages
        .into_iter()
        .enumerate()
        .map(|(i, mut ops)| {
            let mut all: Vec<Op> = header
                .ops
                .iter()
                .map(|op| op.shifted(page.margin, page.margin))
                .collect();
            for op in &mut ops {
                // Body ops were placed at x 0: move them in by the margin.
                *op = op.shifted(page.margin, 0.0);
            }
            all.append(&mut ops);
            all.extend(
                footer
                    .ops
                    .iter()
                    .map(|op| op.shifted(page.margin, page.height - page.margin - footer.height)),
            );
            for op in &mut all {
                if let Op::Text { text, .. } = op
                    && text.contains([PAGE_NUMBER, PAGE_COUNT])
                {
                    *text = text
                        .replace(PAGE_NUMBER, &(i + 1).to_string())
                        .replace(PAGE_COUNT, &count.to_string());
                }
            }
            all
        })
        .collect();
    Ok(Document {
        title: title.to_owned(),
        width: page.width,
        height: page.height,
        pages,
        images: ctx.images,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::parse;

    fn pages(markup: &str) -> Document {
        layout(&parse(markup).unwrap(), PageSetup::A4, "t").unwrap()
    }

    fn texts(page: &[Op]) -> Vec<String> {
        page.iter()
            .filter_map(|op| match op {
                Op::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn paragraphs_wrap_to_the_width() {
        let long = "word ".repeat(200);
        let doc = pages(&format!("<p>{long}</p>"));
        assert_eq!(doc.pages.len(), 1);
        let lines = texts(&doc.pages[0]);
        assert!(lines.len() > 5, "{lines:?}");
        for op in &doc.pages[0] {
            if let Op::Text {
                x,
                text,
                size,
                font,
                ..
            } = op
            {
                assert!(x + fonts::width(*font, *size, text) <= 595.0 - 40.0 + 0.01);
            }
        }
    }

    #[test]
    fn appended_pages_count_in_the_page_count() {
        let markup = "<p>Quote</p><footer><p>Page <page-number/> of <page-count/></p></footer>";
        let doc = layout(
            &parse(markup).unwrap(),
            PageSetup {
                appended: 2,
                ..PageSetup::A4
            },
            "t",
        )
        .unwrap();
        assert_eq!(doc.pages.len(), 1);
        assert!(texts(&doc.pages[0]).contains(&"Page 1 of 3".to_owned()));
    }

    #[test]
    fn tables_repeat_their_header_on_each_page() {
        let rows = (0..120).fold(String::new(), |mut acc, i| {
            let _ = std::fmt::Write::write_fmt(
                &mut acc,
                format_args!("<tr><td>Row {i}</td><td>{i}</td></tr>"),
            );
            acc
        });
        let doc = pages(&format!(
            "<header><p>Acme</p></header><table widths=\"3,1\"><tr><th>Item</th><th>N</th></tr>{rows}</table>\
             <footer><p align=\"right\">Page <page-number/> of <page-count/></p></footer>"
        ));
        assert!(doc.pages.len() >= 2);
        for (i, page) in doc.pages.iter().enumerate() {
            let t = texts(page);
            assert!(t.contains(&"Item".to_owned()), "header on page {i}");
            assert!(t.contains(&"Acme".to_owned()));
            assert!(
                t.contains(&format!("Page {} of {}", i + 1, doc.pages.len())),
                "{t:?}"
            );
        }
    }

    #[test]
    fn page_breaks_start_pages_and_errors_have_lines() {
        let doc = pages("<p>one</p><page-break/><p>two</p>");
        assert_eq!(doc.pages.len(), 2);
        let e = layout(
            &parse("<p>x</p>\n<table><tr><p>x</p></tr></table>").unwrap(),
            PageSetup::A4,
            "t",
        )
        .unwrap_err();
        assert_eq!(e.line, 2);
        let e = layout(&parse("<p size=\"big\">x</p>").unwrap(), PageSetup::A4, "t").unwrap_err();
        assert!(e.message.contains("isn't a number"));
    }

    #[test]
    fn right_aligned_text_ends_at_the_margin() {
        let doc = pages("<p align=\"right\">Total</p>");
        let Op::Text {
            x,
            text,
            size,
            font,
            ..
        } = &doc.pages[0][0]
        else {
            panic!()
        };
        let end = x + fonts::width(*font, *size, text);
        assert!((end - (595.0 - 40.0)).abs() < 0.01, "{end}");
    }
}
