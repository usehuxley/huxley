//! What engine items depend on (ADR-127): the scripts, workflows, forms,
//! snippets, datasets, integrations and knowledge templates a workflow, form
//! or snippet names, and the variables it reads. A pack made from an engine
//! project brings these along, or tells the installer what they need.
//!
//! Only names written out count: a key built by an expression
//! (`script: "{{ inputs.which }}"`) can't be known before a run.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;
use serde_json::Value as Json;
use utoipa::ToSchema;

/// The kinds of items one item can need, named as a pack export names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DependencyKind)]
pub enum Kind {
    Workflows,
    Forms,
    Scripts,
    Snippets,
    Datasets,
    Integrations,
    KbTemplates,
    Reports,
    ReportBlocks,
    Widgets,
    Dashboards,
}

impl Kind {
    pub const ALL: [Self; 11] = [
        Self::Workflows,
        Self::Forms,
        Self::Scripts,
        Self::Snippets,
        Self::Datasets,
        Self::Integrations,
        Self::KbTemplates,
        Self::Reports,
        Self::ReportBlocks,
        Self::Widgets,
        Self::Dashboards,
    ];

    /// As a pack's contents name it (`kb_templates`).
    pub const fn pack_kind(self) -> &'static str {
        match self {
            Self::Workflows => "workflows",
            Self::Forms => "forms",
            Self::Scripts => "scripts",
            Self::Snippets => "snippets",
            Self::Datasets => "datasets",
            Self::Integrations => "integrations",
            Self::KbTemplates => "kb_templates",
            Self::Reports => "reports",
            Self::ReportBlocks => "report_blocks",
            Self::Widgets => "widgets",
            Self::Dashboards => "dashboards",
        }
    }
}

/// An item, by kind and key.
pub type Ref = (Kind, String);

/// A variable: `vars` or `secrets`, and its key.
pub type Variable = (&'static str, String);

/// What one item names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refs {
    pub items: BTreeSet<Ref>,
    pub variables: BTreeSet<Variable>,
}

impl Refs {
    fn add(&mut self, kind: Kind, value: &Json) {
        if let Some(key) = literal(value) {
            self.items.insert((kind, key.to_owned()));
        }
    }

    /// An `<integration>/<action>` (or `<integration>/<connection>`) name.
    fn add_integration(&mut self, value: &Json) {
        if let Some(name) = literal(value)
            && let Some(key) = name.split('/').next().filter(|k| !k.is_empty())
        {
            self.items.insert((Kind::Integrations, key.to_owned()));
        }
    }

    /// Snippets and variables named in a string.
    fn text(&mut self, text: &str) {
        for key in snippet_calls(text) {
            self.items.insert((Kind::Snippets, key));
        }
        self.variables
            .extend(crate::variable_usage::references(text));
    }
}

/// A string written out, not built by an expression.
fn literal(value: &Json) -> Option<&str> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && !text.contains("{{") && !text.contains("{%")).then_some(text)
}

/// Calls every string in a value.
fn strings(value: &Json, f: &mut impl FnMut(&str)) {
    match value {
        Json::String(s) => f(s),
        Json::Array(items) => items.iter().for_each(|v| strings(v, f)),
        Json::Object(map) => map.values().for_each(|v| strings(v, f)),
        _ => {}
    }
}

/// The keys of the snippets `snippet('<key>' …)` calls name in a string.
pub fn snippet_calls(text: &str) -> BTreeSet<String> {
    const CALL: &str = "snippet(";
    let mut found = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(at) = text[from..].find(CALL) {
        let start = from + at;
        from = start + CALL.len();
        let before = start.checked_sub(1).map(|i| bytes[i]);
        if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
            continue;
        }
        let rest = text[from..].trim_start();
        let Some(quote) = rest.chars().next().filter(|c| matches!(c, '\'' | '"')) else {
            continue;
        };
        let rest = &rest[1..];
        let Some(end) = rest.find(quote) else {
            continue;
        };
        let key = &rest[..end];
        if !key.is_empty()
            && key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
        {
            found.insert(key.to_owned());
        }
    }
    found
}

/// What a workflow document names: in its triggers, its steps (at any
/// depth) and its expressions.
pub fn workflow_refs(document: &Json) -> Refs {
    let mut refs = Refs::default();
    strings(document, &mut |s| refs.text(s));
    let spec = &document["spec"];
    for trigger in spec["triggers"].as_array().into_iter().flatten() {
        match trigger["type"].as_str() {
            Some("form") => refs.add(Kind::Forms, &trigger["form"]),
            Some("poll") => refs.add_integration(&trigger["action"]),
            Some("integration_event") => refs.add(Kind::Integrations, &trigger["integration"]),
            _ => {}
        }
    }
    if let Some(map) = spec.as_object() {
        for (key, value) in map {
            if key != "triggers" {
                steps(value, &mut refs);
            }
        }
    }
    refs
}

/// Finds the steps in a value (objects with a `type` and an `id`), and what
/// they name.
fn steps(value: &Json, refs: &mut Refs) {
    match value {
        Json::Array(items) => items.iter().for_each(|v| steps(v, refs)),
        Json::Object(map) => {
            if let (Some(kind), Some(_)) = (
                map.get("type").and_then(Json::as_str),
                map.get("id").and_then(Json::as_str),
            ) {
                step(kind, value, refs);
            }
            map.values().for_each(|v| steps(v, refs));
        }
        _ => {}
    }
}

fn step(kind: &str, step: &Json, refs: &mut Refs) {
    let with = &step["with"];
    match kind {
        "script" => {
            refs.add(Kind::Scripts, &step["script"]);
            for connection in step["connections"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
            {
                refs.add_integration(connection);
            }
        }
        "core.agent.run_script" => refs.add(Kind::Scripts, &with["script"]),
        "subworkflow" => refs.add(Kind::Workflows, &step["workflow"]),
        "integration.action" => refs.add_integration(&step["action"]),
        "mcp.call" => refs.add_integration(&step["server"]),
        "graphql.request" => refs.add_integration(&step["api"]),
        "sql.query" | "sql.execute" | "redis.command" | "nosql.find" | "nosql.get"
        | "nosql.insert" | "nosql.update" | "nosql.delete" => {
            refs.add_integration(&step["database"]);
        }
        "wait_for_callback" => refs.add_integration(&step["send"]["action"]),
        "dataset.query" | "dataset.upsert" => refs.add(Kind::Datasets, &with["dataset"]),
        "core.kb.template" | "core.kb.draft" => refs.add(Kind::KbTemplates, &with["template"]),
        // A record kind's name (`invoice`) renders that kind's PDF: no report needed.
        "core.report.send"
            if !literal(&with["report"]).is_some_and(|k| RECORD_KINDS.contains(&k)) =>
        {
            refs.add(Kind::Reports, &with["report"]);
        }
        _ => {}
    }
}

/// What a form names: datasets and integration actions its choices come
/// from (`options_from`), in its fields or their layout.
pub fn form_refs(parts: &[&Json]) -> Refs {
    fn walk(value: &Json, refs: &mut Refs) {
        match value {
            Json::Array(items) => items.iter().for_each(|v| walk(v, refs)),
            Json::Object(map) => {
                if let Some(from) = map.get("options_from") {
                    refs.add(Kind::Datasets, &from["dataset"]);
                    refs.add_integration(&from["action"]);
                }
                map.values().for_each(|v| walk(v, refs));
            }
            _ => {}
        }
    }
    let mut refs = Refs::default();
    for part in parts {
        walk(part, &mut refs);
    }
    refs
}

/// Record kinds `core.report.send` takes in place of a report's key.
const RECORD_KINDS: &[&str] = &[
    "invoice",
    "quote",
    "purchase_order",
    "business_review",
    "ticket",
    "agreement",
    "policy",
];

/// What a report's or report block's specs (draft and published) name:
/// the report blocks they include (a `block` block, or
/// `include "block:<key>"` in a template or markup).
pub fn report_refs(specs: &[&Json]) -> Refs {
    fn walk(value: &Json, refs: &mut Refs) {
        match value {
            Json::Array(items) => items.iter().for_each(|v| walk(v, refs)),
            Json::Object(map) => {
                if map.get("type").and_then(Json::as_str) == Some("block") {
                    refs.add(Kind::ReportBlocks, &map["key"]);
                }
                map.values().for_each(|v| walk(v, refs));
            }
            Json::String(text) => {
                for part in text.split("block:").skip(1) {
                    let key: String = part
                        .chars()
                        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                        .collect();
                    if !key.is_empty() {
                        refs.items.insert((Kind::ReportBlocks, key));
                    }
                }
            }
            _ => {}
        }
    }
    let mut refs = Refs::default();
    for spec in specs {
        walk(spec, &mut refs);
    }
    refs
}

/// What a widget's specs (draft and published) name: the dataset its query
/// reads (`dataset:<key>`).
pub fn widget_refs(specs: &[&Json]) -> Refs {
    let mut refs = Refs::default();
    for spec in specs {
        if let Some(key) = spec
            .pointer("/query/source")
            .and_then(Json::as_str)
            .and_then(|s| s.strip_prefix("dataset:"))
            .filter(|k| !k.is_empty())
        {
            refs.items.insert((Kind::Datasets, key.to_owned()));
        }
    }
    refs
}

/// What a dashboard's specs (draft and published) name: the library
/// widgets its cells place, and the datasets its one-off widgets read.
pub fn dashboard_refs(specs: &[&Json]) -> Refs {
    let mut refs = Refs::default();
    for spec in specs {
        for cell in spec
            .get("cells")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            refs.add(Kind::Widgets, &cell["widget"]);
            if let Some(inline) = cell.get("inline") {
                refs.items.extend(widget_refs(&[inline]).items);
            }
        }
    }
    refs
}

/// What a snippet's text names: other snippets, and variables.
pub fn snippet_refs(texts: &[&str]) -> Refs {
    let mut refs = Refs::default();
    for text in texts {
        refs.text(text);
    }
    refs
}

/// The workflows (of those given) a form trigger for `form` starts.
pub fn form_starters<'a>(
    workflows: impl IntoIterator<Item = (&'a String, &'a Refs)>,
    form: &str,
) -> Vec<String> {
    workflows
        .into_iter()
        .filter(|(_, refs)| refs.items.contains(&(Kind::Forms, form.to_owned())))
        .map(|(key, _)| key.clone())
        .collect()
}

/// Everything reached from some items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolution {
    /// Each item reached (the starting ones too), with the items that need
    /// it (none for a starting item nothing else needs).
    pub items: BTreeMap<Ref, BTreeSet<Ref>>,
    /// The variables read by the items looked inside, with which read them.
    pub variables: BTreeMap<Variable, BTreeSet<Ref>>,
}

/// Walks from `roots` to everything they need, and what that needs in turn.
/// `refs_of` says what an item names, or `None` not to look inside it (an
/// item that's missing, can't be seen, or comes from elsewhere). Each item
/// is looked inside once, so cycles end.
pub fn resolve<'a>(roots: &[Ref], refs_of: impl Fn(&Ref) -> Option<&'a Refs>) -> Resolution {
    let mut out = Resolution::default();
    let mut queue: VecDeque<Ref> = VecDeque::new();
    for root in roots {
        if !out.items.contains_key(root) {
            out.items.insert(root.clone(), BTreeSet::new());
            queue.push_back(root.clone());
        }
    }
    while let Some(item) = queue.pop_front() {
        let Some(refs) = refs_of(&item) else {
            continue;
        };
        for variable in &refs.variables {
            out.variables
                .entry(variable.clone())
                .or_default()
                .insert(item.clone());
        }
        for needed in &refs.items {
            if *needed == item {
                continue;
            }
            let by = out.items.entry(needed.clone()).or_insert_with(|| {
                queue.push_back(needed.clone());
                BTreeSet::new()
            });
            by.insert(item.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn r(kind: Kind, key: &str) -> Ref {
        (kind, key.to_owned())
    }

    #[test]
    fn snippet_calls_need_a_written_key() {
        let text = r#"{{ snippet('welcome') }} {{ snippet( "house-style", render=true) }}
            {{ mysnippet('no') }} {{ snippet(inputs.which) }} {{ x.snippet('no') }}
            {{ snippet('Bad Key') }} {{ snippet('unclosed }}"#;
        assert_eq!(
            snippet_calls(text).into_iter().collect::<Vec<_>>(),
            ["house-style", "welcome"]
        );
    }

    #[test]
    fn a_workflow_names_what_its_steps_and_triggers_use() {
        let doc = json!({
            "apiVersion": "usehuxley.io/v1", "kind": "Workflow",
            "metadata": { "key": "onboard", "name": "Onboard" },
            "spec": {
                "triggers": [
                    { "type": "manual" },
                    { "type": "form", "form": "new-starter" },
                    { "type": "poll", "action": "psa/listTickets", "interval": "5m" },
                    { "type": "integration_event", "integration": "graph", "event": "users.updated" }
                ],
                "steps": [
                    { "id": "run", "type": "script", "script": "make-user",
                      "connections": { "PSA": "psa2/main" } },
                    { "id": "branch", "type": "if", "condition": "{{ true }}",
                      "then": [
                        { "id": "sub", "type": "subworkflow", "workflow": "laptop" },
                        { "id": "rows", "type": "dataset.query", "with": { "dataset": "sites" } }
                      ],
                      "else": [
                        { "id": "act", "type": "integration.action", "action": "ninja/getDevice" },
                        { "id": "put", "type": "dataset.upsert",
                          "with": { "dataset": "devices", "rows": "{{ [] }}" } }
                      ] },
                    { "id": "loop", "type": "foreach", "items": "{{ [1] }}", "steps": [
                        { "id": "tpl", "type": "core.kb.template", "with": { "template": "fix" } },
                        { "id": "agent", "type": "core.agent.run_script",
                          "with": { "script": "inventory", "devices": "{{ [] }}" } }
                    ] },
                    { "id": "ask", "type": "mcp.call", "server": "docs", "tool": "search" },
                    { "id": "cb", "type": "wait_for_callback",
                      "send": { "action": "vendor/register", "with": {} } },
                    { "id": "mail", "type": "core.email", "with": {
                        "to": "{{ vars.helpdesk }}", "subject": "Hi",
                        "html": "{{ snippet('welcome', render=true) }} {{ secrets.api_key }}" } },
                    // Built by an expression: can't be known.
                    { "id": "dyn", "type": "script", "script": "{{ inputs.which }}" },
                    // Not a step (no id): an HTTP body that looks like one.
                    { "id": "post", "type": "http.request", "with": {
                        "url": "https://x", "body": { "type": "script", "script": "nope" } } }
                ],
                "on_failure": [
                    { "id": "again", "type": "subworkflow", "workflow": "cleanup" }
                ]
            }
        });
        let refs = workflow_refs(&doc);
        let items: Vec<_> = refs.items.iter().cloned().collect();
        assert_eq!(
            items,
            vec![
                r(Kind::Workflows, "cleanup"),
                r(Kind::Workflows, "laptop"),
                r(Kind::Forms, "new-starter"),
                r(Kind::Scripts, "inventory"),
                r(Kind::Scripts, "make-user"),
                r(Kind::Snippets, "welcome"),
                r(Kind::Datasets, "devices"),
                r(Kind::Datasets, "sites"),
                r(Kind::Integrations, "docs"),
                r(Kind::Integrations, "graph"),
                r(Kind::Integrations, "ninja"),
                r(Kind::Integrations, "psa"),
                r(Kind::Integrations, "psa2"),
                r(Kind::Integrations, "vendor"),
                r(Kind::KbTemplates, "fix"),
            ]
        );
        let vars: Vec<_> = refs.variables.into_iter().collect();
        assert_eq!(
            vars,
            [
                ("secrets", "api_key".to_owned()),
                ("vars", "helpdesk".to_owned())
            ]
        );
    }

    #[test]
    fn forms_and_snippets_name_what_they_use() {
        let ui = json!({ "site": { "options_from": { "dataset": "sites", "value": "id" } },
                         "user": { "options_from": { "action": "graph/listUsers" } } });
        let refs = form_refs(&[&json!({ "type": "object" }), &ui]);
        assert_eq!(
            refs.items.into_iter().collect::<Vec<_>>(),
            [r(Kind::Datasets, "sites"), r(Kind::Integrations, "graph")]
        );
        let refs = snippet_refs(&["{{ snippet('house-style', render=true) }} {{ vars.brand }}"]);
        assert_eq!(
            refs.items.into_iter().collect::<Vec<_>>(),
            [r(Kind::Snippets, "house-style")]
        );
        assert_eq!(
            refs.variables.into_iter().collect::<Vec<_>>(),
            [("vars", "brand".to_owned())]
        );
    }

    fn graph(edges: Vec<(Ref, Vec<Ref>)>) -> BTreeMap<Ref, Refs> {
        edges
            .into_iter()
            .map(|(from, to)| {
                (
                    from,
                    Refs {
                        items: to.into_iter().collect(),
                        variables: BTreeSet::new(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn resolving_is_transitive_and_ends_on_cycles() {
        let wf_a = r(Kind::Workflows, "a");
        let wf_b = r(Kind::Workflows, "b");
        let script = r(Kind::Scripts, "s");
        let outer = r(Kind::Snippets, "n");
        let inner = r(Kind::Snippets, "inner");
        let mut g = graph(vec![
            (wf_a.clone(), vec![wf_b.clone(), wf_a.clone()]),
            (
                wf_b.clone(),
                vec![wf_a.clone(), script.clone(), outer.clone()],
            ),
            (outer.clone(), vec![inner.clone()]),
        ]);
        g.get_mut(&wf_b)
            .unwrap()
            .variables
            .insert(("vars", "tenant".to_owned()));
        let out = resolve(std::slice::from_ref(&wf_a), |item| g.get(item));
        let by = |item: &Ref| out.items[item].iter().cloned().collect::<Vec<_>>();
        assert_eq!(out.items.len(), 5);
        assert_eq!(
            by(&wf_a),
            vec![wf_b.clone()],
            "b calls a back; a calling itself doesn't count"
        );
        assert_eq!(by(&wf_b), vec![wf_a.clone()]);
        assert_eq!(by(&script), vec![wf_b.clone()]);
        assert_eq!(by(&inner), vec![outer], "snippets inside snippets");
        assert_eq!(
            out.variables[&("vars", "tenant".to_owned())]
                .iter()
                .collect::<Vec<_>>(),
            [&wf_b]
        );
    }

    #[test]
    fn items_not_looked_inside_are_still_listed() {
        // `b` is missing (or built in): listed, but what it would need isn't.
        let wf_a = r(Kind::Workflows, "a");
        let wf_b = r(Kind::Workflows, "b");
        let g = graph(vec![
            (wf_a.clone(), vec![wf_b.clone()]),
            (wf_b.clone(), vec![r(Kind::Scripts, "x")]),
        ]);
        let out = resolve(std::slice::from_ref(&wf_a), |item| {
            (*item == wf_a).then(|| &g[item])
        });
        assert_eq!(out.items.keys().cloned().collect::<Vec<_>>(), [wf_a, wf_b]);
    }

    #[test]
    fn a_form_starts_the_workflows_that_listen_for_it() {
        let listens = workflow_refs(&json!({ "spec": {
            "triggers": [{ "type": "form", "form": "intake" }], "steps": [] } }));
        let other = workflow_refs(&json!({ "spec": { "triggers": [], "steps": [] } }));
        let (one, two) = ("listens".to_owned(), "other".to_owned());
        assert_eq!(
            form_starters([(&one, &listens), (&two, &other)], "intake"),
            ["listens"]
        );
    }
}

#[cfg(test)]
mod report_tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reports_and_the_blocks_they_include_are_dependencies() {
        let workflow = json!({ "spec": { "steps": [
            { "id": "a", "type": "core.report.send", "with": { "report": "monthly", "to": "x@example.com" } },
            { "id": "b", "type": "core.report.send", "with": { "report": "invoice", "record_id": "{{ trigger.subject_id }}" } }
        ] } });
        let refs = workflow_refs(&workflow);
        assert!(refs.items.contains(&(Kind::Reports, "monthly".into())));
        assert!(
            !refs
                .items
                .iter()
                .any(|(k, key)| *k == Kind::Reports && key == "invoice")
        );
        let spec = json!({ "blocks": [{ "type": "block", "key": "letterhead" },
                                      { "type": "markup", "content": "{% include \"block:cover\" %}" }] });
        let refs = report_refs(&[&spec]);
        assert!(
            refs.items
                .contains(&(Kind::ReportBlocks, "letterhead".into()))
        );
        assert!(refs.items.contains(&(Kind::ReportBlocks, "cover".into())));
    }
}
