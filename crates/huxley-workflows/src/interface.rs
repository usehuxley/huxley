//! A workflow's interface, its inputs and outputs, and what changed in it
//! between two versions (ADR-114). A change is *breaking* when a caller
//! that worked with the old version could fail, or read something that's
//! gone, with the new one: a new required input, a removed input or
//! output, a narrower type or fewer allowed values.

use std::collections::{BTreeMap, BTreeSet};

use huxley_hwf::model::{Step, Workflow};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use utoipa::ToSchema;

/// One change to a workflow's inputs or outputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// `input_added`, `input_removed`, `input_required`, `input_optional`,
    /// `input_type`, `input_values`, `output_added` or `output_removed`.
    pub kind: String,
    /// The input or output.
    pub name: String,
    /// Callers that worked before could fail, or miss what they read.
    pub breaking: bool,
    pub message: String,
}

impl Change {
    fn new(kind: &str, name: &str, breaking: bool, message: String) -> Self {
        Self {
            kind: kind.to_owned(),
            name: name.to_owned(),
            breaking,
            message,
        }
    }
}

/// One input, as far as callers are concerned.
#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    /// Callers must pass it: it's required and has no default.
    pub required: bool,
    /// Its JSON types (`integer` counts as a `number` too); empty is any.
    pub types: BTreeSet<String>,
    /// Its allowed values, if limited.
    pub values: Option<Vec<Json>>,
}

/// The inputs a workflow document takes, by name.
pub fn inputs(document: &Json) -> BTreeMap<String, Input> {
    let schema = &document["spec"]["inputs"];
    let required: BTreeSet<&str> = schema["required"]
        .as_array()
        .map(|r| r.iter().filter_map(Json::as_str).collect())
        .unwrap_or_default();
    let Some(properties) = schema["properties"].as_object() else {
        return BTreeMap::new();
    };
    properties
        .iter()
        .map(|(name, property)| {
            let types = match &property["type"] {
                Json::String(t) => BTreeSet::from([t.clone()]),
                Json::Array(ts) => ts
                    .iter()
                    .filter_map(Json::as_str)
                    .map(str::to_owned)
                    .collect(),
                _ => BTreeSet::new(),
            };
            let input = Input {
                required: required.contains(name.as_str()) && property.get("default").is_none(),
                types,
                values: property["enum"].as_array().cloned(),
            };
            (name.clone(), input)
        })
        .collect()
}

/// The outputs a workflow document can return: `spec.outputs`, and every
/// `return` step's.
pub fn outputs(document: &Json) -> BTreeSet<String> {
    fn visit(steps: &[Step], out: &mut BTreeSet<String>) {
        for step in steps {
            if let Step::Return(s) = step {
                out.extend(s.outputs.iter().flat_map(|o| o.keys().cloned()));
            }
            for (_, block) in step.blocks() {
                visit(block, out);
            }
        }
    }
    let mut out: BTreeSet<String> = document["spec"]["outputs"]
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    if let Ok(workflow) = serde_json::from_value::<Workflow>(document.clone()) {
        visit(&workflow.spec.steps, &mut out);
        visit(&workflow.spec.on_error, &mut out);
    }
    out
}

/// Whether every value of the `old` types is one of the `new` types.
fn widens(old: &BTreeSet<String>, new: &BTreeSet<String>) -> bool {
    if new.is_empty() {
        return true;
    }
    if old.is_empty() {
        return false;
    }
    old.iter()
        .all(|t| new.contains(t) || (t == "integer" && new.contains("number")))
}

fn list(types: &BTreeSet<String>) -> String {
    if types.is_empty() {
        "any".to_owned()
    } else {
        types.iter().cloned().collect::<Vec<_>>().join(" or ")
    }
}

/// How an input's allowed values (`enum`) changed, if they did.
fn values_change(name: &str, old: Option<&Vec<Json>>, new: Option<&Vec<Json>>) -> Option<Change> {
    match (old, new) {
        (old, Some(new)) if old != Some(new) => {
            let dropped: Vec<String> = old
                .map(|o| {
                    o.iter()
                        .filter(|v| !new.contains(v))
                        .map(Json::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let message = if old.is_none() {
                format!("Input `{name}` is now limited to set values")
            } else if dropped.is_empty() {
                format!("Input `{name}` allows more values")
            } else {
                format!("Input `{name}` no longer allows {}", dropped.join(", "))
            };
            Some(Change::new(
                "input_values",
                name,
                old.is_none() || !dropped.is_empty(),
                message,
            ))
        }
        (Some(_), None) => Some(Change::new(
            "input_values",
            name,
            false,
            format!("Input `{name}` allows any value"),
        )),
        _ => None,
    }
}

/// What changed in the interface from `old` to `new` (documents), in a
/// stable order: inputs, then outputs, each by name.
pub fn compare(old: &Json, new: &Json) -> Vec<Change> {
    let mut changes = Vec::new();
    let (before, after) = (inputs(old), inputs(new));
    for (name, input) in &after {
        let Some(was) = before.get(name) else {
            changes.push(if input.required {
                Change::new(
                    "input_added",
                    name,
                    true,
                    format!("New required input `{name}`"),
                )
            } else {
                Change::new(
                    "input_added",
                    name,
                    false,
                    format!("New optional input `{name}`"),
                )
            });
            continue;
        };
        if input.required && !was.required {
            changes.push(Change::new(
                "input_required",
                name,
                true,
                format!("Input `{name}` is now required"),
            ));
        } else if !input.required && was.required {
            changes.push(Change::new(
                "input_optional",
                name,
                false,
                format!("Input `{name}` is now optional"),
            ));
        }
        if input.types != was.types {
            let breaking = !widens(&was.types, &input.types);
            changes.push(Change::new(
                "input_type",
                name,
                breaking,
                format!(
                    "Input `{name}` takes {} (was {})",
                    list(&input.types),
                    list(&was.types)
                ),
            ));
        }
        changes.extend(values_change(
            name,
            was.values.as_ref(),
            input.values.as_ref(),
        ));
    }
    for name in before.keys().filter(|n| !after.contains_key(*n)) {
        changes.push(Change::new(
            "input_removed",
            name,
            true,
            format!("Input `{name}` removed"),
        ));
    }
    let (before, after) = (outputs(old), outputs(new));
    for name in after.difference(&before) {
        changes.push(Change::new(
            "output_added",
            name,
            false,
            format!("New output `{name}`"),
        ));
    }
    for name in before.difference(&after) {
        changes.push(Change::new(
            "output_removed",
            name,
            true,
            format!("Output `{name}` removed"),
        ));
    }
    changes
}

/// A `subworkflow` step that calls a given workflow.
#[derive(Debug, Clone)]
pub struct Call {
    /// The step's id.
    pub step: String,
    /// Its `with`: an object of inputs, or one expression.
    pub inputs: Option<Json>,
    /// Waits for, and so may read, the outputs.
    pub wait: bool,
}

/// The `subworkflow` steps in `document` that call `key`.
pub fn calls(document: &Json, key: &str) -> Vec<Call> {
    fn visit(steps: &[Step], key: &str, out: &mut Vec<Call>) {
        for step in steps {
            if let Step::Subworkflow(s) = step
                && s.workflow == key
            {
                out.push(Call {
                    step: step.id().to_owned(),
                    inputs: s.inputs.clone(),
                    wait: s.wait,
                });
            }
            for (_, block) in step.blocks() {
                visit(block, key, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Ok(workflow) = serde_json::from_value::<Workflow>(document.clone()) {
        visit(&workflow.spec.steps, key, &mut out);
        visit(&workflow.spec.on_error, key, &mut out);
    }
    out
}

/// What would go wrong in `caller` (a document) when the workflow it calls
/// as `key` makes the breaking `changes` and takes `new` inputs.
pub fn problems(caller: &Json, key: &str, changes: &[Change], new: &Json) -> Vec<String> {
    let after = inputs(new);
    let text = caller.to_string();
    let mut out = Vec::new();
    for call in calls(caller, key) {
        let step = &call.step;
        match &call.inputs {
            Some(Json::Object(given)) => {
                for (name, input) in &after {
                    if input.required && !given.contains_key(name) {
                        out.push(format!(
                            "Step `{step}` doesn't pass required input `{name}`"
                        ));
                    }
                }
                for name in given.keys().filter(|n| !after.contains_key(*n)) {
                    if changes
                        .iter()
                        .any(|c| c.kind == "input_removed" && &c.name == name)
                    {
                        out.push(format!("Step `{step}` passes `{name}`, which is removed"));
                    }
                }
                for change in changes
                    .iter()
                    .filter(|c| {
                        c.breaking && matches!(c.kind.as_str(), "input_type" | "input_values")
                    })
                    .filter(|c| given.contains_key(&c.name))
                {
                    out.push(format!("Step `{step}`: {}", lower(&change.message)));
                }
            }
            None => {
                for name in after.iter().filter(|(_, i)| i.required).map(|(n, _)| n) {
                    out.push(format!(
                        "Step `{step}` doesn't pass required input `{name}`"
                    ));
                }
            }
            Some(_) => {
                if changes
                    .iter()
                    .any(|c| c.breaking && c.kind.starts_with("input_"))
                {
                    out.push(format!(
                        "Step `{step}` passes its inputs as one expression: check they still fit"
                    ));
                }
            }
        }
        if call.wait {
            for change in changes.iter().filter(|c| c.kind == "output_removed") {
                let name = &change.name;
                if text.contains(&format!("steps.{step}.output.{name}"))
                    || text.contains(&format!("steps.{step}.output['{name}']"))
                    || text.contains(&format!("steps.{step}.output[\"{name}\"]"))
                    || text.contains(&format!("steps.{step}.output[\\\"{name}\\\"]"))
                {
                    out.push(format!(
                        "Reads output `{name}` of step `{step}`, which is removed"
                    ));
                }
            }
        }
    }
    out.dedup();
    out
}

fn lower(message: &str) -> String {
    let mut chars = message.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_lowercase().collect::<String>() + chars.as_str()
    })
}

/// Any change breaks callers.
pub fn breaking(changes: &[Change]) -> bool {
    changes.iter().any(|c| c.breaking)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[allow(clippy::needless_pass_by_value)] // reads as a literal at each call
    fn doc(inputs: Json, outputs: Json, steps: Json) -> Json {
        json!({
            "apiVersion": "usehuxley.io/v1",
            "kind": "Workflow",
            "metadata": { "key": "w", "name": "W" },
            "spec": { "inputs": inputs, "outputs": outputs, "steps": steps }
        })
    }

    fn base() -> Json {
        doc(
            json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "count": { "type": "integer" },
                    "size": { "type": "string", "enum": ["s", "m", "l"] }
                }
            }),
            json!({ "greeting": "{{ inputs.name }}" }),
            json!([]),
        )
    }

    fn kinds(changes: &[Change]) -> Vec<(&str, &str, bool)> {
        changes
            .iter()
            .map(|c| (c.kind.as_str(), c.name.as_str(), c.breaking))
            .collect()
    }

    #[test]
    fn no_change_is_no_change() {
        assert_eq!(compare(&base(), &base()), []);
    }

    #[test]
    fn additions_that_callers_can_ignore_dont_break() {
        let mut new = base();
        new["spec"]["inputs"]["properties"]["note"] = json!({ "type": "string" });
        new["spec"]["inputs"]["properties"]["region"] =
            json!({ "type": "string", "default": "eu" });
        new["spec"]["inputs"]["required"] = json!(["name", "region"]);
        new["spec"]["outputs"]["extra"] = json!("x");
        let changes = compare(&base(), &new);
        assert_eq!(
            kinds(&changes),
            [
                ("input_added", "note", false),
                ("input_added", "region", false),
                ("output_added", "extra", false)
            ]
        );
        assert!(!breaking(&changes));
    }

    #[test]
    fn what_callers_rely_on_going_away_breaks() {
        let mut new = base();
        new["spec"]["inputs"]["properties"]["site"] = json!({ "type": "string" });
        new["spec"]["inputs"]["required"] = json!(["name", "count", "site"]);
        new["spec"]["inputs"]["properties"]
            .as_object_mut()
            .unwrap()
            .remove("size");
        new["spec"]["outputs"] = json!({});
        let changes = compare(&base(), &new);
        assert_eq!(
            kinds(&changes),
            [
                ("input_required", "count", true),
                ("input_added", "site", true),
                ("input_removed", "size", true),
                ("output_removed", "greeting", true)
            ]
        );
    }

    #[test]
    fn types_and_values_break_only_when_they_narrow() {
        let mut wider = base();
        wider["spec"]["inputs"]["properties"]["count"]["type"] = json!("number");
        wider["spec"]["inputs"]["properties"]["size"]["enum"] = json!(["s", "m", "l", "xl"]);
        assert_eq!(
            kinds(&compare(&base(), &wider)),
            [
                ("input_type", "count", false),
                ("input_values", "size", false)
            ]
        );
        let mut narrower = base();
        narrower["spec"]["inputs"]["properties"]["name"]["type"] = json!("integer");
        narrower["spec"]["inputs"]["properties"]["size"]["enum"] = json!(["s", "m"]);
        let changes = compare(&base(), &narrower);
        assert_eq!(
            kinds(&changes),
            [("input_type", "name", true), ("input_values", "size", true)]
        );
        assert_eq!(changes[1].message, "Input `size` no longer allows \"l\"");
    }

    #[test]
    fn return_steps_count_as_outputs() {
        let old = doc(
            json!(null),
            json!(null),
            json!([{ "id": "done", "type": "return", "outputs": { "id": "1" } }]),
        );
        let new = doc(json!(null), json!(null), json!([]));
        assert_eq!(
            kinds(&compare(&old, &new)),
            [("output_removed", "id", true)]
        );
    }

    #[test]
    fn callers_learn_exactly_what_breaks_for_them() {
        let mut new = base();
        new["spec"]["inputs"]["properties"]["site"] = json!({ "type": "string" });
        new["spec"]["inputs"]["required"] = json!(["name", "site"]);
        new["spec"]["inputs"]["properties"]
            .as_object_mut()
            .unwrap()
            .remove("count");
        new["spec"]["outputs"] = json!({});
        let changes = compare(&base(), &new);
        let caller = doc(
            json!(null),
            json!({ "said": "{{ steps.hello.output.greeting }}" }),
            json!([
                { "id": "hello", "type": "subworkflow", "workflow": "w",
                  "with": { "name": "Ada", "count": 2 } },
                { "id": "other", "type": "subworkflow", "workflow": "elsewhere" },
                { "id": "fire", "type": "subworkflow", "workflow": "w", "wait": false,
                  "with": "{{ inputs }}" }
            ]),
        );
        assert_eq!(
            problems(&caller, "w", &changes, &new),
            [
                "Step `hello` doesn't pass required input `site`",
                "Step `hello` passes `count`, which is removed",
                "Reads output `greeting` of step `hello`, which is removed",
                "Step `fire` passes its inputs as one expression: check they still fit",
            ]
        );
        assert_eq!(problems(&caller, "w", &[], &base()), Vec::<String>::new());
    }
}
