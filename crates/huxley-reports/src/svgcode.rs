//! A widget's code visual (ADR-134): a minijinja template over the widget's
//! answer that writes one `<svg>`. It renders on the server, and what it
//! wrote is parsed against an allow-list of drawing elements and attributes
//! and written out again from the parsed tree, so nothing else survives: no
//! scripts or event handlers, no links or references (`href`, `url(…)`),
//! no `<foreignObject>`, `<style>`, `<image>` or `<use>`, no entities beyond
//! XML's. Pages show the result as an image (`<img src="data:…">`), which
//! can't run anything or fetch anything either.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use quick_xml::events::{BytesStart, Event};
use serde_json::{Value as Json, json};

use crate::RenderError;
use crate::markup::{line_at, reference, unescape};

/// Longest SVG a template may write, in bytes.
pub const MAX_SVG_BYTES: usize = 512 * 1024;
const MAX_ELEMENTS: usize = 5000;
const MAX_DEPTH: usize = 32;
/// The size templates draw at (`width`, `height`); the SVG scales to fit.
pub const WIDTH: u32 = 400;
pub const HEIGHT: u32 = 240;

/// The default series colors (as reports' charts).
pub const PALETTE: [&str; 8] = [
    "#4f46e5", "#0891b2", "#f59e0b", "#10b981", "#ef4444", "#8b5cf6", "#ec4899", "#64748b",
];

/// The elements a code visual may draw with.
const ELEMENTS: &[&str] = &[
    "svg", "g", "rect", "circle", "ellipse", "line", "polyline", "polygon", "path", "text",
    "tspan", "title",
];

/// What an attribute's value may be.
#[derive(Clone, Copy)]
enum Value {
    /// A number, maybe with `px`, `%` or `em`.
    Length,
    /// Numbers separated by spaces or commas.
    Numbers,
    /// A color: `#hex`, a name, `rgb(…)`, `none` or `currentColor`.
    Paint,
    /// Path data.
    Path,
    /// `translate(…)`, `rotate(…)` and the like.
    Transform,
    /// A keyword or a few (letters, digits, hyphens, spaces).
    Keyword,
    /// Font names.
    Font,
    /// Words for people (escaped when written).
    Text,
}

fn kind_of(attr: &str) -> Option<Value> {
    Some(match attr {
        "x" | "y" | "x1" | "y1" | "x2" | "y2" | "cx" | "cy" | "r" | "rx" | "ry" | "width"
        | "height" | "stroke-width" | "opacity" | "fill-opacity" | "stroke-opacity"
        | "font-size" | "stroke-miterlimit" => Value::Length,
        "dx" | "dy" | "points" | "viewBox" | "stroke-dasharray" => Value::Numbers,
        "fill" | "stroke" => Value::Paint,
        "d" => Value::Path,
        "transform" => Value::Transform,
        "text-anchor"
        | "dominant-baseline"
        | "stroke-linecap"
        | "stroke-linejoin"
        | "font-weight"
        | "font-style"
        | "preserveAspectRatio"
        | "fill-rule"
        | "role" => Value::Keyword,
        "font-family" => Value::Font,
        "aria-label" => Value::Text,
        _ => return None,
    })
}

fn number_ok(s: &str) -> bool {
    let s = s.trim();
    let s = s
        .strip_suffix("px")
        .or_else(|| s.strip_suffix('%'))
        .or_else(|| s.strip_suffix("em"))
        .unwrap_or(s);
    !s.is_empty() && s.parse::<f64>().is_ok_and(f64::is_finite)
}

fn numbers_ok(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_ascii_digit() || " ,.-+eE\t\n".contains(c))
}

fn valid(kind: Value, v: &str) -> bool {
    match kind {
        Value::Length => number_ok(v),
        Value::Numbers => numbers_ok(v),
        Value::Paint => {
            let v = v.trim();
            v == "none"
                || v == "currentColor"
                || (v.starts_with('#')
                    && matches!(v.len(), 4 | 5 | 7 | 9)
                    && v[1..].chars().all(|c| c.is_ascii_hexdigit()))
                || (!v.is_empty() && v.len() <= 20 && v.chars().all(|c| c.is_ascii_alphabetic()))
                || ((v.starts_with("rgb(") || v.starts_with("rgba("))
                    && v.ends_with(')')
                    && v.chars()
                        .all(|c| c.is_ascii_digit() || " ,.%()rgba".contains(c)))
        }
        Value::Path => v
            .chars()
            .all(|c| c.is_ascii_digit() || " ,.-+eE\t\nMmLlHhVvCcSsQqTtAaZz".contains(c)),
        Value::Transform => {
            // Each function is a known name with numbers in brackets.
            let mut rest = v.trim();
            while !rest.is_empty() {
                let Some(open) = rest.find('(') else {
                    return false;
                };
                let name = rest[..open].trim().trim_start_matches(',').trim();
                if !matches!(
                    name,
                    "matrix" | "translate" | "scale" | "rotate" | "skewX" | "skewY"
                ) {
                    return false;
                }
                let Some(close) = rest[open..].find(')') else {
                    return false;
                };
                if !numbers_ok(&rest[open + 1..open + close]) {
                    return false;
                }
                rest = rest[open + close + 1..].trim();
            }
            true
        }
        Value::Keyword => v
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ' '),
        Value::Font => v
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ,'\"-".contains(c)),
        Value::Text => v.chars().count() <= 200,
    }
}

#[derive(Debug)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attrs: BTreeMap<String, String>,
    pub(crate) children: Vec<Node>,
    line: usize,
}

#[derive(Debug)]
pub(crate) enum Node {
    Element(Element),
    Text(String),
}

fn fail(line: usize, message: impl Into<String>) -> RenderError {
    RenderError::Markup {
        line,
        message: message.into(),
    }
}

fn element(start: &BytesStart<'_>, line: usize) -> Result<Element, RenderError> {
    let name = String::from_utf8_lossy(start.name().as_ref()).into_owned();
    if !ELEMENTS.contains(&name.as_str()) {
        return Err(fail(
            line,
            format!(
                "<{name}> isn't allowed in a widget's SVG (use {})",
                ELEMENTS.join(", ")
            ),
        ));
    }
    let mut attrs = BTreeMap::new();
    for attr in start.attributes() {
        let attr = attr.map_err(|e| fail(line, format!("in <{name}>: {e}")))?;
        let key = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
        // The namespace is written by us.
        if name == "svg" && (key == "xmlns" || key == "version") {
            continue;
        }
        let raw = String::from_utf8_lossy(&attr.value).into_owned();
        let value = unescape(&raw).map_err(|e| fail(line, format!("in <{name} {key}>: {e}")))?;
        let Some(kind) = kind_of(&key) else {
            return Err(fail(
                line,
                format!("the attribute {key} isn't allowed in a widget's SVG"),
            ));
        };
        if !valid(kind, &value) {
            return Err(fail(
                line,
                format!("{key}=\"{value}\" isn't allowed on <{name}>"),
            ));
        }
        attrs.insert(key, value);
    }
    Ok(Element {
        name,
        attrs,
        children: Vec::new(),
        line,
    })
}

/// Parses an SVG against the allow-list.
pub(crate) fn parse(source: &str) -> Result<Element, RenderError> {
    let mut reader = quick_xml::Reader::from_str(source);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut count = 0usize;
    let text_ok = |stack: &[Element]| {
        stack
            .last()
            .is_some_and(|e| matches!(e.name.as_str(), "text" | "tspan" | "title"))
    };
    loop {
        let pos = reader.buffer_position();
        let event = reader
            .read_event()
            .map_err(|e| fail(line_at(source, reader.error_position()), e.to_string()))?;
        let line = line_at(source, pos);
        let mut opened = |start: &BytesStart<'_>, stack: &[Element]| {
            count += 1;
            if count > MAX_ELEMENTS {
                return Err(fail(line, "more than 5,000 elements"));
            }
            if stack.len() >= MAX_DEPTH {
                return Err(fail(line, "elements nest more than 32 deep"));
            }
            if root.is_some() {
                return Err(fail(line, "write one <svg> and nothing after it"));
            }
            let el = element(start, line)?;
            if stack.is_empty() != (el.name == "svg") {
                return Err(fail(
                    line,
                    if stack.is_empty() {
                        "the template must write one <svg>"
                    } else {
                        "<svg> can't be nested"
                    },
                ));
            }
            Ok(el)
        };
        match event {
            Event::Start(start) => {
                let el = opened(&start, &stack)?;
                stack.push(el);
            }
            Event::Empty(start) => {
                let el = opened(&start, &stack)?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(el)),
                    None => root = Some(el),
                }
            }
            Event::End(end) => {
                let name = String::from_utf8_lossy(end.name().as_ref()).into_owned();
                let Some(el) = stack.pop() else {
                    return Err(fail(line, format!("</{name}> closes nothing")));
                };
                if el.name != name {
                    return Err(fail(
                        line,
                        format!("</{name}> closes <{}> (line {})", el.name, el.line),
                    ));
                }
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(el)),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                let text = String::from_utf8_lossy(t.as_ref()).into_owned();
                if text.trim().is_empty() && !text_ok(&stack) {
                    continue;
                }
                if !text_ok(&stack) {
                    return Err(fail(line, "text goes inside <text>, <tspan> or <title>"));
                }
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Node::Text(text));
                }
            }
            Event::GeneralRef(r) => {
                let name = String::from_utf8_lossy(r.as_ref()).into_owned();
                let text = reference(&name).map_err(|m| fail(line, m))?;
                if !text_ok(&stack) {
                    return Err(fail(line, "text goes inside <text>, <tspan> or <title>"));
                }
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Node::Text(text));
                }
            }
            Event::CData(_) => return Err(fail(line, "CDATA isn't allowed")),
            Event::DocType(_) => return Err(fail(line, "a DOCTYPE isn't allowed")),
            Event::PI(_) => return Err(fail(line, "processing instructions aren't allowed")),
            Event::Comment(_) | Event::Decl(_) => {}
            Event::Eof => break,
        }
    }
    if let Some(open) = stack.pop() {
        return Err(fail(open.line, format!("<{}> is never closed", open.name)));
    }
    root.ok_or_else(|| fail(1, "the template must write one <svg>"))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn write(out: &mut String, el: &Element) {
    let _ = write!(out, "<{}", el.name);
    if el.name == "svg" {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
        if !el.attrs.contains_key("viewBox") {
            let _ = write!(out, " viewBox=\"0 0 {WIDTH} {HEIGHT}\"");
        }
    }
    for (k, v) in &el.attrs {
        let _ = write!(out, " {k}=\"{}\"", escape(v));
    }
    if el.children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for child in &el.children {
        match child {
            Node::Element(e) => write(out, e),
            Node::Text(t) => out.push_str(&escape(t)),
        }
    }
    let _ = write!(out, "</{}>", el.name);
}

/// Cleans an SVG: parsed against the allow-list and written again.
///
/// # Errors
/// What isn't allowed, at its line.
pub fn sanitize(svg: &str) -> Result<String, RenderError> {
    if svg.len() > MAX_SVG_BYTES {
        return Err(RenderError::Limit("the SVG is larger than 512 KB".into()));
    }
    let root = parse(svg)?;
    let mut out = String::with_capacity(svg.len());
    write(&mut out, &root);
    Ok(out)
}

/// Checks a code visual's template syntax.
///
/// # Errors
/// The first syntax error, at its line.
pub fn check(template: &str) -> Result<(), RenderError> {
    crate::template::check(template)
}

/// What a code visual's template sees, from an answer: `rows` (maps by
/// column key), `columns`, `maxima` (each numeric column's largest value),
/// `colors`, `title`, `range`, `width` and `height`.
pub fn context(
    answer: &huxley_analytics::Answer,
    title: &str,
    range: &str,
    colors: &[String],
) -> Json {
    let rows: Vec<Json> = answer
        .rows
        .iter()
        .map(|r| {
            Json::Object(
                answer
                    .columns
                    .iter()
                    .zip(r)
                    .map(|(c, v)| (c.key.clone(), v.clone()))
                    .collect(),
            )
        })
        .collect();
    let mut maxima = serde_json::Map::new();
    for (i, c) in answer.columns.iter().enumerate() {
        let max = answer
            .rows
            .iter()
            .filter_map(|r| r.get(i).and_then(Json::as_f64))
            .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))));
        if let Some(m) = max {
            maxima.insert(c.key.clone(), json!(m));
        }
    }
    let colors: Vec<String> = if colors.is_empty() {
        PALETTE.iter().map(|c| (*c).to_owned()).collect()
    } else {
        colors.to_vec()
    };
    json!({
        "rows": rows,
        "columns": answer.columns,
        "maxima": maxima,
        "truncated": answer.truncated,
        "colors": colors,
        "title": title,
        "range": range,
        "width": WIDTH,
        "height": HEIGHT,
    })
}

/// Renders a code visual with `context` and cleans what it wrote.
///
/// # Errors
/// A template error (at its line), or SVG that isn't allowed.
pub fn render(template: &str, context: &Json) -> Result<String, RenderError> {
    let svg = crate::template::render(template, &BTreeMap::new(), context)?;
    sanitize(&svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_survives_and_is_written_again() {
        let out = render(
            "<svg viewBox=\"0 0 {{ width }} {{ height }}\">{% for r in rows %}\
             <rect x=\"{{ loop.index0 * 20 }}\" y=\"0\" width=\"10\" height=\"{{ r.count }}\" fill=\"{{ colors[0] }}\"/>\
             <text x=\"0\" y=\"10\" text-anchor=\"middle\">{{ r.queue }}</text>{% endfor %}</svg>",
            &json!({"rows": [{"queue": "Tom & <Jerry>", "count": 3}], "colors": ["#4f46e5"], "width": 400, "height": 240}),
        )
        .unwrap();
        assert_eq!(
            out,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 400 240\">\
             <rect fill=\"#4f46e5\" height=\"3\" width=\"10\" x=\"0\" y=\"0\"/>\
             <text text-anchor=\"middle\" x=\"0\" y=\"10\">Tom &amp; &lt;Jerry&gt;</text></svg>"
        );
    }

    #[test]
    fn anything_active_or_external_is_refused() {
        for bad in [
            "<svg><script>alert(1)</script></svg>",
            "<svg onload=\"alert(1)\"></svg>",
            "<svg><foreignObject><div/></foreignObject></svg>",
            "<svg><image href=\"https://example.com/x.png\"/></svg>",
            "<svg><use href=\"#a\"/></svg>",
            "<svg><a href=\"javascript:alert(1)\"><rect/></a></svg>",
            "<svg><rect fill=\"url(https://example.com/#x)\"/></svg>",
            "<svg><rect fill=\"url(#g)\"/></svg>",
            "<svg><rect style=\"fill:red\"/></svg>",
            "<svg><style>rect{fill:url(x)}</style></svg>",
            "<svg><rect xlink:href=\"x\"/></svg>",
            "<!DOCTYPE svg [<!ENTITY x \"y\">]><svg></svg>",
            "<svg><text>&x;</text></svg>",
            "<svg><rect transform=\"translate(1,2) url(x)\"/></svg>",
            "<svg><path d=\"M0 0 L javascript\"/></svg>",
            "<svg></svg><svg></svg>",
            "<rect/>",
            "<svg><svg/></svg>",
            "<svg><rect/>text</svg>",
            "<svg><![CDATA[<script>]]></svg>",
            "<svg><?php echo 1 ?></svg>",
            "",
        ] {
            assert!(sanitize(bad).is_err(), "{bad} was allowed");
        }
        let ok = sanitize(
            "<svg viewBox=\"0 0 10 10\"><!-- a note --><g transform=\"translate(1, 2) rotate(45)\">\
             <path d=\"M0 0 L10 10 Z\" stroke=\"rgb(1, 2, 3)\" stroke-width=\"2px\"/>\
             <circle cx=\"5\" cy=\"5\" r=\"50%\" fill=\"none\"/></g></svg>",
        )
        .unwrap();
        assert!(ok.contains("rotate(45)") && !ok.contains("note"), "{ok}");
    }

    #[test]
    fn a_wrong_template_says_where() {
        let e = render("<svg>\n{% if %}</svg>", &json!({})).unwrap_err();
        assert!(
            matches!(e, RenderError::Template { line: Some(2), .. }),
            "{e:?}"
        );
        let e = render("<svg>\n<blink/></svg>", &json!({})).unwrap_err();
        assert!(matches!(e, RenderError::Markup { line: 2, .. }), "{e:?}");
    }
}
