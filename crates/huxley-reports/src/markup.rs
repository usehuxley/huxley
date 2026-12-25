//! Report markup (ADR-133): the small XML vocabulary a report's template
//! renders to, parsed into a tree. Entities are XML's plus `&nbsp;`, and
//! numeric references; whatever minijinja's HTML escaping writes reads
//! back.

use std::collections::BTreeMap;

use quick_xml::events::{BytesStart, Event};

/// A parsed element or text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attrs: BTreeMap<String, String>,
    pub children: Vec<Node>,
    /// Its line in the markup, for messages.
    pub line: usize,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }
}

/// The elements markup may use, with whether each is inline.
pub const ELEMENTS: &[(&str, bool)] = &[
    ("report", false),
    ("header", false),
    ("footer", false),
    ("h1", false),
    ("h2", false),
    ("h3", false),
    ("p", false),
    ("div", false),
    ("table", false),
    ("tr", false),
    ("th", false),
    ("td", false),
    ("img", false),
    ("chart", false),
    ("series", false),
    ("point", false),
    ("columns", false),
    ("column", false),
    ("hr", false),
    ("spacer", false),
    ("page-break", false),
    ("b", true),
    ("i", true),
    ("span", true),
    ("br", true),
    ("page-number", true),
    ("page-count", true),
];

/// A problem with the markup, at its line.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct MarkupError {
    pub line: usize,
    pub message: String,
}

/// A reader error with its detail: quick-xml's own message is only the
/// category ("ill-formed XML"), the detail is its source.
pub(crate) fn xml_error(e: &quick_xml::Error) -> String {
    match std::error::Error::source(e) {
        Some(detail) => format!("{e}: {detail}"),
        None => e.to_string(),
    }
}

pub(crate) fn line_at(source: &str, pos: u64) -> usize {
    let end = usize::try_from(pos)
        .unwrap_or(source.len())
        .min(source.len());
    source[..end].lines().count().max(1) + usize::from(source[..end].ends_with('\n'))
}

fn entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{a0}",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "copy" => "©",
        "euro" => "€",
        "pound" => "£",
        "bull" => "•",
        _ => return None,
    })
}

/// Unescapes an attribute's value (`&amp;`, `&#39;`, `&#x27;` …).
pub(crate) fn unescape(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let end = after
            .find(';')
            .ok_or("an & that isn't an entity: write &amp;")?;
        out.push_str(&reference(&after[..end])?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

pub(crate) fn reference(name: &str) -> Result<String, String> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => num.parse(),
        }
        .map_err(|_| format!("&{name}; isn't a character"))?;
        return char::from_u32(code)
            .map(String::from)
            .ok_or_else(|| format!("&{name}; isn't a character"));
    }
    entity(name)
        .map(str::to_owned)
        .ok_or_else(|| format!("unknown entity &{name};"))
}

fn element(start: &BytesStart<'_>, line: usize) -> Result<Element, MarkupError> {
    let fail = |message: String| MarkupError { line, message };
    let name = str::to_owned(start.name().as_ref());
    if !ELEMENTS.iter().any(|(n, _)| *n == name) {
        return Err(fail(format!("unknown element <{name}>")));
    }
    let mut attrs = BTreeMap::new();
    for attr in start.attributes() {
        let attr = attr.map_err(|e| fail(format!("in <{name}>: {e}")))?;
        let key = str::to_owned(attr.key.as_ref());
        let raw = attr.value.to_string();
        let value = unescape(&raw).map_err(|e| fail(format!("in <{name} {key}>: {e}")))?;
        attrs.insert(key, value);
    }
    Ok(Element {
        name,
        attrs,
        children: Vec::new(),
        line,
    })
}

/// Parses markup. Text and elements at the top level are wrapped in a
/// `<report>` element.
///
/// # Errors
/// The first problem, at its line.
pub fn parse(source: &str) -> Result<Element, MarkupError> {
    let mut reader = quick_xml::Reader::from_str(source);
    let mut stack: Vec<Element> = vec![Element {
        name: "report".into(),
        attrs: BTreeMap::new(),
        children: Vec::new(),
        line: 1,
    }];
    let push_text = |stack: &mut Vec<Element>, text: &str| {
        let parent = stack.last_mut().expect("the root");
        if let Some(Node::Text(t)) = parent.children.last_mut() {
            t.push_str(text);
        } else {
            parent.children.push(Node::Text(text.to_owned()));
        }
    };
    loop {
        let pos = reader.buffer_position();
        let event = reader.read_event().map_err(|e| MarkupError {
            line: line_at(source, reader.error_position()),
            message: xml_error(&e),
        })?;
        let line = line_at(source, pos);
        match event {
            Event::Start(start) => stack.push(element(&start, line)?),
            Event::Empty(start) => {
                let el = element(&start, line)?;
                stack
                    .last_mut()
                    .expect("the root")
                    .children
                    .push(Node::Element(el));
            }
            Event::End(end) => {
                let name = str::to_owned(end.name().as_ref());
                if stack.len() < 2 {
                    return Err(MarkupError {
                        line,
                        message: format!("</{name}> closes nothing"),
                    });
                }
                let el = stack.pop().expect("an open element");
                if el.name != name {
                    return Err(MarkupError {
                        line,
                        message: format!("</{name}> closes <{}> (line {})", el.name, el.line),
                    });
                }
                stack
                    .last_mut()
                    .expect("the root")
                    .children
                    .push(Node::Element(el));
            }
            Event::Text(text) => {
                let text = str::to_owned(text.as_ref());
                push_text(&mut stack, &text);
            }
            Event::CData(text) => {
                let text = str::to_owned(text.as_ref());
                push_text(&mut stack, &text);
            }
            Event::GeneralRef(r) => {
                let name = str::to_owned(r.as_ref());
                let text = reference(&name).map_err(|message| MarkupError { line, message })?;
                push_text(&mut stack, &text);
            }
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    if stack.len() > 1 {
        let open = stack.pop().expect("an open element");
        return Err(MarkupError {
            line: open.line,
            message: format!("<{}> is never closed", open.name),
        });
    }
    let mut root = stack.pop().expect("the root");
    // A template that writes its own <report> root.
    if root.children.len() == 1
        && let Some(Node::Element(only)) = root.children.first()
        && only.name == "report"
    {
        root = only.clone();
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_elements_text_and_entities() {
        let root =
            parse("<h1 align=\"center\">Tom &amp; Jerry&#39;s</h1>\n<p>a<b>b</b><br/>&#x27;</p>")
                .unwrap();
        assert_eq!(root.name, "report");
        let Node::Element(h1) = &root.children[0] else {
            panic!()
        };
        assert_eq!(h1.attr("align"), Some("center"));
        assert_eq!(h1.children, vec![Node::Text("Tom & Jerry's".into())]);
        let Node::Element(p) = &root.children[2] else {
            panic!()
        };
        assert_eq!(p.line, 2);
        assert_eq!(p.children.len(), 4);
    }

    #[test]
    fn errors_say_where() {
        let e = parse("<p>\n<blink>x</blink></p>").unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.message.contains("<blink>"));
        let e = parse("<p>\n<b>x</p>").unwrap_err();
        assert!(e.message.contains("</b>"), "{e}");
        assert!(parse("<p>x").unwrap_err().message.contains("never closed"));
        assert!(parse("<p title=\"a & b\">x</p>").is_err());
    }
}
