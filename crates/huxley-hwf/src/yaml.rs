//! HWF documents written as YAML the way people write them: keys in the
//! conventional order (the web editor's YAML view uses the same rules), so
//! files pulled by the CLI and committed by Git sync diff cleanly.

use serde_json::Value as Json;

/// Tells editors (via the YAML language server) where HWF's schema is.
pub const SCHEMA_COMMENT: &str =
    "# yaml-language-server: $schema=https://usehuxley.io/schemas/hwf/v1.json";

// HWF's keys in the order people write them: the same rules as the web
// editor's YAML view (apps/web/src/lib/workflows/yaml.ts), so a draft
// reads the same in both. Other keys are sorted.
const TOP: &[&str] = &["apiVersion", "kind", "metadata", "spec", "ui"];
const METADATA: &[&str] = &["key", "name", "description", "tags", "project"];
const SPEC: &[&str] = &[
    "inputs",
    "triggers",
    "steps",
    "outputs",
    "on_error",
    "on_success",
    "on_cancel",
    "finally",
    "settings",
];
const STEP_FIRST: &[&str] = &["id", "type", "name", "description", "if"];
const STEP_LAST: &[&str] = &[
    "then",
    "else",
    "cases",
    "default",
    "items",
    "as",
    "concurrency",
    "steps",
    "branches",
    "join",
    "catch",
    "finally",
    "retry",
    "timeout",
    "continue_on_error",
];
// A form's, script's or snippet's spec (ADR-130): what it is first, long
// text last.
const ITEM_SPEC: &[&str] = &[
    "language",
    "format",
    "schema",
    "ui",
    "parameters",
    "action_for",
    "portal",
    "portal_category",
    "record",
    "page",
    "data",
];
const ITEM_SPEC_LAST: &[&str] = &["content", "blocks", "template"];
const TRIGGER_FIRST: &[&str] = &["type", "id", "disabled"];

/// A JSON value with its object keys in a chosen order.
enum Node {
    Map(Vec<(String, Node)>),
    Seq(Vec<Node>),
    Leaf(Json),
}

impl serde::Serialize for Node {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap as _, SerializeSeq as _};
        match self {
            Self::Map(entries) => {
                let mut out = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    out.serialize_entry(key, value)?;
                }
                out.end()
            }
            Self::Seq(items) => {
                let mut out = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    out.serialize_element(item)?;
                }
                out.end()
            }
            Self::Leaf(value) => value.serialize(serializer),
        }
    }
}

/// Any value, objects' keys sorted.
fn plain(value: &Json) -> Node {
    match value {
        Json::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            Node::Map(
                keys.into_iter()
                    .map(|k| (k.clone(), plain(&map[k])))
                    .collect(),
            )
        }
        Json::Array(items) => Node::Seq(items.iter().map(plain).collect()),
        other => Node::Leaf(other.clone()),
    }
}

/// `object`'s keys: `first` (in order), the rest sorted, then `last`; each
/// value converted by `child(key, value)`.
fn ordered(
    object: &serde_json::Map<String, Json>,
    first: &[&str],
    last: &[&str],
    child: &dyn Fn(&str, &Json) -> Node,
) -> Node {
    let mut middle: Vec<&String> = object
        .keys()
        .filter(|k| !first.contains(&k.as_str()) && !last.contains(&k.as_str()))
        .collect();
    middle.sort();
    let keys = first
        .iter()
        .filter(|k| object.contains_key(**k))
        .map(|k| (*k).to_owned())
        .chain(middle.into_iter().cloned())
        .chain(
            last.iter()
                .filter(|k| object.contains_key(**k))
                .map(|k| (*k).to_owned()),
        );
    Node::Map(
        keys.map(|k| {
            let node = child(&k, &object[&k]);
            (k, node)
        })
        .collect(),
    )
}

fn steps(value: &Json) -> Node {
    match value {
        Json::Array(items) => Node::Seq(items.iter().map(step).collect()),
        other => plain(other),
    }
}

fn keyed_blocks(value: &Json, first: &'static [&'static str]) -> Node {
    match value {
        Json::Array(items) => Node::Seq(
            items
                .iter()
                .map(|item| match item {
                    Json::Object(map) => ordered(map, first, &[], &|k, v| {
                        if k == "steps" { steps(v) } else { plain(v) }
                    }),
                    other => plain(other),
                })
                .collect(),
        ),
        other => plain(other),
    }
}

fn step(value: &Json) -> Node {
    let Json::Object(map) = value else {
        return plain(value);
    };
    ordered(map, STEP_FIRST, STEP_LAST, &|key, v| match key {
        "then" | "else" | "default" | "steps" | "catch" | "finally" => steps(v),
        "cases" => keyed_blocks(v, &["when", "steps"]),
        "branches" => keyed_blocks(v, &["id", "steps"]),
        _ => plain(v),
    })
}

/// A workflow document (or a form's, script's or snippet's) with its keys
/// in the conventional order.
fn order_document(document: &Json) -> Node {
    let Json::Object(map) = document else {
        return plain(document);
    };
    let workflow = map
        .get("kind")
        .and_then(Json::as_str)
        .is_none_or(|k| k == "Workflow");
    ordered(map, TOP, &[], &|key, v| match (key, v) {
        ("metadata", Json::Object(m)) => ordered(m, METADATA, &[], &|_, v| plain(v)),
        ("spec", Json::Object(spec)) if !workflow => {
            ordered(spec, ITEM_SPEC, ITEM_SPEC_LAST, &|_, v| plain(v))
        }
        ("spec", Json::Object(spec)) => ordered(spec, SPEC, &[], &|key, v| match key {
            "steps" | "on_error" | "on_success" | "on_cancel" | "finally" => steps(v),
            "triggers" => match v {
                Json::Array(items) => Node::Seq(
                    items
                        .iter()
                        .map(|t| match t {
                            Json::Object(t) => ordered(t, TRIGGER_FIRST, &[], &|_, v| plain(v)),
                            other => plain(other),
                        })
                        .collect(),
                ),
                other => plain(other),
            },
            _ => plain(v),
        }),
        _ => plain(v),
    })
}

/// Any value as YAML: an object's `first` keys in that order, then the rest
/// sorted (nested objects sorted too). Text with line breaks is written as
/// a block, so it diffs line by line.
///
/// # Errors
/// When the value can't be written as YAML (it always can, being JSON).
pub fn to_yaml_with(value: &Json, first: &[&str]) -> Result<String, serde_saphyr::SerializeError> {
    let node = match value {
        Json::Object(map) => ordered(map, first, &[], &|_, v| plain(v)),
        other => plain(other),
    };
    serde_saphyr::to_string(&node)
}

/// A workflow document as YAML, in the conventional order.
///
/// # Errors
/// When the document can't be written as YAML (it always can, being JSON).
pub fn to_yaml(document: &Json) -> Result<String, serde_saphyr::SerializeError> {
    serde_saphyr::to_string(&order_document(document))
}

/// A workflow document as a file: the schema comment, then the YAML.
///
/// # Errors
/// As [`to_yaml`].
pub fn to_file(document: &Json) -> Result<String, serde_saphyr::SerializeError> {
    Ok(format!("{SCHEMA_COMMENT}\n{}", to_yaml(document)?))
}

/// A folder's name as a directory name: no slashes, and not hidden.
pub fn dir_name(name: &str) -> String {
    let name = name.trim().replace(['/', '\\'], "-");
    match name.as_str() {
        "" | "." | ".." => "_".to_owned(),
        n if n.starts_with('.') => format!("_{}", &n[1..]),
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_put_chosen_keys_first_and_text_in_blocks() {
        let value = json!({ "content": "line one\nline two\n", "b": 1, "name": "Welcome", "a": { "z": 1, "y": 2 } });
        let yaml = to_yaml_with(&value, &["name"]).unwrap();
        assert!(yaml.starts_with("name: Welcome\n"), "{yaml}");
        assert!(
            yaml.find("a:").unwrap() < yaml.find("b:").unwrap(),
            "{yaml}"
        );
        assert!(
            yaml.contains("content: |\n  line one\n  line two\n"),
            "{yaml}"
        );
        let back: Json = serde_saphyr::from_str(&yaml).unwrap();
        assert_eq!(back, value);
    }

    #[test]
    fn canonical_order_reads_naturally() {
        let doc = json!({
            "spec": { "steps": [{ "with": { "b": 1, "a": 2 }, "type": "transform", "id": "x" }] },
            "metadata": { "name": "N", "key": "k" },
            "kind": "Workflow",
            "apiVersion": "usehuxley.io/v1"
        });
        let yaml = to_yaml(&doc).unwrap();
        let api = yaml.find("apiVersion").unwrap();
        let kind = yaml.find("kind").unwrap();
        let spec = yaml.find("spec").unwrap();
        assert!(api < kind && kind < spec, "{yaml}");
        assert!(
            yaml.find("id: x").unwrap() < yaml.find("type: transform").unwrap(),
            "{yaml}"
        );
        assert!(
            yaml.find("a: 2").unwrap() < yaml.find("b: 1").unwrap(),
            "{yaml}"
        );
        // It reads back as the same document.
        let back: Json = serde_saphyr::from_str(&yaml).unwrap();
        assert_eq!(back, doc);
    }
}
