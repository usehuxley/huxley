//! A code visual's SVG (ADR-134) drawn as PDF operations, for dashboard
//! exports. The SVG is the one [`crate::svgcode`] cleaned, parsed against
//! the same allow-list, so only drawing elements arrive here: `<g>` with
//! transforms, rectangles (rounded too), circles, ellipses, lines,
//! polylines, polygons, paths (every command, curves and arcs flattened
//! into short lines) and text. Paint is a color; opacity is blended with
//! the white page (PDF 1.4 transparency would need graphics states for
//! little gain), and text is drawn level (a rotation moves where it sits,
//! not its baseline). Everything is clipped to the box it's drawn in.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::many_single_char_names // geometry: x, y, w, h
)]

use std::f64::consts::{PI, TAU};

use crate::RenderError;
use crate::fonts::{self, Family, Font};
use crate::pdf::{Op, Rgb, Stroke};
use crate::svgcode::{Element, HEIGHT, Node, WIDTH, parse};

/// An affine transform `[a b c d e f]`: `x' = a x + c y + e`,
/// `y' = b x + d y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Matrix([f64; 6]);

impl Matrix {
    const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// `self` after `inner`: points go through `inner` first.
    fn then(self, inner: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = inner.0;
        Self([
            a * a2 + c * b2,
            b * a2 + d * b2,
            a * c2 + c * d2,
            b * c2 + d * d2,
            a * e2 + c * f2 + e,
            b * e2 + d * f2 + f,
        ])
    }

    fn apply(self, (x, y): (f64, f64)) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// How much lengths grow (the square root of the area's scale).
    fn scale(self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        (a * d - b * c).abs().sqrt()
    }
}

/// Numbers in a list: separated by spaces or commas, `1-2` and `.5.5`
/// included.
fn numbers(s: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<f64>| {
        if let Ok(v) = cur.parse::<f64>()
            && v.is_finite()
        {
            out.push(v);
        }
        cur.clear();
    };
    for c in s.chars() {
        match c {
            '.' if cur.contains('.') && !cur.contains(['e', 'E']) => {
                flush(&mut cur, &mut out);
                cur.push(c);
            }
            '-' | '+' if !(cur.ends_with('e') || cur.ends_with('E')) => {
                flush(&mut cur, &mut out);
                cur.push(c);
            }
            '0'..='9' | '.' | 'e' | 'E' | '-' | '+' => cur.push(c),
            _ => flush(&mut cur, &mut out),
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn transform(s: &str) -> Matrix {
    let mut m = Matrix::IDENTITY;
    let mut rest = s.trim();
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let n = numbers(&rest[open + 1..open + close]);
        let arg = |i: usize, default: f64| n.get(i).copied().unwrap_or(default);
        let t = match name {
            "matrix" if n.len() == 6 => Matrix([n[0], n[1], n[2], n[3], n[4], n[5]]),
            "translate" => Matrix([1.0, 0.0, 0.0, 1.0, arg(0, 0.0), arg(1, 0.0)]),
            "scale" => Matrix([arg(0, 1.0), 0.0, 0.0, arg(1, arg(0, 1.0)), 0.0, 0.0]),
            "rotate" => {
                let (sin, cos) = arg(0, 0.0).to_radians().sin_cos();
                let r = Matrix([cos, sin, -sin, cos, 0.0, 0.0]);
                let (cx, cy) = (arg(1, 0.0), arg(2, 0.0));
                Matrix([1.0, 0.0, 0.0, 1.0, cx, cy])
                    .then(r)
                    .then(Matrix([1.0, 0.0, 0.0, 1.0, -cx, -cy]))
            }
            "skewX" => Matrix([1.0, 0.0, arg(0, 0.0).to_radians().tan(), 1.0, 0.0, 0.0]),
            "skewY" => Matrix([1.0, arg(0, 0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
            _ => Matrix::IDENTITY,
        };
        m = m.then(t);
        rest = rest[open + close + 1..].trim();
    }
    m
}

/// CSS color names a template is likely to use.
const NAMES: &[(&str, &str)] = &[
    ("black", "#000000"),
    ("white", "#ffffff"),
    ("red", "#ff0000"),
    ("green", "#008000"),
    ("blue", "#0000ff"),
    ("yellow", "#ffff00"),
    ("orange", "#ffa500"),
    ("purple", "#800080"),
    ("pink", "#ffc0cb"),
    ("brown", "#a52a2a"),
    ("gray", "#808080"),
    ("grey", "#808080"),
    ("lightgray", "#d3d3d3"),
    ("lightgrey", "#d3d3d3"),
    ("darkgray", "#a9a9a9"),
    ("darkgrey", "#a9a9a9"),
    ("silver", "#c0c0c0"),
    ("navy", "#000080"),
    ("teal", "#008080"),
    ("olive", "#808000"),
    ("maroon", "#800000"),
    ("lime", "#00ff00"),
    ("aqua", "#00ffff"),
    ("cyan", "#00ffff"),
    ("fuchsia", "#ff00ff"),
    ("magenta", "#ff00ff"),
    ("gold", "#ffd700"),
    ("indigo", "#4b0082"),
    ("violet", "#ee82ee"),
    ("crimson", "#dc143c"),
    ("tomato", "#ff6347"),
    ("coral", "#ff7f50"),
    ("salmon", "#fa8072"),
    ("steelblue", "#4682b4"),
    ("slategray", "#708090"),
    ("slategrey", "#708090"),
    ("darkgreen", "#006400"),
    ("darkblue", "#00008b"),
    ("darkred", "#8b0000"),
    ("whitesmoke", "#f5f5f5"),
    ("gainsboro", "#dcdcdc"),
];

/// A paint: a color and its alpha, or nothing (`None`: not a paint).
#[allow(clippy::option_option)] // not a paint, `none`, or a color
fn paint(v: &str) -> Option<Option<(Rgb, f64)>> {
    let v = v.trim();
    if v == "none" || v.eq_ignore_ascii_case("transparent") {
        return Some(None);
    }
    if v == "currentColor" {
        return Some(Some((Rgb::BLACK, 1.0)));
    }
    if let Some(hex) = v.strip_prefix('#') {
        let (rgb, alpha) = match hex.len() {
            4 => (&hex[..3], Some(&hex[3..])),
            8 => (&hex[..6], Some(&hex[6..])),
            _ => (hex, None),
        };
        let color = Rgb::parse(&format!("#{rgb}"))?;
        let a = match alpha {
            Some(a) if a.len() == 1 => f64::from(u8::from_str_radix(&a.repeat(2), 16).ok()?),
            Some(a) => f64::from(u8::from_str_radix(a, 16).ok()?),
            None => 255.0,
        } / 255.0;
        return Some(Some((color, a)));
    }
    if let Some(inner) = v
        .strip_prefix("rgba(")
        .or_else(|| v.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() < 3 {
            return None;
        }
        let channel = |p: &str| -> Option<f64> {
            match p.strip_suffix('%') {
                Some(pct) => pct.parse::<f64>().ok().map(|v| v / 100.0),
                None => p.parse::<f64>().ok().map(|v| v / 255.0),
            }
            .map(|v| v.clamp(0.0, 1.0))
        };
        let a = match parts.get(3) {
            Some(a) => match a.strip_suffix('%') {
                Some(pct) => pct.parse::<f64>().ok()? / 100.0,
                None => a.parse::<f64>().ok()?,
            },
            None => 1.0,
        };
        return Some(Some((
            Rgb(channel(parts[0])?, channel(parts[1])?, channel(parts[2])?),
            a.clamp(0.0, 1.0),
        )));
    }
    let lower = v.to_ascii_lowercase();
    NAMES
        .iter()
        .find(|(n, _)| *n == lower)
        .and_then(|(_, hex)| Rgb::parse(hex))
        .map(|c| Some((c, 1.0)))
}

/// `color` at `alpha` over the white page.
fn over_white(c: Rgb, alpha: f64) -> Rgb {
    let a = alpha.clamp(0.0, 1.0);
    let mix = |v: f64| v.mul_add(a, 1.0 - a);
    Rgb(mix(c.0), mix(c.1), mix(c.2))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Anchor {
    Start,
    Middle,
    End,
}

/// What children inherit.
#[derive(Debug, Clone, Copy)]
struct Style {
    fill: Option<(Rgb, f64)>,
    stroke: Option<(Rgb, f64)>,
    stroke_width: f64,
    opacity: f64,
    fill_opacity: f64,
    stroke_opacity: f64,
    font_size: f64,
    bold: bool,
    mono: bool,
    anchor: Anchor,
    /// How far below `y` the baseline sits, in ems.
    baseline: f64,
    even_odd: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: Some((Rgb::BLACK, 1.0)),
            stroke: None,
            stroke_width: 1.0,
            opacity: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            font_size: 16.0,
            bold: false,
            mono: false,
            anchor: Anchor::Start,
            baseline: 0.0,
            even_odd: false,
        }
    }
}

/// A length: `px` as is, `em` by the font size, `%` of `of`.
fn length(v: &str, font_size: f64, of: f64) -> Option<f64> {
    let v = v.trim();
    if let Some(p) = v.strip_suffix('%') {
        return p.trim().parse::<f64>().ok().map(|p| p / 100.0 * of);
    }
    if let Some(e) = v.strip_suffix("em") {
        return e.trim().parse::<f64>().ok().map(|e| e * font_size);
    }
    v.strip_suffix("px")
        .unwrap_or(v)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn styled(el: &Element, parent: Style, view: (f64, f64)) -> Style {
    let mut s = parent;
    // Opacity applies to the element (and its group) as a whole: here it
    // multiplies down to the shapes.
    s.opacity = 1.0;
    let get = |k: &str| el.attrs.get(k).map(String::as_str);
    if let Some(f) = get("font-size").and_then(|v| length(v, parent.font_size, parent.font_size)) {
        s.font_size = f.max(0.0);
    }
    if let Some(p) = get("fill").and_then(paint) {
        s.fill = p;
    }
    if let Some(p) = get("stroke").and_then(paint) {
        s.stroke = p;
    }
    let diagonal = (view.0.hypot(view.1)) / std::f64::consts::SQRT_2;
    if let Some(w) = get("stroke-width").and_then(|v| length(v, s.font_size, diagonal)) {
        s.stroke_width = w.max(0.0);
    }
    let fraction = |v: &str| length(v, 1.0, 1.0).map(|v| v.clamp(0.0, 1.0));
    if let Some(o) = get("opacity").and_then(fraction) {
        s.opacity = o;
    }
    if let Some(o) = get("fill-opacity").and_then(fraction) {
        s.fill_opacity = o;
    }
    if let Some(o) = get("stroke-opacity").and_then(fraction) {
        s.stroke_opacity = o;
    }
    if let Some(w) = get("font-weight") {
        s.bold = match w.trim() {
            "bold" | "bolder" => true,
            "normal" | "lighter" => false,
            n => n.parse::<u32>().map_or(s.bold, |n| n >= 600),
        };
    }
    if let Some(f) = get("font-family") {
        s.mono = f.to_ascii_lowercase().contains("mono");
    }
    if let Some(a) = get("text-anchor") {
        s.anchor = match a.trim() {
            "middle" => Anchor::Middle,
            "end" => Anchor::End,
            _ => Anchor::Start,
        };
    }
    if let Some(b) = get("dominant-baseline") {
        s.baseline = match b.trim() {
            "middle" | "central" => 0.35,
            "hanging" | "text-before-edge" | "text-top" => 0.8,
            "text-after-edge" | "text-bottom" | "ideographic" => -0.2,
            _ => 0.0,
        };
    }
    if let Some(r) = get("fill-rule") {
        s.even_odd = r.trim() == "evenodd";
    }
    s
}

/// Points along a cubic Bézier, `p0` left out.
fn cubic(
    out: &mut Vec<(f64, f64)>,
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
) {
    const STEPS: usize = 16;
    for i in 1..=STEPS {
        let t = i as f64 / STEPS as f64;
        let u = 1.0 - t;
        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push((
            a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
            a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
        ));
    }
}

/// Points along an elliptical arc (SVG's endpoint form), `from` left out.
#[allow(clippy::many_single_char_names, clippy::similar_names)]
fn arc(
    out: &mut Vec<(f64, f64)>,
    from: (f64, f64),
    (rx, ry): (f64, f64),
    rotation: f64,
    (large, sweep): (bool, bool),
    to: (f64, f64),
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < f64::EPSILON || ry < f64::EPSILON || from == to {
        out.push(to);
        return;
    }
    let (sin, cos) = rotation.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut k = if den > 0.0 { (num / den).sqrt() } else { 0.0 };
    if large == sweep {
        k = -k;
    }
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let (cx, cy) = (
        cos * cx1 - sin * cy1 + f64::midpoint(from.0, to.0),
        sin * cx1 + cos * cy1 + f64::midpoint(from.1, to.1),
    );
    let angle = |ux: f64, uy: f64| uy.atan2(ux);
    let start = angle((x1 - cx1) / rx, (y1 - cy1) / ry);
    let end = angle((-x1 - cx1) / rx, (-y1 - cy1) / ry);
    let mut delta = end - start;
    if sweep && delta < 0.0 {
        delta += TAU;
    } else if !sweep && delta > 0.0 {
        delta -= TAU;
    }
    let steps = ((delta.abs() / (PI / 18.0)).ceil() as usize).clamp(2, 72);
    for i in 1..=steps {
        let a = start + delta * i as f64 / steps as f64;
        let (s, c) = a.sin_cos();
        let (px, py) = (rx * c, ry * s);
        out.push((cos * px - sin * py + cx, sin * px + cos * py + cy));
    }
    if let Some(last) = out.last_mut() {
        *last = to;
    }
}

type Subpaths = Vec<(Vec<(f64, f64)>, bool)>;

/// Path data as subpaths of points (in the path's own coordinates).
#[allow(clippy::too_many_lines)] // one arm per command
fn path_data(d: &str) -> Subpaths {
    // Commands with their numbers.
    let mut commands: Vec<(char, Vec<f64>)> = Vec::new();
    let mut start = None;
    for (i, c) in d.char_indices() {
        if c.is_ascii_alphabetic() && c != 'e' && c != 'E' {
            if let Some((cmd, from)) = start {
                commands.push((cmd, numbers(&d[from..i])));
            }
            start = Some((c, i + 1));
        }
    }
    if let Some((cmd, from)) = start {
        commands.push((cmd, numbers(&d[from..])));
    }
    let mut out: Subpaths = Vec::new();
    let mut cur: Vec<(f64, f64)> = Vec::new();
    let (mut x, mut y) = (0.0, 0.0);
    let mut begin = (0.0, 0.0);
    // The last control point, for S and T.
    let mut last_cubic: Option<(f64, f64)> = None;
    let mut last_quad: Option<(f64, f64)> = None;
    let finish = |cur: &mut Vec<(f64, f64)>, out: &mut Subpaths, closed: bool| {
        if cur.len() > 1 || (closed && !cur.is_empty()) {
            out.push((std::mem::take(cur), closed));
        } else {
            cur.clear();
        }
    };
    for (cmd, n) in commands {
        let rel = cmd.is_ascii_lowercase();
        let at = |x: f64, y: f64, dx: f64, dy: f64| if rel { (x + dx, y + dy) } else { (dx, dy) };
        match cmd.to_ascii_uppercase() {
            'M' => {
                for (i, pair) in n.as_chunks::<2>().0.iter().enumerate() {
                    let p = at(x, y, pair[0], pair[1]);
                    if i == 0 {
                        finish(&mut cur, &mut out, false);
                        begin = p;
                    }
                    cur.push(p);
                    (x, y) = p;
                }
                last_cubic = None;
                last_quad = None;
            }
            'L' => {
                for pair in n.as_chunks::<2>().0 {
                    let p = at(x, y, pair[0], pair[1]);
                    cur.push(p);
                    (x, y) = p;
                }
                last_cubic = None;
                last_quad = None;
            }
            'H' => {
                for v in &n {
                    x = if rel { x + v } else { *v };
                    cur.push((x, y));
                }
                last_cubic = None;
                last_quad = None;
            }
            'V' => {
                for v in &n {
                    y = if rel { y + v } else { *v };
                    cur.push((x, y));
                }
                last_cubic = None;
                last_quad = None;
            }
            'C' => {
                for c in n.as_chunks::<6>().0 {
                    let (p1, p2, p3) = (
                        at(x, y, c[0], c[1]),
                        at(x, y, c[2], c[3]),
                        at(x, y, c[4], c[5]),
                    );
                    if cur.is_empty() {
                        cur.push((x, y));
                    }
                    cubic(&mut cur, (x, y), p1, p2, p3);
                    last_cubic = Some(p2);
                    (x, y) = p3;
                }
                last_quad = None;
            }
            'S' => {
                for c in n.as_chunks::<4>().0 {
                    let p1 = last_cubic.map_or((x, y), |(cx, cy)| (2.0 * x - cx, 2.0 * y - cy));
                    let (p2, p3) = (at(x, y, c[0], c[1]), at(x, y, c[2], c[3]));
                    if cur.is_empty() {
                        cur.push((x, y));
                    }
                    cubic(&mut cur, (x, y), p1, p2, p3);
                    last_cubic = Some(p2);
                    (x, y) = p3;
                }
                last_quad = None;
            }
            'Q' | 'T' => {
                let smooth = cmd.eq_ignore_ascii_case(&'T');
                for c in n.chunks_exact(if smooth { 2 } else { 4 }) {
                    let (q, p3) = if smooth {
                        (
                            last_quad.map_or((x, y), |(qx, qy)| (2.0 * x - qx, 2.0 * y - qy)),
                            at(x, y, c[0], c[1]),
                        )
                    } else {
                        (at(x, y, c[0], c[1]), at(x, y, c[2], c[3]))
                    };
                    // As a cubic.
                    let p1 = (x + 2.0 / 3.0 * (q.0 - x), y + 2.0 / 3.0 * (q.1 - y));
                    let p2 = (
                        p3.0 + 2.0 / 3.0 * (q.0 - p3.0),
                        p3.1 + 2.0 / 3.0 * (q.1 - p3.1),
                    );
                    if cur.is_empty() {
                        cur.push((x, y));
                    }
                    cubic(&mut cur, (x, y), p1, p2, p3);
                    last_quad = Some(q);
                    (x, y) = p3;
                }
                last_cubic = None;
            }
            'A' => {
                for c in n.as_chunks::<7>().0 {
                    let to = at(x, y, c[5], c[6]);
                    if cur.is_empty() {
                        cur.push((x, y));
                    }
                    arc(
                        &mut cur,
                        (x, y),
                        (c[0], c[1]),
                        c[2],
                        (c[3] != 0.0, c[4] != 0.0),
                        to,
                    );
                    (x, y) = to;
                }
                last_cubic = None;
                last_quad = None;
            }
            'Z' => {
                finish(&mut cur, &mut out, true);
                (x, y) = begin;
                last_cubic = None;
                last_quad = None;
            }
            _ => {}
        }
    }
    finish(&mut cur, &mut out, false);
    out
}

/// Points around an ellipse.
fn ellipse(cx: f64, cy: f64, rx: f64, ry: f64) -> Vec<(f64, f64)> {
    const STEPS: usize = 64;
    (0..STEPS)
        .map(|i| {
            let a = TAU * i as f64 / STEPS as f64;
            (cx + rx * a.cos(), cy + ry * a.sin())
        })
        .collect()
}

/// A rectangle's outline, its corners rounded by `rx`/`ry`.
fn rounded(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Vec<(f64, f64)> {
    let (rx, ry) = (rx.clamp(0.0, w / 2.0), ry.clamp(0.0, h / 2.0));
    if rx <= 0.0 || ry <= 0.0 {
        return vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    }
    let mut out = Vec::new();
    // Corners clockwise from the top right, each a quarter turn.
    for (cx, cy, from) in [
        (x + w - rx, y + ry, -PI / 2.0),
        (x + w - rx, y + h - ry, 0.0),
        (x + rx, y + h - ry, PI / 2.0),
        (x + rx, y + ry, PI),
    ] {
        for i in 0..=6 {
            let a = from + PI / 2.0 * f64::from(i) / 6.0;
            out.push((cx + rx * a.cos(), cy + ry * a.sin()));
        }
    }
    out
}

struct Drawer {
    ops: Vec<Op>,
    view: (f64, f64),
}

impl Drawer {
    fn num(el: &Element, key: &str, style: &Style, of: f64) -> f64 {
        el.attrs
            .get(key)
            .and_then(|v| length(v, style.font_size, of))
            .unwrap_or(0.0)
    }

    fn shape(&mut self, subpaths: Subpaths, m: Matrix, s: &Style, fillable: bool) {
        let fill = s
            .fill
            .filter(|_| fillable)
            .map(|(c, a)| over_white(c, a * s.fill_opacity * s.opacity))
            .filter(|_| s.fill_opacity * s.opacity > 0.0);
        let stroke = s
            .stroke
            .filter(|_| s.stroke_width > 0.0 && s.stroke_opacity * s.opacity > 0.0)
            .map(|(c, a)| Stroke {
                color: over_white(c, a * s.stroke_opacity * s.opacity),
                width: s.stroke_width * m.scale(),
            });
        if fill.is_none() && stroke.is_none() {
            return;
        }
        let subpaths: Subpaths = subpaths
            .into_iter()
            .map(|(points, closed)| (points.into_iter().map(|p| m.apply(p)).collect(), closed))
            .collect();
        if subpaths.is_empty() {
            return;
        }
        self.ops.push(Op::Shape {
            subpaths,
            fill,
            stroke,
            even_odd: s.even_odd,
        });
    }

    fn text(&mut self, el: &Element, m: Matrix, s: &Style) {
        fn gather(nodes: &[Node], out: &mut String) {
            for n in nodes {
                match n {
                    Node::Text(t) => out.push_str(t),
                    Node::Element(e) if e.name == "tspan" => gather(&e.children, out),
                    Node::Element(_) => {}
                }
            }
        }
        let mut text = String::new();
        gather(&el.children, &mut text);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some((color, alpha)) = s.fill else {
            return;
        };
        if text.is_empty() || s.font_size <= 0.0 {
            return;
        }
        let first = |k: &str| {
            el.attrs
                .get(k)
                .map_or(0.0, |v| numbers(v).first().copied().unwrap_or(0.0))
        };
        let x = el
            .attrs
            .get("x")
            .and_then(|v| {
                v.split([' ', ','])
                    .next()
                    .and_then(|v| length(v, s.font_size, self.view.0))
            })
            .unwrap_or(0.0)
            + first("dx");
        let y = el
            .attrs
            .get("y")
            .and_then(|v| {
                v.split([' ', ','])
                    .next()
                    .and_then(|v| length(v, s.font_size, self.view.1))
            })
            .unwrap_or(0.0)
            + first("dy")
            + s.baseline * s.font_size;
        let size = s.font_size * m.scale();
        if size < 0.5 {
            return;
        }
        let font = Font {
            family: if s.mono { Family::Mono } else { Family::Sans },
            bold: s.bold,
            italic: false,
        };
        let (px, py) = m.apply((x, y));
        let w = fonts::width(font, size, &text);
        let px = match s.anchor {
            Anchor::Start => px,
            Anchor::Middle => px - w / 2.0,
            Anchor::End => px - w,
        };
        self.ops.push(Op::Text {
            x: px,
            y: py,
            font,
            size,
            color: over_white(color, alpha * s.fill_opacity * s.opacity),
            text,
        });
    }

    fn element(&mut self, el: &Element, parent_m: Matrix, parent: &Style) {
        let mut s = styled(el, *parent, self.view);
        // Group opacity multiplies down.
        s.opacity *= parent.opacity;
        let m = el
            .attrs
            .get("transform")
            .map_or(parent_m, |t| parent_m.then(transform(t)));
        let (vw, vh) = self.view;
        let diagonal = vw.hypot(vh) / std::f64::consts::SQRT_2;
        match el.name.as_str() {
            "g" | "svg" => {
                for child in &el.children {
                    if let Node::Element(c) = child {
                        self.element(c, m, &s);
                    }
                }
            }
            "rect" => {
                let (x, y) = (Self::num(el, "x", &s, vw), Self::num(el, "y", &s, vh));
                let (w, h) = (
                    Self::num(el, "width", &s, vw),
                    Self::num(el, "height", &s, vh),
                );
                if w <= 0.0 || h <= 0.0 {
                    return;
                }
                let rx = el.attrs.get("rx").and_then(|v| length(v, s.font_size, vw));
                let ry = el.attrs.get("ry").and_then(|v| length(v, s.font_size, vh));
                let (rx, ry) = (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0));
                self.shape(vec![(rounded(x, y, w, h, rx, ry), true)], m, &s, true);
            }
            "circle" => {
                let r = Self::num(el, "r", &s, diagonal);
                if r > 0.0 {
                    let (cx, cy) = (Self::num(el, "cx", &s, vw), Self::num(el, "cy", &s, vh));
                    self.shape(vec![(ellipse(cx, cy, r, r), true)], m, &s, true);
                }
            }
            "ellipse" => {
                let (rx, ry) = (Self::num(el, "rx", &s, vw), Self::num(el, "ry", &s, vh));
                if rx > 0.0 && ry > 0.0 {
                    let (cx, cy) = (Self::num(el, "cx", &s, vw), Self::num(el, "cy", &s, vh));
                    self.shape(vec![(ellipse(cx, cy, rx, ry), true)], m, &s, true);
                }
            }
            "line" => {
                let points = vec![
                    (Self::num(el, "x1", &s, vw), Self::num(el, "y1", &s, vh)),
                    (Self::num(el, "x2", &s, vw), Self::num(el, "y2", &s, vh)),
                ];
                self.shape(vec![(points, false)], m, &s, false);
            }
            "polyline" | "polygon" => {
                let n = el
                    .attrs
                    .get("points")
                    .map(|p| numbers(p))
                    .unwrap_or_default();
                let points: Vec<(f64, f64)> =
                    n.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect();
                if points.len() > 1 {
                    self.shape(vec![(points, el.name == "polygon")], m, &s, true);
                }
            }
            "path" => {
                if let Some(d) = el.attrs.get("d") {
                    self.shape(path_data(d), m, &s, true);
                }
            }
            "text" => self.text(el, m, &s),
            _ => {}
        }
    }
}

/// Draws a code visual's SVG into a `width` × `height` box at the origin,
/// scaled to fit (centered, as `preserveAspectRatio` does by default) and
/// clipped to the box.
///
/// # Errors
/// SVG the allow-list doesn't take (it was cleaned, so only if it changed).
pub fn draw(svg: &str, width: f64, height: f64) -> Result<Vec<Op>, RenderError> {
    let root = parse(svg)?;
    let view = root
        .attrs
        .get("viewBox")
        .map(|v| numbers(v))
        .filter(|n| n.len() == 4 && n[2] > 0.0 && n[3] > 0.0)
        .map_or_else(
            || {
                let size = |k: &str, default: u32| {
                    root.attrs
                        .get(k)
                        .and_then(|v| length(v, 16.0, f64::from(default)))
                        .filter(|v| *v > 0.0)
                        .unwrap_or(f64::from(default))
                };
                [0.0, 0.0, size("width", WIDTH), size("height", HEIGHT)]
            },
            |n| [n[0], n[1], n[2], n[3]],
        );
    let [vx, vy, vw, vh] = view;
    let stretch = root.attrs.get("preserveAspectRatio").map(|p| p.trim()) == Some("none");
    let (sx, sy) = if stretch {
        (width / vw, height / vh)
    } else {
        let s = (width / vw).min(height / vh);
        (s, s)
    };
    let (ox, oy) = ((width - vw * sx) / 2.0, (height - vh * sy) / 2.0);
    let m = Matrix([sx, 0.0, 0.0, sy, ox - vx * sx, oy - vy * sy]);
    let mut drawer = Drawer {
        ops: Vec::new(),
        view: (vw, vh),
    };
    drawer.element(&root, m, &Style::default());
    Ok(vec![Op::Clip {
        x: 0.0,
        y: 0.0,
        w: width,
        h: height,
        ops: drawer.ops,
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inner(ops: Vec<Op>) -> Vec<Op> {
        match ops.into_iter().next() {
            Some(Op::Clip { ops, .. }) => ops,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn shapes_scale_into_the_box_and_keep_their_colors() {
        let ops = inner(
            draw(
                "<svg viewBox=\"0 0 100 50\"><rect x=\"10\" y=\"10\" width=\"20\" height=\"10\" fill=\"#ff0000\"/>\
                 <circle cx=\"50\" cy=\"25\" r=\"5\" fill=\"none\" stroke=\"blue\" stroke-width=\"2\"/>\
                 <text x=\"50\" y=\"45\" text-anchor=\"middle\" font-size=\"10\">Hi</text></svg>",
                200.0,
                100.0,
            )
            .unwrap(),
        );
        let Op::Shape { subpaths, fill, .. } = &ops[0] else {
            panic!("{ops:?}")
        };
        assert_eq!(*fill, Some(Rgb(1.0, 0.0, 0.0)));
        assert_eq!(subpaths[0].0[0], (20.0, 20.0));
        assert_eq!(subpaths[0].0[2], (60.0, 40.0));
        let Op::Shape { fill, stroke, .. } = &ops[1] else {
            panic!("{ops:?}")
        };
        assert!(fill.is_none());
        assert_eq!(stroke.unwrap().width, 4.0);
        assert_eq!(stroke.unwrap().color, Rgb(0.0, 0.0, 1.0));
        let Op::Text {
            x, y, size, text, ..
        } = &ops[2]
        else {
            panic!("{ops:?}")
        };
        assert_eq!((text.as_str(), *size, *y), ("Hi", 20.0, 90.0));
        assert!(*x < 100.0 && *x > 90.0, "centered: {x}");
    }

    #[test]
    fn paths_groups_and_opacity() {
        let ops = inner(
            draw(
                "<svg viewBox=\"0 0 10 10\"><g transform=\"translate(5 0)\" opacity=\"0.5\">\
                 <path d=\"M0 0 h2 v2 h-2 z M0.5 0.5 l1 0 0 1 -1 0 Z\" fill=\"#000\" fill-rule=\"evenodd\"/>\
                 <path d=\"M0 5 C 1 6 2 6 3 5 A 1 1 0 0 1 5 5\" fill=\"none\" stroke=\"#000\"/></g></svg>",
                10.0,
                10.0,
            )
            .unwrap(),
        );
        let Op::Shape {
            subpaths,
            fill,
            even_odd,
            ..
        } = &ops[0]
        else {
            panic!()
        };
        assert_eq!(subpaths.len(), 2);
        assert!(subpaths.iter().all(|(_, closed)| *closed));
        assert_eq!(subpaths[0].0[1], (7.0, 0.0));
        assert_eq!(subpaths[1].0[3], (5.5, 1.5));
        assert!(*even_odd);
        // Half black over white.
        assert_eq!(*fill, Some(Rgb(0.5, 0.5, 0.5)));
        let Op::Shape { subpaths, .. } = &ops[1] else {
            panic!()
        };
        let pts = &subpaths[0].0;
        assert!(pts.len() > 20, "curves are flattened");
        let last = pts.last().unwrap();
        assert!((last.0 - 10.0).abs() < 1e-9 && (last.1 - 5.0).abs() < 1e-9);
    }

    #[test]
    fn colors_and_lists_parse() {
        assert_eq!(numbers("1-2.5.5e1,3"), vec![1.0, -2.5, 5.0, 3.0]);
        assert_eq!(
            paint("rgb(255, 0, 0)"),
            Some(Some((Rgb(1.0, 0.0, 0.0), 1.0)))
        );
        assert_eq!(
            paint("#f008"),
            Some(Some((Rgb(1.0, 0.0, 0.0), 136.0 / 255.0)))
        );
        assert_eq!(paint("none"), Some(None));
        assert_eq!(
            paint("steelblue").unwrap().unwrap().0,
            Rgb::parse("#4682b4").unwrap()
        );
        let m = transform("rotate(90 10 10)");
        let (x, y) = m.apply((20.0, 10.0));
        assert!((x - 10.0).abs() < 1e-9 && (y - 20.0).abs() < 1e-9);
    }
}
