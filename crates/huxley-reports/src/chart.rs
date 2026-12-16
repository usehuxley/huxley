//! Charts drawn as vector shapes: bars (vertical or horizontal, side by
//! side or stacked), lines, areas and pies (or donuts). Reports write them
//! as markup, `<point>` elements (one series) or `<series>` elements
//! holding them; dashboard exports build a [`Chart`] from a widget's
//! answer and [`draw`] it the same way.
//!
//! ```xml
//! <chart type="bar" title="Tickets by queue" height="180">
//!   <point label="Network" value="12"/>
//!   <point label="Email" value="7"/>
//! </chart>
//! ```

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::many_single_char_names // geometry: x, y, w, h
)]

use crate::fonts::{self, Font};
use crate::markup::{Element, MarkupError, Node};
use crate::pdf::{Op, Rgb, Stroke};

/// Most points a chart may have, over all its series.
const MAX_POINTS: usize = 1000;

/// The default series colors.
const PALETTE: [&str; 8] = [
    "#4f46e5", "#0891b2", "#f59e0b", "#10b981", "#ef4444", "#8b5cf6", "#ec4899", "#64748b",
];

/// What kind of chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bar,
    Line,
    /// A line filled down to the axis (or, stacked, to the series below).
    Area,
    /// The first series' values as slices.
    Pie,
}

/// Where a legend goes (charts with more than one series).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legend {
    None,
    Top,
    Bottom,
}

/// A series: a value (or none) for each of the chart's labels.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub color: Rgb,
    pub values: Vec<Option<f64>>,
    /// A color for each value instead of the series' own (bars and pie
    /// slices); missing or `None` is the series' color.
    pub colors: Vec<Option<Rgb>>,
}

/// A chart's data and how to draw it.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // independent options
pub struct Chart {
    pub kind: Kind,
    pub title: Option<String>,
    /// Along the axis (a pie's slices).
    pub labels: Vec<String>,
    pub series: Vec<Series>,
    /// Series add up: bars stack, areas pile.
    pub stacked: bool,
    /// Bars run left to right, a row per label.
    pub horizontal: bool,
    /// A pie with a hole.
    pub donut: bool,
    pub legend: Legend,
    /// A lone series' bars show their values, and a pie's legend its
    /// slices' values.
    pub values: bool,
}

impl Chart {
    /// An empty chart of `kind`, as reports draw it by default.
    pub const fn new(kind: Kind) -> Self {
        Self {
            kind,
            title: None,
            labels: Vec::new(),
            series: Vec::new(),
            stacked: false,
            horizontal: false,
            donut: false,
            legend: Legend::Bottom,
            values: false,
        }
    }
}

fn fail(el: &Element, message: impl Into<String>) -> MarkupError {
    MarkupError {
        line: el.line,
        message: message.into(),
    }
}

fn value(el: &Element) -> Result<f64, MarkupError> {
    let raw = el.attr("value").unwrap_or("").trim();
    if raw.is_empty() || raw == "None" || raw == "null" {
        return Ok(0.0);
    }
    raw.replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| fail(el, format!("value=\"{raw}\" isn't a number")))
}

fn color_of(el: &Element) -> Result<Option<Rgb>, MarkupError> {
    match el.attr("color") {
        None => Ok(None),
        Some(c) => Rgb::parse(c)
            .map(Some)
            .ok_or_else(|| fail(el, format!("color=\"{c}\" isn't a #rrggbb color"))),
    }
}

type Points = Vec<(String, f64, Option<Rgb>)>;
/// Named, colored series of points, and the palette.
type Parsed = (Vec<(String, Rgb, Points)>, Vec<Rgb>);

/// The markup's series: `(name, color, points)`, and the palette.
fn series(el: &Element) -> Result<Parsed, MarkupError> {
    let palette: Vec<Rgb> = match el.attr("colors") {
        Some(list) => list
            .split(',')
            .map(|c| {
                Rgb::parse(c)
                    .ok_or_else(|| fail(el, format!("colors: {c:?} isn't a #rrggbb color")))
            })
            .collect::<Result<_, _>>()?,
        None => PALETTE.iter().filter_map(|c| Rgb::parse(c)).collect(),
    };
    let pick = |i: usize| palette[i % palette.len().max(1)];
    let mut out: Vec<(String, Rgb, Points)> = Vec::new();
    let mut loose: Points = Vec::new();
    let mut count = 0;
    let point = |p: &Element| -> Result<(String, f64, Option<Rgb>), MarkupError> {
        Ok((
            p.attr("label").unwrap_or("").to_owned(),
            value(p)?,
            color_of(p)?,
        ))
    };
    for n in &el.children {
        match n {
            Node::Element(p) if p.name == "point" => {
                loose.push(point(p)?);
                count += 1;
            }
            Node::Element(s) if s.name == "series" => {
                let mut points = Vec::new();
                for c in &s.children {
                    match c {
                        Node::Element(p) if p.name == "point" => {
                            points.push(point(p)?);
                            count += 1;
                        }
                        Node::Text(t) if t.trim().is_empty() => {}
                        Node::Element(other) => {
                            return Err(fail(other, "<series> holds <point> elements"));
                        }
                        Node::Text(_) => return Err(fail(s, "<series> holds <point> elements")),
                    }
                }
                out.push((
                    s.attr("name").unwrap_or("").to_owned(),
                    color_of(s)?.unwrap_or_else(|| pick(out.len())),
                    points,
                ));
            }
            Node::Text(t) if t.trim().is_empty() => {}
            Node::Element(other) => {
                return Err(fail(other, "<chart> holds <point> or <series> elements"));
            }
            Node::Text(_) => return Err(fail(el, "<chart> holds <point> or <series> elements")),
        }
        if count > MAX_POINTS {
            return Err(fail(el, "a chart has at most 1,000 points"));
        }
    }
    if !loose.is_empty() {
        out.insert(0, (String::new(), pick(0), loose));
    }
    Ok((out, palette))
}

/// A "nice" step for about five gridlines over `span`.
fn nice_step(span: f64) -> f64 {
    let raw = span / 5.0;
    let mag = 10f64.powf(raw.log10().floor());
    let norm = raw / mag;
    let nice = if norm <= 1.0 {
        1.0
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * mag
}

/// A number as dashboards write it: thousands grouped, `places` decimals
/// (default: as many as needed, up to two).
pub fn number(v: f64, places: Option<u8>) -> String {
    let fixed = places.map_or_else(
        || {
            let s = format!("{:.2}", v.abs());
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        },
        |p| format!("{:.*}", usize::from(p.min(10)), v.abs()),
    );
    let (int, frac) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let negative = v < 0.0 && fixed.chars().any(|c| c.is_ascii_digit() && c != '0');
    format!(
        "{}{grouped}{}{frac}",
        if negative { "-" } else { "" },
        if frac.is_empty() { "" } else { "." }
    )
}

fn fit(text: &str, font: Font, size: f64, width: f64) -> String {
    if fonts::width(font, size, text) <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        if fonts::width(font, size, &format!("{out}…")) > width {
            out.pop();
            break;
        }
    }
    format!("{out}…")
}

fn text(x: f64, y: f64, size: f64, font: Font, color: Rgb, t: String) -> Op {
    Op::Text {
        x,
        y,
        font,
        size,
        color,
        text: t,
    }
}

const GRID: Rgb = Rgb(0.88, 0.88, 0.88);
const AXIS_TEXT: Rgb = Rgb(0.35, 0.35, 0.35);
const WHITE: Rgb = Rgb(1.0, 1.0, 1.0);

/// `c` at `alpha` over white (areas' fill).
fn tint(c: Rgb, alpha: f64) -> Rgb {
    let mix = |v: f64| v.mul_add(alpha, 1.0 - alpha);
    Rgb(mix(c.0), mix(c.1), mix(c.2))
}

/// A small filled circle.
fn dot(x: f64, y: f64, r: f64, color: Rgb) -> Op {
    Op::Path {
        points: (0..16)
            .map(|i| {
                let a = std::f64::consts::TAU * f64::from(i) / 16.0;
                (x + r * a.cos(), y + r * a.sin())
            })
            .collect(),
        closed: true,
        fill: Some(color),
        stroke: Some(Stroke {
            color: WHITE,
            width: r * 0.4,
        }),
    }
}

/// A chart's height and what to draw, from its top left, at `width`.
///
/// # Errors
/// What's wrong with the chart element, at its line.
pub fn chart(el: &Element, font_size: f64, width: f64) -> Result<(f64, Vec<Op>), MarkupError> {
    let kind = match el.attr("type").unwrap_or("bar") {
        "bar" => Kind::Bar,
        "line" => Kind::Line,
        "area" => Kind::Area,
        "pie" => Kind::Pie,
        _ => return Err(fail(el, "type: bar, line, area or pie")),
    };
    let height = el
        .attr("height")
        .and_then(|h| h.trim_end_matches("pt").parse::<f64>().ok())
        .unwrap_or(180.0)
        .clamp(40.0, 700.0);
    let (all, palette) = series(el)?;
    let mut labels: Vec<String> = Vec::new();
    for (_, _, points) in &all {
        for (l, _, _) in points {
            if !labels.contains(l) {
                labels.push(l.clone());
            }
        }
    }
    let mut c = Chart::new(kind);
    c.title = el
        .attr("title")
        .filter(|t| !t.trim().is_empty())
        .map(str::to_owned);
    c.stacked = el.attr("stacked") == Some("true");
    c.horizontal = el.attr("orientation") == Some("horizontal");
    c.donut = el.attr("donut") == Some("true");
    c.legend = match el.attr("legend") {
        Some("false") => Legend::None,
        Some("top") => Legend::Top,
        _ => Legend::Bottom,
    };
    c.series = all
        .into_iter()
        .map(|(name, color, points)| {
            let at = |l: &String| points.iter().find(|p| &p.0 == l);
            Series {
                name,
                color,
                values: labels.iter().map(|l| at(l).map(|p| p.1)).collect(),
                colors: labels
                    .iter()
                    .enumerate()
                    .map(|(i, l)| match at(l) {
                        Some((_, _, Some(c))) => Some(*c),
                        // A pie's slices take the palette in turn.
                        _ if kind == Kind::Pie => Some(palette[i % palette.len().max(1)]),
                        _ => None,
                    })
                    .collect(),
            }
        })
        .collect();
    c.labels = labels;
    Ok((height, draw(&c, font_size, width, height)))
}

/// Draws `chart` in a `width` × `height` box, from its top left, with
/// text at about `font_size`.
pub fn draw(chart: &Chart, font_size: f64, width: f64, height: f64) -> Vec<Op> {
    let size = (font_size * 0.85).max(5.0);
    let font = Font::SANS;
    let mut ops = Vec::new();
    let mut top = 0.0;
    if let Some(title) = &chart.title {
        ops.push(text(
            0.0,
            font_size + 1.0,
            font_size + 1.0,
            font.bold(true),
            Rgb(0.1, 0.1, 0.1),
            fit(title, font.bold(true), font_size + 1.0, width),
        ));
        top = font_size * 1.8;
    }
    if chart.labels.is_empty()
        || chart
            .series
            .iter()
            .all(|s| s.values.iter().all(Option::is_none))
    {
        ops.push(text(
            0.0,
            top + size + 4.0,
            size,
            font,
            AXIS_TEXT,
            "No data".into(),
        ));
        return ops;
    }
    if chart.kind == Kind::Pie {
        pie(chart, &mut ops, top, width, height, size);
        return ops;
    }
    let legend = chart.series.len() > 1 && chart.legend != Legend::None;
    let mut bottom = height;
    if legend {
        let y = if chart.legend == Legend::Top {
            top += size * 1.8;
            top - size * 0.6
        } else {
            bottom -= size * 2.0;
            height - size * 0.5
        };
        let mut x = 0.0;
        for s in &chart.series {
            let w = size * 1.2 + fonts::width(font, size, &s.name);
            if x + w > width {
                break;
            }
            ops.push(Op::Rect {
                x,
                y: y - size * 0.8,
                w: size * 0.8,
                h: size * 0.8,
                fill: Some(s.color),
                stroke: None,
            });
            ops.push(text(
                x + size * 1.2,
                y,
                size,
                font,
                AXIS_TEXT,
                s.name.clone(),
            ));
            x += w + size * 1.5;
        }
    }
    if chart.kind == Kind::Bar && chart.horizontal {
        horizontal_bars(chart, &mut ops, top, width, bottom - top, size);
        return ops;
    }
    let n = chart.labels.len();
    let value = |s: &Series, i: usize| s.values.get(i).copied().flatten();
    // Where each series sits at each label: (low, high), stacked or not.
    let stacks: Vec<Vec<Option<(f64, f64)>>> = {
        let mut below_pos = vec![0.0; n];
        let mut below_neg = vec![0.0; n];
        chart
            .series
            .iter()
            .map(|s| {
                (0..n)
                    .map(|i| {
                        let v = value(s, i)?;
                        if !chart.stacked {
                            return Some((0.0, v));
                        }
                        let below = if v < 0.0 {
                            &mut below_neg[i]
                        } else {
                            &mut below_pos[i]
                        };
                        let low = *below;
                        *below += v;
                        Some((low, *below))
                    })
                    .collect()
            })
            .collect()
    };
    let (lo, hi) = stacks
        .iter()
        .flatten()
        .flatten()
        .fold((0.0f64, 0.0f64), |(lo, hi), (a, b)| {
            (lo.min(*a).min(*b), hi.max(*a).max(*b))
        });
    let hi = if (hi - lo).abs() < f64::EPSILON {
        lo + 1.0
    } else {
        hi
    };
    let step = nice_step(hi - lo);
    let lo = (lo / step).floor() * step;
    let hi = (hi / step).ceil() * step;
    let ticks: Vec<f64> = (0..=((hi - lo) / step).round() as usize)
        .map(|i| lo + step * i as f64)
        .collect();
    let axis_w = ticks
        .iter()
        .map(|t| fonts::width(font, size, &number(*t, None)))
        .fold(0.0, f64::max)
        + 6.0;
    let plot_x = axis_w;
    let plot_w = (width - axis_w - size).max(10.0);
    let plot_top = top + size / 2.0;
    let plot_h = (bottom - plot_top - size * 2.2).max(10.0);
    let y_of = |v: f64| plot_top + plot_h - (v - lo) / (hi - lo) * plot_h;
    for t in &ticks {
        let y = y_of(*t);
        ops.push(Op::Path {
            points: vec![(plot_x, y), (plot_x + plot_w, y)],
            closed: false,
            fill: None,
            stroke: Some(Stroke {
                color: if t.abs() < f64::EPSILON {
                    Rgb(0.6, 0.6, 0.6)
                } else {
                    GRID
                },
                width: 0.5,
            }),
        });
        let l = number(*t, None);
        ops.push(text(
            plot_x - 4.0 - fonts::width(font, size, &l),
            y + size * 0.35,
            size,
            font,
            AXIS_TEXT,
            l,
        ));
    }
    let band = plot_w / n.max(1) as f64;
    // Bars sit in bands; lines and areas run edge to edge.
    let x_of = |i: usize| {
        if chart.kind == Kind::Bar || n == 1 {
            plot_x + band * (i as f64 + 0.5)
        } else {
            plot_x + plot_w * i as f64 / (n - 1) as f64
        }
    };
    let spacing = if chart.kind == Kind::Bar || n == 1 {
        band
    } else {
        plot_w / (n - 1) as f64
    };
    // Labels under the plot, thinned out when they'd overlap.
    let widest = chart
        .labels
        .iter()
        .map(|l| fonts::width(font, size, l))
        .fold(0.0, f64::max);
    let every = ((widest + 6.0) / spacing).ceil().max(1.0) as usize;
    let max_label = spacing * every as f64 - 4.0;
    for (i, l) in chart.labels.iter().enumerate() {
        if i % every != 0 {
            continue;
        }
        let shown = fit(l, font, size, max_label);
        let w = fonts::width(font, size, &shown);
        let x = (x_of(i) - w / 2.0).clamp(0.0, (width - w).max(0.0));
        ops.push(text(
            x,
            plot_top + plot_h + size * 1.4,
            size,
            font,
            AXIS_TEXT,
            shown,
        ));
    }
    if chart.kind == Kind::Bar {
        let groups = if chart.stacked {
            1.0
        } else {
            chart.series.len() as f64
        };
        let bar_w = (band * 0.7 / groups).max(1.0);
        for (si, s) in chart.series.iter().enumerate() {
            for (i, at) in stacks[si].iter().enumerate() {
                let Some((low, high)) = at else {
                    continue;
                };
                let slot = if chart.stacked { 0.0 } else { si as f64 };
                let x = plot_x + band * i as f64 + band * 0.15 + bar_w * slot;
                let (y1, y2) = (y_of(low.max(*high)), y_of(low.min(*high)));
                ops.push(Op::Rect {
                    x,
                    y: y1,
                    w: bar_w,
                    h: (y2 - y1).max(0.0),
                    fill: Some(s.colors.get(i).copied().flatten().unwrap_or(s.color)),
                    stroke: chart.stacked.then_some(Stroke {
                        color: WHITE,
                        width: 0.5,
                    }),
                });
            }
        }
        return ops;
    }
    let base = y_of(0.0f64.clamp(lo, hi));
    for (si, s) in chart.series.iter().enumerate() {
        let points: Vec<(usize, f64, f64)> = stacks[si]
            .iter()
            .enumerate()
            .filter_map(|(i, at)| at.map(|(low, high)| (i, low, high)))
            .collect();
        if chart.kind == Kind::Area && points.len() > 1 {
            let mut outline: Vec<(f64, f64)> = points
                .iter()
                .map(|(i, _, h)| (x_of(*i), y_of(*h)))
                .collect();
            for (i, low, _) in points.iter().rev() {
                outline.push((x_of(*i), if chart.stacked { y_of(*low) } else { base }));
            }
            ops.push(Op::Path {
                points: outline,
                closed: true,
                fill: Some(tint(s.color, 0.25)),
                stroke: None,
            });
        }
        ops.push(Op::Path {
            points: points
                .iter()
                .map(|(i, _, h)| (x_of(*i), y_of(*h)))
                .collect(),
            closed: false,
            fill: None,
            stroke: Some(Stroke {
                color: s.color,
                width: 1.5,
            }),
        });
        if n <= 31 {
            for (i, _, h) in &points {
                ops.push(dot(x_of(*i), y_of(*h), (size * 0.3).max(1.5), s.color));
            }
        }
    }
    ops
}

/// Bars left to right, a row per label (as many as fit), labels on the
/// left.
fn horizontal_bars(chart: &Chart, ops: &mut Vec<Op>, top: f64, width: f64, height: f64, size: f64) {
    let font = Font::SANS;
    let n = chart.labels.len();
    let row_min = size * 1.6;
    let fits = ((height / row_min).floor() as usize).max(1);
    let (shown, more) = if n > fits {
        (
            fits.saturating_sub(1).max(1),
            n - fits.saturating_sub(1).max(1),
        )
    } else {
        (n, 0)
    };
    let row = (height / (shown + usize::from(more > 0)) as f64).min(size * 3.2);
    let label_w = chart
        .labels
        .iter()
        .take(shown)
        .map(|l| fonts::width(font, size, l))
        .fold(0.0, f64::max)
        .min(width * 0.35);
    let value = |s: &Series, i: usize| s.values.get(i).copied().flatten().unwrap_or(0.0);
    let total = |i: usize| -> f64 {
        if chart.stacked {
            chart.series.iter().map(|s| value(s, i).max(0.0)).sum()
        } else {
            chart.series.iter().map(|s| value(s, i)).fold(0.0, f64::max)
        }
    };
    let max = (0..n).map(total).fold(0.0, f64::max);
    let max = if max > 0.0 { max } else { 1.0 };
    let lone = chart.series.len() == 1 && chart.values;
    let value_w = if lone {
        (0..shown)
            .map(|i| fonts::width(font, size, &number(value(&chart.series[0], i), None)))
            .fold(0.0, f64::max)
            + 6.0
    } else {
        0.0
    };
    let plot_w = (width - label_w - 6.0 - value_w).max(10.0);
    let (room, label_w) = (label_w, label_w + 6.0);
    for i in 0..shown {
        let y = top + row * i as f64;
        let label = fit(&chart.labels[i], font, size, room);
        ops.push(text(
            room - fonts::width(font, size, &label),
            y + row / 2.0 + size * 0.35,
            size,
            font,
            Rgb(0.1, 0.1, 0.1),
            label,
        ));
        let bar_h = (row * 0.6).max(1.0);
        if chart.stacked {
            let mut x = label_w;
            for s in &chart.series {
                let v = value(s, i).max(0.0);
                if v <= 0.0 {
                    continue;
                }
                let w = v / max * plot_w;
                ops.push(Op::Rect {
                    x,
                    y: y + (row - bar_h) / 2.0,
                    w,
                    h: bar_h,
                    fill: Some(s.colors.get(i).copied().flatten().unwrap_or(s.color)),
                    stroke: Some(Stroke {
                        color: WHITE,
                        width: 0.5,
                    }),
                });
                x += w;
            }
        } else {
            let sub = bar_h / chart.series.len().max(1) as f64;
            for (j, s) in chart.series.iter().enumerate() {
                let v = value(s, i).max(0.0);
                ops.push(Op::Rect {
                    x: label_w,
                    y: y + (row - bar_h) / 2.0 + sub * j as f64,
                    w: v / max * plot_w,
                    h: (sub - 0.5).max(0.5),
                    fill: Some(s.colors.get(i).copied().flatten().unwrap_or(s.color)),
                    stroke: None,
                });
            }
            if lone {
                let v = value(&chart.series[0], i);
                ops.push(text(
                    label_w + v.max(0.0) / max * plot_w + 4.0,
                    y + row / 2.0 + size * 0.35,
                    size,
                    font,
                    AXIS_TEXT,
                    number(v, None),
                ));
            }
        }
    }
    if more > 0 {
        ops.push(text(
            label_w,
            top + row * shown as f64 + row / 2.0 + size * 0.35,
            size,
            font,
            AXIS_TEXT,
            format!("and {more} more"),
        ));
    }
}

fn pie(chart: &Chart, ops: &mut Vec<Op>, top: f64, width: f64, height: f64, size: f64) {
    let font = Font::SANS;
    let s = &chart.series[0];
    let value = |i: usize| s.values.get(i).copied().flatten().unwrap_or(0.0);
    let total: f64 = (0..chart.labels.len()).map(|i| value(i).max(0.0)).sum();
    let r = ((height - top) / 2.0 - 4.0).min(width / 4.0).max(5.0);
    let inner = if chart.donut { r * 0.63 } else { 0.0 };
    let (cx, cy) = (r + 2.0, top + (height - top) / 2.0);
    let mut angle = -std::f64::consts::FRAC_PI_2;
    let legend_x = cx + r + 16.0;
    let line = size * 1.5;
    let rows = ((height - top) / line).floor().max(1.0) as usize;
    let mut legend_y = cy - (chart.labels.len().min(rows) as f64 * line) / 2.0 + size;
    for (i, l) in chart.labels.iter().enumerate() {
        let color = s.colors.get(i).copied().flatten().unwrap_or(s.color);
        let v = value(i);
        let share = if total > 0.0 { v.max(0.0) / total } else { 0.0 };
        if share > 0.0 {
            let sweep = share * std::f64::consts::TAU;
            let steps = ((sweep / 0.05).ceil() as usize).max(2);
            let arc = |radius: f64, k: usize| {
                let a = angle + sweep * k as f64 / steps as f64;
                (cx + radius * a.cos(), cy + radius * a.sin())
            };
            let mut points: Vec<(f64, f64)> = (0..=steps).map(|k| arc(r, k)).collect();
            if inner > 0.0 {
                points.extend((0..=steps).rev().map(|k| arc(inner, k)));
            } else {
                points.insert(0, (cx, cy));
            }
            ops.push(Op::Path {
                points,
                closed: true,
                fill: Some(color),
                stroke: Some(Stroke {
                    color: WHITE,
                    width: if chart.donut { 1.5 } else { 0.75 },
                }),
            });
            angle += sweep;
        }
        if i < rows && legend_y < height {
            ops.push(Op::Rect {
                x: legend_x,
                y: legend_y - size * 0.8,
                w: size * 0.8,
                h: size * 0.8,
                fill: Some(color),
                stroke: None,
            });
            let pct = format!("{:.0}%", share * 100.0);
            let t = if chart.values {
                format!("{l}  {} · {pct}", number(v, None))
            } else {
                format!("{l} ({pct})")
            };
            ops.push(text(
                legend_x + size * 1.2,
                legend_y,
                size,
                font,
                AXIS_TEXT,
                fit(&t, font, size, width - legend_x - size * 1.2),
            ));
        }
        legend_y += line;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::parse;

    fn chart_el(markup: &str) -> Element {
        let root = parse(markup).unwrap();
        match &root.children[0] {
            Node::Element(e) => e.clone(),
            Node::Text(_) => panic!(),
        }
    }

    #[test]
    fn bars_are_drawn_per_point() {
        let el = chart_el(
            "<chart type=\"bar\" title=\"T\"><point label=\"a\" value=\"3\"/><point label=\"b\" value=\"7\"/></chart>",
        );
        let (h, ops) = chart(&el, 9.0, 400.0).unwrap();
        assert!((h - 180.0).abs() < f64::EPSILON);
        let bars = ops
            .iter()
            .filter(|o| matches!(o, Op::Rect { fill: Some(_), .. }))
            .count();
        assert_eq!(bars, 2);
    }

    #[test]
    fn pies_and_series_and_errors() {
        let el = chart_el(
            "<chart type=\"pie\"><point label=\"a\" value=\"1\"/><point label=\"b\" value=\"1\"/></chart>",
        );
        let (_, ops) = chart(&el, 9.0, 400.0).unwrap();
        assert_eq!(
            ops.iter()
                .filter(|o| matches!(o, Op::Path { closed: true, .. }))
                .count(),
            2
        );
        let el = chart_el(
            "<chart type=\"line\"><series name=\"x\"><point label=\"a\" value=\"1\"/></series><series name=\"y\"><point label=\"a\" value=\"2\"/></series></chart>",
        );
        let (_, ops) = chart(&el, 9.0, 400.0).unwrap();
        assert!(
            ops.iter()
                .any(|o| matches!(o, Op::Text { text, .. } if text == "y"))
        );
        let el = chart_el("<chart><point label=\"a\" value=\"lots\"/></chart>");
        assert!(chart(&el, 9.0, 400.0).is_err());
        assert!((nice_step(97.0) - 20.0).abs() < 1e-9);
    }

    #[test]
    fn stacked_areas_and_horizontal_bars() {
        let el = chart_el(
            "<chart type=\"area\" stacked=\"true\" legend=\"top\">\
             <series name=\"x\"><point label=\"a\" value=\"1\"/><point label=\"b\" value=\"2\"/></series>\
             <series name=\"y\"><point label=\"a\" value=\"3\"/><point label=\"b\" value=\"4\"/></series></chart>",
        );
        let (_, ops) = chart(&el, 9.0, 400.0).unwrap();
        // Two filled areas, the second over the first.
        let areas: Vec<&Vec<(f64, f64)>> = ops
            .iter()
            .filter_map(|o| match o {
                Op::Path {
                    points,
                    closed: true,
                    stroke: None,
                    ..
                } => Some(points),
                _ => None,
            })
            .collect();
        assert_eq!(areas.len(), 2);
        // The top series' bottom edge is the lower one's top edge.
        assert_eq!(areas[1][2], areas[0][1]);
        assert_eq!(areas[1][3], areas[0][0]);
        // The top of the stack (6) sets the axis.
        assert!(
            ops.iter()
                .any(|o| matches!(o, Op::Text { text, .. } if text == "6"))
        );

        let mut c = Chart::new(Kind::Bar);
        c.horizontal = true;
        c.values = true;
        c.labels = vec!["Network".into(), "Email".into()];
        c.series = vec![Series {
            name: "Tickets".into(),
            color: Rgb::BLACK,
            values: vec![Some(1234.5), Some(2.0)],
            colors: vec![],
        }];
        let ops = draw(&c, 9.0, 300.0, 100.0);
        assert!(
            ops.iter()
                .any(|o| matches!(o, Op::Text { text, .. } if text == "1,234.5"))
        );
        assert!(
            ops.iter()
                .any(|o| matches!(o, Op::Text { text, .. } if text == "Network"))
        );
    }

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(number(1_234_567.891, None), "1,234,567.89");
        assert_eq!(number(-1000.0, None), "-1,000");
        assert_eq!(number(0.5, Some(2)), "0.50");
        assert_eq!(number(12.0, None), "12");
        assert_eq!(number(-0.001, None), "0");
    }
}
