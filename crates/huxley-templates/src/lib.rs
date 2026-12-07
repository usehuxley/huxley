//! Built-in templates (design doc §6.6): a workflow, and optionally the
//! form that starts it, with **bindings** someone fills in when using the
//! template ("who to tell", "which script").
//!
//! A binding is a `%{key}` placeholder in a string of the template. It's
//! resolved after the YAML is parsed, so a value can never change the
//! document's structure or turn into an expression: a string that is just
//! `%{key}` takes the binding's value as typed (a list, for recipients),
//! and a placeholder inside a longer string takes it as text. `%{form}` is
//! the key of the form the template creates.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use utoipa::ToSchema;

pub mod store;

/// The built-in templates' sources, in display order.
const SOURCES: &[&str] = &[
    include_str!("../templates/request-and-notify.yaml"),
    include_str!("../templates/form-runs-script.yaml"),
    include_str!("../templates/webhook-approval.yaml"),
    include_str!("../templates/scheduled-health-check.yaml"),
    include_str!("../templates/m365-mfa-registered.yaml"),
    include_str!("../templates/m365-admins-mfa.yaml"),
    include_str!("../templates/entra-mfa-enforced.yaml"),
    include_str!("../templates/intune-devices-compliant.yaml"),
    include_str!("../templates/intune-devices-encrypted.yaml"),
    include_str!("../templates/agent-approved-code.yaml"),
];

#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("no such template")]
    NotFound,
    /// A binding's value is missing or wrong: `(binding, what)`.
    #[error("{1}")]
    Binding(String, String),
}

/// What a binding holds, which decides how it's checked and inserted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum BindingKind {
    /// Any text (at most 500 characters).
    Text,
    /// An `http` or `https` URL.
    Url,
    /// `user:<id>`, `team:<id>` or `role:<key>`, comma-separated: a list.
    Recipients,
    /// A library script's key.
    Script,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub key: String,
    pub label: String,
    pub kind: BindingKind,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub help: Option<String>,
}

/// A template as the gallery shows it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateInfo {
    pub key: String,
    pub name: String,
    pub description: String,
    pub category: String,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    /// Whether using it also creates a form.
    #[serde(default)]
    pub has_form: bool,
    /// Set for your organization's templates (saved from workflows):
    /// where it lives. Built-ins have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org_id: Option<uuid::Uuid>,
}

/// A form a template creates.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormPart {
    pub name: String,
    pub schema: Json,
    #[serde(default)]
    pub ui: Json,
}

/// A template: what the gallery shows, the form (if any) and the workflow,
/// with `%{key}` placeholders.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub template: TemplateInfo,
    #[serde(default)]
    pub form: Option<FormPart>,
    pub workflow: Json,
}

type Source = Template;

static TEMPLATES: LazyLock<Vec<Source>> = LazyLock::new(|| {
    SOURCES
        .iter()
        .map(|text| {
            let mut source: Source =
                serde_saphyr::from_str(text).expect("built-in templates parse");
            source.template.has_form = source.form.is_some();
            source
        })
        .collect()
});

/// Every built-in template.
pub fn list() -> Vec<TemplateInfo> {
    TEMPLATES.iter().map(|s| s.template.clone()).collect()
}

/// A built-in template.
pub fn builtin(key: &str) -> Option<Template> {
    TEMPLATES.iter().find(|s| s.template.key == key).cloned()
}

pub fn get(key: &str) -> Option<TemplateInfo> {
    TEMPLATES
        .iter()
        .find(|s| s.template.key == key)
        .map(|s| s.template.clone())
}

/// A template, ready to create: its form (if any) and workflow document.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub form: Option<FormPart>,
    pub workflow: Json,
}

/// Resolves template `key` with `values` (missing ones take their
/// defaults). The workflow gets `workflow_key` and `workflow_name`;
/// `form_key` is what `%{form}` becomes.
pub fn resolve(
    key: &str,
    values: &BTreeMap<String, String>,
    workflow_key: &str,
    workflow_name: &str,
    form_key: Option<&str>,
) -> Result<Resolved, TemplateError> {
    let source = TEMPLATES
        .iter()
        .find(|s| s.template.key == key)
        .ok_or(TemplateError::NotFound)?;
    resolve_template(source, values, workflow_key, workflow_name, form_key)
}

/// Resolves `source` (a built-in or one of your organization's).
pub fn resolve_template(
    source: &Template,
    values: &BTreeMap<String, String>,
    workflow_key: &str,
    workflow_name: &str,
    form_key: Option<&str>,
) -> Result<Resolved, TemplateError> {
    let mut bound: BTreeMap<String, (String, Json)> = BTreeMap::new();
    for binding in &source.template.bindings {
        let raw = values
            .get(&binding.key)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .or_else(|| binding.default.clone())
            .ok_or_else(|| {
                TemplateError::Binding(binding.key.clone(), format!("{} is needed", binding.label))
            })?;
        let typed = check(binding, &raw)?;
        bound.insert(binding.key.clone(), (raw, typed));
    }
    if let Some(form_key) = form_key {
        bound.insert(
            "form".into(),
            (form_key.to_owned(), Json::String(form_key.to_owned())),
        );
    }
    let mut workflow = substitute(&source.workflow, &bound);
    workflow["metadata"]["key"] = Json::String(workflow_key.to_owned());
    workflow["metadata"]["name"] = Json::String(workflow_name.to_owned());
    let form = source.form.clone().map(|f| FormPart {
        schema: substitute(&f.schema, &bound),
        ui: substitute(&f.ui, &bound),
        ..f
    });
    Ok(Resolved { form, workflow })
}

/// A template made from a workflow (and the form that starts it, if any):
/// the form trigger is pointed at `%{form}`, so each use gets its own form.
pub fn from_workflow(
    info: TemplateInfo,
    mut workflow: Json,
    form: Option<(&str, FormPart)>,
) -> Template {
    let form = form.map(|(form_key, part)| {
        if let Some(triggers) = workflow["spec"]["triggers"].as_array_mut() {
            for trigger in triggers {
                if trigger["type"] == "form" && trigger["form"] == form_key {
                    trigger["form"] = Json::String("%{form}".into());
                }
            }
        }
        part
    });
    Template {
        template: TemplateInfo {
            has_form: form.is_some(),
            bindings: Vec::new(),
            ..info
        },
        form,
        workflow,
    }
}

fn is_key(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value.starts_with(|c: char| c.is_ascii_lowercase())
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Checks a value and gives its typed form.
fn check(binding: &Binding, raw: &str) -> Result<Json, TemplateError> {
    let bad = |what: &str| {
        TemplateError::Binding(binding.key.clone(), format!("{}: {what}", binding.label))
    };
    match binding.kind {
        BindingKind::Text => {
            if raw.chars().count() > 500 {
                return Err(bad("at most 500 characters"));
            }
            Ok(Json::String(raw.to_owned()))
        }
        BindingKind::Url => {
            let ok = (raw.starts_with("https://") || raw.starts_with("http://"))
                && raw.len() <= 2000
                && !raw.contains(char::is_whitespace)
                && !raw.contains("{{")
                && !raw.contains("{%");
            if ok {
                Ok(Json::String(raw.to_owned()))
            } else {
                Err(bad("an http(s) URL"))
            }
        }
        BindingKind::Script => {
            if is_key(raw) {
                Ok(Json::String(raw.to_owned()))
            } else {
                Err(bad("a script key"))
            }
        }
        BindingKind::Recipients => {
            let list: Vec<&str> = raw
                .split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .collect();
            let ok = !list.is_empty()
                && list.iter().all(|r| {
                    r.split_once(':').is_some_and(|(kind, id)| {
                        matches!(kind, "user" | "team" | "role")
                            && !id.is_empty()
                            && id
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    })
                });
            if ok {
                Ok(Json::Array(
                    list.into_iter()
                        .map(|r| Json::String(r.to_owned()))
                        .collect(),
                ))
            } else {
                Err(bad("user:<id>, team:<id> or role:<key>, comma-separated"))
            }
        }
    }
}

/// Replaces `%{key}` placeholders: a whole string becomes the typed value,
/// a placeholder inside text becomes the text (lists joined with ", ").
fn substitute(value: &Json, bound: &BTreeMap<String, (String, Json)>) -> Json {
    match value {
        Json::String(s) => {
            if let Some(key) = s.strip_prefix("%{").and_then(|r| r.strip_suffix('}'))
                && let Some((_, typed)) = bound.get(key)
            {
                return typed.clone();
            }
            let mut out = s.clone();
            for (key, (raw, _)) in bound {
                out = out.replace(&format!("%{{{key}}}"), raw);
            }
            Json::String(out)
        }
        Json::Array(items) => Json::Array(items.iter().map(|v| substitute(v, bound)).collect()),
        Json::Object(map) => Json::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), substitute(v, bound)))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_template_resolves_with_its_defaults_to_a_valid_workflow() {
        for info in list() {
            let mut values = BTreeMap::new();
            for b in &info.bindings {
                if b.default.is_none() {
                    values.insert(b.key.clone(), "some-script".to_owned());
                }
            }
            let form = info.has_form.then_some("the-form");
            let resolved = resolve(&info.key, &values, "my-flow", "My flow", form).unwrap();
            let text = resolved.workflow.to_string();
            assert!(!text.contains("%{"), "{}: unresolved {text}", info.key);
            assert_eq!(resolved.workflow["metadata"]["key"], "my-flow");
            let parsed = huxley_hwf::parse_json(&text);
            assert!(parsed.is_ok(), "{}: {parsed:?}", info.key);
            // Publishable as it comes: its expressions check out too.
            let problems =
                huxley_expr::check_workflow(&huxley_expr::Engine::new(), &parsed.unwrap());
            assert!(problems.is_empty(), "{}: {problems:?}", info.key);
            assert_eq!(resolved.form.is_some(), info.has_form);
        }
    }

    /// The agent's control test passes only on clean evidence.
    #[test]
    fn the_agent_control_test_judges_its_evidence() {
        use serde_json::json;
        let engine = huxley_expr::Engine::new();
        let values = BTreeMap::from([("test_id".to_owned(), "t-1".to_owned())]);
        let w = resolve("agent-approved-code", &values, "w", "W", None)
            .unwrap()
            .workflow;
        let steps = w["spec"]["steps"].as_array().unwrap();
        let record = steps
            .iter()
            .find(|s| s["type"] == "core.grc.record_test")
            .unwrap();
        let judge = |evidence: Json| -> (bool, Json) {
            let outputs = json!({ "evidence": { "output": evidence } });
            let scope = huxley_expr::Scope::new().with("steps", &outputs);
            let with = engine.eval(&record["with"], &scope).unwrap().value;
            assert_eq!(with["test_id"], "t-1");
            (with["passed"] == json!(true), with)
        };
        let clean = json!({
            "root": { "custody": "offline", "fingerprint": "hxaf_x" },
            "policy": { "version": 4, "requirePostQuantum": true },
            "runs": { "total": 12, "byStatus": { "succeeded": 12 } },
        });
        let (passed, with) = judge(clean.clone());
        assert!(passed, "{with}");
        assert!(with["summary"].as_str().unwrap().contains("12 runs"));
        assert_eq!(with["data"]["policy"]["version"], 4);
        let mut refused = clean.clone();
        refused["runs"]["byStatus"]["rejected"] = json!(1);
        assert!(!judge(refused).0, "a device refused a task");
        let mut kms = clean.clone();
        kms["root"]["custody"] = json!("kms");
        assert!(!judge(kms).0, "the root isn't offline");
        let unsigned =
            json!({ "root": null, "policy": null, "runs": { "total": 0, "byStatus": {} } });
        let (passed, with) = judge(unsigned);
        assert!(!passed, "no signed policy");
        assert!(with["summary"].as_str().unwrap().contains("not signed yet"));
    }

    /// The compliance test templates judge Graph's answers as they should:
    /// their expressions run here against sample outputs.
    #[test]
    fn compliance_tests_judge_sample_data() {
        use serde_json::json;
        let engine = huxley_expr::Engine::new();
        let judge = |key: &str, outputs: Json| -> (bool, Json) {
            let values = BTreeMap::from([("test_id".to_owned(), "t-1".to_owned())]);
            let w = resolve(key, &values, "w", "W", None).unwrap().workflow;
            let steps = w["spec"]["steps"].as_array().unwrap();
            let mut scope = huxley_expr::Scope::new().with("steps", &outputs);
            let mut vars = serde_json::Map::new();
            for s in steps.iter().filter(|s| s["type"] == "set_var") {
                for (k, v) in s["vars"].as_object().unwrap() {
                    vars.insert(k.clone(), engine.eval(v, &scope).unwrap().value);
                }
            }
            scope = scope.with("run", &json!({ "vars": vars }));
            let record = steps
                .iter()
                .find(|s| s["type"] == "core.grc.record_test")
                .unwrap();
            let with = engine.eval(&record["with"], &scope).unwrap().value;
            assert_eq!(with["test_id"], "t-1");
            (with["passed"] == json!(true), with)
        };
        let users =
            |items: Json| json!({ "users": { "output": { "items": items, "truncated": false } } });
        let ok = json!([{ "userPrincipalName": "a@x", "isMfaRegistered": true, "isAdmin": true }]);
        let missing = json!([
            { "userPrincipalName": "a@x", "isMfaRegistered": true, "isAdmin": true },
            { "userPrincipalName": "b@x", "isMfaRegistered": false, "isAdmin": false }
        ]);
        assert!(judge("m365-mfa-registered", users(ok.clone())).0);
        let (passed, with) = judge("m365-mfa-registered", users(missing.clone()));
        assert!(!passed);
        assert_eq!(with["data"]["without_mfa"], json!(["b@x"]));
        assert!(
            judge("m365-admins-mfa", users(missing)).0,
            "b isn't an admin"
        );
        assert!(!judge(
            "m365-admins-mfa",
            users(json!([{ "userPrincipalName": "c@x", "isMfaRegistered": false, "isAdmin": true }]))
        )
        .0);

        let devices = |items: Json| json!({ "devices": { "output": { "items": items } } });
        assert!(
            judge(
                "intune-devices-compliant",
                devices(json!([{ "deviceName": "d1", "complianceState": "compliant" }]))
            )
            .0
        );
        let (passed, with) = judge(
            "intune-devices-compliant",
            devices(
                json!([{ "deviceName": "d1", "complianceState": "compliant" }, { "deviceName": "d2", "complianceState": "noncompliant" }]),
            ),
        );
        assert!(!passed);
        assert_eq!(with["data"]["not_compliant"], json!(["d2"]));
        assert!(
            !judge(
                "intune-devices-encrypted",
                devices(json!([{ "deviceName": "d1", "isEncrypted": false }]))
            )
            .0
        );
        assert!(
            judge(
                "intune-devices-encrypted",
                devices(json!([{ "deviceName": "d1", "isEncrypted": true }]))
            )
            .0
        );

        let entra = |defaults: bool, policies: Json| json!({ "defaults": { "output": { "isEnabled": defaults } }, "policies": { "output": { "items": policies } } });
        assert!(judge("entra-mfa-enforced", entra(true, json!([]))).0);
        assert!(!judge("entra-mfa-enforced", entra(false, json!([]))).0);
        let mfa = json!([{ "displayName": "Require MFA", "state": "enabled", "grantControls": { "builtInControls": ["mfa"] } }]);
        assert!(judge("entra-mfa-enforced", entra(false, mfa)).0);
        let report_only = json!([{ "displayName": "Try MFA", "state": "enabledForReportingButNotEnforced", "grantControls": { "builtInControls": ["mfa"] } }]);
        assert!(!judge("entra-mfa-enforced", entra(false, report_only)).0);
        let block = json!([{ "displayName": "Block legacy", "state": "enabled", "grantControls": { "builtInControls": ["block"] } }]);
        assert!(!judge("entra-mfa-enforced", entra(false, block)).0);
    }

    #[test]
    fn values_are_checked_and_never_change_the_structure() {
        let values: BTreeMap<String, String> =
            [("recipients".to_owned(), "role:admin, team:abc-1".to_owned())].into();
        let r = resolve("request-and-notify", &values, "k", "N", Some("f")).unwrap();
        assert_eq!(r.workflow["spec"]["triggers"][0]["form"], "f");
        assert_eq!(
            r.workflow["spec"]["steps"][0]["with"]["to"],
            json!(["role:admin", "team:abc-1"])
        );
        for (key, bad) in [("recipients", "everyone"), ("recipients", "role:admin} ]")] {
            let values: BTreeMap<String, String> = [(key.to_owned(), bad.to_owned())].into();
            assert!(
                resolve("request-and-notify", &values, "k", "N", Some("f")).is_err(),
                "{bad}"
            );
        }
        for url in ["ftp://x", "https://x/{{ secrets.k }}", "https://a b"] {
            let values: BTreeMap<String, String> = [("url".to_owned(), url.to_owned())].into();
            assert!(
                resolve("scheduled-health-check", &values, "k", "N", None).is_err(),
                "{url}"
            );
        }
        // Inside text, a value is text: here the URL in the alert's title.
        let values: BTreeMap<String, String> =
            [("url".to_owned(), "https://status.example.com".to_owned())].into();
        let r = resolve("scheduled-health-check", &values, "k", "N", None).unwrap();
        let alert = &r.workflow["spec"]["steps"][1]["then"][0]["with"]["title"];
        assert_eq!(alert, "https://status.example.com isn't healthy");
        // A required binding without a default must be given.
        assert!(matches!(
            resolve("form-runs-script", &BTreeMap::new(), "k", "N", Some("f")),
            Err(TemplateError::Binding(key, _)) if key == "script"
        ));
        assert!(matches!(
            resolve("nope", &BTreeMap::new(), "k", "N", None),
            Err(TemplateError::NotFound)
        ));
    }
}
