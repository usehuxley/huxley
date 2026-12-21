//! Forms, scripts and snippets as files (ADR-130): YAML documents with the
//! same envelope as a workflow's.
//!
//! ```yaml
//! apiVersion: usehuxley.io/v1
//! kind: Form
//! metadata:
//!   key: new-starter
//!   name: New starter
//!   description: …
//!   tags: [Onboarding]
//!   project: onboarding
//! spec:
//!   schema: { … }
//!   ui: { … }
//! ```
//!
//! Packs, Git sync and `huxley sync` read and write them. Code that uses
//! the fields works on the *flat* shape, `{ name, description, tags,
//! project, …spec }`: [`document`] builds a document from it, [`flatten`]
//! reads one back (checking the envelope).

use serde_json::{Map, Value as Json, json};

/// The `apiVersion` of every Huxley document.
pub const API_VERSION: &str = "usehuxley.io/v1";

/// The kinds of item with a document of this shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Form,
    Script,
    Snippet,
    /// A report (ADR-133).
    Report,
    /// A report block (ADR-133).
    ReportBlock,
    /// A dashboard widget (ADR-134).
    Widget,
    /// A shared dashboard (ADR-134).
    Dashboard,
}

/// The metadata keys of the flat shape (`key` is the item's, given
/// separately).
const METADATA: &[&str] = &["name", "description", "tags", "project"];

impl ItemKind {
    /// Its `kind:` in a document.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Form => "Form",
            Self::Script => "Script",
            Self::Snippet => "Snippet",
            Self::Report => "Report",
            Self::ReportBlock => "ReportBlock",
            Self::Widget => "Widget",
            Self::Dashboard => "Dashboard",
        }
    }

    /// The keys its `spec` may have.
    pub const fn spec_keys(self) -> &'static [&'static str] {
        match self {
            Self::Form => &["schema", "ui", "action_for", "portal", "portal_category"],
            Self::Script => &["language", "parameters", "secrets"],
            Self::Snippet => &["format", "content"],
            Self::Report => &["record", "page", "parameters", "data", "blocks", "template"],
            Self::ReportBlock => &["blocks", "template"],
            Self::Widget => &["query", "fixedRange", "visual", "size", "portal"],
            Self::Dashboard => &["range", "cells"],
        }
    }

    /// The kind for a pack's or Git sync's folder name (`forms`, …).
    pub fn of_folder(folder: &str) -> Option<Self> {
        match folder {
            "forms" => Some(Self::Form),
            "scripts" => Some(Self::Script),
            "snippets" => Some(Self::Snippet),
            "reports" => Some(Self::Report),
            "report_blocks" | "report-blocks" => Some(Self::ReportBlock),
            "widgets" => Some(Self::Widget),
            "dashboards" => Some(Self::Dashboard),
            _ => None,
        }
    }
}

/// A document of `kind` for item `key` from flat fields. Empty fields
/// (`null`, no tags) are left out; fields that aren't the kind's are
/// dropped.
pub fn document(kind: ItemKind, key: &str, flat: &Json) -> Json {
    let given = |k: &str| {
        flat.get(k)
            .filter(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
            .cloned()
    };
    let mut metadata = Map::new();
    metadata.insert("key".into(), json!(key));
    for k in METADATA {
        if let Some(v) = given(k) {
            metadata.insert((*k).into(), v);
        }
    }
    let mut spec = Map::new();
    for k in kind.spec_keys() {
        if let Some(v) = given(k) {
            spec.insert((*k).into(), v);
        }
    }
    json!({ "apiVersion": API_VERSION, "kind": kind.name(), "metadata": metadata, "spec": spec })
}

/// The flat fields of a document of `kind`, checking its envelope: its
/// `apiVersion` and `kind`, no unknown keys, and (given `key`) that
/// `metadata.key` matches it.
///
/// # Errors
/// What's wrong with the document, in words.
pub fn flatten(kind: ItemKind, key: Option<&str>, doc: &Json) -> Result<Json, String> {
    let Some(top) = doc.as_object() else {
        return Err(format!(
            "a {} document is a map (apiVersion, kind, metadata, spec)",
            kind.name()
        ));
    };
    if let Some(other) = top
        .keys()
        .find(|k| !["apiVersion", "kind", "metadata", "spec"].contains(&k.as_str()))
    {
        return Err(format!("unknown key {other:?}: use metadata or spec"));
    }
    if top.get("apiVersion").and_then(Json::as_str) != Some(API_VERSION) {
        return Err(format!("apiVersion is {API_VERSION}"));
    }
    if top.get("kind").and_then(Json::as_str) != Some(kind.name()) {
        return Err(format!("kind is {}", kind.name()));
    }
    let empty = Map::new();
    let Some(Json::Object(metadata)) = top.get("metadata") else {
        return Err("metadata is a map (key, name, …)".into());
    };
    let spec = match top.get("spec") {
        None | Some(Json::Null) => &empty,
        Some(Json::Object(s)) => s,
        Some(_) => return Err("spec is a map".into()),
    };
    let mut flat = Map::new();
    for (k, v) in metadata {
        match k.as_str() {
            "key" => {
                if let Some(want) = key
                    && v.as_str() != Some(want)
                {
                    return Err(format!("metadata.key is {v}, but the file is for {want:?}"));
                }
            }
            k if METADATA.contains(&k) => {
                flat.insert(k.into(), v.clone());
            }
            other => return Err(format!("unknown key metadata.{other}")),
        }
    }
    if !metadata.contains_key("key") {
        return Err("metadata.key is missing".into());
    }
    for (k, v) in spec {
        if !kind.spec_keys().contains(&k.as_str()) {
            return Err(format!(
                "unknown key spec.{k} (a {} has {})",
                kind.name(),
                kind.spec_keys().join(", ")
            ));
        }
        flat.insert(k.clone(), v.clone());
    }
    Ok(Json::Object(flat))
}

/// Reads a YAML (or JSON) file of `kind` into its flat fields.
///
/// # Errors
/// When it isn't YAML, or [`flatten`] finds something wrong.
pub fn parse(kind: ItemKind, key: Option<&str>, text: &str) -> Result<Json, String> {
    let doc: Json = serde_saphyr::from_str(text).map_err(|e| e.to_string())?;
    flatten(kind, key, &doc)
}

/// A document of `kind` as a YAML file, keys in the conventional order.
///
/// # Errors
/// When it can't be written as YAML (it always can, being JSON).
pub fn to_file(kind: ItemKind, key: &str, flat: &Json) -> Result<String, String> {
    crate::yaml::to_yaml(&document(kind, key, flat)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_round_trip_through_flat_fields() {
        let flat = json!({ "name": "Welcome", "description": null, "tags": ["Onboarding"],
                           "format": "markdown", "content": "Hi\nthere\n" });
        let text = to_file(ItemKind::Snippet, "welcome", &flat).unwrap();
        assert!(
            text.starts_with(
                "apiVersion: usehuxley.io/v1\nkind: Snippet\nmetadata:\n  key: welcome\n  name: Welcome\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("spec:\n  format: markdown\n  content: |"),
            "{text}"
        );
        let back = parse(ItemKind::Snippet, Some("welcome"), &text).unwrap();
        assert_eq!(
            back,
            json!({ "name": "Welcome", "tags": ["Onboarding"], "format": "markdown",
                    "content": "Hi\nthere\n" })
        );
    }

    #[test]
    fn the_envelope_is_checked() {
        let ok = json!({ "apiVersion": API_VERSION, "kind": "Form",
                         "metadata": { "key": "f", "name": "F" }, "spec": { "schema": {} } });
        assert!(flatten(ItemKind::Form, Some("f"), &ok).is_ok());
        for (bad, why) in [
            (json!({ "name": "F", "schema": {} }), "unknown key"),
            (
                json!({ "apiVersion": "v0", "kind": "Form", "metadata": { "key": "f" } }),
                "apiVersion",
            ),
            (
                json!({ "apiVersion": API_VERSION, "kind": "Script", "metadata": { "key": "f" } }),
                "kind is Form",
            ),
            (
                json!({ "apiVersion": API_VERSION, "kind": "Form", "metadata": { "key": "g" } }),
                "metadata.key",
            ),
            (
                json!({ "apiVersion": API_VERSION, "kind": "Form", "metadata": { "name": "F" } }),
                "missing",
            ),
            (
                json!({ "apiVersion": API_VERSION, "kind": "Form", "metadata": { "key": "f", "colour": 1 } }),
                "metadata.colour",
            ),
            (
                json!({ "apiVersion": API_VERSION, "kind": "Form", "metadata": { "key": "f" },
                     "spec": { "content": "x" } }),
                "spec.content",
            ),
        ] {
            let e = flatten(ItemKind::Form, Some("f"), &bad).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[test]
    fn form_lookups_round_trip() {
        // A looked-up field with inputs that read answers and the person,
        // and cached choices (sc-180): kept exactly through YAML.
        let flat = json!({ "name": "People", "description": null,
            "schema": { "type": "object", "properties": {
                "dept": { "type": "string" }, "who": { "type": "string" } } },
            "ui": { "order": ["dept", "who"], "who": { "options_from": {
                "action": "dir/listPeople", "connection": "main", "cache": "1h",
                "with": { "dept": "{{ answers.dept }}", "by": "{{ user.email }}", "top": 5 },
                "items": "value", "value": "id", "label": "displayName" } } } });
        let text = to_file(ItemKind::Form, "people", &flat).unwrap();
        assert!(text.contains("cache: 1h"), "{text}");
        let back = parse(ItemKind::Form, Some("people"), &text).unwrap();
        assert_eq!(back["ui"], flat["ui"]);
        assert_eq!(back["schema"], flat["schema"]);
    }
}
