//! Dashboards as PDFs (ADR-052, ADR-134): the published grid laid out on
//! landscape pages as the web app shows it, each widget drawn as it looks
//! there. Numbers in their format and threshold color, tables with their
//! measure cells tinted, bars, lines, areas and donuts as vector charts
//! ([`crate::chart`]) in the widget's colors, a code visual's cleaned SVG as
//! shapes ([`crate::svgdraw`]), and text cells as written. CSV and XLSX
//! stay tables ([`huxley_analytics::export`]).
//!
//! The grid is 12 columns of 80px rows with 16px gaps, scaled so its
//! reference width (1,200px) fills the page. Pages break between rows no
//! widget crosses; a widget taller than a page is cut at its foot.

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names // geometry: x, y, w, h
)]

use huxley_analytics::dashboards::{self, Dashboard, TextCell};
use huxley_analytics::export::{self, Format, Resolved};
use huxley_analytics::widgets::{Chart as Viz, NumberFormat, NumberStyle, Threshold, Visual};
use huxley_analytics::{AnalyticsError, Answer, Kind};
use serde_json::Value as Json;

use crate::chart::{self, Chart, Kind as ChartKind, Legend, Series};
use crate::fonts::{self, Font};
use crate::pdf::{Document, Op, Rgb, Stroke};

/// The paper a dashboard prints on, always landscape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "a4" => Some(Self::A4),
            "letter" => Some(Self::Letter),
            _ => None,
        }
    }

    /// Width and height in points, landscape.
    pub const fn size(self) -> (f64, f64) {
        match self {
            Self::A4 => (842.0, 595.0),
            Self::Letter => (792.0, 612.0),
        }
    }
}

/// A widget's answer, its drawing, or why there's none: what the web
/// app's dashboard view gets for a cell.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub answer: Option<Answer>,
    /// A code visual's cleaned SVG.
    pub svg: Option<String>,
    pub problem: Option<String>,
}

impl Outcome {
    fn problem(why: impl Into<String>) -> Self {
        Self {
            problem: Some(why.into()),
            ..Self::default()
        }
    }
}

/// A cell of the grid, ready to draw.
#[derive(Debug, Clone)]
pub struct Placed {
    pub x: u8,
    pub y: u16,
    pub w: u8,
    pub h: u8,
    pub title: String,
    /// A widget's look (none for text).
    pub visual: Option<Visual>,
    pub text: Option<TextCell>,
    pub outcome: Outcome,
}

/// Runs each widget of the dashboard's published grid over `range`, with
/// each source as `resolved` says (see [`export::sources`]), and draws
/// code visuals: the cells in reading order.
pub async fn run(
    pool: &sqlx::PgPool,
    cache: &huxley_analytics::Cache,
    dashboard: &Dashboard,
    range: &str,
    resolved: &Resolved,
) -> Vec<Placed> {
    let mut out = Vec::with_capacity(dashboard.spec.cells.len());
    for c in dashboard.spec.reading_order() {
        let mut placed = Placed {
            x: c.x,
            y: c.y,
            w: c.w,
            h: c.h,
            title: c.title.clone().unwrap_or_default(),
            visual: None,
            text: c.text.clone(),
            outcome: Outcome::default(),
        };
        if c.text.is_some() {
            out.push(placed);
            continue;
        }
        let Some(widget) = dashboard.widgets.iter().find(|w| w.id == c.id) else {
            if let Some(key) = &c.widget {
                placed.title = c.title.clone().unwrap_or_else(|| key.clone());
                placed.outcome = Outcome::problem("This widget isn't available here.");
                out.push(placed);
            }
            continue;
        };
        placed.title.clone_from(&widget.title);
        let visual = widget
            .widget
            .as_ref()
            .map_or_else(|| Visual::of(viz_chart(widget.viz)), |w| w.visual.clone());
        let spec = dashboards::with_range(widget, range);
        placed.outcome = match resolved.get(&spec.source) {
            None => Outcome::problem("Not available to you."),
            Some(Err(why)) => Outcome::problem(why.clone()),
            Some(Ok((source, scope))) => {
                match huxley_analytics::run_for(pool, cache, source, &spec, scope).await {
                    Ok(answer) => {
                        let mut o = Outcome::default();
                        if visual.chart == Viz::Code
                            && let Some(template) = &visual.template
                        {
                            let context = crate::svgcode::context(
                                &answer,
                                &widget.title,
                                range,
                                &visual.colors,
                            );
                            match crate::svgcode::render(template, &context) {
                                Ok(svg) => o.svg = Some(svg),
                                Err(e) => {
                                    o.problem = Some(format!("The drawing has a problem: {e}"));
                                }
                            }
                        }
                        o.answer = Some(answer);
                        o
                    }
                    Err(AnalyticsError::TooSlow) => {
                        Outcome::problem("This took too long; try a shorter range.")
                    }
                    Err(AnalyticsError::Invalid(at, message)) => {
                        Outcome::problem(format!("{at}: {message}"))
                    }
                    Err(e) => Outcome::problem(format!("Couldn't load this: {e}")),
                }
            }
        };
        placed.visual = Some(visual);
        out.push(placed);
    }
    out
}

const fn viz_chart(v: dashboards::Viz) -> Viz {
    match v {
        dashboards::Viz::Number => Viz::Number,
        dashboards::Viz::Table => Viz::Table,
        dashboards::Viz::Bar => Viz::Bar,
        dashboards::Viz::Line => Viz::Line,
        dashboards::Viz::Area => Viz::Area,
        dashboards::Viz::Pie => Viz::Pie,
        dashboards::Viz::Code => Viz::Code,
    }
}

/// A dashboard exported as `format`: CSV and XLSX as each widget's table,
/// a PDF as the grid drawn on `paper`.
///
/// # Errors
/// Writing the XLSX failed.
pub async fn export(
    pool: &sqlx::PgPool,
    cache: &huxley_analytics::Cache,
    dashboard: &Dashboard,
    range: &str,
    resolved: &Resolved,
    format: Format,
    paper: Paper,
) -> std::io::Result<Vec<u8>> {
    match format {
        Format::Pdf => {
            let cells = run(pool, cache, dashboard, range, resolved).await;
            Ok(pdf(
                &dashboard.name,
                &export::range_label(range),
                &cells,
                paper,
            ))
        }
        Format::Csv | Format::Xlsx => {
            let tables = export::tables(pool, cache, dashboard, range, resolved).await;
            export::render(format, &dashboard.name, range, &tables)
        }
    }
}

// The grid as the web app draws it, in CSS pixels.
const REF_WIDTH: f64 = 1200.0;
const ROW: f64 = 80.0;
const GAP: f64 = 16.0;
const PAD: f64 = 16.0;
const MARGIN: f64 = 28.0;

const FG: Rgb = Rgb(0.067, 0.094, 0.153);
const MUTED: Rgb = Rgb(0.42, 0.447, 0.502);
const SUBTLE: Rgb = Rgb(0.612, 0.639, 0.686);
const BORDER: Rgb = Rgb(0.898, 0.906, 0.922);
const WHITE: Rgb = Rgb(1.0, 1.0, 1.0);

/// The web app's series colors (light theme), and "Other".
const VIZ: [&str; 8] = [
    "#2a78d6", "#eb6834", "#1baf7a", "#eda100", "#e87ba4", "#008300", "#6250d6", "#e34948",
];
const OTHER: &str = "#9aa1ab";
/// At most this many series get their own color; the rest are "Other".
const MAX_SERIES: usize = 8;

fn rgb(hex: &str) -> Rgb {
    Rgb::parse(hex).unwrap_or(Rgb::BLACK)
}

/// A series' color: its slot (1–8) in the widget's colors or the palette,
/// or "Other" (0).
fn slot_color(slot: usize, colors: &[String]) -> Rgb {
    if slot == 0 {
        return rgb(OTHER);
    }
    colors
        .get(slot - 1)
        .and_then(|c| Rgb::parse(c))
        .unwrap_or_else(|| rgb(VIZ[(slot - 1) % VIZ.len()]))
}

/// A number in a widget's format.
pub fn format_number(v: f64, format: Option<&NumberFormat>) -> String {
    let text = chart::number(v, format.and_then(|f| f.places));
    match format {
        Some(f) if f.style == NumberStyle::Percent => format!("{text}%"),
        Some(f) if f.style == NumberStyle::Money => match &f.currency {
            Some(c) if !c.is_empty() => format!("{c} {text}"),
            _ => text,
        },
        _ => text,
    }
}

/// The color a value takes from thresholds, if it reaches one.
fn threshold_color(v: &Json, thresholds: &[Threshold]) -> Option<Rgb> {
    let v = v.as_f64()?;
    thresholds
        .iter()
        .filter(|t| v >= t.from)
        .max_by(|a, b| a.from.total_cmp(&b.from))
        .and_then(|t| Rgb::parse(&t.color))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn short_date(d: time::Date) -> String {
    format!(
        "{} {}, {}",
        MONTHS[usize::from(u8::from(d.month())) - 1],
        d.day(),
        d.year()
    )
}

/// A cell as the web app writes it: numbers grouped, booleans as Yes/No,
/// dates short, times with the hour (UTC).
pub fn format_value(v: &Json, kind: Kind) -> String {
    match v {
        Json::Null => "(none)".into(),
        Json::String(s) if s.is_empty() => "(none)".into(),
        Json::Number(n) if kind == Kind::Number => n
            .as_f64()
            .map_or_else(|| n.to_string(), |f| chart::number(f, None)),
        Json::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Json::String(s) if kind == Kind::Date => s
            .get(..10)
            .and_then(|d| {
                let mut parts = d.split('-').map(str::parse::<i32>);
                let (y, m, d) = (
                    parts.next()?.ok()?,
                    parts.next()?.ok()?,
                    parts.next()?.ok()?,
                );
                let month = time::Month::try_from(u8::try_from(m).ok()?).ok()?;
                time::Date::from_calendar_date(y, month, u8::try_from(d).ok()?).ok()
            })
            .map_or_else(|| s.clone(), short_date),
        Json::String(s) if kind == Kind::Time => {
            time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
                .map_or_else(
                    |_| s.clone(),
                    |t| {
                        let t = t.to_offset(time::UtcOffset::UTC);
                        let (h, m) = (t.hour(), t.minute());
                        format!(
                            "{}, {}:{m:02} {}",
                            short_date(t.date()),
                            if h % 12 == 0 { 12 } else { h % 12 },
                            if h < 12 { "AM" } else { "PM" }
                        )
                    },
                )
        }
        Json::String(s) => s.clone(),
        Json::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn num(v: &Json) -> Option<f64> {
    match v {
        Json::Number(n) => n.as_f64(),
        Json::String(s) if !s.is_empty() => s.parse().ok(),
        _ => None,
    }
}

/// Measures come after the groupings, and their keys name an aggregate.
fn is_measure(key: &str) -> bool {
    ["count", "count_distinct_", "sum_", "avg_", "min_", "max_"]
        .iter()
        .any(|p| key.starts_with(p))
}

/// An answer shaped as the web app's charts shape it: categories (or
/// times) along the first grouping; with one grouping each measure is a
/// series, with two the second splits the first measure (the biggest
/// seven keep their colors past eight, the rest are "Other").
#[allow(clippy::too_many_lines)] // as the web app's `shape`, plus each chart's tweaks
fn shape(answer: &Answer, viz: Viz, colors: &[String]) -> Chart {
    let cols = &answer.columns;
    let measures: Vec<usize> = (0..cols.len())
        .filter(|i| is_measure(&cols[*i].key))
        .collect();
    let dims: Vec<usize> = (0..cols.len()).filter(|i| !measures.contains(i)).collect();
    let xi = dims.first().copied().unwrap_or(0);
    let x_kind = cols.get(xi).map_or(Kind::Text, |c| c.kind);
    let key = |row: &[Json]| format_value(row.get(xi).unwrap_or(&Json::Null), x_kind);
    let mut labels: Vec<String> = Vec::new();
    for row in &answer.rows {
        let k = key(row);
        if !labels.contains(&k) {
            labels.push(k);
        }
    }
    let kind = match viz {
        Viz::Line => ChartKind::Line,
        Viz::Area => ChartKind::Area,
        Viz::Pie => ChartKind::Pie,
        _ => ChartKind::Bar,
    };
    let mut c = Chart::new(kind);
    c.legend = Legend::Top;
    c.values = true;
    if dims.len() < 2 {
        c.series = measures
            .iter()
            .take(MAX_SERIES)
            .enumerate()
            .map(|(i, mi)| Series {
                name: cols[*mi].label.clone(),
                color: slot_color(i + 1, colors),
                values: labels
                    .iter()
                    .map(|l| {
                        answer
                            .rows
                            .iter()
                            .find(|r| &key(r) == l)
                            .and_then(|r| r.get(*mi).and_then(num))
                    })
                    .collect(),
                colors: Vec::new(),
            })
            .collect();
    } else {
        let si = dims[1];
        let mi = measures.first().copied().unwrap_or(cols.len() - 1);
        let split_kind = cols[si].kind;
        let mut totals: Vec<(String, f64)> = Vec::new();
        for row in &answer.rows {
            let s = format_value(row.get(si).unwrap_or(&Json::Null), split_kind);
            let v = row.get(mi).and_then(num).unwrap_or(0.0);
            match totals.iter_mut().find(|(n, _)| *n == s) {
                Some(t) => t.1 += v,
                None => totals.push((s, v)),
            }
        }
        // Biggest first, so colors follow the series' size.
        totals.sort_by(|a, b| b.1.total_cmp(&a.1));
        let kept = if totals.len() > MAX_SERIES {
            MAX_SERIES - 1
        } else {
            totals.len()
        };
        let mut series: Vec<Series> = totals[..kept]
            .iter()
            .enumerate()
            .map(|(i, (name, _))| Series {
                name: name.clone(),
                color: slot_color(i + 1, colors),
                values: vec![None; labels.len()],
                colors: Vec::new(),
            })
            .collect();
        let mut other = Series {
            name: "Other".into(),
            color: slot_color(0, colors),
            values: vec![None; labels.len()],
            colors: Vec::new(),
        };
        for row in &answer.rows {
            let Some(x) = labels.iter().position(|l| *l == key(row)) else {
                continue;
            };
            let name = format_value(row.get(si).unwrap_or(&Json::Null), split_kind);
            let target = match series.iter_mut().find(|s| s.name == name) {
                Some(s) => s,
                None => &mut other,
            };
            target.values[x] =
                Some(target.values[x].unwrap_or(0.0) + row.get(mi).and_then(num).unwrap_or(0.0));
        }
        if other.values.iter().any(Option::is_some) {
            series.push(other);
        }
        c.series = series;
        c.stacked = true;
    }
    match kind {
        ChartKind::Bar => {
            c.horizontal = !matches!(x_kind, Kind::Date | Kind::Time);
        }
        ChartKind::Line => c.stacked = false,
        ChartKind::Area => {}
        ChartKind::Pie => {
            // Slices biggest first, past eight the rest as "Other".
            let values = c
                .series
                .first()
                .map(|s| s.values.clone())
                .unwrap_or_default();
            let mut slices: Vec<(String, f64)> = labels
                .iter()
                .zip(values)
                .filter_map(|(l, v)| v.filter(|v| *v > 0.0).map(|v| (l.clone(), v)))
                .collect();
            slices.sort_by(|a, b| b.1.total_cmp(&a.1));
            if slices.len() > MAX_SERIES {
                let rest: f64 = slices[MAX_SERIES - 1..].iter().map(|s| s.1).sum();
                slices.truncate(MAX_SERIES - 1);
                slices.push(("Other".into(), rest));
            }
            c.donut = true;
            let n = slices.len();
            labels = slices.iter().map(|s| s.0.clone()).collect();
            c.series = vec![Series {
                name: String::new(),
                color: slot_color(0, colors),
                values: slices.iter().map(|s| Some(s.1)).collect(),
                colors: (0..n)
                    .map(|i| {
                        Some(if labels[i] == "Other" && i == MAX_SERIES - 1 {
                            slot_color(0, colors)
                        } else {
                            slot_color(i + 1, colors)
                        })
                    })
                    .collect(),
            }];
        }
    }
    c.labels = labels;
    c
}

/// Words wrapped to `width`: lines, the last cut with "..." when more
/// than `max` lines.
fn wrap(text: &str, font: Font, size: f64, width: f64, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if fonts::width(font, size, &next) <= width || line.is_empty() {
                line = next;
            } else {
                lines.push(std::mem::take(&mut line));
                word.clone_into(&mut line);
            }
        }
        lines.push(line);
    }
    if lines.len() > max {
        lines.truncate(max);
        if let Some(last) = lines.last_mut() {
            *last = fonts::fit(font, size, width, &format!("{last} …"));
        }
    }
    lines
        .into_iter()
        .map(|l| fonts::fit(font, size, width, &l))
        .collect()
}

fn text(x: f64, y: f64, font: Font, size: f64, color: Rgb, t: impl Into<String>) -> Op {
    Op::Text {
        x,
        y,
        font,
        size,
        color,
        text: t.into(),
    }
}

/// Draws a cell's content in its box (from its top left), `k` points to
/// the CSS pixel.
#[allow(clippy::too_many_lines)] // one arm per visual
fn cell(p: &Placed, w: f64, h: f64, k: f64) -> Vec<Op> {
    let regular = Font::SANS;
    let bold = Font::SANS.bold(true);
    let mut ops = Vec::new();
    if let Some(t) = &p.text {
        let mut y = 4.0 * k;
        if let Some(heading) = t.heading.as_deref().filter(|s| !s.trim().is_empty()) {
            let size = 18.0 * k;
            for line in wrap(heading, bold, size, w, 2) {
                y += size * 1.25;
                if y > h {
                    break;
                }
                ops.push(text(0.0, y - size * 0.25, bold, size, FG, line));
            }
            y += 6.0 * k;
        }
        let size = 14.0 * k;
        let body = t.body.as_deref().unwrap_or("");
        let paragraphs = body.split("\n\n").map(str::trim).filter(|p| !p.is_empty());
        for para in paragraphs {
            let room = ((h - y) / (size * 1.4)).floor().max(0.0) as usize;
            for line in wrap(para, regular, size, w, room) {
                y += size * 1.4;
                ops.push(text(0.0, y - size * 0.35, regular, size, MUTED, line));
            }
            y += 6.0 * k;
            if y >= h {
                break;
            }
        }
        return ops;
    }
    // A card: a border, the title, then the widget.
    ops.push(Op::Rect {
        x: 0.0,
        y: 0.0,
        w,
        h,
        fill: Some(WHITE),
        stroke: Some(Stroke {
            color: BORDER,
            width: 0.75,
        }),
    });
    let pad = PAD * k;
    let inner_w = w - 2.0 * pad;
    let title_size = 14.0 * k;
    ops.push(text(
        pad,
        pad + title_size,
        regular,
        title_size,
        MUTED,
        fonts::fit(regular, title_size, inner_w, &p.title),
    ));
    let top = pad + title_size * 1.4 + 12.0 * k;
    let note_size = 12.0 * k;
    let answer = p.outcome.answer.as_ref();
    let truncated = answer.is_some_and(|a| a.truncated);
    let bottom = h - pad - if truncated { note_size * 1.6 } else { 0.0 };
    let (bw, bh) = (inner_w, (bottom - top).max(0.0));
    let small = 14.0 * k;
    let say = |ops: &mut Vec<Op>, what: &str, color: Rgb| {
        for (i, line) in wrap(what, regular, small, bw, 3).into_iter().enumerate() {
            ops.push(text(
                pad,
                top + small * (1.0 + 1.4 * i as f64),
                regular,
                small,
                color,
                line,
            ));
        }
    };
    let visual = p.visual.clone().unwrap_or_else(|| Visual::of(Viz::Table));
    let content: Vec<Op> = match (answer, &p.outcome.problem) {
        (a, Some(problem)) if !(visual.chart == Viz::Code && a.is_some()) => {
            say(&mut ops, problem, MUTED);
            Vec::new()
        }
        (None, _) => {
            say(&mut ops, "Not available to you.", MUTED);
            Vec::new()
        }
        (Some(a), _) => match visual.chart {
            Viz::Number => number(a, &visual, bw, k),
            Viz::Code => {
                let drawn = p
                    .outcome
                    .svg
                    .as_ref()
                    .map(|svg| crate::svgdraw::draw(svg, bw, bh));
                if let Some(Ok(drawn)) = drawn {
                    drawn
                } else {
                    let why = match drawn {
                        Some(Err(e)) => format!("The drawing has a problem: {e}"),
                        _ => p
                            .outcome
                            .problem
                            .clone()
                            .unwrap_or_else(|| "Nothing drawn.".into()),
                    };
                    say(&mut ops, &why, MUTED);
                    Vec::new()
                }
            }
            _ if a.rows.is_empty() => {
                say(&mut ops, "Nothing in this range.", MUTED);
                Vec::new()
            }
            Viz::Table => table(a, &visual, bw, bh, k),
            viz => chart::draw(&shape(a, viz, &visual.colors), 10.0 * k / 0.85, bw, bh),
        },
    };
    ops.push(Op::Clip {
        x: pad,
        y: top,
        w: bw,
        h: bh,
        ops: content.iter().map(|o| o.shifted(pad, top)).collect(),
    });
    if let Some(a) = answer.filter(|a| a.truncated) {
        ops.push(text(
            pad,
            h - pad,
            regular,
            note_size,
            SUBTLE,
            format!("Showing the first {}.", a.rows.len()),
        ));
    }
    ops
}

fn number(a: &Answer, visual: &Visual, w: f64, k: f64) -> Vec<Op> {
    let last = a.columns.len().saturating_sub(1);
    let value = a
        .rows
        .first()
        .and_then(|r| r.get(last))
        .unwrap_or(&Json::Null);
    let size = 30.0 * k;
    let bold = Font::SANS.bold(true);
    if value.is_null() {
        return vec![
            text(0.0, size, bold, size, SUBTLE, "–"),
            text(
                0.0,
                size * 1.2 + 12.0 * k,
                Font::SANS,
                12.0 * k,
                MUTED,
                "No data in this range",
            ),
        ];
    }
    let shown = match value.as_f64() {
        Some(v) if value.is_number() => format_number(v, visual.format.as_ref()),
        _ => format_value(value, a.columns.get(last).map_or(Kind::Number, |c| c.kind)),
    };
    vec![text(
        0.0,
        size,
        bold,
        size,
        threshold_color(value, &visual.thresholds).unwrap_or(FG),
        fonts::fit(bold, size, w, &shown),
    )]
}

#[allow(clippy::too_many_lines)] // the header, the rows and what's left out
fn table(a: &Answer, visual: &Visual, w: f64, h: f64, k: f64) -> Vec<Op> {
    let regular = Font::SANS;
    let head_font = Font::SANS.bold(true);
    let size = 13.0 * k;
    let head = 12.0 * k;
    let row_h = 28.0 * k;
    let cell = |v: &Json, kind: Kind| match v.as_f64() {
        Some(f) if kind == Kind::Number && v.is_number() => {
            format_number(f, visual.format.as_ref())
        }
        _ => format_value(v, kind),
    };
    // Columns as wide as their widest text, shrunk to fit.
    let gap = 12.0 * k;
    let natural: Vec<f64> = a
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            a.rows
                .iter()
                .take(50)
                .map(|r| {
                    fonts::width(
                        regular,
                        size,
                        &cell(r.get(i).unwrap_or(&Json::Null), c.kind),
                    )
                })
                .fold(fonts::width(head_font, head, &c.label), f64::max)
                + gap
        })
        .collect();
    let total: f64 = natural.iter().sum();
    let widths: Vec<f64> = if total <= w {
        // The last column takes what's left.
        let mut ws = natural.clone();
        if let Some(l) = ws.last_mut() {
            *l += w - total;
        }
        ws
    } else {
        natural.iter().map(|n| n / total * w).collect()
    };
    let mut ops = Vec::new();
    let mut x = 0.0;
    let line = |ops: &mut Vec<Op>, y: f64| {
        ops.push(Op::Path {
            points: vec![(0.0, y), (w, y)],
            closed: false,
            fill: None,
            stroke: Some(Stroke {
                color: BORDER,
                width: 0.5,
            }),
        });
    };
    for (i, c) in a.columns.iter().enumerate() {
        let room = widths[i] - gap;
        let label = fonts::fit(head_font, head, room.max(0.0), &c.label);
        let lx = if c.kind == Kind::Number {
            x + room - fonts::width(head_font, head, &label)
        } else {
            x
        };
        ops.push(text(lx, row_h * 0.62, head_font, head, MUTED, label));
        x += widths[i];
    }
    line(&mut ops, row_h);
    let fits = ((h - row_h) / row_h).floor().max(0.0) as usize;
    let (shown, more) = if a.rows.len() > fits {
        let shown = fits.saturating_sub(1);
        (shown, a.rows.len() - shown)
    } else {
        (a.rows.len(), 0)
    };
    for (r, row) in a.rows.iter().take(shown).enumerate() {
        let y = row_h * (r as f64 + 1.0);
        let mut x = 0.0;
        for (i, c) in a.columns.iter().enumerate() {
            let v = row.get(i).unwrap_or(&Json::Null);
            let room = (widths[i] - gap).max(0.0);
            let t = fonts::fit(regular, size, room, &cell(v, c.kind));
            let number = c.kind == Kind::Number;
            let color = if number {
                threshold_color(v, &visual.thresholds).unwrap_or(FG)
            } else {
                FG
            };
            let tx = if number {
                x + room - fonts::width(regular, size, &t)
            } else {
                x
            };
            ops.push(text(tx, y + row_h * 0.62, regular, size, color, t));
            x += widths[i];
        }
        if r + 1 < shown {
            line(&mut ops, y + row_h);
        }
    }
    if more > 0 {
        ops.push(text(
            0.0,
            row_h * (shown as f64 + 1.0) + row_h * 0.62,
            regular,
            12.0 * k,
            SUBTLE,
            format!("and {more} more rows (download CSV or XLSX for every row)"),
        ));
    }
    ops
}

/// The grid's cells on pages: each page's first row and its cells (by
/// index). A page ends after the lowest row that fits and no widget
/// crosses. When none does, the widgets that fit go on the page and the
/// rest move to the next; a widget taller than a page goes alone, cut at
/// the page's foot.
fn paginate(cells: &[Placed], first_rows: u16, rows: u16) -> Vec<(u16, Vec<usize>)> {
    let mut left: Vec<usize> = (0..cells.len()).collect();
    left.sort_by_key(|i| (cells[*i].y, cells[*i].x));
    let mut pages: Vec<(u16, Vec<usize>)> = Vec::new();
    while let Some(start) = left.iter().map(|i| cells[*i].y).min() {
        let cap = if pages.is_empty() { first_rows } else { rows }.max(1);
        let limit = start + cap;
        let end = |i: &usize| cells[*i].y + u16::from(cells[*i].h);
        let crosses = |b: u16| left.iter().any(|i| cells[*i].y < b && end(i) > b);
        let clean = left
            .iter()
            .map(end)
            .filter(|b| *b <= limit && !crosses(*b))
            .max();
        let (page, rest): (Vec<usize>, Vec<usize>) = if let Some(b) = clean {
            left.iter().partition(|i| cells[**i].y < b)
        } else {
            let fits: Vec<usize> = left.iter().copied().filter(|i| end(i) <= limit).collect();
            if fits.is_empty() {
                left.iter().partition(|i| cells[**i].y == start)
            } else {
                left.iter().partition(|i| fits.contains(i))
            }
        };
        pages.push((start, page));
        left = rest;
    }
    pages
}

/// The dashboard's cells laid out on pages.
pub fn document(name: &str, sub: &str, cells: &[Placed], paper: Paper) -> Document {
    let (pw, ph) = paper.size();
    let width = pw - 2.0 * MARGIN;
    let k = width / REF_WIDTH;
    let (row, gap) = (ROW * k, GAP * k);
    let col = (width - 11.0 * gap) / 12.0;
    let bold = Font::SANS.bold(true);
    let regular = Font::SANS;
    let header = 40.0;
    let footer = 16.0;
    let body = |first: bool| ph - 2.0 * MARGIN - footer - if first { header } else { 0.0 };
    let fit_rows = |height: f64| ((height + gap) / (row + gap)).floor() as u16;
    let breaks = paginate(cells, fit_rows(body(true)), fit_rows(body(false)));
    let mut pages: Vec<Vec<Op>> = Vec::new();
    let heading = |ops: &mut Vec<Op>| {
        ops.push(text(
            MARGIN,
            MARGIN + 16.0,
            bold,
            16.0,
            FG,
            fonts::fit(bold, 16.0, width, name),
        ));
        ops.push(text(
            MARGIN,
            MARGIN + 30.0,
            regular,
            9.0,
            MUTED,
            fonts::fit(regular, 9.0, width, sub),
        ));
    };
    for (i, (start, on_page)) in breaks.iter().enumerate() {
        let mut ops = Vec::new();
        let first = i == 0;
        if first {
            heading(&mut ops);
        }
        let top = MARGIN + if first { header } else { 0.0 };
        let room = body(first);
        for c in on_page.iter().map(|i| &cells[*i]) {
            let x = MARGIN + f64::from(c.x) * (col + gap);
            let y = top + f64::from(c.y - start) * (row + gap);
            let w = f64::from(c.w) * col + f64::from(c.w.saturating_sub(1)) * gap;
            let h =
                (f64::from(c.h) * row + f64::from(c.h.saturating_sub(1)) * gap).min(top + room - y);
            if h <= 0.0 {
                continue;
            }
            ops.extend(cell(c, w, h, k).iter().map(|o| o.shifted(x, y)));
        }
        pages.push(ops);
    }
    if pages.is_empty() {
        let mut ops = Vec::new();
        heading(&mut ops);
        ops.push(text(
            MARGIN,
            MARGIN + header + 12.0,
            regular,
            10.0,
            MUTED,
            "This dashboard has no widgets.",
        ));
        pages.push(ops);
    }
    let count = pages.len();
    let foot = fonts::fit(regular, 7.5, width * 0.7, &format!("{name} · {sub}"));
    for (i, ops) in pages.iter_mut().enumerate() {
        let n = format!("Page {} of {count}", i + 1);
        ops.push(text(
            MARGIN,
            ph - MARGIN,
            regular,
            7.5,
            SUBTLE,
            foot.clone(),
        ));
        ops.push(text(
            pw - MARGIN - fonts::width(regular, 7.5, &n),
            ph - MARGIN,
            regular,
            7.5,
            SUBTLE,
            n,
        ));
    }
    Document {
        title: name.to_owned(),
        width: pw,
        height: ph,
        pages,
        images: Vec::new(),
    }
}

/// The dashboard as a PDF: its name, `sub` (e.g. the range) and the grid.
pub fn pdf(name: &str, sub: &str, cells: &[Placed], paper: Paper) -> Vec<u8> {
    crate::pdf::write(&document(name, sub, cells, paper))
}

#[cfg(test)]
mod tests {
    use huxley_analytics::Column;
    use huxley_pdf_fonts::testing::{embedded_subsets, extract};
    use serde_json::json;

    use super::*;

    fn answer(cols: &[(&str, &str, Kind)], rows: Vec<Vec<Json>>) -> Answer {
        Answer {
            columns: cols
                .iter()
                .map(|(key, label, kind)| Column {
                    key: (*key).into(),
                    label: (*label).into(),
                    kind: *kind,
                })
                .collect(),
            rows,
            truncated: false,
            cached: false,
        }
    }

    fn widget(x: u8, y: u16, w: u8, h: u8, title: &str, visual: Visual, a: Answer) -> Placed {
        Placed {
            x,
            y,
            w,
            h,
            title: title.into(),
            visual: Some(visual),
            text: None,
            outcome: Outcome {
                answer: Some(a),
                ..Outcome::default()
            },
        }
    }

    fn by_queue() -> Answer {
        answer(
            &[
                ("queue", "Queue", Kind::Text),
                ("count", "Tickets", Kind::Number),
            ],
            vec![
                vec![json!("Network"), json!(12)],
                vec![json!("Email"), json!(1234.5)],
                vec![json!("Сеть"), json!(3)],
            ],
        )
    }

    fn by_month() -> Answer {
        answer(
            &[
                ("created_at", "Month", Kind::Date),
                ("count", "Tickets", Kind::Number),
            ],
            vec![
                vec![json!("2026-10-01"), json!(4)],
                vec![json!("2026-11-01"), json!(9)],
                vec![json!("2026-12-01"), json!(6)],
            ],
        )
    }

    /// One of each visual, text, and a widget the viewer can't see.
    fn every_visual() -> Vec<Placed> {
        let mut number = Visual::of(Viz::Number);
        number.format = Some(NumberFormat {
            style: NumberStyle::Money,
            places: Some(2),
            currency: Some("EUR".into()),
        });
        number.thresholds = vec![Threshold {
            from: 1000.0,
            color: "#dc2626".into(),
        }];
        let mut table = Visual::of(Viz::Table);
        table.thresholds = vec![Threshold {
            from: 10.0,
            color: "#16a34a".into(),
        }];
        let mut bar = Visual::of(Viz::Bar);
        bar.colors = vec!["#123456".into()];
        let mut code = Visual::of(Viz::Code);
        code.template = Some("unused here".into());
        let svg = crate::svgcode::sanitize(
            "<svg viewBox=\"0 0 400 240\"><rect x=\"10\" y=\"10\" width=\"100\" height=\"50\" fill=\"#abcdef\"/>\
             <circle cx=\"200\" cy=\"120\" r=\"40\" fill=\"#fedcba\"/>\
             <text x=\"200\" y=\"220\" text-anchor=\"middle\">Drawn by hand</text></svg>",
        )
        .unwrap();
        let revenue = answer(
            &[("sum_total", "Revenue", Kind::Number)],
            vec![vec![json!(1500)]],
        );
        vec![
            Placed {
                x: 0,
                y: 0,
                w: 12,
                h: 1,
                title: String::new(),
                visual: None,
                text: Some(TextCell {
                    heading: Some("Τιμολόγια — Łódź".into()),
                    body: Some("Numbers for the quarter.\n\nSecond paragraph.".into()),
                }),
                outcome: Outcome::default(),
            },
            widget(0, 1, 3, 2, "Revenue", number, revenue),
            widget(3, 1, 9, 4, "Open by queue", table, by_queue()),
            widget(0, 5, 6, 4, "Queues as bars", bar, by_queue()),
            widget(6, 5, 6, 4, "By month", Visual::of(Viz::Line), by_month()),
            widget(
                0,
                9,
                6,
                4,
                "Area by month",
                Visual::of(Viz::Area),
                by_month(),
            ),
            widget(6, 9, 6, 4, "Queue share", Visual::of(Viz::Pie), by_queue()),
            Placed {
                outcome: Outcome {
                    answer: Some(by_queue()),
                    svg: Some(svg),
                    problem: None,
                },
                ..widget(0, 13, 6, 4, "Hand drawn", code, by_queue())
            },
            Placed {
                outcome: Outcome::problem("Not available to you."),
                ..widget(6, 13, 6, 4, "Secret", Visual::of(Viz::Bar), by_queue())
            },
        ]
    }

    /// Each page's ops, flattened out of clips.
    fn all_ops(doc: &Document) -> Vec<Vec<&Op>> {
        doc.pages
            .iter()
            .map(|p| p.iter().flat_map(Op::flatten).collect())
            .collect()
    }

    #[test]
    fn every_visual_is_drawn_and_its_text_decodes() {
        let cells = every_visual();
        let bytes = pdf("Service desk — Kraków", "Last 30 days", &cells, Paper::A4);
        // To look at it: HUXLEY_REPORT_SAMPLES=<dir> cargo test -p huxley-reports
        if let Ok(dir) = std::env::var("HUXLEY_REPORT_SAMPLES") {
            std::fs::write(format!("{dir}/dashboard.pdf"), &bytes).unwrap();
            let doc = document("Service desk — Kraków", "Last 30 days", &cells, Paper::A4);
            for (i, page) in crate::svg::pages(&doc).iter().enumerate() {
                std::fs::write(format!("{dir}/dashboard-{}.svg", i + 1), page).unwrap();
            }
        }
        let (lines, objects) = extract(&bytes);
        let all = lines.join("\n");
        for want in [
            "Service desk — Kraków",
            "Last 30 days",
            "Τιμολόγια — Łódź",
            "Numbers for the quarter.",
            "Second paragraph.",
            // The number in its format.
            "EUR 1,500.00",
            // The table: header, cells, numbers grouped.
            "Queue",
            "Tickets",
            "Network",
            "Сеть",
            "1,234.5",
            // Bars: labels and values; lines: months.
            "Queues as bars",
            "Oct 1, 2026",
            "Dec 1, 2026",
            // The donut's legend.
            "Network  12 · 1%",
            // The code visual's own text.
            "Drawn by hand",
            "Secret",
            "Not available to you.",
            "Page 1 of",
        ] {
            assert!(all.contains(want), "{want:?} not in {all}");
        }
        assert!(!all.contains('\u{fffd}'), "{all}");
        let (_, names) = embedded_subsets(&objects);
        assert_eq!(names.len(), 2, "regular and bold");

        let doc = document("D", "S", &cells, Paper::A4);
        assert!((doc.width - 842.0).abs() < 1e-9, "landscape A4");
        let ops: Vec<&Op> = all_ops(&doc).into_iter().flatten().collect();
        let texts = |o: &&Op| match o {
            Op::Text { text, color, .. } => Some((text.clone(), *color)),
            _ => None,
        };
        // Threshold colors: the number (≥ 1,000) and a table cell (≥ 10).
        assert!(
            ops.iter()
                .filter_map(texts)
                .any(|(t, c)| t == "EUR 1,500.00" && c == Rgb::parse("#dc2626").unwrap())
        );
        assert!(
            ops.iter()
                .filter_map(texts)
                .any(|(t, c)| t == "12" && c == Rgb::parse("#16a34a").unwrap())
        );
        // Bars in the widget's color, drawn as rectangles; the line as a
        // path; the area filled; the donut's slices; the code visual's
        // shapes in its own colors.
        assert!(ops.iter().any(
            |o| matches!(o, Op::Rect { fill: Some(c), .. } if *c == Rgb::parse("#123456").unwrap())
        ));
        let line = rgb(VIZ[0]);
        assert!(ops.iter().any(|o| matches!(o, Op::Path { closed: false, stroke: Some(s), points, .. } if s.color == line && points.len() == 3)));
        assert!(ops.iter().any(|o| matches!(
            o,
            Op::Path {
                closed: true,
                stroke: None,
                fill: Some(_),
                ..
            }
        )));
        assert_eq!(
            ops.iter()
                .filter(|o| matches!(o, Op::Path { closed: true, stroke: Some(s), .. } if s.color == WHITE && (s.width - 1.5).abs() < 1e-9))
                .count(),
            3,
            "three slices"
        );
        assert!(ops.iter().any(
            |o| matches!(o, Op::Shape { fill: Some(c), .. } if *c == Rgb::parse("#abcdef").unwrap())
        ));
        assert!(ops.iter().any(
            |o| matches!(o, Op::Shape { fill: Some(c), .. } if *c == Rgb::parse("#fedcba").unwrap())
        ));
    }

    #[test]
    fn charts_are_drawn_not_tabled() {
        // Only a bar chart: its numbers are bars, not a table's rows.
        let cells = vec![widget(
            0,
            0,
            12,
            4,
            "Bars",
            Visual::of(Viz::Line),
            by_month(),
        )];
        let bytes = pdf("D", "S", &cells, Paper::Letter);
        let (lines, objects) = extract(&bytes);
        // No column headers as a table would have.
        assert!(!lines.iter().any(|l| l == "Month"), "{lines:?}");
        let content: String = objects
            .values()
            .map(|(_, data)| String::from_utf8_lossy(data).into_owned())
            .filter(|s| s.contains(" Tf "))
            .collect();
        // Path drawing: moves, lines and strokes.
        assert!(
            content.contains(" m ") && content.contains(" l ") && content.contains(" S Q"),
            "{content}"
        );
        assert!(
            String::from_utf8_lossy(&bytes).contains("/MediaBox [0 0 792 612]"),
            "landscape Letter"
        );
    }

    #[test]
    fn pages_break_between_rows_no_widget_crosses() {
        let a = || by_queue();
        let t = || Visual::of(Viz::Table);
        let cells = vec![
            widget(0, 0, 6, 4, "A", t(), a()),
            widget(6, 0, 6, 6, "B", t(), a()),
            widget(0, 4, 6, 4, "C", t(), a()),
            widget(0, 10, 12, 2, "D", t(), a()),
            widget(0, 30, 12, 20, "Tall", t(), a()),
        ];
        // 7 rows fit on the first page, 8 on the rest.
        let pages = paginate(&cells, 7, 8);
        // No row up to 7 is crossed by nothing (B spans 0–5, C 4–7): A and
        // B fit, so C moves on, with D; the tall one goes alone, cut.
        assert_eq!(pages, vec![(0, vec![0, 1]), (4, vec![2, 3]), (30, vec![4])]);
        // Clean breaks: the page ends where nothing crosses.
        let clean = vec![
            widget(0, 0, 6, 3, "A", t(), a()),
            widget(6, 0, 6, 3, "B", t(), a()),
            widget(0, 3, 12, 3, "C", t(), a()),
            widget(0, 6, 12, 3, "D", t(), a()),
        ];
        assert_eq!(
            paginate(&clean, 7, 8),
            vec![(0, vec![0, 1, 2]), (6, vec![3])]
        );
        let doc = document("Board", "Range", &cells, Paper::A4);
        assert_eq!(doc.pages.len(), 3);
        // Every cell is drawn once.
        let titles: Vec<String> = all_ops(&doc)
            .into_iter()
            .flatten()
            .filter_map(|o| match o {
                Op::Text { text, .. } if text.len() <= 4 => Some(text.clone()),
                _ => None,
            })
            .filter(|t| ["A", "B", "C", "D", "Tall"].contains(&t.as_str()))
            .collect();
        assert_eq!(titles, vec!["A", "B", "C", "D", "Tall"]);
    }

    #[test]
    fn values_are_written_as_on_screen() {
        assert_eq!(
            format_value(&json!("2026-12-16"), Kind::Date),
            "Dec 16, 2026"
        );
        assert_eq!(
            format_value(&json!("2026-12-16T15:04:00Z"), Kind::Time),
            "Dec 16, 2026, 3:04 PM"
        );
        assert_eq!(format_value(&json!(true), Kind::Bool), "Yes");
        assert_eq!(format_value(&Json::Null, Kind::Text), "(none)");
        let pct = NumberFormat {
            style: NumberStyle::Percent,
            places: None,
            currency: None,
        };
        assert_eq!(format_number(12.345, Some(&pct)), "12.35%");
        // Two groupings: the second splits into series, stacked.
        let a = answer(
            &[
                ("queue", "Queue", Kind::Text),
                ("priority", "Priority", Kind::Text),
                ("count", "Tickets", Kind::Number),
            ],
            vec![
                vec![json!("Network"), json!("High"), json!(2)],
                vec![json!("Network"), json!("Low"), json!(5)],
                vec![json!("Email"), json!("Low"), json!(1)],
            ],
        );
        let c = shape(&a, Viz::Bar, &[]);
        assert!(c.stacked && c.horizontal);
        assert_eq!(c.series[0].name, "Low", "biggest first");
        assert_eq!(c.series[0].values, vec![Some(5.0), Some(1.0)]);
        assert_eq!(c.series[1].values, vec![Some(2.0), None]);
    }
}
