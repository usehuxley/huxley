//! Integration poll triggers (design doc §6.3): at an interval, call a
//! list action and start a run for each new (or changed) item.
//!
//! - The scheduler leader claims one due poll at a time and moves its next
//!   check on before calling the API, so no transaction waits on HTTP.
//! - What a trigger has seen is kept in `poll_items` (key and content
//!   hash). Its first check (and the first after its configuration
//!   changes) only records a baseline: polling doesn't replay history.
//! - A failed check is kept as the trigger's `last_error` until one works.
//! - A feed poll (`feed:` instead of `action:`) reads the feed as
//!   `feed.read` does, keyed on each item's stable `id`. The feed's `etag`
//!   and `last_modified` are kept in `poll_state` and sent back, so an
//!   unchanged feed answers 304 and nothing more happens. Its `headers`
//!   are expressions over the organization's variables and secrets,
//!   evaluated for each check; secret values are masked in what's kept
//!   (the trigger's error, the runs' `trigger`).
//! - An MCP resource poll (`server` and `resource`, sc-307) reads that
//!   resource (`resources/read`) at each check, as an `mcp.call` step
//!   would, and starts a run when its content changes: it's one item,
//!   keyed on its URI, whose hash is compared as for `new_or_changed`.
//!   This is the cheap alternative to `resources/subscribe` in ADR-141,
//!   with no long-lived connections.
//! - `poll_items` is pruned after each check: rows not in that check's
//!   result and not seen for `engine.polls.forget_after_days` (default
//!   30), and beyond the newest `engine.polls.keep_items` (default
//!   5,000). An item in the latest result is never pruned, so it can't
//!   start a second run.

use huxley_db::{OrgScope, begin_scoped};
use huxley_engine::{Engine, PollConfig, StartRun};
use huxley_hwf::{PollOn, PollTrigger, Trigger};
use ring::digest::{SHA256, digest};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::TriggerResult;

/// Most items one check looks at.
pub const MAX_ITEMS: usize = 500;
/// Most polls one pass checks.
const BATCH: usize = 20;

#[derive(sqlx::FromRow)]
struct DuePoll {
    id: Uuid,
    workflow_id: Uuid,
    org_id: Uuid,
    trigger_id: String,
    config: Json,
    last_run_at: Option<OffsetDateTime>,
    poll_state: Option<Json>,
    current_version: Option<i32>,
    active: bool,
}

/// The value at a dotted path (`value`, `data.items`); the whole value for
/// an empty path.
fn at<'a>(value: &'a Json, path: &str) -> Option<&'a Json> {
    path.split('.')
        .filter(|p| !p.is_empty())
        .try_fold(value, |v, part| v.get(part))
}

fn key_of(item: &Json, path: &str) -> Option<String> {
    match at(item, path)? {
        Json::String(s) if !s.is_empty() => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Checks due polls. Returns how many runs they started.
pub async fn poll_due(engine: &Engine) -> TriggerResult<usize> {
    let mut started = 0;
    for _ in 0..BATCH {
        let Some(poll) = claim(engine).await? else {
            break;
        };
        started += check(engine, &poll).await?;
    }
    Ok(started)
}

/// Takes the next due poll and moves its next check on.
async fn claim(engine: &Engine) -> TriggerResult<Option<DuePoll>> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let due: Option<DuePoll> = sqlx::query_as(
        "SELECT t.id, t.workflow_id, t.org_id, t.trigger_id, t.config, t.last_run_at, \
                t.poll_state, w.current_version, w.status = 'active' AS active \
           FROM workflow_triggers t JOIN workflows w ON w.id = t.workflow_id \
          WHERE t.type = 'poll' AND t.enabled AND t.next_run_at <= now() \
          ORDER BY t.next_run_at LIMIT 1 FOR UPDATE OF t SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(due) = due else {
        tx.commit().await?;
        return Ok(None);
    };
    let interval = match serde_json::from_value(due.config.clone()) {
        Ok(Trigger::Poll(p)) => huxley_hwf::duration::parse(&p.interval),
        _ => None,
    };
    // A broken configuration stops polling rather than spinning.
    let next = interval.map(|d| OffsetDateTime::now_utc() + d);
    sqlx::query("UPDATE workflow_triggers SET next_run_at = $2, updated_at = now() WHERE id = $1")
        .bind(due.id)
        .bind(next)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(due))
}

async fn record_error(engine: &Engine, trigger: Uuid, message: &str) -> TriggerResult<()> {
    tracing::warn!(%trigger, "poll failed: {message}");
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    sqlx::query("UPDATE workflow_triggers SET last_error = $2 WHERE id = $1")
        .bind(trigger)
        .bind(message)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// One check of one poll. Returns how many runs it started.
async fn check(engine: &Engine, poll: &DuePoll) -> TriggerResult<usize> {
    let (Ok(Trigger::Poll(config)), Some(version), true) = (
        serde_json::from_value::<Trigger>(poll.config.clone()),
        poll.current_version,
        poll.active,
    ) else {
        return Ok(0);
    };
    let (items, feed, state) = match (&config.feed, &config.server, &config.resource) {
        (Some(url), _, _) => match read_feed(engine, poll, &config, url).await? {
            Some(read) => read,
            // Unchanged since the last check, or failed (recorded).
            None => return Ok(0),
        },
        (None, Some(server), Some(uri)) => {
            match read_resource(engine, poll, &config, server, uri).await? {
                Some(item) => (vec![item], None, None),
                None => return Ok(0),
            }
        }
        _ => match list(engine, poll, &config).await? {
            Some(items) => (items, None, None),
            None => return Ok(0),
        },
    };

    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let started = take_items(
        engine,
        &mut tx,
        poll,
        &config,
        version,
        &items,
        feed.as_ref(),
    )
    .await?;
    sqlx::query(
        "UPDATE workflow_triggers SET last_run_at = now(), last_error = NULL, poll_state = $2 \
          WHERE id = $1",
    )
    .bind(poll.id)
    .bind(state)
    .execute(&mut *tx)
    .await?;
    prune(&mut tx, poll.id, engine.poll_config()).await?;
    tx.commit().await?;
    Ok(started)
}

/// Forgets seen items that left the result long ago, or past the newest
/// `limits.keep_items`. Runs in the check's transaction, where every item
/// of the result was just stamped `last_seen = now()`: those are never
/// pruned, so dedupe still holds for everything the source still lists.
async fn prune(tx: &mut PgConnection, trigger: Uuid, limits: PollConfig) -> TriggerResult<()> {
    sqlx::query(
        "DELETE FROM poll_items p \
          WHERE p.trigger_id = $1 AND p.last_seen < now() \
            AND (p.last_seen < now() - make_interval(days => $2) \
                 OR p.item_key IN ( \
                    SELECT item_key FROM poll_items WHERE trigger_id = $1 \
                     ORDER BY last_seen DESC, item_key OFFSET $3))",
    )
    .bind(trigger)
    .bind(i32::try_from(limits.forget_after_days).unwrap_or(i32::MAX))
    .bind(i64::from(limits.keep_items))
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Calls the poll's list action: its items, or `None` once a failure is
/// recorded.
async fn list(
    engine: &Engine,
    poll: &DuePoll,
    config: &PollTrigger,
) -> TriggerResult<Option<Vec<Json>>> {
    let call = json!({
        "action": config.action,
        "connection": config.connection,
        "inputs": config.inputs,
        // A pack's workflow resolves its connection aliases (sc-196).
        "workflow_id": poll.workflow_id,
    });
    let body = match engine.poll_action(poll.org_id, &call).await? {
        Ok(body) => body,
        Err(failure) => {
            let message = failure["message"].as_str().unwrap_or("the action failed");
            record_error(engine, poll.id, message).await?;
            return Ok(None);
        }
    };
    let path = config.items.as_deref().unwrap_or("");
    let Some(Json::Array(items)) = at(&body, path) else {
        let message = if path.is_empty() {
            "the response isn't a list: set `items` to where the list is".to_owned()
        } else {
            format!("the response has no list at {path:?}")
        };
        record_error(engine, poll.id, &message).await?;
        return Ok(None);
    };
    Ok(Some(items.clone()))
}

/// Reads the poll's MCP resource: the item to compare (`{uri, contents,
/// text}`), or `None` once a failure is recorded.
async fn read_resource(
    engine: &Engine,
    poll: &DuePoll,
    config: &PollTrigger,
    server: &str,
    uri: &str,
) -> TriggerResult<Option<Json>> {
    match engine
        .poll_mcp_resource(
            poll.org_id,
            poll.workflow_id,
            server,
            config.connection.as_deref(),
            uri,
        )
        .await?
    {
        Ok(read) => Ok(Some(read)),
        Err(failure) => {
            let message = failure["message"]
                .as_str()
                .unwrap_or("the resource couldn't be read");
            record_error(engine, poll.id, message).await?;
            Ok(None)
        }
    }
}

/// What one read of a feed gives: its items, the feed's details, and the
/// state to send back next time.
type FeedRead = (Vec<Json>, Option<Json>, Option<Json>);

/// A feed poll's headers, evaluated: `Ok((headers, secret values))`, or
/// `Err(message)` naming the header whose expression failed.
async fn feed_headers(
    engine: &Engine,
    poll: &DuePoll,
    config: &PollTrigger,
) -> TriggerResult<Result<(Json, Vec<String>), String>> {
    if config.headers.is_empty() {
        return Ok(Ok((json!({}), Vec::new())));
    }
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let variables = engine.org_variables(&mut tx, poll.org_id).await?;
    tx.commit().await?;
    let secrets: Vec<String> = variables.secrets.values().cloned().collect();
    let scope = huxley_expr::Scope::new()
        .with("org", &json!({ "id": poll.org_id }))
        .with("vars", &Json::Object(variables.vars))
        .with("env", &json!({}))
        .with_secrets(variables.secrets);
    let mut headers = serde_json::Map::new();
    for (name, value) in &config.headers {
        match engine.expr().eval_str(value, &scope) {
            Ok(done) => {
                let text = match done.value {
                    Json::String(s) => s,
                    Json::Null => continue,
                    other => other.to_string(),
                };
                headers.insert(name.clone(), Json::String(text));
            }
            Err(e) => {
                let message = format!("headers.{name}: {e}");
                return Ok(Err(mask(&message, &secrets)));
            }
        }
    }
    Ok(Ok((Json::Object(headers), secrets)))
}

/// `text` with any secret value masked.
fn mask(text: &str, secrets: &[String]) -> String {
    huxley_expr::redact(
        &Json::String(text.to_owned()),
        secrets.iter().map(String::as_str),
    )
    .as_str()
    .unwrap_or_default()
    .to_owned()
}

/// Reads the poll's feed with the last check's `etag`/`last_modified`.
/// `None` if it's unchanged (the check is still recorded) or failed (the
/// failure is).
async fn read_feed(
    engine: &Engine,
    poll: &DuePoll,
    config: &PollTrigger,
    url: &str,
) -> TriggerResult<Option<FeedRead>> {
    let (headers, secrets) = match feed_headers(engine, poll, config).await? {
        Ok(evaluated) => evaluated,
        Err(message) => {
            record_error(engine, poll.id, &message).await?;
            return Ok(None);
        }
    };
    let state = poll.poll_state.clone().unwrap_or(Json::Null);
    let input = json!({
        "url": url,
        "headers": headers,
        "etag": state["etag"],
        "last_modified": state["last_modified"],
        "limit": MAX_ITEMS,
    });
    let read = match engine.read_feed(&input).await {
        Ok(read) => read,
        Err(failure) => {
            let message = failure["message"]
                .as_str()
                .unwrap_or("the feed couldn't be read");
            record_error(engine, poll.id, &mask(message, &secrets)).await?;
            return Ok(None);
        }
    };
    // A feed that echoes a secret back doesn't put it in a run.
    let read = huxley_expr::redact(&read, secrets.iter().map(String::as_str));
    if read["not_modified"] == true {
        let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
        sqlx::query(
            "UPDATE workflow_triggers SET last_run_at = now(), last_error = NULL WHERE id = $1",
        )
        .bind(poll.id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(None);
    }
    let kept = json!({ "etag": read["etag"], "last_modified": read["last_modified"] });
    let items = read["items"].as_array().cloned().unwrap_or_default();
    Ok(Some((items, Some(read["feed"].clone()), Some(kept))))
}

/// Records the items and starts runs for those that are new (or changed).
async fn take_items(
    engine: &Engine,
    tx: &mut PgConnection,
    poll: &DuePoll,
    config: &PollTrigger,
    version: i32,
    items: &[Json],
    feed: Option<&Json>,
) -> TriggerResult<usize> {
    // The first check (or the first after a change) is the baseline.
    let baseline = poll.last_run_at.is_none();
    // A resource poll is one item, keyed on its URI, that starts a run
    // when it changes.
    let resource = config.resource.is_some();
    let id_path = if resource {
        "uri"
    } else {
        config.item_id.as_deref().unwrap_or("id")
    };
    let on = if resource {
        PollOn::NewOrChanged
    } else {
        config.on
    };
    // Checked on the first item that would start a run.
    let mut runnable: Option<Option<Option<Uuid>>> = None;
    let mut started = 0;
    for item in items.iter().take(MAX_ITEMS) {
        let Some(key) = key_of(item, id_path) else {
            continue;
        };
        let hash = digest(&SHA256, &serde_json::to_vec(item).unwrap_or_default())
            .as_ref()
            .to_vec();
        let old: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT hash FROM poll_items WHERE trigger_id = $1 AND item_key = $2",
        )
        .bind(poll.id)
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO poll_items (trigger_id, item_key, hash) VALUES ($1, $2, $3) \
             ON CONFLICT (trigger_id, item_key) DO UPDATE SET hash = EXCLUDED.hash, \
                    last_seen = now()",
        )
        .bind(poll.id)
        .bind(&key)
        .bind(&hash)
        .execute(&mut *tx)
        .await?;
        let change = match &old {
            None => "new",
            Some(old) if *old != hash && on == PollOn::NewOrChanged => "changed",
            Some(_) => continue,
        };
        if baseline {
            continue;
        }
        // Whether runs can start (inputs fit, run-as usable): checked once.
        if runnable.is_none() {
            runnable = Some(can_start(tx, poll, version).await?);
        }
        let Some(Some(actor)) = runnable else {
            continue;
        };
        engine
            .start_run(
                &mut *tx,
                StartRun {
                    org_id: poll.org_id,
                    workflow_id: Some(poll.workflow_id),
                    version: Some(version),
                    document: None,
                    trigger_type: "poll".into(),
                    trigger: {
                        let mut trigger = json!({
                            "trigger_id": poll.trigger_id,
                            "change": change,
                            "item": item,
                        });
                        if let Some(feed) = feed {
                            trigger["feed"] = feed.clone();
                        }
                        trigger
                    },
                    inputs: json!({}),
                    actor_id: actor,
                },
            )
            .await?;
        started += 1;
    }
    Ok(started)
}

/// `Some(actor)` if runs can start: the workflow takes no required inputs
/// and its run-as account (if any) is usable. Logged when not.
async fn can_start(
    tx: &mut PgConnection,
    poll: &DuePoll,
    version: i32,
) -> TriggerResult<Option<Option<Uuid>>> {
    let document = huxley_workflows::version(&mut *tx, poll.workflow_id, version)
        .await?
        .document;
    if let Err(e) = huxley_workflows::check_inputs(&document, &json!({})) {
        tracing::warn!(
            workflow = %poll.workflow_id, error = %e,
            "poll runs skipped: the workflow needs inputs (polled items are in trigger.item)"
        );
        return Ok(None);
    }
    match huxley_workflows::trigger_actor(tx, poll.workflow_id).await? {
        Ok(actor) => Ok(Some(actor)),
        Err(reason) => {
            tracing::warn!(workflow = %poll.workflow_id, "poll runs skipped: {reason}");
            Ok(None)
        }
    }
}
