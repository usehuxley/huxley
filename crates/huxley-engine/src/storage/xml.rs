//! Just enough XML for S3's and Azure's answers: a tree of elements by
//! local name, with their text. `quick-xml` expands only the predefined
//! entities and character references (no DTDs, no external entities).

use quick_xml::events::Event;

/// Deepest nesting accepted (the answers are three or four levels deep).
const MAX_DEPTH: usize = 32;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) children: Vec<Self>,
}

impl Element {
    /// The first child named `name`.
    pub(crate) fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Every child named `name`.
    pub(crate) fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Self> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// The text of the first child named `name`, if it has any.
    pub(crate) fn child_text(&self, name: &str) -> Option<String> {
        self.child(name)
            .map(|c| c.text.trim().to_owned())
            .filter(|t| !t.is_empty())
    }
}

fn reference(name: &str) -> Option<String> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(code).map(String::from);
    }
    Some(
        match name {
            "amp" => "&",
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" => "'",
            _ => return None,
        }
        .to_owned(),
    )
}

/// A reader error with its detail: quick-xml's own message is only the
/// category ("ill-formed XML"), the detail is its source.
fn xml_error(e: &quick_xml::Error) -> String {
    match std::error::Error::source(e) {
        Some(detail) => format!("{e}: {detail}"),
        None => e.to_string(),
    }
}

/// Parses a document into its root element.
pub(crate) fn parse(source: &str) -> Result<Element, String> {
    let mut reader = quick_xml::Reader::from_str(source);
    let mut stack: Vec<Element> = vec![Element::default()];
    let local = |name: &str| match name.rsplit_once(':') {
        Some((_, l)) => l.to_owned(),
        None => name.to_owned(),
    };
    loop {
        match reader.read_event().map_err(|e| xml_error(&e))? {
            Event::Start(start) => {
                if stack.len() > MAX_DEPTH {
                    return Err("nested too deeply".into());
                }
                stack.push(Element {
                    name: local(start.name().as_ref()),
                    ..Element::default()
                });
            }
            Event::Empty(start) => {
                let el = Element {
                    name: local(start.name().as_ref()),
                    ..Element::default()
                };
                stack.last_mut().ok_or("unbalanced")?.children.push(el);
            }
            Event::End(_) => {
                if stack.len() < 2 {
                    return Err("an end tag closes nothing".into());
                }
                let el = stack.pop().ok_or("unbalanced")?;
                stack.last_mut().ok_or("unbalanced")?.children.push(el);
            }
            Event::Text(text) => {
                let text = str::to_owned(text.as_ref());
                stack.last_mut().ok_or("unbalanced")?.text.push_str(&text);
            }
            Event::CData(text) => {
                let text = str::to_owned(text.as_ref());
                stack.last_mut().ok_or("unbalanced")?.text.push_str(&text);
            }
            Event::GeneralRef(r) => {
                let name = str::to_owned(r.as_ref());
                let text = reference(&name).ok_or_else(|| format!("unknown entity &{name};"))?;
                stack.last_mut().ok_or("unbalanced")?.text.push_str(&text);
            }
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    if stack.len() != 1 {
        return Err("an element is never closed".into());
    }
    let root = stack.pop().unwrap_or_default();
    root.children
        .into_iter()
        .next()
        .ok_or_else(|| "no root element".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_elements_text_and_entities() {
        let doc = parse(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Contents><Key>a &amp; b&#39;s.txt</Key><Size>3</Size></Contents>
  <Contents><Key>c</Key><Size/></Contents>
  <x:IsTruncated xmlns:x="y">false</x:IsTruncated>
</ListBucketResult>"#,
        )
        .unwrap();
        assert_eq!(doc.name, "ListBucketResult");
        let keys: Vec<String> = doc
            .all("Contents")
            .filter_map(|c| c.child_text("Key"))
            .collect();
        assert_eq!(keys, ["a & b's.txt", "c"]);
        assert_eq!(doc.child_text("IsTruncated").as_deref(), Some("false"));
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("<a>&bogus;</a>").is_err());
        assert!(parse("").is_err());
    }
}
