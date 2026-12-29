//! The job queue (ADR-002): a table claimed with `FOR UPDATE SKIP LOCKED`.
//!
//! Jobs are enqueued in the caller's transaction, so they exist exactly when
//! the change that needs them commits. A claimed job is leased until
//! `locked_until`; the worker extends the lease while it works, and if the
//! worker dies the lease runs out and another worker claims the job.

use std::time::Duration;

use serde_json::Value as Json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// The channel workers listen on for new jobs.
pub const CHANNEL: &str = "huxley_jobs";

/// Kinds of job.
pub mod kind {
    /// Walk a run and make progress.
    pub const ADVANCE: &str = "advance";
    /// Execute one step.
    pub const STEP: &str = "step";
    /// A run's timeout: advance it so it fails.
    pub const DEADLINE: &str = "deadline";
    /// Every kind, for worker pools that take only some (ADR-089).
    pub const ALL: [&str; 3] = [ADVANCE, STEP, DEADLINE];
}

/// Infrastructure failures before a job is given up on (dead-lettered).
pub const MAX_JOB_ATTEMPTS: i32 = 10;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Job {
    pub id: Uuid,
    pub kind: String,
    pub org_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub step_key: Option<String>,
    pub payload: Json,
    pub attempts: i32,
}

/// Queues an advance of `run_id`, unless one is already queued.
pub async fn enqueue_advance(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO jobs (id, kind, org_id, run_id) VALUES ($1, 'advance', $2, $3) \
         ON CONFLICT (run_id) WHERE kind = 'advance' AND locked_by IS NULL AND NOT dead \
         DO NOTHING",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(run_id)
    .execute(&mut *conn)
    .await?;
    notify(conn).await
}

/// Queues an advance of `run_id` for later (a run waiting for a slot).
pub async fn enqueue_advance_at(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO jobs (id, kind, org_id, run_id, run_at) VALUES ($1, 'advance', $2, $3, $4) \
         ON CONFLICT (run_id) WHERE kind = 'advance' AND locked_by IS NULL AND NOT dead \
         DO NOTHING",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(run_id)
    .bind(at)
    .execute(conn)
    .await
    .map(|_| ())
}

/// Queues execution of a step, at `run_at` (now if `None`), unless it is
/// already queued.
pub async fn enqueue_step(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
    step_key: &str,
    run_at: Option<OffsetDateTime>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO jobs (id, kind, org_id, run_id, step_key, run_at) \
         VALUES ($1, 'step', $2, $3, $4, COALESCE($5, now())) \
         ON CONFLICT (run_id, step_key) WHERE kind = 'step' AND NOT dead DO NOTHING",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(run_id)
    .bind(step_key)
    .bind(run_at)
    .execute(&mut *conn)
    .await?;
    if run_at.is_none_or(|at| at <= OffsetDateTime::now_utc()) {
        notify(conn).await?;
    }
    Ok(())
}

/// Queues a run's deadline.
pub async fn enqueue_deadline(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO jobs (id, kind, org_id, run_id, run_at) VALUES ($1, 'deadline', $2, $3, $4)",
    )
    .bind(huxley_core::new_id())
    .bind(org_id)
    .bind(run_id)
    .bind(at)
    .execute(conn)
    .await
    .map(|_| ())
}

/// Wakes idle workers once the transaction commits.
pub async fn notify(conn: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(CHANNEL)
        .execute(conn)
        .await
        .map(|_| ())
}

/// Claims up to `limit` due jobs for `worker`, leased for `lease`.
pub async fn claim(
    conn: &mut PgConnection,
    worker: &str,
    limit: i64,
    lease: Duration,
    kinds: &[String],
) -> sqlx::Result<Vec<Job>> {
    // A CTE, not `WHERE id IN (SELECT … LIMIT n)`: the planner may run such
    // a subquery more than once and claim more than `limit` rows.
    sqlx::query_as(
        "WITH next AS ( \
                SELECT id FROM jobs \
                 WHERE NOT dead AND run_at <= now() \
                   AND (locked_until IS NULL OR locked_until < now()) \
                   AND (cardinality($4::text[]) = 0 OR kind = ANY($4)) \
                 ORDER BY priority DESC, run_at \
                 LIMIT $2 FOR UPDATE SKIP LOCKED) \
         UPDATE jobs SET locked_by = $1, \
                locked_until = now() + make_interval(secs => $3), \
                attempts = jobs.attempts + 1 \
           FROM next WHERE jobs.id = next.id \
         RETURNING jobs.id, jobs.kind, jobs.org_id, jobs.run_id, jobs.step_key, jobs.payload, \
                   jobs.attempts",
    )
    .bind(worker)
    .bind(limit)
    .bind(lease.as_secs_f64())
    .bind(kinds)
    .fetch_all(conn)
    .await
}

/// Claims run `run_id`'s due `kind` job (for a step job, the one for
/// `step_key`), when no worker holds it: for doing a job inline, in a
/// request, that a worker would get to soon (an approval past its expiry,
/// sc-381). `None` when there is none or a worker has it.
pub async fn claim_for_run(
    conn: &mut PgConnection,
    worker: &str,
    lease: Duration,
    run_id: Uuid,
    kind: &str,
    step_key: Option<&str>,
) -> sqlx::Result<Option<Job>> {
    sqlx::query_as(
        "WITH next AS ( \
                SELECT id FROM jobs \
                 WHERE run_id = $3 AND kind = $4 AND step_key IS NOT DISTINCT FROM $5 \
                   AND NOT dead AND run_at <= now() \
                   AND (locked_until IS NULL OR locked_until < now()) \
                 LIMIT 1 FOR UPDATE SKIP LOCKED) \
         UPDATE jobs SET locked_by = $1, \
                locked_until = now() + make_interval(secs => $2), \
                attempts = jobs.attempts + 1 \
           FROM next WHERE jobs.id = next.id \
         RETURNING jobs.id, jobs.kind, jobs.org_id, jobs.run_id, jobs.step_key, jobs.payload, \
                   jobs.attempts",
    )
    .bind(worker)
    .bind(lease.as_secs_f64())
    .bind(run_id)
    .bind(kind)
    .bind(step_key)
    .fetch_optional(conn)
    .await
}

/// Extends the lease on a job this worker holds. Returns false if it no
/// longer holds it (the lease ran out and someone else claimed it).
pub async fn heartbeat(
    conn: &mut PgConnection,
    job: Uuid,
    worker: &str,
    lease: Duration,
) -> sqlx::Result<bool> {
    let updated = sqlx::query(
        "UPDATE jobs SET locked_until = now() + make_interval(secs => $3) \
          WHERE id = $1 AND locked_by = $2",
    )
    .bind(job)
    .bind(worker)
    .bind(lease.as_secs_f64())
    .execute(conn)
    .await?
    .rows_affected();
    Ok(updated == 1)
}

/// Removes a finished job (only if this worker still holds it).
pub async fn complete(conn: &mut PgConnection, job: Uuid, worker: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM jobs WHERE id = $1 AND locked_by = $2")
        .bind(job)
        .bind(worker)
        .execute(conn)
        .await
        .map(|_| ())
}

/// Puts a job back after an infrastructure failure, with exponential
/// backoff, or dead-letters it once it has used its attempts. Returns true
/// if it was dead-lettered.
pub async fn fail(conn: &mut PgConnection, job: &Job, error: &str) -> sqlx::Result<bool> {
    let dead = job.attempts >= MAX_JOB_ATTEMPTS;
    let backoff = 2f64.powi(job.attempts.clamp(1, 10)).min(600.0);
    sqlx::query(
        "UPDATE jobs SET locked_by = NULL, locked_until = NULL, last_error = $2, dead = $3, \
                run_at = now() + make_interval(secs => $4) \
          WHERE id = $1",
    )
    .bind(job.id)
    .bind(error.chars().take(2000).collect::<String>())
    .bind(dead)
    .bind(backoff)
    .execute(conn)
    .await?;
    Ok(dead)
}

/// Re-queues a step job this worker holds to run again at `run_at` (a
/// retry the step's policy asked for; not an infrastructure failure).
pub async fn reschedule(
    conn: &mut PgConnection,
    job: Uuid,
    worker: &str,
    run_at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE jobs SET locked_by = NULL, locked_until = NULL, attempts = 0, run_at = $3 \
          WHERE id = $1 AND locked_by = $2",
    )
    .bind(job)
    .bind(worker)
    .bind(run_at)
    .execute(conn)
    .await
    .map(|_| ())
}

/// Deletes every queued job for a run (when it ends or is cancelled),
/// except `keep` (the job doing the deleting).
pub async fn delete_for_run(
    conn: &mut PgConnection,
    run_id: Uuid,
    keep: Option<Uuid>,
) -> sqlx::Result<u64> {
    Ok(
        sqlx::query("DELETE FROM jobs WHERE run_id = $1 AND ($2::uuid IS NULL OR id <> $2)")
            .bind(run_id)
            .bind(keep)
            .execute(conn)
            .await?
            .rows_affected(),
    )
}

/// Seconds the oldest due job may wait for a worker before Huxley warns
/// that jobs are delayed (the `HuxleyJobsDelayed` alert's threshold).
pub const DELAYED_AFTER_SECS: f64 = 60.0;

/// The queue for one kind of job (worker pools may take only some kinds,
/// ADR-089).
#[derive(Debug, Clone, PartialEq, serde::Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct KindHealth {
    pub kind: String,
    /// Due and not claimed: waiting for a worker.
    pub due: i64,
    /// Claimed by a worker now.
    pub running: i64,
    /// How long the oldest due job of this kind has waited (0: none).
    pub oldest_due_secs: f64,
}

/// Whether workers are keeping up: what's waiting for one, by kind, and
/// the jobs set aside (sc-394).
#[derive(Debug, Clone, PartialEq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueueHealth {
    pub due: i64,
    pub running: i64,
    /// Dead-lettered jobs.
    pub dead: i64,
    /// How long the oldest due job has waited (0: none).
    pub oldest_due_secs: f64,
    /// The oldest due job has waited longer than [`DELAYED_AFTER_SECS`]:
    /// workers are down, stuck or too few.
    pub delayed: bool,
    /// Every kind, zero when there are none.
    pub kinds: Vec<KindHealth>,
}

/// The queue's health now.
pub async fn health(conn: &mut PgConnection) -> sqlx::Result<QueueHealth> {
    let rows: Vec<KindHealth> = sqlx::query_as(
        "SELECT k.kind, \
                count(j.id) FILTER (WHERE j.run_at <= now() \
                    AND (j.locked_until IS NULL OR j.locked_until < now())) AS due, \
                count(j.id) FILTER (WHERE j.locked_until > now()) AS running, \
                coalesce(extract(epoch FROM now() - min(j.run_at) FILTER (WHERE j.run_at <= now() \
                    AND (j.locked_until IS NULL OR j.locked_until < now()))), 0)::float8 \
                    AS oldest_due_secs \
           FROM unnest($1::text[]) AS k(kind) \
           LEFT JOIN jobs j ON j.kind = k.kind AND NOT j.dead \
          GROUP BY k.kind ORDER BY k.kind",
    )
    .bind(kind::ALL.as_slice())
    .fetch_all(&mut *conn)
    .await?;
    let dead: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE dead")
        .fetch_one(&mut *conn)
        .await?;
    let oldest_due_secs = rows.iter().map(|k| k.oldest_due_secs).fold(0.0, f64::max);
    Ok(QueueHealth {
        due: rows.iter().map(|k| k.due).sum(),
        running: rows.iter().map(|k| k.running).sum(),
        dead,
        oldest_due_secs,
        delayed: oldest_due_secs > DELAYED_AFTER_SECS,
        kinds: rows,
    })
}

/// A job that used up its attempts.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DeadJob {
    pub id: Uuid,
    pub kind: String,
    pub org_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub step_key: Option<String>,
    pub attempts: i32,
    pub last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Dead-lettered jobs, newest first.
pub async fn dead(conn: &mut PgConnection, limit: i64) -> sqlx::Result<Vec<DeadJob>> {
    sqlx::query_as(
        "SELECT id, kind, org_id, run_id, step_key, attempts, last_error, created_at \
           FROM jobs WHERE dead ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit.clamp(1, 500))
    .fetch_all(conn)
    .await
}

/// Puts a dead job back in the queue with fresh attempts. Returns false if
/// it wasn't dead (or doesn't exist).
pub async fn retry_dead(conn: &mut PgConnection, job: Uuid) -> sqlx::Result<bool> {
    let updated = sqlx::query(
        "UPDATE jobs SET dead = false, attempts = 0, run_at = now(), locked_by = NULL, \
                locked_until = NULL WHERE id = $1 AND dead",
    )
    .bind(job)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if updated == 1 {
        notify(conn).await?;
    }
    Ok(updated == 1)
}
