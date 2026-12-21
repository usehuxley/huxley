//! Delivering tasks and recording results, in the gateway (§6.10.5.1).
//! The gateway can't create or change a task, only hand it to its device
//! and record what the device says. Everything a device reports is hostile
//! input: it's capped, cleaned and stored as text.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::registry::{DeviceIdentity, RegistryError, RegistryResult};

/// What may be reported, per stream.
pub const MAX_STREAM_BYTES: usize = 256 * 1024;

/// The device's oldest queued, unexpired task, marked delivered.
pub async fn next_task(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
) -> RegistryResult<Option<String>> {
    let row: Option<(sqlx::types::Json<serde_json::Value>,)> = sqlx::query_as(
        "UPDATE agent_tasks SET status = 'delivered', delivered_at = now() \
          WHERE id = (SELECT id FROM agent_tasks \
                       WHERE device_id = $1 AND status = 'queued' AND expires_at > now() \
                       ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED) \
          RETURNING task",
    )
    .bind(device.id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|(t,)| t.0.to_string()))
}

/// What a device reports about one of its tasks.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub task_id: Uuid,
    /// accepted, rejected, running, succeeded, failed or `timed_out`.
    pub status: String,
    pub reason: String,
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub output_truncated: bool,
}

/// Text that's safe to store and show: valid UTF-8 (lossy), no NULs,
/// capped at `max` bytes. Returns whether it was cut.
fn clean(bytes: &[u8], max: usize) -> (String, bool) {
    let cut = bytes.len() > max;
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(max)]).replace('\0', "");
    (text, cut)
}

/// The statuses a task may move to from each status: a device can't
/// rewrite a finished task, or skip being checked.
fn allowed(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        ("delivered", "accepted" | "rejected")
            // An accepted task's secrets are checked once they're opened.
            | ("accepted", "running" | "failed" | "rejected")
            | ("running", "succeeded" | "failed" | "timed_out")
    )
}

/// Records a report about one of this device's tasks.
pub async fn report(
    conn: &mut PgConnection,
    device: &DeviceIdentity,
    r: &Report,
) -> RegistryResult<()> {
    #[derive(sqlx::FromRow)]
    struct Current {
        status: String,
        script_id: Option<Uuid>,
        version: Option<i32>,
        adhoc_run_id: Option<Uuid>,
    }
    let current: Option<Current> = sqlx::query_as(
        "SELECT status, script_id, version, adhoc_run_id FROM agent_tasks WHERE id = $1 AND device_id = $2 FOR UPDATE",
    )
    .bind(r.task_id)
    .bind(device.id)
    .fetch_optional(&mut *conn)
    .await?;
    let Current {
        status: current,
        script_id,
        version,
        adhoc_run_id,
    } = current.ok_or(RegistryError::NotFound)?;
    if !allowed(&current, &r.status) {
        return Err(RegistryError::Invalid(format!(
            "a {current} task can't become {}",
            r.status
        )));
    }
    let (reason, _) = clean(r.reason.as_bytes(), 2000);
    let (stdout, cut_out) = clean(&r.stdout, MAX_STREAM_BYTES);
    let (stderr, cut_err) = clean(&r.stderr, MAX_STREAM_BYTES);
    let finished = matches!(
        r.status.as_str(),
        "rejected" | "succeeded" | "failed" | "timed_out"
    );
    sqlx::query(
        "UPDATE agent_tasks SET status = $2, \
                reason = CASE WHEN $3 = '' THEN reason ELSE $3 END, \
                exit_code = coalesce($4, exit_code), \
                stdout = CASE WHEN $5 THEN $6 ELSE stdout END, \
                stderr = CASE WHEN $5 THEN $7 ELSE stderr END, \
                output_truncated = output_truncated OR $8, \
                accepted_at = CASE WHEN $2 = 'accepted' THEN now() ELSE accepted_at END, \
                finished_at = CASE WHEN $9 THEN now() ELSE finished_at END \
          WHERE id = $1",
    )
    .bind(r.task_id)
    .bind(&r.status)
    .bind(reason)
    .bind(r.exit_code)
    .bind(finished)
    .bind(stdout)
    .bind(stderr)
    .bind(r.output_truncated || cut_out || cut_err)
    .bind(finished)
    .execute(&mut *conn)
    .await?;
    if finished {
        crate::registry::announce(
            &mut *conn,
            device.org_id,
            if r.status == "rejected" {
                "agent.task_rejected"
            } else {
                "agent.task_finished"
            },
            "agent_task",
            r.task_id,
            serde_json::json!({
                "taskId": r.task_id,
                "deviceId": device.id,
                "scriptId": script_id,
                "version": version,
                "adhocRunId": adhoc_run_id,
                "status": r.status,
                "exitCode": r.exit_code,
            }),
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_cant_skip_or_rewrite_statuses() {
        assert!(allowed("delivered", "accepted"));
        assert!(allowed("delivered", "rejected"));
        assert!(!allowed("delivered", "succeeded"));
        assert!(!allowed("queued", "accepted"));
        assert!(!allowed("succeeded", "failed"));
        assert!(!allowed("rejected", "accepted"));
        assert!(allowed("running", "timed_out"));
    }

    #[test]
    fn reported_text_is_cleaned_and_capped() {
        let (text, cut) = clean(b"ok\0\xff", 10);
        assert_eq!(text, "ok\u{fffd}");
        assert!(!cut);
        let (text, cut) = clean(&[b'a'; 20], 5);
        assert_eq!(text, "aaaaa");
        assert!(cut);
    }
}
