//! The UI hints that change what a form asks: `show_if` (a field shown only
//! for certain answers) and `options_from` (choices looked up through an
//! integration action, optionally cached for a while).

use std::collections::BTreeSet;
use std::sync::OnceLock;

use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{Form, FormError, FormResult, invalid};

/// Most choices a lookup returns.
pub const MAX_CHOICES: usize = 1000;
/// Longest a lookup's choices may be cached: a day.
pub const MAX_CACHE_SECONDS: i64 = 86_400;
/// What a lookup's inputs can read besides other answers: the person
/// filling the form in, and the organization it's for.
const USER_KEYS: &[&str] = &["id", "email", "name"];
const ORG_KEYS: &[&str] = &["id"];

/// When a field is shown: `{ "field": "x", "equals": v }` or
/// `{ "field": "x", "in": [v, …] }`. A several-choices field matches if
/// any of its answers does.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShowIf {
    pub field: String,
    #[serde(default)]
    pub equals: Option<Json>,
    #[serde(default, rename = "in")]
    pub any_of: Option<Vec<Json>>,
}

impl ShowIf {
    fn matches(&self, answer: Option<&Json>) -> bool {
        let wanted: Vec<&Json> = match (&self.equals, &self.any_of) {
            (Some(v), _) => vec![v],
            (None, Some(vs)) => vs.iter().collect(),
            (None, None) => return answer.is_some_and(|a| !a.is_null()),
        };
        match answer {
            Some(Json::Array(items)) => items.iter().any(|i| wanted.contains(&i)),
            Some(a) => wanted.contains(&a),
            None => false,
        }
    }
}

/// Choices from an integration action:
/// `{ "action": "<integration>/<action>", "connection"?: key,
///    "with"?: {…}, "items"?: "path.to.list", "value": "id",
///    "label"?: "displayName", "cache"?: "1h" }`,
/// where `with` values may read `{{ answers.<field> }}`, `{{ user.email }}`
/// and `{{ org.id }}`, and `cache` keeps the choices for `<n>m`, `<n>h` or
/// `<n>d` (at most a day),
/// or from a dataset's rows (the organization's, and those below it):
/// `{ "dataset": "<key>", "filters"?: { column: value }, "value": "upn",
///    "label"?: "name" }`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionsFrom {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub dataset: Option<String>,
    /// Column values the dataset's rows must equal.
    #[serde(default)]
    pub filters: Option<Json>,
    #[serde(default)]
    pub connection: Option<String>,
    #[serde(default, rename = "with")]
    pub inputs: Option<Json>,
    /// Where the list is in the response (dot-separated); default: the
    /// response itself.
    #[serde(default)]
    pub items: Option<String>,
    /// Each item's value (dot-separated path); default: the item itself.
    #[serde(default)]
    pub value: Option<String>,
    /// Each item's label; default: its value.
    #[serde(default)]
    pub label: Option<String>,
    /// How long to keep an action's choices (`5m`, `1h`, `1d`…); default:
    /// look them up every time.
    #[serde(default)]
    pub cache: Option<String>,
}

/// Seconds in a cache duration: `<n>m`, `<n>h` or `<n>d`, from a minute to
/// [`MAX_CACHE_SECONDS`].
pub fn cache_seconds(text: &str) -> Option<i64> {
    let text = text.trim();
    let unit = match text.chars().last()? {
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return None,
    };
    let digits = &text[..text.len() - 1];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds = digits.parse::<i64>().ok()?.checked_mul(unit)?;
    (60..=MAX_CACHE_SECONDS)
        .contains(&seconds)
        .then_some(seconds)
}

/// Who a lookup is for and what's been answered so far: what a lookup's
/// inputs can read.
#[derive(Debug, Clone)]
pub struct LookupContext {
    /// The organization the form is filled in for.
    pub org_id: Uuid,
    /// The person filling it in (`user.id`, `user.email`, `user.name`).
    pub user: Option<LookupUser>,
    /// The answers so far, by field.
    pub answers: Json,
}

#[derive(Debug, Clone)]
pub struct LookupUser {
    pub id: Uuid,
    pub email: String,
    pub name: String,
}

fn expressions() -> &'static huxley_expr::Engine {
    static ENGINE: OnceLock<huxley_expr::Engine> = OnceLock::new();
    ENGINE.get_or_init(huxley_expr::Engine::new)
}

/// The names the strings in `value` read (`answers.dept`, `user.email`),
/// without the expression functions.
fn references_in(value: &Json, out: &mut BTreeSet<String>) -> Result<(), String> {
    match value {
        Json::String(text) => {
            let engine = expressions();
            for name in engine.references(text).map_err(|e| e.to_string())? {
                let root = name.split('.').next().unwrap_or_default();
                if !engine.is_global(root) {
                    out.insert(name);
                }
            }
        }
        Json::Array(items) => {
            for item in items {
                references_in(item, out)?;
            }
        }
        Json::Object(map) => {
            for item in map.values() {
                references_in(item, out)?;
            }
        }
        _ => {}
    }
    Ok(())
}

impl OptionsFrom {
    /// What the inputs read, as dotted names.
    fn references(&self) -> Result<BTreeSet<String>, String> {
        let mut out = BTreeSet::new();
        if let Some(inputs) = &self.inputs {
            references_in(inputs, &mut out)?;
        }
        Ok(out)
    }

    /// The fields whose answers the inputs read.
    pub fn answer_fields(&self) -> BTreeSet<String> {
        self.references()
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r.strip_prefix("answers."))
            .map(|r| r.split('.').next().unwrap_or_default().to_owned())
            .collect()
    }
}

/// One choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

fn hint<'a>(ui: &'a Json, field: &str) -> Option<&'a Map<String, Json>> {
    ui.get(field).and_then(Json::as_object)
}

pub(crate) fn show_if(ui: &Json, field: &str) -> Option<ShowIf> {
    serde_json::from_value(hint(ui, field)?.get("show_if")?.clone()).ok()
}

pub(crate) fn options_from(ui: &Json, field: &str) -> Option<OptionsFrom> {
    serde_json::from_value(hint(ui, field)?.get("options_from")?.clone()).ok()
}

/// What a form can show between its fields (`display` hints): text and
/// lines, with no answer.
const DISPLAYS: &[&str] = &["header", "divider", "callout"];
/// A callout's looks.
const TONES: &[&str] = &["info", "success", "warning", "danger"];
/// Most characters in a header's or callout's title or text.
const MAX_DISPLAY_TEXT: usize = 4000;

/// Checks a `show_if` rule on `name`: another field of the form.
fn check_show_if(fields: &Map<String, Json>, name: &str, raw: &Json) -> FormResult<()> {
    let at = format!("ui.{name}.show_if");
    let rule: ShowIf = serde_json::from_value(raw.clone()).map_err(|e| {
        invalid(
            &at,
            format!("{{ field, equals }} or {{ field, in: [...] }}: {e}"),
        )
    })?;
    if rule.field == *name || !fields.contains_key(&rule.field) {
        return Err(invalid(at, "show_if needs another field of this form"));
    }
    Ok(())
}

/// Checks a header, divider or callout (a UI hint with `display`, under a
/// name that isn't a field's).
fn check_display(
    fields: &Map<String, Json>,
    name: &str,
    hints: &Map<String, Json>,
) -> FormResult<()> {
    let at = |key: &str| format!("ui.{name}.{key}");
    let display = hints["display"].as_str().unwrap_or_default();
    if !DISPLAYS.contains(&display) {
        return Err(invalid(at("display"), "header, divider or callout"));
    }
    for key in ["title", "text"] {
        match hints.get(key) {
            None => {}
            Some(Json::String(s)) if s.chars().count() <= MAX_DISPLAY_TEXT => {}
            Some(_) => {
                return Err(invalid(
                    at(key),
                    format!("text of at most {MAX_DISPLAY_TEXT} characters"),
                ));
            }
        }
    }
    if let Some(tone) = hints.get("tone")
        && !tone.as_str().is_some_and(|t| TONES.contains(&t))
    {
        return Err(invalid(at("tone"), "info, success, warning or danger"));
    }
    if let Some(raw) = hints.get("show_if") {
        check_show_if(fields, name, raw)?;
    }
    Ok(())
}

/// Checks a field's `widget`: the kinds of control that change how it's
/// asked. Other widgets are left to the renderer.
fn check_widget(field: &Json, name: &str, hints: &Map<String, Json>) -> FormResult<()> {
    let at = format!("ui.{name}.widget");
    let kind = field["type"].as_str().unwrap_or_default();
    match hints.get("widget").and_then(Json::as_str) {
        Some("textarea" | "phone") if kind != "string" => {
            Err(invalid(at, "this widget needs a string field"))
        }
        Some("switch") if kind != "boolean" => Err(invalid(at, "a switch needs a boolean field")),
        Some("slider") => {
            if !matches!(kind, "number" | "integer") {
                return Err(invalid(at, "a slider needs a number or integer field"));
            }
            let (Some(min), Some(max)) = (field["minimum"].as_f64(), field["maximum"].as_f64())
            else {
                return Err(invalid(at, "a slider needs a minimum and a maximum"));
            };
            if min >= max {
                return Err(invalid(
                    at,
                    "a slider's minimum needs to be below its maximum",
                ));
            }
            if let Some(step) = hints.get("step")
                && !step.as_f64().is_some_and(|s| s > 0.0)
            {
                return Err(invalid(
                    format!("ui.{name}.step"),
                    "a step is a number more than 0",
                ));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Checks the hints against the schema's fields.
pub(crate) fn check(schema: &Json, ui: &Json) -> FormResult<()> {
    let empty = Map::new();
    let fields = schema["properties"].as_object().unwrap_or(&empty);
    let displays: Vec<(&String, &Map<String, Json>)> = ui
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| *name != "order" && !fields.contains_key(*name))
        .filter_map(|(name, v)| Some((name, v.as_object()?)))
        .filter(|(_, hints)| hints.contains_key("display"))
        .collect();
    if displays.len() > crate::MAX_FIELDS {
        return Err(invalid(
            "ui",
            format!(
                "at most {} headers, dividers and callouts",
                crate::MAX_FIELDS
            ),
        ));
    }
    for (name, hints) in displays {
        check_display(fields, name, hints)?;
    }
    for name in fields.keys() {
        let Some(hints) = hint(ui, name) else {
            continue;
        };
        check_widget(&fields[name], name, hints)?;
        if let Some(raw) = hints.get("show_if") {
            check_show_if(fields, name, raw)?;
        }
        if let Some(raw) = hints.get("options_from") {
            let at = format!("ui.{name}.options_from");
            let lookup: OptionsFrom = serde_json::from_value(raw.clone())
                .map_err(|e| invalid(&at, format!("{{ action, value, label, … }}: {e}")))?;
            check_lookup_inputs(fields, name, &lookup)?;
            match (&lookup.action, &lookup.dataset) {
                (Some(action), None) => {
                    if action
                        .split_once('/')
                        .is_none_or(|(i, a)| i.is_empty() || a.is_empty())
                    {
                        return Err(invalid(at, "action is <integration>/<action>"));
                    }
                }
                (None, Some(dataset)) => {
                    if dataset.trim().is_empty() || lookup.value.is_none() {
                        return Err(invalid(
                            at,
                            "a dataset's choices need its key and a value column",
                        ));
                    }
                }
                _ => return Err(invalid(at, "set action or dataset")),
            }
            let field = &fields[name];
            let string = field["type"] == "string"
                || (field["type"] == "array" && field["items"]["type"] == "string");
            if !string {
                return Err(invalid(
                    at,
                    "choices from an action need a string field (or a list of strings)",
                ));
            }
        }
    }
    check_cycles(fields, ui)
}

/// Checks a lookup's `with` (what its expressions read) and `cache`.
fn check_lookup_inputs(
    fields: &Map<String, Json>,
    name: &str,
    lookup: &OptionsFrom,
) -> FormResult<()> {
    let at = |key: &str| format!("ui.{name}.options_from.{key}");
    if let Some(cache) = &lookup.cache {
        if lookup.action.is_none() {
            return Err(invalid(at("cache"), "only an action's choices are cached"));
        }
        if cache_seconds(cache).is_none() {
            return Err(invalid(
                at("cache"),
                "a duration such as 5m, 1h or 1d (from a minute to a day)",
            ));
        }
    }
    if lookup.inputs.as_ref().is_some_and(|w| !w.is_object()) {
        return Err(invalid(at("with"), "the action's inputs, by name"));
    }
    let references = lookup
        .references()
        .map_err(|e| invalid(at("with"), format!("an expression doesn't compile: {e}")))?;
    for reference in references {
        let mut parts = reference.split('.');
        let root = parts.next().unwrap_or_default();
        let key = parts.next();
        let known = match root {
            "answers" => key.is_some_and(|k| k != name && fields.contains_key(k)),
            "user" => key.is_some_and(|k| USER_KEYS.contains(&k)),
            "org" => key.is_some_and(|k| ORG_KEYS.contains(&k)),
            _ => false,
        };
        if !known {
            return Err(invalid(
                at("with"),
                format!(
                    "{reference} isn't something a lookup can read: use answers.<another field>, \
                     user.id, user.email, user.name or org.id"
                ),
            ));
        }
    }
    Ok(())
}

/// `show_if` rules mustn't go round in a circle.
fn check_cycles(fields: &Map<String, Json>, ui: &Json) -> FormResult<()> {
    for start in fields.keys() {
        let mut seen = BTreeSet::new();
        let mut at = start.clone();
        while let Some(rule) = show_if(ui, &at) {
            if !seen.insert(at.clone()) || rule.field == *start {
                return Err(invalid(
                    format!("ui.{start}.show_if"),
                    "show_if rules go round in a circle",
                ));
            }
            at = rule.field;
        }
    }
    Ok(())
}

/// The answers to fields that are shown: a hidden field's answer is
/// dropped (also when what hides it is itself hidden). Returns them and
/// the hidden fields.
pub fn shown(form: &Form, answers: &Json) -> (Json, BTreeSet<String>) {
    let mut kept = answers.as_object().cloned().unwrap_or_default();
    let names: Vec<String> = form.schema["properties"]
        .as_object()
        .map(|p| p.keys().cloned().collect())
        .unwrap_or_default();
    let mut hidden = BTreeSet::new();
    // Hiding one field can hide another: repeat until nothing changes.
    loop {
        let mut changed = false;
        for name in &names {
            if hidden.contains(name) {
                continue;
            }
            if let Some(rule) = show_if(&form.ui, name)
                && (hidden.contains(&rule.field) || !rule.matches(kept.get(&rule.field)))
            {
                hidden.insert(name.clone());
                kept.remove(name);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    (Json::Object(kept), hidden)
}

/// The schema to check answers against: hidden fields aren't required.
pub(crate) fn schema_for(form: &Form, hidden: &BTreeSet<String>) -> Json {
    let mut schema = form.schema.clone();
    // `get_mut`, not indexing: indexing a missing key inserts `null`, and
    // `"required": null` isn't a valid schema.
    if let Some(required) = schema.get_mut("required").and_then(Json::as_array_mut) {
        required.retain(|r| r.as_str().is_none_or(|r| !hidden.contains(r)));
    }
    schema
}

fn at_path<'a>(value: &'a Json, path: Option<&str>) -> Option<&'a Json> {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return Some(value);
    };
    path.split('.').try_fold(value, |v, key| match v {
        Json::Array(items) => items.get(key.parse::<usize>().ok()?),
        _ => v.get(key),
    })
}

fn text(value: &Json) -> Option<String> {
    match value {
        Json::String(s) => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Turns an action's response into choices.
pub fn choices_of(lookup: &OptionsFrom, response: &Json) -> Result<Vec<Choice>, String> {
    let list = at_path(response, lookup.items.as_deref())
        .and_then(Json::as_array)
        .ok_or_else(|| match &lookup.items {
            Some(path) => format!("the response has no list at {path:?}"),
            None => "the response isn't a list (set items to where the list is)".into(),
        })?;
    let mut out = Vec::new();
    for item in list.iter().take(MAX_CHOICES) {
        let Some(value) = at_path(item, lookup.value.as_deref()).and_then(text) else {
            continue;
        };
        let label = lookup
            .label
            .as_deref()
            .and_then(|p| at_path(item, Some(p)))
            .and_then(text)
            .unwrap_or_else(|| value.clone());
        out.push(Choice { value, label });
    }
    Ok(out)
}

/// The action inputs for a lookup, with its expressions evaluated; `None`
/// while an answer they read is still empty.
pub fn resolve_inputs(lookup: &OptionsFrom, cx: &LookupContext) -> FormResult<Option<Json>> {
    let Some(inputs) = &lookup.inputs else {
        return Ok(Some(json!({})));
    };
    let empty = |v: Option<&Json>| match v {
        None | Some(Json::Null) => true,
        Some(Json::String(s)) => s.trim().is_empty(),
        Some(Json::Array(a)) => a.is_empty(),
        Some(_) => false,
    };
    if lookup
        .answer_fields()
        .iter()
        .any(|f| empty(cx.answers.get(f)))
    {
        return Ok(None);
    }
    let user = cx.user.as_ref().map_or(
        Json::Null,
        |u| json!({ "id": u.id, "email": u.email, "name": u.name }),
    );
    let scope = huxley_expr::Scope::new()
        .with("answers", &cx.answers)
        .with("user", &user)
        .with("org", &json!({ "id": cx.org_id }));
    let evaluated = expressions()
        .eval(inputs, &scope)
        .map_err(|e| FormError::Lookup(format!("the action's inputs: {e}")))?;
    Ok(Some(evaluated.value))
}

/// A cached lookup's key: the field, its whole hint, the inputs as
/// resolved, and the person when the inputs read `user`.
fn cache_key(
    form: &Form,
    name: &str,
    lookup: &OptionsFrom,
    inputs: &Json,
    user: Option<Uuid>,
) -> Vec<u8> {
    let per_user = lookup
        .references()
        .unwrap_or_default()
        .iter()
        .any(|r| r.starts_with("user."));
    let hint = hint(&form.ui, name)
        .and_then(|h| h.get("options_from"))
        .cloned()
        .unwrap_or(Json::Null);
    // serde_json keeps object keys sorted, so equal hints serialize alike.
    let material = json!({
        "field": name,
        "hint": hint,
        "inputs": inputs,
        "user": if per_user { user } else { None },
    });
    ring::digest::digest(&ring::digest::SHA256, material.to_string().as_bytes())
        .as_ref()
        .to_vec()
}

async fn cached(
    db: &PgPool,
    scope: &OrgScope,
    form_id: Uuid,
    org_id: Uuid,
    key: &[u8],
) -> FormResult<Option<Vec<Choice>>> {
    let mut tx = begin_scoped(db, scope).await.map_err(crate::db)?;
    let found: Option<Json> = sqlx::query_scalar(
        "SELECT choices FROM form_option_cache \
          WHERE form_id = $1 AND org_id = $2 AND key = $3 AND expires_at > now()",
    )
    .bind(form_id)
    .bind(org_id)
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(found.and_then(|c| serde_json::from_value(c).ok()))
}

async fn keep(
    db: &PgPool,
    scope: &OrgScope,
    form_id: Uuid,
    org_id: Uuid,
    key: &[u8],
    choices: &[Choice],
    seconds: i64,
) -> FormResult<()> {
    let mut tx = begin_scoped(db, scope).await.map_err(crate::db)?;
    sqlx::query(
        "INSERT INTO form_option_cache (form_id, org_id, key, choices, expires_at) \
         VALUES ($1, $2, $3, $4, now() + $5 * interval '1 second') \
         ON CONFLICT (form_id, org_id, key) DO UPDATE \
            SET choices = EXCLUDED.choices, created_at = now(), expires_at = EXCLUDED.expires_at",
    )
    .bind(form_id)
    .bind(org_id)
    .bind(key)
    .bind(json!(choices))
    .bind(seconds)
    .execute(&mut *tx)
    .await?;
    // Old choices of this form here (e.g. from settings since changed).
    sqlx::query(
        "DELETE FROM form_option_cache WHERE form_id = $1 AND org_id = $2 AND expires_at <= now()",
    )
    .bind(form_id)
    .bind(org_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Where cached choices are kept: the database, read and written in the
/// caller's organization scope.
#[derive(Debug, Clone, Copy)]
pub struct OptionCache<'a> {
    pub db: &'a PgPool,
    pub scope: &'a OrgScope,
    /// Look the choices up again even if some are cached (and keep the new
    /// ones).
    pub refresh: bool,
}

/// The choices of field `name`, looked up for `cx.org_id`: from the cache
/// when the field keeps them and they haven't expired.
pub async fn options(
    engine: &Engine,
    cache: OptionCache<'_>,
    form: &Form,
    name: &str,
    cx: &LookupContext,
) -> FormResult<Vec<Choice>> {
    let Some(lookup) = options_from(&form.ui, name) else {
        return Err(FormError::NotFound);
    };
    let org_id = cx.org_id;
    if let Some(dataset) = &lookup.dataset {
        let input = json!({ "dataset": dataset, "filters": lookup.filters, "limit": MAX_CHOICES });
        let rows = match engine.lookup_dataset(org_id, &input).await {
            Ok(found) => found,
            Err(failure) => {
                let message = failure["message"]
                    .as_str()
                    .unwrap_or("the dataset couldn't be read");
                return Err(FormError::Lookup(message.to_owned()));
            }
        };
        let lookup = OptionsFrom {
            items: Some("rows".into()),
            ..lookup
        };
        return choices_of(&lookup, &rows).map_err(FormError::Lookup);
    }
    // Not until the answers the inputs read are given.
    let Some(inputs) = resolve_inputs(&lookup, cx)? else {
        return Ok(Vec::new());
    };
    let ttl = lookup.cache.as_deref().and_then(cache_seconds);
    let key = ttl.map(|_| cache_key(form, name, &lookup, &inputs, cx.user.as_ref().map(|u| u.id)));
    if let Some(key) = &key
        && !cache.refresh
        && let Some(choices) = cached(cache.db, cache.scope, form.id, org_id, key).await?
    {
        return Ok(choices);
    }
    let input = json!({
        "action": lookup.action,
        "connection": lookup.connection,
        "inputs": inputs,
    });
    let response = match engine.lookup_action(org_id, &input).await? {
        Ok(body) => body,
        Err(failure) => {
            let message = failure["message"].as_str().unwrap_or("the lookup failed");
            return Err(FormError::Lookup(message.to_owned()));
        }
    };
    let choices = choices_of(&lookup, &response).map_err(FormError::Lookup)?;
    if let (Some(key), Some(seconds)) = (&key, ttl) {
        keep(
            cache.db,
            cache.scope,
            form.id,
            org_id,
            key,
            &choices,
            seconds,
        )
        .await?;
    }
    Ok(choices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(schema: Json, ui: Json) -> Form {
        Form {
            id: Uuid::nil(),
            org_id: Uuid::nil(),
            key: "f".into(),
            name: "F".into(),
            description: None,
            schema,
            ui,
            current_version: Some(1),
            revision: 1,
            draft_changed: false,
            draft_schema: Json::Null,
            draft_ui: Json::Null,
            action_for: None,
            portal: false,
            portal_category: None,
            archived: false,
            folder_id: None,
            project_id: None,
            system: false,
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            updated_at: time::OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn hidden_fields_and_their_dependents_are_dropped() {
        let f = form(
            json!({ "type": "object", "required": ["kind", "laptop", "model"], "properties": {
                "kind": { "type": "string" }, "laptop": { "type": "boolean" },
                "model": { "type": "string" }, "extras": { "type": "array", "items": { "type": "string" } },
                "dock": { "type": "string" } } }),
            json!({
                "laptop": { "show_if": { "field": "kind", "equals": "starter" } },
                "model": { "show_if": { "field": "laptop", "equals": true } },
                "dock": { "show_if": { "field": "extras", "in": ["dock", "stand"] } }
            }),
        );
        let answers = json!({ "kind": "leaver", "laptop": true, "model": "X1", "extras": ["dock"], "dock": "TB4" });
        let (kept, hidden) = shown(&f, &answers);
        assert_eq!(
            kept,
            json!({ "kind": "leaver", "extras": ["dock"], "dock": "TB4" })
        );
        assert_eq!(hidden, ["laptop", "model"].map(String::from).into());
        assert_eq!(schema_for(&f, &hidden)["required"], json!(["kind"]));
        let (kept, _) = shown(
            &f,
            &json!({ "kind": "starter", "laptop": true, "model": "X1" }),
        );
        assert_eq!(kept["model"], "X1");
    }

    #[test]
    fn hints_are_checked() {
        let schema = json!({ "type": "object", "properties": {
            "a": { "type": "string" }, "b": { "type": "string" }, "n": { "type": "integer" } } });
        let ok = json!({ "b": { "show_if": { "field": "a", "in": ["x"] },
                                "options_from": { "action": "graph/users", "value": "id" } } });
        assert!(check(&schema, &ok).is_ok());
        for bad in [
            json!({ "b": { "show_if": { "field": "nope", "equals": 1 } } }),
            json!({ "b": { "show_if": { "field": "b", "equals": 1 } } }),
            json!({ "a": { "show_if": { "field": "b" } }, "b": { "show_if": { "field": "a" } } }),
            json!({ "b": { "show_if": { "fld": "a" } } }),
            json!({ "b": { "options_from": { "action": "noslash" } } }),
            json!({ "n": { "options_from": { "action": "g/a" } } }),
        ] {
            assert!(check(&schema, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn displays_and_widgets_are_checked() {
        let schema = json!({ "type": "object", "properties": {
            "a": { "type": "string" }, "on": { "type": "boolean" },
            "n": { "type": "integer", "minimum": 0, "maximum": 10 },
            "x": { "type": "number" } } });
        let ok = json!({
            "order": ["intro", "a", "line", "note", "on", "n"],
            "intro": { "display": "header", "title": "About you", "text": "A few questions." },
            "line": { "display": "divider" },
            "note": { "display": "callout", "tone": "warning", "text": "Careful.",
                      "show_if": { "field": "on", "equals": true } },
            "a": { "widget": "phone" }, "on": { "widget": "switch" },
            "n": { "widget": "slider", "step": 2 }
        });
        assert!(check(&schema, &ok).is_ok());
        for bad in [
            json!({ "intro": { "display": "banner" } }),
            json!({ "note": { "display": "callout", "tone": "loud" } }),
            json!({ "note": { "display": "callout", "text": 5 } }),
            json!({ "note": { "display": "callout", "show_if": { "field": "nope" } } }),
            json!({ "a": { "widget": "switch" } }),
            json!({ "on": { "widget": "phone" } }),
            json!({ "x": { "widget": "slider" } }),
            json!({ "a": { "widget": "slider" } }),
            json!({ "n": { "widget": "slider", "step": 0 } }),
        ] {
            assert!(check(&schema, &bad).is_err(), "{bad}");
        }
        let backwards = json!({ "type": "object", "properties": {
            "n": { "type": "number", "minimum": 5, "maximum": 1 } } });
        assert!(check(&backwards, &json!({ "n": { "widget": "slider" } })).is_err());
    }

    #[test]
    fn cache_durations_are_minutes_to_a_day() {
        assert_eq!(cache_seconds("5m"), Some(300));
        assert_eq!(cache_seconds("1h"), Some(3600));
        assert_eq!(cache_seconds("1d"), Some(86_400));
        assert_eq!(cache_seconds("24h"), Some(86_400));
        for bad in ["", "m", "0m", "2d", "5", "5s", "-5m", "1.5h", "five m"] {
            assert_eq!(cache_seconds(bad), None, "{bad}");
        }
    }

    #[test]
    fn lookup_inputs_and_cache_are_checked() {
        let schema = json!({ "type": "object", "properties": {
            "dept": { "type": "string" }, "who": { "type": "string" } } });
        let ok = json!({ "who": { "options_from": {
            "action": "dir/listUsers", "cache": "1h",
            "with": { "dept": "{{ answers.dept }}", "owner": "{{ user.email }}",
                      "tenant": "org-{{ org.id }}", "top": 5, "tag": "{{ 'x' | upper }}" } } } });
        assert!(check(&schema, &ok).is_ok(), "{:?}", check(&schema, &ok));
        for bad in [
            json!({ "who": { "options_from": { "action": "d/a", "cache": "2d" } } }),
            json!({ "who": { "options_from": { "action": "d/a", "cache": 300 } } }),
            json!({ "who": { "options_from": { "dataset": "d", "value": "id", "cache": "1h" } } }),
            json!({ "who": { "options_from": { "action": "d/a", "with": ["x"] } } }),
            json!({ "who": { "options_from": { "action": "d/a", "with": { "a": "{{ answers.who }}" } } } }),
            json!({ "who": { "options_from": { "action": "d/a", "with": { "a": "{{ answers.nope }}" } } } }),
            json!({ "who": { "options_from": { "action": "d/a", "with": { "a": "{{ secrets.key }}" } } } }),
            json!({ "who": { "options_from": { "action": "d/a", "with": { "a": "{{ user.password }}" } } } }),
            json!({ "who": { "options_from": { "action": "d/a", "with": { "a": "{{ answers }}" } } } }),
            json!({ "who": { "options_from": { "action": "d/a", "with": { "a": "{{ oops(" } } } }),
        ] {
            assert!(check(&schema, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn lookup_inputs_are_resolved_once_answered() {
        let lookup: OptionsFrom = serde_json::from_value(json!({
            "action": "dir/listUsers",
            "with": { "dept": "{{ answers.dept }}", "by": "{{ user.email }}",
                      "org": "{{ org.id }}", "top": 5, "label": "Dept {{ answers.dept }}" } }))
        .unwrap();
        assert_eq!(lookup.answer_fields(), BTreeSet::from(["dept".to_owned()]));
        let org = Uuid::from_u128(7);
        let mut cx = LookupContext {
            org_id: org,
            user: Some(LookupUser {
                id: Uuid::from_u128(1),
                email: "ada@example.com".into(),
                name: "Ada".into(),
            }),
            answers: json!({}),
        };
        assert_eq!(
            resolve_inputs(&lookup, &cx).unwrap(),
            None,
            "not answered yet"
        );
        cx.answers = json!({ "dept": " " });
        assert_eq!(resolve_inputs(&lookup, &cx).unwrap(), None, "blank");
        cx.answers = json!({ "dept": "Sales" });
        assert_eq!(
            resolve_inputs(&lookup, &cx).unwrap(),
            Some(
                json!({ "dept": "Sales", "by": "ada@example.com", "org": org.to_string(),
                         "top": 5, "label": "Dept Sales" })
            )
        );
        let plain: OptionsFrom = serde_json::from_value(json!({ "action": "d/a" })).unwrap();
        assert_eq!(resolve_inputs(&plain, &cx).unwrap(), Some(json!({})));
    }

    #[test]
    fn cache_keys_follow_settings_inputs_and_user_reads() {
        let ui = |with: Json| json!({ "who": { "options_from": { "action": "d/a", "cache": "1h", "with": with } } });
        let schema = json!({ "type": "object", "properties": { "who": { "type": "string" } } });
        let plain = form(schema.clone(), ui(json!({ "top": 5 })));
        let lookup = options_from(&plain.ui, "who").unwrap();
        let (ada, bob) = (Some(Uuid::from_u128(1)), Some(Uuid::from_u128(2)));
        let inputs = json!({ "top": 5 });
        let key = cache_key(&plain, "who", &lookup, &inputs, ada);
        assert_eq!(key.len(), 32);
        assert_eq!(
            key,
            cache_key(&plain, "who", &lookup, &inputs, bob),
            "shared when not per person"
        );
        assert_ne!(
            key,
            cache_key(&plain, "who", &lookup, &json!({ "top": 6 }), ada)
        );
        let changed = form(schema.clone(), ui(json!({ "top": 5, "x": 1 })));
        assert_ne!(
            key,
            cache_key(&changed, "who", &lookup, &inputs, ada),
            "settings changed"
        );
        let personal = form(schema, ui(json!({ "me": "{{ user.id }}" })));
        let lookup = options_from(&personal.ui, "who").unwrap();
        assert_ne!(
            cache_key(&personal, "who", &lookup, &inputs, ada),
            cache_key(&personal, "who", &lookup, &inputs, bob),
            "per person when the inputs read user"
        );
    }

    #[test]
    fn responses_become_choices() {
        let lookup: OptionsFrom = serde_json::from_value(json!({
            "action": "g/u", "items": "value", "value": "id", "label": "name.display" }))
        .unwrap();
        let response = json!({ "value": [
            { "id": "1", "name": { "display": "Ada" } },
            { "id": 2 },
            { "name": "no id" } ] });
        assert_eq!(
            choices_of(&lookup, &response).unwrap(),
            vec![
                Choice {
                    value: "1".into(),
                    label: "Ada".into()
                },
                Choice {
                    value: "2".into(),
                    label: "2".into()
                }
            ]
        );
        let plain: OptionsFrom = serde_json::from_value(json!({ "action": "g/u" })).unwrap();
        assert_eq!(choices_of(&plain, &json!(["a"])).unwrap()[0].value, "a");
        assert!(choices_of(&plain, &json!({ "value": [] })).is_err());
    }
}
