//! Reads an OSCAL catalog (JSON, <https://pages.nist.gov/OSCAL/>) into a
//! [`Framework`]: groups and controls become the requirement tree.
//!
//! - A requirement's `ref` is the control's display label (`AC-2(1)`,
//!   `GV.OC-01`, `03.01.01`), falling back to its id.
//! - Statements are rendered as text, item labels kept, with parameters
//!   shown as `[Assignment: …]` and `[Selection: …]` as NIST prints them.
//! - Withdrawn controls are left out.
//! - Groups are headings; so are controls classed `function`, `category`
//!   or `family` (CSF's categories are controls in OSCAL, but are headings
//!   for assessment).

use std::collections::HashMap;

use serde_json::Value;

use crate::format::{FORMAT, Framework, Profile, Requirement};
use crate::{GrcError, GrcResult};

fn bad(message: impl Into<String>) -> GrcError {
    GrcError::invalid("file", message)
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn prop<'a>(v: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    array(v, "props")
        .iter()
        .filter(move |p| str_of(p, "name") == Some(name))
}

fn withdrawn(v: &Value) -> bool {
    prop(v, "status").any(|p| str_of(p, "value") == Some("withdrawn"))
}

/// The label without a class, else the first; `Name (REF)` gives `REF`.
fn reference(v: &Value) -> Option<String> {
    let labels: Vec<&Value> = prop(v, "label").collect();
    let label = labels
        .iter()
        .find(|p| p.get("class").is_none())
        .or_else(|| labels.first())
        .and_then(|p| str_of(p, "value"))?
        .trim();
    if let Some(open) = label.rfind('(')
        && label.ends_with(')')
        && open > 0
        && label[..open].ends_with(' ')
    {
        return Some(label[open + 1..label.len() - 1].trim().to_owned());
    }
    Some(label.to_owned())
}

/// `GOVERN` → `Govern`; mixed case is kept.
fn title_case(s: &str) -> String {
    if s.chars().any(char::is_lowercase) {
        return s.to_owned();
    }
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| {
                f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn kind(class: Option<&str>) -> Option<String> {
    let class = class?;
    let lower = class.to_ascii_lowercase();
    if lower.contains("enhancement") {
        return Some("Control enhancement".into());
    }
    if lower.starts_with("sp800") {
        return Some("Control".into());
    }
    let mut c = class.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
}

fn heading_class(class: Option<&str>) -> bool {
    matches!(class, Some("function" | "category" | "family"))
}

/// How each parameter reads in a statement.
struct Params(HashMap<String, Value>);

impl Params {
    fn collect(catalog: &Value) -> Self {
        fn walk(v: &Value, out: &mut HashMap<String, Value>) {
            for p in array(v, "params") {
                if let Some(id) = str_of(p, "id") {
                    out.insert(id.to_owned(), p.clone());
                }
            }
            for c in array(v, "groups").iter().chain(array(v, "controls")) {
                walk(c, out);
            }
        }
        let mut out = HashMap::new();
        walk(catalog, &mut out);
        Self(out)
    }

    fn show(&self, id: &str, depth: usize) -> String {
        let Some(p) = self.0.get(id) else {
            return format!("[Assignment: {id}]");
        };
        if let Some(select) = p.get("select") {
            let choices: Vec<String> = array(select, "choice")
                .iter()
                .filter_map(Value::as_str)
                .map(|c| self.fill(c.trim(), depth + 1))
                .collect();
            let many = str_of(select, "how-many") == Some("one-or-more");
            return format!(
                "[Selection{}: {}]",
                if many { " (one or more)" } else { "" },
                choices.join("; ")
            );
        }
        let label = str_of(p, "label").unwrap_or(id).trim();
        if label.starts_with("organization-defined") {
            format!("[Assignment: {label}]")
        } else {
            format!("[Assignment: organization-defined {label}]")
        }
    }

    /// Replaces `{{ insert: param, ID }}` in `prose`.
    fn fill(&self, prose: &str, depth: usize) -> String {
        let mut out = String::with_capacity(prose.len());
        let mut rest = prose;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let Some(end) = rest[start..].find("}}") else {
                out.push_str(&rest[start..]);
                return out;
            };
            let inner = rest[start + 2..start + end].trim();
            match inner.strip_prefix("insert:").map(str::trim) {
                Some(args) if depth < 4 => {
                    let mut parts = args.split(',').map(str::trim);
                    if let (Some("param"), Some(id)) = (parts.next(), parts.next()) {
                        out.push_str(&self.show(id, depth));
                    }
                }
                _ => {}
            }
            rest = &rest[start + end + 2..];
        }
        out.push_str(rest);
        out
    }
}

/// A statement part and its items, as indented lines.
fn render(part: &Value, params: &Params, indent: usize, out: &mut Vec<String>) {
    let label = prop(part, "label").find_map(|p| str_of(p, "value"));
    let prose = str_of(part, "prose").map(|p| params.fill(p.trim(), 0));
    let line = match (label, prose) {
        (Some(l), Some(p)) => Some(format!("{l} {p}")),
        (None, Some(p)) => Some(p),
        (Some(l), None) => Some(l.to_owned()),
        (None, None) => None,
    };
    let next = if let Some(line) = line.filter(|l| !l.trim().is_empty()) {
        out.push(format!("{}{line}", "  ".repeat(indent)));
        indent + 1
    } else {
        indent
    };
    for child in array(part, "parts") {
        render(child, params, next, out);
    }
}

fn parts_text(v: &Value, names: &[&str], params: &Params, bullets: bool) -> Option<String> {
    let mut chunks = Vec::new();
    for part in array(v, "parts") {
        if names.contains(&str_of(part, "name").unwrap_or_default()) {
            let mut lines = Vec::new();
            render(part, params, 0, &mut lines);
            if !lines.is_empty() {
                chunks.push(lines.join("\n"));
            }
        }
    }
    if chunks.is_empty() {
        return None;
    }
    if bullets && chunks.len() > 1 {
        return Some(
            chunks
                .iter()
                .map(|c| format!("- {c}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    Some(chunks.join("\n\n"))
}

fn node(
    v: &Value,
    group: bool,
    params: &Params,
    ids: &mut HashMap<String, String>,
) -> Option<Requirement> {
    if withdrawn(v) {
        return None;
    }
    let id = str_of(v, "id")?;
    let reference = reference(v).unwrap_or_else(|| id.to_owned());
    ids.insert(id.to_owned(), reference.clone());
    let class = str_of(v, "class");
    let title = str_of(v, "title")
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != reference && *t != id)
        .map(title_case);
    let statement = parts_text(v, &["statement", "overview"], params, false);
    let guidance = parts_text(v, &["guidance"], params, true);
    let children = nodes(v, params, ids);
    let assessable = !(group || heading_class(class));
    Some(Requirement {
        reference,
        title: title.or_else(|| statement.is_none().then(|| id.to_owned())),
        kind: kind(class).or_else(|| group.then(|| "Group".to_owned())),
        statement,
        guidance,
        assessable: (!assessable).then_some(false),
        children,
    })
}

/// A node's groups, then its controls.
fn nodes(v: &Value, params: &Params, ids: &mut HashMap<String, String>) -> Vec<Requirement> {
    let mut out = Vec::new();
    for g in array(v, "groups") {
        out.extend(node(g, true, params, ids));
    }
    for c in array(v, "controls") {
        out.extend(node(c, false, params, ids));
    }
    out
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(64).collect()
}

/// Reads an OSCAL catalog document (`{"catalog": …}`).
pub fn read(doc: &Value) -> GrcResult<Framework> {
    read_with_profiles(doc, &[])
}

/// As [`read`], with profiles given as lists of OSCAL control ids.
pub fn read_with_profiles(
    doc: &Value,
    profiles: &[(&str, &str, &[String])],
) -> GrcResult<Framework> {
    let catalog = doc
        .get("catalog")
        .filter(|c| c.is_object())
        .ok_or_else(|| bad("not an OSCAL catalog"))?;
    let meta = catalog
        .get("metadata")
        .ok_or_else(|| bad("the catalog has no metadata"))?;
    let name = str_of(meta, "title")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| bad("the catalog has no title"))?;
    let version = str_of(meta, "version").unwrap_or("1").trim();
    let params = Params::collect(catalog);
    let mut ids = HashMap::new();
    let requirements = nodes(catalog, &params, &mut ids);
    let profiles = profiles
        .iter()
        .map(|(key, name, controls)| Profile {
            key: (*key).to_owned(),
            name: (*name).to_owned(),
            description: None,
            requirements: controls
                .iter()
                .filter_map(|id| ids.get(id).cloned())
                .collect(),
        })
        .collect();
    let publisher = array(meta, "parties")
        .iter()
        .find(|p| str_of(p, "type") == Some("organization"))
        .and_then(|p| str_of(p, "name"))
        .map(str::to_owned);
    Ok(Framework {
        format: FORMAT.to_owned(),
        key: slug(name),
        name: name.chars().take(200).collect(),
        version: version.chars().take(40).collect(),
        publisher,
        description: None,
        url: None,
        licence: None,
        profiles,
        requirements,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn catalog() -> Value {
        json!({ "catalog": {
            "uuid": "00000000-0000-4000-8000-000000000000",
            "metadata": { "title": "Demo Controls", "version": "5.2.0" },
            "groups": [{
                "id": "ac", "class": "family", "title": "Access Control",
                "props": [{ "name": "label", "value": "AC" }],
                "controls": [{
                    "id": "ac-2", "class": "SP800-53", "title": "Account Management",
                    "params": [
                        { "id": "p1", "label": "personnel or roles" },
                        { "id": "p2", "select": { "how-many": "one-or-more", "choice": ["disable", "notify {{ insert: param, p1 }}"] } }
                    ],
                    "props": [{ "name": "label", "value": "AC-02", "class": "zero-padded" }, { "name": "label", "value": "AC-2" }],
                    "parts": [
                        { "id": "ac-2_smt", "name": "statement", "parts": [
                            { "id": "a", "name": "item", "props": [{ "name": "label", "value": "a." }], "prose": "Notify {{ insert: param, p1 }};" },
                            { "id": "b", "name": "item", "props": [{ "name": "label", "value": "b." }], "prose": "Then {{ insert: param, p2 }}." }
                        ]},
                        { "id": "ac-2_gdn", "name": "guidance", "prose": "Accounts matter." }
                    ],
                    "controls": [
                        { "id": "ac-2.1", "class": "SP800-53-enhancement", "title": "Automated Management",
                          "props": [{ "name": "label", "value": "AC-2(1)" }],
                          "parts": [{ "id": "s", "name": "statement", "prose": "Automate it." }] },
                        { "id": "ac-2.99", "class": "SP800-53-enhancement", "title": "Gone",
                          "props": [{ "name": "status", "value": "withdrawn" }] }
                    ]
                }]
            }]
        }})
    }

    #[test]
    fn reads_controls_params_and_skips_withdrawn() {
        let profiles = [("low", "Low", &["ac-2.1".to_owned()][..])];
        let mut f = read_with_profiles(&catalog(), &profiles).unwrap();
        let flat = f.check().unwrap();
        let refs: Vec<_> = flat.iter().map(|r| r.reference.as_str()).collect();
        assert_eq!(refs, ["AC", "AC-2", "AC-2(1)"]);
        assert!(!flat[0].assessable && flat[1].assessable && flat[2].assessable);
        assert_eq!(flat[1].kind.as_deref(), Some("Control"));
        assert_eq!(flat[2].kind.as_deref(), Some("Control enhancement"));
        assert_eq!(
            flat[1].statement.as_deref(),
            Some(
                "a. Notify [Assignment: organization-defined personnel or roles];\n\
                 b. Then [Selection (one or more): disable; notify [Assignment: organization-defined personnel or roles]]."
            )
        );
        assert_eq!(flat[1].guidance.as_deref(), Some("Accounts matter."));
        assert_eq!(f.key, "demo-controls");
        assert_eq!(f.profiles[0].requirements, ["AC-2(1)"]);
    }

    #[test]
    fn labels_with_names_give_the_ref() {
        let v =
            json!({ "props": [{ "name": "label", "value": "Organizational Context (GV.OC)" }] });
        assert_eq!(reference(&v).as_deref(), Some("GV.OC"));
        assert_eq!(title_case("GOVERN"), "Govern");
    }

    #[test]
    fn rejects_what_isnt_a_catalog() {
        assert!(read(&json!({ "profile": {} })).is_err());
        assert!(read(&json!({ "catalog": { "metadata": {} } })).is_err());
    }
}
