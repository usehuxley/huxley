//! `lookup(dataset, column=value, …)`: one row of a dataset, and
//! `snippet(key)`: a snippet's text, in a workflow run (design doc §9).
//!
//! Expressions are evaluated synchronously and replayed every time a run
//! resumes, so a lookup can't query the database as it's evaluated: a row
//! that changed between replays would send the run down a different path.
//! Instead each run **records** every lookup's answer the first time it asks,
//! and replays use the recorded answer:
//!
//! - An answer in [`Lookups`] is returned (the row, or `none`).
//! - An unknown one is noted as missing and evaluation stops. The engine
//!   fetches the missing ones, records them, and evaluates again; a step
//!   waiting on a lookup isn't a failure.
//!
//! Outside runs (form previews, checks) `lookup` and `snippet` are globals
//! that explain they aren't available there.
//!
//! `snippet(key)` returns the snippet's text as it is (a `json` snippet's
//! parsed value). With `render=true`, or any other keyword arguments, the
//! text is rendered as a template first: it sees everything the expression
//! calling it sees, plus those arguments (`snippet('greeting', render=true,
//! name='Ada')`).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use minijinja::value::Kwargs;
use minijinja::{Error, ErrorKind, State, Value};
use serde_json::{Value as Json, json};

/// Most distinct lookups one evaluation round may ask for.
pub const MAX_MISSING: usize = 50;

/// Snippets rendered inside snippets, at most this deep.
const MAX_SNIPPET_DEPTH: usize = 8;

/// What a lookup asks for: a dataset row, or a snippet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupRequest {
    Row {
        dataset: String,
        /// Column values the row must equal.
        filters: BTreeMap<String, Json>,
    },
    /// A snippet, by key. Its answer is `{ key, version, format, content }`.
    Snippet { key: String },
}

impl LookupRequest {
    /// A stable key for the request (filters are sorted by column).
    pub fn key(&self) -> String {
        match self {
            Self::Row { dataset, filters } => {
                json!({ "dataset": dataset, "filters": filters }).to_string()
            }
            Self::Snippet { key } => json!({ "snippet": key }).to_string(),
        }
    }
}

/// A recorded answer: the matching row (`None` for no match), or why the
/// lookup failed (an unknown dataset, say).
pub type LookupAnswer = Result<Option<Json>, String>;

/// A run's recorded lookup answers, and the ones it still needs.
#[derive(Debug, Default)]
pub struct Lookups {
    known: BTreeMap<String, LookupAnswer>,
    missing: Mutex<BTreeMap<String, LookupRequest>>,
    /// Snippets being rendered right now (inside one another).
    depth: AtomicUsize,
}

impl Lookups {
    pub fn new(known: BTreeMap<String, LookupAnswer>) -> Self {
        Self {
            known,
            missing: Mutex::default(),
            depth: AtomicUsize::new(0),
        }
    }

    /// How many lookups are waiting for an answer.
    pub fn missing_count(&self) -> usize {
        self.missing().len()
    }

    /// The lookups waiting for an answer.
    pub fn take_missing(&self) -> Vec<LookupRequest> {
        std::mem::take(&mut *self.missing()).into_values().collect()
    }

    fn missing(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, LookupRequest>> {
        self.missing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The recorded answer to `request`, or notes it as missing (and stops
    /// evaluation).
    fn answer(&self, request: LookupRequest) -> Result<Result<Option<&Json>, &str>, Error> {
        let key = request.key();
        match self.known.get(&key) {
            Some(Ok(found)) => Ok(Ok(found.as_ref())),
            Some(Err(why)) => Ok(Err(why.as_str())),
            None => {
                let mut missing = self.missing();
                if missing.len() >= MAX_MISSING && !missing.contains_key(&key) {
                    return Err(invalid(format!(
                        "more than {MAX_MISSING} different lookups at once"
                    )));
                }
                missing.insert(key, request);
                Err(Error::new(
                    ErrorKind::InvalidOperation,
                    "waiting for a lookup",
                ))
            }
        }
    }

    pub(crate) fn call(&self, dataset: &str, kwargs: &Kwargs) -> Result<Value, Error> {
        match self.answer(request(dataset, kwargs)?)? {
            Ok(Some(row)) => Ok(Value::from(minijinja::value::Serde(row))),
            Ok(None) => Ok(Value::from(())),
            Err(why) => Err(invalid(format!("lookup({dataset:?}): {why}"))),
        }
    }

    pub(crate) fn snippet(
        &self,
        state: &State,
        key: &str,
        kwargs: &Kwargs,
    ) -> Result<Value, Error> {
        if key.trim().is_empty() {
            return Err(invalid("snippet() needs a snippet key".into()));
        }
        let render = kwargs.get::<Option<bool>>("render")?;
        let extra: Vec<&str> = kwargs.args().filter(|name| *name != "render").collect();
        let found = match self.answer(LookupRequest::Snippet {
            key: key.to_owned(),
        })? {
            Ok(Some(found)) => found,
            Ok(None) => return Err(invalid(format!("there's no snippet {key:?}"))),
            Err(why) => return Err(invalid(format!("snippet({key:?}): {why}"))),
        };
        let content = found["content"].as_str().unwrap_or_default();
        let text = if render.unwrap_or(!extra.is_empty()) {
            if self.depth.fetch_add(1, Ordering::SeqCst) >= MAX_SNIPPET_DEPTH {
                self.depth.fetch_sub(1, Ordering::SeqCst);
                return Err(invalid(format!(
                    "snippet({key:?}): snippets render inside each other more than {MAX_SNIPPET_DEPTH} deep"
                )));
            }
            let mut names = BTreeMap::new();
            for name in state.known_variables() {
                if let Some(value) = state.lookup(&name) {
                    names.insert(name.into_owned(), value);
                }
            }
            for name in &extra {
                names.insert((*name).to_owned(), kwargs.get::<Value>(name)?);
            }
            let rendered = state.env().render_str(content, Value::from(names));
            self.depth.fetch_sub(1, Ordering::SeqCst);
            rendered.map_err(|e| invalid(format!("snippet({key:?}): {e}")))?
        } else {
            content.to_owned()
        };
        if found["format"] == "json" {
            let value: Json = serde_json::from_str(&text)
                .map_err(|e| invalid(format!("snippet({key:?}) isn't valid JSON: {e}")))?;
            return Ok(Value::from(minijinja::value::Serde(value)));
        }
        Ok(Value::from(text))
    }
}

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidOperation, message)
}

fn request(dataset: &str, kwargs: &Kwargs) -> Result<LookupRequest, Error> {
    if dataset.trim().is_empty() {
        return Err(invalid("lookup() needs a dataset key".into()));
    }
    let mut filters = BTreeMap::new();
    for column in kwargs.args() {
        let value: Value = kwargs.get(column)?;
        let value = serde_json::to_value(&value)
            .map_err(|e| invalid(format!("lookup(): {column}: {e}")))?;
        if value.is_object() || value.is_array() {
            return Err(invalid(format!(
                "lookup(): {column} must be a text, number, boolean or none"
            )));
        }
        filters.insert(column.to_owned(), value);
    }
    if filters.is_empty() {
        return Err(invalid(
            "lookup() needs at least one column to match, e.g. lookup('users', upn=inputs.email)"
                .into(),
        ));
    }
    Ok(LookupRequest::Row {
        dataset: dataset.to_owned(),
        filters,
    })
}

/// The `snippet` global used where there's no run to record snippets in.
pub(crate) fn snippet_unavailable(_key: Value, _kwargs: Kwargs) -> Result<Value, Error> {
    Err(invalid(
        "snippet() is available only while a workflow runs".into(),
    ))
}

/// The global used where there's no run to record lookups in.
pub(crate) fn unavailable(_dataset: Value, _kwargs: Kwargs) -> Result<Value, Error> {
    Err(invalid(
        "lookup() is available only while a workflow runs".into(),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Engine, Scope};

    fn request(dataset: &str, filters: Json) -> LookupRequest {
        LookupRequest::Row {
            dataset: dataset.into(),
            filters: serde_json::from_value(filters).unwrap(),
        }
    }

    #[test]
    fn answers_come_from_the_recorded_lookups() {
        let engine = Engine::new();
        let ada = request("users", json!({ "upn": "ada@x.test" }));
        let nobody = request("users", json!({ "upn": "nobody@x.test", "seats": 2 }));
        let broken = request("nope", json!({ "id": 1 }));
        let lookups = Arc::new(Lookups::new(BTreeMap::from([
            (
                ada.key(),
                Ok(Some(json!({ "upn": "ada@x.test", "name": "Ada" }))),
            ),
            (nobody.key(), Ok(None)),
            (broken.key(), Err("there's no dataset \"nope\"".into())),
        ])));
        let scope = Scope::new()
            .with("inputs", &json!({ "email": "ada@x.test" }))
            .with_lookups(lookups.clone());

        let name = engine
            .eval_str("{{ lookup('users', upn=inputs.email).name }}", &scope)
            .unwrap();
        assert_eq!(name.value, json!("Ada"));
        assert!(!name.tainted);
        // Keyword order doesn't matter; no match is none.
        let none = engine
            .eval_str(
                "{{ lookup('users', seats=2, upn='nobody@x.test') is none }}",
                &scope,
            )
            .unwrap();
        assert_eq!(none.value, json!(true));
        let failed = engine
            .eval_str("{{ lookup('nope', id=1) }}", &scope)
            .unwrap_err();
        assert!(failed.to_string().contains("no dataset"), "{failed}");
        assert_eq!(lookups.missing_count(), 0);
    }

    #[test]
    fn an_unknown_lookup_is_noted_and_stops_evaluation() {
        let engine = Engine::new();
        let lookups = Arc::new(Lookups::default());
        let scope = Scope::new().with_lookups(lookups.clone());
        assert!(
            engine
                .eval_condition(
                    "{{ lookup('users', upn='a') and lookup('users', upn='b') }}",
                    &scope
                )
                .is_err()
        );
        // Evaluation stopped at the first one.
        assert_eq!(
            lookups.take_missing(),
            vec![request("users", json!({ "upn": "a" }))]
        );
        assert_eq!(lookups.missing_count(), 0);
    }

    #[test]
    fn arguments_are_checked() {
        let engine = Engine::new();
        let lookups = Arc::new(Lookups::default());
        let scope = Scope::new().with_lookups(lookups.clone());
        for (text, why) in [
            ("{{ lookup('users') }}", "at least one column"),
            ("{{ lookup('', upn='a') }}", "dataset key"),
            ("{{ lookup('users', upn=[1]) }}", "must be a text"),
        ] {
            let e = engine.eval_str(text, &scope).unwrap_err();
            assert!(e.to_string().contains(why), "{text}: {e}");
        }
        assert_eq!(lookups.missing_count(), 0);
    }

    fn snippets(found: &[(&str, &str, &str)]) -> Arc<Lookups> {
        Arc::new(Lookups::new(
            found
                .iter()
                .map(|(key, format, content)| {
                    (
                        LookupRequest::Snippet { key: (*key).into() }.key(),
                        Ok(Some(json!({ "key": key, "version": 1, "format": format,
                                        "content": content }))),
                    )
                })
                .collect(),
        ))
    }

    #[test]
    fn snippets_come_raw_parsed_or_rendered() {
        let engine = Engine::new();
        let lookups = snippets(&[
            ("sig", "html", "<p>Thanks, {{ inputs.name }}</p>"),
            ("defaults", "json", r#"{"seats": 5, "tags": ["new"]}"#),
            (
                "payload",
                "json",
                r#"{"user": "{{ inputs.name }}", "n": {{ n }}}"#,
            ),
            (
                "prompt",
                "prompt",
                "Summarize for {{ who }}: {{ snippet('sig', render=true) }}",
            ),
            ("loop", "text", "{{ snippet('loop', render=true) }}"),
        ]);
        let scope = Scope::new()
            .with("inputs", &json!({ "name": "Ada" }))
            .with_lookups(lookups.clone());
        let eval = |text: &str| engine.eval_str(text, &scope).map(|e| e.value);

        assert_eq!(
            eval("{{ snippet('sig') }}").unwrap(),
            json!("<p>Thanks, {{ inputs.name }}</p>")
        );
        assert_eq!(
            eval("{{ snippet('sig', render=true) }}").unwrap(),
            json!("<p>Thanks, Ada</p>")
        );
        assert_eq!(eval("{{ snippet('defaults').seats }}").unwrap(), json!(5));
        assert_eq!(
            eval("{{ snippet('payload', n=3) }}").unwrap(),
            json!({ "user": "Ada", "n": 3 })
        );
        // Keyword arguments render it, and snippets render snippets.
        assert_eq!(
            eval("{{ snippet('prompt', who='the CEO') }}").unwrap(),
            json!("Summarize for the CEO: <p>Thanks, Ada</p>")
        );
        let deep = eval("{{ snippet('loop', render=true) }}").unwrap_err();
        assert!(deep.to_string().contains("more than 8 deep"), "{deep}");
        // Still usable after the failure.
        assert_eq!(
            eval("{{ snippet('defaults').tags[0] }}").unwrap(),
            json!("new")
        );
        assert_eq!(lookups.missing_count(), 0);

        // A secret read inside a rendered snippet taints the result.
        let lookups = snippets(&[("auth", "text", "Bearer {{ secrets.token }}")]);
        let scope = Scope::new()
            .with_secrets(BTreeMap::from([("token".to_owned(), "s3cret".to_owned())]))
            .with_lookups(lookups);
        let raw = engine.eval_str("{{ snippet('auth') }}", &scope).unwrap();
        assert!(!raw.tainted);
        let rendered = engine
            .eval_str("{{ snippet('auth', render=true) }}", &scope)
            .unwrap();
        assert_eq!(rendered.value, json!("Bearer s3cret"));
        assert!(rendered.tainted);
    }

    #[test]
    fn unknown_snippets_are_noted_or_explained() {
        let engine = Engine::new();
        let lookups = Arc::new(Lookups::new(BTreeMap::from([(
            LookupRequest::Snippet { key: "gone".into() }.key(),
            Err("there's no snippet \"gone\"".into()),
        )])));
        let scope = Scope::new().with_lookups(lookups.clone());
        let e = engine
            .eval_str("{{ snippet('gone') }}", &scope)
            .unwrap_err();
        assert!(e.to_string().contains("no snippet"), "{e}");
        assert!(engine.eval_str("{{ snippet('new') }}", &scope).is_err());
        assert_eq!(
            lookups.take_missing(),
            vec![LookupRequest::Snippet { key: "new".into() }]
        );
        let e = engine
            .eval_str("{{ snippet('x') }}", &Scope::new())
            .unwrap_err();
        assert!(e.to_string().contains("only while a workflow runs"), "{e}");
        assert!(engine.is_global("snippet"));
    }

    #[test]
    fn outside_a_run_it_says_so() {
        let engine = Engine::new();
        assert!(engine.is_global("lookup"));
        let e = engine
            .eval_str("{{ lookup('users', upn='a') }}", &Scope::new())
            .unwrap_err();
        assert!(e.to_string().contains("only while a workflow runs"), "{e}");
    }
}
