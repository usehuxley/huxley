//! Checks that serde can't express: identifiers, uniqueness, durations,
//! ranges, unreachable steps. Expressions are checked by the expression
//! engine, which adds its own diagnostics.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use crate::duration;
use crate::model::{Join, RetryPolicy, Step, Trigger, Workflow};

/// The `apiVersion` this crate reads.
pub const API_VERSION: &str = "usehuxley.io/v1";

const MAX_FOREACH_CONCURRENCY: u32 = 50;
const MAX_ATTEMPTS: u32 = 20;
const MAX_STEPS: usize = 500;
const MAX_SYNC_WEBHOOK_SECS: u64 = 300;

/// A problem with a workflow, and where it is (`spec.steps[2].then[0].id`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

#[derive(Default)]
struct Checker {
    diagnostics: Vec<Diagnostic>,
    step_ids: HashSet<String>,
    steps: usize,
}

impl Checker {
    fn error(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            path: path.into(),
            message: message.into(),
        });
    }

    fn duration(&mut self, path: &str, value: Option<&str>) {
        if let Some(text) = value
            && duration::parse(text).is_none()
        {
            self.error(
                path,
                format!("{text:?} is not a duration (e.g. 30s, 5m, 1h30m; at most a year)"),
            );
        }
    }
}

/// Whether `key` is a valid workflow key: lowercase letters, digits and
/// single hyphens, starting with a letter, at most 64 characters.
pub fn is_valid_key(key: &str) -> bool {
    (1..=64).contains(&key.len())
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && !key.ends_with('-')
        && !key.contains("--")
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `id` is a valid step id: lowercase letters, digits and
/// underscores, starting with a letter, at most 64 characters. Usable
/// unquoted in expressions (`steps.<id>.output`).
pub fn is_valid_step_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Every structural problem with `workflow`; empty when it's valid.
pub fn validate(workflow: &Workflow) -> Vec<Diagnostic> {
    let mut c = Checker::default();
    if workflow.api_version != API_VERSION {
        c.error(
            "apiVersion",
            format!("must be {API_VERSION:?}, not {:?}", workflow.api_version),
        );
    }
    let meta = &workflow.metadata;
    if !is_valid_key(&meta.key) {
        c.error(
            "metadata.key",
            "use lowercase letters, digits and hyphens, starting with a letter (at most 64)",
        );
    }
    if meta.name.trim().is_empty() {
        c.error("metadata.name", "is required");
    }

    let spec = &workflow.spec;
    if let Some(inputs) = &spec.inputs
        && inputs.get("type").and_then(Value::as_str) != Some("object")
    {
        c.error(
            "spec.inputs",
            "must be a JSON Schema with \"type\": \"object\"",
        );
    }
    triggers(&mut c, &spec.triggers);
    if spec.steps.is_empty() {
        c.error("spec.steps", "a workflow needs at least one step");
    }
    for (key, steps) in spec.blocks() {
        let path = format!("spec.{key}");
        block(&mut c, &path, steps);
        // A `return` sets the run's outputs: past the steps (and `on_error`,
        // where it just ends the block) there is nothing left to set.
        if matches!(key, "on_success" | "on_cancel" | "finally") {
            no_return(&mut c, &path, steps);
        }
    }
    if c.steps > MAX_STEPS {
        c.error(
            "spec.steps",
            format!("at most {MAX_STEPS} steps in a workflow ({} here)", c.steps),
        );
    }
    if let Some(settings) = &spec.settings {
        c.duration("spec.settings.timeout", settings.timeout.as_deref());
        if settings.concurrency == Some(0) {
            c.error("spec.settings.concurrency", "must be at least 1");
        }
    }
    c.diagnostics
}

fn triggers(c: &mut Checker, triggers: &[Trigger]) {
    let mut ids = HashSet::new();
    for (i, trigger) in triggers.iter().enumerate() {
        let path = format!("spec.triggers[{i}]");
        // Default id: the type, so one trigger of each type needs no id.
        let id = trigger.id().unwrap_or(trigger.type_name());
        if !is_valid_step_id(id) {
            c.error(
                format!("{path}.id"),
                "use lowercase letters, digits and underscores",
            );
        } else if !ids.insert(id.to_owned()) {
            c.error(
                format!("{path}.id"),
                format!("another trigger is already {id:?}: give each its own id"),
            );
        }
        match trigger {
            Trigger::Schedule(s) => {
                match (&s.cron, &s.interval) {
                    (Some(cron), None) => {
                        if let Err(e) = crate::cron::Cron::parse(cron) {
                            c.error(format!("{path}.cron"), e);
                        }
                    }
                    (None, Some(_)) => {
                        c.duration(&format!("{path}.interval"), s.interval.as_deref());
                    }
                    _ => c.error(&path, "set exactly one of cron or interval"),
                }
                if s.interval.is_some() && s.timezone.is_some() {
                    c.error(format!("{path}.timezone"), "only applies to cron schedules");
                } else if let Some(tz) = &s.timezone
                    && crate::cron::time_zone(tz).is_none()
                {
                    c.error(
                        format!("{path}.timezone"),
                        format!(
                            "{tz:?} isn't a time zone (use an IANA name such as Europe/London)"
                        ),
                    );
                }
            }
            Trigger::Webhook(w) => {
                let timeout = format!("{path}.timeout");
                c.duration(&timeout, w.timeout.as_deref());
                if w.timeout
                    .as_deref()
                    .and_then(duration::parse)
                    .is_some_and(|d| d.as_secs() > MAX_SYNC_WEBHOOK_SECS)
                {
                    c.error(timeout, "at most 5m");
                }
            }
            Trigger::Poll(p) => poll_trigger(c, &path, p),
            Trigger::IntegrationEvent(e) => integration_event_trigger(c, &path, e),
            Trigger::Event(e) if e.event.trim().is_empty() => {
                c.error(format!("{path}.event"), "is required");
            }
            Trigger::Form(f) if f.form.trim().is_empty() => {
                c.error(format!("{path}.form"), "is required");
            }
            _ => {}
        }
    }
}

fn integration_event_trigger(c: &mut Checker, path: &str, e: &crate::IntegrationEventTrigger) {
    if !is_valid_key(&e.integration) {
        c.error(format!("{path}.integration"), "an integration key");
    }
    let names = e.event.names();
    if names.is_empty() {
        c.error(format!("{path}.event"), "name at least one event type");
    }
    if names.iter().any(|n| n.trim().is_empty()) {
        c.error(format!("{path}.event"), "event types can't be empty");
    }
    if e.connection.as_deref().is_some_and(|k| !is_valid_key(k)) {
        c.error(format!("{path}.connection"), "a connection key");
    }
}

/// The shortest poll interval.
const MIN_POLL_SECS: u64 = 60;

fn poll_trigger(c: &mut Checker, path: &str, p: &crate::PollTrigger) {
    if p.server.is_some() || p.resource.is_some() {
        mcp_resource_poll(c, path, p);
        return;
    }
    match (&p.action, &p.feed) {
        (Some(_), Some(_)) => c.error(format!("{path}.feed"), "set action or feed, not both"),
        (None, None) => c.error(
            format!("{path}.action"),
            "an action (<integration key>/<action key>), a feed's address, or an MCP server and resource",
        ),
        (Some(action), None) => {
            let fixed = action.split_once('/').is_some_and(|(integration, action)| {
                is_valid_key(integration)
                    && !action.is_empty()
                    && action
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            if !fixed {
                c.error(format!("{path}.action"), "<integration key>/<action key>");
            }
            if !p.headers.is_empty() {
                c.error(format!("{path}.headers"), "only for a feed, not an action");
            }
        }
        (None, Some(feed)) => {
            let feed = feed.trim();
            let web = ["https://", "http://"]
                .iter()
                .find_map(|scheme| feed.strip_prefix(scheme))
                .is_some_and(|rest| {
                    !rest.is_empty()
                        && !rest.starts_with('/')
                        && !rest.contains(char::is_whitespace)
                });
            if !web {
                c.error(format!("{path}.feed"), "an http(s) address");
            }
            for (field, given) in [
                ("connection", p.connection.is_some()),
                ("with", p.inputs.is_some()),
                ("items", p.items.is_some()),
            ] {
                if given {
                    c.error(format!("{path}.{field}"), "only for an action, not a feed");
                }
            }
            feed_headers(c, path, &p.headers);
        }
    }
    poll_common(c, path, p);
}

/// A poll of an MCP resource (`server` and `resource`): it starts a run
/// when the resource's content changes, so the list fields don't apply.
fn mcp_resource_poll(c: &mut Checker, path: &str, p: &crate::PollTrigger) {
    match p.server.as_deref() {
        None => c.error(format!("{path}.server"), "the MCP server's integration key"),
        Some(server) if !is_valid_key(server) => {
            c.error(format!("{path}.server"), "an integration key");
        }
        Some(_) => {}
    }
    match p.resource.as_deref().map(str::trim) {
        None | Some("") => c.error(format!("{path}.resource"), "the resource's URI"),
        Some(uri) if uri.contains(char::is_whitespace) || !uri.contains(':') => {
            c.error(
                format!("{path}.resource"),
                "a URI, e.g. file:///status.json",
            );
        }
        Some(_) => {}
    }
    for (field, given) in [
        ("action", p.action.is_some()),
        ("feed", p.feed.is_some()),
        ("with", p.inputs.is_some()),
        ("headers", !p.headers.is_empty()),
        ("items", p.items.is_some()),
        ("item_id", p.item_id.is_some()),
        ("on", p.on != crate::PollOn::New),
    ] {
        if given {
            c.error(
                format!("{path}.{field}"),
                "not for an MCP resource poll (it starts a run when the resource changes)",
            );
        }
    }
    poll_common(c, path, p);
}

fn poll_common(c: &mut Checker, path: &str, p: &crate::PollTrigger) {
    if p.connection.as_deref().is_some_and(|k| !is_valid_key(k)) {
        c.error(format!("{path}.connection"), "a connection key");
    }
    match duration::parse(&p.interval) {
        None => c.error(
            format!("{path}.interval"),
            format!("{:?} is not a duration", p.interval),
        ),
        Some(d) if d.as_secs() < MIN_POLL_SECS => {
            c.error(format!("{path}.interval"), "at least 1m");
        }
        Some(_) => {}
    }
}

/// A feed poll's headers: valid names, and credentials only from
/// expressions (a secret variable), never written into the document.
fn feed_headers(c: &mut Checker, path: &str, headers: &BTreeMap<String, String>) {
    for (name, value) in headers {
        let here = format!("{path}.headers.{name}");
        let token = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !token {
            c.error(&here, "a header name (letters, digits and - only)");
            continue;
        }
        if is_credential_header(name) && !value.contains("{{") {
            c.error(
                &here,
                "keep credentials in a secret variable: \"{{ secrets.<name> }}\"",
            );
        }
    }
}

/// Whether a header usually carries a credential.
fn is_credential_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "cookie"
        || ["token", "key", "secret", "password", "auth"]
            .iter()
            .any(|w| name.contains(w))
}

fn block(c: &mut Checker, path: &str, steps: &[Step]) {
    for (i, step) in steps.iter().enumerate() {
        let here = format!("{path}[{i}]");
        if i > 0 && steps[i - 1].ends_block() {
            c.error(
                &here,
                format!(
                    "unreachable: the previous step ({}) ends the run",
                    steps[i - 1].type_name()
                ),
            );
        }
        one(c, &here, step);
    }
}

/// Flags every `return` in `steps`, nested ones included.
fn no_return(c: &mut Checker, path: &str, steps: &[Step]) {
    for (i, step) in steps.iter().enumerate() {
        let here = format!("{path}[{i}]");
        if matches!(step, Step::Return(_)) {
            c.error(
                &here,
                "return isn't allowed here: the run's outputs are already set",
            );
        }
        for (label, inner) in step.blocks() {
            no_return(c, &format!("{here}.{label}"), inner);
        }
    }
}

/// An AI step's `integration` and `connection` are fixed keys (ADR-140),
/// so publishing can check them.
fn ai_target(c: &mut Checker, path: &str, step: &Step) {
    let Some((integration, connection)) = step.ai_target() else {
        return;
    };
    if integration.is_some_and(|k| !is_valid_key(k)) {
        c.error(
            format!("{path}.with.integration"),
            "an AI provider integration's key, e.g. openai (not an expression)",
        );
    }
    if connection.is_some_and(|k| !is_valid_key(k)) {
        c.error(
            format!("{path}.with.connection"),
            "a connection key (not an expression)",
        );
    }
}

/// `action` and `connection` are fixed keys, so publishing can check them.
fn integration_action(c: &mut Checker, path: &str, s: &crate::IntegrationActionStep) {
    let fixed = s
        .action
        .split_once('/')
        .is_some_and(|(integration, action)| {
            is_valid_key(integration)
                && !action.is_empty()
                && action
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
    if !fixed {
        c.error(
            format!("{path}.action"),
            "<integration key>/<action key>, e.g. tickets-api/createTicket (not an expression)",
        );
    }
    let each_page = !s.each_page.is_empty();
    if s.all_pages && each_page {
        c.error(
            format!("{path}.all_pages"),
            "each_page already follows every page: leave out all_pages",
        );
    }
    max_pages(c, path, s.max_pages, each_page);
    if s.max_pages.is_some() && !s.all_pages && !each_page {
        c.error(
            format!("{path}.max_pages"),
            "only with all_pages: true or each_page",
        );
    }
    if s.connection.as_deref().is_some_and(|k| !is_valid_key(k)) {
        c.error(
            format!("{path}.connection"),
            "a connection key (not an expression)",
        );
    }
}

/// Most objects a `storage.list` step returns.
pub const STORAGE_MAX_LIST: u64 = 10_000;

/// Largest object a storage step reads or writes, in bytes.
pub const STORAGE_MAX_BYTES: u64 = 25 * 1024 * 1024;

/// A storage step: its target, and the literal settings it can check.
fn storage(c: &mut Checker, path: &str, step: &Step) {
    storage_target(c, path, step);
    match step {
        Step::StoragePut(s) => {
            storage_put(c, path, &s.object);
        }
        Step::StorageList(s) => {
            storage_number(
                c,
                &format!("{path}.with.limit"),
                s.object.limit.as_ref(),
                1,
                STORAGE_MAX_LIST,
            );
        }
        Step::StorageGet(s) => {
            storage_choice(
                c,
                &format!("{path}.with.as"),
                s.object.read_as.as_ref(),
                &["auto", "text", "base64", "json"],
            );
            storage_number(
                c,
                &format!("{path}.with.max_bytes"),
                s.object.max_bytes.as_ref(),
                1,
                STORAGE_MAX_BYTES,
            );
        }
        Step::StoragePresign(s) => {
            storage_choice(
                c,
                &format!("{path}.with.method"),
                s.object.method.as_ref(),
                &["get", "put"],
            );
            if let Some(Value::String(expires)) = &s.object.expires
                && !expires.contains("{{")
            {
                match duration::parse(expires) {
                    Some(d) if d.as_secs() <= 7 * 86_400 => {}
                    _ => c.error(
                        format!("{path}.with.expires"),
                        "a duration up to 7d, e.g. 1h",
                    ),
                }
            }
        }
        _ => {}
    }
}

/// `storage` and `connection` are fixed, so publishing can check the
/// integration and pack installs can bind the connection (ADR-142).
fn storage_target(c: &mut Checker, path: &str, step: &Step) {
    let Some((storage, connection)) = step.storage_target() else {
        return;
    };
    if !is_valid_key(storage) {
        c.error(
            format!("{path}.storage"),
            "a storage integration's key, e.g. client-backups (not an expression)",
        );
    }
    if connection.is_some_and(|k| !is_valid_key(k)) {
        c.error(
            format!("{path}.connection"),
            "a connection key (not an expression)",
        );
    }
}

/// Exactly one of `text`, `base64`, `json` and `from_url`; `headers` only
/// with `from_url`.
fn storage_put(c: &mut Checker, path: &str, put: &crate::StoragePut) {
    let given = [&put.text, &put.base64, &put.json, &put.from_url]
        .iter()
        .filter(|f| f.is_some())
        .count();
    if given != 1 {
        c.error(
            format!("{path}.with"),
            "exactly one of text, base64, json or from_url: what to write",
        );
    }
    if put.headers.is_some() && put.from_url.is_none() {
        c.error(
            format!("{path}.with.headers"),
            "headers are for the from_url download",
        );
    }
    if let Some(Value::String(url)) = &put.from_url
        && !url.contains("{{")
        && !(url.starts_with("https://") || url.starts_with("http://"))
    {
        c.error(
            format!("{path}.with.from_url"),
            "an http or https URL to download",
        );
    }
}

/// A literal (not an expression) must be one of `allowed`.
fn storage_choice(c: &mut Checker, path: &str, value: Option<&Value>, allowed: &[&str]) {
    match value {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s.contains("{{") || allowed.contains(&s.as_str()) => {}
        Some(_) => c.error(path.to_owned(), format!("one of {}", allowed.join(", "))),
    }
}

/// A literal number must be a whole number from `min` to `max`.
fn storage_number(c: &mut Checker, path: &str, value: Option<&Value>, min: u64, max: u64) {
    match value {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s.contains("{{") => {}
        Some(Value::Number(n)) if n.as_u64().is_some_and(|n| (min..=max).contains(&n)) => {}
        Some(_) => c.error(
            path.to_owned(),
            format!("a whole number from {min} to {max}"),
        ),
    }
}

/// Most rows a `sql.query` step can ask for (ADR-143).
pub const MAX_SQL_ROWS: u32 = 10_000;

/// Longest SQL statement accepted.
pub const MAX_SQL_LEN: usize = 100_000;

/// Most parameters a SQL statement can take.
pub const MAX_SQL_PARAMS: usize = 1000;

/// `database` and `connection` are fixed keys, so publishing can check the
/// database and the editor can offer pickers (ADR-143).
fn database_step(c: &mut Checker, path: &str, database: &str, connection: Option<&str>) {
    if !is_valid_key(database) {
        c.error(
            format!("{path}.database"),
            "a database's integration key, e.g. acme-erp (not an expression)",
        );
    }
    if connection.is_some_and(|k| !is_valid_key(k)) {
        c.error(
            format!("{path}.connection"),
            "a connection key (not an expression)",
        );
    }
}

/// A `sql.query` or `sql.execute` step.
fn sql_step(
    c: &mut Checker,
    path: &str,
    database: &str,
    connection: Option<&str>,
    sql: &str,
    params: usize,
    max_rows: Option<u32>,
) {
    database_step(c, path, database, connection);
    sql_text(c, path, sql, params);
    if max_rows.is_some_and(|n| n == 0 || n > MAX_SQL_ROWS) {
        c.error(format!("{path}.max_rows"), format!("1 to {MAX_SQL_ROWS}"));
    }
}

/// SQL is fixed text: values go in `params`, never into the statement.
fn sql_text(c: &mut Checker, path: &str, sql: &str, params: usize) {
    let at = format!("{path}.sql");
    if sql.trim().is_empty() {
        c.error(at, "the SQL statement to run");
    } else if sql.len() > MAX_SQL_LEN {
        c.error(at, format!("at most {MAX_SQL_LEN} characters"));
    } else if ["{{", "{%", "{#"].iter().any(|t| sql.contains(t)) {
        c.error(
            at,
            "SQL can't contain expressions: put values in params and use the database's \
             placeholders ($1, ? or @P1)",
        );
    }
    if params > MAX_SQL_PARAMS {
        c.error(
            format!("{path}.params"),
            format!("at most {MAX_SQL_PARAMS} parameters"),
        );
    }
}

/// Most arguments a Redis command can take.
pub const MAX_REDIS_ARGS: usize = 1000;

/// A `redis.command` step: an allowlisted command, its arguments as values.
fn redis_command(c: &mut Checker, path: &str, s: &crate::RedisCommandStep) {
    database_step(c, path, &s.database, s.connection.as_deref());
    if crate::redis_command(&s.command).is_none() {
        c.error(
            format!("{path}.command"),
            "one of the Redis commands Huxley runs (GET, SET, DEL, EXPIRE, INCR, HGET, HSET, \
             LPUSH, …; not an expression)",
        );
    }
    if s.args.len() > MAX_REDIS_ARGS {
        c.error(
            format!("{path}.args"),
            format!("at most {MAX_REDIS_ARGS} arguments"),
        );
    }
}

/// Most documents a `nosql.find` returns.
pub const MAX_NOSQL_DOCUMENTS: u64 = 10_000;

/// What each `NoSQL` operation needs in `with`, and may have.
fn nosql_fields(kind: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match kind {
        "nosql.find" => (&[], &["filter", "projection", "sort", "limit", "skip"]),
        "nosql.get" => (&[], &["filter", "id", "key", "projection"]),
        "nosql.insert" => (&[], &["document", "documents"]),
        "nosql.update" => (&["update"], &["filter", "id", "key", "many", "upsert"]),
        _ => (&[], &["filter", "id", "key", "many"]),
    }
}

/// A `nosql.*` step: a fixed collection, and an operation object.
fn nosql_step(c: &mut Checker, path: &str, kind: &str, s: &crate::NosqlStep) {
    database_step(c, path, &s.database, s.connection.as_deref());
    let name = s.collection.trim();
    if name.is_empty()
        || name.len() > 255
        || name.contains("{{")
        || name.contains('\0')
        || name.starts_with("system.")
    {
        c.error(
            format!("{path}.collection"),
            "the collection's name (not an expression)",
        );
    }
    let at = format!("{path}.with");
    let (required, optional) = nosql_fields(kind);
    let fields = match &s.operation {
        None => serde_json::Map::new(),
        Some(serde_json::Value::Object(o)) => o.clone(),
        // A whole expression is checked when the step runs.
        Some(serde_json::Value::String(e)) if e.trim_start().starts_with("{{") => return,
        Some(_) => {
            c.error(at, "an object of the operation's fields");
            return;
        }
    };
    for name in required {
        if !fields.contains_key(*name) {
            c.error(format!("{at}.{name}"), "required");
        }
    }
    for name in fields.keys() {
        if !required.contains(&name.as_str()) && !optional.contains(&name.as_str()) {
            c.error(
                format!("{at}.{name}"),
                format!(
                    "not a field of {kind}: {}",
                    [required, optional].concat().join(", ")
                ),
            );
        }
    }
    if kind == "nosql.insert" && fields.contains_key("document") == fields.contains_key("documents")
    {
        c.error(at.clone(), "give document or documents");
    }
    if let Some(limit) = fields.get("limit").and_then(serde_json::Value::as_u64)
        && (limit == 0 || limit > MAX_NOSQL_DOCUMENTS)
    {
        c.error(format!("{at}.limit"), format!("1 to {MAX_NOSQL_DOCUMENTS}"));
    }
}

/// Longest MCP tool name accepted.
pub const MAX_TOOL_NAME: usize = 128;

/// Longest MCP resource URI accepted.
pub const MAX_RESOURCE_URI: usize = 2048;

/// `server`, `connection`, `tool` and `prompt` are fixed, so publishing can
/// check the server and the editor can show the inputs (ADR-137); exactly
/// one of `tool`, `resource` and `prompt` (ADR-141).
/// A `graphql.request` subscription's bounds (sc-375): it can't also page.
fn graphql_subscription(c: &mut Checker, path: &str, s: &crate::GraphqlRequestStep) {
    let Some(sub) = &s.request.subscription else {
        return;
    };
    if s.paginate.is_some() {
        c.error(
            format!("{path}.paginate"),
            "a subscription collects events: it has no pages",
        );
    }
    if sub
        .events
        .is_some_and(|n| n == 0 || n > crate::MAX_SUBSCRIPTION_EVENTS)
    {
        c.error(
            format!("{path}.with.subscription.events"),
            format!("1 to {}", crate::MAX_SUBSCRIPTION_EVENTS),
        );
    }
    if sub
        .seconds
        .is_some_and(|n| n == 0 || n > crate::MAX_SUBSCRIPTION_SECONDS)
    {
        c.error(
            format!("{path}.with.subscription.seconds"),
            format!("1 to {}", crate::MAX_SUBSCRIPTION_SECONDS),
        );
    }
    if sub
        .init
        .as_ref()
        .is_some_and(|i| !i.is_object() && !i.is_null())
    {
        c.error(format!("{path}.with.subscription.init"), "an object");
    }
}

/// A `graphql.request` step's target (sc-356): an `api` (an integration
/// key, with an optional connection) or a `with.url`, not both: an API's
/// credentials go only to its own URL.
fn graphql_target(c: &mut Checker, path: &str, s: &crate::GraphqlRequestStep) {
    let url = !s.request.url.trim().is_empty();
    match &s.api {
        Some(api) => {
            if !is_valid_key(api) {
                c.error(
                    format!("{path}.api"),
                    "a GraphQL API's integration key, e.g. github (not an expression)",
                );
            }
            if url {
                c.error(
                    format!("{path}.with.url"),
                    "leave it out with api: the API's connection gives the URL",
                );
            }
        }
        None if !url => c.error(
            format!("{path}.with.url"),
            "is required, unless the step names an api",
        ),
        None => {}
    }
    if s.connection.as_deref().is_some_and(|k| !is_valid_key(k)) {
        c.error(
            format!("{path}.connection"),
            "a connection key (not an expression)",
        );
    }
    if s.connection.is_some() && s.api.is_none() {
        c.error(format!("{path}.connection"), "only with api");
    }
}

fn mcp_call(c: &mut Checker, path: &str, s: &crate::McpCallStep) {
    if !is_valid_key(&s.server) {
        c.error(
            format!("{path}.server"),
            "an MCP server's integration key, e.g. vendor-docs (not an expression)",
        );
    }
    if s.connection.as_deref().is_some_and(|k| !is_valid_key(k)) {
        c.error(
            format!("{path}.connection"),
            "a connection key (not an expression)",
        );
    }
    let chosen = [&s.tool, &s.resource, &s.prompt]
        .iter()
        .filter(|f| f.is_some())
        .count();
    if chosen != 1 {
        c.error(
            path.to_owned(),
            "exactly one of tool (call a tool), resource (read a resource) or prompt (get a prompt)",
        );
    }
    let name_ok = |name: &str| {
        !name.is_empty()
            && name.len() <= MAX_TOOL_NAME
            && !name.contains("{{")
            && !name.chars().any(char::is_whitespace)
    };
    for (field, value) in [("tool", &s.tool), ("prompt", &s.prompt)] {
        if let Some(name) = value
            && !name_ok(name)
        {
            c.error(
                format!("{path}.{field}"),
                format!("the {field}'s name, as the server lists it: 1 to {MAX_TOOL_NAME} characters, no spaces (not an expression)"),
            );
        }
    }
    if let Some(uri) = &s.resource {
        if uri.trim().is_empty() || uri.len() > MAX_RESOURCE_URI {
            c.error(
                format!("{path}.resource"),
                format!("the resource's URI, 1 to {MAX_RESOURCE_URI} characters"),
            );
        }
        if s.arguments.is_some() {
            c.error(
                format!("{path}.with"),
                "a resource takes no arguments: put them in its URI",
            );
        }
    }
    match &s.arguments {
        None | Some(Value::Object(_)) => {}
        Some(Value::String(e)) if e.contains("{{") => {}
        Some(_) => c.error(
            format!("{path}.with"),
            "the arguments: an object, or an expression that gives one",
        ),
    }
}

/// Most pages a step follows: collecting them all, or one at a time
/// (`each_page`, where only one page is in memory at once).
pub const MAX_PAGES: u32 = 100;
pub const MAX_EACH_PAGE: u32 = 10_000;

fn max_pages(c: &mut Checker, path: &str, max: Option<u32>, each_page: bool) {
    let limit = if each_page { MAX_EACH_PAGE } else { MAX_PAGES };
    if max.is_some_and(|n| !(1..=limit).contains(&n)) {
        c.error(format!("{path}.max_pages"), format!("from 1 to {limit}"));
    }
}

/// `paginate`, `max_pages` and `each_page` on `http.request` and
/// `graphql.request`.
fn paging(
    c: &mut Checker,
    path: &str,
    paginate: Option<&crate::Pagination>,
    max: Option<u32>,
    step: &Step,
) {
    let each_page = !step.each_page().is_empty();
    let Some(paginate) = paginate else {
        if each_page {
            c.error(
                format!("{path}.each_page"),
                "needs paginate: how to find the next page",
            );
        }
        if max.is_some() {
            c.error(format!("{path}.max_pages"), "only with paginate");
        }
        return;
    };
    if let Err((field, message)) = paginate.check() {
        c.error(format!("{path}.paginate.{field}"), message);
    }
    max_pages(c, path, max, each_page);
}

/// An environment variable name a script may be given.
fn is_env_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !name.starts_with("HUXLEY_")
        && !matches!(name, "PATH" | "HOME" | "USER" | "HOSTNAME" | "TERM")
}

fn script(c: &mut Checker, path: &str, s: &crate::ScriptStep) {
    if !is_valid_key(&s.script) {
        c.error(format!("{path}.script"), "a script key (not an expression)");
    }
    for name in s.env.keys() {
        if !is_env_name(name) {
            c.error(
                format!("{path}.env.{name}"),
                "upper-case letters, digits and underscores (not HUXLEY_*, PATH or HOME)",
            );
        }
    }
    for (name, target) in &s.connections {
        if !is_env_name(name) {
            c.error(
                format!("{path}.connections.{name}"),
                "upper-case letters, digits and underscores (not HUXLEY_*, PATH or HOME)",
            );
        }
        let (integration, connection) = target.split_once('/').unwrap_or((target, ""));
        if !is_valid_key(integration) || !(connection.is_empty() || is_valid_key(connection)) {
            c.error(
                format!("{path}.connections.{name}"),
                "<integration> or <integration>/<connection> (keys, not expressions)",
            );
        }
        for suffix in ["_URL", "_TOKEN", "_KEY", "_USERNAME", "_PASSWORD"] {
            if s.env.contains_key(&format!("{name}{suffix}")) {
                c.error(
                    format!("{path}.env.{name}{suffix}"),
                    format!("set by connection {name}"),
                );
            }
        }
    }
}

fn wait_for_callback(c: &mut Checker, path: &str, s: &crate::WaitForCallbackStep) {
    c.duration(&format!("{path}.expires"), s.expires.as_deref());
    let Some(send) = &s.send else { return };
    match (&send.action, &send.request) {
        (Some(action), None) => {
            let fixed = action.split_once('/').is_some_and(|(i, a)| {
                is_valid_key(i)
                    && !a.is_empty()
                    && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            if !fixed {
                c.error(
                    format!("{path}.send.action"),
                    "<integration key>/<action key>",
                );
            }
        }
        (None, Some(_)) => {}
        _ => c.error(
            format!("{path}.send"),
            "set exactly one of action or request",
        ),
    }
}

/// A step's id: well formed, and unique in the workflow.
fn step_id(c: &mut Checker, path: &str, id: &str) {
    if !is_valid_step_id(id) {
        c.error(
            format!("{path}.id"),
            "use lowercase letters, digits and underscores, starting with a letter (at most 64)",
        );
    } else if !c.step_ids.insert(id.to_owned()) {
        c.error(
            format!("{path}.id"),
            format!("another step is already {id:?}: step ids are unique in a workflow"),
        );
    }
}

#[allow(clippy::too_many_lines)] // one arm per kind of step
fn one(c: &mut Checker, path: &str, step: &Step) {
    c.steps += 1;
    let common = step.common();
    step_id(c, path, common.id);
    c.duration(&format!("{path}.timeout"), common.timeout);
    if let Some(retry) = common.retry {
        retry_policy(c, &format!("{path}.retry"), retry);
    }
    ai_target(c, path, step);

    match step {
        Step::Foreach(s) => {
            if s.concurrency
                .is_some_and(|n| n == 0 || n > MAX_FOREACH_CONCURRENCY)
            {
                c.error(
                    format!("{path}.concurrency"),
                    format!("between 1 and {MAX_FOREACH_CONCURRENCY}"),
                );
            }
            if let Some(name) = &s.item_name
                && (!is_valid_step_id(name) || RESERVED.contains(&name.as_str()))
            {
                c.error(
                    format!("{path}.as"),
                    "a lowercase name that isn't already in scope (steps, vars, loop…)",
                );
            }
        }
        Step::Parallel(s) => {
            if s.branches.len() < 2 {
                c.error(
                    format!("{path}.branches"),
                    "a parallel step needs at least two branches",
                );
            }
            let mut ids = HashSet::new();
            for (i, branch) in s.branches.iter().enumerate() {
                if !is_valid_step_id(&branch.id) || !ids.insert(branch.id.as_str()) {
                    c.error(
                        format!("{path}.branches[{i}].id"),
                        "branch ids are unique lowercase names",
                    );
                }
            }
            if s.join == Join::Any
                && s.branches
                    .iter()
                    .any(|b| b.steps.iter().any(Step::ends_block))
            {
                c.error(
                    format!("{path}.join"),
                    "with join: any, branches can't end the run (return/fail)",
                );
            }
        }
        Step::Switch(s) if s.cases.is_empty() => {
            c.error(format!("{path}.cases"), "a switch needs at least one case");
        }
        Step::Try(s) if s.catch.is_empty() && s.finally.is_empty() => {
            c.error(path, "a try step needs catch or finally");
        }
        Step::Wait(s) => match (&s.duration, &s.until) {
            (Some(_), None) => c.duration(&format!("{path}.duration"), s.duration.as_deref()),
            (None, Some(_)) => {}
            _ => c.error(path, "set exactly one of duration or until"),
        },
        Step::IntegrationAction(s) => integration_action(c, path, s),
        Step::McpCall(s) => mcp_call(c, path, s),
        Step::SqlQuery(s) => sql_step(
            c,
            path,
            &s.database,
            s.connection.as_deref(),
            &s.sql,
            s.params.len(),
            s.max_rows,
        ),
        Step::SqlExecute(s) => sql_step(
            c,
            path,
            &s.database,
            s.connection.as_deref(),
            &s.sql,
            s.params.len(),
            None,
        ),
        Step::RedisCommand(s) => redis_command(c, path, s),
        Step::NosqlFind(s)
        | Step::NosqlGet(s)
        | Step::NosqlInsert(s)
        | Step::NosqlUpdate(s)
        | Step::NosqlDelete(s) => nosql_step(c, path, step.type_name(), s),
        Step::StorageList(_)
        | Step::StorageGet(_)
        | Step::StoragePut(_)
        | Step::StorageHead(_)
        | Step::StorageDelete(_)
        | Step::StorageCopy(_)
        | Step::StoragePresign(_) => storage(c, path, step),
        Step::HttpRequest(s) => paging(c, path, s.paginate.as_ref(), s.max_pages, step),
        Step::GraphqlRequest(s) => {
            graphql_target(c, path, s);
            paging(c, path, s.paginate.as_ref(), s.max_pages, step);
            graphql_subscription(c, path, s);
        }
        Step::WaitForCallback(s) => wait_for_callback(c, path, s),
        Step::Script(s) => script(c, path, s),
        Step::Approval(s) => {
            c.duration(&format!("{path}.expires"), s.expires.as_deref());
            if s.title.trim().is_empty() {
                c.error(format!("{path}.title"), "is required");
            }
        }
        Step::Subworkflow(s) if !is_valid_key(&s.workflow) => {
            c.error(format!("{path}.workflow"), "a workflow key");
        }
        Step::Fail(s) if s.message.trim().is_empty() => {
            c.error(format!("{path}.message"), "is required");
        }
        _ => {}
    }

    for (label, steps) in step.blocks() {
        block(c, &format!("{path}.{label}"), steps);
    }
}

/// Names that are already in expression scope.
const RESERVED: &[&str] = &[
    "inputs",
    "trigger",
    "steps",
    "vars",
    "org",
    "actor",
    "run",
    "env",
    "loop",
    "error",
    "secrets",
    "connections",
];

fn retry_policy(c: &mut Checker, path: &str, retry: &RetryPolicy) {
    if !(2..=MAX_ATTEMPTS).contains(&retry.max_attempts) {
        c.error(
            format!("{path}.max_attempts"),
            format!("between 2 and {MAX_ATTEMPTS} (attempts in total, including the first)"),
        );
    }
    c.duration(&format!("{path}.delay"), retry.delay.as_deref());
    c.duration(&format!("{path}.max_delay"), retry.max_delay.as_deref());
    for (i, on) in retry.on.iter().enumerate() {
        let ok = matches!(on.as_str(), "timeout" | "network" | "4xx" | "5xx")
            || (on.len() == 3 && on.parse::<u16>().is_ok_and(|s| (400..600).contains(&s)));
        if !ok {
            c.error(
                format!("{path}.on[{i}]"),
                format!("{on:?}: use an HTTP status (429), 4xx, 5xx, timeout or network"),
            );
        }
    }
}
