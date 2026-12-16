//! Charts drawn as vector shapes: bar, line and pie, from `<point>`
//! elements (one series) or `<series>` elements holding them.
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
    clippy::too_many_lines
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

struct Series {
    name: String,
    color: Rgb,
    points: Vec<(String, f64, Option<Rgb>)>,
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

fn series(el: &Element) -> Result<Vec<Series>, MarkupError> {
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
    let mut out: Vec<Series> = Vec::new();
    let mut loose = Series {
        name: String::new(),
        color: pick(0),
        points: Vec::new(),
    };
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
                loose.points.push(point(p)?);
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
                out.push(Series {
                    name: s.attr("name").unwrap_or("").to_owned(),
                    color: color_of(s)?.unwrap_or_else(|| pick(out.len())),
                    points,
                });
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
    if !loose.points.is_empty() {
        out.insert(0, loose);
    }
    Ok(out)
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

fn label(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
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

/// A chart's height and what to draw, from its top left, at `width`.
///
/// # Errors
/// What's wrong with the chart element, at its line.
pub fn chart(el: &Element, font_size: f64, width: f64) -> Result<(f64, Vec<Op>), MarkupError> {
    let kind = el.attr("type").unwrap_or("bar");
    if !matches!(kind, "bar" | "line" | "pie") {
        return Err(fail(el, "type: bar, line or pie"));
    }
    let height = el
        .attr("height")
        .and_then(|h| h.trim_end_matches("pt").parse::<f64>().ok())
        .unwrap_or(180.0)
        .clamp(40.0, 700.0);
    let all = series(el)?;
    let size = (font_size * 0.85).max(6.0);
    let font = Font::SANS;
    let mut ops = Vec::new();
    let mut top = 0.0;
    if let Some(title) = el.attr("title").filter(|t| !t.trim().is_empty()) {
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
    if all.iter().all(|s| s.points.is_empty()) {
        ops.push(text(
            0.0,
            top + size + 4.0,
            size,
            font,
            AXIS_TEXT,
            "No data".into(),
        ));
        return Ok((height, ops));
    }
    let legend = all.len() > 1 && el.attr("legend") != Some("false");
    if kind == "pie" {
        pie(&all[0], &mut ops, top, width, height, size);
        return Ok((height, ops));
    }
    let legend_h = if legend { size * 2.0 } else { 0.0 };
    let labels: Vec<String> = {
        let mut seen: Vec<String> = Vec::new();
        for s in &all {
            for (l, _, _) in &s.points {
                if !seen.contains(l) {
                    seen.push(l.clone());
                }
            }
        }
        seen
    };
    let values = all.iter().flat_map(|s| s.points.iter().map(|p| p.1));
    let (lo, hi) = values.fold((0.0f64, 0.0f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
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
        .map(|t| fonts::width(font, size, &label(*t)))
        .fold(0.0, f64::max)
        + 6.0;
    let plot_x = axis_w;
    let plot_w = (width - axis_w).max(10.0);
    let plot_top = top + size / 2.0;
    let plot_h = (height - plot_top - size * 2.2 - legend_h).max(10.0);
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
        let l = label(*t);
        ops.push(text(
            plot_x - 4.0 - fonts::width(font, size, &l),
            y + size * 0.35,
            size,
            font,
            AXIS_TEXT,
            l,
        ));
    }
    let band = plot_w / labels.len().max(1) as f64;
    // Labels under the plot, thinned out when they'd overlap.
    let widest = labels
        .iter()
        .map(|l| fonts::width(font, size, l))
        .fold(0.0, f64::max);
    let every = ((widest + 6.0) / band).ceil().max(1.0) as usize;
    let max_label = band * every as f64 - 4.0;
    for (i, l) in labels.iter().enumerate() {
        if i % every != 0 {
            continue;
        }
        let shown = fit(l, font, size, max_label);
        let w = fonts::width(font, size, &shown);
        ops.push(text(
            plot_x + band * (i as f64 + 0.5) - w / 2.0,
            plot_top + plot_h + size * 1.4,
            size,
            font,
            AXIS_TEXT,
            shown,
        ));
    }
    if kind == "bar" {
        let n = all.len() as f64;
        let bar_w = (band * 0.7 / n).max(1.0);
        for (si, s) in all.iter().enumerate() {
            for (l, v, c) in &s.points {
                let Some(i) = labels.iter().position(|x| x == l) else {
                    continue;
                };
                let x = plot_x + band * i as f64 + band * 0.15 + bar_w * si as f64;
                let (y1, y2) = (y_of(v.max(0.0)), y_of(v.min(0.0)));
                ops.push(Op::Rect {
                    x,
                    y: y1,
                    w: bar_w,
                    h: (y2 - y1).max(0.0),
                    fill: Some(c.unwrap_or(s.color)),
                    stroke: None,
                });
            }
        }
    } else {
        for s in &all {
            let points: Vec<(f64, f64)> = s
                .points
                .iter()
                .filter_map(|(l, v, _)| {
                    let i = labels.iter().position(|x| x == l)?;
                    Some((plot_x + band * (i as f64 + 0.5), y_of(*v)))
                })
                .collect();
            ops.push(Op::Path {
                points: points.clone(),
                closed: false,
                fill: None,
                stroke: Some(Stroke {
                    color: s.color,
                    width: 1.5,
                }),
            });
            for (x, y) in points {
                ops.push(Op::Rect {
                    x: x - 1.75,
                    y: y - 1.75,
                    w: 3.5,
                    h: 3.5,
                    fill: Some(s.color),
                    stroke: None,
                });
            }
        }
    }
    if legend {
        let mut x = plot_x;
        let y = height - size * 0.5;
        for s in &all {
            ops.push(Op::Rect {
                x,
                y: y - size * 0.8,
                w: size * 0.8,
                h: size * 0.8,
                fill: Some(s.color),
                stroke: None,
            });
            x += size * 1.2;
            ops.push(text(x, y, size, font, AXIS_TEXT, s.name.clone()));
            x += fonts::width(font, size, &s.name) + size * 1.5;
        }
    }
    Ok((height, ops))
}

fn pie(s: &Series, ops: &mut Vec<Op>, top: f64, width: f64, height: f64, size: f64) {
    let font = Font::SANS;
    let total: f64 = s.points.iter().map(|p| p.1.max(0.0)).sum();
    let r = ((height - top) / 2.0 - 4.0).min(width / 4.0).max(5.0);
    let (cx, cy) = (r + 2.0, top + (height - top) / 2.0);
    let palette: Vec<Rgb> = PALETTE.iter().filter_map(|c| Rgb::parse(c)).collect();
    let mut angle = -std::f64::consts::FRAC_PI_2;
    let legend_x = cx + r + 16.0;
    let mut legend_y = cy - (s.points.len() as f64 * size * 1.5) / 2.0 + size;
    for (i, (l, v, c)) in s.points.iter().enumerate() {
        let color = c.unwrap_or(palette[i % palette.len()]);
        let share = if total > 0.0 { v.max(0.0) / total } else { 0.0 };
        if share > 0.0 {
            let sweep = share * std::f64::consts::TAU;
            let steps = ((sweep / 0.05).ceil() as usize).max(2);
            let mut points = vec![(cx, cy)];
            for k in 0..=steps {
                let a = angle + sweep * k as f64 / steps as f64;
                points.push((cx + r * a.cos(), cy + r * a.sin()));
            }
            ops.push(Op::Path {
                points,
                closed: true,
                fill: Some(color),
                stroke: Some(Stroke {
                    color: Rgb(1.0, 1.0, 1.0),
                    width: 0.75,
                }),
            });
            angle += sweep;
        }
        if legend_y < height {
            ops.push(Op::Rect {
                x: legend_x,
                y: legend_y - size * 0.8,
                w: size * 0.8,
                h: size * 0.8,
                fill: Some(color),
                stroke: None,
            });
            let t = format!("{l} ({:.0}%)", share * 100.0);
            ops.push(text(
                legend_x + size * 1.2,
                legend_y,
                size,
                font,
                AXIS_TEXT,
                fit(&t, font, size, width - legend_x - size * 1.2),
            ));
        }
        legend_y += size * 1.5;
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
}
