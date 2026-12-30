//! What the engine has been doing, for the Engine dashboard and the Runs
//! page's failures: run counts, success rate and run times over a period,
//! and failed runs grouped by where and why they failed.
//!
//! Only runs of published versions count: test runs of a draft are someone
//! trying things out, not the engine's work. Every query takes the
//! organizations whose runs the caller may read (the API checks
//! `workflow:read` at each), and bounds ids by time so only the partitions
//! for the period are read.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::runs::RunDetail;
use crate::{RunStatus, StepStatus};

/// The period the numbers cover, ending now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, ToSchema)]
pub enum Range {
    /// The last 24 hours, in hourly slots.
    #[serde(rename = "24h")]
    Day,
    /// The last 7 days, in 6-hour slots.
    #[default]
    #[serde(rename = "7d")]
    Week,
    /// The last 30 days, in daily slots.
    #[serde(rename = "30d")]
    Month,
}

impl Range {
    pub const fn length(self) -> Duration {
        match self {
            Self::Day => Duration::hours(24),
            Self::Week => Duration::days(7),
            Self::Month => Duration::days(30),
        }
    }

    /// How long one slot of a chart is.
    pub const fn slot(self) -> Duration {
        match self {
            Self::Day => Duration::hours(1),
            Self::Week => Duration::hours(6),
            Self::Month => Duration::days(1),
        }
    }

    /// How many slots the period has.
    pub const fn slots(self) -> usize {
        match self {
            Self::Day => 24,
            Self::Week => 28,
            Self::Month => 30,
        }
    }

    /// Where the period starts, given now: aligned to a slot boundary so
    /// slots don't shift between two loads a minute apart, and the current
    /// slot (still filling) is the last.
    pub fn since(self, now: OffsetDateTime) -> OffsetDateTime {
        let slot = self.slot().whole_seconds();
        let end = (now.unix_timestamp() / slot + 1) * slot;
        OffsetDateTime::from_unix_timestamp(end).unwrap_or(now) - self.length()
    }
}

/// Run counts for a period.
#[derive(Debug, Clone, Default, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub runs: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
    /// Median time from start to finish of the runs that finished
    /// (succeeded or failed), in milliseconds.
    pub median_ms: Option<f64>,
    /// 95th percentile of the same.
    pub p95_ms: Option<f64>,
}

impl Totals {
    /// Succeeded out of succeeded and failed (cancelled runs don't count
    /// either way), from 0 to 1; `None` with nothing finished.
    #[allow(clippy::cast_precision_loss)]
    pub fn success_rate(&self) -> Option<f64> {
        let finished = self.succeeded + self.failed;
        (finished > 0).then_some(self.succeeded as f64 / finished as f64)
    }
}

/// One slot of the runs chart.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
    /// Still queued or running.
    pub active: i64,
}

/// A workflow's runs in the period.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStats {
    pub workflow_id: Uuid,
    pub name: String,
    pub runs: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub median_ms: Option<f64>,
    #[serde(with = "time::serde::rfc3339")]
    pub last_run_at: OffsetDateTime,
}

/// How many runs a kind of trigger started.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TriggerCount {
    /// `manual`, `schedule`, `webhook`, `event`, `form`, …
    pub trigger_type: String,
    pub runs: i64,
}

/// A run that hasn't finished.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRun {
    pub id: Uuid,
    pub workflow_id: Option<Uuid>,
    pub workflow_name: Option<String>,
    /// `queued` or `running`.
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    /// The step it's on: the latest one started that hasn't finished.
    pub step_id: Option<String>,
    /// `running` or `waiting` (for an approval, a wait, a callback…).
    pub step_status: Option<String>,
}

/// The Engine dashboard.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EngineStats {
    pub range: Range,
    #[serde(with = "time::serde::rfc3339")]
    pub since: OffsetDateTime,
    /// The length of one slot of `series`, in seconds.
    pub slot_seconds: i64,
    pub totals: Totals,
    pub success_rate: Option<f64>,
    /// The period before, as long as this one, to compare with.
    pub previous: Totals,
    pub previous_success_rate: Option<f64>,
    /// Runs going now (of any age).
    pub running: i64,
    pub queued: i64,
    /// Runs paused on a step that waits (an approval, a timer, a callback).
    pub waiting: i64,
    pub series: Vec<Slot>,
    /// Workflows that ran in the period, busiest first (at most 100).
    pub workflows: Vec<WorkflowStats>,
    pub triggers: Vec<TriggerCount>,
    /// The latest runs that haven't finished (at most 10).
    pub active: Vec<ActiveRun>,
}

/// How far back an unfinished run is looked for: a run waiting on an
/// approval can sit for weeks, but not for months.
const ACTIVE_WINDOW: Duration = Duration::days(90);

/// Published runs in `orgs` with ids from `from` up to `to`.
const WINDOW: &str = "org_id = ANY($1) AND workflow_version IS NOT NULL \
                      AND id >= huxley_uuid7_floor($2) AND id < huxley_uuid7_floor($3)";

async fn totals(
    conn: &mut PgConnection,
    orgs: &[Uuid],
    from: OffsetDateTime,
    to: OffsetDateTime,
) -> sqlx::Result<Totals> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) AS runs, \
                count(*) FILTER (WHERE status = 'succeeded') AS succeeded, \
                count(*) FILTER (WHERE status = 'failed') AS failed, \
                count(*) FILTER (WHERE status = 'cancelled') AS cancelled, \
                percentile_cont(0.5) WITHIN GROUP (ORDER BY {TOOK_MS}) \
                    FILTER (WHERE {FINISHED}) AS median_ms, \
                percentile_cont(0.95) WITHIN GROUP (ORDER BY {TOOK_MS}) \
                    FILTER (WHERE {FINISHED}) AS p95_ms \
           FROM runs WHERE {WINDOW}"
    )))
    .bind(orgs)
    .bind(from)
    .bind(to)
    .fetch_one(conn)
    .await
}

/// A finished run's time from start to finish, in milliseconds. At least 0:
/// `started_at` comes from the worker's clock and `finished_at` from the
/// database's, so a run of a few milliseconds can come out just below.
const TOOK_MS: &str = "greatest(0, extract(epoch FROM finished_at - started_at)::float8 * 1000)";
const FINISHED: &str = "status IN ('succeeded', 'failed') \
                        AND started_at IS NOT NULL AND finished_at IS NOT NULL";

/// The dashboard's numbers for `range` up to `now`, over the runs of `orgs`.
pub async fn stats(
    conn: &mut PgConnection,
    orgs: &[Uuid],
    range: Range,
    now: OffsetDateTime,
) -> sqlx::Result<EngineStats> {
    let since = range.since(now);
    let until = since + range.length();
    let current = totals(conn, orgs, since, until).await?;
    let previous = totals(conn, orgs, since - range.length(), since).await?;

    let (running, queued): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status = 'running'), \
                count(*) FILTER (WHERE status = 'queued') \
           FROM runs WHERE org_id = ANY($1) AND workflow_version IS NOT NULL \
            AND status IN ('queued', 'running') AND id >= huxley_uuid7_floor($2)",
    )
    .bind(orgs)
    .bind(now - ACTIVE_WINDOW)
    .fetch_one(&mut *conn)
    .await?;
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT s.run_id) FROM step_runs s JOIN runs r ON r.id = s.run_id \
          WHERE s.org_id = ANY($1) AND s.status = 'waiting' AND NOT s.superseded \
            AND s.run_id >= huxley_uuid7_floor($2) AND r.status = 'running' \
            AND r.workflow_version IS NOT NULL",
    )
    .bind(orgs)
    .bind(now - ACTIVE_WINDOW)
    .fetch_one(&mut *conn)
    .await?;

    let series = series(conn, orgs, range, since).await?;
    let workflows: Vec<WorkflowStats> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT r.workflow_id, w.name, count(*) AS runs, \
                count(*) FILTER (WHERE r.status = 'succeeded') AS succeeded, \
                count(*) FILTER (WHERE r.status = 'failed') AS failed, \
                percentile_cont(0.5) WITHIN GROUP (ORDER BY {took}) \
                    FILTER (WHERE {finished}) AS median_ms, \
                max(r.created_at) AS last_run_at \
           FROM (SELECT * FROM runs WHERE {WINDOW}) r JOIN workflows w ON w.id = r.workflow_id \
          GROUP BY r.workflow_id, w.name ORDER BY runs DESC, w.name LIMIT 100",
        took = "greatest(0, extract(epoch FROM r.finished_at - r.started_at)::float8 * 1000)",
        finished = "r.status IN ('succeeded', 'failed') \
                    AND r.started_at IS NOT NULL AND r.finished_at IS NOT NULL",
    )))
    .bind(orgs)
    .bind(since)
    .bind(until)
    .fetch_all(&mut *conn)
    .await?;

    let triggers: Vec<TriggerCount> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT trigger_type, count(*) AS runs FROM runs WHERE {WINDOW} \
          GROUP BY trigger_type ORDER BY runs DESC, trigger_type"
    )))
    .bind(orgs)
    .bind(since)
    .bind(until)
    .fetch_all(&mut *conn)
    .await?;

    let active: Vec<ActiveRun> = sqlx::query_as(
        "SELECT r.id, r.workflow_id, w.name AS workflow_name, r.status::text AS status, \
                r.created_at, r.started_at, s.step_id, s.status::text AS step_status \
           FROM runs r LEFT JOIN workflows w ON w.id = r.workflow_id \
           LEFT JOIN LATERAL ( \
                SELECT step_id, status FROM step_runs \
                 WHERE run_id = r.id AND status IN ('running', 'waiting') AND NOT superseded \
                 ORDER BY started_at DESC LIMIT 1) s ON true \
          WHERE r.org_id = ANY($1) AND r.workflow_version IS NOT NULL \
            AND r.status IN ('queued', 'running') AND r.id >= huxley_uuid7_floor($2) \
          ORDER BY r.id DESC LIMIT 10",
    )
    .bind(orgs)
    .bind(now - ACTIVE_WINDOW)
    .fetch_all(&mut *conn)
    .await?;

    Ok(EngineStats {
        range,
        since,
        slot_seconds: range.slot().whole_seconds(),
        success_rate: current.success_rate(),
        totals: current,
        previous_success_rate: previous.success_rate(),
        previous,
        running,
        queued,
        waiting,
        series,
        workflows,
        triggers,
        active,
    })
}

/// Runs per slot of the period, by how they ended.
async fn series(
    conn: &mut PgConnection,
    orgs: &[Uuid],
    range: Range,
    since: OffsetDateTime,
) -> sqlx::Result<Vec<Slot>> {
    let until = since + range.length();
    let mut series: Vec<Slot> = (0..range.slots())
        .map(|i| Slot {
            at: since + range.slot() * i32::try_from(i).unwrap_or(i32::MAX),
            succeeded: 0,
            failed: 0,
            cancelled: 0,
            active: 0,
        })
        .collect();
    let rows: Vec<(i32, String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT floor(extract(epoch FROM created_at - $2)::float8 / $4)::int4 AS slot, \
                status::text, count(*) \
           FROM runs WHERE {WINDOW} GROUP BY 1, 2"
    )))
    .bind(orgs)
    .bind(since)
    .bind(until)
    .bind(range.slot().as_seconds_f64())
    .fetch_all(&mut *conn)
    .await?;
    for (slot, status, count) in rows {
        let Some(slot) = usize::try_from(slot).ok().and_then(|i| series.get_mut(i)) else {
            continue;
        };
        match status.as_str() {
            "succeeded" => slot.succeeded += count,
            "failed" => slot.failed += count,
            "cancelled" => slot.cancelled += count,
            _ => slot.active += count,
        }
    }

    Ok(series)
}

/// One failed run in a group.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FailedRun {
    pub id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    /// From start to failure, in milliseconds.
    pub duration_ms: Option<i64>,
}

/// Failed runs of one workflow that failed at the same step, the same way.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FailureGroup {
    /// Stable for the same workflow, step and kind of message.
    pub key: String,
    pub workflow_id: Uuid,
    pub workflow_name: String,
    /// The step that failed; `None` when the run failed outside a step
    /// (a timeout, a bad input).
    pub step_id: Option<String>,
    pub step_type: Option<String>,
    /// The error's kind (`http`, `expression`, `timeout`, …).
    pub kind: Option<String>,
    /// The latest run's error message.
    pub message: String,
    /// A short code beside it, e.g. `http 429`.
    pub code: Option<String>,
    /// What usually causes and fixes this kind of failure, when it's
    /// recognisable.
    pub hint: Option<String>,
    pub count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub first_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_at: OffsetDateTime,
    /// Failures per slot of the period (as `EngineStats::series`).
    pub series: Vec<i64>,
    /// The latest failed runs, newest first (at most 25).
    pub runs: Vec<FailedRun>,
}

/// Failed runs in the period, grouped.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Failures {
    pub range: Range,
    #[serde(with = "time::serde::rfc3339")]
    pub since: OffsetDateTime,
    pub slot_seconds: i64,
    /// Failed runs in the period (all of them, even past the ones grouped).
    pub failed_runs: i64,
    /// Most recent first.
    pub groups: Vec<FailureGroup>,
}

/// At most this many failed runs are grouped, the latest.
const MAX_GROUPED: i64 = 2000;
/// Runs listed per group.
const RUNS_PER_GROUP: usize = 25;

#[derive(sqlx::FromRow)]
struct FailedRow {
    id: Uuid,
    workflow_id: Uuid,
    workflow_name: String,
    error: Option<Json>,
    created_at: OffsetDateTime,
    started_at: Option<OffsetDateTime>,
    finished_at: Option<OffsetDateTime>,
    step_id: Option<String>,
    step_type: Option<String>,
    step_error: Option<Json>,
}

/// Failed runs of `orgs` in `range`, grouped by workflow, the step that
/// failed and the message (with numbers and ids ignored).
pub async fn failures(
    conn: &mut PgConnection,
    orgs: &[Uuid],
    range: Range,
    now: OffsetDateTime,
) -> sqlx::Result<Failures> {
    let since = range.since(now);
    let until = since + range.length();
    let failed_runs: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM runs WHERE {WINDOW} AND status = 'failed'"
    )))
    .bind(orgs)
    .bind(since)
    .bind(until)
    .fetch_one(&mut *conn)
    .await?;
    // The step that failed: not a container (a step inside an `if`, a loop
    // or a `parallel` fails it too), and the last to start (a failure a
    // `try` caught started before the one that ended the run).
    let rows: Vec<FailedRow> = sqlx::query_as(
        "SELECT r.id, r.workflow_id, w.name AS workflow_name, r.error, r.created_at, \
                r.started_at, r.finished_at, f.step_id, f.step_type, f.error AS step_error \
           FROM runs r JOIN workflows w ON w.id = r.workflow_id \
           LEFT JOIN LATERAL ( \
                SELECT step_id, step_type, error FROM step_runs \
                 WHERE run_id = r.id AND status = 'failed' AND NOT superseded \
                 ORDER BY step_type IN ('if', 'switch', 'foreach', 'parallel', 'try'), \
                          started_at DESC LIMIT 1) f ON true \
          WHERE r.org_id = ANY($1) AND r.workflow_version IS NOT NULL \
            AND r.id >= huxley_uuid7_floor($2) AND r.id < huxley_uuid7_floor($3) \
            AND r.status = 'failed' \
          ORDER BY r.id DESC LIMIT $4",
    )
    .bind(orgs)
    .bind(since)
    .bind(until)
    .bind(MAX_GROUPED)
    .fetch_all(conn)
    .await?;
    Ok(Failures {
        range,
        since,
        slot_seconds: range.slot().whole_seconds(),
        failed_runs,
        groups: group(rows, range, since),
    })
}

fn group(rows: Vec<FailedRow>, range: Range, since: OffsetDateTime) -> Vec<FailureGroup> {
    let slot = range.slot().whole_seconds();
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, FailureGroup> = HashMap::new();
    // Newest first, so a group's first row is its latest run.
    for row in rows {
        let error = row.step_error.as_ref().or(row.error.as_ref());
        let described = describe(error);
        let key = format!(
            "{}/{}/{}",
            row.workflow_id,
            row.step_id.as_deref().unwrap_or(""),
            normalize(&described.message)
        );
        let at_slot = usize::try_from((row.created_at - since).whole_seconds() / slot).ok();
        let duration_ms = match (row.started_at, row.finished_at) {
            (Some(s), Some(f)) => i64::try_from((f - s).whole_milliseconds().max(0)).ok(),
            _ => None,
        };
        let entry = groups.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            FailureGroup {
                key: short_key(&key),
                workflow_id: row.workflow_id,
                workflow_name: row.workflow_name.clone(),
                hint: hint(&described).map(str::to_owned),
                step_id: row.step_id.clone(),
                step_type: row.step_type.clone(),
                kind: described.kind.clone(),
                message: described.message.clone(),
                code: described.code(),
                count: 0,
                first_at: row.created_at,
                last_at: row.created_at,
                series: vec![0; range.slots()],
                runs: Vec::new(),
            }
        });
        entry.count += 1;
        entry.first_at = row.created_at;
        if let Some(n) = at_slot.and_then(|i| entry.series.get_mut(i)) {
            *n += 1;
        }
        if entry.runs.len() < RUNS_PER_GROUP {
            entry.runs.push(FailedRun {
                id: row.id,
                at: row.created_at,
                duration_ms,
            });
        }
    }
    order
        .into_iter()
        .filter_map(|k| groups.remove(&k))
        .collect()
}

/// A group's key for URLs: a hash of the full key, short and opaque.
fn short_key(key: &str) -> String {
    // FNV-1a: stable across processes and releases (std's hasher isn't).
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// An error, as a failure group shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    pub kind: Option<String>,
    pub status: Option<u64>,
    pub message: String,
}

impl Described {
    fn code(&self) -> Option<String> {
        match (&self.kind, self.status) {
            (Some(kind), Some(status)) => Some(format!("{kind} {status}")),
            (Some(kind), None) => Some(kind.clone()),
            (None, Some(status)) => Some(status.to_string()),
            (None, None) => None,
        }
    }
}

/// The kind, HTTP status and message of an error as the engine records it
/// (`{"kind": …, "message": …, "status": …}`).
pub fn describe(error: Option<&Json>) -> Described {
    let Some(error) = error else {
        return Described {
            kind: None,
            status: None,
            message: "The run failed without saying why.".into(),
        };
    };
    let kind = error["kind"].as_str().map(str::to_owned);
    let status = error["status"].as_u64();
    let message = error["message"]
        .as_str()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .or_else(|| error.as_str().map(str::to_owned))
        .unwrap_or_else(|| match (&kind, status) {
            (_, Some(status)) => format!("The service answered HTTP {status}."),
            (Some(kind), None) => format!("A {kind} error."),
            (None, None) => "The step failed without saying why.".into(),
        });
    Described {
        kind,
        status,
        message,
    }
}

/// A message with its numbers and ids blanked, so failures that differ only
/// in those group together.
fn normalize(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word.chars().any(|c| c.is_ascii_digit()) {
            out.push('#');
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in message.chars() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out.to_lowercase()
}

/// What usually causes and fixes a recognisable failure.
pub fn hint(error: &Described) -> Option<&'static str> {
    let message = error.message.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| message.contains(n));
    let kind = error.kind.as_deref().unwrap_or("");
    let status = error.status.unwrap_or(0);
    Some(if kind == "route" {
        "The connection goes through a Huxley Agent, and the tunnel didn't open. Check the \
         agent is online with tunnels on (its device page), and that its allowlist has the \
         database's address."
    } else if status == 429 || has(&["rate limit", "too many requests"]) {
        "Rate limited: the service turned requests away. A retry with a wait on this step, or \
         fewer runs at once (the workflow's concurrency setting), usually fixes this."
    } else if status == 401
        || status == 403
        || kind == "auth"
        || has(&[
            "unauthori",
            "forbidden",
            "credential",
            "invalid token",
            "expired token",
        ])
    {
        "The service refused the credentials. Check the integration's connection and that its \
         token or key hasn't expired or lost access."
    } else if kind == "timeout" || has(&["timed out", "timeout"]) {
        "It ran out of time. Check the service is up; if it's just slow, a longer timeout or a \
         retry on this step helps."
    } else if kind == "expression" {
        "An expression couldn't be worked out, usually because a field it reads is missing for \
         this input. Compare the step's inputs with what the earlier steps returned."
    } else if kind == "egress" {
        "The engine's egress policy blocked the address. Allow the host in the engine settings \
         if the call is expected."
    } else if kind == "connection" || has(&["connection refused", "dns", "could not resolve"]) {
        "The engine couldn't reach the service. Check the address and that the service is up."
    } else if (500..600).contains(&status) {
        "The service had an error on its side. That's usually temporary; a retry on this step \
         covers it."
    } else if status == 404 || kind == "not_found" {
        "Something the step looked for doesn't exist, or no longer does. Check the ids the step \
         is given."
    } else if kind == "input" || kind == "inputs" || (400..500).contains(&status) {
        "The step was given input it couldn't use. Compare its input with what the step expects."
    } else {
        return None;
    })
}

/// Where and why a run failed.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunFailure {
    /// The step that failed (the innermost, when it failed its `if` or
    /// loop too); `None` when the run failed outside a step.
    pub step_id: Option<String>,
    pub step_key: Option<String>,
    pub step_type: Option<String>,
    pub kind: Option<String>,
    pub message: String,
    pub code: Option<String>,
    pub hint: Option<String>,
}

/// Steps that hold others, and fail when one inside them does.
const CONTAINERS: [&str; 5] = ["if", "switch", "foreach", "parallel", "try"];

/// The step a run failed at (see `failures`).
fn failed_step(run: &RunDetail) -> Option<&crate::runs::StepRunView> {
    run.steps
        .iter()
        .filter(|s| s.status == StepStatus::Failed)
        .max_by_key(|s| (!CONTAINERS.contains(&s.step_type.as_str()), s.started_at))
}

/// Where and why `run` failed; `None` unless it failed.
pub fn run_failure(run: &RunDetail) -> Option<RunFailure> {
    if run.summary.status != RunStatus::Failed {
        return None;
    }
    let step = failed_step(run);
    let described = describe(
        step.and_then(|s| s.error.as_ref())
            .or(run.summary.error.as_ref()),
    );
    Some(RunFailure {
        step_id: step.map(|s| s.step_id.clone()),
        step_key: step.map(|s| s.step_key.clone()),
        step_type: step.map(|s| s.step_type.clone()),
        hint: hint(&described).map(str::to_owned),
        code: described.code(),
        kind: described.kind,
        message: described.message,
    })
}

/// The step with id `id` in a workflow document, wherever it's nested.
pub fn find_step<'a>(document: &'a Json, id: &str) -> Option<&'a Json> {
    match document {
        Json::Object(map) => {
            if map.get("id").and_then(Json::as_str) == Some(id) && map.contains_key("type") {
                return Some(document);
            }
            map.values().find_map(|v| find_step(v, id))
        }
        Json::Array(items) => items.iter().find_map(|v| find_step(v, id)),
        _ => None,
    }
}

/// JSON, cut to about `max` characters.
fn clipped(value: &Json, max: usize) -> String {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n… (cut, {} characters in all)",
        &text[..end],
        text.len()
    )
}

/// What an explanation of a failed run says.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Explanation {
    /// What happened, in a sentence or two.
    pub summary: String,
    /// The most likely cause.
    pub cause: String,
    /// What to do about it, most useful first.
    pub fixes: Vec<String>,
    /// `high`, `medium` or `low`: how sure the explanation is.
    pub confidence: String,
}

/// The AI request that explains why `run` (of `workflow_name`, running
/// `document`) failed; `None` unless it failed. Everything from the run is
/// fenced off as data: step inputs and errors come from outside.
pub fn explain_request(
    workflow_name: &str,
    run: &RunDetail,
    document: &Json,
    similar: Option<i64>,
) -> Option<huxley_ai::Request> {
    run_failure(run)?;
    let step = failed_step(run);
    let mut facts = format!("Workflow: {workflow_name}\n");
    let path: Vec<String> = run
        .steps
        .iter()
        .map(|s| {
            let status = serde_json::to_value(s.status).unwrap_or_default();
            format!(
                "- {} ({}): {}",
                s.step_key,
                s.step_type,
                status.as_str().unwrap_or("?")
            )
        })
        .collect();
    let _ = write!(
        facts,
        "Steps, in the order they started:\n{}\n",
        path.join("\n")
    );
    if let Some(step) = step {
        let _ = write!(
            facts,
            "\nThe step that failed: {} ({}), attempt {}.\n",
            step.step_key, step.step_type, step.attempt
        );
        if let Some(definition) = find_step(document, &step.step_id) {
            let _ = write!(
                facts,
                "Its definition in the workflow:\n{}\n",
                clipped(definition, 4000)
            );
        }
        if let Some(input) = &step.input {
            let _ = write!(
                facts,
                "Its input (secrets redacted):\n{}\n",
                clipped(input, 4000)
            );
        }
        if let Some(error) = &step.error {
            let _ = write!(facts, "Its error:\n{}\n", clipped(error, 2000));
        }
    }
    if let Some(error) = &run.summary.error {
        let _ = write!(facts, "\nThe run's error:\n{}\n", clipped(error, 2000));
    }
    if let Some(n) = similar.filter(|n| *n > 1) {
        let _ = write!(
            facts,
            "\nThe same step failed the same way in {n} runs of this workflow recently.\n"
        );
    }
    let (fenced, note) = crate::fence(&facts);
    let system = crate::with_note(
        Some(
            "You help an IT team find out why a run of one of their Huxley workflows failed. \
             Huxley workflows are YAML documents of steps (HTTP requests, integration actions, \
             scripts, transforms with {{ expressions }}, if/switch/foreach, approvals). \
             From the facts given, say what happened, the most likely cause, and what to do \
             about it: concrete changes to the step, its inputs, the integration's connection, \
             or the service it calls. Mention a step's retry or timeout settings only when they \
             would help. Be brief and specific, name the step and fields involved, and say so \
             when the facts don't show the cause."
                .to_owned(),
        ),
        &note,
    );
    Some(huxley_ai::Request {
        system: Some(system),
        prompt: format!("Why did this run fail?\n\n{fenced}"),
        schema: Some(serde_json::json!({
            "type": "object",
            "properties": {
                "summary": { "type": "string" },
                "cause": { "type": "string" },
                "fixes": { "type": "array", "items": { "type": "string" } },
                "confidence": { "type": "string", "enum": ["high", "medium", "low"] }
            },
            "required": ["summary", "cause", "fixes", "confidence"],
            "additionalProperties": false
        })),
        max_tokens: 1500,
        attachment: None,
    })
}

/// How many failed runs of `workflow_id` in the last 7 days failed at the
/// same step with the same message as `failure`.
pub async fn similar_failures(
    conn: &mut PgConnection,
    workflow_id: Uuid,
    failure: &RunFailure,
    now: OffsetDateTime,
) -> sqlx::Result<i64> {
    let rows: Vec<FailedRow> = sqlx::query_as(
        "SELECT r.id, r.workflow_id, '' AS workflow_name, r.error, r.created_at, \
                r.started_at, r.finished_at, f.step_id, f.step_type, f.error AS step_error \
           FROM runs r \
           LEFT JOIN LATERAL ( \
                SELECT step_id, step_type, error FROM step_runs \
                 WHERE run_id = r.id AND status = 'failed' AND NOT superseded \
                 ORDER BY step_type IN ('if', 'switch', 'foreach', 'parallel', 'try'), \
                          started_at DESC LIMIT 1) f ON true \
          WHERE r.workflow_id = $1 AND r.status = 'failed' \
            AND r.id >= huxley_uuid7_floor($2) \
          ORDER BY r.id DESC LIMIT 500",
    )
    .bind(workflow_id)
    .bind(now - Duration::days(7))
    .fetch_all(conn)
    .await?;
    let wanted = normalize(&failure.message);
    Ok(rows
        .iter()
        .filter(|r| {
            r.step_id == failure.step_id
                && normalize(&describe(r.step_error.as_ref().or(r.error.as_ref())).message)
                    == wanted
        })
        .count()
        .try_into()
        .unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::macros::datetime;

    use super::*;

    #[test]
    fn periods_end_after_the_current_slot() {
        let now = datetime!(2026-12-08 17:22 UTC);
        assert_eq!(Range::Day.since(now), datetime!(2026-12-07 18:00 UTC));
        assert_eq!(Range::Week.since(now), datetime!(2026-12-01 18:00 UTC));
        assert_eq!(Range::Month.since(now), datetime!(2026-11-09 00:00 UTC));
        assert_eq!(Range::Day.slots(), 24);
        assert_eq!(Range::Week.slots(), 28);
        assert_eq!(Range::Month.slots(), 30);
    }

    #[test]
    fn numbers_and_ids_dont_split_groups() {
        assert_eq!(
            normalize("Rate limit reached for org-123 on 4000 tokens"),
            normalize("Rate limit reached for org-77 on 9000 tokens"),
        );
        assert_eq!(
            normalize("ticket 0193f2a4-7c1e-7d2a-9b1e-2f3a4b5c6d7e not found"),
            "ticket # not found"
        );
        assert_ne!(normalize("title too long"), normalize("title missing"));
    }

    #[test]
    fn errors_are_described_and_hinted() {
        let http = describe(Some(&json!({ "kind": "http", "status": 429 })));
        assert_eq!(http.message, "The service answered HTTP 429.");
        assert_eq!(http.code().as_deref(), Some("http 429"));
        assert!(hint(&http).unwrap().starts_with("Rate limited"));

        let expr = describe(Some(
            &json!({ "kind": "expression", "message": "no field total" }),
        ));
        assert_eq!(expr.message, "no field total");
        assert!(hint(&expr).unwrap().starts_with("An expression"));

        let odd = describe(Some(
            &json!({ "kind": "agent", "message": "it went wrong" }),
        ));
        assert_eq!(hint(&odd), None);
        assert_eq!(describe(None).message, "The run failed without saying why.");
    }

    #[test]
    fn steps_are_found_wherever_they_nest() {
        let doc = json!({ "spec": { "steps": [
            { "id": "a", "type": "transform" },
            { "id": "check", "type": "if", "then": [], "else": [
                { "id": "boom", "type": "fail", "message": "no" }
            ] }
        ] } });
        assert_eq!(find_step(&doc, "boom").unwrap()["message"], "no");
        assert!(find_step(&doc, "nope").is_none());
    }

    #[test]
    fn long_values_are_cut_for_the_prompt() {
        let big = json!({ "text": "x".repeat(10_000) });
        let cut = clipped(&big, 100);
        assert!(cut.len() < 200, "{cut}");
        assert!(cut.contains("characters in all"));
    }

    fn row(id: u128, step: &str, message: &str, at: OffsetDateTime) -> FailedRow {
        FailedRow {
            id: Uuid::from_u128(id),
            workflow_id: Uuid::from_u128(1),
            workflow_name: "Lead enrichment".into(),
            error: None,
            created_at: at,
            started_at: Some(at),
            finished_at: Some(at + Duration::milliseconds(5200)),
            step_id: Some(step.into()),
            step_type: Some("http".into()),
            step_error: Some(json!({ "kind": "http", "message": message })),
        }
    }

    #[test]
    fn failures_group_by_step_and_message() {
        let since = datetime!(2026-12-01 18:00 UTC);
        let rows = vec![
            row(
                5,
                "enrich",
                "quota 12 exceeded",
                datetime!(2026-12-08 17:00 UTC),
            ),
            row(4, "save", "field missing", datetime!(2026-12-08 16:00 UTC)),
            row(
                3,
                "enrich",
                "quota 99 exceeded",
                datetime!(2026-12-02 01:00 UTC),
            ),
        ];
        let groups = group(rows, Range::Week, since);
        assert_eq!(groups.len(), 2);
        let enrich = &groups[0];
        assert_eq!(enrich.step_id.as_deref(), Some("enrich"));
        assert_eq!(enrich.count, 2);
        assert_eq!(enrich.message, "quota 12 exceeded");
        assert_eq!(enrich.last_at, datetime!(2026-12-08 17:00 UTC));
        assert_eq!(enrich.first_at, datetime!(2026-12-02 01:00 UTC));
        assert_eq!(enrich.series.iter().sum::<i64>(), 2);
        assert_eq!(enrich.series[1], 1);
        assert_eq!(enrich.runs[0].duration_ms, Some(5200));
        assert_eq!(groups[1].step_id.as_deref(), Some("save"));
    }
}
